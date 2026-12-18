fn note_expression_test_note(track: u32) -> crate::project_contracts::MidiNoteContract {
    crate::project_contracts::MidiNoteContract {
        track_id: track,
        region_id: 0,
        pitch: 60,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 480,
        length_samples: 480,
        lyric: String::new(),
        phoneme: String::new(),
        pitch_curve_cents: Vec::new(),
        vibrato_depth_cents: 0,
        vibrato_rate_millihz: 5_000,
        portamento_samples: 0,
        probability: 100,
        repeat_count: 1,
        take_id: 0,
        voice: 0,
        grace: false,
        stem_up: None,
        fermata: false,
        volta: 0,
        slur_start: false,
        slur_end: false,
        hairpin: 0,
        breath: false,
        ottava: 0,
        ornament: 0,
        arpeggio: false,
        tremolo: 0,
        gliss_start: false,
        gliss_end: false,
        cue: false,
        harmonic: false,
        fingering: 0,
        let_ring: false,
        slash_head: false,
        string_number: 0,
        parenthesized: false,
        note_expression: Vec::new(),
    }
}

fn note_expression_parameters(json: &str) -> Vec<String> {
    let curves: serde_json::Value = serde_json::from_str(json).expect("expression JSON must parse");
    curves
        .as_array()
        .expect("curves must be an array")
        .iter()
        .map(|curve| {
            curve["parameter"]
                .as_str()
                .expect("parameter tag")
                .to_owned()
        })
        .collect()
}

#[test]
fn note_expression_curves_edit_read_remove_and_round_trip() {
    use crate::mpe::{NoteExpressionParameter, NoteExpressionPoint};

    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    assert!(core.replace_midi_note_contracts(vec![note_expression_test_note(track)], true));
    let expression = || core.midi_note_expression_json(track, 480, 60);
    let points = |offset_samples: u64, value: f32| NoteExpressionPoint {
        offset_samples,
        value,
    };

    assert_eq!(expression(), "[]");
    // Unknown notes, out-of-range controllers and malformed points are
    // refused without writing.
    assert!(!core.set_midi_note_expression(
        track,
        481,
        60,
        NoteExpressionParameter::Pitch,
        vec![points(0, 0.5)],
    ));
    assert!(!core.set_midi_note_expression(
        track,
        480,
        61,
        NoteExpressionParameter::Pitch,
        vec![points(0, 0.5)],
    ));
    assert!(!core.set_midi_note_expression(
        track,
        480,
        60,
        NoteExpressionParameter::Controller(128),
        vec![points(0, 0.5)],
    ));
    assert!(!core.set_midi_note_expression(
        0,
        480,
        60,
        NoteExpressionParameter::Pitch,
        vec![points(0, 0.5)],
    ));
    for bad in [
        vec![points(0, 1.5)],
        vec![points(0, f32::NAN)],
        vec![points(481, 0.5)],
        vec![points(100, 0.5), points(100, 0.25)],
        vec![points(200, 0.5), points(100, 0.25)],
    ] {
        assert!(
            !core.set_midi_note_expression(
                track,
                480,
                60,
                NoteExpressionParameter::Pressure,
                bad.clone(),
            ),
            "{bad:?} must be refused"
        );
        assert_eq!(expression(), "[]", "{bad:?} must not write");
    }

    // Curves are stored in parameter order, and replacing one curve leaves
    // the other parameters alone.
    assert!(core.set_midi_note_expression(
        track,
        480,
        60,
        NoteExpressionParameter::Pressure,
        vec![points(0, 0.0), points(240, 0.5), points(480, 1.0)],
    ));
    assert!(core.set_midi_note_expression(
        track,
        480,
        60,
        NoteExpressionParameter::Pitch,
        vec![points(0, -1.0), points(480, 1.0)],
    ));
    assert!(core.set_midi_note_expression(
        track,
        480,
        60,
        NoteExpressionParameter::Controller(74),
        vec![points(120, 0.25)],
    ));
    assert_eq!(
        note_expression_parameters(&expression()),
        vec!["pitch", "pressure", "controller:74"]
    );
    let curves: serde_json::Value =
        serde_json::from_str(&expression()).expect("expression JSON must parse");
    let pressure = curves[1]["points"].as_array().expect("points array");
    assert_eq!(pressure.len(), 3);
    assert_eq!(pressure[1]["offset_samples"].as_u64(), Some(240));
    assert!((pressure[1]["value"].as_f64().expect("value") - 0.5).abs() < 1.0e-6);

    // Replacing a curve is an edit; repeating the identical curve is a no-op.
    assert!(core.set_midi_note_expression(
        track,
        480,
        60,
        NoteExpressionParameter::Controller(74),
        vec![points(120, 0.75)],
    ));
    assert!(!core.set_midi_note_expression(
        track,
        480,
        60,
        NoteExpressionParameter::Controller(74),
        vec![points(120, 0.75)],
    ));
    // An empty curve removes only that parameter.
    assert!(core.set_midi_note_expression(
        track,
        480,
        60,
        NoteExpressionParameter::Pitch,
        Vec::new(),
    ));
    assert_eq!(
        note_expression_parameters(&expression()),
        vec!["pressure", "controller:74"]
    );

    // The document serialization carries the curves and leaves them out when
    // a note has none.
    let notes: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
    assert_eq!(
        notes[0]["note_expression"]
            .as_array()
            .expect("curves")
            .len(),
        2
    );
    assert!(core.clear_midi_note_expression(track, 480, 60));
    assert!(!core.clear_midi_note_expression(track, 480, 60));
    assert_eq!(expression(), "[]");
    let notes: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
    assert!(
        notes[0].get("note_expression").is_none(),
        "empty curves stay out of the document JSON"
    );

    // Each edit is its own undo step.
    assert!(core.set_midi_note_expression(
        track,
        480,
        60,
        NoteExpressionParameter::Timbre,
        vec![points(0, 0.5)],
    ));
    assert!(core.set_midi_note_expression(
        track,
        480,
        60,
        NoteExpressionParameter::Pressure,
        vec![points(0, 1.0)],
    ));
    core.undo();
    assert_eq!(note_expression_parameters(&expression()), vec!["timbre"]);
    core.undo();
    assert_eq!(expression(), "[]");
}

