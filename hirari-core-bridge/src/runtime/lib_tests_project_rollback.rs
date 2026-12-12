// A failed hydration must restore the complete editable session, not merely the
// native track graph. This regression fails late, after candidate MIDI and
// history publication, so every Core-owned mirror is exercised as well.

#[derive(Debug, PartialEq)]
struct ProjectRollbackSnapshot {
    document: crate::project::ProjectDocument,
    layout: serde_json::Value,
    native_midi: Vec<u64>,
    midi_notes_json: String,
    midi_rates: std::collections::HashMap<(u32, u32, u8, u64), u16>,
    pending_midi_transaction: Option<(
        u32,
        Vec<crate::project_contracts::MidiNoteContract>,
        std::collections::HashMap<(u32, u32, u8, u64), u16>,
    )>,
    midi_lyric_history: Vec<crate::MidiLyricHistoryEntry>,
    comping_history_len: usize,
    comping_redo_history_len: usize,
    chord_history_len: usize,
    chord_redo_history_len: usize,
    track_stack_baselines: std::collections::HashMap<u32, f32>,
    midi_pickup_acquired: std::collections::HashSet<String>,
    control_room_json: String,
    native_active_cue: u32,
    native_active_cue_bus: u32,
    sample_rate: u32,
    block_size: u32,
    playhead: u64,
    playing: bool,
    undo_depth: u32,
    redo_depth: u32,
    undo_transaction_active: bool,
    tonal: (i32, crate::tonal_sync::ScaleTypeRust, u32),
    macro_values: [f32; crate::macro_mapping::MAX_MACROS],
    vca_json: String,
}

fn rollback_snapshot(fixture: &CoreProjectLoadFixture) -> ProjectRollbackSnapshot {
    let core = &fixture.core;
    let engine = core.engine_opt().expect("engine must exist");
    let mut document = fixture.document();
    // Snapshot construction creates a fresh identity when no project has been
    // saved yet. Render generations are derived from the current audio device,
    // not editable project content, so neither belongs in the equality fence.
    document.project_id = "rollback-project".to_owned();
    document.render_targets.clear();
    let tonal = core.tonal.lock().unwrap();
    let macro_values = unsafe {
        crate::macro_mapping::hirari_macro_control_snapshot(
            engine.get_core().macro_control_state() as *const std::ffi::c_void,
        )
    }
    .expect("native Macro snapshot must succeed");
    ProjectRollbackSnapshot {
        document,
        layout: fixture.layout(),
        native_midi: core.midi_notes_snapshot(),
        midi_notes_json: core.midi_notes_json(),
        midi_rates: core.midi_vibrato_rates.lock().unwrap().clone(),
        pending_midi_transaction: core.midi_note_transaction_before.lock().unwrap().clone(),
        midi_lyric_history: core.midi_lyric_history.lock().unwrap().clone(),
        comping_history_len: core.comping_history.lock().unwrap().len(),
        comping_redo_history_len: core.comping_redo_history.lock().unwrap().len(),
        chord_history_len: core.chord_history.lock().unwrap().len(),
        chord_redo_history_len: core.chord_redo_history.lock().unwrap().len(),
        track_stack_baselines: core.track_stack_base_volumes.lock().unwrap().clone(),
        midi_pickup_acquired: core.midi_pickup_acquired.lock().unwrap().clone(),
        control_room_json: core.control_room_json(),
        native_active_cue: unsafe {
            crate::control_room_runtime::hirari_control_room_active_cue_id(
                core.control_room_state as *const std::ffi::c_void,
            )
        },
        native_active_cue_bus: unsafe {
            crate::control_room_runtime::hirari_control_room_active_cue_bus(
                core.control_room_state as *const std::ffi::c_void,
            )
        },
        sample_rate: core.get_sample_rate().round() as u32,
        block_size: crate::engine_config::block_frames(engine),
        playhead: core.get_playhead(),
        playing: core.is_playing(),
        undo_depth: core.undo_depth(),
        redo_depth: core.redo_depth(),
        undo_transaction_active: unsafe {
            crate::undo_transaction::hirari_undo_manager_transaction_active(
                core.undo_state as *const std::ffi::c_void,
            )
        },
        tonal: (tonal.root_note, tonal.scale_type, tonal.version),
        macro_values,
        vca_json: core.get_vca_snapshot_json(),
    }
}

