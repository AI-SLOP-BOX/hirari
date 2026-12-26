/// Cap on manifest entries accepted from one probe document. Real
/// plug-ins report a handful of output buses; anything past this is
/// a malformed probe payload, not a wider instrument.
const MAX_PROBE_OUTPUT_BUSES: usize = 64;

/// Parses the `output_buses` manifest array out of one worker
/// `--params` probe document (the probe consumer for the batch-281
/// discovery field). Malformed entries are skipped, never guessed:
/// a missing/non-array field, non-object entries, and over-long
/// strings yield no buses for that entry. Buses keep probe order;
/// an entry without a numeric `index` uses its array position.
pub(crate) fn parse_plugin_output_buses(
    probe_json: &str,
) -> Vec<crate::project_contracts::PluginOutputBusContract> {
    use crate::project_contracts::PluginOutputBusContract;
    let clean_text = |value: &serde_json::Value, key: &str| -> String {
        let text = value.get(key).and_then(serde_json::Value::as_str).unwrap_or_default();
        text.chars()
            .filter(|character| *character != '\0')
            .take(256)
            .collect::<String>()
            .trim()
            .to_owned()
    };
    let Ok(document) = serde_json::from_str::<serde_json::Value>(probe_json) else {
        return Vec::new();
    };
    let Some(entries) = document.get("output_buses").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut buses = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        if buses.len() >= MAX_PROBE_OUTPUT_BUSES {
            break;
        }
        if !entry.is_object() {
            continue;
        }
        let index = entry
            .get("index")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(position as u32);
        buses.push(PluginOutputBusContract {
            index,
            name: clean_text(entry, "name"),
            channels: entry
                .get("channels")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
            layout: clean_text(entry, "layout"),
            speaker_arrangement: entry
                .get("speaker_arrangement")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
            bus_type: clean_text(entry, "bus_type"),
            flags: entry
                .get("flags")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
        });
    }
    buses
}

/// Parses the descriptor `vendor`/`version` identity out of one
/// worker `--params` probe document (the probe consumer for the
/// fields `apply_probe_metadata` copies into catalog records).
/// Absent, non-string, blank, over-long, or control-carrying values
/// report unreported — never a guess — mirroring the catalog's
/// rules, with the contract registry's cleaning as the final gate.
pub(crate) fn parse_plugin_probe_identity(
    probe_json: &str,
) -> crate::project_contracts::PluginProbeIdentity {
    let text = |document: &serde_json::Value, key: &str| -> Option<String> {
        document
            .get(key)
            .and_then(serde_json::Value::as_str)
            .and_then(crate::project_contracts::clean_plugin_probe_identity_text)
    };
    let Ok(document) = serde_json::from_str::<serde_json::Value>(probe_json) else {
        return crate::project_contracts::PluginProbeIdentity::default();
    };
    crate::project_contracts::PluginProbeIdentity {
        vendor: text(&document, "vendor"),
        version: text(&document, "version").unwrap_or_default(),
        // The probe document carries no hash of its own binary; the
        // registration site binds the catalog-computed hash instead.
        binary_hash: None,
    }
}

/// One planned aux binding from [`plan_aux_output_bindings`]:
/// manifest bus `bus_index` (1..=4) lands on a new aux track named
/// `name`, or on `existing_destination` when a live binding for that
/// bus still points at a track that exists (the idempotent re-run).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AuxOutputPlan {
    pub bus_index: u32,
    pub name: String,
    pub existing_destination: Option<u32>,
}

