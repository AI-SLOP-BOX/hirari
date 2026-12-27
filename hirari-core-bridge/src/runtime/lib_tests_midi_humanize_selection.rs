#[test]
fn humanize_selected_notes_changes_only_selection_deterministically_with_one_undo() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = transform_seed_core();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert_eq!(core.humanize_selected_notes(track_a, &[], 100, 5, 42), 0);
    assert_eq!(core.humanize_selected_notes(track_a, &[0], 0, 0, 42), 0);
    assert_eq!(core.undo_depth(), depth);

    let changed = core.humanize_selected_notes(track_a, &[0, 1, 2], 10_000, 5, 42);
    assert!(changed >= 1, "humanize should change at least one selected note");
    assert_eq!(core.undo_depth(), depth + 1);
    let after_first = core.scheduled_midi_notes.lock().unwrap().clone();
    for note in after_first.iter().filter(|note| note.track_id == track_b) {
        let original = before
            .iter()
            .find(|candidate| {
                candidate.track_id == track_b
                    && candidate.pitch == note.pitch
                    && candidate.start_sample == note.start_sample
            })
            .expect("track B note must match");
        assert_eq!(note.velocity, original.velocity);
    }
    for note in after_first.iter().filter(|note| note.track_id == track_a) {
        let original = before
            .iter()
            .find(|candidate| {
                candidate.track_id == track_a
                    && candidate.pitch == note.pitch
                    && candidate.length_samples == note.length_samples
            })
            .expect("track A note must match by pitch/length");
        assert!(
            (note.start_sample as i128 - original.start_sample as i128).abs() <= 10_000
        );
        assert!((i16::from(note.velocity) - i16::from(original.velocity)).abs() <= 5);
    }
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);

    assert_eq!(
        core.humanize_selected_notes(track_a, &[0, 1, 2], 10_000, 5, 42),
        changed
    );
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), after_first);
}
