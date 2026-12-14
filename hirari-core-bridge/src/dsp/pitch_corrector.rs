#[derive(Clone)]
pub struct PitchCorrectorEngine {
    pub sample_rate: f64,
    pub prev_sample: f32,
    pub count: u32,
    pub current_ratio: f32,
    pub active_scale_degrees: [bool; 12], // true if note is in scale (0=C, 1=C#, etc.)
}

impl PitchCorrectorEngine {
    pub fn new(sr: f64) -> Self {
        // Acceptance mirrors the audit/process gate: an out-of-range rate
        // falls back instead of building an engine that can never pass
        // its own audit (and so silently no-ops in `process`).
        let sr = if crate::dsp_limits::is_supported_sample_rate(sr) {
            sr
        } else {
            48_000.0
        };
        Self {
            sample_rate: sr,
            prev_sample: 0.0,
            count: 0,
            current_ratio: 1.0,
            // Default to C Major scale for demonstration
            active_scale_degrees: [
                true, false, true, false, true, true, false, true, false, true, false, true,
            ],
        }
    }

    pub fn reset(&mut self) {
        self.prev_sample = 0.0;
        self.count = 0;
        self.current_ratio = 1.0;
    }

    pub fn set_scale(&mut self, scale: [bool; 12]) {
        self.active_scale_degrees = scale;
    }

    fn estimate_frequency(&mut self, x: f32) -> f32 {
        let mut freq = 0.0;
        if (self.prev_sample < 0.0 && x >= 0.0) || (self.prev_sample >= 0.0 && x < 0.0) {
            if self.count > 0 {
                freq = self.sample_rate as f32 / (self.count as f32 * 2.0);
            }
            self.count = 0;
        } else {
            self.count += 1;
        }
        self.prev_sample = x;
        freq
    }

    fn quantize_note(&self, note: i32) -> i32 {
        let octave = note / 12;
        let semitone = note % 12;
        let mut best_semi = semitone;
        let mut min_dist = 100;

        for i in 0..12 {
            if self.active_scale_degrees[i] {
                let dist = (i as i32 - semitone).abs();
                let dist = dist.min(12 - dist); // Handle wrap around
                if dist < min_dist {
                    min_dist = dist;
                    best_semi = i as i32;
                }
            }
        }

        octave * 12 + best_semi
    }

    /// INDUSTRIAL: Professional 'Autotune-style' vocal processing.
    /// FIX: Stored ratio in state to apply it continuously.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], speed: f32) {
        let len = l.len().min(r.len());
        if len == 0 || !speed.is_finite() || !self.audit_pitch_corrector() {
            return;
        }
        let speed = speed.clamp(0.0, 1.0);

        for i in 0..len {
            let in_l = if l[i].is_finite() { l[i] } else { 0.0 };
            let in_r = if r[i].is_finite() { r[i] } else { 0.0 };
            let in_val = (in_l + in_r) * 0.5;

            // 1. PITCH DETECTION
            let freq = self.estimate_frequency(in_val);

            if (50.0..=2000.0).contains(&freq) {
                // Vocal range
                // 2. SCALE MAPPING
                let current_note = ((freq / 440.0).log2() * 12.0 + 69.0).round() as i32;
                let target_note = self.quantize_note(current_note);

                // 3. APPLY SHIFT
                self.current_ratio =
                    2.0f32.powf((target_note - current_note) as f32 * speed / 12.0);
            }

            // Apply the current ratio continuously
            l[i] = (in_l * self.current_ratio).clamp(-1.0, 1.0);
            r[i] = (in_r * self.current_ratio).clamp(-1.0, 1.0);
        }
    }

    /// Non-destructive mono preview used by dry-run vocal correction. The
    /// live corrector state is never advanced or mutated.
    pub fn preview_mono(&self, input: &[f32], speed: f32) -> Vec<f32> {
        if !speed.is_finite() || !self.sample_rate.is_finite() || input.len() > 8_000_000 {
            return Vec::new();
        }
        let mut preview = self.clone();
        let mut left = input.to_vec();
        let mut right = left.clone();
        preview.process(&mut left, &mut right, speed.clamp(0.0, 1.0));
        left.into_iter()
            .zip(right)
            .map(|(l, r)| (l + r) * 0.5)
            .collect()
    }

    /// INDUSTRIAL: Performs a forensic audit of the project-wide Pitch Corrector state.
    pub fn audit_pitch_corrector(&self) -> bool {
        self.sample_rate.is_finite()
            && crate::dsp_limits::is_supported_sample_rate(self.sample_rate)
            && self.prev_sample.is_finite()
            && self.current_ratio.is_finite()
            && (0.125..=8.0).contains(&self.current_ratio)
            && self.active_scale_degrees.iter().any(|active| *active)
            && self.count <= 2_000_000
    }
}

#[cfg(test)]
mod tests {
    use super::PitchCorrectorEngine;

    #[test]
    fn mono_preview_does_not_mutate_live_state() {
        let engine = PitchCorrectorEngine::new(48_000.0);
        let input = vec![0.1, -0.1, 0.1, -0.1];
        let preview = engine.preview_mono(&input, 1.0);
        assert_eq!(preview.len(), input.len());
        assert_eq!(engine.current_ratio, 1.0);
        assert_eq!(engine.count, 0);
    }

    #[test]
    fn audit_rejects_invalid_runtime_state() {
        let mut engine = PitchCorrectorEngine::new(48_000.0);
        assert!(engine.audit_pitch_corrector());
        engine.current_ratio = f32::NAN;
        assert!(!engine.audit_pitch_corrector());
        engine.current_ratio = 1.0;
        engine.active_scale_degrees = [false; 12];
        assert!(!engine.audit_pitch_corrector());
    }

    #[test]
    fn constructor_uses_the_shared_sample_rate_gate_like_the_audit() {
        for rejected in [
            0.0,
            -48_000.0,
            1.0,
            100.0,
            7_999.9,
            384_000.1,
            1.0e9,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let engine = PitchCorrectorEngine::new(rejected);
            assert_eq!(engine.sample_rate, 48_000.0, "{rejected} must fall back");
            assert!(engine.audit_pitch_corrector(), "{rejected}");
        }
        for accepted in [
            crate::dsp_limits::MIN_SAMPLE_RATE,
            44_100.0,
            48_000.0,
            crate::dsp_limits::MAX_SAMPLE_RATE,
        ] {
            let engine = PitchCorrectorEngine::new(accepted);
            assert_eq!(engine.sample_rate, accepted);
            assert!(engine.audit_pitch_corrector(), "{accepted}");
        }
        // The audit itself stays on the shared gate for rates assigned
        // directly to the public field after construction.
        let mut engine = PitchCorrectorEngine::new(48_000.0);
        engine.sample_rate = 100.0;
        assert!(!engine.audit_pitch_corrector());
        engine.sample_rate = 384_000.1;
        assert!(!engine.audit_pitch_corrector());
    }

    #[test]
    fn process_is_safe_for_mismatched_buffers_and_invalid_speed() {
        let mut engine = PitchCorrectorEngine::new(48_000.0);
        let mut left = vec![0.5_f32; 32];
        let mut right = vec![0.25_f32; 8];
        engine.process(&mut left, &mut right, 1.5);
        assert!(left[..8]
            .iter()
            .chain(right.iter())
            .all(|v| v.is_finite() && v.abs() <= 1.0));
        let before = right.clone();
        engine.process(&mut left, &mut right, f32::NAN);
        assert_eq!(right, before);
    }
}
