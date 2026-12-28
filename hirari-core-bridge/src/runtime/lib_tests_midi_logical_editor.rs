fn logical_preset(
    filter: serde_json::Value,
    function: &str,
    actions: serde_json::Value,
) -> String {
    serde_json::json!({
        "name": "test preset",
        "filter": filter,
        "function": function,
        "actions": actions,
        "cursor_position": 0,
        "loop_range": null,
        "random_seed": 1,
    })
    .to_string()
}

#[test]
fn execute_midi_logical_editor_transforms_matching_track_notes_and_undoes() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = merge_test_core();
    let notes = vec![
        merge_test_note(track_a, 48, 100, 0, 240),
        merge_test_note(track_a, 60, 120, 480, 240),
        merge_test_note(track_a, 72, 40, 960, 240),
        merge_test_note(track_b, 48, 120, 0, 240),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();
    // Limit velocities above 80 to 80.
    let limit = logical_preset(
        serde_json::json!({"Condition": {"target": "SecondaryValue", "operator": "Greater", "value1": 80, "value2": 0}}),
        "Transform",
        serde_json::json!([{"target": "SecondaryValue", "operation": "SetFixed", "parameter1": 80.0, "parameter2": 0.0}]),
    );
    let report: serde_json::Value =
        serde_json::from_str(&core.execute_midi_logical_editor_json(track_a, &limit))
            .expect("logical report");
    assert_eq!(report["ok"], true);
    assert_eq!(report["matched"], 2);
    assert_eq!(report["changed"], 2);
    let notes = core.scheduled_midi_notes.lock().unwrap().clone();
    let track_vels: Vec<u8> = notes
        .iter()
        .filter(|note| note.track_id == track_a)
        .map(|note| note.velocity)
        .collect();
    assert_eq!(track_vels, vec![80, 80, 40]);
    assert_eq!(
        notes
            .iter()
            .find(|note| note.track_id == track_b)
            .unwrap()
            .velocity,
        120,
        "other tracks untouched"
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
    assert_eq!(core.undo_depth(), depth);

    // Octave up below C4 preserves metadata (lyric/articulation).
    let octave = logical_preset(
        serde_json::json!({"Condition": {"target": "MainValue", "operator": "InsideRange", "value1": 0, "value2": 59}}),
        "Transform",
        serde_json::json!([{"target": "MainValue", "operation": "Add", "parameter1": 12.0, "parameter2": 0.0}]),
    );
    let report: serde_json::Value =
        serde_json::from_str(&core.execute_midi_logical_editor_json(track_a, &octave))
            .expect("logical report");
    assert_eq!(report["ok"], true);
    assert_eq!(report["matched"], 1);
    let notes = core.scheduled_midi_notes.lock().unwrap().clone();
    let moved = notes
        .iter()
        .find(|note| note.track_id == track_a && note.pitch == 60 && note.start_sample == 0)
        .expect("low note transposed up an octave");
    assert_eq!(moved.lyric, "la");
    assert_eq!(moved.articulation, 3);
    assert_eq!(moved.velocity, 100);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);

    // Delete matching notes on the track only.
    let delete = logical_preset(
        serde_json::json!({"Condition": {"target": "MainValue", "operator": "Less", "value1": 64, "value2": 0}}),
        "Delete",
        serde_json::json!([]),
    );
    let depth = core.undo_depth();
    let report: serde_json::Value =
        serde_json::from_str(&core.execute_midi_logical_editor_json(track_a, &delete))
            .expect("logical report");
    assert_eq!(report["ok"], true);
    assert_eq!(report["matched"], 2);
    let notes = core.scheduled_midi_notes.lock().unwrap().clone();
    assert_eq!(
        notes.iter().filter(|note| note.track_id == track_a).count(),
        1
    );
    assert_eq!(
        notes.iter().filter(|note| note.track_id == track_b).count(),
        1
    );
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert_eq!(core.scheduled_midi_notes.lock().unwrap().clone(), before);
}

#[test]
fn execute_midi_logical_editor_refuses_invalid_presets_and_missing_tracks() {
    let _guard = native_engine_test_guard();
    let (core, track_a, _track_b) = merge_test_core();
    let depth = core.undo_depth();
    let missing: serde_json::Value =
        serde_json::from_str(&core.execute_midi_logical_editor_json(0, "{}")).unwrap();
    assert_eq!(missing["ok"], false);
    assert_eq!(missing["code"], "no_track");
    let malformed: serde_json::Value =
        serde_json::from_str(&core.execute_midi_logical_editor_json(track_a, "not json")).unwrap();
    assert_eq!(malformed["ok"], false);
    assert_eq!(malformed["code"], "invalid_preset");
    let empty_actions = logical_preset(
        serde_json::json!({"Condition": {"target": "MainValue", "operator": "Greater", "value1": 0, "value2": 0}}),
        "Transform",
        serde_json::json!([]),
    );
    let invalid: serde_json::Value =
        serde_json::from_str(&core.execute_midi_logical_editor_json(track_a, &empty_actions))
            .unwrap();
    assert_eq!(invalid["ok"], false);
    assert_eq!(invalid["code"], "invalid_preset");
    assert_eq!(core.undo_depth(), depth, "refusals record no undo");
}
