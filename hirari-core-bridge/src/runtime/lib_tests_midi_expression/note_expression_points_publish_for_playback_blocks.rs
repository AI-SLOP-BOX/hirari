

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
