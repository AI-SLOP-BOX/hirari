

// Per-segment extraction: only the named segment becomes a note, as
// one undo step; unknown/invalid segment starts refuse.
#[test]
fn extract_region_audio_note_segment_midi_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-extract-single");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("extract-single-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    assert_eq!(
        fixture.core.extract_region_audio_note_midi(audio, region_id),
        Some(0)
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.0),
        None
    );

    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.05, 0.1, 1300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.05, 0.05, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.05, 0.075, 100.0, 0.0));

    let notes = |fixture: &CoreProjectLoadFixture| {
        let mut notes = fixture.document().midi_notes;
        notes.sort_by_key(|note| note.start_sample);
        notes
    };
    let half = (0.05 * fixture.document().sample_rate).round() as u64;

    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, -1.0),
        None
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, f64::NAN),
        None
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(0, region_id, 0.05),
        None
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi_diagnostic_json(audio, region_id, 9.0),
        "{\"code\":\"audio_note_segment_midi_extract_rejected\",\"retryable\":false}"
    );

    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.05),
        Some(1)
    );
    let extracted = notes(&fixture);
    assert_eq!(extracted.len(), 1, "neighbour segment must not be extracted");
    assert_eq!(extracted[0].pitch, 13);
    assert_eq!(extracted[0].track_id, audio);
    assert_eq!(extracted[0].region_id, region_id);
    assert_eq!(extracted[0].start_sample, half);
    assert_eq!(extracted[0].length_samples, half);
    let curve = &extracted[0].pitch_curve_cents;
    assert_eq!(curve.len(), 16);
    assert_eq!(curve[0], 0);
    assert_eq!(curve[15], 100);
    assert!(curve[8] > 50, "curve must interpolate the anchor rise: {curve:?}");

    fixture.core.undo();
    assert!(notes(&fixture).is_empty(), "extraction must be a single undo step");

    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi_diagnostic_json(audio, region_id, 0.05),
        format!(
            "{{\"ok\":true,\"operation\":\"extract_region_audio_note_segment_midi\",\"track_id\":{},\"region_id\":{},\"extracted\":1}}",
            audio, region_id
        )
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.05),
        Some(1)
    );
    assert_eq!(notes(&fixture).len(), 1, "re-extraction upserts, still one note");

    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.0),
        Some(1)
    );
    let both = notes(&fixture);
    let pitches: Vec<u8> = both.iter().map(|note| note.pitch).collect();
    assert_eq!(pitches, vec![12, 13]);
    assert!(
        both[0].pitch_curve_cents.is_empty(),
        "on-grid anchorless segments carry no curve"
    );

    fixture.core.undo();
    fixture.core.undo();
    assert!(notes(&fixture).is_empty());
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(1)
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.05),
        Some(1)
    );
    let quantized = notes(&fixture);
    assert_eq!(quantized.len(), 1);
    assert_eq!(quantized[0].pitch, 14);
    assert_eq!(quantized[0].pitch_curve_cents[15], 100);
}

// A host running hydration off the UI thread can cancel a load; the
// previous project must stay fully open either way, and an unset flag
// must not change the ordinary load path.
#[test]
fn cancelled_project_load_leaves_the_previous_project_intact() {
    let fixture = CoreProjectLoadFixture::new("load-cancelled-early");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "keep-me"));
    let before = fixture.layout();
    let document = fixture.document();
    document.save_atomic(&fixture.path).unwrap();

    let cancel = std::sync::atomic::AtomicBool::new(true);
    let error = fixture
        .core
        .load_project_v2_cancellable(&fixture.path, &cancel)
        .expect_err("a pre-cancelled load must abort");
    assert!(
        error.to_string().contains("cancelled"),
        "the refusal must name the cancellation: {error}"
    );
    assert_eq!(fixture.layout(), before, "nothing may have been mutated");

    cancel.store(false, std::sync::atomic::Ordering::SeqCst);
    fixture
        .core
        .load_project_v2_cancellable(&fixture.path, &cancel)
        .expect("an unset flag must load normally");
    assert_eq!(fixture.layout(), before);
}

