fn latency_report_tracks(core: &crate::HirariCore) -> serde_json::Value {
    serde_json::from_str(&core.engine_latency_report_json()).expect("latency report JSON")
}

fn track_latency_and_pdc(report: &serde_json::Value, track_id: u32) -> (f64, f64) {
    let entry = report["tracks"]
        .as_array()
        .expect("tracks")
        .iter()
        .find(|entry| entry["track_id"].as_u64() == Some(u64::from(track_id)))
        .expect("track entry");
    (
        entry["latency_ms"].as_f64().expect("latency_ms"),
        entry["pdc_compensation_ms"].as_f64().expect("pdc_ms"),
    )
}

#[test]
fn compressor_lookahead_changes_update_latency_report_and_pdc() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let processed = core.add_audio_track();
    let clean = core.add_audio_track();
    assert_ne!(processed, 0);
    assert_ne!(clean, 0);
    // Built-in slot 1 is Hirari/Compressor; parameter 6 is Lookahead.
    assert!(core.add_plugin(processed, 1));
    let initial = latency_report_tracks(&core);
    assert!(track_latency_and_pdc(&initial, processed).0 < 0.001);
    assert!(track_latency_and_pdc(&initial, clean).1 < 0.001);

    assert!(core.set_plugin_parameter(processed, 0, 6, 0.5));
    let delayed = latency_report_tracks(&core);
    let (latency_ms, _) = track_latency_and_pdc(&delayed, processed);
    assert!(
        (latency_ms - 10.0).abs() < 0.1,
        "compressor lookahead 10 ms must reach the latency report, got {latency_ms}"
    );
    let (_, pdc_ms) = track_latency_and_pdc(&delayed, clean);
    assert!(
        (pdc_ms - latency_ms).abs() < 0.001,
        "clean track must be compensated by the delayed track latency: pdc {pdc_ms}, latency {latency_ms}"
    );

    core.undo();
    let undone = latency_report_tracks(&core);
    assert!(track_latency_and_pdc(&undone, processed).0 < 0.001);
    assert!(track_latency_and_pdc(&undone, clean).1 < 0.001);
    core.redo();
    let redone = latency_report_tracks(&core);
    let (redone_latency, _) = track_latency_and_pdc(&redone, processed);
    assert!((redone_latency - 10.0).abs() < 0.1);
    assert!((track_latency_and_pdc(&redone, clean).1 - redone_latency).abs() < 0.001);

    assert!(core.set_plugin_parameter(processed, 0, 6, 0.0));
    let cleared = latency_report_tracks(&core);
    assert!(track_latency_and_pdc(&cleared, processed).0 < 0.001);
    assert!(track_latency_and_pdc(&cleared, clean).1 < 0.001);
}

#[test]
fn bypassing_lookahead_compressor_clears_and_restores_pdc() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let processed = core.add_audio_track();
    let clean = core.add_audio_track();
    assert!(core.add_plugin(processed, 1));
    assert!(core.set_plugin_parameter(processed, 0, 6, 0.5));
    assert!(core.set_plugin_bypass(processed, 0, true));
    let bypassed = latency_report_tracks(&core);
    assert!(track_latency_and_pdc(&bypassed, processed).0 < 0.001);
    assert!(track_latency_and_pdc(&bypassed, clean).1 < 0.001);
    assert!(core.set_plugin_bypass(processed, 0, false));
    let restored = latency_report_tracks(&core);
    let (latency_ms, _) = track_latency_and_pdc(&restored, processed);
    assert!((latency_ms - 10.0).abs() < 0.1);
    assert!((track_latency_and_pdc(&restored, clean).1 - latency_ms).abs() < 0.001);
}


#[test]
fn macro_mapped_compressor_lookahead_updates_pdc_without_undo_entries() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let processed = core.add_audio_track();
    let clean = core.add_audio_track();
    assert!(core.add_plugin(processed, 1));
    core.add_macro_mapping(crate::project_contracts::MacroMappingContract {
        mapping_id: "lookahead".into(),
        macro_index: 9,
        target_instance_id: format!("track:{processed}:slot:0"),
        target_parameter_id: "6".into(),
        min: 0.0,
        max: 1.0,
        curve: 0.0,
        invert: false,
    })
    .expect("macro mapping");
    core.set_macro_value(9, 0.5);
    let delayed = latency_report_tracks(&core);
    let (latency_ms, _) = track_latency_and_pdc(&delayed, processed);
    assert!(
        (latency_ms - 10.0).abs() < 0.1,
        "macro mapped lookahead must update latency, got {latency_ms}"
    );
    assert!((track_latency_and_pdc(&delayed, clean).1 - latency_ms).abs() < 0.001);
    core.set_macro_value(9, 0.0);
    let cleared = latency_report_tracks(&core);
    assert!(track_latency_and_pdc(&cleared, processed).0 < 0.001);
    assert!(track_latency_and_pdc(&cleared, clean).1 < 0.001);
}


