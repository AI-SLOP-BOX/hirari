

    /// Injection failure must leave the just-published preset
    /// byte-identical: the atomic temp+sync+rename either replaces
    /// the file wholesale or leaves it untouched, and only the temp
    /// sibling is cleaned up. The kept file still loads sandboxless
    /// (its sandbox slot is then a named skip at apply, covered by
    /// the caller-level test below).
    #[test]
    fn sandbox_injection_failure_keeps_published_preset_byte_identical_and_loadable() {
        let dir = preset_temp_dir("sandbox-injection-kept");
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, _preset_json) = seed_and_capture_sandbox_strip(&core);
        let track = document_track(&core, source);
        assert_eq!(
            track.sandbox_plugin_paths,
            vec!["builtin://passthrough".to_owned()]
        );

        let preset =
            crate::HirariCore::track_preset_file_for_track(&track, "KeptChain".to_owned());
        let path = crate::templates::save_track_preset_file(&dir, &preset)
            .expect("preset must publish");
        let published = std::fs::read(&path).expect("published preset must be readable");
        assert!(
            !String::from_utf8_lossy(&published).contains("sandbox_plugin_path"),
            "the published struct json carries no sidecar yet"
        );

        SANDBOX_PRESET_INJECTION_FAULT.with(|fault| fault.set(true));
        let injected = crate::HirariCore::persist_sandbox_plugin_paths_in_preset_file(
            &path, &preset, &track,
        );
        SANDBOX_PRESET_INJECTION_FAULT.with(|fault| fault.set(false));
        assert!(
            injected.is_err(),
            "the armed fault must fail the injection: {injected:?}"
        );

        assert_eq!(
            std::fs::read(&path).expect("kept preset must be readable"),
            published,
            "a failed injection must leave the published preset byte-identical"
        );
        let names: Vec<String> = std::fs::read_dir(&dir)
            .expect("preset dir must list")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            vec!["KeptChain.trackpreset".to_owned()],
            "no temp sibling may remain: {names:?}"
        );

        let loaded = crate::templates::load_track_preset_file(&path)
            .expect("kept preset must still load");
        assert_eq!(
            loaded.plugins[1].plugin_type,
            crate::effect_chain_nodes::SANDBOX_KIND
        );

        // Disarmed, the same injection succeeds (the rename path).
        crate::HirariCore::persist_sandbox_plugin_paths_in_preset_file(&path, &preset, &track)
            .expect("injection must succeed once disarmed");
        let injected_text = std::fs::read_to_string(&path).expect("preset must be readable");
        assert!(
            injected_text.contains("\"sandbox_plugin_path\": \"builtin://passthrough\""),
            "the injected preset must record the sandbox path: {injected_text}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Caller contract for an injection failure during save:
    /// failure-with-preset-kept. The response is NOT `ok:true` (the
    /// UI branches only on `ok`, so a success-with-warning would
    /// paint as a plain SAVED and hide the degraded slots), it
    /// reports the same `track_preset_save_failed` code as before,
    /// and it says machine-readably (`preset_kept`) that the
    /// published sandboxless preset file remains on disk, loadable
    /// for its built-in slots and refused by name for its sandbox
    /// slot at apply. A later save with the fault disarmed succeeds
    /// cleanly and records the sidecar.
    #[test]
    fn sandbox_save_injection_failure_reports_failure_but_keeps_sandboxless_preset() {
        let dir = preset_temp_dir("sandbox-save-injection-kept");
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, _preset_json) = seed_and_capture_sandbox_strip(&core);

        SANDBOX_PRESET_INJECTION_FAULT.with(|fault| fault.set(true));
        let saved = parse(&core.save_track_preset_json_in_dir(
            source,
            "KeptChain",
            &dir.to_string_lossy(),
        ));
        SANDBOX_PRESET_INJECTION_FAULT.with(|fault| fault.set(false));

        assert_ne!(
            saved["ok"], true,
            "injection failure is a failure, not success-with-warning: {saved}"
        );
        assert_eq!(saved["code"], "track_preset_save_failed", "{saved}");
        assert_eq!(saved["preset_kept"], true, "{saved}");
        assert_eq!(saved["name"], "KeptChain");
        assert!(
            saved["path"]
                .as_str()
                .is_some_and(|path| path.ends_with("KeptChain.trackpreset")),
            "{saved}"
        );
        assert!(
            saved["message"]
                .as_str()
                .is_some_and(|message| message.contains("kept")),
            "the message must say the preset was kept: {saved}"
        );

        let path = dir.join("KeptChain.trackpreset");
        assert!(
            path.is_file(),
            "the published preset must be kept, not deleted"
        );
        let text = std::fs::read_to_string(&path).expect("kept preset must be readable");
        assert!(
            !text.contains("sandbox_plugin_path"),
            "the kept preset is sandboxless: {text}"
        );
        let loaded = crate::templates::load_track_preset_file(&path)
            .expect("kept preset must still load");
        assert_eq!(loaded.plugins.len(), 2);
        assert_eq!(
            loaded.plugins[1].plugin_type,
            crate::effect_chain_nodes::SANDBOX_KIND
        );

        // Sandboxless at apply: the sandbox slot is a named skip
        // before any mutation (built-in slots alone would apply).
        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");
        let depth_before = core.undo_depth();
        let refused = parse(&core.apply_track_preset_json_in_dir(
            target,
            "KeptChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(
            refused["code"], "track_preset_sandbox_plugin_path_missing",
            "{refused}"
        );
        assert_eq!(refused["plugin_index"], 1);
        assert_eq!(core.undo_depth(), depth_before);
        assert_eq!(
            document_track(&core, target).plugin_types,
            vec![2],
            "the refused apply must leave the chain untouched"
        );

        // Recovery: a clean save succeeds and records the sidecar.
        let saved = parse(&core.save_track_preset_json_in_dir(
            source,
            "KeptChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(saved["ok"], true, "{saved}");
        assert_ne!(
            saved["preset_kept"], true,
            "a clean success carries no kept-degraded marker: {saved}"
        );
        let text = std::fs::read_to_string(&path).expect("preset must be readable");
        assert!(
            text.contains("\"sandbox_plugin_path\": \"builtin://passthrough\""),
            "the recovered save must record the sandbox path: {text}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Real-filesystem failure of the atomic replace itself: with
    /// the preset directory read-only, temp creation fails, the
    /// original file stays byte-identical, and no temp sibling is
    /// left behind. (Skipped where directory permissions are not
    /// enforced for this user, e.g. root: the probe write detects
    /// that and the fault-seam tests above cover the semantics.)
    #[cfg(unix)]
    #[test]
    fn atomic_preset_replace_in_readonly_dir_preserves_original_bytes() {
        use std::os::unix::fs::PermissionsExt;

        let dir = preset_temp_dir("atomic-replace-readonly");
        let target = dir.join("AtomicChain.trackpreset");
        let original: Vec<u8> = b"ORIGINAL-PRESET-BYTES\n".to_vec();
        std::fs::write(&target, &original).expect("original preset must write");

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
            .expect("dir must be made read-only");
        if std::fs::write(dir.join(".probe"), b"x").is_ok() {
            let _ = std::fs::remove_file(dir.join(".probe"));
            let _ =
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let replaced =
            crate::HirariCore::atomic_replace_preset_file_text(&target, "REPLACED");
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));

        assert!(
            replaced.is_err(),
            "temp creation in a read-only dir must fail: {replaced:?}"
        );
        assert_eq!(
            std::fs::read(&target).expect("original preset must be readable"),
            original,
            "a failed atomic replace must preserve the original bytes"
        );
        let names: Vec<String> = std::fs::read_dir(&dir)
            .expect("preset dir must list")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            vec!["AtomicChain.trackpreset".to_owned()],
            "no temp sibling may remain: {names:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sandbox_preset_without_admitted_path_is_named_skip_not_mid_transaction_failure() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (_source, preset_json) = seed_and_capture_sandbox_strip(&core);

        // A clipboard written before sandbox paths were recorded: the
        // slot is a bare SANDBOX_KIND marker with no sidecar path.
        let mut legacy: serde_json::Value =
            serde_json::from_str(&preset_json).expect("preset json must parse");
        legacy["plugins"][1]
            .as_object_mut()
            .expect("plugin object")
            .remove("sandbox_plugin_path");
        let legacy_json = serde_json::to_string(&legacy).expect("legacy preset serializes");

        let target_a = core.add_audio_track();
        assert_ne!(target_a, 0);
        assert!(core.add_plugin(target_a, 2), "gate must add as the old chain");
        let target_b = core.add_audio_track();
        assert_ne!(target_b, 0);

        let depth_before = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(
            &legacy_json,
            &[target_a, target_b],
        ));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(
            refused["code"], "track_strip_paste_no_applicable_tracks",
            "{refused}"
        );
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 2, "both targets are skipped by name: {refused}");
        for (index, target) in [target_a, target_b].iter().enumerate() {
            assert_eq!(skipped[index]["track_id"], *target);
            assert_eq!(
                skipped[index]["code"],
                "track_preset_sandbox_plugin_path_missing",
                "{refused}"
            );
            assert_eq!(skipped[index]["plugin_index"], 1);
        }
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a fully refused paste must record no undo entry"
        );
        assert_eq!(
            document_track(&core, target_a).plugin_types,
            vec![2],
            "the refused paste must leave target A untouched (no rollback needed)"
        );
        assert!(
            document_track(&core, target_b).plugin_types.is_empty(),
            "the refused paste must leave target B untouched"
        );

        // A recorded path the insert admission refuses (missing bundle)
        // is likewise a planned skip, naming the admission outcome.
        let mut missing: serde_json::Value =
            serde_json::from_str(&preset_json).expect("preset json must parse");
        missing["plugins"][1]["sandbox_plugin_path"] =
            serde_json::json!("/definitely/missing/hirari-plugin.clap");
        let missing_json = serde_json::to_string(&missing).expect("preset serializes");
        let refused = parse(&core.paste_track_strip_preset_json(&missing_json, &[target_a]));
        assert_eq!(refused["ok"], false, "{refused}");
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{refused}");
        assert_eq!(
            skipped[0]["code"],
            "track_preset_sandbox_plugin_not_admitted",
            "{refused}"
        );
        assert_eq!(skipped[0]["admission"], "missing-path", "{refused}");
        assert_eq!(skipped[0]["plugin_index"], 1);
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "the admission refusal must not open a transaction"
        );

        // Single apply parity: the same legacy file shape is refused by
        // the same code before any mutation, not by a rolled-back apply.
        let dir = preset_temp_dir("sandbox-legacy");
        std::fs::write(dir.join("LegacySandbox.trackpreset"), &legacy_json).unwrap();
        let refused = parse(&core.apply_track_preset_json_in_dir(
            target_a,
            "LegacySandbox",
            &dir.to_string_lossy(),
        ));
        assert_eq!(
            refused["code"], "track_preset_sandbox_plugin_path_missing",
            "{refused}"
        );
        assert_eq!(refused["plugin_index"], 1);
        assert_eq!(refused["track_id"], target_a);
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a refused single apply must record no undo entry"
        );
        assert_eq!(
            document_track(&core, target_a).plugin_types,
            vec![2],
            "the refused single apply must leave the chain untouched"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A poisoned MIDI authoring lock makes `begin_undo_transaction`
    /// return without opening anything; both the strip paste and the
    /// single-track preset apply must verify that and refuse BEFORE
    /// any mutation (no track change, no undo entry), instead of
    /// mutating ungrouped while claiming one undo step.
    #[test]
    fn strip_paste_and_preset_apply_refuse_when_authoring_lock_poisoned() {
        let dir = preset_temp_dir("poisoned-authoring-lock");
        let core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&core, &dir);
        let (_source, preset_json) = seed_and_capture_strip(&core);

        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.set_track_name(target, "Target Vox"));
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");
        core.set_track_fader(target, 0.8);

        let depth_before = core.undo_depth();

        // Poison the authoring-transaction mutex by panicking while
        // holding it (the abort-poison seam in arrangement_history).
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = core
                .midi_note_transaction_before
                .lock()
                .expect("pending lock before poisoning");
            panic!("poison midi_note_transaction_before for paste test");
        }));
        assert!(poisoned.is_err());

        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[target]));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(
            refused["code"], "track_strip_paste_transaction_unavailable",
            "{refused}"
        );
        assert_eq!(
            refused["message"],
            "the paste undo transaction could not be opened; nothing was applied",
            "{refused}"
        );
        assert_eq!(
            refused["applied"].as_array().expect("applied array").len(),
            0,
            "{refused}"
        );
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a paste refused before mutation must record no undo entry"
        );
        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![2],
            "the refused paste must leave the chain untouched: {:?}",
            after.plugin_types
        );
        assert!(
            (after.volume - 0.8).abs() < 1e-4,
            "the refused paste must leave the fader untouched: {}",
            after.volume
        );
        assert!(!after.muted, "the refused paste must not copy the source mute");

        // Single-track preset apply opens its own transaction the same
        // way, so it must verify and refuse by its own code too.
        let refused = parse(&core.apply_track_preset_json_in_dir(
            target,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(
            refused["code"], "track_preset_apply_transaction_unavailable",
            "{refused}"
        );
        assert_eq!(
            refused["message"],
            "the apply undo transaction could not be opened; nothing was applied",
            "{refused}"
        );
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a refused single apply must record no undo entry"
        );
        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![2],
            "the refused single apply must leave the chain untouched"
        );
        assert!(
            (after.volume - 0.8).abs() < 1e-4,
            "the refused single apply must leave the fader untouched: {}",
            after.volume
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A transaction owned by another edit belongs to that edit: the
    /// paste and the single apply refuse before mutation by their
    /// transaction-unavailable codes and leave the owner's transaction
    /// active (a nested begin would abort and roll it back).
    #[test]
    fn strip_paste_and_preset_apply_refuse_while_transaction_already_active() {
        use crate::engine_edit_ext::TrackEditExt;

        let dir = preset_temp_dir("transaction-already-active");
        let core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&core, &dir);
        let (_source, preset_json) = seed_and_capture_strip(&core);

        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.set_track_name(target, "Target Vox"));
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");
        core.set_track_fader(target, 0.8);

        let depth_before = core.undo_depth();

        core.begin_undo_transaction("Edit MIDI Notes");
        assert!(core.engine_opt().unwrap().is_undo_transaction_active());

        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[target]));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(
            refused["code"], "track_strip_paste_transaction_unavailable",
            "{refused}"
        );
        assert_eq!(
            refused["message"],
            "an undo transaction is already active; nothing was applied",
            "{refused}"
        );
        assert!(
            core.engine_opt().unwrap().is_undo_transaction_active(),
            "the refused paste must not disturb the owner's transaction"
        );

        let refused = parse(&core.apply_track_preset_json_in_dir(
            target,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(
            refused["code"], "track_preset_apply_transaction_unavailable",
            "{refused}"
        );
        assert_eq!(
            refused["message"],
            "an undo transaction is already active; nothing was applied",
            "{refused}"
        );
        assert!(
            core.engine_opt().unwrap().is_undo_transaction_active(),
            "the refused apply must not disturb the owner's transaction"
        );

        assert!(core.abort_undo_transaction());
        assert!(!core.engine_opt().unwrap().is_undo_transaction_active());
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "refusals before mutation must record no undo entry"
        );
        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![2],
            "the refusals must leave the chain untouched"
        );
        assert!(
            (after.volume - 0.8).abs() < 1e-4,
            "the refusals must leave the fader untouched: {}",
            after.volume
        );
        assert!(!after.muted, "the refusals must not copy the source mute");

        let _ = std::fs::remove_dir_all(&dir);
    }
