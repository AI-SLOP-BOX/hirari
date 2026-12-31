#[test]
fn measured_hrtf_payload_installs_and_clears_on_the_engine() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    let payload = r#"{"left":[0.5,0.25,-0.125],"right":[0.25,-0.5,0.125]}"#;
    let installed: serde_json::Value =
        serde_json::from_str(&core.set_hrtf_kernel_json(track, payload)).expect("hrtf JSON");
    assert_eq!(installed["ok"], true);
    assert_eq!(installed["track"], track);
    assert_eq!(installed["taps"], 3);
    let too_long = format!(
        "{{\"left\":[{}],\"right\":[{}]}}",
        vec!["0.0"; 129].join(","),
        vec!["0.0"; 129].join(",")
    );
    let refused: serde_json::Value =
        serde_json::from_str(&core.set_hrtf_kernel_json(track, &too_long)).expect("hrtf JSON");
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["code"], "hrtf_kernel_rejected");
    assert!(core.clear_hrtf_kernel(track));
    let capabilities: serde_json::Value =
        serde_json::from_str(&core.engine_capabilities_json()).expect("capabilities JSON");
    let entry = capabilities["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .find(|entry| entry["id"] == "measured_hrtf_kernel")
        .expect("measured_hrtf_kernel capability");
    assert_eq!(entry["status"], "implemented");
}
