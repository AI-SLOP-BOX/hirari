#[test]
fn make_selected_notes_monophonic_trims_to_next_start_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 960),
        merge_test_note(track_a, 64, 80, 480, 240),
        merge_test_note(track_a, 67, 90, 960, 240),
        merge_test_note(track_a, 72, 70, 480, 120),
        merge_test_note(track_b, 60, 100, 0, 960),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.make_selected_notes_monophonic(track_a, &[]), 0);
    assert_eq!(core.make_selected_notes_monophonic(track_a, &[4]), 0);
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    // Note 60 (0..960) is trimmed to the next start at 480; notes
    // starting at 480 keep their length; note 67 (960..1200) has no
    // later start inside it and stays.
    assert_eq!(
        core.make_selected_notes_monophonic(track_a, &[0, 1, 2, 3]),
        1
    );
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let rows: Vec<(u8, u64, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample, note.length_samples))
        .collect();
    assert_eq!(
        rows,
        vec![
            (60, 0, 480),
            (64, 480, 240),
            (67, 960, 240),
            (72, 480, 120),
        ]
    );
    assert_eq!(
        after
            .iter()
            .find(|note| note.track_id == track_b)
            .unwrap()
            .length_samples,
        960,
        "other tracks untouched"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    let depth = core.undo_depth();
    assert_eq!(
        core.make_selected_notes_monophonic(track_a, &[0, 1, 2, 3]),
        1,
        "repeat still trims the restored overlap"
    );
    core.undo();
    assert_eq!(core.undo_depth(), depth);
}
