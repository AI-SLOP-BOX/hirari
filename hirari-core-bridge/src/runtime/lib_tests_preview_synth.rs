#[test]
fn builtin_poly_and_fm_synth_presets_are_exposed_and_selectable() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let catalog: serde_json::Value =
        serde_json::from_str(&core.preview_synth_presets_json()).expect("preset catalog JSON");
    assert_eq!(catalog["ok"], true, "{catalog}");
    assert_eq!(catalog["engines"].as_array().map(Vec::len), Some(5));
    let presets = catalog["presets"].as_array().expect("presets");
    assert_eq!(presets.len(), 14);
    assert_eq!(presets[0]["id"], 0);
    assert_eq!(presets[0]["name"], "Poly Saw");
    assert_eq!(presets[0]["engine"], 3);
    assert_eq!(presets[0]["model"], "analog");
    assert_eq!(presets[4]["name"], "Acid Bass");
    assert_eq!(presets[8]["id"], 8);
    assert_eq!(presets[8]["name"], "FM Electric Piano");
    assert_eq!(presets[8]["engine"], 4);
    assert_eq!(presets[8]["model"], "fm");

    let selected: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_preset_json(4)).expect("select JSON");
    assert_eq!(selected["ok"], true, "{selected}");
    assert_eq!(selected["operation"], "set_preview_synth_preset");
    assert_eq!(selected["preset"], 4);
    assert_eq!(selected["name"], "Acid Bass");
    assert_eq!(selected["engine"], 3);
    assert!(selected["cutoff_hz"].as_f64().unwrap_or(0.0) > 0.0);
    let fm: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_preset_json(9)).expect("fm select JSON");
    assert_eq!(fm["ok"], true, "{fm}");
    assert_eq!(fm["name"], "FM Bell");
    assert_eq!(fm["engine"], 4);
    let invalid: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_preset_json(99)).expect("invalid JSON");
    assert_eq!(invalid["code"], "invalid_preset");

    let poly_engine: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_engine_diagnostic_json(3))
            .expect("poly engine JSON");
    assert_eq!(poly_engine["ok"], true, "{poly_engine}");
    assert_eq!(poly_engine["preview_synth_engine"], 3);
    let fm_engine: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_engine_diagnostic_json(4))
            .expect("fm engine JSON");
    assert_eq!(fm_engine["ok"], true, "{fm_engine}");
    assert_eq!(fm_engine["preview_synth_engine"], 4);
    let rejected: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_engine_diagnostic_json(5))
            .expect("rejected engine JSON");
    assert_eq!(rejected["code"], "unsupported_preview_synth");
}