#[test]
fn load_cancelled_mid_import_rolls_back_to_the_previous_project() {
    let fixture = CoreProjectLoadFixture::new("load-cancelled-mid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "keep-me"));
    let previous = fixture.document();
    previous.save_atomic(&fixture.path).unwrap();
    let wav = fixture.directory.join("load-cancel-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    for index in 0..300u32 {
        assert!(fixture.core.add_region(
            audio,
            wav.to_string_lossy().as_ref(),
            f64::from(index) * 0.01,
        ));
    }
    let candidate_path = fixture.directory.join("candidate.hirari");
    fixture.document().save_atomic(candidate_path.to_str().unwrap()).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("previous project must reload");
    let before = fixture.layout();

    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        fixture
            .core
            .load_project_v2_cancellable(candidate_path.to_str().unwrap(), &cancel)
    });
    let error = result.expect_err("the load must abort once cancelled");
    assert!(
        error.to_string().contains("cancelled"),
        "the refusal must name the cancellation: {error}"
    );
    assert_eq!(
        fixture.layout(),
        before,
        "a cancelled load must roll back to the previous project"
    );
}

// Load progress reporting: monotonic (done,total) pairs ending exactly
// at the document-derived total, and no reports when pre-cancelled.
#[test]
fn load_progress_reports_monotonically_to_completion() {
    let fixture = CoreProjectLoadFixture::new("load-progress");
    let audio = fixture.core.add_audio_track();
    let midi = fixture.core.add_midi_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);
    let wav = fixture.directory.join("progress-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    assert!(fixture
        .core
        .add_region(midi, wav.to_string_lossy().as_ref(), 0.0));
    let document = fixture.document();
    document.save_atomic(&fixture.path).unwrap();
    let expected_total = (3 * document.regions.len() + document.tracks.len() + 1) as u32;

    let events = std::sync::Mutex::new(Vec::new());
    let cancel = std::sync::atomic::AtomicBool::new(false);
    fixture
        .core
        .load_project_v2_cancellable_with_progress(&fixture.path, &cancel, &|done, total| {
            events.lock().unwrap().push((done, total));
        })
        .expect("progress load must succeed");
    let events = events.lock().unwrap();
    assert!(!events.is_empty());
    assert!(events.iter().all(|&(_, total)| total == expected_total));
    let dones: Vec<u32> = events.iter().map(|(done, _)| *done).collect();
    assert_eq!(*dones.last().unwrap(), expected_total);
    assert!(
        dones.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "progress must advance by one per unit: {dones:?}"
    );

    let events = std::sync::Mutex::new(Vec::new());
    let cancel = std::sync::atomic::AtomicBool::new(true);
    let error = fixture
        .core
        .load_project_v2_cancellable_with_progress(&fixture.path, &cancel, &|done, total| {
            events.lock().unwrap().push((done, total));
        })
        .expect_err("pre-cancelled load must abort");
    assert!(error.to_string().contains("cancelled"));
    assert!(events.lock().unwrap().is_empty(), "no progress before the first unit");
}

