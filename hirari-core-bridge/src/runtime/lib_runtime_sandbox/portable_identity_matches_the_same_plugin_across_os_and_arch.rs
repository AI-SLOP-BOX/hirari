

#[cfg(test)]
mod portable_relink_identity_tests {
    use super::*;

    fn candidate(
        name: &str,
        format: &str,
        path: &str,
        binary_hash: &str,
    ) -> crate::plugin_catalog::InstalledPlugin {
        crate::plugin_catalog::InstalledPlugin {
            id: format!("{name}.{format}.test"),
            name: name.to_owned(),
            format: format.to_owned(),
            path: path.to_owned(),
            installed: true,
            sandboxed: true,
            capability: "sandbox-ready".to_owned(),
            binary_hash: binary_hash.to_owned(),
            binary_bytes: 42,
            modified_unix_seconds: 1,
            quarantined: false,
            tags: vec![format.to_owned()],
            favorite: false,
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        }
    }

    #[test]
    fn portable_identity_matches_the_same_plugin_across_os_and_arch() {
        // Saved on macOS (bundle path, Mach-O hash, arm64 host arch in
        // the project); installed on Linux as a different-content
        // bundle. Name+format agree, hash/arch/version do not — the
        // portable stage must still find exactly this candidate.
        let stored = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            "FooSynth",
        )
        .expect("a .vst3 stored path yields a portable identity");
        assert_eq!(stored.name, "FooSynth");
        assert_eq!(stored.format, "vst3");

