

/// A vanished plugin must not make the whole project unloadable: the slot
/// stays in place as a bypassed placeholder, the diagnostic names the
/// stored identity, and a save re-emits path/plugin_id/hash/state/params/
/// bypass/GUI byte-for-byte so a later machine restores the real plugin.
#[test]
fn a_missing_plugin_loads_as_a_placeholder_and_round_trips() {
    let fixture = CoreProjectLoadFixture::new("missing-plugin");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let gone_path = "/nonexistent-hirari/GonePlugin.vst3";
    let gone_hash = "ab".repeat(32);
    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![
            MissingSlotSpec {
                path: gone_path.to_owned(),
                plugin_id: "gone-plugin".to_owned(),
                binary_hash: gone_hash.clone(),
                vendor: None,
                plugin_version: String::new(),
                state_blob: vec![0xDE, 0xAD, 0xBE, 0xEF],
                gui_state: b"gone-editor".to_vec(),
                parameter_values: vec![0.25, 0.75],
                bypassed: false,
                editor_open: false,
            },
            MissingSlotSpec {
                path: "builtin://passthrough".to_owned(),
                plugin_id: "passthrough".to_owned(),
                binary_hash: String::new(),
                vendor: None,
                plugin_version: String::new(),
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                parameter_values: Vec::new(),
                bypassed: false,
                editor_open: false,
            },
        ],
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a project with a vanished plugin must still load");

    // Slot order preserved: placeholder first, passthrough second.
    let paths = fixture.core.sandbox_plugin_paths();
    assert_eq!(paths.len(), 2, "both slots must exist: {paths:?}");
    assert!(
        paths[0].starts_with(crate::project::MISSING_PLUGIN_PLACEHOLDER_PREFIX),
        "slot 0 must be the placeholder: {paths:?}"
    );
    assert_eq!(paths[1], "builtin://passthrough");

    let reloaded = fixture.document();
    let native_track = reloaded.tracks[0].id;
    assert!(
        fixture.core.get_plugin_bypass(native_track, 0),
        "the placeholder must be bypassed (audible-safe) even though the stored bypass is false"
    );
    assert!(!fixture.core.get_plugin_bypass(native_track, 1));

    let missing = missing_plugins(&fixture);
    let entries = missing["missing_plugins"].as_array().expect("missing list");
    assert_eq!(entries.len(), 1, "exactly the vanished slot: {missing}");
    assert_eq!(entries[0]["track_id"], native_track);
    assert_eq!(entries[0]["slot"], 0);
    assert_eq!(entries[0]["path"], gone_path);
    assert_eq!(entries[0]["plugin_id"], "gone-plugin");
    assert_eq!(entries[0]["binary_hash"], gone_hash);
    assert!(
        entries[0]["reason"].as_str().is_some_and(|reason| !reason.is_empty()),
        "the diagnostic must carry a reason: {missing}"
    );
    assert_eq!(
        changed_plugins(&fixture)["changed_plugins"].as_array().unwrap().len(),
        0,
        "a missing binary is not a changed binary"
    );

    // Save re-emits the stored identity byte-for-byte.
    fixture
        .core
        .save_project_v2(&fixture.path, "candidate", fixture.core.get_tempo())
        .expect("saving a project with a placeholder must succeed");
    let saved = crate::project::ProjectDocument::load(&fixture.path).expect("saved doc loads");
    let track = &saved.tracks[0];
    assert_eq!(track.sandbox_plugin_paths, vec![gone_path.to_owned(), "builtin://passthrough".to_owned()]);
    assert_eq!(track.sandbox_plugin_states[0], vec![0xDE, 0xAD, 0xBE, 0xEF]);
    assert_eq!(track.plugin_parameter_values[0], vec![0.25, 0.75]);
    assert_eq!(track.plugin_bypasses, vec![false, false]);
    assert_eq!(track.plugin_gui_states[0], b"gone-editor".to_vec());
    let instance = &saved.plugin_instances[0];
    assert_eq!(instance.bundle_path, gone_path);
    assert_eq!(instance.plugin_id, "gone-plugin");
    assert_eq!(instance.binary_hash, gone_hash);
    assert_eq!(instance.state_blob, vec![0xDE, 0xAD, 0xBE, 0xEF]);

    // Second cycle: the re-saved project still loads as placeholder + diagnostic.
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the re-saved project must load again");
    let missing = missing_plugins(&fixture);
    let entries = missing["missing_plugins"].as_array().expect("missing list");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["path"], gone_path);
    assert_eq!(entries[0]["binary_hash"], gone_hash);
}

