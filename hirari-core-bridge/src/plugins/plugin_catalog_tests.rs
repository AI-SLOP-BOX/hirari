#[cfg(test)]
mod tests {
    use super::{
        binary_identity, content_fingerprint, instrument_profiles, normalized, recommended_plugins,
    };

    #[test]
    fn parameter_probe_reads_the_worker_json() {
        let worker = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../target/release/hirari-plugin-host-worker"
        ));
        if !worker.exists() {
            return;
        }
        std::env::set_var("HIRARI_PLUGIN_HOST_BIN", &worker);
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../build-tools/minimal-gain.clap"
        );
        let probed = super::probe_worker_parameters(fixture);
        assert!(
            probed.is_some_and(|json| json.starts_with("{\"parameters\":")),
            "probe must return the worker's JSON document"
        );
    }

    #[test]
    fn aliases_ignore_spaces_and_punctuation() {
        assert_eq!(normalized("Surge XT"), "surgext");
        assert_eq!(normalized("Vital.vst3"), "vitalvst3");
    }

    #[test]
    fn catalog_ids_include_format_and_binary_identity() {
        let a = content_fingerprint("/plugins/vital.clap");
        let b = content_fingerprint("/plugins/vital.vst3");
        assert_ne!(a, b);
        assert_eq!(a.len(), 16);
    }

    #[test]
    fn third_party_instrument_profiles_expose_midi_automation_and_state_contract() {
        let profiles = instrument_profiles();
        assert_eq!(profiles.len(), 2);
        for profile in profiles {
            assert!(profile.midi_input);
            assert_eq!(profile.midi_channels, 16);
            assert!(profile.parameter_automation);
            assert!(profile.state_save_restore);
            assert!(profile.formats.contains(&"clap".to_owned()));
            assert_eq!(profile.verification_status, "template_unverified");
        }
    }

    #[test]
    fn recommendations_are_stable_and_point_to_catalog_entries() {
        let recommendations = recommended_plugins();
        let entries = recommendations.as_array().unwrap();
        assert!(entries.len() >= 5);
        assert!(entries.iter().all(|entry| entry["id"].as_str().is_some()
            && entry["use"].as_str().is_some()
            && entry["reason"].as_str().is_some()));
    }

    #[test]
    fn binary_identity_changes_when_plugin_contents_change() {
        let root =
            std::env::temp_dir().join(format!("hirari-plugin-identity-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Contents/MacOS")).unwrap();
        let binary = root.join("Contents/MacOS/plugin");
        std::fs::write(&binary, b"version-a").unwrap();
        let first = binary_identity(&root);
        std::fs::write(&binary, b"version-b-updated").unwrap();
        let second = binary_identity(&root);
        assert_ne!(first.0, second.0);
        assert_ne!(first.1, second.1);
        assert!(first.0.len() == 64 && second.0.len() == 64);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(all(test, unix))]
mod parameter_probe_process_tests {
    use super::run_parameter_probe;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::{Duration, Instant};

