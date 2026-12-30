
    #[test]
    fn processing_chain_mono_sum_and_stereo_width_ops() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-mono-width");
        let frames: u32 = 1_024;
        let stereo_wav = directory.join("stereo.wav");
        let mut samples = Vec::with_capacity(frames as usize * 2);
        for _ in 0..frames {
            samples.push(0.5f32);
            samples.push(-0.25f32);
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
            .expect("stereo region id") as u32;
        let read_stereo = |core: &HirariCore| -> Vec<f32> {
            let response = core.ara2_read_region_audio_json(track, region, 0, frames, 2);
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("stereo read response");
            value["samples"]
                .as_array()
                .expect("stereo samples")
                .iter()
                .map(|sample| sample.as_f64().unwrap_or(f64::NAN) as f32)
                .collect()
        };
        let before = read_stereo(&core);
        assert!((before[0] - 0.5).abs() < 1.0e-3);
        assert!((before[1] + 0.25).abs() < 1.0e-3);

        assert!(core.append_region_processing(track, region, 1, "mono", 0.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let mono = read_stereo(&core);
        assert!((mono[0] - 0.125).abs() < 1.0e-3, "mono left {}", mono[0]);
        assert!((mono[1] - 0.125).abs() < 1.0e-3, "mono right {}", mono[1]);
        core.undo();
        let restored = read_stereo(&core);
        for (a, b) in before.iter().zip(&restored) {
            assert!((*a - *b).abs() < 1.0e-4);
        }

        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(track, region, 2, "stereo_width", 0.5, true));
        assert!(core.apply_region_processing_chain(track, region));
        let narrowed = read_stereo(&core);
        assert!((narrowed[0] - 0.3125).abs() < 1.0e-3, "width left {}", narrowed[0]);
        assert!((narrowed[1] + 0.0625).abs() < 1.0e-3, "width right {}", narrowed[1]);
        core.undo();
        let restored = read_stereo(&core);
        for (a, b) in before.iter().zip(&restored) {
            assert!((*a - *b).abs() < 1.0e-4);
        }

        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(track, region, 3, "stereo_width", 0.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let collapsed = read_stereo(&core);
        assert!((collapsed[0] - 0.125).abs() < 1.0e-3);
        assert!((collapsed[1] - 0.125).abs() < 1.0e-3);
        core.undo();
        assert!(core.clear_region_processing(track, region));
        let kept = read_stereo(&core);
        assert!(core.append_region_processing(track, region, 4, "stereo_width", 1.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let unchanged = read_stereo(&core);
        for (a, b) in kept.iter().zip(&unchanged) {
            assert!((*a - *b).abs() < 1.0e-5);
        }

        assert!(core.append_region_processing(track, region, 5, "stereo_width", 3.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_stereo_width");
        let after_refusal = read_stereo(&core);
        for (a, b) in kept.iter().zip(&after_refusal) {
            assert!((*a - *b).abs() < 1.0e-5);
        }
        let _ = std::fs::remove_dir_all(&directory);
    }
