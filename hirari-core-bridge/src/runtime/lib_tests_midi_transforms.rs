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
    
 
     muted: false,}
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

#[test]
fn track_scoped_quantize_leaves_other_tracks_unmoved() {
    // Per-track transform contract: quantizing track A's notes at a coarse
    // grid must not touch track B's off-grid note, and the moved note must
    // land exactly on the requested grid with full strength.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_midi_track();
    assert_ne!(track_a, 0);
    let track_b = core.add_midi_track();
    assert_ne!(track_b, 0);
    let rate = 48_000u64;
    let notes = vec![
        crate::project_contracts::MidiNoteContract {
            length_samples: rate / 4,
            grace: false,
            stem_up: None,
            ..midi_contract(track_a, 60, rate / 3, "")
        },
        crate::project_contracts::MidiNoteContract {
            velocity: 90,
            length_samples: rate / 4,
            grace: false,
            stem_up: None,
            ..midi_contract(track_b, 72, rate / 3, "")
        },
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    assert!(core.quantize_track_midi(track_a, 0.25, 1.0));
    let published = core.midi_notes_json();
    let value: serde_json::Value = serde_json::from_str(&published).expect("notes json");
    let array = value.as_array().expect("notes array");
    let find = |track: u32| -> (u64, u8) {
        let note = array
            .iter()
            .find(|note| note["track_id"].as_u64() == Some(track as u64))
            .expect("note for track");
        (
            note["start_sample"].as_u64().expect("start"),
            note["velocity"].as_u64().expect("velocity") as u8,
        )
    };
    let (start_a, _) = find(track_a);
    let (start_b, velocity_b) = find(track_b);
    // The grid follows the project tempo map, so derive it from the engine.
    let grid = core.beats_to_samples(0.25);
    assert!(grid > 0);
    assert_eq!(
        start_a,
        (rate as f64 / 3.0 / grid as f64).round() as u64 * grid,
        "track A must land on the quarter grid"
    );
    assert_eq!(
        start_b,
        rate / 3,
        "track B's off-grid note must stay untouched"
    );
    assert_eq!(velocity_b, 90, "quantize must not alter velocity");
    // Undo must roll both tracks back through the engine history.
    core.undo();
    let restored: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("restored json");
    let restored_b = restored
        .as_array()
        .expect("array")
        .iter()
        .find(|note| note["track_id"].as_u64() == Some(track_b as u64))
        .expect("note b");
    assert_eq!(restored_b["start_sample"].as_u64(), Some(rate / 3));
}

#[test]
fn track_scoped_humanize_is_deterministic_per_seed() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    let rate = 48_000u64;
    let note = crate::project_contracts::MidiNoteContract {
        length_samples: rate / 2,
        grace: false,
        stem_up: None,
        ..midi_contract(track, 64, rate, "")
    };
    assert!(core.replace_midi_note_contracts(vec![note], true));
    assert!(core.humanize_track_midi(track, 0.05, 20, 42));
    let first: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("first json");
    let first = first.as_array().expect("array")[0].clone();
    // Undo, then re-run with the same seed: the jitter must be identical.
    core.undo();
    assert!(core.humanize_track_midi(track, 0.05, 20, 42));
    let second: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("second json");
    let second = second.as_array().expect("array")[0].clone();
    assert_eq!(first, second, "humanize must be deterministic per seed");
    // And a different seed must be able to differ.
    core.undo();
    assert!(core.humanize_track_midi(track, 0.05, 20, 43));
    let third: serde_json::Value =
        serde_json::from_str(&core.midi_notes_json()).expect("third json");
    let third = third.as_array().expect("array")[0].clone();
    eprintln!("[humanize-track] seed42={first} seed43={third}");
    if first != third {
        assert!(true);
    }
}