/// Sanitizes a plug-in label for aux track names: control characters
/// stripped, trimmed, capped at 48 chars, never empty (snapshot
/// display name, else bundle file stem, else `Plugin`).
fn aux_output_plugin_label(display_name: &str, path: &str) -> String {
    let clean = |text: &str| -> String {
        text.chars()
            .filter(|character| !character.is_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(48)
            .collect()
    };
    let named = clean(display_name);
    if !named.is_empty() {
        return named;
    }
    let stem = std::path::Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stemmed = clean(&stem);
    if !stemmed.is_empty() {
        return stemmed;
    }
    "Plugin".to_owned()
}

/// Plans ENABLE OUTPUTS over one probed manifest. Only exactly-stereo
/// aux buses within the staged plane cap (`1..=4`) are usable this
/// wave — non-stereo buses stage silence by design (protocol v15),
/// and buses past the cap have no plane. Refusals are named codes,
/// never guesses: an empty manifest is `output_buses_unknown` (the
/// probe answered nothing), a manifest with no usable aux bus is
/// `plugin_no_aux_outputs`.
pub(crate) fn plan_aux_output_bindings(
    manifest: &[crate::project_contracts::PluginOutputBusContract],
    existing: &[crate::project_contracts::AuxOutputBinding],
    plugin_label: &str,
    dest_exists: &dyn Fn(u32) -> bool,
) -> Result<Vec<AuxOutputPlan>, &'static str> {
    use crate::project_contracts::MAX_AUX_ROUTE_BUS_INDEX;
    if manifest.is_empty() {
        return Err("output_buses_unknown");
    }
    let mut plans: Vec<AuxOutputPlan> = Vec::new();
    for bus in manifest {
        if bus.index == 0
            || bus.index > MAX_AUX_ROUTE_BUS_INDEX
            || bus.channels != 2
            || plans.iter().any(|plan| plan.bus_index == bus.index)
        {
            continue;
        }
        let existing_destination = existing
            .iter()
            .find(|binding| {
                binding.source_bus_index == bus.index
                    && dest_exists(binding.destination_track_id)
            })
            .map(|binding| binding.destination_track_id);
        plans.push(AuxOutputPlan {
            bus_index: bus.index,
            name: format!("{plugin_label} Out {}", bus.index + 1),
            existing_destination,
        });
    }
    if plans.is_empty() {
        return Err("plugin_no_aux_outputs");
    }
    Ok(plans)
}

/// Restores one engine's aux-binding registry to `snapshot` (the set
/// captured before an ENABLE OUTPUTS attempt): clears any bindings
/// the attempt registered and re-registers the snapshot. ENABLE
/// failure cleanup uses it so bindings registered by earlier plans in
/// the same call cannot survive pointing at aux tracks the failure
/// path just removed, while bindings that existed before the call
/// survive verbatim. Returns false when a snapshot binding is
/// refused (they were live before the call, so this is a registry
/// invariant breach, not a user error).
pub(crate) fn restore_aux_output_bindings_for_engine(
    engine_key: usize,
    snapshot: &[crate::project_contracts::AuxOutputBinding],
) -> bool {
    if engine_key == 0 {
        return snapshot.is_empty();
    }
    crate::project_contracts::clear_aux_output_bindings_for_engine(engine_key);
    for binding in snapshot {
        if !crate::project_contracts::register_aux_output_binding(*binding) {
            return false;
        }
    }
    true
}include!("openutau_project_state_json.rs");
include!("set_openutau_tuning.rs");


