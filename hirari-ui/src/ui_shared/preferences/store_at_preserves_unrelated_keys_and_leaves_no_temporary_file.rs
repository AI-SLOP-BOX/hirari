

#[cfg(test)]
mod tests {
    use super::*;

    fn test_directory(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp_id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "hirari-preferences-{label}-{}-{nonce}-{temp_id}",
            std::process::id()
        ))
    }

    #[test]
    fn store_at_preserves_unrelated_keys_and_leaves_no_temporary_file() {
        let root = test_directory("preserve");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "recent_project_paths": ["/tmp/example.hirari"],
                "audio_library_path": "/tmp/audio",
                "custom": { "keep": true }
            })
            .to_string(),
        )
        .unwrap();

        store_at(
            &path,
            &Preferences {
                focus_mode: true,
                mixer_show_hidden: true,
                mixer_strip_width_percent: None,
                plugin_scan_paths: vec!["/extra/plugins".to_owned()],
                undo_max_depth: None,
                autosave_interval_secs: None,
                rip_tail_index: None,
                freeze_tail_index: None,
                freeze_wet: false,
            },
        )
        .unwrap();

        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["focus_mode"], true);
        assert_eq!(stored["mixer_show_hidden"], true);
        assert_eq!(stored["mixer_strip_width_percent"], 100);
        assert_eq!(
            stored["plugin_scan_paths"],
            serde_json::json!(["/extra/plugins"])
        );
        assert_eq!(stored["recent_project_paths"][0], "/tmp/example.hirari");
        assert_eq!(stored["audio_library_path"], "/tmp/audio");
        assert_eq!(stored["custom"]["keep"], true);
        // The depth/interval keys land normalized even from a
        // `Preferences` that never set them (missing → defaults).
        assert_eq!(stored["undo_max_depth"], 128);
        assert_eq!(stored["autosave_interval_secs"], 300);
        assert!(!fs::read_dir(path.parent().unwrap())
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".project-path-")));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn store_at_rejects_non_object_settings_without_replacing_them() {
        let root = test_directory("invalid");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[]").unwrap();

        let error = store_at(
            &path,
            &Preferences {
                focus_mode: true,
                mixer_show_hidden: false,
                mixer_strip_width_percent: None,
                plugin_scan_paths: Vec::new(),
                undo_max_depth: None,
                autosave_interval_secs: None,
                rip_tail_index: None,
                freeze_tail_index: None,
                freeze_wet: false,
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&path).unwrap(), "[]");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mixer_show_hidden_round_trips_without_clobbering_focus_mode() {
        let root = test_directory("mixer-visibility");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        // Defaults: both toggles off on a missing document.
        assert_eq!(
            load_at(&path),
            Preferences {
                focus_mode: false,
                mixer_show_hidden: false,
                mixer_strip_width_percent: None,
                plugin_scan_paths: Vec::new(),
                undo_max_depth: None,
                autosave_interval_secs: None,
                rip_tail_index: None,
                freeze_tail_index: None,
                freeze_wet: false,
            }
        );

        // Storing one key preserves the other, in both directions (the
        // per-key persist-first toggles write only their own key).
        // The depth/interval keys persist normalized defaults alongside.
        store_at(
            &path,
            &Preferences {
                focus_mode: true,
                mixer_show_hidden: false,
                mixer_strip_width_percent: None,
                plugin_scan_paths: Vec::new(),
                undo_max_depth: None,
                autosave_interval_secs: None,
                rip_tail_index: None,
                freeze_tail_index: None,
                freeze_wet: false,
            },
        )
        .unwrap();
        let mut preferences = load_at(&path);
        preferences.mixer_show_hidden = true;
        store_at(&path, &preferences).unwrap();
        assert_eq!(
            load_at(&path),
            Preferences {
                focus_mode: true,
                mixer_show_hidden: true,
                mixer_strip_width_percent: Some(100),
                plugin_scan_paths: Vec::new(),
                undo_max_depth: Some(128),
                autosave_interval_secs: Some(300),
                rip_tail_index: Some(1),
                freeze_tail_index: Some(2),
                freeze_wet: false,
            }
        );

        preferences = load_at(&path);
        preferences.focus_mode = false;
        store_at(&path, &preferences).unwrap();
        assert_eq!(
            load_at(&path),
            Preferences {
                focus_mode: false,
                mixer_show_hidden: true,
                mixer_strip_width_percent: Some(100),
                plugin_scan_paths: Vec::new(),
                undo_max_depth: Some(128),
                autosave_interval_secs: Some(300),
                rip_tail_index: Some(1),
                freeze_tail_index: Some(2),
                freeze_wet: false,
            }
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tail_indices_round_trip_and_clamp() {
        let root = test_directory("tails");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Missing keys read back as the historical defaults.
        assert_eq!(clamp_tail_index(load_at(&path).rip_tail_index, 1), 1);
        assert_eq!(clamp_tail_index(load_at(&path).freeze_tail_index, 2), 2);
        // Out-of-range stored values clamp into the six-entry list.
        store_at(
            &path,
            &Preferences {
                rip_tail_index: Some(99),
                freeze_tail_index: Some(0),
                ..Preferences::default()
            },
        )
        .unwrap();
        let stored = load_at(&path);
        assert_eq!(stored.rip_tail_index, Some(5));
        assert_eq!(stored.freeze_tail_index, Some(0));
        assert_eq!(clamp_tail_index(stored.rip_tail_index, 1), 5);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn freeze_wet_round_trips_without_clobbering_other_keys() {
        let root = test_directory("freeze-wet");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Missing key reads back as DRY (false).
        assert!(!load_at(&path).freeze_wet);
        // The per-key writer stores only its own key.
        store_freeze_wet_at(&path, true).unwrap();
        assert!(load_at(&path).freeze_wet);
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["freeze_wet"], true);
        assert!(stored.get("rip_tail_index").is_none());
        assert!(stored.get("freeze_tail_index").is_none());
        store_freeze_wet_at(&path, false).unwrap();
        assert!(!load_at(&path).freeze_wet);
        // The full-snapshot writer carries the key too.
        store_at(
            &path,
            &Preferences {
                freeze_wet: true,
                ..Preferences::default()
            },
        )
        .unwrap();
        assert!(load_at(&path).freeze_wet);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plugin_scan_paths_round_trip_normalize_and_preserve_other_keys() {
        let root = test_directory("plugin-scan-paths");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "focus_mode": true,
                "recent_project_paths": ["/tmp/example.hirari"]
            })
            .to_string(),
        )
        .unwrap();

        // Append helper: trims, rejects duplicates and empties.
        let current = load_at(&path).plugin_scan_paths;
        let added =
            append_plugin_scan_path(&current, "  /extra/plugins  ").expect("a fresh path appends");
        assert_eq!(added, vec!["/extra/plugins".to_owned()]);
        assert_eq!(append_plugin_scan_path(&added, "/extra/plugins"), None);
        assert_eq!(append_plugin_scan_path(&added, "   "), None);
        assert_eq!(append_plugin_scan_path(&added, "/bad\u{0}path"), None);

        // Persist-first store of the list preserves unrelated keys.
        let mut preferences = load_at(&path);
        preferences.plugin_scan_paths = added.clone();
        store_at(&path, &preferences).unwrap();
        assert_eq!(load_at(&path).plugin_scan_paths, added);
        assert_eq!(load_at(&path).focus_mode, true);
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["recent_project_paths"][0], "/tmp/example.hirari");

        // Removal persists an empty list (not a missing key), and
        // normalization drops junk already sitting in the document.
        preferences.plugin_scan_paths = Vec::new();
        store_at(&path, &preferences).unwrap();
        assert!(load_at(&path).plugin_scan_paths.is_empty());
        assert_eq!(
            normalize_plugin_scan_paths(&[
                " /a ".to_owned(),
                "/a".to_owned(),
                String::new(),
                "x".repeat(4097),
            ]),
            vec!["/a".to_owned()]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn undo_and_autosave_clamps_cover_missing_off_and_out_of_range() {
        // Missing keys keep the historical defaults (128 / 300s).
        assert_eq!(clamp_undo_max_depth(None), 128);
        assert_eq!(clamp_autosave_interval_secs(None), 300);
        // Undo: below the floor saturates up, above the ceiling down.
        assert_eq!(clamp_undo_max_depth(Some(0)), 8);
        assert_eq!(clamp_undo_max_depth(Some(7)), 8);
        assert_eq!(clamp_undo_max_depth(Some(8)), 8);
        assert_eq!(clamp_undo_max_depth(Some(128)), 128);
        assert_eq!(clamp_undo_max_depth(Some(1024)), 1024);
        assert_eq!(clamp_undo_max_depth(Some(1025)), 1024);
        assert_eq!(clamp_undo_max_depth(Some(u64::MAX)), 1024);
        // Autosave: stored 0 is the meaningful "off", other small values
        // saturate to the enabled floor, huge ones to the ceiling.
        assert_eq!(clamp_autosave_interval_secs(Some(0)), 0);
        assert_eq!(clamp_autosave_interval_secs(Some(1)), 15);
        assert_eq!(clamp_autosave_interval_secs(Some(14)), 15);
        assert_eq!(clamp_autosave_interval_secs(Some(15)), 15);
        assert_eq!(clamp_autosave_interval_secs(Some(300)), 300);
        assert_eq!(clamp_autosave_interval_secs(Some(3600)), 3600);
        assert_eq!(clamp_autosave_interval_secs(Some(3601)), 3600);
        assert_eq!(clamp_autosave_interval_secs(Some(u64::MAX)), 3600);
    }

    #[test]
    fn undo_and_autosave_round_trip_clamped_without_clobbering_other_keys() {
        let root = test_directory("undo-autosave");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "focus_mode": true,
                "recent_project_paths": ["/tmp/example.hirari"],
                "undo_max_depth": 4,
                "autosave_interval_secs": 5
            })
            .to_string(),
        )
        .unwrap();

        // Hand-edited out-of-range values read back clamped.
        let loaded = load_at(&path);
        assert_eq!(clamp_undo_max_depth(loaded.undo_max_depth), 8);
        assert_eq!(
            clamp_autosave_interval_secs(loaded.autosave_interval_secs),
            15
        );

        // Persist-first store of in-range values preserves unrelated
        // keys, and a stored 0 autosave survives as "off" (not the
        // 300s default a missing key would give).
        let mut preferences = load_at(&path);
        preferences.undo_max_depth = Some(256);
        preferences.autosave_interval_secs = Some(0);
        store_at(&path, &preferences).unwrap();
        let loaded = load_at(&path);
        assert_eq!(loaded.undo_max_depth, Some(256));
        assert_eq!(loaded.autosave_interval_secs, Some(0));
        assert_eq!(clamp_undo_max_depth(loaded.undo_max_depth), 256);
        assert_eq!(
            clamp_autosave_interval_secs(loaded.autosave_interval_secs),
            0
        );
        assert!(loaded.focus_mode);
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["recent_project_paths"][0], "/tmp/example.hirari");
        assert_eq!(stored["undo_max_depth"], 256);
        assert_eq!(stored["autosave_interval_secs"], 0);

        // Storing an out-of-range depth through `store_at` normalizes
        // it in the document rather than round-tripping the raw value.
        preferences.undo_max_depth = Some(1_000_000);
        preferences.autosave_interval_secs = Some(9_999);
        store_at(&path, &preferences).unwrap();
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["undo_max_depth"], 1024);
        assert_eq!(stored["autosave_interval_secs"], 3600);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mixer_strip_width_round_trips_clamped_without_clobbering_other_keys() {
        // Missing key keeps the historical default (100 = auto-fit).
        assert_eq!(clamp_mixer_strip_width_percent(None), 100);
        assert_eq!(clamp_mixer_strip_width_percent(Some(0)), 60);
        assert_eq!(clamp_mixer_strip_width_percent(Some(60)), 60);
        assert_eq!(clamp_mixer_strip_width_percent(Some(100)), 100);
        assert_eq!(clamp_mixer_strip_width_percent(Some(180)), 180);
        assert_eq!(clamp_mixer_strip_width_percent(Some(u64::MAX)), 180);

        let root = test_directory("strip-width");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "focus_mode": true,
                "recent_project_paths": ["/tmp/example.hirari"]
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            clamp_mixer_strip_width_percent(load_at(&path).mixer_strip_width_percent),
            100
        );

        // Persist-first store of an in-range value preserves unrelated keys.
        let mut preferences = load_at(&path);
        preferences.mixer_strip_width_percent = Some(140);
        store_at(&path, &preferences).unwrap();
        let loaded = load_at(&path);
        assert_eq!(loaded.mixer_strip_width_percent, Some(140));
        assert_eq!(
            clamp_mixer_strip_width_percent(loaded.mixer_strip_width_percent),
            140
        );
        assert!(loaded.focus_mode);
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["recent_project_paths"][0], "/tmp/example.hirari");
        assert_eq!(stored["mixer_strip_width_percent"], 140);

        // Out-of-range values land back in range in the document.
        preferences.mixer_strip_width_percent = Some(9_999);
        store_at(&path, &preferences).unwrap();
        assert_eq!(load_at(&path).mixer_strip_width_percent, Some(180));
        preferences.mixer_strip_width_percent = Some(0);
        store_at(&path, &preferences).unwrap();
        assert_eq!(load_at(&path).mixer_strip_width_percent, Some(60));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn single_key_store_preserves_concurrently_written_other_keys() {
        let root = test_directory("concurrent-writers");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            serde_json::json!({
                "focus_mode": false,
                "mixer_strip_width_percent": 100,
                "recent_project_paths": ["/tmp/before.hirari"]
            })
            .to_string(),
        )
        .unwrap();

        // Writer A takes its snapshot — the load point of the old
        // load-then-store shape, after which a concurrent writer's
        // changes were overwritten with these stale values.
        let stale_snapshot = load_at(&path);
        assert!(!stale_snapshot.focus_mode);
        assert_eq!(stale_snapshot.mixer_strip_width_percent, Some(100));

        // Concurrent writer B (a second instance sharing the config
        // dir) changes other keys after A's load — including an
        // out-of-range autosave value A would have normalized to 15
        // had it rewritten its snapshot.
        merge_key(&path, "focus_mode", &serde_json::json!(true)).unwrap();
        merge_key(&path, "undo_max_depth", &serde_json::json!(256)).unwrap();
        merge_key(&path, "autosave_interval_secs", &serde_json::json!(5)).unwrap();
        merge_key(
            &path,
            "recent_project_paths",
            &serde_json::json!(["/tmp/after.hirari"]),
        )
        .unwrap();

        // A stores only its owned key: B's newer values survive, are
        // not rewritten from A's stale snapshot, and keys A never
        // owned stay absent instead of materializing defaults.
        assert_eq!(store_mixer_strip_width_percent_at(&path, 140).unwrap(), 140);
        let loaded = load_at(&path);
        assert_eq!(loaded.mixer_strip_width_percent, Some(140));
        assert!(loaded.focus_mode, "concurrent focus_mode must survive");
        assert_eq!(loaded.undo_max_depth, Some(256));
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["autosave_interval_secs"], 5);
        assert_eq!(stored["recent_project_paths"][0], "/tmp/after.hirari");
        assert!(stored.get("rip_tail_index").is_none());
        assert!(stored.get("plugin_scan_paths").is_none());

        // Reverse direction: B changes the width again, A stores only
        // focus mode, and the newer width survives.
        merge_key(&path, "mixer_strip_width_percent", &serde_json::json!(170)).unwrap();
        store_focus_mode_at(&path, false).unwrap();
        let loaded = load_at(&path);
        assert!(!loaded.focus_mode);
        assert_eq!(loaded.mixer_strip_width_percent, Some(170));
        assert_eq!(loaded.undo_max_depth, Some(256));

        // Clamp-at-write still applies on the owned key, and the
        // reported value is the clamped one callers mirror.
        assert_eq!(
            store_mixer_strip_width_percent_at(&path, 9_999).unwrap(),
            180
        );
        assert_eq!(load_at(&path).mixer_strip_width_percent, Some(180));
        assert_eq!(load_at(&path).undo_max_depth, Some(256));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn single_key_store_rejects_non_object_document_without_replacing_it() {
        let root = test_directory("concurrent-non-object");
        let path = root.join("hirari-ui").join("project-path.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[]").unwrap();

        let error = store_mixer_strip_width_percent_at(&path, 140).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&path).unwrap(), "[]");
        fs::remove_dir_all(root).unwrap();
    }
}
