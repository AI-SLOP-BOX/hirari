
    #[test]
    fn processing_step_parameters_adjust_by_operation_step_and_clamp() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-step-param");
        let frames: u32 = 1_024;
        let stereo_wav = directory.join("stereo.wav");
        let mut samples = Vec::with_capacity(frames as usize * 2);
        for _ in 0..frames {
            samples.push(0.4f32);
            samples.push(-0.2f32);
        }
        assert!(crate::export::write_wav_pcm16(&stereo_wav, &samples, 48_000, 2).is_ok());
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert!(core.add_region(track, &stereo_wav.to_string_lossy(), 0.0));
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let region = layout
            .as_array()
            .and_then(|tracks| {
                tracks
                    .iter()
                    .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
            })
            .and_then(|entry| entry["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|entry| entry["id"].as_u64())
            .expect("region id") as u32;
        let read_param = |core: &HirariCore, step_id: u32| -> Option<f64> {
            let history: serde_json::Value = serde_json::from_str(
                &core.region_processing_history_json(track, region),
            )
            .expect("history JSON");
            history["steps"]
                .as_array()
                .and_then(|steps| {
                    steps
                        .iter()
                        .find(|step| step["id"].as_u64() == Some(u64::from(step_id)))
                })
                .and_then(|step| step["parameter"].as_f64())
        };
        assert!(core.append_region_processing(track, region, 1, "time_stretch", 1.5, true));
        assert!(core.append_region_processing(track, region, 2, "pitch_shift", 12.0, true));
        assert!(core.append_region_processing(track, region, 3, "gain", -6.0, true));
        assert!(core.append_region_processing(track, region, 4, "reverse", 0.0, true));
        assert!(core.append_region_processing(track, region, 5, "stereo_width", 1.0, true));
        assert!(core.append_region_processing(track, region, 6, "time_stretch", 3.98, true));

        assert!(core.adjust_region_processing_step_parameter(track, region, 1, 1));
        assert!((read_param(&core, 1).unwrap() - 1.55).abs() < 1.0e-4);
        assert!(core.adjust_region_processing_step_parameter(track, region, 1, -1));
        assert!((read_param(&core, 1).unwrap() - 1.5).abs() < 1.0e-4);
        assert!(core.adjust_region_processing_step_parameter(track, region, 2, 1));
        assert!((read_param(&core, 2).unwrap() - 13.0).abs() < 1.0e-4);
        assert!(core.adjust_region_processing_step_parameter(track, region, 3, 1));
        assert!((read_param(&core, 3).unwrap() + 5.0).abs() < 1.0e-4);
        assert!(core.adjust_region_processing_step_parameter(track, region, 5, 1));
        assert!((read_param(&core, 5).unwrap() - 1.1).abs() < 1.0e-4);
        // Parameterless operations and invalid directions refuse.
        assert!(!core.adjust_region_processing_step_parameter(track, region, 4, 1));
        assert!(!core.adjust_region_processing_step_parameter(track, region, 1, 0));
        assert!(!core.adjust_region_processing_step_parameter(track, region, 99, 1));
        assert!(!core.adjust_region_processing_step_parameter(0, region, 1, 1));
        // Clamping to 4.0 succeeds once, then refuses at the boundary.
        assert!(core.adjust_region_processing_step_parameter(track, region, 6, 1));
        assert!((read_param(&core, 6).unwrap() - 4.0).abs() < 1.0e-4);
        assert!(!core.adjust_region_processing_step_parameter(track, region, 6, 1));
        assert!((read_param(&core, 6).unwrap() - 4.0).abs() < 1.0e-4);
        let _ = std::fs::remove_dir_all(&directory);
    }