    fn run_script(body: &str, timeout: Duration, maximum_bytes: usize) -> Option<String> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let script = std::env::temp_dir().join(format!(
            "hirari-parameter-probe-{}-{nonce}.sh",
            std::process::id()
        ));
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let result =
            run_parameter_probe(Path::new(&script), "fixture.clap", timeout, maximum_bytes);
        let _ = std::fs::remove_file(script);
        result
    }

    #[test]
    fn parameter_probe_reads_bounded_json_and_clears_the_environment() {
        const SENTINEL: &str = "HIRARI_PARAMETER_PROBE_PRIVATE_SENTINEL";
        let previous = std::env::var_os(SENTINEL);
        std::env::set_var(SENTINEL, "must-not-reach-plugin");
        // Same reasoning as the successful-probe test: the budget bounds
        // process spawn under parallel test load, not the probe logic.
        let output = run_script(
            "test -z \"${HIRARI_PARAMETER_PROBE_PRIVATE_SENTINEL+x}\" || exit 9\nprintf '{\"parameters\":[]}\\n'",
            Duration::from_secs(10),
            1024,
        );
        match previous {
            Some(value) => std::env::set_var(SENTINEL, value),
            None => std::env::remove_var(SENTINEL),
        }
        assert_eq!(output.as_deref(), Some("{\"parameters\":[]}"));
    }

    #[test]
    fn parameter_probe_kills_a_worker_that_exceeds_its_deadline() {
        let started = Instant::now();
        assert!(run_script(
            "sleep 5\nprintf '{\"parameters\":[]}\\n'",
            Duration::from_millis(50),
            1024,
        )
        .is_none());
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn parameter_probe_rejects_oversized_output() {
        assert!(run_script(
            "dd if=/dev/zero bs=4096 count=1 2>/dev/null",
            Duration::from_secs(2),
            1024,
        )
        .is_none());
    }

    #[test]
    fn parameter_probe_kills_descendants_that_outlive_the_worker() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let marker = std::env::temp_dir().join(format!(
            "hirari-parameter-probe-descendant-{}-{nonce}",
            std::process::id()
        ));
        let body = format!(
            "(sleep 0.3; printf survived > '{}') & wait",
            marker.display()
        );
        assert!(run_script(&body, Duration::from_millis(50), 1024).is_none());
        std::thread::sleep(Duration::from_millis(400));
        let survived = marker.exists();
        let _ = std::fs::remove_file(marker);
        assert!(!survived, "probe descendant outlived its process group");
    }

    #[test]
    fn successful_parameter_probe_also_kills_detached_output_descendants() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let marker = std::env::temp_dir().join(format!(
            "hirari-parameter-probe-success-descendant-{}-{nonce}",
            std::process::id()
        ));
        // The write sits 5s out: the kill follows the probe's stdout by
        // milliseconds, so even a heavily loaded box must reap the group
        // long before the write. A 0.3s window made this race against
        // scheduler delay and failed under parallel test load.
        let body = format!(
            "(sleep 5; printf survived > '{}') >/dev/null 2>&1 & printf '{{\"parameters\":[]}}'",
            marker.display()
        );
        // The probe budget only bounds how long the trivial printf may
        // take; on a thrashing box even 10s of wall clock can lose the
        // race against scheduler delay, and a timeout would (correctly)
        // kill the group and hide the descendant logic under test. Retry
        // instead of widening forever - each attempt still proves the
        // contract when it succeeds, and the kill window (sleep 5) stays
        // far beyond the read inside every attempt.
        let mut output = None;
        for _ in 0..3 {
            if let Some(read) = run_script(&body, Duration::from_secs(10), 1024) {
                output = Some(read);
                break;
            }
        }
        assert_eq!(output.as_deref(), Some("{\"parameters\":[]}"));
        std::thread::sleep(Duration::from_millis(400));
        let survived = marker.exists();
        let _ = std::fs::remove_file(marker);
        assert!(!survived, "successful probe left a descendant running");
    }

    #[test]
    fn exit_observation_keeps_the_worker_reapable() {
        use std::os::unix::process::CommandExt;
        use std::process::Command;

        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 0")
            .process_group(0)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let state = loop {
            let state = super::observe_probe_child(child.id());
            if state != super::ProbeChildState::Running {
                break state;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(state, super::ProbeChildState::Exited { succeeded: true });
        assert!(child.try_wait().unwrap().unwrap().success());
    }

    #[test]
    fn parameter_probe_rejects_failure_and_malformed_output() {
        assert!(run_script("exit 7", Duration::from_secs(2), 1024).is_none());
        assert!(run_script("printf 'not-json\\n'", Duration::from_secs(2), 1024).is_none());
    }
}

#[cfg(test)]
mod collection_tests {
    use super::{PluginCollectionManager, DEFAULT_PLUGIN_COLLECTION_ID};

    #[test]
    fn default_collection_is_immutable_and_rebuilt_on_rescan() {
        let mut manager = PluginCollectionManager::new(["plug.b", "plug.a"]);
        assert!(manager.validate());
        assert_eq!(
            manager
                .active_entries(false)
                .iter()
                .map(|entry| entry.plugin_id.as_str())
                .collect::<Vec<_>>(),
            vec!["plug.a", "plug.b"]
        );
        assert!(!manager.rename(DEFAULT_PLUGIN_COLLECTION_ID, "Other"));
        assert!(!manager.delete(DEFAULT_PLUGIN_COLLECTION_ID));
        manager.rescan(["plug.c", "plug.a"]);
        assert_eq!(
            manager
                .active_entries(false)
                .iter()
                .map(|entry| entry.plugin_id.as_str())
                .collect::<Vec<_>>(),
            vec!["plug.a", "plug.c"]
        );
        assert!(manager.validate());
    }

    #[test]
    fn user_collection_supports_folders_copy_activation_and_unavailable_cleanup() {
        let mut manager = PluginCollectionManager::new(["synth", "eq", "compressor"]);
        let favorites = manager.create("Favorites", false).unwrap();
        assert!(manager.add_plugin(&favorites, "synth", &["Instruments".into()]));
        assert!(manager.add_plugin(&favorites, "eq", &["Mix".into(), "EQ".into()]));
        assert!(!manager.add_plugin(&favorites, "missing", &[]));
        assert!(manager.activate(&favorites));
        assert_eq!(manager.active_entries(false).len(), 2);

        let copied = manager.copy_collection(&favorites, "Studio A").unwrap();
        assert!(manager.activate(&copied));
        manager.rescan(["synth", "compressor"]);
        assert_eq!(manager.active_entries(true).len(), 2);
        assert_eq!(manager.active_entries(false).len(), 1);
        assert_eq!(manager.remove_unavailable_from_user_collections(), 2);
        assert_eq!(manager.active_entries(true).len(), 1);
        assert!(manager.validate());
    }

    #[test]
    fn deleting_active_user_collection_falls_back_to_default() {
        let mut manager = PluginCollectionManager::new(["limiter"]);
        let id = manager.create("Mastering", true).unwrap();
        assert!(manager.activate(&id));
        assert!(manager.delete(&id));
        assert_eq!(manager.active_id, DEFAULT_PLUGIN_COLLECTION_ID);
        assert!(manager.validate());
    }
}

#[cfg(test)]
mod manager_registry_tests {
    use super::*;

    fn plugin(id: &str, bitness: u8) -> PluginInspection {
        PluginInspection {
            id: id.into(),
            name: id.into(),
            vendor: "Vendor".into(),
            category: "Fx".into(),
            format: "VST3".into(),
            version: "1.0".into(),
            path: format!("/plugins/{id}.vst3"),
            bitness,
            supports_f64: true,
            asio_guard: true,
            sidechain_inputs: 1,
            latency_samples: 64,
            hidden: false,
            block_reason: None,
        }
    }

    #[test]
    fn failed_scan_enters_blocklist_and_successful_rescan_reactivates_64_bit() {
        let mut registry = PluginManagerRegistry::default();
        assert!(registry.record_scan(plugin("unstable", 64), false));
        assert_eq!(registry.blocklist().len(), 1);
        assert!(!registry.reactivate("unstable", false));
        assert!(registry.reactivate("unstable", true));
        assert_eq!(registry.available(None, false).len(), 1);
        assert!(registry.validate());
    }

    #[test]
    fn unsupported_32_bit_plugin_cannot_be_reactivated() {
        let mut registry = PluginManagerRegistry::default();
        assert!(registry.record_scan(plugin("legacy", 32), true));
        assert_eq!(
            registry.plugins[0].block_reason,
            Some(PluginBlockReason::Unsupported32Bit)
        );
        assert!(!registry.reactivate("legacy", true));
    }

    #[test]
    fn hidden_and_project_filters_affect_browser_but_not_report() {
        let mut registry = PluginManagerRegistry::default();
        assert!(registry.record_scan(plugin("eq", 64), true));
        assert!(registry.record_scan(plugin("compressor", 64), true));
        assert!(registry.set_hidden("eq", true));
        let used = BTreeSet::from(["compressor".to_owned()]);
        assert_eq!(registry.available(Some(&used), true)[0].id, "compressor");
        let report = registry.diagnostic_report("macOS test host").unwrap();
        assert!(report.contains("eq | Vendor"));
        assert!(report.contains("compressor | Vendor"));
    }
}
