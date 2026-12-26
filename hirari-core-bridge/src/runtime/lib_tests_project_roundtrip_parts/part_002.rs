

#[test]
fn track_stack_mute_and_solo_propagate_preserve_member_flags_and_round_trip() {
    use crate::project_contracts::TrackStackContract;
    let fixture = CoreProjectLoadFixture::new("stack-mute-solo");
    let a = fixture.core.add_audio_track();
    let b = fixture.core.add_audio_track();
    let c = fixture.core.add_audio_track();
    assert_ne!(a, 0);
    assert_ne!(b, 0);
    assert_ne!(c, 0);
    assert!(fixture.core.set_track_name(a, "A"));
    assert!(fixture.core.set_track_name(b, "B"));
    assert!(fixture.core.set_track_name(c, "C"));
    assert!(fixture.core.set_mute_checked(b, true));
    assert!(fixture.core.set_solo_checked(c, true));
    let flag = |track_id: u32, key: &str| -> bool {
        let layout: serde_json::Value =
            serde_json::from_str(&fixture.core.get_project_layout_json()).unwrap();
        layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(track_id))
                })
            })
            .and_then(|track| track.get(key))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    assert!(fixture
        .core
        .upsert_track_stack(760, "Folder", &[a, b], 1.0, false));
    assert!(!flag(a, "mute"));
    assert!(flag(b, "mute"));

    assert!(fixture.core.set_track_stack_mute(760, true));
    assert!(flag(a, "mute"));
    assert!(flag(b, "mute"));
    let stacks: Vec<TrackStackContract> =
        serde_json::from_str(&fixture.core.track_stacks_json()).unwrap();
    assert!(stacks.iter().find(|stack| stack.id == 760).unwrap().muted);
    assert!(fixture.core.set_track_stack_mute(760, false));
    assert!(!flag(a, "mute"));
    assert!(flag(b, "mute"));

    // A member added while muted is muted and its own flag is captured.
    assert!(fixture.core.set_track_stack_mute(760, true));
    assert!(fixture.core.add_track_stack_member(760, c));
    assert!(flag(c, "mute"));
    assert!(fixture.core.set_track_stack_mute(760, false));
    assert!(!flag(c, "mute"));

    // Solo follows the same capture/restore rule (c was already soloed).
    assert!(fixture.core.set_track_stack_solo(760, true));
    assert!(flag(a, "solo"));
    assert!(flag(b, "solo"));
    assert!(flag(c, "solo"));
    assert!(fixture.core.set_track_stack_solo(760, false));
    assert!(!flag(a, "solo"));
    assert!(!flag(b, "solo"));
    assert!(flag(c, "solo"));

    // Deleting a muted stack restores each member's own mute flag.
    assert!(fixture.core.set_track_stack_mute(760, true));
    assert!(fixture.core.delete_track_stack(760));
    assert!(!flag(a, "mute"));
    assert!(flag(b, "mute"));
    assert!(!flag(c, "mute"));

    // The stack's muted flag itself survives save/load; the transient
    // per-member baseline does not, so unmuting after reload clears
    // every member (documented post-reload limitation).
    assert!(fixture
        .core
        .upsert_track_stack(762, "Persisted Folder", &[a, b], 1.0, false));
    assert!(fixture.core.set_track_stack_mute(762, true));
    fixture
        .core
        .save_project_v2(&fixture.path, "Stack Mute", 120.0)
        .unwrap();
    let saved = fixture.document();
    let saved_stack = saved
        .track_stacks
        .iter()
        .find(|stack| stack.id == 762)
        .unwrap();
    assert!(saved_stack.muted);
    assert!(!saved_stack.solo);
    fixture.core.load_project_v2(&fixture.path).unwrap();
    let reloaded: Vec<TrackStackContract> =
        serde_json::from_str(&fixture.core.track_stacks_json()).unwrap();
    let reloaded_stack = reloaded.iter().find(|stack| stack.id == 762).unwrap();
    assert!(reloaded_stack.muted);
    let a = fixture.track_id("A");
    let b = fixture.track_id("B");
    assert!(flag(a, "mute"));
    assert!(flag(b, "mute"));
    assert!(fixture.core.set_track_stack_mute(762, false));
    assert!(!flag(a, "mute"));
    assert!(!flag(b, "mute"));
}

