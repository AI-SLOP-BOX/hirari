

// Selected-segments anchor quantize: only named segments' anchor
// curves snap, in one undo step; unknown starts skip, duplicates
// apply once, empty selection is Some(0) with no undo entry.
#[test]
fn quantize_region_audio_note_selected_anchors_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-quantize-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-anchor-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 6.0, 8.0, 100.0, 0.0));
    for (segment_start, position, cents) in [(0.0, 0.5, 40.0), (0.0, 1.0, 1300.0), (3.0, 3.5, 40.0), (6.0, 6.5, 40.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, segment_start, position, cents, 0.0));
    }
    let anchor_pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_anchors(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_anchors(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_anchors(0, region_id, &[0.0]),
        None
    );

    // Reversed order, unknown 9.0 skipped, duplicate applied once:
    // segments 0 and 3 snap; segment 6 untouched.
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors(audio, region_id, &[3.0, 0.0, 9.0, 0.0]),
        Some(2)
    );
    // Effective pitches include the +100c base offset: +140c snaps to
    // D (+200c), +1400c is already D.
    assert_eq!(anchor_pitches(&fixture, 0), vec![100.0, 1300.0]);
    assert_eq!(anchor_pitches(&fixture, 1), vec![100.0]);
    assert_eq!(anchor_pitches(&fixture, 2), vec![40.0], "neighbour segment untouched");
    assert_eq!(offsets(&fixture), vec![100.0, 100.0, 100.0], "base offsets unchanged");

    fixture.core.undo();
    assert_eq!(anchor_pitches(&fixture, 0), vec![40.0, 1300.0]);
    assert_eq!(anchor_pitches(&fixture, 1), vec![40.0]);

    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors(audio, region_id, &[0.0, 3.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors(audio, region_id, &[0.0, 3.0]),
        Some(0),
        "already on-scale segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_anchor_quantize_rejected")
    );
}

// Chromatic selected anchor quantize snaps to the semitone grid
// regardless of project key.
#[test]
fn quantize_region_audio_note_selected_anchors_chromatic_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-selected-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-anchor-selected-chromatic-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 0.0, 0.0));
    for (segment_start, position, cents) in [(0.0, 0.5, 40.0), (0.0, 1.0, 1300.0), (3.0, 3.5, 40.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, segment_start, position, cents, 0.0));
    }
    let anchor_pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };

    // +40c snaps to C; +1300c (C#) is already on the chromatic grid.
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors_chromatic(audio, region_id, &[0.0, 9.0]),
        Some(1)
    );
    assert_eq!(anchor_pitches(&fixture, 0), vec![0.0, 1300.0]);
    assert_eq!(anchor_pitches(&fixture, 1), vec![40.0], "neighbour segment untouched");

    fixture.core.undo();
    assert_eq!(anchor_pitches(&fixture, 0), vec![40.0, 1300.0]);

    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors_chromatic(audio, region_id, &[]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors_chromatic_diagnostic_json(audio, region_id, &[0.0])
            .contains("quantize_region_audio_note_selected_anchors_chromatic")
    );
}

// Selected-segments formant shift: only named segments move (clamped),
// in one undo step; unknown starts skip, duplicates apply once,
// saturated segments do not count.
#[test]
fn shift_region_audio_note_selected_formant_shifts_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-selected-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 2300.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 0.0, 30.0));

    let formants = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.formant_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[], 500.0),
        Some(0)
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[0.0], 2401.0),
        None,
        "delta out of range must refuse"
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[f64::NAN], 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[-1.0], 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(0, region_id, &[0.0], 500.0),
        None
    );

    // Unknown 9.0 skips; duplicates (exact and in-tolerance) apply once;
    // segment B clamps 2300 + 500 -> 2400 and counts once.
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(
            audio,
            region_id,
            &[0.0, 9.0, 2.0, 0.0, 2.0 + 5e-10],
            500.0
        ),
        Some(2)
    );
    assert_eq!(formants(&fixture), vec![600.0, 2400.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0, "anchor deviation rides along");

    // The whole batch is a single undo step.
    fixture.core.undo();
    assert_eq!(formants(&fixture), vec![100.0, 2300.0]);

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0], 500.0),
        Some(2)
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0], 500.0),
        Some(1),
        "saturated segment must not count again"
    );
    assert_eq!(formants(&fixture), vec![1100.0, 2400.0]);
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[2.0], 500.0),
        Some(0),
        "saturated segment must not count again"
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[9.0], 500.0),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .shift_region_audio_note_selected_formant_diagnostic_json(audio, region_id, &[f64::NAN], 500.0)
            .contains("audio_note_selected_formant_shift_rejected")
    );
}

// Selected-segments pitch shift: only named segments move (clamped),
// in one undo step; unknown starts skip, duplicates apply once,
// saturated segments do not count.
#[test]
fn shift_region_audio_note_selected_pitch_shifts_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-selected-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 4700.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[], 500.0),
        Some(0)
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[0.0], 4801.0),
        None,
        "delta out of range must refuse"
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[f64::NAN], 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(0, region_id, &[0.0], 500.0),
        None
    );

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(
            audio,
            region_id,
            &[0.0, 9.0, 2.0, 0.0, 2.0 + 5e-10],
            500.0
        ),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![600.0, 4800.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![100.0, 4700.0]);

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0], 500.0),
        Some(2)
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0], 500.0),
        Some(1),
        "saturated segment must not count again"
    );
    assert_eq!(offsets(&fixture), vec![1100.0, 4800.0]);
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[2.0], 500.0),
        Some(0),
        "saturated segment must not count again"
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[9.0], 500.0),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .shift_region_audio_note_selected_pitch_diagnostic_json(audio, region_id, &[f64::NAN], 500.0)
            .contains("audio_note_selected_pitch_shift_rejected")
    );
}

