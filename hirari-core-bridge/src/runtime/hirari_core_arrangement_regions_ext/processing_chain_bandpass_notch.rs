    fn band_test_rms(samples: &[f32]) -> f64 {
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
    fn processing_chain_band_pass_and_notch_filter_frequency_content() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-band-notches");
        let frames: u32 = 4_800;
        let sine_row = |frequency: f64| {
            move |frame: u32| -> i16 {
                let value =
                    (f64::from(frame) / 48_000.0 * frequency * std::f64::consts::TAU).sin()
                        * 16_000.0;
                value as i16
            }
        };

        // 200 Hz through a 1 kHz band-pass: strongly attenuated.
        let (low_track, low_region) = seed_region(&core, &directory, frames, sine_row(200.0));
        let low_before = band_test_rms(&read_region_samples(&core, low_track, low_region, frames));
        assert!(low_before > 0.2, "low seed rms {low_before}");
        assert!(core.append_region_processing(low_track, low_region, 1, "band_pass", 1000.0, true));
        assert!(core.apply_region_processing_chain(low_track, low_region));
        let low_after = band_test_rms(&read_region_samples(&core, low_track, low_region, frames));
        assert!(
            low_after < low_before * 0.4,
            "200 Hz must be attenuated by 1 kHz BPF: before {low_before}, after {low_after}"
        );

        // 1 kHz through the same band-pass: largely preserved.
        let (mid_track, mid_region) = seed_region(&core, &directory, frames, sine_row(1000.0));
        let mid_before = band_test_rms(&read_region_samples(&core, mid_track, mid_region, frames));
        assert!(core.append_region_processing(mid_track, mid_region, 1, "bpf", 1000.0, true));
        assert!(core.apply_region_processing_chain(mid_track, mid_region));
        let mid_after = band_test_rms(&read_region_samples(&core, mid_track, mid_region, frames));
        assert!(
            mid_after > mid_before * 0.5,
            "1 kHz must pass a 1 kHz BPF: before {mid_before}, after {mid_after}"
        );

        // 1 kHz through a 1 kHz notch: strongly attenuated; undo restores.
        let (notch_track, notch_region) =
            seed_region(&core, &directory, frames, sine_row(1000.0));
        let notch_before_samples = read_region_samples(&core, notch_track, notch_region, frames);
        let notch_before = band_test_rms(&notch_before_samples);
        assert!(core.append_region_processing(
            notch_track,
            notch_region,
            1,
            "notch",
            1000.0,
            true
        ));
        assert!(core.apply_region_processing_chain(notch_track, notch_region));
        let notch_after =
            band_test_rms(&read_region_samples(&core, notch_track, notch_region, frames));
        assert!(
            notch_after < notch_before * 0.2,
            "1 kHz must be attenuated by a 1 kHz notch: before {notch_before}, after {notch_after}"
        );
        core.undo();
        let restored = read_region_samples(&core, notch_track, notch_region, frames);
        for (a, b) in notch_before_samples.iter().zip(&restored) {
            assert!((*a - *b).abs() < 1.0e-4);
        }
        let _ = std::fs::remove_dir_all(&directory);
    }
