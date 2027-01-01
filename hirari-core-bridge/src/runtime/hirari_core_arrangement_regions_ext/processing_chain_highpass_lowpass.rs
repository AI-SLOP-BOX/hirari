    fn filter_rms(samples: &[f32]) -> f64 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum = samples
            .iter()
            .map(|sample| f64::from(*sample) * f64::from(*sample))
            .sum::<f64>();
        (sum / samples.len() as f64).sqrt()
    }

    #[test]
    fn processing_chain_high_pass_and_low_pass_filter_frequency_content() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-filters");
        let frames: u32 = 4_800;
        let sine_row = |frequency: f64| {
            move |frame: u32| -> i16 {
                let value =
                    (f64::from(frame) / 48_000.0 * frequency * std::f64::consts::TAU).sin()
                        * 16_000.0;
                value as i16
            }
        };

        // 200 Hz through a 1 kHz high-pass: strongly attenuated, and undo
        // restores the exact source span.
        let (track, region) = seed_region(&core, &directory, frames, sine_row(200.0));
        let before = read_region_samples(&core, track, region, frames);
        let before_rms = filter_rms(&before);
        assert!(before_rms > 0.2, "seed rms {before_rms}");
        assert!(core.append_region_processing(track, region, 1, "high_pass", 1000.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let after = read_region_samples(&core, track, region, frames);
        let after_rms = filter_rms(&after);
        assert!(
            after_rms < before_rms * 0.2,
            "200 Hz must be attenuated by 1 kHz HPF: before {before_rms}, after {after_rms}"
        );
        core.undo();
        let restored = read_region_samples(&core, track, region, frames);
        for (a, b) in before.iter().zip(&restored) {
            assert!((*a - *b).abs() < 1.0e-4);
        }

        // 6 kHz through a 1 kHz low-pass: strongly attenuated.
        let (high_track, high_region) =
            seed_region(&core, &directory, frames, sine_row(6000.0));
        let high_before = read_region_samples(&core, high_track, high_region, frames);
        let high_before_rms = filter_rms(&high_before);
        assert!(high_before_rms > 0.2, "high seed rms {high_before_rms}");
        assert!(core.append_region_processing(
            high_track,
            high_region,
            1,
            "low_pass",
            1000.0,
            true
        ));
        assert!(core.apply_region_processing_chain(high_track, high_region));
        let high_after = read_region_samples(&core, high_track, high_region, frames);
        let high_after_rms = filter_rms(&high_after);
        assert!(
            high_after_rms < high_before_rms * 0.2,
            "6 kHz must be attenuated by 1 kHz LPF: before {high_before_rms}, after {high_after_rms}"
        );

        // Out-of-range cutoff refuses with a stable code and leaves audio.
        let kept = read_region_samples(&core, high_track, high_region, frames);
        assert!(core.append_region_processing(high_track, high_region, 2, "lpf", 5.0, true));
        assert!(!core.apply_region_processing_chain(high_track, high_region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(high_track, high_region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_filter_cutoff");
        let after_refusal = read_region_samples(&core, high_track, high_region, frames);
        for (a, b) in kept.iter().zip(&after_refusal) {
            assert!((*a - *b).abs() < 1.0e-5);
        }
        let _ = std::fs::remove_dir_all(&directory);
    }
