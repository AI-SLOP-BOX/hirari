

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;
    const BLOCK: u32 = 512;

    /// Stereo test rig: input vectors plus the pointer table the FFI takes.
    struct Rig {
        left: Vec<f32>,
        right: Vec<f32>,
        pointers: [*mut f32; 2],
    }

    impl Rig {
        fn filled(input: &[f32]) -> Self {
            let left = input.to_vec();
            let right = input.to_vec();
            let mut rig = Self {
                left,
                right,
                pointers: [std::ptr::null_mut(); 2],
            };
            rig.pointers[0] = rig.left.as_mut_ptr();
            rig.pointers[1] = rig.right.as_mut_ptr();
            rig
        }

        fn empty(frames: usize) -> Self {
            Self::filled(&vec![0.0; frames])
        }

        /// Renders the whole buffer through `state` in engine-sized blocks.
        fn run(&mut self, state: &ParametricEqState) {
            let frames = self.left.len();
            for start in (0..frames).step_by(BLOCK as usize) {
                let end = (start + BLOCK as usize).min(frames);
                self.pointers[0] = self.left[start..end].as_mut_ptr();
                self.pointers[1] = self.right[start..end].as_mut_ptr();
                state.process(self.pointers.as_mut_ptr(), 2, (end - start) as u32);
            }
        }

        fn tail(&self) -> &[f32] {
            &self.left[self.left.len() - 4_096..]
        }
    }

    /// The host calls set_parameter per id; this applies a full set at once.
    fn apply(state: &ParametricEqState, values: &[(usize, f32)]) {
        for &(id, value) in values {
            state.set_parameter(id, value);
        }
    }

    fn rms(samples: &[f32]) -> f32 {
        let sum: f32 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len() as f32).sqrt()
    }

    fn measure_gain_db(samples: &[f32], input_rms: f32) -> f32 {
        20.0 * (rms(samples) / input_rms).log10()
    }

    fn sine(freq: f64, sr: f64, frames: usize, amplitude: f32) -> Vec<f32> {
        (0..frames)
            .map(|n| amplitude * (2.0 * std::f64::consts::PI * freq * n as f64 / sr).sin() as f32)
            .collect()
    }

    fn eq(values: &[(usize, f32)]) -> ParametricEqState {
        let state = ParametricEqState::new(SR);
        apply(&state, values);
        state
    }

    #[test]
    fn defaults_are_flat_and_transparent() {
        let state = ParametricEqState::new(SR);
        for id in 0..PARAM_COUNT {
            assert_eq!(state.get_parameter(id), default_parameter(id), "id {id}");
        }
        let input = sine(1_000.0, SR, 16_384, 0.5);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.5 / 2.0_f32.sqrt());
        assert!((gain - 0.0).abs() < 0.1, "measured {gain} dB");
    }

    #[test]
    fn peak_band_boosts_its_center() {
        let state = eq(&[(2, BAND_PEAK), (3, 1_000.0), (4, 12.0), (5, 1.0)]);
        let input = sine(1_000.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!((gain - 12.0).abs() < 0.6, "measured {gain} dB");
    }

    #[test]
    fn notch_kills_its_center() {
        let state = eq(&[(2, BAND_NOTCH), (3, 1_000.0), (5, 4.0)]);
        let input = sine(1_000.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!(gain < -24.0, "measured {gain} dB");
    }

    #[test]
    fn hpf_attenuates_below_its_cutoff() {
        let state = eq(&[(ID_HPF_ENABLED, 1.0), (ID_HPF_FREQ, 200.0)]);
        let input = sine(20.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!(gain < -18.0, "measured {gain} dB");
    }

    #[test]
    fn lpf_attenuates_above_its_cutoff() {
        let state = eq(&[(ID_LPF_ENABLED, 1.0), (ID_LPF_FREQ, 2_000.0)]);
        let input = sine(15_000.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!(gain < -18.0, "measured {gain} dB");
    }

    #[test]
    fn low_shelf_boosts_the_bass() {
        // Keep the test tone well below the shelf knee, and use four exact
        // cycles in the measurement window so partial-cycle RMS cannot bias it.
        let state = eq(&[(2, BAND_LOW_SHELF), (3, 200.0), (4, 9.0), (5, 0.7)]);
        let input = sine(SR / 1_024.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!((gain - 9.0).abs() < 1.0, "measured {gain} dB");
    }

    #[test]
    fn parameter_edits_are_clamped_and_rejected_when_non_finite() {
        let state = ParametricEqState::new(SR);
        state.set_parameter(3, 30_000.0);
        assert_eq!(state.get_parameter(3), FREQ_MAX);
        state.set_parameter(4, 99.0);
        assert_eq!(state.get_parameter(4), GAIN_MAX_DB);
        state.set_parameter(5, 0.001);
        assert_eq!(state.get_parameter(5), Q_MIN);
        state.set_parameter(2, 7.5);
        assert_eq!(state.get_parameter(2), BAND_NOTCH);
        state.set_parameter(3, f32::NAN);
        assert_eq!(state.get_parameter(3), default_parameter(3));
        state.set_parameter(4, f32::INFINITY);
        assert_eq!(state.get_parameter(4), default_parameter(4));
    }

    #[test]
    fn state_blob_round_trips_parameters() {
        let values = [
            (0usize, 1.0f32),
            (1, 120.0),
            (2, BAND_HIGH_SHELF),
            (3, 4_000.0),
            (4, -6.0),
            (5, 2.0),
            (ID_LPF_ENABLED, 1.0),
            (ID_LPF_FREQ, 9_000.0),
        ];
        let state = eq(&values);
        let mut blob = [0u8; BLOB_LEN];
        let written = unsafe { state.save_state(blob.as_mut_ptr(), blob.len()) };
        assert_eq!(written, BLOB_LEN);

        let restored = ParametricEqState::new(SR);
        assert!(unsafe { restored.restore_state(blob.as_ptr(), blob.len()) });
        for id in 0..PARAM_COUNT {
            assert_eq!(
                restored.get_parameter(id),
                state.get_parameter(id),
                "id {id}"
            );
        }
    }

    #[test]
    fn state_blob_rejects_foreign_or_truncated_input() {
        let state = ParametricEqState::new(SR);
        let mut blob = [0u8; BLOB_LEN];
        let written = unsafe { state.save_state(blob.as_mut_ptr(), blob.len()) };
        assert_eq!(written, BLOB_LEN);
        blob[0] = b'X';
        assert!(!unsafe { state.restore_state(blob.as_ptr(), blob.len()) });
        assert!(!unsafe { state.restore_state(blob.as_ptr(), blob.len() - 1) });
        assert!(!unsafe { state.restore_state(std::ptr::null(), blob.len()) });
    }

    #[test]
    fn rapid_parameter_moves_stay_finite_and_bounded() {
        // Slam the master gain of band 1 every block while a sine runs; the
        // glide must keep every sample inside a sane envelope, with no NaN or
        // runaway that would later clip a mix.
        let state = ParametricEqState::new(SR);
        apply(&state, &[(2, BAND_PEAK), (3, 500.0), (4, 24.0), (5, 0.7)]);
        let frames = BLOCK as usize * 16;
        let mut rig = Rig::filled(&sine(500.0, SR, frames, 0.3));
        for block in 0..16 {
            if block % 2 == 1 {
                state.set_parameter(4, -24.0);
            } else {
                state.set_parameter(4, 24.0);
            }
            let start = block * BLOCK as usize;
            rig.pointers[0] = rig.left[start..start + BLOCK as usize].as_mut_ptr();
            rig.pointers[1] = rig.right[start..start + BLOCK as usize].as_mut_ptr();
            state.process(rig.pointers.as_mut_ptr(), 2, BLOCK);
        }
        for sample in rig.left.iter().chain(rig.right.iter()) {
            assert!(sample.is_finite(), "non-finite sample in output");
            assert!(sample.abs() <= 8.0, "runaway sample {sample}");
        }
    }

    #[test]
    fn reset_clears_filter_memory() {
        let state = eq(&[(2, BAND_PEAK), (3, 1_000.0), (4, 12.0), (5, 8.0)]);
        let mut warm = Rig::empty(4_096);
        for frame in warm.left.iter_mut() {
            *frame = 0.5;
        }
        warm.pointers[0] = warm.left.as_mut_ptr();
        warm.pointers[1] = warm.right.as_mut_ptr();
        state.process(warm.pointers.as_mut_ptr(), 2, 4_096);
        state.reset();
        let mut rig = Rig::empty(64);
        rig.run(&state);
        assert!(rig.left.iter().all(|s| s.abs() < 1.0e-6));
    }

    #[test]
    fn mono_blocks_process_the_single_channel() {
        let state = eq(&[(2, BAND_PEAK), (3, 1_000.0), (4, 12.0), (5, 1.0)]);
        let input = sine(1_000.0, SR, 8_192, 0.4);
        let mut mono = input.clone();
        let mut pointers = [mono.as_mut_ptr(), std::ptr::null_mut()];
        for chunk_start in (0..mono.len()).step_by(BLOCK as usize) {
            let end = (chunk_start + BLOCK as usize).min(mono.len());
            pointers[0] = mono[chunk_start..end].as_mut_ptr();
            state.process(pointers.as_mut_ptr(), 1, (end - chunk_start) as u32);
        }
        let gain = measure_gain_db(&mono[mono.len() - 2_048..], 0.4 / 2.0_f32.sqrt());
        assert!((gain - 12.0).abs() < 0.6, "measured {gain} dB");
    }

    #[test]
    fn response_tracks_the_sample_rate() {
        for sr in [44_100.0f64, 96_000.0] {
            let state = ParametricEqState::new(sr);
            apply(&state, &[(2, BAND_PEAK), (3, 1_000.0), (4, 12.0), (5, 1.0)]);
            let input = sine(1_000.0, sr, 24_000, 0.4);
            let mut rig = Rig::filled(&input);
            rig.run(&state);
            let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
            assert!((gain - 12.0).abs() < 0.8, "sr {sr}: measured {gain} dB");
        }
    }

    #[test]
    fn unsupported_rates_fall_back_at_construction_and_prepare() {
        for rejected in [
            0.0,
            -1.0,
            100.0,
            1_000.0,
            7_999.9,
            384_000.1,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let state = ParametricEqState::new(rejected);
            assert_eq!(
                state.runtime().sample_rate,
                48_000.0,
                "{rejected} must fall back at construction"
            );
            state.prepare(rejected);
            assert_eq!(
                state.runtime().sample_rate,
                48_000.0,
                "{rejected} must fall back at prepare"
            );
        }
        for accepted in [8_000.0, 48_000.0, 384_000.0] {
            let state = ParametricEqState::new(accepted);
            assert_eq!(
                state.runtime().sample_rate,
                accepted as f32,
                "{accepted} must be kept at construction"
            );
            state.prepare(accepted);
            assert_eq!(
                state.runtime().sample_rate,
                accepted as f32,
                "{accepted} must be kept at prepare"
            );
        }
    }

    #[test]
    fn analytic_response_refuses_unsupported_rates() {
        let mut raw = [0.0_f32; PARAM_COUNT];
        for (id, value) in raw.iter_mut().enumerate() {
            *value = default_parameter(id);
        }
        raw[ID_BAND_BASE] = BAND_PEAK;
        raw[ID_BAND_BASE + 1] = 40.0;
        raw[ID_BAND_BASE + 2] = 12.0;
        raw[ID_BAND_BASE + 3] = 1.0;
        let mut normalized = [0.0_f32; PARAM_COUNT];
        for (id, value) in raw.iter().enumerate() {
            normalized[id] = to_normalized_parameter(id, *value).unwrap_or(0.0);
        }
        // A 40 Hz peak reads ~12 dB at its center wherever it can be
        // evaluated, so a flat 0.0 here can only be the refusal fallback.
        for rejected in [100.0, 1_000.0, 384_000.1, f64::NAN] {
            assert_eq!(
                magnitude_response_db(rejected, &normalized, 40.0),
                0.0,
                "{rejected} must refuse"
            );
        }
        for accepted in [8_000.0, 384_000.0] {
            let gain = magnitude_response_db(accepted, &normalized, 40.0);
            assert!(gain > 6.0, "{accepted} must evaluate the peak: {gain} dB");
        }
    }
}

#[cfg(test)]
mod response_tests {
    use super::*;

    const SR: f64 = 48_000.0;

    /// The analytic response must agree with what the DSP actually renders
    /// to audio: a 12 dB peak at 1 kHz measured from rendered samples.
    #[test]
    fn analytic_response_matches_the_rendered_gain() {
        let mut params = [0.0_f32; PARAM_COUNT];
        for (id, value) in params.iter_mut().enumerate() {
            *value = to_normalized_parameter(id, default_parameter(id)).unwrap_or(0.0);
        }
        // The DSP state speaks raw units; the response API speaks normalized.
        let mut raw = [0.0_f32; PARAM_COUNT];
        for (id, value) in raw.iter_mut().enumerate() {
            *value = default_parameter(id);
        }
        raw[ID_BAND_BASE] = BAND_PEAK;
        raw[ID_BAND_BASE + 1] = 1_000.0;
        raw[ID_BAND_BASE + 2] = 12.0;
        raw[ID_BAND_BASE + 3] = 1.0;
        let mut normalized = [0.0_f32; PARAM_COUNT];
        for (id, value) in raw.iter().enumerate() {
            normalized[id] = to_normalized_parameter(id, *value).unwrap_or(0.0);
        }
        let analytic = magnitude_response_db(SR, &normalized, 1_000.0);
        let state = ParametricEqState::new(SR);
        for (id, value) in raw.iter().enumerate() {
            state.set_parameter(id, *value);
        }
        let input = sine(1_000.0, SR, 16_384, 0.4);
        let mut rig = RenderRig::filled(&input, state);
        rig.run();
        let measured = rig.measured_gain_db(0.4 / 2.0_f32.sqrt());
        eprintln!("[eq-response] analytic={analytic:.3} measured={measured:.3}");
        assert!(
            (analytic - measured).abs() < 0.6,
            "analytic {analytic:.3} dB vs rendered {measured:.3} dB"
        );
        assert!((analytic - 12.0).abs() < 0.4, "peak must land at 12 dB");
    }

    /// A flat default snapshot must read as flat at every frequency.
    #[test]
    fn default_snapshot_is_flat_at_every_frequency() {
        let params = default_params();
        for frequency in [40.0, 200.0, 1_000.0, 8_000.0, 16_000.0] {
            let gain = magnitude_response_db(SR, &params, frequency);
            assert!(gain.abs() < 0.05, "{frequency} Hz reads {gain:.4} dB");
        }
    }

    fn default_params() -> [f32; PARAM_COUNT] {
        let mut params = [0.0_f32; PARAM_COUNT];
        for (id, value) in params.iter_mut().enumerate() {
            *value = to_normalized_parameter(id, default_parameter(id)).unwrap_or(0.0);
        }
        params
    }

    // --- self-contained render harness (independent of mod tests) ---

    const RENDER_SR: f64 = 48_000.0;
    const BLOCK: usize = 256;

    fn sine(freq: f64, sr: f64, frames: usize, amplitude: f32) -> Vec<f32> {
        (0..frames)
            .map(|n| amplitude * (2.0 * std::f64::consts::PI * freq * n as f64 / sr).sin() as f32)
            .collect()
    }

    struct RenderRig {
        left: Vec<f32>,
        state: ParametricEqState,
    }

    impl RenderRig {
        fn filled(input: &[f32], state: ParametricEqState) -> Self {
            Self {
                left: input.to_vec(),
                state,
            }
        }

        fn run(&mut self) {
            let frames = self.left.len();
            let mut offset = 0;
            while offset < frames {
                let end = (offset + BLOCK).min(frames);
                let mut pointers = [self.left[offset..end].as_mut_ptr()];
                self.state
                    .process(pointers.as_mut_ptr(), 1, (end - offset) as u32);
                offset = end;
            }
        }

        fn measured_gain_db(&self, input_rms: f32) -> f32 {
            let tail = &self.left[self.left.len() - 4_096..];
            let sum: f32 = tail.iter().map(|s| s * s).sum();
            let rms = (sum / tail.len() as f32).sqrt();
            20.0 * (rms / input_rms).log10()
        }
    }
}
