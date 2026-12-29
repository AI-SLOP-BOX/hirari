#[test]
fn quantize_selected_notes_lengths_rounds_to_grid_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 400),
        merge_test_note(track_a, 64, 80, 960, 560),
        merge_test_note(track_a, 67, 90, 2000, 480),
        merge_test_note(track_b, 72, 110, 0, 400),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.quantize_selected_notes_lengths(track_a, &[], 240), 0);
    assert_eq!(core.quantize_selected_notes_lengths(track_a, &[0], 0), 0);
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    // 400 -> 480 (nearest 240 step), 560 -> 480; the 480 note is already
    // on the grid and untouched.
    assert_eq!(core.quantize_selected_notes_lengths(track_a, &[0, 1, 2], 240), 2);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let lengths: Vec<u64> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| note.length_samples)
        .collect();
    assert_eq!(lengths, vec![480, 480, 480]);
    assert_eq!(
        after
            .iter()
            .find(|note| note.track_id == track_b)
            .unwrap()
            .length_samples,
        400,
        "other tracks untouched"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    let depth = core.undo_depth();
    assert_eq!(
        core.quantize_selected_notes_lengths(track_a, &[2], 240),
        0,
        "already-quantized note records no undo"
    );
    assert_eq!(core.undo_depth(), depth);
}
