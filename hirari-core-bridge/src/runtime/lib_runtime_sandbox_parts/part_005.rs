

// --- Round-21 P2#3 / round-23 P2#3+P2#4: relink identity registration ---
//
// The engine-touching swap itself stays covered by the roundtrip relink
// tests (`lib_tests_project_roundtrip.rs`); these tests pin the identity
// registration seam: a successful relink must key the candidate path in
// the probe registry so the save-time stamp (placeholder record removed
// by then) re-emits the vendor onto the new instance instead of resaving
// `None` — but only a vendor the candidate binary actually verified
// (catalog/probe) or byte-identity proved. The probe step is injected,
// so probe success/failure is simulated by registering (or not)
// exactly what the real `probe_and_register_plugin_metadata` would
// register: hash-bound to the candidate binary's hash. Registry paths
// are unique per test (the registry is process-global).
//
// Semantics changed in round-23 (batch 334), declared per test below:
// the round-21 portable-probe-failure carryover test now asserts NO
// carry (hash-only), and the same-path test is split into
// byte-identical carry vs replaced-binary no-carry.
#[cfg(test)]
mod relink_identity_registration_tests {
    use super::*;
    use std::cell::Cell;

    fn placeholder(
        stored_path: &str,
        vendor: Option<&str>,
        plugin_version: &str,
    ) -> crate::project::MissingPluginPlaceholder {
        crate::project::MissingPluginPlaceholder {
            engine_host: 1,
            track_id: 1,
            slot: 0,
            placeholder_path: "builtin://hirari-relink-identity-test".into(),
            stored_path: stored_path.to_owned(),
            plugin_id: "FooSynth".into(),
            binary_hash: "ab".repeat(32),
            vendor: vendor.map(str::to_owned),
            plugin_version: plugin_version.to_owned(),
            state_blob: vec![],
            gui_state: vec![],
            parameter_values: vec![],
            bypassed: false,
            reason: "test".into(),
        }
    }

    /// The vendor the save-time stamp puts on a derived instance at
    /// `candidate` carrying `binary_hash`, with no placeholder record
    /// (the post-relink state: the placeholder was consumed by the
    /// swap). The hash rides along so the stamp's hash-binding rule
    /// is exercised exactly as at a real resave.
    fn stamped_vendor(candidate: &str, binary_hash: &str) -> Option<String> {
        let instance: crate::project_contracts::PluginInstanceContract =
            serde_json::from_str(&format!(
                r#"{{"instance_id":"track:1:slot:0","track_id":1,"format":"Vst3","bundle_path":{},"plugin_id":"FooSynth","binary_hash":{}}}"#,
                serde_json::to_string(candidate).expect("path serializes"),
                serde_json::to_string(binary_hash).expect("hash serializes")
            ))
            .expect("instance parses");
        let mut plugins = vec![instance];
        crate::project_contracts::stamp_plugin_probe_identities(&mut plugins, &[]);
        plugins[0].vendor.clone()
    }

