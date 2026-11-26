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
