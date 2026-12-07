use super::*;

#[test]
fn version_and_container_encoding_are_stable() {
    assert_eq!(CORE_API_VERSION, "hirari.core.v1");
    assert_eq!(WaveContainer::Wav.native_format(), 0);
    assert_eq!(WaveContainer::Wave64.native_format(), 1);
    assert_eq!(
        serde_json::to_string(&WaveContainer::Wave64).unwrap(),
        "\"wave64\""
    );
}

#[test]
fn headless_api_rejects_empty_paths() {
    let api = CoreApiV1::new_headless().expect("offline core should initialize");
    let error = api.open_project("").expect_err("empty path must fail");
    assert_eq!(error.code, "invalid_project_path");
}

#[test]
fn capability_contract_is_versioned_and_actionable() {
    let api = CoreApiV1::new_headless().expect("offline core should initialize");
    let value: serde_json::Value = serde_json::from_str(&api.engine_capabilities_json())
        .expect("capability contract must be valid JSON");
    assert_eq!(value["schema"], "hirari.engine-capabilities.v1");
    let capabilities = value["capabilities"]
        .as_array()
        .expect("capabilities array");
    assert!(capabilities
        .iter()
        .any(|entry| entry["id"] == "direct_routing"));
    assert!(capabilities
        .iter()
        .any(|entry| entry["status"] == "integration_required"));
    let vocabulary = value["status_vocabulary"]
        .as_array()
        .expect("status vocabulary must be present");
    for entry in capabilities {
        let status = entry["status"].as_str().expect("capability status");
        assert!(vocabulary.iter().any(|item| item.as_str() == Some(status)));
        if status == "implemented" {
            assert!(entry["verification"].as_str().is_some());
        }
    }
}

#[test]
fn capability_contract_marks_external_integrations_as_unverified() {
    let api = CoreApiV1::new_headless().expect("offline core should initialize");
    let value: serde_json::Value = serde_json::from_str(&api.engine_capabilities_json())
        .expect("capability contract must be valid JSON");
    let capabilities = value["capabilities"]
        .as_array()
        .expect("capabilities array");
    for id in [
        "audio_device_io",
        "vst3_sandbox_worker",
        "ara2_protocol_endpoint",
        "windows_asio_hardware",
    ] {
        let entry = capabilities
            .iter()
            .find(|entry| entry["id"] == id)
            .unwrap_or_else(|| panic!("missing capability {id}"));
        assert_ne!(
            entry["status"], "implemented",
            "{id} must not claim verified integration"
        );
    }
}

#[test]
fn shared_core_publishes_state_changes_to_api_subscribers() {
    let api = CoreApiV1::new_headless().expect("offline core should initialize");
    let track_id = api.core().add_track(0);
    assert_ne!(track_id, 0);
    let batch = api
        .subscribe_events(EventCursor { after: 0 }, 16)
        .expect("event subscription should work");
    assert!(batch.events.iter().any(|event| matches!(
        event.event,
        ProductionEvent::TrackAdded { track_id: id, .. } if id == track_id
    )));
}

#[test]
fn finish_mixer_drag_publishes_applied_stack_gain() {
    let api = CoreApiV1::new_headless().expect("offline core should initialize");
    let track_id = api.core().add_track(0);
    assert_ne!(track_id, 0);
    assert!(api.core().set_volume(track_id, 0.8));
    assert!(api
        .core()
        .upsert_track_stack(1, "Group", &[track_id], 0.5, false));
    let target = crate::MixerDragTarget::TrackFader(track_id);
    // The 0.5 stack gain scales the 0.8 base to a live fader value of 0.4.
    assert_eq!(api.core().mixer_drag_value(target), Some(0.4));
    // Drain setup events so only the drag-finish event is observed below.
    let drained = api
        .subscribe_events(EventCursor { after: 0 }, 4096)
        .expect("event subscription should work");
    let cursor = EventCursor {
        after: drained.current_sequence,
    };

    assert!(api.core().finish_mixer_drag(target, 0.4, 1.5));

    // track_fader_values: base = clamp(1.5 / 0.5) = 2.0, so the applied
    // (stack-scaled) gain is 2.0 * 0.5 = 1.0, not the raw drag value 1.5.
    let batch = api
        .subscribe_events(cursor, 16)
        .expect("event subscription should work");
    assert!(
        batch.events.iter().any(|event| matches!(
            event.event,
            ProductionEvent::TrackGainChanged { track_id: id, gain } if id == track_id && gain == 1.0
        )),
        "expected TrackGainChanged with applied gain 1.0, got {:?}",
        batch.events
    );
    assert!(batch.events.iter().all(|event| !matches!(
        event.event,
        ProductionEvent::TrackGainChanged { gain, .. } if gain == 1.5
    )));
    assert_eq!(api.core().mixer_drag_value(target), Some(1.0));
}

#[test]
fn ara2_region_wrappers_reject_invalid_arguments() {
    let api = CoreApiV1::new_headless().expect("offline core should initialize");
    let parse = |raw: String| -> serde_json::Value {
        serde_json::from_str(&raw).expect("ARA2 wrapper must return valid JSON")
    };

    // Each method's first guard returns this code before engine, source, or
    // bound-document checks; bind_region also rejects empty plugin ids.
    for (plugin_id, track_id, region_id) in [
        ("", 1, 1),
        ("   ", 1, 1),
        ("melodyne", 0, 1),
        ("melodyne", 1, 0),
        ("", 0, 0),
    ] {
        let value = parse(api.ara2_bind_region_document_json(plugin_id, track_id, region_id));
        assert_eq!(
            value["ok"], false,
            "bind_region plugin_id={plugin_id:?} track_id={track_id} region_id={region_id}"
        );
        assert_eq!(
            value["code"], "invalid_ara2_audio_request",
            "bind_region plugin_id={plugin_id:?} track_id={track_id} region_id={region_id}"
        );
    }

    for (track_id, region_id) in [(0, 1), (1, 0), (0, 0)] {
        for (operation, value) in [
            (
                "ara2_publish_region_pitch_segments_json",
                parse(api.ara2_publish_region_pitch_segments_json(track_id, region_id)),
            ),
            (
                "ara2_apply_region_pitch_segments_json",
                parse(api.ara2_apply_region_pitch_segments_json(track_id, region_id)),
            ),
        ] {
            assert_eq!(
                value["ok"], false,
                "{operation} track_id={track_id} region_id={region_id}"
            );
            assert_eq!(
                value["code"], "invalid_ara2_audio_request",
                "{operation} track_id={track_id} region_id={region_id}"
            );
        }
    }
}
