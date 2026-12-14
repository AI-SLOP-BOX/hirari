#[test]
fn midi_authoring_history_does_not_follow_reused_native_depths() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(0, 60, 0, "base")],
        false
    ));
    assert!(core.set_midi_note_lyric(0, 60, 100, 0, 480, "first"));
    let first = core.midi_notes_json();
    assert!(core.set_midi_note_lyric(0, 60, 100, 0, 480, "second"));

    core.undo();
    assert_eq!(core.midi_notes_json(), first);

    // A new native branch invalidates the redo entry for "second". Its old
    // sidecar must not be selected merely because the numeric depth repeats.
    assert!(core.set_tempo(91.0));
    let depth = core.undo_depth();
    let undo: serde_json::Value =
        serde_json::from_str(&core.undo_diagnostic_json()).expect("undo diagnostic must be JSON");
    assert_eq!(undo["ok"], true);
    assert_eq!(core.undo_depth(), depth - 1);
    assert_eq!(core.midi_notes_json(), first);

    core.redo();
    assert_eq!(core.midi_notes_json(), first);
    core.undo();
    assert_eq!(core.midi_notes_json(), first);
    let redo: serde_json::Value =
        serde_json::from_str(&core.redo_diagnostic_json()).expect("redo diagnostic must be JSON");
    assert_eq!(redo["ok"], true);
    assert_eq!(core.undo_depth(), depth);
    assert_eq!(core.midi_notes_json(), first);
}

#[test]
fn midi_sidecars_follow_live_native_entries_instead_of_insertion_count() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(0, 60, 0, "base")],
        false
    ));
    assert!(core.set_midi_note_lyric(0, 60, 100, 0, 480, "first"));
    let first = core.midi_notes_json();
    let first_entry_id = core.midi_lyric_history.lock().unwrap()[0].native_entry_id;

    // Each branch creates and then undoes one native entry. The undo stack
    // stays at depth one, so "first" remains live even after many sidecars
    // have been created and invalidated.
    for index in 0..128 {
        assert!(core.set_midi_note_lyric(
            0,
            60,
            100,
            0,
            480,
            &format!("branch-{index}"),
        ));
        core.undo();
        assert_eq!(core.midi_notes_json(), first);
    }
    assert_eq!(core.undo_depth(), 1);
    let history = core.midi_lyric_history.lock().unwrap();
    assert_eq!(history.len(), 2);
    assert!(history.iter().any(|entry| entry.native_entry_id == first_entry_id));
    drop(history);

    core.undo();
    let notes: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("MIDI JSON must be valid");
    assert_eq!(notes[0]["lyric"], "base");
    core.redo();
    assert_eq!(core.midi_notes_json(), first);
}

#[test]
fn midi_sidecars_do_not_attach_to_interleaved_non_midi_entries() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(1, 60, 0, "base")],
        false
    ));
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "first"));
    let first = core.midi_notes_json();
    let first_entry_id = core.midi_lyric_history.lock().unwrap()[0].native_entry_id;

    assert!(core.set_tempo(91.0));
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "second"));
    let second = core.midi_notes_json();
    let history = core.midi_lyric_history.lock().unwrap();
    assert_eq!(history.len(), 2);
    let second_entry_id = history[1].native_entry_id;
    assert_ne!(first_entry_id, second_entry_id);
    assert!(core.engine_opt().unwrap().undo_live_entry_ids().contains(&first_entry_id));
    assert!(core.engine_opt().unwrap().undo_live_entry_ids().contains(&second_entry_id));
    drop(history);

    core.undo();
    assert_eq!(core.midi_notes_json(), first);
    assert_eq!(core.get_tempo(), 91.0);
    core.undo();
    assert_eq!(core.midi_notes_json(), first);
    assert_ne!(core.get_tempo(), 91.0);
    core.redo();
    assert_eq!(core.get_tempo(), 91.0);
    assert_eq!(core.midi_notes_json(), first);
    core.redo();
    assert_eq!(core.midi_notes_json(), second);
}

