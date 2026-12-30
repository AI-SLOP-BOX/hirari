#[test]
fn engine_callback_publishes_measured_dsp_load() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let before = core.runtime_health_snapshot().dsp_load;
    assert_eq!(before, 0.0, "no block has rendered yet");
    let mut left = vec![0.0f32; 512];
    let mut right = vec![0.0f32; 512];
    assert!(core.process_audio_block(&mut left, &mut right));
    let health = core.runtime_health_snapshot();
    assert!(
        health.dsp_load.is_finite() && health.dsp_load > 0.0 && health.dsp_load <= 4.0,
        "measured load {}",
        health.dsp_load
    );
    for _ in 0..3 {
        let _ = core.process_audio_block(&mut left, &mut right);
    }
    let health = core.runtime_health_snapshot();
    assert!(health.dsp_load > 0.0 && health.dsp_load <= 4.0);
}