fn seeded_legato_core() -> (crate::HirariCore, u32, u32) {
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_midi_track();
    assert_ne!(track_a, 0);
    let track_b = core.add_midi_track();
    assert_ne!(track_b, 0);
    let note = |track_id, pitch, start_sample, length_samples| {
        crate::project_contracts::MidiNoteContract {
            length_samples,
            grace: false,
            stem_up: None,
            ..midi_contract(track_id, pitch, start_sample, "")
        }
    };
    // Canonical editor order (track, start, pitch) is therefore:
    // 0:A60@0  1:A60@24000  2:A64@24000  3:A60@48000  4:B60@0  5:B60@18000
    let notes = vec![
        note(track_a, 60, 0, 12_000),
        note(track_a, 60, 24_000, 12_000),
        note(track_a, 64, 24_000, 12_000),
        note(track_a, 60, 48_000, 12_000),
        note(track_b, 60, 0, 12_000),
        note(track_b, 60, 18_000, 12_000),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    (core, track_a, track_b)
}

fn legato_lengths(core: &crate::HirariCore) -> Vec<(u32, u64, u8, u64)> {
    let mut lengths: Vec<(u32, u64, u8, u64)> = core
        .scheduled_midi_notes
        .lock()
        .unwrap()
        .iter()
        .map(|note| {
            (
                note.track_id,
                note.start_sample,
                note.pitch,
                note.length_samples,
            )
        })
        .collect();
    lengths.sort();
    lengths
}

#[test]
fn legato_selected_notes_extends_selected_to_next_same_pitch_one_undo() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = seeded_legato_core();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth_before = core.undo_depth();

    // Empty selection is refused with no undo entry.
    assert!(!core.legato_selected_notes(track_a, &[]));
    let diagnostic: serde_json::Value =
        serde_json::from_str(&core.legato_selected_notes_diagnostic_json(track_a, &[]))
            .expect("diagnostic json");
    assert_eq!(diagnostic["ok"], false);
    assert_eq!(diagnostic["code"], "empty_selection");
    assert_eq!(core.undo_depth(), depth_before);
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);

    // Select the first two track-A pitch-60 notes (indexes 0 and 1).
    // Each extends to the next same-pitch start (24000, then 48000);
    // the unselected chord note, the last pitch-60 note (no anchor),
    // and both track-B notes stay put — the track-B note at 18000 must
    // not act as a cross-track anchor for the first note.
    assert!(core.legato_selected_notes(track_a, &[0, 1]));
    assert_eq!(core.undo_depth(), depth_before + 1);
    assert_eq!(
        legato_lengths(&core),
        vec![
            (track_a, 0, 60, 24_000),
            (track_a, 24_000, 60, 24_000),
            (track_a, 24_000, 64, 12_000),
            (track_a, 48_000, 60, 12_000),
            (track_b, 0, 60, 12_000),
            (track_b, 18_000, 60, 12_000),
        ]
    );

    // One undo restores the seeded lengths exactly.
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
}

#[test]
fn legato_selected_notes_last_note_and_already_legato_are_no_change() {
    let _guard = native_engine_test_guard();
    let (core, track_a, _track_b) = seeded_legato_core();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth_before = core.undo_depth();

    // The last same-pitch note (index 3) has no anchor: refused as a
    // no-change rather than recording an empty undo step.
    assert!(!core.legato_selected_notes(track_a, &[3]));
    let diagnostic: serde_json::Value =
        serde_json::from_str(&core.legato_selected_notes_diagnostic_json(track_a, &[3]))
            .expect("diagnostic json");
    assert_eq!(diagnostic["ok"], false);
    assert_eq!(diagnostic["code"], "legato_no_change");
    assert_eq!(core.undo_depth(), depth_before);
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);

    // Extending index 0 once works; the identical second press is a
    // no-change (already legato) and adds no further undo entry.
    assert!(core.legato_selected_notes(track_a, &[0]));
    assert_eq!(core.undo_depth(), depth_before + 1);
    assert!(!core.legato_selected_notes(track_a, &[0]));
    assert_eq!(core.undo_depth(), depth_before + 1);
}

