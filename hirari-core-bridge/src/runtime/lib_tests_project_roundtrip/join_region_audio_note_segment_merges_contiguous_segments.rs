

// Segment join: contiguous segments merge with duration-weighted
// offsets and merged anchors, as one undo step; gaps refuse.
#[test]
fn join_region_audio_note_segment_merges_contiguous_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-join");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("join-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 10.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 200.0, 30.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 50.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 1.0, 1.5, 80.0, 0.0));

    // The [3,4] segment is separated by a gap and must refuse.
    assert!(!fixture.core.join_region_audio_note_segment(audio, region_id, 1.0));
    assert!(fixture.core.join_region_audio_note_segment(audio, region_id, 0.0));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 2);
    let merged = &segments[0];
    assert_eq!((merged.start_seconds, merged.end_seconds), (0.0, 2.0));
    assert_eq!(merged.pitch_offset_cents, 150.0);
    assert_eq!(merged.formant_offset_cents, 20.0);
    assert_eq!(merged.anchors.len(), 2);
    assert_eq!(merged.anchors[0].position_seconds, 0.5);
    assert_eq!(merged.anchors[1].position_seconds, 1.5);
    // Nothing left to join at the merged start (next segment is gapped).
    assert!(!fixture.core.join_region_audio_note_segment(audio, region_id, 0.0));

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3, "join must be a single undo step");
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[1].pitch_offset_cents, 200.0);
}

// Selected-segments join: named segments join their contiguous
// successors in one undo step; descending processing collapses a
// selected run onto its leftmost segment. Unknown starts, missing
// successors, and gapped successors skip individually.
#[test]
fn join_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-join-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("join-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 10.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 200.0, 30.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 50.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 400.0, 70.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 5.0, 6.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 50.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, 80.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(0, region_id, &[0.0]),
        None
    );
    // No successor at 5.0 and unknown 9.0: both skip, nothing changes.
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(audio, region_id, &[9.0, 5.0]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (1.0, 2.0), (2.0, 3.0), (3.0, 4.0), (5.0, 6.0)]);
    // Reversed order with a duplicate and an unknown: the contiguous
    // run 0..4 collapses onto its leftmost segment.
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(
            audio,
            region_id,
            &[2.0, 9.0, 0.0, 1.0, 1.0]
        ),
        Some(3)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 4.0), (5.0, 6.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 250.0);
    assert_eq!(segments[0].formant_offset_cents, 40.0);
    assert_eq!(segments[0].anchors.len(), 2);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5);
    assert_eq!(segments[0].anchors[1].position_seconds, 2.5);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (1.0, 2.0), (2.0, 3.0), (3.0, 4.0), (5.0, 6.0)]);
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors.len(),
        1,
        "selected join must undo in one step"
    );

    // Segment at 3.0 has a gapped successor (5.0), so it skips.
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(audio, region_id, &[3.0]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .join_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_segments_join_rejected")
    );
}

// Selected-segments warp: named segments re-bound with anchors
// rescaled affinely in one undo step, accepted over the final
// layout. Unknown starts, duplicate sources, and proposals
// overlapping another segment's final range skip individually.
#[test]
fn warp_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-warp-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("warp-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 5.0, 6.0, 300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 8.0, 9.0, 400.0, 0.0));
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
    let original = vec![(0.0, 1.0), (2.0, 3.0), (5.0, 6.0), (8.0, 9.0)];

    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[(0.0, f64::NAN, 2.0)]),
        None
    );
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[(0.0, 0.0, 90_000.0)]),
        None
    );
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(0, region_id, &[(0.0, 0.0, 2.0)]),
        None
    );
    // C stretches in place, A stretches x2 (anchors .25/.75 -> .5/1.5),
    // B shrinks x0.5 (anchor 2.5 -> 2.25). Unknown 9.0 skips and the
    // duplicate A spec is deduped.
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(5.0, 5.0, 7.0), (9.0, 9.0, 10.0), (0.0, 0.0, 2.0), (2.0, 2.0, 2.5), (0.0, 0.0, 3.0)]
        ),
        Some(3)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 2.0), (2.0, 2.5), (5.0, 7.0), (8.0, 9.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5);
    assert_eq!(segments[0].anchors[0].pitch_cents, 10.0);
    assert_eq!(segments[0].anchors[1].position_seconds, 1.5);
    assert_eq!(segments[1].pitch_offset_cents, 200.0);
    assert_eq!(segments[1].anchors[0].position_seconds, 2.25);
    assert_eq!(segments[2].pitch_offset_cents, 300.0);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), original, "selected warp must undo in one step");
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors[0].position_seconds,
        0.25
    );

    // Vacated move: A warps into B's original range while B warps
    // away — final-layout acceptance allows it in any spec order,
    // and each curve stays with its own segment.
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(0.0, 2.0, 3.0), (2.0, 3.0, 4.0)]
        ),
        Some(2)
    );
    assert_eq!(bounds(&fixture), vec![(2.0, 3.0), (3.0, 4.0), (5.0, 6.0), (8.0, 9.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[0].anchors[0].position_seconds, 2.25);
    assert_eq!(segments[1].pitch_offset_cents, 200.0);
    assert_eq!(segments[1].anchors[0].position_seconds, 3.5);
    fixture.core.undo();
    assert_eq!(bounds(&fixture), original);

    // A proposal overlapping an unmoved segment's range skips.
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[(8.0, 1.5, 2.5)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    // A ~no-op warp counts as unselected.
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[(0.0, 0.0, 1.0)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    assert!(
        fixture
            .core
            .warp_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(0.0, f64::NAN, 2.0)])
            .contains("audio_note_selected_segments_warp_rejected")
    );
}

// Pitch-curve smoothing: one [1,2,1]/4 pass over anchor deviations per
// segment (endpoints fixed), as one undo step.
#[test]
fn smooth_region_audio_note_pitch_softens_anchor_jitter() {
    let fixture = CoreProjectLoadFixture::new("segment-smooth");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("smooth-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    // A lone 2-anchor segment must stay untouched by smoothing.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 3.5, 80.0, 0.0));
    for (position, cents) in [(0.5, 0.0), (1.0, 100.0), (1.5, 0.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, cents, 0.0));
    }

    assert_eq!(
        fixture.core.smooth_region_audio_note_pitch(audio, region_id),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 50.0, 0.0]);
    assert_eq!(segments[1].anchors.len(), 1, "short segments are untouched");

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 100.0, 0.0], "smooth must undo in one step");
}

