

// Video clip binding: a region on a Video track maps timeline
// seconds to clip-local seconds, positions outside the clip refuse,
// and preview sync reports the same mapping.
#[test]
fn video_clip_at_maps_timeline_to_clip_local_time() {
    let fixture = CoreProjectLoadFixture::new("video-clip-map");
    assert!(fixture.core.apply_audio_config(48_000, 512));
    let video = fixture.core.add_video_track();
    assert_ne!(video, 0);
    let wav = fixture.directory.join("video-clip-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000);
    assert!(
        fixture
            .core
            .add_region(video, wav.to_string_lossy().as_ref(), 48_000.0),
        "video region must be created"
    );
    let region_id = fixture.region_id(video);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(-1.0)).unwrap();
    assert_eq!(invalid["code"], "invalid_video_request");

    let before: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(0.5)).unwrap();
    assert_eq!(before["code"], "no_video_clip_at_position");

    let clip: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(1.5)).unwrap();
    assert_eq!(clip["ok"], true, "clip lookup must succeed: {clip}");
    assert_eq!(clip["track_id"], video);
    assert_eq!(clip["region_id"], region_id);
    let clip_seconds = clip["clip_seconds"].as_f64().expect("clip_seconds");
    assert!(
        (clip_seconds - 0.5).abs() <= 0.02,
        "expected ~0.5 clip seconds, got {clip_seconds}"
    );
    assert!(clip["path"]
        .as_str()
        .unwrap_or_default()
        .ends_with("video-clip-tone.wav"));

    let synced: serde_json::Value =
        serde_json::from_str(&fixture.core.sync_video_preview_json(1.5)).unwrap();
    assert_eq!(synced["ok"], true, "preview sync must succeed: {synced}");
    assert!(
        (synced["clip_seconds"].as_f64().unwrap() - 0.5).abs() <= 0.02,
        "sync must use clip-local time: {synced}"
    );
    let unsynced: serde_json::Value =
        serde_json::from_str(&fixture.core.sync_video_preview_json(0.5)).unwrap();
    assert_eq!(unsynced["code"], "no_video_clip_at_position");

    // Warp: ratio 2.0 plays the clip twice as fast, halving its
    // timeline span — timeline 1.25s (0.25s in) is clip-local 0.5s.
    assert!(fixture.core.set_region_warp_ratio(video, region_id, 2.0));
    let warped: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(1.25)).unwrap();
    assert_eq!(warped["ok"], true, "warped clip lookup must succeed: {warped}");
    let warped_seconds = warped["clip_seconds"].as_f64().expect("clip_seconds");
    assert!(
        (warped_seconds - 0.5).abs() <= 0.02,
        "expected ~0.5 warped clip seconds, got {warped_seconds}"
    );
}

// Video regions are created without audio decoding: a non-audio file
// still becomes a mappable clip, and a wav-backed clip keeps mapping
// after a save/load cycle.
#[test]
fn add_video_region_creates_clip_without_audio_decode() {
    let fixture = CoreProjectLoadFixture::new("video-region-add");
    assert!(fixture.core.apply_audio_config(48_000, 512));
    let video = fixture.core.add_video_track();
    assert_ne!(video, 0);
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    let mp4 = fixture.directory.join("clip.mp4");
    std::fs::write(&mp4, b"not-a-real-video").expect("fixture media must be writable");
    let mp4_path = mp4.to_string_lossy().into_owned();

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.add_video_region_json(video, &mp4_path, -1.0, 4.0))
            .unwrap();
    assert_eq!(invalid["code"], "invalid_video_request");
    let missing: serde_json::Value = serde_json::from_str(
        &fixture.core.add_video_region_json(video, "/nonexistent/clip.mp4", 0.0, 4.0),
    )
    .unwrap();
    assert_eq!(missing["code"], "video_source_not_found");
    let wrong_track: serde_json::Value =
        serde_json::from_str(&fixture.core.add_video_region_json(audio, &mp4_path, 0.0, 4.0))
            .unwrap();
    assert_eq!(wrong_track["code"], "not_video_track");

    let added: serde_json::Value = serde_json::from_str(
        &fixture.core.add_video_region_json(video, &mp4_path, 2.0, 4.0),
    )
    .unwrap();
    assert_eq!(added["ok"], true, "video region add must succeed: {added}");
    assert!(added["region_id"].as_u64().unwrap() > 0);

    let clip: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(3.0)).unwrap();
    assert_eq!(clip["ok"], true, "clip lookup must succeed: {clip}");
    assert!((clip["clip_seconds"].as_f64().unwrap() - 1.0).abs() <= 0.02);
    assert!(clip["path"]
        .as_str()
        .unwrap_or_default()
        .ends_with("clip.mp4"));

    let wav = fixture.directory.join("video-region-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000);
    let added_wav: serde_json::Value = serde_json::from_str(
        &fixture.core.add_video_region_json(video, &wav.to_string_lossy(), 8.0, 1.0),
    )
    .unwrap();
    assert_eq!(added_wav["ok"], true, "wav video region add: {added_wav}");

    fixture
        .document()
        .save_atomic(&fixture.path)
        .expect("project save must succeed");
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project load must succeed");
    let after: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(8.5)).unwrap();
    assert_eq!(after["ok"], true, "wav clip must survive reload: {after}");
    assert!((after["clip_seconds"].as_f64().unwrap() - 0.5).abs() <= 0.02);

    // The non-audio mp4 clip also survives: hydration re-inserts it
    // without decoding instead of failing the load.
    let mp4_after: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(3.0)).unwrap();
    assert_eq!(mp4_after["ok"], true, "mp4 clip must survive reload: {mp4_after}");
    assert!((mp4_after["clip_seconds"].as_f64().unwrap() - 1.0).abs() <= 0.02);
}

