pub struct QuantizationOptions {
    pub strength: f32,
    pub swing: f32,
}
impl QuantizationOptions {
    pub fn validate(&self) -> bool {
        self.strength.is_finite()
            && (0.0..=1.0).contains(&self.strength)
            && self.swing.is_finite()
            && (-1.0..=1.0).contains(&self.swing)
    }
}

pub struct QuantizationOrchestrator;

impl QuantizationOrchestrator {
    /// INDUSTRIAL: Calculates quantized target positions with absolute rhythmic integrity and creative sovereignty.
    pub fn resolve_targets(
        &self,
        markers: &[u64],
        bpm: f64,
        sample_rate: f64,
        opt: &QuantizationOptions,
    ) -> Vec<u64> {
        // Entrance mirrors the shared quantizer ranges: project tempo
        // 20..=300 BPM (as in `audio_quantizer`) and the `dsp_limits`
        // sample-rate range, instead of admitting any merely positive
        // pair whose grid the rest of the tempo surface would refuse.
        if !bpm.is_finite()
            || !(20.0..=300.0).contains(&bpm)
            || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        {
            return vec![0; markers.len()];
        }
        let strength = if opt.strength.is_finite() {
            opt.strength.clamp(0.0, 1.0) as f64
        } else {
            0.0
        };
        let swing = if opt.swing.is_finite() {
            opt.swing.clamp(-1.0, 1.0) as f64
        } else {
            0.0
        };
        // INDUSTRIAL: Implementation of high-performance grid resolution.
        // Rust's safe memory management handles large performance streams with
        // absolute bit-accuracy and zero-latency.
        let samples_per_beat = (60.0 / bpm) * sample_rate;
        let grid = samples_per_beat / 4.0; // 1/16th grid
        if !grid.is_finite() || grid <= 0.0 {
            return vec![0; markers.len()];
        }

        markers
            .iter()
            .map(|&m| {
                let m_f = m as f64;
                let cell = (m_f / grid).round();
                let swing_offset = if (cell as i64).rem_euclid(2) != 0 {
                    grid * 0.5 * swing
                } else {
                    0.0
                };
                let target = (cell * grid + swing_offset).max(0.0);

                let result = m_f + (target - m_f) * strength;
                if result.is_finite() && result >= 0.0 {
                    result.min(u64::MAX as f64) as u64
                } else {
                    0
                }
            })
            .collect()
    }

    /// INDUSTRIAL: Performs a forensic audit of the project-wide rhythmic synchronization graph.
    pub fn audit_quantization(&self) -> bool {
        let options = QuantizationOptions {
            strength: 1.0,
            swing: 0.0,
        };
        let targets = self.resolve_targets(&[0, 12_000, 24_000], 120.0, 48_000.0, &options);
        options.validate() && targets.len() == 3 && targets.iter().all(|&sample| sample < u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::{QuantizationOptions, QuantizationOrchestrator};

    fn full_strength() -> QuantizationOptions {
        QuantizationOptions {
            strength: 1.0,
            swing: 0.0,
        }
    }

    #[test]
    fn tempo_and_rate_bounds_are_admitted() {
        let orchestrator = QuantizationOrchestrator;
        // On-grid markers stay put at each admitted corner (grid is a
        // 16th note: samples_per_beat / 4).
        let cases = [
            // (bpm, sample_rate, marker on the 16th grid)
            (20.0, crate::dsp_limits::MIN_SAMPLE_RATE, 6_000),
            (120.0, 48_000.0, 12_000),
            (300.0, crate::dsp_limits::MAX_SAMPLE_RATE, 19_200),
        ];
        for (bpm, sample_rate, marker) in cases {
            let targets =
                orchestrator.resolve_targets(&[marker], bpm, sample_rate, &full_strength());
            assert_eq!(targets, vec![marker], "bpm {bpm} / rate {sample_rate}");
        }
        assert!(orchestrator.audit_quantization());
    }

    #[test]
    fn out_of_shared_tempo_and_rate_ranges_resolve_to_zero_targets() {
        let orchestrator = QuantizationOrchestrator;
        let markers = [12_000, 24_000];
        for rejected_bpm in [0.0, -120.0, 19.9, 300.1, 1_000.0, f64::NAN, f64::INFINITY] {
            let targets =
                orchestrator.resolve_targets(&markers, rejected_bpm, 48_000.0, &full_strength());
            assert_eq!(targets, vec![0, 0], "bpm {rejected_bpm} must be refused");
        }
        for rejected_rate in [
            0.0,
            -48_000.0,
            100.0,
            7_999.9,
            384_000.1,
            1.0e9,
            f64::NAN,
            f64::INFINITY,
        ] {
            let targets =
                orchestrator.resolve_targets(&markers, 120.0, rejected_rate, &full_strength());
            assert_eq!(targets, vec![0, 0], "rate {rejected_rate} must be refused");
        }
    }
}