#[test]
fn nested_midi_transaction_restores_the_original_authoring_baseline() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(1, 60, 0, "base")],
        false
    ));
    let base = core.midi_notes_json();

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "first"));
    assert_eq!(
        core.set_midi_note_checked(1, 60, 110, 0, 480),
        crate::midi_note_edit::MidiNoteUpsertResult::Accepted
    );
    core.begin_undo_transaction("Edit MIDI Notes");
    assert_eq!(core.midi_notes_json(), base);
    assert!(core.midi_note_transaction_before.lock().unwrap().is_some());

    assert!(core.set_midi_note_lyric(1, 60, 120, 0, 480, "second"));
    assert!(core.end_undo_transaction());
    let second = core.midi_notes_json();
    core.undo();
    assert_eq!(core.midi_notes_json(), base);
    core.redo();
    assert_eq!(core.midi_notes_json(), second);
}

#[test]
fn identical_midi_replacement_and_unchanged_transaction_do_not_create_sidecars() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let notes = vec![midi_contract(1, 60, 0, "base")];
    assert!(core.replace_midi_note_contracts(notes.clone(), false));
    assert!(core.replace_midi_note_contracts(notes, true));
    assert_eq!(core.undo_depth(), 0);
    assert!(core.midi_lyric_history.lock().unwrap().is_empty());

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.set_tempo(91.0));
    assert!(core.end_undo_transaction());
    assert_eq!(core.undo_depth(), 1);
    assert!(core.midi_lyric_history.lock().unwrap().is_empty());
}

#[test]
fn empty_midi_transaction_preserves_the_existing_authoring_history_entry() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(0, 60, 0, "base")],
        false
    ));
    assert!(core.set_midi_note_lyric(0, 60, 100, 0, 480, "first"));
    let first = core.midi_notes_json();
    let depth = core.undo_depth();
    let sidecars = core.midi_lyric_history.lock().unwrap().len();
    assert_eq!(sidecars, 1);

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.end_undo_transaction());
    assert_eq!(core.undo_depth(), depth);
    assert_eq!(core.midi_lyric_history.lock().unwrap().len(), sidecars);

    core.undo();
    let notes: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("MIDI JSON must be valid");
    assert_eq!(notes[0]["lyric"], "base");
    core.redo();
    assert_eq!(core.midi_notes_json(), first);
}

#[test]
fn new_project_clears_unfinished_midi_authoring_transaction() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(1, 60, 0, "old project")],
        false
    ));
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "old undo entry"));
    assert_eq!(core.undo_depth(), 1);
    assert_eq!(core.midi_lyric_history.lock().unwrap().len(), 1);
    assert_eq!(core.midi_notes_snapshot().len(), 10);
    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.midi_note_transaction_before.lock().unwrap().is_some());

    core.new_project();
    assert!(core.midi_note_transaction_before.lock().unwrap().is_none());
    assert!(core.midi_notes_snapshot().is_empty());
    assert!(core.midi_lyric_history.lock().unwrap().is_empty());
    assert_eq!(core.undo_depth(), 0);
    assert_eq!(core.midi_notes_json(), "[]");

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.engine_opt().unwrap().is_undo_transaction_active());
    assert!(core.abort_undo_transaction());
}

#[test]
fn missing_native_transaction_discards_stale_midi_authoring_baseline() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(1, 60, 0, "base")],
        false
    ));

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "first"));
    let first = core.midi_notes_json();
    core.engine_opt().unwrap().clear_undo_history();
    assert!(core.midi_note_transaction_before.lock().unwrap().is_some());

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.engine_opt().unwrap().is_undo_transaction_active());
    assert!(core.set_midi_note_lyric(1, 60, 110, 0, 480, "second"));
    assert!(core.end_undo_transaction());
    let second = core.midi_notes_json();

    core.undo();
    assert_eq!(core.midi_notes_json(), first);
    core.redo();
    assert_eq!(core.midi_notes_json(), second);
}

#[test]
fn ending_midi_transaction_after_history_clear_does_not_create_a_phantom_step() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(1, 60, 0, "base")],
        false
    ));

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "first"));
    let first = core.midi_notes_json();
    core.engine_opt().unwrap().clear_undo_history();

    assert!(!core.end_undo_transaction());
    assert!(core.midi_note_transaction_before.lock().unwrap().is_none());
    assert_eq!(core.undo_depth(), 0);
    assert!(core.midi_lyric_history.lock().unwrap().is_empty());
    assert_eq!(core.midi_notes_json(), first);

    // The edit intentionally discarded by clear_undo_history stays visible,
    // but the next edit must still receive a usable undo anchor.
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "second"));
    assert_eq!(core.undo_depth(), 1);
    core.undo();
    assert_eq!(core.midi_notes_json(), first);
}

