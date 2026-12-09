use hirari_core_bridge::HirariCore;

mod support {
    include!("recording_support.rs");
}
use support::*;

#[test]
fn export_waits_for_recording_and_cancelled_count_in() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new_offline().unwrap();
    let output = std::env::temp_dir().join(format!(
        "hirari-recording-export-{}.wav",
        std::process::id()
    ));
    let path = output.to_str().unwrap();

    core.start_recording_capture_with_count_in(48_000.0, 2, 128, 256, 256)
        .unwrap();
    assert!(core.recording_preview_active());
    assert!(!core.start_render_async_to(path));
    assert!(core.stop_recording_preview().is_err());
    assert!(!core.recording_preview_active());
    assert!(core.append_recording_preview(&[0.5; 1024]).is_err());
    assert_eq!(core.recording_lifecycle_label(), "Idle");

    assert!(core
        .start_recording_capture_with_punch(48_000.0, 2, 128, 0, 512, 256)
        .is_err());
    assert!(!core.recording_preview_active());
    core.start_recording_capture(48_000.0, 2, 128, 0).unwrap();
    core.append_recording_preview(&[0.25, -0.25]).unwrap();
    assert!(!core.bounce_project_range(path, 2, 0, 512));
    assert!(core
        .queue_audio_export(&output, 2, Some(0..512), 0.0)
        .unwrap_err()
        .to_string()
        .contains("Finish recording"));
    assert!(!output.exists());
    core.append_recording_preview(&[0.5, -0.5]).unwrap();
    let captured = core.stop_recording_preview().unwrap();
    assert_eq!(captured.samples, [0.25, -0.25, 0.5, -0.5]);
    assert!(core.bounce_project_range(path, 2, 0, 512));
    assert!(core.validate_render_output(path, false));
    remove_test_file(output);
}

#[test]
fn recording_capture_publishes_and_bounces_through_public_api() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().expect("core must initialize");
    let token = format!(
        "hirari-record-render-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock must be valid")
            .as_nanos()
    );
    let render_path = std::env::temp_dir().join(format!("{token}.wav"));

    core.arm_recording_capture(48_000.0, 2, 128)
        .expect("recording capture must arm");
    assert_eq!(core.recording_lifecycle_label(), "Armed");
    core.start_recording_capture(48_000.0, 2, 128, 0)
        .expect("recording capture must start");
    core.append_recording_preview(&[0.25, -0.25, 0.1, -0.1])
        .expect("audio block must be accepted");
    let track_id = core.add_track(0);
    let frames = core
        .commit_recording_capture_to_track(track_id, None)
        .expect("recording take must publish");
    assert!(frames > 0);
    assert_eq!(core.recording_lifecycle_label(), "Committed");

    let layout = core.get_project_layout_json();
    assert!(layout.contains("regions"));
    assert!(core.bounce_project(render_path.to_str().unwrap(), 0));

    let bytes = std::fs::read(&render_path).expect("bounce output must exist");
    assert!(bytes.len() >= 44);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let _ = std::fs::remove_file(render_path);
}

#[test]
fn recording_lifecycle_rejects_duplicate_start_stop_and_invalid_channels() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().expect("core must initialize");

    assert!(core.start_recording_capture(48_000.0, 0, 128, 0).is_err());
    core.start_recording_capture(48_000.0, 1, 128, 0)
        .expect("first recording must start");
    assert!(core.start_recording_capture(48_000.0, 1, 128, 0).is_err());
    core.append_recording_preview(&[0.2, 0.1])
        .expect("mono audio block must be accepted");
    core.stop_recording_preview()
        .expect("first stop must finalize the capture");
    assert!(core.stop_recording_preview().is_err());
}

#[test]
fn native_input_polling_never_reports_success_without_a_real_device() {
    let _guard = native_engine_test_guard();
    let core = hirari_core_bridge::HirariCore::new().expect("core must initialize");
    if !core.is_silent_audio_fallback() {
        return;
    }
    core.start_recording_capture(48_000.0, 2, 1024, 0)
        .expect("recording session should start before device polling");
    // With no real input device the poller must never report a captured
    // block: it can surface a driver error or keep returning Ok(false).
    let mut captured = false;
    for _ in 0..100 {
        match core.poll_recording_capture() {
            Ok(true) => {
                captured = true;
                break;
            }
            Ok(false) => std::thread::sleep(std::time::Duration::from_millis(10)),
            Err(error) => {
                assert!(error.to_string().contains("audio input"));
                break;
            }
        }
    }
    assert!(
        !captured,
        "silent fallback must not report a captured input block"
    );
    let _ = core.stop_recording_preview();
}

