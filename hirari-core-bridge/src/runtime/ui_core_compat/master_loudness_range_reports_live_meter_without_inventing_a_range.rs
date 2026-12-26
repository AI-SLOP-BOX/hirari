

#[cfg(test)]
mod loudness_range_diagnostic_tests {
    use super::*;

    #[test]
    fn master_loudness_range_reports_live_meter_without_inventing_a_range() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        let response: serde_json::Value =
            serde_json::from_str(&core.master_loudness_range_json()).unwrap();
        assert_eq!(response["ok"], true, "response: {response}");
        // No audio has reached the live meter yet, so its LRA ring is
        // empty: the field stays present-but-null instead of
        // fabricating a number the UI would present as real.
        assert!(response["loudness_range_lu"].is_null(), "response: {response}");
        assert_eq!(response["source"], "master_meter_insufficient_history");
        assert!(response["integrated_lufs"].as_f64().is_some());
        assert!(response["short_term_lufs"].as_f64().is_some());
        // Cumulative peak publishes the engine's no-programme floor
        // before any audio (present, not absent/null).
        assert_eq!(response["cumulative_true_peak_dbtp"], -100.0, "response: {response}");
        // Generation publishes alongside the readings even before
        // any audio: the live meter exists, so it is a number, not
        // absent/null.
        assert!(response["generation"].as_u64().is_some(), "response: {response}");
    }

    #[test]
    fn master_loudness_range_publishes_after_audio_reaches_the_live_meter() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        // Feed the engine's own master meter through the same process
        // entry the audio callback uses (engine_block finish_block),
        // loud / quiet / loud: enough 400ms windows for the getter's
        // minimum, spanning ~8 LU of level change.
        let engine = core.engine_opt().unwrap();
        let meter_state = crate::get_unified_engine(engine).meter_state() as *mut std::ffi::c_void;
        assert!(!meter_state.is_null());
        for amplitude in [0.5f32, 0.2, 0.5] {
            let samples: Vec<f32> = (0..96_000)
                .map(|i| {
                    amplitude
                        * ((2.0 * std::f32::consts::PI * 1_000.0 * i as f32) / 48_000.0).sin()
                })
                .collect();
            for chunk in samples.chunks(512) {
                unsafe {
                    crate::master_meter::hirari_master_meter_process(
                        meter_state,
                        chunk.as_ptr(),
                        chunk.as_ptr(),
                        chunk.len(),
                    );
                }
            }
        }
        let response: serde_json::Value =
            serde_json::from_str(&core.master_loudness_range_json()).unwrap();
        assert_eq!(response["ok"], true, "response: {response}");
        assert_eq!(response["source"], "master_meter_live_lra_ring", "response: {response}");
        let range = response["loudness_range_lu"]
            .as_f64()
            .unwrap_or_else(|| panic!("expected a numeric range: {response}"));
        assert!((4.0..12.0).contains(&range), "response: {response}");
        // Cumulative true peak: analysis stats[3] over the fed
        // programme. The loudest SAMPLES are the 0.5-amplitude sine
        // peaks (20*log10(0.5) ~= -6.0206), but stats[3] is the
        // FIR-oversampled true peak, which reads higher (-5.9014:
        // ~+0.12 dB of FIR ripple at 1 kHz).
        let peak = response["cumulative_true_peak_dbtp"]
            .as_f64()
            .unwrap_or_else(|| panic!("expected a numeric cumulative peak: {response}"));
        assert!(
            peak > -6.0 && (peak - (-5.901_4)).abs() < 0.02,
            "response: {response}"
        );
        // The cumulative peak never decays: feeding silence (which
        // decays the polled per-block true peaks ×0.999/block)
        // leaves it unchanged, unlike the preset's old polled peak.
        let silence: Vec<f32> = vec![0.0; 96_000];
        for chunk in silence.chunks(512) {
            unsafe {
                crate::master_meter::hirari_master_meter_process(
                    meter_state,
                    chunk.as_ptr(),
                    chunk.as_ptr(),
                    chunk.len(),
                );
            }
        }
        let after_silence: serde_json::Value =
            serde_json::from_str(&core.master_loudness_range_json()).unwrap();
        let peak_after = after_silence["cumulative_true_peak_dbtp"]
            .as_f64()
            .unwrap_or_else(|| panic!("expected a numeric cumulative peak: {after_silence}"));
        assert!(
            (peak_after - peak).abs() < 1e-6,
            "cumulative peak must not decay on silence: {peak} -> {peak_after}"
        );
    }

    #[test]
    fn master_loudness_range_generation_advances_once_per_reset_and_prepare() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        let engine = core.engine_opt().unwrap();
        let meter_state =
            crate::get_unified_engine(engine).meter_state() as *mut std::ffi::c_void;
        assert!(!meter_state.is_null());

        let published_generation = |core: &HirariCore| -> u64 {
            let response: serde_json::Value =
                serde_json::from_str(&core.master_loudness_range_json()).unwrap();
            assert_eq!(response["ok"], true, "response: {response}");
            response["generation"]
                .as_u64()
                .unwrap_or_else(|| panic!("expected a numeric generation: {response}"))
        };

        // The JSON publishes the core accessor's value verbatim, so
        // the diagnostic and the epoch stamp cannot disagree.
        let initial = published_generation(&core);
        assert_eq!(
            Some(initial),
            unsafe { crate::master_meter::hirari_master_meter_generation_value(meter_state) },
            "published generation must match the meter accessor"
        );

        // Processing audio never bumps the generation: readings keep
        // accumulating in the same epoch.
        let silence = vec![0.0f32; 512];
        unsafe {
            crate::master_meter::hirari_master_meter_process(
                meter_state,
                silence.as_ptr(),
                silence.as_ptr(),
                silence.len(),
            );
        }
        assert_eq!(published_generation(&core), initial, "processing must not bump");

        // Every reset starts a new cumulative-readings epoch.
        unsafe { crate::master_meter::hirari_master_meter_reset(meter_state) };
        assert_eq!(published_generation(&core), initial + 1, "one reset, one bump");

        // Prepare routes through reset, so it bumps exactly once
        // per prepare — never twice.
        unsafe { crate::master_meter::hirari_master_meter_prepare(meter_state, 48_000.0) };
        assert_eq!(
            published_generation(&core),
            initial + 2,
            "one prepare, exactly one bump"
        );
        assert_eq!(
            Some(initial + 2),
            unsafe { crate::master_meter::hirari_master_meter_generation_value(meter_state) },
            "published generation must match the meter accessor"
        );
    }
}