#[test]
fn macro_and_native_midi_learn_mutations_advance_project_revision() {
    let fixture = CoreProjectLoadFixture::new("control-revisions");
    let before = fixture.core.project_state_revision();
    fixture.core.set_macro_value(3, 0.5);
    let changed = fixture.core.project_state_revision();
    assert_ne!(changed, before, "Macro target edits must dirty the project");

    fixture.core.set_macro_value(3, 0.5);
    assert_eq!(
        fixture.core.project_state_revision(),
        changed,
        "a no-op Macro write must not dirty the project"
    );
    fixture.core.set_macro_value(3, f32::NAN);
    assert_eq!(fixture.core.project_state_revision(), changed);

    let engine = fixture.core.engine_opt().unwrap();
    let core = engine.get_core();
    let learn = core.midi_learn_state() as *mut std::ffi::c_void;
    let macros = core.macro_control_state() as *const std::ffi::c_void;
    unsafe {
        crate::midi_learn::hirari_midi_learn_add_mapping(
            learn, 21, 0, macros, 3, 0.0, 1.0, 0.0, false,
        );
    }
    let bound = fixture.core.project_state_revision();
    assert_ne!(
        bound, changed,
        "native MIDI Learn binding edits must participate in the project fence"
    );
    unsafe {
        crate::midi_learn::hirari_midi_learn_add_mapping(
            learn, 128, 0, macros, 3, 0.0, 1.0, 0.0, false,
        );
    }
    assert_eq!(fixture.core.project_state_revision(), bound);
}

#[test]
fn session_snapshot_survives_save_reload_and_recall() {
    // Commercial-grade session integrity: the mixer snapshots a user
    // captured are session state. Save the session, load it into a fresh
    // core, move the fader, recall the snapshot — the desk must return to
    // exactly what was captured.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    let bus = core.add_bus_track();
    assert_ne!(bus, 0);
    assert!(core.add_plugin(track, crate::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE));
    assert!(core.set_plugin_parameter(track, 0, 0, 0.42));
    assert!(core.set_plugin_bypass(track, 0, false));
    // A send at a distinctive gain so the routing table proves recall.
    assert!(core.set_route_gain(track, bus, 0.375, true));
    core.set_track_fader(track, 0.8);
    // Capture the mixer snapshot (same contract the UI card feeds).
    let mut states = std::collections::HashMap::<u32, f32>::new();
    states.insert(track * 4, 0.8);
    states.insert(track * 4 + 1, 0.0);
    states.insert(track * 4 + 2, 0.0);
    states.insert(track * 4 + 3, 0.0);
    let plugins = vec![crate::snapshots::PluginSnapshotState {
        track_id: track,
        plugin_index: 0,
        parameters: (0..20).map(|id| core.get_plugin_parameter(track, 0, id)).collect(),
        bypassed: false,
    }];
    let routing = core.audio_routes_json();
    let result = core.take_mix_snapshot_with_plugins_and_routing_json(
        "MIX CHECK", &serde_json::to_string(&states).unwrap(), &serde_json::to_string(&plugins).unwrap(), &routing,
    );
    let ok = serde_json::from_str::<serde_json::Value>(&result)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    assert!(ok, "snapshot capture must succeed: {result}");

    let path = std::env::temp_dir().join(format!(
        "hirari-snapshot-roundtrip-{}-{}.hirari",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
    ));
    let path_text = path.to_string_lossy().into_owned();
    assert!(core.save_project(&path_text), "save must succeed");

    let loaded = crate::HirariCore::new().expect("core b");
    assert!(loaded.apply_audio_config(48_000, 1_024));
    assert!(loaded.load_project(&path_text), "load must succeed");
    let _ = std::fs::remove_file(&path);
    // The snapshot store must have survived the reload.
    let names = loaded.mix_snapshot_names_json();
    eprintln!("[snapshot-roundtrip] names={names}");
    assert!(names.contains("MIX CHECK"), "snapshots must survive reload: {names}");

    // Move the desk away from the captured state, then recall.
    let layout = loaded.get_project_layout_json();
    let tracks = loaded_tracks(&layout);
    let loaded_track_id = tracks
        .iter()
        .find_map(|track| {
            let kind = track.get("kind").and_then(serde_json::Value::as_str).unwrap_or("");
            let name = track.get("name").and_then(serde_json::Value::as_str).unwrap_or("");
            // The audio track is the non-bus, non-aux track (first in order).
            if kind != "Bus" && kind != "Aux" && name != "Room Verb" && name != "Delay 1/4" {
                track.get("id").and_then(serde_json::Value::as_u64)
            } else {
                None
            }
        })
        .expect("loaded audio track");
    loaded.set_track_fader(loaded_track_id as u32, 0.25);
    let applied = loaded.apply_mix_snapshot_full_json(0);
    let applied_ok = serde_json::from_str::<serde_json::Value>(&applied)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    assert!(applied_ok, "snapshot recall must succeed: {applied}");
    let layout = loaded.get_project_layout_json();
    let tracks = loaded_tracks(&layout);
    let fader = tracks
        .iter()
        .find_map(|track| {
            let id = track.get("id").and_then(serde_json::Value::as_u64);
            if id == Some(u64::from(loaded_track_id)) {
                track.get("volume").and_then(serde_json::Value::as_f64)
            } else {
                None
            }
        })
        .expect("fader after recall");
    eprintln!("[snapshot-roundtrip] fader after recall={fader}");
    assert!(
        (fader - 0.8).abs() < 0.01,
        "recall must restore the captured fader (0.8), got {fader}"
    );
    // The plugin parameter must also come back from the snapshot content.
    let parameter = loaded.get_plugin_parameter(loaded_track_id as u32, 0, 0);
    assert!(
        (parameter - 0.42).abs() < 0.02,
        "recall must restore the captured plugin parameter, got {parameter}"
    );
}
#[test]
fn snapshot_slot_keys_stay_on_the_captured_track() {
    // Pin: parameter_id = track_id * 4 + slot. Capturing track 2's fader
    // must never move track 1's desk.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let untouched = core.add_audio_track();
    let target = core.add_audio_track();
    core.set_track_fader(target, 0.9);
    let states: std::collections::BTreeMap<u32, f32> = [
            (target * 4, 0.9),
            (target * 4 + 1, 0.5),
        ]
        .into_iter()
        .collect();
        let states = serde_json::json!(states);
    let routing = core.audio_routes_json();
    let result = core.take_mix_snapshot_with_plugins_and_routing_json(
        "SLOT PIN",
        &states.to_string(),
        "[]",
        &routing,
    );
    assert!(serde_json::from_str::<serde_json::Value>(&result)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false), "{result}");
    core.set_track_fader(target, 0.2);
    core.set_track_pan(untouched, 0.75);
    let applied = core.apply_mix_snapshot_full_json(0);
    assert!(serde_json::from_str::<serde_json::Value>(&applied)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false), "{applied}");
    let tracks = loaded_tracks(&core.get_project_layout_json());
    let fader_of = |id: u32| -> f32 {
        tracks
            .iter()
            .find_map(|track| {
                (track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(id)))
                    .then(|| track.get("volume").and_then(serde_json::Value::as_f64).unwrap_or_default() as f32)
            })
            .expect("track present")
    };
    let pan_of = |id: u32| -> f32 {
        tracks
            .iter()
            .find_map(|track| {
                (track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(id)))
                    .then(|| track.get("pan").and_then(serde_json::Value::as_f64).unwrap_or_default() as f32)
            })
            .expect("track present")
    };
    assert!((fader_of(target) - 0.9).abs() < 0.01, "target fader restored, got {}", fader_of(target));
    assert!((pan_of(target) - 0.5).abs() < 0.01, "target pan restored, got {}", pan_of(target));
    assert!((fader_of(untouched) - 1.0).abs() < 0.01, "untouched fader must not move, got {}", fader_of(untouched));
    assert!((pan_of(untouched) - 0.75).abs() < 0.01, "untouched pan must not move, got {}", pan_of(untouched));
}

