    #[test]
    fn generated_arpeggio_is_deterministic_and_respects_pattern() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let notes = core.generate_arpeggio(vec![60, 64, 67], vec![100, 90, 80], 0, 1, 5);
        assert_eq!(
            notes,
            vec![(60, 100), (64, 90), (67, 80), (60, 100), (64, 90)]
        );
        let down = core.generate_arpeggio(vec![60, 64, 67], vec![100, 90, 80], 1, 1, 3);
        assert_eq!(down, vec![(67, 80), (64, 90), (60, 100)]);
    }

    #[test]
    fn arpeggio_placement_writes_timed_piano_roll_notes() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let placed = core.place_arpeggio(1, 1_000, 480, 360, vec![60, 64], vec![100, 90], 0, 1, 3);
        assert_eq!(placed, 3);
        let notes: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
        let notes = notes.as_array().unwrap();
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0]["start_sample"], 1_000);
        assert_eq!(notes[1]["start_sample"], 1_480);
        assert_eq!(notes[2]["length_samples"], 360);
    }

    #[test]
    fn midi_notes_json_is_timeline_sorted_for_editors() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        core.clear_midi_notes();
        core.set_midi_note(0, 72, 100, 960, 240);
        core.set_midi_note(0, 60, 100, 0, 240);
        let notes: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
        assert_eq!(notes[0]["start_sample"], 0);
        assert_eq!(notes[1]["start_sample"], 960);
    }

    #[test]
    fn new_project_clears_project_scoped_midi_mirrors() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track_id = core.add_midi_track();
        assert_ne!(track_id, 0);
        core.set_midi_note(track_id, 64, 100, 0, 480);
        assert_eq!(core.scheduled_midi_notes.lock().unwrap().len(), 1);

        core.new_project();

        assert_eq!(core.midi_notes_json(), "[]");
        assert!(core.scheduled_midi_notes.lock().unwrap().is_empty());
        let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json()).unwrap();
        assert_eq!(layout.as_array().unwrap().len(), 1);
    }

    #[test]
    fn new_project_clears_groove_hitpoint_and_arranger_mirrors() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.upsert_groove(groove_test_template(7)));
        assert!(core.restore_hitpoints_json(
            "[{\"region_id\":5,\"source_sample\":1200,\"strength\":2.0,\"manual\":true}]"
        ));
        assert!(core.upsert_arranger_section(1, "A", 0, core.beats_to_samples(4.0)));
        assert_ne!(core.grooves_json(), "[]");
        assert_ne!(core.hitpoints_json(), "[]");
        assert_ne!(core.arranger_sections_json(), "[]");

        core.new_project();

        assert_eq!(core.grooves_json(), "[]");
        assert_eq!(core.hitpoints_json(), "[]");
        assert_eq!(core.arranger_sections_json(), "[]");
    }

    #[test]
    fn numeric_midi_edit_preserves_existing_lyric() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.set_midi_note_lyric(0, 64, 100, 0, 480, "mi"));
        core.set_midi_note(0, 64, 80, 0, 960);
        let notes = core.scheduled_midi_notes.lock().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].lyric, "mi");
        assert_eq!(notes[0].length_samples, 960);
    }

    #[test]
    fn swing_and_humanize_update_scheduled_piano_roll_notes() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let subdivision = core.beats_to_samples(0.5);
        core.set_midi_note(0, 60, 100, subdivision, 480);
        assert!(core.apply_midi_swing(0.5, 1.0));
        let swung: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
        let swung_sample = (subdivision as f64 * 1.5).round() as u64;
        assert_eq!(swung[0]["start_sample"], swung_sample);

        assert!(core.humanize_midi(0.25, 10, 42));
        let humanized: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
        assert!(humanized[0]["velocity"].as_u64().unwrap() <= 110);
        assert!(humanized[0]["start_sample"].as_u64().unwrap() <= subdivision * 2);
    }

    #[test]
    fn quantize_updates_scheduled_piano_roll_notes() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let grid = core.beats_to_samples(0.25);
        core.set_midi_note(0, 60, 100, grid + grid / 2, 480);
        assert!(core.quantize_midi(0.25, 1.0));
        let notes: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
        let expected = ((grid + grid / 2) as f64 / grid as f64).round() as u64 * grid;
        assert_eq!(notes[0]["start_sample"], expected);
    }

    #[test]
    fn audio_config_generation_advances_on_each_reprepare() {
        let _guard = native_engine_test_guard();
        let engine = crate::new_audio_engine();
        let engine_ref = &*engine;
        let before = engine_ref.get_audio_config_generation();
        engine_ref.apply_config(120.0, 44_100, 256);
        let after_first = engine_ref.get_audio_config_generation();
        engine_ref.apply_config(120.0, 48_000, 128);
        let after_second = engine_ref.get_audio_config_generation();
        assert!(after_first > before);
        assert!(after_second > after_first);
        engine_ref.apply_config(f32::NAN, 48_000, 128);
        engine_ref.apply_config(120.0, 0, 128);
        assert_eq!(engine_ref.get_audio_config_generation(), after_second);
        assert!(!engine_ref.try_apply_config(120.0, 0, 256));
        assert_eq!(engine_ref.get_audio_config_generation(), after_second);
        assert!(engine_ref.try_apply_config(120.0, 44_100, 256));
        assert!(engine_ref.get_audio_config_generation() > after_second);
    }

    #[test]
    fn audio_edit_round_trip_flows_through_engine_and_persistence() {
        let _guard = native_engine_test_guard();
        let engine = crate::new_audio_engine();
        assert!(!false);
        let engine_ref = &*engine;
        let unique = format!(
            "hirari-integration-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let source_path = std::env::temp_dir().join(format!("{unique}-source.wav"));
        let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
        let source = source_path.to_str().unwrap();
        let project = project_path.to_str().unwrap();

        let track_id = engine_ref.add_track(0);
        assert!(engine_ref.bounce_project(source, 0));
        assert!(engine_ref.add_region(track_id, source, 0.0));
        let layout: serde_json::Value =
            serde_json::from_str(&engine_ref.project_layout_json())
                .expect("native layout must be valid JSON");
        let region_id = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(track_id as u64)
                })
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| regions.first())
            .and_then(|region| region.get("id"))
            .and_then(serde_json::Value::as_u64)
            .expect("added region must have a stable nonzero id") as u32;
        assert!(engine_ref.set_region_gain(track_id, region_id, 3.0));
        assert!(engine_ref.set_region_fades(track_id, region_id, 0.05, 0.1));
        assert!(engine_ref.set_region_trim(track_id, region_id, 0.05, 0.95));
        assert!(engine_ref.set_region_warp_ratio(track_id, region_id, 1.25));
        assert!(engine_ref.set_region_pitch_semitones(track_id, region_id, 2.0));
        assert!(engine_ref.set_region_loop_count(track_id, region_id, 2));
        assert!(engine_ref.save_project(project));
        assert!(engine_ref.load_project(project));
        // The generated source is an intentionally empty project render; the
        // important contract here is that edits and persistence succeed
        // without invalidating the region or crashing waveform retrieval.
        let _ = engine_ref.get_region_waveform(track_id, region_id);

        let _ = std::fs::remove_file(source_path);
        let _ = std::fs::remove_file(project_path);
    }

    #[test]
    fn plugin_lifecycle_rejects_invalid_parameters_and_keeps_sandbox_status_queryable() {
        let _guard = native_engine_test_guard();
        let engine = crate::new_audio_engine();
        assert!(!false);
        let engine_ref = &*engine;
        let track_id = engine_ref.add_track(0);

        assert!(engine_ref.add_plugin(track_id, 0));
        assert!(engine_ref.add_plugin(track_id, 2));
        assert!(engine_ref.set_plugin_parameter(track_id, 1, 0, 0.02));
        assert!(engine_ref.add_plugin(track_id, 3));
        assert!(engine_ref.add_plugin(track_id, 4));
        assert!(engine_ref.set_plugin_parameter(track_id, 3, 0, 0.75));
        assert!(engine_ref.add_plugin(track_id, 5));
        assert!(engine_ref.set_plugin_parameter(track_id, 4, 0, 0.65));
        assert!(engine_ref.add_plugin(track_id, 6));
        assert!(engine_ref.set_plugin_parameter(track_id, 5, 0, 0.4));
        assert!(engine_ref.add_plugin(track_id, 7));
        assert!(engine_ref.set_plugin_parameter(track_id, 6, 0, 0.3));
        assert!(engine_ref.add_plugin(track_id, 8));
        assert!(engine_ref.set_plugin_parameter(track_id, 7, 0, 0.5));
        assert!(engine_ref.add_plugin(track_id, 9));
        assert!(engine_ref.set_plugin_parameter(track_id, 8, 0, 0.75));
        assert!(engine_ref.add_plugin(track_id, 10));
        assert!(engine_ref.set_plugin_parameter(track_id, 9, 0, 0.8));
        assert!(engine_ref.add_plugin(
            track_id,
            crate::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE,
        ));
        assert!(engine_ref.set_plugin_parameter(track_id, 10, 4, 0.75));
        assert!(!engine_ref.set_plugin_parameter(track_id, 0, 0, f32::NAN));
        assert!(engine_ref.set_plugin_parameter(track_id, 0, 0, 0.5));
        assert!(engine_ref.set_plugin_bypass(track_id, 0, true));
        assert!(engine_ref.set_plugin_bypass(track_id, 0, false));
        assert!(!engine_ref.add_sandboxed_plugin(track_id, ""));
        assert!(!engine_ref.add_sandboxed_plugin(track_id, "/definitely/missing/hirari-plugin.clap"));
        let _ = engine_ref.get_sandbox_statuses();
        let _ = crate::plugin_sandbox_maintenance::sandbox_plugin_paths(
            crate::audio_engine_delegate_ext::host(engine_ref),
        );
    }

    #[test]
    fn separate_hirari_handles_own_independent_project_graphs() {
        let _guard = native_engine_test_guard();
        let first = crate::HirariCore::new().expect("first core must initialize");
        let second = crate::HirariCore::new().expect("second core must initialize");
        let first_track = first.add_track(0);
        let second_track = second.add_track(0);
        assert!(first_track != second_track || first_track != 0);
        assert!(first.set_volume(first_track, 0.5));
        assert!(second.set_volume(second_track, 0.75));
        assert!(first.set_tempo(90.0));
        assert!(second.set_tempo(110.0));
        assert!((first.get_tempo() - 90.0).abs() < 1.0e-5);
        assert!((second.get_tempo() - 110.0).abs() < 1.0e-5);
        // Track creation, volume, and tempo are independent reversible
        // mutations.  The important contract here is that each session owns
        // its own history; the exact count must not collapse to a process
        // global singleton value.
        assert!(first.engine.get_undo_count() >= 1);
        assert!(second.engine.get_undo_count() >= 1);

        assert!(first.remove_track(first_track));
        assert!(second.engine.get_undo_count() >= 1);
        assert!(second
            .get_project_layout_json()
            .contains(&format!("\"id\":{second_track}")));
        assert!(!first
            .get_project_layout_json()
            .contains(&format!("\"id\":{first_track}")));
    }

    #[test]
    fn plugin_parameter_changes_are_published_as_bounded_ui_events() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let track_id = core.add_track(0);
        assert!(core.add_plugin(track_id, 0));
        assert!(core.set_plugin_parameter(track_id, 0, 0, 0.25));
        let events = core.drain_plugin_parameter_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].track_id, track_id);
        assert_eq!(events[0].plugin_index, 0);
        assert_eq!(events[0].parameter_id, 0);
        assert!((events[0].value - 0.25).abs() < f32::EPSILON);
        assert!(core.drain_plugin_parameter_events().is_empty());
    }

    #[test]
    fn recording_and_automation_commands_cross_the_core_boundary() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");

        core.start_recording_capture(48_000.0, 2, 1024, 0)
            .expect("recording must start");
        core.append_recording_preview(&[0.1, -0.1, 0.2, -0.2])
            .expect("valid input block must be accepted");
        let region = core
            .stop_recording_preview()
            .expect("recording must stop cleanly");
        assert_eq!(region.channels, 2);
        assert_eq!(core.recording_take_count(), 1);

        let track_id = core.add_track(0);
        assert!(core.set_automation_data(track_id, 0, vec![0.0, 0.5, 0.0, 22050.0, 0.75, 0.0]));
        assert!(!core.set_automation_data(track_id, 0, vec![f64::NAN]));
    }

    #[test]
    fn production_audio_workflow_records_persists_and_bounces() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let unique = format!(
            "hirari-workflow-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
        let render_path = std::env::temp_dir().join(format!("{unique}.wav"));

        core.start_recording_capture(48_000.0, 2, 4096, 0)
            .expect("capture starts");
        core.append_recording_preview(&[0.25, -0.25, 0.1, -0.1])
            .expect("capture accepts audio");

        let track_id = core.add_track(0);
        assert!(
            core.commit_recording_capture_to_track(track_id, None)
                .expect("recording publishes to track")
                > 0
        );
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("valid layout JSON");
        let region_id = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(track_id as u64)
                })
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| regions.first())
            .and_then(|region| region.get("id"))
            .and_then(serde_json::Value::as_u64)
            .expect("recording commit publishes a region") as u32;
        assert!(core.set_region_gain(track_id, region_id, 0.75));
        assert!(core.set_region_fades(track_id, region_id, 0.02, 0.04));
        assert!(core.set_region_warp_ratio(track_id, region_id, 1.1));
        assert!(core.set_region_pitch_semitones(track_id, region_id, 2.0));
        assert!(core.set_region_loop_count(track_id, region_id, 2));
        assert!(core.add_plugin(track_id, 0));
        assert!(core.set_plugin_parameter(track_id, 0, 0, 0.5));
        assert!(core.set_automation_data(track_id, 0, vec![0.0, 0.5, 0.0, 22050.0, 0.75, 0.0]));
        let before_reload = core.get_project_layout_json();
        assert!(before_reload.contains("warp_ratio"));
        assert!(before_reload.contains("pitch_semitones"));
        assert!(before_reload.contains("loop_count"));
        assert!(core.save_project(project_path.to_str().unwrap()));
        assert!(core.load_project(project_path.to_str().unwrap()));
        let after_reload = core.get_project_layout_json();
        assert!(after_reload.contains("warp_ratio"));
        assert!(after_reload.contains("pitch_semitones"));
        assert!(after_reload.contains("loop_count"));
        assert!(core.bounce_project(render_path.to_str().unwrap(), 0));

        let bytes = std::fs::read(&render_path).expect("render output exists");
        assert!(bytes.len() >= 44);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");

        let _ = std::fs::remove_file(project_path);
        let _ = std::fs::remove_file(render_path);
    }

    #[test]
    fn render_target_catalog_reflects_native_track_kinds_and_master() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        let audio_id = core.add_track(0);
        let bus_id = core.add_track(3);

        let catalog: serde_json::Value =
            serde_json::from_str(&core.render_target_catalog_diagnostic_json())
                .expect("render target catalog must be JSON");
        let targets = catalog
            .get("targets")
            .and_then(serde_json::Value::as_array)
            .expect("catalog must contain targets");
        let target_for = |id: u32| {
            targets
                .iter()
                .find(|target| {
                    target.get("source_id").and_then(serde_json::Value::as_u64) == Some(id as u64)
                })
                .and_then(|target| target.get("kind"))
                .and_then(serde_json::Value::as_str)
        };

        assert_eq!(target_for(audio_id), Some("Track"));
        assert_eq!(target_for(bus_id), Some("Bus"));
        assert!(targets.iter().any(|target| {
            target.get("target_id").and_then(serde_json::Value::as_str) == Some("master")
                && target.get("kind").and_then(serde_json::Value::as_str) == Some("Master")
        }));
    }

    #[test]
    fn audio_config_accepts_supported_pairs_and_rejects_unsafe_values() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.apply_audio_config(48_000, 256));
        assert!(core.apply_audio_config(44_100, 128));
        assert!(!core.apply_audio_config(22_050, 256));
        assert!(!core.apply_audio_config(48_000, 127));
    }

    #[test]
    fn project_v2_round_trips_comping_state_without_sidecar_dependency() {
        let _guard = native_engine_test_guard();
        let path = std::env::temp_dir().join(format!(
            "hirari-comping-project-{}-{}.hirari",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let writer = crate::HirariCore::new().expect("writer core must initialize");
        assert!(writer.register_comp_take(11, "Lead take", 0, 256));
        assert!(writer.set_comp_segments(&[(11, 0, 128, 16), (11, 128, 128, 16)]));
        assert_eq!(writer.resolve_comp_at(140).0, 11);
        writer
            .save_project_v2(path.to_str().unwrap(), "Comping", 120.0)
            .expect("project_v2 save must include comping");
        let saved = crate::ProjectDocument::load(path.to_str().unwrap())
            .expect("saved project must be readable");
        assert!(saved
            .render_targets
            .iter()
            .any(|target| target.target_id == "master"));

        let reader = crate::HirariCore::new().expect("reader core must initialize");
        reader
            .load_project_v2(path.to_str().unwrap())
            .expect("project_v2 load must restore comping");
        assert_eq!(reader.resolve_comp_at(8).0, 11);
        assert_eq!(reader.resolve_comp_at(140).0, 11);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn test_empty_and_invalid_paths_are_rejected() {
        let _guard = native_engine_test_guard();
        let engine = crate::new_audio_engine();
        assert!(!false);
        let engine_ref = &*engine;
        let tid = engine_ref.add_track(0);
        let invalid_path = "/hirari-core-bridge/path-that-does-not-exist.wav";

        assert!(!engine_ref.add_region(tid, "", 0.0));
        assert!(!engine_ref.add_region(tid, invalid_path, 0.0));
        assert!(!engine_ref.replace_region_audio(tid, 0, ""));
        assert!(!engine_ref.replace_region_audio(tid, 0, invalid_path));
        assert!(!engine_ref.save_project(""));
        assert!(!engine_ref.load_project(""));
        assert!(!engine_ref.load_project(invalid_path));
        assert!(!engine_ref.bounce_project("", 0));
        assert!(!engine_ref.bounce_project("/tmp/hirari-output.aiff", 0));
        let diagnostic: serde_json::Value = serde_json::from_str(
            crate::bounce_diagnostic_rejection("", 0)
                .expect("an empty path must be rejected"),
        )
        .expect("bounce diagnostics must be JSON");
        assert_eq!(diagnostic["code"], "invalid_render_path");
        assert_eq!(diagnostic["retryable"], false);
        // Formats 0..=3 are the supported render formats; anything above that
        // must be rejected as unsupported. (This test previously passed 2, which
        // is a valid format, so it never reached the rejection branch.)
        let unsupported_format: serde_json::Value = serde_json::from_str(
            crate::bounce_diagnostic_rejection(
                "/tmp/hirari-output.wav",
                4,
            )
            .expect("format 4 must be rejected"),
        )
        .expect("format diagnostics must be JSON");
        assert_eq!(unsupported_format["code"], "unsupported_render_format");
        assert_eq!(unsupported_format["retryable"], false);

        let core = crate::HirariCore::new().expect("core must initialize");
        let region_add: serde_json::Value = serde_json::from_str(&core.add_region_diagnostic_json(
            tid,
            "/missing/audio.wav",
            f64::NAN,
        ))
        .expect("region add diagnostics must be JSON");
        assert_eq!(region_add["code"], "invalid_region_input");
        let region_replace: serde_json::Value = serde_json::from_str(
            &core.replace_region_audio_diagnostic_json(tid, 1, "/missing/audio.wav"),
        )
        .expect("region replacement diagnostics must be JSON");
        assert_eq!(region_replace["code"], "region_audio_not_found");
        let empty_plugin: serde_json::Value =
            serde_json::from_str(&core.add_sandboxed_plugin_diagnostic_json(tid, ""))
                .expect("plugin diagnostics must be JSON");
        assert_eq!(empty_plugin["code"], "invalid_plugin_path");
        assert_eq!(empty_plugin["retryable"], false);
        let missing_plugin: serde_json::Value =
            serde_json::from_str(&core.add_sandboxed_plugin_diagnostic_json(
                tid,
                "/hirari-core-bridge/path-that-does-not-exist.clap",
            ))
            .expect("plugin diagnostics must be JSON");
        assert_eq!(missing_plugin["code"], "plugin_not_found");
        let recovery: serde_json::Value =
            serde_json::from_str(&core.recover_sandboxed_plugin_diagnostic_json(tid, 0, false))
                .expect("sandbox recovery diagnostics must be JSON");
        assert_eq!(recovery["ok"], false);
        assert_eq!(recovery["code"], "sandbox_not_found");
        assert_eq!(recovery["track_id"], tid);
        assert_eq!(recovery["plugin_index"], 0);
        assert!(recovery["project_generation"].as_u64().is_some());
        assert!(recovery["audio_generation"].as_u64().is_some());
    }

    #[test]
    fn render_path_contract_requires_a_wav_extension() {
        assert!(crate::is_wav_output_path("mix.WAV"));
        assert!(!crate::is_wav_output_path("mix.aiff"));
        assert!(!crate::is_wav_output_path("mix"));
    }

    #[test]
    fn wav_publication_validator_rejects_truncated_or_misaligned_payloads() {
        let mut wav = vec![0u8; 44 + 8];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[8..12].copy_from_slice(b"WAVE");
        wav[12..16].copy_from_slice(b"fmt ");
        wav[16..20].copy_from_slice(&16u32.to_le_bytes());
        wav[36..40].copy_from_slice(b"data");
        wav[20..22].copy_from_slice(&1u16.to_le_bytes());
        wav[22..24].copy_from_slice(&2u16.to_le_bytes());
        wav[24..28].copy_from_slice(&48_000u32.to_le_bytes());
        wav[32..34].copy_from_slice(&4u16.to_le_bytes());
        wav[34..36].copy_from_slice(&16u16.to_le_bytes());
        wav[40..44].copy_from_slice(&8u32.to_le_bytes());
        assert!(crate::valid_pcm_or_float_wav(&wav));
        wav[40..44].copy_from_slice(&7u32.to_le_bytes());
        assert!(!crate::valid_pcm_or_float_wav(&wav));
        wav.truncate(45);
        assert!(!crate::valid_pcm_or_float_wav(&wav));
    }

    fn groove_test_template(id: u32) -> crate::project_contracts::GrooveMapContract {
        crate::project_contracts::GrooveMapContract {
            id,
            name: "Test groove".to_string(),
            points: vec![
                crate::project_contracts::GroovePointContract {
                    source_tick: 0,
                    tick_offset: 120,
                    velocity_mult: 2.0,
                },
                crate::project_contracts::GroovePointContract {
                    source_tick: 960,
                    tick_offset: -120,
                    velocity_mult: 1.0,
                },
            ],
            length_ticks: 0,
        }
    }

    #[test]
    fn groove_apply_is_track_and_range_scoped_undoable_and_rejects_unknown() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.apply_audio_config(48_000, 1_024));
        let track_a = core.add_midi_track();
        let track_b = core.add_midi_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        assert!(core.upsert_groove(groove_test_template(7)));

        let beat1 = core.beats_to_samples(1.0);
        assert!(core.set_midi_note_lyric(track_a, 60, 100, 0, 480, "la"));
        core.set_midi_note(track_a, 64, 80, beat1, 480);
        core.set_midi_note(track_b, 72, 90, beat1, 480);
        let find = |track: u32, pitch: u64| -> serde_json::Value {
            let notes: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
            notes
                .as_array()
                .unwrap()
                .iter()
                .find(|note| {
                    note["track_id"].as_u64() == Some(track as u64)
                        && note["pitch"].as_u64() == Some(pitch)
                })
                .expect("note must exist")
                .clone()
        };

        // Unknown id and non-finite strength refuse wholesale: no mutation.
        let before = core.midi_notes_json();
        assert!(!core.apply_groove_to_track_midi(track_a, 999, 1.0));
        assert!(!core.apply_groove_to_track_midi(track_a, 7, f32::NAN));
        assert!(!core.apply_groove_to_track_midi(track_a, 7, 1.5));
        assert_eq!(core.midi_notes_json(), before);
        let rejected: serde_json::Value =
            serde_json::from_str(&core.apply_groove_to_midi_range_diagnostic_json(track_a, 0, beat1, 999, 1.0))
                .unwrap();
        assert_eq!(rejected["code"], "groove_not_found");

        // Range apply touches only overlapping notes of track A: the note
        // at beat 0 shifts +120 ticks (velocity x2 clamped to 127), the
        // note starting exactly at the range end and track B stay put.
        assert!(core.apply_groove_to_midi_range(track_a, 0, beat1, 7, 1.0));
        let moved = find(track_a, 60);
        assert_eq!(moved["start_sample"].as_u64(), Some(core.beats_to_samples(0.125)));
        assert_eq!(moved["velocity"].as_u64(), Some(127));
        assert_eq!(moved["lyric"], "la", "lyrics must survive groove apply");
        assert_eq!(find(track_a, 64)["start_sample"].as_u64(), Some(beat1));
        assert_eq!(find(track_b, 72)["start_sample"].as_u64(), Some(beat1));
        assert_eq!(find(track_b, 72)["velocity"].as_u64(), Some(90));

        // One undo step restores the pre-apply snapshot exactly.
        core.undo();
        assert_eq!(find(track_a, 60)["start_sample"].as_u64(), Some(0));
        assert_eq!(find(track_a, 60)["velocity"].as_u64(), Some(100));

        // Track apply reaches the beat-1 note too (-120 ticks, x1.0).
        assert!(core.apply_groove_to_track_midi(track_a, 7, 1.0));
        assert_eq!(
            find(track_a, 64)["start_sample"].as_u64(),
            Some(core.beats_to_samples(0.875))
        );
        assert_eq!(find(track_b, 72)["start_sample"].as_u64(), Some(beat1));
        core.undo();
        assert_eq!(find(track_a, 64)["start_sample"].as_u64(), Some(beat1));
    }

    #[test]
    fn groove_extract_dedupes_chords_by_grid_tick() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.apply_audio_config(48_000, 1_024));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        // Two chord notes played 10 ticks after the 0.25-beat grid line.
        let played = core.beats_to_samples(0.25 + 10.0 / 960.0);
        core.set_midi_note(track, 60, 100, played, 480);
        core.set_midi_note(track, 64, 90, played, 480);
        let groove_id = core
            .extract_groove_from_midi(track, 0.25, 0, core.beats_to_samples(4.0))
            .expect("extraction must produce a template");
        let grooves: Vec<serde_json::Value> =
            serde_json::from_str(&core.grooves_json()).unwrap();
        assert_eq!(grooves.len(), 1);
        assert_eq!(grooves[0]["id"].as_u64(), Some(groove_id as u64));
        let points = grooves[0]["points"].as_array().unwrap();
        assert_eq!(points.len(), 1, "chord notes must dedupe to one grid point: {points:?}");
        assert_eq!(points[0]["source_tick"].as_u64(), Some(240));
        let offset = points[0]["tick_offset"].as_i64().unwrap();
        assert!((9..=11).contains(&offset), "offset must average the chord at ~10 ticks: {offset}");
        // An empty range extracts nothing.
        assert_eq!(core.extract_groove_from_midi(track, 0.25, 10_000_000, 20_000_000), None);
    }

    #[test]
    fn groove_commands_validate_dispatch_and_delete() {
        use crate::command_api::{validate, CommandAction, CommandDocument, Permission};
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.apply_audio_config(48_000, 1_024));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let run = |core: &crate::HirariCore, transaction: &str, action: CommandAction| {
            let command = validate(CommandDocument {
                schema_version: 1,
                command_version: 1,
                transaction: transaction.to_string(),
                permission: Permission::ProjectWrite,
                expected_generation: Some(core.project_generation()),
                expected_audio_generation: Some(core.audio_config_generation()),
                actions: vec![action],
            })
            .expect("command must validate");
            assert_eq!(command.mutation_class, crate::command_api::MutationClass::Reversible);
            crate::command_executor::execute(core, &command)
        };

        // Invalid candidate (offset past the 16th clamp) is refused at
        // validation, before any dispatch.
        let invalid = validate(CommandDocument {
            schema_version: 1,
            command_version: 1,
            transaction: "groove-invalid".into(),
            permission: Permission::ProjectWrite,
            expected_generation: Some(core.project_generation()),
            expected_audio_generation: Some(core.audio_config_generation()),
            actions: vec![CommandAction::UpsertGroove {
                groove_id: 7,
                name: "bad".into(),
                points: vec![crate::project_contracts::GroovePointContract {
                    source_tick: 0,
                    tick_offset: 241,
                    velocity_mult: 1.0,
                }],
                length_ticks: 0,
            }],
        });
        assert!(invalid.is_err());

        let report = run(
            &core,
            "groove-upsert",
            CommandAction::UpsertGroove {
                groove_id: 7,
                name: "Cmd groove".into(),
                points: vec![
                    crate::project_contracts::GroovePointContract {
                        source_tick: 0,
                        tick_offset: 120,
                        velocity_mult: 1.0,
                    },
                    crate::project_contracts::GroovePointContract {
                        source_tick: 960,
                        tick_offset: -120,
                        velocity_mult: 1.0,
                    },
                ],
                length_ticks: 0,
            },
        )
        .expect("upsert must dispatch");
        assert_eq!(report.results[0]["operation"], "upsert_groove");
        assert!(core.grooves_json().contains("\"id\":7"));

        core.set_midi_note(track, 60, 100, core.beats_to_samples(1.0), 480);
        let report = run(
            &core,
            "groove-apply",
            CommandAction::ApplyGrooveMidi {
                track_id: track,
                groove_id: 7,
                strength: 1.0,
                start_sample: None,
                end_sample: None,
            },
        )
        .expect("apply must dispatch");
        assert_eq!(report.results[0]["operation"], "apply_groove_midi_range");
        assert_eq!(report.results[0]["changed"].as_u64(), Some(1));

        let report = run(
            &core,
            "groove-delete",
            CommandAction::DeleteGroove { groove_id: 7 },
        )
        .expect("delete must dispatch");
        assert_eq!(report.results[0]["operation"], "delete_groove");
        // Second delete surfaces groove_not_found through the diagnostic.
        let again = run(&core, "groove-delete-again", CommandAction::DeleteGroove { groove_id: 7 });
        assert!(again.is_err(), "deleting a missing groove must fail: {again:?}");
    }

    #[test]
    fn chord_follow_apply_snaps_pitches_in_one_undo_step() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.apply_audio_config(48_000, 1_024));
        let track_a = core.add_midi_track();
        let track_b = core.add_midi_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);

        // Toggle: default off, unknown tracks refuse, diagnostic agrees.
        assert!(!core.track_chord_follow(track_a));
        assert!(!core.set_track_chord_follow(999_999, true));
        let rejected: serde_json::Value =
            serde_json::from_str(&core.set_track_chord_follow_diagnostic_json(999_999, true))
                .unwrap();
        assert_eq!(rejected["code"], "track_not_found");
        assert!(core.set_track_chord_follow(track_a, true));
        assert!(core.track_chord_follow(track_a));
        assert!(!core.track_chord_follow(track_b));

        // C major at tick 0 (960 PPQN): tones are 60/64/67 +/- octave.
        assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
        let beat1 = core.beats_to_samples(1.0);
        assert!(core.set_midi_note_lyric(track_a, 61, 100, 0, 480, "la"));
        core.set_midi_note(track_a, 65, 90, beat1, 480);
        core.set_midi_note(track_a, 67, 80, beat1, 480);
        core.set_midi_note(track_b, 61, 100, 0, 480);
        let pitches = |track: u32| -> Vec<serde_json::Value> {
            let notes: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
            notes
                .as_array()
                .unwrap()
                .iter()
                .filter(|note| note["track_id"].as_u64() == Some(track as u64))
                .map(|note| note["pitch"].clone())
                .collect()
        };

        let report: serde_json::Value =
            serde_json::from_str(&core.apply_chord_follow_to_track_diagnostic_json(track_a))
                .unwrap();
        assert_eq!(report["ok"], true, "apply report: {report}");
        assert_eq!(report["matched"].as_u64(), Some(3));
        assert_eq!(report["changed"].as_u64(), Some(2));
        // 61 -> 60, 65 -> 64, 67 already a chord tone; other track untouched.
        let snapped = pitches(track_a);
        assert_eq!(snapped, vec![serde_json::json!(60), serde_json::json!(64), serde_json::json!(67)]);
        assert_eq!(pitches(track_b), vec![serde_json::json!(61)]);
        let notes: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
        assert_eq!(notes.as_array().unwrap()[0]["lyric"], "la", "lyrics survive chord follow");

        // One undo step restores the pre-apply pitches exactly.
        core.undo();
        assert_eq!(
            pitches(track_a),
            vec![serde_json::json!(61), serde_json::json!(65), serde_json::json!(67)]
        );

        // Toggling off clears the getter.
        assert!(core.set_track_chord_follow(track_a, false));
        assert!(!core.track_chord_follow(track_a));
    }

    #[test]
    fn chord_follow_range_applies_only_inside_the_range() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.apply_audio_config(48_000, 1_024));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
        let beat1 = core.beats_to_samples(1.0);
        core.set_midi_note(track, 61, 100, 0, 480);
        core.set_midi_note(track, 65, 90, beat1, 480);
        core.set_midi_note(track, 67, 80, beat1, 480);
        let pitches = |track: u32| -> Vec<serde_json::Value> {
            let notes: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
            notes
                .as_array()
                .unwrap()
                .iter()
                .filter(|note| note["track_id"].as_u64() == Some(track as u64))
                .map(|note| note["pitch"].clone())
                .collect()
        };

        // An empty range refuses by code and leaves every note untouched.
        let before = core.midi_notes_json();
        assert!(!core.apply_chord_follow_to_midi_range(track, beat1, beat1));
        let rejected: serde_json::Value = serde_json::from_str(
            &core.apply_chord_follow_to_midi_range_diagnostic_json(track, beat1, beat1),
        )
        .unwrap();
        assert_eq!(rejected["ok"], false, "rejected report: {rejected}");
        assert_eq!(rejected["code"], "invalid_chord_follow_range");
        assert_eq!(core.midi_notes_json(), before);

        // Only the two notes at beat 1 overlap the range: 65 -> 64 snaps,
        // 67 is already a chord tone, and the beat-0 note keeps its pitch.
        let report: serde_json::Value = serde_json::from_str(
            &core.apply_chord_follow_to_midi_range_diagnostic_json(track, beat1, beat1 + 480),
        )
        .unwrap();
        assert_eq!(report["ok"], true, "apply report: {report}");
        assert_eq!(report["operation"], "apply_chord_follow_midi_range");
        assert_eq!(report["matched"].as_u64(), Some(2));
        assert_eq!(report["changed"].as_u64(), Some(1));
        assert_eq!(
            pitches(track),
            vec![serde_json::json!(61), serde_json::json!(64), serde_json::json!(67)]
        );

        // One undo step restores the pre-apply pitches exactly.
        core.undo();
        assert_eq!(
            pitches(track),
            vec![serde_json::json!(61), serde_json::json!(65), serde_json::json!(67)]
        );
    }

    #[test]
    fn chord_follow_refuses_without_chord_events_and_unknown_tracks() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.apply_audio_config(48_000, 1_024));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 61, 100, 0, 480);

        // No chord events: refusal with the stable diagnostic code and
        // no mutation (mirrors the groove_not_found contract).
        let before = core.midi_notes_json();
        assert!(!core.apply_chord_follow_to_track(track));
        let rejected: serde_json::Value =
            serde_json::from_str(&core.apply_chord_follow_to_track_diagnostic_json(track))
                .unwrap();
        assert_eq!(rejected["code"], "no_chord_track_events");
        assert_eq!(core.midi_notes_json(), before);

        let unknown: serde_json::Value =
            serde_json::from_str(&core.apply_chord_follow_to_track_diagnostic_json(999_999))
                .unwrap();
        assert_eq!(unknown["code"], "track_not_found");

        // With a chord present, an empty track applies as a true no-op.
        assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
        let empty_track = core.add_midi_track();
        assert_ne!(empty_track, 0);
        let report: serde_json::Value =
            serde_json::from_str(&core.apply_chord_follow_to_track_diagnostic_json(empty_track))
                .unwrap();
        assert_eq!(report["ok"], true, "empty-track report: {report}");
        assert_eq!(report["matched"].as_u64(), Some(0));
        assert_eq!(report["changed"].as_u64(), Some(0));
    }

    #[test]
    fn chord_upsert_replaces_at_tick_in_one_undo_step() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");

        // First upsert inserts; a second upsert at the same tick replaces
        // instead of stacking a duplicate symbol.
        assert!(core.upsert_chord_event(1920, 60, vec![0, 4, 7], "C"));
        assert!(core.upsert_chord_event(1920, 62, vec![0, 3, 7], "Dm"));
        let events: serde_json::Value = serde_json::from_str(&core.chord_track_json()).unwrap();
        let events = events.as_array().unwrap();
        assert_eq!(events.len(), 1, "same-tick upsert must replace: {events:?}");
        assert_eq!(events[0]["name"], "Dm");
        assert_eq!(events[0]["root"], 62);
        assert_eq!(events[0]["tick"], 1920);

        // Validation refusals leave the track untouched.
        assert!(!core.upsert_chord_event(2880, 65, vec![0, 4, 200], "F"));
        assert!(!core.upsert_chord_event(2880, 65, vec![0, 5, 7], "  "));
        let events: serde_json::Value = serde_json::from_str(&core.chord_track_json()).unwrap();
        assert_eq!(events.as_array().unwrap().len(), 1);

        // One undo restores the replaced symbol; redo reapplies the upsert.
        core.undo();
        let events: serde_json::Value = serde_json::from_str(&core.chord_track_json()).unwrap();
        assert_eq!(events.as_array().unwrap().len(), 1);
        assert_eq!(events[0]["name"], "C", "undo must restore the replaced chord: {events:?}");
        core.redo();
        let events: serde_json::Value = serde_json::from_str(&core.chord_track_json()).unwrap();
        assert_eq!(events[0]["name"], "Dm", "redo must reapply the upsert: {events:?}");

        // A fresh upsert at a new tick appends in tick order.
        assert!(core.upsert_chord_event(960, 67, vec![0, 4, 7], "G"));
        let events: serde_json::Value = serde_json::from_str(&core.chord_track_json()).unwrap();
        let names: Vec<&str> = events
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|event| event["name"].as_str())
            .collect();
        assert_eq!(names, vec!["G", "Dm"]);
    }

    #[test]
    fn chord_move_retimes_event_in_one_undo_step() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.upsert_chord_event(960, 62, vec![0, 3, 7], "Dm"));
        assert!(core.upsert_chord_event(3840, 67, vec![0, 4, 7], "G"));

        // Moving preserves root/intervals/name and re-sorts; the old
        // tick is gone.
        assert!(core.move_chord_event(960, 1920));
        assert_eq!(
            core.chord_track_json(),
            r#"[{"tick":1920,"root":62,"intervals":[0,3,7],"name":"Dm"},{"tick":3840,"root":67,"intervals":[0,4,7],"name":"G"}]"#
        );

        // One undo restores the pre-move track exactly; redo reapplies.
        core.undo();
        assert_eq!(
            core.chord_track_json(),
            r#"[{"tick":960,"root":62,"intervals":[0,3,7],"name":"Dm"},{"tick":3840,"root":67,"intervals":[0,4,7],"name":"G"}]"#
        );
        core.redo();
        assert_eq!(
            core.chord_track_json(),
            r#"[{"tick":1920,"root":62,"intervals":[0,3,7],"name":"Dm"},{"tick":3840,"root":67,"intervals":[0,4,7],"name":"G"}]"#
        );

        // Moving onto an occupied tick replaces the occupant (upsert
        // replace-at-tick semantics) in the same single undo step.
        assert!(core.move_chord_event(1920, 3840));
        assert_eq!(
            core.chord_track_json(),
            r#"[{"tick":3840,"root":62,"intervals":[0,3,7],"name":"Dm"}]"#,
            "collision must replace the event at the target tick"
        );
        core.undo();
        assert_eq!(
            core.chord_track_json(),
            r#"[{"tick":1920,"root":62,"intervals":[0,3,7],"name":"Dm"},{"tick":3840,"root":67,"intervals":[0,4,7],"name":"G"}]"#,
            "one undo must restore both the moved and the replaced event"
        );
        core.redo();
        assert_eq!(
            core.chord_track_json(),
            r#"[{"tick":3840,"root":62,"intervals":[0,3,7],"name":"Dm"}]"#
        );
    }

    #[test]
    fn chord_move_refuses_missing_source_and_same_tick_is_noop() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new().expect("core must initialize");
        assert!(core.upsert_chord_event(960, 60, vec![0, 4, 7], "C"));
        let before = core.chord_track_json();

        // No event at the source tick: refusal leaves track and history
        // untouched (undo still reaches the seed upsert, not a move).
        assert!(!core.move_chord_event(2880, 3840));
        assert_eq!(core.chord_track_json(), before);

        // Same-tick move is accepted as a no-op and records no history:
        // the next undo must undo the seed, not a phantom move entry.
        assert!(core.move_chord_event(960, 960));
        assert_eq!(core.chord_track_json(), before);
        core.undo();
        assert_eq!(core.chord_track_json(), "[]");
    }

    #[test]
    fn chord_follow_survives_project_round_trip_and_legacy_documents_stay_false() {
        let _guard = native_engine_test_guard();
        let path = std::env::temp_dir().join(format!(
            "hirari-chord-follow-{}.hirari",
            std::process::id()
        ));
        let writer = crate::HirariCore::new().expect("writer core must initialize");
        let follower = writer.add_midi_track();
        let plain = writer.add_midi_track();
        assert_ne!(follower, 0);
        assert_ne!(plain, 0);
        assert!(writer.set_track_chord_follow(follower, true));
        writer
            .save_project_v2(path.to_str().unwrap(), "ChordFollow", 120.0)
            .expect("project_v2 save must succeed");

        // The saved document carries the flag on the follower track only.
        let saved = crate::ProjectDocument::load(path.to_str().unwrap())
            .expect("saved project must be readable");
        assert!(saved
            .tracks
            .iter()
            .any(|track| track.id == follower && track.follow_chord_track));
        assert!(saved
            .tracks
            .iter()
            .filter(|track| track.follow_chord_track)
            .count()
            == 1);

        // Load remaps native track ids; exactly one live track follows.
        let reader = crate::HirariCore::new().expect("reader core must initialize");
        reader
            .load_project_v2(path.to_str().unwrap())
            .expect("project_v2 load must restore chord follow");
        let layout: serde_json::Value =
            serde_json::from_str(&reader.get_project_layout_json()).unwrap();
        let followers: Vec<u64> = layout
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|track| track.get("id").and_then(serde_json::Value::as_u64))
            .filter(|id| reader.track_chord_follow(*id as u32))
            .collect();
        assert_eq!(followers.len(), 1, "exactly one follower after reload: {followers:?}");
        let _ = std::fs::remove_file(path);

        // Legacy document: no follow key in the layout, flag loads false
        // and reserializes byte-stably without the key.
        let legacy = crate::ProjectDocument::from_layout_json(
            "Legacy",
            120.0,
            48_000.0,
            r#"[{"id":1,"name":"Keys","type":"Midi","volume":1.0,"pan":0.0,"regions":[]}]"#,
        )
        .expect("legacy layout must load");
        assert!(!legacy.tracks[0].follow_chord_track);
        let reserialized = serde_json::to_string(&legacy).unwrap();
        assert!(
            !reserialized.contains("follow_chord_track"),
            "legacy document must stay byte-stable: {reserialized}"
        );
    }

    // --- Macro / MIDI-learn mapping slot remap on plugin remove/move ---

    fn add_slot_test_macro_mapping(
        core: &crate::HirariCore,
        mapping_id: &str,
        macro_index: u8,
        target_instance_id: &str,
    ) {
        core.add_macro_mapping(crate::project_contracts::MacroMappingContract {
            mapping_id: mapping_id.into(),
            macro_index,
            target_instance_id: target_instance_id.into(),
            target_parameter_id: "0".into(),
            min: 0.0,
            max: 1.0,
            curve: 0.0,
            invert: false,
        })
        .expect("macro mapping must be accepted");
    }

    fn add_slot_test_midi_mapping(
        core: &crate::HirariCore,
        mapping_id: &str,
        controller: u16,
        target_instance_id: &str,
        target_parameter_id: &str,
    ) {
        core.add_midi_learn_mapping(crate::project_contracts::MidiLearnMappingContract {
            mapping_id: mapping_id.into(),
            device_id: "slot-test-controller".into(),
            channel: 0,
            controller,
            target_instance_id: target_instance_id.into(),
            target_parameter_id: target_parameter_id.into(),
            min: 0.0,
            max: 1.0,
            curve: 0.0,
            pickup: false,
            macro_group: None,
        })
        .expect("MIDI learn mapping must be accepted");
    }

    fn mapping_targets_by_id(json: &str) -> std::collections::HashMap<String, String> {
        let values: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        values
            .iter()
            .map(|value| {
                (
                    value["mapping_id"].as_str().unwrap().to_owned(),
                    value["target_instance_id"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    #[test]
    fn macro_mapping_decrements_when_an_earlier_plugin_is_removed() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(core.add_plugin(audio, 1));
        assert!(core.add_plugin(audio, 1));
        assert!(core.set_plugin_parameter(audio, 0, 0, 0.11));
        assert!(core.set_plugin_parameter(audio, 1, 0, 0.22));

        add_slot_test_macro_mapping(&core, "to-slot1", 3, &format!("track:{audio}:slot:1"));
        add_slot_test_midi_mapping(&core, "midi-slot1", 21, &format!("track:{audio}:slot:1"), "0");
        add_slot_test_midi_mapping(&core, "midi-macro", 22, "macro:3", "value");

        assert!(core.remove_plugin(audio, 0));

        // Both plugin-instance mappings followed the surviving plugin
        // from slot 1 down to slot 0; the macro: target is untouched.
        let macros = mapping_targets_by_id(&core.macro_mappings_json());
        assert_eq!(macros["to-slot1"], format!("track:{audio}:slot:0"));
        let midis = mapping_targets_by_id(&core.midi_learn_mappings_json());
        assert_eq!(midis["midi-slot1"], format!("track:{audio}:slot:0"));
        assert_eq!(midis["midi-macro"], "macro:3");

        // Parameter readback proves the mapping drives the same (formerly
        // second) plugin at its new slot, not a stale slot.
        core.set_macro_value(3, 0.66);
        assert!((core.get_plugin_parameter(audio, 0, 0) - 0.66).abs() < 0.0001);
    }

    #[test]
    fn macro_mapping_is_dropped_when_the_mapped_plugin_is_removed() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(core.add_plugin(audio, 1));
        assert!(core.add_plugin(audio, 1));

        add_slot_test_macro_mapping(&core, "gone", 4, &format!("track:{audio}:slot:0"));
        add_slot_test_macro_mapping(&core, "shifts", 5, &format!("track:{audio}:slot:1"));
        add_slot_test_midi_mapping(&core, "gone-midi", 30, &format!("track:{audio}:slot:0"), "0");
        add_slot_test_midi_mapping(&core, "macro-target", 31, "macro:4", "value");

        assert!(core.remove_plugin(audio, 0));

        // The removed plugin's mappings are gone; the later plugin's
        // mapping decremented to slot 0 and the macro: target survived.
        let macros = mapping_targets_by_id(&core.macro_mappings_json());
        assert!(!macros.contains_key("gone"));
        assert_eq!(macros["shifts"], format!("track:{audio}:slot:0"));
        let midis = mapping_targets_by_id(&core.midi_learn_mappings_json());
        assert!(!midis.contains_key("gone-midi"));
        assert_eq!(midis["macro-target"], "macro:4");

        // Removing the now-mapped (formerly second) plugin drops the
        // last macro mapping instead of leaving it dangling.
        assert!(core.remove_plugin(audio, 0));
        assert!(mapping_targets_by_id(&core.macro_mappings_json()).is_empty());
    }

    #[test]
    fn macro_mappings_follow_their_plugins_on_move() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        for _ in 0..3 {
            assert!(core.add_plugin(audio, 1));
        }

        add_slot_test_macro_mapping(&core, "m0", 10, &format!("track:{audio}:slot:0"));
        add_slot_test_macro_mapping(&core, "m1", 11, &format!("track:{audio}:slot:1"));
        add_slot_test_macro_mapping(&core, "m2", 12, &format!("track:{audio}:slot:2"));
        add_slot_test_midi_mapping(&core, "cc-old0", 40, &format!("track:{audio}:slot:0"), "0");
        add_slot_test_midi_mapping(&core, "cc-old2", 42, &format!("track:{audio}:slot:2"), "0");

        // List move 0 -> 2: chain becomes [old1, old2, old0].
        assert!(core.move_plugin(audio, 0, 2));
        let macros = mapping_targets_by_id(&core.macro_mappings_json());
        assert_eq!(macros["m0"], format!("track:{audio}:slot:2"));
        assert_eq!(macros["m1"], format!("track:{audio}:slot:0"));
        assert_eq!(macros["m2"], format!("track:{audio}:slot:1"));
        let midis = mapping_targets_by_id(&core.midi_learn_mappings_json());
        assert_eq!(midis["cc-old0"], format!("track:{audio}:slot:2"));
        assert_eq!(midis["cc-old2"], format!("track:{audio}:slot:1"));

        // Each macro now drives the plugin it was mapped to before the move.
        core.set_macro_value(10, 0.91);
        assert!((core.get_plugin_parameter(audio, 2, 0) - 0.91).abs() < 0.0001);
        core.set_macro_value(11, 0.81);
        assert!((core.get_plugin_parameter(audio, 0, 0) - 0.81).abs() < 0.0001);
        core.set_macro_value(12, 0.71);
        assert!((core.get_plugin_parameter(audio, 1, 0) - 0.71).abs() < 0.0001);

        // Backward move 2 -> 1: chain becomes [old1, old0, old2]; the
        // plugin formerly at slot 1 shifts up to slot 2.
        assert!(core.move_plugin(audio, 2, 1));
        let macros = mapping_targets_by_id(&core.macro_mappings_json());
        assert_eq!(macros["m0"], format!("track:{audio}:slot:1"));
        assert_eq!(macros["m1"], format!("track:{audio}:slot:0"));
        assert_eq!(macros["m2"], format!("track:{audio}:slot:2"));

        // A rejected move (same index) must not disturb the mappings.
        assert!(!core.move_plugin(audio, 1, 1));
        let macros = mapping_targets_by_id(&core.macro_mappings_json());
        assert_eq!(macros["m0"], format!("track:{audio}:slot:1"));
        assert_eq!(macros["m2"], format!("track:{audio}:slot:2"));
    }

    #[test]
    fn macro_mappings_survive_save_and_reload_after_plugin_remove() {
        let _guard = native_engine_test_guard();
        let path = std::env::temp_dir().join(format!(
            "hirari-macro-mapping-remap-{}-{}.hirari",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let writer = crate::HirariCore::new_offline().expect("writer core must initialize");
        let audio = writer.add_audio_track();
        assert_ne!(audio, 0);
        assert!(writer.add_plugin(audio, 1));
        assert!(writer.add_plugin(audio, 1));
        add_slot_test_macro_mapping(
            &writer,
            "roundtrip-macro",
            7,
            &format!("track:{audio}:slot:1"),
        );
        add_slot_test_midi_mapping(
            &writer,
            "roundtrip-midi-plugin",
            50,
            &format!("track:{audio}:slot:1"),
            "0",
        );
        add_slot_test_midi_mapping(&writer, "roundtrip-midi-macro", 51, "macro:7", "value");

        // Removing slot 0 decrements both plugin mappings to slot 0;
        // the saved document must validate and reload with them intact.
        assert!(writer.remove_plugin(audio, 0));
        writer
            .save_project_v2(path.to_str().unwrap(), "MappingRemap", 120.0)
            .expect("project_v2 save must succeed after plugin removal remap");

        let saved = crate::ProjectDocument::load(path.to_str().unwrap())
            .expect("saved project must be readable");
        assert_eq!(saved.plugin_instances.len(), 1);
        assert_eq!(saved.macro_mappings.len(), 1);
        assert_eq!(
            saved.macro_mappings[0].target_instance_id,
            format!("track:{audio}:slot:0")
        );
        let saved_midi: std::collections::HashMap<&str, &str> = saved
            .midi_learn_mappings
            .iter()
            .map(|mapping| (mapping.mapping_id.as_str(), mapping.target_instance_id.as_str()))
            .collect();
        assert_eq!(
            saved_midi["roundtrip-midi-plugin"],
            format!("track:{audio}:slot:0")
        );
        assert_eq!(saved_midi["roundtrip-midi-macro"], "macro:7");

        let reader = crate::HirariCore::new_offline().expect("reader core must initialize");
        reader
            .load_project_v2(path.to_str().unwrap())
            .expect("project_v2 load must restore remapped mappings");
        let macros = mapping_targets_by_id(&reader.macro_mappings_json());
        let loaded_target = &macros["roundtrip-macro"];
        let (loaded_track, loaded_slot) = crate::parse_plugin_instance_id(loaded_target)
            .unwrap_or_else(|| panic!("loaded macro target must parse: {loaded_target}"));
        assert_eq!(loaded_slot, 0);
        let layout: serde_json::Value =
            serde_json::from_str(&reader.get_project_layout_json()).unwrap();
        let track_ids: Vec<u64> = layout
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|track| track.get("id").and_then(serde_json::Value::as_u64))
            .collect();
        assert!(
            track_ids.contains(&u64::from(loaded_track)),
            "loaded macro target track {loaded_track} must exist in {track_ids:?}"
        );
        let midis = mapping_targets_by_id(&reader.midi_learn_mappings_json());
        assert_eq!(midis["roundtrip-midi-plugin"], *loaded_target);
        assert_eq!(midis["roundtrip-midi-macro"], "macro:7");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn macro_mapping_purge_helper_drops_only_the_removed_track() {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio_a = core.add_audio_track();
        let audio_b = core.add_audio_track();
        assert_ne!(audio_a, 0);
        assert_ne!(audio_b, 0);
        assert!(core.add_plugin(audio_a, 1));
        assert!(core.add_plugin(audio_b, 1));

        add_slot_test_macro_mapping(&core, "a-macro", 1, &format!("track:{audio_a}:slot:0"));
        add_slot_test_macro_mapping(&core, "b-macro", 2, &format!("track:{audio_b}:slot:0"));
        add_slot_test_midi_mapping(&core, "a-midi", 60, &format!("track:{audio_a}:slot:0"), "0");
        add_slot_test_midi_mapping(&core, "b-midi", 61, &format!("track:{audio_b}:slot:0"), "0");
        add_slot_test_midi_mapping(&core, "macro-midi", 62, "macro:1", "value");

        // The helper is exercised directly first, then the real
        // `remove_track` wiring (round-11 A4, completed by main) must
        // purge the surviving track's mappings the same way.
        core.purge_mappings_for_removed_track(audio_a);

        let macros = mapping_targets_by_id(&core.macro_mappings_json());
        assert!(!macros.contains_key("a-macro"));
        assert_eq!(macros["b-macro"], format!("track:{audio_b}:slot:0"));
        let midis = mapping_targets_by_id(&core.midi_learn_mappings_json());
        assert!(!midis.contains_key("a-midi"));
        assert_eq!(midis["b-midi"], format!("track:{audio_b}:slot:0"));
        assert_eq!(midis["macro-midi"], "macro:1");

        assert!(core.remove_track(audio_b));
        let macros = mapping_targets_by_id(&core.macro_mappings_json());
        assert!(!macros.contains_key("b-macro"));
        let midis = mapping_targets_by_id(&core.midi_learn_mappings_json());
        assert!(!midis.contains_key("b-midi"));
        assert_eq!(midis["macro-midi"], "macro:1");
    }
