#[test]
fn quantize_selected_note_starts_and_ends_respect_grid_floor_unselected_and_undo() {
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
        note(track_a, 60, 1_400, 1_300),
        note(track_a, 62, 1_600, 700),
        note(track_a, 64, 10_001, 1),
        note(track_b, 72, 1_400, 1_000),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert_eq!(core.quantize_selected_notes_starts(track_a, &[], 1_000), 0);
    assert_eq!(core.quantize_selected_notes_starts(track_a, &[0], 0), 0);
    assert_eq!(core.undo_depth(), depth);

    assert_eq!(core.quantize_selected_notes_starts(track_a, &[0, 1, 2], 1_000), 3);
    assert_eq!(core.undo_depth(), depth + 1);
    let starts: Vec<(u32, u8, u64)> = core
        .scheduled_midi_notes
        .lock()
        .unwrap()
        .iter()
        .map(|note| (note.track_id, note.pitch, note.start_sample))
        .collect();
    assert!(starts.contains(&(track_a, 60, 1_000)));
    assert!(starts.contains(&(track_a, 62, 2_000)));
    assert!(starts.contains(&(track_a, 64, 10_000)));
    assert!(starts.contains(&(track_b, 72, 1_400)));
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);

    assert_eq!(core.quantize_selected_notes_ends(track_a, &[0, 1], 1_000, 0), 0);
    assert_eq!(core.undo_depth(), depth);
    assert_eq!(core.quantize_selected_notes_ends(track_a, &[0, 1], 1_000, 200), 2);
    assert_eq!(core.undo_depth(), depth + 1);
    let lengths: Vec<(u32, u8, u64, u64)> = core
        .scheduled_midi_notes
        .lock()
        .unwrap()
        .iter()
        .map(|note| (note.track_id, note.pitch, note.start_sample, note.length_samples))
        .collect();
    // End 2700 -> 3000 (length 1600); end 2300 -> 2000 (length 400).
    assert!(lengths.contains(&(track_a, 60, 1_400, 1_600)));
    assert!(lengths.contains(&(track_a, 62, 1_600, 400)));
    // Track B is untouched and short note keeps its minimum floor.
    assert!(lengths.contains(&(track_b, 72, 1_400, 1_000)));
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
    // Already on grid: no new undo entry.
    assert_eq!(core.quantize_selected_notes_starts(track_a, &[0], 100), 0);
    let depth_after = core.undo_depth();
    assert_eq!(depth_after, depth);
}
