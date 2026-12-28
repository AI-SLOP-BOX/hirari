#[test]
fn delete_selected_notes_removes_only_the_selection_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 240),
        merge_test_note(track_a, 64, 80, 480, 240),
        merge_test_note(track_a, 67, 90, 960, 240),
        merge_test_note(track_b, 72, 110, 0, 240),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.delete_selected_notes(track_a, &[]), 0);
    assert_eq!(core.delete_selected_notes(track_a, &[3]), 0, "foreign track index");
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    assert_eq!(core.delete_selected_notes(track_a, &[0, 2, 99]), 2);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let rows: Vec<(u8, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample))
        .collect();
    assert_eq!(rows, vec![(64, 480)]);
    assert_eq!(after.iter().filter(|note| note.track_id == track_b).count(), 1);
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    assert_eq!(core.undo_depth(), depth);
}