fn pdc_impulse_wav(path: &std::path::Path, frames: usize) {
    let mut samples = vec![0.0_f32; frames * 2];
    samples[0] = 0.25;
    samples[1] = 0.25;
    crate::export::write_wav_pcm16(path, &samples, 48_000, 2).expect("impulse wav");
}

fn pdc_wav_nonzero_frames(bytes: &[u8]) -> Vec<usize> {
    let mut offset = 12usize;
    while offset + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        if &bytes[offset..offset + 4] == b"data" {
            let data = &bytes[offset + 8..offset + 8 + size];
            return data
                .chunks_exact(2)
                .map(|sample| i16::from_le_bytes([sample[0], sample[1]]) as f32 / 32_768.0)
                .collect::<Vec<_>>()
                .chunks_exact(2)
                .enumerate()
                .filter(|(_, frame)| frame.iter().any(|sample| sample.abs() > 0.0005))
                .map(|(index, _)| index)
                .collect();
        }
        offset += 8 + size + (size % 2);
    }
    panic!("bounce output has no data chunk");
}

#[test]
fn offline_bounce_compensates_compressor_lookahead_across_tracks() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let dir = std::env::temp_dir().join(format!(
        "hirari-pdc-bounce-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let impulse = dir.join("impulse.wav");
    pdc_impulse_wav(&impulse, 4_800);
    let processed = core.add_audio_track();
    let clean = core.add_audio_track();
    assert_ne!(processed, 0);
    assert_ne!(clean, 0);
    assert!(core.add_plugin(processed, 1));
    assert!(core.set_plugin_parameter(processed, 0, 0, 1.0));
    assert!(core.set_plugin_parameter(processed, 0, 6, 0.5));
    let report = latency_report_tracks(&core);
    let (latency_ms, _) = track_latency_and_pdc(&report, processed);
    assert!((latency_ms - 10.0).abs() < 0.1, "latency {latency_ms}");
    assert!((track_latency_and_pdc(&report, clean).1 - latency_ms).abs() < 0.001);
    assert!(core.add_region(processed, impulse.to_str().unwrap(), 0.0));
    assert!(core.add_region(clean, impulse.to_str().unwrap(), 0.0));
    let out = dir.join("mix.wav");
    assert!(core.bounce_project(out.to_str().unwrap(), 0));
    let bytes = std::fs::read(&out).expect("bounce output");
    let nonzero = pdc_wav_nonzero_frames(&bytes);
    assert_eq!(
        nonzero.len(),
        1,
        "both impulses must land on one compensated sample, got {nonzero:?}"
    );
    // Bypassing the compressor removes its 480-sample lookahead; the shared
    // engine/master output delay stays, proving the 480-sample shift was
    // compensated in the first bounce rather than being a fixed output offset.
    assert!(core.set_plugin_bypass(processed, 0, true));
    assert!(
        track_latency_and_pdc(&latency_report_tracks(&core), processed)
            .0
            < 0.001
    );
    let dry_out = dir.join("dry.wav");
    assert!(core.bounce_project(dry_out.to_str().unwrap(), 0));
    let dry_bytes = std::fs::read(&dry_out).expect("dry bounce output");
    let dry_nonzero = pdc_wav_nonzero_frames(&dry_bytes);
    assert_eq!(
        dry_nonzero.len(),
        1,
        "bypassed bounce must keep both impulses aligned, got {dry_nonzero:?}"
    );
    assert_eq!(
        nonzero[0],
        dry_nonzero[0] + 480,
        "compensated impulse must sit exactly 480 samples after the dry output offset"
    );
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn offline_bounce_pdc_alignment_soak_is_stable() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let dir = std::env::temp_dir().join(format!(
        "hirari-pdc-soak-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let impulse = dir.join("impulse.wav");
    pdc_impulse_wav(&impulse, 4_800);
    let processed = core.add_audio_track();
    let clean = core.add_audio_track();
    assert!(core.add_plugin(processed, 1));
    assert!(core.set_plugin_parameter(processed, 0, 0, 1.0));
    assert!(core.set_plugin_parameter(processed, 0, 6, 0.5));
    assert!(core.add_region(processed, impulse.to_str().unwrap(), 0.0));
    assert!(core.add_region(clean, impulse.to_str().unwrap(), 0.0));
    let mut baseline: Option<(u64, Vec<usize>)> = None;
    for cycle in 0..24 {
        let out = dir.join(format!("mix-{cycle}.wav"));
        assert!(core.bounce_project(out.to_str().unwrap(), 0), "bounce {cycle}");
        let bytes = std::fs::read(&out).expect("bounce output");
        let nonzero = pdc_wav_nonzero_frames(&bytes);
        assert_eq!(
            nonzero.len(),
            1,
            "cycle {cycle} must keep one aligned impulse frame, got {nonzero:?}"
        );
        let observed = (bytes.len() as u64, nonzero);
        if let Some((len, frames)) = &baseline {
            assert_eq!(observed.0, *len, "cycle {cycle} output length drifted");
            assert_eq!(observed.1, *frames, "cycle {cycle} PDC alignment drifted");
        } else {
            baseline = Some(observed);
        }
        let _ = std::fs::remove_file(&out);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
