#[test]
fn diff_mix_snapshot_with_live_reports_changed_slots() {
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let accepted: serde_json::Value = serde_json::from_str(
        &core.take_mix_snapshot_json("SNAP", r#"{"4":0.3,"5":0.0,"8":0.8}"#),
    )
    .expect("snapshot JSON");
    assert_eq!(accepted["ok"], true);
    let same: serde_json::Value = serde_json::from_str(
        &core.diff_mix_snapshot_with_live_json(0, r#"{"4":0.3,"5":0.0,"8":0.8}"#),
    )
    .expect("diff JSON");
    assert_eq!(same["ok"], true);
    assert_eq!(same["changed"], 0);
    let changed: serde_json::Value = serde_json::from_str(
        &core.diff_mix_snapshot_with_live_json(0, r#"{"4":0.9,"5":0.0,"8":0.2}"#),
    )
    .expect("diff JSON");
    assert_eq!(changed["ok"], true);
    assert_eq!(changed["changed"], 2);
    let diff = changed["diff"].as_array().expect("diff array");
    assert_eq!(diff[0]["id"], 4);
    assert!((diff[0]["snapshot"].as_f64().unwrap() - 0.3).abs() < 1.0e-5);
    assert!((diff[0]["live"].as_f64().unwrap() - 0.9).abs() < 1.0e-5);
    assert_eq!(diff[1]["id"], 8);
    let missing: serde_json::Value =
        serde_json::from_str(&core.diff_mix_snapshot_with_live_json(4, "{}")).unwrap();
    assert_eq!(missing["code"], "snapshot_not_found");
    let invalid: serde_json::Value =
        serde_json::from_str(&core.diff_mix_snapshot_with_live_json(0, "not json")).unwrap();
    assert_eq!(invalid["code"], "invalid_states");
}
