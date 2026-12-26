

#[test]
fn a_midi_learn_mapping_to_an_out_of_range_macro_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("midi-bad-macro");
    let mut document = fixture.document();
    document
        .midi_learn_mappings
        .push(crate::project_contracts::MidiLearnMappingContract {
            mapping_id: "bad-macro".into(),
            device_id: "controller".into(),
            channel: 0,
            controller: 21,
            target_instance_id: format!("macro:{}", crate::macro_mapping::MAX_MACROS),
            target_parameter_id: "value".into(),
            min: 0.0,
            max: 1.0,
            curve: 0.0,
            pickup: false,
            macro_group: None,
        });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-range Macro target must be refused");
    assert!(
        error.to_string().contains("invalid macro"),
        "the refusal must name the macro: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn a_midi_learn_mapping_to_an_unknown_plugin_slot_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("midi-bad-plugin");
    let mut document = fixture.document();
    document
        .midi_learn_mappings
        .push(crate::project_contracts::MidiLearnMappingContract {
            mapping_id: "bad-plugin".into(),
            device_id: "controller".into(),
            channel: 0,
            controller: 22,
            target_instance_id: "track:999:slot:0".into(),
            target_parameter_id: "0".into(),
            min: 0.0,
            max: 1.0,
            curve: 0.0,
            pickup: false,
            macro_group: None,
        });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an unknown plugin slot must be refused");
    assert!(
        error.to_string().contains("unrepresentable target"),
        "the refusal must name the target: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Snapshot recall resolves names case-insensitively after trimming. A saved
// document with two names that collide under that rule used to load cleanly
// while making the second snapshot unreachable.
#[test]
fn duplicate_mixer_snapshot_names_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("snapshot-duplicate-name");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    for name in ["BASE", " base "] {
        document
            .mix_snapshots
            .push(crate::snapshots::MixSnapshot {
                name: name.into(),
                parameter_states: [(audio * 4, 0.5)].into_iter().collect(),
                plugin_states: Vec::new(),
                routing_state: "[]".into(),
            });
    }
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("duplicate snapshot names must be refused");
    assert!(
        error.to_string().contains("duplicate mixer snapshot names"),
        "the refusal must name the duplicate: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Hydration restores a freeze cache at the project sample rate and the WAV
// decoder hard-fails on a mismatched file. Do not let such metadata be saved.
#[test]
fn a_freeze_artifact_with_a_mismatched_sample_rate_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("freeze-bad-rate");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    document.sample_rate = 48_000.0;
    document
        .freeze_artifacts
        .push(crate::project_contracts::FreezeArtifactContract {
            track_id: audio,
            project_generation: 1,
            audio_generation: 1,
            total_samples: 4_800,
            sample_rate: 44_100,
            path: "freeze.wav".into(),
            content_checksum: 1,
        });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a mismatched freeze sample rate must be refused");
    assert!(
        error.to_string().contains("freeze artifact"),
        "the refusal must name the artifact: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn a_freeze_artifact_with_a_stale_checksum_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("freeze-bad-checksum");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let rate = document.sample_rate as u32;
    let wav = fixture.directory.join("freeze.wav");
    write_test_tone_wav(&wav, rate, 4_800);
    document
        .freeze_artifacts
        .push(crate::project_contracts::FreezeArtifactContract {
            track_id: audio,
            project_generation: 1,
            audio_generation: 1,
            total_samples: 4_800,
            sample_rate: rate,
            path: wav.to_string_lossy().into_owned(),
            content_checksum: 1,
        });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a stale freeze checksum must be refused");
    assert!(
        error.to_string().contains("checksum"),
        "the refusal must name the checksum: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn an_inconsistent_render_target_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("render-target-identity");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let master = document
        .render_targets
        .iter_mut()
        .find(|target| {
            matches!(
                &target.kind,
                crate::project_contracts::RenderTargetKind::Master
            )
        })
        .expect("a saved document carries the master target");
    master.source_id = audio;
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an inconsistent master target must be refused");
    assert!(
        error.to_string().contains("master render target"),
        "the refusal must name the target: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// A canonical save rebuilds render targets from the live track list and
// appends master last, so a hand-edited order would be silently rewritten.
#[test]
fn out_of_order_render_targets_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("render-target-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    let mut document = fixture.document();
    assert_eq!(document.render_targets.len(), 3);
    assert_eq!(document.render_targets[2].target_id, "master");
    document.render_targets.swap(0, 1);
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a rebuilt table with a different order must be refused");
    assert!(
        error.to_string().contains("render targets"),
        "the refusal must name the render target order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The native engine rejects anything below 8 kHz, but the document validator
// used to accept 1 Hz. Such a project saved and then rolled back on load.
#[test]
fn a_project_sample_rate_below_the_engine_floor_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("sample-rate-floor");
    let mut document = fixture.document();
    document.sample_rate = 7_999.0;
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a sample rate below the engine floor must be refused");
    assert!(
        error.to_string().contains("sample rate"),
        "the refusal must name the sample rate: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn an_unsupported_project_scale_type_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("scale-type");
    let mut document = fixture.document();
    document.metadata.scale_type = 11;
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an unsupported scale type must be refused");
    assert!(
        error.to_string().contains("scale type"),
        "the refusal must name the scale type: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn an_out_of_range_project_key_root_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("key-root");
    let mut document = fixture.document();
    document.metadata.key_root = 12;
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-range key root must be refused");
    assert!(
        error.to_string().contains("key root"),
        "the refusal must name the key root: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// A disabled cycle still carries the user's last selection. Hydration used to
// skip it entirely, so reopening and saving replaced it with the engine range.
#[test]
fn a_disabled_cycle_range_survives_a_reload() {
    let fixture = CoreProjectLoadFixture::new("disabled-cycle");
    let mut document = fixture.document();
    document.cycle_enabled = false;
    document.cycle_start_sample = 4_800;
    document.cycle_end_sample = 9_600;
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    assert!(!fixture.core.is_loop_enabled());
    assert_eq!(fixture.core.cycle_start_sample(), 4_800);
    assert_eq!(fixture.core.cycle_end_sample(), 9_600);
    let resaved = fixture.document();
    assert_eq!(resaved.cycle_start_sample, 4_800);
    assert_eq!(resaved.cycle_end_sample, 9_600);
}

// Punch points are independent of the cycle range: they persist on the
// document, hydrate back into the Core mirror, and resave verbatim.
#[test]
fn punch_points_survive_a_reload() {
    let fixture = CoreProjectLoadFixture::new("punch-points");
    let mut document = fixture.document();
    document.punch_start_sample = Some(4_800);
    document.punch_end_sample = Some(9_600);
    document.punch_enabled = true;
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    assert!(fixture.core.is_punch_enabled());
    assert_eq!(fixture.core.punch_start_sample(), Some(4_800));
    assert_eq!(fixture.core.punch_end_sample(), Some(9_600));
    let resaved = fixture.document();
    assert_eq!(resaved.punch_start_sample, Some(4_800));
    assert_eq!(resaved.punch_end_sample, Some(9_600));
    assert!(resaved.punch_enabled);
}

// A document written before punch points existed carries no punch keys:
// it loads with unset/disabled defaults and resaves without the keys, so
// legacy files stay byte-identical.
#[test]
fn legacy_document_without_punch_fields_loads_punch_defaults() {
    let fixture = CoreProjectLoadFixture::new("legacy-punch");
    let mut document = fixture.document();
    document.punch_start_sample = Some(4_800);
    document.punch_end_sample = Some(9_600);
    document.punch_enabled = true;
    let mut legacy = serde_json::to_value(&document).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .retain(|key, _| !key.starts_with("punch_"));
    std::fs::write(
        &fixture.path,
        serde_json::to_vec_pretty(&legacy).unwrap(),
    )
    .unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the legacy project must hydrate");
    assert_eq!(fixture.core.punch_start_sample(), None);
    assert_eq!(fixture.core.punch_end_sample(), None);
    assert!(!fixture.core.is_punch_enabled());
    let resaved = serde_json::to_value(fixture.document()).unwrap();
    let keys = resaved.as_object().unwrap();
    assert!(
        !keys.contains_key("punch_start_sample")
            && !keys.contains_key("punch_end_sample")
            && !keys.contains_key("punch_enabled"),
        "unset punch state must not be serialized: {keys:?}"
    );
}

// An inverted punch pair is refused while saving, before any file lands.
#[test]
fn inverted_punch_points_are_refused_at_save() {
    let fixture = CoreProjectLoadFixture::new("inverted-punch");
    let mut document = fixture.document();
    document.punch_start_sample = Some(9_600);
    document.punch_end_sample = Some(4_800);
    document.punch_enabled = true;
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an inverted punch pair must be refused");
    assert!(
        error.to_string().contains("punch"),
        "the refusal must name the punch range: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Audio connections and sidechain dependencies share one PDC graph. A cycle
// that only appears when both lists are combined used to fail during hydration.
#[test]
fn a_routing_cycle_across_audio_and_sidechain_edges_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("route-cycle");
    let source = fixture.core.add_audio_track();
    let destination = fixture.core.add_audio_track();
    assert_ne!(source, 0);
    assert_ne!(destination, 0);
    let mut document = fixture.document();
    document
        .audio_routes
        .push(crate::project_contracts::AudioRouteContract {
            source_id: source,
            destination_id: destination,
            gain: 1.0,
            send: false,
            pre_fader: false,
            source_bus_index: 0,
            source_plugin_index: 0,
        });
    document
        .sidechain_routes
        .push(crate::project_contracts::SidechainRouteContract {
            source_id: destination,
            destination_id: source,
            plugin_index: 0,
            tap_point: 2,
        });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a combined routing cycle must be refused");
    assert!(
        error.to_string().contains("cycle"),
        "the refusal must name the cycle: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Multi-output aux bindings (round-16 P1-1 remainder): ENABLE OUTPUTS
// binds extra buses only in the live-session registry, so save must
// merge them into the document routes and a fresh load must
// re-register them under the new engine — otherwise the strip
// readback says ENABLE again after every reload. A `builtin://` slot
// needs no third-party fixture; its manifest is registered directly
// (the probe answer for this binary) and cleared again at the end
// of the test so the process-wide manifest registry stays clean
// for other tests.
#[test]
fn multiout_fixture_aux_buses_carry_scaled_signal_end_to_end() {
    // Batch 424: the real multi-output VST3 fixture (AmeKit
    // vst3-fixture/multiout_*, built by build.sh into
    // /tmp/vst3fix/hirari-multiout.vst3) renders through the sandbox
    // worker with all four output buses activated; ENABLE OUTPUTS
    // binds Aux 1..3 to created tracks, and a stems bounce then
    // carries each bus at its 1/2^b gain — the first end-to-end
    // audibility proof for multi-out (previously synthetic planes
    // only). Skips cleanly when the fixture is not built.
    let _guard = crate::tests::native_engine_test_guard();
    let fixture_path = std::env::var_os("HIRARI_MULTI_OUT_FIXTURE")
        .map(std::path::PathBuf::from)
        .filter(|path| path.exists())
        .or_else(|| {
            let candidate = std::path::PathBuf::from("/tmp/vst3fix/hirari-multiout.vst3");
            candidate.exists().then_some(candidate)
        });
    let Some(fixture_path) = fixture_path else {
        eprintln!("multiout fixture test skipped: build vst3-fixture/build.sh or set HIRARI_MULTI_OUT_FIXTURE");
        return;
    };
    // Sandbox admission requires the fixture discovered under a scan
    // root (same contract as the GUI fixture tests): append its
    // parent dir to HIRARI_PLUGIN_PATHS before any core scan runs.
    if let Some(parent) = fixture_path.parent() {
        let existing = std::env::var("HIRARI_PLUGIN_PATHS").unwrap_or_default();
        std::env::set_var(
            "HIRARI_PLUGIN_PATHS",
            if existing.is_empty() {
                parent.to_string_lossy().into_owned()
            } else {
                format!("{existing}:{}", parent.to_string_lossy())
            },
        );
    }
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.apply_audio_config(48_000, 512));
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    let unique = format!(
        "hirari-multiout-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    );
    let dir = std::env::temp_dir().join(&unique);
    std::fs::create_dir_all(&dir).unwrap();
    let wav_path = dir.join("tone.wav");
    let tone = vec![0.5f32; 48_000 * 2];
    crate::export::write_wav_pcm16(&wav_path, &tone, 48_000, 2).expect("tone wav writes");
    assert!(core.add_region(track, wav_path.to_str().unwrap(), 0.0));
    assert!(
        core.add_sandboxed_plugin_silent(track, &fixture_path.to_string_lossy()),
        "multiout fixture must insert into the sandbox"
    );
    let enabled: serde_json::Value = serde_json::from_str(
        &core.plugin_enable_outputs_diagnostic_json(track, 0),
    )
    .expect("enable diagnostic parses");
    assert_eq!(
        enabled.get("ok").and_then(serde_json::Value::as_bool),
        Some(true),
        "ENABLE OUTPUTS must succeed for the 4-bus fixture: {enabled}"
    );
    let bindings = enabled["bindings"].as_array().expect("bindings array");
    assert_eq!(bindings.len(), 3, "three aux buses bound: {enabled}");

    let stems_dir = dir.join("stems");
    std::fs::create_dir_all(&stems_dir).unwrap();
    let diagnostic = core.bounce_stems_diagnostic_json(
        &stems_dir.to_string_lossy(),
        0,
        &[],
        0.5,
        false,
        true,
    );
    let value: serde_json::Value =
        serde_json::from_str(&diagnostic).expect("stems diagnostic must be valid JSON");
    assert_eq!(
        value.get("ok").and_then(serde_json::Value::as_bool),
        Some(true),
        "stems bounce must succeed: {diagnostic}"
    );
    let outputs = value["outputs"].as_array().expect("stem outputs array");
    assert!(
        outputs.len() >= 4,
        "main + 3 aux stems expected, got {}: {outputs:?}",
        outputs.len()
    );
    let mut peaks: Vec<f32> = outputs
        .iter()
        .filter_map(|output| output.as_str())
        .filter_map(|path| std::fs::read(path).ok())
        .filter(|bytes| bytes.len() > 44)
        .map(|bytes| {
            bytes[44..]
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32_768.0)
                .fold(0.0f32, |a, v| a.max(v.abs()))
        })
        .filter(|peak| *peak > 0.01)
        .collect();
    peaks.sort_by(|a, b| b.partial_cmp(a).unwrap());
    assert_eq!(peaks.len(), 4, "four audible bus stems, peaks: {peaks:?}");
    // Buses at 1/2^b gain: sorted peaks must step down by ~2x.
    for (index, ratio) in [(0usize, 1.0f32), (1, 0.5), (2, 0.25), (3, 0.125)] {
        let expected = peaks[0] * ratio;
        assert!(
            (peaks[index] - expected).abs() < expected * 0.08 + 0.01,
            "bus {index} peak {} must be ~{ratio}x main ({}), peaks: {peaks:?}",
            peaks[index],
            peaks[0]
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Batch 452: the real multi-out fixture survives a full
/// save -> fresh-core load -> re-bounce cycle with its aux
/// signal intact. Batch 424 proved same-session audibility and
/// `aux_output_bindings_persist_through_save_and_fresh_load`
/// proved registry persistence on a synthetic manifest; this
/// closes the loop on the REAL binary: after reload the strip
/// must still read aux_routed AND the stems bounce must still
/// carry all four buses at their 1/2^b gains (a registry-only
/// restore that lost the worker-side taps would pass the
/// readback and fail here). Skips cleanly without the fixture.
#[test]
fn multiout_fixture_aux_buses_survive_save_load_and_rebounce() {
    // NOTE: no explicit native_engine_test_guard here — the
    // fixture core below is built through CoreProjectLoadFixture
    // patterns that take it themselves (non-reentrant mutex).
    let fixture_path = std::env::var_os("HIRARI_MULTI_OUT_FIXTURE")
        .map(std::path::PathBuf::from)
        .filter(|path| path.exists())
        .or_else(|| {
            let candidate = std::path::PathBuf::from("/tmp/vst3fix/hirari-multiout.vst3");
            candidate.exists().then_some(candidate)
        });
    let Some(fixture_path) = fixture_path else {
        eprintln!("multiout reload test skipped: no HIRARI_MULTI_OUT_FIXTURE");
        return;
    };
    if let Some(parent) = fixture_path.parent() {
        let existing = std::env::var("HIRARI_PLUGIN_PATHS").unwrap_or_default();
        if !existing.split(':').any(|p| p == parent.to_string_lossy()) {
            std::env::set_var(
                "HIRARI_PLUGIN_PATHS",
                if existing.is_empty() {
                    parent.to_string_lossy().into_owned()
                } else {
                    format!("{existing}:{}", parent.to_string_lossy())
                },
            );
        }
    }
    // Helper: bounce stems and return sorted audible peaks.
    fn bounce_peaks(core: &crate::HirariCore, dir: &std::path::Path) -> Vec<f32> {
        let stems_dir = dir.join("stems");
        std::fs::create_dir_all(&stems_dir).unwrap();
        let diagnostic = core.bounce_stems_diagnostic_json(
            &stems_dir.to_string_lossy(),
            0,
            &[],
            0.5,
            false,
            true,
        );
        let value: serde_json::Value =
            serde_json::from_str(&diagnostic).expect("stems diagnostic must be valid JSON");
        assert_eq!(
            value.get("ok").and_then(serde_json::Value::as_bool),
            Some(true),
            "stems bounce must succeed: {diagnostic}"
        );
        let outputs = value["outputs"].as_array().expect("stem outputs array");
        let mut peaks: Vec<f32> = outputs
            .iter()
            .filter_map(|output| output.as_str())
            .filter_map(|path| std::fs::read(path).ok())
            .filter(|bytes| bytes.len() > 44)
            .map(|bytes| {
                bytes[44..]
                    .chunks_exact(2)
                    .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32_768.0)
                    .fold(0.0f32, |a, v| a.max(v.abs()))
            })
            .filter(|peak| *peak > 0.01)
            .collect();
        peaks.sort_by(|a, b| b.partial_cmp(a).unwrap());
        peaks
    }
    fn assert_four_bus_peaks(peaks: &[f32], context: &str) {
        assert_eq!(peaks.len(), 4, "{context}: four audible bus stems, peaks: {peaks:?}");
        for (index, ratio) in [(0usize, 1.0f32), (1, 0.5), (2, 0.25), (3, 0.125)] {
            let expected = peaks[0] * ratio;
            assert!(
                (peaks[index] - expected).abs() < expected * 0.08 + 0.01,
                "{context}: bus {index} peak {} must be ~{ratio}x main ({})",
                peaks[index],
                peaks[0]
            );
        }
    }

    let fixture = CoreProjectLoadFixture::new("multiout-reload");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.apply_audio_config(48_000, 512));
    let wav_path = fixture.directory.join("tone.wav");
    let tone = vec![0.5f32; 48_000 * 2];
    crate::export::write_wav_pcm16(&wav_path, &tone, 48_000, 2).expect("tone wav writes");
    assert!(fixture
        .core
        .add_region(audio, wav_path.to_str().unwrap(), 0.0));
    assert!(
        fixture
            .core
            .add_sandboxed_plugin_silent(audio, &fixture_path.to_string_lossy()),
        "multiout fixture must insert into the sandbox"
    );
    let enabled: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .plugin_enable_outputs_diagnostic_json(audio, 0),
    )
    .expect("enable diagnostic parses");
    assert_eq!(
        enabled.get("ok").and_then(serde_json::Value::as_bool),
        Some(true),
        "ENABLE OUTPUTS must succeed: {enabled}"
    );
    assert_eq!(enabled["bindings"].as_array().unwrap().len(), 3);

    // Same-session audibility (batch 424 baseline).
    let before = bounce_peaks(&fixture.core, &fixture.directory.join("before"));
    assert_four_bus_peaks(&before, "before save");

    // Save, then load into a FRESH core (fresh engine block, empty
    // registry): bindings must re-register from the document.
    assert!(fixture.core.save_project(&fixture.path));
    let fresh = crate::HirariCore::new_offline().expect("fresh offline core");
    fresh
        .load_project_v2(&fixture.path)
        .expect("multiout project must load into a fresh core");
    let fresh_key = fresh.engine_opt().expect("fresh engine").engine_block_state();
    assert_ne!(fresh_key, 0);
    let bindings = crate::project_contracts::aux_output_bindings_for_engine(fresh_key);
    assert_eq!(bindings.len(), 3, "all three aux bindings must re-register: {bindings:?}");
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
        "strip readback must report routed after reload: {readback}"
    );

    // The real proof: re-bounce in the fresh core and require the
    // same four-bus gain ladder.
    let after = bounce_peaks(&fresh, &fixture.directory.join("after"));
    assert_four_bus_peaks(&after, "after reload");
}