        let linux_build = candidate(
            "FooSynth",
            "vst3",
            "/usr/lib/vst3/FooSynth.vst3",
            &"11".repeat(32),
        );
        let mut probed = linux_build.clone();
        probed.architecture = "x86_64".to_owned();
        probed.bitness = 64;
        probed.version = "2.4.1".to_owned();
        let catalog = vec![probed];
        assert_eq!(
            portable_relink_candidate_paths(&stored, &catalog),
            vec!["/usr/lib/vst3/FooSynth.vst3".to_owned()],
            "different hash/arch/version/bundle location must not block the portable match"
        );
    }

    #[test]
    fn portable_identity_refuses_a_same_name_plugin_from_a_different_vendor() {
        // Both sides report a vendor and they disagree: the candidate
        // is a genuinely different plug-in that happens to share the
        // bundle name, so it must not match.
        let stored = portable_identity_for_stored_path_with_vendor(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            "FooSynth",
            Some("Acme Audio"),
        )
        .expect("stored identity with vendor");
        let mut other_vendor = candidate(
            "FooSynth",
            "vst3",
            "/usr/lib/vst3/FooSynth.vst3",
            &"22".repeat(32),
        );
        other_vendor.vendor = "OtherWorks".to_owned();
        assert_eq!(
            portable_relink_candidate_paths(&stored, &[other_vendor]),
            Vec::<String>::new(),
            "a reported vendor mismatch must refuse the candidate"
        );

        // Same vendor (modulo case/punctuation normalization) matches.
        let mut same_vendor = candidate(
            "FooSynth",
            "vst3",
            "/home/user/.vst3/FooSynth.vst3",
            &"33".repeat(32),
        );
        same_vendor.vendor = "acme-audio".to_owned();
        assert_eq!(
            portable_relink_candidate_paths(&stored, &[same_vendor]),
            vec!["/home/user/.vst3/FooSynth.vst3".to_owned()]
        );
    }

    #[test]
    fn portable_identity_does_not_block_on_a_one_sided_vendor() {
        // The filesystem scan leaves candidate vendor empty (unreported,
        // not a different vendor), so a stored vendor alone cannot
        // refuse the only name+format candidate; the registry's
        // `unknown` sentinel is likewise unreported.
        let stored = portable_identity_for_stored_path_with_vendor(
            "/Library/Audio/Plug-Ins/CLAP/BarFx.clap",
            "BarFx",
            Some("Acme Audio"),
        )
        .expect("stored identity with vendor");
        let unreported = candidate(
            "BarFx",
            "clap",
            "/usr/lib/clap/BarFx.clap",
            &"44".repeat(32),
        );
        let mut sentinel = unreported.clone();
        sentinel.vendor = "unknown".to_owned();
        sentinel.path = "/home/user/.clap/BarFx.clap".to_owned();
        assert_eq!(
            portable_relink_candidate_paths(&stored, &[unreported, sentinel]),
            vec![
                "/home/user/.clap/BarFx.clap".to_owned(),
                "/usr/lib/clap/BarFx.clap".to_owned(),
            ],
            "unreported vendors match, and two such candidates stay visible as ambiguous"
        );
    }

    #[test]
    fn portable_identity_reports_ambiguity_instead_of_picking() {
        let stored = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            "FooSynth",
        )
        .expect("stored identity");
        let catalog = vec![
            candidate(
                "FooSynth",
                "vst3",
                "/usr/lib/vst3/FooSynth.vst3",
                &"55".repeat(32),
            ),
            candidate(
                "FooSynth",
                "vst3",
                "/opt/plugins/FooSynth.vst3",
                &"66".repeat(32),
            ),
            candidate(
                "OtherFx",
                "vst3",
                "/usr/lib/vst3/OtherFx.vst3",
                &"77".repeat(32),
            ),
        ];
        assert_eq!(
            portable_relink_candidate_paths(&stored, &catalog),
            vec![
                "/opt/plugins/FooSynth.vst3".to_owned(),
                "/usr/lib/vst3/FooSynth.vst3".to_owned(),
            ],
            "every same name+format candidate is reported (sorted) so the caller can refuse ambiguous"
        );
    }

    #[test]
    fn portable_identity_requires_the_same_format() {
        // A saved AU (.component) must not substitute a VST3/CLAP build
        // of the same stem, and a saved VST3 must not take the CLAP.
        let stored_au = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/Components/FooSynth.component",
            "FooSynth",
        )
        .expect("AU stored identity");
        assert_eq!(stored_au.format, "au");
        let catalog = vec![
            candidate(
                "FooSynth",
                "vst3",
                "/usr/lib/vst3/FooSynth.vst3",
                &"55".repeat(32),
            ),
            candidate(
                "FooSynth",
                "clap",
                "/usr/lib/clap/FooSynth.clap",
                &"66".repeat(32),
            ),
        ];
        assert_eq!(
            portable_relink_candidate_paths(&stored_au, &catalog),
            Vec::<String>::new(),
            "cross-format builds never portable-match"
        );
    }

    #[test]
    fn portable_identity_uses_catalog_name_normalization() {
        // Spaces/punctuation/case in the saved bundle stem normalize
        // exactly like catalog names do.
        let stored = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/VST3/Foo Bar (FX).vst3",
            "Foo Bar (FX)",
        )
        .expect("stored identity");
        let catalog = vec![candidate(
            "FooBarFX",
            "vst3",
            "/usr/lib/vst3/FooBarFX.vst3",
            &"88".repeat(32),
        )];
        assert_eq!(
            portable_relink_candidate_paths(&stored, &catalog),
            vec!["/usr/lib/vst3/FooBarFX.vst3".to_owned()]
        );
        assert_eq!(portable_name_key("Foo Bar (FX)"), "foobarfx");
    }

    #[test]
    fn portable_identity_skips_quarantined_candidates() {
        let stored = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            "FooSynth",
        )
        .expect("stored identity");
        let mut quarantined = candidate(
            "FooSynth",
            "vst3",
            "/usr/lib/vst3/FooSynth.vst3",
            &"99".repeat(32),
        );
        quarantined.quarantined = true;
        assert_eq!(
            portable_relink_candidate_paths(&stored, &[quarantined]),
            Vec::<String>::new(),
            "a quarantined binary is never a relink target"
        );
    }

    #[test]
    fn portable_identity_is_none_without_a_derivable_format_or_name() {
        assert_eq!(
            portable_identity_for_stored_path("/opt/plugins/Foo.so", "Foo.so"),
            None,
            "an unclassified extension yields no portable identity (never guessed)"
        );
        assert_eq!(
            portable_identity_for_stored_path("", "FooSynth"),
            None,
            "no stored path means no derivable format"
        );
        assert_eq!(
            portable_identity_for_stored_path("/Library/Audio/Plug-Ins/VST3/.vst3", ""),
            None,
            "an empty normalized name yields no identity"
        );
    }

    #[test]
    fn portable_identity_reads_windows_saved_paths_on_any_host() {
        // A project saved on Windows carries backslash paths; the stem
        // and format must still derive when opened elsewhere.
        let stored = portable_identity_for_stored_path(
            r"C:\Program Files\Steinberg\VST3\WinFx.vst3",
            "WinFx",
        )
        .expect("windows-saved identity");
        assert_eq!(stored.name, "WinFx");
        assert_eq!(stored.format, "vst3");
        let catalog = vec![candidate(
            "WinFx",
            "vst3",
            "/usr/lib/vst3/WinFx.vst3",
            &"aa".repeat(32),
        )];
        assert_eq!(
            portable_relink_candidate_paths(&stored, &catalog),
            vec!["/usr/lib/vst3/WinFx.vst3".to_owned()]
        );
    }
}

