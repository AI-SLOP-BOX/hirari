
pub struct TransientInfo {
    pub sample_index: u64,
    pub strength: f32,
}

pub struct TransientOrchestrator {
    pub sample_rate: f64,
    pub env_fast: f32,
    pub env_slow: f32,
    pub alpha_fast: f32,
    pub alpha_slow: f32,
    pub last_transient_idx: Option<usize>,
}

impl TransientOrchestrator {
    pub fn new(sr: f64) -> Self {
        let sr = if sr.is_finite() {
            sr.clamp(8_000.0, 384_000.0)
        } else {
            48_000.0
        };
        let alpha_fast = (-1.0 / (sr * 0.005)) as f32; // 5ms
        let alpha_slow = (-1.0 / (sr * 0.050)) as f32; // 50ms

        Self {
            sample_rate: sr,
            env_fast: 0.0,
            env_slow: 0.0,
            alpha_fast: alpha_fast.exp(),
            alpha_slow: alpha_slow.exp(),
            last_transient_idx: None,
        }
    }

    /// INDUSTRIAL: Performs transient analysis with absolute precision and transient sovereignty.
    pub fn analyze_transients(&mut self, buffer: &[f32], threshold: f32) -> Vec<TransientInfo> {
        let len = buffer.len();
        let mut transients = Vec::new();
        let min_interval = (self.sample_rate * 0.020) as usize; // 20ms lockout
        let threshold = if threshold.is_finite() {
            threshold.max(0.0)
        } else {
            0.0
        };

        // Rising-edge only: the fast/slow ratio stays above threshold
        // long after a burst ends (slow envelope decays slowly), so a
        // level-triggered check would refire in the decay tail the
        // moment the lockout expires. Fire on the false->true edge.
        let mut above_threshold = false;
        for i in 0..len {
            let val = if buffer[i].is_finite() {
                buffer[i].abs()
            } else {
                0.0
            };

            // Update envelopes
            self.env_fast = self.alpha_fast * self.env_fast + (1.0 - self.alpha_fast) * val;
            self.env_slow = self.alpha_slow * self.env_slow + (1.0 - self.alpha_slow) * val;

            // Transient detection (Energy jump)
            let above = self.env_fast > self.env_slow * (1.0 + threshold);
            let rising_edge = above && !above_threshold;
            above_threshold = above;
            if rising_edge {
                let should_trigger = match self.last_transient_idx {
                    Some(last_idx) => i - last_idx > min_interval,
                    None => true,
                };

                if should_trigger {
                    transients.push(TransientInfo {
                        sample_index: i as u64,
                        strength: self.env_fast / self.env_slow,
                    });
                    self.last_transient_idx = Some(i);
                }
            }
        }

        transients
    }

    pub fn audit_transients(&self) -> bool {
        self.sample_rate.is_finite()
            && crate::dsp_limits::is_supported_sample_rate(self.sample_rate)
            && self.env_fast.is_finite()
            && self.env_slow.is_finite()
            && self.alpha_fast.is_finite()
            && (0.0..1.0).contains(&self.alpha_fast)
            && self.alpha_slow.is_finite()
            && (0.0..1.0).contains(&self.alpha_slow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn burst_buffer(bursts: &[(usize, usize)], len: usize) -> Vec<f32> {
        let mut buffer = vec![0.0; len];
        for &(start, length) in bursts {
            for index in start..start + length {
                buffer[index] = if index % 2 == 0 { 0.8 } else { -0.8 };
            }
        }
        buffer
    }

    #[test]
    fn fires_on_onset_burst_after_silence() {
        let mut orchestrator = TransientOrchestrator::new(48_000.0);
        let buffer = burst_buffer(&[(6_000, 240)], 48_000);
        let transients = orchestrator.analyze_transients(&buffer, 0.5);
        assert_eq!(transients.len(), 1, "one short burst must fire once");
        assert_eq!(transients[0].sample_index, 6_000);
        assert!(transients[0].strength.is_finite() && transients[0].strength > 1.5);
    }

    #[test]
    fn lockout_suppresses_a_second_burst_inside_twenty_ms() {
        let mut orchestrator = TransientOrchestrator::new(48_000.0);
        // Two bursts 480 samples apart: inside the 20 ms (960-sample)
        // lockout, so only the first onset may fire.
        let buffer = burst_buffer(&[(6_000, 240), (6_480, 240)], 48_000);
        let transients = orchestrator.analyze_transients(&buffer, 0.5);
        assert_eq!(transients.len(), 1);
        assert_eq!(transients[0].sample_index, 6_000);
    }

    #[test]
    fn silence_produces_no_transients() {
        let mut orchestrator = TransientOrchestrator::new(48_000.0);
        assert!(orchestrator
            .analyze_transients(&vec![0.0; 48_000], 0.5)
            .is_empty());
    }
}