#[test]
fn aborting_midi_transaction_after_history_clear_discards_the_stale_baseline() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(1, 60, 0, "base")],
        false
    ));

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "first"));
    let first = core.midi_notes_json();
    core.engine_opt().unwrap().clear_undo_history();

    // History clear already ended the native transaction, so abort is
    // the leak-safe idempotent cleanup (returns true) that discards
    // the stale baseline — previously it reported failure and left
    // the baseline to poison the next transaction.
    assert!(core.abort_undo_transaction());
    assert!(core.midi_note_transaction_before.lock().unwrap().is_none());
    assert_eq!(core.midi_notes_json(), first);
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "second"));
    assert_eq!(core.undo_depth(), 1);
    core.undo();
    assert_eq!(core.midi_notes_json(), first);
}

#[test]
fn project_load_clears_midi_transaction_before_hydrating_loaded_notes() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(track, 60, 0, "loaded project")],
        false
    ));
    let saved = core.midi_notes_json();
    let path = std::env::temp_dir().join(format!(
        "hirari-midi-transaction-load-{}-{}.hirari",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    core.save_project_v2(path.to_str().unwrap(), "MIDI Transaction", 120.0)
        .expect("project save must succeed");

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.set_midi_note_lyric(track, 60, 100, 0, 480, "unfinished edit"));
    assert!(core.midi_note_transaction_before.lock().unwrap().is_some());
    core.load_project_v2(path.to_str().unwrap())
        .expect("project load must succeed");

    assert!(core.midi_note_transaction_before.lock().unwrap().is_none());
    assert_eq!(core.undo_depth(), 0);
    assert!(core.midi_lyric_history.lock().unwrap().is_empty());
    assert_eq!(core.midi_notes_json(), saved);
    assert!(core.set_midi_note_lyric(track, 60, 100, 0, 480, "after load"));
    assert_eq!(core.undo_depth(), 1);
    core.undo();
    assert_eq!(core.midi_notes_json(), saved);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}.control-room.json", path.display()));
    let _ = std::fs::remove_file(format!("{}.ui-midi-notes.json", path.display()));
}

#[test]
fn identical_contracts_reconcile_diverged_native_midi_state() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let authored = vec![midi_contract(1, 60, 0, "authored")];
    assert!(core.replace_midi_note_contracts(authored.clone(), false));

    let diverged = vec![1_u64, 64, 100, 0, 0, 480, 100, 0, 0, 0];
    assert!(core.replace_midi_notes(diverged, false));
    assert_eq!(core.midi_notes_snapshot()[1], 64);
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), authored);

    assert!(core.replace_midi_note_contracts(authored.clone(), true));
    assert_eq!(core.midi_notes_snapshot()[1], 60);
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), authored);
    assert_eq!(core.undo_depth(), 1);

    core.undo();
    assert_eq!(core.midi_notes_snapshot()[1], 64);
    let restored: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("MIDI JSON must be valid");
    assert_eq!(restored[0]["pitch"], 64);
    core.redo();
    assert_eq!(core.midi_notes_snapshot()[1], 60);
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), authored);
}

#[test]
fn arbitrary_named_midi_transaction_captures_a_lazy_authoring_baseline() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.replace_midi_note_contracts(
        vec![midi_contract(1, 60, 0, "base")],
        false
    ));
    let base = core.midi_notes_json();

    core.begin_undo_transaction("Insert Retrospective MIDI");
    assert!(core.midi_note_transaction_before.lock().unwrap().is_none());
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "first"));
    assert!(core.midi_note_transaction_before.lock().unwrap().is_some());
    assert!(core.end_undo_transaction());
    let first = core.midi_notes_json();

    core.undo();
    assert_eq!(core.midi_notes_json(), base);
    core.redo();
    assert_eq!(core.midi_notes_json(), first);
}

