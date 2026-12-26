

#[test]
fn aux_output_bindings_persist_through_save_and_fresh_load() {
    let fixture = CoreProjectLoadFixture::new("aux-persist");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let path = "builtin://passthrough";
    let manifest_bus = |index: u32, channels: u32| {
        crate::project_contracts::PluginOutputBusContract {
            index,
            name: format!("Bus {index}"),
            channels,
            layout: "stereo".to_owned(),
            speaker_arrangement: 3,
            bus_type: if index == 0 { "main" } else { "aux" }.to_owned(),
            flags: 0,
        }
    };
    crate::project_contracts::register_plugin_output_buses(
        path,
        vec![manifest_bus(0, 2), manifest_bus(1, 2)],
    );
    assert!(fixture.core.apply_audio_config(48_000, 1_024));
    assert!(
        fixture.core.add_sandboxed_plugin_silent(audio, path),
        "fixture sandbox slot must insert"
    );
    let enabled: serde_json::Value = serde_json::from_str(
        &fixture.core.plugin_enable_outputs_diagnostic_json(audio, 0),
    )
    .expect("enable diagnostic parses");
    assert_eq!(
        enabled.get("ok").and_then(serde_json::Value::as_bool),
        Some(true),
        "ENABLE OUTPUTS must succeed: {enabled}"
    );
    assert_eq!(
        enabled.get("routing").and_then(serde_json::Value::as_str),
        Some("aux_routed")
    );
    let aux_destination = enabled["bindings"][0]["destination_id"]
        .as_u64()
        .expect("binding destination") as u32;
    assert_ne!(aux_destination, 0);

    assert!(fixture.core.save_project(&fixture.path));
    let saved =
        crate::project::ProjectDocument::load(&fixture.path).expect("saved document loads");
    let bus_route = saved
        .audio_routes
        .iter()
        .find(|route| route.source_bus_index == 1)
        .expect("the live binding must persist as a bus-indexed route");
    assert_eq!(bus_route.source_id, audio);
    assert_eq!(bus_route.destination_id, aux_destination);
    assert_eq!(bus_route.source_plugin_index, 0);
    assert!(!bus_route.send && !bus_route.pre_fader);
    assert!(
        saved.aux_track_ids.contains(&aux_destination),
        "the ENABLE-created aux track must persist with the binding"
    );
    let raw = std::fs::read_to_string(&fixture.path).expect("saved file reads");
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        compact.contains("\"source_bus_index\":1"),
        "the bus index must serialize"
    );

    // Fresh core, fresh engine block: the registry starts empty for
    // its key, so a routed readback can only come from hydration.
    let fresh = crate::HirariCore::new_offline().expect("fresh offline core");
    fresh
        .load_project_v2(&fixture.path)
        .expect("project with an aux binding must load into a fresh core");
    let fresh_key = fresh.engine_opt().expect("fresh engine").engine_block_state();
    assert_ne!(fresh_key, 0);
    let bindings = crate::project_contracts::aux_output_bindings_for_engine(fresh_key);
    assert_eq!(bindings.len(), 1, "one binding must re-register: {bindings:?}");
    assert_eq!(bindings[0].source_bus_index, 1);
    assert_eq!(bindings[0].plugin_index, 0);
    let fresh_layout: serde_json::Value =
        serde_json::from_str(&fresh.get_project_layout_json()).expect("fresh layout parses");
    let fresh_ids: Vec<u32> = fresh_layout
        .as_array()
        .expect("layout array")
        .iter()
        .filter_map(|track| track["id"].as_u64())
        .map(|id| id as u32)
        .collect();
    assert!(
        fresh_ids.contains(&bindings[0].destination_track_id),
        "the aux destination track must exist after load: {fresh_ids:?}"
    );
    let slot = fresh
        .sandbox_snapshots()
        .into_iter()
        .next()
        .expect("the restored sandbox slot must snapshot");
    let readback: serde_json::Value = serde_json::from_str(
        &fresh.plugin_output_buses_diagnostic_json(slot.track_id, slot.plugin_index),
    )
    .expect("readback diagnostic parses");
    assert_eq!(
        readback.get("routing").and_then(serde_json::Value::as_str),
        Some("aux_routed"),
        "the strip readback must report routed after reload: {readback}"
    );
    assert_eq!(readback["aux_bindings"][0]["bus_index"], 1);
    assert_eq!(
        readback["aux_bindings"][0]["destination_id"],
        bindings[0].destination_track_id
    );

    // Fixed point: resaving the reloaded project re-emits the same
    // binding (the kernel snapshot alone would drop it again).
    let second_path = fixture
        .directory
        .join("second.hirari")
        .to_string_lossy()
        .into_owned();
    assert!(fresh.save_project(&second_path));
    let resaved =
        crate::project::ProjectDocument::load(&second_path).expect("resaved document loads");
    let resaved_route = resaved
        .audio_routes
        .iter()
        .find(|route| route.source_bus_index == 1)
        .expect("the binding must survive a second save");
    assert_eq!(resaved_route.destination_id, bindings[0].destination_track_id);
    assert_eq!(resaved_route.source_id, slot.track_id);

    crate::project_contracts::register_plugin_output_buses(path, vec![]);
}

