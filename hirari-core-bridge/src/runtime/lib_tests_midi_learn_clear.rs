#[test]
fn clear_midi_learn_mappings_removes_all_and_reports_count() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    let mapping = |mapping_id: &str| crate::project_contracts::MidiLearnMappingContract {
        mapping_id: mapping_id.to_owned(),
        device_id: "coremidi:999:input".to_owned(),
        channel: 0,
        controller: 74,
        target_instance_id: "macro:0".to_owned(),
        target_parameter_id: "value".to_owned(),
        min: 0.0,
        max: 1.0,
        curve: 0.0,
        pickup: false,
        macro_group: None,
    };
    assert_eq!(core.clear_midi_learn_mappings(), 0);
    assert!(core.add_midi_learn_mapping(mapping("a")).is_ok());
    assert!(core.add_midi_learn_mapping(mapping("b")).is_ok());
    assert_eq!(core.clear_midi_learn_mappings(), 2);
    let remaining: serde_json::Value =
        serde_json::from_str(&core.midi_learn_mappings_json()).expect("mappings json");
    assert_eq!(remaining.as_array().expect("array").len(), 0);
}
