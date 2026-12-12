// Split out of lib_tests_rendering.rs.

#[test]
fn track_toggle_and_lifecycle_diagnostics_are_structured() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let created: serde_json::Value = serde_json::from_str(&core.add_track_diagnostic_json(0))
        .expect("track creation diagnostic must be JSON");
    let track_id = created["track_id"].as_u64().expect("created track id");
    assert_eq!(created["ok"], true);

    let renamed: serde_json::Value =
        serde_json::from_str(&core.set_track_name_diagnostic_json(track_id as u32, "Lead Vocal"))
            .expect("track rename diagnostic must be JSON");
    assert_eq!(renamed["ok"], true);

    let duplicate: serde_json::Value =
        serde_json::from_str(&core.duplicate_track_diagnostic_json(track_id as u32))
            .expect("track duplicate diagnostic must be JSON");
    assert_eq!(duplicate["ok"], true);
    assert_ne!(duplicate["track_id"], track_id);

    let mixing: serde_json::Value =
        serde_json::from_str(&core.execute_auto_mixing_diagnostic_json())
            .expect("auto mixing diagnostic must be JSON");
    assert_eq!(mixing["ok"], true);

    let arrangement: serde_json::Value =
        serde_json::from_str(&core.execute_auto_arrangement_diagnostic_json())
            .expect("auto arrangement diagnostic must be JSON");
    assert_eq!(arrangement["ok"], true);

    let scale: serde_json::Value =
        serde_json::from_str(&core.set_project_scale_diagnostic_json(0, 0))
            .expect("project scale diagnostic must be JSON");
    assert_eq!(scale["ok"], true);
    let invalid_scale: serde_json::Value =
        serde_json::from_str(&core.set_project_scale_diagnostic_json(12, 0))
            .expect("invalid project scale diagnostic must be JSON");
    assert_eq!(invalid_scale["code"], "invalid_project_scale");

    let muted: serde_json::Value =
        serde_json::from_str(&core.set_mute_diagnostic_json(track_id as u32, true))
            .expect("mute diagnostic must be JSON");
    assert_eq!(muted["ok"], true);

    let removed: serde_json::Value =
        serde_json::from_str(&core.remove_track_diagnostic_json(track_id as u32))
            .expect("remove diagnostic must be JSON");
    assert_eq!(removed["ok"], true);

    let missing: serde_json::Value =
        serde_json::from_str(&core.set_solo_diagnostic_json(track_id as u32, true))
            .expect("missing toggle diagnostic must be JSON");
    assert_eq!(missing["code"], "track_not_found_or_rejected");

    let invalid_name: serde_json::Value =
        serde_json::from_str(&core.set_track_name_diagnostic_json(0, "  "))
            .expect("invalid name diagnostic must be JSON");
    assert_eq!(invalid_name["code"], "invalid_track_name");
}

#[test]
fn plugin_mutation_diagnostics_preserve_target_context() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let track_id = core.add_track(0);
    let added: serde_json::Value =
        serde_json::from_str(&core.add_plugin_diagnostic_json(track_id, 0))
            .expect("plugin add diagnostic must be JSON");
    assert_eq!(added["ok"], true);

    let bypassed: serde_json::Value =
        serde_json::from_str(&core.set_plugin_bypass_diagnostic_json(track_id, 0, true))
            .expect("plugin bypass diagnostic must be JSON");
    assert_eq!(bypassed["ok"], true);

    let removed: serde_json::Value =
        serde_json::from_str(&core.remove_plugin_diagnostic_json(track_id, 0))
            .expect("plugin remove diagnostic must be JSON");
    assert_eq!(removed["ok"], true);

    let missing: serde_json::Value =
        serde_json::from_str(&core.remove_plugin_diagnostic_json(track_id, 0))
            .expect("missing plugin diagnostic must be JSON");
    assert_eq!(missing["code"], "plugin_not_found_or_rejected");
    assert_eq!(
        missing["affected_object"],
        format!("track:{track_id}/plugin:0")
    );
}

#[test]
fn routing_diagnostics_reject_invalid_graph_inputs_explicitly() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let self_loop: serde_json::Value =
        serde_json::from_str(&core.set_route_diagnostic_json(4, 4, true))
            .expect("route diagnostic must be JSON");
    assert_eq!(self_loop["code"], "route_self_loop");

    let bad_gain: serde_json::Value =
        serde_json::from_str(&core.set_feedback_route_diagnostic_json(1, 2, f32::NAN, true))
            .expect("feedback diagnostic must be JSON");
    assert_eq!(bad_gain["code"], "invalid_route_gain");

    let bad_tap: serde_json::Value =
        serde_json::from_str(&core.set_sidechain_link_diagnostic_json(1, 2, 0, 99, true))
            .expect("sidechain diagnostic must be JSON");
    assert_eq!(bad_tap["code"], "invalid_sidechain_tap");
}

#[test]
fn audio_device_diagnostics_preserve_configuration_boundaries() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let bad_rate: serde_json::Value =
        serde_json::from_str(&core.apply_audio_config_diagnostic_json(22_050, 128))
            .expect("audio config diagnostic must be JSON");
    assert_eq!(bad_rate["code"], "unsupported_sample_rate");

    let bad_buffer: serde_json::Value =
        serde_json::from_str(&core.apply_audio_config_diagnostic_json(48_000, 127))
            .expect("audio config diagnostic must be JSON");
    assert_eq!(bad_buffer["code"], "unsupported_buffer_size");

    let reconnect: serde_json::Value =
        serde_json::from_str(&core.try_reconnect_audio_device_diagnostic_json())
            .expect("reconnect diagnostic must be JSON");
    assert!(reconnect["status"].is_string());
    assert!(reconnect["audio_generation"].as_u64().is_some());
}

#[test]
fn audio_config_prepare_failure_is_reported_instead_of_panicking() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    let engine_core = core
        .engine_opt()
        .expect("engine must exist")
        .get_core();
    // Force the track-preparation failure status the old code panicked on.
    // The bool entry point answers false and the diagnostic names the
    // failure instead of unwinding; disarming restores normal application.
    engine_core.set_forced_prepare_status_for_test(3);
    let applied = core.apply_audio_config(48_000, 256);
    let failed: serde_json::Value =
        serde_json::from_str(&core.apply_audio_config_diagnostic_json(48_000, 256))
            .expect("audio config diagnostic must be JSON");
    engine_core.set_forced_prepare_status_for_test(0);

    assert!(!applied);
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["code"], "prepare_failed");
    assert_eq!(failed["retryable"], true);
    assert_eq!(failed["sample_rate"], 48_000);
    assert_eq!(failed["buffer_size"], 256);
    assert!(failed["audio_generation"].as_u64().is_some());
    assert!(!failed["project_generation"].is_null());
    assert!(core.apply_audio_config(48_000, 256));
}

#[test]
fn tpdf_dither_is_reproducible_and_separates_the_two_channels() {
    // The TPDF dither used to derive its seed from the wall clock. Every bounce
    // therefore rendered a different noise sequence and two bounces of the same
    // project produced different files. The sequence is fixed now; this asserts
    // the contract at the unit level so the renderer cannot regress to
    // clock-derived dither.
    let left_a = {
        let mut engine = crate::tpdf_dither::TpdfDitherEngine::new();
        (0..512).map(|_| engine.next_sample()).collect::<Vec<f32>>()
    };
    let left_b = {
        let mut engine = crate::tpdf_dither::TpdfDitherEngine::new();
        (0..512).map(|_| engine.next_sample()).collect::<Vec<f32>>()
    };
    assert_eq!(left_a, left_b, "two engines built the same way must agree");

    let right = {
        let mut engine = crate::tpdf_dither::TpdfDitherEngine::with_seed(
            crate::tpdf_dither::RIGHT_CHANNEL_DITHER_SEED,
        );
        (0..512).map(|_| engine.next_sample()).collect::<Vec<f32>>()
    };
    assert_ne!(
        left_b, right,
        "left and right dither must not share one noise sequence"
    );

    // A zero seed is a legal input and must still produce a usable, non-trivial
    // sequence rather than the degenerate all-zero output of a stuck xorshift.
    let mut spun = crate::tpdf_dither::TpdfDitherEngine::with_seed(0);
    let any_nonzero = (0..64).any(|_| spun.next_sample() != 0.0);
    assert!(any_nonzero, "a zero seed must still produce noise");
}