// Per-segment pitch shift mirrors formant shift: one segment's offset
// moves (clamped), neighbours stay, saturated shifts report zero.
#[test]
fn shift_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 4700.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_pitch(audio, region_id, 9.0, 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_pitch(audio, region_id, 0.0, 500.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![600.0, 4700.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    assert_eq!(
        fixture.core.shift_region_audio_note_segment_pitch(audio, region_id, 2.0, 500.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![600.0, 4800.0]);
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_pitch(audio, region_id, 2.0, 500.0),
        Some(0),
        "saturated segment must not count again"
    );

    // Saturated no-op entry pops first, then the real B shift.
    fixture.core.undo();
    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![600.0, 4700.0]);
}

// Segment reset returns the named segment to its detected pitch and
// formant: offsets and anchor deviations zero out (positions kept),
// neighbours stay, and an already-clean segment reports zero.
#[test]
fn reset_region_audio_note_segment_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-reset");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segment(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_segment(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].formant_offset_cents),
        (0.0, 0.0)
    );
    assert_eq!(
        (segments[0].anchors[0].pitch_cents, segments[0].anchors[0].formant_cents),
        (0.0, 0.0)
    );
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (300.0, 400.0),
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.reset_region_audio_note_segment(audio, region_id, 0.0),
        Some(0),
        "already-clean segment must not count again"
    );

    // No-op reset entry pops first, then the real reset.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].formant_offset_cents),
        (100.0, 200.0)
    );
    assert_eq!(
        (segments[0].anchors[0].pitch_cents, segments[0].anchors[0].formant_cents),
        (25.0, -10.0)
    );
}

// Region-wide reset returns every segment to its detected pitch and
// formant in one undo step (segments and anchor positions kept);
// already-clean segments do not count.
#[test]
fn reset_region_audio_note_segments_resets_all_segments() {
    let fixture = CoreProjectLoadFixture::new("segments-reset-all");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segments-reset-all-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    assert_eq!(fixture.core.reset_region_audio_note_segments(audio, region_id), Some(0));
    assert_eq!(fixture.core.reset_region_audio_note_segments(0, region_id), None);

    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segments(audio, region_id),
        Some(2),
        "only the two edited segments count"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3, "segments are kept, not cleared");
    for segment in segments.iter() {
        assert_eq!(
            (segment.pitch_offset_cents, segment.formant_offset_cents),
            (0.0, 0.0)
        );
    }
    assert_eq!(
        (segments[0].anchors[0].pitch_cents, segments[0].anchors[0].formant_cents),
        (0.0, 0.0)
    );
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].anchors[0].pitch_cents, segments[1].anchors[0].formant_cents),
        (0.0, 0.0)
    );

    assert_eq!(
        fixture.core.reset_region_audio_note_segments(audio, region_id),
        Some(0)
    );

    // No-op reset entry pops first, then the real reset.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].formant_offset_cents),
        (100.0, 200.0)
    );
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (300.0, 400.0)
    );
    assert_eq!(
        (segments[1].anchors[0].pitch_cents, segments[1].anchors[0].formant_cents),
        (-40.0, 15.0)
    );
}

// Selected-segments reset: only named segments return to detected
// pitch/formant in one undo step; unknown starts skip, duplicates
// apply once, already-clean segments do not count.
#[test]
fn reset_region_audio_note_selected_segment_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 500.0, 600.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 4.0, 4.5, 70.0, -70.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].formant_offset_cents),
        (0.0, 0.0)
    );
    assert_eq!(
        (segments[0].anchors[0].pitch_cents, segments[0].anchors[0].formant_cents),
        (0.0, 0.0)
    );
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (0.0, 0.0)
    );
    assert_eq!(
        (segments[2].pitch_offset_cents, segments[2].formant_offset_cents),
        (500.0, 600.0),
        "neighbour segment untouched"
    );
    assert_eq!(
        (segments[2].anchors[0].pitch_cents, segments[2].anchors[0].formant_cents),
        (70.0, -70.0),
        "neighbour anchors untouched"
    );

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[1].pitch_offset_cents),
        (100.0, 300.0)
    );

    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-clean segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_segment_reset_rejected")
    );
}

// Selected-segments pitch-only reset: only named segments' pitch
// sides return to detected values in one undo step; formant sides
// survive, unknown starts skip, duplicates apply once.
#[test]
fn reset_region_audio_note_selected_segment_pitch_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-selected-pitch");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-selected-pitch-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 500.0, 600.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 4.0, 4.5, 70.0, -70.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_pitch(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_pitch(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_pitch(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 0.0);
    assert_eq!(segments[0].formant_offset_cents, 200.0, "formant offset kept");
    assert_eq!(segments[0].anchors[0].pitch_cents, 0.0);
    assert_eq!(segments[0].anchors[0].formant_cents, -10.0, "formant anchor kept");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(segments[1].pitch_offset_cents, 0.0);
    assert_eq!(segments[1].formant_offset_cents, 400.0, "formant offset kept");
    assert_eq!(
        (segments[2].pitch_offset_cents, segments[2].anchors[0].pitch_cents),
        (500.0, 70.0),
        "neighbour segment untouched"
    );

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[1].pitch_offset_cents),
        (100.0, 300.0)
    );

    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-clean segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_segment_pitch_reset_rejected")
    );
}
