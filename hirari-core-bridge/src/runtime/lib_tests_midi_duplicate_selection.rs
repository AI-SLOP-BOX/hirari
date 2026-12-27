#[test]
fn duplicate_selected_notes_adds_shifted_copies_in_one_undo() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = transform_seed_core();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert_eq!(core.duplicate_selected_notes(track_a, &[], 1_000), 0);
    assert_eq!(core.duplicate_selected_notes(track_a, &[0], 0), 0);
    assert_eq!(core.undo_depth(), depth);

    assert_eq!(core.duplicate_selected_notes(track_a, &[0, 1], 2_500), 2);
    assert_eq!(core.undo_depth(), depth + 1);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    assert_eq!(after.len(), before.len() + 2);
    assert!(after.iter().any(|note| note.track_id == track_a
        && note.pitch == 60
        && note.start_sample == 2_500
        && note.length_samples == 1_000));
    assert!(after.iter().any(|note| note.track_id == track_a
        && note.pitch == 62
        && note.start_sample == 6_500
        && note.length_samples == 2_000));
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
    assert_eq!(core.undo_depth(), depth);
}
