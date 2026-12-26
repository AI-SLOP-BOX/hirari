

#[test]
fn hydration_stamps_registered_manifest_onto_derived_instance() {
    // Save-side persistence: hydration rebuilds plugin_instances
    // from live tracks, so the registered manifest for the binary
    // must land on the derived instance (and survive document
    // serialization), not drop to unknown.
    let path = "/tmp/hirari-manifest-hydration.vst3";
    let buses = vec![PluginOutputBusContract {
        index: 1,
        name: "Surround".into(),
        channels: 2,
        layout: "stereo".into(),
        speaker_arrangement: 0x3,
        bus_type: "aux".into(),
        flags: 0,
    }];
    crate::project_contracts::register_plugin_output_buses(path, buses.clone());
    let layout = format!(
        r#"[{{"id":1,"name":"Keys","plugin_types":[4294967295],"plugin_state_hex":["00a1ff"],"sandbox_plugin_paths":["{path}"],"sandbox_plugin_state_hex":["00a1ff"],"regions":[]}}]"#
    );
    let document = crate::project::ProjectDocument::from_layout_json("Keys", 120.0, 48_000.0, &layout)
        .expect("layout with one sandbox slot hydrates");
    assert_eq!(document.plugin_instances.len(), 1);
    assert_eq!(document.plugin_instances[0].output_buses, buses);
    let bytes = serde_json::to_vec(&document).expect("document serializes");
    let reloaded = crate::project::ProjectDocument::from_json_bytes(&bytes)
        .expect("saved document reparses");
    assert_eq!(reloaded.plugin_instances[0].output_buses, buses);
    crate::project_contracts::register_plugin_output_buses(path, vec![]);
}

#[test]
fn plugin_vendor_round_trips_and_legacy_omission_is_byte_stable() {
    // Legacy shape: no `vendor` key at all. It parses as unreported
    // and reserializes without the key, byte-identically.
    let legacy = r#"{"instance_id":"t","format":"Vst3","bundle_path":"/Library/Audio/Plug-Ins/VST3/FooSynth.vst3","plugin_id":"FooSynth"}"#;
    let mut instance: PluginInstanceContract =
        serde_json::from_str(legacy).expect("legacy instance parses");
    assert_eq!(instance.vendor, None);
    // The legacy byte form (every always-serialized default, no
    // `vendor` key) is a serialization fixed point.
    let legacy_bytes = serde_json::to_string(&instance).unwrap();
    assert!(
        !legacy_bytes.contains("\"vendor\""),
        "an unreported vendor must not serialize: {legacy_bytes}"
    );
    let reparsed: PluginInstanceContract =
        serde_json::from_str(&legacy_bytes).expect("legacy bytes reparse");
    assert_eq!(serde_json::to_string(&reparsed).unwrap(), legacy_bytes);

    // Present vendor (with the existing always-serialized version)
    // round-trips verbatim.
    instance.vendor = Some("Acme Audio".into());
    instance.plugin_version = "2.4.1".into();
    let text = serde_json::to_string(&instance).expect("instance serializes");
    assert!(text.contains("\"vendor\":\"Acme Audio\""), "vendor must serialize: {text}");
    let reloaded: PluginInstanceContract =
        serde_json::from_str(&text).expect("vendor instance reparses");
    assert_eq!(reloaded.vendor.as_deref(), Some("Acme Audio"));
    assert_eq!(reloaded.plugin_version, "2.4.1");
}

fn vendor_validation_plugin(vendor: Option<String>) -> PluginInstanceContract {
    PluginInstanceContract {
        instance_id: "p-vendor".into(),
        track_id: 1,
        slot_index: 0,
        format: PluginFormat::Vst3,
        bundle_path: "/tmp/VendorCheck.vst3".into(),
        plugin_id: "VendorCheck".into(),
        bus_layout: vec![],
        output_buses: vec![],
        component_ids: vec![],
        input_channels: 2,
        output_channels: 2,
        sidechain_channels: 0,
        parameter_ids: vec![],
        parameter_values: vec![],
        latency_samples: 0,
        state_blob: vec![],
        gui_state: vec![],
        editor_open: false,
        bypassed: false,
        offline: false,
        quarantined: false,
        binary_hash: String::new(),
        capability: "sandbox".into(),
        vendor,
        plugin_version: String::new(),
        architecture: String::new(),
        state_schema_version: 1,
        state_generation: 0,
        kind: None,
    }
}