#[test]
fn controller_lanes_convert_to_note_expression_curves_and_keep_unmatched() {
    use crate::mpe::{NoteExpressionMidiSetup, NoteExpressionParameter, NoteExpressionPoint};
    use crate::project_contracts::{ClipControllerEventContract, ClipControllerKind};

    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    let mut first = note_expression_test_note(track);
    first.start_sample = 1_000;
    first.length_samples = 1_000;
    let mut second = note_expression_test_note(track);
    second.start_sample = 5_000;
    second.length_samples = 1_000;
    second.pitch = 67;
    assert!(core.replace_midi_note_contracts(vec![first, second], true));
    assert!(core.set_midi_note_expression(
        track,
        5_000,
        67,
        NoteExpressionParameter::Pressure,
        vec![NoteExpressionPoint {
            offset_samples: 0,
            value: -0.25,
        }],
    ));

    let pitch_bend = |sample: u64, value: i32| ClipControllerEventContract {
        track_id: track,
        region_id: 0,
        kind: ClipControllerKind::PitchBend,
        sample,
        value,
    };
    let cc = |number: u8, sample: u64, value: i32| ClipControllerEventContract {
        track_id: track,
        region_id: 0,
        kind: ClipControllerKind::Cc { number },
        sample,
        value,
    };
    assert!(core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::PitchBend,
        vec![
            pitch_bend(1_500, 4_096),
            pitch_bend(5_500, -4_096),
            // After every note: stays in the ordinary lane.
            pitch_bend(9_000, 8_191),
        ],
    ));
    assert!(core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 74 },
        vec![cc(74, 5_200, 127), cc(74, 6_000, 0)],
    ));
    assert!(core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 1 },
        // Not enabled in the default setup: stays in the ordinary lane.
        vec![cc(1, 1_200, 64)],
    ));

    let summary: serde_json::Value =
        serde_json::from_str(&core.convert_midi_controllers_to_note_expression_json(track, ""))
            .expect("summary JSON must parse");
    assert_eq!(summary["ok"], serde_json::json!(true));
    assert_eq!(summary["converted_points"], serde_json::json!(4));
    assert_eq!(summary["remaining_events"], serde_json::json!(2));
    assert_eq!(summary["updated_notes"], serde_json::json!(2));

    assert_eq!(
        note_expression_parameters(&core.midi_note_expression_json(track, 1_000, 60)),
        vec!["pitch"]
    );
    let curves: serde_json::Value =
        serde_json::from_str(&core.midi_note_expression_json(track, 1_000, 60))
            .expect("curves JSON must parse");
    assert_eq!(curves[0]["points"][0]["offset_samples"], 500);
    assert!((curves[0]["points"][0]["value"].as_f64().expect("value") - 0.5).abs() < 1.0e-6);

    // The second note keeps its Pressure curve and gains Pitch and CC 74.
    assert_eq!(
        note_expression_parameters(&core.midi_note_expression_json(track, 5_000, 67)),
        vec!["pitch", "pressure", "controller:74"]
    );
    let curves: serde_json::Value =
        serde_json::from_str(&core.midi_note_expression_json(track, 5_000, 67))
            .expect("curves JSON must parse");
    assert_eq!(curves[2]["points"][0]["offset_samples"], 200);
    assert_eq!(curves[2]["points"][0]["value"].as_f64(), Some(1.0));
    assert_eq!(curves[2]["points"][1]["offset_samples"], 1_000);
    assert_eq!(curves[2]["points"][1]["value"].as_f64(), Some(-1.0));
    assert_eq!(curves[1]["points"][0]["value"].as_f64(), Some(-0.25));

    // One undo step reverts the whole conversion.
    core.undo();
    assert_eq!(core.midi_note_expression_json(track, 1_000, 60), "[]");
    assert_eq!(
        note_expression_parameters(&core.midi_note_expression_json(track, 5_000, 67)),
        vec!["pressure"]
    );

    // A setup without enabled controllers leaves CC lanes alone.
    let other = core.add_midi_track();
    assert_ne!(other, 0);
    let mut note = note_expression_test_note(other);
    note.start_sample = 100;
    note.length_samples = 400;
    assert!(core.replace_midi_note_contracts(vec![note], true));
    assert!(core.set_clip_controller_events(
        other,
        0,
        ClipControllerKind::Cc { number: 74 },
        vec![ClipControllerEventContract {
            track_id: other,
            region_id: 0,
            kind: ClipControllerKind::Cc { number: 74 },
            sample: 200,
            value: 127,
        }],
    ));
    let mut setup = NoteExpressionMidiSetup::cubase_default();
    setup.enabled_controllers.clear();
    let setup_json = serde_json::to_string(&setup).expect("setup JSON");
    let summary: serde_json::Value = serde_json::from_str(
        &core.convert_midi_controllers_to_note_expression_json(other, &setup_json),
    )
    .expect("summary JSON must parse");
    assert_eq!(summary["ok"], serde_json::json!(true));
    assert_eq!(summary["converted_points"], serde_json::json!(0));
    assert_eq!(summary["remaining_events"], serde_json::json!(1));
    assert_eq!(summary["updated_notes"], serde_json::json!(0));
    assert_eq!(core.midi_note_expression_json(other, 100, 60), "[]");

    // Invalid requests refuse without touching the notes.
    let invalid: serde_json::Value =
        serde_json::from_str(&core.convert_midi_controllers_to_note_expression_json(0, ""))
            .expect("error JSON must parse");
    assert_eq!(invalid["ok"], serde_json::json!(false));
    assert_eq!(invalid["code"], serde_json::json!("invalid_track"));
    let invalid: serde_json::Value = serde_json::from_str(
        &core.convert_midi_controllers_to_note_expression_json(track, "{not json"),
    )
    .expect("error JSON must parse");
    assert_eq!(invalid["ok"], serde_json::json!(false));
    assert_eq!(invalid["code"], serde_json::json!("invalid_setup"));
}