// --- Round-19 relink hardening (C-R1 / C-R2 / move-failure / parameters) ---
//
// The engine-touching production paths compose the pure helpers above
// (`hash_relink_candidate_paths`, `placeholder_restore_move`,
// `relink_all_result_entry`) with `add_sandboxed_plugin*` /
// `move_plugin` / `remove_plugin`. There is no move-failure fault seam
// in the engine (`move_plugin` is only reachable-false via the rejected
// `from == to` and out-of-range indexes, both excluded before the call
// site), and the quarantine store is process-global, so the restore /
// move-failure sequences are exercised here as exact remove-then-insert
// chain simulations (the engine move's documented semantics) driven by
// the production helpers, with the production quarantine flags passed
// in explicitly. Engine-level relink coverage stays in
// `lib_tests_project_roundtrip.rs` (missing / hash / no-match cases).
#[cfg(test)]
mod relink_hardening_tests {
    use super::*;

    fn candidate(path: &str, binary_hash: &str, quarantined: bool) -> crate::plugin_catalog::InstalledPlugin {
        crate::plugin_catalog::InstalledPlugin {
            id: "test.plugin".to_owned(),
            name: "test".to_owned(),
            format: "vst3".to_owned(),
            path: path.to_owned(),
            installed: true,
            sandboxed: true,
            capability: "sandbox-ready".to_owned(),
            binary_hash: binary_hash.to_owned(),
            binary_bytes: 42,
            modified_unix_seconds: 1,
            quarantined,
            tags: vec!["vst3".to_owned()],
            favorite: false,
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        }
    }

    /// Engine `move_plugin` semantics: remove at `from`, insert at `to`.
    fn apply_move(chain: &mut Vec<&'static str>, from: usize, to: usize) {
        let moved = chain.remove(from);
        chain.insert(to, moved);
    }

    #[test]
    fn hash_candidates_exclude_a_quarantined_stored_path_even_when_its_hash_matches() {
        // C-R1 regression: the binary at the stored path hashes to the
        // stored hash but is quarantined. It must not be a candidate —
        // not when it is the only match (hash stage then refuses via
        // the portable/no-match path, placeholder intact), and not as a
        // second, ambiguity-inflating entry next to a valid moved copy.
        let hash = "ab".repeat(32);
        let stored_path = "/opt/plugins/FooSynth.vst3";
        let quarantined_at_stored = candidate(stored_path, &hash, true);

        assert_eq!(
            hash_relink_candidate_paths(
                &[quarantined_at_stored.clone()],
                stored_path,
                &hash,
                true,
                true,
            ),
            Vec::<String>::new(),
            "a quarantined binary at the stored path is never pushed as a candidate"
        );

        let moved_valid = candidate("/moved/FooSynth.vst3", &hash, false);
        assert_eq!(
            hash_relink_candidate_paths(
                &[quarantined_at_stored, moved_valid],
                stored_path,
                &hash,
                true,
                true,
            ),
            vec!["/moved/FooSynth.vst3".to_owned()],
            "excluding the quarantined stored path must not block a valid byte-identical copy elsewhere"
        );
    }

    #[test]
    fn hash_candidates_include_a_clean_stored_path_when_its_hash_matches() {
        let hash = "cd".repeat(32);
        let stored_path = "/opt/plugins/FooSynth.vst3";
        // Not in the catalog at all (unscanned root): the stored path is
        // still a candidate on hash match, as before.
        assert_eq!(
            hash_relink_candidate_paths(&[], stored_path, &hash, true, false),
            vec![stored_path.to_owned()]
        );
        // Hash mismatch at the stored path: never a candidate.
        assert_eq!(
            hash_relink_candidate_paths(&[], stored_path, &hash, false, false),
            Vec::<String>::new()
        );
        // Empty stored hash: no hash-stage candidates (portable fallback era).
        assert_eq!(
            hash_relink_candidate_paths(&[], stored_path, "", true, false),
            Vec::<String>::new()
        );
    }

    #[test]
    fn second_last_placeholder_restores_to_its_slot_after_insert_failure() {
        // Chain [A, B, P(slot 2), C]: remove P, candidate insert fails,
        // placeholder re-appended at the end (index 3), then the restore
        // move must run — appended index slot+1 differs from slot.
        let slot = 2usize;
        let mut chain = vec!["A", "B", "P", "C"];
        chain.remove(slot);
        chain.push("P");
        assert_eq!(chain, vec!["A", "B", "C", "P"]);
        let (from, to) = placeholder_restore_move(chain.len() as u32, slot as u32)
            .expect("second-from-last restore must move the appended placeholder");
        assert_eq!((from, to), (3, 2));
        apply_move(&mut chain, from as usize, to as usize);
        assert_eq!(
            chain,
            vec!["A", "B", "P", "C"],
            "placeholder back at its slot: missing_plugins_json sees it and a retry is accepted"
        );
        assert_eq!(chain[slot], "P");
    }

