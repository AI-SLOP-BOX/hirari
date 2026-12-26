

#[test]
fn clear_midi_notes_restores_complete_authoring_state_on_undo() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "la"));
    assert!(core.set_midi_note_articulation(1, 60, 0, "a", &[-25, 0, 25], 800, 120,));
    assert!(core.set_midi_note_vibrato_rate_without_undo(1, 60, 0, 7_500));
    let before = core.midi_notes_json();
    assert!(core.clear_midi_notes_checked());
    assert_eq!(core.midi_notes_json(), "[]");
    assert!(core.midi_notes_snapshot().is_empty());
    let depth = core.undo_depth();
    assert!(core.clear_midi_notes_checked());
    assert_eq!(core.undo_depth(), depth);
    core.undo();
    assert_eq!(core.midi_notes_json(), before);
    assert_eq!(core.midi_notes_snapshot().len(), 10);
    core.redo();
    assert_eq!(core.midi_notes_json(), "[]");
}

#[test]
fn rejected_authoring_edit_leaves_lyric_and_native_note_untouched() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "before"));
    let before = core.midi_notes_json();
    let native = core.midi_notes_snapshot();
    let curve = vec![0; 257];
    let result: serde_json::Value = serde_json::from_str(
        &core
            .set_midi_note_authoring_diagnostic_json(1, 60, 90, 0, 960, "after", "a", &curve, 0, 0),
    )
    .expect("diagnostic must be JSON");
    assert_eq!(result["ok"], false);
    assert_eq!(core.midi_notes_json(), before);
    assert_eq!(core.midi_notes_snapshot(), native);
}

#[test]
fn merged_midi_import_preserves_lyrics_and_rejects_overflow_atomically() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.replace_midi_note_contracts(vec![midi_contract(1, 60, 0, "keep")], false));
    let imported = vec![
        midi_contract(1, 64, 480, "la"),
        midi_contract(1, 67, 960, "lu"),
    ];
    assert_eq!(core.merge_midi_note_contracts(imported).expect("merge"), 2);
    let notes: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("MIDI JSON must be valid");
    assert_eq!(notes.as_array().expect("note array").len(), 3);
    assert!(notes
        .as_array()
        .expect("note array")
        .iter()
        .any(|note| { note["pitch"] == 64 && note["lyric"] == "la" }));
    let depth = core.undo_depth();
    let unchanged = core.midi_notes_json();
    assert_eq!(
        core.merge_midi_note_contracts(vec![
            midi_contract(1, 64, 480, "la"),
            midi_contract(1, 67, 960, "lu"),
        ]),
        Ok(2)
    );
    assert_eq!(core.undo_depth(), depth);
    assert_eq!(core.midi_notes_json(), unchanged);
    core.undo();
    let notes: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("MIDI JSON must be valid");
    assert_eq!(notes.as_array().expect("note array").len(), 1);
    assert_eq!(notes[0]["lyric"], "keep");

    let full = (0..100_000)
        .map(|index| midi_contract(2, 60, index * 480, ""))
        .collect::<Vec<_>>();
    assert!(core.replace_midi_note_contracts(full, false));
    let before = core.midi_notes_json();
    assert_eq!(
        core.merge_midi_note_contracts(vec![midi_contract(2, 61, 100_000 * 480, "overflow")]),
        Err("midi_note_capacity_exceeded")
    );
    assert_eq!(core.midi_notes_json(), before);
    assert_eq!(core.midi_notes_snapshot().len(), 100_000 * 10);
}

#[test]
fn chord_track_roundtrips_through_json_and_undo_redo() {
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core
        .add_chord_event(960, 60, vec![0, 4, 7], "C")
        .then_some(())
        .is_some());
    assert!(core.add_chord_event(0, 62, vec![0, 3, 7], "Dm"));
    let before_undo: serde_json::Value = serde_json::from_str(&core.chord_track_json()).unwrap();
    assert_eq!(before_undo.as_array().unwrap().len(), 2);
    assert_eq!(before_undo[0]["name"], "Dm");
    core.undo();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&core.chord_track_json())
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    core.redo();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&core.chord_track_json())
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