#[test]
fn note_expression_curves_render_back_into_controller_lanes() {
    use crate::mpe::{NoteExpressionParameter, NoteExpressionPoint};
    use crate::project_contracts::{ClipControllerEventContract, ClipControllerKind};

    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    let mut note = note_expression_test_note(track);
    note.start_sample = 1_000;
    note.length_samples = 1_000;
    assert!(core.replace_midi_note_contracts(vec![note], true));
    let points = |white: &[(u64, f32)]| -> Vec<NoteExpressionPoint> {
        white
            .iter()
            .map(|(offset_samples, value)| NoteExpressionPoint {
                offset_samples: *offset_samples,
                value: *value,
            })
            .collect()
    };
    assert!(core.set_midi_note_expression(
        track,
        1_000,
        60,
        NoteExpressionParameter::Pitch,
        points(&[(0, -1.0), (500, 0.5)]),
    ));
    assert!(core.set_midi_note_expression(
        track,
        1_000,
        60,
        NoteExpressionParameter::Controller(74),
        points(&[(250, 1.0)]),
    ));
    assert!(core.set_midi_note_expression(
        track,
        1_000,
        60,
        NoteExpressionParameter::Timbre,
        points(&[(500, 0.0)]),
    ));
    assert!(core.set_midi_note_expression(
        track,
        1_000,
        60,
        NoteExpressionParameter::Pressure,
        points(&[(0, 0.5)]),
    ));
    // An existing lane point between the rendered samples stays.
    assert!(core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::PitchBend,
        vec![ClipControllerEventContract {
            track_id: track,
            region_id: 0,
            kind: ClipControllerKind::PitchBend,
            sample: 1_200,
            value: 55,
        }],
    ));

    let summary: serde_json::Value =
        serde_json::from_str(&core.render_midi_note_expression_to_controller_lanes_json(track))
            .expect("summary JSON must parse");
    assert_eq!(summary["ok"], serde_json::json!(true));
    assert_eq!(summary["converted_points"], serde_json::json!(4));
    assert_eq!(summary["lanes_written"], serde_json::json!(2));
    assert_eq!(summary["unmapped_curves"], serde_json::json!(1));

    let bend: Vec<(u64, i32)> = core
        .clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
        .into_iter()
        .map(|event| (event.sample, event.value))
        .collect();
    assert_eq!(bend, vec![(1_000, -8_192), (1_200, 55), (1_500, 4_096)]);
    let cc74: Vec<(u64, i32)> = core
        .clip_controller_events_lane(track, 0, ClipControllerKind::Cc { number: 74 })
        .into_iter()
        .map(|event| (event.sample, event.value))
        .collect();
    // Controller(74) at 1_250 and Timbre (also CC 74) at 1_500.
    assert_eq!(cc74, vec![(1_250, 127), (1_500, 64)]);

    // The note curves stay, so clearing them and rendering again writes no
    // lane points and leaves the existing lanes alone.
    assert_eq!(
        note_expression_parameters(&core.midi_note_expression_json(track, 1_000, 60)),
        vec!["pitch", "pressure", "timbre", "controller:74"]
    );
    assert!(core.clear_midi_note_expression(track, 1_000, 60));
    let summary: serde_json::Value =
        serde_json::from_str(&core.render_midi_note_expression_to_controller_lanes_json(track))
            .expect("summary JSON must parse");
    assert_eq!(summary["converted_points"], serde_json::json!(0));
    assert_eq!(summary["lanes_written"], serde_json::json!(0));
    assert_eq!(summary["unmapped_curves"], serde_json::json!(0));
    assert_eq!(
        core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
            .len(),
        3
    );

    let empty = core.add_midi_track();
    assert_ne!(empty, 0);
    let summary: serde_json::Value =
        serde_json::from_str(&core.render_midi_note_expression_to_controller_lanes_json(empty))
            .expect("summary JSON must parse");
    assert_eq!(summary["ok"], serde_json::json!(true));
    assert_eq!(summary["converted_points"], serde_json::json!(0));
    let invalid: serde_json::Value =
        serde_json::from_str(&core.render_midi_note_expression_to_controller_lanes_json(0))
            .expect("error JSON must parse");
    assert_eq!(invalid["ok"], serde_json::json!(false));
    assert_eq!(invalid["code"], serde_json::json!("invalid_track"));
}

