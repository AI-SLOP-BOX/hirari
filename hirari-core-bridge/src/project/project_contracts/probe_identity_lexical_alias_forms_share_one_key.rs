

#[cfg(test)]
mod probe_identity_registry_key_and_hash_tests {
    use super::*;

    fn unique_path(tag: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        format!(
            "{}/hirari-probe-{tag}-{}-{nanos}.vst3",
            std::env::temp_dir().display(),
            std::process::id(),
        )
    }

    fn stamp_candidate(path: &str, binary_hash: &str) -> PluginInstanceContract {
        let mut plugin = PluginInstanceContract {
            instance_id: "probe-registry-test".into(),
            track_id: 1,
            slot_index: 0,
            format: PluginFormat::Vst3,
            bundle_path: path.to_owned(),
            plugin_id: "VendorCheck".into(),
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
            binary_hash: binary_hash.to_owned(),
            capability: "sandbox".into(),
            vendor: None,
            plugin_version: String::new(),
            architecture: String::new(),
            state_schema_version: 1,
            state_generation: 0,
            kind: None,
        };
        stamp_plugin_probe_identities(std::slice::from_mut(&mut plugin), &[]);
        plugin
    }

    #[test]
    fn probe_identity_lexical_alias_forms_share_one_key() {
        // Non-existent paths: lexical normalization only (trailing
        // separator stripped, `..` resolved against the nearest
        // existing ancestor, duplicate separators collapsed).
        let base = unique_path("lexical");
        let dotted = format!("{}/sub/../", base.trim_end_matches(".vst3"));
        let alias = format!("{dotted}Plugin.vst3/");
        let plain = format!("{}/Plugin.vst3", base.trim_end_matches(".vst3"));
        let doubled = format!("{}//Plugin.vst3", base.trim_end_matches(".vst3"));
        let hash = "aa".repeat(32);
        register_plugin_probe_identity_with_hash(
            &alias,
            Some("Lexical Vendor"),
            "3.0",
            Some(&hash),
        );
        for form in [&plain, &doubled] {
            let identity = plugin_probe_identity_for_path(form)
                .unwrap_or_else(|| panic!("alias form {form} must hit the registry"));
            assert_eq!(identity.vendor.as_deref(), Some("Lexical Vendor"));
            assert_eq!(identity.version, "3.0");
            assert_eq!(identity.binary_hash.as_deref(), Some(hash.as_str()));
        }
        assert_eq!(
            normalized_plugin_probe_registry_key("hirari-probe-relative/Plugin.vst3/"),
            normalized_plugin_probe_registry_key("./hirari-probe-relative/Plugin.vst3"),
            "relative forms normalize to one lexical absolute key"
        );
        clear_plugin_probe_identity(&plain);
        assert_eq!(plugin_probe_identity_for_path(&alias), None);
    }