// Legacy documents carry main-bus routes only: no bus fields in the
// JSON, and loading one must leave the aux registry empty for the
// loading engine (no phantom bindings from other sessions).
#[test]
fn legacy_main_routes_without_bus_fields_load_with_no_aux_bindings() {
    let fixture = CoreProjectLoadFixture::new("aux-legacy");
    let source = fixture.core.add_audio_track();
    let destination = fixture.core.add_audio_track();
    assert_ne!(source, 0);
    assert_ne!(destination, 0);
    let mut document = fixture.document();
    document.audio_routes.push(crate::project_contracts::AudioRouteContract {
        source_id: source,
        destination_id: destination,
        gain: 0.8,
        send: false,
        pre_fader: false,
        source_bus_index: 0,
        source_plugin_index: 0,
    });
    document.save_atomic(&fixture.path).expect("legacy document saves");
    let raw = std::fs::read_to_string(&fixture.path).expect("saved file reads");
    assert!(
        !raw.contains("source_bus_index") && !raw.contains("source_plugin_index"),
        "main-bus routes must stay byte-identical to legacy documents"
    );

    let fresh = crate::HirariCore::new_offline().expect("fresh offline core");
    fresh
        .load_project_v2(&fixture.path)
        .expect("legacy document must load");
    let fresh_key = fresh.engine_opt().expect("fresh engine").engine_block_state();
    assert_ne!(fresh_key, 0);
    assert!(
        crate::project_contracts::aux_output_bindings_for_engine(fresh_key).is_empty(),
        "a legacy document must not conjure aux bindings"
    );
    let readback: serde_json::Value =
        serde_json::from_str(&fresh.plugin_output_buses_diagnostic_json(source, 0))
            .expect("readback diagnostic parses");
    assert_eq!(
        readback.get("routing").and_then(serde_json::Value::as_str),
        Some("not_yet_routed"),
        "{readback}"
    );
}

// Bus-indexed rows are admitted only in their representable shape:
// bus within the staged planes, plug-in index only with a bus, and
// the named slot a sandbox chain entry on the source track.
#[test]
fn unrepresentable_aux_routes_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("aux-invalid");
    let audio = fixture.core.add_audio_track();
    let plain = fixture.core.add_audio_track();
    let aux = fixture.core.add_aux_track();
    assert_ne!(audio, 0);
    assert_ne!(plain, 0);
    assert_ne!(aux, 0);
    assert!(fixture.core.apply_audio_config(48_000, 1_024));
    assert!(fixture
        .core
        .add_sandboxed_plugin_silent(audio, "builtin://passthrough"));

    let mut document = fixture.document();
    let route = |source_id: u32,
                 source_bus_index: u32,
                 source_plugin_index: u32|
     -> crate::project_contracts::AudioRouteContract {
        crate::project_contracts::AudioRouteContract {
            source_id,
            destination_id: aux,
            gain: 1.0,
            send: false,
            pre_fader: false,
            source_bus_index,
            source_plugin_index,
        }
    };
    for (label, bad) in [
        ("bus past the staged planes", route(audio, 5, 0)),
        ("plug-in index without a bus", route(audio, 0, 1)),
        ("bus on a non-sandbox slot", route(plain, 1, 0)),
    ] {
        document.audio_routes.clear();
        document.audio_routes.push(bad);
        let error = document
            .save_atomic(&fixture.path)
            .expect_err("an unrepresentable aux route must be refused");
        assert!(
            error.to_string().contains("route"),
            "{label}: the refusal must name the route: {error}"
        );
        assert!(
            !std::path::Path::new(&fixture.path).exists(),
            "{label}: no file may be written"
        );
    }
}