#[test]
fn note_expression_copies_to_selected_notes_with_length_truncation() {
    use crate::mpe::{NoteExpressionParameter, NoteExpressionPoint};

    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    let other = core.add_midi_track();
    assert_ne!(other, 0);
    let mut source = note_expression_test_note(track);
    source.start_sample = 0;
    source.length_samples = 1_000;
    let mut short = note_expression_test_note(track);
    short.start_sample = 2_000;
    short.length_samples = 400;
    let mut long = note_expression_test_note(track);
    long.start_sample = 4_000;
    long.length_samples = 2_000;
    let mut foreign = note_expression_test_note(other);
    foreign.start_sample = 0;
    assert!(core.replace_midi_note_contracts(vec![source, short, long, foreign], true));
    assert!(core.set_midi_note_expression(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        vec![
            NoteExpressionPoint {
                offset_samples: 0,
                value: -1.0,
            },
            NoteExpressionPoint {
                offset_samples: 1_000,
                value: 1.0,
            },
        ],
    ));
    assert!(core.set_midi_note_expression(
        track,
        2_000,
        60,
        NoteExpressionParameter::Pitch,
        vec![NoteExpressionPoint {
            offset_samples: 0,
            value: 0.25,
        }],
    ));
    assert!(core.set_midi_note_expression(
        track,
        2_000,
        60,
        NoteExpressionParameter::Pressure,
        vec![NoteExpressionPoint {
            offset_samples: 0,
            value: 0.5,
        }],
    ));

    // Only the selected parameter is copied: the source's Pitch lands on
    // both targets, truncated to the shorter note, which keeps its Pressure.
    assert_eq!(
        core.copy_midi_note_expression(
            track,
            0,
            60,
            vec![(2_000, 60), (4_000, 60), (2_000, 60)],
            Some(NoteExpressionParameter::Pitch),
        ),
        2
    );
    let copied: serde_json::Value =
        serde_json::from_str(&core.midi_note_expression_json(track, 2_000, 60))
            .expect("expression JSON");
    assert_eq!(copied.as_array().expect("curves").len(), 2);
    assert_eq!(copied[0]["parameter"], serde_json::json!("pitch"));
    assert_eq!(copied[0]["points"].as_array().expect("points").len(), 1);
    assert_eq!(copied[0]["points"][0]["offset_samples"], 0);
    assert_eq!(copied[0]["points"][0]["value"].as_f64(), Some(-1.0));
    assert_eq!(copied[1]["parameter"], serde_json::json!("pressure"));
    let copied_long: serde_json::Value =
        serde_json::from_str(&core.midi_note_expression_json(track, 4_000, 60))
            .expect("expression JSON");
    assert_eq!(
        copied_long[0]["points"].as_array().expect("points").len(),
        2
    );
    assert_eq!(copied_long[0]["points"][1]["value"].as_f64(), Some(1.0));

    // Copying every curve replaces all of the target's curves; the source
    // and the other track's note are untouched. A track without curves
    // copies nothing.
    assert_eq!(
        core.copy_midi_note_expression(track, 0, 60, vec![(2_000, 60)], None),
        1
    );
    let all: serde_json::Value =
        serde_json::from_str(&core.midi_note_expression_json(track, 2_000, 60))
            .expect("expression JSON");
    assert_eq!(all.as_array().expect("curves").len(), 1);
    assert_eq!(all[0]["parameter"], serde_json::json!("pitch"));
    assert_eq!(all[0]["points"].as_array().expect("points").len(), 1);
    assert_eq!(
        core.copy_midi_note_expression(track, 0, 60, vec![(4_000, 61)], None),
        0
    );
    assert_eq!(
        core.copy_midi_note_expression(other, 0, 60, vec![(0, 60)], None),
        0
    );

    // One undo step reverts the last copy; refusals write nothing.
    core.undo();
    let undone: serde_json::Value =
        serde_json::from_str(&core.midi_note_expression_json(track, 2_000, 60))
            .expect("expression JSON");
    assert_eq!(undone.as_array().expect("curves").len(), 2);
    assert_eq!(
        core.copy_midi_note_expression(0, 0, 60, vec![(2_000, 60)], None),
        0
    );
    assert_eq!(
        core.copy_midi_note_expression(track, 0, 60, Vec::new(), None),
        0
    );
}