// Worker-backed load: start queues on a thread, progress reaches the
// document total, poll returns the result, and a second start is
// refused while the slot is occupied.
#[test]
fn project_load_worker_reports_progress_and_applies() {
    let fixture = CoreProjectLoadFixture::new("load-worker");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "worker-keep"));
    let wav = fixture.directory.join("load-worker-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let document = fixture.document();
    document.save_atomic(&fixture.path).unwrap();
    let expected_total = (3 * document.regions.len() + document.tracks.len() + 1) as u32;
    let before = fixture.layout();

    assert!(!fixture.core.project_load_active());
    assert_eq!(fixture.core.project_load_progress(), None);
    fixture
        .core
        .start_project_load(&fixture.path)
        .expect("load worker must queue");
    assert!(
        fixture.core.start_project_load(&fixture.path).is_err(),
        "a second start must be refused while the slot is occupied"
    );

    let mut last_progress = (0u32, 0u32);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let result = loop {
        if let Some(progress) = fixture.core.project_load_progress() {
            last_progress = progress;
        }
        if let Some(result) = fixture.core.poll_project_load() {
            break result;
        }
        assert!(std::time::Instant::now() < deadline, "load worker never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    result.expect("worker load must succeed");
    assert_eq!(last_progress, (expected_total, expected_total));
    assert!(!fixture.core.project_load_active());
    assert_eq!(fixture.core.project_load_progress(), None);
    assert_eq!(fixture.layout(), before);
}

// Worker-backed load cancellation: cancelling a large load reports the
// cancellation through poll and leaves the previous project intact.
#[test]
fn project_load_worker_cancel_rolls_back() {
    let fixture = CoreProjectLoadFixture::new("load-worker-cancel");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "keep-me"));
    let previous = fixture.document();
    previous.save_atomic(&fixture.path).unwrap();
    let wav = fixture.directory.join("load-worker-cancel-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    for index in 0..300u32 {
        assert!(fixture.core.add_region(
            audio,
            wav.to_string_lossy().as_ref(),
            f64::from(index) * 0.01,
        ));
    }
    let candidate_path = fixture.directory.join("candidate.hirari");
    fixture.document().save_atomic(candidate_path.to_str().unwrap()).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("previous project must reload");
    let before = fixture.layout();

    fixture
        .core
        .start_project_load(candidate_path.to_str().unwrap())
        .expect("load worker must queue");
    fixture.core.cancel_project_load();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let result = loop {
        if let Some(result) = fixture.core.poll_project_load() {
            break result;
        }
        assert!(std::time::Instant::now() < deadline, "load worker never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    let error = result.expect_err("the cancelled load must abort");
    assert!(
        error.to_string().contains("cancelled"),
        "the refusal must name the cancellation: {error}"
    );
    assert_eq!(fixture.layout(), before, "previous project must stay intact");
}

// Worker-backed backup restore: start queues on a thread, a second
// start (or a load) is refused while the slot is occupied, poll
// returns the result, and the restored generation replaces the
// current project. A cancel racing a re-restore of the same
// generation resolves to either outcome with that generation intact.
#[test]
fn backup_restore_worker_restores_generation_and_refuses_concurrent_start() {
    let fixture = CoreProjectLoadFixture::new("backup-restore-worker");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "gen-one"));
    assert!(fixture.core.save_project(&fixture.path));
    assert!(fixture.core.set_track_name(audio, "gen-two"));
    assert!(fixture.core.save_project(&fixture.path));
    assert!(std::path::Path::new(&format!("{}.bak.1", fixture.path)).is_file());

    assert!(!fixture.core.backup_restore_active());
    fixture
        .core
        .start_project_backup_restore(&fixture.path, 1)
        .expect("restore worker must queue");
    assert!(
        fixture.core.start_project_backup_restore(&fixture.path, 1).is_err(),
        "a second restore start must be refused while the slot is occupied"
    );
    assert!(
        fixture.core.start_project_load(&fixture.path).is_err(),
        "a load start must be refused while a restore is active"
    );

    let mut last_progress = (0u32, 0u32);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let result = loop {
        if let Some(progress) = fixture.core.backup_restore_progress() {
            last_progress = progress;
        }
        if let Some(result) = fixture.core.poll_backup_restore() {
            break result;
        }
        assert!(std::time::Instant::now() < deadline, "restore worker never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    result.expect("worker restore must succeed");
    assert!(
        last_progress.1 > 0 && last_progress.0 == last_progress.1,
        "restore must report through completion (ARUA thirds or v2 units), got {last_progress:?}"
    );
    assert_eq!(fixture.core.backup_restore_progress(), None);
    assert!(!fixture.core.backup_restore_active());
    let layout = fixture.layout();
    let layout_text = serde_json::to_string(&layout).unwrap();
    assert!(layout_text.contains("gen-one"), "generation one must be restored: {layout_text}");
    assert!(!layout_text.contains("gen-two"), "generation two must be gone: {layout_text}");

    // Cancel racing a re-restore of the same generation: either the
    // restore lands or it rolls back — both leave gen-one in place.
    fixture
        .core
        .start_project_backup_restore(&fixture.path, 1)
        .expect("second restore must queue");
    let _ = fixture.core.cancel_backup_restore();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let result = loop {
        if let Some(result) = fixture.core.poll_backup_restore() {
            break result;
        }
        assert!(std::time::Instant::now() < deadline, "restore worker never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    match &result {
        Ok(()) => {}
        Err(error) => assert!(
            error.to_string().contains("cancelled"),
            "a refused re-restore must name the cancellation: {error}"
        ),
    }
    let layout_text = serde_json::to_string(&fixture.layout()).unwrap();
    assert!(layout_text.contains("gen-one"), "gen-one must survive either outcome: {layout_text}");
}

// Region.base_start must round-trip through the JSON document path:
// a slip edit moves source_offset without touching start/base_start,
// so re-deriving the origin from the trim on load would absorb the
// slip into the untrimmed origin. Legacy documents without the field
// still load through the derivation.
#[test]
fn slipped_region_base_start_survives_document_round_trip() {
    let fixture = CoreProjectLoadFixture::new("region-base-start");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("base-start-tone.wav");
    write_test_tone_wav(&wav, 48_000, 9_600);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 48_000.0));
    let mut document = fixture.document();
    assert_eq!(document.regions.len(), 1);
    assert_eq!(document.regions[0].start, 48_000);
    // Slip the source window by 2400 samples (and trim the region to
    // 4800 so the slipped window stays inside the 9600-frame source);
    // timeline position and untrimmed origin stay put.
    document.regions[0].length = 4_800;
    document.regions[0].source_length = 4_800;
    document.regions[0].source_offset = 2_400;
    document.regions[0].base_start = Some(48_000);
    document.save_atomic(&fixture.path).unwrap();

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.regions[0].base_start, Some(48_000));

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("stored base_start load must succeed");
    let after = fixture.document();
    // The loader re-anchors the window at stored origin + timeline
    // trim; the 2400-sample slip at 48k source / 44.1k engine rate is
    // a 2205-sample timeline trim.
    assert_eq!(
        after.regions[0].start,
        48_000 + 2_205,
        "window must anchor at the stored origin plus the timeline trim"
    );
    assert_eq!(after.regions[0].base_start, Some(48_000));
    assert_eq!(after.regions[0].source_offset, 2_400);

    // Legacy shape (no base_start key): derivation still loads. The
    // engine's trim application re-anchors the window, so for this
    // shape the derived load lands where the stored load did — the
    // stored field's value is in snapshot fidelity for later edits.
    let mut legacy = fixture.document();
    legacy.regions[0].base_start = None;
    legacy.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("legacy derivation load must succeed");
    let legacy_after = fixture.document();
    assert_eq!(legacy_after.regions[0].base_start, Some(48_000));
    assert_eq!(legacy_after.regions[0].start, after.regions[0].start);
    assert_eq!(legacy_after.regions[0].source_offset, 2_400);
}

