
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(suffix: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "hirari-project-test-{}-{}.{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            suffix
        ))
    }

    #[test]
    fn builtin_plugin_insert_accepts_every_type_the_engine_instantiates() {
        // `Track::addPlugin` builds a processor for 0..=11 and treats 0 as its
        // default "Hirari/Limiter", and the UI catalogue names those same
        // codes. The document path used to reject 0 outright, making the one
        // insertion the engine calls operational impossible to request, while
        // accepting values the engine refuses (so the file recorded a plugin
        // that produced no audio). The two must agree on the valid set.
        let mut project =
            ProjectDocument::from_layout_json("Plugins", 120.0, 48_000.0, "[]").expect("layout");
        let track = project.add_track("Lead", "Audio").expect("track is added");

        for plugin_type in 0..=crate::internal_plugin_catalog::MAX_INTERNAL_PLUGIN_TYPE {
            let slot = project
                .insert_builtin_plugin(track, plugin_type)
                .unwrap_or_else(|error| panic!("type {plugin_type} must be insertable: {error}"));
            assert_eq!(slot, plugin_type, "slots are assigned in insertion order");
        }
        assert_eq!(
            project.tracks[0].plugin_types.len(),
            crate::internal_plugin_catalog::INTERNAL_PLUGIN_TYPE_COUNT as usize,
            "every accepted type is recorded on the track"
        );

        // A code the engine cannot build must be rejected at the document
        // boundary rather than persisted as a phantom insert.
        let rejected = project.insert_builtin_plugin(
            track,
            crate::internal_plugin_catalog::MAX_INTERNAL_PLUGIN_TYPE + 1,
        );
        assert!(
            rejected.is_err(),
            "a type outside the catalog must not be accepted, got {rejected:?}"
        );
        assert_eq!(
            project.tracks[0].plugin_types.len(),
            crate::internal_plugin_catalog::INTERNAL_PLUGIN_TYPE_COUNT as usize,
            "a rejected insert must not mutate the track"
        );
    }

    #[test]
    fn track_stack_baselines_require_complete_valid_member_coverage() {
        let mut project =
            ProjectDocument::from_layout_json("Stacks", 120.0, 48_000.0, "[]").expect("layout");
        let first = project.add_track("First", "Audio").unwrap();
        let second = project.add_track("Second", "Audio").unwrap();
        project
            .track_stacks
            .push(crate::project_contracts::TrackStackContract {
                id: 1,
                name: "Stack".into(),
                member_track_ids: vec![first, second],
                master_gain: 0.0,
                collapsed: false,
                muted: false,
                solo: false,
            });
        assert!(
            project.validate().is_ok(),
            "legacy documents may omit baselines"
        );
        project.track_stack_base_volumes.push(
            crate::project_contracts::TrackStackBaseVolumeContract {
                track_id: first,
                base_volume: 1.5,
            },
        );
        assert!(
            project.validate().is_err(),
            "partial baselines must be rejected"
        );
        project.track_stack_base_volumes.push(
            crate::project_contracts::TrackStackBaseVolumeContract {
                track_id: second,
                base_volume: 1.25,
            },
        );
        assert!(project.validate().is_ok());
        project.track_stack_base_volumes[1].base_volume = f32::NAN;
        assert!(project.validate().is_err());
        project.track_stack_base_volumes[1].base_volume = 1.25;
        project
            .track_stacks
            .push(crate::project_contracts::TrackStackContract {
                id: 2,
                name: "Overlapping Stack".into(),
                member_track_ids: vec![first, second],
                master_gain: 0.75,
                collapsed: false,
                muted: false,
                solo: false,
            });
        assert!(
            project.validate().is_ok(),
            "a track may be a member of multiple Stacks"
        );
        project.track_stacks[1].member_track_ids.push(first);
        assert!(
            project.validate().is_err(),
            "duplicates within one Stack remain invalid"
        );
    }

    #[test]
    fn layout_round_trips_all_project_state() {
        // region start must be >= the warped trim length: source_offset 256 at
        // warp_ratio 1.25 needs 205 timeline samples, so a start of 128 was
        // rejected as "trim offset exceeds its timeline position".
        let wav = temp_path("take.wav");
        std::fs::write(&wav, b"media-present-for-save-admission").unwrap();
        let layout = r#"[{"id":7,"name":"Keys","type":"Instrument","volume":0.8,"pan":-0.2,"mute":false,"solo":true,"record_armed":true,"phase_invert":true,"volume_automation":[{"time":0.0,"value":0.5,"curve":0.0},{"time":1.0,"value":0.8,"curve":0.1}],"pan_automation":[{"time":0.0,"value":0.5,"curve":0.0}],"plugin_types":[0],"plugin_bypass":[true],"plugin_parameter_values":[[0.25]],"plugin_state_hex":["00ff10"],"regions":[{"id":3,"name":"Take","start":256,"len":2048,"source_offset":256,"base_source_offset":0,"base_length":4096,"muted":false,"path":"audio/take.wav","clip_gain":0.75,"fade_in_samples":8,"fade_out_samples":16,"reverse":true,"warp_ratio":1.25,"pitch_semitones":-3.0,"loop_count":3}]}]"#
            .replace("audio/take.wav", &wav.to_string_lossy());
        let document = ProjectDocument::from_layout_json("Demo", 128.0, 48_000.0, &layout).unwrap();
        assert_eq!(document.tracks[0].plugin_types, vec![0]);
        assert_eq!(
            document.tracks[0].plugin_states,
            vec![vec![0x00, 0xff, 0x10]]
        );
        assert_eq!(document.tracks[0].plugin_bypasses, vec![true]);
        assert_eq!(document.tracks[0].plugin_parameter_values, vec![vec![0.25]]);
        assert_eq!(document.plugin_instances.len(), 1);
        assert_eq!(document.plugin_instances[0].track_id, 7);
        assert_eq!(document.plugin_instances[0].slot_index, 0);
        assert_eq!(document.plugin_instances[0].plugin_id, "builtin:0");
        assert_eq!(document.plugin_instances[0].capability, "builtin");
        assert!(document.plugin_instances[0].bypassed);
        assert_eq!(document.plugin_instances[0].parameter_values, vec![0.25]);
        assert!(document.tracks[0].record_armed);
        assert!(document.tracks[0].phase_invert);
        assert_eq!(document.tracks[0].volume_automation.len(), 2);
        assert_eq!(document.tracks[0].pan_automation.len(), 1);
        assert!(document.regions[0].reverse);
        assert_eq!(document.regions[0].source_offset, 256);
        assert_eq!(document.regions[0].base_length, 4096);
        let path = temp_path("hirari");
        document.save_atomic(path.to_str().unwrap()).unwrap();
        let loaded = ProjectDocument::load(path.to_str().unwrap()).unwrap();
        assert_eq!(loaded, document);
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(wav);
    }

    #[test]
    fn fade_shapes_round_trip_json_and_default_when_absent() {
        let wav = temp_path("take.wav");
        std::fs::write(&wav, b"media-present-for-save-admission").unwrap();
        // No shape keys: legacy documents read back as Linear (0).
        let legacy = r#"[{"id":7,"name":"Keys","type":"Instrument","volume":0.8,"pan":-0.2,"mute":false,"solo":true,"record_armed":true,"phase_invert":true,"regions":[{"id":3,"name":"Take","start":256,"len":2048,"source_offset":256,"base_source_offset":0,"base_length":4096,"muted":false,"path":"audio/take.wav","clip_gain":0.75,"fade_in_samples":8,"fade_out_samples":16,"reverse":true,"warp_ratio":1.25,"pitch_semitones":-3.0,"loop_count":3}]}]"#
            .replace("audio/take.wav", &wav.to_string_lossy());
        let document = ProjectDocument::from_layout_json("Demo", 128.0, 48_000.0, &legacy).unwrap();
        assert_eq!(document.regions[0].fade_in_shape, 0);
        assert_eq!(document.regions[0].fade_out_shape, 0);
        let saved = serde_json::to_string(&document).unwrap();
        assert!(
            !saved.contains("fade_in_shape"),
            "default shapes are skipped on write: {saved}"
        );

        let shaped = legacy.replace(
            r#""fade_out_samples":16,"#,
            r#""fade_out_samples":16,"fade_in_shape":3,"fade_out_shape":1,"#,
        );
        let document = ProjectDocument::from_layout_json("Demo", 128.0, 48_000.0, &shaped).unwrap();
        assert_eq!(document.regions[0].fade_in_shape, 3);
        assert_eq!(document.regions[0].fade_out_shape, 1);
        let path = temp_path("hirari");
        document.save_atomic(path.to_str().unwrap()).unwrap();
        let saved_text = std::fs::read_to_string(&path).unwrap();
        assert!(saved_text.contains("\"fade_in_shape\": 3"), "{saved_text}");
        assert!(saved_text.contains("\"fade_out_shape\": 1"), "{saved_text}");
        let loaded = ProjectDocument::load(path.to_str().unwrap()).unwrap();
        assert_eq!(loaded, document);
        assert_eq!(loaded.regions[0].fade_in_shape, 3);
        assert_eq!(loaded.regions[0].fade_out_shape, 1);
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(wav);
    }

    // The legacy native writer is the reference the Rust port must reproduce.
    // Before comparing bytes across implementations, pin the stronger property
    // that matters for a golden file: two saves of the same state are equal.
    #[test]
    fn legacy_native_save_is_byte_stable_for_identical_state() {
        let core = crate::HirariCore::new_offline().expect("offline core initializes");
        let track = core.add_midi_track();
        assert!(core.set_track_name(track, "Golden"));

        let path = temp_path("golden-native");
        let path_text = path.to_string_lossy().into_owned();
        assert!(core.save_project_legacy_native(&path_text));
        let first = std::fs::read(&path).expect("first save is readable");
        assert!(!first.is_empty());

        assert!(core.save_project_legacy_native(&path_text));
        let second = std::fs::read(&path).expect("second save is readable");
        assert_eq!(
            first, second,
            "saving unchanged state twice must produce identical bytes; a              timestamp, path or per-save identifier in the container would              make a byte-level golden impossible"
        );

        let checksum = first.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        // Pinned against the C++ writer. The Rust port must produce exactly
        // these bytes for the same state before it replaces the writer.
        // Batch 419 moved the pin deliberately: legacy saves now sync
        // the Rust marker table (incl. the START/DEVELOPMENT defaults)
        // into the arrangement document before writing, so the
        // container carries the marker tail (146 -> 194 bytes) that
        // the C++ writer left empty. Byte-stability across saves is
        // unchanged (asserted above).
        assert_eq!(first.len(), 194, "golden container length changed");
        assert_eq!(
            checksum, 0x5d20_9973_aa48_fd44,
            "golden container checksum changed; the save format moved"
        );

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn saving_v2_over_a_legacy_native_project_migrates_and_keeps_midi_notes() {
        let core = crate::HirariCore::new_offline().expect("offline core initializes");
        let track = core.add_midi_track();
        assert!(core.set_track_name(track, "Legacy Vocal"));
        assert!(core.set_midi_note_lyric(track, 60, 100, 0, 24_000, "legacy note"));

        let path = temp_path("legacy-hirari");
        let path_text = path.to_string_lossy().into_owned();
        // The retired native writer emits an ARUA container that carries
        // neither a project_id nor MIDI notes. It is still a valid project the
        // UI can open, so saving over it has to migrate instead of failing.
        assert!(core.save_project_legacy_native(&path_text));
        assert!(crate::native_project::is_native_project(&path_text).unwrap_or(false));

        core.save_project_v2(&path_text, "Migrated", 120.0)
            .expect("saving v2 over a legacy native project must not fail");

        let document = ProjectDocument::load(&path_text).expect("save publishes a v2 document");
        assert_eq!(
            document
                .tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .map(|candidate| candidate.name.as_str()),
            Some("Legacy Vocal")
        );
        assert_eq!(document.midi_notes.len(), 1);
        assert_eq!(document.midi_notes[0].lyric, "legacy note");

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn opening_or_restoring_a_legacy_native_project_drops_the_previous_projects_midi_notes() {
        let native = temp_path("legacy-native-notes");
        let native_text = native.to_string_lossy().into_owned();
        {
            let producer = crate::HirariCore::new_offline().expect("offline core initializes");
            let track = producer.add_midi_track();
            assert!(producer.set_midi_note_lyric(track, 74, 100, 0, 24_000, "native note"));
            // The ARUA container stores no note fields, so this project's
            // notes exist only in the engine state of the core that wrote it.
            assert!(producer.save_project_legacy_native(&native_text));
        }

        let core = crate::HirariCore::new_offline().expect("offline core initializes");
        let track = core.add_midi_track();
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "other project"));
        assert_eq!(
            core.project_document_snapshot_v2("Before", 120.0)
                .expect("snapshot works")
                .midi_notes
                .len(),
            1
        );

        assert!(
            core.load_project(&native_text),
            "legacy native project opens"
        );
        let after_open = core
            .project_document_snapshot_v2("After open", 120.0)
            .expect("snapshot works");
        assert_eq!(
            after_open.midi_notes.len(),
            0,
            "a native load carries no notes, so the previously open project's \
             notes must not survive it"
        );

        // Rotating one save produces `.bak.1`, a native generation again.
        assert!(core.save_project_legacy_native(&native_text));
        assert!(core.restore_project_backup(&native_text, 1));
        let after_restore = core
            .project_document_snapshot_v2("After restore", 120.0)
            .expect("snapshot works");
        assert_eq!(
            after_restore.midi_notes.len(),
            0,
            "restoring a native generation must not resurface another \
             project's notes either"
        );

        let _ = std::fs::remove_file(native);
    }

    #[test]
    fn cancelled_legacy_native_load_leaves_the_previous_project_intact() {
        use crate::{project_load_failure_code, ProjectLoadFailure};

        let native = temp_path("legacy-native-cancelled");
        let native_text = native.to_string_lossy().into_owned();
        {
            let producer = crate::HirariCore::new_offline().expect("offline core initializes");
            let track = producer.add_midi_track();
            assert!(producer.set_midi_note_lyric(track, 74, 100, 0, 24_000, "native note"));
            assert!(producer.save_project_legacy_native(&native_text));
        }

        let core = crate::HirariCore::new_offline().expect("offline core initializes");
        let track = core.add_midi_track();
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "other project"));
        let before_layout = core.get_project_layout_json();

        // Pre-cancelled: the wrapper must refuse at the entry boundary,
        // before the checkpoint, without mutating the open project.
        let cancel = std::sync::atomic::AtomicBool::new(true);
        assert_eq!(
            core.load_project_with_outcome_cancellable(&native_text, &cancel),
            Err(ProjectLoadFailure::Cancelled),
        );
        assert_eq!(
            project_load_failure_code(ProjectLoadFailure::Cancelled),
            "project_load_cancelled",
        );
        assert_eq!(core.get_project_layout_json(), before_layout);
        let snapshot = core
            .project_document_snapshot_v2("After cancel", 120.0)
            .expect("snapshot works");
        assert_eq!(
            snapshot.midi_notes.len(),
            1,
            "the previous project's notes must survive a cancelled load"
        );
        assert_eq!(snapshot.midi_notes[0].lyric, "other project");

        // Unset flag: the ordinary legacy load is unchanged (the ARUA
        // container carries no notes, so they are dropped on commit).
        cancel.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(core
            .load_project_with_outcome_cancellable(&native_text, &cancel)
            .is_ok());
        assert_eq!(
            core.project_document_snapshot_v2("After open", 120.0)
                .expect("snapshot works")
                .midi_notes
                .len(),
            0,
        );

        let _ = std::fs::remove_file(&native);
        let _ = std::fs::remove_file(format!("{native_text}.comping.json"));
        let _ = std::fs::remove_file(format!("{native_text}.midi-events.json"));
    }

    #[test]
    fn cancelled_backup_restore_leaves_the_previous_project_intact() {
        use crate::ProjectLoadFailure;

        let native = temp_path("legacy-native-restore-cancelled");
        let native_text = native.to_string_lossy().into_owned();
        let before_restore = format!("{native_text}.before-restore");
        let _ = std::fs::remove_file(&before_restore);
        {
            let producer = crate::HirariCore::new_offline().expect("offline core initializes");
            let track = producer.add_midi_track();
            assert!(producer.set_midi_note_lyric(track, 74, 100, 0, 24_000, "backup note"));
            assert!(producer.save_project_legacy_native(&native_text));
            // Second save rotates the first into `.bak.1`.
            assert!(producer.save_project_legacy_native(&native_text));
        }
        assert!(std::path::Path::new(&format!("{native_text}.bak.1")).is_file());

        let core = crate::HirariCore::new_offline().expect("offline core initializes");
        let track = core.add_midi_track();
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "other project"));
        let before_layout = core.get_project_layout_json();

        // Pre-cancelled: refuse at entry, before the `.before-restore`
        // snapshot and without mutating the open project.
        let cancel = std::sync::atomic::AtomicBool::new(true);
        assert_eq!(
            core.restore_project_backup_cancellable(&native_text, 1, &cancel),
            Err(ProjectLoadFailure::Cancelled),
        );
        assert!(!std::path::Path::new(&before_restore).exists());
        assert_eq!(core.get_project_layout_json(), before_layout);
        let snapshot = core
            .project_document_snapshot_v2("After cancel", 120.0)
            .expect("snapshot works");
        assert_eq!(snapshot.midi_notes.len(), 1);
        assert_eq!(snapshot.midi_notes[0].lyric, "other project");

        // Unknown generation: not found, still no snapshot taken.
        cancel.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            core.restore_project_backup_cancellable(&native_text, 99, &cancel),
            Err(ProjectLoadFailure::ProjectNotFound),
        );
        assert!(!std::path::Path::new(&before_restore).exists());

        // Unset flag: ordinary restore is unchanged (an ARUA generation
        // carries no notes, so they are dropped on commit).
        assert!(core
            .restore_project_backup_cancellable(&native_text, 1, &cancel)
            .is_ok());
        assert!(std::path::Path::new(&before_restore).is_file());
        assert_eq!(
            core.project_document_snapshot_v2("After restore", 120.0)
                .expect("snapshot works")
                .midi_notes
                .len(),
            0,
        );
        // The pre-existing bool wrapper stays compatible.
        assert!(core.restore_project_backup(&native_text, 1));

        let _ = std::fs::remove_file(&native);
        let _ = std::fs::remove_file(format!("{native_text}.bak.1"));
        let _ = std::fs::remove_file(&before_restore);
        let _ = std::fs::remove_file(format!("{native_text}.comping.json"));
        let _ = std::fs::remove_file(format!("{native_text}.midi-events.json"));
    }

    #[test]
    fn cancellable_load_diagnostic_reports_cancelled_and_keeps_project() {
        let core = crate::HirariCore::new_offline().expect("offline core initializes");
        let track = core.add_midi_track();
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "other project"));
        let before_layout = core.get_project_layout_json();
        let missing = temp_path("diagnostic-cancelled-missing");
        let missing_text = missing.to_string_lossy().into_owned();

        // Pre-cancelled: the diagnostic must report the Cancelled arm
        // (code project_load_cancelled, not retryable) even though the
        // path does not exist — the entry check runs first — and the
        // open project stays intact.
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let cancelled: serde_json::Value = serde_json::from_str(
            &core.load_project_diagnostic_json_cancellable(&missing_text, &cancel),
        )
        .expect("cancelled diagnostic must be JSON");
        assert_eq!(cancelled["code"], "project_load_cancelled");
        assert_eq!(cancelled["retryable"], false);
        assert_eq!(core.get_project_layout_json(), before_layout);
        let snapshot = core
            .project_document_snapshot_v2("After cancel", 120.0)
            .expect("snapshot works");
        assert_eq!(snapshot.midi_notes.len(), 1);
        assert_eq!(snapshot.midi_notes[0].lyric, "other project");

        // Unset flag: the same path reports the ordinary not-found
        // diagnostic, proving the flag is what selects the arm.
        cancel.store(false, std::sync::atomic::Ordering::SeqCst);
        let missing_diag: serde_json::Value = serde_json::from_str(
            &core.load_project_diagnostic_json_cancellable(&missing_text, &cancel),
        )
        .expect("missing diagnostic must be JSON");
        assert_eq!(missing_diag["code"], "project_not_found");
    }

    #[test]
    fn track_rename_and_remove_preserve_document_invariants() {
        let mut document = ProjectDocument::from_layout_json("Ops", 120.0, 48_000.0, "[]").unwrap();
        let first = document.add_track("Audio", "Audio").unwrap();
        let second = document.add_track("Bus", "Bus").unwrap();
        document.set_track_name(first, "Lead Vocal").unwrap();
        assert_eq!(
            document.tracks.iter().find(|t| t.id == first).unwrap().name,
            "Lead Vocal"
        );
        document.remove_track(first).unwrap();
        assert!(document.tracks.iter().all(|t| t.id != first));
        assert_eq!(document.tracks.len(), 1);
        assert!(document.tracks.iter().any(|t| t.id == second));
        assert!(document.validate().is_ok());
    }

    #[test]
    fn routing_edges_round_trip_with_project_layout() {
        let layout = r#"[
            {"id":7,"name":"Source","type":"Audio","regions":[],
             "feedback_routes":[{"source_id":7,"destination_id":8,"gain":0.5}]},
            {"id":8,"name":"Target","type":"Audio","regions":[],
             "sidechain_routes":[{"source_id":7,"destination_id":8,"plugin_index":1,"tap_point":0}]}
        ]"#;
        let document =
            ProjectDocument::from_layout_json("Routing", 120.0, 48_000.0, layout).unwrap();
        assert_eq!(document.feedback_routes.len(), 1);
        assert_eq!(document.feedback_routes[0].gain, 0.5);
        assert_eq!(document.sidechain_routes.len(), 1);
        let path = temp_path("routing");
        document.save_atomic(path.to_str().unwrap()).unwrap();
        let loaded = ProjectDocument::load(path.to_str().unwrap()).unwrap();
        assert_eq!(loaded.feedback_routes, document.feedback_routes);
        assert_eq!(loaded.sidechain_routes, document.sidechain_routes);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn audio_routes_round_trip_with_canonical_project_document() {
        let layout = r#"[
            {"id":21,"name":"Source","type":"Audio","regions":[]},
            {"id":22,"name":"Bus","type":"Bus","regions":[]}
        ]"#;
        let mut document =
            ProjectDocument::from_layout_json("Audio Routes", 120.0, 48_000.0, layout).unwrap();
        document.audio_routes.push(AudioRouteContract {
            source_id: 21,
            destination_id: 22,
            gain: 0.75,
            send: true,
            pre_fader: true,
            source_bus_index: 0,
            source_plugin_index: 0,
        });
        document.validate().unwrap();
        let path = temp_path("audio-routes");
        document.save_atomic(path.to_str().unwrap()).unwrap();
        let loaded = ProjectDocument::load(path.to_str().unwrap()).unwrap();
        assert_eq!(loaded.audio_routes, document.audio_routes);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn comping_contract_rejects_unknown_take_and_overlapping_segments() {
        let mut document = ProjectDocument::from_layout_json("Comp", 120.0, 48_000.0, "[]")
            .expect("empty project should be valid");
        document.comp_takes.push(CompTakeContract {
            id: 7,
            name: "Vocal take".into(),
            start_sample: 0,
            end_sample: 2_000,
            regions: Vec::new(),
            lane: false,
        });
        document.comp_segments = vec![
            CompSegmentContract {
                take_id: 7,
                start_sample: 0,
                length_samples: 1_000,
                crossfade_samples: 32,
            },
            CompSegmentContract {
                take_id: 8,
                start_sample: 1_000,
                length_samples: 1_000,
                crossfade_samples: 32,
            },
        ];
        assert!(document.validate().is_err());

        document.comp_segments[1].take_id = 7;
        document.comp_segments[1].start_sample = 900;
        assert!(document.validate().is_err());
    }

    #[test]
    fn region_pitch_and_warp_are_bounded() {
        let base = r#"[{"id":1,"name":"Audio","regions":[{"id":1,"path":"take.wav","start":0,"len":64,"warp_ratio":2.5,"pitch_semitones":0.0}]}]"#;
        assert!(ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, base).is_err());

        let valid = r#"[{"id":1,"name":"Audio","regions":[{"id":1,"path":"take.wav","start":0,"len":64,"warp_ratio":0.5,"pitch_semitones":24.0}]}]"#;
        let document = ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, valid).unwrap();
        assert_eq!(document.regions[0].warp_ratio, 0.5);
        assert_eq!(document.regions[0].pitch_semitones, 24.0);
        assert_eq!(document.regions[0].loop_count, 1);

        let looped = r#"[{"id":1,"name":"Audio","regions":[{"id":1,"path":"take.wav","start":0,"len":64,"loop_count":1024}]}]"#;
        let document = ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, looped).unwrap();
        assert_eq!(document.regions[0].loop_count, 1024);

        let invalid_loop = r#"[{"id":1,"name":"Audio","regions":[{"id":1,"path":"take.wav","start":0,"len":64,"loop_count":1025}]}]"#;
        assert!(ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, invalid_loop).is_err());
    }

    #[test]
    fn sandbox_plugin_metadata_round_trips_without_losing_state() {
        let layout = r#"[{"id":1,"name":"Vocal","plugin_types":[4294967295],"plugin_state_hex":["00a1ff"],"sandbox_plugin_paths":["/tmp/test.clap"],"sandbox_plugin_state_hex":["00a1ff"],"regions":[]}]"#;
        let document =
            ProjectDocument::from_layout_json("Sandbox", 120.0, 48_000.0, layout).unwrap();
        assert_eq!(document.tracks[0].plugin_types, vec![u32::MAX]);
        assert_eq!(
            document.tracks[0].sandbox_plugin_paths,
            vec!["/tmp/test.clap"]
        );
        assert_eq!(
            document.tracks[0].sandbox_plugin_states,
            vec![vec![0x00, 0xa1, 0xff]]
        );
        assert_eq!(document.plugin_instances.len(), 1);
        assert_eq!(document.plugin_instances[0].track_id, 1);
        assert_eq!(document.plugin_instances[0].format, PluginFormat::Clap);
        assert_eq!(document.plugin_instances[0].capability, "sandbox");
        let path = temp_path("json");
        document.save_atomic(path.to_str().unwrap()).unwrap();
        let loaded = ProjectDocument::load(path.to_str().unwrap()).unwrap();
        assert_eq!(loaded, document);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unknown_plugin_state_versions_fail_closed() {
        let layout = r#"[{"id":1,"name":"Vocal","plugin_types":[0],"plugin_state_hex":["00a1ff"],"plugin_state_versions":[2],"regions":[]}]"#;
        let error = ProjectDocument::from_layout_json("Versioned", 120.0, 48_000.0, layout)
            .expect_err("unknown plugin state versions must not be silently restored");
        assert!(error
            .to_string()
            .contains("unsupported plugin state version"));

        let legacy_layout = r#"[{"id":1,"name":"Vocal","plugin_types":[0],"plugin_state_hex":["00a1ff"],"regions":[]}]"#;
        let document = ProjectDocument::from_layout_json("Legacy", 120.0, 48_000.0, legacy_layout)
            .expect("legacy state without a version uses the current version");
        assert_eq!(
            document.tracks[0].plugin_state_versions,
            vec![PLUGIN_STATE_SCHEMA_VERSION]
        );

        let version_zero = r#"[{"id":1,"name":"Legacy","plugin_types":[0],"plugin_state_hex":["00a1ff"],"plugin_state_versions":[0],"regions":[]}]"#;
        let migrated = ProjectDocument::from_layout_json("Migrated", 120.0, 48_000.0, version_zero)
            .expect("version zero raw state should migrate to current metadata");
        assert_eq!(
            migrated.tracks[0].plugin_state_versions,
            vec![PLUGIN_STATE_SCHEMA_VERSION]
        );
    }

    #[test]
    fn malformed_or_inconsistent_projects_are_rejected() {
        assert!(ProjectDocument::from_layout_json("Demo", 128.0, 48_000.0, "not-json").is_err());
        let mut document = ProjectDocument {
            schema_version: PROJECT_SCHEMA_VERSION,
            contract_version: PROJECT_CONTRACT_VERSION,
            project_id: new_project_id(),
            metadata: ProjectMetadata {
                name: "Demo".into(),
                version: PROJECT_SCHEMA_VERSION,
                bpm: 128.0,
                tracks_count: 1,
                key_root: 0,
                scale_type: 0,
            },
            sample_rate: 48_000.0,
            master_gain: 1.0,
            cycle_start_sample: 0,
            cycle_end_sample: 0,
            cycle_enabled: false,
            punch_start_sample: None,
            punch_end_sample: None,
            punch_enabled: false,
            metronome_enabled: false,
            aux_track_ids: Vec::new(),
            comp_takes: Vec::new(),
            comp_segments: Vec::new(),
            tracks: vec![ProjectTrack {
                id: 1,
                name: "Track".into(),
                track_type: "Audio".into(),
                volume: 1.0,
                pan: 0.0,
                spatial_x: 0.0,
                spatial_y: 0.0,
                spatial_z: 0.0,
                midi_transpose: None,
                midi_velocity_shift: None,
                midi_velocity_scale: None,
                midi_velocity_compression: None,
                midi_velocity_limit: None,
                muted: false,
                solo: false,
                record_armed: false,
                phase_invert: false,
                follow_chord_track: false,
                color: None,
                hidden: false,
                input_monitor_mode: 0,
                deactivated: false,
                track_delay_samples: 0,
                volume_automation: Vec::new(),
                pan_automation: Vec::new(),
                track_delay_automation: Vec::new(),
                plugin_automation: Vec::new(),
                plugin_types: Vec::new(),
                plugin_bypasses: Vec::new(),
                plugin_parameter_values: Vec::new(),
                plugin_states: Vec::new(),
                plugin_gui_states: Vec::new(),
                plugin_state_versions: Vec::new(),
                sandbox_plugin_paths: Vec::new(),
                sandbox_plugin_states: Vec::new(),
                sandbox_plugin_state_versions: Vec::new(),
                expression_map: Vec::new(),
                expression_map_pro: None,
            }],
            regions: Vec::new(),
            plugin_instances: Vec::new(),
            midi_learn_mappings: Vec::new(),
            midi_notes: Vec::new(),
            chord_track: Vec::new(),
            midi_events: Vec::new(),
            tempo_events: Vec::new(),
            time_signature_events: Vec::new(),
            macro_mappings: Vec::new(),
            macro_values: Vec::new(),
            warp_markers: Vec::new(),
            render_targets: Vec::new(),
            freeze_artifacts: Vec::new(),
            sidechain_routes: Vec::new(),
            feedback_routes: Vec::new(),
            audio_routes: Vec::new(),
            audio_input_assignments: Vec::new(),
            step_sequencer_patterns: Vec::new(),
            openutau_vocals: Vec::new(),
            track_stacks: Vec::new(),
            track_stack_base_volumes: Vec::new(),
            markers: Vec::new(),
            repeat_sections: Vec::new(),
            drum_lane_names: Vec::new(),
            arranger_sections: Vec::new(),
            groove_templates: Vec::new(),
            hitpoints: Vec::new(),
            clip_controller_events: Vec::new(),
            vca_groups: Vec::new(),
            hardware_inserts: Vec::new(),
            control_room: None,
            mix_snapshots: Vec::new(),
            ara2_document: None,
            key_signature_events: Vec::new(),
            track_versions: Vec::new(),
            audio_track_versions: Vec::new(),
            score_system_breaks: Vec::new(),
            score_page_breaks: Vec::new(),
            score_publication: Default::default(),
            workspace_layouts: Default::default(),
        };
        document.metadata.tracks_count = 2;
        assert!(document.validate().is_err());
    }