#[test]
fn note_expression_points_upsert_in_offset_order() {
    use crate::mpe::{NoteExpressionParameter, NoteExpressionPoint};

    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    let mut note = note_expression_test_note(track);
    note.start_sample = 0;
    note.length_samples = 1_000;
    assert!(core.replace_midi_note_contracts(vec![note], true));
    assert!(!core.set_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        1_001,
        0.5,
    ));
    assert!(!core.set_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        0,
        1.5,
    ));
    assert!(!core.set_midi_note_expression_point(
        track,
        0,
        61,
        NoteExpressionParameter::Pitch,
        0,
        0.5,
    ));
    assert!(!core.set_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Controller(128),
        0,
        0.5,
    ));
    assert_eq!(core.midi_note_expression_json(track, 0, 60), "[]");

    // The first point creates the curve; a later point inserts before it
    // in offset order and an existing offset is replaced.
    assert!(core.set_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        500,
        0.5,
    ));
    assert!(core.set_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        0,
        -1.0,
    ));
    assert!(core.set_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        1_000,
        1.0,
    ));
    assert!(!core.set_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        500,
        0.5,
    ));
    assert!(core.set_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        500,
        0.75,
    ));
    assert!(core.set_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pressure,
        250,
        0.25,
    ));
    assert_eq!(
        note_expression_parameters(&core.midi_note_expression_json(track, 0, 60)),
        vec!["pitch", "pressure"]
    );
    let curves: serde_json::Value =
        serde_json::from_str(&core.midi_note_expression_json(track, 0, 60))
            .expect("expression JSON");
    let pitch: Vec<(u64, f64)> = curves[0]["points"]
        .as_array()
        .expect("points")
        .iter()
        .map(|point| {
            (
                point["offset_samples"].as_u64().expect("offset"),
                point["value"].as_f64().expect("value"),
            )
        })
        .collect();
    assert_eq!(pitch, vec![(0, -1.0), (500, 0.75), (1_000, 1.0)]);
    assert_eq!(curves[1]["points"][0]["offset_samples"], 250);

    // Each point edit is its own undo step.
    core.undo();
    let curves: serde_json::Value =
        serde_json::from_str(&core.midi_note_expression_json(track, 0, 60))
            .expect("expression JSON");
    assert_eq!(curves.as_array().expect("curves").len(), 1);
    assert_eq!(curves[0]["points"].as_array().expect("points").len(), 3);
    assert_eq!(curves[0]["points"][1]["value"].as_f64(), Some(0.75));
}

