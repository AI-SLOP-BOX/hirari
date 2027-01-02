#[test]
fn builtin_poly_and_fm_synth_presets_are_exposed_and_selectable() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let catalog: serde_json::Value =
        serde_json::from_str(&core.preview_synth_presets_json()).expect("preset catalog JSON");
    assert_eq!(catalog["ok"], true, "{catalog}");
    assert_eq!(catalog["engines"].as_array().map(Vec::len), Some(6));
    let presets = catalog["presets"].as_array().expect("presets");
    assert_eq!(presets.len(), 20);
    assert_eq!(presets[0]["id"], 0);
    assert_eq!(presets[0]["name"], "Poly Saw");
    assert_eq!(presets[0]["engine"], 3);
    assert_eq!(presets[0]["model"], "analog");
    assert_eq!(presets[4]["name"], "Acid Bass");
    assert_eq!(presets[8]["id"], 8);
    assert_eq!(presets[8]["name"], "FM Electric Piano");
    assert_eq!(presets[8]["engine"], 4);
    assert_eq!(presets[8]["model"], "fm");
    assert_eq!(presets[14]["id"], 14);
    assert_eq!(presets[14]["name"], "WT Glass");
    assert_eq!(presets[14]["engine"], 5);
    assert_eq!(presets[14]["model"], "wave");
    assert_eq!(presets[19]["name"], "WT Sweep");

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
    let wave_engine: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_engine_diagnostic_json(5))
            .expect("wave engine JSON");
    assert_eq!(wave_engine["ok"], true, "{wave_engine}");
    assert_eq!(wave_engine["preview_synth_engine"], 5);
    let rejected: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_engine_diagnostic_json(6))
            .expect("rejected engine JSON");
    assert_eq!(rejected["code"], "unsupported_preview_synth");
}

#[test]
fn builtin_poly_parameters_snapshot_edit_and_reset() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let selected: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_preset_json(2)).expect("select JSON");
    assert_eq!(selected["ok"], true, "{selected}");
    assert!(selected["parameters"]["cutoff_hz"].as_f64().is_some());
    let snapshot: serde_json::Value =
        serde_json::from_str(&core.preview_synth_parameters_json()).expect("params JSON");
    assert_eq!(snapshot["ok"], true, "{snapshot}");
    assert_eq!(snapshot["preset"], 2);
    assert_eq!(snapshot["name"], "Analog Brass");
    assert_eq!(snapshot["engine"], 3);
    let base_cutoff = snapshot["params"]["cutoff_hz"].as_f64().expect("cutoff");
    assert!((base_cutoff - 500.0).abs() < 1.0e-3, "preset cutoff {base_cutoff}");
    assert_eq!(
        snapshot["parameters"].as_array().map(Vec::len),
        Some(27),
        "parameter descriptors must list every editable parameter"
    );

    let edited: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_parameter_json(15, 2400.0))
            .expect("edit JSON");
    assert_eq!(edited["ok"], true, "{edited}");
    assert_eq!(edited["operation"], "set_preview_synth_parameter");
    assert_eq!(edited["parameter"], 15);
    assert_eq!(edited["name"], "cutoff_hz");
    assert_eq!(edited["value"], 2400.0);
    let wave: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_parameter_json(0, 2.0)).expect("wave JSON");
    assert_eq!(wave["ok"], true, "{wave}");
    let after: serde_json::Value =
        serde_json::from_str(&core.preview_synth_parameters_json()).expect("params JSON");
    assert_eq!(after["params"]["cutoff_hz"], 2400.0);
    assert_eq!(after["params"]["osc1_wave"], 2.0);

    let invalid_id: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_parameter_json(99, 1.0))
            .expect("invalid id JSON");
    assert_eq!(invalid_id["code"], "invalid_parameter");
    let out_of_range: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_parameter_json(15, 5.0))
            .expect("range JSON");
    assert_eq!(out_of_range["code"], "invalid_parameter_value");
    let non_finite: serde_json::Value =
        serde_json::from_str(&core.set_preview_synth_parameter_json(16, f32::NAN))
            .expect("nan JSON");
    assert_eq!(non_finite["code"], "invalid_parameter_value");

    let reset: serde_json::Value =
        serde_json::from_str(&core.reset_preview_synth_parameters_json()).expect("reset JSON");
    assert_eq!(reset["ok"], true, "{reset}");
    let restored: serde_json::Value =
        serde_json::from_str(&core.preview_synth_parameters_json()).expect("restored JSON");
    assert!((restored["params"]["cutoff_hz"].as_f64().unwrap_or(0.0) - 500.0).abs() < 1.0e-3);
    assert_eq!(restored["params"]["osc1_wave"], 0.0);
}
