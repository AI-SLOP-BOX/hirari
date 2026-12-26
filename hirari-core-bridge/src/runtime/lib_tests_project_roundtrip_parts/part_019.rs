

// Selected-segments formant-only reset: only named segments' formant
// sides return to detected values in one undo step; pitch sides
// survive, unknown starts skip, duplicates apply once.
#[test]
fn reset_region_audio_note_selected_segment_formant_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-selected-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-selected-formant-tone.wav");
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
        fixture.core.reset_region_audio_note_selected_segment_formant(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_formant(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_formant(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].formant_offset_cents, 0.0);
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "pitch offset kept");
    assert_eq!(segments[0].anchors[0].formant_cents, 0.0);
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "pitch anchor kept");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(segments[1].formant_offset_cents, 0.0);
    assert_eq!(segments[1].pitch_offset_cents, 300.0, "pitch offset kept");
    assert_eq!(
        (segments[2].formant_offset_cents, segments[2].anchors[0].formant_cents),
        (600.0, -70.0),
        "neighbour segment untouched"
    );

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].formant_offset_cents, segments[1].formant_offset_cents),
        (200.0, 400.0)
    );

    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-clean segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_segment_formant_reset_rejected")
    );
}

// Component reset: pitch-only reset zeroes one segment's pitch offset
// and anchor pitch deviations while the formant side survives intact.
#[test]
fn reset_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-pitch");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-pitch-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segment_pitch(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 0.0);
    assert_eq!(segments[0].formant_offset_cents, 200.0, "formant offset kept");
    assert_eq!(segments[0].anchors[0].pitch_cents, 0.0);
    assert_eq!(segments[0].anchors[0].formant_cents, -10.0, "formant anchor kept");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (300.0, 400.0),
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.reset_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(0)
    );
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].anchors[0].pitch_cents),
        (100.0, 25.0)
    );
}

// Component reset: formant-only reset zeroes one segment's formant
// offset and anchor formant deviations while the pitch side survives.
#[test]
fn reset_region_audio_note_segment_formant_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segment_formant(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].formant_offset_cents, 0.0);
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "pitch offset kept");
    assert_eq!(segments[0].anchors[0].formant_cents, 0.0);
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "pitch anchor kept");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (300.0, 400.0),
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.reset_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(0)
    );
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].formant_offset_cents, segments[0].anchors[0].formant_cents),
        (200.0, -10.0)
    );
}

// Region-wide pitch-only reset: every pitch side returns to detected
// values in one undo step; formant sides and clean segments are left.
#[test]
fn reset_region_audio_note_segments_pitch_only_pitch() {
    let fixture = CoreProjectLoadFixture::new("segments-reset-pitch-all");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segments-reset-pitch-all-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert_eq!(fixture.core.reset_region_audio_note_segments_pitch(audio, region_id), Some(0));
    assert_eq!(fixture.core.reset_region_audio_note_segments_pitch(0, region_id), None);

    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 400.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segments_pitch(audio, region_id),
        Some(2),
        "only the two pitch-dirty segments count"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3, "segments are kept, not cleared");
    assert!(segments.iter().all(|segment| segment.pitch_offset_cents == 0.0));
    assert_eq!(segments[0].formant_offset_cents, 200.0, "formant offsets kept");
    assert_eq!(segments[2].formant_offset_cents, 400.0, "formant offsets kept");
    assert_eq!(segments[0].anchors[0].pitch_cents, 0.0);
    assert_eq!(segments[0].anchors[0].formant_cents, -10.0, "formant anchors kept");
    assert_eq!(segments[1].anchors[0].pitch_cents, 0.0);
    assert_eq!(segments[1].anchors[0].formant_cents, 15.0, "formant anchors kept");

    assert_eq!(
        fixture.core.reset_region_audio_note_segments_pitch(audio, region_id),
        Some(0)
    );
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[1].pitch_offset_cents),
        (100.0, 300.0)
    );
}

// Region-wide formant-only reset mirrors pitch-only reset.
#[test]
fn reset_region_audio_note_segments_formant_only_formant() {
    let fixture = CoreProjectLoadFixture::new("segments-reset-formant-all");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segments-reset-formant-all-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segments_formant(audio, region_id),
        Some(2),
        "only the two formant-dirty segments count"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3, "segments are kept, not cleared");
    assert!(segments.iter().all(|segment| segment.formant_offset_cents == 0.0));
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "pitch offsets kept");
    assert_eq!(segments[2].pitch_offset_cents, 300.0, "pitch offsets kept");
    assert_eq!(segments[0].anchors[0].formant_cents, 0.0);
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "pitch anchors kept");
    assert_eq!(segments[1].anchors[0].formant_cents, 0.0);
    assert_eq!(segments[1].anchors[0].pitch_cents, -40.0, "pitch anchors kept");

    assert_eq!(
        fixture.core.reset_region_audio_note_segments_formant(audio, region_id),
        Some(0)
    );
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].formant_offset_cents, segments[1].formant_offset_cents),
        (200.0, 400.0)
    );
}