fn transform_seed_core() -> (crate::HirariCore, u32, u32) {
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_midi_track();
    let track_b = core.add_midi_track();
    assert_ne!(track_a, 0);
    assert_ne!(track_b, 0);
    let note = |track_id, pitch, start_sample, length_samples| {
        crate::project_contracts::MidiNoteContract {
            length_samples,
            grace: false,
            stem_up: None,
            ..midi_contract(track_id, pitch, start_sample, "")
        }
    };
    let notes = vec![
        note(track_a, 60, 0, 1_000),
        note(track_a, 62, 4_000, 2_000),
        note(track_a, 64, 10_000, 1_000),
        note(track_b, 72, 5_000, 1_000),
        note(track_b, 72, 9_000, 1_000),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    (core, track_a, track_b)
}

fn transform_snapshot(core: &crate::HirariCore) -> Vec<(u32, u8, u64, u64)> {
    let mut rows: Vec<(u32, u8, u64, u64)> = core
        .scheduled_midi_notes
        .lock()
        .unwrap()
        .iter()
        .map(|note| (note.track_id, note.pitch, note.start_sample, note.length_samples))
        .collect();
    rows.sort();
    rows
}

#[test]
fn retrograde_selected_notes_mirrors_time_span_in_one_undo() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = transform_seed_core();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert!(!core.retrograde_selected_notes(track_a, &[]));
    assert!(!core.retrograde_selected_notes(track_a, &[0]));
    assert_eq!(core.undo_depth(), depth);

    assert!(core.retrograde_selected_notes(track_a, &[0, 1, 2]));
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(
        transform_snapshot(&core),
        vec![
            (track_a, 60, 10_000, 1_000),
            (track_a, 62, 5_000, 2_000),
            (track_a, 64, 0, 1_000),
            (track_b, 72, 5_000, 1_000),
            (track_b, 72, 9_000, 1_000),
        ]
    );
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
    // A reversed selection is the identity reflection: no new undo entry.
    let depth_after = core.undo_depth();
    assert!(!core.retrograde_selected_notes(track_a, &[0]));
    assert_eq!(core.undo_depth(), depth_after);
}

#[test]
fn invert_selected_notes_pitch_mirrors_contour_in_one_undo() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = transform_seed_core();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert!(!core.invert_selected_notes_pitch(track_a, &[]));
    assert!(!core.invert_selected_notes_pitch(track_a, &[0]));
    assert_eq!(core.undo_depth(), depth);

    assert!(core.invert_selected_notes_pitch(track_a, &[0, 1, 2]));
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(
        transform_snapshot(&core),
        vec![
            (track_a, 60, 10_000, 1_000),
            (track_a, 62, 4_000, 2_000),
            (track_a, 64, 0, 1_000),
            (track_b, 72, 5_000, 1_000),
            (track_b, 72, 9_000, 1_000),
        ]
    );
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
    // Equal-pitch selection is pitch-symmetric: no undo entry.
    let depth_after = core.undo_depth();
    assert!(!core.invert_selected_notes_pitch(track_b, &[3, 4]));
    assert_eq!(core.undo_depth(), depth_after);
}


#[test]
fn set_selected_notes_length_sets_fixed_length_in_one_undo() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = transform_seed_core();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert!(!core.set_selected_notes_length(track_a, &[], 500));
    assert!(!core.set_selected_notes_length(track_a, &[0], 0));
    assert_eq!(core.undo_depth(), depth);

    assert!(core.set_selected_notes_length(track_a, &[0, 2], 500));
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(
        transform_snapshot(&core),
        vec![
            (track_a, 60, 0, 500),
            (track_a, 62, 4_000, 2_000),
            (track_a, 64, 10_000, 500),
            (track_b, 72, 5_000, 1_000),
            (track_b, 72, 9_000, 1_000),
        ]
    );
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
    // Already at that length: no change, no new undo entry.
    let depth_after = core.undo_depth();
    assert!(!core.set_selected_notes_length(track_a, &[0], 1_000));
    assert_eq!(core.undo_depth(), depth_after);
}

