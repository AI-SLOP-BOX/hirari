#[derive(Clone, Copy, PartialEq)]
pub enum Waveform {
    Sine,
    Triangle,
    Saw,
    Square,
}

pub struct LfoEngine {
    pub sample_rate: f32,
    pub phase: f64,
    pub phase_inc: f64,
}

impl LfoEngine {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            phase: 0.0,
            phase_inc: 0.0,
        }
    }

    pub fn set_frequency(&mut self, freq: f32) {
        let safe_freq = if freq.is_finite() && freq >= 0.0 {
            freq
        } else {
            0.0
        };
        let safe_sr = if crate::dsp_limits::is_supported_sample_rate(f64::from(self.sample_rate)) {
            self.sample_rate
        } else {
            44100.0
        };
        self.phase_inc = (safe_freq as f64 / safe_sr as f64).min(0.5); // Clamp below Nyquist
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if !crate::dsp_limits::is_supported_sample_rate(f64::from(sample_rate)) {
            return;
        }
        let frequency = self.phase_inc * self.sample_rate as f64;
        self.sample_rate = sample_rate;
        self.phase_inc = frequency / sample_rate as f64;
    }

    /// INDUSTRIAL: Renders the next sample of modulation.
    pub fn process(&mut self, wave: Waveform) -> f32 {
        let phase = self.phase - self.phase.floor();
        let step = if self.phase_inc.is_finite() && self.phase_inc >= 0.0 {
            self.phase_inc
        } else {
            0.0
        };
        let output = match wave {
            Waveform::Sine => (2.0 * std::f64::consts::PI * phase).sin() as f32,
            Waveform::Triangle => (1.0 - 4.0 * (phase - 0.5).abs()) as f32,
            Waveform::Saw => (2.0 * phase - 1.0) as f32,
            Waveform::Square => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
        };
        self.phase += step;
        self.phase = self.phase.rem_euclid(1.0);
        output
    }

    /// INDUSTRIAL: Performs a forensic audit of the project-wide LFO state.
    pub fn audit_lfo(&self) -> bool {
        crate::dsp_limits::is_supported_sample_rate(f64::from(self.sample_rate))
            && self.phase.is_finite()
            && (0.0..1.0).contains(&self.phase)
            && self.phase_inc.is_finite()
            && (0.0..=0.5).contains(&self.phase_inc)
    }
}

#[cfg(test)]
mod tests {
    use super::LfoEngine;

    #[test]
    fn lfo_audit_rejects_non_finite_or_out_of_range_state() {
        let mut lfo = LfoEngine::new(48_000.0);
        lfo.set_frequency(1_000.0);
        assert!(lfo.audit_lfo());
        lfo.phase = 1.0;
        assert!(!lfo.audit_lfo());
        lfo.phase = 0.0;
        lfo.phase_inc = f64::NAN;
        assert!(!lfo.audit_lfo());
    }

    #[test]
    fn lfo_rates_follow_the_shared_sample_rate_range() {
        let mut lfo = LfoEngine::new(48_000.0);
        lfo.set_frequency(1_000.0);
        assert!(lfo.audit_lfo());
        for accepted in [8_000.0f32, 96_000.0, 384_000.0] {
            lfo.set_sample_rate(accepted);
            assert_eq!(lfo.sample_rate, accepted);
            assert!(lfo.audit_lfo());
        }
        for rejected in [
            0.0f32,
            -1.0,
            1.0,
            7_999.0,
            384_001.0,
            f32::NAN,
            f32::INFINITY,
        ] {
            let before = lfo.sample_rate;
            let increment = lfo.phase_inc;
            lfo.set_sample_rate(rejected);
            assert_eq!(lfo.sample_rate, before);
            assert_eq!(lfo.phase_inc, increment);
        }
        let mut bad = LfoEngine::new(7_999.0);
        bad.set_frequency(100.0);
        assert!(!bad.audit_lfo());
        let mut high = LfoEngine::new(384_001.0);
        high.set_frequency(100.0);
        assert!(!high.audit_lfo());
        let mut zero = LfoEngine::new(0.0);
        zero.set_frequency(100.0);
        assert_eq!(bad.phase_inc, zero.phase_inc);
        assert_eq!(high.phase_inc, zero.phase_inc);
        assert_eq!(zero.phase_inc, 100.0 / 44_100.0);
        let mut bound = LfoEngine::new(384_000.0);
        bound.set_frequency(100.0);
        assert!(bound.audit_lfo());
        assert_eq!(bound.phase_inc, 100.0 / 384_000.0);
    }
}
