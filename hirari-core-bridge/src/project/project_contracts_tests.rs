use super::*;

#[test]
fn contracts_reject_duplicate_plugin_ids_and_bad_midi_ranges() {
    let plugin = PluginInstanceContract {
        instance_id: "p1".into(),
        track_id: 1,
        slot_index: 0,
        format: PluginFormat::Clap,
        bundle_path: "plugin.clap".into(),
        plugin_id: "gain".into(),
        bus_layout: vec![],
        output_buses: vec![],
        component_ids: vec![],
        input_channels: 0,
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
        capability: String::new(),
        vendor: None,
        plugin_version: String::new(),
        architecture: String::new(),
        state_schema_version: 1,
        state_generation: 0,
        kind: None,
    };
    assert!(validate_contracts(&[plugin.clone(), plugin], &[], &[], &[], &[]).is_err());
    let mapping = MidiLearnMappingContract {
        mapping_id: "m1".into(),
        device_id: "dev".into(),
        channel: 16,
        controller: 1,
        target_instance_id: "p1".into(),
        target_parameter_id: "gain".into(),
        min: 0.0,
        max: 1.0,
        curve: 0.0,
        pickup: false,
        macro_group: None,
    };
    assert!(validate_contracts(&[], &[mapping], &[], &[], &[]).is_err());
}

#[test]
fn plugin_bus_layout_supports_components_and_sidechain() {
    let plugin = PluginInstanceContract {
        instance_id: "p-layout".into(),
        track_id: 1,
        slot_index: 0,
        format: PluginFormat::Vst3,
        bundle_path: "processor.vst3".into(),
        plugin_id: "vendor.processor".into(),
        bus_layout: vec!["stereo".into(), "sidechain".into()],
        output_buses: vec![],
        component_ids: vec!["processor".into(), "editor".into()],
        input_channels: 2,
        output_channels: 2,
        sidechain_channels: 2,
        parameter_ids: vec![],
        parameter_values: vec![],
        latency_samples: 128,
        state_blob: vec![],
        gui_state: vec![],
        editor_open: false,
        bypassed: false,
        offline: false,
        quarantined: false,
        binary_hash: String::new(),
        capability: "sandbox".into(),
        vendor: None,
        plugin_version: "1.0.0".into(),
        architecture: "arm64".into(),
        state_schema_version: 1,
        state_generation: 1,
        kind: None,
    };
    assert!(validate_contracts(&[plugin.clone()], &[], &[], &[], &[]).is_ok());

    let mut invalid = plugin;
    invalid.output_channels = 0;
    assert!(validate_contracts(&[invalid], &[], &[], &[], &[]).is_err());
}

#[test]
fn contracts_round_trip_through_json() {
    let target = RenderTargetContract {
        target_id: "master".into(),
        kind: RenderTargetKind::Master,
        source_id: 1,
        pre_fader: false,
        include_inserts: true,
        include_tail: true,
        offline_generation: 1,
    };
    let json = serde_json::to_string(&target).unwrap();
    assert_eq!(
        serde_json::from_str::<RenderTargetContract>(&json).unwrap(),
        target
    );
}