    #[cfg(unix)]
    #[test]
    fn probe_identity_symlink_dir_alias_hits_canonical_path() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "hirari-probe-alias-{}-{nanos}",
            std::process::id()
        ));
        let real_dir = root.join("real");
        std::fs::create_dir_all(&real_dir).expect("real dir");
        let real_file = real_dir.join("AliasPlugin.vst3");
        std::fs::write(&real_file, b"probe").expect("real file");
        let link_dir = root.join("link");
        std::os::unix::fs::symlink(&real_dir, &link_dir).expect("symlink dir");

        let hash = "bb".repeat(32);
        // Register through the symlink dir, with a trailing separator.
        let via_link = format!("{}/AliasPlugin.vst3/", link_dir.display());
        register_plugin_probe_identity_with_hash(
            &via_link,
            Some("Alias Vendor"),
            "1.2",
            Some(&hash),
        );
        // Lookup through the canonical real path must hit.
        let canonical = std::fs::canonicalize(&real_file).expect("canonical real file");
        let canonical_text = canonical.to_string_lossy().into_owned();
        let identity = plugin_probe_identity_for_path_and_hash(&canonical_text, Some(&hash))
            .expect("canonical lookup must hit the symlink-registered entry");
        assert_eq!(identity.vendor.as_deref(), Some("Alias Vendor"));
        assert_eq!(identity.version, "1.2");
        // And the stamp agrees for a matching-hash candidate.
        let stamped = stamp_candidate(&canonical_text, &hash);
        assert_eq!(stamped.vendor.as_deref(), Some("Alias Vendor"));

        clear_plugin_probe_identity(&canonical_text);
        assert_eq!(plugin_probe_identity_for_path(&via_link), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_identity_replaced_binary_hash_change_misses_and_resets() {
        let path = unique_path("replaced");
        let old_hash = "aa".repeat(32);
        let new_hash = "bb".repeat(32);
        // Registration cleans case: an uppercase stored hash binds
        // the lowercase candidate hash.
        register_plugin_probe_identity_with_hash(
            &path,
            Some("Old Vendor"),
            "1.0",
            Some(&old_hash.to_uppercase()),
        );
        let stamped = stamp_candidate(&path, &old_hash);
        assert_eq!(stamped.vendor.as_deref(), Some("Old Vendor"));
        assert_eq!(stamped.plugin_version, "1.0");

        // A different-hash candidate at the same path is a miss: the
        // replaced binary must not stamp the old vendor.
        let stamped = stamp_candidate(&path, &new_hash);
        assert_eq!(stamped.vendor, None, "changed hash must not inherit");
        assert_eq!(stamped.plugin_version, "");

        // A hash-less candidate cannot be discriminated and still
        // hits (declared legacy-compatible rule).
        let stamped = stamp_candidate(&path, "");
        assert_eq!(stamped.vendor.as_deref(), Some("Old Vendor"));

        // Re-probing the replaced binary (new hash, new vendor)
        // resets the old identity and rebinds.
        register_plugin_probe_identity_with_hash(
            &path,
            Some("New Vendor"),
            "2.0",
            Some(&new_hash),
        );
        let stamped = stamp_candidate(&path, &new_hash);
        assert_eq!(stamped.vendor.as_deref(), Some("New Vendor"));
        assert_eq!(stamped.plugin_version, "2.0");
        let stamped = stamp_candidate(&path, &old_hash);
        assert_eq!(stamped.vendor, None, "old hash no longer binds");

        // A hash-only report for yet another binary at this path
        // clears the identity fields describing the previous one.
        register_plugin_probe_identity_with_hash(&path, None, "", Some(&old_hash));
        let identity = plugin_probe_identity_for_path_and_hash(&path, Some(&old_hash))
            .expect("hash-only entry still resolves for its own hash");
        assert_eq!(identity.vendor, None);
        assert_eq!(identity.version, "");
        assert_eq!(identity.binary_hash.as_deref(), Some(old_hash.as_str()));

        clear_plugin_probe_identity(&path);
        assert_eq!(plugin_probe_identity_for_path(&path), None);
    }

    #[test]
    fn probe_identity_hashless_legacy_entry_still_stamps_any_candidate() {
        let path = unique_path("legacy");
        // The legacy 3-arg registration carries no hash binding.
        register_plugin_probe_identity(&path, Some("Legacy Vendor"), "0.9");
        let identity = plugin_probe_identity_for_path(&path).expect("legacy entry");
        assert_eq!(identity.binary_hash, None);

        let any_hash = "cc".repeat(32);
        let stamped = stamp_candidate(&path, &any_hash);
        assert_eq!(stamped.vendor.as_deref(), Some("Legacy Vendor"));
        assert_eq!(stamped.plugin_version, "0.9");
        let stamped = stamp_candidate(&path, "");
        assert_eq!(stamped.vendor.as_deref(), Some("Legacy Vendor"));

        clear_plugin_probe_identity(&path);
        assert_eq!(plugin_probe_identity_for_path(&path), None);
    }

    #[test]
    fn probe_identity_dawproject_import_different_hash_does_not_inherit() {
        // An earlier probe in this process registered the binary
        // then living at `path`; a DAWproject-imported instance now
        // sits at the same path carrying a different binary's hash.
        let path = unique_path("dawproject");
        let earlier_hash = "dd".repeat(32);
        let imported_hash = "ee".repeat(32);
        register_plugin_probe_identity_with_hash(
            &path,
            Some("Earlier Binary Vendor"),
            "5.0",
            Some(&earlier_hash),
        );
        let imported = stamp_candidate(&path, &imported_hash);
        assert_eq!(
            imported.vendor, None,
            "imported instance must not inherit the earlier binary's vendor"
        );
        assert_eq!(imported.plugin_version, "");

        // Seeding the imported instance (load path) rebinds the
        // entry to its hash without resurrecting the earlier vendor,
        // and a fresh probe of the imported binary then stamps only
        // candidates carrying its hash.
        register_plugin_probe_identity_with_hash(&path, None, "", Some(&imported_hash));
        let imported = stamp_candidate(&path, &imported_hash);
        assert_eq!(imported.vendor, None);
        register_plugin_probe_identity_with_hash(
            &path,
            Some("Imported Vendor"),
            "6.0",
            Some(&imported_hash),
        );
        let imported = stamp_candidate(&path, &imported_hash);
        assert_eq!(imported.vendor.as_deref(), Some("Imported Vendor"));
        assert_eq!(imported.plugin_version, "6.0");
        let earlier = stamp_candidate(&path, &earlier_hash);
        assert_eq!(earlier.vendor, None);

        clear_plugin_probe_identity(&path);
        assert_eq!(plugin_probe_identity_for_path(&path), None);
    }
}