/// Relink by content hash: a bundle that moved (and was renamed) is found in
/// the catalog by its stored hash, swapped in at the same slot, and the
/// preserved state blob is applied to it.
#[test]
fn relink_by_hash_restores_a_moved_plugin_with_its_state() {
    let Some(fixture_path) = sandbox_fixture_env() else {
        eprintln!("relink test skipped: no HIRARI_CLAP_FIXTURE/HIRARI_VST3_FIXTURE");
        return;
    };
    let fixture = CoreProjectLoadFixture::new("relink-plugin");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let extension = fixture_path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("clap")
        .to_owned();
    let moved_dir = fixture.directory.join("moved-plugins");
    let moved_path = moved_dir.join(format!("RenamedGain.{extension}"));
    copy_plugin_fixture(&fixture_path, &moved_path);
    let moved_hash = crate::plugin_catalog::binary_hash_for_path(
        moved_path.to_string_lossy().as_ref(),
    )
    .expect("the moved copy must hash");
    let _paths = PluginPathsGuard::set(moved_dir.to_string_lossy().as_ref());

    // Capture a live state blob from the real binary at its moved path.
    let moved_string = moved_path.to_string_lossy().into_owned();
    if !fixture.core.add_sandboxed_plugin(audio, &moved_string) {
        eprintln!("relink test skipped: moved fixture not admittable in this environment");
        return;
    }
    let is_minimal_gain_clap = extension.eq_ignore_ascii_case("clap");
    if is_minimal_gain_clap {
        assert!(fixture.core.set_plugin_parameter(audio, 0, 401, 0.75));
    }
    let captured_state = fixture.core.sandbox_plugin_state(audio, 0);

    let bogus_path = format!("/nonexistent-hirari/OldPluginLocation.{extension}");
    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![MissingSlotSpec {
            path: bogus_path.clone(),
            plugin_id: "old-plugin".to_owned(),
            binary_hash: moved_hash.clone(),
            vendor: None,
            plugin_version: String::new(),
            state_blob: captured_state.clone(),
            gui_state: vec![1, 2, 3],
            parameter_values: if is_minimal_gain_clap { vec![0.75] } else { Vec::new() },
            bypassed: false,
            editor_open: false,
        }],
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the moved-plugin project must load as a placeholder");
    let missing = missing_plugins(&fixture);
    let entries = missing["missing_plugins"].as_array().expect("missing list");
    assert_eq!(entries.len(), 1, "one missing slot before relink: {missing}");
    let track_id = entries[0]["track_id"].as_u64().expect("track id") as u32;
    assert_eq!(entries[0]["slot"], 0);

    let relinked: serde_json::Value = serde_json::from_str(
        &fixture.core.relink_missing_plugin_json(track_id, 0),
    )
    .expect("relink diagnostic is JSON");
    assert_eq!(relinked["ok"], true, "relink must succeed: {relinked}");
    assert_eq!(relinked["code"], "relinked");
    let expected_new_path = std::fs::canonicalize(&moved_path)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(relinked["new_path"], expected_new_path);
    assert_eq!(relinked["previous_path"], bogus_path);
    assert_eq!(relinked["binary_hash"], moved_hash);
    assert_eq!(relinked["state_applied"], true);

    assert!(
        missing_plugins(&fixture)["missing_plugins"]
            .as_array()
            .unwrap()
            .is_empty(),
        "no missing plugins after a successful relink"
    );
    let paths = fixture.core.sandbox_plugin_paths();
    assert!(
        paths.iter().any(|path| path == &expected_new_path),
        "the real binary must occupy the slot: {paths:?}"
    );
    if !captured_state.is_empty() {
        assert_eq!(
            fixture.core.sandbox_plugin_state(track_id, 0),
            captured_state,
            "the preserved state blob must be applied to the relinked plugin"
        );
    }
}

