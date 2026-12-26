

// Pitch-deviation scaling: anchor depths multiply by the factor
// (clamped), as one undo step.
#[test]
fn scale_region_audio_note_pitch_deviations_scales_depth() {
    let fixture = CoreProjectLoadFixture::new("segment-scale-pitch");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("scale-pitch-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for (position, cents) in [(0.5, 0.0), (1.0, 100.0), (1.5, -50.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, cents, 0.0));
    }
    let pitches = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.scale_region_audio_note_pitch_deviations(audio, region_id, f64::NAN),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_pitch_deviations(audio, region_id, 5.0),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_pitch_deviations(audio, region_id, 0.5),
        Some(1)
    );
    assert_eq!(pitches(&fixture), vec![0.0, 50.0, -25.0]);

    fixture.core.undo();
    assert_eq!(pitches(&fixture), vec![0.0, 100.0, -50.0], "scale must undo in one step");
    assert_eq!(
        fixture.core.scale_region_audio_note_pitch_deviations(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(pitches(&fixture), vec![0.0, 0.0, 0.0]);
}

// Formant-deviation scaling mirrors pitch scaling: anchor formant
// depths multiply by the factor, pitch anchors ride along untouched.
#[test]
fn scale_region_audio_note_formant_deviations_scales_depth() {
    let fixture = CoreProjectLoadFixture::new("segment-scale-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("scale-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for (position, pitch, formant) in [(0.5, 100.0, 0.0), (1.0, 0.0, 30.0), (1.5, 100.0, -15.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, pitch, formant));
    }
    let formants = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.formant_cents)
            .collect::<Vec<_>>()
    };
    let pitches = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.scale_region_audio_note_formant_deviations(audio, region_id, f64::NAN),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_formant_deviations(audio, region_id, 5.0),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_formant_deviations(audio, region_id, 0.5),
        Some(1)
    );
    assert_eq!(formants(&fixture), vec![0.0, 15.0, -7.5]);
    assert_eq!(pitches(&fixture), vec![100.0, 0.0, 100.0]);

    fixture.core.undo();
    assert_eq!(formants(&fixture), vec![0.0, 30.0, -15.0], "scale must undo in one step");
    assert_eq!(
        fixture.core.scale_region_audio_note_formant_deviations(audio, region_id, 2.0),
        Some(1)
    );
    assert_eq!(formants(&fixture), vec![0.0, 60.0, -30.0]);
}

// Exact pitch targeting: a segment's offset is solved so its base
// pitch (detected + offset) equals the requested note, refusing
// out-of-limit targets without changes.
#[test]
fn set_region_audio_note_segment_pitch_target_solves_offset() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-target");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("pitch-target-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    // Singular edits start with detected pitch 0.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 40.0, 0.0));
    let offset = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0].pitch_offset_cents
    };
    assert!(fixture.core.set_region_audio_note_segment_pitch_target(audio, region_id, 0.0, 12.0));
    assert_eq!(offset(&fixture), 1200.0);
    assert!(
        !fixture.core.set_region_audio_note_segment_pitch_target(audio, region_id, 0.0, 60.0),
        "a target needing +6000c must refuse"
    );
    assert_eq!(offset(&fixture), 1200.0);
    assert!(!fixture.core.set_region_audio_note_segment_pitch_target(audio, region_id, 9.0, 12.0));

    fixture.core.undo();
    assert_eq!(offset(&fixture), 40.0, "targeting must undo in one step");

    // With a real detected pitch (via document load), the solver
    // accounts for it: detected A4 (6900c) targeting B4 (7100c) needs
    // only +200c.
    let mut document = fixture.document();
    document.regions[0].audio_note_segments[0].detected_pitch_cents = 6900.0;
    document.save_atomic(&fixture.path).unwrap();
    fixture.core.load_project_v2(&fixture.path).unwrap();
    assert!(fixture.core.set_region_audio_note_segment_pitch_target(audio, region_id, 0.0, 71.0));
    assert_eq!(offset(&fixture), 200.0);
}

