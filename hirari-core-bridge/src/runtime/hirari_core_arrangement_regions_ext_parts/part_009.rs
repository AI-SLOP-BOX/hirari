
    use super::*;

    /// Writes a mono PCM16 WAV whose samples come from `sample`.
    fn write_process_fixture_wav(path: &std::path::Path, frames: u32, sample: impl Fn(u32) -> i16) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for frame in 0..frames {
            wav.extend_from_slice(&sample(frame).to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn fixture_directory(test: &str) -> std::path::PathBuf {
        let unique = format!(
            "hirari-region-process-{test}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let directory = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        directory
    }

    /// Seeds one mono region from `sample` at 48 kHz and returns its
    /// (track, region) ids.
    fn seed_region(
        core: &HirariCore,
        directory: &std::path::Path,
        frames: u32,
        sample: impl Fn(u32) -> i16,
    ) -> (u32, u32) {
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = directory.join("seed.wav");
        write_process_fixture_wav(&wav, frames, sample);
        assert!(
            core.add_region(track, wav.to_str().expect("wav path"), 0.0),
            "seed region import must succeed"
        );
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let region_id = layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
            .and_then(|entry| entry["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|region| region["id"].as_u64())
            .expect("seeded region must appear in layout") as u32;
        (track, region_id)
    }

    fn read_region_samples(core: &HirariCore, track: u32, region: u32, frames: u32) -> Vec<f32> {
        let response = core.ara2_read_region_audio_json(track, region, 0, frames, 1);
        let value: serde_json::Value = serde_json::from_str(&response).expect("ara2 read response");
        value["samples"]
            .as_array()
            .expect("ara2 samples must be an array")
            .iter()
            .map(|sample| sample.as_f64().unwrap_or(f64::NAN) as f32)
            .collect()
    }

    fn peak(samples: &[f32]) -> f32 {
        samples
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
    }

    fn mean(samples: &[f32]) -> f64 {
        if samples.is_empty() {
            return 0.0;
        }
        samples.iter().map(|sample| f64::from(*sample)).sum::<f64>() / samples.len() as f64
    }

    #[test]
    fn normalize_region_peak_scales_to_unity_and_undoes_in_one_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("normalize");
        // Alternating +0.25 / -0.25 (8192/32768), peak 0.25.
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        let before = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before.len(), 4_800);
        assert!((peak(&before) - 0.25).abs() < 0.01, "seed peak {before:?}");

        assert!(core.normalize_region_peak(track, region));
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after.len(), 4_800);
        assert!(
            (peak(&after) - 1.0).abs() < 0.01,
            "normalized peak must be ~1.0, got {}",
            peak(&after)
        );

        // One undo restores the original samples in place (same region).
        core.undo();
        let undone = read_region_samples(&core, track, region, 4_800);
        assert_eq!(undone.len(), 4_800);
        assert!(
            (peak(&undone) - 0.25).abs() < 0.01,
            "undo must restore the original peak, got {}",
            peak(&undone)
        );

        // The diagnostic twin reports the measured peak and gain on a
        // fresh application of the same op.
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.normalize_region_peak_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "normalize_region_peak");
        assert_eq!(diagnostic["track_id"], track as u64);
        assert_eq!(diagnostic["region_id"], region as u64);
        let peak_before = diagnostic["peak_before"].as_f64().expect("peak_before");
        let gain = diagnostic["gain_applied"].as_f64().expect("gain_applied");
        assert!(
            (peak_before - 0.25).abs() < 0.01,
            "peak_before {peak_before}"
        );
        assert!((gain - 4.0).abs() < 0.1, "gain_applied {gain}");
        assert_eq!(diagnostic["changed"], true);
        let renormalized = read_region_samples(&core, track, region, 4_800);
        assert!(
            (peak(&renormalized) - 1.0).abs() < 0.01,
            "diagnostic application must normalize too"
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn remove_region_dc_subtracts_the_per_channel_mean() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dc");
        // Constant +0.25: pure DC offset, mean == peak == 0.25.
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8192);
        assert!((mean(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01);

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.remove_region_dc_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "remove_region_dc");
        assert_eq!(diagnostic["changed"], true);
        let removed = diagnostic["dc_removed"]
            .as_array()
            .expect("dc_removed must be an array");
        assert_eq!(removed.len(), 1);
        assert!(
            (removed[0].as_f64().expect("dc value") - 0.25).abs() < 0.01,
            "dc_removed must report the subtracted mean"
        );

        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after.len(), 4_800);
        assert!(
            mean(&after).abs() < 0.002,
            "mean after DC removal must be ~0, got {}",
            mean(&after)
        );
        assert!(
            peak(&after) < 0.002,
            "constant-offset removal must leave silence, got peak {}",
            peak(&after)
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn remove_region_dc_is_noop_true_when_dc_is_negligible() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dc-noop");
        // Alternating ±0.25 has exactly zero mean.
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        let before = read_region_samples(&core, track, region, 4_800);

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.remove_region_dc_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["changed"], false);
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before, after, "no-op DC removal must not touch samples");

        // The boolean twin agrees (still a no-op success).
        assert!(core.remove_region_dc(track, region));

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn normalize_region_peak_refuses_silence_with_region_silent_code() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("silent");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 0);

        assert!(!core.normalize_region_peak(track, region));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.normalize_region_peak_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "region_silent");

        // Unknown ids refuse as no_region before any audio is read.
        assert!(!core.normalize_region_peak(0, 0));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.normalize_region_peak_diagnostic_json(0, 0))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "no_region");

        // DC removal on the same silent region is the documented
        // no-op success, in contrast to the normalize refusal.
        assert!(core.remove_region_dc(track, region));

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn normalize_and_remove_dc_refuse_locked_region_with_code() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("locked");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8192);
        assert!(core.set_region_locked(track, region, true));
        let before = read_region_samples(&core, track, region, 4_800);

        assert!(!core.normalize_region_peak(track, region));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.normalize_region_peak_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        assert!(!core.remove_region_dc(track, region));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.remove_region_dc_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before, after, "locked refusal must not touch samples");

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn apply_region_gain_db_doubles_at_plus_6db_and_undoes_in_one_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("gain");
        // Alternating +0.25 / -0.25 (8192/32768), peak 0.25.
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        assert!((peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01);

        // +6.0206 dB is a linear factor of (just over) 2.
        assert!(core.apply_region_gain_db(track, region, 6.0206));
        let after = read_region_samples(&core, track, region, 4_800);
        assert!(
            (peak(&after) - 0.5).abs() < 0.005,
            "gain +6.0206 dB must roughly double the peak, got {}",
            peak(&after)
        );
        // Each sample is the original times the exact factor (no
        // clamping/limiting on the way).
        let factor = 10f64.powf(6.0206 / 20.0) as f32;
        assert!(
            (after[0] - 0.25 * factor).abs() < 0.005,
            "gained sample must be original * 10^(dB/20), got {}",
            after[0]
        );

        // One undo restores the original samples in place.
        core.undo();
        assert!(
            (peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01,
            "undo must restore the original peak"
        );

        // 0 dB gain is the documented no-op success.
        assert!(core.apply_region_gain_db(track, region, 0.0));
        assert!(
            (peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01,
            "0 dB gain must not change samples"
        );

        // The diagnostic twin reports the parameter and linear factor
        // on a fresh application of the same op.
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.apply_region_gain_db_diagnostic_json(track, region, 6.0206))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "apply_region_gain_db");
        assert_eq!(diagnostic["track_id"], track as u64);
        assert_eq!(diagnostic["region_id"], region as u64);
        assert!(
            (diagnostic["gain_db"].as_f64().expect("gain_db") - 6.0206).abs() < 1.0e-9,
            "gain_db must echo the parameter"
        );
        assert!(
            (diagnostic["gain_applied"].as_f64().expect("gain_applied") - 2.0).abs() < 0.01,
            "gain_applied must be the linear factor ~2"
        );
        assert!(
            (diagnostic["peak_before"].as_f64().expect("peak_before") - 0.25).abs() < 0.01,
            "peak_before must report the pre-gain peak"
        );
        assert_eq!(diagnostic["changed"], true);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn silence_region_zeroes_the_span_and_undoes_in_one_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("silence-op");
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        assert!((peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01);

        assert!(core.silence_region(track, region));
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after.len(), 4_800);
        assert!(
            peak(&after) < 0.001,
            "silence must zero every sample, got peak {}",
            peak(&after)
        );

        // One undo restores the original samples in place.
        core.undo();
        assert!(
            (peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01,
            "undo must restore the original peak"
        );

        // Diagnostic application reports the change; silencing the
        // (again) silent span is then the documented no-op success.
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.silence_region_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "silence_region");
        assert_eq!(diagnostic["changed"], true);
        assert!(
            (diagnostic["peak_before"].as_f64().expect("peak_before") - 0.25).abs() < 0.01,
            "peak_before must report the pre-silence peak"
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.silence_region_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["changed"], false);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn normalize_region_peak_to_target_dbfs_peaks_at_target_and_undoes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("normalize-to");
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        assert!((peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01);

        // -6.0206 dBFS is a peak of (just under) 0.5.
        assert!(core.normalize_region_peak_to(track, region, -6.0206));
        let after = read_region_samples(&core, track, region, 4_800);
        assert!(
            (peak(&after) - 0.5).abs() < 0.005,
            "normalize-to -6.0206 dBFS must peak at ~0.5, got {}",
            peak(&after)
        );

        // One undo restores the original samples in place.
        core.undo();
        assert!(
            (peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01,
            "undo must restore the original peak"
        );

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.normalize_region_peak_to_diagnostic_json(track, region, -6.0206),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "normalize_region_peak_to");
        assert!(
            (diagnostic["target_dbfs"].as_f64().expect("target_dbfs") + 6.0206).abs() < 1.0e-9,
            "target_dbfs must echo the parameter"
        );
        assert!(
            (diagnostic["peak_before"].as_f64().expect("peak_before") - 0.25).abs() < 0.01,
            "peak_before must report the pre-normalize peak"
        );
        assert!(
            (diagnostic["gain_applied"].as_f64().expect("gain_applied") - 2.0).abs() < 0.01,
            "gain_applied must scale 0.25 to the 0.5 target"
        );
        assert_eq!(diagnostic["changed"], true);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn new_process_ops_refuse_invalid_params_without_mutation() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("invalid-params");
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        let before = read_region_samples(&core, track, region, 4_800);

        // Gain: NaN, infinity, and absurd magnitudes refuse.
        for gain_db in [f64::NAN, f64::INFINITY, 999.0, -999.0] {
            assert!(
                !core.apply_region_gain_db(track, region, gain_db),
                "gain {gain_db} must refuse"
            );
            let diagnostic: serde_json::Value = serde_json::from_str(
                &core.apply_region_gain_db_diagnostic_json(track, region, gain_db),
            )
            .expect("diagnostic JSON");
            assert_eq!(diagnostic["ok"], false);
            assert_eq!(diagnostic["code"], "invalid_gain_db");
        }

        // Normalize-to: positive targets and non-finite params refuse.
        for target_dbfs in [3.0, f64::NAN, f64::INFINITY] {
            assert!(
                !core.normalize_region_peak_to(track, region, target_dbfs),
                "target {target_dbfs} must refuse"
            );
            let diagnostic: serde_json::Value = serde_json::from_str(
                &core.normalize_region_peak_to_diagnostic_json(track, region, target_dbfs),
            )
            .expect("diagnostic JSON");
            assert_eq!(diagnostic["ok"], false);
            assert_eq!(diagnostic["code"], "invalid_target_dbfs");
        }

        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before, after, "invalid params must not touch samples");

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn normalize_region_peak_to_refuses_silence_like_normalize() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("normalize-to-silent");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 0);

        // Same refusal as 0 dBFS normalize: there is no peak to scale.
        assert!(!core.normalize_region_peak_to(track, region, -1.0));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.normalize_region_peak_to_diagnostic_json(track, region, -1.0),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "region_silent");

        // Gain and silence on the silent span are no-op successes
        // (silence stays silence under any finite gain).
        assert!(core.apply_region_gain_db(track, region, 6.0));
        assert!(core.silence_region(track, region));
        assert!(
            peak(&read_region_samples(&core, track, region, 4_800)) < 0.001,
            "silent span must stay silent"
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn gain_silence_and_normalize_to_refuse_locked_region_with_code() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("locked-new-ops");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8192);
        assert!(core.set_region_locked(track, region, true));
        let before = read_region_samples(&core, track, region, 4_800);

        assert!(!core.apply_region_gain_db(track, region, 3.0));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.apply_region_gain_db_diagnostic_json(track, region, 3.0))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        assert!(!core.silence_region(track, region));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.silence_region_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        assert!(!core.normalize_region_peak_to(track, region, -1.0));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.normalize_region_peak_to_diagnostic_json(track, region, -1.0),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before, after, "locked refusal must not touch samples");

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_applies_enabled_steps_in_order_and_keeps_bypassed_steps() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-chain");
        // Asymmetric signal: +0.5 on the first frame, +0.125 on the last,
        // +0.25 in between, so reverse is visible.
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame == 0 {
                16_384
            } else if frame == 4_799 {
                4_096
            } else {
                8_192
            }
        });
        let before = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before.len(), 4_800);

        assert!(core.append_region_processing(track, region, 1, "gain", -6.0, true));
        assert!(core.append_region_processing(track, region, 2, "reverse", 0.0, true));
        assert!(core.append_region_processing(track, region, 3, "normalize", 0.0, false));

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "apply_region_processing_chain");
        assert_eq!(diagnostic["applied"], 2);
        assert_eq!(diagnostic["changed"], true);

        // Gain then reverse: the last frame (0.125) is scaled by the
        // -6 dB factor and lands first; the first frame (0.5) lands last.
        // The bypassed normalize must not run, so the peak stays ~0.25.
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after.len(), 4_800);
        let factor = 10f32.powf(-6.0 / 20.0);
        assert!(
            (after[0] - 0.125 * factor).abs() < 0.01,
            "first {}",
            after[0]
        );
        assert!(
            (after[4_799] - 0.5 * factor).abs() < 0.01,
            "last {}",
            after[4_799]
        );
        assert!(
            (after[2_400] - 0.25 * factor).abs() < 0.01,
            "middle {}",
            after[2_400]
        );
        assert!(
            (peak(&after) - 0.5 * factor).abs() < 0.01,
            "peak {}",
            peak(&after)
        );

        // The applied steps left the chain; the bypassed step remains.
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps array");
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0]["id"], 3);
        assert_eq!(steps[0]["operation"], "normalize");
        assert_eq!(steps[0]["enabled"], false);

        // A second apply has no enabled step and refuses before writing.
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "no_enabled_processing_steps");
        let after_refusal = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after, after_refusal);

        // Undo restores the original audio in place and brings the
        // applied steps back into the history (same undo transaction).
        core.undo();
        let undone = read_region_samples(&core, track, region, 4_800);
        assert_eq!(undone, before, "undo must restore the original samples");

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_rejects_unknown_operation_before_writing() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-unknown");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8_192);
        let before = read_region_samples(&core, track, region, 4_800);
        let depth_before = core.undo_depth();

        assert!(core.append_region_processing(track, region, 1, "gain", 3.0, true));
        assert!(core.append_region_processing(track, region, 2, "explode", 0.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "unsupported_processing_operation");

        // Nothing was written: samples and the whole history are intact.
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after, before);
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        assert_eq!(history["steps"].as_array().expect("steps").len(), 2);
        assert_eq!(core.undo_depth(), depth_before);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_step_editing_upserts_toggles_moves_and_removes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-edit");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8_192);

        assert!(!core.upsert_region_processing_step(track, region, 0, "gain", 0.0, true));
        assert!(!core.upsert_region_processing_step(track, region, 1, "", 0.0, true));
        assert!(!core.upsert_region_processing_step(track, region, 1, "gain", f32::NAN, true));
        assert!(core.upsert_region_processing_step(track, region, 1, "gain", -6.0, true));
        assert!(core.upsert_region_processing_step(track, region, 2, "normalize", -3.0, true));
        assert!(core.upsert_region_processing_step(track, region, 3, "reverse", 0.0, true));
        // Replacing an existing id updates it in place.
        assert!(core.upsert_region_processing_step(track, region, 2, "normalize", -1.0, true));

        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        let ops: Vec<&str> = history["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .map(|step| step["operation"].as_str().expect("operation"))
            .collect();
        assert_eq!(ops, vec!["gain", "normalize", "reverse"]);
        assert_eq!(history["steps"][1]["parameter"], -1.0);

        // Toggle bypasses one step; moving reorders; removing deletes.
        assert!(core.toggle_region_processing_step(track, region, 2));
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        assert_eq!(history["steps"][1]["enabled"], false);
        assert!(!core.toggle_region_processing_step(track, region, 99));

        assert!(core.move_region_processing_step(track, region, 3, -1));
        assert!(!core.move_region_processing_step(track, region, 1, -1));
        assert!(!core.move_region_processing_step(track, region, 3, 2));
        assert!(!core.move_region_processing_step(track, region, 3, 0));
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        let ids: Vec<u64> = history["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .map(|step| step["id"].as_u64().expect("id"))
            .collect();
        assert_eq!(ids, vec![1, 3, 2]);

        assert!(core.remove_region_processing_step(track, region, 1));
        assert!(!core.remove_region_processing_step(track, region, 1));
        assert!(core.remove_region_processing_step(track, region, 3));
        assert!(core.remove_region_processing_step(track, region, 2));
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        assert!(history["steps"].as_array().expect("steps").is_empty());

        // Unknown regions answer with the refusal shape.
        let missing: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(0, 0)).expect("history JSON");
        assert_eq!(missing["ok"], false);
        assert_eq!(missing["code"], "no_region");

        let _ = std::fs::remove_dir_all(&directory);
    }