#[test]
fn a_sidechain_route_beyond_the_runtime_slots_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("sidechain-slot-count");
    let source = fixture.core.add_audio_track();
    let destination = fixture.core.add_audio_track();
    assert_ne!(source, 0);
    assert_ne!(destination, 0);
    let mut document = fixture.document();
    document.sidechain_routes = (0..=crate::sidechain_manager::SIDECHAIN_SLOTS)
        .map(|plugin_index| crate::project_contracts::SidechainRouteContract {
            source_id: source,
            destination_id: destination,
            plugin_index: plugin_index as u32,
            tap_point: 2,
        })
        .collect();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("more sidechain routes than runtime slots must be refused");
    assert!(
        error.to_string().contains("sidechain routes"),
        "the refusal must name the sidechain routes: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn a_sidechain_plugin_index_at_the_runtime_sentinel_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("sidechain-index");
    let source = fixture.core.add_audio_track();
    let destination = fixture.core.add_audio_track();
    assert_ne!(source, 0);
    assert_ne!(destination, 0);
    let mut document = fixture.document();
    document
        .sidechain_routes
        .push(crate::project_contracts::SidechainRouteContract {
            source_id: source,
            destination_id: destination,
            plugin_index: 65_535,
            tap_point: 2,
        });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("the sidechain sentinel index must be refused");
    assert!(
        error.to_string().contains("sidechain route"),
        "the refusal must name the sidechain route: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn a_vca_group_with_a_repeated_member_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vca-duplicate");
    let audio = fixture.core.add_audio_track();
    let midi = fixture.core.add_midi_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);
    let mut document = fixture.document();
    document.vca_groups = vec![crate::project_contracts::VcaGroupContract {
        id: 9,
        gain: 1.0,
        track_ids: vec![audio, midi, audio],
    }];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a repeated VCA member must be refused");
    assert!(
        error.to_string().contains("VCA"),
        "the refusal must name the VCA group: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn a_region_path_with_a_parent_component_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("region-parent-path");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].path = "../escape.wav".into();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a parent-directory region path must be refused");
    assert!(
        error.to_string().contains("invalid media data"),
        "the refusal must name the region media: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn a_missing_region_asset_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("region-missing-asset");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-present.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].path = fixture
        .directory
        .join("region-gone.wav")
        .to_string_lossy()
        .into_owned();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a missing region asset must be refused");
    assert!(
        error.to_string().contains("asset is missing"),
        "the refusal must name the missing asset: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

/// Batch 563 fault injection: a truncated or garbage project
/// file fails promptly (behind the timeout bound) and a
/// failed load on the live core leaves the current project
/// untouched (rollback pin). A failed atomic save leaves the
/// previously saved file byte-identical and drops no temp
/// orphans.
#[test]
fn truncated_and_corrupt_project_files_fail_without_touching_current_project() {
    let fixture = CoreProjectLoadFixture::new("fault-load");
    let core = &fixture.core;
    let midi = core.add_midi_track();
    assert_ne!(midi, 0);
    for beat in 0..4 {
        let start = core.beats_to_samples(f64::from(beat));
        core.set_midi_note(
            midi,
            60 + beat as u8,
            90,
            start,
            core.beats_to_samples(f64::from(beat) + 0.9) - start,
        );
    }
    assert!(core.save_project(&fixture.path), "seed save must succeed");
    let good_bytes = std::fs::read(&fixture.path).expect("seed file reads back");
    let tracks_before = fixture.document().tracks.len();
    assert!(tracks_before >= 1);

    // Truncated at half: prompt failure, never a hang/panic.
    let truncated = fixture.directory.join("truncated.hirari");
    std::fs::write(&truncated, &good_bytes[..good_bytes.len() / 2]).unwrap();
    let truncated_err = load_project_v2_with_timeout(truncated.to_string_lossy().into_owned())
        .expect_err("truncated project must fail to load");
    eprintln!("fault-load truncated error ({} chars)", truncated_err.len());

    // Garbage bytes: same prompt failure.
    let garbage = fixture.directory.join("garbage.hirari");
    std::fs::write(&garbage, b"not a project file at all {{{").unwrap();
    load_project_v2_with_timeout(garbage.to_string_lossy().into_owned())
        .expect_err("garbage project must fail to load");

    // Same-core failed load rollback: current project intact.
    assert!(
        core.load_project_v2(&truncated.to_string_lossy()).is_err(),
        "live core must refuse the truncated file"
    );
    assert_eq!(
        fixture.document().tracks.len(),
        tracks_before,
        "failed load must not replace the current project"
    );
    // The good file on disk is untouched by the failed loads.
    assert_eq!(
        std::fs::read(&fixture.path).expect("seed file still reads"),
        good_bytes
    );
}

#[test]
fn failed_atomic_save_leaves_existing_file_and_no_temp_orphans() {
    let fixture = CoreProjectLoadFixture::new("fault-save");
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    let document = fixture.document();
    document
        .save_atomic(&fixture.path)
        .expect("seed atomic save must succeed");
    let good_bytes = std::fs::read(&fixture.path).expect("seed file reads back");

    // Nonexistent parent directory: prompt error, seed untouched.
    let bad_path = fixture
        .directory
        .join("missing-dir")
        .join("x.hirari")
        .to_string_lossy()
        .into_owned();
    assert!(document.save_atomic(&bad_path).is_err());
    assert_eq!(
        std::fs::read(&fixture.path).expect("seed file still reads"),
        good_bytes,
        "failed save must not touch the existing file"
    );
    assert!(
        !fixture.core.save_project(&bad_path),
        "core save to a bad path reports false"
    );

    // Read-only directory: the temp write fails before rename, so
    // the existing file in that directory stays byte-identical
    // and no temp orphan is left behind.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let vault = fixture.directory.join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let existing = vault.join("existing.hirari");
        std::fs::write(&existing, &good_bytes).unwrap();
        let mut perms = std::fs::metadata(&vault).unwrap().permissions();
        perms.set_mode(0o555);
        std::fs::set_permissions(&vault, perms).unwrap();
        let target = vault.join("new.hirari").to_string_lossy().into_owned();
        let result = document.save_atomic(&target);
        let mut restore = std::fs::metadata(&vault).unwrap().permissions();
        restore.set_mode(0o755);
        std::fs::set_permissions(&vault, restore).unwrap();
        assert!(result.is_err(), "read-only directory save must fail");
        assert_eq!(
            std::fs::read(&existing).expect("existing file still reads"),
            good_bytes,
            "existing file must be byte-identical after failed save"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&vault)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        assert_eq!(
            leftovers,
            vec!["existing.hirari".to_owned()],
            "no temp orphans after failed save: {leftovers:?}"
        );
    }
}

/// Runs one `load_project_v2` on a side thread behind a timeout, so a
/// regression that blocks inside asset resolution fails the bound
/// instead of hanging the whole test binary (batch-304 pattern). The
/// core is created inside the thread; the error is returned as text.
fn load_project_v2_with_timeout(path: String) -> Result<(), String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let thread_path = path.clone();
    std::thread::spawn(move || {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let _ = sender.send(core.load_project_v2(&thread_path).map_err(|error| error.to_string()));
    });
    match receiver.recv_timeout(std::time::Duration::from_secs(15)) {
        Ok(result) => result,
        Err(error) => panic!("project load of {path} did not finish promptly: {error}"),
    }
}

