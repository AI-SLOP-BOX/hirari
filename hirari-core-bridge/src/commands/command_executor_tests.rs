use super::execute;
use crate::command_api::{validate, CommandAction, CommandDocument, Permission, ValidatedCommand};
use crate::HirariCore;

#[test]
fn project_inspect_exposes_midi_and_chord_state() {
    let core = HirariCore::new().expect("core must initialize");
    let command = validate(CommandDocument {
        schema_version: 1,
        command_version: 1,
        transaction: "inspect-project".into(),
        permission: Permission::ReadOnly,
        expected_generation: None,
        expected_audio_generation: None,
        actions: vec![CommandAction::ProjectInspect],
    })
    .expect("project inspection must validate");
    let report = execute(&core, &command).expect("project inspection must execute");
    let result = &report.results[0];
    assert!(result
        .get("midi_notes")
        .is_some_and(|value| value.is_array()));
    assert!(result
        .get("chord_track")
        .is_some_and(|value| value.is_array()));
    assert!(result
        .get("vca_groups")
        .is_some_and(|value| value.is_array()));
    assert!(result
        .get("track_stacks")
        .is_some_and(|value| value.is_array()));
    assert!(result
        .get("macro_mappings")
        .is_some_and(|value| value.is_array()));
}

#[test]
fn set_midi_note_applies_vocal_articulation_metadata() {
    let core = HirariCore::new().expect("core must initialize");
    let command = validate(CommandDocument {
        schema_version: 1,
        command_version: 1,
        transaction: "vocal-note".into(),
        permission: Permission::ProjectWrite,
        expected_generation: Some(core.project_generation()),
        expected_audio_generation: Some(core.audio_config_generation()),
        actions: vec![CommandAction::SetMidiNote {
            track_id: 1,
            pitch: 60,
            velocity: 100,
            start_sample: 0,
            length_samples: 48_000,
            lyric: "la".into(),
            phoneme: "a".into(),
            pitch_curve_cents: vec![0, 20, -10],
            vibrato_depth_cents: 32,
            portamento_samples: 960,
        }],
    })
    .expect("vocal note command must validate");
    execute(&core, &command).expect("vocal note command must execute");
    let notes: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
    assert_eq!(notes[0]["phoneme"], "a");
    assert_eq!(
        notes[0]["pitch_curve_cents"],
        serde_json::json!([0, 20, -10])
    );
    assert_eq!(notes[0]["vibrato_depth_cents"], 32);
    assert_eq!(notes[0]["portamento_samples"], 960);
    core.undo();
    let after_undo: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
    assert_ne!(after_undo[0]["phoneme"], "a");
    core.redo();
    let after_redo: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
    assert_eq!(after_redo[0]["phoneme"], "a");
    assert_eq!(after_redo[0]["vibrato_depth_cents"], 32);
}

#[test]
fn logical_editor_rule_executes_through_command_and_undo() {
    let core = HirariCore::new().expect("core must initialize");
    let add = validate(CommandDocument {
        schema_version: 1,
        command_version: 1,
        transaction: "logical-editor-seed".into(),
        permission: Permission::ProjectWrite,
        expected_generation: Some(core.project_generation()),
        expected_audio_generation: Some(core.audio_config_generation()),
        actions: vec![CommandAction::SetMidiNote {
            track_id: 1,
            pitch: 60,
            velocity: 40,
            start_sample: 0,
            length_samples: 480,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            portamento_samples: 0,
        }],
    })
    .unwrap();
    execute(&core, &add).unwrap();
    let rule = crate::midi_logical_editor::MidiLogicalRule {
        predicate: crate::midi_logical_editor::MidiNotePredicate {
            track_id: Some(1),
            ..Default::default()
        },
        transforms: vec![
            crate::midi_logical_editor::MidiNoteTransform::Transpose { semitones: 12 },
            crate::midi_logical_editor::MidiNoteTransform::SetVelocity { velocity: 100 },
        ],
    };
    let command = validate(CommandDocument {
        schema_version: 1,
        command_version: 1,
        transaction: "logical-editor".into(),
        permission: Permission::ProjectWrite,
        expected_generation: Some(core.project_generation()),
        expected_audio_generation: Some(core.audio_config_generation()),
        actions: vec![CommandAction::ApplyMidiLogicalRule { rule }],
    })
    .unwrap();
    let report = execute(&core, &command).unwrap();
    assert_eq!(report.results[0]["changed"], 1);
    let notes: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
    assert_eq!(notes[0]["pitch"], 72);
    assert_eq!(notes[0]["velocity"], 100);
    core.undo();
    let restored: serde_json::Value = serde_json::from_str(&core.midi_notes_json()).unwrap();
    assert_eq!(restored[0]["pitch"], 60);
    assert_eq!(restored[0]["velocity"], 40);
}

