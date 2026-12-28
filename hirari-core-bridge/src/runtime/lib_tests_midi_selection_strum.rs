#[test]
fn strum_selected_notes_spreads_chord_onset_up_or_down_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 480),
        merge_test_note(track_a, 64, 90, 0, 480),
        merge_test_note(track_a, 67, 80, 0, 480),
        merge_test_note(track_b, 72, 110, 0, 480),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.strum_selected_notes(track_a, &[0], 100, false), 0);
    assert_eq!(core.strum_selected_notes(track_a, &[0, 1, 2], 0, false), 0);
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    assert_eq!(core.strum_selected_notes(track_a, &[0, 1, 2], 100, false), 2);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let starts: Vec<(u8, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample))
        .collect();
    assert_eq!(starts, vec![(60, 0), (64, 100), (67, 200)]);
    assert!(after
        .iter()
        .filter(|note| note.track_id == track_a)
        .all(|note| note.length_samples == 480 && note.velocity != 0));
    assert_eq!(
        after
            .iter()
            .find(|note| note.track_id == track_b)
            .unwrap()
            .start_sample,
        0,
        "other tracks untouched"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    // Descending orders the chord from the highest pitch first.
    assert_eq!(core.strum_selected_notes(track_a, &[0, 1, 2], 50, true), 2);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let starts: Vec<(u8, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample))
        .collect();
    assert_eq!(starts, vec![(60, 100), (64, 50), (67, 0)]);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
}
