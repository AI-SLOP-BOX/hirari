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
fn volume_diagnostic_publishes_applied_stack_gain() {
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
    // Drain setup events so only the diagnostic event is observed below.
    let drained = api
        .subscribe_events(EventCursor { after: 0 }, 4096)
        .expect("event subscription should work");
    let cursor = EventCursor {
        after: drained.current_sequence,
    };

    let raw = api.core().set_volume_diagnostic_json(track_id, 1.5);
    let value: serde_json::Value =
        serde_json::from_str(&raw).expect("volume diagnostic must be valid JSON");
    assert_eq!(value["ok"], true, "diagnostic must succeed: {raw}");
    assert_eq!(value["applied_gain"], 1.0);

    // track_fader_values: base = clamp(1.5 / 0.5) = 2.0, so the applied
    // (stack-scaled) gain is 2.0 * 0.5 = 1.0, not the raw diagnostic 1.5.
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
    // The diagnostic must have updated the unscaled baseline (2.0), so a
    // stack-gain republish recomputes 2.0 * 0.5 = 1.0 instead of snapping
    // back to the pre-diagnostic baseline (0.8 * 0.5 = 0.4).
    assert!(api.core().set_track_stack_gain(1, 0.5));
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

#[test]
fn waveform_lufs_rejects_empty_and_nonfinite_input() {
    let parse = |left: &[f32], right: &[f32], sample_rate: f32, window: usize| {
        serde_json::from_str::<serde_json::Value>(&CoreApiV1::waveform_integrated_lufs_json(
            left,
            right,
            sample_rate,
            window,
        ))
        .expect("waveform LUFS must return valid JSON")
    };
    let cases: [(&str, &[f32], &[f32], f32, usize); 6] = [
        ("empty", &[], &[], 48_000.0, 1024),
        ("one side empty", &[0.25], &[], 48_000.0, 1024),
        ("NaN left", &[f32::NAN], &[0.0], 48_000.0, 1024),
        ("infinite right", &[0.0], &[f32::INFINITY], 48_000.0, 1024),
        ("zero sample rate", &[0.25], &[0.25], 0.0, 1024),
        ("NaN sample rate", &[0.25], &[0.25], f32::NAN, 1024),
    ];
    for (label, left, right, sample_rate, window) in cases {
        let value = parse(left, right, sample_rate, window);
        assert_eq!(value["ok"], false, "{label}");
        assert_eq!(value["code"], "invalid_waveform", "{label}");
        assert!(
            value.get("integrated_lufs_estimate").is_none(),
            "{label} must not fabricate an estimate: {value}"
        );
    }
}

#[test]
fn waveform_lufs_keeps_silence_floor_and_valid_estimate() {
    let parse = |raw: String| -> serde_json::Value {
        serde_json::from_str(&raw).expect("waveform LUFS must return valid JSON")
    };

    // All-zero finite input is legit silence, not an invalid waveform: it
    // keeps the historical -120.691 floor under ok:true.
    let silence = parse(CoreApiV1::waveform_integrated_lufs_json(
        &[0.0, 0.0],
        &[0.0, 0.0],
        48_000.0,
        1024,
    ));
    assert_eq!(silence["ok"], true, "silence: {silence}");
    let silence_lufs = silence["integrated_lufs_estimate"]
        .as_f64()
        .expect("silence estimate must be a number");
    assert!(
        (silence_lufs - (-120.691)).abs() < 0.001,
        "silence floor changed: {silence_lufs}"
    );

    // Constant 0.5 stereo: mean power 0.25 -> 10*log10(0.25) - 0.691.
    let voiced = parse(CoreApiV1::waveform_integrated_lufs_json(
        &[0.5, 0.5],
        &[0.5, 0.5],
        48_000.0,
        1024,
    ));
    assert_eq!(voiced["ok"], true, "voiced: {voiced}");
    let voiced_lufs = voiced["integrated_lufs_estimate"]
        .as_f64()
        .expect("voiced estimate must be a number");
    assert!(
        (voiced_lufs - (-6.7116)).abs() < 0.001,
        "valid-input estimate changed: {voiced_lufs}"
    );
}

#[test]
fn process_audio_rejects_gain_above_linear_cap() {
    let api = CoreApiV1::new_headless().expect("offline core should initialize");
    // Gain validation runs before any decode, but the request still requires
    // an existing input file and a .wav output path.
    let input_path = std::env::temp_dir().join(format!(
        "hirari-stable-api-gain-{}-input.wav",
        std::process::id()
    ));
    let output_path = std::env::temp_dir().join(format!(
        "hirari-stable-api-gain-{}-output.wav",
        std::process::id()
    ));
    std::fs::write(&input_path, b"placeholder").expect("input fixture must be writable");

    let mut codes = Vec::new();
    for gain_db in [24.0_f32, 7.0] {
        let result = api.process_audio(AudioProcessRequest {
            input_path: input_path.clone(),
            output_path: output_path.clone(),
            plugins: Vec::new(),
            gain_db,
        });
        codes.push(
            result
                .expect_err("gain above the linear 2.0 cap must be rejected")
                .code,
        );
    }
    let _ = std::fs::remove_file(&input_path);
    let _ = std::fs::remove_file(&output_path);

    // +24 dB is ~15.85 linear and previously clamped to 2.0 (~+6 dB) while
    // reporting success; both gains above the cap are invalid_gain now.
    assert_eq!(codes, ["invalid_gain", "invalid_gain"]);
}

#[test]
fn validated_output_bytes_rejects_empty_output() {
    let path = std::env::temp_dir().join(format!(
        "hirari-stable-api-empty-{}-output.wav",
        std::process::id()
    ));
    std::fs::write(&path, b"").expect("empty fixture must be writable");
    let empty = validated_output_bytes(&path);

    std::fs::write(&path, b"abc").expect("non-empty fixture must be writable");
    let nonempty = validated_output_bytes(&path);
    let _ = std::fs::remove_file(&path);

    assert_eq!(
        empty.expect_err("zero-byte output must fail").code,
        "render_output_empty"
    );
    assert_eq!(nonempty.expect("non-empty output must pass"), 3);
}

#[test]
fn completed_export_paths_rejects_non_string_entries() {
    let valid = completed_export_paths(&serde_json::json!({
        "ok": true,
        "completed": ["/tmp/a.wav", "b.wav"],
    }))
    .expect("string completed entries must pass");
    assert_eq!(valid, [PathBuf::from("/tmp/a.wav"), PathBuf::from("b.wav")]);

    let non_string = completed_export_paths(&serde_json::json!({
        "ok": true,
        "completed": ["/tmp/a.wav", 42],
    }))
    .expect_err("non-string completed entry must not be silently dropped");
    assert_eq!(non_string.code, "invalid_export_response");

    let missing = completed_export_paths(&serde_json::json!({"ok": true}))
        .expect_err("missing completed outputs must fail");
    assert_eq!(missing.code, "invalid_export_response");
}