/// The engine's normalized layout is a bare array of track objects.
fn loaded_tracks(layout: &str) -> Vec<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(layout)
        .ok()
        .and_then(|value| {
            value
                .as_array()
                .cloned()
                .or_else(|| value.get("tracks").and_then(serde_json::Value::as_array).cloned())
        })
        .unwrap_or_default()
}

#[test]
fn loading_a_project_without_snapshots_clears_the_previous_rack() {
    // Snapshot leakage across projects: the previous document's snapshot rack
    // must never resurface in a project that has none.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_audio_track();
    let states = serde_json::json!(std::collections::BTreeMap::<u32, f32>::from([
        (track * 4, 0.7)
    ]));
    let result = core.take_mix_snapshot_with_plugins_and_routing_json(
        "STALE",
        &states.to_string(),
        "[]",
        &core.audio_routes_json(),
    );
    assert!(serde_json::from_str::<serde_json::Value>(&result)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false), "{result}");
    assert!(core.mix_snapshot_names_json().contains("STALE"));

    // Save a project WITHOUT snapshots (drop the store first), reload it,
    // and check the rack is empty.
    let path = std::env::temp_dir().join(format!(
        "hirari-snapshot-clear-{}-{}.hirari",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
    ));
    let path_text = path.to_string_lossy().into_owned();
    core.clear_mix_snapshots();
    assert!(core.save_project(&path_text));
    let fresh = crate::HirariCore::new().expect("core b");
    assert!(fresh.apply_audio_config(48_000, 1_024));
    let other = fresh.add_audio_track();
    let states = serde_json::json!(std::collections::BTreeMap::<u32, f32>::from([
        (other * 4, 0.6)
    ]));
    let result = fresh.take_mix_snapshot_with_plugins_and_routing_json(
        "KEEPER", &states.to_string(), "[]", &fresh.audio_routes_json(),
    );
    assert!(serde_json::from_str::<serde_json::Value>(&result)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false), "{result}");
    assert!(fresh.load_project(&path_text));
    let _ = std::fs::remove_file(&path);
    let names = fresh.mix_snapshot_names_json();
    assert!(
        !names.contains("STALE") && !names.contains("KEEPER"),
        "a document without snapshots must clear the rack: {names}"
    );
}

