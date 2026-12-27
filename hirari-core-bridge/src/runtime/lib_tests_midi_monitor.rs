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

#[test]
fn monitor_capture_toggle_pauses_and_resumes_recording_while_keeping_events() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.midi_monitor_capture_enabled());
    assert!(core.push_midi_monitor_event(100, 0x90, 60, 100));
    let packet = r#"[{"source_unique_id":9,"host_time":200,"data_hex":"903c5a"}]"#;
    assert_eq!(core.record_midi_monitor_packets_json(packet), 1);
    core.set_midi_monitor_capture(false);
    assert!(!core.midi_monitor_capture_enabled());
    assert_eq!(core.record_midi_monitor_packets_json(packet), 0);
    assert!(!core.push_midi_monitor_event(300, 0x90, 64, 100));
    let paused: serde_json::Value =
        serde_json::from_str(&core.midi_monitor_json(16)).expect("paused json");
    assert_eq!(paused["events"].as_array().expect("events").len(), 2);
    core.set_midi_monitor_capture(true);
    assert_eq!(core.record_midi_monitor_packets_json(packet), 1);
    let resumed: serde_json::Value =
        serde_json::from_str(&core.midi_monitor_json(16)).expect("resumed json");
    assert_eq!(resumed["events"].as_array().expect("events").len(), 3);
}

#[test]
fn monitor_export_csv_contains_header_and_captured_events() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.push_midi_monitor_event(100, 0x90, 60, 100));
    assert!(core.push_midi_monitor_event(200, 0xb0, 1, 127));
    let csv = core.midi_monitor_export_csv();
    assert!(csv.starts_with("timestamp,status,data1,data2\n"));
    assert!(csv.contains("100,144,60,100"));
    assert!(csv.contains("200,176,1,127"));
    core.clear_midi_monitor();
    assert_eq!(core.midi_monitor_export_csv(), "timestamp,status,data1,data2\n");
}

#[test]
fn monitor_export_json_lists_captured_events_and_empties_to_array() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert_eq!(core.midi_monitor_export_json(), "[]");
    assert!(core.push_midi_monitor_event(100, 0x90, 60, 100));
    assert!(core.push_midi_monitor_event(200, 0xb0, 1, 127));
    let events: serde_json::Value =
        serde_json::from_str(&core.midi_monitor_export_json()).expect("export json");
    let events = events.as_array().expect("event array");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["timestamp"], 100);
    assert_eq!(events[0]["status"], 0x90);
    assert_eq!(events[0]["data1"], 60);
    assert_eq!(events[0]["data2"], 100);
    assert_eq!(events[1]["status"], 0xb0);
}
