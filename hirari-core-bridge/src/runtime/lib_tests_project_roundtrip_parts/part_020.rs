

// Selected-segments pitch flatten: only named segments' anchor pitch
// deviations zero out (formant anchors and offsets kept), in one undo
// step; unknown starts skip, duplicates apply once, flat segments
// do not count.
#[test]
fn flatten_region_audio_note_selected_pitch_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-flatten-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-flatten-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 200.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 5.0),
        (0.0, 0.5, -40.0, 15.0),
        (0.0, 0.9, 30.0, 25.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 80.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.5, 60.0, 0.0),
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
        fixture.core.flatten_region_audio_note_selected_pitch(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_pitch(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_pitch(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    assert_eq!(pitches(&fixture, 0), vec![0.0, 0.0, 0.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 0.0, 0.0]);
    assert_eq!(pitches(&fixture, 2), vec![60.0], "neighbour segment untouched");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, 15.0, 25.0], "formant anchors untouched");
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "segment offset kept");

    fixture.core.undo();
    assert_eq!(pitches(&fixture, 0), vec![10.0, -40.0, 30.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 80.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-flat segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_pitch_flatten_rejected")
    );
}

// Selected-segments formant flatten: only named segments' anchor
// formant deviations zero out (pitch anchors and offsets kept), in
// one undo step; unknown starts skip, duplicates apply once,
// already-flat segments do not count.
#[test]
fn flatten_region_audio_note_selected_formant_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-flatten-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-flatten-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 200.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 5.0, 10.0),
        (0.0, 0.5, 15.0, -40.0),
        (0.0, 0.9, 25.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 80.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.5, 0.0, 60.0),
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
        fixture.core.flatten_region_audio_note_selected_formant(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_formant(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_formant(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    assert_eq!(formants_of(&fixture, 0), vec![0.0, 0.0, 0.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 0.0, 0.0]);
    assert_eq!(formants_of(&fixture, 2), vec![60.0], "neighbour segment untouched");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, 15.0, 25.0], "pitch anchors untouched");
    assert_eq!(segments[0].formant_offset_cents, 200.0, "segment offset kept");

    fixture.core.undo();
    assert_eq!(formants_of(&fixture, 0), vec![10.0, -40.0, 30.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 80.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-flat segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_formant_flatten_rejected")
    );
}

// Per-segment formant flatten mirrors pitch flatten: only the named
// segment's anchor formant deviations zero out (pitch anchors
// preserved), already-flat segments report zero, unknown segments
// refuse.
#[test]
fn flatten_region_audio_note_segment_formant_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-flatten");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-flatten-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 100.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 5.0, 10.0),
        (0.0, 0.5, 15.0, -40.0),
        (0.0, 0.9, 25.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 80.0),
        (2.0, 2.9, 0.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_formant(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![0.0, 0.0, 0.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, 15.0, 25.0], "pitch anchors untouched");
    assert_eq!(segments[0].formant_offset_cents, 100.0, "segment offset kept");
    assert_eq!(
        segments[1].anchors[1].formant_cents, 80.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(0),
        "already-flat segment must not count again"
    );

    // No-op flatten pops first, then the real flatten.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].formant_cents, -40.0);
}

// Per-segment pitch-deviation scaling mirrors the region-wide pass:
// only the named segment's anchor pitch deviations scale (formant
// anchors untouched), out-of-range factors and unknown segments
// refuse, factor 1 reports zero.
#[test]
fn scale_region_audio_note_segment_pitch_deviations_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-scale");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-scale-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 5.0),
        (0.0, 0.5, -40.0, 15.0),
        (0.0, 0.9, 30.0, 25.0),
        (2.0, 2.5, 80.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 9.0, 0.5),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 0.0, 5.0),
        None,
        "factor out of range must refuse"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 0.0, 0.5),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, -20.0, 15.0]);
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, 15.0, 25.0], "formant anchors untouched");
    assert_eq!(
        segments[1].anchors[0].pitch_cents, 80.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 0.0, 1.0),
        Some(0),
        "factor 1 must not count"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 0.0, 0.0),
        Some(1),
        "factor 0 flattens the segment"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].pitch_cents, 0.0);

    // Zero-scale pops first, then the factor-1 no-op.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].pitch_cents, -20.0);
}

// Selected-segments pitch-deviation scaling: only named segments'
// anchor pitch deviations scale, in one undo step; unknown starts
// skip, duplicates apply once, factor 1 reports zero.
#[test]
fn scale_region_audio_note_selected_pitch_deviations_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-scale-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-scale-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 5.0),
        (0.0, 0.5, -40.0, 15.0),
        (0.0, 0.9, 30.0, 25.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 80.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.5, 60.0, 0.0),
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
        fixture.core.scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[], 0.5),
        Some(0)
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[0.0], 5.0),
        None,
        "factor out of range must refuse"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[f64::NAN], 0.5),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_pitch_deviations(0, region_id, &[0.0], 0.5),
        None
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[0.0, 9.0, 2.0, 0.0], 0.5),
        Some(2)
    );
    assert_eq!(pitches(&fixture, 0), vec![5.0, -20.0, 15.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 40.0, 0.0]);
    assert_eq!(pitches(&fixture, 2), vec![60.0], "neighbour segment untouched");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, 15.0, 25.0], "formant anchors untouched");
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "segment offset kept");

    fixture.core.undo();
    assert_eq!(pitches(&fixture, 0), vec![10.0, -40.0, 30.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 80.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[0.0, 2.0], 0.5),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[0.0, 2.0], 1.0),
        Some(0),
        "factor 1 must not count"
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[9.0], 0.5),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations_diagnostic_json(audio, region_id, &[f64::NAN], 0.5)
            .contains("audio_note_selected_pitch_scale_rejected")
    );
}