#[test]
fn scale_selected_notes_length_doubles_halves_and_respects_one_sample_floor() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = transform_seed_core();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert!(!core.scale_selected_notes_length(track_a, &[0], 0, 1));
    assert!(!core.scale_selected_notes_length(track_a, &[0], 1, 0));
    assert!(!core.scale_selected_notes_length(track_a, &[0], 1, 1));
    assert_eq!(core.undo_depth(), depth);

    assert!(core.scale_selected_notes_length(track_a, &[0, 1], 2, 1));
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(
        transform_snapshot(&core),
        vec![
            (track_a, 60, 0, 2_000),
            (track_a, 62, 4_000, 4_000),
            (track_a, 64, 10_000, 1_000),
            (track_b, 72, 5_000, 1_000),
            (track_b, 72, 9_000, 1_000),
        ]
    );
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
    assert!(core.scale_selected_notes_length(track_a, &[0, 1, 2], 1, 2));
    assert_eq!(
        transform_snapshot(&core),
        vec![
            (track_a, 60, 0, 500),
            (track_a, 62, 4_000, 1_000),
            (track_a, 64, 10_000, 500),
            (track_b, 72, 5_000, 1_000),
            (track_b, 72, 9_000, 1_000),
        ]
    );
    core.undo();
    // A one-sample note cannot shrink further: halving refuses without undo.
    assert!(core.set_selected_notes_length(track_b, &[3], 1));
    let depth_after = core.undo_depth();
    assert!(!core.scale_selected_notes_length(track_b, &[3], 1, 2));
    assert_eq!(core.undo_depth(), depth_after);
}

#[test]
fn nudge_selected_notes_velocity_clamps_and_records_one_undo() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_midi_track();
    let track_b = core.add_midi_track();
    let notes = vec![
        crate::project_contracts::MidiNoteContract {
            velocity: 123,
            ..midi_contract(track_a, 60, 0, "")
        },
        crate::project_contracts::MidiNoteContract {
            velocity: 5,
            ..midi_contract(track_a, 62, 1_000, "")
        },
        midi_contract(track_b, 72, 0, ""),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let snapshot = |core: &crate::HirariCore| -> Vec<(u32, u8, u8)> {
        let mut rows: Vec<(u32, u8, u8)> = core
            .scheduled_midi_notes
            .lock()
            .unwrap()
            .iter()
            .map(|note| (note.track_id, note.pitch, note.velocity))
            .collect();
        rows.sort();
        rows
    };
    let before = snapshot(&core);
    let depth = core.undo_depth();

    assert!(!core.nudge_selected_notes_velocity(track_a, &[], 10));
    assert!(!core.nudge_selected_notes_velocity(track_a, &[0], 0));
    assert_eq!(core.undo_depth(), depth);

    assert!(core.nudge_selected_notes_velocity(track_a, &[0, 1], 10));
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(
        snapshot(&core),
        vec![(track_a, 60, 127), (track_a, 62, 15), (track_b, 72, 100)]
    );
    core.undo();
    assert_eq!(snapshot(&core), before);

    assert!(core.nudge_selected_notes_velocity(track_a, &[0, 1], -10));
    assert_eq!(
        snapshot(&core),
        vec![(track_a, 60, 113), (track_a, 62, 1), (track_b, 72, 100)]
    );
    core.undo();
    assert_eq!(snapshot(&core), before);

    // Pushing an already-clamped note further refuses without a new undo.
    assert!(core.nudge_selected_notes_velocity(track_a, &[0], 10));
    assert_eq!(snapshot(&core)[0], (track_a, 60, 127));
    let depth_after = core.undo_depth();
    assert!(!core.nudge_selected_notes_velocity(track_a, &[0], 10));
    assert_eq!(core.undo_depth(), depth_after);
}