#[test]
fn late_project_load_failure_restores_the_complete_editable_session() {
    let fixture = CoreProjectLoadFixture::new("complete-rollback");
    let core = &fixture.core;
    assert!(core.apply_audio_config(48_000, 128));
    let audio = core.add_audio_track();
    let midi = core.add_midi_track();
    let aux = core.add_aux_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);
    assert_ne!(aux, 0);
    assert!(core.set_track_name(audio, "Rollback Audio"));
    assert!(core.set_track_name(midi, "Rollback MIDI"));
    assert!(core.set_track_name(aux, "Rollback Aux"));
    assert!(core.set_track_audio_input_assignment(
        audio,
        Some("rollback-interface-uid"),
        Some("Rollback Interface"),
        &[0, 2],
    ));
    assert!(core.add_plugin(audio, 1));

    let wav = fixture.directory.join("rollback-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(core.add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region = fixture.region_id(audio);
    assert!(core.set_volume(audio, 0.8));
    assert!(core.upsert_track_stack(730, "Rollback Stack", &[audio], 0.5, false));
    assert!(core.register_comp_take_with_regions(
        731,
        "Rollback Take",
        0,
        4_800,
        vec![crate::comping::TakeRegion {
            track_id: audio,
            region_id: region,
        }],
    ));
    assert!(core.set_comp_segments(&[(731, 0, 4_800, 0)]));
    assert!(core.add_vca_group(732, 0.75));
    assert!(core.assign_track_to_vca(midi, 732));

    let mut note = midi_contract(midi, 60, 0, "base lyric");
    note.vibrato_rate_millihz = 6_500;
    assert!(core.replace_midi_note_contracts(vec![note], false));
    assert!(core.set_midi_note_vibrato_rate_without_undo(
        midi, 60, 0, 6_500
    ));
    assert!(core.set_midi_note_lyric(midi, 60, 100, 0, 480, "committed lyric"));
    assert!(core.set_step_sequencer_patterns_json(
        &serde_json::to_string(&vec![crate::project::StepSequencerPatternContract {
            track_id: midi,
            region_id: 0,
            lane_pitches: [36, 38, 42, 46, 40, 45],
            resolution: 32,
            feel: 1,
            lane_steps: [128; 6],
        }])
        .unwrap()
    ));

    let plugin_target = format!("track:{audio}:slot:0");
    core.add_macro_mapping(crate::project_contracts::MacroMappingContract {
        mapping_id: "rollback-macro".into(),
        macro_index: 9,
        target_instance_id: plugin_target,
        target_parameter_id: "0".into(),
        min: 0.2,
        max: 0.8,
        curve: 0.0,
        invert: false,
    })
    .unwrap();
    core.set_macro_value(9, 0.625);
    core.set_macro_value(127, 0.375);
    core.add_midi_learn_mapping(crate::project_contracts::MidiLearnMappingContract {
        mapping_id: "rollback-core-pickup".into(),
        device_id: "rollback-controller".into(),
        channel: 0,
        controller: 30,
        target_instance_id: "macro:11".into(),
        target_parameter_id: "value".into(),
        min: 0.0,
        max: 1.0,
        curve: 0.0,
        pickup: true,
        macro_group: None,
    })
    .unwrap();

    // Acquire both pickup layers, then move away from the pickup point. A
    // restored latch must accept the next distant value immediately.
    core.set_macro_value(11, 0.25);
    core.handle_midi_cc_from_device("rollback-controller", 0, 30, 32);
    assert!(
        core.midi_pickup_acquired
            .lock()
            .unwrap()
            .contains("rollback-core-pickup")
    );
    core.set_macro_value(11, 0.6);
    let engine = core.engine_opt().unwrap();
    assert!(engine.bind_midi_cc_to_macro(0, 31, 10, 0.0, 1.0, 0.0, true));
    core.set_macro_value(10, 0.5);
    engine.handle_midi_cc(0, 31, 64);
    assert!((fixture.macro_value(10) - 64.0 / 127.0).abs() < 0.0001);
    core.set_macro_value(10, 0.78);

    assert!(core.add_control_room_speaker("Rollback Monitor", 0.85));
    assert!(core.select_control_room_speaker(1));
    assert!(core.upsert_control_room_cue(733, 0.8, true));
    assert!(core.set_control_room_cue_bus_track(733, Some(aux)));
    assert!(core.set_control_room_cue_click_enabled(733, true));
    assert!(core.select_control_room_cue(Some(733)));
    assert!(core.set_control_room_dim_db(-9.0));
    core.set_control_room_dim(true);
    core.set_control_room_talkback(true, 0.4);
    {
        let mut control_room = core.control_room.lock().unwrap();
        control_room.monitor_outputs[0] = "Rollback Studio Main".into();
        control_room.cue_gain_db = -6.0;
        control_room.reference_track = Some(wav.to_string_lossy().into_owned());
        control_room.reference_enabled = true;
    }
    assert!(core.upsert_marker(734, "Rollback Marker", 2.0, "#123456"));
    assert!(core.set_tonal_scale(7, 4));
    assert!(engine.set_project_scale(7, 4));
    assert!(core.add_chord_event(480, 60, vec![0, 4, 7], "Cmaj7"));
    assert!(core.add_chord_event(960, 62, vec![0, 3, 7], "Dm7"));
    assert!(core.set_tempo(121.0));
    assert!(core.set_tempo(122.0));
    assert!(core.set_time_signature_event(2.0, 7, 8));
    let cycle: serde_json::Value =
        serde_json::from_str(&core.set_cycle_range_diagnostic_json(4_800, 9_600, true)).unwrap();
    assert_eq!(cycle["ok"], true);
    assert!(core.set_punch_points(Some(4_800), Some(9_600), true));
    core.set_metronome_enabled(true);
    assert!(core.set_master_gain(0.73));
    // Create the redo branch last: any later committed edit would invalidate it.
    assert!(core.set_tempo(123.0));
    assert!(core.set_tempo(124.0));
    core.undo();
    assert!(core.undo_depth() > 0);
    assert!(core.redo_depth() > 0);
    assert!(!core.comping_history.lock().unwrap().is_empty());
    assert!(!core.chord_history.lock().unwrap().is_empty());

    core.begin_undo_transaction("Edit MIDI Notes");
    assert!(core.set_midi_note_lyric(midi, 60, 100, 0, 480, "unfinished lyric"));
    assert!(core.midi_note_transaction_before.lock().unwrap().is_some());
    assert!(!core.midi_lyric_history.lock().unwrap().is_empty());
    core.set_playhead(1_234);

    let mut candidate = fixture.document();
    candidate.sample_rate = 44_100.0;
    candidate.metadata.bpm = 99.0;
    candidate.master_gain = 0.25;
    candidate.cycle_enabled = false;
    candidate.punch_start_sample = Some(19_200);
    candidate.punch_end_sample = Some(28_800);
    candidate.punch_enabled = false;
    candidate.metronome_enabled = false;
    let candidate_note = candidate.midi_notes.iter_mut().find(|note| note.track_id == midi).unwrap();
    candidate_note.pitch = 64;
    candidate_note.lyric = "candidate project".into();
    candidate_note.vibrato_rate_millihz = 8_000;
    candidate.macro_values[9] = 0.1;
    candidate.macro_values[10] = 0.2;
    candidate.macro_values[11] = 0.3;
    candidate.macro_values[127] = 0.9;
    let candidate_input = candidate
        .audio_input_assignments
        .iter_mut()
        .find(|assignment| assignment.track_id == audio)
        .expect("old audio input assignment must be persisted");
    candidate_input.track_id = midi;
    candidate_input.device_name = Some("Candidate Interface".into());
    candidate_input.channels = vec![5];
    candidate
        .control_room
        .as_mut()
        .expect("old Control Room must be persisted")
        .cues[0]
        .bus_track_id = Some(999_999);
    // Save admission refuses an unknown Cue bus, so write this hand-crafted
    // invalid document directly to keep exercising the loader's late failure
    // and the rollback that follows it.
    let bytes = serde_json::to_vec_pretty(&candidate).expect("candidate must serialize");
    std::fs::write(&fixture.path, bytes).expect("candidate file must be writable");
    let before = rollback_snapshot(&fixture);

    let error = core
        .load_project_v2(&fixture.path)
        .expect_err("unknown Cue bus must fail after candidate MIDI publication");
    let message = error.to_string();
    assert!(
        message.contains("Control Room Cue") && message.contains("non-bus track"),
        "unexpected load error: {error:#}"
    );
    let after = rollback_snapshot(&fixture);
    assert_eq!(after, before, "late load failure must restore every session layer");
    // The snapshot's document equality already covers the punch points;
    // name them behaviorally too (the candidate carried a different pair).
    assert!(core.is_punch_enabled());
    assert_eq!(core.punch_start_sample(), Some(4_800));
    assert_eq!(core.punch_end_sample(), Some(9_600));

    // Verify the native and Core pickup latches behaviorally; their snapshot
    // types intentionally do not expose private mapping internals for equality.
    core.engine_opt().unwrap().handle_midi_cc(0, 31, 0);
    assert!((fixture.macro_value(10) - 0.0).abs() < 0.0001);
    core.handle_midi_cc_from_device("rollback-controller", 0, 30, 0);
    assert!((fixture.macro_value(11) - 0.0).abs() < 0.0001);
    assert!(core.end_undo_transaction());
}

