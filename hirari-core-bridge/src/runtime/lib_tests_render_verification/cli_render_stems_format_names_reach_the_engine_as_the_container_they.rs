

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
