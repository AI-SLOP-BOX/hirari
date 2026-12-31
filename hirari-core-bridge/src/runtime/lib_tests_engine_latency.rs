#[test]
fn engine_latency_report_exposes_rates_latency_and_pdc() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    let report: serde_json::Value =
        serde_json::from_str(&core.engine_latency_report_json()).expect("latency report JSON");
    assert_eq!(report["ok"], true);
    assert_eq!(report["sample_rate"], 48_000.0);
    assert_eq!(report["buffer_size"], 512);
    let block_ms = report["block_ms"].as_f64().expect("block_ms");
    assert!((block_ms - 512.0 * 1000.0 / 48_000.0).abs() < 1.0e-3, "block_ms {block_ms}");
    let master = report["master_latency_ms"].as_f64().expect("master latency");
    assert!(master >= block_ms - 1.0e-3, "master {master} block {block_ms}");
    assert!(report["low_latency_mode"].is_boolean());
    let tracks = report["tracks"].as_array().expect("tracks");
    assert!(tracks.iter().any(|entry| entry["track_id"] == track));
    for entry in tracks {
        assert!(entry["latency_ms"].is_number());
        assert!(entry["pdc_compensation_ms"].is_number());
    }
}
