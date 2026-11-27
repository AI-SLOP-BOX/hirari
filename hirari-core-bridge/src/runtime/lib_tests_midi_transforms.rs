fn authored_transform_note(start_sample: u64) -> crate::project_contracts::MidiNoteContract {
    crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 60,
        midi_channel: 0,
        articulation: 3,
        velocity: 100,
        start_sample,
        length_samples: 480,
        lyric: "la".to_owned(),
        phoneme: "a".to_owned(),
        pitch_curve_cents: vec![-25, 0, 25],
        vibrato_depth_cents: 35,
        vibrato_rate_millihz: 6_500,
        portamento_samples: 120,
        probability: 75,
        repeat_count: 2,
    }
}

fn assert_transform_preserves_authoring_state(
    start_sample: u64,
    transform: impl FnOnce(&crate::HirariCore) -> bool,
) {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.set_tempo(120.0));
    let before = vec![authored_transform_note(start_sample)];
    assert!(core.replace_midi_note_contracts(before.clone(), false));
    let before_rates = core.midi_vibrato_rates.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert!(transform(&core));
    let changed = core.scheduled_midi_notes.lock().unwrap().clone();
    assert_ne!(changed, before);
    let mut without_timing = changed.clone();
    without_timing[0].start_sample = before[0].start_sample;
    without_timing[0].velocity = before[0].velocity;
    assert_eq!(without_timing, before);
    let changed_rates = core.midi_vibrato_rates.lock().unwrap().clone();
    assert_eq!(
        changed_rates.get(&(1, 0, 60, changed[0].start_sample)),
        Some(&6_500)
    );
    assert_eq!(core.undo_depth(), depth + 1);

    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
    assert_eq!(*core.midi_vibrato_rates.lock().unwrap(), before_rates);
    core.redo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), changed);
    assert_eq!(*core.midi_vibrato_rates.lock().unwrap(), changed_rates);
}

#[test]
fn scheduled_swing_preserves_authoring_metadata_through_undo_redo() {
    assert_transform_preserves_authoring_state(11_025, |core| {
        core.apply_swing_scheduled_midi(0.5, 1.0)
    });
}

#[test]
fn scheduled_quantize_preserves_authoring_metadata_through_undo_redo() {
    assert_transform_preserves_authoring_state(8_000, |core| {
        core.quantize_scheduled_midi(0.5, 1.0)
    });
}

#[test]
fn scheduled_humanize_preserves_authoring_metadata_through_undo_redo() {
    assert_transform_preserves_authoring_state(8_000, |core| {
        core.humanize_scheduled_midi(0.1, 20, 42)
    });
}
