impl HirariAmeApp {
    /// Cubase-style Logical Editor preset buttons (MIDI TOOLS panel):
    /// each button runs a built-in `LogicalEditorPresetPro` over every
    /// note of the edited track through the Core API in one undo step.
    pub(in crate::ameui) fn piano_logical_preset_buttons(&self) -> Vec<View> {
        let preset = |name: &str,
                      filter: serde_json::Value,
                      actions: serde_json::Value|
         -> String {
            serde_json::json!({
                "name": name,
                "filter": filter,
                "function": "Transform",
                "actions": actions,
                "cursor_position": 0,
                "loop_range": null,
                "random_seed": 1,
            })
            .to_string()
        };
        let secondary =
            |operator: &str, value1: i64, value2: i64| -> serde_json::Value {
                serde_json::json!({"Condition": {
                    "target": "SecondaryValue",
                    "operator": operator,
                    "value1": value1,
                    "value2": value2,
                }})
            };
        let main_range = |value1: i64, value2: i64| -> serde_json::Value {
            serde_json::json!({"Condition": {
                "target": "MainValue",
                "operator": "InsideRange",
                "value1": value1,
                "value2": value2,
            }})
        };
        let action = |target: &str,
                      operation: &str,
                      parameter1: f64,
                      parameter2: f64|
         -> serde_json::Value {
            serde_json::json!([{
                "target": target,
                "operation": operation,
                "parameter1": parameter1,
                "parameter2": parameter2,
            }])
        };
        let presets: Vec<(&str, &str, &str, String)> = vec![
            (
                "VEL LIMIT 80",
                "piano.logical.vel_limit_80",
                "Logical Editor preset: limit velocities above 80 to 80 on this track (one undo entry)",
                preset(
                    "Limit Velocity to 80",
                    secondary("Greater", 80, 0),
                    action("SecondaryValue", "SetFixed", 80.0, 0.0),
                ),
            ),
            (
                "SOFTEN >100",
                "piano.logical.soften_loud",
                "Logical Editor preset: scale velocities 100 and above by 0.85 (one undo entry)",
                preset(
                    "Soften Loud Notes",
                    secondary("GreaterOrEqual", 100, 0),
                    action("SecondaryValue", "Multiply", 0.85, 0.0),
                ),
            ),
            (
                "BOOST <50",
                "piano.logical.boost_quiet",
                "Logical Editor preset: raise velocities 50 and below by 20 (one undo entry)",
                preset(
                    "Boost Quiet Notes",
                    secondary("LessOrEqual", 50, 0),
                    action("SecondaryValue", "Add", 20.0, 0.0),
                ),
            ),
            (
                "OCT+ LOW",
                "piano.logical.octave_up_low",
                "Logical Editor preset: transposes notes below C4 up an octave (one undo entry)",
                preset(
                    "Octave Up Below C4",
                    main_range(0, 59),
                    action("MainValue", "Add", 12.0, 0.0),
                ),
            ),
            (
                "OCT- HIGH",
                "piano.logical.octave_down_high",
                "Logical Editor preset: transposes notes from C5 up down an octave (one undo entry)",
                preset(
                    "Octave Down From C5",
                    main_range(72, 127),
                    action("MainValue", "Subtract", 12.0, 0.0),
                ),
            ),
            (
                "RAND VEL",
                "piano.logical.random_velocity",
                "Logical Editor preset: shifts velocities within 10..120 by a deterministic -6..+6 (one undo entry)",
                preset(
                    "Randomize Velocity 6",
                    serde_json::json!({"And": [
                        secondary("GreaterOrEqual", 10, 0),
                        secondary("LessOrEqual", 120, 0),
                    ]}),
                    action("SecondaryValue", "SetRelativeRandomBetween", -6.0, 6.0),
                ),
            ),
            (
                "HALF LEN",
                "piano.logical.half_length",
                "Logical Editor preset: halves the length of every note that is at least 2 samples long (one undo entry)",
                preset(
                    "Halve Note Length",
                    serde_json::json!({"Condition": {
                        "target": "Length",
                        "operator": "GreaterOrEqual",
                        "value1": 2,
                        "value2": 0,
                    }}),
                    action("Length", "Multiply", 0.5, 0.0),
                ),
            ),
            (
                "VEL COMPRESS",
                "piano.logical.velocity_compress",
                "Logical Editor preset: compresses every velocity 30% toward the middle 64 (one undo entry)",
                preset(
                    "Compress Velocities",
                    serde_json::json!({"Condition": {
                        "target": "Kind",
                        "operator": "Equal",
                        "value1": 0,
                        "value2": 0,
                    }}),
                    serde_json::json!([
                        {"target": "SecondaryValue", "operation": "Subtract", "parameter1": 64.0, "parameter2": 0.0},
                        {"target": "SecondaryValue", "operation": "Multiply", "parameter1": 0.7, "parameter2": 0.0},
                        {"target": "SecondaryValue", "operation": "Add", "parameter1": 64.0, "parameter2": 0.0},
                    ]),
                ),
            ),
            (
                "DEL HIGH",
                "piano.logical.delete_high",
                "Logical Editor preset: deletes notes above pitch G4 (one undo entry)",
                serde_json::json!({
                    "name": "Delete High Notes",
                    "filter": {"Condition": {
                        "target": "MainValue",
                        "operator": "Greater",
                        "value1": 67,
                        "value2": 0,
                    }},
                    "function": "Delete",
                    "actions": [],
                    "cursor_position": 0,
                    "loop_range": null,
                    "random_seed": 1,
                })
                .to_string(),
            ),
            (
                "DEL QUIET",
                "piano.logical.delete_quiet",
                "Logical Editor preset: deletes notes quieter than velocity 40 (one undo entry)",
                serde_json::json!({
                    "name": "Delete Quiet Notes",
                    "filter": {"Condition": {
                        "target": "SecondaryValue",
                        "operator": "Less",
                        "value1": 40,
                        "value2": 0,
                    }},
                    "function": "Delete",
                    "actions": [],
                    "cursor_position": 0,
                    "loop_range": null,
                    "random_seed": 1,
                })
                .to_string(),
            ),
            (
                "DEL MUTED",
                "piano.logical.delete_muted",
                "Logical Editor preset: deletes every muted note on this track (one undo entry)",
                serde_json::json!({
                    "name": "Delete Muted Notes",
                    "filter": {"Condition": {
                        "target": "Muted",
                        "operator": "Equal",
                        "value1": 1,
                        "value2": 0,
                    }},
                    "function": "Delete",
                    "actions": [],
                    "cursor_position": 0,
                    "loop_range": null,
                    "random_seed": 1,
                })
                .to_string(),
            ),
            (
                "CH 1",
                "piano.logical.channel_1",
                "Logical Editor preset: sets every note on this track to MIDI channel 1 (one undo entry)",
                serde_json::json!({
                    "name": "Set Channel 1",
                    "filter": {"Condition": {
                        "target": "Kind",
                        "operator": "Equal",
                        "value1": 0,
                        "value2": 0,
                    }},
                    "function": "Transform",
                    "actions": [{
                        "target": "Channel",
                        "operation": "SetFixed",
                        "parameter1": 0.0,
                        "parameter2": 0.0,
                    }],
                    "cursor_position": 0,
                    "loop_range": null,
                    "random_seed": 1,
                })
                .to_string(),
            ),
            (
                "CH 10",
                "piano.logical.channel_10",
                "Logical Editor preset: sets every note on this track to MIDI channel 10 (drums; one undo entry)",
                serde_json::json!({
                    "name": "Set Channel 10",
                    "filter": {"Condition": {
                        "target": "Kind",
                        "operator": "Equal",
                        "value1": 0,
                        "value2": 0,
                    }},
                    "function": "Transform",
                    "actions": [{
                        "target": "Channel",
                        "operation": "SetFixed",
                        "parameter1": 9.0,
                        "parameter2": 0.0,
                    }],
                    "cursor_position": 0,
                    "loop_range": null,
                    "random_seed": 1,
                })
                .to_string(),
            ),
            (
                "RAND PITCH",
                "piano.logical.random_pitch",
                "Logical Editor preset: shifts pitches within 12..115 by a deterministic -2..+2 semitones (one undo entry)",
                serde_json::json!({
                    "name": "Randomize Pitch 2",
                    "filter": {"Condition": {
                        "target": "MainValue",
                        "operator": "InsideRange",
                        "value1": 12,
                        "value2": 115,
                    }},
                    "function": "Transform",
                    "actions": [{
                        "target": "MainValue",
                        "operation": "SetRelativeRandomBetween",
                        "parameter1": -2.0,
                        "parameter2": 2.0,
                    }],
                    "cursor_position": 0,
                    "loop_range": null,
                    "random_seed": 1,
                })
                .to_string(),
            ),
            (
                "MIRROR 60",
                "piano.logical.mirror_60",
                "Logical Editor preset: mirrors pitches around C4 (0..120 mapped to 120..0; one undo entry)",
                serde_json::json!({
                    "name": "Mirror Around C4",
                    "filter": {"Condition": {
                        "target": "MainValue",
                        "operator": "InsideRange",
                        "value1": 0,
                        "value2": 120,
                    }},
                    "function": "Transform",
                    "actions": [{
                        "target": "MainValue",
                        "operation": "Mirror",
                        "parameter1": 60.0,
                        "parameter2": 0.0,
                    }],
                    "cursor_position": 0,
                    "loop_range": null,
                    "random_seed": 1,
                })
                .to_string(),
            ),
            (
                "VEL EXPAND",
                "piano.logical.velocity_expand",
                "Logical Editor preset: expands velocities between 40 and 88 by 40% around 64 (one undo entry)",
                preset(
                    "Expand Velocities",
                    serde_json::json!({"And": [
                        {"Condition": {"target": "Kind", "operator": "Equal", "value1": 0, "value2": 0}},
                        {"Condition": {"target": "SecondaryValue", "operator": "InsideRange", "value1": 40, "value2": 88}},
                    ]}),
                    serde_json::json!([
                        {"target": "SecondaryValue", "operation": "Subtract", "parameter1": 64.0, "parameter2": 0.0},
                        {"target": "SecondaryValue", "operation": "Multiply", "parameter1": 1.4, "parameter2": 0.0},
                        {"target": "SecondaryValue", "operation": "Add", "parameter1": 64.0, "parameter2": 0.0},
                    ]),
                ),
            ),
        ];
        presets
            .into_iter()
            .map(|(label, action_id, tooltip, preset_json)| {
                let core = self.core.clone();
                let notes = self.piano_notes.clone();
                let track = self.piano_track.clone();
                let locked = self.arrange_locked.clone();
                let status = self.status.clone();
                ButtonView::new(label)
                    .content(View::Text(label.to_owned()).font_size(10))
                    .action_id(action_id)
                    .secondary()
                    .tooltip(tooltip)
                    .on_press(move |_| {
                        if locked.get() {
                            status.set("LOGICAL: ARRANGE LOCKED".to_owned());
                            return;
                        }
                        let Some(core) = &core else {
                            status.set("LOGICAL: ENGINE UNAVAILABLE".to_owned());
                            return;
                        };
                        let track_id = track.get();
                        if track_id == 0 {
                            status.set("LOGICAL: NO TRACK SELECTED".to_owned());
                            return;
                        }
                        let response =
                            core.execute_midi_logical_editor_json(track_id, &preset_json);
                        let parsed: serde_json::Value =
                            serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                        if parsed["ok"].as_bool().unwrap_or(false) {
                            crate::ameui::republish_notes_from_engine(core, &notes);
                            status.set(format!(
                                "LOGICAL {label}: {} MATCHED · {} CHANGED",
                                parsed["matched"], parsed["changed"]
                            ));
                        } else {
                            let code = parsed["code"]
                                .as_str()
                                .unwrap_or("failed")
                                .to_ascii_uppercase();
                            status.set(format!("LOGICAL {label}: {code}"));
                        }
                    })
                    .into()
            })
            .collect()
    }
}
