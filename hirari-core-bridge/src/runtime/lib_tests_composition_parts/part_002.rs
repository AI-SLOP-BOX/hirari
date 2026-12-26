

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