#[test]
fn mix_snapshot_commands_capture_and_diff_states() {
    let core = HirariCore::new().expect("core must initialize");
    let capture = |name: &str, states| {
        validate(CommandDocument {
            schema_version: 1,
            command_version: 1,
            transaction: format!("snapshot-{name}"),
            permission: Permission::ProjectWrite,
            expected_generation: Some(core.project_generation()),
            expected_audio_generation: Some(core.audio_config_generation()),
            actions: vec![CommandAction::TakeMixSnapshot {
                name: name.into(),
                states,
            }],
        })
        .unwrap()
    };
    execute(
        &core,
        &capture("A", std::collections::HashMap::from([(1, 0.5)])),
    )
    .unwrap();
    execute(
        &core,
        &capture("B", std::collections::HashMap::from([(1, 0.8), (2, 0.2)])),
    )
    .unwrap();
    let command = validate(CommandDocument {
        schema_version: 1,
        command_version: 1,
        transaction: "snapshot-diff".into(),
        permission: Permission::ReadOnly,
        expected_generation: None,
        expected_audio_generation: None,
        actions: vec![CommandAction::DiffMixSnapshots {
            first: 0,
            second: 1,
        }],
    })
    .unwrap();
    let report = execute(&core, &command).unwrap();
    assert_eq!(report.results[0]["diff"].as_array().unwrap().len(), 2);
    let recall = validate(CommandDocument {
        schema_version: 1,
        command_version: 1,
        transaction: "snapshot-recall".into(),
        permission: Permission::ReadOnly,
        expected_generation: None,
        expected_audio_generation: None,
        actions: vec![CommandAction::RecallMixSnapshot { index: 1 }],
    })
    .unwrap();
    let recalled = execute(&core, &recall).unwrap();
    assert!((recalled.results[0]["states"]["2"].as_f64().unwrap() - 0.2).abs() < 1.0e-5);
}

#[test]
fn vocal_pitch_preview_is_read_only_and_bounded() {
    let core = HirariCore::new().expect("core must initialize");
    let command = validate(CommandDocument {
        schema_version: 1,
        command_version: 1,
        transaction: "vocal-preview".into(),
        permission: Permission::ReadOnly,
        expected_generation: None,
        expected_audio_generation: None,
        actions: vec![CommandAction::PreviewVocalPitchCorrection {
            samples: vec![0.1, -0.1, 0.1, -0.1],
            sample_rate: 48_000.0,
            speed: 0.75,
            timing_ratio: 2.0,
        }],
    })
    .expect("vocal preview must validate");
    let before = core.project_generation();
    let report = execute(&core, &command).expect("vocal preview must execute");
    assert_eq!(core.project_generation(), before);
    assert_eq!(
        report.results[0]["operation"],
        "preview_vocal_pitch_correction"
    );
    assert_eq!(report.results[0]["timing_ratio"], 2.0);
    assert_eq!(report.results[0]["samples"].as_array().unwrap().len(), 8);
}

fn rollback_test_command(
    core: &HirariCore,
    transaction: &str,
    actions: Vec<CommandAction>,
) -> ValidatedCommand {
    validate(CommandDocument {
        schema_version: 1,
        command_version: 1,
        transaction: transaction.into(),
        permission: Permission::ProjectWrite,
        expected_generation: Some(core.project_generation()),
        expected_audio_generation: Some(core.audio_config_generation()),
        actions,
    })
    .expect("rollback test command must validate")
}

/// (marker_history, marker_redo, chord_history, chord_redo) lengths.
fn history_lens(core: &HirariCore) -> (usize, usize, usize, usize) {
    (
        core.marker_history.lock().unwrap().len(),
        core.marker_redo_history.lock().unwrap().len(),
        core.chord_history.lock().unwrap().len(),
        core.chord_redo_history.lock().unwrap().len(),
    )
}

/// Seed one marker and one chord through the recording mutators, then
/// mirror their top history entries onto the redo stacks (the state an
/// undo leaves behind). Returns the pre-command table snapshots.
fn seed_marker_and_chord(core: &HirariCore) -> (String, String) {
    assert!(core.upsert_marker(10, "SEED", 2.0, "#112233"));
    assert!(core.add_chord_event(0, 0, vec![0, 4, 7], "C"));
    let marker_entry = core
        .marker_history
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("seed marker history entry");
    core.marker_redo_history.lock().unwrap().push(marker_entry);
    let chord_entry = core
        .chord_history
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("seed chord history entry");
    core.chord_redo_history.lock().unwrap().push(chord_entry);
    (core.markers_json(), core.chord_track_json())
}