// Selected-segments pitch targeting: named segments' base pitches
// land exactly on the target in one undo step; unknown starts skip,
// duplicates apply once, over-limit segments refuse individually.
#[test]
fn set_region_audio_note_selected_pitch_target_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-target-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-target-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    // Detected pitch 0: offset == effective pitch in cents.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 300.0, 0.0));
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
        fixture.core.set_region_audio_note_selected_pitch_target(audio, region_id, &[], 12.0),
        Some(0)
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_pitch_target(audio, region_id, &[0.0], 128.0),
        None,
        "target out of range must refuse"
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_pitch_target(audio, region_id, &[f64::NAN], 12.0),
        None
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_pitch_target(0, region_id, &[0.0], 12.0),
        None
    );
    // Target 12.0 (1200c): segments 0 and 2 land on it; unknown 9.0
    // skips; duplicate 0.0 applies once.
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target(audio, region_id, &[0.0, 9.0, 2.0, 0.0], 12.0),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![1200.0, 1200.0, 300.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![100.0, 200.0, 300.0]);

    // Target 127 (12700c) needs +12700 offsets: over the 4800 limit
    // for both selected segments, so each refuses individually.
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target(audio, region_id, &[0.0, 2.0], 127.0),
        Some(0),
        "over-limit segments refuse individually and are skipped"
    );
    assert_eq!(offsets(&fixture), vec![100.0, 200.0, 300.0]);

    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target(audio, region_id, &[0.0, 2.0], 12.0),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target(audio, region_id, &[9.0], 12.0),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target_diagnostic_json(audio, region_id, &[f64::NAN], 12.0)
            .contains("audio_note_selected_pitch_target_rejected")
    );
}

// Exact formant targeting mirrors pitch targeting: the segment offset
// becomes the requested value, out-of-limit targets refuse, and the
// edit is one undo step.
#[test]
fn set_region_audio_note_segment_formant_target_sets_offset() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-target");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("formant-target-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.0, 0.0, 30.0));

    let formant = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0].formant_offset_cents
    };
    assert!(
        fixture
            .core
            .set_region_audio_note_segment_formant_target(audio, region_id, 0.0, -500.0)
    );
    assert_eq!(formant(&fixture), -500.0);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0, "anchor deviation rides along");
    assert!(
        !fixture
            .core
            .set_region_audio_note_segment_formant_target(audio, region_id, 0.0, 3000.0),
        "out-of-limit targets must refuse"
    );
    assert_eq!(formant(&fixture), -500.0);
    assert!(
        !fixture
            .core
            .set_region_audio_note_segment_formant_target(audio, region_id, 9.0, 0.0)
    );

    fixture.core.undo();
    assert_eq!(formant(&fixture), 100.0, "targeting must undo in one step");
}

// Selected-segments formant targeting: named segments' formant
// offsets become exactly the target in one undo step; unknown starts
// skip, duplicates apply once, out-of-range targets refuse wholesale.
#[test]
fn set_region_audio_note_selected_formant_target_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-target-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-target-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 300.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 0.0, 30.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.formant_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.set_region_audio_note_selected_formant_target(audio, region_id, &[], -500.0),
        Some(0)
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_formant_target(audio, region_id, &[0.0], 3000.0),
        None,
        "target out of range must refuse"
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_formant_target(audio, region_id, &[f64::NAN], -500.0),
        None
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_formant_target(0, region_id, &[0.0], -500.0),
        None
    );
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_formant_target(audio, region_id, &[0.0, 9.0, 2.0, 0.0], -500.0),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![-500.0, -500.0, 300.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0, "anchor deviation rides along");

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![100.0, 200.0, 300.0]);

    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_formant_target(audio, region_id, &[0.0, 2.0], -500.0),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_formant_target(audio, region_id, &[9.0], -500.0),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .set_region_audio_note_selected_formant_target_diagnostic_json(audio, region_id, &[f64::NAN], -500.0)
            .contains("audio_note_selected_formant_target_rejected")
    );
}

