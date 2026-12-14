// Compatibility implementation for the historic C++ filter. Keep its exact
// coefficients and state equations while moving ownership and processing to Rust.
pub(crate) struct LegacyChannelState {
    hp: f32,
    shelf: f32,
    previous: f32,
}

impl LegacyChannelState {
    pub(crate) fn new() -> Self {
        Self {
            hp: 0.0,
            shelf: 0.0,
            previous: 0.0,
        }
    }

    fn process(&mut self, input: f32, hp_a: f32, shelf_a: f32) -> f32 {
        let input = if input.is_finite() { input } else { 0.0 };
        let hp = input - self.previous + hp_a * self.hp;
        self.previous = input;
        self.hp = hp;
        let shelf = hp + (1.0 - shelf_a) * (hp - self.shelf) * 0.5;
        self.shelf = shelf;
        if shelf.is_finite() {
            shelf
        } else {
            0.0
        }
    }
}

pub(crate) struct LegacyKWeightingFilter {
    sample_rate: f64,
    hp_a: f32,
    shelf_a: f32,
    left: LegacyChannelState,
    right: LegacyChannelState,
}

impl LegacyKWeightingFilter {
    pub(crate) fn new(sample_rate: f64) -> Self {
        let mut filter = Self {
            sample_rate,
            hp_a: 0.95,
            shelf_a: 0.8,
            left: LegacyChannelState::new(),
            right: LegacyChannelState::new(),
        };
        filter.setup_coefficients();
        filter
    }

    fn setup_coefficients(&mut self) {
        let safe_rate = if crate::dsp_limits::is_supported_sample_rate(self.sample_rate) {
            self.sample_rate
        } else {
            44_100.0
        };
        self.hp_a = (-2.0 * std::f64::consts::PI * 38.1358 / safe_rate).exp() as f32;
        self.shelf_a = (-2.0 * std::f64::consts::PI * 1681.974 / safe_rate).exp() as f32;
    }

    pub(crate) fn process_stereo(&mut self, left: f32, right: f32) -> (f32, f32) {
        (
            self.left.process(left, self.hp_a, self.shelf_a),
            self.right.process(right, self.hp_a, self.shelf_a),
        )
    }
}

pub struct KWeightingFilterEngine {
    pub sample_rate: f64,
    pub z1_l_stage1: f32,
    pub z2_l_stage1: f32,
    pub z1_r_stage1: f32,
    pub z2_r_stage1: f32,
    pub z1_l_stage2: f32,
    pub z2_l_stage2: f32,
    pub z1_r_stage2: f32,
    pub z2_r_stage2: f32,

    pub b0_stage1: f32,
    pub b1_stage1: f32,
    pub b2_stage1: f32,
    pub a1_stage1: f32,
    pub a2_stage1: f32,

    pub b0_stage2: f32,
    pub b1_stage2: f32,
    pub b2_stage2: f32,
    pub a1_stage2: f32,
    pub a2_stage2: f32,
}

impl KWeightingFilterEngine {
    pub fn new(sample_rate: f64) -> Self {
        // Coefficients are shaped from the rate, so acceptance mirrors
        // the shared supported-rate gate; out-of-range rates fall back
        // instead of deriving a filter for a rate never run here.
        let sample_rate = if crate::dsp_limits::is_supported_sample_rate(sample_rate) {
            sample_rate
        } else {
            48_000.0
        };
        let mut engine = Self {
            sample_rate,
            z1_l_stage1: 0.0,
            z2_l_stage1: 0.0,
            z1_r_stage1: 0.0,
            z2_r_stage1: 0.0,
            z1_l_stage2: 0.0,
            z2_l_stage2: 0.0,
            z1_r_stage2: 0.0,
            z2_r_stage2: 0.0,
            b0_stage1: 0.0,
            b1_stage1: 0.0,
            b2_stage1: 0.0,
            a1_stage1: 0.0,
            a2_stage1: 0.0,
            b0_stage2: 0.0,
            b1_stage2: 0.0,
            b2_stage2: 0.0,
            a1_stage2: 0.0,
            a2_stage2: 0.0,
        };
        engine.setup_coefficients();
        engine
    }

    pub fn set_sample_rate(&mut self, sr: f64) {
        self.sample_rate = if crate::dsp_limits::is_supported_sample_rate(sr) {
            sr
        } else {
            48_000.0
        };
        self.reset_state();
        self.setup_coefficients();
    }