// Per-segment formant-deviation scaling mirrors pitch scaling: only
// the named segment's anchor formant deviations scale (pitch anchors
// untouched), out-of-range factors and unknown segments refuse,
// factor 1 reports zero.
#[test]
fn scale_region_audio_note_segment_formant_deviations_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-scale");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-scale-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 5.0, 10.0),
        (0.0, 0.5, 15.0, -40.0),
        (0.0, 0.9, 25.0, 30.0),
        (2.0, 2.5, 0.0, 80.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 9.0, 0.5),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 0.0, 5.0),
        None,
        "factor out of range must refuse"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 0.0, 0.5),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, -20.0, 15.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, 15.0, 25.0], "pitch anchors untouched");
    assert_eq!(
        segments[1].anchors[0].formant_cents, 80.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 0.0, 1.0),
        Some(0),
        "factor 1 must not count"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 0.0, 0.0),
        Some(1),
        "factor 0 flattens the segment"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].formant_cents, 0.0);

    // Zero-scale pops first, then the factor-1 no-op.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].formant_cents, -20.0);
}

// Selected-segments formant-deviation scaling: only named segments'
// anchor formant deviations scale, in one undo step; unknown starts
// skip, duplicates apply once, factor 1 reports zero.
#[test]
fn scale_region_audio_note_selected_formant_deviations_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-scale-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-scale-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 100.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 5.0, 10.0),
        (0.0, 0.5, 15.0, -40.0),
        (0.0, 0.9, 25.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 80.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.5, 0.0, 60.0),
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
        fixture.core.scale_region_audio_note_selected_formant_deviations(audio, region_id, &[], 0.5),
        Some(0)
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_formant_deviations(audio, region_id, &[0.0], 5.0),
        None,
        "factor out of range must refuse"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_formant_deviations(audio, region_id, &[f64::NAN], 0.5),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_formant_deviations(0, region_id, &[0.0], 0.5),
        None
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations(audio, region_id, &[0.0, 9.0, 2.0, 0.0], 0.5),
        Some(2)
    );
    assert_eq!(formants_of(&fixture, 0), vec![5.0, -20.0, 15.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 40.0, 0.0]);
    assert_eq!(formants_of(&fixture, 2), vec![60.0], "neighbour segment untouched");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, 15.0, 25.0], "pitch anchors untouched");
    assert_eq!(segments[0].formant_offset_cents, 100.0, "segment offset kept");

    fixture.core.undo();
    assert_eq!(formants_of(&fixture, 0), vec![10.0, -40.0, 30.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 80.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations(audio, region_id, &[0.0, 2.0], 0.5),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations(audio, region_id, &[0.0, 2.0], 1.0),
        Some(0),
        "factor 1 must not count"
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations(audio, region_id, &[9.0], 0.5),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations_diagnostic_json(audio, region_id, &[f64::NAN], 0.5)
            .contains("audio_note_selected_formant_scale_rejected")
    );
}

// VariAudio segment extraction: segments become canonical MIDI notes on
// the same region as one undo step, carrying the quantized pitch when
// extraction runs after pitch quantization.
#[test]
fn extract_region_audio_note_midi_creates_notes_in_one_undo_step() {
    let fixture = CoreProjectLoadFixture::new("segment-extract");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("extract-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    assert_eq!(
        fixture.core.extract_region_audio_note_midi(audio, region_id),
        Some(0),
        "a region without segments extracts nothing"
    );
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.05, 0.1, 1300.0, 0.0));
    // Anchors on the second segment must ride into the extracted note's
    // pitch curve: 0 at the segment start, rising to +100c by mid-segment.
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.05, 0.05, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.05, 0.075, 100.0, 0.0));

    let notes = |fixture: &CoreProjectLoadFixture| {
        let mut notes = fixture.document().midi_notes;
        notes.sort_by_key(|note| note.start_sample);
        notes
    };
    assert_eq!(
        fixture.core.extract_region_audio_note_midi(audio, region_id),
        Some(2)
    );
    let extracted = notes(&fixture);
    assert_eq!(extracted.len(), 2);
    // Segment seconds are source seconds; the offline project runs at
    // 44.1 kHz, so 0.05 s lands on 2205 timeline samples, not 2400.
    let half = (0.05 * fixture.document().sample_rate).round() as u64;
    assert_eq!(extracted[0].pitch, 12);
    assert_eq!(extracted[0].start_sample, 0);
    assert_eq!(extracted[0].length_samples, half);
    assert_eq!(extracted[0].region_id, region_id);
    assert_eq!(extracted[1].pitch, 13);
    assert_eq!(extracted[1].start_sample, half);
    assert!(
        extracted[0].pitch_curve_cents.is_empty(),
        "on-grid anchorless segments carry no curve"
    );
    let curve = &extracted[1].pitch_curve_cents;
    assert_eq!(curve.len(), 16);
    assert_eq!(curve[0], 0);
    assert_eq!(curve[15], 100);
    assert!(
        curve[8] > 50,
        "curve must interpolate the anchor rise: {curve:?}"
    );

    fixture.core.undo();
    assert!(
        notes(&fixture).is_empty(),
        "extraction must be a single undo step"
    );

    // After pitch quantization the extracted notes land on the scale.
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(1)
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_midi(audio, region_id),
        Some(2)
    );
    let quantized = notes(&fixture);
    let pitches: Vec<u8> = quantized.iter().map(|note| note.pitch).collect();
    assert_eq!(pitches, vec![12, 14]);
}