// Timing quantization: segment boundaries snap to the beat grid via
// the tempo map as one undo step; anchors outside the new bounds drop.
#[test]
fn quantize_region_audio_note_timing_snaps_to_beat_grid() {
    let fixture = CoreProjectLoadFixture::new("segment-timing-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_tempo(120.0));
    let wav = fixture.directory.join("timing-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.1, 0.3, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.35, 0.45, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.1, 0.12, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.1, 0.28, 20.0, 0.0));

    assert_eq!(
        fixture.core.quantize_region_audio_note_timing(audio, region_id, 0.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_timing(audio, region_id, f64::NAN),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_timing(audio, region_id, 0.5),
        Some(2)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.0, 0.25));
    assert_eq!((segments[1].start_seconds, segments[1].end_seconds), (0.25, 0.5));
    assert_eq!(segments[0].anchors.len(), 1, "the out-of-bounds anchor must drop");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.12);

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.1, 0.3));
    assert_eq!(segments[0].anchors.len(), 2, "undo must restore dropped anchors");
}

// Segment trim: bounds move without rescaling anchors (out-of-bounds
// anchors drop), neighbour overlaps and disjoint moves refuse, and the
// trim is one undo step.
#[test]
fn trim_region_audio_note_segment_moves_bounds() {
    let fixture = CoreProjectLoadFixture::new("segment-trim");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("trim-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.25, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.75, 20.0, 0.0));

    // Overlapping the neighbour and disjoint moves refuse.
    assert!(!fixture.core.trim_region_audio_note_segment(audio, region_id, 0.0, 0.1, 1.5));
    assert!(!fixture.core.trim_region_audio_note_segment(audio, region_id, 0.0, 1.5, 1.8));
    assert!(fixture.core.trim_region_audio_note_segment(audio, region_id, 0.0, 0.1, 0.6));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.1, 0.6));
    assert_eq!(segments[0].anchors.len(), 1, "the 0.75 anchor must drop");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.25);
    assert_eq!((segments[1].start_seconds, segments[1].end_seconds), (1.0, 2.0));

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.0, 1.0));
    assert_eq!(segments[0].anchors.len(), 2, "trim must undo in one step");
}

// Selected-segments trim: named segments' bounds move together in
// one undo step through the timing plan; unknown/disjoint/overlapping
// specs skip individually, malformed specs refuse wholesale.
#[test]
fn trim_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-trim-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("trim-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.25, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.75, 20.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, 30.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(audio, region_id, &[(0.0, 0.5, 0.4)]),
        None,
        "malformed spec (end <= start) must refuse"
    );
    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(0, region_id, &[(0.0, 0.1, 0.6)]),
        None
    );
    // Segment 0 trims to (0.1, 0.6) dropping its 0.75 anchor; segment
    // at 2.0 trims to (2.2, 2.8); unknown 9.0 skips; the overlapping
    // spec for segment 1 (into segment 2's original span... its own
    // span is (1.0,2.0), proposed (1.5, 2.5) overlaps next original
    // start 2.0) skips; duplicate 0.0 spec applies once.
    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(0.0, 0.1, 0.6), (9.0, 9.1, 9.2), (1.0, 1.5, 2.5), (2.0, 2.2, 2.8), (0.0, 0.2, 0.7)]
        ),
        Some(2)
    );
    assert_eq!(bounds(&fixture), vec![(0.1, 0.6), (1.0, 2.0), (2.2, 2.8)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors.len(), 1, "out-of-bounds anchor must drop");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.25);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (1.0, 2.0), (2.0, 3.0)]);
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors.len(),
        2,
        "selected trim must undo in one step"
    );

    // Disjoint spec (no overlap with own span) skips; no-op spec
    // (already at bounds) does not count.
    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(0.0, 1.5, 1.8), (1.0, 1.0, 2.0)]
        ),
        Some(0)
    );
    assert!(
        fixture
            .core
            .trim_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(f64::NAN, 0.1, 0.6)])
            .contains("audio_note_selected_segments_trim_rejected")
    );
}

// Segment move: bounds and anchors translate together by the delta,
// neighbour overlaps and negative starts refuse, one undo step.
#[test]
fn move_region_audio_note_segment_translates_anchors() {
    let fixture = CoreProjectLoadFixture::new("segment-move");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("move-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.25, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.75, 20.0, 0.0));

    // Into the gap is fine; into the neighbour or before zero refuses.
    assert!(!fixture.core.move_region_audio_note_segment(audio, region_id, 0.0, 1.5));
    assert!(!fixture.core.move_region_audio_note_segment(audio, region_id, 0.0, -0.5));
    assert!(fixture.core.move_region_audio_note_segment(audio, region_id, 0.0, 0.5));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.5, 1.5));
    let positions: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.position_seconds)
        .collect();
    assert_eq!(positions, vec![0.75, 1.25]);
    assert_eq!((segments[1].start_seconds, segments[1].end_seconds), (2.0, 3.0));

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.0, 1.0), "move must undo in one step");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.25);
}

