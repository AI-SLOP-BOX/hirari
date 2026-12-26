
    use super::*;

    fn write_sine_wav(path: &std::path::Path, frequency: f64, frames: u32) {
        let sample_rate = 48_000.0_f64;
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
            let time = f64::from(frame) / sample_rate;
            let sample = (2.0 * std::f64::consts::PI * frequency * time).sin() * 0.6;
            let pcm = (sample * 32_767.0) as i16;
            wav.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(path, wav).expect("sampler wav must be writable");
    }

    fn write_split_amplitude_wav(
        path: &std::path::Path,
        frequency: f64,
        frames: u32,
        first_amp: f64,
        second_amp: f64,
    ) {
        let sample_rate = 48_000.0_f64;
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
            let time = f64::from(frame) / sample_rate;
            let amp = if frame < frames / 2 {
                first_amp
            } else {
                second_amp
            };
            let sample = (2.0 * std::f64::consts::PI * frequency * time).sin() * amp;
            let pcm = (sample * 32_767.0) as i16;
            wav.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(path, wav).expect("sampler wav must be writable");
    }

    #[test]
    fn sampler_second_layer_and_round_robin_alternate_triggers() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let first_track = core.add_audio_track();
        let second_track = core.add_audio_track();
        assert_ne!(first_track, 0);
        assert_ne!(second_track, 0);
        let base = format!(
            "hirari-sampler-layers-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let first_path = std::env::temp_dir().join(format!("{base}-a.wav"));
        let second_path = std::env::temp_dir().join(format!("{base}-b.wav"));
        write_sine_wav(&first_path, 440.0, 4_800);
        write_sine_wav(&second_path, 220.0, 4_800);
        assert!(core.add_region(first_track, first_path.to_str().expect("path"), 0.0));
        assert!(core.add_region(second_track, second_path.to_str().expect("path"), 0.0));
        let region_for = |track_id: u32| -> u32 {
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            layout
                .as_array()
                .and_then(|tracks| {
                    tracks.iter().find(|track| {
                        track.get("id").and_then(serde_json::Value::as_u64)
                            == Some(u64::from(track_id))
                    })
                })
                .and_then(|track| track.get("regions"))
                .and_then(serde_json::Value::as_array)
                .and_then(|regions| regions.first())
                .and_then(|region| region.get("id"))
                .and_then(serde_json::Value::as_u64)
                .expect("region id") as u32
        };
        let first_region = region_for(first_track);
        let second_region = region_for(second_track);
        let loaded_a: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(first_track, first_region))
                .expect("load JSON");
        assert_eq!(loaded_a["ok"], true);
        assert_eq!(loaded_a["layer_name"], "A");
        assert_eq!(loaded_a["root_pitch"], 69);
        let loaded_b: serde_json::Value = serde_json::from_str(
            &core.sampler_load_layer_json(1, second_track, second_region),
        )
        .expect("load JSON");
        assert_eq!(loaded_b["ok"], true);
        assert_eq!(loaded_b["layer_name"], "B");
        assert_eq!(loaded_b["root_pitch"], 57);
        let invalid: serde_json::Value = serde_json::from_str(
            &core.sampler_load_layer_json(2, second_track, second_region),
        )
        .expect("load JSON");
        assert_eq!(invalid["code"], "invalid_layer");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["layers"][0]["loaded"], true);
        assert_eq!(state["layers"][0]["root_pitch"], 69);
        assert_eq!(state["layers"][1]["loaded"], true);
        assert_eq!(state["layers"][1]["root_pitch"], 57);
        assert_eq!(state["round_robin"], false);

        let first: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(first["layer_name"], "A");
        assert_eq!(first["root_pitch"], 69);
        let rr: serde_json::Value =
            serde_json::from_str(&core.sampler_set_round_robin_json(true))
                .expect("round robin JSON");
        assert_eq!(rr["ok"], true);
        assert_eq!(rr["round_robin"], true);
        assert_eq!(rr["next_layer"], "A");
        let a: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(a["layer_name"], "A");
        assert_eq!(a["root_pitch"], 69);
        let b: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(b["layer_name"], "B");
        assert_eq!(b["root_pitch"], 57);
        let next_a: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(next_a["layer_name"], "A");

        // Clearing resets both layers and round robin.
        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["loaded"], false);
        assert_eq!(state["round_robin"], false);
        assert_eq!(state["layers"][0]["loaded"], false);
        assert_eq!(state["layers"][1]["loaded"], false);

        // Layer B alone also triggers and reports as the active layer.
        let loaded_b: serde_json::Value = serde_json::from_str(
            &core.sampler_load_layer_json(1, second_track, second_region),
        )
        .expect("load JSON");
        assert_eq!(loaded_b["ok"], true);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["loaded"], true);
        assert_eq!(state["active_layer"], "B");
        assert_eq!(state["root_pitch"], 57);
        let b_only: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(b_only["layer_name"], "B");
        assert_eq!(b_only["root_pitch"], 57);
        let _ = std::fs::remove_file(&first_path);
        let _ = std::fs::remove_file(&second_path);
    }

    #[test]
    fn sampler_velocity_ranges_select_layers_and_validate_bounds() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let first_track = core.add_audio_track();
        let second_track = core.add_audio_track();
        assert_ne!(first_track, 0);
        assert_ne!(second_track, 0);
        let base = format!(
            "hirari-sampler-velocity-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let first_path = std::env::temp_dir().join(format!("{base}-a.wav"));
        let second_path = std::env::temp_dir().join(format!("{base}-b.wav"));
        write_sine_wav(&first_path, 440.0, 4_800);
        write_sine_wav(&second_path, 220.0, 4_800);
        assert!(core.add_region(first_track, first_path.to_str().expect("path"), 0.0));
        assert!(core.add_region(second_track, second_path.to_str().expect("path"), 0.0));
        let region_for = |track_id: u32| -> u32 {
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            layout
                .as_array()
                .and_then(|tracks| {
                    tracks.iter().find(|track| {
                        track.get("id").and_then(serde_json::Value::as_u64)
                            == Some(u64::from(track_id))
                    })
                })
                .and_then(|track| track.get("regions"))
                .and_then(serde_json::Value::as_array)
                .and_then(|regions| regions.first())
                .and_then(|region| region.get("id"))
                .and_then(serde_json::Value::as_u64)
                .expect("region id") as u32
        };
        let first_region = region_for(first_track);
        let second_region = region_for(second_track);
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(first_track, first_region))
                .expect("load JSON");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_load_layer_json(
            1,
            second_track,
            second_region,
        ))
        .expect("load JSON");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["velocity"], 100);
        assert_eq!(state["layers"][0]["velocity_low"], 0);
        assert_eq!(state["layers"][0]["velocity_high"], 127);
        assert_eq!(state["layers"][1]["velocity_low"], 0);
        assert_eq!(state["layers"][1]["velocity_high"], 127);

        let split_a: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(0, 1, 50))
                .expect("layer range JSON");
        assert_eq!(split_a["ok"], true);
        assert_eq!(split_a["layer_name"], "A");
        let split_b: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(1, 51, 127))
                .expect("layer range JSON");
        assert_eq!(split_b["ok"], true);
        assert_eq!(split_b["velocity_low"], 51);
        for (layer, low, high) in [(2, 1, 127), (0, 70, 60), (1, 0, 128)] {
            let invalid: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_velocity_json(layer, low, high))
                    .expect("range JSON");
            let expected = if layer == 2 {
                "invalid_layer"
            } else {
                "invalid_velocity_range"
            };
            assert_eq!(invalid["code"], expected);
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["layers"][0]["velocity_low"], 1);
        assert_eq!(state["layers"][0]["velocity_high"], 50);
        assert_eq!(state["layers"][1]["velocity_low"], 51);
        assert_eq!(state["layers"][1]["velocity_high"], 127);

        let low_vel: serde_json::Value =
            serde_json::from_str(&core.sampler_set_velocity_json(40)).expect("velocity JSON");
        assert_eq!(low_vel["velocity"], 40);
        let low_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(low_note["layer_name"], "A");
        assert_eq!(low_note["root_pitch"], 69);
        assert_eq!(low_note["velocity"], 40);
        let high_vel: serde_json::Value =
            serde_json::from_str(&core.sampler_set_velocity_json(100)).expect("velocity JSON");
        assert_eq!(high_vel["velocity"], 100);
        let high_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(high_note["layer_name"], "B");
        assert_eq!(high_note["root_pitch"], 57);
        assert_eq!(high_note["velocity"], 100);

        // An explicit velocity overrides the stored pad velocity.
        let forced_low: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(69, 25))
                .expect("trigger JSON");
        assert_eq!(forced_low["layer_name"], "A");
        assert_eq!(forced_low["velocity"], 25);
        let forced_high: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(69, 120))
                .expect("trigger JSON");
        assert_eq!(forced_high["layer_name"], "B");
        assert_eq!(forced_high["velocity"], 120);
        let invalid_trigger: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(69, 0))
                .expect("trigger JSON");
        assert_eq!(invalid_trigger["code"], "invalid_velocity");
        let invalid_set: serde_json::Value =
            serde_json::from_str(&core.sampler_set_velocity_json(128)).expect("velocity JSON");
        assert_eq!(invalid_set["code"], "invalid_velocity");
        let invalid_zero: serde_json::Value =
            serde_json::from_str(&core.sampler_set_velocity_json(0)).expect("velocity JSON");
        assert_eq!(invalid_zero["code"], "invalid_velocity");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["velocity"], 100);

        // Round robin still alternates when both layers accept the velocity.
        let full_a: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(0, 0, 127))
                .expect("range JSON");
        assert_eq!(full_a["ok"], true);
        let full_b: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(1, 0, 127))
                .expect("range JSON");
        assert_eq!(full_b["ok"], true);
        let rr: serde_json::Value =
            serde_json::from_str(&core.sampler_set_round_robin_json(true))
                .expect("round robin JSON");
        assert_eq!(rr["round_robin"], true);
        let first_rr: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(first_rr["layer_name"], "A");
        let second_rr: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(second_rr["layer_name"], "B");

        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["velocity"], 100);
        assert_eq!(state["layers"][0]["velocity_low"], 0);
        assert_eq!(state["layers"][0]["velocity_high"], 127);
        assert_eq!(state["layers"][1]["velocity_low"], 0);
        assert_eq!(state["layers"][1]["velocity_high"], 127);
        let _ = std::fs::remove_file(&first_path);
        let _ = std::fs::remove_file(&second_path);
    }

    #[test]
    fn sampler_key_ranges_select_layers_with_velocity_and_validate_bounds() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let first_track = core.add_audio_track();
        let second_track = core.add_audio_track();
        assert_ne!(first_track, 0);
        assert_ne!(second_track, 0);
        let base = format!(
            "hirari-sampler-keyrange-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let first_path = std::env::temp_dir().join(format!("{base}-a.wav"));
        let second_path = std::env::temp_dir().join(format!("{base}-b.wav"));
        write_sine_wav(&first_path, 440.0, 4_800);
        write_sine_wav(&second_path, 220.0, 4_800);
        assert!(core.add_region(first_track, first_path.to_str().expect("path"), 0.0));
        assert!(core.add_region(second_track, second_path.to_str().expect("path"), 0.0));
        let region_for = |track_id: u32| -> u32 {
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            layout
                .as_array()
                .and_then(|tracks| {
                    tracks.iter().find(|track| {
                        track.get("id").and_then(serde_json::Value::as_u64)
                            == Some(u64::from(track_id))
                    })
                })
                .and_then(|track| track.get("regions"))
                .and_then(serde_json::Value::as_array)
                .and_then(|regions| regions.first())
                .and_then(|region| region.get("id"))
                .and_then(serde_json::Value::as_u64)
                .expect("region id") as u32
        };
        let first_region = region_for(first_track);
        let second_region = region_for(second_track);
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(first_track, first_region))
                .expect("load JSON");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_load_layer_json(
            1,
            second_track,
            second_region,
        ))
        .expect("load JSON");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["layers"][0]["key_low"], 0);
        assert_eq!(state["layers"][0]["key_high"], 127);
        assert_eq!(state["layers"][1]["key_low"], 0);
        assert_eq!(state["layers"][1]["key_high"], 127);

        let split_a: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_key_json(0, 0, 59))
                .expect("layer key JSON");
        assert_eq!(split_a["ok"], true);
        assert_eq!(split_a["layer_name"], "A");
        let split_b: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_key_json(1, 60, 127))
                .expect("layer key JSON");
        assert_eq!(split_b["ok"], true);
        assert_eq!(split_b["key_low"], 60);
        for (layer, low, high) in [(2, 0, 127), (0, 70, 60), (1, 0, 128)] {
            let invalid: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_key_json(layer, low, high))
                    .expect("layer key JSON");
            let expected = if layer == 2 {
                "invalid_layer"
            } else {
                "invalid_key_range"
            };
            assert_eq!(invalid["code"], expected);
        }
        let low_key: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(48)).expect("trigger JSON");
        assert_eq!(low_key["layer_name"], "A");
        assert_eq!(low_key["root_pitch"], 69);
        assert_eq!(low_key["velocity"], 100);
        let high_key: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(72)).expect("trigger JSON");
        assert_eq!(high_key["layer_name"], "B");
        assert_eq!(high_key["root_pitch"], 57);

        // Key and velocity ranges both have to accept the note for a layer.
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(0, 1, 50))
                .expect("velocity JSON");
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(1, 51, 127))
                .expect("velocity JSON");
        let a_both: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(48, 40))
                .expect("trigger JSON");
        assert_eq!(a_both["layer_name"], "A");
        assert_eq!(a_both["velocity"], 40);
        let b_both: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(72, 90))
                .expect("trigger JSON");
        assert_eq!(b_both["layer_name"], "B");
        assert_eq!(b_both["velocity"], 90);
        // Neither layer matches both ranges: fall back to the main layer.
        let fallback_key: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(48, 90))
                .expect("trigger JSON");
        assert_eq!(fallback_key["layer_name"], "A");
        let fallback_velocity: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(72, 40))
                .expect("trigger JSON");
        assert_eq!(fallback_velocity["layer_name"], "A");

        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["layers"][0]["key_low"], 0);
        assert_eq!(state["layers"][0]["key_high"], 127);
        assert_eq!(state["layers"][1]["key_low"], 0);
        assert_eq!(state["layers"][1]["key_high"], 127);
        assert_eq!(state["layers"][0]["velocity_low"], 0);
        assert_eq!(state["layers"][0]["velocity_high"], 127);
        assert_eq!(state["layers"][1]["velocity_low"], 0);
        assert_eq!(state["layers"][1]["velocity_high"], 127);
        let _ = std::fs::remove_file(&first_path);
        let _ = std::fs::remove_file(&second_path);
    }

    #[test]
    fn sampler_gain_and_tune_shape_the_triggered_sample() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-gaintune-{}-{}.wav",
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
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region))
                .expect("load JSON");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["gain_db"], 0.0);
        assert_eq!(state["tune_cents"], 0.0);
        let raw: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(raw["frames"], 4_800);
        assert_eq!(raw["gain_db"], 0.0);
        assert_eq!(raw["tune_cents"], 0.0);
        let raw_peak = raw["peak"].as_f64().expect("peak");

        let quiet: serde_json::Value =
            serde_json::from_str(&core.sampler_set_gain_json(-6.0)).expect("gain JSON");
        assert_eq!(quiet["ok"], true);
        let quiet_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(quiet_note["frames"], 4_800);
        assert_eq!(quiet_note["gain_db"], -6.0);
        let quiet_peak = quiet_note["peak"].as_f64().expect("peak");
        assert!((quiet_peak - raw_peak * 0.501_187).abs() < 0.03, "{quiet_peak}");
        for invalid in [25.0_f32, -25.0, f32::NAN] {
            let rejected: serde_json::Value =
                serde_json::from_str(&core.sampler_set_gain_json(invalid)).expect("gain JSON");
            assert_eq!(rejected["code"], "invalid_gain");
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["gain_db"], -6.0);

        // Fine tune shifts pitch continuously: +100 cents matches one
        // semitone up, and -100 cents matches one semitone down.
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_gain_json(0.0))
            .expect("gain JSON");
        let tuned_up: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(100.0))
            .expect("tune JSON");
        assert_eq!(tuned_up["ok"], true);
        let up_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(up_note["tune_cents"], 100.0);
        let up_frames = up_note["frames"].as_u64().expect("frames");
        assert!(up_frames < 4_800 && up_frames > 4_400, "{up_frames}");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(0.0))
            .expect("tune JSON");
        let semitone_up: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(70)).expect("trigger JSON");
        assert_eq!(semitone_up["frames"].as_u64().expect("frames"), up_frames);

        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(-100.0))
            .expect("tune JSON");
        let down_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(down_note["tune_cents"], -100.0);
        let down_frames = down_note["frames"].as_u64().expect("frames");
        assert!(down_frames > 4_800 && down_frames < 5_200, "{down_frames}");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(0.0))
            .expect("tune JSON");
        let semitone_down: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(68)).expect("trigger JSON");
        assert_eq!(
            semitone_down["frames"].as_u64().expect("frames"),
            down_frames
        );
        for invalid in [101.0_f32, -101.0, f32::NAN] {
            let rejected: serde_json::Value =
                serde_json::from_str(&core.sampler_set_tune_json(invalid)).expect("tune JSON");
            assert_eq!(rejected["code"], "invalid_tune");
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["tune_cents"], 0.0);

        // Reloading a region keeps the output gain and fine tune.
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_gain_json(-6.0))
            .expect("gain JSON");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(50.0))
            .expect("tune JSON");
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region))
                .expect("load JSON");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["gain_db"], -6.0);
        assert_eq!(state["tune_cents"], 50.0);

        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["gain_db"], 0.0);
        assert_eq!(state["tune_cents"], 0.0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sampler_sample_bounds_and_reverse_shape_the_triggered_sample() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-bounds-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_split_amplitude_wav(&path, 440.0, 4_800, 0.6, 0.2);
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
        let initial: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(initial["sample_start"], 0.0);
        assert_eq!(initial["sample_end"], 1.0);
        assert_eq!(initial["reverse"], false);
        let raw: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(raw["frames"], 4_800);
        let raw_peak = raw["peak"].as_f64().expect("peak");
        assert!((raw_peak - 0.6).abs() < 0.05, "raw peak {raw_peak}");

        let first_half: serde_json::Value =
            serde_json::from_str(&core.sampler_set_bounds_json(0.0, 0.5, false))
                .expect("bounds JSON");
        assert_eq!(first_half["ok"], true);
        let first: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(first["frames"], 2_400);
        let first_peak = first["peak"].as_f64().expect("peak");
        assert!((first_peak - 0.6).abs() < 0.05, "first peak {first_peak}");

        assert!(serde_json::from_str::<serde_json::Value>(
            &core.sampler_set_bounds_json(0.5, 1.0, false)
        )
        .expect("bounds JSON")["ok"]
            == true);
        let second: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(second["frames"], 2_400);
        let second_peak = second["peak"].as_f64().expect("peak");
        assert!((second_peak - 0.2).abs() < 0.05, "second peak {second_peak}");

        for invalid in [
            core.sampler_set_bounds_json(0.5, 0.5, false),
            core.sampler_set_bounds_json(0.75, 0.25, false),
            core.sampler_set_bounds_json(-0.1, 0.5, false),
            core.sampler_set_bounds_json(0.0, 1.1, false),
            core.sampler_set_bounds_json(f32::NAN, 1.0, false),
        ] {
            let parsed: serde_json::Value =
                serde_json::from_str(&invalid).expect("bounds JSON");
            assert_eq!(parsed["code"], "invalid_bounds", "{parsed}");
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["sample_start"], 0.5);
        assert_eq!(state["sample_end"], 1.0);

        // With a full-length attack ramp, reversing the sample changes which
        // amplitude half is attenuated: normal peaks near 0.3, reversed near 0.6.
        assert!(serde_json::from_str::<serde_json::Value>(
            &core.sampler_set_envelope_json(100.0, 0.0, 1.0, 0.0)
        )
        .expect("envelope JSON")["ok"]
            == true);
        assert!(serde_json::from_str::<serde_json::Value>(
            &core.sampler_set_bounds_json(0.0, 1.0, false)
        )
        .expect("bounds JSON")["ok"]
            == true);
        let normal: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let normal_peak = normal["peak"].as_f64().expect("peak");
        let reversed: serde_json::Value =
            serde_json::from_str(&core.sampler_set_bounds_json(0.0, 1.0, true))
                .expect("bounds JSON");
        assert_eq!(reversed["reverse"], true);
        let flipped: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let flipped_peak = flipped["peak"].as_f64().expect("peak");
        assert!(
            flipped_peak > normal_peak + 0.15,
            "normal peak {normal_peak}, reversed peak {flipped_peak}"
        );

        // Reloading a region keeps bounds and reverse.
        assert!(serde_json::from_str::<serde_json::Value>(
            &core.sampler_set_bounds_json(0.25, 0.75, true)
        )
        .expect("bounds JSON")["ok"]
            == true);
        let reloaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(reloaded["ok"], true);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["sample_start"], 0.25);
        assert_eq!(state["sample_end"], 0.75);
        assert_eq!(state["reverse"], true);
        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["sample_start"], 0.0);
        assert_eq!(state["sample_end"], 1.0);
        assert_eq!(state["reverse"], false);
        let _ = std::fs::remove_file(&path);
    }
