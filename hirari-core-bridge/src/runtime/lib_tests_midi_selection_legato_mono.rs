#[test]
fn legato_selected_notes_mono_fills_to_next_start_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 240),
        merge_test_note(track_a, 64, 80, 480, 960),
        merge_test_note(track_a, 67, 90, 960, 240),
        merge_test_note(track_b, 72, 110, 0, 120),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.legato_selected_notes_mono(track_a, &[]), 0);
    assert_eq!(core.legato_selected_notes_mono(track_a, &[3]), 0);
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    // Note 60 (0..240) extends to 480 (the next start); note 64
    // (480..1440) trims back to 960; note 67 has no later start.
    assert_eq!(core.legato_selected_notes_mono(track_a, &[0, 1, 2]), 2);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let rows: Vec<(u8, u64, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample, note.length_samples))
        .collect();
    assert_eq!(rows, vec![(60, 0, 480), (64, 480, 480), (67, 960, 240)]);
    assert_eq!(
        after
            .iter()
            .find(|note| note.track_id == track_b)
            .unwrap()
            .length_samples,
        120,
        "other tracks untouched"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    let depth = core.undo_depth();
    assert_eq!(
        core.legato_selected_notes_mono(track_a, &[2]),
        0,
        "last note has no next start"
    );
    assert_eq!(core.undo_depth(), depth);
}
