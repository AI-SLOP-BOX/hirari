
    use super::*;

    fn preset_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-track-preset-core-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("preset fixture dir");
        dir
    }

    fn document_track(core: &crate::HirariCore, track_id: u32) -> crate::project::ProjectTrack {
        let document = core
            .project_document_snapshot_v2("Track Preset Test", core.get_tempo())
            .expect("document snapshot must succeed");
        document
            .tracks
            .into_iter()
            .find(|track| track.id == track_id)
            .expect("track must be in the document snapshot")
    }

    fn parse(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json} must parse: {error}"))
    }

    /// Seeds a source track (compressor with two non-default parameters,
    /// a bypassed reverb, non-default strip) in `core` and saves it as
    /// preset `VocalChain` into `dir`. Returns the source track id.
    fn seed_and_save(core: &crate::HirariCore, dir: &std::path::Path) -> u32 {
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.set_track_name(source, "Source Vox"));
        assert!(core.add_plugin(source, 1), "compressor must add");
        assert!(core.add_plugin(source, 7), "reverb must add");
        assert!(core.set_plugin_parameter(source, 0, 0, 0.25));
        assert!(core.set_plugin_parameter(source, 0, 1, 0.6));
        assert!(core.set_plugin_bypass(source, 1, true));
        core.set_track_fader(source, 0.42);
        core.set_track_pan(source, -0.3);
        core.set_mute(source, true);

        let saved = parse(&core.save_track_preset_json_in_dir(
            source,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(saved["ok"], true, "save must succeed: {saved}");
        assert_eq!(saved["name"], "VocalChain");
        assert_eq!(saved["kind"], "Audio");
        assert_eq!(saved["plugin_count"], 2);
        assert!(
            dir.join("VocalChain.trackpreset").is_file(),
            "the preset file must be written"
        );
        source
    }

    #[test]
    fn save_apply_roundtrip_replaces_chain_and_strip_as_one_undo_step() {
        let dir = preset_temp_dir("roundtrip");
        let source_core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&source_core, &dir);

        // A fresh core proves the preset file itself carries the chain:
        // nothing is shared with the capturing core.
        let core = crate::HirariCore::new_offline().expect("offline core");
        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.set_track_name(target, "Target Vox"));
        // Pre-existing chain the apply must replace, not append to.
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");

        let depth_before = core.undo_depth();
        let applied = parse(&core.apply_track_preset_json_in_dir(
            target,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(applied["ok"], true, "apply must succeed: {applied}");
        assert_eq!(applied["name"], "VocalChain");
        assert_eq!(applied["plugin_count"], 2);

        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![1, 7],
            "the preset chain must replace the old chain: {:?}",
            after.plugin_types
        );
        assert_eq!(after.plugin_bypasses, vec![false, true]);
        let parameters = after
            .plugin_parameter_values
            .first()
            .expect("compressor parameters must persist");
        assert!(
            parameters
                .first()
                .is_some_and(|value| (value - 0.25).abs() < 1e-4),
            "parameter 0 must round-trip: {parameters:?}"
        );
        assert!(
            parameters
                .get(1)
                .is_some_and(|value| (value - 0.6).abs() < 1e-4),
            "parameter 1 must round-trip: {parameters:?}"
        );
        assert!(
            (after.volume - 0.42).abs() < 1e-4,
            "fader must apply: {}",
            after.volume
        );
        assert!(
            (after.pan + 0.3).abs() < 1e-4,
            "pan must apply: {}",
            after.pan
        );
        assert!(after.muted, "mute is part of the captured strip settings");

        // Exactly one undo step covers the whole replacement, and one
        // undo restores the pre-apply chain.
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "apply must record exactly one undo step"
        );
        core.undo();
        let undone = document_track(&core, target);
        assert_eq!(
            undone.plugin_types,
            vec![2],
            "one undo must restore the pre-apply chain: {:?}",
            undone.plugin_types
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_refuses_kind_mismatch_missing_and_corrupt_presets_by_code() {
        let dir = preset_temp_dir("refusals");
        let source_core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&source_core, &dir);

        let core = crate::HirariCore::new_offline().expect("offline core");
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);

        let mismatch = parse(&core.apply_track_preset_json_in_dir(
            instrument,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(mismatch["code"], "track_preset_kind_mismatch", "{mismatch}");
        assert_eq!(mismatch["preset_kind"], "Audio");
        assert_eq!(mismatch["track_kind"], "Instrument");
        assert!(
            document_track(&core, instrument).plugin_types.is_empty(),
            "a refused apply must not touch the target chain"
        );

        let missing = parse(&core.apply_track_preset_json_in_dir(
            instrument,
            "NoSuchPreset",
            &dir.to_string_lossy(),
        ));
        assert_eq!(missing["code"], "track_preset_not_found", "{missing}");

        let corrupt = dir.join("Corrupt.trackpreset");
        std::fs::write(&corrupt, b"not a preset").unwrap();
        let invalid = parse(&core.apply_track_preset_json_in_dir(
            instrument,
            corrupt.to_str().unwrap(),
            &dir.to_string_lossy(),
        ));
        assert_eq!(invalid["code"], "track_preset_invalid", "{invalid}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_refuses_unknown_tracks_and_bad_names_and_empty_name_defaults() {
        let dir = preset_temp_dir("save-refusals");
        let core = crate::HirariCore::new_offline().expect("offline core");

        let unknown =
            parse(&core.save_track_preset_json_in_dir(999_999, "X", &dir.to_string_lossy()));
        assert_eq!(unknown["code"], "track_not_found", "{unknown}");

        let zero = parse(&core.save_track_preset_json_in_dir(0, "X", &dir.to_string_lossy()));
        assert_eq!(zero["code"], "invalid_track_preset_target", "{zero}");

        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Defaults"));
        let traversal =
            parse(&core.save_track_preset_json_in_dir(track, "../escape", &dir.to_string_lossy()));
        assert_eq!(
            traversal["code"], "invalid_track_preset_name",
            "{traversal}"
        );

        // Empty name defaults to the track name.
        let defaulted =
            parse(&core.save_track_preset_json_in_dir(track, "", &dir.to_string_lossy()));
        assert_eq!(defaulted["ok"], true, "{defaulted}");
        assert_eq!(defaulted["name"], "Defaults");
        assert!(dir.join("Defaults.trackpreset").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_parses_saved_presets_and_empty_dirs() {
        let dir = preset_temp_dir("list");
        let core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&core, &dir);

        let listed = parse(&core.list_track_presets_json_in_dir(&dir.to_string_lossy()));
        assert_eq!(listed["ok"], true, "{listed}");
        let presets = listed["presets"].as_array().expect("presets array");
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0]["name"], "VocalChain");
        assert_eq!(presets[0]["kind"], "Audio");
        assert_eq!(presets[0]["plugin_count"], 2);
        assert_eq!(presets[0]["source_track_name"], "Source Vox");
        assert!(presets[0]["path"]
            .as_str()
            .is_some_and(|path| path.ends_with("VocalChain.trackpreset")));

        let empty =
            parse(&core.list_track_presets_json_in_dir(&dir.join("missing").to_string_lossy()));
        assert_eq!(empty["ok"], true, "{empty}");
        assert_eq!(empty["presets"].as_array().expect("presets array").len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Seeds a source audio track with a two-plugin chain and a
    /// non-default strip, captures it in memory (no file), and returns
    /// `(source_id, preset_json)`.
    fn seed_and_capture_strip(core: &crate::HirariCore) -> (u32, String) {
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.set_track_name(source, "Source Vox"));
        assert!(core.add_plugin(source, 1), "compressor must add");
        assert!(core.add_plugin(source, 7), "reverb must add");
        assert!(core.set_plugin_parameter(source, 0, 0, 0.25));
        assert!(core.set_plugin_bypass(source, 1, true));
        core.set_track_fader(source, 0.42);
        core.set_track_pan(source, -0.3);
        core.set_mute(source, true);

        let captured = parse(&core.capture_track_strip_preset_json(source));
        assert_eq!(captured["ok"], true, "capture must succeed: {captured}");
        assert_eq!(captured["kind"], "Audio");
        assert_eq!(captured["source_track_name"], "Source Vox");
        assert_eq!(captured["plugin_count"], 2);
        let preset_json = captured["preset_json"]
            .as_str()
            .expect("capture must carry the preset json")
            .to_owned();
        (source, preset_json)
    }

    #[test]
    fn strip_paste_applies_to_two_tracks_refuses_mismatch_as_one_undo() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (_source, preset_json) = seed_and_capture_strip(&core);

        let target_a = core.add_audio_track();
        assert_ne!(target_a, 0);
        assert!(core.set_track_name(target_a, "Target A"));
        assert!(core.add_plugin(target_a, 2), "gate must add as the old chain");
        let target_b = core.add_audio_track();
        assert_ne!(target_b, 0);
        assert!(core.set_track_name(target_b, "Target B"));
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Keys Inst"));

        let depth_before = core.undo_depth();
        let pasted = parse(&core.paste_track_strip_preset_json(
            &preset_json,
            &[target_a, target_b, instrument],
        ));
        assert_eq!(pasted["ok"], true, "paste must succeed: {pasted}");
        let applied = pasted["applied"].as_array().expect("applied array");
        assert_eq!(applied.len(), 2, "both audio targets paste: {pasted}");
        assert_eq!(applied[0]["track_name"], "Target A");
        assert_eq!(applied[1]["track_name"], "Target B");
        let skipped = pasted["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "the instrument is refused: {pasted}");
        assert_eq!(skipped[0]["track_id"], instrument);
        assert_eq!(skipped[0]["track_name"], "Keys Inst");
        assert_eq!(skipped[0]["code"], "track_preset_kind_mismatch");
        assert_eq!(skipped[0]["preset_kind"], "Audio");
        assert_eq!(skipped[0]["track_kind"], "Instrument");

        for target in [target_a, target_b] {
            let after = document_track(&core, target);
            assert_eq!(after.plugin_types, vec![1, 7], "chain must come from the source");
            assert_eq!(after.plugin_bypasses, vec![false, true]);
            assert!(
                (after.volume - 0.42).abs() < 1e-4,
                "fader must paste: {}",
                after.volume
            );
            assert!((after.pan + 0.3).abs() < 1e-4, "pan must paste: {}", after.pan);
            assert!(after.muted, "mute is part of the copied strip");
        }
        assert!(
            document_track(&core, instrument).plugin_types.is_empty(),
            "the refused instrument must stay untouched"
        );

        // Exactly one undo step covers the whole multi-track paste, and
        // one undo restores every pasted track.
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "paste must record exactly one undo step"
        );
        core.undo();
        assert_eq!(
            document_track(&core, target_a).plugin_types,
            vec![2],
            "one undo must restore target A's pre-paste chain"
        );
        assert!(
            document_track(&core, target_b).plugin_types.is_empty(),
            "one undo must restore target B's pre-paste chain"
        );
        assert!(
            (document_track(&core, target_a).volume - 0.42).abs() > 1e-4,
            "one undo must restore target A's pre-paste fader"
        );
    }

    #[test]
    fn strip_capture_and_paste_refuse_empty_invalid_and_mismatch_only() {
        let core = crate::HirariCore::new_offline().expect("offline core");

        let zero = parse(&core.capture_track_strip_preset_json(0));
        assert_eq!(zero["code"], "invalid_track_preset_target", "{zero}");
        let unknown = parse(&core.capture_track_strip_preset_json(999_999));
        assert_eq!(unknown["code"], "track_not_found", "{unknown}");

        let (_source, preset_json) = seed_and_capture_strip(&core);
        let no_targets = parse(&core.paste_track_strip_preset_json(&preset_json, &[]));
        assert_eq!(no_targets["code"], "track_strip_paste_no_targets", "{no_targets}");

        let invalid = parse(&core.paste_track_strip_preset_json("not a preset", &[1]));
        assert_eq!(invalid["code"], "track_strip_clipboard_invalid", "{invalid}");

        // Mismatch-only paste: nothing applicable, no undo entry, and the
        // refusal still names the track and both kinds.
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Only Keys"));
        let depth_before = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[instrument]));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(refused["code"], "track_strip_paste_no_applicable_tracks", "{refused}");
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0]["track_name"], "Only Keys");
        assert_eq!(skipped[0]["code"], "track_preset_kind_mismatch");
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a fully refused paste must record no undo entry"
        );
        assert!(
            document_track(&core, instrument).plugin_types.is_empty(),
            "the refused paste must leave the instrument untouched"
        );
    }

    /// Paste-to-self must refuse BEFORE any mutation: the clipboard
    /// carries the source track id, so pasting onto the source track
    /// itself is skipped by name instead of removing and re-adding the
    /// whole chain (which would restart sandbox workers, drop plugin
    /// state beyond the captured parameters, and revert tweaks made
    /// after the copy) and minting an undo entry for a no-change paste.
    #[test]
    fn strip_paste_to_source_track_refuses_before_mutation_preserving_live_tweaks() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, preset_json) = seed_and_capture_strip(&core);

        // The capture records the source track id inside the preset
        // JSON itself, so the core paste (not just the UI clipboard)
        // knows which track is the source.
        let preset_value: serde_json::Value =
            serde_json::from_str(&preset_json).expect("preset json must parse");
        assert_eq!(
            preset_value["source_track_id"], source,
            "the clipboard preset must carry its source track id: {preset_value}"
        );

        // Live tweaks made AFTER the copy: a self-paste rebuild would
        // revert every one of these to the captured values.
        assert!(core.set_plugin_parameter(source, 0, 0, 0.9));
        assert!(core.set_plugin_bypass(source, 1, false));
        core.set_track_fader(source, 0.11);
        core.set_mute(source, false);

        let other = core.add_audio_track();
        assert_ne!(other, 0);
        assert!(core.set_track_name(other, "Other Vox"));

        let depth_before = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[source]));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(
            refused["code"], "track_strip_paste_no_applicable_tracks",
            "{refused}"
        );
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{refused}");
        assert_eq!(skipped[0]["track_id"], source);
        assert_eq!(skipped[0]["track_name"], "Source Vox");
        assert_eq!(skipped[0]["code"], "track_strip_paste_to_source_track");
        assert_eq!(skipped[0]["source_track_id"], source);
        assert_eq!(
            refused["applied"].as_array().expect("applied array").len(),
            0,
            "{refused}"
        );
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a refused self-paste must record no undo entry"
        );

        // The chain is untouched: post-copy tweaks survive verbatim
        // (a remove + re-add rebuild would have restored the captured
        // 0.25 / bypassed / 0.42 / muted chain).
        let after = document_track(&core, source);
        assert_eq!(after.plugin_types, vec![1, 7]);
        assert_eq!(
            after.plugin_bypasses,
            vec![false, false],
            "the post-copy unbypass must survive the refused self-paste"
        );
        let parameter = after
            .plugin_parameter_values
            .first()
            .and_then(|values| values.first())
            .copied();
        assert!(
            parameter.is_some_and(|value| (value - 0.9).abs() < 1e-4),
            "the post-copy parameter tweak must survive: {parameter:?}"
        );
        assert!(
            (after.volume - 0.11).abs() < 1e-4,
            "the post-copy fader tweak must survive: {}",
            after.volume
        );
        assert!(
            !after.muted,
            "the post-copy unmute must survive the refused self-paste"
        );

        // Mixed targets: the source is still skipped by name while the
        // other track pastes the captured values as one undo step.
        let pasted = parse(&core.paste_track_strip_preset_json(
            &preset_json,
            &[source, other],
        ));
        assert_eq!(pasted["ok"], true, "paste to the other track: {pasted}");
        let applied = pasted["applied"].as_array().expect("applied array");
        assert_eq!(applied.len(), 1, "{pasted}");
        assert_eq!(applied[0]["track_id"], other);
        let skipped = pasted["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{pasted}");
        assert_eq!(skipped[0]["track_id"], source);
        assert_eq!(skipped[0]["code"], "track_strip_paste_to_source_track");
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "the mixed paste is still exactly one undo step"
        );
        let other_after = document_track(&core, other);
        assert_eq!(other_after.plugin_types, vec![1, 7]);
        assert_eq!(other_after.plugin_bypasses, vec![false, true]);
        assert!(
            (other_after.volume - 0.42).abs() < 1e-4,
            "the other track receives the captured (pre-tweak) fader: {}",
            other_after.volume
        );
        assert!(other_after.muted, "the other track receives the captured mute");
        let source_after = document_track(&core, source);
        assert!(
            (source_after.volume - 0.11).abs() < 1e-4,
            "the source stays tweaked after the mixed paste: {}",
            source_after.volume
        );

        // Source deleted since the copy: the target slot no longer
        // exists, so the existing not-found refusal covers it (the
        // source check runs after the existence check).
        assert!(core.remove_track(source), "source track must delete");
        let depth_after_delete = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[source]));
        assert_eq!(refused["ok"], false, "{refused}");
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{refused}");
        assert_eq!(skipped[0]["track_id"], source);
        assert_eq!(
            skipped[0]["code"], "track_not_found",
            "a deleted source must report not-found, not the source refusal: {refused}"
        );
        assert_eq!(
            core.undo_depth(),
            depth_after_delete,
            "the not-found refusal must record no undo entry"
        );
    }

    /// The same refusal protects a sandbox chain: a self-paste would
    /// remove and re-insert the sandbox slot (restarting its worker),
    /// so post-copy tweaks to the slot and strip must survive and the
    /// recorded bundle path must stay put.
    #[test]
    fn strip_paste_to_source_track_leaves_sandbox_chain_untouched() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, preset_json) = seed_and_capture_sandbox_strip(&core);

        assert!(core.set_plugin_bypass(source, 1, false));
        core.set_track_fader(source, 0.13);

        let depth_before = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[source]));
        assert_eq!(refused["ok"], false, "{refused}");
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{refused}");
        assert_eq!(skipped[0]["code"], "track_strip_paste_to_source_track");
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a refused sandbox self-paste must record no undo entry"
        );
        let after = document_track(&core, source);
        assert_eq!(
            after.plugin_types,
            vec![1, crate::effect_chain_nodes::SANDBOX_KIND],
            "the sandbox chain must not be rebuilt: {:?}",
            after.plugin_types
        );
        assert_eq!(
            after.sandbox_plugin_paths,
            vec!["builtin://passthrough".to_owned()]
        );
        assert_eq!(
            after.plugin_bypasses,
            vec![false, false],
            "the post-copy unbypass of the sandbox slot must survive"
        );
        assert!(
            (after.volume - 0.13).abs() < 1e-4,
            "the post-copy fader tweak must survive: {}",
            after.volume
        );
    }

    /// Seeds a source audio track with a built-in plus a sandbox
    /// passthrough slot (bypassed) and captures it in memory. The
    /// passthrough URI is the sandbox insert CI can exercise without a
    /// third-party bundle; its recorded path must ride the capture.
    fn seed_and_capture_sandbox_strip(core: &crate::HirariCore) -> (u32, String) {
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.set_track_name(source, "Sandbox Source"));
        assert!(core.add_plugin(source, 1), "compressor must add");
        assert!(
            core.add_sandboxed_plugin(source, "builtin://passthrough"),
            "sandbox passthrough must add"
        );
        assert!(core.set_plugin_bypass(source, 1, true));
        core.set_track_fader(source, 0.42);
        core.set_mute(source, true);

        let captured = parse(&core.capture_track_strip_preset_json(source));
        assert_eq!(captured["ok"], true, "capture must succeed: {captured}");
        assert_eq!(captured["plugin_count"], 2);
        let preset_json = captured["preset_json"]
            .as_str()
            .expect("capture must carry the preset json")
            .to_owned();
        let preset_value: serde_json::Value =
            serde_json::from_str(&preset_json).expect("preset json must parse");
        assert_eq!(
            preset_value["plugins"][1]["plugin_type"],
            crate::effect_chain_nodes::SANDBOX_KIND,
            "the sandbox slot must record as SANDBOX_KIND: {preset_value}"
        );
        assert_eq!(
            preset_value["plugins"][1]["sandbox_plugin_path"],
            "builtin://passthrough",
            "the sandbox bundle path must ride the capture: {preset_value}"
        );
        (source, preset_json)
    }

    #[test]
    fn strip_paste_with_sandbox_slot_applies_to_two_tracks_as_one_undo() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (_source, preset_json) = seed_and_capture_sandbox_strip(&core);

        let target_a = core.add_audio_track();
        assert_ne!(target_a, 0);
        assert!(core.set_track_name(target_a, "Target A"));
        assert!(core.add_plugin(target_a, 2), "gate must add as the old chain");
        let target_b = core.add_audio_track();
        assert_ne!(target_b, 0);
        assert!(core.set_track_name(target_b, "Target B"));
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Keys Inst"));

        let depth_before = core.undo_depth();
        let pasted = parse(&core.paste_track_strip_preset_json(
            &preset_json,
            &[target_a, target_b, instrument],
        ));
        assert_eq!(pasted["ok"], true, "paste must succeed: {pasted}");
        assert_eq!(pasted["plugin_count"], 2);
        let applied = pasted["applied"].as_array().expect("applied array");
        assert_eq!(applied.len(), 2, "both audio targets paste: {pasted}");
        let skipped = pasted["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "only the instrument is refused: {pasted}");
        assert_eq!(skipped[0]["track_id"], instrument);
        assert_eq!(skipped[0]["code"], "track_preset_kind_mismatch");

        for target in [target_a, target_b] {
            let after = document_track(&core, target);
            assert_eq!(
                after.plugin_types,
                vec![1, crate::effect_chain_nodes::SANDBOX_KIND],
                "the sandbox slot must paste through the sandbox insert: {:?}",
                after.plugin_types
            );
            assert_eq!(
                after.sandbox_plugin_paths,
                vec!["builtin://passthrough".to_owned()],
                "the pasted sandbox slot must carry its bundle path"
            );
            assert_eq!(after.plugin_bypasses, vec![false, true]);
            assert!(
                (after.volume - 0.42).abs() < 1e-4,
                "fader must paste: {}",
                after.volume
            );
            assert!(after.muted, "mute is part of the copied strip");
        }
        assert!(
            document_track(&core, instrument)
                .sandbox_plugin_paths
                .is_empty(),
            "the refused instrument must stay untouched"
        );

        // Exactly one undo step covers the whole multi-track paste,
        // sandbox slots included, and one undo restores every target.
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "paste must record exactly one undo step"
        );
        core.undo();
        assert_eq!(
            document_track(&core, target_a).plugin_types,
            vec![2],
            "one undo must restore target A's pre-paste chain"
        );
        assert!(
            document_track(&core, target_a)
                .sandbox_plugin_paths
                .is_empty(),
            "one undo must remove target A's pasted sandbox slot"
        );
        assert!(
            document_track(&core, target_b).plugin_types.is_empty(),
            "one undo must restore target B's pre-paste chain"
        );
        assert!(
            document_track(&core, target_b)
                .sandbox_plugin_paths
                .is_empty(),
            "one undo must remove target B's pasted sandbox slot"
        );
    }

    #[test]
    fn sandbox_preset_single_apply_matches_paste_as_one_undo() {
        let dir = preset_temp_dir("sandbox-single");
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, _preset_json) = seed_and_capture_sandbox_strip(&core);

        let saved = parse(&core.save_track_preset_json_in_dir(
            source,
            "SandboxChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(saved["ok"], true, "save must succeed: {saved}");
        let file_text = std::fs::read_to_string(dir.join("SandboxChain.trackpreset"))
            .expect("the preset file must be readable");
        assert!(
            file_text.contains("\"sandbox_plugin_path\": \"builtin://passthrough\""),
            "the preset file must record the sandbox path: {file_text}"
        );

        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");
        let depth_before = core.undo_depth();
        let applied = parse(&core.apply_track_preset_json_in_dir(
            target,
            "SandboxChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(applied["ok"], true, "single apply must succeed: {applied}");
        assert_eq!(applied["plugin_count"], 2);

        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![1, crate::effect_chain_nodes::SANDBOX_KIND],
            "single apply must insert the sandbox slot like the paste: {:?}",
            after.plugin_types
        );
        assert_eq!(
            after.sandbox_plugin_paths,
            vec!["builtin://passthrough".to_owned()]
        );
        assert_eq!(after.plugin_bypasses, vec![false, true]);
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "single apply must record exactly one undo step"
        );
        core.undo();
        let undone = document_track(&core, target);
        assert_eq!(undone.plugin_types, vec![2], "one undo restores the old chain");
        assert!(
            undone.sandbox_plugin_paths.is_empty(),
            "one undo must remove the applied sandbox slot"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
