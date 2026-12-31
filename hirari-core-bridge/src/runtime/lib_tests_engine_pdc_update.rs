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