// Shaped automation lanes canonicalize on document load: a Step
// segment bakes to linear sub-points (the form the engine stores),
// so the first resave already carries the stable form and
// save -> load -> save is byte-identical from there on.
#[test]
fn shaped_automation_lane_is_canonical_after_first_resave() {
    use crate::project_contracts::{AutomationPointContract, Curve, Shape};
    let fixture = CoreProjectLoadFixture::new("shaped-lane");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    assert_eq!(document.tracks.len(), 1);
    document.tracks[0].volume_automation = vec![
        AutomationPointContract {
            time: 0.0,
            value: 0.0,
            curve: Curve::Shaped(Shape::Step),
        },
        AutomationPointContract {
            time: 48_000.0,
            value: 1.0,
            curve: Curve::Shortcut(0.0),
        },
    ];
    document.save_atomic(&fixture.path).unwrap();

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    let lane = &loaded.tracks[0].volume_automation;
    assert!(lane.len() > 2, "step segment must bake on load: {lane:?}");
    assert!(
        lane.iter()
            .all(|point| matches!(point.curve, Curve::Shortcut(_))),
        "canonical lane must be all shortcuts: {lane:?}"
    );

    let second_path = fixture.directory.join("second.hirari");
    let second_text = second_path.to_string_lossy().into_owned();
    loaded.save_atomic(&second_text).unwrap();
    let loaded2 = crate::project::ProjectDocument::load(&second_text).unwrap();
    let third_path = fixture.directory.join("third.hirari");
    let third_text = third_path.to_string_lossy().into_owned();
    loaded2.save_atomic(&third_text).unwrap();
    assert_eq!(
        std::fs::read(&second_text).unwrap(),
        std::fs::read(&third_text).unwrap(),
        "save -> load -> save must be byte-identical after canonicalization"
    );
}

#[test]
fn test_tone_state_reads_back_through_core() {
    let fixture = CoreProjectLoadFixture::new("test-tone-state");
    assert!(!fixture.core.is_test_tone_enabled());
    fixture.core.set_test_tone(true);
    assert!(fixture.core.is_test_tone_enabled());
    fixture.core.set_test_tone(false);
    assert!(!fixture.core.is_test_tone_enabled());
}