#[test]
fn failed_project_load_restores_realtime_and_authoring_midi_state() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    let mut old_note = midi_contract(track, 60, 0, "old project");
    old_note.vibrato_rate_millihz = 6_500;
    assert!(core.replace_midi_note_contracts(vec![old_note.clone()], false));
    let old_native = core.midi_notes_snapshot();
    let old_rates = core.midi_vibrato_rates.lock().unwrap().clone();

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let old_path = std::env::temp_dir().join(format!(
        "hirari-midi-rollback-old-{}-{timestamp}.hirari",
        std::process::id()
    ));
    let candidate_path = std::env::temp_dir().join(format!(
        "hirari-midi-rollback-candidate-{}-{timestamp}.hirari",
        std::process::id()
    ));
    core.save_project_v2(old_path.to_str().unwrap(), "MIDI Rollback", 120.0)
        .expect("project save must succeed");

    let mut candidate = crate::ProjectDocument::load(old_path.to_str().unwrap())
        .expect("saved project document must load");
    let candidate_note = candidate
        .midi_notes
        .iter_mut()
        .find(|note| note.track_id == track)
        .expect("saved MIDI note must exist");
    candidate_note.pitch = 64;
    candidate_note.lyric = "candidate project".to_owned();
    candidate_note.vibrato_rate_millihz = 8_000;
    let mut control_room = crate::control_room::ControlRoomState::default();
    control_room.cues.push(crate::control_room::ControlRoomCueState {
        id: 1,
        gain: 1.0,
        enabled: true,
        bus_track_id: Some(999_999),
        output_channel: None,
        click_enabled: false,
    });
    candidate.control_room = Some(control_room);
    // Save admission now refuses a Cue on a non-bus track. Write the hand-
    // crafted invalid document directly so this test still exercises the
    // candidate-publication rollback on the loader's late validation.
    let bytes = serde_json::to_vec_pretty(&candidate).expect("candidate must serialize");
    std::fs::write(&candidate_path, bytes).expect("candidate file must be writable");

    // Enter an authoring transaction so rollback also has to discard its
    // baseline rather than attaching the old project to candidate history.
    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.set_midi_note_lyric(track, 60, 100, 0, 480, "unfinished edit"));
    assert!(core.midi_note_transaction_before.lock().unwrap().is_some());
    let before_load_json = core.midi_notes_json();
    let before_pending = core.midi_note_transaction_before.lock().unwrap().clone();
    let before_history = core.midi_lyric_history.lock().unwrap().clone();
    let before_undo_depth = core.undo_depth();

    let error = core
        .load_project_v2(candidate_path.to_str().unwrap())
        .expect_err("unknown Cue bus must fail after candidate MIDI publication");
    let message = error.to_string();
    assert!(
        message.contains("Control Room Cue") && message.contains("non-bus track"),
        "unexpected load error: {error:#}"
    );
    assert_eq!(core.midi_notes_snapshot(), old_native);
    assert_eq!(core.midi_notes_json(), before_load_json);
    assert_eq!(*core.midi_vibrato_rates.lock().unwrap(), old_rates);
    assert_eq!(
        *core.midi_note_transaction_before.lock().unwrap(),
        before_pending
    );
    assert_eq!(*core.midi_lyric_history.lock().unwrap(), before_history);
    assert_eq!(core.undo_depth(), before_undo_depth);
    assert!(core.end_undo_transaction());

    for path in [&old_path, &candidate_path] {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(format!("{}.control-room.json", path.display()));
        let _ = std::fs::remove_file(format!("{}.midi-events.json", path.display()));
        let _ = std::fs::remove_file(format!("{}.ui-midi-notes.json", path.display()));
    }
}

#[test]
fn repeat_count_expands_in_packed_snapshot() {
    // Batch 471: the engine-visible pack expands repeat_count
    // into equal strikes; the authoring mirror keeps one note.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let mut note = midi_contract(0, 60, 0, "");
    note.length_samples = 4800;
    note.repeat_count = 4;
    assert!(core.replace_midi_note_contracts(vec![note], false));
    let packed = core.midi_notes_snapshot();
    assert_eq!(packed.len(), 40, "four strikes of ten fields: {packed:?}");
    let starts: Vec<u64> = packed.chunks_exact(10).map(|chunk| chunk[4]).collect();
    assert_eq!(starts, vec![0, 1200, 2400, 3600]);
    assert!(packed.chunks_exact(10).all(|chunk| chunk[5] == 1200));
    let notes: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
    let notes = notes.as_array().expect("notes array");
    assert_eq!(notes.len(), 1, "authoring mirror keeps one contract");
    assert_eq!(notes[0]["repeat_count"], 4);

    // Repeat 1 is the identity pack.
    let mut single = midi_contract(0, 65, 9600, "");
    single.length_samples = 4800;
    assert!(core.replace_midi_note_contracts(vec![single], false));
    assert_eq!(core.midi_notes_snapshot().len(), 10);
}