#[test]
fn plugin_vendor_validation_rejects_blank_control_and_overlong() {
    for accepted in [None, Some("Acme Audio".to_string())] {
        assert!(
            validate_contracts(&[vendor_validation_plugin(accepted.clone())], &[], &[], &[], &[])
                .is_ok(),
            "vendor {accepted:?} must validate"
        );
    }
    for rejected in [
        Some("  ".to_string()),
        Some("Acme\nAudio".to_string()),
        Some("Acme\0Audio".to_string()),
        Some("x".repeat(257)),
    ] {
        assert!(
            validate_contracts(&[vendor_validation_plugin(rejected.clone())], &[], &[], &[], &[])
                .is_err(),
            "vendor {rejected:?} must be refused"
        );
    }
}

#[test]
fn plugin_probe_identity_registry_merges_and_stamp_applies_precedence() {
    let path = "/tmp/hirari-vendor-registry-test.vst3";
    crate::project_contracts::clear_plugin_probe_identity(path);
    // Blank paths never register; invalid/sentinel text is unreported.
    crate::project_contracts::register_plugin_probe_identity("  ", Some("Acme"), "1.0");
    assert_eq!(crate::project_contracts::plugin_probe_identity_for_path("  "), None);
    crate::project_contracts::register_plugin_probe_identity(path, Some("unknown"), "1.0");
    let identity = crate::project_contracts::plugin_probe_identity_for_path(path)
        .expect("version-only report registers");
    assert_eq!(identity.vendor, None);
    assert_eq!(identity.version, "1.0");

    // Merge: a later version-only report must not erase the vendor.
    crate::project_contracts::register_plugin_probe_identity(path, Some("Acme Audio"), "");
    crate::project_contracts::register_plugin_probe_identity(path, None, "2.0");
    let identity = crate::project_contracts::plugin_probe_identity_for_path(path).unwrap();
    assert_eq!(identity.vendor.as_deref(), Some("Acme Audio"));
    assert_eq!(identity.version, "2.0");

    // Stamp from the registry onto a freshly derived instance.
    let placeholder = crate::project::MissingPluginPlaceholder {
        engine_host: 1,
        track_id: 1,
        slot: 0,
        placeholder_path: "builtin://hirari-missing-plugin-test".into(),
        stored_path: path.to_owned(),
        plugin_id: "VendorCheck".into(),
        binary_hash: String::new(),
        vendor: Some("Stored Vendor".into()),
        plugin_version: "9.9".into(),
        state_blob: vec![],
        gui_state: vec![],
        parameter_values: vec![],
        bypassed: false,
        reason: "test".into(),
    };
    let mut admitted = vendor_validation_plugin(None);
    admitted.bundle_path = path.to_owned();
    let mut plugins = vec![admitted.clone()];
    crate::project_contracts::stamp_plugin_probe_identities(&mut plugins, &[]);
    assert_eq!(plugins[0].vendor.as_deref(), Some("Acme Audio"), "registry stamps");
    assert_eq!(plugins[0].plugin_version, "2.0");

    // A placeholder record for the slot is authoritative over the
    // registry (the stored identity is re-emitted verbatim).
    let mut plugins = vec![admitted];
    crate::project_contracts::stamp_plugin_probe_identities(
        &mut plugins,
        std::slice::from_ref(&placeholder),
    );
    assert_eq!(plugins[0].vendor.as_deref(), Some("Stored Vendor"));
    assert_eq!(plugins[0].plugin_version, "9.9");

    // No placeholder, no registry: existing values are untouched.
    crate::project_contracts::clear_plugin_probe_identity(path);
    assert_eq!(crate::project_contracts::plugin_probe_identity_for_path(path), None);
    let mut plugins = vec![vendor_validation_plugin(Some("Kept".into()))];
    plugins[0].bundle_path = path.to_owned();
    crate::project_contracts::stamp_plugin_probe_identities(&mut plugins, &[]);
    assert_eq!(plugins[0].vendor.as_deref(), Some("Kept"));
}