    pub fn reset_state(&mut self) {
        self.z1_l_stage1 = 0.0;
        self.z2_l_stage1 = 0.0;
        self.z1_r_stage1 = 0.0;
        self.z2_r_stage1 = 0.0;
        self.z1_l_stage2 = 0.0;
        self.z2_l_stage2 = 0.0;
        self.z1_r_stage2 = 0.0;
        self.z2_r_stage2 = 0.0;
    }

    pub fn setup_coefficients(&mut self) {
        let fs = self.sample_rate;
        let vh: f64 = 3.999843853973347;
        let qh = 0.7071752369554193;
        let fh = 1681.974450955531;

        let k = (std::f64::consts::PI * fh / fs).tan();
        let common = 1.0 + k / qh + k * k;

        self.b0_stage1 = ((vh + vh.sqrt() * k / qh + k * k) / common) as f32;
        self.b1_stage1 = (2.0 * (k * k - vh) / common) as f32;
        self.b2_stage1 = ((vh - vh.sqrt() * k / qh + k * k) / common) as f32;
        self.a1_stage1 = (2.0 * (k * k - 1.0) / common) as f32;
        self.a2_stage1 = ((1.0 - k / qh + k * k) / common) as f32;

        // Stage 2: RLB (High-pass)
        let f0 = 38.13547087613982;
        let q0 = 0.5003270373253953;
        let k = (std::f64::consts::PI * f0 / fs).tan();
        let common = 1.0 + k / q0 + k * k;

        self.b0_stage2 = (1.0 / common) as f32;
        self.b1_stage2 = (-2.0 / common) as f32;
        self.b2_stage2 = (1.0 / common) as f32;
        self.a1_stage2 = (2.0 * (k * k - 1.0) / common) as f32;
        self.a2_stage2 = ((1.0 - k / q0 + k * k) / common) as f32;
    }

    /// INDUSTRIAL: Processes a stereo sample with K-Weighting.
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        fn stage(
            input: f32,
            b0: f32,
            b1: f32,
            b2: f32,
            a1: f32,
            a2: f32,
            z1: &mut f32,
            z2: &mut f32,
        ) -> f32 {
            // Transposed Direct Form II: z1/z2 are delayed state values,
            // not input history. This keeps the recursive denominator stable.
            let output = b0 * input + *z1;
            let next_z1 = b1 * input - a1 * output + *z2;
            let next_z2 = b2 * input - a2 * output;
            *z1 = if next_z1.is_finite() { next_z1 } else { 0.0 };
            *z2 = if next_z2.is_finite() { next_z2 } else { 0.0 };
            if output.is_finite() {
                output
            } else {
                0.0
            }
        }

        let v_l1 = stage(
            l,
            self.b0_stage1,
            self.b1_stage1,
            self.b2_stage1,
            self.a1_stage1,
            self.a2_stage1,
            &mut self.z1_l_stage1,
            &mut self.z2_l_stage1,
        );
        let v_r1 = stage(
            r,
            self.b0_stage1,
            self.b1_stage1,
            self.b2_stage1,
            self.a1_stage1,
            self.a2_stage1,
            &mut self.z1_r_stage1,
            &mut self.z2_r_stage1,
        );
        let out_l = stage(
            v_l1,
            self.b0_stage2,
            self.b1_stage2,
            self.b2_stage2,
            self.a1_stage2,
            self.a2_stage2,
            &mut self.z1_l_stage2,
            &mut self.z2_l_stage2,
        );
        let out_r = stage(
            v_r1,
            self.b0_stage2,
            self.b1_stage2,
            self.b2_stage2,
            self.a1_stage2,
            self.a2_stage2,
            &mut self.z1_r_stage2,
            &mut self.z2_r_stage2,
        );
        (out_l, out_r)
    }

    /// INDUSTRIAL: Performs a forensic audit of the project-wide K-Weighting Filter state.
    pub fn audit_k_weighting_filter(&self) -> bool {
        let finite = [
            self.sample_rate,
            self.b0_stage1 as f64,
            self.b1_stage1 as f64,
            self.b2_stage1 as f64,
            self.a1_stage1 as f64,
            self.a2_stage1 as f64,
            self.b0_stage2 as f64,
            self.b1_stage2 as f64,
            self.b2_stage2 as f64,
            self.a1_stage2 as f64,
            self.a2_stage2 as f64,
        ]
        .iter()
        .all(|v| v.is_finite())
            && crate::dsp_limits::is_supported_sample_rate(self.sample_rate);
        let stable = |a1: f32, a2: f32| {
            // Jury conditions for a(z)=1+a1*z^-1+a2*z^-2.
            a2.abs() < 1.0 && 1.0 + a1 + a2 > 0.0 && 1.0 - a1 + a2 > 0.0
        };
        finite && stable(self.a1_stage1, self.a2_stage1) && stable(self.a1_stage2, self.a2_stage2)
    }
}