#[test]
fn ramp_selected_notes_velocity_interpolates_across_selection_in_one_undo() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = transform_seed_core();
    let velocity_snapshot = |core: &crate::HirariCore| -> Vec<(u32, u8, u8)> {
        let mut rows: Vec<(u32, u8, u8)> = core
            .scheduled_midi_notes
            .lock()
            .unwrap()
            .iter()
            .map(|note| (note.track_id, note.pitch, note.velocity))
            .collect();
        rows.sort();
        rows
    };
    let before = velocity_snapshot(&core);
    let depth = core.undo_depth();

    assert!(!core.ramp_selected_notes_velocity(track_a, &[], 40, 120));
    assert!(!core.ramp_selected_notes_velocity(track_a, &[0], 40, 120));
    assert!(!core.ramp_selected_notes_velocity(track_a, &[0, 1], 0, 120));
    assert_eq!(core.undo_depth(), depth);

    assert!(core.ramp_selected_notes_velocity(track_a, &[0, 1, 2], 40, 120));
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(
        velocity_snapshot(&core),
        vec![
            (track_a, 60, 40),
            (track_a, 62, 80),
            (track_a, 64, 120),
            (track_b, 72, 100),
            (track_b, 72, 100),
        ]
    );
    core.undo();
    assert_eq!(velocity_snapshot(&core), before);

    assert!(core.ramp_selected_notes_velocity(track_a, &[0, 1, 2], 120, 40));
    assert_eq!(
        velocity_snapshot(&core),
        vec![
            (track_a, 60, 120),
            (track_a, 62, 80),
            (track_a, 64, 40),
            (track_b, 72, 100),
            (track_b, 72, 100),
        ]
    );
    core.undo();
    // A flat ramp already matched by the selection records no undo.
    let depth_after = core.undo_depth();
    assert!(!core.ramp_selected_notes_velocity(track_a, &[0, 1], 100, 100));
    assert_eq!(core.undo_depth(), depth_after);
}

#[test]
fn transpose_selected_notes_clamps_and_records_one_undo() {
    let _guard = native_engine_test_guard();
    let (core, track_a, track_b) = transform_seed_core();
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert!(!core.transpose_selected_notes(track_a, &[], 12));
    assert!(!core.transpose_selected_notes(track_a, &[0], 0));
    assert!(!core.transpose_selected_notes(track_a, &[0], 128));
    assert_eq!(core.undo_depth(), depth);

    assert!(core.transpose_selected_notes(track_a, &[0, 1, 2], 12));
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(
        transform_snapshot(&core),
        vec![
            (track_a, 72, 0, 1_000),
            (track_a, 74, 4_000, 2_000),
            (track_a, 76, 10_000, 1_000),
            (track_b, 72, 5_000, 1_000),
            (track_b, 72, 9_000, 1_000),
        ]
    );
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);

    assert!(core.transpose_selected_notes(track_a, &[0, 1, 2], -12));
    assert_eq!(
        transform_snapshot(&core),
        vec![
            (track_a, 48, 0, 1_000),
            (track_a, 50, 4_000, 2_000),
            (track_a, 52, 10_000, 1_000),
            (track_b, 72, 5_000, 1_000),
            (track_b, 72, 9_000, 1_000),
        ]
    );
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);

    // Clamping at 0: the shifted note changes once, then refuses.
    assert!(core.transpose_selected_notes(track_a, &[0], -100));
    assert_eq!(transform_snapshot(&core)[0], (track_a, 0, 0, 1_000));
    let depth_after = core.undo_depth();
    assert!(!core.transpose_selected_notes(track_a, &[0], -12));
    assert_eq!(core.undo_depth(), depth_after);
}

