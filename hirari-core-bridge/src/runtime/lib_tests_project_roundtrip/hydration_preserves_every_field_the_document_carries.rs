

// The round trip a user actually performs: edit, save, quit, open, save again.
// That path goes through full hydration, so a field the loader forgets to
// restore into the engine disappears from the next snapshot. Comparing the
// saved bytes after a real `load_project_v2` catches those losses that a pure
// JSON parse/serialize pass cannot see.
#[test]
fn hydration_preserves_every_field_the_document_carries() {
    use crate::project_contracts::{AutomationPointContract, MarkerContract, TempoEventContract};
    let fixture = CoreProjectLoadFixture::new("hydrate-idempotent");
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
    track.name = "Lead Vox ✨".to_string();
    track.volume = 0.62;
    track.pan = -0.35;
    track.volume_automation = vec![
        AutomationPointContract {
            time: 0.0,
            value: 0.25,
            curve: Default::default(),
        },
        AutomationPointContract {
            time: 2_400.0,
            value: 1.5,
            curve: Default::default(),
        },
    ];
    let midi_track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == midi)
        .expect("the MIDI track must be in the document");
    midi_track.name = "Keys".to_string();
    midi_track.muted = true;
    document.markers = vec![MarkerContract {
        id: u32::MAX,
        label: "Verse".to_string(),
        beat: 4.0,
        color: "#ff8800".to_string(),
        end_beat: None,
    }];
    // A tempo map with an explicit opening event, which is the shape any project
    // has after the first tempo edit. A brand-new engine map is empty and
    // hydration seeds one event, so without this the comparison would report
    // that seeding as a change.
    document.tempo_events = vec![
        TempoEventContract {
            beat: 0.0,
            bpm: 120.0,
            ramp: false,
        },
        TempoEventContract {
            beat: 8.0,
            bpm: 140.0,
            ramp: false,
        },
    ];
    // Control-plane state that lives in its own store on the engine side, so a
    // hydration that forgets to restore it would still look correct in the
    // audio path.
    document.master_gain = 0.75;
    document.metronome_enabled = true;
    document.cycle_enabled = true;
    document.cycle_start_sample = 4_800;
    document.cycle_end_sample = 96_000;
    document.vca_groups = vec![crate::project_contracts::VcaGroupContract {
        id: 9,
        gain: 1.25,
        track_ids: vec![audio],
    }];
    document.arranger_sections = vec![crate::project_contracts::ArrangerSectionContract {
        id: 5,
        name: "Intro".to_string(),
        start_sample: 0,
        end_sample: 19_200,
    }];
    document.track_stacks = vec![crate::project_contracts::TrackStackContract {
        id: 3,
        name: "Rhythm".to_string(),
        member_track_ids: vec![audio, midi],
        master_gain: 1.0,
        collapsed: false,
        muted: false,
        solo: false,
    }];
    // Persisted explicitly because an empty list means "legacy document" and
    // hydration then derives the values from the post-stack faders.
    document.track_stack_base_volumes =
        vec![
            crate::project_contracts::TrackStackBaseVolumeContract {
                track_id: audio,
                base_volume: 0.62,
            },
            crate::project_contracts::TrackStackBaseVolumeContract {
                track_id: midi,
                base_volume: 1.0,
            },
        ];
    // Save the way the application does: the snapshot is finalized against the
    // file it replaces, which is what keeps the project identity stable.
    crate::HirariCore::finalize_project_document_snapshot_v2(&fixture.path, &mut document)
        .expect("finalizing against a missing file must be a no-op");
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).expect("the first save must write a file");

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project just written must hydrate");
    let mut resaved = fixture.document();
    crate::HirariCore::finalize_project_document_snapshot_v2(&fixture.path, &mut resaved)
        .expect("finalizing against the existing file must succeed");
    // Overwrite the same path, exactly like File > Save after opening a project.
    resaved.save_atomic(&fixture.path).unwrap();
    let second = std::fs::read(&fixture.path).expect("the second save must write a file");

    // `render_targets[].offline_generation` is the engine's live block
    // generation, not project content: it advances whenever the audio graph is
    // reconfigured, including on every open. Strip that one counter and compare
    // everything else, so a real change to routing still fails this test.
    let stripped = |bytes: &[u8]| {
        let mut document: serde_json::Value =
            serde_json::from_slice(bytes).expect("a saved document must be JSON");
        if let Some(targets) = document
            .get_mut("render_targets")
            .and_then(|value| value.as_array_mut())
        {
            for target in targets {
                if let Some(object) = target.as_object_mut() {
                    object.remove("offline_generation");
                }
            }
        }
        document
    };
    let first_json = stripped(&first);
    let second_json = stripped(&second);
    let first_object = first_json.as_object().expect("a document is a JSON object");
    let second_object = second_json.as_object().expect("a document is a JSON object");
    let mut changed: Vec<&str> = first_object
        .keys()
        .filter(|key| first_object[*key] != second_object[*key])
        .map(String::as_str)
        .collect();
    changed.sort_unstable();
    assert!(
        changed.is_empty(),
        "opening and saving again changed {changed:?}"
    );
    // The identity and the tempo map specifically must survive, because losing
    // either one silently breaks history links or the tempo the user hears.
    assert_eq!(first_object["project_id"], second_object["project_id"]);
    assert_eq!(first_object["tempo_events"], second_object["tempo_events"]);
}