#[test]
fn corrupt_mixer_snapshots_fail_closed_before_hydration() {
    // A hand-edited or corrupted document must be rejected before any
    // native state is touched; a snapshot with a NaN gain would otherwise
    // be applied to the desk by recall.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let track = core.add_audio_track();
    let states = serde_json::json!(std::collections::BTreeMap::<u32, f32>::from([
        (track * 4, 0.7)
    ]));
    let result = core.take_mix_snapshot_with_plugins_and_routing_json(
        "BASE", &states.to_string(), "[]", &core.audio_routes_json(),
    );
    assert!(serde_json::from_str::<serde_json::Value>(&result)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false), "{result}");
    let path = std::env::temp_dir().join(format!(
        "hirari-snapshot-corrupt-{}-{}.hirari",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
    ));
    let path_text = path.to_string_lossy().into_owned();
    assert!(core.save_project(&path_text));
    let raw = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);

    for (label, replace) in [
        ("nan-gain", vec![("0.7", "NaN")]),
        ("empty-name", vec![("\"BASE\"", "\"\"")]),
        ("bad-routing", vec![("\"[]\"", "not-json")]),
        ("huge-value", vec![("0.7", "4.2")]),
    ] {
        let mut raw = raw.clone();
        for (needle, replacement) in &replace {
            // Replace the FIRST occurrence only (values may repeat in the
            // document elsewhere); the snapshot name and routing JSON are
            // unique enough.
            raw = raw.replacen(needle, replacement, 1);
        }
        let path = std::env::temp_dir().join(format!(
            "hirari-snapshot-corrupt-{label}-{}-{}.hirari",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
        ));
        std::fs::write(&path, &raw).unwrap();
        let fresh = crate::HirariCore::new().expect("core");
        assert!(fresh.apply_audio_config(48_000, 1_024));
        let layout_before = fresh.get_project_layout_json();
        assert!(
            !fresh.load_project(path.to_string_lossy().as_ref()),
            "{label}: corrupted snapshot must be rejected"
        );
        assert_eq!(
            fresh.get_project_layout_json(),
            layout_before,
            "{label}: rejected load must not mutate the graph"
        );
        let _ = std::fs::remove_file(&path);
    }
}

// Project hydration drives the same edit hosts the UI uses, and those hosts
// record reversible entries. Opening a document must not leave the load in the
// history: the user would be able to undo a plugin insert or a track rename
// that the freshly loaded document already describes. The silent insert path
// also has to restore the same chain the interactive path would have built.
#[test]
fn project_hydration_stays_out_of_the_undo_history() {
    let fixture = CoreProjectLoadFixture::new("load-undo-clean");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "Hydrated Audio"));
    assert!(fixture.core.add_plugin(audio, 1));
    assert!(fixture.core.set_plugin_bypass(audio, 0, true));
    let document = fixture.document();
    document.save_atomic(&fixture.path).unwrap();
    let depth_before = fixture.core.undo_depth();
    assert!(depth_before > 0, "precondition: edits before the load are recorded");

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project must hydrate");

    assert_eq!(
        fixture.core.undo_depth(),
        0,
        "hydration must not record undo entries"
    );
    assert_eq!(fixture.core.redo_depth(), 0);

    let loaded = fixture.document();
    let track = loaded
        .tracks
        .iter()
        .find(|track| track.name == "Hydrated Audio")
        .expect("the renamed track must survive the load");
    assert_eq!(track.plugin_types, vec![1], "silent insert kept the slot order");
    assert_eq!(
        track.plugin_bypasses,
        vec![true],
        "the silent insert must still restore the bypass flag"
    );
}