// Per-segment pitch smoothing mirrors the region-wide pass: only the
// named segment's interior anchors move (endpoints and formants
// untouched), short segments report zero, unknown segments refuse.
#[test]
fn smooth_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-smooth");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-smooth-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 0.0, 10.0),
        (0.0, 0.5, 100.0, 20.0),
        (0.0, 0.9, 0.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 100.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.25, 0.0, 0.0),
        (4.0, 4.75, 100.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_pitch(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_pitch(audio, region_id, 4.0),
        Some(0),
        "two anchors cannot smooth"
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 50.0, 0.0]);
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 20.0, 30.0], "formant anchors untouched");
    assert_eq!(
        segments[1].anchors[1].pitch_cents, 100.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1),
        "smoothing an already-smoothed curve still converges"
    );

    // Second smoothing pops first, then the real one.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].pitch_cents, 100.0);
}

// Selected-segments pitch smoothing: only named segments' interior
// anchors move (endpoints/formants untouched), in one undo step;
// unknown starts skip, duplicates apply once, short segments report 0.
#[test]
fn smooth_region_audio_note_selected_pitch_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-smooth-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-smooth-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 0.0, 10.0),
        (0.0, 0.5, 100.0, 20.0),
        (0.0, 0.9, 0.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 100.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.25, 0.0, 0.0),
        (4.0, 4.75, 100.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }
    let pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_pitch(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_pitch(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_pitch(0, region_id, &[0.0]),
        None
    );
    // Segment 4.0 has only two anchors and cannot smooth; unknown 9.0
    // skips; the duplicate 0.0 applies once.
    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_pitch(audio, region_id, &[0.0, 9.0, 2.0, 0.0, 4.0]),
        Some(2)
    );
    assert_eq!(pitches(&fixture, 0), vec![0.0, 50.0, 0.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 50.0, 0.0]);
    assert_eq!(pitches(&fixture, 2), vec![0.0, 100.0], "short segment unchanged");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 20.0, 30.0], "formant anchors untouched");

    fixture.core.undo();
    assert_eq!(pitches(&fixture, 0), vec![0.0, 100.0, 0.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 100.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_pitch(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .smooth_region_audio_note_selected_pitch_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_pitch_smooth_rejected")
    );
}

// Selected-segments formant smoothing: only named segments' interior
// formant anchors move (endpoints/pitch untouched), in one undo step;
// unknown starts skip, duplicates apply once, short segments report 0.
#[test]
fn smooth_region_audio_note_selected_formant_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-smooth-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-smooth-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 100.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 0.0),
        (0.0, 0.5, 20.0, 100.0),
        (0.0, 0.9, 30.0, 0.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 100.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.25, 0.0, 0.0),
        (4.0, 4.75, 0.0, 100.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }
    let formants_of = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.formant_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_formant(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_formant(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_formant(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_formant(audio, region_id, &[0.0, 9.0, 2.0, 0.0, 4.0]),
        Some(2)
    );
    assert_eq!(formants_of(&fixture, 0), vec![0.0, 50.0, 0.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 50.0, 0.0]);
    assert_eq!(formants_of(&fixture, 2), vec![0.0, 100.0], "short segment unchanged");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![10.0, 20.0, 30.0], "pitch anchors untouched");

    fixture.core.undo();
    assert_eq!(formants_of(&fixture, 0), vec![0.0, 100.0, 0.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 100.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_formant(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .smooth_region_audio_note_selected_formant_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_formant_smooth_rejected")
    );
}

// Per-segment formant smoothing mirrors pitch smoothing: only the
// named segment's interior formant anchors move (endpoints and pitch
// anchors untouched), short segments report zero, unknown segments
// refuse.
#[test]
fn smooth_region_audio_note_segment_formant_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-smooth");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-smooth-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 100.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 0.0),
        (0.0, 0.5, 20.0, 100.0),
        (0.0, 0.9, 30.0, 0.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 100.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.25, 0.0, 0.0),
        (4.0, 4.75, 0.0, 100.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_formant(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_formant(audio, region_id, 4.0),
        Some(0),
        "two anchors cannot smooth"
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![0.0, 50.0, 0.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![10.0, 20.0, 30.0], "pitch anchors untouched");
    assert_eq!(
        segments[1].anchors[1].formant_cents, 100.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(1),
        "smoothing an already-smoothed curve still converges"
    );

    // Second smoothing pops first, then the real one.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].formant_cents, 100.0);
}

// Per-segment pitch flatten mirrors the region-wide pass: only the
// named segment's anchor pitch deviations zero out (formant anchors
// preserved), already-flat segments report zero, unknown segments
// refuse.
#[test]
fn flatten_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-flatten");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-flatten-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 5.0),
        (0.0, 0.5, -40.0, 15.0),
        (0.0, 0.9, 30.0, 25.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 80.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_pitch(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 0.0, 0.0]);
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, 15.0, 25.0], "formant anchors untouched");
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "segment offset kept");
    assert_eq!(
        segments[1].anchors[1].pitch_cents, 80.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(0),
        "already-flat segment must not count again"
    );

    // No-op flatten pops first, then the real flatten.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].pitch_cents, -40.0);
}