#[test]
fn note_expression_points_publish_for_playback_blocks() {
    use crate::mpe::{NoteExpressionParameter, NoteExpressionPoint};

    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(44_100, 128));
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    core.set_midi_note(track, 60, 100, 0, 96);
    assert!(core.set_midi_note_expression(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        vec![
            NoteExpressionPoint {
                offset_samples: 0,
                value: -1.0,
            },
            NoteExpressionPoint {
                offset_samples: 32,
                value: 0.5,
            },
            NoteExpressionPoint {
                offset_samples: 64,
                value: 1.0,
            },
        ],
    ));
    assert!(core.set_midi_note_expression(
        track,
        0,
        60,
        NoteExpressionParameter::Controller(74),
        vec![NoteExpressionPoint {
            offset_samples: 80,
            value: 0.75,
        }],
    ));

    let first = core.midi_expression_playback_events(0, 64);
    assert_eq!(first.len(), 2);
    assert_eq!((first[0].sample, first[0].kind, first[0].channel), (0, 0, 1));
    assert_eq!(first[0].value, -8_192);
    assert_eq!((first[1].sample, first[1].kind, first[1].value), (32, 0, 4_096));
    let second = core.midi_expression_playback_events(64, 64);
    assert_eq!(second.len(), 2);
    assert_eq!((second[0].sample, second[0].kind, second[0].value), (64, 0, 8_191));
    assert_eq!(
        (
            second[1].sample,
            second[1].kind,
            second[1].controller,
            second[1].value
        ),
        (80, 1, 74, 111)
    );
    assert!(core.midi_expression_playback_events(128, 64).is_empty());

    // A new project clears the published playback expressions.
    core.new_project();
    assert!(core.midi_expression_playback_events(0, 64).is_empty());
}

