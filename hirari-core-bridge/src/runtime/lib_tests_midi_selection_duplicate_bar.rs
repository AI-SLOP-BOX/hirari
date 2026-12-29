#[test]
fn duplicate_selected_notes_to_next_bar_shifts_by_meter_bar_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 480),
        merge_test_note(track_a, 64, 80, 960, 480),
        merge_test_note(track_b, 72, 110, 0, 480),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.duplicate_selected_notes_to_next_bar(track_a, &[]), 0);
    assert_eq!(core.duplicate_selected_notes_to_next_bar(track_a, &[3]), 0);
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    let bar_4_4 = core.beats_to_samples(4.0);
    assert_eq!(core.duplicate_selected_notes_to_next_bar(track_a, &[0, 1]), 2);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let starts: Vec<(u8, u64)> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| (note.pitch, note.start_sample))
        .collect();
    assert_eq!(starts, vec![(60, 0), (64, 960), (60, bar_4_4), (64, bar_4_4 + 960)]);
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
    // A 3/4 meter at beat 0 shifts copies by three quarter notes.
    assert!(core.set_time_signature_event(0.0, 3, 4));
    let bar_3_4 = core.beats_to_samples(3.0);
    assert_eq!(core.duplicate_selected_notes_to_next_bar(track_a, &[0]), 1);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    assert!(after
        .iter()
        .any(|note| note.track_id == track_a && note.pitch == 60 && note.start_sample == bar_3_4));
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
}