    #[test]
    fn portable_relink_probe_no_vendor_does_not_carry_the_stored_vendor() {
        // Round-23 P2#4 test (d) — SEMANTICS CHANGED from round-21:
        // portable relink (candidate path != stored path, catalog row
        // unreported, hash differs) whose probe reports no vendor
        // (failure / AU / unparseable) must NOT carry the stored
        // vendor under the candidate path. The portable matcher
        // judged only name+format, so it carries no vendor evidence;
        // registration is hash-only and the resave stamps `None`
        // instead of persisting a possibly-wrong vendor.
        let candidate = "/hirari-test-r23/portable-probe-no-vendor/FooSynth.vst3";
        let candidate_hash = "22".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            Some("Acme Audio"),
            "2.4.1",
        );
        let probed = Cell::new(false);
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &candidate_hash,
            "portable_identity",
            "",
            "",
            |path| {
                probed.set(true);
                assert_eq!(path, candidate, "the probe targets the candidate path");
                // Probe failure/AU: registers no vendor, exactly like
                // `probe_and_register_plugin_metadata` when the probe
                // reports no descriptor vendor.
            },
        );
        assert!(probed.get(), "a different-path relink with no catalog vendor must probe");
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path carries a hash-only registration");
        assert_eq!(
            identity.vendor, None,
            "the stored vendor must not be carried onto an unverified portable candidate"
        );
        assert_eq!(identity.version, "");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(candidate_hash.as_str()),
            "the hash-only entry binds the candidate hash"
        );
        assert_eq!(
            stamped_vendor(candidate, &candidate_hash),
            None,
            "the save stamp at the new path must emit no vendor"
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn hash_relink_to_a_new_path_carries_the_stored_vendor_when_the_probe_reports_none() {
        // Decision-table row 4: a byte-identical copy found by the
        // hash stage at a NEW path — hash equality proves identity,
        // so the stored vendor (vendor only) may carry even when the
        // probe reports none (e.g. AU).
        let candidate = "/hirari-test-r23/hash-moved-carry/FooSynth.vst3";
        let stored_hash = "ab".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            Some("Acme Audio"),
            "2.4.1",
        );
        assert_eq!(entry.binary_hash.as_str(), stored_hash.as_str());
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &stored_hash,
            "binary_hash",
            "",
            "",
            |_| {},
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(identity.vendor.as_deref(), Some("Acme Audio"));
        assert_eq!(
            identity.version, "",
            "the moved-copy carry is vendor-only: version stays unasserted"
        );
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(stored_hash.as_str())
        );
        assert_eq!(
            stamped_vendor(candidate, &stored_hash).as_deref(),
            Some("Acme Audio"),
            "byte-identical moved copy stamps the stored vendor"
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn same_path_byte_identical_relink_carries_the_placeholder_identity_without_probing() {
        // Round-23 P2#3 test (b): same path AND candidate hash == stored
        // hash (hash stage, byte-identical) — the placeholder identity
        // carries hash-bound and no probe is paid for.
        let candidate = "/hirari-test-r23/hash-same-path/FooSynth.vst3";
        let stored_hash = "ab".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(candidate, Some("Acme Audio"), "2.4.1");
        assert_eq!(entry.binary_hash.as_str(), stored_hash.as_str());
        let probed = Cell::new(false);
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &stored_hash,
            "binary_hash",
            "",
            "",
            |_| {
                probed.set(true);
            },
        );
        assert!(!probed.get(), "a byte-identical same-path relink must not probe");
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(identity.vendor.as_deref(), Some("Acme Audio"));
        assert_eq!(identity.version, "2.4.1");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(stored_hash.as_str()),
            "the carry is hash-bound to the stored hash"
        );
        assert_eq!(
            stamped_vendor(candidate, &stored_hash).as_deref(),
            Some("Acme Audio"),
            "the save stamp hits for the byte-identical binary"
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn same_path_replaced_binary_does_not_carry_the_stale_vendor() {
        // Round-23 P2#3 test (a): same path but the binary was replaced
        // in place (candidate hash != stored hash, portable stage) and
        // the probe reports no vendor. Load seeded the registry under
        // the stored path bound to the OLD hash with the stored vendor;
        // registration must not leave that binding alive nor re-assert
        // the placeholder vendor: the entry becomes hash-only bound to
        // the new hash and the resave stamp misses (vendor `None`).
        let candidate = "/hirari-test-r23/same-path-replaced/FooSynth.vst3";
        let old_hash = "11".repeat(32);
        let new_hash = "22".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        // Load-seeding simulation (restore_project_track_index): stored
        // identity bound to the stored (old) hash at the stored path.
        crate::project_contracts::register_plugin_probe_identity_with_hash(
            candidate,
            Some("Acme Audio"),
            "2.4.1",
            Some(old_hash.as_str()),
        );
        let mut entry = placeholder(candidate, Some("Acme Audio"), "2.4.1");
        entry.binary_hash = old_hash.clone();
        let probed = Cell::new(false);
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &new_hash,
            "portable_identity",
            "",
            "",
            |path| {
                probed.set(true);
                assert_eq!(path, candidate);
                // Probe unavailable/AU: registers no vendor.
            },
        );
        assert!(
            probed.get(),
            "a replaced same-path binary is treated like portable: probe before any carry"
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("a hash-only registration replaces the stale binding");
        assert_eq!(
            identity.vendor, None,
            "the stale placeholder vendor must not survive onto the replaced binary"
        );
        assert_eq!(identity.version, "", "the stale version must not survive either");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(new_hash.as_str()),
            "the entry is bound to the candidate (new) hash"
        );
        assert_eq!(
            stamped_vendor(candidate, &new_hash),
            None,
            "the resave stamp for the replaced binary emits no vendor"
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn same_path_replaced_binary_keeps_probe_truth_over_placeholder_values() {
        // Round-23 P2#3 defect (b): the probe already ran (during
        // insert) and registered the NEW binary's truth bound to the
        // new hash. Registration must preserve it — the legacy
        // same-path merge overwrote vendor/version with placeholder
        // stale values while the binding stayed at the new hash, so
        // the stamp persisted the OLD vendor onto the new binary.
        let candidate = "/hirari-test-r23/same-path-probe-truth/FooSynth.vst3";
        let old_hash = "33".repeat(32);
        let new_hash = "44".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        // Probe-first simulation: candidate truth bound to new hash.
        crate::project_contracts::register_plugin_probe_identity_with_hash(
            candidate,
            Some("New Works"),
            "5.0",
            Some(new_hash.as_str()),
        );
        let mut entry = placeholder(candidate, Some("Acme Audio"), "2.4.1");
        entry.binary_hash = old_hash;
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &new_hash,
            "portable_identity",
            "",
            "",
            |_| {
                // Already probed during insert: nothing new reported.
            },
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(
            identity.vendor.as_deref(),
            Some("New Works"),
            "probed truth must win over placeholder stale values"
        );
        assert_eq!(identity.version, "5.0");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(new_hash.as_str())
        );
        assert_eq!(
            stamped_vendor(candidate, &new_hash).as_deref(),
            Some("New Works")
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn relink_catalog_vendor_wins_without_probing() {
        // Round-23 test (e): a catalog row reporting a vendor is
        // decision-table row 2 — registered hash-bound as-is (winning
        // over the stored vendor) and the probe is not paid for.
        let candidate = "/hirari-test-r23/catalog-vendor/FooSynth.vst3";
        let candidate_hash = "55".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            Some("Acme Audio"),
            "2.4.1",
        );
        let probed = Cell::new(false);
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &candidate_hash,
            "portable_identity",
            "Catalog Works",
            "4.0",
            |_| {
                probed.set(true);
            },
        );
        assert!(!probed.get(), "a catalog-reported vendor must not be re-probed");
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(
            identity.vendor.as_deref(),
            Some("Catalog Works"),
            "the catalog vendor wins over the stored vendor"
        );
        assert_eq!(identity.version, "4.0");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(candidate_hash.as_str())
        );
        assert_eq!(
            stamped_vendor(candidate, &candidate_hash).as_deref(),
            Some("Catalog Works")
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn relink_probe_reported_vendor_is_the_candidate_truth() {
        // Round-23 test (c): decision-table row 3 — the probe reports
        // the candidate binary's own (different) vendor, hash-bound
        // exactly as `probe_and_register_plugin_metadata` registers
        // it: probed wins over the stored vendor, no carry.
        let candidate = "/hirari-test-r23/probe-vendor/FooSynth.vst3";
        let candidate_hash = "66".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            Some("Acme Audio"),
            "2.4.1",
        );
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &candidate_hash,
            "portable_identity",
            "",
            "",
            |path| {
                crate::project_contracts::register_plugin_probe_identity_with_hash(
                    path,
                    Some("Probed Works"),
                    "3.0",
                    Some(candidate_hash.as_str()),
                );
            },
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(identity.vendor.as_deref(), Some("Probed Works"));
        assert_eq!(identity.version, "3.0");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(candidate_hash.as_str())
        );
        assert_eq!(
            stamped_vendor(candidate, &candidate_hash).as_deref(),
            Some("Probed Works")
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn relink_probe_failure_without_a_placeholder_vendor_registers_hash_only() {
        // No source reports a vendor: nothing is fabricated (the save
        // keeps the legacy `None`, and the relink itself already
        // succeeded — registration never fails it). Round-23: with a
        // candidate hash present the entry is hash-only (binds the
        // candidate hash, stamps nothing); with no candidate hash it
        // registers nothing at all.
        let candidate = "/hirari-test-r23/probe-failure-no-vendor/FooSynth.vst3";
        let candidate_hash = "77".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder("/Library/Audio/Plug-Ins/VST3/FooSynth.vst3", None, "");
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &candidate_hash,
            "portable_identity",
            "",
            "",
            |_| {},
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("a hash-only registration binds the candidate hash");
        assert_eq!(identity.vendor, None);
        assert_eq!(identity.version, "");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(candidate_hash.as_str())
        );
        assert_eq!(stamped_vendor(candidate, &candidate_hash), None);
        crate::project_contracts::clear_plugin_probe_identity(candidate);

        let unhashed = "/hirari-test-r23/probe-failure-no-hash/FooSynth.vst3";
        crate::project_contracts::clear_plugin_probe_identity(unhashed);
        register_relinked_plugin_identity(&entry, unhashed, "", "portable_identity", "", "", |_| {});
        assert_eq!(
            crate::project_contracts::plugin_probe_identity_for_path(unhashed),
            None,
            "no vendor source and no candidate hash must register nothing"
        );
        crate::project_contracts::clear_plugin_probe_identity(unhashed);
    }
}