#[test]
fn note_expression_points_remove_and_keep_the_other_curves() {
    use crate::mpe::{NoteExpressionParameter, NoteExpressionPoint};

    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    let mut note = note_expression_test_note(track);
    note.start_sample = 0;
    note.length_samples = 1_000;
    assert!(core.replace_midi_note_contracts(vec![note], true));
    for (parameter, points) in [
        (
            NoteExpressionParameter::Pitch,
            vec![
                NoteExpressionPoint {
                    offset_samples: 0,
                    value: 0.0,
                },
                NoteExpressionPoint {
                    offset_samples: 500,
                    value: 0.5,
                },
                NoteExpressionPoint {
                    offset_samples: 1_000,
                    value: 1.0,
                },
            ],
        ),
        (
            NoteExpressionParameter::Pressure,
            vec![NoteExpressionPoint {
                offset_samples: 0,
                value: 0.25,
            }],
        ),
    ] {
        assert!(core.set_midi_note_expression(track, 0, 60, parameter, points));
    }
    assert!(!core.remove_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        501,
    ));
    assert!(!core.remove_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Timbre,
        500,
    ));
    assert!(!core.remove_midi_note_expression_point(
        track,
        0,
        61,
        NoteExpressionParameter::Pitch,
        500,
    ));
    assert!(!core.remove_midi_note_expression_point(
        0,
        0,
        60,
        NoteExpressionParameter::Pitch,
        500,
    ));

    // Removing a middle point keeps the curve's other points and the
    // other parameter's curve.
    assert!(core.remove_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pitch,
        500,
    ));
    let curves: serde_json::Value =
        serde_json::from_str(&core.midi_note_expression_json(track, 0, 60))
            .expect("expression JSON must parse");
    assert_eq!(
        note_expression_parameters(&core.midi_note_expression_json(track, 0, 60)),
        vec!["pitch", "pressure"]
    );
    let pitch: Vec<(u64, f64)> = curves[0]["points"]
        .as_array()
        .expect("points")
        .iter()
        .map(|point| {
            (
                point["offset_samples"].as_u64().expect("offset"),
                point["value"].as_f64().expect("value"),
            )
        })
        .collect();
    assert_eq!(pitch, vec![(0, 0.0), (1_000, 1.0)]);

    // Removing the last point of a curve removes the curve itself; the
    // other parameter's curve stays.
    assert!(core.remove_midi_note_expression_point(
        track,
        0,
        60,
        NoteExpressionParameter::Pressure,
        0,
    ));
    assert_eq!(
        note_expression_parameters(&core.midi_note_expression_json(track, 0, 60)),
        vec!["pitch"]
    );
    // One undo step brings the removed Pressure curve back.
    core.undo();
    assert_eq!(
        note_expression_parameters(&core.midi_note_expression_json(track, 0, 60)),
        vec!["pitch", "pressure"]
    );
}