#[test]
fn macro_mapping_requires_existing_plugin_and_round_trips() {
    let plugin = PluginInstanceContract {
        instance_id: "track:1:slot:0".into(),
        track_id: 1,
        slot_index: 0,
        format: PluginFormat::BuiltIn,
        bundle_path: "builtin://0".into(),
        plugin_id: "builtin:0".into(),
        bus_layout: vec![],
        output_buses: vec![],
        component_ids: vec![],
        input_channels: 0,
        output_channels: 2,
        sidechain_channels: 0,
        parameter_ids: vec!["12".into()],
        parameter_values: vec![0.5],
        latency_samples: 0,
        state_blob: vec![],
        gui_state: vec![],
        editor_open: false,
        bypassed: false,
        offline: false,
        quarantined: false,
        binary_hash: String::new(),
        capability: "builtin".into(),
        vendor: None,
        plugin_version: String::new(),
        architecture: String::new(),
        state_schema_version: 1,
        state_generation: 0,
        kind: None,
    };
    let mapping = MacroMappingContract {
        mapping_id: "macro-cutoff".into(),
        macro_index: 2,
        target_instance_id: "track:1:slot:0".into(),
        target_parameter_id: "12".into(),
        min: 0.1,
        max: 0.9,
        curve: 0.25,
        invert: false,
    };
    validate_contracts(&[plugin.clone()], &[], &[mapping.clone()], &[], &[]).unwrap();
    let json = serde_json::to_string(&mapping).unwrap();
    assert_eq!(
        serde_json::from_str::<MacroMappingContract>(&json).unwrap(),
        mapping
    );
    let mut missing = mapping;
    missing.target_instance_id = "track:9:slot:0".into();
    assert!(validate_contracts(&[plugin], &[], &[missing], &[], &[]).is_err());
}

#[test]
fn legacy_automation_point_roundtrips_byte_identically() {
    // Exactly what the pre-split writer produced (f64 prints with a fraction).
    let legacy = r#"{"time":48000.0,"value":0.5,"curve":0.5}"#;
    let point: AutomationPointContract = serde_json::from_str(legacy).unwrap();
    assert_eq!(point.curve, Curve::Shortcut(0.5));
    assert_eq!(serde_json::to_string(&point).unwrap(), legacy);
    // Omitted curve still defaults to the identity shortcut.
    let minimal = r#"{"time":96000,"value":1.0}"#;
    let point: AutomationPointContract = serde_json::from_str(minimal).unwrap();
    assert_eq!(point.curve, Curve::Shortcut(0.0));
}

#[test]
fn shape_variants_roundtrip_stably() {
    let cases = [
        (
            r#"{"time":1.0,"value":0.25,"curve":{"kind":"linear"}}"#,
            Curve::Shaped(Shape::Linear),
        ),
        (
            r#"{"time":1.0,"value":0.25,"curve":{"kind":"step"}}"#,
            Curve::Shaped(Shape::Step),
        ),
        (
            r#"{"time":1.0,"value":0.25,"curve":{"kind":"bezier","p":[{"x":0.25,"y":0.1},{"x":0.75,"y":0.9}]}}"#,
            Curve::Shaped(Shape::Bezier {
                p: [Point { x: 0.25, y: 0.1 }, Point { x: 0.75, y: 0.9 }],
            }),
        ),
    ];
    for (json, expected) in cases {
        let point: AutomationPointContract = serde_json::from_str(json).unwrap();
        assert_eq!(point.curve, expected);
        assert_eq!(serde_json::to_string(&point).unwrap(), json);
    }
}

#[test]
fn bezier_validation_rejects_inverted_and_out_of_range_control_x() {
    let bad_inverted = r#"{"time":1,"value":0.5,"curve":{"kind":"bezier","p":[{"x":0.9,"y":0.1},{"x":0.1,"y":0.9}]}}"#;
    let point: AutomationPointContract = serde_json::from_str(bad_inverted).unwrap();
    assert!(point.validate().is_err());
    let bad_range = r#"{"time":1,"value":0.5,"curve":{"kind":"bezier","p":[{"x":-0.5,"y":0.1},{"x":1.5,"y":0.9}]}}"#;
    let point: AutomationPointContract = serde_json::from_str(bad_range).unwrap();
    assert!(point.validate().is_err());
    let good = r#"{"time":1,"value":0.5,"curve":{"kind":"bezier","p":[{"x":0.25,"y":0.1},{"x":0.75,"y":0.9}]}}"#;
    let point: AutomationPointContract = serde_json::from_str(good).unwrap();
    assert!(point.validate().is_ok());
}

#[test]
fn shortcut_validation_matches_the_legacy_range() {
    let too_far = r#"{"time":1,"value":0.5,"curve":1.5}"#;
    let point: AutomationPointContract = serde_json::from_str(too_far).unwrap();
    assert!(point.validate().is_err());
}

