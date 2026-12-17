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
    let curves: serde_json::Value =
        serde_json::from_str(json).expect("expression JSON must parse");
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
        notes[0]["note_expression"].as_array().expect("curves").len(),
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