// Expression-map IDs go up to 255 (see the packed map admission in
// `expression_map_validation.rs`), and the note contract stores them as u8.
// The packed-note codec used by hydration used to accept only 0..=127, so a
// note using a legitimate high articulation ID saved cleanly and then failed
// the entire project load.
#[test]
fn an_expression_map_articulation_above_127_survives_a_project_reload() {
    use crate::project_contracts::MidiNoteContract;
    let fixture = CoreProjectLoadFixture::new("articulation-200");
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    let mut document = fixture.document();
    document.midi_notes.push(MidiNoteContract {
        track_id: midi,
        region_id: 0,
        pitch: 60,
        midi_channel: 0,
        articulation: 200,
        velocity: 100,
        start_sample: 0,
        length_samples: 4_800,
        lyric: String::new(),
        phoneme: String::new(),
        pitch_curve_cents: Vec::new(),
        vibrato_depth_cents: 0,
        vibrato_rate_millihz: 5_000,
        portamento_samples: 0,
        probability: 100,
        repeat_count: 1,
        take_id: 0,
        voice: 0,
        grace: false,
        stem_up: None,
        fermata: false,
        volta: 0,
        slur_start: false,
        slur_end: false,
        hairpin: 0,
        breath: false,
        ottava: 0,
        ornament: 0,
        arpeggio: false,
        tremolo: 0,
        gliss_start: false,
        gliss_end: false,
        cue: false,
        harmonic: false,
        fingering: 0,
        let_ring: false,
        slash_head: false,
        string_number: 0,
        parenthesized: false,
        note_expression: Vec::new(),
    
        muted: false,});
    document.save_atomic(&fixture.path).unwrap();

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a note with an expression-map articulation ID above 127 must load");
    let loaded = fixture.document();
    assert_eq!(loaded.midi_notes.len(), 1, "the note must survive hydration");
    assert_eq!(loaded.midi_notes[0].articulation, 200);
}

