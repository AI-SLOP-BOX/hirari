fn mute_test_core_notes() -> (crate::HirariCore, u32, u32) {
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 60, 100, 0, 240),
        merge_test_note(track_a, 64, 80, 480, 240),
        merge_test_note(track_a, 67, 90, 960, 240),
        merge_test_note(track_b, 72, 110, 0, 240),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    (core, track_a, track_b)
}

#[test]
fn muted_selected_notes_leave_the_playback_snapshot_and_undo_restores_them() {
    let _guard = native_engine_test_guard();
    let (core, track_a, _track_b) = mute_test_core_notes();
    assert_eq!(core.midi_notes_snapshot().len(), 40, "four notes of ten fields");
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.set_selected_notes_muted(track_a, &[0, 2], true), 2);
    let notes = core.scheduled_midi_notes.lock().unwrap().clone();
    let muted: Vec<bool> = notes
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| note.muted)
        .collect();
    assert_eq!(muted, vec![true, false, true]);
    assert_eq!(
        core.midi_notes_snapshot().len(),
        20,
        "muted notes are excluded from the scheduled snapshot"
    );
    assert!(
        notes
            .iter()
            .any(|note| note.track_id != track_a && !note.muted),
        "other tracks keep playing"
    );
    let json: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
    assert_eq!(json[0]["muted"], true, "muted flag reaches editors");
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    assert_eq!(core.midi_notes_snapshot().len(), 40);
    // Refusals record no undo: empty selection, foreign track, already set.
    let depth = core.undo_depth();
    assert_eq!(core.set_selected_notes_muted(track_a, &[], true), 0);
    assert_eq!(core.set_selected_notes_muted(track_a, &[3], true), 0);
    assert_eq!(core.set_selected_notes_muted(track_a, &[0, 1], true), 2);
    let depth = core.undo_depth();
    assert_eq!(core.set_selected_notes_muted(track_a, &[0, 1], true), 0);
    assert_eq!(core.undo_depth(), depth, "already-muted selection records no undo");
}

#[test]
fn toggle_selected_notes_mute_mutes_all_then_unmutes_all_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, _track_b) = mute_test_core_notes();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.toggle_selected_notes_mute(track_a, &[]), None);
    assert_eq!(core.toggle_selected_notes_mute(track_a, &[3]), None);
    assert_eq!(core.toggle_selected_notes_mute(track_a, &[0, 2]), Some((2, true)));
    assert_eq!(core.midi_notes_snapshot().len(), 20);
    // All selected are muted: toggling unmutes them.
    assert_eq!(core.toggle_selected_notes_mute(track_a, &[0, 2]), Some((2, false)));
    assert_eq!(core.midi_notes_snapshot().len(), 40);
    // Mixed selection: one muted, one playing -> mute all (only one changes).
    assert_eq!(core.set_selected_notes_muted(track_a, &[0], true), 1);
    assert_eq!(core.toggle_selected_notes_mute(track_a, &[0, 1]), Some((1, true)));
    let notes = core.scheduled_midi_notes.lock().unwrap().clone();
    let muted_flags: Vec<bool> = notes
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| note.muted)
        .collect();
    assert_eq!(muted_flags, vec![true, true, false]);
    assert_eq!(
        core.midi_notes_snapshot().len(),
        20,
        "two muted notes leave one track note and the other track audible"
    );
    while core.undo_depth() > depth {
        core.undo();
    }
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    assert_eq!(core.midi_notes_snapshot().len(), 40);
}


#[test]
fn unmute_all_and_delete_muted_notes_are_track_scoped_and_undo() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = mute_test_core_notes();
    assert_eq!(core.set_selected_notes_muted(track_a, &[0, 2], true), 2);
    assert_eq!(core.set_selected_notes_muted(track_b, &[3], true), 1);
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    assert_eq!(core.set_all_notes_muted(track_a, false), 2);
    let notes = core.scheduled_midi_notes.lock().unwrap().clone();
    let a_muted: Vec<bool> = notes
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| note.muted)
        .collect();
    assert_eq!(a_muted, vec![false, false, false]);
    assert!(
        notes.iter().any(|note| note.track_id == track_b && note.muted),
        "other tracks keep their mute flags"
    );
    assert_eq!(core.set_all_notes_muted(track_a, false), 0, "already unmuted");
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);

    let depth = core.undo_depth();
    assert_eq!(core.delete_muted_notes(track_a), 2);
    let notes = core.scheduled_midi_notes.lock().unwrap().clone();
    assert_eq!(
        notes.iter().filter(|note| note.track_id == track_a).count(),
        1,
        "only the unmuted note of the track survives"
    );
    assert_eq!(
        notes.iter().filter(|note| note.track_id == track_b).count(),
        1,
        "other tracks keep their muted notes"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);

    let depth = core.undo_depth();
    assert_eq!(core.delete_muted_notes(0), 0);
    assert_eq!(core.delete_muted_notes(track_b), 1);
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
}