// Selected-segments move: named segments translate rigidly by
// per-spec deltas in one undo step under greedy final-layout
// acceptance. Chain moves into vacated starts keep each segment's
// curve attached to it; crossing (swap) moves skip.
#[test]
fn move_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-move-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("move-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 7.0, 8.0, 400.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.25, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, 20.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };
    let original = vec![(0.0, 1.0), (2.0, 3.0), (4.0, 5.0), (7.0, 8.0)];

    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(0.0, f64::NAN)]),
        None
    );
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(-1.0, 1.0)]),
        None
    );
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(0, region_id, &[(0.0, 1.0)]),
        None
    );
    // Unknown start skips; the valid spec moves alone.
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(9.0, 1.0), (0.0, 0.5)]),
        Some(1)
    );
    assert_eq!(bounds(&fixture), vec![(0.5, 1.5), (2.0, 3.0), (4.0, 5.0), (7.0, 8.0)]);
    fixture.core.undo();
    assert_eq!(bounds(&fixture), original);

    // Chain move: every segment shifts +2 into the start vacated by
    // its neighbour. Each curve must travel with its own segment
    // (identity is resolved before mutation, not by live start).
    // The duplicate A spec is deduped; unknown 9.0 skips.
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(0.0, 2.0), (2.0, 2.0), (4.0, 2.0), (9.0, 1.0), (0.0, 99.0)]
        ),
        Some(3)
    );
    assert_eq!(bounds(&fixture), vec![(2.0, 3.0), (4.0, 5.0), (6.0, 7.0), (7.0, 8.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[0].anchors[0].position_seconds, 2.25);
    assert_eq!(segments[1].pitch_offset_cents, 200.0);
    assert_eq!(segments[1].anchors[0].position_seconds, 4.5);
    assert_eq!(segments[2].pitch_offset_cents, 300.0);
    assert_eq!(segments[3].pitch_offset_cents, 400.0);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), original, "selected move must undo in one step");
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors[0].position_seconds,
        0.25
    );

    // Adjacent swap: both specs overlap the other's final range
    // under greedy acceptance, so both skip (v1 semantics).
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(0.0, 2.0), (2.0, -2.0)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    // Moves overlapping an unmoved neighbour on either side skip.
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(0.0, 1.5)]),
        Some(0)
    );
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(2.0, -1.5)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    // Zero delta and negative final start skip individually.
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(7.0, 0.0), (0.0, -0.5)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    assert!(
        fixture
            .core
            .move_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(0.0, f64::NAN)])
            .contains("audio_note_selected_segments_move_rejected")
    );
}

// Segment duplication: a tuned segment copies to a new position with
// its curve shifted, overlaps refuse, one undo step.
#[test]
fn duplicate_region_audio_note_segment_copies_curve() {
    let fixture = CoreProjectLoadFixture::new("segment-duplicate");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("duplicate-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    // Overlapping the [2,3] neighbour and duplicating in place refuse.
    assert!(!fixture.core.duplicate_region_audio_note_segment(audio, region_id, 0.0, 1.5));
    assert!(!fixture.core.duplicate_region_audio_note_segment(audio, region_id, 0.0, 0.0));
    assert!(fixture.core.duplicate_region_audio_note_segment(audio, region_id, 0.0, 4.0));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3);
    let copy = segments
        .iter()
        .find(|segment| segment.start_seconds == 4.0)
        .expect("the copy must exist");
    assert_eq!(copy.end_seconds, 5.0);
    assert_eq!(copy.pitch_offset_cents, 100.0);
    assert_eq!(copy.anchors.len(), 1);
    assert_eq!(copy.anchors[0].position_seconds, 4.5);
    assert_eq!(copy.anchors[0].pitch_cents, 25.0);

    fixture.core.undo();
    assert_eq!(fixture.document().regions[0].audio_note_segments.len(), 2);
}