// Pitch flatten: anchor pitch deviations zero out (formants preserved)
// as one undo step; already-flat segments do not count.
#[test]
fn flatten_region_audio_note_pitch_zeroes_deviations_keeps_formants() {
    let fixture = CoreProjectLoadFixture::new("segment-flatten");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("flatten-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 0.0, 10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.0, 100.0, 30.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.5, 0.0, 10.0));
    // A second, already-flat segment must not count as flattened.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));

    assert_eq!(
        fixture.core.flatten_region_audio_note_pitch(audio, region_id),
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
    assert_eq!(formants, vec![10.0, 30.0, 10.0], "formants must survive flatten");

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 100.0, 0.0], "flatten must undo in one step");
}

// Whole-region formant shift: every segment offset moves by the delta
// with clamping at the formant limit, as one undo step.
#[test]
fn shift_region_audio_note_formant_clamps_and_counts() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 0.0, 2300.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, -2300.0));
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
    assert_eq!(fixture.core.shift_region_audio_note_formant(audio, region_id, f64::NAN), None);
    assert_eq!(fixture.core.shift_region_audio_note_formant(audio, region_id, 3000.0), None);
    assert_eq!(
        fixture.core.shift_region_audio_note_formant(audio, region_id, 500.0),
        Some(3)
    );
    assert_eq!(formants(&fixture), vec![500.0, 2400.0, -1800.0]);
    // Anchor formant deviations are relative and ride along unchanged.
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0);

    assert_eq!(
        fixture.core.shift_region_audio_note_formant(audio, region_id, 500.0),
        Some(2),
        "the saturated segment must not count again"
    );
    assert_eq!(formants(&fixture), vec![1000.0, 2400.0, -1300.0]);

    fixture.core.undo();
    assert_eq!(formants(&fixture), vec![500.0, 2400.0, -1800.0]);
}

// Whole-region pitch shift: every segment offset moves by the delta
// with clamping at the pitch limit, as one undo step.
#[test]
fn shift_region_audio_note_pitch_clamps_and_counts() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("pitch-shift-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 4700.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, -4700.0, 0.0));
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
    assert_eq!(fixture.core.shift_region_audio_note_pitch(audio, region_id, f64::NAN), None);
    assert_eq!(fixture.core.shift_region_audio_note_pitch(audio, region_id, 5000.0), None);
    assert_eq!(
        fixture.core.shift_region_audio_note_pitch(audio, region_id, 500.0),
        Some(3)
    );
    assert_eq!(offsets(&fixture), vec![600.0, 4800.0, -4200.0]);
    // Anchor deviations are relative and ride along unchanged.
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0);

    assert_eq!(
        fixture.core.shift_region_audio_note_pitch(audio, region_id, 500.0),
        Some(2),
        "the saturated segment must not count again"
    );
    assert_eq!(offsets(&fixture), vec![1100.0, 4800.0, -3700.0]);

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![600.0, 4800.0, -4200.0]);
}

// Mirror-stranding lifecycle (round 11): deleting a track or region
// strands rows in Core mirrors that the native snapshot no longer
// references. Save must prune those rows from the document only, so
// the file validates while undo can still restore the mirror rows.

