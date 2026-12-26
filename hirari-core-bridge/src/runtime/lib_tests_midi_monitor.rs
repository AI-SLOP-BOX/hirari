#[test]
fn monitor_capture_records_channel_packets_and_clear_empties_it() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert_eq!(core.record_midi_monitor_packets_json("[]"), 0);
    assert_eq!(core.record_midi_monitor_packets_json("not json"), 0);
    let packets = r#"[{"source_unique_id":9,"host_time":1000,"data_hex":"903c5a3e46"},{"source_unique_id":9,"host_time":1250,"data_hex":"b0017f"},{"source_unique_id":9,"host_time":1500,"data_hex":"f07e7f7ff7"},{"source_unique_id":9,"host_time":1750,"data_hex":"803c00"}]"#;
    assert_eq!(core.record_midi_monitor_packets_json(packets), 4);
    let monitor: serde_json::Value =
        serde_json::from_str(&core.midi_monitor_json(16)).expect("monitor json");
    assert_eq!(monitor["ok"], true);
    let events = monitor["events"].as_array().expect("events array");
    assert_eq!(events.len(), 4);
    assert_eq!(events[0]["timestamp"], 1000);
    assert_eq!(events[0]["status"], 0x90);
    assert_eq!(events[0]["data1"], 0x3c);
    assert_eq!(events[0]["data2"], 0x5a);
    assert_eq!(events[1]["timestamp"], 1000);
    assert_eq!(events[1]["data1"], 0x3e);
    assert_eq!(events[1]["data2"], 0x46);
    assert_eq!(events[2]["status"], 0xb0);
    assert_eq!(events[2]["data1"], 0x01);
    assert_eq!(events[2]["data2"], 0x7f);
    assert_eq!(events[3]["status"], 0x80);
    core.clear_midi_monitor();
    let cleared: serde_json::Value =
        serde_json::from_str(&core.midi_monitor_json(16)).expect("cleared json");
    assert_eq!(cleared["events"].as_array().expect("events").len(), 0);
}