// The document format carries explicit curve shapes (step, Bézier), and the
// loader has to bake them onto the native lane. That lane only accepts
// integer, strictly increasing sample times, so the bake must not emit a
// fractional or duplicated timestamp: one bad point rejects the whole lane and
// fails the entire project load.
#[test]
fn a_step_shaped_automation_curve_survives_a_project_reload() {
    use crate::project_contracts::{AutomationPointContract, Curve, Shape};
    let fixture = CoreProjectLoadFixture::new("step-curve");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the new track must be in the document");
    track.volume_automation = vec![
        AutomationPointContract {
            time: 0.0,
            value: 0.0,
            curve: Curve::Shaped(Shape::Step),
        },
        AutomationPointContract {
            time: 4_800.0,
            value: 1.0,
            curve: Curve::default(),
        },
    ];
    document.save_atomic(&fixture.path).unwrap();

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a project with a step automation curve must hydrate");

    let loaded = fixture.document();
    let track = loaded
        .tracks
        .iter()
        .find(|track| track.id == audio || !track.volume_automation.is_empty())
        .expect("the automation track must survive");
    assert!(
        !track.volume_automation.is_empty(),
        "the step lane must still be there after the reload"
    );
    assert_eq!(track.volume_automation[0].time, 0.0);
    assert_eq!(track.volume_automation[0].value, 0.0);
}

// Pan automation left of centre is ordinary project data. The store used to
// accept only 0..=1 for every lane, so a document holding a pan curve at -1.0
// saved cleanly and then failed the whole load.
#[test]
fn pan_automation_left_of_centre_survives_a_project_reload() {
    use crate::project_contracts::AutomationPointContract;
    let fixture = CoreProjectLoadFixture::new("pan-curve");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the new track must be in the document");
    track.pan_automation = vec![
        AutomationPointContract {
            time: 0.0,
            value: -1.0,
            curve: Default::default(),
        },
        AutomationPointContract {
            time: 9_600.0,
            value: 1.0,
            curve: Default::default(),
        },
    ];
    document.save_atomic(&fixture.path).unwrap();

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a project with a hard-left pan curve must hydrate");

    let loaded = fixture.document();
    let track = loaded
        .tracks
        .iter()
        .find(|track| !track.pan_automation.is_empty())
        .expect("the pan lane must survive the load");
    assert_eq!(track.pan_automation[0].value, -1.0);
    assert_eq!(track.pan_automation[1].value, 1.0);
}

// A track name longer than the name store accepts must be refused when the
// document is written. Accepting it produced a file that saved cleanly and then
// failed to open, because the loader cannot fit the name into the store.
#[test]
fn a_track_name_longer_than_the_name_store_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("long-name");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the new track must be in the document");
    track.name = "x".repeat(crate::track_name_store::MAX_TRACK_NAME_BYTES + 1);

    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an over-long track name must be refused at save time");
    assert!(
        error.to_string().contains("name"),
        "the refusal must name the field: {error}"
    );
    assert!(
        !std::path::Path::new(&fixture.path).exists(),
        "a refused document must not be written"
    );
}

// A document that loads and is saved again must produce the same bytes. Any
// field the loader defaults, rewrites, or drops is data the user only loses on
// their *next* save, so the round trip is asserted directly instead of being
// inferred from individual fields. This is the cheapest guard against the whole
// class of "saves fine, opens different" defects.
#[test]
fn a_loaded_document_saves_back_byte_for_byte() {
    use crate::project_contracts::MarkerContract;
    let fixture = CoreProjectLoadFixture::new("save-idempotent");
    let audio = fixture.core.add_audio_track();
    let midi = fixture.core.add_midi_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);

    let mut document = fixture.document();
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the new track must be in the document");
    // Non-ASCII and a space exercise the UTF-8 path the layout writer takes.
    track.name = "Lead Vox ✨".to_string();
    track.volume = 0.62;
    track.pan = -0.35;
    document.markers = vec![MarkerContract {
        id: u32::MAX,
        label: "Verse".to_string(),
        beat: 4.0,
        color: "#ff8800".to_string(),
        end_beat: None,
    }];
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).expect("the first save must write a file");

    let loaded = crate::project::ProjectDocument::load(&fixture.path)
        .expect("the document just written must load");
    let second_path = fixture.directory.join("resaved.hirari").to_string_lossy().into_owned();
    loaded.save_atomic(&second_path).unwrap();
    let second = std::fs::read(&second_path).expect("the second save must write a file");

    assert_eq!(
        String::from_utf8_lossy(&second),
        String::from_utf8_lossy(&first),
        "loading and saving again changed the document"
    );
}