fn marker_beat(core: &HirariCore, marker_id: u64) -> Option<f64> {
    let markers: serde_json::Value = serde_json::from_str(&core.markers_json()).unwrap();
    markers
        .as_array()
        .expect("markers array")
        .iter()
        .find(|marker| marker["id"].as_u64() == Some(marker_id))
        .and_then(|marker| marker["beat"].as_f64())
}

fn chord_names(core: &HirariCore) -> Vec<String> {
    let chords: serde_json::Value = serde_json::from_str(&core.chord_track_json()).unwrap();
    chords
        .as_array()
        .expect("chords array")
        .iter()
        .filter_map(|chord| chord["name"].as_str().map(str::to_owned))
        .collect()
}

fn attempt_actions() -> Vec<CommandAction> {
    vec![
        // Upsert, then re-upsert the same id at a new beat (the command
        // surface's move), then a chord add — all recorded before the
        // final action fails at dispatch.
        CommandAction::UpsertMarker {
            marker_id: 77,
            label: "TRY".into(),
            beat: 4.0,
            color: "#445566".into(),
            end_beat: None,
        },
        CommandAction::UpsertMarker {
            marker_id: 77,
            label: "TRY".into(),
            beat: 8.0,
            color: "#445566".into(),
            end_beat: None,
        },
        CommandAction::AddChordEvent {
            tick: 480,
            root: 2,
            intervals: vec![0, 3, 7],
            name: "Dm".into(),
        },
        CommandAction::DeleteMarker { marker_id: 999_999 },
    ]
}

#[test]
fn failed_command_rolls_back_marker_chord_tables_and_histories() {
    let core = HirariCore::new().expect("core must initialize");
    let (markers_before, chords_before) = seed_marker_and_chord(&core);
    let lens_before = history_lens(&core);
    assert_eq!(lens_before, (1, 1, 1, 1));
    let undo_before = core.undo_depth();

    let command = rollback_test_command(&core, "rollback-marker-chord", attempt_actions());
    let error =
        execute(&core, &command).expect_err("command with a missing-marker delete must fail");
    assert_eq!(error.code, "transaction_apply_failed");
    assert!(
        error.message.contains("marker_restore=true"),
        "{}",
        error.message
    );
    assert!(
        error.message.contains("chord_restore=true"),
        "{}",
        error.message
    );
    assert!(
        error.message.contains("history_restore=true"),
        "{}",
        error.message
    );

    // Tables and all four history stacks are exactly as pre-command: the
    // attempt entries are gone and the pre-command redo stacks survived
    // (recording during the attempt had cleared them).
    assert_eq!(core.markers_json(), markers_before);
    assert_eq!(core.chord_track_json(), chords_before);
    assert_eq!(history_lens(&core), lens_before);
    assert_eq!(core.undo_depth(), undo_before);
    {
        let history = core.marker_history.lock().unwrap();
        let top = history.last().expect("seed marker entry survives");
        assert_eq!(serde_json::to_string(&top.after).unwrap(), markers_before);
        assert_eq!(top.after.iter().filter(|marker| marker.id == 77).count(), 0);
    }
    {
        let history = core.chord_history.lock().unwrap();
        let top = history.last().expect("seed chord entry survives");
        assert_eq!(serde_json::to_string(&top.after).unwrap(), chords_before);
    }

    // A later undo/redo cycle replays only the seed edits; the rolled-back
    // upsert/move and chord add must not be resurrected.
    core.undo();
    core.redo();
    assert_eq!(core.markers_json(), markers_before);
    assert_eq!(core.chord_track_json(), chords_before);
    assert_eq!(marker_beat(&core, 77), None);
    assert_eq!(chord_names(&core), vec!["C".to_owned()]);
}

#[test]
fn successful_command_keeps_marker_chord_histories_and_undo_redo() {
    let core = HirariCore::new().expect("core must initialize");
    let (markers_before, chords_before) = seed_marker_and_chord(&core);
    assert_eq!(history_lens(&core), (1, 1, 1, 1));

    let mut actions = attempt_actions();
    actions.pop(); // drop the failing delete: the rest must commit as-is
    let command = rollback_test_command(&core, "commit-marker-chord", actions);
    let report = execute(&core, &command).expect("marker/chord command must execute");
    assert_eq!(report.applied, 3);
    assert_ne!(core.markers_json(), markers_before);
    assert_eq!(marker_beat(&core, 77), Some(8.0));
    assert_eq!(chord_names(&core), vec!["C".to_owned(), "Dm".to_owned()]);
    // Attempt entries are retained; recording cleared both redo stacks.
    assert_eq!(history_lens(&core), (3, 0, 2, 0));

    // Native depth is 0, so undo/redo replay the snapshot stacks: undo
    // steps the marker move back to beat 4 and drops the added chord,
    // redo restores both attempt results.
    core.undo();
    assert_eq!(marker_beat(&core, 77), Some(4.0));
    assert_eq!(core.chord_track_json(), chords_before);
    core.redo();
    assert_eq!(marker_beat(&core, 77), Some(8.0));
    assert_eq!(chord_names(&core), vec!["C".to_owned(), "Dm".to_owned()]);
}