/// Runs one `save_atomic` on a side thread behind a timeout, returning
/// the error text. `ProjectDocument` is plain data, so it moves.
fn save_atomic_with_timeout(
    document: crate::project::ProjectDocument,
    path: String,
) -> Result<(), String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let thread_path = path.clone();
    std::thread::spawn(move || {
        let _ = sender.send(document.save_atomic(&thread_path).map_err(|error| error.to_string()));
    });
    match receiver.recv_timeout(std::time::Duration::from_secs(15)) {
        Ok(result) => result,
        Err(error) => panic!("project save to {path} did not finish promptly: {error}"),
    }
}

#[cfg(unix)]
#[test]
fn a_symlinked_region_asset_to_a_regular_file_saves_and_loads() {
    use std::os::unix::fs::symlink;

    // (b) Region WAV seam, end to end: the stored path is a
    // final-component symlink to a regular file elsewhere (outside the
    // project directory). The followed-metadata gates accept it (as
    // the WAV decoder does), the canonical target is what hydration
    // imports, and the asset is not reported missing.
    let fixture = CoreProjectLoadFixture::new("region-symlink-asset");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let external_wav = std::env::temp_dir().join(format!(
        "hirari-region-symlink-target-{}-{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    ));
    write_test_tone_wav(&external_wav, 48_000, 4_800);
    let link = fixture.directory.join("region-link.wav");
    symlink(&external_wav, &link).unwrap();
    assert!(fixture
        .core
        .add_region(audio, external_wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].path = link.to_string_lossy().into_owned();

    let missing = document
        .missing_media_references(&fixture.path)
        .expect("missing-media scan must succeed");
    assert!(
        !missing.iter().any(|path| path.contains("region-link.wav")),
        "a symlink to a regular file is present media, not missing: {missing:?}"
    );

    document
        .save_atomic(&fixture.path)
        .expect("a symlinked region asset to a regular file must save");
    assert!(std::path::Path::new(&fixture.path).is_file());
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a symlinked region asset to a regular file must load");

    let _ = std::fs::remove_file(&external_wav);
}

#[cfg(unix)]
#[test]
fn a_broken_symlink_region_asset_fails_promptly_naming_the_asset() {
    use std::os::unix::fs::symlink;

    // (c) Region seam: a broken final-component symlink is an honest,
    // prompt load/save error naming the asset — never a hang in
    // metadata/canonicalize and never a panic.
    let fixture = CoreProjectLoadFixture::new("region-broken-symlink");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-real.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let link = fixture.directory.join("region-broken.wav");
    symlink(fixture.directory.join("region-gone.wav"), &link).unwrap();
    let mut document = fixture.document();
    document.regions[0].path = link.to_string_lossy().into_owned();

    let missing = document
        .missing_media_references(&fixture.path)
        .expect("missing-media scan must succeed");
    assert!(
        missing.iter().any(|path| path.contains("region-broken.wav")),
        "a broken symlink must be reported missing by its stored path: {missing:?}"
    );

    // Save admission (the same followed-metadata gate the loader
    // mirrors), timeout-guarded on a side thread.
    let error = save_atomic_with_timeout(document.clone(), fixture.path.clone())
        .expect_err("saving a project whose region is a broken symlink must refuse");
    assert!(
        error.contains("region-broken.wav"),
        "the save refusal must name the broken asset: {error}"
    );

    // Load admission: write the document directly (bypassing the save
    // gate) and load it on a timeout-guarded side thread.
    std::fs::write(
        &fixture.path,
        serde_json::to_vec_pretty(&document).expect("document must serialize"),
    )
    .expect("project fixture must be writable");
    let error = load_project_v2_with_timeout(fixture.path.clone())
        .expect_err("loading a project whose region is a broken symlink must refuse");
    assert!(
        error.contains("region-broken.wav"),
        "the load refusal must name the broken asset: {error}"
    );
    assert!(
        error.contains("missing"),
        "the load refusal must say the asset is missing: {error}"
    );
}

#[cfg(unix)]
#[test]
fn a_symlinked_freeze_cache_to_a_regular_file_saves_and_loads() {
    use std::os::unix::fs::symlink;

    // (b) Freeze seam, end to end through the native JSON load: the
    // artifact path is a final-component symlink to a regular cache
    // elsewhere; both the save admission and the loader follow it and
    // checksum the target bytes.
    let fixture = CoreProjectLoadFixture::new("freeze-symlink-asset");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let rate = document.sample_rate as u32;
    let external_cache = std::env::temp_dir().join(format!(
        "hirari-freeze-symlink-target-{}-{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    ));
    write_test_tone_wav(&external_cache, rate, 4_800);
    let link = fixture.directory.join("freeze-link.wav");
    symlink(&external_cache, &link).unwrap();
    let checksum = crate::persistence::PersistenceOrchestrator::calculate_checksum(
        &std::fs::read(&external_cache).unwrap(),
    );
    assert_ne!(checksum, 0);
    document
        .freeze_artifacts
        .push(crate::project_contracts::FreezeArtifactContract {
            track_id: audio,
            project_generation: 1,
            audio_generation: 1,
            total_samples: 4_800,
            sample_rate: rate,
            path: link.to_string_lossy().into_owned(),
            content_checksum: checksum,
        });
    // The fixture track carries no region in this scenario; keep the
    // document otherwise as the snapshot produced it.
    document.regions.clear();

    document
        .save_atomic(&fixture.path)
        .expect("a symlinked freeze cache to a regular file must save");
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a symlinked freeze cache to a regular file must load");

    let _ = std::fs::remove_file(&external_cache);
}

#[cfg(unix)]
#[test]
fn a_broken_symlink_freeze_cache_fails_promptly_naming_the_asset() {
    use std::os::unix::fs::symlink;

    // (c) Freeze seam: a broken final-component symlink cache fails
    // the threaded hydration promptly with an error naming the cache
    // path (batch-304 timeout pattern), and the native JSON loader
    // reports the same asset by path.
    let fixture = CoreProjectLoadFixture::new("freeze-broken-symlink");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let rate = document.sample_rate as u32;
    let link = fixture.directory.join("freeze-broken.wav");
    symlink(fixture.directory.join("freeze-gone.wav"), &link).unwrap();
    document
        .freeze_artifacts
        .push(crate::project_contracts::FreezeArtifactContract {
            track_id: audio,
            project_generation: 1,
            audio_generation: 1,
            total_samples: 4_800,
            sample_rate: rate,
            path: link.to_string_lossy().into_owned(),
            content_checksum: 1,
        });
    document.regions.clear();
    std::fs::write(
        &fixture.path,
        serde_json::to_vec_pretty(&document).expect("document must serialize"),
    )
    .expect("project fixture must be writable");

    let error = load_project_v2_with_timeout(fixture.path.clone())
        .expect_err("loading a broken-symlink freeze cache must refuse");
    assert!(
        error.contains("freeze-broken.wav"),
        "the load refusal must name the broken freeze asset: {error}"
    );
    assert!(
        error.contains("freeze cache missing"),
        "the load refusal must name the freeze cache: {error}"
    );

    // The layout-hydration seam (fd-based streamed checksum) refuses
    // the same broken link promptly and by name, on a side thread.
    let layout = format!(
        r#"[{{"id":7,"name":"Keys","frozen":true,"frozen_total_samples":8,"frozen_sample_rate":48000,"frozen_path":{}}}]"#,
        serde_json::Value::String(link.to_string_lossy().into_owned())
    );
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(
            crate::project::ProjectDocument::from_layout_json(
                "Demo",
                120.0,
                48_000.0,
                &layout,
            )
            .map_err(|error| error.to_string()),
        );
    });
    let hydrated = receiver
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("frozen hydration of a broken symlink must finish promptly");
    let message = hydrated.expect_err("a broken-symlink freeze cache must not hydrate");
    assert!(
        message.contains("freeze-broken.wav"),
        "the hydration refusal must name the broken cache: {message}"
    );
    assert!(
        message.contains("frozen audio cache"),
        "the hydration refusal must name the frozen cache: {message}"
    );
}