#[test]
fn audio_input_health_snapshot_matches_driver_boundary() {
    let _guard = native_engine_test_guard();
    let core = hirari_core_bridge::HirariCore::new().expect("core must initialize");
    let (ready, silent, dropped) = core.audio_input_health();
    assert_eq!(silent, core.is_silent_audio_fallback());
    assert_eq!(ready, core.is_audio_device_ready());
    assert!(dropped < u64::MAX);
    if silent {
        assert!(!ready);
    }
}

#[test]
fn multichannel_streaming_capture_persists_disk_spool_before_commit() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 1_024));
    core.start_recording_capture(48_000.0, 4, 512, 0)
        .expect("four-channel capture must start");
    let generation_before_reconfigure = core.audio_config_generation();
    assert!(!core.apply_audio_config(96_000, 512));
    assert!(core.recording_preview_active());
    assert_eq!(
        core.audio_config_generation(),
        generation_before_reconfigure
    );

    for block in 0..16 {
        let audio = (0..(512 * 4))
            .map(|sample| {
                let channel = sample % 4;
                let frame = sample / 4;
                0.05 * (1.0 + channel as f32) * if (frame + block) % 2 == 0 { 1.0 } else { -1.0 }
            })
            .collect::<Vec<_>>();
        core.append_recording_preview(&audio)
            .expect("streaming block must be accepted");
    }

    core.stop_recording_preview()
        .expect("multichannel capture must stop");
    assert!(core.apply_audio_config(96_000, 512));
    assert!(core.audio_config_generation() > generation_before_reconfigure);
    assert_eq!(core.recording_lifecycle_label(), "Stopped");
    let spool = core
        .recording_capture_spool_path()
        .expect("stopped capture must expose a disk spool");
    assert!(std::fs::metadata(&spool).unwrap().len() > 44);

    // Stopping finalizes the disk take; commit is intentionally a separate
    // operation for active captures and must not be double-invoked here.
    assert_eq!(core.recording_lifecycle_label(), "Stopped");
    remove_test_file(spool);
}

#[test]
fn crash_recovered_recording_can_be_imported_as_a_region() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().expect("core must initialize");
    let source = std::env::temp_dir().join(format!(
        "hirari-capture-recovery-{}-{}.wav.part",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock must be valid")
            .as_nanos()
    ));
    let directory = source.with_extension("project-test");
    std::fs::create_dir(&directory).unwrap();
    let project = directory.join("Recovered.hirari");
    let project_path = project.to_str().unwrap();
    let capture = (0..4096)
        .map(|frame| 0.35 * (frame as f32 * 0.05).sin())
        .collect::<Vec<_>>();
    hirari_core_bridge::export::write_wav_pcm16(&source, &capture, 48_000, 1)
        .expect("recovery source must be a valid WAV");
    let track_id = core.add_track(0);
    let prepared = HirariCore::prepare_recording_recovery_for_project(
        source.to_str().unwrap(),
        Some(project_path),
    )
    .expect("recovery should prepare the audio in project storage");
    assert_eq!(
        core.import_prepared_recording(prepared, track_id).unwrap(),
        4096
    );
    let media = directory.join("Audio Recordings");
    assert_eq!(std::fs::read_dir(&media).unwrap().count(), 1);
    core.save_project_v2(project_path, "Recovered", 120.0)
        .unwrap();

    assert!(
        source.is_file(),
        "recovery must leave the original spool in place"
    );
    remove_test_file(source);
    core.new_project();
    core.load_project_v2(project_path).unwrap();
    let render = directory.join("Recovered mix.wav");
    assert!(core.bounce_project(render.to_str().unwrap(), 0));
    let rendered = std::fs::read(render).unwrap();
    let peak = pcm16_samples(&rendered)
        .into_iter()
        .map(i16::unsigned_abs)
        .max();
    assert!(
        peak.is_some_and(|value| value > 2000),
        "restored take must be audible"
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn rejected_recording_import_preserves_the_original_capture() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().unwrap();
    core.start_recording_capture(48_000.0, 1, 128, 0).unwrap();
    core.append_recording_preview(&[0.25, -0.25]).unwrap();
    assert!(core
        .commit_recording_capture_to_track(u32::MAX, None)
        .is_err());
    let spool = core.recording_capture_spool_path().unwrap();
    assert!(std::path::Path::new(&spool).is_file());
    assert_eq!(core.recording_lifecycle_label(), "Stopped");
    remove_test_file(spool);
}

