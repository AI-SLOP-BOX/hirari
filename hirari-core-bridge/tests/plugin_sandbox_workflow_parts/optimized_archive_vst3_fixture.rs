
#[test]
fn vst3_fixture_processes_finite_audio_in_the_sandbox() {
    let _guard = native_engine_test_guard();
    let Ok(fixture) = std::env::var("HIRARI_VST3_FIXTURE") else {
        eprintln!("VST3 fixture is not configured; skipping");
        return;
    };
    if !std::path::Path::new(&fixture).exists() {
        eprintln!("VST3 fixture {fixture} is missing; skipping");
        return;
    }
    let core = HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 128));
    let track_id = core.add_track(0);
    assert_ne!(track_id, 0);
    assert!(
        core.add_sandboxed_plugin(track_id, &fixture),
        "VST3 fixture admission failed: {} diagnostic={}",
        core.last_sandbox_failure_text(track_id),
        core.add_sandboxed_plugin_diagnostic_json(track_id, &fixture)
    );
    let input_left = vec![0.25_f32; 128];
    let input_right = vec![-0.25_f32; 128];
    let mut left = input_left.clone();
    let mut right = input_right.clone();
    wait_for_audio_block(
        &core,
        track_id,
        &input_left,
        &input_right,
        &mut left,
        &mut right,
    );
    assert!(left
        .iter()
        .chain(right.iter())
        .all(|sample| sample.is_finite()));
    let state = core.sandbox_plugin_state(track_id, 0);
    if !state.is_empty() {
        assert!(core.set_sandbox_plugin_state(track_id, 0, &state));
    }
    assert!(core.restart_sandboxed_plugin(track_id, 0));
    let mut left = input_left.clone();
    let mut right = input_right.clone();
    wait_for_audio_block(
        &core,
        track_id,
        &input_left,
        &input_right,
        &mut left,
        &mut right,
    );
    assert!(left
        .iter()
        .chain(right.iter())
        .all(|sample| sample.is_finite()));
    let snapshot = core
        .sandbox_snapshots()
        .into_iter()
        .next()
        .expect("VST3 sandbox snapshot");
    assert!(snapshot.alive, "VST3 sandbox worker must stay alive");
}
