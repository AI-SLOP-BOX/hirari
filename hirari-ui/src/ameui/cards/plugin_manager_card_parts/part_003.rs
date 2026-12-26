
    use super::*;

    #[test]
    fn parse_missing_plugins_reads_stored_identity_and_rejects_unavailable() {
        let parsed = parse_missing_plugins(
            "{\"ok\":true,\"missing_plugins\":[{\"track_id\":7,\"slot\":2,\
             \"path\":\"/gone/Old.vst3\",\"plugin_id\":\"old\",\"binary_hash\":\"abcd\",\
             \"reason\":\"sandbox load failed\"}]}",
        )
        .expect("ok document parses");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].track_id, 7);
        assert_eq!(parsed[0].slot, 2);
        assert_eq!(parsed[0].path, "/gone/Old.vst3");
        assert_eq!(parsed[0].plugin_id, "old");
        assert_eq!(parsed[0].reason, "sandbox load failed");

        assert_eq!(
            parse_missing_plugins("{\"ok\":false,\"code\":\"engine_unavailable\"}"),
            None
        );
        assert_eq!(parse_missing_plugins("not json"), None);
        assert_eq!(
            parse_missing_plugins("{\"ok\":true,\"missing_plugins\":[]}"),
            Some(Vec::new()),
            "an empty readable list stays distinct from unavailable"
        );
    }

    #[test]
    fn parse_changed_and_quarantined_read_their_diagnostic_shapes() {
        let changed = parse_changed_plugins(
            "{\"ok\":true,\"changed_plugins\":[{\"track_id\":3,\"slot\":0,\
             \"path\":\"/bin/Gain.clap\",\"stored_hash\":\"aaaa\",\"current_hash\":\"bbbb\",\
             \"state_applied\":false}]}",
        )
        .expect("ok document parses");
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].stored_hash, "aaaa");
        assert_eq!(changed[0].current_hash, "bbbb");
        assert!(!changed[0].state_applied);
        assert_eq!(
            parse_changed_plugins("{\"ok\":false}"),
            None,
            "a refused changed diagnostic is unavailable, not empty"
        );

        let quarantined = parse_quarantined_plugins(
            "{\"ok\":true,\"plugins\":[\
             {\"id\":\"a\",\"name\":\"Good\",\"format\":\"clap\",\"path\":\"/bin/Good.clap\",\
             \"quarantined\":false},\
             {\"id\":\"b\",\"name\":\"Bad\",\"format\":\"vst3\",\"path\":\"/bin/Bad.vst3\",\
             \"quarantined\":true,\"binary_hash\":\"badhash\",\"vendor\":\"Acme\",\
             \"version\":\"3.1\",\"architecture\":\"x86_64\",\"bitness\":64},\
             {\"id\":\"c\",\"name\":\"NoPath\",\"format\":\"clap\",\"path\":\"\",\
             \"quarantined\":true}]}",
        );
        assert_eq!(
            quarantined,
            vec![QuarantinedPluginRow {
                name: "Bad".to_owned(),
                format: "vst3".to_owned(),
                path: "/bin/Bad.vst3".to_owned(),
                binary_hash: "badhash".to_owned(),
                vendor: "Acme".to_owned(),
                version: "3.1".to_owned(),
                architecture: "x86_64".to_owned(),
                bitness: 64,
            }],
            "only quarantined catalog entries with a clearable path list"
        );
        assert!(parse_quarantined_plugins("not json").is_empty());
    }

    #[test]
    fn row_labels_name_track_slot_identity_and_state() {
        let missing = MissingPluginRow {
            track_id: 5,
            slot: 1,
            path: "/gone/Old.vst3".to_owned(),
            plugin_id: "old".to_owned(),
            binary_hash: "ab".repeat(32),
            reason: "binary not found".to_owned(),
        };
        let label = missing_row_label(&missing, "Keys");
        assert!(label.contains("Keys"), "{label}");
        assert!(label.contains("slot 1"), "{label}");
        assert!(label.contains("/gone/Old.vst3"), "{label}");
        assert!(label.contains("binary not found"), "{label}");

        // Empty stored path falls back to the plugin id, and a long
        // path elides instead of wrapping the fixed-height row.
        let mut unnamed = missing.clone();
        unnamed.path = String::new();
        unnamed.plugin_id = "long-".repeat(30);
        let label = missing_row_label(&unnamed, "Track 5");
        assert!(label.contains("long-"), "{label}");
        assert!(label.ends_with('…'), "long labels elide: {label}");

        let changed = ChangedPluginRow {
            track_id: 5,
            slot: 0,
            path: "/bin/Gain.clap".to_owned(),
            stored_hash: "a".repeat(64),
            current_hash: "b".repeat(64),
            state_applied: true,
        };
        let label = changed_row_label(&changed, "Keys");
        assert!(label.contains("Keys · slot 0"), "{label}");
        assert!(label.contains("state applied"), "{label}");
        assert!(label.contains("aaaaaaaa…"), "{label}");

        assert_eq!(plugin_track_label(&[], 9), "Track 9");
        assert_eq!(
            quarantine_row_label(&QuarantinedPluginRow {
                name: "Bad".to_owned(),
                format: "vst3".to_owned(),
                path: "/bin/Bad.vst3".to_owned(),
                binary_hash: "badhash".to_owned(),
                vendor: String::new(),
                version: String::new(),
                architecture: String::new(),
                bitness: 0,
            }),
            "Bad · vst3 · /bin/Bad.vst3"
        );

        // Probe-reported identity paints only when the catalog
        // record actually carries it.
        let labelled = quarantine_row_label(&QuarantinedPluginRow {
            name: "Bad".to_owned(),
            format: "vst3".to_owned(),
            path: "/bin/Bad.vst3".to_owned(),
            binary_hash: "badhash".to_owned(),
            vendor: "Acme".to_owned(),
            version: "3.1".to_owned(),
            architecture: "x86_64".to_owned(),
            bitness: 64,
        });
        assert_eq!(
            labelled,
            "Bad · vst3 · Acme · 3.1 · x86_64 · 64-bit · /bin/Bad.vst3"
        );
    }

    #[test]
    fn parse_blocklist_snapshot_lists_blocked_and_orphans_without_duplicates() {
        let catalogued = vec![QuarantinedPluginRow {
            name: "Bad".to_owned(),
            format: "vst3".to_owned(),
            path: "/bin/Bad.vst3".to_owned(),
            binary_hash: "cataloguedhash".to_owned(),
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        }];
        let snapshot = "{\"ok\":true,\"operation\":\"plugin_registry_snapshot\",\
            \"blacklisted_ids\":[\"bad\",\"crashy\"],\
            \"blocklist\":[\
              {\"id\":\"bad\",\"name\":\"Bad\",\"path\":\"/bin/Bad.vst3\",\
               \"block_reason\":{\"LoadFailure\":\"quarantined\"}},\
              {\"id\":\"crashy\",\"name\":\"Crashy\",\"path\":\"/bin/Crashy.clap\",\
               \"vendor\":\"Acme\",\"version\":\"9.9\",\"bitness\":64,\
               \"block_reason_text\":\"scan_crash\"}],\
            \"quarantined_hashes\":[\"cataloguedhash\",\"orphanhashvalue\"]}";
        let rows = parse_blocklist_snapshot(snapshot, &catalogued).expect("ok snapshot parses");
        assert_eq!(rows.len(), 2, "{rows:?}");
        // The catalogued quarantined plug-in is covered by the
        // QUARANTINED section, so its blocklist twin is deduped.
        assert_eq!(rows[0].name, "Crashy");
        assert_eq!(rows[0].path, "/bin/Crashy.clap");
        assert_eq!(rows[0].reason, "scan_crash");
        assert_eq!(rows[0].vendor, "Acme");
        assert_eq!(rows[0].bitness, 64);
        assert!(!rows[0].orphan_hash);
        let label = blocklist_row_label(&rows[0]);
        assert!(label.contains("Crashy · Acme · 9.9 · 64-bit"), "{label}");
        assert!(label.contains("/bin/Crashy.clap"), "{label}");
        assert!(label.contains("scan_crash"), "{label}");
        // The catalogued hash is not an orphan; the uncatalogued
        // one is, clearable by its full hash.
        assert!(rows[1].orphan_hash);
        assert_eq!(rows[1].binary_hash, "orphanhashvalue");
        assert_eq!(
            blocklist_row_label(&rows[1]),
            "orphan quarantine · orphanha…"
        );

        // The externally-tagged enum decodes when no text is present.
        assert_eq!(
            blocklist_reason_text(&serde_json::json!({
                "block_reason": {"LoadFailure": "quarantined"}
            })),
            "load_failure: quarantined"
        );
        assert_eq!(
            blocklist_reason_text(&serde_json::json!({
                "block_reason": "ScanCrash"
            })),
            "ScanCrash"
        );

        assert_eq!(parse_blocklist_snapshot("{\"ok\":false}", &[]), None);
        assert_eq!(parse_blocklist_snapshot("not json", &[]), None);
        assert_eq!(
            parse_blocklist_snapshot(
                "{\"ok\":true,\"blocklist\":[],\"quarantined_hashes\":[]}",
                &[]
            ),
            Some(Vec::new()),
            "an empty readable snapshot stays distinct from unavailable"
        );
    }

    #[test]
    fn parse_blocklist_snapshot_lists_scan_cache_entries_deduped_against_registry() {
        // A scan-cache record for a quarantined catalog path still
        // paints: the QUARANTINED clear reaches only the quarantine
        // store, so the scan-cache row is a distinct clear. The
        // registry-twin record does not paint — the registry
        // clear-by-path already reaches the scan-cache store.
        let catalogued = vec![QuarantinedPluginRow {
            name: "ScanBad".to_owned(),
            format: "clap".to_owned(),
            path: "/bin/ScanBad.clap".to_owned(),
            binary_hash: "scanbadhash".to_owned(),
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        }];
        let snapshot = "{\"ok\":true,\"operation\":\"plugin_registry_snapshot\",\
            \"blocklist\":[\
              {\"id\":\"crashy\",\"name\":\"Crashy\",\"path\":\"/bin/Crashy.clap\",\
               \"block_reason_text\":\"scan_crash\"}],\
            \"quarantined_hashes\":[],\
            \"blacklist_entries\":[\
              {\"path\":\"/bin/Crashy.clap\",\"reason\":7,\"fingerprint\":111},\
              {\"path\":\"/bin/ScanBad.clap\",\"reason\":17,\
               \"fingerprint\":1469598103934665603},\
              {\"path\":\"/bin/Legacy.clap\",\"reason\":3,\"fingerprint\":null},\
              {\"path\":\"\",\"reason\":1,\"fingerprint\":5},\
              {\"reason\":1,\"fingerprint\":5},\
              {\"path\":\"/bin/NoReason.clap\",\"fingerprint\":5}\
            ]}";
        let rows = parse_blocklist_snapshot(snapshot, &catalogued).expect("ok snapshot parses");
        assert_eq!(rows.len(), 3, "{rows:?}");
        // Registry row first, untouched by the scan-cache twin.
        assert!(!rows[0].scan_cache_entry);
        assert_eq!(rows[0].path, "/bin/Crashy.clap");
        // Scan-cache rows follow with stored reason/fingerprint.
        assert!(rows[1].scan_cache_entry);
        assert!(!rows[1].orphan_hash);
        assert_eq!(rows[1].path, "/bin/ScanBad.clap");
        assert_eq!(rows[1].scan_cache_reason, Some(17));
        assert_eq!(rows[1].scan_cache_fingerprint, Some(1469598103934665603));
        let label = blocklist_row_label(&rows[1]);
        assert!(label.starts_with("scan-cache · "), "{label}");
        assert!(label.contains("/bin/ScanBad.clap"), "{label}");
        assert!(label.contains("reason 17"), "{label}");
        assert!(label.contains("fp 14695981…"), "{label}");
        // Legacy fingerprint-less records list by path + reason,
        // with no invented fingerprint.
        assert!(rows[2].scan_cache_entry);
        assert_eq!(rows[2].path, "/bin/Legacy.clap");
        assert_eq!(rows[2].scan_cache_reason, Some(3));
        assert_eq!(rows[2].scan_cache_fingerprint, None);
        let legacy_label = blocklist_row_label(&rows[2]);
        assert!(legacy_label.contains("/bin/Legacy.clap"), "{legacy_label}");
        assert!(legacy_label.contains("reason 3"), "{legacy_label}");
        assert!(!legacy_label.contains("fp "), "{legacy_label}");

        // A snapshot from before `blacklist_entries` existed still
        // parses, and an explicit empty list stays distinct from
        // unavailable.
        assert_eq!(
            parse_blocklist_snapshot(
                "{\"ok\":true,\"blocklist\":[],\"quarantined_hashes\":[]}",
                &[]
            ),
            Some(Vec::new())
        );
        assert_eq!(
            parse_blocklist_snapshot("{\"ok\":true,\"blacklist_entries\":[]}", &[]),
            Some(Vec::new())
        );
    }

    #[test]
    fn blocklist_footer_is_honest_about_empty_unavailable_and_overflow() {
        assert_eq!(
            blocklist_footer(&None, 0, 0),
            "Blocklist unavailable — engine not ready."
        );
        assert_eq!(
            blocklist_footer(&Some(Vec::new()), 0, 0),
            "No blocklisted plugins, scan-cache entries, or orphan quarantine entries."
        );
        let row = BlocklistRow {
            name: "Bad".to_owned(),
            path: "/bin/Bad.vst3".to_owned(),
            reason: "scan_crash".to_owned(),
            binary_hash: String::new(),
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 64,
            orphan_hash: false,
            scan_cache_entry: false,
            scan_cache_reason: None,
            scan_cache_fingerprint: None,
        };
        let (overflow_start, overflow_end) = blocklist_page_range(0, BLOCKLIST_VISIBLE_ROWS + 1);
        let overflow = blocklist_footer(
            &Some(vec![row; BLOCKLIST_VISIBLE_ROWS + 1]),
            overflow_start,
            overflow_end,
        );
        assert!(
            overflow.contains(&format!(
                "Showing blocklist entries {}–{} of {}",
                overflow_start + 1,
                overflow_end,
                BLOCKLIST_VISIBLE_ROWS + 1
            )),
            "{overflow}"
        );
    }

    #[test]
    fn footers_are_honest_about_empty_unavailable_and_overflow() {
        assert_eq!(
            missing_footer(&None, 0, 0),
            "Missing plugins unavailable — engine not ready."
        );
        assert_eq!(
            missing_footer(&Some(Vec::new()), 0, 0),
            "No missing plugins."
        );
        assert_eq!(
            changed_footer(&Some(Vec::new()), 0, 0),
            "No changed plugins."
        );
        assert_eq!(
            quarantine_footer(&Some(Vec::new()), 0, 0),
            "No quarantined plugins."
        );

        let row = MissingPluginRow {
            track_id: 1,
            slot: 0,
            path: "/gone.vst3".to_owned(),
            plugin_id: "gone".to_owned(),
            binary_hash: String::new(),
            reason: "gone".to_owned(),
        };
        let (overflow_start, overflow_end) =
            missing_plugins_page_range(0, MISSING_VISIBLE_ROWS + 1);
        let overflow = missing_footer(
            &Some(vec![row; MISSING_VISIBLE_ROWS + 1]),
            overflow_start,
            overflow_end,
        );
        assert!(
            overflow.contains(&format!(
                "Showing missing plugins {}–{} of {}",
                overflow_start + 1,
                overflow_end,
                MISSING_VISIBLE_ROWS + 1
            )),
            "{overflow}"
        );
    }

    #[test]
    fn relink_outcome_distinguishes_success_state_rejection_and_refusal_counts() {
        let success = format_relink_outcome(
            "{\"ok\":true,\"code\":\"relinked\",\"track_id\":1,\"slot\":0,\
             \"previous_path\":\"/gone.vst3\",\"new_path\":\"/moved/New.vst3\",\
             \"state_applied\":true,\"parameters_applied\":2}",
        );
        assert!(success.relinked);
        assert_eq!(success.status, "PLUGIN RELINKED · /moved/New.vst3");
        assert_eq!(success.feedback, None);

        // The slot swapped in but the new binary rejected the preserved
        // state: relinked, with the rejection on the feedback line.
        let rejected = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_state_rejected\",\
             \"new_path\":\"/moved/New.vst3\",\"state_applied\":false}",
        );
        assert!(
            rejected.relinked,
            "the placeholder was replaced: {rejected:?}"
        );
        assert!(rejected.status.contains("/moved/New.vst3"));
        assert!(
            rejected
                .feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains("state was rejected")),
            "{:?}",
            rejected.feedback
        );

        let refused = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_no_match\",\"matches\":0,\
             \"candidate_paths\":[]}",
        );
        assert!(!refused.relinked);
        assert_eq!(refused.status, "PLUGIN RELINK FAILED");
        assert_eq!(
            refused.feedback.as_deref(),
            Some("Plugin relink failed: relink_no_match · 0 match(es)")
        );

        let ambiguous = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_ambiguous\",\"matches\":2,\
             \"candidate_paths\":[\"/a.clap\",\"/b.clap\"]}",
        );
        assert!(!ambiguous.relinked);
        assert!(
            ambiguous
                .feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains("relink_ambiguous · 2")),
            "{:?}",
            ambiguous.feedback
        );

        // An insert failure carries a new_path yet restored the
        // placeholder, so it must read as a refusal.
        let insert_failed = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_insert_failed\",\
             \"new_path\":\"/moved/New.vst3\",\"placeholder_restored\":true}",
        );
        assert!(!insert_failed.relinked);

        let garbage = format_relink_outcome("not json");
        assert!(!garbage.relinked);
        assert_eq!(garbage.status, "PLUGIN RELINK FAILED");
    }

    #[test]
    fn relink_outcome_names_a_portable_substitution_honestly() {
        let portable = format_relink_outcome(
            "{\"ok\":true,\"code\":\"relinked\",\"track_id\":1,\"slot\":0,\
             \"previous_path\":\"/Library/Audio/Plug-Ins/VST3/Foo.vst3\",\
             \"new_path\":\"/usr/lib/vst3/Foo.vst3\",\"binary_hash\":\"aaaa\",\
             \"new_binary_hash\":\"bbbb\",\"match_kind\":\"portable_identity\",\
             \"state_applied\":true}",
        );
        assert!(portable.relinked);
        assert_eq!(
            portable.status,
            "PLUGIN RELINKED · /usr/lib/vst3/Foo.vst3 · portable identity (different OS/arch build)",
            "a portable (cross-OS) substitution must not read as an exact-hash find"
        );

        // A portable refusal at a stage with several candidates keeps
        // the generic refusal shape (code + match count).
        let ambiguous = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_ambiguous\",\"matches\":2,\
             \"match_kind\":\"portable_identity\",\
             \"candidate_paths\":[\"/a/Foo.vst3\",\"/b/Foo.vst3\"]}",
        );
        assert!(!ambiguous.relinked);
        assert!(
            ambiguous
                .feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains("relink_ambiguous · 2")),
            "{:?}",
            ambiguous.feedback
        );
    }

    #[test]
    fn relink_all_outcome_relays_per_plugin_results_honestly() {
        // Partial: one hash relink, one portable relink, one refusal.
        let partial = format_relink_all_outcome(
            "{\"ok\":false,\"code\":\"relink_all_partial\",\"total\":3,\
             \"relinked\":2,\"refused\":1,\"results\":[\
             {\"track_id\":1,\"slot\":0,\"ok\":true,\"code\":\"relinked\",\
             \"match_kind\":\"binary_hash\",\"new_path\":\"/moved/A.clap\",\"matches\":1},\
             {\"track_id\":1,\"slot\":1,\"ok\":true,\"code\":\"relinked\",\
             \"match_kind\":\"portable_identity\",\"new_path\":\"/usr/lib/B.vst3\",\"matches\":1},\
             {\"track_id\":2,\"slot\":0,\"ok\":false,\"code\":\"relink_no_match\",\
             \"match_kind\":\"portable_identity\",\"matches\":0,\"candidate_paths\":[]}]}",
        );
        assert_eq!(
            (partial.total, partial.relinked, partial.refused),
            (3, 2, 1)
        );
        assert_eq!(partial.status, "PLUGINS RELINKED · 2 of 3");
        let feedback = partial.feedback.expect("a refusal must be relayed");
        assert!(
            feedback.contains("track 2 slot 0: relink_no_match"),
            "{feedback}"
        );
        assert!(feedback.contains("0 match(es)"), "{feedback}");
        assert!(
            feedback.contains("1 relinked by portable identity"),
            "{feedback}"
        );

        // Complete with a state rejection: still relinked, noted.
        let complete = format_relink_all_outcome(
            "{\"ok\":true,\"code\":\"relink_all_complete\",\"total\":2,\
             \"relinked\":2,\"refused\":0,\"results\":[\
             {\"track_id\":1,\"slot\":0,\"ok\":true,\"code\":\"relinked\",\
             \"match_kind\":\"binary_hash\",\"new_path\":\"/a.clap\"},\
             {\"track_id\":2,\"slot\":0,\"ok\":false,\"code\":\"relink_state_rejected\",\
             \"match_kind\":\"binary_hash\",\"new_path\":\"/b.clap\",\"state_applied\":false}]}",
        );
        assert_eq!(complete.status, "PLUGINS RELINKED · 2");
        assert!(
            complete
                .feedback
                .as_deref()
                .is_some_and(|text| text.contains("rejected preserved state")),
            "{:?}",
            complete.feedback
        );

        // Nothing relinked: failed status, refusals still named.
        let none = format_relink_all_outcome(
            "{\"ok\":false,\"code\":\"relink_all_partial\",\"total\":1,\
             \"relinked\":0,\"refused\":1,\"results\":[\
             {\"track_id\":3,\"slot\":2,\"ok\":false,\"code\":\"relink_ambiguous\",\
             \"match_kind\":\"portable_identity\",\"matches\":2,\
             \"candidate_paths\":[\"/a/Foo.vst3\",\"/b/Foo.vst3\"]}]}",
        );
        assert_eq!(none.status, "PLUGIN RELINK FAILED");
        assert!(
            none.feedback
                .as_deref()
                .is_some_and(|text| text.contains("relink_ambiguous · 2 match(es)")),
            "{:?}",
            none.feedback
        );

        // Empty run and malformed response stay distinct and honest.
        let empty = format_relink_all_outcome(
            "{\"ok\":true,\"code\":\"relink_all_complete\",\"total\":0,\
             \"relinked\":0,\"refused\":0,\"results\":[]}",
        );
        assert_eq!(empty.status, "NO MISSING PLUGINS");
        assert_eq!(empty.feedback, None);
        let garbage = format_relink_all_outcome("not json");
        assert_eq!(garbage.status, "PLUGIN RELINK FAILED");
        assert_eq!(
            garbage.feedback.as_deref(),
            Some("Plugin relink failed: invalid engine response")
        );
    }

    struct MissingSlotSpec {
        path: String,
        plugin_id: String,
        binary_hash: String,
        state_blob: Vec<u8>,
        gui_state: Vec<u8>,
        parameter_values: Vec<f32>,
        bypassed: bool,
    }

    fn plugin_format_for_test_path(
        path: &str,
    ) -> hirari_core_bridge::project_contracts::PluginFormat {
        use hirari_core_bridge::project_contracts::PluginFormat;
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".clap") {
            PluginFormat::Clap
        } else if lower.ends_with(".vst3") {
            PluginFormat::Vst3
        } else if lower.ends_with(".component") {
            PluginFormat::AudioUnit
        } else {
            PluginFormat::BuiltIn
        }
    }

    /// The core P1-1 fixture pattern (`document_with_sandbox_slots` in
    /// the core round-trip tests), rebuilt on the UI harness core: a
    /// saved document whose sandbox slot names a vanished binary loads
    /// as a bypassed placeholder and lists in `missing_plugins_json`.
    fn document_with_sandbox_slots(
        core: &HirariCore,
        audio: u32,
        slots: Vec<MissingSlotSpec>,
    ) -> hirari_core_bridge::project::ProjectDocument {
        // A just-added sandbox plugin settles asynchronously (worker
        // state updates bump the project revision mid-serialize), so
        // the snapshot can transiently reject; retry until it settles.
        let mut document = None;
        let mut last_error = None;
        for _ in 0..50 {
            match core.project_document_snapshot_v2("candidate", core.get_tempo()) {
                Ok(snapshot) => {
                    document = Some(snapshot);
                    break;
                }
                Err(error) => {
                    last_error = Some(error);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        }
        let mut document = document
            .unwrap_or_else(|| panic!("project document snapshot must succeed: {last_error:?}"));
        let schema = hirari_core_bridge::project::PLUGIN_STATE_SCHEMA_VERSION;
        let track = document
            .tracks
            .iter_mut()
            .find(|track| track.id == audio)
            .expect("the audio track must be in the document");
        track.plugin_types = vec![u32::MAX; slots.len()];
        track.plugin_bypasses = slots.iter().map(|slot| slot.bypassed).collect();
        track.plugin_parameter_values = slots
            .iter()
            .map(|slot| slot.parameter_values.clone())
            .collect();
        track.plugin_states = vec![Vec::new(); slots.len()];
        track.plugin_gui_states = slots.iter().map(|slot| slot.gui_state.clone()).collect();
        track.plugin_state_versions = vec![schema; slots.len()];
        track.sandbox_plugin_paths = slots.iter().map(|slot| slot.path.clone()).collect();
        track.sandbox_plugin_states = slots.iter().map(|slot| slot.state_blob.clone()).collect();
        track.sandbox_plugin_state_versions = vec![schema; slots.len()];
        document
            .plugin_instances
            .retain(|instance| instance.track_id != audio);
        for (slot_index, spec) in slots.into_iter().enumerate() {
            document.plugin_instances.push(
                hirari_core_bridge::project_contracts::PluginInstanceContract {
                    instance_id: format!("track:{audio}:slot:{slot_index}"),
                    track_id: audio,
                    slot_index: slot_index as u32,
                    format: plugin_format_for_test_path(&spec.path),
                    bundle_path: spec.path,
                    plugin_id: spec.plugin_id,
                    bus_layout: Vec::new(),
                    output_buses: Vec::new(),
                    component_ids: Vec::new(),
                    input_channels: 0,
                    output_channels: 2,
                    sidechain_channels: 0,
                    parameter_ids: Vec::new(),
                    parameter_values: spec.parameter_values,
                    latency_samples: 0,
                    state_blob: spec.state_blob,
                    gui_state: spec.gui_state,
                    editor_open: false,
                    bypassed: spec.bypassed,
                    offline: false,
                    quarantined: false,
                    binary_hash: spec.binary_hash,
                    capability: "sandbox".to_owned(),
                    vendor: None,
                    plugin_version: String::new(),
                    architecture: std::env::consts::ARCH.to_owned(),
                    state_schema_version: schema,
                    state_generation: 0,
                    kind: None,
                },
            );
        }
        document
    }

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-plugin-manager-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("plugin manager fixture dir");
        dir
    }

    /// Points `HIRARI_PLUGIN_HOST_BIN` at the sandbox worker the
    /// missing-placeholder load path needs. Search order matters:
    /// a fresh `target/debug` worker (built by the worker-runtime
    /// gate) wins over `build-tools/`, whose copy can be arbitrarily
    /// stale in a long-lived checkout — a stale binary fails the
    /// spawn handshake (`spawn-failed` at load) even though a
    /// current worker sits in target. `build-tools/` remains the
    /// fallback for plain `cargo test` invocations with no target
    /// build. Returns false when no worker exists anywhere, in
    /// which case the fixture test skips like the core
    /// fixture-gated tests.
    fn ensure_plugin_worker_env() -> bool {
        if std::env::var_os("HIRARI_PLUGIN_HOST_BIN")
            .is_some_and(|value| std::path::Path::new(&value).is_file())
        {
            return true;
        }
        let mut roots: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(executable) = std::env::current_exe() {
            roots.extend(executable.ancestors().map(std::path::Path::to_path_buf));
        }
        if let Ok(cwd) = std::env::current_dir() {
            roots.extend(cwd.ancestors().map(std::path::Path::to_path_buf));
        }
        for root in &roots {
            let candidate = root.join("debug/hirari-plugin-host-worker");
            if candidate.is_file() {
                std::env::set_var("HIRARI_PLUGIN_HOST_BIN", &candidate);
                return true;
            }
        }
        for root in roots {
            let candidate = root.join("build-tools/hirari-plugin-host-worker");
            if candidate.is_file() {
                std::env::set_var("HIRARI_PLUGIN_HOST_BIN", &candidate);
                return true;
            }
        }
        false
    }

    /// Restores an environment variable the quarantine fixture changed
    /// (the core `PluginPathsGuard` idiom).
    fn restore_env_var(name: &str, previous: Option<std::ffi::OsString>) {
        match previous {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }
