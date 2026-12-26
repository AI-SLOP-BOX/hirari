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