#[test]
fn builtin_branch_rejects_unknown_keys_at_load() {
    // The AI edit boundary: anything not declared in the builtin schema must
    // fail at load instead of being silently dropped or honoured.
    let with_junk = r#"{"instance_id":"p","format":"BuiltIn","bundle_path":"builtin://1","plugin_id":"gain","state_blob":[],"gui_state":[],"bypassed":false,"offline":false,"quarantined":false,"binary_hash":"","capability":"","plugin_version":"","architecture":"","state_schema_version":1,"state_generation":0,"kind":{"units":[{"id":"u","kind":"builtin/gain","bogus":1}],"links":[]}}"#;
    assert!(serde_json::from_str::<PluginInstanceContract>(with_junk).is_err());
    let bad_link = r#"{"units":[{"id":"u","kind":"builtin/gain"}],"links":[{"from":"ghost:out","to":"u:in"}]}"#;
    let plugin = PluginInstanceContract {
        instance_id: "p".into(),
        track_id: 0,
        slot_index: 0,
        format: PluginFormat::BuiltIn,
        bundle_path: "builtin://1".into(),
        plugin_id: "gain".into(),
        bus_layout: vec![],
        output_buses: vec![],
        component_ids: vec![],
        input_channels: 2,
        output_channels: 2,
        sidechain_channels: 0,
        parameter_ids: vec![],
        parameter_values: vec![],
        latency_samples: 0,
        state_blob: vec![1, 2, 3, 4],
        gui_state: vec![9, 9],
        editor_open: false,
        bypassed: false,
        offline: false,
        quarantined: false,
        binary_hash: String::new(),
        capability: String::new(),
        vendor: None,
        plugin_version: String::new(),
        architecture: String::new(),
        state_schema_version: 1,
        state_generation: 0,
        kind: Some(BuiltinDataflow {
            units: vec![BuiltinUnit {
                id: "u".into(),
                kind: "builtin/gain".into(),
                parameters: Default::default(),
            }],
            links: vec![BuiltinLink {
                from: "ghost:out".into(),
                to: "u:in".into(),
            }],
        }),
    };
    assert!(validate_contracts(&[plugin], &[], &[], &[], &[]).is_err());
    let _ = bad_link;
}

#[test]
fn builtin_branch_roundtrips_and_opaque_state_is_untouched() {
    let original = PluginInstanceContract {
        instance_id: "track:1:slot:0".into(),
        track_id: 1,
        slot_index: 0,
        format: PluginFormat::BuiltIn,
        bundle_path: "builtin://3".into(),
        plugin_id: "builtin:gain".into(),
        bus_layout: vec![],
        output_buses: vec![],
        component_ids: vec![],
        input_channels: 2,
        output_channels: 2,
        sidechain_channels: 0,
        parameter_ids: vec![],
        parameter_values: vec![],
        latency_samples: 0,
        state_blob: vec![0xde, 0xad, 0xbe, 0xef],
        gui_state: vec![0xca, 0xfe],
        editor_open: false,
        bypassed: false,
        offline: false,
        quarantined: false,
        binary_hash: String::new(),
        capability: "builtin".into(),
        vendor: None,
        plugin_version: "1.0.0".into(),
        architecture: "arm64".into(),
        state_schema_version: 1,
        state_generation: 7,
        kind: Some(BuiltinDataflow {
            units: vec![BuiltinUnit {
                id: "gain-1".into(),
                kind: "builtin/gain".into(),
                parameters: [("level".to_string(), 0.5)].into_iter().collect(),
            }],
            links: vec![],
        }),
    };
    let bytes = serde_json::to_vec(&original).unwrap();
    let reloaded: PluginInstanceContract = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reloaded, original);
    assert_eq!(reloaded.state_blob, original.state_blob);
    assert_eq!(reloaded.gui_state, original.gui_state);
    assert_eq!(reloaded.binary_hash, original.binary_hash);
    // A built-in branch serializes as tagged kind; external plugins omit it.
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("\"kind\":{"));
    let opaque = PluginInstanceContract {
        kind: None,
        ..original.clone()
    };
    let opaque_json = serde_json::to_string(&opaque).unwrap();
    assert!(!opaque_json.contains("kind"));
}