    #[test]
    fn placeholder_restore_move_is_exact_for_every_slot() {
        // Exhaustive: for every chain length and slot, remove + append +
        // production move decision restores the original order. The last
        // slot needs no move (appended index == slot; the engine rejects
        // move(x, x)); every other slot moves exactly once from the end.
        for count in 1..=6u32 {
            for slot in 0..count {
                let mut chain: Vec<&'static str> = if count == 1 {
                    vec!["P"]
                } else if slot == 0 {
                    let mut names = vec!["P"];
                    names.extend(["A", "B", "C", "D", "E"].into_iter().take((count - 1) as usize));
                    names
                } else {
                    let mut names: Vec<&'static str> =
                        ["A", "B", "C", "D", "E"].into_iter().take((slot) as usize).collect();
                    names.push("P");
                    names.extend(["F", "G", "H", "I", "J"].into_iter().take((count - 1 - slot) as usize));
                    names
                };
                let original = chain.clone();
                chain.remove(slot as usize);
                chain.push("P");
                match placeholder_restore_move(chain.len() as u32, slot) {
                    Some((from, to)) => {
                        assert_eq!(to, slot, "count {count} slot {slot}");
                        assert_eq!(from as usize, chain.len() - 1, "count {count} slot {slot}");
                        apply_move(&mut chain, from as usize, to as usize);
                    }
                    None => {
                        assert_eq!(
                            slot,
                            count - 1,
                            "only the last slot may skip the move (count {count} slot {slot})"
                        );
                    }
                }
                assert_eq!(chain, original, "count {count} slot {slot} must round-trip");
                assert_eq!(chain[slot as usize], "P");
            }
        }
        assert_eq!(placeholder_restore_move(0, 0), None, "empty chain: no move");
    }

    #[test]
    fn move_failure_restore_sequence_restores_the_original_chain() {
        // Candidate appended at the end, move to the slot fails (simulated:
        // no engine fault seam exists). The production restore sequence —
        // remove the candidate at its appended index, re-append the
        // placeholder, apply `placeholder_restore_move` — must reproduce
        // the original chain, which is what makes
        // `placeholder_intact: true` honest and a retry possible.
        let slot = 1usize;
        let original = vec!["A", "P", "B"];
        let mut chain = original.clone();
        chain.remove(slot); // placeholder removed for the swap
        chain.push("X"); // candidate appended; move(X -> slot) fails: no-op
        let candidate_index = chain.len() - 1;
        chain.remove(candidate_index);
        chain.push("P");
        let (from, to) = placeholder_restore_move(chain.len() as u32, slot as u32)
            .expect("move-failure restore must move the placeholder back");
        apply_move(&mut chain, from as usize, to as usize);
        assert_eq!(chain, original, "graph restored exactly after a failed move");
    }

    #[test]
    fn relink_all_entry_carries_parameters_applied_from_single_relink() {
        let single_ok = serde_json::json!({
            "ok": true,
            "code": "relinked",
            "track_id": 7,
            "slot": 2,
            "previous_path": "/old/Foo.vst3",
            "new_path": "/new/Foo.vst3",
            "new_binary_hash": "ef".repeat(32),
            "match_kind": "binary_hash",
            "state_applied": true,
            "parameters_applied": 3,
        });
        let entry = relink_all_result_entry(7, 2, true, &single_ok);
        assert_eq!(entry["parameters_applied"], 3, "per-slot count threaded through: {entry}");
        assert_eq!(entry["ok"], true);
        assert_eq!(entry["code"], "relinked");

        // Refusals never applied parameters: null (mirroring state_applied),
        // never a fabricated 0 that looks like a successful no-param relink.
        let single_refused = serde_json::json!({
            "ok": false,
            "code": "relink_move_failed",
            "track_id": 7,
            "slot": 2,
            "new_path": "/new/Foo.vst3",
            "match_kind": "binary_hash",
            "placeholder_restored": true,
        });
        let refused_entry = relink_all_result_entry(7, 2, false, &single_refused);
        assert!(
            refused_entry["parameters_applied"].is_null(),
            "absent in the single response stays null: {refused_entry}"
        );
        assert_eq!(
            refused_entry["placeholder_restored"], true,
            "restore honesty threaded through relink_all: {refused_entry}"
        );
    }
}
