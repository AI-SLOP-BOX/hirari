#[test]
fn split_selected_notes_at_grid_cuts_each_interior_line_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 960),
        merge_test_note(track_a, 64, 80, 240, 960),
        merge_test_note(track_a, 67, 90, 1200, 200),
        merge_test_note(track_b, 72, 110, 0, 960),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.split_selected_notes_at_grid(track_a, &[], 480), 0);
    assert_eq!(core.split_selected_notes_at_grid(track_a, &[0], 0), 0);
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    // Note 0 cuts once (480); note 1 cuts at 480 and 960 (two pieces);
    // note 2 (1200..1400) does not cross a 480 line.
    assert_eq!(core.split_selected_notes_at_grid(track_a, &[0, 1, 2], 480), 3);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let a_notes: Vec<(u8, u64, u64, u8)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample, note.length_samples, note.velocity))
        .collect();
    assert_eq!(
        a_notes,
        vec![
            (60, 0, 480, 100),
            (64, 240, 240, 80),
            (67, 1200, 200, 90),
            (60, 480, 480, 100),
            (64, 480, 480, 80),
            (64, 960, 240, 80),
        ]
    );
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
    let depth = core.undo_depth();
    assert_eq!(
        core.split_selected_notes_at_grid(track_a, &[2], 480),
        0,
        "no interior grid line records no undo"
    );
    assert_eq!(core.undo_depth(), depth);
}

#[test]
fn divide_selected_notes_splits_equal_parts_keeps_remainder_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 960),
        merge_test_note(track_a, 64, 80, 1000, 1000),
        merge_test_note(track_a, 67, 90, 3000, 1),
        merge_test_note(track_b, 72, 110, 0, 960),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.divide_selected_notes(track_a, &[0, 1], 1), 0);
    assert_eq!(core.divide_selected_notes(track_a, &[], 2), 0);
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    // Note 0 (960) into 4 -> 3 added of 240.
    assert_eq!(core.divide_selected_notes(track_a, &[0], 4), 3);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let parts: Vec<(u8, u64, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a && note.pitch == 60)
        .map(|note| (note.pitch, note.start_sample, note.length_samples))
        .collect();
    assert_eq!(parts, vec![(60, 0, 240), (60, 240, 240), (60, 480, 240), (60, 720, 240)]);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    // Note 1 (1000) into 3 -> 2 added (333 + 333, last piece takes the
    // 334 remainder); note 2 (1 sample) is shorter than 3 and skipped.
    assert_eq!(core.divide_selected_notes(track_a, &[1, 2], 3), 2);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let parts: Vec<u64> = after
        .iter()
        .filter(|note| note.track_id == track_a && note.pitch == 64)
        .map(|note| note.length_samples)
        .collect();
    assert_eq!(parts, vec![333, 333, 334]);
    assert_eq!(
        after
            .iter()
            .find(|note| note.track_id == track_b)
            .unwrap()
            .length_samples,
        960
    );
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    let depth = core.undo_depth();
    assert_eq!(
        core.divide_selected_notes(track_a, &[2], 2),
        0,
        "short note cannot divide"
    );
    assert_eq!(core.undo_depth(), depth);
}