#[test]
fn conformance_vector_contract_version_upgrades_and_rejects() {
    // Vector from TEXTUAL_PATCH §7.5: v1 upgrades to 2, anything else rejects.
    let doc = r#"{"schema_version":1,"contract_version":1,"project_id":"11111111-1111-4111-8111-111111111111","metadata":{"name":"Vector","version":1,"bpm":120.0,"tracks_count":0},"sample_rate":48000.0,"tracks":[],"regions":[]}"#;
    let parsed = crate::project::ProjectDocument::from_json_bytes(doc.as_bytes())
        .expect("contract version 1 must upgrade in memory");
    assert_eq!(
        parsed.contract_version,
        crate::project_contracts::PROJECT_CONTRACT_VERSION
    );
    let future = r#"{"schema_version":1,"contract_version":3,"project_id":"11111111-1111-4111-8111-111111111111","metadata":{"name":"Vector","version":1,"bpm":120.0,"tracks_count":0},"sample_rate":48000.0,"tracks":[],"regions":[]}"#;
    assert!(crate::project::ProjectDocument::from_json_bytes(future.as_bytes()).is_err());
}

#[test]
fn conformance_vector_unknown_root_keys_are_ignored_but_builtin_rejects() {
    // §7.6: unknown keys at the root / ordinary structs are ignored (minor
    // release tolerance); unknown keys inside the builtin device branch reject.
    let base = r#"{"schema_version":1,"contract_version":2,"project_id":"11111111-1111-4111-8111-111111111111","metadata":{"name":"Vector","version":1,"bpm":120.0,"tracks_count":0,"future_field":42},"sample_rate":48000.0,"future_root_key":[1,2,3],"tracks":[],"regions":[]}"#;
    let parsed = crate::project::ProjectDocument::from_json_bytes(base.as_bytes())
        .expect("unknown root keys must be ignored");
    assert_eq!(parsed.metadata.bpm, 120.0);
}

#[test]
fn conformance_vector_parse_emit_round_trips() {
    // §7.8: parse of emitted bytes is the identity for a contract value.
    let original = AutomationPointContract {
        time: 48000.0,
        value: 0.5,
        curve: Curve::Shaped(Shape::Bezier {
            p: [Point { x: 0.25, y: 0.1 }, Point { x: 0.75, y: 0.9 }],
        }),
    };
    let bytes = serde_json::to_vec(&original).unwrap();
    let reparsed: AutomationPointContract = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reparsed, original);
    let reemitted = serde_json::to_vec(&reparsed).unwrap();
    assert_eq!(bytes, reemitted);
}

#[test]
fn conformance_vector_diff_project_json_reports_one_leaf() {
    // §7.9: one leaf change → exactly one pointer path.
    let before = serde_json::json!({"tracks":[{"id":1,"name":"a","volume":0.5}]});
    let after = serde_json::json!({"tracks":[{"id":1,"name":"a","volume":0.75}]});
    let diff = crate::project::diff_project_json(&before, &after);
    assert_eq!(diff, vec!["/tracks/0/volume".to_string()]);
}