// Segment split: one segment becomes two at the cut, anchors partition
// across the halves, out-of-range cuts are refused, and the split is a
// single undo step.
#[test]
fn split_region_audio_note_segment_partitions_anchors() {
    let fixture = CoreProjectLoadFixture::new("segment-split");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("split-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 50.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.5, 80.0, 0.0));

    assert!(!fixture.core.split_region_audio_note_segment(audio, region_id, 0.0, 0.0));
    assert!(!fixture.core.split_region_audio_note_segment(audio, region_id, 0.0, 2.0));
    assert!(!fixture.core.split_region_audio_note_segment(audio, region_id, 9.0, 1.0));
    assert!(fixture.core.split_region_audio_note_segment(audio, region_id, 0.0, 1.0));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 2);
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.0, 1.0));
    assert_eq!((segments[1].start_seconds, segments[1].end_seconds), (1.0, 2.0));
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[1].pitch_offset_cents, 100.0);
    assert_eq!(segments[0].anchors.len(), 1);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5);
    assert_eq!(segments[1].anchors.len(), 1);
    assert_eq!(segments[1].anchors[0].position_seconds, 1.5);

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 1, "split must be a single undo step");
    assert_eq!(segments[0].anchors.len(), 2);
}

// Selected-segments split: named segments split at their spec cuts
// in one undo step; unknown starts and out-of-span cuts skip,
// duplicate specs apply once.
#[test]
fn split_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-split-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("split-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 50.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.5, 80.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 3.5, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 4.5, 90.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(audio, region_id, &[(f64::NAN, 1.0)]),
        None
    );
    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(0, region_id, &[(0.0, 1.0)]),
        None
    );
    // Reversed order, unknown 9.0 skips, duplicate 0.0 applies once.
    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(3.0, 4.0), (9.0, 9.5), (0.0, 1.0), (0.0, 0.5)]
        ),
        Some(2)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (1.0, 2.0), (3.0, 4.0), (4.0, 5.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors.len(), 1);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5);
    assert_eq!(segments[1].anchors.len(), 1);
    assert_eq!(segments[1].anchors[0].position_seconds, 1.5);
    assert_eq!(segments[1].pitch_offset_cents, 100.0);
    assert_eq!(segments[3].anchors[0].position_seconds, 4.5);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.0, 2.0), (3.0, 5.0)]);
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors.len(),
        2,
        "selected split must undo in one step"
    );

    // Cut at the segment start is not strictly inside: skips.
    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(audio, region_id, &[(0.0, 0.0), (9.0, 9.5)]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .split_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(f64::NAN, 1.0)])
            .contains("audio_note_selected_segments_split_rejected")
    );
}

// Selected-segments duplicate: named segments copy to per-spec
// starts in one undo step; unknown starts, in-place specs, and
// overlapping copies skip individually, duplicate sources apply once.
#[test]
fn duplicate_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-duplicate-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("duplicate-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 10.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 10.0, 11.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 20.0, 21.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(audio, region_id, &[(f64::NAN, 6.0)]),
        None
    );
    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(audio, region_id, &[(0.0, -1.0)]),
        None
    );
    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(0, region_id, &[(0.0, 6.0)]),
        None
    );
    // Endpoint-touching copy (4,3) is allowed; unknown 9.0 and the
    // in-place (10,10) skip; the overlapping copy of 20.0 into the
    // inserted [8,9] skips; duplicate source 0.0 applies once.
    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(4.0, 3.0), (9.0, 9.0), (2.0, 6.0), (0.0, 8.0), (0.0, 20.0), (10.0, 10.0), (20.0, 8.5)]
        ),
        Some(3)
    );
    assert_eq!(
        bounds(&fixture),
        vec![(0.0, 1.0), (2.0, 3.0), (3.0, 4.0), (4.0, 5.0), (6.0, 7.0), (8.0, 9.0), (10.0, 11.0), (20.0, 21.0)]
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[2].pitch_offset_cents, 300.0, "endpoint copy keeps source curve");
    assert_eq!(segments[4].pitch_offset_cents, 200.0);
    assert_eq!(segments[5].pitch_offset_cents, 100.0);
    assert_eq!(segments[5].formant_offset_cents, 10.0);
    assert_eq!(segments[5].anchors.len(), 1);
    assert_eq!(segments[5].anchors[0].position_seconds, 8.5);
    assert_eq!(segments[5].anchors[0].pitch_cents, 25.0);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "source untouched");

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (2.0, 3.0), (4.0, 5.0), (10.0, 11.0), (20.0, 21.0)]);
    assert_eq!(fixture.document().regions[0].audio_note_segments.len(), 5, "selected duplicate must undo in one step");

    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(audio, region_id, &[(9.0, 9.0), (10.0, 10.0)]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .duplicate_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(f64::NAN, 6.0)])
            .contains("audio_note_selected_segments_duplicate_rejected")
    );
}