/// A stored hash that no longer matches the binary at the stored path is
/// reported, not silently zeroed: the blob is preserved and applied.
#[test]
fn a_changed_binary_hash_is_reported_and_state_is_preserved() {
    let Some(fixture_path) = sandbox_fixture_env() else {
        eprintln!("changed-hash test skipped: no HIRARI_CLAP_FIXTURE/HIRARI_VST3_FIXTURE");
        return;
    };
    let fixture = CoreProjectLoadFixture::new("changed-plugin");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let fixture_string = fixture_path.to_string_lossy().into_owned();
    let fixture_parent = fixture_path
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default();
    let _paths = PluginPathsGuard::set(&fixture_parent);
    if !fixture.core.add_sandboxed_plugin(audio, &fixture_string) {
        eprintln!("changed-hash test skipped: fixture not admittable in this environment");
        return;
    }
    let is_minimal_gain_clap = fixture_path
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("clap"));
    if is_minimal_gain_clap {
        assert!(fixture.core.set_plugin_parameter(audio, 0, 401, 0.75));
    }
    let captured_state = fixture.core.sandbox_plugin_state(audio, 0);
    let real_hash = crate::plugin_catalog::binary_hash_for_path(&fixture_string)
        .expect("the fixture must hash");
    let tampered_hash = "00".repeat(32);

    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![MissingSlotSpec {
            path: fixture_string.clone(),
            plugin_id: "gain".to_owned(),
            binary_hash: tampered_hash.clone(),
            vendor: None,
            plugin_version: String::new(),
            state_blob: captured_state.clone(),
            gui_state: Vec::new(),
            parameter_values: if is_minimal_gain_clap { vec![0.75] } else { Vec::new() },
            bypassed: false,
            editor_open: false,
        }],
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a changed binary must not block the load");
    let changed = changed_plugins(&fixture);
    let entries = changed["changed_plugins"].as_array().expect("changed list");
    assert_eq!(entries.len(), 1, "the tampered slot must be reported: {changed}");
    assert_eq!(entries[0]["slot"], 0);
    assert_eq!(entries[0]["stored_hash"], tampered_hash);
    assert_eq!(entries[0]["current_hash"], real_hash);
    assert_eq!(entries[0]["state_applied"], true);
    assert!(
        missing_plugins(&fixture)["missing_plugins"]
            .as_array()
            .unwrap()
            .is_empty(),
        "the binary exists, so nothing is missing"
    );
    if !captured_state.is_empty() {
        let native_track = fixture.document().tracks[0].id;
        assert_eq!(
            fixture.core.sandbox_plugin_state(native_track, 0),
            captured_state,
            "the preserved blob must reach the (unchanged) binary"
        );
    }
}

/// No catalog binary hashes to the stored value: relink refuses and the
/// placeholder (and its saved identity) stays intact.
#[test]
fn relink_without_a_catalog_match_is_refused_and_the_placeholder_stays() {
    let fixture = CoreProjectLoadFixture::new("relink-no-match");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let gone_path = "/nonexistent-hirari/NowherePlugin.clap";
    let gone_hash = "cd".repeat(32);
    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![MissingSlotSpec {
            path: gone_path.to_owned(),
            plugin_id: "nowhere-plugin".to_owned(),
            binary_hash: gone_hash.clone(),
            vendor: None,
            plugin_version: String::new(),
            state_blob: vec![1, 2, 3],
            gui_state: Vec::new(),
            parameter_values: vec![0.5],
            bypassed: true,
            editor_open: false,
        }],
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must load with a placeholder");
    let missing = missing_plugins(&fixture);
    let entries = missing["missing_plugins"].as_array().expect("missing list");
    assert_eq!(entries.len(), 1);
    let track_id = entries[0]["track_id"].as_u64().expect("track id") as u32;

    let refused: serde_json::Value = serde_json::from_str(
        &fixture.core.relink_missing_plugin_json(track_id, 0),
    )
    .expect("relink diagnostic is JSON");
    assert_eq!(refused["ok"], false, "no match must refuse: {refused}");
    assert_eq!(refused["code"], "relink_no_match");
    assert_eq!(refused["matches"], 0);

    let missing = missing_plugins(&fixture);
    let entries = missing["missing_plugins"].as_array().expect("missing list");
    assert_eq!(entries.len(), 1, "the placeholder must survive a refused relink");
    assert_eq!(entries[0]["path"], gone_path);
    assert_eq!(entries[0]["binary_hash"], gone_hash);

    let snapshot = fixture.document();
    let track = &snapshot.tracks[0];
    assert_eq!(track.sandbox_plugin_paths, vec![gone_path.to_owned()]);
    assert_eq!(track.sandbox_plugin_states[0], vec![1, 2, 3]);
}