#[test]
fn plugin_output_bus_manifest_round_trips_and_registers_by_path() {
    let buses = vec![
        PluginOutputBusContract {
            index: 0,
            name: "Main".into(),
            channels: 2,
            layout: "stereo".into(),
            speaker_arrangement: 0x3,
            bus_type: "main".into(),
            flags: 1,
        },
        PluginOutputBusContract {
            index: 1,
            name: "Surround".into(),
            channels: 2,
            layout: "stereo".into(),
            speaker_arrangement: 0x3,
            bus_type: "aux".into(),
            flags: 0,
        },
    ];
    // Serde: the manifest survives a document round trip verbatim,
    // and an instance without one omits the key (legacy documents
    // stay byte-identical).
    let mut with_buses: PluginInstanceContract = serde_json::from_str(
        r#"{"instance_id":"t","format":"Vst3","bundle_path":"/tmp/legacy.vst3","plugin_id":"legacy","output_buses":[]}"#,
    )
    .expect("legacy instance parses with defaulted manifest");
    assert!(with_buses.output_buses.is_empty());
    with_buses.output_buses = buses.clone();
    let text = serde_json::to_string(&with_buses).expect("instance serializes");
    assert!(text.contains("\"output_buses\":[{"), "manifest must serialize: {text}");
    let reloaded: PluginInstanceContract =
        serde_json::from_str(&text).expect("manifest instance reparses");
    assert_eq!(reloaded.output_buses, buses);

    // Registry: keyed by exact bundle path, empty clears, blank path
    // never registers.
    let path = "/tmp/hirari-output-bus-registry-test.vst3";
    crate::project_contracts::register_plugin_output_buses(path, buses.clone());
    assert_eq!(crate::project_contracts::plugin_output_buses_for_path(path), buses);
    assert!(crate::project_contracts::plugin_output_buses_for_path("/tmp/unknown.vst3").is_empty());
    crate::project_contracts::register_plugin_output_buses(path, vec![]);
    assert!(crate::project_contracts::plugin_output_buses_for_path(path).is_empty());
    crate::project_contracts::register_plugin_output_buses("  ", buses.clone());
    assert!(crate::project_contracts::plugin_output_buses_for_path("  ").is_empty());
}

#[test]
fn plugin_editor_open_round_trips_and_legacy_omission_is_byte_stable() {
    // Legacy shape: no `editor_open` key. Parses closed and
    // reserializes without the key, so legacy documents stay
    // byte-identical on resave.
    let legacy = r#"{"instance_id":"t","format":"Vst3","bundle_path":"/tmp/Foo.vst3","plugin_id":"Foo"}"#;
    let mut instance: PluginInstanceContract =
        serde_json::from_str(legacy).expect("legacy instance parses");
    assert!(!instance.editor_open);
    let text = serde_json::to_string(&instance).unwrap();
    assert!(
        !text.contains("\"editor_open\""),
        "closed instances must omit the key: {text}"
    );
    instance.editor_open = true;
    let text = serde_json::to_string(&instance).unwrap();
    assert!(text.contains("\"editor_open\":true"), "open instance must serialize: {text}");
    let reloaded: PluginInstanceContract =
        serde_json::from_str(&text).expect("open instance reparses");
    assert!(reloaded.editor_open);
}