#[test]
fn takes_stay_on_disk_when_they_leave_the_take_list() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().unwrap();
    let track = core.add_track(0);
    let mut paths = Vec::new();
    for index in 0..17 {
        core.start_recording_capture(48_000.0, 1, 128, index * 128)
            .unwrap();
        core.append_recording_preview(&[0.25, -0.25]).unwrap();
        if index == 0 {
            core.commit_recording_capture_to_track(track, None).unwrap();
        } else {
            core.stop_recording_preview().unwrap();
        }
        paths.push(core.recording_capture_spool_path().unwrap());
    }

    assert_eq!(core.recording_take_count(), 16);
    assert!(std::path::Path::new(&paths[0]).is_file());
    for path in paths {
        remove_test_file(path);
    }
}

#[test]
fn recording_keeps_multiple_disk_takes_and_switches_active_take() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 1024));

    core.start_recording_capture(48_000.0, 2, 256, 0)
        .expect("first take must start");
    core.append_recording_preview(&vec![0.15; 128])
        .expect("first take must accept audio");
    core.stop_recording_preview().expect("first take must stop");
    let first_spool = core
        .recording_capture_spool_path()
        .expect("first take must have a disk spool");

    core.start_recording_capture(48_000.0, 2, 256, 0)
        .expect("second take must start");
    core.append_recording_preview(&vec![-0.35; 128])
        .expect("second take must accept audio");
    core.stop_recording_preview()
        .expect("second take must stop");
    let second_spool = core
        .recording_capture_spool_path()
        .expect("second take must have a disk spool");

    assert_eq!(core.recording_take_count(), 2);
    assert_eq!(core.active_recording_take(), 1);
    assert_ne!(first_spool, second_spool);
    let second_waveform = core.recording_capture_waveform(1);
    assert_eq!(second_waveform.len(), 1);
    assert!((second_waveform[0] - 0.35).abs() < 0.01);

    assert!(core.select_recording_take(0));
    assert_eq!(core.active_recording_take(), 0);
    let first_waveform = core.recording_capture_waveform(1);
    assert_eq!(first_waveform.len(), 1);
    assert!((first_waveform[0] - 0.15).abs() < 0.01);
    assert!(!core.select_recording_take(2));

    let _ = std::fs::remove_file(first_spool);
    let _ = std::fs::remove_file(second_spool);
}