// Round-17 P1-1: aux bindings are cleared and re-registered inside
// `restore_project_elements` with only an in-function handoff, so a
// failure after it returns (finalize) used to restore project A
// natively while the registry kept candidate B's bindings under the
// remapped ids. Cancelling at the finalize progress bump (the last
// unit before finalize's cancelled check) must restore A's registry
// verbatim, and a successful B load must still replace it.
#[test]
fn load_cancelled_at_finalize_restores_outgoing_aux_bindings() {
    let fixture = CoreProjectLoadFixture::new("aux-rollback-finalize");
    let core = &fixture.core;
    let audio = core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("aux-rollback-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(core.add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let path = "builtin://passthrough";
    let bus = |index: u32| crate::project_contracts::PluginOutputBusContract {
        index,
        name: format!("Bus {index}"),
        channels: 2,
        layout: "stereo".to_owned(),
        speaker_arrangement: 3,
        bus_type: if index == 0 { "main" } else { "aux" }.to_owned(),
        flags: 0,
    };
    crate::project_contracts::register_plugin_output_buses(path, vec![bus(0), bus(1)]);
    assert!(core.apply_audio_config(48_000, 1_024));
    assert!(
        core.add_sandboxed_plugin_silent(audio, path),
        "fixture sandbox slot must insert"
    );
    let enabled: serde_json::Value =
        serde_json::from_str(&core.plugin_enable_outputs_diagnostic_json(audio, 0))
            .expect("enable diagnostic parses");
    assert_eq!(
        enabled.get("ok").and_then(serde_json::Value::as_bool),
        Some(true),
        "ENABLE OUTPUTS must succeed: {enabled}"
    );

    let engine_key = core.engine_opt().expect("engine").engine_block_state();
    assert_ne!(engine_key, 0);
    let outgoing = crate::project_contracts::aux_output_bindings_for_engine(engine_key);
    assert_eq!(outgoing.len(), 1, "project A must carry one binding: {outgoing:?}");
    assert_eq!(outgoing[0].source_track_id, audio);
    assert_eq!(outgoing[0].source_bus_index, 1);
    assert_eq!(outgoing[0].gain, 1.0);

    // Candidate B is A with a distinct bus-indexed route (bus 2 at
    // half gain), written directly like the invalid-Cue candidate
    // above so save admission cannot normalize it away.
    assert!(core.save_project(&fixture.path));
    let mut candidate =
        crate::project::ProjectDocument::load(&fixture.path).expect("saved project A loads");
    let route = candidate
        .audio_routes
        .iter_mut()
        .find(|route| route.source_bus_index == 1)
        .expect("project A's bus route must persist");
    route.source_bus_index = 2;
    route.gain = 0.5;
    let candidate_path = fixture.directory.join("candidate-b.hirari");
    std::fs::write(
        &candidate_path,
        serde_json::to_vec_pretty(&candidate).expect("candidate must serialize"),
    )
    .expect("candidate file must be writable");

    // Cancel on the last progress unit before finalize: region/track
    // hydration (including B's aux registrations) has completed, and
    // finalize's entry check is the exit that must roll back.
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let error = core
        .load_project_v2_cancellable_with_progress(
            candidate_path.to_str().unwrap(),
            &cancel,
            &|done, total| {
                if done + 1 == total {
                    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            },
        )
        .expect_err("a load cancelled at finalize must abort");
    assert!(
        error.to_string().contains("cancelled"),
        "the refusal must name the cancellation: {error:#}"
    );

    let restored_key = core.engine_opt().expect("engine").engine_block_state();
    assert_eq!(restored_key, engine_key);
    let restored = crate::project_contracts::aux_output_bindings_for_engine(restored_key);
    assert_eq!(
        restored, outgoing,
        "a finalize-cancelled load must restore project A's aux bindings verbatim"
    );

    // The graph tap still routes A's staged planes for the restored
    // binding's slot.
    {
        use crate::plugin_sandbox_host::chain::{
            copy_staged_aux_plane, current_staged_aux_sequence, publish_staged_aux_planes,
        };
        let binding = &restored[0];
        let before = current_staged_aux_sequence();
        publish_staged_aux_planes(binding.source_track_id, binding.plugin_index, &mut |out| {
            out[0][0][..4].copy_from_slice(&[0.25, 0.5, 0.75, 1.0]);
            out[0][1][..4].copy_from_slice(&[-0.25, -0.5, -0.75, -1.0]);
            1
        });
        let mut left = [0.0f32; 4];
        let mut right = [0.0f32; 4];
        assert!(
            copy_staged_aux_plane(
                binding.source_track_id,
                binding.plugin_index,
                0,
                before,
                &mut left,
                &mut right,
            ),
            "the tap must route project A's staged plane"
        );
        assert_eq!(left, [0.25, 0.5, 0.75, 1.0]);
        assert_eq!(right, [-0.25, -0.5, -0.75, -1.0]);
    }

    // Existing behavior pinned: a successful B load replaces the
    // registry with B's bindings.
    core.load_project_v2(candidate_path.to_str().unwrap())
        .expect("candidate B must load when not cancelled");
    let candidate_key = core.engine_opt().expect("engine").engine_block_state();
    let candidate_bindings =
        crate::project_contracts::aux_output_bindings_for_engine(candidate_key);
    assert_eq!(candidate_bindings.len(), 1, "candidate B bindings: {candidate_bindings:?}");
    assert_eq!(candidate_bindings[0].source_bus_index, 2);
    assert_eq!(candidate_bindings[0].gain, 0.5);
    assert_ne!(candidate_bindings, outgoing);
    let layout_ids: Vec<u32> = fixture
        .layout()
        .as_array()
        .expect("layout array")
        .iter()
        .filter_map(|track| track["id"].as_u64())
        .map(|id| id as u32)
        .collect();
    assert!(
        layout_ids.contains(&candidate_bindings[0].destination_track_id),
        "candidate B's aux destination must exist: {layout_ids:?}"
    );

    crate::project_contracts::register_plugin_output_buses(path, vec![]);
}