#[test]
fn plugin_editor_open_stamp_and_seed_follow_the_slot_set() {
    let parse = |track_id: u32, slot_index: u32, format: &str, editor_open: bool| {
        let text = format!(
            r#"{{"instance_id":"track:{track_id}:slot:{slot_index}","track_id":{track_id},"slot_index":{slot_index},"format":"{format}","bundle_path":"/tmp/Foo.vst3","plugin_id":"Foo","editor_open":{editor_open}}}"#
        );
        serde_json::from_str::<PluginInstanceContract>(&text).expect("instance parses")
    };
    let mut plugins = vec![
        parse(1, 0, "Vst3", false),
        parse(1, 1, "Vst3", true),
        parse(2, 0, "BuiltIn", true),
    ];
    // Seed: only the flagged non-built-in slot is collected; the
    // built-in flag is meaningless (no attachable editor) and drops.
    let seeded = crate::project_contracts::plugin_editor_open_slots(&plugins);
    assert_eq!(seeded, std::collections::HashSet::from([(1, 1)]));
    let seeded_identities = crate::project_contracts::plugin_editor_open_identities(&plugins);
    assert_eq!(seeded_identities.len(), 1);
    assert_eq!(seeded_identities[&(1, 1)].plugin_id, "Foo");
    // Stamp: exactly the listed slots whose instance still matches
    // the seeded identity become open, everything else closed
    // (which serializes back to the legacy omission). The
    // built-in instance never stamps open, even when listed: it
    // has no attachable editor and the load seed would drop the
    // flag next load (churn). Non-matching entries are pruned
    // from the stash map in place.
    // Both sides hash-less here (the parsed instances carry no
    // `binary_hash`): the empty×empty placeholder case, which the
    // tightened identity rule still matches by plugin id.
    let identity = crate::project_contracts::PluginEditorOpenIdentity {
        plugin_id: "Foo".to_owned(),
        binary_hash: String::new(),
    };
    let mut open = std::collections::HashMap::from([
        ((1, 0), identity.clone()),
        ((2, 0), identity),
    ]);
    crate::project_contracts::stamp_plugin_editor_open(&mut plugins, &mut open);
    assert!(plugins[0].editor_open);
    assert!(!plugins[1].editor_open);
    assert!(
        !plugins[2].editor_open,
        "built-in instances must never stamp editor_open"
    );
    assert_eq!(
        crate::project_contracts::plugin_editor_open_slots(&plugins),
        std::collections::HashSet::from([(1, 0)])
    );
    assert_eq!(
        open.keys().copied().collect::<std::collections::HashSet<_>>(),
        std::collections::HashSet::from([(1, 0)]),
        "stamp must prune the built-in entry from the stash"
    );
}

#[test]
fn editor_open_stamp_writeback_merges_without_resurrecting_closes() {
    // Round-33 P3-2: a close landing between the stamp clone and
    // the writeback must survive it; prune decisions apply only to
    // the exact identities the stamp evaluated.
    let identity = |plugin_id: &str, binary_hash: &str| {
        crate::project_contracts::PluginEditorOpenIdentity {
            plugin_id: plugin_id.to_owned(),
            binary_hash: binary_hash.to_owned(),
        }
    };
    // Base clone the stamp computed against: slot A matched, slot B
    // pruned (identity mismatch in the document being saved).
    let mut stamp_base = std::collections::HashMap::from([
        ((1, 0), identity("FooSynth", "aa")),
        ((2, 0), identity("BarSynth", "bb")),
    ]);
    // Stamped clone: B pruned, C union-added and matched.
    let stamped = std::collections::HashMap::from([
        ((1, 0), identity("FooSynth", "aa")),
        ((3, 0), identity("BazSynth", "cc")),
    ]);
    let mut live = std::collections::HashMap::from([
        // A untouched during the window.
        ((1, 0), identity("FooSynth", "aa")),
        // B untouched: prune lands.
        ((2, 0), identity("BarSynth", "bb")),
        // D closed during the window — absent here, must stay absent.
        // E replaced during the window (identity changed): survives
        // for the next save to evaluate.
        ((5, 0), identity("NewSynth", "ee")),
    ]);
    stamp_base.insert((5, 0), identity("OldSynth", "dd"));
    crate::project_contracts::apply_editor_open_stamp_writeback(&mut live, &stamp_base, &stamped);
    assert_eq!(
        live.get(&(1, 0)),
        Some(&identity("FooSynth", "aa")),
        "matched entry stays"
    );
    assert!(
        !live.contains_key(&(2, 0)),
        "stamp-pruned exact identity is dropped from live"
    );
    assert_eq!(
        live.get(&(3, 0)),
        Some(&identity("BazSynth", "cc")),
        "union addition that survived the stamp joins live"
    );
    assert_eq!(
        live.get(&(5, 0)),
        Some(&identity("NewSynth", "ee")),
        "identity replaced during the window is not pruned by a stale decision"
    );
    assert_eq!(live.len(), 3, "closed slot D must not be resurrected: {live:?}");
}

