#[test]
fn repeat_selected_notes_to_range_tiles_the_pattern_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 240),
        merge_test_note(track_a, 64, 80, 480, 240),
        merge_test_note(track_b, 72, 110, 0, 240),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.repeat_selected_notes_to_range(track_a, &[], 0, 2_000), 0);
    assert_eq!(
        core.repeat_selected_notes_to_range(track_a, &[0, 1], 500, 500),
        0,
        "inverted range records no undo"
    );
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    // Pattern: pitch 60 @0 len 240 and pitch 64 @480 len 240, span 720.
    // Range end 1_500 fits copies at +720 (60 @720, 64 @1200) and the
    // +1440 copy of note 60 (@1440); the +1440 copy of note 64 starts
    // past the range end and is skipped.
    assert_eq!(
        core.repeat_selected_notes_to_range(track_a, &[0, 1], 0, 1_500),
        3
    );
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let track_notes: Vec<(u8, u64, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample, note.length_samples))
        .collect();
    assert_eq!(
        track_notes,
        vec![
            (60, 0, 240),
            (64, 480, 240),
            (60, 720, 240),
            (64, 1200, 240),
            (60, 1440, 240),
        ]
    );
    let copy = after
        .iter()
        .find(|note| note.track_id == track_a && note.start_sample == 720)
        .expect("first copy");
    assert_eq!(copy.velocity, 100);
    assert_eq!(copy.articulation, 3);
    assert_eq!(copy.lyric, "la");
    assert_eq!(
        after
            .iter()
            .filter(|note| note.track_id == track_b)
            .count(),
        1,
        "other tracks untouched"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    // A range that already ends at the pattern end adds nothing.
    let depth = core.undo_depth();
    assert_eq!(
        core.repeat_selected_notes_to_range(track_a, &[0, 1], 0, 720),
        0
    );
    assert_eq!(core.undo_depth(), depth);
}