#[test]
fn midi_notes_save_filter_remove_track_then_undo_restores() {
    let fixture = CoreProjectLoadFixture::new("midi-note-strand");
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    let note = midi_contract(midi, 60, 0, "stranded lyric");
    assert!(fixture.core.replace_midi_note_contracts(vec![note], false));
    assert!(fixture.core.midi_notes_json().contains("stranded lyric"));

    assert!(fixture.core.remove_track(midi));
    assert!(
        fixture.core.midi_notes_json().contains("stranded lyric"),
        "remove_track must not purge the scheduled-note mirror"
    );
    let document = fixture.document();
    assert!(
        document.midi_notes.is_empty(),
        "stranded notes must be filtered out of the saved document: {:?}",
        document.midi_notes
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after remove_track strands the note");
    let saved = crate::project::ProjectDocument::load(&fixture.path)
        .expect("the saved document must parse");
    assert!(
        saved.midi_notes.is_empty(),
        "no dead notes may be written to the file: {:?}",
        saved.midi_notes
    );

    fixture.core.undo();
    assert!(
        fixture.core.midi_notes_json().contains("stranded lyric"),
        "undo must bring the note back in midi_notes_json: {}",
        fixture.core.midi_notes_json()
    );
    let restored = fixture.document();
    assert_eq!(
        restored.midi_notes.len(),
        1,
        "undo must make the note saveable again: {:?}",
        restored.midi_notes
    );
    assert_eq!(restored.midi_notes[0].lyric, "stranded lyric");
    restored
        .save_atomic(&fixture.path)
        .expect("save must succeed after undo restores track and note");
}

#[test]
fn comping_save_filter_prunes_deleted_track_region() {
    let fixture = CoreProjectLoadFixture::new("comp-strand-track");
    let keeper = fixture.core.add_audio_track();
    let gone = fixture.core.add_audio_track();
    assert_ne!(keeper, 0);
    assert_ne!(gone, 0);
    let wav_keeper = fixture.directory.join("comp-keeper.wav");
    write_test_tone_wav(&wav_keeper, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(keeper, wav_keeper.to_string_lossy().as_ref(), 0.0));
    let region_keeper = fixture.region_id(keeper);
    let wav_gone = fixture.directory.join("comp-gone.wav");
    write_test_tone_wav(&wav_gone, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(gone, wav_gone.to_string_lossy().as_ref(), 0.0));
    let region_gone = fixture.region_id(gone);
    assert!(fixture.core.register_comp_take_with_regions(
        741,
        "Two Track Take",
        0,
        4_800,
        vec![
            crate::comping::TakeRegion {
                track_id: keeper,
                region_id: region_keeper,
            },
            crate::comping::TakeRegion {
                track_id: gone,
                region_id: region_gone,
            },
        ],
    ));
    assert!(fixture.core.set_comp_segments(&[(741, 0, 4_800, 0)]));

    assert!(fixture.core.remove_track(gone));
    let mirror_before_save = fixture.core.comping_snapshot_json();
    let document = fixture.document();
    assert_eq!(
        fixture.core.comping_snapshot_json(),
        mirror_before_save,
        "the save-time prune must not touch the comping mirror"
    );
    assert_eq!(document.comp_takes.len(), 1);
    assert_eq!(
        document.comp_takes[0].regions,
        vec![crate::project_contracts::CompTakeRegionContract {
            track_id: keeper,
            region_id: region_keeper,
        }],
        "the take must survive with only the keeper region: {:?}",
        document.comp_takes[0].regions
    );
    assert_eq!(document.comp_segments.len(), 1);
    assert_eq!(document.comp_segments[0].take_id, 741);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after pruning the deleted track's comp region");
    assert_eq!(
        fixture.core.comping_snapshot_json(),
        mirror_before_save,
        "saving must not rewrite the comping mirror"
    );

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed");
    let reloaded = fixture.document();
    assert_eq!(reloaded.comp_takes.len(), 1);
    assert_eq!(reloaded.comp_takes[0].regions.len(), 1);
    let surviving = &reloaded.comp_takes[0].regions[0];
    assert!(
        reloaded
            .regions
            .iter()
            .any(|region| region.id == surviving.region_id
                && region.track_id == surviving.track_id),
        "the surviving take region must exist in the reloaded document"
    );
    assert_eq!(reloaded.comp_segments.len(), 1);
    assert_eq!(reloaded.comp_segments[0].take_id, 741);
}

#[test]
fn comping_save_filter_drops_take_when_its_region_deleted() {
    let fixture = CoreProjectLoadFixture::new("comp-strand-region");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("comp-region.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region = fixture.region_id(audio);
    assert!(fixture.core.register_comp_take_with_regions(
        742,
        "Region Take",
        0,
        4_800,
        vec![crate::comping::TakeRegion {
            track_id: audio,
            region_id: region,
        }],
    ));
    assert!(fixture.core.set_comp_segments(&[(742, 0, 4_800, 0)]));

    assert!(fixture.core.remove_region(audio, region));
    let mirror_before_save = fixture.core.comping_snapshot_json();
    let document = fixture.document();
    assert!(
        document.comp_takes.is_empty(),
        "a take left with no surviving region must be dropped: {:?}",
        document.comp_takes
    );
    assert!(
        document.comp_segments.is_empty(),
        "segments referencing a dropped take must be dropped: {:?}",
        document.comp_segments
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after pruning the deleted region's take");
    assert_eq!(
        fixture.core.comping_snapshot_json(),
        mirror_before_save,
        "saving must not rewrite the comping mirror"
    );

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed");
    let reloaded = fixture.document();
    assert!(reloaded.comp_takes.is_empty());
    assert!(reloaded.comp_segments.is_empty());
}

#[test]
fn step_patterns_purged_on_region_then_track_delete() {
    let fixture = CoreProjectLoadFixture::new("step-pattern-strand");
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    let wav = fixture.directory.join("step-pattern.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(midi, wav.to_string_lossy().as_ref(), 0.0));
    let region = fixture.region_id(midi);
    let patterns = vec![
        crate::project::StepSequencerPatternContract {
            track_id: midi,
            region_id: 0,
            lane_pitches: [36, 38, 42, 46, 40, 45],
            resolution: 16,
            feel: 0,
            lane_steps: [128; 6],
        },
        crate::project::StepSequencerPatternContract {
            track_id: midi,
            region_id: region,
            lane_pitches: [36, 38, 42, 46, 40, 45],
            resolution: 16,
            feel: 0,
            lane_steps: [128; 6],
        },
    ];
    assert!(fixture.core.set_step_sequencer_patterns_json(
        &serde_json::to_string(&patterns).expect("patterns must serialize")
    ));
    assert_eq!(fixture.document().step_sequencer_patterns.len(), 2);

    assert!(fixture.core.remove_region(midi, region));
    let mirror: Vec<crate::project::StepSequencerPatternContract> =
        serde_json::from_str(&fixture.core.step_sequencer_patterns_json()).unwrap();
    assert_eq!(
        mirror.len(),
        1,
        "only the region-bound pattern may be purged: {mirror:?}"
    );
    assert_eq!(mirror[0].track_id, midi);
    assert_eq!(
        mirror[0].region_id, 0,
        "the track-scoped pattern must survive region deletion"
    );
    fixture
        .document()
        .save_atomic(&fixture.path)
        .expect("save must succeed after region deletion purges its pattern");

    assert!(fixture.core.remove_track(midi));
    assert_eq!(
        fixture.core.step_sequencer_patterns_json(),
        "[]",
        "remove_track must purge the track-scoped pattern too"
    );
    let document = fixture.document();
    assert!(document.step_sequencer_patterns.is_empty());
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after track deletion purges its patterns");

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed cleanly");
    assert!(fixture.document().step_sequencer_patterns.is_empty());
}

#[test]
fn aux_ids_restore_rejects_dead_and_save_prunes_stranded() {
    let fixture = CoreProjectLoadFixture::new("aux-strand");
    let aux = fixture.core.add_aux_track();
    assert_ne!(aux, 0);
    let live: Vec<u32> = serde_json::from_str(&fixture.core.aux_track_ids_json()).unwrap();
    assert_eq!(live, vec![aux]);

    assert!(!fixture.core.restore_aux_track_ids_json(
        &serde_json::to_string(&vec![aux, 999_999]).expect("ids must serialize")
    ));
    let live_after: Vec<u32> =
        serde_json::from_str(&fixture.core.aux_track_ids_json()).unwrap();
    assert_eq!(
        live_after,
        vec![aux],
        "a rejected restore must not mutate the Aux mirror"
    );

    // Strand a dead ID directly in the mirror, as a bypassed purge or a
    // pre-validation snapshot would; the save-time prune must drop it.
    fixture
        .core
        .aux_track_ids
        .lock()
        .unwrap()
        .insert(999_999);
    let document = fixture.document();
    assert_eq!(
        document.aux_track_ids,
        vec![aux],
        "save must prune the dead Aux ID: {:?}",
        document.aux_track_ids
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed with a stranded Aux ID pruned");

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed");
    let reloaded = fixture.document();
    assert_eq!(reloaded.aux_track_ids.len(), 1);
    assert!(
        reloaded
            .tracks
            .iter()
            .any(|track| track.id == reloaded.aux_track_ids[0]),
        "the reloaded Aux ID must reference a live track"
    );
}
