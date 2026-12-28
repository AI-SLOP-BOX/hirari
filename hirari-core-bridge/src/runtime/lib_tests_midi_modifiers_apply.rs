#[test]
fn apply_track_midi_modifiers_freezes_shaping_into_notes_resets_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    assert!(!core.apply_track_midi_modifiers(0), "missing track");
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 240),
        merge_test_note(track_a, 126, 120, 480, 240),
        merge_test_note(track_b, 62, 100, 0, 240),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert!(
        !core.apply_track_midi_modifiers(track_a),
        "neutral modifiers apply nothing"
    );
    assert_eq!(core.undo_depth(), depth, "no-op records no undo");
    assert!(core.set_track_midi_modifiers(track_a, 5.0, -25.0, 0.5));
    assert!(core.apply_track_midi_modifiers(track_a));
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let applied: Vec<(u8, u8)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.velocity))
        .collect();
    assert_eq!(applied, vec![(65, 25), (127, 35)]);
    let other = after
        .iter()
        .find(|note| note.track_id == track_b)
        .expect("other track note survives");
    assert_eq!((other.pitch, other.velocity), (62, 100));
    let state: serde_json::Value =
        serde_json::from_str(&core.track_midi_modifiers_json(track_a)).expect("modifier JSON");
    assert_eq!(state["transpose"], 0.0);
    assert_eq!(state["velocity_shift"], 0.0);
    assert_eq!(state["velocity_scale"], 1.0);
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    let depth = core.undo_depth();
    assert!(
        !core.apply_track_midi_modifiers(track_a),
        "reset modifiers are neutral"
    );
    assert_eq!(core.undo_depth(), depth);
    assert!(core.replace_midi_note_contracts(
        vec![merge_test_note(track_a, 2, 1, 0, 240)],
        true
    ));
    assert!(core.set_track_midi_modifiers(track_a, -6.0, -100.0, 0.5));
    assert!(core.apply_track_midi_modifiers(track_a));
    let clamped = core.scheduled_midi_notes.lock().unwrap().clone();
    assert_eq!((clamped[0].pitch, clamped[0].velocity), (0, 1));
}

#[test]
fn apply_track_midi_modifiers_applies_compression_and_limit() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 120, 0, 240),
        merge_test_note(track_a, 64, 20, 480, 240),
        merge_test_note(track_b, 67, 120, 0, 240),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    assert!(core.set_track_midi_modifiers_full(track_a, 0.0, 0.0, 1.0, 0.5, 90.0));
    assert!(core.apply_track_midi_modifiers(track_a));
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let vels: Vec<u8> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| note.velocity)
        .collect();
    // 120 compresses to 64+56*0.5=92 then limits to 90; 20 -> 64-44*0.5=42.
    assert_eq!(vels, vec![90, 42]);
    assert_eq!(
        after
            .iter()
            .find(|note| note.track_id == track_b)
            .unwrap()
            .velocity,
        120,
        "other tracks untouched"
    );
    let state: serde_json::Value =
        serde_json::from_str(&core.track_midi_modifiers_json(track_a)).expect("modifier JSON");
    assert_eq!(state["velocity_compression"], 0.0);
    assert_eq!(state["velocity_limit"], 127.0);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
}