// `CompingOrchestrator::set_segments` silently refuses a segment that is not
// inside its take, and the loader ignores that refusal: the document used to
// save and then reopen with the entire comp lost. Admission has to apply the
// runtime's bounds rule instead.
#[test]
fn a_comp_segment_outside_its_take_is_refused_before_the_write() {
    use crate::project_contracts::{CompSegmentContract, CompTakeContract};
    let fixture = CoreProjectLoadFixture::new("comp-outside-take");
    let mut document = fixture.document();
    document.comp_takes.push(CompTakeContract {
        id: 1,
        name: "Take 1".to_string(),
        start_sample: 0,
        end_sample: 1_000,
        regions: Vec::new(),
        lane: false,
    });
    document.comp_segments.push(CompSegmentContract {
        take_id: 1,
        start_sample: 2_000,
        length_samples: 100,
        crossfade_samples: 0,
    });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a segment outside its take must be refused");
    assert!(
        error.to_string().contains("take"),
        "the refusal must name the take: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// `CompingOrchestrator::set_segments` sorts by `start_sample` on hydration, so
// a saved table in a different order would be rewritten on the next save.
#[test]
fn out_of_order_comp_segments_are_refused_before_the_write() {
    use crate::project_contracts::{CompSegmentContract, CompTakeContract};
    let fixture = CoreProjectLoadFixture::new("comp-order");
    let mut document = fixture.document();
    document.comp_takes.push(CompTakeContract {
        id: 1,
        name: "Take 1".to_string(),
        start_sample: 0,
        end_sample: 1_000,
        regions: Vec::new(),
        lane: false,
    });
    document.comp_segments = vec![
        CompSegmentContract {
            take_id: 1,
            start_sample: 500,
            length_samples: 100,
            crossfade_samples: 0,
        },
        CompSegmentContract {
            take_id: 1,
            start_sample: 100,
            length_samples: 100,
            crossfade_samples: 0,
        },
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a table the native setter would sort must be refused");
    assert!(
        error.to_string().contains("comp segment"),
        "the refusal must name the comp segment order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Hydration rejects an overlapping section snapshot and rolls back the whole
// project, so this must be refused while the caller can still fix it.
#[test]
fn overlapping_arranger_sections_are_refused_before_the_write() {
    use crate::project_contracts::ArrangerSectionContract;
    let fixture = CoreProjectLoadFixture::new("section-overlap");
    let mut document = fixture.document();
    document.arranger_sections = vec![
        ArrangerSectionContract {
            id: 1,
            name: "A".to_string(),
            start_sample: 0,
            end_sample: 1_000,
        },
        ArrangerSectionContract {
            id: 2,
            name: "B".to_string(),
            start_sample: 500,
            end_sample: 1_500,
        },
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("overlapping sections must be refused");
    assert!(
        error.to_string().contains("overlap"),
        "the refusal must name the overlap: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// A stack with no members is rejected by `restore_track_stacks_json`; the
// document used to accept it and then fail to open.
#[test]
fn an_empty_track_stack_is_refused_before_the_write() {
    use crate::project_contracts::TrackStackContract;
    let fixture = CoreProjectLoadFixture::new("empty-stack");
    let mut document = fixture.document();
    document.track_stacks.push(TrackStackContract {
        id: 1,
        name: "Empty".to_string(),
        member_track_ids: Vec::new(),
        master_gain: 1.0,
        collapsed: false,
        muted: false,
        solo: false,
    });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an empty track stack must be refused");
    assert!(
        error.to_string().contains("stack"),
        "the refusal must name the stack: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Hydration recreates native tracks in document order and then sorts each
// stack's member IDs, so a list with a different order would be rewritten on
// the next save.
#[test]
fn out_of_order_track_stack_members_are_refused_before_the_write() {
    use crate::project_contracts::TrackStackContract;
    let fixture = CoreProjectLoadFixture::new("stack-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    let mut document = fixture.document();
    assert_eq!(
        document.tracks.iter().map(|track| track.id).collect::<Vec<_>>(),
        vec![first, second],
        "the fixture must create tracks in document order"
    );
    document.track_stacks.push(TrackStackContract {
        id: 1,
        name: "Out of order".to_string(),
        member_track_ids: vec![second, first],
        master_gain: 1.0,
        collapsed: false,
        muted: false,
        solo: false,
    });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a member list the loader would sort must be refused");
    assert!(
        error.to_string().contains("track stack"),
        "the refusal must name the stack order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Canonical saves emit baselines in native track order; a reversed list would
// be rewritten by the next save.
#[test]
fn out_of_order_track_stack_base_volumes_are_refused_before_the_write() {
    use crate::project_contracts::{TrackStackBaseVolumeContract, TrackStackContract};
    let fixture = CoreProjectLoadFixture::new("stack-base-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    let mut document = fixture.document();
    document.track_stacks.push(TrackStackContract {
        id: 1,
        name: "Stack".to_string(),
        member_track_ids: vec![first, second],
        master_gain: 1.0,
        collapsed: false,
        muted: false,
        solo: false,
    });
    document.track_stack_base_volumes = vec![
        TrackStackBaseVolumeContract {
            track_id: second,
            base_volume: 0.8,
        },
        TrackStackBaseVolumeContract {
            track_id: first,
            base_volume: 0.8,
        },
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("baseline order the save would rewrite must be refused");
    assert!(
        error.to_string().contains("base volumes"),
        "the refusal must name the baseline order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Hydration remaps Aux IDs through the document track order and then sorts
// them, so a reversed list would be rewritten on the next save.
#[test]
fn out_of_order_aux_track_ids_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("aux-order");
    let first_bus = fixture.core.add_bus_track();
    let second_bus = fixture.core.add_bus_track();
    assert_ne!(first_bus, 0);
    assert_ne!(second_bus, 0);
    let mut document = fixture.document();
    assert_eq!(
        document.tracks.iter().map(|track| track.id).collect::<Vec<_>>(),
        vec![first_bus, second_bus],
        "the fixture must create buses in document order"
    );
    document.aux_track_ids = vec![second_bus, first_bus];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a list the loader would sort must be refused");
    assert!(
        error.to_string().contains("Aux track IDs"),
        "the refusal must name the Aux order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// `add_take` silently refuses a name that duplicates another take when trimmed
// and compared case-insensitively. The loader ignores that refusal too, so the
// second take disappeared from the comp after a reload.
#[test]
fn duplicate_comp_take_names_are_refused_before_the_write() {
    use crate::project_contracts::CompTakeContract;
    let fixture = CoreProjectLoadFixture::new("comp-duplicate-take");
    let mut document = fixture.document();
    for (id, name) in [(1, "Verse"), (2, " VERSE ")] {
        document.comp_takes.push(CompTakeContract {
            id,
            name: name.to_string(),
            start_sample: 0,
            end_sample: 4_800,
            regions: Vec::new(),
            lane: false,
        });
    }
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("duplicate comp take names must be refused");
    assert!(
        error.to_string().contains("take"),
        "the refusal must name the take: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Sandboxed inserts during hydration use the same silent path as built-ins:
// no history entry, no structural publish per instance. `builtin://` URIs are
// worker-backed nodes that need no third-party fixture, so two different URIs
// let this run in CI while exercising the real sandbox worker.
#[test]
fn a_project_with_two_sandboxed_plugins_hydrates_both_with_one_structural_sync() {
    let fixture = CoreProjectLoadFixture::new("sandbox-hydrate");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the new track must be in the document");
    let schema = crate::project::PLUGIN_STATE_SCHEMA_VERSION;
    track.plugin_types = vec![u32::MAX, u32::MAX];
    track.plugin_bypasses = vec![false, false];
    track.plugin_parameter_values = vec![Vec::new(), Vec::new()];
    track.plugin_states = vec![Vec::new(), Vec::new()];
    track.plugin_gui_states = vec![Vec::new(), Vec::new()];
    track.plugin_state_versions = vec![schema, schema];
    let paths = [
        "builtin://passthrough".to_string(),
        "builtin://passthrough-two".to_string(),
    ];
    track.sandbox_plugin_paths = paths.to_vec();
    track.sandbox_plugin_states = vec![Vec::new(), Vec::new()];
    track.sandbox_plugin_state_versions = vec![schema, schema];
    // The hand-built document must carry the same derived instance table a
    // canonical save would write for those two live sandbox slots.
    document.plugin_instances = paths
        .iter()
        .enumerate()
        .map(|(slot, path)| {
            let plugin_id = std::path::Path::new(path)
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("external-plugin")
                .to_owned();
            crate::project_contracts::PluginInstanceContract {
                instance_id: format!("track:{audio}:slot:{slot}"),
                track_id: audio,
                slot_index: slot as u32,
                format: crate::project_contracts::PluginFormat::BuiltIn,
                bundle_path: path.clone(),
                plugin_id,
                bus_layout: Vec::new(),
                output_buses: Vec::new(),
                component_ids: Vec::new(),
                input_channels: 0,
                output_channels: 2,
                sidechain_channels: 0,
                parameter_ids: Vec::new(),
                parameter_values: Vec::new(),
                latency_samples: 0,
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: false,
                bypassed: false,
                offline: false,
                quarantined: false,
                binary_hash: String::new(),
                capability: "sandbox".to_owned(),
                vendor: None,
                plugin_version: String::new(),
                architecture: std::env::consts::ARCH.to_owned(),
                state_schema_version: schema,
                state_generation: 0,
                kind: None,
            }
        })
        .collect();
    document.save_atomic(&fixture.path).unwrap();

    let drain_syncs = || {
        let state = crate::log_buffer::hirari_log_buffer_default_state();
        let mut count = 0usize;
        loop {
            let mut entry = crate::log_buffer::LogEntry::default();
            if !unsafe { crate::log_buffer::hirari_log_buffer_pop(state, &mut entry) } {
                break;
            }
            let length = entry
                .message
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(entry.message.len());
            let text = String::from_utf8_lossy(&entry.message[..length]);
            if text.contains("Structural Sync") {
                count += 1;
            }
        }
        count
    };
    let _ = drain_syncs();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a project with two sandboxed worker nodes must hydrate");
    let syncs = drain_syncs();
    // The interactive insert published once per plugin (six walks for this
    // two-plugin document); the silent path publishes only the loader's own
    // walks (four). A regression back to the interactive path fails here.
    assert!(
        syncs <= 4,
        "sandbox hydration published {syncs} structural rebuilds"
    );

    let engine = fixture.core.engine_opt().expect("engine must exist");
    let host = crate::audio_engine_delegate_ext::host(engine);
    let session = crate::track_session::TrackSession::open(host, audio)
        .expect("the hydrated track must resolve");
    let chain = session.chain() as *const std::ffi::c_void;
    let count = unsafe { crate::effect_chain_host::hirari_effect_chain_count(chain) };
    assert_eq!(count, 2, "both sandbox nodes must survive hydration");
    for index in 0..count {
        let kind = unsafe {
            crate::effect_chain_host::hirari_effect_chain_node_kind(chain, index)
        };
        assert_eq!(kind, u32::MAX, "slot {index} must hold a sandbox node");
    }
}

// Control Room Cue buses are resolved to native Bus/Aux ids during hydration;
// a cue pointing at a normal track used to save and then abort the whole load.
#[test]
fn a_control_room_cue_on_a_normal_track_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("cue-non-bus");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let control_room = document
        .control_room
        .as_mut()
        .expect("a new document carries control room state");
    control_room.cues.push(crate::control_room::ControlRoomCueState {
        id: 1,
        gain: 1.0,
        enabled: true,
        bus_track_id: Some(audio),
        output_channel: None,
        click_enabled: false,
    });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a cue bus on a normal track must be refused");
    assert!(
        error.to_string().contains("bus"),
        "the refusal must name the bus: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The routing engine removes a route when its enabled flag clears, so a
// zero-gain route has no native representation. Hydration restores persisted
// routes as enabled and used to fail the whole project instead.
#[test]
fn a_zero_gain_audio_route_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("route-zero-gain");
    let source = fixture.core.add_audio_track();
    let destination = fixture.core.add_audio_track();
    assert_ne!(source, 0);
    assert_ne!(destination, 0);
    let mut document = fixture.document();
    document.audio_routes.push(crate::project_contracts::AudioRouteContract {
        source_id: source,
        destination_id: destination,
        gain: 0.0,
        send: false,
        pre_fader: false,
        source_bus_index: 0,
        source_plugin_index: 0,
    });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a zero-gain route must be refused");
    assert!(
        error.to_string().contains("route"),
        "the refusal must name the route: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Hydration parses every persisted mapping target as `track:N:slot:M` (or a
// bounded `macro:N`). A target that names no real plugin used to save and then
// abort the load.
#[test]
fn a_macro_mapping_to_an_unknown_plugin_instance_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("macro-bad-target");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.add_plugin(audio, 1));
    let mut document = fixture.document();
    assert_eq!(document.plugin_instances.len(), 1);
    document
        .macro_mappings
        .push(crate::project_contracts::MacroMappingContract {
            mapping_id: "bad-target".into(),
            macro_index: 0,
            target_instance_id: "not-a-plugin".into(),
            target_parameter_id: "0".into(),
            min: 0.0,
            max: 1.0,
            curve: 0.0,
            invert: false,
        });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a macro target that names no plugin must be refused");
    assert!(
        error.to_string().contains("unknown plugin"),
        "the refusal must name the unknown plugin: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Macro fan-out parses the target parameter as u32 and silently skips the
// edge otherwise. The saved document must not carry a dead parameter name.
#[test]
fn a_macro_mapping_with_a_non_numeric_parameter_id_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("macro-bad-parameter");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.add_plugin(audio, 1));
    let mut document = fixture.document();
    document
        .macro_mappings
        .push(crate::project_contracts::MacroMappingContract {
            mapping_id: "bad-parameter".into(),
            macro_index: 1,
            target_instance_id: format!("track:{audio}:slot:0"),
            target_parameter_id: "gain".into(),
            min: 0.0,
            max: 1.0,
            curve: 0.0,
            invert: false,
        });
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a non-numeric plugin parameter must be refused");
    assert!(
        error.to_string().contains("unrepresentable target"),
        "the refusal must name the target: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}
