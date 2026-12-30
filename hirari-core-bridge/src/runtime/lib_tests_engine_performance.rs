#[test]
fn engine_performance_metrics_track_callbacks_peak_and_reset() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let initial: serde_json::Value =
        serde_json::from_str(&core.engine_performance_json()).expect("performance JSON");
    assert_eq!(initial["ok"], true);
    assert_eq!(initial["callback_count"], 0);
    assert_eq!(initial["dsp_load_peak"], 0.0);
    let mut left = vec![0.0f32; 512];
    let mut right = vec![0.0f32; 512];
    for _ in 0..3 {
        assert!(core.process_audio_block(&mut left, &mut right));
    }
    let measured: serde_json::Value =
        serde_json::from_str(&core.engine_performance_json()).expect("performance JSON");
    let load = measured["dsp_load"].as_f64().expect("load");
    let peak = measured["dsp_load_peak"].as_f64().expect("peak");
    assert!(load > 0.0 && load <= 4.0, "load {load}");
    assert!(peak >= load - 1.0e-6 && peak <= 4.0, "peak {peak}");
    assert!(
        measured["callback_count"].as_u64().unwrap_or(0) >= 3,
        "callbacks {}", measured["callback_count"]
    );
    assert!(measured["budget_overruns"].is_u64());
    assert!(core.reset_engine_performance_metrics());
    let reset: serde_json::Value =
        serde_json::from_str(&core.engine_performance_json()).expect("performance JSON");
    assert_eq!(reset["callback_count"], 0);
    assert_eq!(reset["dsp_load_peak"], 0.0);
    assert_eq!(reset["budget_overruns"], 0);
}