// Per-segment timing quantization: only the named segment snaps to
// the beat grid; neighbours stay put.
#[test]
fn quantize_region_audio_note_segment_timing_snaps_one_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-timing-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_tempo(120.0));
    let wav = fixture.directory.join("segment-timing-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.1, 0.3, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.35, 0.45, 0.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_timing(audio, region_id, 9.0, 0.5),
        None,
        "unknown segment must refuse"
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_timing(audio, region_id, 0.1, 0.5),
        Some(1)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 0.25), (0.35, 0.45)]);
    // Already snapped: a second pass moves nothing.
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_timing(audio, region_id, 0.0, 0.5),
        Some(0)
    );

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.1, 0.3), (0.35, 0.45)]);
}

// Anchor removal completes the anchor trio (set/move/remove): deleting
// one anchor leaves the rest, refuses unknown positions, and undoes
// as one step.
#[test]
fn remove_region_audio_note_anchor_deletes_one_point() {
    let fixture = CoreProjectLoadFixture::new("anchor-remove");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("anchor-remove-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for (position, cents) in [(0.5, 50.0), (1.0, 100.0), (1.5, -50.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, cents, 0.0));
    }
    let positions = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.position_seconds)
            .collect::<Vec<_>>()
    };
    assert!(!fixture.core.remove_region_audio_note_anchor(audio, region_id, 0.0, 0.75));
    assert_eq!(positions(&fixture), vec![0.5, 1.0, 1.5]);
    assert!(fixture.core.remove_region_audio_note_anchor(audio, region_id, 0.0, 1.0));
    assert_eq!(positions(&fixture), vec![0.5, 1.5]);

    fixture.core.undo();
    assert_eq!(positions(&fixture), vec![0.5, 1.0, 1.5], "removal must undo in one step");
}

// Anchor-level quantization: curve peaks snap to the scale (or the
// chromatic grid) by adjusting anchor deviations only.
#[test]
fn quantize_region_audio_note_anchors_snaps_peaks() {
    let fixture = CoreProjectLoadFixture::new("anchor-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("anchor-quantize-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for (position, cents) in [(0.5, 40.0), (1.0, 1300.0), (1.5, 0.0)] {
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
    // Scale (C major): +40c -> C (0), +1300c (C#) -> E (1400, tie up).
    assert_eq!(
        fixture.core.quantize_region_audio_note_anchors(audio, region_id),
        Some(1)
    );
    assert_eq!(pitches(&fixture), vec![0.0, 1400.0, 0.0]);

    fixture.core.undo();
    assert_eq!(pitches(&fixture), vec![40.0, 1300.0, 0.0]);
    // Chromatic: +1300c is already on-grid and stays; +40c snaps to C.
    assert_eq!(
        fixture.core.quantize_region_audio_note_anchors_chromatic(audio, region_id),
        Some(1)
    );
    assert_eq!(pitches(&fixture), vec![0.0, 1300.0, 0.0]);
}

// Per-segment anchor quantization: only the named segment's curve
// snaps to the scale; the neighbouring segment is untouched.
#[test]
fn quantize_region_audio_note_segment_anchors_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-anchor-tone.wav");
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
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchors(audio, region_id, 9.0),
        None,
        "unknown segment must refuse"
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchors(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(anchor_pitches(&fixture, 0), vec![0.0, 1400.0]);
    assert_eq!(anchor_pitches(&fixture, 1), vec![40.0], "neighbour segment untouched");

    fixture.core.undo();
    assert_eq!(anchor_pitches(&fixture, 0), vec![40.0, 1300.0]);
}

// Per-segment anchor timing quantization: only the named segment's
// anchors snap to the beat grid; the neighbour segment is untouched.
#[test]
fn quantize_region_audio_note_segment_anchor_timing_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-timing");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_tempo(120.0));
    let wav = fixture.directory.join("segment-anchor-timing-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.12, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.28, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 3.12, 10.0, 0.0));

    let positions = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.position_seconds)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchor_timing(audio, region_id, 9.0, 0.5),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchor_timing(audio, region_id, 0.0, 0.5),
        Some(2)
    );
    assert_eq!(positions(&fixture, 0), vec![0.0, 0.25]);
    assert_eq!(positions(&fixture, 1), vec![3.12], "neighbour segment untouched");

    fixture.core.undo();
    assert_eq!(positions(&fixture, 0), vec![0.12, 0.28]);
}

