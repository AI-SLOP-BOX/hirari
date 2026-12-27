#[test]
fn trim_selected_note_overlaps_shortens_same_pitch_gap_in_one_undo() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_midi_track();
    let track_b = core.add_midi_track();
    let note = |track: u32, pitch: u8, start: u64, length: u64| {
        crate::project_contracts::MidiNoteContract {
            length_samples: length,
            ..midi_contract(track, pitch, start, "")
        }
    };
    let notes = vec![
        note(track_a, 60, 0, 4_000),
        note(track_a, 60, 2_000, 1_000),
        note(track_a, 60, 5_000, 500),
        note(track_a, 62, 0, 4_000),
        note(track_b, 60, 0, 4_000),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert_eq!(core.trim_selected_note_overlaps(track_a, &[], 100), 0);
    assert_eq!(core.trim_selected_note_overlaps(track_a, &[0], 100), 0);
    assert_eq!(core.trim_selected_note_overlaps(track_a, &[0, 2], 0), 0);
    assert_eq!(core.undo_depth(), depth);

    assert_eq!(core.trim_selected_note_overlaps(track_a, &[0, 2], 100), 1);
    assert_eq!(core.undo_depth(), depth + 1);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    assert!(after.iter().any(|note| note.track_id == track_a
        && note.pitch == 60
        && note.start_sample == 0
        && note.length_samples == 2_000));
    assert!(after.iter().any(|note| note.track_id == track_a
        && note.pitch == 60
        && note.start_sample == 2_000
        && note.length_samples == 1_000));
    assert!(after.iter().any(|note| note.track_id == track_a
        && note.pitch == 62
        && note.length_samples == 4_000));
    assert!(after.iter().any(|note| note.track_id == track_b
        && note.pitch == 60
        && note.length_samples == 4_000));
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
    // Already trimmed selection: no change, no undo.
    assert_eq!(core.trim_selected_note_overlaps(track_a, &[2, 3], 100), 0);
    assert_eq!(core.undo_depth(), depth);
}