/// A stored descriptor vendor/version must survive the full
/// save -> load-as-placeholder -> save cycle: the placeholder
/// record hydrated at load-miss carries them, and the save-time
/// stamp re-emits them onto the derived instance, so a later
/// machine's relink has the vendor to discriminate on.
#[test]
fn a_missing_plugin_placeholder_carries_the_stored_vendor_through_resave() {
    let fixture = CoreProjectLoadFixture::new("missing-plugin-vendor");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let gone_path = "/nonexistent-hirari/VendoredSynth.vst3";
    let gone_hash = "ef".repeat(32);
    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![MissingSlotSpec {
            path: gone_path.to_owned(),
            plugin_id: "vendored-synth".to_owned(),
            binary_hash: gone_hash.clone(),
            vendor: Some("Acme Audio".to_owned()),
            plugin_version: "2.4.1".to_owned(),
            state_blob: vec![0xCA, 0xFE],
            gui_state: Vec::new(),
            parameter_values: vec![0.5],
            bypassed: false,
            editor_open: false,
        }],
    );
    document.save_atomic(&fixture.path).unwrap();
    let saved_text = std::fs::read_to_string(&fixture.path).unwrap();
    assert!(
        saved_text.contains("\"vendor\": \"Acme Audio\""),
        "the saved document must persist the vendor: {saved_text}"
    );
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a project with a vanished plugin must still load");
    let missing = missing_plugins(&fixture);
    assert_eq!(missing["missing_plugins"].as_array().unwrap().len(), 1);

    // Resave through the live placeholder: only the placeholder
    // record can carry the vendor into the derived instance now.
    fixture
        .core
        .save_project_v2(&fixture.path, "candidate", fixture.core.get_tempo())
        .expect("saving a project with a placeholder must succeed");
    let saved = crate::project::ProjectDocument::load(&fixture.path).expect("saved doc loads");
    let instance = &saved.plugin_instances[0];
    assert_eq!(instance.bundle_path, gone_path);
    assert_eq!(instance.vendor.as_deref(), Some("Acme Audio"));
    assert_eq!(instance.plugin_version, "2.4.1");

    // Second cycle still loads as one placeholder.
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the re-saved project must load again");
    let missing = missing_plugins(&fixture);
    assert_eq!(missing["missing_plugins"].as_array().unwrap().len(), 1);
}

/// The vendor persisted on the instance is the input the portable
/// relink matcher discriminates on: feeding the stored instance's
/// vendor into the matcher refuses a same-name+format build from a
/// different vendor, accepts the same vendor (normalized), and —
/// per the existing one-sided rule — still accepts a candidate
/// whose vendor is unreported.
#[test]
fn stored_instance_vendor_discriminates_portable_relink_candidates() {
    let instance: crate::project_contracts::PluginInstanceContract = serde_json::from_str(
        r#"{"instance_id":"track:1:slot:0","track_id":1,"format":"Vst3","bundle_path":"/Library/Audio/Plug-Ins/VST3/FooSynth.vst3","plugin_id":"FooSynth","vendor":"Acme Audio","plugin_version":"2.4.1"}"#,
    )
    .expect("stored instance parses");
    let stored = crate::portable_identity_for_stored_path_with_vendor(
        &instance.bundle_path,
        &instance.plugin_id,
        instance.vendor.as_deref(),
    )
    .expect("stored path yields a portable identity");

    let candidate = |path: &str, vendor: &str| crate::plugin_catalog::InstalledPlugin {
        id: "FooSynth.vst3.test".to_owned(),
        name: "FooSynth".to_owned(),
        format: "vst3".to_owned(),
        path: path.to_owned(),
        installed: true,
        sandboxed: true,
        capability: "sandbox-ready".to_owned(),
        binary_hash: "22".repeat(32),
        binary_bytes: 42,
        modified_unix_seconds: 1,
        quarantined: false,
        tags: vec!["vst3".to_owned()],
        favorite: false,
        vendor: vendor.to_owned(),
        version: String::new(),
        architecture: String::new(),
        bitness: 0,
    };

    assert_eq!(
        crate::portable_relink_candidate_paths(
            &stored,
            &[candidate("/usr/lib/vst3/FooSynth.vst3", "OtherWorks")],
        ),
        Vec::<String>::new(),
        "a different-vendor build must be refused by the stored vendor"
    );
    assert_eq!(
        crate::portable_relink_candidate_paths(
            &stored,
            &[candidate("/home/user/.vst3/FooSynth.vst3", "acme-audio")],
        ),
        vec!["/home/user/.vst3/FooSynth.vst3".to_owned()],
        "the same vendor (normalized) must match"
    );
    assert_eq!(
        crate::portable_relink_candidate_paths(
            &stored,
            &[candidate("/usr/lib/vst3/FooSynth.vst3", "")],
        ),
        vec!["/usr/lib/vst3/FooSynth.vst3".to_owned()],
        "an unreported candidate vendor must not block (one-sided rule)"
    );
}