#[test]
fn failed_command_with_mid_attempt_undo_restores_tables_and_histories() {
    let core = HirariCore::new().expect("core must initialize");
    let (markers_before, chords_before) = seed_marker_and_chord(&core);
    let lens_before = history_lens(&core);
    assert_eq!(lens_before, (1, 1, 1, 1));

    // The Undo action pops the seed chord entry onto the chord redo stack
    // mid-attempt; the later chord add clears that redo stack again.
    // Rollback must still restore the exact entry-time stacks.
    let command = rollback_test_command(
        &core,
        "rollback-mid-attempt-undo",
        vec![
            CommandAction::UpsertMarker {
                marker_id: 77,
                label: "TRY".into(),
                beat: 4.0,
                color: "#445566".into(),
                end_beat: None,
            },
            CommandAction::Undo,
            CommandAction::AddChordEvent {
                tick: 480,
                root: 2,
                intervals: vec![0, 3, 7],
                name: "Dm".into(),
            },
            CommandAction::DeleteMarker { marker_id: 999_999 },
        ],
    );
    let error =
        execute(&core, &command).expect_err("command with a missing-marker delete must fail");
    assert_eq!(error.code, "transaction_apply_failed");
    assert!(
        error.message.contains("history_restore=true"),
        "{}",
        error.message
    );
    assert_eq!(core.markers_json(), markers_before);
    assert_eq!(core.chord_track_json(), chords_before);
    assert_eq!(history_lens(&core), lens_before);

    core.undo();
    core.redo();
    assert_eq!(core.markers_json(), markers_before);
    assert_eq!(core.chord_track_json(), chords_before);
    assert_eq!(marker_beat(&core, 77), None);
    assert_eq!(chord_names(&core), vec!["C".to_owned()]);
}

#[test]
fn failed_command_rolls_back_comping_table_and_histories() {
    // Batch-402 declared residual, completed in batch 418: comping
    // actions recorded during a failed attempt must not survive —
    // neither the registered take in the orchestrator nor its
    // history entries.
    let core = HirariCore::new().expect("core must initialize");
    assert!(core.register_comp_take(7, "Take A", 0, 48_000));
    let comping_before = core.comping_snapshot_json();
    // Seed history + redo deterministically (synthetic entries over
    // the current orchestrator, mirroring the marker seed pattern).
    let current = core.comping.lock().unwrap().clone();
    let seed_entry = crate::CompingHistoryEntry {
        before: current.clone(),
        after: current,
        native_undo_depth: Some(0),
    };
    core.comping_history
        .lock()
        .unwrap()
        .push(seed_entry.clone());
    core.comping_redo_history.lock().unwrap().push(seed_entry);
    let comping_lens = (
        core.comping_history.lock().unwrap().len(),
        core.comping_redo_history.lock().unwrap().len(),
    );
    assert!(
        comping_lens.0 >= 1 && comping_lens.1 == 1,
        "seed must leave comping history non-empty and redo armed: {comping_lens:?}"
    );

    let command = rollback_test_command(
        &core,
        "rollback-comping",
        vec![
            CommandAction::RegisterCompTake {
                take_id: 8,
                name: "ZZTRYZZ".into(),
                start_sample: 0,
                end_sample: 48_000,
            },
            CommandAction::DeleteMarker { marker_id: 999_999 },
        ],
    );
    let error =
        execute(&core, &command).expect_err("command with a missing-marker delete must fail");
    assert_eq!(error.code, "transaction_apply_failed");
    assert!(
        error.message.contains("comping_restore=true"),
        "{}",
        error.message
    );
    assert!(
        error.message.contains("history_restore=true"),
        "{}",
        error.message
    );

    assert_eq!(
        core.comping_snapshot_json(),
        comping_before,
        "attempt take must be rolled back out of the orchestrator"
    );
    assert!(
        !core.comping_snapshot_json().contains("ZZTRYZZ"),
        "attempt take name must not survive rollback"
    );
    assert_eq!(
        (
            core.comping_history.lock().unwrap().len(),
            core.comping_redo_history.lock().unwrap().len(),
        ),
        comping_lens,
        "comping history/redo stacks must be exactly pre-command"
    );
}