// Per-segment chromatic anchor quantization: semitone-grid snapping
// that ignores the project scale, as one undo step.
#[test]
fn quantize_region_audio_note_segment_anchors_chromatic_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-anchor-chromatic-tone.wav");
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
    let pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchors_chromatic(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchors_chromatic(audio, region_id, 0.0),
        Some(1)
    );
    // +40c snaps to C; +1300c (C#) is already on the chromatic grid.
    assert_eq!(pitches(&fixture, 0), vec![0.0, 1300.0]);
    assert_eq!(pitches(&fixture, 1), vec![40.0], "neighbour segment untouched");

    fixture.core.undo();
    assert_eq!(pitches(&fixture, 0), vec![40.0, 1300.0]);
}

// Per-segment base-pitch quantize: only the named segment's pitch
// offset snaps to the scale (anchors ride along), neighbours stay,
// unknown segments refuse, and the edit is one undo step.
#[test]
fn quantize_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-quantize-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 40.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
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
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![0.0, 100.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![40.0, 100.0]);

    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(0),
        "already on-scale segment must not count again"
    );
    // +100c is equidistant from C and D; ties resolve up to D (+200c).
    fixture.core.undo();
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 2.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![0.0, 200.0]);
}

// Chromatic per-segment base quantize snaps to the semitone grid
// regardless of project key; the scale variant picks differently.
#[test]
fn quantize_region_audio_note_segment_pitch_chromatic_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-chromatic-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 1340.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 40.0, 0.0));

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
        fixture.core.quantize_region_audio_note_segment_pitch_chromatic(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch_chromatic(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1300.0, 40.0]);

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![1340.0, 40.0]);

    // Nearest C-major tone to +1340c is D4 (+1400c), not C#.
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1400.0, 40.0]);
}

// Selected-segments batch quantize: only named segments snap, in one
// undo step; unknown starts skip, duplicates apply once, an empty
// selection is Some(0) with no undo entry.
#[test]
fn quantize_region_audio_note_selected_pitch_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-quantize-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-quantize-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 40.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 40.0, 0.0));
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
        fixture.core.quantize_region_audio_note_selected_pitch(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_pitch(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_pitch(audio, region_id, &[-1.0]),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_pitch(0, region_id, &[0.0]),
        None
    );

    // Reversed order, an unknown start, a duplicate, and an
    // in-tolerance duplicate: segments 0 and 2 snap once each.
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[2.0, 0.0, 9.0, 0.0, 2.0 + 5e-10]),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![0.0, 200.0, 40.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    // The whole batch is a single undo step.
    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![40.0, 100.0, 40.0]);

    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already on-scale segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_pitch_quantize_rejected")
    );
}

// Chromatic selected quantize snaps to the semitone grid regardless
// of project key; unknown starts skip.
#[test]
fn quantize_region_audio_note_selected_pitch_chromatic_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-selected-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-selected-chromatic-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 1340.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 40.0, 0.0));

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
        fixture
            .core
            .quantize_region_audio_note_selected_pitch_chromatic(audio, region_id, &[0.0, 9.0]),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1300.0, 40.0]);

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![1340.0, 40.0]);

    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[0.0]),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1400.0, 40.0]);
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch_chromatic(audio, region_id, &[]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch_chromatic_diagnostic_json(audio, region_id, &[0.0])
            .contains("quantize_region_audio_note_selected_pitch_chromatic")
    );
}

// Per-segment formant shift: one segment's offset moves (clamped),
// the neighbour stays, saturated shifts report zero.
#[test]
fn shift_region_audio_note_segment_formant_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-tone.wav");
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
        fixture.core.shift_region_audio_note_segment_formant(audio, region_id, 9.0, 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_formant(audio, region_id, 0.0, 500.0),
        Some(1)
    );
    assert_eq!(formants(&fixture), vec![600.0, 2300.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0, "anchor deviation rides along");

    assert_eq!(
        fixture.core.shift_region_audio_note_segment_formant(audio, region_id, 2.0, 500.0),
        Some(1)
    );
    assert_eq!(formants(&fixture), vec![600.0, 2400.0]);
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_formant(audio, region_id, 2.0, 500.0),
        Some(0),
        "saturated segment must not count again"
    );

    // The saturated shift recorded a no-op entry; the first undo pops
    // that, the second pops the real B shift.
    fixture.core.undo();
    fixture.core.undo();
    assert_eq!(formants(&fixture), vec![600.0, 2300.0]);
}
