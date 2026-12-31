
    #[test]
    fn processing_chain_normalize_loudness_hits_target_and_undoes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-loudness");
        let frames: u32 = 30_000;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            let sine = (frame as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin();
            (sine * 0.25 * 32_767.0) as i16
        });
        let before = read_region_samples(&core, track, region, frames);
        let measured_before =
            crate::export::integrated_lufs_for_export(&before, 1, 48_000).expect("initial loudness");
        assert!(measured_before.is_finite() && measured_before > -40.0);

        assert!(core.append_region_processing(track, region, 1, "normalize_loudness", -20.0, true));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic {diagnostic}");
        assert_eq!(diagnostic["applied"], 1);
        let after = read_region_samples(&core, track, region, frames);
        assert!(after.iter().all(|sample| sample.is_finite()));
        let measured_after =
            crate::export::integrated_lufs_for_export(&after, 1, 48_000).expect("final loudness");
        assert!(
            (measured_after - (-20.0)).abs() < 1.0,
            "before {measured_before:.2} LUFS, after {measured_after:.2} LUFS"
        );
        core.undo();
        assert_eq!(read_region_samples(&core, track, region, frames), before);

        // Out-of-range target is refused before touching the audio.
        assert!(core.clear_region_processing(track, region));
        let kept = read_region_samples(&core, track, region, frames);
        assert!(core.append_region_processing(track, region, 2, "normalize_loudness", 5.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_lufs_target");
        assert_eq!(read_region_samples(&core, track, region, frames), kept);
        let _ = std::fs::remove_dir_all(&directory);
    }
