

#[test]
fn a_renamed_project_directory_loads_with_relative_media() {
    // (a) Native project JSON path, engine level: save relativizes
    // in-project media, the directory is renamed, and a fresh load
    // from the new location hydrates the region again.
    let fixture = CoreProjectLoadFixture::new("renamed-project-dir");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("audio").join("take.wav");
    std::fs::create_dir_all(wav.parent().expect("audio parent"))
        .expect("audio fixture dir");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    assert!(
        fixture.core.save_project(&fixture.path),
        "the seed project must save"
    );
    let saved = crate::project::ProjectDocument::load(&fixture.path)
        .expect("saved project must load as a document");
    assert_eq!(
        saved.regions[0].path, "audio/take.wav",
        "in-project media must be stored relative at save"
    );

    let renamed_dir = fixture.directory.with_file_name(format!(
        "{}-renamed",
        fixture
            .directory
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("project")
    ));
    std::fs::rename(&fixture.directory, &renamed_dir).expect("project rename");
    let renamed_path = renamed_dir.join("candidate.hirari");
    fixture
        .core
        .load_project_v2(&renamed_path.to_string_lossy())
        .expect("a renamed project must load with relative media");
    let layout = fixture.core.get_project_layout_json();
    assert!(
        layout.contains("take.wav"),
        "the renamed load must expose the region media: {layout}"
    );

    let _ = std::fs::remove_dir_all(&renamed_dir);
}

