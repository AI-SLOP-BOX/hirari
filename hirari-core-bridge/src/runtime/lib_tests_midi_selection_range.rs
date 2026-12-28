#[test]
fn split_selected_notes_at_sample_splits_crossing_notes_preserves_metadata_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 960),
        merge_test_note(track_a, 64, 80, 480, 240),
        merge_test_note(track_a, 67, 90, 2000, 240),
        merge_test_note(track_b, 72, 110, 0, 960),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.split_selected_notes_at_sample(track_a, &[], 480), 0);
    assert_eq!(core.undo_depth(), depth, "empty selection records no undo");
    // Only the first selected note crosses 480; the second starts at
    // the split point and the third is after it.
    assert_eq!(core.split_selected_notes_at_sample(track_a, &[0, 1, 2], 480), 1);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let track_notes: Vec<(u8, u64, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample, note.length_samples))
        .collect();
    assert_eq!(track_notes, vec![(60, 0, 480), (64, 480, 240), (67, 2000, 240), (60, 480, 480)]);
    let right = after
        .iter()
        .find(|note| note.track_id == track_a && note.pitch == 60 && note.start_sample == 480)
        .expect("right half inherits pitch");
    assert_eq!(right.velocity, 100);
    assert_eq!(right.articulation, 3);
    assert_eq!(right.lyric, "la");
    assert_eq!(after.iter().find(|note| note.track_id == track_b).unwrap().length_samples, 960);
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    // Split at the note start or end does not cross.
    let depth = core.undo_depth();
    assert_eq!(core.split_selected_notes_at_sample(track_a, &[0, 2], 960), 0);
    assert_eq!(core.undo_depth(), depth);
}

#[test]
fn crop_selected_notes_to_range_trims_removes_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 480),
        merge_test_note(track_a, 64, 80, 240, 960),
        merge_test_note(track_a, 67, 90, 2000, 240),
        merge_test_note(track_b, 72, 110, 240, 960),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.crop_selected_notes_to_range(track_a, &[0, 1, 2], 500, 500), 0);
    assert_eq!(core.undo_depth(), depth, "empty range records no undo");
    // [480, 960): note 0 ends at the range start (removed), note 1 is
    // trimmed on both edges to [480, 960), note 2 is after the range
    // (removed); the other track is untouched.
    assert_eq!(core.crop_selected_notes_to_range(track_a, &[0, 1, 2], 480, 960), 3);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let track_notes: Vec<(u8, u64, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample, note.length_samples))
        .collect();
    assert_eq!(track_notes, vec![(64, 480, 480)]);
    assert_eq!(after.iter().find(|note| note.track_id == track_b).unwrap().length_samples, 960);
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    // Notes fully inside the range record no undo.
    let depth = core.undo_depth();
    assert_eq!(core.crop_selected_notes_to_range(track_a, &[1], 0, 2000), 0);
    assert_eq!(core.undo_depth(), depth);
    // Inverted range records no undo.
    assert_eq!(core.crop_selected_notes_to_range(track_a, &[1], 900, 100), 0);
    assert_eq!(core.undo_depth(), depth);
}
