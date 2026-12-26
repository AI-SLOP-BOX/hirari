

    #[test]
    fn sampler_loads_a_region_detects_the_root_and_triggers_pitched_notes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-pad-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 0.0));
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let region = layout
            .as_array()
            .and_then(|tracks| tracks.first())
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| regions.first())
            .and_then(|region| region.get("id"))
            .and_then(serde_json::Value::as_u64)
            .expect("region id") as u32;

        let loaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(loaded["ok"], true, "{loaded}");
        assert_eq!(loaded["root_pitch"], 69);
        assert_eq!(loaded["root_name"], "A4");
        assert_eq!(loaded["root_detected"], true);
        assert_eq!(loaded["frames"], 4_800);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["loaded"], true);
        assert_eq!(state["root_name"], "A4");

        let octave_up: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(81)).expect("trigger JSON");
        assert_eq!(octave_up["ok"], true, "{octave_up}");
        assert_eq!(octave_up["note_name"], "A5");
        assert_eq!(octave_up["frames"], 2_400);
        let octave_down: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(57)).expect("trigger JSON");
        assert_eq!(octave_down["ok"], true, "{octave_down}");
        assert_eq!(octave_down["note_name"], "A3");
        assert_eq!(octave_down["frames"], 9_600);

        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&core.sampler_clear_json()).expect("clear")
                ["loaded"],
            false
        );
        let not_loaded: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(not_loaded["code"], "not_loaded");
        let missing: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, 0)).expect("load JSON");
        assert_eq!(missing["code"], "no_region");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sampler_root_override_and_envelope_shape_the_triggered_sample() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-env-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 0.0));
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let region = layout
            .as_array()
            .and_then(|tracks| tracks.first())
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| regions.first())
            .and_then(|region| region.get("id"))
            .and_then(serde_json::Value::as_u64)
            .expect("region id") as u32;
        let loaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(loaded["ok"], true);
        let raw: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(raw["root_pitch"], 69);
        assert_eq!(raw["frames"], 4_800);
        let raw_peak = raw["peak"].as_f64().expect("peak");
        assert!((raw_peak - 0.6).abs() < 0.05, "raw peak {raw_peak}");

        let root: serde_json::Value =
            serde_json::from_str(&core.sampler_set_root_json(81)).expect("root JSON");
        assert_eq!(root["ok"], true);
        assert_eq!(root["root_name"], "A5");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["root_pitch"], 81);
        assert_eq!(state["root_override"], true);
        assert_eq!(state["detected_root_pitch"], 69);
        let same_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(81)).expect("trigger JSON");
        assert_eq!(same_note["frames"], 4_800);
        let octave: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(93)).expect("trigger JSON");
        assert_eq!(octave["frames"], 2_400);

        let envelope: serde_json::Value =
            serde_json::from_str(&core.sampler_set_envelope_json(0.0, 0.0, 0.5, 0.0))
                .expect("envelope JSON");
        assert_eq!(envelope["ok"], true);
        assert_eq!(envelope["sustain"], 0.5);
        let shaped: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let shaped_peak = shaped["peak"].as_f64().expect("peak");
        assert!(
            (shaped_peak - 0.3).abs() < 0.05,
            "shaped peak {shaped_peak}"
        );
        let invalid: serde_json::Value =
            serde_json::from_str(&core.sampler_set_envelope_json(-1.0, 0.0, 1.5, 0.0))
                .expect("envelope JSON");
        assert_eq!(invalid["code"], "invalid_envelope");

        // Reloading a region clears the manual root override but keeps envelope.
        let loop_on: serde_json::Value =
            serde_json::from_str(&core.sampler_set_loop_json(true)).expect("loop JSON");
        assert_eq!(loop_on["ok"], true);
        assert_eq!(loop_on["loop"], true);
        let looped_state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(looped_state["loop"], true);
        let reloaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(reloaded["root_pitch"], 69);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["root_override"], false);
        assert_eq!(state["sustain"], 0.5);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sampler_filter_shapes_the_triggered_sample_and_validates_its_settings() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-filter-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 0.0));
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let region = layout
            .as_array()
            .and_then(|tracks| tracks.first())
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| regions.first())
            .and_then(|region| region.get("id"))
            .and_then(serde_json::Value::as_u64)
            .expect("region id") as u32;
        let loaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(loaded["ok"], true);
        let initial: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(initial["filter_mode"], 0);
        assert_eq!(initial["filter_name"], "OFF");
        assert_eq!(initial["filter_cutoff_hz"], 20_000.0);
        assert_eq!(initial["filter_resonance"], 0.0);
        let raw: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let raw_peak = raw["peak"].as_f64().expect("peak");
        assert!((raw_peak - 0.6).abs() < 0.05, "raw peak {raw_peak}");

        let lowpass: serde_json::Value =
            serde_json::from_str(&core.sampler_set_filter_json(1, 100.0, 0.0))
                .expect("filter JSON");
        assert_eq!(lowpass["ok"], true);
        assert_eq!(lowpass["filter_name"], "LP");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["filter_mode"], 1);
        assert_eq!(state["filter_cutoff_hz"], 100.0);
        let filtered: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let lowpass_peak = filtered["peak"].as_f64().expect("peak");
        assert!(
            lowpass_peak < 0.15 && lowpass_peak > 0.0,
            "low-pass peak {lowpass_peak}"
        );

        let highpass: serde_json::Value =
            serde_json::from_str(&core.sampler_set_filter_json(2, 100.0, 0.0))
                .expect("filter JSON");
        assert_eq!(highpass["ok"], true);
        let highpassed: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let highpass_peak = highpassed["peak"].as_f64().expect("peak");
        assert!(
            (0.4..0.7).contains(&highpass_peak),
            "high-pass peak {highpass_peak}"
        );

        let bandpass: serde_json::Value =
            serde_json::from_str(&core.sampler_set_filter_json(3, 100.0, 0.0))
                .expect("filter JSON");
        assert_eq!(bandpass["ok"], true);
        assert_eq!(bandpass["filter_name"], "BP");
        let bandpassed: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let bandpass_peak = bandpassed["peak"].as_f64().expect("peak");
        assert!(
            bandpass_peak > 0.02 && bandpass_peak < 0.4,
            "band-pass peak {bandpass_peak}"
        );

        // Invalid settings leave the current filter untouched.
        for invalid in [
            core.sampler_set_filter_json(4, 1_000.0, 0.0),
            core.sampler_set_filter_json(1, 10.0, 0.0),
            core.sampler_set_filter_json(1, 25_000.0, 0.0),
            core.sampler_set_filter_json(1, 1_000.0, 1.5),
            core.sampler_set_filter_json(1, f32::NAN, 0.0),
        ] {
            let parsed: serde_json::Value = serde_json::from_str(&invalid).expect("filter JSON");
            assert_eq!(parsed["code"], "invalid_filter", "{parsed}");
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["filter_mode"], 3);
        assert_eq!(state["filter_cutoff_hz"], 100.0);

        // Reloading a region keeps the filter; OFF restores the raw peak.
        let reloaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(reloaded["ok"], true);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["filter_mode"], 3);
        assert_eq!(state["filter_cutoff_hz"], 100.0);
        let off: serde_json::Value =
            serde_json::from_str(&core.sampler_set_filter_json(0, 20_000.0, 0.0))
                .expect("filter JSON");
        assert_eq!(off["ok"], true);
        let restored: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let restored_peak = restored["peak"].as_f64().expect("peak");
        assert!(
            (restored_peak - raw_peak).abs() < 0.05,
            "restored peak {restored_peak}"
        );
        let _ = std::fs::remove_file(&path);
    }