#[cfg(test)]
mod tests {
    use super::{KWeightingFilterEngine, LegacyKWeightingFilter};

    #[test]
    fn transposed_df2_remains_finite_for_impulse_and_silence() {
        let mut filter = KWeightingFilterEngine::new(48_000.0);
        for i in 0..4096 {
            let input = if i == 0 { 1.0 } else { 0.0 };
            let (l, r) = filter.process(input, input);
            assert!(l.is_finite() && r.is_finite());
        }
        assert!(filter.audit_k_weighting_filter());
    }

    #[test]
    fn audit_rejects_unstable_denominator() {
        let mut filter = KWeightingFilterEngine::new(48_000.0);
        filter.a2_stage1 = 1.0;
        assert!(!filter.audit_k_weighting_filter());
    }

    #[test]
    fn unsupported_sample_rates_fall_back_instead_of_shaping_coefficients() {
        let reference = KWeightingFilterEngine::new(48_000.0);
        for rejected in [100.0, 7_999.9, 384_000.1, 1.0e9, f64::NAN, f64::INFINITY] {
            let filter = KWeightingFilterEngine::new(rejected);
            assert_eq!(filter.sample_rate, 48_000.0, "{rejected} must fall back");
            assert_eq!(filter.b0_stage1, reference.b0_stage1, "{rejected}");
            assert_eq!(filter.b2_stage2, reference.b2_stage2, "{rejected}");
            assert!(filter.audit_k_weighting_filter(), "{rejected}");

            let mut reconfigured = KWeightingFilterEngine::new(96_000.0);
            reconfigured.set_sample_rate(rejected);
            assert_eq!(reconfigured.sample_rate, 48_000.0, "{rejected} must fall back");
            assert_eq!(reconfigured.b0_stage1, reference.b0_stage1, "{rejected}");
            assert!(reconfigured.audit_k_weighting_filter(), "{rejected}");
        }
    }

    #[test]
    fn supported_bounds_are_accepted_and_the_audit_uses_the_shared_gate() {
        for accepted in [
            crate::dsp_limits::MIN_SAMPLE_RATE,
            crate::dsp_limits::MAX_SAMPLE_RATE,
        ] {
            let filter = KWeightingFilterEngine::new(accepted);
            assert_eq!(filter.sample_rate, accepted);
            assert!(filter.audit_k_weighting_filter(), "{accepted}");
        }

        let mut filter = KWeightingFilterEngine::new(48_000.0);
        filter.sample_rate = 100.0;
        assert!(
            !filter.audit_k_weighting_filter(),
            "audit must use the shared supported-rate gate"
        );
        filter.sample_rate = 384_000.1;
        assert!(!filter.audit_k_weighting_filter());
    }

    #[test]
    fn legacy_coefficients_use_the_shared_gate_with_the_44100_fallback() {
        let reference = LegacyKWeightingFilter::new(44_100.0);
        for rejected in [100.0, 5_000.0, 384_000.1, f64::NAN, f64::INFINITY] {
            let legacy = LegacyKWeightingFilter::new(rejected);
            assert_eq!(legacy.hp_a, reference.hp_a, "{rejected}");
            assert_eq!(legacy.shelf_a, reference.shelf_a, "{rejected}");
        }

        let low = LegacyKWeightingFilter::new(crate::dsp_limits::MIN_SAMPLE_RATE);
        let expected_hp =
            (-2.0 * std::f64::consts::PI * 38.1358 / crate::dsp_limits::MIN_SAMPLE_RATE).exp()
                as f32;
        assert_eq!(low.hp_a, expected_hp);
        assert_ne!(low.hp_a, reference.hp_a);
    }

    #[test]
    fn sample_rate_change_clears_old_filter_history() {
        let mut filter = KWeightingFilterEngine::new(48_000.0);
        let _ = filter.process(1.0, -1.0);
        filter.set_sample_rate(96_000.0);
        assert_eq!(filter.z1_l_stage1, 0.0);
        assert_eq!(filter.z2_r_stage2, 0.0);
        assert_eq!(filter.sample_rate, 96_000.0);
    }
}