#[test]
fn async_recording_keeps_raw_audio_when_a_target_is_removed() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().unwrap();
    assert!(core.apply_audio_config(48_000, 256));
    let first = core.add_audio_track();
    let second = core.add_audio_track();
    core.start_recording_capture(48_000.0, 2, 16, 0).unwrap();
    core.append_recording_preview(&[0.2, -0.3].repeat(512))
        .unwrap();
    let directory = std::env::temp_dir().join(format!("hirari-stale-take-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let batch = core
        .queue_recording_batch(
            vec![(first, vec![0]), (second, vec![1])],
            Some(directory.join("Test.hirari").to_str().unwrap().to_owned()),
        )
        .unwrap();
    assert!(core.remove_track(second));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let error = loop {
        if let Some(result) = core.poll_recording_batch(&batch) {
            break result.unwrap_err();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "recording batch did not complete"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    assert!(error.to_string().contains("removed or replaced"));
    let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json()).unwrap();
    let track = layout
        .as_array()
        .unwrap()
        .iter()
        .find(|track| track["id"] == first)
        .unwrap();
    assert!(track["regions"].as_array().unwrap().is_empty());
    assert_eq!(
        std::fs::read_dir(directory.join("Audio Recordings"))
            .unwrap()
            .count(),
        0
    );
    let original = core.recording_capture_spool_path().unwrap();
    assert!(std::path::Path::new(&original).is_file());
    remove_test_file(original);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn async_cycle_recording_places_passes_as_one_undo_step() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().unwrap();
    assert!(core.apply_audio_config(48_000, 256));
    let track = core.add_audio_track();
    core.start_recording_capture(48_000.0, 1, 32, 0).unwrap();
    assert!(core.set_recording_capture_cycle_range(Some((256, 512))));
    core.append_recording_preview(&[0.2; 768]).unwrap();
    let batch = core
        .queue_recording_batch(vec![(track, vec![0])], None)
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(result) = core.poll_recording_batch(&batch) {
            assert_eq!(result.unwrap(), 768);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "cycle placement timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let comping: serde_json::Value = serde_json::from_str(&core.comping_snapshot_json()).unwrap();
    let takes = comping["takes"].as_array().unwrap();
    assert_eq!(takes.len(), 2);
    assert_eq!(takes[0]["start_sample"], 0);
    assert_eq!(takes[0]["end_sample"], 512);
    assert_eq!(takes[1]["start_sample"], 256);
    assert_eq!(takes[1]["end_sample"], 512);
    assert_ne!(
        takes[0]["regions"][0]["region_id"],
        takes[1]["regions"][0]["region_id"]
    );
    core.undo();
    let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json()).unwrap();
    let track = layout
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == track)
        .unwrap();
    assert!(track["regions"].as_array().unwrap().is_empty());
    let comping: serde_json::Value = serde_json::from_str(&core.comping_snapshot_json()).unwrap();
    assert!(comping["takes"].as_array().unwrap().is_empty());
}

fn comping_snapshot(core: &HirariCore) -> serde_json::Value {
    serde_json::from_str(&core.comping_snapshot_json()).unwrap()
}

/// `(take_id, start, len, crossfade)` per current comp segment, in order.
fn comp_tuples(comping: &serde_json::Value) -> Vec<(u64, u64, u64, u64)> {
    comping["current_comp"]
        .as_array()
        .unwrap()
        .iter()
        .map(|segment| {
            (
                segment["take_id"].as_u64().unwrap(),
                segment["start"].as_u64().unwrap(),
                segment["len"].as_u64().unwrap(),
                segment["crossfade_samples"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn layout_track_regions(core: &HirariCore, track_id: u32) -> Vec<serde_json::Value> {
    let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json()).unwrap();
    layout
        .as_array()
        .unwrap()
        .iter()
        .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))
        .and_then(|track| track["regions"].as_array())
        .cloned()
        .unwrap_or_default()
}

#[test]
fn cycle_recording_auto_comp_picks_louder_pass_per_half_and_undoes_together() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().unwrap();
    assert!(core.apply_audio_config(48_000, 256));
    let track = core.add_audio_track();
    core.start_recording_capture(48_000.0, 1, 32, 0).unwrap();
    assert!(core.set_recording_capture_cycle_range(Some((0, 8192))));
    // Pass 1 is loud (+0.4) in the first half and silent in the second;
    // pass 2 is the inverse (its loud half is -0.4 so flatten output can
    // tell the passes apart). Halves align with the 4096-frame scoring
    // windows used at finalize.
    let mut audio = vec![0.4f32; 4096];
    audio.extend([0.0f32; 4096]);
    audio.extend([0.0f32; 4096]);
    audio.extend([-0.4f32; 4096]);
    core.append_recording_preview(&audio).unwrap();
    let batch = core
        .queue_recording_batch(vec![(track, vec![0])], None)
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(result) = core.poll_recording_batch(&batch) {
            assert_eq!(result.unwrap(), 16384);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "cycle placement timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    let comping = comping_snapshot(&core);
    let takes = comping["takes"].as_array().unwrap();
    assert_eq!(takes.len(), 2);
    let (first_take, second_take) = (
        takes[0]["id"].as_u64().unwrap(),
        takes[1]["id"].as_u64().unwrap(),
    );
    assert_eq!(takes[0]["start_sample"], 0);
    assert_eq!(takes[0]["end_sample"], 8192);
    assert_eq!(takes[1]["start_sample"], 0);
    assert_eq!(takes[1]["end_sample"], 8192);
    // RMS scoring picks pass 1's loud first half and pass 2's loud second
    // half, coalesced into exactly two segments.
    assert_eq!(
        comp_tuples(&comping),
        vec![(first_take, 0, 4096, 0), (second_take, 4096, 4096, 0),]
    );

    let pass_regions = layout_track_regions(&core, track);
    assert_eq!(pass_regions.len(), 2);
    let pass_region_ids: Vec<u64> = pass_regions
        .iter()
        .map(|region| region["id"].as_u64().unwrap())
        .collect();

    // Flattened audio must follow the auto-comp picks.
    assert_eq!(core.flatten_comp_to_region(0, None), Some(8192));
    let regions = layout_track_regions(&core, track);
    assert_eq!(regions.len(), 3, "flatten must add exactly one region");
    let flattened = regions
        .iter()
        .find(|region| !pass_region_ids.contains(&region["id"].as_u64().unwrap()))
        .expect("flattened region must be present");
    assert_eq!(flattened["start"], 0);
    assert_eq!(flattened["len"], 8192);
    let flattened_id = flattened["id"].as_u64().unwrap() as u32;
    for (frame, expected) in [(0u64, 0.4f32), (4095, 0.4), (4096, -0.4), (8191, -0.4)] {
        let response = core.ara2_read_region_audio_json(track, flattened_id, frame, 1, 1);
        let value: serde_json::Value = serde_json::from_str(&response).unwrap();
        let sample = value["samples"][0].as_f64().unwrap_or(f64::NAN) as f32;
        assert!(
            (sample - expected).abs() < 0.01,
            "frame {frame} must render {expected}, got {sample} ({response})"
        );
    }

    // Undo #1 removes only the flattened region (its own transaction);
    // undo #2 removes the recording — both pass regions, both takes, and
    // the auto-comp segments together, because finalize registered them
    // in one native transaction with one comping-history entry.
    core.undo();
    assert_eq!(layout_track_regions(&core, track).len(), 2);
    assert_eq!(
        comping_snapshot(&core)["takes"].as_array().unwrap().len(),
        2
    );

    core.undo();
    assert!(layout_track_regions(&core, track).is_empty());
    let comping = comping_snapshot(&core);
    assert!(comping["takes"].as_array().unwrap().is_empty());
    assert!(comping["current_comp"].as_array().unwrap().is_empty());
}

#[test]
fn silent_cycle_auto_comp_tie_keeps_last_take_in_cycle_range() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().unwrap();
    assert!(core.apply_audio_config(48_000, 256));
    let track = core.add_audio_track();
    core.start_recording_capture(48_000.0, 1, 32, 0).unwrap();
    assert!(core.set_recording_capture_cycle_range(Some((256, 512))));
    core.append_recording_preview(&[0.0; 768]).unwrap();
    let batch = core
        .queue_recording_batch(vec![(track, vec![0])], None)
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(result) = core.poll_recording_batch(&batch) {
            assert_eq!(result.unwrap(), 768);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "cycle placement timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let comping = comping_snapshot(&core);
    let takes = comping["takes"].as_array().unwrap();
    assert_eq!(takes.len(), 2);
    let (first_take, second_take) = (
        takes[0]["id"].as_u64().unwrap(),
        takes[1]["id"].as_u64().unwrap(),
    );
    // All-zero scores tie everywhere. The pre-cycle pickup window is only
    // covered by pass 1; inside the cycle range the pass-ordered tie
    // resolves to the last pass, matching legacy last-take selection.
    assert_eq!(
        comp_tuples(&comping),
        vec![(first_take, 0, 256, 0), (second_take, 256, 256, 0)]
    );

    core.undo();
    assert!(layout_track_regions(&core, track).is_empty());
    let comping = comping_snapshot(&core);
    assert!(comping["takes"].as_array().unwrap().is_empty());
    assert!(comping["current_comp"].as_array().unwrap().is_empty());
}

#[test]
fn single_pass_recording_keeps_legacy_one_segment_comp() {
    let _guard = native_engine_test_guard();
    let core = HirariCore::new().unwrap();
    assert!(core.apply_audio_config(48_000, 256));
    let track = core.add_audio_track();
    core.start_recording_capture(48_000.0, 1, 32, 0).unwrap();
    core.append_recording_preview(&[0.3; 512]).unwrap();
    let batch = core
        .queue_recording_batch(vec![(track, vec![0])], None)
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(result) = core.poll_recording_batch(&batch) {
            assert_eq!(result.unwrap(), 512);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "single-pass placement timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let comping = comping_snapshot(&core);
    let takes = comping["takes"].as_array().unwrap();
    assert_eq!(takes.len(), 1);
    let take_id = takes[0]["id"].as_u64().unwrap();
    assert_eq!(takes[0]["start_sample"], 0);
    assert_eq!(takes[0]["end_sample"], 512);
    // No cycle, no scoring, no comp lane change: exactly the legacy
    // single segment over the only pass.
    assert_eq!(comp_tuples(&comping), vec![(take_id, 0, 512, 0)]);

    core.undo();
    assert!(layout_track_regions(&core, track).is_empty());
    let comping = comping_snapshot(&core);
    assert!(comping["takes"].as_array().unwrap().is_empty());
    assert!(comping["current_comp"].as_array().unwrap().is_empty());
}

#[test]
fn finalized_take_remains_recoverable_until_an_explicit_save() {
    let _guard = native_engine_test_guard();
    let directory =
        std::env::temp_dir().join(format!("hirari-finalized-recovery-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let project = directory.join("Recovered.hirari");
    let project_path = project.to_str().unwrap();

    let original = HirariCore::new().unwrap();
    assert!(original.apply_audio_config(48_000, 256));
    original
        .start_recording_capture(48_000.0, 1, 128, 0)
        .unwrap();
    original.append_recording_preview(&[0.4; 256]).unwrap();
    original.stop_recording_preview().unwrap();
    let raw = std::path::PathBuf::from(original.recording_capture_spool_path().unwrap());
    drop(original);

    let available = || HirariCore::find_recording_recovery_candidates().contains(&raw);
    assert!(available(), "finalized WAV must be visible after restart");
    let prepared = HirariCore::prepare_recording_recovery_for_project(
        raw.to_str().unwrap(),
        Some(project_path),
    )
    .unwrap();
    assert!(
        !available(),
        "another session must not recover an in-flight take"
    );
    drop(prepared);
    assert!(available(), "a dropped preparation must release its lease");

    let reopened = HirariCore::new().unwrap();
    let track = reopened.add_audio_track();
    let prepared = HirariCore::prepare_recording_recovery_for_project(
        raw.to_str().unwrap(),
        Some(project_path),
    )
    .unwrap();
    assert_eq!(
        reopened.import_prepared_recording(prepared, track).unwrap(),
        256
    );
    assert!(reopened.save_project_autosave(directory.join("Autosave.hirari").to_str().unwrap()));
    drop(reopened);
    assert!(
        available(),
        "a rotating autosave must not retire the original"
    );

    let reopened = HirariCore::new().unwrap();
    let track = reopened.add_audio_track();
    let prepared = HirariCore::prepare_recording_recovery_for_project(
        raw.to_str().unwrap(),
        Some(project_path),
    )
    .unwrap();
    assert_eq!(
        reopened.import_prepared_recording(prepared, track).unwrap(),
        256
    );
    assert!(reopened.save_project(project_path));
    drop(reopened);
    assert!(
        !available(),
        "an explicit save must retire the take from recovery"
    );
    assert!(
        raw.is_file(),
        "saving must not delete the original recording"
    );
    remove_test_file(raw.with_extension("wav.saved"));
    remove_test_file(raw.with_extension("wav.lease"));
    remove_test_file(raw);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn recording_process_exit_leaves_unplaced_finalized_media_discoverable() {
    const CHILD_PATH: &str = "HIRARI_TEST_RECORDING_EXIT_PATH";
    if let Some(handoff_path) = std::env::var_os(CHILD_PATH) {
        let child = HirariCore::new_offline().unwrap();
        assert!(child.apply_audio_config(48_000, 256));
        let track = child.add_audio_track();
        child.start_recording_capture(48_000.0, 1, 128, 0).unwrap();
        child.append_recording_preview(&[0.3; 512]).unwrap();
        let batch = child
            .queue_recording_batch(vec![(track, vec![0])], None)
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(raw) = child.recording_capture_spool_path() {
                let path = std::path::Path::new(&raw);
                if path.extension().is_some_and(|extension| extension == "wav") && path.is_file() {
                    assert!(!HirariCore::find_recording_recovery_candidates()
                        .contains(&path.to_path_buf()));
                    std::fs::write(&handoff_path, raw).unwrap();
                    // Stop the process with the finalized source leased and the
                    // placement handle still live. Drop handlers do not run.
                    std::hint::black_box(&batch);
                    std::process::exit(71);
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "recording did not finalize"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    let _guard = native_engine_test_guard();
    let handoff =
        std::env::temp_dir().join(format!("hirari-recording-exit-{}", std::process::id()));
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "recording_process_exit_leaves_unplaced_finalized_media_discoverable",
        ])
        .env(CHILD_PATH, &handoff)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(71),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let raw = std::path::PathBuf::from(std::fs::read_to_string(&handoff).unwrap());
    assert!(HirariCore::find_recording_recovery_candidates().contains(&raw));
    let core = HirariCore::new_offline().unwrap();
    let track = core.add_audio_track();
    let frames = core
        .recover_recording_spool_to_track(raw.to_str().unwrap(), track)
        .unwrap();
    assert_eq!(frames, 512);
    drop(core);
    remove_test_file(&handoff);
    remove_test_file(raw.with_extension("wav.lease"));
    remove_test_file(raw);
}