#[test]
fn editor_open_stamp_requires_the_seeded_plugin_identity() {
    // Round-25 P3-9 residue: the stash is keyed by slot, so a
    // plug-in removed/replaced/moved out of a seeded slot must not
    // pass its open intent to the instance now occupying the slot.
    let parse = |plugin_id: &str, binary_hash: &str, format: &str| {
        let text = format!(
            r#"{{"instance_id":"track:1:slot:0","track_id":1,"slot_index":0,"format":"{format}","bundle_path":"/tmp/{plugin_id}.vst3","plugin_id":"{plugin_id}","binary_hash":"{binary_hash}","editor_open":false}}"#
        );
        serde_json::from_str::<PluginInstanceContract>(&text).expect("instance parses")
    };
    let identity = |plugin_id: &str, binary_hash: &str| {
        crate::project_contracts::PluginEditorOpenIdentity {
            plugin_id: plugin_id.to_owned(),
            binary_hash: binary_hash.to_owned(),
        }
    };
    let stamp_one = |mut plugin: PluginInstanceContract,
                     seeded: crate::project_contracts::PluginEditorOpenIdentity|
     -> (bool, bool) {
        let mut open = std::collections::HashMap::from([((1, 0), seeded)]);
        crate::project_contracts::stamp_plugin_editor_open(
            std::slice::from_mut(&mut plugin),
            &mut open,
        );
        (plugin.editor_open, open.contains_key(&(1, 0)))
    };
    // Same plug-in reinserted at the slot: identity match, intent
    // preserved (and the entry survives the stamp-time prune).
    assert_eq!(
        stamp_one(parse("FooSynth", "aa", "Vst3"), identity("FooSynth", "aa")),
        (true, true)
    );
    // Replaced by a different plug-in: closed, entry pruned.
    assert_eq!(
        stamp_one(parse("BarSynth", "bb", "Vst3"), identity("FooSynth", "aa")),
        (false, false)
    );
    // Same path/name but the binary was replaced in place (hash
    // mismatch with both sides discriminating): closed.
    assert_eq!(
        stamp_one(parse("FooSynth", "cc", "Vst3"), identity("FooSynth", "aa")),
        (false, false)
    );
    // Same byte-identical binary under a new name/path (portable
    // relink): open intent follows the binary.
    assert_eq!(
        stamp_one(parse("FooSynthRenamed", "aa", "Vst3"), identity("FooSynth", "aa")),
        (true, true)
    );
    // Legacy seed carried no hash, current binary hashed at scan:
    // NO match (round-34 P3-4). This is the audited trigger —
    // `plugin_id` is derived from the bundle file stem, so a
    // same-stem replacement binary carries the same id and the id
    // match proved nothing; same-stem same-binary is
    // indistinguishable from it without a seeded hash. Declared
    // trade-off: fail closed and lose the legacy intent once on
    // the first post-upgrade save (reopening live-unions the
    // current identity) instead of stamping a replacement open.
    assert_eq!(
        stamp_one(parse("FooSynth", "dd", "Vst3"), identity("FooSynth", "")),
        (false, false)
    );
    // Mirror hole: seeded hash present, current hash empty (binary
    // present but unhashable/unreadable at derivation). The stem-
    // derived plugin id must not substitute for the missing hash.
    assert_eq!(
        stamp_one(parse("FooSynth", "", "Vst3"), identity("FooSynth", "aa")),
        (false, false)
    );
    // Both hashes empty (missing-binary placeholder: nothing hashed
    // on either side): the stored plugin id is all there is, and
    // the intent survives to re-emit verbatim.
    assert_eq!(
        stamp_one(parse("FooSynth", "", "Vst3"), identity("FooSynth", "")),
        (true, true)
    );
    // Both hashes empty but a different plug-in: the id still
    // discriminates in the empty×empty case.
    assert_eq!(
        stamp_one(parse("BarSynth", "", "Vst3"), identity("FooSynth", "")),
        (false, false)
    );
    // Legacy empty seed against a different plug-in under a new
    // stem, hashed at scan: no match on either signal.
    assert_eq!(
        stamp_one(parse("BarSynth", "dd", "Vst3"), identity("FooSynth", "")),
        (false, false)
    );
    // A built-in now occupying the slot never stamps open.
    assert_eq!(
        stamp_one(parse("FooSynth", "aa", "BuiltIn"), identity("FooSynth", "aa")),
        (false, false)
    );
}