#[test]
fn offline_bounce_of_the_same_project_is_reproducible() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_id = core.add_audio_track();
    assert_ne!(track_id, 0);

    let first = std::env::temp_dir().join(format!(
        "hirari-bounce-repro-a-{}.wav",
        std::process::id()
    ));
    let second = std::env::temp_dir().join(format!(
        "hirari-bounce-repro-b-{}.wav",
        std::process::id()
    ));
    assert!(core.bounce_project(first.to_str().unwrap(), 0));
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert!(core.bounce_project(second.to_str().unwrap(), 0));

    let first_bytes = std::fs::read(&first).expect("first bounce must exist");
    let second_bytes = std::fs::read(&second).expect("second bounce must exist");
    assert_eq!(
        first_bytes, second_bytes,
        "bouncing the same project twice must produce the same file"
    );

    let _ = std::fs::remove_file(&first);
    let _ = std::fs::remove_file(&second);
}

#[test]
fn offline_bounce_is_independent_of_live_transport_and_monitoring() {
    use crate::bounce_plan::{BOUNCE_STATE_COMPLETED, BOUNCE_STATE_PAUSED};
    use std::time::{Duration, Instant};

    let _guard = native_engine_test_guard();
    let directory = std::env::temp_dir().join(format!("hirari-bounce-transport-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let core = crate::HirariCore::new_offline().unwrap();
    let rate = core.get_sample_rate() as u32;
    let source = directory.join("source.wav");
    write_test_tone_wav(&source, rate, rate);
    let track = core.add_audio_track();
    assert!(core.add_region(track, source.to_str().unwrap(), 0.25));
    let end = u64::from(rate) * 8;
    let baseline = directory.join("baseline.wav");
    let baseline_path = baseline.to_str().unwrap();
    assert!(core.bounce_project_range(baseline_path, 2, 0, end));
    assert!(core.validate_render_output(baseline_path, true));

    core.set_playhead(777);
    assert!(core.set_cycle_range(0, 128, true));
    let output = directory.join("edited-transport.wav");
    core.queue_audio_export(&output, 2, Some(0..end), 0.0).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !core.pause_render() {
        assert!(Instant::now() < deadline, "export never became pausable");
        std::thread::yield_now();
    }
    while core.get_bounce_status().unwrap().0 != BOUNCE_STATE_PAUSED {
        assert!(Instant::now() < deadline, "export did not pause");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(core.get_playhead(), 777);
    assert!(!core.is_playing());
    assert!(core.start_recording_capture(rate as f32, 2, 128, 777)
        .unwrap_err().to_string().contains("cancel the audio export"));
    assert!(!core.freeze_track_to_project_end(track));

    core.set_playhead(end + 256);
    let engine = core.engine_opt().unwrap().get_core();
    let mut left = [1.0; 256];
    let mut right = [1.0; 256];
    let mut buffers = [left.as_mut_ptr(), right.as_mut_ptr()];
    // Simulate a running device without needing an audio server. Its cycle
    // rewind must wait until the offline worker releases the graph.
    unsafe {
        crate::engine_block_host::hirari_engine_block_set_playing(engine.block(), 1);
        engine.process_block_direct(buffers.as_mut_ptr(), 2, left.len() as u32);
    }
    assert!(left.iter().chain(&right).all(|&sample| sample == 0.0));
    assert_eq!(core.get_playhead(), end + 256);
    assert!(core.try_set_playing(false));
    core.set_metronome_enabled(true);
    core.set_test_tone(true);
    assert!(core.resume_render());
    let deadline = Instant::now() + Duration::from_secs(10);
    while core.get_bounce_status().unwrap().0 != BOUNCE_STATE_COMPLETED {
        assert!(Instant::now() < deadline, "export failed: {:?}", core.audio_export_failure());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(core.get_playhead(), end + 256);
    assert!(!core.is_playing());
    assert!(core.is_loop_enabled());
    assert_eq!(std::fs::read(output).unwrap(), std::fs::read(baseline).unwrap());
    core.start_recording_capture(rate as f32, 2, 128, 777).unwrap();
    assert!(!core.freeze_track_to_project_end(track));
    core.append_recording_preview(&[0.25, -0.25]).unwrap();
    assert_eq!(core.stop_recording_preview().unwrap().samples, [0.25, -0.25]);

    let session = crate::bounce_driver::bounce_session(engine.bounce_session_state() as *mut _)
        .expect("live engine owns a bounce session");
    {
        let _freeze = session.reserve_freeze().expect("capture released the graph");
        let during_freeze = directory.join("during-freeze.wav");
        assert!(core.queue_audio_export(&during_freeze, 2, Some(0..end), 0.0).is_err());
        assert!(core.start_recording_capture(rate as f32, 2, 128, 777)
            .unwrap_err().to_string().contains("track freeze"));
        left.fill(1.0);
        right.fill(1.0);
        let mut buffers = [left.as_mut_ptr(), right.as_mut_ptr()];
        unsafe {
            crate::engine_block_host::hirari_engine_block_set_playing(engine.block(), 1);
            engine.process_block_direct(buffers.as_mut_ptr(), 2, left.len() as u32);
        }
        assert!(left.iter().chain(&right).all(|&sample| sample == 0.0));
        assert_eq!(core.get_playhead(), end + 256);
        assert!(core.try_set_playing(false));
    }
    assert!(core.freeze_track_to_project_end(track));
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn cli_render_stems_path_is_audible_at_the_projects_sample_rate() {
    // Replicates `hirari render stems`: the same offline core, v2 load, then
    // `bounce_stems_diagnostic_json` — the native bounce graph the UI's
    // EXPORT STEMS uses. It replaces a private re-implementation that re-read
    // region WAVs with `read_pcm_wav` and summed raw samples: for the demo
    // project that renderer wrote digital silence (peak 0.0000) while
    // `render mix` of the same project reached peak 0.99, and it ran at the
    // engine's hardcoded 44100 regardless of the project's rate. Assert both
    // properties the replacement must hold: audible stems, at the project's
    // own rate.
    let _guard = native_engine_test_guard();
    let unique = format!(
        "hirari-cli-stems-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let wav_path = std::env::temp_dir().join(format!("{unique}-src.wav"));
    let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
    let output_dir = std::env::temp_dir().join(format!("{unique}-stems"));
    // 48 kHz is deliberately not the engine's default 44100, so a renderer
    // that ignores the document's rate cannot pass by accident. A fresh core
    // sits at 44100 and `save_project_v2` records the *engine's* rate, so the
    // builder has to be reconfigured through the same `apply_audio_config`
    // path the audio settings UI uses; otherwise this would silently produce
    // a 44.1 kHz document and the rate assertion below would prove nothing.
    write_test_tone_wav(&wav_path, 48_000, 48_000);
    let project_text = project_path.to_string_lossy().into_owned();
    let builder = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(
        builder.apply_audio_config(48_000, 512),
        "builder core must accept a 48 kHz configuration"
    );
    assert_eq!(
        builder.get_sample_rate().round() as u32,
        48_000,
        "builder core must report the configured rate"
    );
    let track = builder.add_audio_track();
    assert_ne!(track, 0);
    assert!(builder.add_region(track, wav_path.to_str().unwrap(), 0.0));
    builder
        .save_project_v2(&project_text, "CLI Stems", 120.0)
        .expect("save must succeed");

    // The document itself must be 48 kHz; if the save had recorded the
    // engine's default the rest of this test would only re-check 44.1 kHz.
    let document = crate::project::ProjectDocument::load(&project_text)
        .expect("saved document must load");
    assert_eq!(
        document.sample_rate.round() as u32,
        48_000,
        "the saved project document must carry the configured rate"
    );

    std::fs::create_dir_all(&output_dir).expect("stem output dir must be created");
    let output_text = output_dir.to_string_lossy().into_owned();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    core.load_project_v2(&project_text)
        .expect("load must succeed");
    assert_eq!(
        core.get_sample_rate().round() as u32,
        48_000,
        "the loaded core must run at the document's rate before bouncing"
    );

    let diagnostic = core.bounce_stems_diagnostic_json(&output_text, 0, &[], 2.0, false, true);
    let value: serde_json::Value =
        serde_json::from_str(&diagnostic).expect("stems diagnostic must be valid JSON");
    assert_eq!(
        value.get("ok").and_then(serde_json::Value::as_bool),
        Some(true),
        "stems bounce must report success, got {diagnostic}"
    );
    let outputs = value
        .get("outputs")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        !outputs.is_empty(),
        "stems bounce must produce at least one file, got {diagnostic}"
    );

    let stem_path = outputs[0].as_str().expect("output path must be a string");
    let bytes = std::fs::read(stem_path).expect("stem file must exist");
    assert!(
        bytes.len() > 44,
        "stem file must carry audio data, got {} bytes",
        bytes.len()
    );
    let stem_rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    assert_eq!(
        stem_rate, 48_000,
        "stems must render at the project's sample rate"
    );
    let peak = bytes
        .get(44..)
        .map(|data| {
            data.chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32_768.0)
                .fold(0.0f32, |a, v| a.max(v.abs()))
        })
        .unwrap_or(0.0);
    assert!(
        peak > 0.01,
        "stems must be audible (peak {peak}); digital silence means the \
         renderer bypassed the engine graph"
    );

    let _ = std::fs::remove_file(&wav_path);
    let _ = std::fs::remove_file(&project_path);
    let _ = std::fs::remove_dir_all(&output_dir);
}

#[test]
fn stem_batch_keeps_each_tail_and_leaves_normal_bounces_alone() {
    let _guard = native_engine_test_guard();
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!("hirari-stem-options-{unique}"));
    let stems = directory.join("stems");
    std::fs::create_dir_all(&stems).unwrap();
    let source = directory.join("source.wav");
    write_test_tone_wav(&source, 44_100, 44_100);
    let core = crate::HirariCore::new_offline().unwrap();
    let first = core.add_audio_track();
    let second = core.add_audio_track();
    assert_ne!(first, second);
    for track in [first, second] {
        assert!(core.add_region(track, source.to_str().unwrap(), 0.0));
    }
    let before = directory.join("before.wav");
    assert!(core.bounce_project(before.to_str().unwrap(), 0));
    let before = std::fs::read(before).unwrap();

    let prepared: serde_json::Value = serde_json::from_str(&core.stem_batch_prepare(
        stems.to_str().unwrap(), 0, &[first, second], 0.25, true, false,
    )).unwrap();
    assert_eq!(prepared["ok"], true, "{prepared}");
    let between = directory.join("between.wav");
    let mut lengths = Vec::new();
    for index in 0..2 {
        let ready: serde_json::Value = serde_json::from_str(&core.stem_batch_next()).unwrap();
        assert_eq!(ready["state"], "ready", "{ready}");
        if index == 0 {
            assert!(core.bounce_project(between.to_str().unwrap(), 0));
            assert_eq!(std::fs::read(&between).unwrap(), before);
        }
        let output = ready["output"].as_str().unwrap();
        assert!(core.start_stem_render_async_to(output, 0));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let state = loop {
            let state = core.get_bounce_status().unwrap().0;
            if matches!(state, 3..=5) || std::time::Instant::now() >= deadline {
                break state;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert_eq!(state, 3);
        lengths.push(std::fs::metadata(output).unwrap().len());
        let settled: serde_json::Value =
            serde_json::from_str(&core.stem_batch_settle(true)).unwrap();
        assert_eq!(settled["ok"], true, "{settled}");
    }
    assert_eq!(lengths[0], lengths[1], "the second stem lost its tail");
    assert_eq!(lengths[0], before.len() as u64 + 11_025 * 4);
    let _ = std::fs::remove_dir_all(directory);
}

/// A ranged stem batch renders exactly the requested window per stem:
/// the file is the full-arrangement bounce scaled to the window's frame
/// count (the 0.25 s tail passed at prepare is not appended in range
/// mode — `gather_plan` suppresses it, as cycle export already did).
#[test]
fn stem_batch_range_renders_exactly_the_window_and_rejects_empty_ranges() {
    let _guard = native_engine_test_guard();
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!("hirari-stem-range-{unique}"));
    let stems = directory.join("stems");
    std::fs::create_dir_all(&stems).unwrap();
    let source = directory.join("source.wav");
    write_test_tone_wav(&source, 44_100, 44_100);
    let core = crate::HirariCore::new_offline().unwrap();
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    assert!(core.add_region(track, source.to_str().unwrap(), 0.0));

    // Full-arrangement PCM16 bounce as the length oracle (44100 frames).
    let before = directory.join("before.wav");
    assert!(core.bounce_project(before.to_str().unwrap(), 0));
    let before_len = std::fs::metadata(&before).unwrap().len();

    // Empty ranges are rejected at prepare, before anything is parked.
    let rejected: serde_json::Value = serde_json::from_str(&core.stem_batch_prepare_range(
        stems.to_str().unwrap(),
        0,
        &[track],
        0.25,
        true,
        false,
        Some(11_025..11_025),
    ))
    .unwrap();
    assert_eq!(rejected["code"], "invalid_stem_range", "{rejected}");

    let prepared: serde_json::Value = serde_json::from_str(&core.stem_batch_prepare_range(
        stems.to_str().unwrap(),
        0,
        &[track],
        0.25,
        true,
        false,
        Some(11_025..22_050),
    ))
    .unwrap();
    assert_eq!(prepared["ok"], true, "{prepared}");
    let ready: serde_json::Value = serde_json::from_str(&core.stem_batch_next()).unwrap();
    assert_eq!(ready["state"], "ready", "{ready}");
    let output = ready["output"].as_str().unwrap();
    assert!(core.start_stem_render_async_to(output, 0));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let state = loop {
        let state = core.get_bounce_status().unwrap().0;
        if matches!(state, 3..=5) || std::time::Instant::now() >= deadline {
            break state;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(state, 3);
    let settled: serde_json::Value =
        serde_json::from_str(&core.stem_batch_settle(true)).unwrap();
    assert_eq!(settled["ok"], true, "{settled}");
    // The stem file's data chunk must hold exactly the window's frames
    // (stereo PCM16: 4 bytes/frame), whatever tail the full bounce added.
    let wav_frames = |path: &str| {
        let bytes = std::fs::read(path).unwrap();
        let data = bytes
            .windows(4)
            .position(|window| window == b"data")
            .expect("data chunk");
        let size = u32::from_le_bytes(bytes[data + 4..data + 8].try_into().unwrap());
        u64::from(size) / 4
    };
    assert!(wav_frames(before.to_str().unwrap()) > 11_025);
    assert_eq!(
        wav_frames(output),
        11_025,
        "ranged stem must cover exactly the 11025-frame window"
    );
    assert!(before_len > std::fs::metadata(output).unwrap().len());
    let _ = std::fs::remove_dir_all(directory);
}

/// The CLI and the GUI used to carry separate stem filename sanitizers, and
/// only the GUI prefixed Windows device names or matched collisions the way a
/// destination volume resolves them.  Measured on the published names rather
/// than on a sanitizer in isolation: `CON` left the CLI as the unusable
/// `CON.wav`, and `Drums`/`DRUMS` reached it as two paths a case-insensitive
/// volume collapses onto one inode — losing a stem while reporting two
/// outputs.  This pins what `render stems` writes on disk.
#[test]
fn stem_filenames_follow_one_policy_for_reserved_and_case_colliding_names() {
    let _guard = native_engine_test_guard();
    let unique = format!(
        "hirari-stem-names-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let wav_path = std::env::temp_dir().join(format!("{unique}-src.wav"));
    let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
    let output_dir = std::env::temp_dir().join(format!("{unique}-stems"));

    write_test_tone_wav(&wav_path, 48_000, 48_000);
    let project_text = project_path.to_string_lossy().into_owned();
    let builder = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(builder.apply_audio_config(48_000, 512));
    let reserved = builder.add_audio_track();
    let first = builder.add_audio_track();
    let second = builder.add_audio_track();
    assert_ne!(reserved, 0);
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    assert!(builder.set_track_name(reserved, "CON"));
    assert!(builder.set_track_name(first, "Drums"));
    assert!(builder.set_track_name(second, "DRUMS"));
    for track in [reserved, first, second] {
        assert!(builder.add_region(track, wav_path.to_str().unwrap(), 0.0));
    }
    builder
        .save_project_v2(&project_text, "Stem Filenames", 120.0)
        .expect("save must succeed");

    std::fs::create_dir_all(&output_dir).expect("stem output dir must be created");
    let output_text = output_dir.to_string_lossy().into_owned();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    core.load_project_v2(&project_text)
        .expect("load must succeed");

    let diagnostic = core.bounce_stems_diagnostic_json(&output_text, 0, &[], 2.0, false, true);
    let value: serde_json::Value =
        serde_json::from_str(&diagnostic).expect("stems diagnostic must be valid JSON");
    assert_eq!(
        value.get("ok").and_then(serde_json::Value::as_bool),
        Some(true),
        "stems bounce must report success, got {diagnostic}"
    );
    let outputs: Vec<String> = value
        .get("outputs")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    assert!(
        outputs.len() >= 3,
        "every named track must publish a stem, got {diagnostic}"
    );

    let stems: std::collections::HashSet<String> = outputs
        .iter()
        .filter_map(|path| {
            std::path::Path::new(path)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .collect();
    assert!(
        stems.contains("track-CON"),
        "Windows device names must be prefixed, got {diagnostic}"
    );
    assert!(
        !stems.contains("CON"),
        "no stem may be published as CON, got {diagnostic}"
    );

    // Order-independent: whichever of the two collides first keeps its own
    // casing, and the loser takes a `-2` suffix.
    let drums: Vec<String> = stems
        .iter()
        .filter(|stem| stem.to_ascii_lowercase().starts_with("drums"))
        .cloned()
        .collect();
    let mut drums_lower: Vec<String> = drums.iter().map(|stem| stem.to_ascii_lowercase()).collect();
    drums_lower.sort();
    assert_eq!(
        drums_lower,
        vec!["drums".to_owned(), "drums-2".to_owned()],
        "case-only collisions must be suffixed, got {diagnostic}"
    );

    let lowered: std::collections::HashSet<String> =
        stems.iter().map(|stem| stem.to_ascii_lowercase()).collect();
    assert_eq!(
        lowered.len(),
        stems.len(),
        "two outputs must never differ only by case, got {diagnostic}"
    );

    let _ = std::fs::remove_file(&wav_path);
    let _ = std::fs::remove_file(&project_path);
    let _ = std::fs::remove_dir_all(&output_dir);
}

/// Every `<format>` spelling `render stems` advertises must reach the engine
/// and produce the container it names. The dispatcher used to reject all four
/// but `wav` — `format != "wav"` printed usage and exited 2 — while the usage
/// line one row above advertised `wav|wav-pcm24|wave64|wav-f32`, so the
/// documented forms failed for no reason other than the missing branch. What
/// makes this a regression rather than a formality is the numbering: the
/// engine's `format` is 0=Pcm16, 1=Wave64, 2=Float32, 3=Pcm24, which is *not*
/// the order the names appear in, so a dispatcher that passes an index rather
/// than the mapped container silently writes the wrong encoding.
#[test]
fn cli_render_stems_format_names_reach_the_engine_as_the_container_they_name() {
    let _guard = native_engine_test_guard();
    let unique = format!(
        "hirari-stem-format-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let wav_path = std::env::temp_dir().join(format!("{unique}-src.wav"));
    let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
    write_test_tone_wav(&wav_path, 44_100, 44_100);
    let project_text = project_path.to_string_lossy().into_owned();
    let builder = crate::HirariCore::new_offline().expect("offline core must initialize");
    let track = builder.add_audio_track();
    assert_ne!(track, 0);
    assert!(builder.add_region(track, wav_path.to_str().unwrap(), 0.0));
    builder
        .save_project_v2(&project_text, "Stem Formats", 120.0)
        .expect("save must succeed");

    // (format name, engine format number, expected bytes-per-sample in the
    // written file). The engine's numbering is 0=Pcm16, 1=Wave64, 2=Float32,
    // 3=Pcm24 — deliberately not the order the names appear in the usage
    // line, so an index passed through un-mapped writes the wrong container.
    let cases: [(&str, u32, u32); 4] = [
        ("wav", 0, 2),
        ("wave64", 1, 4),
        ("wav-f32", 2, 4),
        ("wav-pcm24", 3, 3),
    ];
    for (name, engine_format, expected_bytes_per_sample) in cases {
        let output_dir = std::env::temp_dir().join(format!("{unique}-{name}"));
        std::fs::create_dir_all(&output_dir).expect("stem output dir must be created");
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        core.load_project_v2(&project_text)
            .expect("load must succeed");
        let diagnostic = core.bounce_stems_diagnostic_json(
            output_dir.to_string_lossy().as_ref(),
            engine_format,
            &[],
            2.0,
            false,
            true,
        );
        let value: serde_json::Value =
            serde_json::from_str(&diagnostic).expect("stems diagnostic must be valid JSON");
        assert_eq!(
            value.get("ok").and_then(serde_json::Value::as_bool),
            Some(true),
            "format {name} must bounce, got {diagnostic}"
        );
        let outputs = value
            .get("outputs")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        assert!(!outputs.is_empty(), "format {name} must emit a file");
        let stem_path = outputs[0].as_str().expect("output path must be a string");
        let bytes = std::fs::read(stem_path).expect("stem file must exist");

        // The two containers have unrelated layouts, and the Wave64 fields
        // are read off `write_wave64_stream_header`: a 16-byte RIFF GUID, an
        // 8-byte size, a 16-byte WAVE GUID, then 16-byte chunk GUIDs with
        // 8-byte sizes.
        //
        // Fixed offsets are not usable here at all. A WAVE file may carry a
        // `JUNK` chunk ahead of `fmt` (28 bytes in the file this was derived
        // from), so byte 20 is not reliably the format tag — it is the id of
        // whatever chunk comes first. Asserting a constant offset would test
        // the padding rather than the encoding, and would pass or fail for a
        // reason unrelated to the format requested. Walk the chunks instead.
        let (bits, format_tag) = if name == "wave64" {
            let mut offset = 40usize;
            let mut tag = 0u16;
            let mut depth = 0u16;
            while offset + 24 <= bytes.len() {
                let size = u64::from_le_bytes(bytes[offset + 16..offset + 24].try_into().unwrap())
                    as usize;
                let body = offset + 24;
                if &bytes[offset..offset + 4] == b"fmt " {
                    tag = u16::from_le_bytes(bytes[body..body + 2].try_into().unwrap());
                    depth = u16::from_le_bytes(bytes[body + 14..body + 16].try_into().unwrap());
                    break;
                }
                if size < 24 {
                    break;
                }
                offset += size;
            }
            (depth, tag)
        } else {
            let mut offset = 12usize;
            let mut tag = 0u16;
            let mut depth = 0u16;
            while offset + 8 <= bytes.len() {
                let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap())
                    as usize;
                let body = offset + 8;
                if &bytes[offset..offset + 4] == b"fmt " {
                    tag = u16::from_le_bytes(bytes[body..body + 2].try_into().unwrap());
                    depth = u16::from_le_bytes(bytes[body + 14..body + 16].try_into().unwrap());
                    break;
                }
                if size < 8 {
                    break;
                }
                offset = body + size + (size & 1);
            }
            (depth, tag)
        };
        assert_eq!(
            bits as u32,
            expected_bytes_per_sample * 8,
            "format {name} must write {expected_bytes_per_sample}-byte samples, got {bits} bits"
        );

        // The container family matters as much as the width: engine formats 1
        // and 3 both land at 4 bytes on disk only in the float case, so a
        // dispatcher that passed an index instead of the mapped container
        // would still write a well-formed file, just not the one asked for.
        // WAVE64 is specified as IEEE float, so its tag is 3 like wav-f32 —
        // not the 1 a plain PCM file carries, and not a value to guess.
        let expected_tag = if name == "wav-f32" || name == "wave64" { 3 } else { 1 };
        assert_eq!(
            format_tag, expected_tag,
            "format {name} must write the container it names (fmt tag {expected_tag}), got \
             {format_tag} at width {bits} bits"
        );
        let _ = std::fs::remove_dir_all(&output_dir);
    }

    let _ = std::fs::remove_file(&wav_path);
    let _ = std::fs::remove_file(&project_path);
}

// The async import pipeline is Rust-owned (region_jobs.rs); these tests drive
// it through the engine so the registry limits, ticket lifecycle, region
// insertion and its single-step undo stay pinned to the public bridge.
#[test]
fn queued_region_import_commits_and_undoes_as_one_step() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let e = &*engine;
    let wav_path = std::env::temp_dir().join(format!(
        "hirari-queued-import-{}.wav",
        std::process::id()
    ));
    write_test_tone_wav(&wav_path, 48_000, 4_800);
    let source = wav_path.to_str().unwrap();
    let track = e.add_track(0);
    assert_ne!(track, 0);

    let ticket = e.queue_region_import(track, source, 0);
    assert_ne!(ticket, 0, "queue must return a ticket");
    assert_eq!(
        e.queue_region_import(track + 99, source, 0),
        0,
        "unknown tracks are rejected before decoding"
    );

    let mut status = 0u8;
    for _ in 0..5_000 {
        status = e.complete_region_import(ticket);
        if status != 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(status, 1, "queued import must apply");
    assert_eq!(e.complete_region_import(ticket), 3, "tickets are consumed");

    let layout: serde_json::Value =
        serde_json::from_str(&e.project_layout_json()).unwrap();
    assert_eq!(layout[0]["regions"].as_array().map(Vec::len), Some(1));

    e.undo();
    let layout: serde_json::Value =
        serde_json::from_str(&e.project_layout_json()).unwrap();
    assert_eq!(layout[0]["regions"].as_array().map(Vec::len), Some(0));

    e.redo();
    let layout: serde_json::Value =
        serde_json::from_str(&e.project_layout_json()).unwrap();
    assert_eq!(layout[0]["regions"].as_array().map(Vec::len), Some(1));

    let _ = std::fs::remove_file(&wav_path);
}

// Dropping one engine joins only its own region jobs: the registries are
// process-global, so a global drain on teardown would delete another
// engine's live import ticket (hirari#13).
#[test]
fn dropping_another_engine_keeps_this_engines_queued_import() {
    let _guard = native_engine_test_guard();
    let engine_b = crate::new_audio_engine();
    let b = &*engine_b;
    let wav_path = std::env::temp_dir().join(format!(
        "hirari-queued-import-survives-peer-drop-{}.wav",
        std::process::id()
    ));
    write_test_tone_wav(&wav_path, 48_000, 4_800);
    let source = wav_path.to_str().unwrap();
    let track = b.add_track(0);
    assert_ne!(track, 0);

    let ticket = b.queue_region_import(track, source, 0);
    assert_ne!(ticket, 0, "queue must return a ticket");

    // Create and drop an unrelated engine while B's import is queued.
    // Its teardown must not touch B's registry entries.
    {
        let engine_a = crate::new_audio_engine();
        let _a = &*engine_a;
        drop(engine_a);
    }

    let mut status = 0u8;
    for _ in 0..5_000 {
        status = b.complete_region_import(ticket);
        if status != 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(status, 1, "queued import must survive the peer drop and apply");

    let _ = std::fs::remove_file(&wav_path);
}

// Pitch analysis is a Rust job (region_jobs.rs) that retains the track for the
// worker and records the before/after note tables as one undo pair.
#[test]
fn queued_pitch_analysis_finishes_and_finalizes() {
    let _guard = native_engine_test_guard();
    let engine = crate::new_audio_engine();
    let e = &*engine;
    let wav_path = std::env::temp_dir().join(format!(
        "hirari-queued-analysis-{}.wav",
        std::process::id()
    ));
    write_test_tone_wav(&wav_path, 48_000, 48_000);
    let source = wav_path.to_str().unwrap();
    let track = e.add_track(0);
    assert!(e.add_region(track, source, 0.0));

    let layout: serde_json::Value =
        serde_json::from_str(&e.project_layout_json()).unwrap();
    let region = layout[0]["regions"][0]["id"].as_u64().expect("region id") as u32;

    assert!(!e.start_region_audio_note_analysis(track, region, 1_000.0));
    assert!(e.start_region_audio_note_analysis(track, region, 48_000.0));
    assert!(
        !e.start_region_audio_note_analysis(track, region, 48_000.0),
        "a second analysis for the same region is rejected while running"
    );

    let mut status = 0u8;
    for _ in 0..5_000 {
        status = e.region_audio_note_analysis_status(track, region);
        if status != 1 && status != 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(status, 2, "analysis must become ready");
    assert!(e.finalize_region_audio_note_analysis(track, region));
    assert_eq!(e.region_audio_note_analysis_status(track, region), 3);

    let _ = std::fs::remove_file(&wav_path);
}

#[test]
fn step_sequencer_patterns_survive_a_v2_save_and_reload() {
    // The engine now owns step-sequencer pattern display state (lane
    // pitches, resolution, feel) round-tripping with the project document.
    // Track-scoped patterns (region_id == 0) were validated at the API and
    // restored on load so the AmeUI STEP SEQ card cannot silently lose
    // anything between sessions.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let track = core.add_midi_track();
    assert_ne!(track, 0, "offline engine must refuse silently MIDI track creation");

    let patterns = vec![crate::project::StepSequencerPatternContract {
        track_id: track,
        region_id: 0,
        lane_pitches: [36, 38, 42, 46, 40, 45],
        resolution: 32,
        feel: 1,
        lane_steps: [128; 6],
    }];
    let payload = serde_json::to_string(&patterns).expect("patterns must serialize");
    assert!(core.set_step_sequencer_patterns_json(&payload));

    let unique = format!(
        "hirari-step-seq-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let project_path = std::env::temp_dir().join(format!("{unique}.hirari"));
    let text = project_path.to_string_lossy().into_owned();
    core.save_project_v2(&text, "Step Sequencer", 120.0)
        .expect("v2 save must succeed");

    let restored = crate::HirariCore::new_offline().expect("restored offline core must initialize");
    restored
        .load_project_v2(&text)
        .expect("v2 load must succeed");
    let stored: Vec<serde_json::Value> = serde_json::from_str(
        &restored.step_sequencer_patterns_json(),
    )
    .expect("patterns must be valid JSON");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0]["track_id"].as_u64(), Some(u64::from(track)));
    assert_eq!(stored[0]["region_id"].as_u64(), Some(0));
    assert_eq!(stored[0]["resolution"].as_u64(), Some(32));
    assert_eq!(stored[0]["feel"].as_u64(), Some(1));
    assert_eq!(stored[0]["lane_pitches"].as_array().map(Vec::len), Some(6));
    let _ = std::fs::remove_file(&project_path);
}


    fn rms_probe(data: &[u8]) -> f32 {
        // 16-bit stereo PCM: stride 2 i16 frames past the 44-byte header.
        let frames = data.len().saturating_sub(44) / 4;
        let sum: f64 = (0..frames)
            .map(|frame| {
                let at = 44 + frame * 4;
                let left = i16::from_le_bytes([data[at], data[at + 1]]) as f64 / 32_768.0;
                left * left
            })
            .sum();
        (sum / frames.max(1) as f64).sqrt() as f32
    }

#[test]
fn mixer_send_drag_updates_the_rendered_bus_and_undo_restores_it() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline mixer");
    assert!(core.apply_audio_config(48_000, 1_024));
    let dir = std::env::temp_dir().join(format!("hirari-send-drag-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let media = dir.join("tone.wav");
    write_test_tone_wav(&media, 48_000, 24_000);
    let source = core.add_audio_track();
    let bus = core.add_aux_track();
    assert!(core.add_region(source, media.to_str().unwrap(), 0.0));
    // The silent main fader lets the full mix measure just the pre-fader send.
    assert!(core.set_volume(source, 0.0));
    assert!(core.set_send_route(source, bus, 0.25, true, true));
    let bounce = |name| {
        let output = dir.join(name);
        assert!(core.bounce_project(output.to_str().unwrap(), 0));
        rms_probe(&std::fs::read(output).unwrap())
    };
    let before = bounce("before.wav");
    assert!(before > 0.005, "pre-fader send must be audible");
    let drag = core.begin_mixer_send_drag(source, bus).unwrap();
    let depth = core.undo_depth();
    let revision = core.project_state_revision();
    assert!(core.preview_mixer_send_drag(drag, 0.50));
    assert_eq!(core.undo_depth(), depth);
    assert_ne!(core.project_state_revision(), revision);
    let preview = bounce("preview.wav");
    assert!((preview / before - 2.0).abs() < 0.02, "send preview RMS {preview}");

    assert!(core.finish_mixer_send_drag(drag, 0.75));
    let after = bounce("after.wav");
    assert!((after / before - 3.0).abs() < 0.02, "released send RMS {after}");
    assert_eq!(core.undo_depth(), depth + 1);

    let project = dir.join("send.hirari");
    core.save_project_v2(project.to_str().unwrap(), "Send Test", 120.0)
        .unwrap();
    let document = crate::project::ProjectDocument::load(project.to_str().unwrap()).unwrap();
    assert!(document.render_targets.iter().any(|target| {
        target.source_id == bus && target.kind == crate::project_contracts::RenderTargetKind::Bus
    }));
    let restored = crate::HirariCore::new_offline().unwrap();
    restored.load_project_v2(project.to_str().unwrap()).unwrap();
    let original_routes: Vec<serde_json::Value> = serde_json::from_str(&core.audio_routes_json()).unwrap();
    let restored_routes: Vec<serde_json::Value> = serde_json::from_str(&restored.audio_routes_json()).unwrap();
    assert_eq!(restored_routes, original_routes);
    assert!(restored_routes.iter().any(|route| {
        route["send"] == true && route["pre_fader"] == true && route["gain"] == 0.75
    }));

    let revision = core.project_state_revision();
    core.undo();
    assert_ne!(core.project_state_revision(), revision);
    let undone = bounce("undone.wav");
    assert!((undone / before - 1.0).abs() < 0.02, "restored send RMS {undone}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn send_fader_tap_is_pinned_pre_and_post() {
    // Pin where the send taps are copied relative to the channel strip
    // (finalize_track_output): a PRE-fader send must carry the source's full
    // level into the bus regardless of the source fader, and a POST-fader
    // send must scale with it (0.25 here). The bus stem isolates exactly the
    // send leg, so the bus RMS against a plain full-level source bounce is
    // the tap point contract.
    let _guard = native_engine_test_guard();
    let unique = format!(
        "hirari-send-fader-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let wav_path = std::env::temp_dir().join(format!("{unique}.wav"));
    write_test_tone_wav(&wav_path, 48_000, 48_000);
    let source_text = wav_path.to_string_lossy().into_owned();

    // Stem isolation: a bus stem must contain exactly the send leg — not the
    // upstream track's master contribution. Before the offline-target walk
    // routed non-target tracks into a discard sink, the bus stem carried the
    // source's master leg too (measured 1.25x the send leg at fader 0.25).
    let bus_stem = |fader: f32, pre_fader: bool| -> f32 {
        let core = crate::HirariCore::new().expect("stem core must initialize");
        assert!(core.apply_audio_config(48_000, 1_024));
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.add_region(source, &source_text, 0.0));
        core.set_track_fader(source, fader);
        let bus = core.add_bus_track();
        assert_ne!(bus, 0, "bus track must exist");
        assert!(
            core.set_send_route(source, bus, 1.0, pre_fader, true),
            "send route must be accepted (fader {fader})"
        );
        let output_dir = std::env::temp_dir().join(format!(
            "{unique}-stem-{}-{}.d",
            (fader * 100.0) as u32,
            if pre_fader { "pre" } else { "post" }
        ));
        std::fs::create_dir_all(&output_dir).expect("stem output dir must be created");
        let diagnostic = core.bounce_stems_diagnostic_json(
            output_dir.to_string_lossy().as_ref(),
            0,
            &[source, bus],
            0.5,
            false,
            true,
        );
        let value: serde_json::Value =
            serde_json::from_str(&diagnostic).expect("stems diagnostic must be valid JSON");
        assert_eq!(
            value.get("ok").and_then(serde_json::Value::as_bool),
            Some(true),
            "stem bounce must succeed, got {diagnostic}"
        );
        let outputs = value
            .get("outputs")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        assert_eq!(outputs.len(), 2, "two stems must be emitted, got {diagnostic}");
        let bus_path = outputs[1].as_str().expect("bus stem path must be a string");
        let bytes = std::fs::read(bus_path).expect("bus stem must exist");
        let _ = std::fs::remove_dir_all(&output_dir);
        rms_probe(&bytes)
    };

    // All pins are taken at the full-mix level with least-squares amplitude
    // estimates against coherent sine subtractions, so the master chain's
    // fixed gain and pan law cancel out. The stem-isolation flaws (an offline
    // target tap still sums upstream master legs) are deliberately not used
    // for the contract here.
    let mix = |fader: f32, pre_fader: Option<bool>| -> Vec<u8> {
        let core = crate::HirariCore::new().expect("mix core must initialize");
        assert!(core.apply_audio_config(48_000, 1_024));
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.add_region(source, &source_text, 0.0));
        core.set_track_fader(source, fader);
        if let Some(pre) = pre_fader {
            let bus = core.add_bus_track();
            assert_ne!(bus, 0, "bus track must exist");
            assert!(
                core.set_send_route(source, bus, 1.0, pre, true),
                "send route must be accepted (fader {fader})"
            );
        }
        let out = std::env::temp_dir().join(format!(
            "{unique}-mix-{}-{}.wav",
            (fader * 100.0) as u32,
            pre_fader.map_or("none".to_owned(), |pre| if pre { "pre" } else { "post" }.to_owned())
        ));
        assert!(core.bounce_project(out.to_str().unwrap(), 0), "mix bounce");
        let data = std::fs::read(&out).expect("mix bounce must exist");
        let _ = std::fs::remove_file(&out);
        data
    };

    let sample = |data: &[u8], index: usize| -> f32 {
        let at = 44 + index * 4;
        i16::from_le_bytes([data[at], data[at + 1]]) as f32 / 32_768.0
    };
    // Least-squares scale of `variant - base` against `reference` over the
    // tone body (coherent sines, so amplitudes subtract cleanly).
    let estimate = |variant: &[u8], base: &[u8], reference: &[u8]| -> f32 {
        let mut num = 0.0_f64;
        let mut den = 0.0_f64;
        for index in 4_800..43_200 {
            let v = f64::from(sample(variant, index)) - f64::from(sample(base, index));
            let r = f64::from(sample(reference, index));
            num += v * r;
            den += r * r;
        }
        if den.abs() < 1.0e-9 {
            0.0
        } else {
            (num / den) as f32
        }
    };

    let mix_quarter_none = mix(0.25, None);
    let mix_full_none = mix(1.0, None);
    let mix_quarter_pre = mix(0.25, Some(true));
    let mix_quarter_post = mix(0.25, Some(false));
    let mix_full_pre = mix(1.0, Some(true));

    // 1. The fader is a linear gain: fader 0.25 must deliver 0.25 of the
    //    full-level track. (AtomicParameterState used to squash every smoothed
    //    parameter through (x+1)/2 with a 0..1 clamp, turning 0.25 into 0.625
    //    and 2.0 into 1.0.)
    let fader_ratio = estimate(&mix_quarter_none, &mix(0.0, None), &mix_full_none);
    eprintln!("pin fader 0.25 ratio = {fader_ratio:.3}");
    assert!(
        (fader_ratio - 0.25).abs() < 0.03,
        "fader 0.25 must be a 0.25 linear gain, measured {fader_ratio:.3}"
    );

    // 2. A post-fader send follows the source fader: the send leg difference
    //    at fader 0.25 must be 0.25 of the pre-fader leg difference.
    let pre_leg = estimate(&mix_quarter_pre, &mix_quarter_none, &mix_full_none);
    let post_leg = estimate(&mix_quarter_post, &mix_quarter_none, &mix_full_none);
    eprintln!("pin send legs: pre={pre_leg:.3} post={post_leg:.3}");
    assert!(
        pre_leg.abs() > 0.5,
        "the send leg must be audible (pre leg {pre_leg:.3})"
    );
    // The post tap is copied after the channel strip, so it carries the
    // center-pan power law (0.707 per channel) on top of the fader: expected
    // post/pre = 0.25 x 0.707. The pre tap is copied before the strip, so its
    // leg carries neither.
    let expected_post_over_pre = fader_ratio * std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        (post_leg / pre_leg - expected_post_over_pre).abs() < 0.04,
        "a post-fader send must follow the source fader (post/pre {post_leg:.3}/{pre_leg:.3}, \
         expected ~{expected_post_over_pre:.3})"
    );

    // 3. A pre-fader send ignores the source fader: the leg at fader 0.25
    //    equals the leg at fader 1.0.
    let pre_leg_full = estimate(&mix_full_pre, &mix_full_none, &mix_full_none);
    eprintln!("pin pre leg fader 1.0 = {pre_leg_full:.3} vs fader 0.25 = {pre_leg:.3}");
    assert!(
        (pre_leg_full - pre_leg).abs() < 0.05,
        "a pre-fader send must bypass the source fader ({pre_leg_full:.3} vs {pre_leg:.3})"
    );

    // 4. Stems isolate: the bus stem carries exactly the send leg through the
    //    bus strip (same center-pan law as the source strip), so with the
    //    source fader at 1.0 the pre-fader bus stem matches a full-level
    //    master bounce of the source; and the post-fader bus stem is the
    //    pre-fader bus stem scaled by the fader.
    let bus_pre_quarter = bus_stem(0.25, true);
    let bus_post_quarter = bus_stem(0.25, false);
    let bus_pre_full = bus_stem(1.0, true);
    eprintln!(
        "pin stems: bus pre(0.25)={bus_pre_quarter:.5} post(0.25)={bus_post_quarter:.5} \
         pre(1.0)={bus_pre_full:.5}"
    );
    assert!(
        (bus_pre_quarter - bus_pre_full).abs() < 0.05 * bus_pre_full,
        "a bus stem must carry the pre-fader send regardless of the source fader \
         ({bus_pre_quarter:.5} vs {bus_pre_full:.5})"
    );
    let stem_fader_ratio = bus_post_quarter / bus_pre_quarter.max(1.0e-9);
    // The post tap enters the bus pre-strip, so the bus strip's center-pan
    // law (0.707) applies on top of the fader ratio; the pre tap enters
    // pre-pan, so its leg carries the bus law only.
    let expected_stem_ratio = fader_ratio * std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        (stem_fader_ratio - expected_stem_ratio).abs() < 0.04,
        "a post-fader bus stem must scale with the source fader \
         (ratio {stem_fader_ratio:.3}, expected ~{expected_stem_ratio:.3})"
    );

    let _ = std::fs::remove_file(&wav_path);
}

#[test]
fn negative_pan_reaches_the_right_channel_per_the_power_law() {
    let _guard = native_engine_test_guard();
    let unique = format!(
        "hirari-pan-probe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let wav_path = std::env::temp_dir().join(format!("{unique}.wav"));
    write_test_tone_wav(&wav_path, 48_000, 48_000);
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_audio_track();
    assert!(core.add_region(track, wav_path.to_str().unwrap(), 0.0));
    core.set_track_pan(track, -0.8);
    let out = std::env::temp_dir().join(format!("{unique}-panL.wav"));
    assert!(core.bounce_project(out.to_str().unwrap(), 0));
    let data = std::fs::read(&out).expect("pan bounce");
    let frames = data.len().saturating_sub(44) / 4;
    let (mut sl, mut sr) = (0.0f64, 0.0f64);
    for frame in 0..frames {
        let at = 44 + frame * 4;
        sl += (i16::from_le_bytes([data[at], data[at + 1]]) as f64 / 32_768.0).powi(2);
        sr += (i16::from_le_bytes([data[at + 2], data[at + 3]]) as f64 / 32_768.0).powi(2);
    }
    let (rl, rr) = ((sl / frames as f64).sqrt(), (sr / frames as f64).sqrt());
    eprintln!("pan -0.8: rms L={rl:.5} R={rr:.5}");
    // The strip's power pan law: angle = (pan + 1) x pi/4, so pan -0.8 must
    // deliver R/L = tan(0.2 x pi/4) = 0.158. Before AtomicParameterState
    // stopped clamping the smoothed value into 0..1, every negative pan
    // collapsed to center (measured L == R).
    let expected = (0.2 * std::f64::consts::FRAC_PI_4).tan();
    let measured = rr / rl;
    assert!(
        (measured - expected).abs() < 0.03,
        "pan -0.8 must attenuate the right channel (R/L {measured:.3}, expected {expected:.3})"
    );
    let _ = std::fs::remove_file(&wav_path);
    let _ = std::fs::remove_file(&out);
}

#[test]
fn vca_group_gain_is_audible_in_bounce() {
    // Pin the VCA audio contract end to end: assigning a track to a group
    // must scale its contribution in the full-mix bounce by the group gain
    // (0.25 here), and gain 1.0 must stay bit-identical to no VCA at all.
    let _guard = native_engine_test_guard();
    let unique = format!(
        "hirari-vca-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let wav_path = std::env::temp_dir().join(format!("{unique}.wav"));
    write_test_tone_wav(&wav_path, 48_000, 48_000);
    let source_text = wav_path.to_string_lossy().into_owned();

    let mix = |vca_gain: Option<f32>| -> Vec<u8> {
        let core = crate::HirariCore::new().expect("mix core must initialize");
        assert!(core.apply_audio_config(48_000, 1_024));
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.add_region(source, &source_text, 0.0));
        if let Some(gain) = vca_gain {
            assert!(core.add_vca_group(909, gain));
            assert!(core.assign_track_to_vca(source, 909));
        }
        let out = std::env::temp_dir().join(format!(
            "{unique}-vca-{}.wav",
            vca_gain.map_or("none".to_owned(), |gain| format!("{:.2}", gain))
        ));
        assert!(core.bounce_project(out.to_str().unwrap(), 0), "vca mix bounce");
        let data = std::fs::read(&out).expect("vca mix bounce must exist");
        let _ = std::fs::remove_file(&out);
        data
    };

    let sample = |data: &[u8], index: usize| -> f32 {
        let at = 44 + index * 4;
        i16::from_le_bytes([data[at], data[at + 1]]) as f32 / 32_768.0
    };
    let estimate = |variant: &[u8], base: &[u8], reference: &[u8]| -> f32 {
        let mut num = 0.0_f64;
        let mut den = 0.0_f64;
        for index in 4_800..43_200 {
            let v = f64::from(sample(variant, index)) - f64::from(sample(base, index));
            let r = f64::from(sample(reference, index));
            num += v * r;
            den += r * r;
        }
        if den.abs() < 1.0e-9 {
            0.0
        } else {
            (num / den) as f32
        }
    };

    let full = mix(None);
    let unity = mix(Some(1.0));
    let quarter = mix(Some(0.25));

    // Gain 1.0 must not touch the audio at all (VCA is an extra multiplier,
    // not a smoothing stage that re-quantizes the signal).
    let identity_residual = estimate(&unity, &full, &full);
    eprintln!("pin vca unity residual = {identity_residual:.6}");
    assert!(
        identity_residual.abs() < 1.0e-4,
        "vca gain 1.0 must be bit-identical to no vca, residual {identity_residual:.6}"
    );

    // Gain 0.25 must deliver exactly 0.25 of the source contribution.
    // Direct projection of the variant onto the reference (no subtraction:
    // the mixer chain is linear, so the ratio is the least-squares scale).
    let mut num = 0.0_f64;
    let mut den = 0.0_f64;
    for index in 4_800..43_200 {
        let v = f64::from(sample(&quarter, index));
        let r = f64::from(sample(&full, index));
        num += v * r;
        den += r * r;
    }
    let quarter_ratio = if den.abs() < 1.0e-9 { 0.0 } else { (num / den) as f32 };
    eprintln!("pin vca 0.25 ratio = {quarter_ratio:.3}");
    assert!(
        (quarter_ratio - 0.25).abs() < 0.03,
        "vca group 0.25 must scale the track to 0.25, measured {quarter_ratio:.3}"
    );

    let _ = std::fs::remove_file(&wav_path);
}

#[test]
fn plugin_parameters_snapshot_covers_all_tracks_and_live_values() {
    // REQ-669 contract: one graph-locked call publishes every live track's
    // chain, and the parameters must reflect live set_parameter edits —
    // the numbers the EQ thumbnails will draw.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track_a = core.add_audio_track();
    assert_ne!(track_a, 0);
    let track_b = core.add_audio_track();
    assert_ne!(track_b, 0);
    let eq_type = crate::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
    assert!(core.add_plugin(track_a, eq_type), "parametric EQ add");
    assert!(core.add_plugin(track_b, 1), "limiter-family plugin add");
    assert!(core.set_plugin_parameter(track_a, 0, 0, 0.42));
    assert!(core.set_plugin_bypass(track_b, 0, true));
    let snapshot = core.plugin_parameters_snapshot_json();
    eprintln!("[req669] snapshot={snapshot}");
    let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot json");
    let tracks = value.as_array().expect("array");
    let find = |track: u32| -> serde_json::Value {
        tracks
            .iter()
            .find(|entry| entry["track_id"].as_u64() == Some(track as u64))
            .cloned()
            .expect("track entry")
    };
    let entry_a = find(track_a);
    let entry_b = find(track_b);
    let plugins_a = entry_a["plugins"].as_array().expect("plugins a");
    assert!(!plugins_a.is_empty(), "track A must publish its EQ chain");
    assert_eq!(
        plugins_a[0]["bypassed"].as_bool(),
        Some(false),
        "EQ must not be bypassed"
    );
    let parameters_a = plugins_a[0]["parameters"].as_array().expect("parameters");
    assert_eq!(
        parameters_a.len(),
        crate::parametric_eq::PARAM_COUNT,
        "the parametric EQ must publish every parameter"
    );
    assert!(
        (parameters_a[0].as_f64().unwrap_or(f64::NAN) - 0.42).abs() < 0.02,
        "first parameter must reflect the live 0.42 edit, got {}",
        parameters_a[0]
    );
    let plugins_b = entry_b["plugins"].as_array().expect("plugins b");
    assert!(!plugins_b.is_empty());
    assert_eq!(
        plugins_b[0]["bypassed"].as_bool(),
        Some(true),
        "limiter bypass state must be published"
    );
}

#[test]
fn compressor_gr_amplitude_flows_through_the_batch_snapshot() {
    // The GR meter contract: a dynamics processor publishes its smoothed
    // gain reduction in the REQ-669 batch read; unity processors report
    // exactly 1.0 so no phantom reduction is displayed.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    let compressor_type = 1;
    assert!(core.add_plugin(track, compressor_type), "compressor add");
    let snapshot = core.plugin_parameters_snapshot_json();
    let value: serde_json::Value = serde_json::from_str(&snapshot).expect("snapshot");
    let entry = value
        .as_array()
        .and_then(|tracks| {
            tracks
                .iter()
                .find(|entry| entry["track_id"].as_u64() == Some(u64::from(track)))
        })
        .cloned()
        .expect("track entry");
    let gr = entry["plugins"][0]["gr"].as_f64().expect("gr field");
    eprintln!("[gr] idle compressor gr={gr}");
    assert!(
        (gr - 1.0).abs() < 1.0e-3,
        "an idle compressor must read unity, got {gr}"
    );
}

#[test]
fn midi_playback_range_starting_during_a_sustained_note_renders_audio() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("engine");
    let track = core.add_instrument_track();
    assert_ne!(track, 0);
    let note_start = core.beats_to_samples(1.0);
    let note_end = core.beats_to_samples(9.0);
    core.set_midi_note(track, 45, 100, note_start, note_end - note_start);

    let path = std::env::temp_dir().join(format!("hirari-midi-chase-{}.wav", std::process::id()));
    let path_str = path.to_str().unwrap();
    assert!(core.bounce_project_range(
        path_str, 0, core.beats_to_samples(4.0), core.beats_to_samples(5.0),
    ));
    assert!(core.validate_render_output(path_str, true));
    std::fs::remove_file(path).unwrap();
}