#[test]
fn a_relative_region_asset_inside_the_project_directory_round_trips_through_the_loader() {
    let fixture = CoreProjectLoadFixture::new("region-relative-asset");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("relative-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].path = "relative-tone.wav".into();
    document
        .save_atomic(&fixture.path)
        .expect("a canonical relative asset must be saveable");
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a saved relative asset must hydrate through the native loader");
}

#[test]
fn a_region_path_longer_than_the_import_cache_limit_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("region-long-path");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-long-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].path =
        "a".repeat(crate::audio_import_cache::MAX_PATH_BYTES + 1);
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an over-long region path must be refused");
    assert!(
        error.to_string().contains("invalid media data"),
        "the refusal must name the region media: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn a_region_loop_count_that_overflows_the_timeline_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("region-loop-overflow");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-loop-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    let region = &mut document.regions[0];
    region.length = u64::MAX / 2;
    region.source_length = 4_800;
    region.base_length = 4_800;
    region.loop_count = 4;
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an overflowing loop count must be refused");
    assert!(
        error.to_string().contains("envelope data"),
        "the refusal must name the region envelope: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn too_many_track_stacks_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("track-stack-count");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    document.track_stacks = (0..=crate::project::MAX_TRACK_STACKS)
        .map(|index| crate::project_contracts::TrackStackContract {
            id: index as u32 + 1,
            name: "S".into(),
            member_track_ids: vec![audio],
            master_gain: 1.0,
            collapsed: false,
            muted: false,
            solo: false,
        })
        .collect();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("more track stacks than the runtime cap must be refused");
    assert!(
        error.to_string().contains("track stacks"),
        "the refusal must name the track stacks: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Track delay is persisted and validated, but hydration used to skip the
// setter entirely, so every reload silently reset the delay to zero.
#[test]
fn track_delay_samples_survive_a_project_reload() {
    let fixture = CoreProjectLoadFixture::new("track-delay");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "Delayed"));
    assert!(fixture.core.set_track_delay_samples(audio, 128));
    let document = fixture.document();
    let persisted = document
        .tracks
        .iter()
        .find(|track| track.id == audio)
        .expect("the delayed track must be in the document");
    assert_eq!(persisted.track_delay_samples, 128);
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let restored = fixture.track_id("Delayed");
    assert_eq!(fixture.core.track_delay_samples(restored), Some(128));
    let resaved = fixture.document();
    assert_eq!(
        resaved
            .tracks
            .iter()
            .find(|track| track.id == restored)
            .expect("the reloaded track must be in the document")
            .track_delay_samples,
        128
    );
}

#[test]
fn a_track_delay_lane_above_the_native_point_limit_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("track-delay-lane");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the audio track must be in the document");
    track.track_delay_automation = (0..=crate::automation_edit_host::MAX_DELAY_POINTS)
        .map(|time| crate::project_contracts::AutomationPointContract {
            time: time as f64,
            value: 0.5,
            curve: Default::default(),
        })
        .collect();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an oversized track-delay lane must be refused");
    assert!(
        error.to_string().contains("automation lane"),
        "the refusal must name the automation lane: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn an_unsupported_builtin_plugin_type_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("plugin-type");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.add_plugin(audio, 1));
    let mut document = fixture.document();
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the audio track must be in the document");
    track.plugin_types[0] = crate::internal_plugin_catalog::MAX_INTERNAL_PLUGIN_TYPE + 1;
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an unsupported builtin plugin type must be refused");
    assert!(
        error.to_string().contains("unsupported plugin type"),
        "the refusal must name the plugin type: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn an_unsupported_sandbox_plugin_path_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("sandbox-path");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the audio track must be in the document");
    track.plugin_types = vec![u32::MAX];
    track.plugin_bypasses = vec![false];
    track.plugin_parameter_values = vec![Vec::new()];
    track.plugin_states = vec![Vec::new()];
    track.plugin_gui_states = vec![Vec::new()];
    track.plugin_state_versions = vec![crate::project::PLUGIN_STATE_SCHEMA_VERSION];
    track.sandbox_plugin_paths = vec!["not-a-plugin.txt".into()];
    track.sandbox_plugin_states = vec![Vec::new()];
    track.sandbox_plugin_state_versions = vec![crate::project::PLUGIN_STATE_SCHEMA_VERSION];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an unsupported sandbox plugin path must be refused");
    assert!(
        error.to_string().contains("sandbox plugin path"),
        "the refusal must name the sandbox path: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Hydration rebuilds `plugin_instances` from the live insert arrays, so a
// reordered table would be rewritten on the next save.
#[test]
fn out_of_order_plugin_instances_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("plugin-instance-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.add_plugin(audio, 1));
    assert!(fixture.core.add_plugin(audio, 2));
    let mut document = fixture.document();
    assert_eq!(document.plugin_instances.len(), 2);
    assert_eq!(document.plugin_instances[0].slot_index, 0);
    assert_eq!(document.plugin_instances[1].slot_index, 1);
    document.plugin_instances.swap(0, 1);
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a table hydration would rebuild must be refused");
    assert!(
        error.to_string().contains("plugin instances"),
        "the refusal must name the plugin instance order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// A live insert with no derived instance is the other half of the same
// asymmetry; the document currently reloads with the instance restored.
#[test]
fn a_missing_plugin_instance_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("plugin-instance-missing");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.add_plugin(audio, 1));
    let mut document = fixture.document();
    assert_eq!(document.plugin_instances.len(), 1);
    document.plugin_instances.clear();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a live insert without its derived instance must be refused");
    assert!(
        error.to_string().contains("plugin instances"),
        "the refusal must name the plugin instance table: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn a_plugin_instance_with_a_mismatched_identity_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("plugin-identity");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.add_plugin(audio, 1));
    let mut document = fixture.document();
    let instance = document
        .plugin_instances
        .iter_mut()
        .find(|plugin| plugin.track_id == audio)
        .expect("the plugin instance must be in the document");
    instance.instance_id = format!("track:{audio}:slot:9");
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a mismatched plugin identity must be refused");
    assert!(
        error.to_string().contains("identity"),
        "the refusal must name the identity: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn a_plugin_instance_with_state_the_track_does_not_carry_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("plugin-state-mismatch");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.add_plugin(audio, 1));
    let mut document = fixture.document();
    let instance = document
        .plugin_instances
        .iter_mut()
        .find(|plugin| plugin.track_id == audio)
        .expect("the plugin instance must be in the document");
    instance.state_blob = vec![7];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("plugin state must match the track slot");
    assert!(
        error.to_string().contains("builtin slot state"),
        "the refusal must name the slot state: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The native load path (`native_project_hydrate_regions`) restores a region's
// processing history, but the JSON project path did not. Since the save path
// reads the table back out of the native store, the first save after a reload
// wrote it out empty: the user's step list disappeared without a diagnostic.
#[test]
fn region_processing_history_survives_a_reload() {
    let fixture = CoreProjectLoadFixture::new("region-history");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-history-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].processing_history = vec![
        crate::project::ProjectEventStep {
            id: 11,
            operation: "normalize".into(),
            parameter: 0.75,
            enabled: true,
        },
        crate::project::ProjectEventStep {
            id: 12,
            operation: "reverse".into(),
            parameter: 0.0,
            enabled: false,
        },
    ];
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let resaved = fixture.document();
    let steps = &resaved.regions[0].processing_history;
    assert_eq!(steps.len(), 2, "both steps must come back");
    assert_eq!(steps[0].id, 11);
    assert_eq!(steps[0].operation, "normalize");
    assert_eq!(steps[0].parameter, 0.75);
    assert!(steps[0].enabled);
    assert_eq!(steps[1].id, 12);
    assert_eq!(steps[1].operation, "reverse");
    assert!(!steps[1].enabled);
}

#[test]
fn an_invalid_region_processing_step_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("region-history-invalid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-history-invalid-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].processing_history = vec![crate::project::ProjectEventStep {
        id: 0,
        operation: "normalize".into(),
        parameter: 0.5,
        enabled: true,
    }];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a zero step id must be refused");
    assert!(
        error.to_string().contains("processing step"),
        "the refusal must name the processing step: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The editor state blob is layout, never audio state. The chain's node kinds
// currently hold none, so the restore is a no-op, but a project that carries
// one must still open: a processor that refuses the blob cannot be allowed to
// cost the user the whole project.
#[test]
fn a_saved_plugin_gui_state_does_not_block_the_reload() {
    let fixture = CoreProjectLoadFixture::new("plugin-gui-state");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.add_plugin(audio, 1));
    let mut document = fixture.document();
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the track must be in the document");
    track.plugin_gui_states[0] = b"editor-layout".to_vec();
    let instance = document
        .plugin_instances
        .iter_mut()
        .find(|plugin| plugin.track_id == audio)
        .expect("the plugin instance must be in the document");
    instance.gui_state = b"editor-layout".to_vec();
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("an editor state blob must not block the reload");
    // The layout writer emits plugin_gui_state_hex, so the blob the
    // loader offered to the engine survives into the next snapshot
    // instead of being dropped by the JSON bridge.
    let after = fixture.document();
    let track = after
        .tracks
        .iter()
        .find(|track| track.id == audio)
        .expect("the track must survive the reload");
    assert_eq!(track.plugin_gui_states[0], b"editor-layout".to_vec());
}

// Editor-open is per-instance session intent, not a plug-in blob:
// a saved instance that flags its editor open must seed the
// load stash (so the shell re-attaches it after the reload) and
// survive the next save's instance stamp, while an unflagged
// slot stays closed (and serializes to the legacy omission).
#[test]
fn a_saved_editor_open_instance_survives_reload_and_resave() {
    let fixture = CoreProjectLoadFixture::new("plugin-editor-open");
    // A live track before the flagged one plus a deleted gap track
    // between them: persisted ids then diverge from the fresh
    // sequential allocation on reload (the flagged track's native
    // id shifts down by one), so a stash seeded with persisted ids
    // would key the wrong track (round-25 P1-1).
    let first = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    let gap = fixture.core.add_audio_track();
    assert_ne!(gap, 0);
    assert!(fixture.core.remove_track(gap));
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(audio > gap);
    let gone_path = "/nonexistent-hirari/EditorOpenPlugin.vst3";
    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![
            MissingSlotSpec {
                path: gone_path.to_owned(),
                plugin_id: "editor-open-plugin".to_owned(),
                binary_hash: "cd".repeat(32),
                vendor: None,
                plugin_version: String::new(),
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: true,
                parameter_values: Vec::new(),
                bypassed: false,
            },
            MissingSlotSpec {
                path: "builtin://passthrough".to_owned(),
                plugin_id: "passthrough".to_owned(),
                binary_hash: String::new(),
                vendor: None,
                plugin_version: String::new(),
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: false,
                parameter_values: Vec::new(),
                bypassed: false,
            },
        ],
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("editor-open project must reload");
    // The flagged slot's restored NATIVE track id (fresh allocation
    // diverges from the persisted id thanks to the gap track above).
    let native_track = fixture
        .document()
        .plugin_instances
        .iter()
        .find(|instance| instance.slot_index == 0)
        .expect("slot 0 instance survives reload")
        .track_id;
    assert_ne!(native_track, audio, "gap track must force id remapping");
    // The load worker commits the stash at finalize; poll briefly
    // rather than assuming the commit landed before this read
    // (under full-suite parallel load the worker lags the layout
    // snapshot, which made this assertion flake with slots=[]).
    let mut open_slots: serde_json::Value = serde_json::Value::Null;
    for _ in 0..200 {
        open_slots = serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
        if open_slots["slots"].as_array().is_some_and(|slots| !slots.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([[native_track, 0]]),
        "only the flagged slot seeds the restore stash: {open_slots}"
    );
    fixture
        .core
        .save_project_v2(&fixture.path, "candidate", fixture.core.get_tempo())
        .expect("resave must succeed");
    let saved = crate::project::ProjectDocument::load(&fixture.path).expect("saved doc loads");
    let flagged = saved
        .plugin_instances
        .iter()
        .find(|plugin| plugin.slot_index == 0)
        .expect("slot 0 instance survives");
    let unflagged = saved
        .plugin_instances
        .iter()
        .find(|plugin| plugin.slot_index == 1)
        .expect("slot 1 instance survives");
    assert!(flagged.editor_open, "flagged slot must stay open: {flagged:?}");
    assert!(!unflagged.editor_open, "unflagged slot must stay closed: {unflagged:?}");
}

// Round-25 P3-9 residue: the editor-open stash is keyed by
// (track, slot), so removing the seeded plug-in from its slot and
// putting a different plug-in there must NOT stamp the open
// intent onto the replacement (previously the shifted-in
// built-in inherited `editor_open:true` and dropped it again at
// the next load seed — churn, and a sandbox replacement would
// have auto-opened on reload).
#[test]
fn replacing_the_plugin_in_an_editor_open_slot_does_not_stamp_the_new_plugin() {
    let fixture = CoreProjectLoadFixture::new("plugin-editor-open-replace");
    let first = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    let gap = fixture.core.add_audio_track();
    assert_ne!(gap, 0);
    assert!(fixture.core.remove_track(gap));
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let gone_path = "/nonexistent-hirari/EditorOpenPlugin.vst3";
    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![
            MissingSlotSpec {
                path: gone_path.to_owned(),
                plugin_id: "editor-open-plugin".to_owned(),
                binary_hash: "cd".repeat(32),
                vendor: None,
                plugin_version: String::new(),
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: true,
                parameter_values: Vec::new(),
                bypassed: false,
            },
            MissingSlotSpec {
                path: "builtin://passthrough".to_owned(),
                plugin_id: "passthrough".to_owned(),
                binary_hash: String::new(),
                vendor: None,
                plugin_version: String::new(),
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: false,
                parameter_values: Vec::new(),
                bypassed: false,
            },
        ],
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("editor-open project must reload");
    let native_track = fixture
        .document()
        .plugin_instances
        .iter()
        .find(|instance| instance.slot_index == 0)
        .expect("slot 0 instance survives reload")
        .track_id;
    // The placeholder slot publishes its seeded slot (stored
    // identity behind the synthetic placeholder path). Poll
    // briefly: under full-suite parallel load the load worker's
    // stash commit can lag the layout snapshot (same hardening
    // as `a_saved_editor_open_instance_survives_reload_and_resave`).
    let mut open_slots: serde_json::Value = serde_json::Value::Null;
    for _ in 0..200 {
        open_slots = serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
        if open_slots["slots"].as_array().is_some_and(|slots| !slots.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([[native_track, 0]]),
        "placeholder slot must publish its seeded identity: {open_slots}"
    );
    // Remove the seeded plug-in; the passthrough shifts into slot
    // 0, then a fresh built-in appends behind it. Neither may
    // inherit the removed plug-in's open intent.
    assert!(fixture.core.remove_plugin(native_track, 0));
    let open_slots: serde_json::Value =
        serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([]),
        "the shifted-in plug-in must not be attach-published: {open_slots}"
    );
    assert!(fixture.core.add_plugin(native_track, 0));
    fixture
        .core
        .save_project_v2(&fixture.path, "candidate", fixture.core.get_tempo())
        .expect("resave must succeed");
    let saved = crate::project::ProjectDocument::load(&fixture.path).expect("saved doc loads");
    for instance in &saved.plugin_instances {
        assert!(
            !instance.editor_open,
            "no instance may inherit the removed plug-in's open intent: {instance:?}"
        );
    }
    let open_slots: serde_json::Value =
        serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([]),
        "the stamp must have pruned the stale stash entry: {open_slots}"
    );
}