#[test]
fn key_signature_timeline_upsert_restore_and_clear() {
    // Batch 477 core mirror: upsert keeps canonical order,
    // same-beat replaces, restore validates, at-beat resolves
    // against the derived project key, new_project clears.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert_eq!(core.key_signature_events_json(), "[]");
    assert!(core.set_key_signature_event(8.0, -2, true));
    assert!(core.set_key_signature_event(4.0, 1, false));
    assert!(core.set_key_signature_event(8.0, -1, false), "same beat replaces");
    let events: serde_json::Value =
        serde_json::from_str(&core.key_signature_events_json()).unwrap();
    assert_eq!(events.as_array().unwrap().len(), 2);
    assert_eq!(events[0]["beat"], 4.0);
    assert_eq!(events[1]["fifths"], -1);
    assert_eq!(events[1]["minor"], false);
    // at-beat resolution (fallback = derived project key, C major here)
    let fallback = core.key_signature();
    assert_eq!(core.key_signature_at_beat(0.0), fallback);
    assert_eq!(
        core.key_signature_at_beat(4.0),
        crate::project_contracts::KeySignatureContract::from_fifths(
            1,
            crate::project_contracts::KeySignatureMode::Major,
        )
        .unwrap()
    );
    assert_eq!(
        core.key_signature_at_beat(99.0),
        crate::project_contracts::KeySignatureContract::from_fifths(
            -1,
            crate::project_contracts::KeySignatureMode::Major,
        )
        .unwrap()
    );
    // Bulk restore refuses duplicates and garbage.
    assert!(!core.restore_key_signature_events_json("not json"));
    assert!(!core.restore_key_signature_events_json(
        r#"[{"beat":1.0,"fifths":0},{"beat":1.0,"fifths":1}]"#
    ));
    assert!(core.restore_key_signature_events_json(
        r#"[{"beat":2.0,"fifths":3,"minor":true}]"#
    ));
    assert_eq!(core.key_signature_events_json(), r#"[{"beat":2.0,"fifths":3,"minor":true}]"#);
    assert!(core.remove_key_signature_event(2.0));
    assert!(!core.remove_key_signature_event(2.0));
    assert!(core.set_key_signature_event(0.0, 2, false));
    // Batch 483: edits are undo-recorded (marker-style). Plain
    // undo pops the last edit, redo replays it, and the
    // diagnostic path reports the key_signatures domain.
    core.undo();
    assert_eq!(core.key_signature_events_json(), "[]");
    core.redo();
    assert_eq!(core.key_signature_events_json(), r#"[{"beat":0.0,"fifths":2,"minor":false}]"#);
    let undone: serde_json::Value =
        serde_json::from_str(&core.undo_diagnostic_json()).unwrap();
    assert_eq!(undone["ok"], true, "{undone}");
    assert_eq!(undone["domain"], "key_signatures");
    assert_eq!(core.key_signature_events_json(), "[]");
    core.new_project();
    assert_eq!(core.key_signature_events_json(), "[]", "new project clears the timeline");
}

#[test]
fn expression_map_mirror_resolves_names_for_notation() {
    // Batch 482: the setter's accepted entries (empty names
    // filled) mirror for the notation painter; unknown tracks
    // read empty and new_project clears the mirror.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    assert!(core.midi_expression_map_entries(track).is_empty());
    let entry = |id: u8, name: &str| crate::project_contracts::ExpressionMapEntry {
        articulation_id: id,
        name: name.to_owned(),
        keyswitch_pitch: None,
        channel: 0,
        group: 0,
        outputs: vec![crate::project_contracts::ExpressionMapOutput::KeySwitch {
            note: 36,
            velocity: 127,
            length_ticks: 0,
        }],
        off_outputs: Vec::new(),
        transition_off_outputs: Vec::new(),
    };
    assert!(core.set_midi_expression_map(
        track,
        vec![entry(1, ""), entry(2, "legato")],
        1,
    ));
    let entries = core.midi_expression_map_entries(track);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "Articulation 1", "empty names fill at set time");
    assert_eq!(entries[1].name, "legato");
    assert!(core.midi_expression_map_entries(track + 999).is_empty());
    core.new_project();
    assert!(core.midi_expression_map_entries(track).is_empty(), "new project clears");
}
