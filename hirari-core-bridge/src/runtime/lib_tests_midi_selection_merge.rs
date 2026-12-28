fn merge_test_note(
    track_id: u32,
    pitch: u8,
    velocity: u8,
    start: u64,
    length: u64,
) -> crate::project_contracts::MidiNoteContract {
    let mut note = midi_contract(track_id, pitch, start, "la");
    note.velocity = velocity;
    note.length_samples = length;
    note.articulation = 3;
    note
}

fn merge_test_core() -> (crate::HirariCore, u32, u32) {
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_midi_track();
    let track_b = core.add_midi_track();
    assert_ne!(track_a, 0);
    assert_ne!(track_b, 0);
    (core, track_a, track_b)
}

#[test]
fn merge_selected_notes_spans_selection_keeps_earliest_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 240),
        merge_test_note(track_a, 64, 80, 480, 480),
        merge_test_note(track_a, 67, 90, 2000, 240),
        merge_test_note(track_b, 72, 110, 100, 300),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert!(core.merge_selected_notes(track_a, &[0, 1, 3, 99]));
    let merged = core.scheduled_midi_notes.lock().unwrap().clone();
    assert_eq!(merged.len(), 3, "two track notes merge into one");
    let kept = merged
        .iter()
        .find(|note| note.track_id == track_a && note.start_sample == 0)
        .expect("merged note starts at the span start");
    assert_eq!(kept.pitch, 60, "earliest note keeps its pitch");
    assert_eq!(kept.velocity, 100, "earliest note keeps its velocity");
    assert_eq!(kept.length_samples, 960, "span covers both notes");
    assert_eq!(kept.articulation, 3, "authoring metadata survives");
    assert!(
        merged
            .iter()
            .any(|note| note.track_id == track_a && note.start_sample == 2000),
        "unselected note untouched"
    );
    assert!(
        merged.iter().any(|note| note.track_id == track_b),
        "other track untouched"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(
        core.scheduled_midi_notes.lock().unwrap().clone(),
        before,
        "undo restores every merged note"
    );
}

#[test]
fn merge_selected_notes_refuses_single_empty_and_foreign_selection() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 240),
        merge_test_note(track_b, 64, 80, 480, 480),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert!(!core.merge_selected_notes(track_a, &[]));
    assert!(!core.merge_selected_notes(track_a, &[0]));
    assert!(
        !core.merge_selected_notes(track_a, &[1]),
        "note on another track is skipped"
    );
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
}

#[test]
fn delete_selected_short_notes_removes_only_shorter_selected_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 120),
        merge_test_note(track_a, 62, 100, 480, 240),
        merge_test_note(track_a, 64, 100, 1000, 80),
        merge_test_note(track_a, 65, 100, 2000, 60),
        merge_test_note(track_b, 67, 100, 100, 40),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    // threshold 240: strictly shorter selected track-a notes 0 and 2 go;
    // the equal-length note (index 1), the unselected short note (index 3)
    // and the other-track note all survive.
    assert_eq!(core.delete_selected_short_notes(track_a, &[0, 1, 2], 240), 2);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let pitches: Vec<u8> = after.iter().map(|note| note.pitch).collect();
    assert_eq!(pitches, vec![62, 65, 67]);
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(core.delete_selected_short_notes(track_a, &[0, 1, 2], 0), 0);
    assert_eq!(core.undo_depth(), depth + 1, "zero threshold records no undo");
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
}

#[test]
fn scale_selected_notes_velocity_multiplies_clamps_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 240),
        merge_test_note(track_a, 62, 127, 480, 240),
        merge_test_note(track_a, 64, 10, 960, 240),
        merge_test_note(track_b, 67, 100, 0, 240),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.scale_selected_notes_velocity(track_a, &[0, 1, 2], 110), 2);
    let scaled = core.scheduled_midi_notes.lock().unwrap().clone();
    let velocities: Vec<u8> = scaled
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| note.velocity)
        .collect();
    assert_eq!(velocities, vec![110, 127, 11]);
    assert_eq!(
        scaled
            .iter()
            .find(|note| note.track_id == track_b)
            .unwrap()
            .velocity,
        100,
        "other tracks untouched"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(
        core.scale_selected_notes_velocity(track_a, &[0, 1, 2], 100),
        0,
        "100% changes nothing and records no undo"
    );
    assert_eq!(core.scale_selected_notes_velocity(track_a, &[0], 0), 0);
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    assert_eq!(core.scale_selected_notes_velocity(track_a, &[2], 90), 1);
    assert_eq!(
        core.scheduled_midi_notes
            .lock()
            .unwrap()
            .iter()
            .find(|note| note.pitch == 64)
            .unwrap()
            .velocity,
        9
    );
}

#[test]
fn transpose_selected_notes_diatonic_moves_to_scale_neighbours_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    assert!(core.set_tonal_scale(0, 0), "C major");
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 240),
        merge_test_note(track_a, 61, 100, 480, 240),
        merge_test_note(track_a, 64, 100, 960, 240),
        merge_test_note(track_b, 62, 100, 0, 240),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    // Up: C4->D4, C#4->D4, E4->F4; the other track stays.
    assert!(core.transpose_selected_notes_diatonic(track_a, &[0, 1, 2], 1));
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    let pitches: Vec<u8> = after
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| note.pitch)
        .collect();
    assert_eq!(pitches, vec![62, 62, 65]);
    assert_eq!(
        after
            .iter()
            .find(|note| note.track_id == track_b)
            .unwrap()
            .pitch,
        62,
        "other track untouched"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    // Down: D4->C4 in C major; scale change to C minor: E4->Eb4.
    assert!(core.transpose_selected_notes_diatonic(track_a, &[1], -1));
    let down = core.scheduled_midi_notes.lock().unwrap().clone();
    assert_eq!(
        down.iter()
            .find(|note| note.track_id == track_a && note.start_sample == 480)
            .unwrap()
            .pitch,
        60
    );
    core.undo();
    assert!(core.set_tonal_scale(0, 1), "C minor");
    assert!(core.transpose_selected_notes_diatonic(track_a, &[2], -1));
    let minor = core.scheduled_midi_notes.lock().unwrap().clone();
    assert_eq!(
        minor
            .iter()
            .find(|note| note.track_id == track_a && note.start_sample == 960)
            .unwrap()
            .pitch,
        63
    );
    // Refusals record no undo.
    let depth = core.undo_depth();
    assert!(!core.transpose_selected_notes_diatonic(track_a, &[], 1));
    assert!(!core.transpose_selected_notes_diatonic(track_a, &[0], 0));
    assert!(!core.transpose_selected_notes_diatonic(track_a, &[3], 1));
    assert_eq!(core.undo_depth(), depth);
}