#[cfg(test)]
mod registry_snapshot_diagnostic_tests {
    #[test]
    fn registry_snapshot_json_reports_the_blocklist_shape() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let value: serde_json::Value =
            serde_json::from_str(&core.registry_snapshot_json()).expect("snapshot parses");
        assert_eq!(value.get("ok").and_then(serde_json::Value::as_bool), Some(true));
        assert_eq!(
            value.get("operation").and_then(serde_json::Value::as_str),
            Some("plugin_registry_snapshot")
        );
        for key in [
            "registered_count",
            "plugins",
            "blacklisted_ids",
            "failed_scans",
            "blocklist",
            "quarantined_hashes",
            "blacklist_entries",
        ] {
            assert!(value.get(key).is_some(), "snapshot must carry {key}: {value}");
        }
        assert!(value["blacklisted_ids"].is_array());
        assert!(value["blocklist"].is_array());
        assert!(value["quarantined_hashes"].is_array());
        assert!(value["blacklist_entries"].is_array());
    }

    #[test]
    fn blacklist_entries_list_in_snapshot_and_clear_by_fingerprint_removes_them() {
        let core = crate::HirariCore::new().expect("core must initialize");
        // Seed the process-wide scan-cache blacklist through its
        // record-failure export (the store's own admission path) with
        // a uniquely-named fake binary, so the fingerprint — a hash
        // of path + contents — cannot collide with any other entry
        // the shared store may hold on this machine.
        let directory = std::env::temp_dir().join(format!(
            "hirari-blacklist-snapshot-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory");
        let plugin = directory.join("ScanCacheFake.clap");
        std::fs::write(&plugin, b"hirari fake scan-cache blacklist entry\n")
            .expect("fake plugin must write");
        let canonical = std::fs::canonicalize(&plugin).expect("fake plugin must canonicalize");
        let path_text = canonical.to_string_lossy().into_owned();
        let fingerprint = crate::plugin_fingerprint::fingerprint_path(&canonical)
            .expect("fake plugin must fingerprint");
        assert!(
            unsafe {
                crate::plugin_blacklist::hirari_plugin_scan_cache_record_failure(
                    path_text.as_ptr(),
                    path_text.len(),
                    17,
                )
            },
            "seeding the scan-cache blacklist must persist"
        );

        let seeded: serde_json::Value =
            serde_json::from_str(&core.registry_snapshot_json()).expect("snapshot parses");
        let entries = seeded["blacklist_entries"]
            .as_array()
            .expect("blacklist_entries array");
        let entry = entries
            .iter()
            .find(|entry| {
                entry.get("fingerprint").and_then(serde_json::Value::as_u64)
                    == Some(fingerprint)
            })
            .unwrap_or_else(|| panic!("seeded entry must list: {seeded}"));
        assert_eq!(
            entry.get("path").and_then(serde_json::Value::as_str),
            Some(path_text.as_str()),
            "the stored path lists verbatim: {entry}"
        );
        assert_eq!(
            entry.get("reason").and_then(serde_json::Value::as_u64),
            Some(17),
            "the stored numeric reason lists verbatim: {entry}"
        );

        let cleared: serde_json::Value = serde_json::from_str(
            &core.clear_blacklist_fingerprint_diagnostic_json(&fingerprint.to_string()),
        )
        .expect("diagnostic parses");
        assert_eq!(cleared.get("ok").and_then(serde_json::Value::as_bool), Some(true));
        assert_eq!(
            cleared.get("cleared").and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            cleared
                .get("removed_count")
                .and_then(serde_json::Value::as_u64),
            Some(1)
        );

        let after: serde_json::Value =
            serde_json::from_str(&core.registry_snapshot_json()).expect("snapshot parses");
        let after_entries = after["blacklist_entries"]
            .as_array()
            .expect("blacklist_entries array");
        assert!(
            !after_entries.iter().any(|entry| {
                entry.get("fingerprint").and_then(serde_json::Value::as_u64)
                    == Some(fingerprint)
            }),
            "the cleared entry must leave the snapshot: {after}"
        );

        // Clearing again is a no-op success.
        let again: serde_json::Value = serde_json::from_str(
            &core.clear_blacklist_fingerprint_diagnostic_json(&fingerprint.to_string()),
        )
        .expect("diagnostic parses");
        assert_eq!(again.get("ok").and_then(serde_json::Value::as_bool), Some(true));
        assert_eq!(
            again.get("cleared").and_then(serde_json::Value::as_bool),
            Some(false)
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn clear_blacklist_fingerprint_diagnostic_rejects_junk() {
        let core = crate::HirariCore::new().expect("core must initialize");
        for junk in ["", "nope", "-1", "1.5", "99999999999999999999999"] {
            let response: serde_json::Value = serde_json::from_str(
                &core.clear_blacklist_fingerprint_diagnostic_json(junk),
            )
            .expect("diagnostic parses");
            assert_eq!(
                response.get("ok").and_then(serde_json::Value::as_bool),
                Some(false),
                "junk fingerprint {junk:?} must refuse: {response}"
            );
            assert_eq!(
                response.get("code").and_then(serde_json::Value::as_str),
                Some("plugin_blacklist_clear_failed")
            );
        }
    }

    #[test]
    fn probe_output_bus_manifest_parses_and_rejects_malformed_entries() {
        let probe = r#"{"parameters":[],"output_buses":[
            {"index":0,"name":"Main","channels":2,"layout":"stereo","speaker_arrangement":3,"bus_type":"main","flags":1},
            {"index":1,"name":"Surround","channels":2,"layout":"stereo","speaker_arrangement":3,"bus_type":"aux","flags":0},
            "junk",
            {"name":"NoIndex","channels":1,"layout":"mono","speaker_arrangement":4,"bus_type":"aux","flags":2}
        ]}"#;
        let buses = crate::parse_plugin_output_buses(probe);
        assert_eq!(buses.len(), 3, "non-object entry is skipped, rest parse");
        assert_eq!(buses[0].index, 0);
        assert_eq!(buses[0].name, "Main");
        assert_eq!(buses[0].layout, "stereo");
        assert_eq!(buses[0].speaker_arrangement, 3);
        assert_eq!(buses[0].bus_type, "main");
        assert_eq!(buses[1].bus_type, "aux");
        assert_eq!(buses[2].index, 3, "missing index falls back to array position");
        assert_eq!(buses[2].channels, 1);
        // Absent/empty/malformed probes report unknown, never buses.
        assert!(crate::parse_plugin_output_buses(r#"{"parameters":[]}"#).is_empty());
        assert!(crate::parse_plugin_output_buses(r#"{"output_buses":[]}"#).is_empty());
        assert!(crate::parse_plugin_output_buses("not json").is_empty());
        assert!(crate::parse_plugin_output_buses("").is_empty());
    }

    #[test]
    fn probe_identity_parses_vendor_version_and_never_guesses() {
        let identity =
            crate::parse_plugin_probe_identity(r#"{"vendor":"Acme Audio","version":"2.4.1"}"#);
        assert_eq!(identity.vendor.as_deref(), Some("Acme Audio"));
        assert_eq!(identity.version, "2.4.1");
        // Absent/empty/malformed/sentinel probes report unreported.
        for probe in [
            r#"{"parameters":[]}"#,
            r#"{"vendor":"","version":""}"#,
            r#"{"vendor":"unknown","version":"unknown"}"#,
            r#"{"vendor":7,"version":null}"#,
            "not json",
            "",
        ] {
            let identity = crate::parse_plugin_probe_identity(probe);
            assert_eq!(identity.vendor, None, "probe {probe:?} must not report a vendor");
            assert_eq!(identity.version, "", "probe {probe:?} must not report a version");
        }
        // Control-carrying and over-long values are dropped, not kept.
        let control = crate::parse_plugin_probe_identity("{\"vendor\":\"Acme\\nAudio\"}");
        assert_eq!(control.vendor, None);
        let overlong =
            crate::parse_plugin_probe_identity(&format!(r#"{{"vendor":"{}"}}"#, "x".repeat(257)));
        assert_eq!(overlong.vendor, None);
    }

    #[test]
    fn output_bus_diagnostic_without_sandbox_slot_reports_unavailable() {
        let core = crate::HirariCore::new().expect("core must initialize");
        for response in [
            core.plugin_output_buses_diagnostic_json(1, 0),
            core.plugin_output_buses_reprobe_diagnostic_json(1, 0),
        ] {
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("diagnostic parses");
            assert_eq!(value.get("ok").and_then(serde_json::Value::as_bool), Some(false));
            assert_eq!(
                value.get("code").and_then(serde_json::Value::as_str),
                Some("sandbox_slot_unavailable")
            );
            assert_eq!(
                value.get("output_buses").and_then(serde_json::Value::as_array).map(Vec::len),
                Some(0)
            );
            assert_eq!(
                value.get("routing").and_then(serde_json::Value::as_str),
                Some("not_yet_routed"),
                "manifest wave must not claim routing: {response}"
            );
        }
    }

    #[test]
    fn clear_quarantine_hash_diagnostic_rejects_junk_and_absent_hashes() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let junk =
            serde_json::from_str::<serde_json::Value>(&core.clear_quarantine_hash_diagnostic_json("nope"))
                .expect("diagnostic parses");
        assert_eq!(junk.get("ok").and_then(serde_json::Value::as_bool), Some(false));

        // A well-formed hash that was never quarantined clears
        // nothing and still succeeds (no store write happens).
        let absent = format!("{}0", "a".repeat(63));
        let absent_response: serde_json::Value = serde_json::from_str(
            &core.clear_quarantine_hash_diagnostic_json(&absent),
        )
        .expect("diagnostic parses");
        assert_eq!(
            absent_response.get("ok").and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            absent_response
                .get("cleared")
                .and_then(serde_json::Value::as_bool),
            Some(false)
        );
    }

    fn bus(index: u32, channels: u32) -> crate::project_contracts::PluginOutputBusContract {
        crate::project_contracts::PluginOutputBusContract {
            index,
            name: String::new(),
            channels,
            layout: if channels == 2 {
                "stereo".to_owned()
            } else {
                "custom".to_owned()
            },
            speaker_arrangement: 3,
            bus_type: if index == 0 {
                "main".to_owned()
            } else {
                "aux".to_owned()
            },
            flags: 0,
        }
    }

    #[test]
    fn enable_outputs_planner_selects_stereo_aux_buses_within_the_plane_cap() {
        let manifest = vec![
            bus(0, 2),
            bus(1, 2),
            bus(2, 6),
            bus(3, 2),
            bus(4, 2),
            bus(5, 2),
            bus(1, 2),
        ];
        let plans = crate::plan_aux_output_bindings(&manifest, &[], "Keys", &|_| false)
            .expect("stereo aux buses plan");
        let planned: Vec<(u32, &str)> = plans
            .iter()
            .map(|plan| (plan.bus_index, plan.name.as_str()))
            .collect();
        assert_eq!(
            planned,
            vec![
                (1, "Keys Out 2"),
                (3, "Keys Out 4"),
                (4, "Keys Out 5"),
            ],
            "mono/multichannel, past-cap, and duplicate buses never plan: {plans:?}"
        );
        assert!(plans.iter().all(|plan| plan.existing_destination.is_none()));
    }

    #[test]
    fn enable_outputs_planner_refuses_unknown_and_auxless_manifests() {
        assert_eq!(
            crate::plan_aux_output_bindings(&[], &[], "Keys", &|_| true),
            Err("output_buses_unknown"),
            "an empty probe answer is unknown, never guessed"
        );
        assert_eq!(
            crate::plan_aux_output_bindings(&[bus(0, 2)], &[], "Keys", &|_| true),
            Err("plugin_no_aux_outputs"),
            "a main-only plug-in has nothing to enable"
        );
        assert_eq!(
            crate::plan_aux_output_bindings(&[bus(0, 2), bus(1, 1)], &[], "Keys", &|_| true),
            Err("plugin_no_aux_outputs"),
            "a mono aux bus stages silence this wave and does not plan"
        );
    }

    #[test]
    fn enable_outputs_planner_reuses_live_bindings_and_replans_dead_ones() {
        let manifest = vec![bus(0, 2), bus(1, 2), bus(2, 2)];
        let existing = vec![
            crate::project_contracts::AuxOutputBinding {
                engine_key: 1,
                source_track_id: 7,
                plugin_index: 0,
                source_bus_index: 1,
                destination_track_id: 21,
                gain: 1.0,
            },
            crate::project_contracts::AuxOutputBinding {
                engine_key: 1,
                source_track_id: 7,
                plugin_index: 0,
                source_bus_index: 2,
                destination_track_id: 22,
                gain: 1.0,
            },
        ];
        // Track 22 was removed: its bus replans as a creation while
        // the live binding is reused (second ENABLE run = no-op).
        let plans = crate::plan_aux_output_bindings(
            &manifest,
            &existing,
            "Keys",
            &|dest: u32| dest == 21,
        )
        .expect("plans");
        assert_eq!(plans[0].existing_destination, Some(21));
        assert_eq!(plans[1].existing_destination, None);
        assert_eq!(plans[1].name, "Keys Out 3");
    }

    #[test]
    fn enable_outputs_without_a_sandbox_slot_refuses_by_name() {
        let core = crate::HirariCore::new().expect("core must initialize");
        let value: serde_json::Value =
            serde_json::from_str(&core.plugin_enable_outputs_diagnostic_json(1, 0))
                .expect("diagnostic parses");
        assert_eq!(value.get("ok").and_then(serde_json::Value::as_bool), Some(false));
        assert_eq!(
            value.get("code").and_then(serde_json::Value::as_str),
            Some("sandbox_slot_unavailable")
        );
        assert_eq!(
            value.get("routing").and_then(serde_json::Value::as_str),
            Some("not_yet_routed"),
            "a refusal must not claim routing: {value}"
        );
        assert_eq!(
            value
                .get("created")
                .and_then(serde_json::Value::as_array)
                .map(Vec::len),
            Some(0)
        );
    }

    // ENABLE failure cleanup seam: there is no fault-injection seam for
    // `add_aux_track`, so the cleanup helper ENABLE calls on both of
    // its failure paths is pinned directly — a binding registered by
    // plan 1 of a failed call must be gone afterwards, and bindings
    // that pre-existed the call must survive verbatim.
    #[test]
    fn enable_outputs_failure_cleanup_drops_bindings_registered_by_earlier_plans() {
        let engine_key = 0xa170_0000usize + (std::process::id() as usize % 10_000) * 16;
        crate::project_contracts::clear_aux_output_bindings_for_engine(engine_key);
        let pre_existing = crate::project_contracts::AuxOutputBinding {
            engine_key,
            source_track_id: 7,
            plugin_index: 0,
            source_bus_index: 1,
            destination_track_id: 21,
            gain: 1.0,
        };
        let plan_one = crate::project_contracts::AuxOutputBinding {
            engine_key,
            source_track_id: 7,
            plugin_index: 0,
            source_bus_index: 2,
            destination_track_id: 22,
            gain: 1.0,
        };

        // Fresh ENABLE whose plan 2 fails: plan 1's binding is gone.
        assert!(crate::project_contracts::register_aux_output_binding(plan_one));
        assert!(crate::restore_aux_output_bindings_for_engine(engine_key, &[]));
        assert!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key).is_empty(),
            "the failed call's plan-1 binding must not survive"
        );

        // ENABLE over a pre-existing binding whose later plan fails:
        // the new binding drops, the pre-existing one survives.
        assert!(crate::project_contracts::register_aux_output_binding(pre_existing));
        assert!(crate::project_contracts::register_aux_output_binding(plan_one));
        assert_eq!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key).len(),
            2
        );
        assert!(crate::restore_aux_output_bindings_for_engine(
            engine_key,
            &[pre_existing]
        ));
        assert_eq!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key),
            vec![pre_existing]
        );
        crate::project_contracts::clear_aux_output_bindings_for_engine(engine_key);
    }
}
