
    #[test]
    fn processing_chain_time_stretch_resizes_region_and_preserves_pitch() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-stretch");
        let frames: u32 = 30_000;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            let sine = (frame as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin();
            (sine * 0.5 * 32_767.0) as i16
        });
        let region_len = |core: &HirariCore| -> u64 {
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            layout
                .as_array()
                .and_then(|tracks| {
                    tracks.iter().find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
                })
                .and_then(|entry| entry["regions"].as_array())
                .and_then(|regions| {
                    regions
                        .iter()
                        .find(|entry| entry["id"].as_u64() == Some(u64::from(region)))
                })
                .and_then(|entry| entry.get("len").or_else(|| entry.get("length")))
                .and_then(serde_json::Value::as_u64)
                .expect("region length must be present")
        };
        let frequency_of = |samples: &[f32]| -> f32 {
            let mut previous = 0.0f32;
            let mut crossings = 0u32;
            for sample in samples {
                if previous <= 0.0 && *sample > 0.0 {
                    crossings += 1;
                }
                previous = *sample;
            }
            crossings as f32 * 48_000.0 / samples.len() as f32
        };
        let before = read_region_samples(&core, track, region, frames);
        assert_eq!(region_len(&core), u64::from(frames));

        // 1.5x: the region grows to 45,000 frames at the same 440 Hz.
        assert!(core.append_region_processing(track, region, 1, "time_stretch", 1.5, true));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true, "diagnostic {diagnostic}");
        assert_eq!(diagnostic["applied"], 1);
        let stretched_frames = region_len(&core) as u32;
        assert!(
            (stretched_frames as i64 - 45_000).abs() <= 2,
            "stretched length {stretched_frames}"
        );
        let stretched = read_region_samples(&core, track, region, stretched_frames);
        assert!(stretched.iter().all(|sample| sample.is_finite()));
        assert!(peak(&stretched) > 0.2, "stretched sine must carry signal");
        let stretched_hz = frequency_of(&stretched);
        assert!(
            (stretched_hz - 440.0).abs() < 12.0,
            "stretched pitch {stretched_hz} Hz"
        );

        // Undo restores the original samples and length.
        core.undo();
        assert_eq!(region_len(&core), u64::from(frames));
        let restored = read_region_samples(&core, track, region, frames);
        assert_eq!(restored, before);

        // 0.5x: halving the duration keeps the pitch too.
        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(track, region, 2, "time_stretch", 0.5, true));
        assert!(core.apply_region_processing_chain(track, region));
        let halved_frames = region_len(&core) as u32;
        assert!(
            (halved_frames as i64 - 15_000).abs() <= 2,
            "halved length {halved_frames}"
        );
        let halved = read_region_samples(&core, track, region, halved_frames);
        assert!(halved.iter().all(|sample| sample.is_finite()));
        assert!(peak(&halved) > 0.2, "halved sine must carry signal");
        let halved_hz = frequency_of(&halved);
        assert!((halved_hz - 440.0).abs() < 15.0, "halved pitch {halved_hz} Hz");

        // Out-of-range ratio is refused before the audio is touched.
        let kept = read_region_samples(&core, track, region, halved_frames);
        assert!(core.append_region_processing(track, region, 3, "time_stretch", 5.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_time_stretch_ratio");
        assert_eq!(read_region_samples(&core, track, region, halved_frames), kept);

        let _ = std::fs::remove_dir_all(&directory);
    }