#[cfg(test)]
mod manual_mtc_drop_frame_tests {
    use super::*;

    #[test]
    fn manual_mtc_drop_frame_position_uses_effective_2997_rate() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        let sample_rate = core.get_sample_rate();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        core.set_playhead(777);
        // 00:01:00;02 drop-frame: nominal 30-based index 1802 minus
        // the 2 dropped labels at the minute boundary = 1800
        // continuous frames, played at 30000/1001 fps.
        let timecode = crate::sync_transport::Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 2,
            fps: 29,
        };
        assert_eq!(timecode.frame_index(), 1_800);
        assert!((timecode.effective_frame_rate() - 30_000.0 / 1_001.0).abs() < 1e-12);
        let response: serde_json::Value =
            serde_json::from_str(&core.external_sync_mtc_json(0, 1, 0, 2, 29)).unwrap();
        assert_eq!(response["ok"], true, "response: {response}");
        // Hand-computed: 1800 frames at 29.97 = ~60.06s of samples.
        // Dividing by the nominal 29 instead (the P2#4 bug) lands
        // ~3.3% late — over a thousand samples apart at any rate
        // this engine runs, so the two expectations cannot blur.
        let expected = (1_800.0 * sample_rate / (30_000.0 / 1_001.0)).round();
        let nominal_29 = (1_800.0 * sample_rate / 29.0).round();
        assert!(
            (expected - nominal_29).abs() > 1_000.0,
            "fixture rates must separate the expectations: {expected} vs {nominal_29}"
        );
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "playhead {} expected ~{expected} (29.97 DF-corrected)",
            core.get_playhead()
        );
    }
}