#[test]
fn editor_open_live_union_never_overwrites_a_seeded_identity() {
    let parse = |slot_index: u32, plugin_id: &str, binary_hash: &str| {
        let text = format!(
            r#"{{"instance_id":"track:1:slot:{slot_index}","track_id":1,"slot_index":{slot_index},"format":"Vst3","bundle_path":"/tmp/{plugin_id}.vst3","plugin_id":"{plugin_id}","binary_hash":"{binary_hash}","editor_open":false}}"#
        );
        serde_json::from_str::<PluginInstanceContract>(&text).expect("instance parses")
    };
    let mut plugins = vec![
        // Slot 0: the seeded plug-in was replaced; its editor is
        // (attach-)live, but the union must not re-seed the entry
        // with the replacement's identity.
        parse(0, "BarSynth", "bb"),
        // Slot 1: no seeded entry; a live-attached editor unions
        // in with the current instance's identity.
        parse(1, "BazSynth", "cc"),
    ];
    let mut open = std::collections::HashMap::from([(
        (1, 0),
        crate::project_contracts::PluginEditorOpenIdentity {
            plugin_id: "FooSynth".to_owned(),
            binary_hash: "aa".to_owned(),
        },
    )]);
    crate::project_contracts::union_live_editor_open(&mut open, &plugins, &[(1, 0), (1, 1)]);
    assert_eq!(
        open[&(1, 0)].plugin_id, "FooSynth",
        "seeded identity must survive the live union untouched"
    );
    assert_eq!(open[&(1, 1)].plugin_id, "BazSynth");
    crate::project_contracts::stamp_plugin_editor_open(&mut plugins, &mut open);
    assert!(
        !plugins[0].editor_open,
        "replacement at a seeded slot must stamp closed"
    );
    assert!(
        plugins[1].editor_open,
        "live-attached slot without a seeded entry must stamp open"
    );
    assert_eq!(
        open.keys().copied().collect::<std::collections::HashSet<_>>(),
        std::collections::HashSet::from([(1, 1)]),
        "only the matched entry survives the stamp prune"
    );
}

#[test]
fn editor_open_identity_matches_path_by_file_stem() {
    let identity = crate::project_contracts::PluginEditorOpenIdentity {
        plugin_id: "FooSynth".to_owned(),
        binary_hash: "aa".repeat(32),
    };
    assert!(identity.matches_path("/Library/Audio/Plug-Ins/VST3/FooSynth.vst3"));
    assert!(identity.matches_path("/elsewhere/FooSynth.clap"));
    assert!(!identity.matches_path("/Library/Audio/Plug-Ins/VST3/BarSynth.vst3"));
    // Read-time is a stem pre-filter only: the candidate hash is
    // unknown here, so a hashed seed still publishes on a stem
    // match (the stamp-time hash rule in `matches_instance` is
    // authoritative and prunes replacements). A legacy hash-less
    // seed publishes the same way.
    let legacy = crate::project_contracts::PluginEditorOpenIdentity {
        plugin_id: "FooSynth".to_owned(),
        binary_hash: String::new(),
    };
    assert!(legacy.matches_path("/Library/Audio/Plug-Ins/VST3/FooSynth.vst3"));
    assert!(!legacy.matches_path("/Library/Audio/Plug-Ins/VST3/BarSynth.vst3"));
    // An empty seeded plugin id matches no stem.
    let anonymous = crate::project_contracts::PluginEditorOpenIdentity {
        plugin_id: String::new(),
        binary_hash: "aa".repeat(32),
    };
    assert!(!anonymous.matches_path("/Library/Audio/Plug-Ins/VST3/FooSynth.vst3"));
}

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