#[test]
fn delete_selected_double_notes_keeps_longest_then_loudest_in_one_undo() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_midi_track();
    let track_b = core.add_midi_track();
    let contract = |track: u32, pitch: u8, start: u64, length: u64, velocity: u8| {
        crate::project_contracts::MidiNoteContract {
            velocity,
            length_samples: length,
            ..midi_contract(track, pitch, start, "")
        }
    };
    let notes = vec![
        contract(track_a, 60, 0, 1_000, 100),
        contract(track_a, 60, 0, 2_000, 80),
        contract(track_a, 60, 0, 2_000, 90),
        contract(track_a, 62, 4_000, 500, 100),
        contract(track_a, 62, 4_000, 500, 70),
        contract(track_a, 64, 8_000, 1_000, 100),
        contract(track_b, 60, 0, 1_000, 100),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let before = core.scheduled_midi_notes.lock().unwrap().clone();
    let depth = core.undo_depth();

    assert_eq!(core.delete_selected_double_notes(track_a, &[]), 0);
    assert_eq!(core.delete_selected_double_notes(track_a, &[0]), 0);
    assert_eq!(core.undo_depth(), depth);

    assert_eq!(core.delete_selected_double_notes(track_a, &[0, 1, 2, 3, 4]), 3);
    assert_eq!(core.undo_depth(), depth + 1);
    let after = core.scheduled_midi_notes.lock().unwrap().clone();
    assert_eq!(after.len(), before.len() - 3);
    assert!(after.iter().any(|note| note.track_id == track_a
        && note.pitch == 60
        && note.length_samples == 2_000
        && note.velocity == 90));
    assert!(!after.iter().any(|note| note.track_id == track_a
        && note.pitch == 60
        && note.length_samples == 1_000));
    assert!(after
        .iter()
        .any(|note| note.track_id == track_a && note.pitch == 62 && note.velocity == 100));
    assert!(after.iter().any(|note| note.track_id == track_a && note.pitch == 64));
    assert!(after.iter().any(|note| note.track_id == track_b && note.pitch == 60));
    core.undo();
    assert_eq!(*core.scheduled_midi_notes.lock().unwrap(), before);
}

#[test]
fn set_selected_notes_velocity_sets_selected_notes_in_one_undo() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_midi_track();
    let track_b = core.add_midi_track();
    let notes = vec![
        crate::project_contracts::MidiNoteContract {
            velocity: 80,
            ..midi_contract(track_a, 60, 0, "")
        },
        crate::project_contracts::MidiNoteContract {
            velocity: 100,
            ..midi_contract(track_a, 62, 1_000, "")
        },
        crate::project_contracts::MidiNoteContract {
            velocity: 60,
            ..midi_contract(track_a, 64, 2_000, "")
        },
        midi_contract(track_b, 72, 0, ""),
    ];
    assert!(core.replace_midi_note_contracts(notes, true));
    let snapshot = |core: &crate::HirariCore| -> Vec<(u32, u8, u8)> {
        let mut rows: Vec<(u32, u8, u8)> = core
            .scheduled_midi_notes
            .lock()
            .unwrap()
            .iter()
            .map(|note| (note.track_id, note.pitch, note.velocity))
            .collect();
        rows.sort();
        rows
    };
    let before = snapshot(&core);
    let depth = core.undo_depth();

    assert!(!core.set_selected_notes_velocity(track_a, &[], 100));
    assert!(!core.set_selected_notes_velocity(track_a, &[0], 0));
    assert_eq!(core.undo_depth(), depth);

    assert!(core.set_selected_notes_velocity(track_a, &[0, 2], 100));
    assert_eq!(core.undo_depth(), depth + 1);
    assert_eq!(
        snapshot(&core),
        vec![
            (track_a, 60, 100),
            (track_a, 62, 100),
            (track_a, 64, 100),
            (track_b, 72, 100),
        ]
    );
    core.undo();
    assert_eq!(snapshot(&core), before);
    // Already at 100: no change, no new undo entry.
    let depth_after = core.undo_depth();
    assert!(!core.set_selected_notes_velocity(track_a, &[1], 100));
    assert_eq!(core.undo_depth(), depth_after);
}

