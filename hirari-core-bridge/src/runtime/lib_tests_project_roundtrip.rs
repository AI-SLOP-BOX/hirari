// Core-level project hydration regressions. Native AudioEngine tests cover the
// legacy container path; these exercise the typed document and the Rust-owned
// mirrors that the native snapshot cannot carry.

static CORE_PROJECT_LOAD_SEQUENCE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

struct CoreProjectLoadFixture {
    _guard: std::sync::MutexGuard<'static, ()>,
    core: crate::HirariCore,
    directory: std::path::PathBuf,
    path: String,
}

impl CoreProjectLoadFixture {
    fn new(label: &str) -> Self {
        let _guard = native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline Core must initialize");
        let unique = CORE_PROJECT_LOAD_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "hirari-core-project-{label}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory
            .join("candidate.hirari")
            .to_string_lossy()
            .into_owned();
        Self {
            _guard,
            core,
            directory,
            path,
        }
    }

    fn document(&self) -> crate::project::ProjectDocument {
        self.core
            .project_document_snapshot_v2("candidate", self.core.get_tempo())
            .expect("project document snapshot must succeed")
    }

    fn layout(&self) -> serde_json::Value {
        serde_json::from_str(&self.core.get_project_layout_json())
            .expect("native layout must be valid JSON")
    }

    fn track_id(&self, name: &str) -> u32 {
        self.layout()
            .as_array()
            .expect("native layout must be an array")
            .iter()
            .find(|track| track["name"].as_str() == Some(name))
            .and_then(|track| track["id"].as_u64())
            .map(|id| id as u32)
            .unwrap_or_else(|| panic!("native track {name:?} must exist"))
    }

    fn region_id(&self, track_id: u32) -> u32 {
        self.layout()
            .as_array()
            .expect("native layout must be an array")
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))
            .and_then(|track| track["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|region| region["id"].as_u64())
            .map(|id| id as u32)
            .unwrap_or_else(|| panic!("native region on track {track_id} must exist"))
    }

    fn macro_value(&self, index: u32) -> f32 {
        let engine = self.core.engine_opt().expect("engine must exist");
        unsafe {
            crate::macro_mapping::hirari_macro_control_get_value(
                engine.get_core().macro_control_state() as *const std::ffi::c_void,
                index,
            )
        }
    }

    fn native_midi_learn_is_empty(&self) -> bool {
        let engine = self.core.engine_opt().expect("engine must exist");
        unsafe {
            crate::midi_learn::hirari_midi_learn_snapshot(
                engine.get_core().midi_learn_state() as *const std::ffi::c_void,
            )
        }
        .expect("native MIDI Learn snapshot must succeed")
        .is_empty()
    }
}

impl Drop for CoreProjectLoadFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn vari_segment(
    start_seconds: f64,
    end_seconds: f64,
    anchor_positions: &[f64],
) -> crate::project::ProjectAudioNoteSegment {
    crate::project::ProjectAudioNoteSegment {
        start_seconds,
        end_seconds,
        detected_pitch_cents: 440.0,
        pitch_offset_cents: 0.0,
        formant_offset_cents: 0.0,
        anchors: anchor_positions
            .iter()
            .map(|position_seconds| crate::project::ProjectAudioNoteAnchor {
                position_seconds: *position_seconds,
                pitch_cents: 0.0,
                formant_cents: 0.0,
            })
            .collect(),
    }
}

fn warp_marker(
    marker_id: &str,
    region_id: u32,
    source_sample: u64,
    timeline_sample: u64,
) -> crate::project_contracts::WarpMarkerContract {
    crate::project_contracts::WarpMarkerContract {
        marker_id: marker_id.to_owned(),
        region_id,
        source_sample,
        timeline_sample,
        algorithm: "linear-anchor-map".to_owned(),
        pitch_semitones: 0.0,
        transient: false,
        analysis_generation: 0,
        cache_generation: 0,
    }
}

#[test]
fn hardware_inserts_fail_closed_before_project_mutation() {
    let fixture = CoreProjectLoadFixture::new("hardware-insert");
    let track = fixture.core.add_track(0);
    assert_ne!(track, 0);
    assert!(fixture.core.set_track_name(track, "keep-me"));
    let output_bus = fixture.core.add_track(2);
    assert_ne!(output_bus, 0);
    assert!(fixture.core.set_track_name(output_bus, "hardware-return"));
    let before = fixture.layout();
    let revision = fixture.core.project_state_revision();

    let mut candidate = fixture.document();
    candidate
        .hardware_inserts
        .push(crate::hardware_insert::HardwareInsert::new(track, output_bus));
    candidate.save_atomic(&fixture.path).unwrap();

    let error = fixture.core.load_project_v2(&fixture.path).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("project hardware inserts require an active hardware routing session"),
        "unexpected load error: {error:#}"
    );
    assert_eq!(fixture.layout(), before, "rejected load must not mutate the graph");
    assert_eq!(
        fixture.core.project_state_revision(),
        revision,
        "rejected load must not advance Core project state"
    );
}

fn remap_test_track_id(
    id: u32,
    track_ids: &std::collections::HashMap<u32, u32>,
) -> u32 {
    if id == 0 {
        0
    } else {
        *track_ids
            .get(&id)
            .unwrap_or_else(|| panic!("fixture track {id} must have a persisted replacement"))
    }
}

fn remap_test_region_id(
    id: u32,
    region_ids: &std::collections::HashMap<u32, u32>,
) -> u32 {
    if id == 0 {
        0
    } else {
        *region_ids
            .get(&id)
            .unwrap_or_else(|| panic!("fixture region {id} must have a persisted replacement"))
    }
}

fn remap_test_plugin_target(
    target: &str,
    track_ids: &std::collections::HashMap<u32, u32>,
) -> String {
    if target.starts_with("macro:") {
        return target.to_owned();
    }
    let mut parts = target.split(':');
    assert_eq!(parts.next(), Some("track"));
    let track_id = parts
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .expect("fixture plugin target track must parse");
    assert_eq!(parts.next(), Some("slot"));
    let slot = parts
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .expect("fixture plugin target slot must parse");
    assert_eq!(parts.next(), None);
    format!(
        "track:{}:slot:{slot}",
        remap_test_track_id(track_id, track_ids)
    )
}

fn remap_test_document_ids(
    document: &mut crate::project::ProjectDocument,
    track_ids: &std::collections::HashMap<u32, u32>,
    region_ids: &std::collections::HashMap<u32, u32>,
) {
    for track in &mut document.tracks {
        track.id = remap_test_track_id(track.id, track_ids);
    }
    for region in &mut document.regions {
        region.id = remap_test_region_id(region.id, region_ids);
        region.track_id = remap_test_track_id(region.track_id, track_ids);
    }
    for plugin in &mut document.plugin_instances {
        plugin.track_id = remap_test_track_id(plugin.track_id, track_ids);
        plugin.instance_id = remap_test_plugin_target(&plugin.instance_id, track_ids);
    }
    for note in &mut document.midi_notes {
        note.track_id = remap_test_track_id(note.track_id, track_ids);
        note.region_id = remap_test_region_id(note.region_id, region_ids);
    }
    for pattern in &mut document.step_sequencer_patterns {
        pattern.track_id = remap_test_track_id(pattern.track_id, track_ids);
        pattern.region_id = remap_test_region_id(pattern.region_id, region_ids);
    }
    for take in &mut document.comp_takes {
        for region in &mut take.regions {
            region.track_id = remap_test_track_id(region.track_id, track_ids);
            region.region_id = remap_test_region_id(region.region_id, region_ids);
        }
    }
    for stack in &mut document.track_stacks {
        for member in &mut stack.member_track_ids {
            *member = remap_test_track_id(*member, track_ids);
        }
    }
    for base in &mut document.track_stack_base_volumes {
        base.track_id = remap_test_track_id(base.track_id, track_ids);
    }
    for id in &mut document.aux_track_ids {
        *id = remap_test_track_id(*id, track_ids);
    }
    for group in &mut document.vca_groups {
        for track_id in &mut group.track_ids {
            *track_id = remap_test_track_id(*track_id, track_ids);
        }
    }
    for mapping in &mut document.macro_mappings {
        mapping.target_instance_id =
            remap_test_plugin_target(&mapping.target_instance_id, track_ids);
    }
    for mapping in &mut document.midi_learn_mappings {
        mapping.target_instance_id =
            remap_test_plugin_target(&mapping.target_instance_id, track_ids);
    }
    if let Some(control_room) = document.control_room.as_mut() {
        for cue in &mut control_room.cues {
            cue.bus_track_id = cue
                .bus_track_id
                .map(|id| remap_test_track_id(id, track_ids));
        }
    }
    for route in &mut document.sidechain_routes {
        route.source_id = remap_test_track_id(route.source_id, track_ids);
        route.destination_id = remap_test_track_id(route.destination_id, track_ids);
    }
    for route in &mut document.feedback_routes {
        route.source_id = remap_test_track_id(route.source_id, track_ids);
        route.destination_id = remap_test_track_id(route.destination_id, track_ids);
    }
    for route in &mut document.audio_routes {
        route.source_id = remap_test_track_id(route.source_id, track_ids);
        route.destination_id = remap_test_track_id(route.destination_id, track_ids);
    }
    for artifact in &mut document.freeze_artifacts {
        artifact.track_id = remap_test_track_id(artifact.track_id, track_ids);
    }
    for assignment in &mut document.audio_input_assignments {
        assignment.track_id = remap_test_track_id(assignment.track_id, track_ids);
    }
    for marker in &mut document.warp_markers {
        marker.region_id = remap_test_region_id(marker.region_id, region_ids);
    }
    for target in &mut document.render_targets {
        target.source_id = remap_test_track_id(target.source_id, track_ids);
        if let Some(id) = target.target_id.strip_prefix("track:") {
            let track_id = id.parse::<u32>().expect("render target track must parse");
            target.target_id = format!(
                "track:{}",
                remap_test_track_id(track_id, track_ids)
            );
        }
    }
    document.metadata.tracks_count = document.tracks.len() as u32;
}

#[test]
fn successful_load_remaps_project_ids_and_restores_macro_midi_learn_state() {
    let fixture = CoreProjectLoadFixture::new("successful-remap");
    let audio = fixture.core.add_audio_track();
    let midi = fixture.core.add_midi_track();
    let aux = fixture.core.add_aux_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);
    assert_ne!(aux, 0);
    assert!(fixture.core.set_track_name(audio, "Remap Audio"));
    assert!(fixture.core.set_track_name(midi, "Remap MIDI"));
    assert!(fixture.core.set_track_name(aux, "Remap Aux"));
    assert!(fixture.core.set_track_audio_input_assignment(
        audio,
        Some("studio-interface-uid"),
        Some("Studio Interface"),
        &[1, 3],
    ));
    assert!(fixture.core.add_plugin(audio, 1));

    let wav = fixture.directory.join("remap-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture.core.add_region(
        audio,
        wav.to_string_lossy().as_ref(),
        0.0
    ));
    let region = fixture.region_id(audio);
    assert_ne!(region, 0);
    assert!(fixture.core.set_volume(audio, 0.8));
    assert!(fixture.core.upsert_track_stack(710, "Remap Stack", &[audio], 0.5, false));
    assert!(fixture.core.register_comp_take_with_regions(
        711,
        "Remap Take",
        0,
        4_800,
        vec![crate::comping::TakeRegion {
            track_id: audio,
            region_id: region,
        }],
    ));
    assert!(fixture.core.set_comp_segments(&[(711, 0, 4_800, 0)]));

    let mut note = midi_contract(midi, 60, 0, "remapped note");
    note.vibrato_rate_millihz = 6_500;
    assert!(fixture.core.replace_midi_note_contracts(vec![note], false));
    assert!(fixture.core.set_midi_note_vibrato_rate_without_undo(
        midi, 60, 0, 6_500
    ));
    let patterns = vec![crate::project::StepSequencerPatternContract {
        track_id: midi,
        region_id: 0,
        lane_pitches: [36, 38, 42, 46, 40, 45],
        resolution: 32,
        feel: 1,
        lane_steps: [128; 6],
    }];
    assert!(fixture.core.set_step_sequencer_patterns_json(
        &serde_json::to_string(&patterns).expect("patterns must serialize")
    ));
    assert!(fixture.core.add_vca_group(712, 0.75));
    assert!(fixture.core.assign_track_to_vca(midi, 712));

    let plugin_target = format!("track:{audio}:slot:0");
    fixture
        .core
        .add_macro_mapping(crate::project_contracts::MacroMappingContract {
            mapping_id: "remap-macro".into(),
            macro_index: 9,
            target_instance_id: plugin_target.clone(),
            target_parameter_id: "0".into(),
            min: 0.2,
            max: 0.8,
            curve: 0.0,
            invert: false,
        })
        .expect("Macro mapping must be accepted");
    fixture.core.set_macro_value(9, 0.625);
    fixture.core.set_macro_value(127, 0.375);
    assert!((fixture.core.get_plugin_parameter(audio, 0, 0) - 0.575).abs() < 0.0001);

    for (mapping_id, controller, target, parameter) in [
        ("remap-cc-macro", 21, "macro:9", "value"),
        ("remap-cc-plugin", 22, plugin_target.as_str(), "1"),
    ] {
        fixture
            .core
            .add_midi_learn_mapping(crate::project_contracts::MidiLearnMappingContract {
                mapping_id: mapping_id.into(),
                device_id: "remap-controller".into(),
                channel: 0,
                controller,
                target_instance_id: target.into(),
                target_parameter_id: parameter.into(),
                min: 0.0,
                max: 1.0,
                curve: 0.0,
                pickup: false,
                macro_group: None,
            })
            .expect("MIDI Learn mapping must be accepted");
    }

    assert!(fixture.core.add_control_room_speaker("Nearfield", 0.85));
    assert!(fixture.core.select_control_room_speaker(1));
    assert!(fixture.core.upsert_control_room_cue(713, 0.8, true));
    assert!(fixture.core.set_control_room_cue_bus_track(713, Some(aux)));
    assert!(fixture.core.set_control_room_cue_click_enabled(713, true));
    assert!(fixture.core.select_control_room_cue(Some(713)));
    {
        let mut control_room = fixture.core.control_room.lock().unwrap();
        control_room.monitor_outputs[0] = "Studio Main".into();
        control_room.cue_gain_db = -6.0;
        control_room.reference_track = Some(wav.to_string_lossy().into_owned());
        control_room.reference_enabled = true;
    }
    assert!(fixture.core.upsert_marker(
        714,
        "Remap Marker",
        2.0,
        "#123456"
    ));
    assert!(fixture.core.add_chord_event(480, 60, vec![0, 4, 7], "Cmaj7"));
    assert!(fixture.core.add_chord_event(960, 62, vec![0, 3, 7], "Dm7"));
    assert!(fixture.core.set_tempo(121.0));
    assert!(fixture.core.set_tempo(122.0));
    fixture.core.undo();
    assert!(fixture.core.undo_depth() > 0);
    assert!(fixture.core.redo_depth() > 0);
    assert!(!fixture.core.comping_history.lock().unwrap().is_empty());
    assert!(!fixture.core.chord_history.lock().unwrap().is_empty());

    let mut candidate = fixture.document();
    let track_ids = std::collections::HashMap::from([
        (audio, 1_001),
        (midi, 2_002),
        (aux, 3_003),
    ]);
    let region_ids = std::collections::HashMap::from([(region, 4_004)]);
    remap_test_document_ids(&mut candidate, &track_ids, &region_ids);
    candidate.save_atomic(&fixture.path).unwrap();

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("remapped project must hydrate");
    let native_audio = fixture.track_id("Remap Audio");
    let native_midi = fixture.track_id("Remap MIDI");
    let native_aux = fixture.track_id("Remap Aux");
    let native_region = fixture.region_id(native_audio);
    assert_ne!(native_audio, 1_001);
    assert_ne!(native_midi, 2_002);
    assert_ne!(native_aux, 3_003);
    assert_ne!(native_region, 4_004);

    let engine = fixture.core.engine_opt().unwrap();
    assert!((engine.get_track_volume(native_audio) - 0.4).abs() < 0.0001);
    assert!((fixture.core.track_stack_base_volumes.lock().unwrap()[&native_audio] - 0.8).abs()
        < 0.0001);
    let stacks: Vec<crate::project_contracts::TrackStackContract> =
        serde_json::from_str(&fixture.core.track_stacks_json()).unwrap();
    assert_eq!(stacks[0].member_track_ids, vec![native_audio]);
    let aux_ids: Vec<u32> = serde_json::from_str(&fixture.core.aux_track_ids_json()).unwrap();
    assert_eq!(aux_ids, vec![native_aux]);
    let vcas: Vec<crate::project_contracts::VcaGroupContract> =
        serde_json::from_str(&fixture.core.get_vca_snapshot_json()).unwrap();
    assert_eq!(vcas[0].track_ids, vec![native_midi]);

    let comping: crate::comping::CompingOrchestrator =
        serde_json::from_str(&fixture.core.comping_snapshot_json()).unwrap();
    assert_eq!(comping.takes[0].regions[0].track_id, native_audio);
    assert_eq!(comping.takes[0].regions[0].region_id, native_region);
    assert_eq!(fixture.core.resolve_comp_at(100), (711, 0));

    let loaded = fixture.document();
    assert_eq!(loaded.midi_notes.len(), 1);
    assert_eq!(loaded.midi_notes[0].track_id, native_midi);
    assert_eq!(loaded.midi_notes[0].region_id, 0);
    assert_eq!(loaded.midi_notes[0].vibrato_rate_millihz, 6_500);
    let loaded_patterns: Vec<crate::project::StepSequencerPatternContract> =
        serde_json::from_str(&fixture.core.step_sequencer_patterns_json()).unwrap();
    assert_eq!(loaded_patterns[0].track_id, native_midi);
    assert_eq!(loaded_patterns[0].region_id, 0);
    assert_eq!(
        loaded.audio_input_assignments,
        vec![crate::project::TrackAudioInputAssignment {
            track_id: native_audio,
            device_uid: Some("studio-interface-uid".into()),
            device_name: Some("Studio Interface".into()),
            channels: vec![1, 3],
        }]
    );
    let native_plugin_target = format!("track:{native_audio}:slot:0");
    assert_eq!(loaded.macro_mappings[0].target_instance_id, native_plugin_target);
    assert_eq!(
        loaded.midi_learn_mappings[1].target_instance_id,
        native_plugin_target
    );
    assert_eq!(loaded.midi_learn_mappings[0].target_instance_id, "macro:9");
    assert!((fixture.macro_value(9) - 0.625).abs() < 0.0001);
    assert!((fixture.macro_value(127) - 0.375).abs() < 0.0001);
    assert!((fixture.core.get_plugin_parameter(native_audio, 0, 0) - 0.575).abs() < 0.0001);

    let control_room: crate::control_room::ControlRoomState =
        serde_json::from_str(&fixture.core.control_room_json()).unwrap();
    assert_eq!(control_room.monitor_outputs[0], "Studio Main");
    assert_eq!(control_room.active_output, 1);
    assert_eq!(control_room.cues[0].bus_track_id, Some(native_aux));
    assert_eq!(control_room.active_cue, Some(713));
    assert_eq!(fixture.core.selected_control_room_cue(), Some(713));
    let native_cue_bus = unsafe {
        crate::control_room_runtime::hirari_control_room_cue_bus(
            fixture.core.control_room_state as *mut std::ffi::c_void,
            713,
        )
    };
    assert_eq!(native_cue_bus, native_aux);
    assert_eq!(fixture.core.markers_json().contains("Remap Marker"), true);

    assert!(fixture.native_midi_learn_is_empty());
    fixture
        .core
        .handle_midi_cc_from_device("remap-controller", 0, 21, 127);
    assert!((fixture.macro_value(9) - 1.0).abs() < 0.0001);
    assert!((fixture.core.get_plugin_parameter(native_audio, 0, 0) - 0.8).abs() < 0.0001);
    fixture
        .core
        .handle_midi_cc_from_device("remap-controller", 0, 22, 64);
    assert!(
        (fixture.core.get_plugin_parameter(native_audio, 0, 1) - 64.0 / 127.0).abs()
            < 0.0001
    );

    assert!(fixture.core.midi_note_transaction_before.lock().unwrap().is_none());
    assert!(fixture.core.midi_lyric_history.lock().unwrap().is_empty());
    assert!(fixture.core.comping_history.lock().unwrap().is_empty());
    assert!(fixture.core.comping_redo_history.lock().unwrap().is_empty());
    assert!(fixture.core.chord_history.lock().unwrap().is_empty());
    assert!(fixture.core.chord_redo_history.lock().unwrap().is_empty());
    assert_eq!(fixture.core.undo_depth(), 0);
    assert_eq!(fixture.core.redo_depth(), 0);

    fixture
        .core
        .save_project_v2(&fixture.path, "Remapped Native IDs", 122.0)
        .expect("native IDs must be persistable");
    let roundtrip = fixture.document();
    assert_eq!(roundtrip.midi_notes[0].track_id, native_midi);
    assert_eq!(roundtrip.step_sequencer_patterns[0].track_id, native_midi);
    assert_eq!(roundtrip.track_stacks[0].member_track_ids, vec![native_audio]);
    assert_eq!(roundtrip.vca_groups[0].track_ids, vec![native_midi]);
    assert_eq!(roundtrip.aux_track_ids, vec![native_aux]);
    assert_eq!(roundtrip.audio_input_assignments, loaded.audio_input_assignments);
    assert_eq!(
        roundtrip.macro_mappings[0].target_instance_id,
        native_plugin_target
    );
    assert_eq!(roundtrip.regions[0].id, native_region);
    assert_eq!(
        roundtrip.comp_takes[0].regions[0].region_id,
        native_region
    );
    assert_eq!(
        roundtrip.control_room.unwrap().cues[0].bus_track_id,
        Some(native_aux)
    );
    assert_eq!(roundtrip.track_stack_base_volumes.len(), 1);
    assert_eq!(roundtrip.track_stack_base_volumes[0].track_id, native_audio);
    assert!((roundtrip.track_stack_base_volumes[0].base_volume - 0.8).abs() < 0.0001);
}

#[test]
fn audio_input_assignments_validate_revise_and_follow_track_lifetime() {
    let fixture = CoreProjectLoadFixture::new("audio-input-assignments");
    let core = &fixture.core;
    let audio = core.add_audio_track();
    let midi = core.add_midi_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);

    let before = core.project_state_revision();
    assert!(core.set_track_audio_input_assignment(
        audio,
        Some("interface-uid"),
        Some("Audio Interface"),
        &[0, 2],
    ));
    let assigned = core.project_state_revision();
    assert_ne!(assigned, before, "input assignment edits must dirty the project");
    assert!(core.set_track_audio_input_assignment(
        audio,
        Some("interface-uid"),
        Some("Audio Interface"),
        &[0, 2],
    ));
    assert_eq!(
        core.project_state_revision(),
        assigned,
        "an identical input assignment must be a no-op"
    );

    assert!(!core.set_track_audio_input_assignment(999_999, None, None, &[0]));
    assert!(!core.set_track_audio_input_assignment(audio, Some(""), None, &[0]));
    assert!(!core.set_track_audio_input_assignment(
        audio,
        Some("interface-uid\n"),
        None,
        &[0],
    ));
    assert!(!core.set_track_audio_input_assignment(audio, None, None, &[]));
    assert!(!core.set_track_audio_input_assignment(audio, None, None, &[1, 1]));
    assert!(!core.set_track_audio_input_assignment(audio, None, None, &[32]));
    assert!(!core.restore_audio_input_assignments_json("not-json"));
    assert!(!core.restore_audio_input_assignments_json(
        &serde_json::json!([
            {"track_id": audio, "channels": [0]},
            {"track_id": audio, "channels": [1]}
        ])
        .to_string()
    ));
    assert_eq!(core.project_state_revision(), assigned);

    assert!(core.set_track_audio_input_assignment(midi, None, None, &[7]));
    assert!(core.remove_track(audio));
    let assignments: Vec<crate::project::TrackAudioInputAssignment> =
        serde_json::from_str(&core.audio_input_assignments_json()).unwrap();
    assert_eq!(assignments.len(), 1);
    assert_eq!(assignments[0].track_id, midi);
    assert_eq!(assignments[0].channels, vec![7]);
    assert!(!core.clear_track_audio_input_assignment(audio));
    assert!(core.clear_track_audio_input_assignment(midi));
    assert_eq!(core.audio_input_assignments_json(), "[]");

    assert!(core.set_track_audio_input_assignment(midi, None, None, &[1]));
    core.new_project();
    assert_eq!(core.audio_input_assignments_json(), "[]");
}

#[test]
fn track_stack_baselines_survive_zero_gain_and_fader_clamping() {
    let fixture = CoreProjectLoadFixture::new("stack-baselines");
    let clamped = fixture.core.add_audio_track();
    let muted = fixture.core.add_audio_track();
    assert_ne!(clamped, 0);
    assert_ne!(muted, 0);
    assert!(fixture.core.set_track_name(clamped, "Clamped Baseline"));
    assert!(fixture.core.set_track_name(muted, "Muted Baseline"));
    assert!(fixture.core.set_volume(clamped, 1.5));
    assert!(fixture.core.set_volume(muted, 1.25));
    assert!(fixture.core.upsert_track_stack(720, "Clamp", &[clamped], 2.0, false));
    assert!(fixture.core.upsert_track_stack(721, "Mute", &[muted], 0.0, false));
    let engine = fixture.core.engine_opt().unwrap();
    assert_eq!(engine.get_track_volume(clamped), 2.0);
    assert_eq!(engine.get_track_volume(muted), 0.0);

    fixture
        .core
        .save_project_v2(&fixture.path, "Stack Baselines", 120.0)
        .unwrap();
    let saved = fixture.document();
    assert_eq!(saved.track_stack_base_volumes.len(), 2);
    fixture.core.load_project_v2(&fixture.path).unwrap();
    let clamped = fixture.track_id("Clamped Baseline");
    let muted = fixture.track_id("Muted Baseline");
    assert!(fixture.core.set_track_stack_gain(720, 1.0));
    assert!(fixture.core.set_track_stack_gain(721, 1.0));
    let engine = fixture.core.engine_opt().unwrap();
    assert!((engine.get_track_volume(clamped) - 1.5).abs() < 0.0001);
    assert!((engine.get_track_volume(muted) - 1.25).abs() < 0.0001);

    // Documents written before explicit baselines were introduced remain
    // loadable through the historical post-stack inverse fallback.
    let mut legacy = fixture.document();
    legacy.track_stack_base_volumes.clear();
    legacy.save_atomic(&fixture.path).unwrap();
    fixture.core.load_project_v2(&fixture.path).unwrap();
    let clamped = fixture.track_id("Clamped Baseline");
    let muted = fixture.track_id("Muted Baseline");
    let bases = fixture.core.track_stack_base_volumes.lock().unwrap();
    assert_eq!(bases.len(), 2);
    assert!((bases[&clamped] - 1.5).abs() < 0.0001);
    assert!((bases[&muted] - 1.25).abs() < 0.0001);
}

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
    });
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

// Declared move semantics: editor-open intent is keyed to the
// seeded (track, slot) + plug-in identity and does NOT travel
// with a moved plug-in. Moving the seeded plug-in to another
// slot closes both slots at save (the destination has its own
// entry or none, and a missing-plugin placeholder has no live
// editor for the union to rescue it with).
#[test]
fn moving_an_editor_open_plugin_does_not_carry_open_intent_to_its_new_slot() {
    let fixture = CoreProjectLoadFixture::new("plugin-editor-open-move");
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
    assert!(fixture.core.move_plugin(native_track, 0, 1));
    let open_slots: serde_json::Value =
        serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([]),
        "neither slot may attach-publish after the move: {open_slots}"
    );
    fixture
        .core
        .save_project_v2(&fixture.path, "candidate", fixture.core.get_tempo())
        .expect("resave must succeed");
    let saved = crate::project::ProjectDocument::load(&fixture.path).expect("saved doc loads");
    assert_eq!(saved.plugin_instances.len(), 2, "both slots survive");
    let shifted = saved
        .plugin_instances
        .iter()
        .find(|plugin| plugin.slot_index == 0)
        .expect("slot 0 instance survives");
    assert!(
        !shifted.editor_open,
        "the plug-in shifted into the seeded slot must stay closed: {shifted:?}"
    );
    let moved = saved
        .plugin_instances
        .iter()
        .find(|plugin| plugin.slot_index == 1)
        .expect("slot 1 instance survives");
    assert_eq!(
        moved.bundle_path, gone_path,
        "slot 1 must hold the moved seeded plug-in: {moved:?}"
    );
    // (The stored plugin_id is not asserted here: placeholder
    // records are slot-keyed, so after a move the derived
    // instance falls back to the bundle file stem — pre-existing
    // placeholder behavior, orthogonal to editor-open.)
    assert!(
        !moved.editor_open,
        "open intent does not travel with a moved plug-in: {moved:?}"
    );
}

// Editor close affordance: closing a loaded editor-open slot clears
// the parent offer and removes the slot from the editor-open stash,
// so the next save stamps it closed (the stamp is stash ∪
// live-attached; this placeholder slot is never live-attached, so
// the stash entry is the only thing that could keep it open) and
// the shell publish loop no longer lists it for re-attach. A failed
// close (missing slot / invalid track) must not touch the stash,
// and a second close honestly reports already-closed instead of
// claiming a detach that never happened.
#[test]
fn closing_an_editor_open_slot_clears_stash_and_stamps_closed_on_save() {
    let fixture = CoreProjectLoadFixture::new("plugin-editor-close");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let gone_path = "/nonexistent-hirari/EditorClosePlugin.vst3";
    let document = document_with_sandbox_slots(
        &fixture,
        audio,
        vec![
            MissingSlotSpec {
                path: gone_path.to_owned(),
                plugin_id: "editor-close-plugin".to_owned(),
                binary_hash: "ef".repeat(32),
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
        .expect("editor-close project must reload");
    let native_track = fixture
        .document()
        .plugin_instances
        .iter()
        .find(|instance| instance.slot_index == 0)
        .expect("slot 0 instance survives reload")
        .track_id;
    // Poll briefly for the load worker's stash commit (same
    // hardening as the editor-open reload tests).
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
        "flagged slot must seed the stash at load: {open_slots}"
    );
    // Refusals first: invalid track and missing slot fail honestly
    // and leave the stash untouched.
    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(0, 0)).unwrap();
    // The partial-rollback predicate (single-sourced in the bridge,
    // round-35 P3): only the exact partial shape yields a slot.
    assert_eq!(
        crate::HirariCore::ara2_close_partial_rollback_slot(
            "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\
             \"parent_restored\":false,\"stash_restored\":true,\"track_id\":3,\"plugin_index\":1}"
        ),
        Some((3, 1))
    );
    // Trigger B (round-36): parent restored but editor dead — also
    // stranded (re-offer re-attempts the restart under backoff).
    assert_eq!(
        crate::HirariCore::ara2_close_partial_rollback_slot(
            "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\
             \"parent_restored\":true,\"stash_restored\":true,\"editor_live\":false,\"track_id\":3,\"plugin_index\":1}"
        ),
        Some((3, 1))
    );
    for refused in [
        // Full rollback with a LIVE editor: attached-skip covers it.
        "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\"parent_restored\":true,\"stash_restored\":true,\"editor_live\":true,\"track_id\":3,\"plugin_index\":1}",
        // Full rollback without the editor_live field (older core
        // JSON): no invalidation — cannot prove stranding.
        "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\"parent_restored\":true,\"stash_restored\":true,\"track_id\":3,\"plugin_index\":1}",
        // Stash not restored: not the stranded shape.
        "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\"parent_restored\":false,\"stash_restored\":false,\"track_id\":3,\"plugin_index\":1}",
        // Success / garbage / missing slot id.
        "{\"ok\":true}",
        "not json",
        "{\"ok\":false,\"code\":\"ara2_editor_close_restart_failed\",\"parent_restored\":false,\"stash_restored\":true,\"track_id\":3}",
    ] {
        assert_eq!(
            crate::HirariCore::ara2_close_partial_rollback_slot(refused),
            None,
            "must not strand-invalidate: {refused}"
        );
    }
    assert_eq!(invalid["ok"], false);
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");
    let missing: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(native_track, 9)).unwrap();
    assert_eq!(missing["ok"], false, "missing slot close: {missing}");
    assert_eq!(missing["code"], "ara2_sandbox_slot_unavailable");
    assert_eq!(missing["detached"], false);
    let open_slots: serde_json::Value =
        serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([[native_track, 0]]),
        "failed closes must not clear the stash: {open_slots}"
    );
    // The close itself: parent offer cleared, stash entry removed.
    // The placeholder was never live-attached, so the result must
    // say was_attached/detached false rather than claiming a detach.
    let closed: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(native_track, 0)).unwrap();
    assert_eq!(closed["ok"], true, "close result: {closed}");
    assert_eq!(closed["operation"], "ara2_close_editor");
    assert_eq!(closed["parent_handle"], 0);
    assert_eq!(closed["was_attached"], false, "close result: {closed}");
    assert_eq!(closed["detached"], false, "close result: {closed}");
    assert_eq!(closed["restarted"], false, "close result: {closed}");
    assert_eq!(closed["stash_removed"], true, "close result: {closed}");
    // The publish loop reads this envelope every poll: the closed
    // slot must be gone immediately, not re-attached next poll.
    let open_slots: serde_json::Value =
        serde_json::from_str(&fixture.core.plugin_editor_open_slots_json())
            .expect("editor-open envelope parses");
    assert_eq!(
        open_slots["slots"],
        serde_json::json!([]),
        "closed slot must leave the publish pending list: {open_slots}"
    );
    // Second close: honest already-closed, still ok, nothing removed.
    let again: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(native_track, 0)).unwrap();
    assert_eq!(again["ok"], true, "second close: {again}");
    assert_eq!(again["was_attached"], false, "second close: {again}");
    assert_eq!(again["detached"], false, "second close: {again}");
    assert_eq!(again["stash_removed"], false, "second close: {again}");
    // Save stamps closed: the stash entry is gone and no
    // live-attached editor re-unions the slot.
    fixture
        .core
        .save_project_v2(&fixture.path, "candidate", fixture.core.get_tempo())
        .expect("resave must succeed");
    let saved = crate::project::ProjectDocument::load(&fixture.path).expect("saved doc loads");
    for instance in &saved.plugin_instances {
        assert!(
            !instance.editor_open,
            "closed slot must stamp closed on save: {instance:?}"
        );
    }
}

// The region's editable state has a lock, and the engine refuses geometry
// edits on a locked region. The document had no field for it, so the lock was
// lost on every save: the region came back editable after a reopen.
#[test]
fn a_locked_region_stays_locked_across_a_reload() {
    let fixture = CoreProjectLoadFixture::new("region-locked");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-locked-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_locked(audio, region_id, true));
    let document = fixture.document();
    assert!(
        document.regions[0].locked,
        "the project snapshot must capture the region lock"
    );
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let locked = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .and_then(|track| track["regions"].as_array())
        .and_then(|regions| regions.first())
        .and_then(|region| region["locked"].as_bool());
    assert_eq!(locked, Some(true), "the region lock must survive the reload");
}

// Range edits (per-range clip gain and fades) are written to the native
// layout JSON, but the project document had no field for them. They were
// dropped on the first save after they were made.
#[test]
fn range_edits_survive_a_reload() {
    let fixture = CoreProjectLoadFixture::new("range-edits");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("range-edits-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].range_edits = vec![crate::project::ProjectRangeEdit {
        start: 400,
        end: 2_000,
        gain: 0.25,
        fade_in: 100,
        fade_out: 200,
    }];
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let edits = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .and_then(|track| track["regions"].as_array())
        .and_then(|regions| regions.first())
        .and_then(|region| region["range_edits"].as_array())
        .expect("the saved range edits must be restored");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0]["start"].as_u64(), Some(400));
    assert_eq!(edits[0]["end"].as_u64(), Some(2_000));
    assert!((edits[0]["gain"].as_f64().unwrap() - 0.25).abs() < 0.0001);
    assert_eq!(edits[0]["fade_in"].as_u64(), Some(100));
    assert_eq!(edits[0]["fade_out"].as_u64(), Some(200));
}

#[test]
fn an_invalid_range_edit_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("range-edits-invalid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("range-edits-invalid-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].range_edits = vec![crate::project::ProjectRangeEdit {
        start: 400,
        end: 200,
        gain: 1.0,
        fade_in: 0,
        fade_out: 0,
    }];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a reversed range edit must be refused");
    assert!(
        error.to_string().contains("range edit"),
        "the refusal must name the range edit: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn out_of_order_range_edits_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("range-edits-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("range-edits-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].range_edits = vec![
        crate::project::ProjectRangeEdit {
            start: 400,
            end: 600,
            gain: 1.0,
            fade_in: 0,
            fade_out: 0,
        },
        crate::project::ProjectRangeEdit {
            start: 100,
            end: 300,
            gain: 1.0,
            fade_in: 0,
            fade_out: 0,
        },
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a table the native store would sort must be refused");
    assert!(
        error.to_string().contains("range edit"),
        "the refusal must name the range edit order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// VariAudio curves were carried by the native layout but not by the project
// file, so a reload dropped every pitch/formant edit the user had drawn.
#[test]
fn audio_note_segments_survive_a_reload() {
    let fixture = CoreProjectLoadFixture::new("vari-audio");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments = vec![crate::project::ProjectAudioNoteSegment {
        start_seconds: 0.0,
        end_seconds: 0.1,
        detected_pitch_cents: 440.0,
        pitch_offset_cents: -25.0,
        formant_offset_cents: 10.0,
        anchors: vec![crate::project::ProjectAudioNoteAnchor {
            position_seconds: 0.05,
            pitch_cents: 100.0,
            formant_cents: 20.0,
        }],
    }];
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let segments = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .and_then(|track| track["regions"].as_array())
        .and_then(|regions| regions.first())
        .and_then(|region| region["audio_note_segments"].as_array())
        .expect("the saved VariAudio table must be restored");
    assert_eq!(segments.len(), 1);
    assert!((segments[0]["detected_pitch_cents"].as_f64().unwrap() - 440.0).abs() < 0.001);
    assert!((segments[0]["pitch_offset_cents"].as_f64().unwrap() + 25.0).abs() < 0.001);
    let anchors = segments[0]["anchors"].as_array().expect("anchors must survive");
    assert_eq!(anchors.len(), 1);
    assert!((anchors[0]["pitch_cents"].as_f64().unwrap() - 100.0).abs() < 0.001);
}

#[test]
fn an_out_of_bounds_audio_note_anchor_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vari-audio-invalid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-invalid-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments = vec![crate::project::ProjectAudioNoteSegment {
        start_seconds: 0.0,
        end_seconds: 0.1,
        detected_pitch_cents: 440.0,
        pitch_offset_cents: 0.0,
        formant_offset_cents: 0.0,
        anchors: vec![crate::project::ProjectAudioNoteAnchor {
            position_seconds: 1.0,
            pitch_cents: 0.0,
            formant_cents: 0.0,
        }],
    }];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an anchor outside its segment must be refused");
    assert!(
        error.to_string().contains("audio note anchor"),
        "the refusal must name the anchor: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn an_out_of_order_vari_audio_table_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vari-audio-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments = vec![
        vari_segment(0.2, 0.3, &[0.25]),
        vari_segment(0.0, 0.1, &[0.05]),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a table the store would sort must be refused");
    assert!(
        error.to_string().contains("audio note segment"),
        "the refusal must name the segment order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn an_overlapping_vari_audio_table_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vari-audio-overlap");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-overlap-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments = vec![
        vari_segment(0.0, 0.2, &[0.1]),
        vari_segment(0.1, 0.3, &[0.2]),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("overlapping segments must be refused");
    assert!(
        error.to_string().contains("audio note segment"),
        "the refusal must name the segment overlap: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn out_of_order_vari_audio_anchors_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vari-audio-anchor-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("vari-audio-anchor-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    document.regions[0].audio_note_segments =
        vec![vari_segment(0.0, 0.1, &[0.08, 0.02])];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a curve the store would sort must be refused");
    assert!(
        error.to_string().contains("audio note anchor"),
        "the refusal must name the anchor order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn unsorted_warp_markers_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("warp-marker-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("warp-marker-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let mut document = fixture.document();
    let region_id = document.regions[0].id;
    document.warp_markers = vec![
        warp_marker("late", region_id, 1_000, 1_000),
        warp_marker("early", region_id, 500, 500),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a marker table the native setter would sort must be refused");
    assert!(
        error.to_string().contains("warp marker"),
        "the refusal must name the marker order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn warp_markers_from_multiple_regions_must_follow_document_order() {
    let fixture = CoreProjectLoadFixture::new("warp-marker-region-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("warp-marker-region-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    let path = wav.to_string_lossy();
    assert!(fixture.core.add_region(audio, path.as_ref(), 0.0));
    assert!(fixture.core.add_region(audio, path.as_ref(), 0.1));
    let mut document = fixture.document();
    assert_eq!(document.regions.len(), 2);
    let first = document.regions[0].clone();
    let second = document.regions[1].clone();
    document.warp_markers = vec![
        warp_marker(
            "second",
            second.id,
            second.source_offset + 500,
            second.start + 500,
        ),
        warp_marker(
            "first",
            first.id,
            first.source_offset + 500,
            first.start + 500,
        ),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an interleaved marker table must be refused");
    assert!(
        error.to_string().contains("canonical region order"),
        "the refusal must name the canonical order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The engine persists 3D pan in its own project state and the layout carries
// it, but neither the layout decoder nor the document had a field, so the
// position was reset to the origin on every save.
#[test]
fn a_track_spatial_position_survives_a_reload() {
    let fixture = CoreProjectLoadFixture::new("track-spatial");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture
        .core
        .set_spatial_position(audio, 12.5, -30.0, 24.0));
    let document = fixture.document();
    assert_eq!(document.tracks[0].spatial_x, 12.5);
    assert_eq!(document.tracks[0].spatial_y, -30.0);
    assert_eq!(document.tracks[0].spatial_z, 24.0);
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let track = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .expect("the track must exist after reload");
    assert_eq!(track["spatial_x"].as_f64(), Some(12.5));
    assert_eq!(track["spatial_y"].as_f64(), Some(-30.0));
    assert_eq!(track["spatial_z"].as_f64(), Some(24.0));
}

#[test]
fn an_out_of_range_spatial_position_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("track-spatial-invalid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    document.tracks[0].spatial_x = 101.0;
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a clamped spatial position must be refused");
    assert!(
        error.to_string().contains("spatial position"),
        "the refusal must name the spatial position: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// End-to-end through the real gather path: edits made on the engine must be
// captured by the snapshot, written to the project, and installed again.
#[test]
fn engine_made_region_edits_survive_the_full_save_load_cycle() {
    let fixture = CoreProjectLoadFixture::new("region-edits-e2e");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-edits-e2e-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture
        .core
        .set_region_range_edit(audio, region_id, 100, 500, 0.5, 10, 20));
    assert!(fixture
        .core
        .set_region_audio_note_segment(audio, region_id, 0.0, 0.1, -25.0, 10.0));
    let document = fixture.document();
    assert_eq!(document.regions[0].range_edits.len(), 1);
    assert_eq!(document.regions[0].audio_note_segments.len(), 1);
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let layout = fixture.layout();
    let region = layout
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["id"].as_u64() == Some(u64::from(audio))))
        .and_then(|track| track["regions"].as_array())
        .and_then(|regions| regions.first())
        .expect("the region must exist after reload");
    assert_eq!(region["range_edits"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        region["audio_note_segments"].as_array().map(Vec::len),
        Some(1)
    );
}

// The native VCA snapshot sorts groups by id, so a table in any other
// order would come back reordered from a reload and rewrite the file.
#[test]
fn vca_groups_out_of_id_order_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vca-order");
    let audio = fixture.core.add_audio_track();
    let midi = fixture.core.add_midi_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);
    let mut document = fixture.document();
    document.vca_groups = vec![
        crate::project_contracts::VcaGroupContract {
            id: 20,
            gain: 1.0,
            track_ids: vec![audio],
        },
        crate::project_contracts::VcaGroupContract {
            id: 9,
            gain: 1.0,
            track_ids: vec![midi],
        },
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a VCA table the native snapshot would sort must be refused");
    assert!(
        error.to_string().contains("canonical id order"),
        "the refusal must name the VCA order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The save snapshot drops memberless VCA groups, so one in a saved
// document would silently vanish on the next save.
#[test]
fn a_vca_group_with_no_members_is_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("vca-empty");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    document.vca_groups = vec![crate::project_contracts::VcaGroupContract {
        id: 9,
        gain: 1.0,
        track_ids: vec![],
    }];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a memberless VCA group must be refused");
    assert!(
        error.to_string().contains("VCA group 9"),
        "the refusal must name the VCA group: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The layout writer emits sidechain routes grouped by destination track
// in document order and the loader collects them back in that order, so
// an interleaved table would be rewritten by a reload.
#[test]
fn interleaved_sidechain_routes_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("sidechain-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    let third = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    assert_ne!(third, 0);
    let mut document = fixture.document();
    let route = |source_id, destination_id, plugin_index| {
        crate::project_contracts::SidechainRouteContract {
            source_id,
            destination_id,
            plugin_index,
            tap_point: 2,
        }
    };
    document.sidechain_routes = vec![
        route(first, second, 0),
        route(first, third, 0),
        route(third, second, 1),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an interleaved sidechain table must be refused");
    assert!(
        error.to_string().contains("canonical destination-track order"),
        "the refusal must name the sidechain order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Same regrouping for feedback routes, grouped by source track.
#[test]
fn interleaved_feedback_routes_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("feedback-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    let third = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    assert_ne!(third, 0);
    let mut document = fixture.document();
    let route = |source_id, destination_id| crate::project_contracts::FeedbackRouteContract {
        source_id,
        destination_id,
        gain: 1.0,
    };
    document.feedback_routes = vec![
        route(second, first),
        route(first, second),
        route(second, third),
    ];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an interleaved feedback table must be refused");
    assert!(
        error.to_string().contains("canonical source-track order"),
        "the refusal must name the feedback order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Freeze artifacts are derived one per frozen track in document order,
// so a table in any other order would be rewritten by the next save.
#[test]
fn freeze_artifacts_out_of_track_order_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("freeze-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    let mut document = fixture.document();
    let sample_rate = document.sample_rate.round() as u32;
    let artifact = |track_id| crate::project_contracts::FreezeArtifactContract {
        track_id,
        project_generation: 1,
        audio_generation: 1,
        total_samples: 4_800,
        sample_rate,
        path: format!("freeze-{track_id}.wav"),
        content_checksum: 1,
    };
    document.freeze_artifacts = vec![artifact(second), artifact(first)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-order freeze table must be refused");
    assert!(
        error.to_string().contains("canonical track order"),
        "the refusal must name the freeze order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// A canonical save writes regions grouped by track in document order,
// each track's regions sorted by start (the region store inserts sorted
// by timeline start). A reversed table would be regrouped and re-sorted
// on load, rewriting the file on the next save.
#[test]
fn regions_out_of_canonical_order_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("region-order");
    let first = fixture.core.add_audio_track();
    let second = fixture.core.add_audio_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    let wav = fixture.directory.join("region-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    let path = wav.to_string_lossy();
    assert!(fixture.core.add_region(second, path.as_ref(), 0.0));
    assert!(fixture.core.add_region(first, path.as_ref(), 0.0));
    let mut document = fixture.document();
    assert_eq!(document.regions.len(), 2);
    document.regions.reverse();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a reversed region table must be refused");
    assert!(
        error.to_string().contains("canonical track/start order"),
        "the refusal must name the region order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn regions_out_of_start_order_within_a_track_are_refused() {
    let fixture = CoreProjectLoadFixture::new("region-start-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("region-start-order-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    let path = wav.to_string_lossy();
    assert!(fixture.core.add_region(audio, path.as_ref(), 0.0));
    assert!(fixture.core.add_region(audio, path.as_ref(), 1.0));
    let mut document = fixture.document();
    assert_eq!(document.regions.len(), 2);
    document.regions.reverse();
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("a start-reversed region table must be refused");
    assert!(
        error.to_string().contains("canonical track/start order"),
        "the refusal must name the region order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// Two regions can share a start on one track. The store inserts sorted
// by start, and equal starts must keep insertion order: a binary-search
// insert lands at an arbitrary equal position, so the pair swapped on
// every reload and the region table never reached a fixed point.
#[test]
fn same_start_regions_keep_their_order_across_a_reload() {
    let fixture = CoreProjectLoadFixture::new("region-same-start");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let long_wav = fixture.directory.join("region-same-start-long.wav");
    write_test_tone_wav(&long_wav, 48_000, 4_800);
    let short_wav = fixture.directory.join("region-same-start-short.wav");
    write_test_tone_wav(&short_wav, 48_000, 2_400);
    assert!(fixture
        .core
        .add_region(audio, long_wav.to_string_lossy().as_ref(), 0.0));
    assert!(fixture
        .core
        .add_region(audio, short_wav.to_string_lossy().as_ref(), 0.0));
    let lengths = |document: &crate::project::ProjectDocument| {
        document
            .regions
            .iter()
            .map(|region| region.length)
            .collect::<Vec<_>>()
    };
    let document = fixture.document();
    let before = lengths(&document);
    assert_eq!(before.len(), 2);
    assert!(before[0] > before[1], "long region must come first: {before:?}");
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let reloaded = fixture.document();
    assert_eq!(lengths(&reloaded), before);
}

// Mix snapshot parameter keys are a persisted HashMap-sized table: with
// hash iteration order the saved JSON keys shuffled on every save, so
// the file bytes never stabilized across a reload. The table is a
// BTreeMap now; serialization must come out in ascending key order and
// survive a full save/load/save cycle byte-identically (for this table).
#[test]
fn mix_snapshot_parameter_keys_serialize_in_ascending_order() {
    let fixture = CoreProjectLoadFixture::new("snapshot-key-order");
    let audio = fixture.core.add_audio_track();
    let midi = fixture.core.add_midi_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);
    let mut document = fixture.document();
    document.mix_snapshots = vec![crate::snapshots::MixSnapshot {
        name: "Scene".to_string(),
        parameter_states: [
            (midi * 4 + 1, 0.25),
            (audio * 4 + 3, 1.0),
            (audio * 4, 0.5),
            (midi * 4, 0.75),
        ]
        .into_iter()
        .collect(),
        plugin_states: Vec::new(),
        routing_state: "[]".to_string(),
    }];
    let before = serde_json::to_string(&document.mix_snapshots).unwrap();
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let reloaded = fixture.document();
    let after = serde_json::to_string(&reloaded.mix_snapshots).unwrap();
    assert_eq!(after, before, "snapshot serialization must be stable");
    // Key order in the serialized table must be ascending, not hash order.
    let expected_keys = [audio * 4, audio * 4 + 3, midi * 4, midi * 4 + 1];
    let positions: Vec<usize> = expected_keys
        .iter()
        .filter_map(|key| before.find(&format!("\"{key}\":")))
        .collect();
    assert_eq!(positions.len(), 4, "all snapshot keys present: {before}");
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "snapshot keys must serialize ascending: {before}"
    );
}

// Markers are kept sorted by (beat, id): upserts sort, and restore now
// canonicalizes too, so an out-of-order table would be rewritten.
#[test]
fn out_of_order_markers_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("marker-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let marker = |id, beat| crate::project_contracts::MarkerContract {
        id,
        label: format!("M{id}"),
        beat,
        color: "#646496".to_string(),
        end_beat: None,
    };
    document.markers = vec![marker(2, 8.0), marker(1, 2.0)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-order marker table must be refused");
    assert!(
        error.to_string().contains("canonical beat order"),
        "the refusal must name the marker order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn out_of_order_arranger_sections_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("arranger-order");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    let section = |id, start_sample, end_sample| {
        crate::project_contracts::ArrangerSectionContract {
            id,
            name: format!("S{id}"),
            start_sample,
            end_sample,
        }
    };
    document.arranger_sections = vec![section(2, 100, 200), section(1, 0, 100)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-order arranger table must be refused");
    assert!(
        error.to_string().contains("canonical timeline order"),
        "the refusal must name the arranger order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

// The restore paths canonicalize like the upserts do, which is what
// makes the admission rules above sound: file order cannot smuggle an
// unsorted table into the session store.
#[test]
fn restore_canonicalizes_marker_and_arranger_order() {
    let fixture = CoreProjectLoadFixture::new("restore-order");
    assert!(fixture.core.restore_markers_json(
        "[{\"id\":2,\"label\":\"B\",\"beat\":8.0,\"color\":\"#646496\"},\
         {\"id\":1,\"label\":\"A\",\"beat\":2.0,\"color\":\"#646496\"}]"
    ));
    let markers: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.markers_json()).unwrap();
    let beats: Vec<f64> = markers
        .iter()
        .map(|marker| marker["beat"].as_f64().unwrap())
        .collect();
    assert_eq!(beats, vec![2.0, 8.0]);

    assert!(fixture.core.restore_arranger_sections_json(
        "[{\"id\":2,\"name\":\"B\",\"start_sample\":100,\"end_sample\":200},\
         {\"id\":1,\"name\":\"A\",\"start_sample\":0,\"end_sample\":100}]"
    ));
    let sections: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.arranger_sections_json()).unwrap();
    let ids: Vec<u64> = sections
        .iter()
        .map(|section| section["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, vec![1, 2]);

    // Ranged markers canonicalize the same way and keep their end; a
    // legacy row without the key restores as a point marker.
    assert!(fixture.core.restore_markers_json(
        "[{\"id\":2,\"label\":\"B\",\"beat\":8.0,\"color\":\"#646496\",\"end_beat\":12.0},\
         {\"id\":1,\"label\":\"A\",\"beat\":2.0,\"color\":\"#646496\"}]"
    ));
    let markers: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.markers_json()).unwrap();
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0]["id"].as_u64(), Some(1));
    assert!(markers[0].get("end_beat").is_none(), "legacy row must stay a point: {markers:?}");
    assert_eq!(markers[1]["id"].as_u64(), Some(2));
    assert_eq!(markers[1]["end_beat"].as_f64(), Some(12.0));
}

#[test]
fn overlapping_repeat_sections_refused_before_the_write() {
    // Batch 572: overlapping (or out-of-canonical-order) repeat
    // sections are refused at save time, before any file lands.
    let fixture = CoreProjectLoadFixture::new("repeat-overlap");
    let section = |id, start_beat, end_beat| crate::project_contracts::RepeatSectionContract {
        id,
        start_beat,
        end_beat,
    };
    let mut document = fixture.document();
    document.repeat_sections = vec![section(1, 4.0, 16.0), section(2, 12.0, 20.0)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("overlapping repeat sections must be refused");
    assert!(
        error.to_string().contains("overlap"),
        "the refusal must name the overlap: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());

    let mut document = fixture.document();
    document.repeat_sections = vec![section(2, 16.0, 32.0), section(1, 4.0, 12.0)];
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("out-of-order repeat sections must be refused");
    assert!(
        error.to_string().contains("canonical order"),
        "the refusal must name the order: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn restore_canonicalizes_repeat_sections_and_rejects_overlap() {
    // Batch 572: restore sorts canonically; overlapping sets and
    // overlapping upserts are refused without touching the store.
    let fixture = CoreProjectLoadFixture::new("repeat-restore");
    assert!(fixture.core.restore_repeat_sections_json(
        "[{\"id\":2,\"start_beat\":16.0,\"end_beat\":32.0},\
         {\"id\":1,\"start_beat\":4.0,\"end_beat\":12.0}]"
    ));
    let sections: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.repeat_sections_json()).unwrap();
    let ids: Vec<u64> = sections
        .iter()
        .map(|section| section["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, vec![1, 2], "restore canonicalizes to timeline order");

    assert!(!fixture.core.restore_repeat_sections_json(
        "[{\"id\":1,\"start_beat\":4.0,\"end_beat\":16.0},\
         {\"id\":2,\"start_beat\":12.0,\"end_beat\":20.0}]"
    ));
    let sections: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.repeat_sections_json()).unwrap();
    assert_eq!(sections.len(), 2, "refused restore leaves the store intact");

    assert!(!fixture.core.upsert_repeat_section(3, 10.0, 18.0), "overlapping upsert refused");
    assert!(fixture.core.upsert_repeat_section(3, 32.0, 40.0), "touching upsert allowed");
    assert!(fixture.core.delete_repeat_section(3));
    assert!(!fixture.core.delete_repeat_section(3), "second delete is a no-op");
}

#[test]
fn repeat_section_edits_are_undo_recorded() {
    // Batch 573: upsert/delete/clear each record one repeat
    // history entry; undo/redo replay them at native depth 0.
    let fixture = CoreProjectLoadFixture::new("repeat-undo");
    let sections = |core: &crate::HirariCore| -> Vec<crate::project_contracts::RepeatSectionContract> {
        serde_json::from_str(&core.repeat_sections_json()).unwrap()
    };
    assert!(fixture.core.upsert_repeat_section(1, 4.0, 12.0));
    assert!(fixture.core.upsert_repeat_section(2, 16.0, 32.0));
    assert_eq!(sections(&fixture.core).len(), 2);

    fixture.core.undo();
    assert_eq!(sections(&fixture.core).len(), 1, "undo removes the last upsert");
    fixture.core.redo();
    assert_eq!(sections(&fixture.core).len(), 2, "redo restores it");

    assert!(fixture.core.delete_repeat_section(1));
    assert_eq!(sections(&fixture.core).len(), 1);
    fixture.core.undo();
    assert_eq!(sections(&fixture.core).len(), 2, "undo restores the deletion");

    assert!(fixture.core.clear_repeat_sections());
    assert!(sections(&fixture.core).is_empty(), "clear empties the table");
    assert!(!fixture.core.clear_repeat_sections(), "second clear is a no-op");
    fixture.core.undo();
    assert_eq!(sections(&fixture.core).len(), 2, "one undo restores the whole clear");
}

#[test]
fn authored_repeat_jumps_in_engine_chunk_plan() {
    // Batch 574: the published section window drives realtime
    // chunk planning — clamp at the boundary, jump once at the
    // end, fall through when latched, re-arm after a seek back.
    let fixture = CoreProjectLoadFixture::new("repeat-jump");
    let core = &fixture.core;
    assert!(core.upsert_repeat_section(1, 4.0, 12.0));
    let engine = core.engine_opt().expect("engine must exist");
    let state = engine.engine_block_state() as *mut std::ffi::c_void;
    assert!(!state.is_null(), "engine block state must exist");
    let start = core.beats_to_samples(4.0);
    let end = core.beats_to_samples(12.0);
    let restart = 1u64 << 32;
    unsafe {
        crate::engine_block_host::hirari_engine_block_set_playing(state, 1);
        crate::engine_block_host::hirari_engine_block_set_playhead(state, end - 100);
        let plan = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        assert_eq!(plan & 0xFFFF_FFFF, 100, "chunk stops at the repeat boundary");
        assert_eq!(plan & restart, 0);

        crate::engine_block_host::hirari_engine_block_set_playhead(state, end);
        let plan = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        assert_ne!(plan & restart, 0, "reaching the end requests the jump");
        assert_eq!(
            crate::engine_block_host::hirari_engine_block_playhead(state),
            start,
            "playhead rewound to the section start"
        );

        // Second pass: the latch lets the playhead fall through.
        crate::engine_block_host::hirari_engine_block_set_playhead(state, end);
        let plan = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        assert_eq!(plan & restart, 0, "latched section does not jump again");
        assert_eq!(plan & 0xFFFF_FFFF, 4096);

        // Seeking before the start re-arms the section.
        crate::engine_block_host::hirari_engine_block_set_playhead(state, start - 100);
        let _ = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        crate::engine_block_host::hirari_engine_block_set_playhead(state, end);
        let plan = crate::engine_block_host::hirari_engine_block_chunk_plan(state, 4096);
        assert_ne!(plan & restart, 0, "re-armed section jumps again");
        assert_eq!(crate::engine_block_host::hirari_engine_block_playhead(state), start);

        crate::engine_block_host::hirari_engine_block_set_playing(state, 0);
    }
}

#[test]
fn repeat_sections_round_trip_through_save_and_load() {
    // Batch 572: authored sections persist in the document and
    // restore on load; an empty table stays out of the file.
    let fixture = CoreProjectLoadFixture::new("repeat-roundtrip");
    assert!(fixture.core.upsert_repeat_section(1, 4.0, 12.0));
    assert!(fixture.core.upsert_repeat_section(2, 16.0, 32.0));
    let mut document = fixture.document();
    assert_eq!(document.repeat_sections.len(), 2, "snapshot carries the sections");
    document
        .save_atomic(&fixture.path)
        .expect("project with repeat sections must save");

    let mut legacy = fixture.document();
    legacy.repeat_sections.clear();
    let legacy_value = serde_json::to_value(&legacy).expect("document serializes");
    assert!(
        legacy_value.get("repeat_sections").is_none(),
        "empty table stays byte-identical for legacy files"
    );

    assert!(fixture.core.restore_repeat_sections_json("[]"));
    assert_eq!(fixture.core.repeat_sections_json(), "[]");
    assert!(
        fixture.core.load_project(&fixture.path),
        "project with repeat sections must load"
    );
    let sections: Vec<crate::project_contracts::RepeatSectionContract> =
        serde_json::from_str(&fixture.core.repeat_sections_json()).unwrap();
    assert_eq!(
        sections,
        vec![
            crate::project_contracts::RepeatSectionContract {
                id: 1,
                start_beat: 4.0,
                end_beat: 12.0,
            },
            crate::project_contracts::RepeatSectionContract {
                id: 2,
                start_beat: 16.0,
                end_beat: 32.0,
            },
        ]
    );
}

#[test]
fn drum_lane_name_overrides_persist_and_label_notes() {
    // Batch 602: custom drum lane names override the GM table
    // in labels + note JSON, persist through save/load, and
    // clear back to the GM entry; invalid sets are refused.
    let fixture = CoreProjectLoadFixture::new("drum-names");
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1");
    assert!(fixture.core.set_drum_lane_name(36, "Kick"));
    assert_eq!(fixture.core.drum_lane_label(36), "Kick");
    assert!(fixture.core.set_drum_lane_name(36, "My Kick"));
    assert_eq!(fixture.core.drum_lane_label(36), "My Kick");
    assert!(!fixture.core.set_drum_lane_name(37, &"x".repeat(65)), "overlong name refused");
    assert!(!fixture.core.restore_drum_lane_names_json(
        "[{\"pitch\":36,\"name\":\"A\"},{\"pitch\":36,\"name\":\"B\"}]"
    ), "duplicate pitches refused");

    let track = fixture.core.add_midi_track();
    assert_ne!(track, 0);
    fixture.core.set_midi_note(track, 36, 100, 0, 480);
    let json = fixture.core.midi_notes_json();
    assert!(json.contains("\"drum_lane\":\"My Kick\""), "note JSON uses override: {json}");

    let document = fixture.document();
    assert_eq!(document.drum_lane_names.len(), 1);
    document
        .save_atomic(&fixture.path)
        .expect("project with drum lane names must save");
    assert!(fixture.core.restore_drum_lane_names_json("[]"));
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1");
    assert!(fixture.core.load_project(&fixture.path), "project must load");
    assert_eq!(fixture.core.drum_lane_label(36), "My Kick", "override restored on load");

    assert!(fixture.core.set_drum_lane_name(36, "  "), "whitespace clears the override");
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1");
    assert!(!fixture.core.set_drum_lane_name(36, ""), "second clear is a no-op");
}

#[test]
fn drum_lane_edits_are_undo_recorded() {
    // Batch 603: set/clear record repeat-style history entries.
    let fixture = CoreProjectLoadFixture::new("drum-undo");
    assert!(fixture.core.set_drum_lane_name(36, "Kick"));
    assert_eq!(fixture.core.drum_lane_label(36), "Kick");
    fixture.core.undo();
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1", "undo removes the override");
    fixture.core.redo();
    assert_eq!(fixture.core.drum_lane_label(36), "Kick", "redo restores it");

    assert!(fixture.core.set_drum_lane_name(38, "Snarey"));
    assert!(fixture.core.set_drum_lane_name(36, "   "), "clearing records too");
    assert_eq!(fixture.core.drum_lane_label(36), "Bass Drum 1");
    fixture.core.undo();
    assert_eq!(fixture.core.drum_lane_label(36), "Kick", "undo restores the clear");
    assert_eq!(fixture.core.drum_lane_label(38), "Snarey");
}

#[test]
fn marker_range_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("marker-range-refused");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    for end_beat in [4.0, 2.0] {
        let mut document = fixture.document();
        document.markers = vec![crate::project_contracts::MarkerContract {
            id: 1,
            label: "Verse".to_string(),
            beat: 4.0,
            color: "#646496".to_string(),
            end_beat: Some(end_beat),
        }];
        let error = document
            .save_atomic(&fixture.path)
            .expect_err("a marker range with end <= beat must be refused");
        assert!(
            error.to_string().contains("invalid arrangement marker"),
            "the refusal must name the marker range: {error}"
        );
        assert!(!std::path::Path::new(&fixture.path).exists());
    }
}

#[test]
fn marker_range_survives_the_document_round_trip() {
    let fixture = CoreProjectLoadFixture::new("marker-range-roundtrip");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    let mut document = fixture.document();
    document.markers = vec![crate::project_contracts::MarkerContract {
        id: 1,
        label: "Verse".to_string(),
        beat: 4.0,
        color: "#646496".to_string(),
        end_beat: Some(12.0),
    }];
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    // The document writer pretty-prints, so the key carries a space.
    assert!(raw.contains("\"end_beat\": 12.0"), "ranged marker must serialize its end: {raw}");

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.markers.len(), 1);
    assert_eq!(loaded.markers[0].end_beat, Some(12.0));

    // A point marker omits the key entirely (legacy byte-stability), and
    // loading + resaving it reproduces the same bytes.
    let mut document = fixture.document();
    document.markers = vec![crate::project_contracts::MarkerContract {
        id: 1,
        label: "Verse".to_string(),
        beat: 4.0,
        color: "#646496".to_string(),
        end_beat: None,
    }];
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    let first_text = String::from_utf8_lossy(&first);
    assert!(
        !first_text.contains("end_beat"),
        "a point marker must not serialize an end_beat key: {first_text}"
    );
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.markers[0].end_beat, None);
    let second_path = fixture.directory.join("resaved-legacy.hirari").to_string_lossy().into_owned();
    loaded.save_atomic(&second_path).unwrap();
    let second = std::fs::read(&second_path).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&second),
        String::from_utf8_lossy(&first),
        "a legacy point marker must resave byte-for-byte"
    );
}

#[test]
fn marker_range_upsert_and_set_semantics() {
    let fixture = CoreProjectLoadFixture::new("marker-range-set");
    // The offline core seeds START/DEVELOPMENT markers; address id 7 only.
    let marker_seven = |core: &crate::HirariCore| {
        let markers: Vec<serde_json::Value> =
            serde_json::from_str(&core.markers_json()).unwrap();
        markers
            .into_iter()
            .find(|marker| marker["id"].as_u64() == Some(7))
            .expect("marker 7 must exist")
    };
    assert!(fixture
        .core
        .upsert_marker_with_end_beat(7, "Chorus", 4.0, "#646496", Some(12.0)));
    assert_eq!(marker_seven(&fixture.core)["end_beat"].as_f64(), Some(12.0));

    // An invalid end is refused and leaves the stored marker untouched.
    assert!(!fixture.core.set_marker_range(7, Some(4.0)));
    assert!(!fixture.core.set_marker_range(7, Some(2.0)));
    assert_eq!(marker_seven(&fixture.core)["end_beat"].as_f64(), Some(12.0));

    // Unknown ids are refused.
    assert!(!fixture.core.set_marker_range(999, Some(8.0)));
    assert!(!fixture.core.set_marker_range(999, None));

    // None clears the range back to a point marker.
    assert!(fixture.core.set_marker_range(7, None));
    let cleared = marker_seven(&fixture.core);
    assert!(cleared.get("end_beat").is_none(), "cleared marker must omit end_beat: {cleared:?}");

    // The point upsert is a whole-struct replace: it clears ranges too.
    assert!(fixture.core.set_marker_range(7, Some(12.0)));
    assert!(fixture.core.upsert_marker(7, "Chorus", 4.0, "#646496"));
    let cleared = marker_seven(&fixture.core);
    assert!(cleared.get("end_beat").is_none(), "point upsert must clear the range: {cleared:?}");
}

#[test]
fn marker_move_retimes_and_resizes_in_one_undo_step() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.upsert_marker_with_end_beat(7, "Chorus", 4.0, "#646496", Some(12.0)));
    let before = core.markers_json();

    // Unknown ids and invalid candidates refuse without touching the
    // table (an end at or before the start fails validation).
    assert!(!core.move_marker(999, 8.0, Some(16.0)));
    assert!(!core.move_marker(7, 8.0, Some(8.0)));
    assert!(!core.move_marker(7, -1.0, None));
    assert_eq!(core.markers_json(), before);

    // A no-op move records no history: the first undo below must reach
    // the real move, not a phantom entry.
    assert!(core.move_marker(7, 4.0, Some(12.0)));

    // Move preserves label/color and shifts an explicit end the caller
    // passes; one undo restores the pre-move table exactly, redo
    // reapplies it.
    assert!(core.move_marker(7, 8.0, Some(16.0)));
    let moved: Vec<serde_json::Value> = serde_json::from_str(&core.markers_json()).unwrap();
    let marker = moved
        .iter()
        .find(|marker| marker["id"].as_u64() == Some(7))
        .expect("marker 7 must survive the move");
    assert_eq!(marker["label"], "Chorus");
    assert_eq!(marker["beat"].as_f64(), Some(8.0));
    assert_eq!(marker["end_beat"].as_f64(), Some(16.0));
    core.undo();
    assert_eq!(
        core.markers_json(),
        before,
        "one undo must restore the pre-move marker table"
    );
    core.redo();
    let redone: Vec<serde_json::Value> = serde_json::from_str(&core.markers_json()).unwrap();
    assert_eq!(
        redone
            .iter()
            .find(|marker| marker["id"].as_u64() == Some(7))
            .and_then(|marker| marker["beat"].as_f64()),
        Some(8.0),
        "redo must reapply the move"
    );

    // Resize-only: same start, new end, also exactly one undo step.
    assert!(core.move_marker(7, 8.0, Some(20.0)));
    core.undo();
    let restored: Vec<serde_json::Value> = serde_json::from_str(&core.markers_json()).unwrap();
    assert_eq!(
        restored
            .iter()
            .find(|marker| marker["id"].as_u64() == Some(7))
            .and_then(|marker| marker["end_beat"].as_f64()),
        Some(16.0),
        "one undo must restore the pre-resize end"
    );
}

#[test]
fn marker_rename_preserves_row_and_undoes_in_one_step() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.upsert_marker_with_end_beat(7, "Chorus", 4.0, "#123456", Some(12.0)));
    assert!(core.upsert_marker(8, "Verse", 20.0, "#abcdef"));
    let before = core.markers_json();
    let marker_json = |core: &crate::HirariCore, id: u64| {
        let markers: Vec<serde_json::Value> = serde_json::from_str(&core.markers_json()).unwrap();
        markers
            .into_iter()
            .find(|marker| marker["id"].as_u64() == Some(id))
            .expect("seeded marker must exist")
    };

    // Unknown ids and invalid labels refuse without touching the table.
    assert!(!core.rename_marker(999, "Nope"));
    assert!(!core.rename_marker(7, "   "));
    assert!(!core.rename_marker(7, &"x".repeat(129)));
    assert!(!core.rename_marker(7, "Bad\0Name"));
    assert_eq!(core.markers_json(), before);

    // Rename preserves beat, end and color exactly as stored; the
    // neighbouring marker is untouched.
    assert!(core.rename_marker(7, "Refrain"));
    let renamed = marker_json(&core, 7);
    assert_eq!(renamed["label"], "Refrain");
    assert_eq!(renamed["beat"].as_f64(), Some(4.0));
    assert_eq!(renamed["end_beat"].as_f64(), Some(12.0));
    assert_eq!(renamed["color"], "#123456");
    assert_eq!(marker_json(&core, 8)["label"], "Verse");

    // One undo step restores the pre-rename table; redo reapplies.
    core.undo();
    assert_eq!(
        core.markers_json(),
        before,
        "one undo must restore the pre-rename marker table"
    );
    core.redo();
    assert_eq!(marker_json(&core, 7)["label"], "Refrain");

    // A same-label rename records no phantom entry: the next undo
    // still reaches the pre-rename table.
    assert!(core.rename_marker(7, "Refrain"));
    core.undo();
    assert_eq!(core.markers_json(), before);

    // Duplicate labels are allowed (validation has no uniqueness rule).
    assert!(core.rename_marker(8, "Chorus"));
    assert_eq!(marker_json(&core, 7)["label"], "Chorus");
    assert_eq!(marker_json(&core, 8)["label"], "Chorus");
}

/// Drains any native steps a fresh core already holds so the marker
/// depth assertions below are deterministic (markers are seeded after
/// the drain, so the drain cannot consume marker history).
fn drain_native_history(core: &crate::HirariCore) {
    for _ in 0..64 {
        if core.undo_depth() == 0 {
            break;
        }
        core.undo();
    }
    assert_eq!(core.undo_depth(), 0, "drain must reach native depth 0");
}

/// Seeds the bundled-group baseline table (the fresh-core START and
/// DEVELOPMENT rows plus markers 7 and 8) through the restore path,
/// which records no marker history — the grouped-edit tests below then
/// measure only the moves they make, exactly as a loaded project's
/// table starts with cleared histories. Returns the seeded table.
fn seed_marker_table_without_history(core: &crate::HirariCore) -> String {
    assert!(core.restore_markers_json(
        "[{\"id\":1,\"label\":\"START\",\"beat\":0.0,\"color\":\"#646496\"},\
         {\"id\":2,\"label\":\"DEVELOPMENT\",\"beat\":32.0,\"color\":\"#966464\"},\
         {\"id\":7,\"label\":\"Chorus\",\"beat\":4.0,\"color\":\"#646496\"},\
         {\"id\":8,\"label\":\"Verse\",\"beat\":20.0,\"color\":\"#abcdef\"}]"
    ));
    assert!(
        core.marker_history.lock().unwrap().is_empty(),
        "restore seeding must record no marker history"
    );
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
    core.markers_json()
}

/// Commits exactly one native undo step (a tempo change inside a named
/// transaction), so subsequent marker moves are stamped with the new
/// depth.
fn seed_one_native_step(core: &crate::HirariCore) {
    let depth_before = core.undo_depth();
    core.begin_undo_transaction("Marker Native Depth Seed");
    assert!(
        core.set_tempo(core.get_tempo() + 1.0),
        "seed tempo change must apply"
    );
    assert!(
        core.end_undo_transaction(),
        "seed transaction must commit one entry"
    );
    assert_eq!(
        core.undo_depth(),
        depth_before + 1,
        "seed must add exactly one native depth"
    );
}

#[test]
fn marker_moves_at_one_native_depth_undo_as_one_consumed_group() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let _ = seed_marker_table_without_history(&core);
    seed_one_native_step(&core);
    let before_moves = core.markers_json();

    assert!(core.move_marker(7, 8.0, None));
    assert!(core.move_marker(8, 24.0, None));
    let after_moves = core.markers_json();
    assert_ne!(after_moves, before_moves);

    // One bundled undo reverts both moves and consumes the whole
    // group: nothing stays in marker history to resurrect later.
    core.undo();
    assert_eq!(
        core.markers_json(),
        before_moves,
        "one bundled undo must revert both moves"
    );
    assert!(
        core.marker_history.lock().unwrap().is_empty(),
        "bundled undo must consume the marker group"
    );
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 2);

    // A further undo leaves the table exactly as the bundled undo left
    // it (regression: the unconsumed first move used to resurrect here
    // when its sibling was popped at depth 0).
    core.undo();
    assert_eq!(
        core.markers_json(),
        before_moves,
        "second undo must not resurrect an undone move"
    );

    // One bundled redo restores the latest entry's table, i.e. both
    // moves, and returns the group to history.
    let redo: serde_json::Value = serde_json::from_str(&core.redo_diagnostic_json()).unwrap();
    assert_eq!(redo["ok"], serde_json::json!(true), "redo twin must succeed: {redo}");
    assert_eq!(
        core.markers_json(),
        after_moves,
        "bundled redo must restore the second move too"
    );
    assert_eq!(core.marker_history.lock().unwrap().len(), 2);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());

    // The diagnostic undo twin consumes the group the same way, and a
    // following plain undo still does not resurrect anything.
    let undo: serde_json::Value = serde_json::from_str(&core.undo_diagnostic_json()).unwrap();
    assert_eq!(undo["ok"], serde_json::json!(true), "undo twin must succeed: {undo}");
    assert_eq!(core.markers_json(), before_moves);
    core.undo();
    assert_eq!(
        core.markers_json(),
        before_moves,
        "no resurrection after diagnostic bundled undo"
    );
}

#[test]
fn marker_single_move_at_native_depth_bundled_undo_redo_unchanged() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let _ = seed_marker_table_without_history(&core);
    seed_one_native_step(&core);
    let before = core.markers_json();

    assert!(core.move_marker(7, 8.0, None));
    let after = core.markers_json();
    assert_ne!(after, before);

    core.undo();
    assert_eq!(core.markers_json(), before, "bundled undo must restore the pre-move table");
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);

    core.redo();
    assert_eq!(core.markers_json(), after, "bundled redo must reapply the move");
    assert_eq!(core.marker_history.lock().unwrap().len(), 1);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

#[test]
fn marker_moves_at_depth_zero_undo_redo_sequentially() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let table0 = seed_marker_table_without_history(&core);

    assert!(core.move_marker(7, 8.0, None));
    let table1 = core.markers_json();
    assert!(core.move_marker(8, 24.0, None));
    let table2 = core.markers_json();
    assert_eq!(core.undo_depth(), 0, "marker moves must not add native depth");

    // Depth-0 entries keep the sequential pop semantics: one entry per
    // undo/redo press, in reverse/forward order.
    core.undo();
    assert_eq!(core.markers_json(), table1);
    core.undo();
    assert_eq!(core.markers_json(), table0);
    core.redo();
    assert_eq!(core.markers_json(), table1);
    core.redo();
    assert_eq!(core.markers_json(), table2);
}

#[test]
fn marker_new_native_edit_at_reused_depth_does_not_restore_stale_group() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let before_moves = seed_marker_table_without_history(&core);
    seed_one_native_step(&core);
    assert!(core.move_marker(7, 8.0, None));
    assert!(core.move_marker(8, 24.0, None));

    // Bundled undo consumes the group at this depth.
    core.undo();
    assert_eq!(core.markers_json(), before_moves);
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 2);

    // A new native edit reuses the same numeric depth. The upsert that
    // follows is a recorded marker edit at that depth (round-34 P2-1):
    // recording it clears the stale redo group, and undoing the new
    // native step undoes the upsert as its own one-entry bundled
    // group — the consumed moves stay undone throughout.
    seed_one_native_step(&core);
    assert!(core.upsert_marker(9, "Bridge", 40.0, "#abcdef"));
    let with_upsert = core.markers_json();
    assert!(
        core.marker_redo_history.lock().unwrap().is_empty(),
        "the recorded upsert must drop the stale redo group"
    );
    core.undo();
    assert_eq!(
        core.markers_json(),
        before_moves,
        "undo at a reused depth must undo the upsert, not resurrect the stale moves"
    );
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);
    core.redo();
    assert_eq!(
        core.markers_json(),
        with_upsert,
        "redo at a reused depth must reapply only the upsert"
    );
}

/// Round-34 P2-1: every marker mutator records one history entry, so
/// at native depth 0 (sequential pops) undo/redo walk the edits in
/// strict chronological order. Declared sequence from the seeded
/// table t0: move 7 (t1) -> upsert 9 (t2) -> delete 8 (t3) ->
/// set-range 7 (t4); four undos return t3, t2, t1, t0 and four redos
/// replay t1..t4. Before this fix only the move recorded, so the
/// first undo wholesale-installed its pre-move table and the upsert
/// vanished (and the delete would have resurrected).
#[test]
fn marker_mutators_undo_redo_chronologically_at_depth_zero() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let t0 = seed_marker_table_without_history(&core);

    assert!(core.move_marker(7, 8.0, None));
    let t1 = core.markers_json();
    assert!(core.upsert_marker(9, "Bridge", 40.0, "#abcdef"));
    let t2 = core.markers_json();
    assert!(core.delete_marker(8));
    let t3 = core.markers_json();
    assert!(core.set_marker_range(7, Some(16.0)));
    let t4 = core.markers_json();
    for (label, table) in [("t1", &t1), ("t2", &t2), ("t3", &t3), ("t4", &t4)] {
        assert_ne!(*table, t0, "{label} must differ from the seeded table");
    }
    assert_eq!(core.marker_history.lock().unwrap().len(), 4);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());

    // An identical rewrite mutates nothing and mints no phantom entry:
    // the next undo still reaches the set-range step.
    assert!(core.upsert_marker(9, "Bridge", 40.0, "#abcdef"));
    assert_eq!(core.markers_json(), t4);
    assert_eq!(core.marker_history.lock().unwrap().len(), 4);

    core.undo();
    assert_eq!(core.markers_json(), t3, "undo 1 must revert only the set-range");
    core.undo();
    assert_eq!(core.markers_json(), t2, "undo 2 must restore the deleted marker");
    core.undo();
    assert_eq!(core.markers_json(), t1, "undo 3 must remove the upserted marker");
    core.undo();
    assert_eq!(core.markers_json(), t0, "undo 4 must revert the move");

    core.redo();
    assert_eq!(core.markers_json(), t1, "redo 1 must reapply the move");
    core.redo();
    assert_eq!(core.markers_json(), t2, "redo 2 must reapply the upsert");
    core.redo();
    assert_eq!(core.markers_json(), t3, "redo 3 must reapply the delete");
    core.redo();
    assert_eq!(core.markers_json(), t4, "redo 4 must reapply the set-range");
}

/// Round-34 P2-1 (redo side): a recorded mutation after an undo
/// branches away from the undone future — it clears marker redo, so
/// the following redo neither resurrects the undone edit nor erases
/// the new one. Exercised for upsert, delete and set-range in turn;
/// refusals and identical rewrites are not mutations and keep the
/// armed redo alive.
#[test]
fn marker_mutation_after_undo_clears_redo_without_resurrecting() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let t0 = seed_marker_table_without_history(&core);

    assert!(core.move_marker(7, 8.0, None));
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);

    // Upsert branch: redo cleared, redo is a no-op over the new table.
    assert!(core.upsert_marker(9, "Bridge", 40.0, "#abcdef"));
    let t_upsert = core.markers_json();
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
    core.redo();
    assert_eq!(
        core.markers_json(),
        t_upsert,
        "redo must not resurrect the undone move or erase the upsert"
    );

    // A refused delete is not a mutation: the armed redo survives it.
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert!(!core.delete_marker(999));
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);
    core.redo();
    assert_eq!(core.markers_json(), t_upsert);

    // Delete branch.
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert!(core.delete_marker(8));
    let t_delete = core.markers_json();
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
    core.redo();
    assert_eq!(core.markers_json(), t_delete);

    // Set-range branch.
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert!(core.set_marker_range(7, Some(12.0)));
    let t_range = core.markers_json();
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
    core.redo();
    assert_eq!(core.markers_json(), t_range);

    // An identical rewrite is not a mutation either: redo survives.
    core.undo();
    assert_eq!(core.markers_json(), t0);
    assert!(core.upsert_marker(7, "Chorus", 4.0, "#646496"));
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 1);
    core.redo();
    assert_eq!(core.markers_json(), t_range);
}

/// The restore path is the load/rollback boundary and must stay
/// unrecorded (round-34 P2-1): `restore_markers_json` replaces the
/// table without minting or clearing history — load finalize and
/// `new_project` own clearing, and project rollback restores the
/// captured histories around this call.
#[test]
fn marker_restore_json_records_no_history() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.restore_markers_json(
        "[{\"id\":7,\"label\":\"Chorus\",\"beat\":4.0,\"color\":\"#646496\"}]"
    ));
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert!(core.marker_redo_history.lock().unwrap().is_empty());

    // The mutator boundary records from here on; a later restore
    // still neither records nor clears that entry.
    assert!(core.upsert_marker(8, "Verse", 20.0, "#abcdef"));
    assert_eq!(core.marker_history.lock().unwrap().len(), 1);
    assert!(core.restore_markers_json(
        "[{\"id\":7,\"label\":\"Chorus\",\"beat\":4.0,\"color\":\"#646496\"}]"
    ));
    assert_eq!(core.marker_history.lock().unwrap().len(), 1);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

/// Round-35 P2-1 (pure trim): marker trimming drains exactly to
/// the cap from the oldest end, regardless of `depth_after` group
/// boundaries. A partially drained oldest group keeps its surviving
/// entries (they still bundle on undo, installing the earliest
/// survivor's `before`); only entries past the cap are gone. The
/// former sole-group partial drain is subsumed by this uniform rule.
#[test]
fn marker_history_trim_drains_exactly_to_cap() {
    let entry = |depth_after: u32| crate::MarkerHistoryEntry {
        depth_after,
        before: Vec::new(),
        after: Vec::new(),
    };
    let depths = |history: &[crate::MarkerHistoryEntry]| {
        history
            .iter()
            .map(|entry| entry.depth_after)
            .collect::<Vec<_>>()
    };

    // Excess 1 straddles the oldest group of 2: exactly one entry
    // drains, leaving one survivor of that group at the cap.
    let mut history: Vec<_> = [1, 1, 2, 2, 2, 3].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 5);
    assert_eq!(depths(&history), [1, 2, 2, 2, 3]);

    // Excess 1 exactly equals the oldest group: lands on the cap.
    let mut history: Vec<_> = [1, 2, 2, 3, 3].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 4);
    assert_eq!(depths(&history), [2, 2, 3, 3]);

    // A sole group over the cap drains oldest-first to the cap.
    let mut history: Vec<_> = [7, 7, 7, 7, 7, 7].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 4);
    assert_eq!(depths(&history), [7, 7, 7, 7]);

    // Round-35 P2-1 trigger: 20 depth-1 entries + 1 depth-2 entry at
    // cap 8 keeps the 7 newest depth-1 entries plus the depth-2
    // entry. Whole-group draining would leave only the depth-2 entry.
    let mut history: Vec<_> = (0..20).map(|_| entry(1)).collect();
    history.push(entry(2));
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 8);
    assert_eq!(depths(&history), [1, 1, 1, 1, 1, 1, 1, 2]);

    // Under the cap (and at cap 0) the rule is total.
    let mut history: Vec<_> = [1, 2].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 8);
    assert_eq!(depths(&history), [1, 2]);
    let mut history: Vec<_> = [1, 2, 2].into_iter().map(entry).collect();
    crate::HirariCore::trim_marker_history_to_cap(&mut history, 0);
    assert!(history.is_empty());
}

/// Round-34 P3-11 (pure trim): chord entries are depth-0 pop-only,
/// so trimming drains the oldest entries freely to the cap.
#[test]
fn chord_history_trim_drains_oldest_entries() {
    let chord = |tick: u64| crate::harmonic::ChordEvent {
        tick,
        root: 60,
        intervals: vec![0, 4, 7],
        name: format!("C{tick}"),
    };
    let entry = |tick: u64| crate::ChordHistoryEntry {
        depth_after: 0,
        before: vec![chord(tick)],
        after: vec![chord(tick + 100)],
    };

    let mut history: Vec<_> = (0..6).map(entry).collect();
    crate::HirariCore::trim_chord_history_to_cap(&mut history, 4);
    let remaining: Vec<u64> = history
        .iter()
        .map(|entry| entry.before[0].tick)
        .collect();
    assert_eq!(remaining, [2, 3, 4, 5], "oldest two entries must be gone");

    let mut history: Vec<_> = (0..2).map(entry).collect();
    crate::HirariCore::trim_chord_history_to_cap(&mut history, 8);
    assert_eq!(history.len(), 2, "under-cap history stays untouched");
}

/// Round-34 P3-11: recording past the undo-depth cap (8 here, via
/// the live setter seam) trims the marker stack oldest-first; undo
/// walks exactly the surviving entries and redo restores them, with
/// the redo stack bounded by the same entries it came from.
#[test]
fn marker_history_is_trimmed_to_undo_depth_cap() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.set_undo_max_depth(8), "live setter must apply");
    assert_eq!(core.undo_max_depth(), 8);
    let mut tables = vec![seed_marker_table_without_history(&core)];

    for step in 0..12 {
        assert!(core.move_marker(7, 5.0 + f64::from(step), None));
        tables.push(core.markers_json());
    }
    let history = core.marker_history.lock().unwrap();
    assert_eq!(history.len(), 8, "marker history must stop at the cap");
    assert_eq!(
        serde_json::to_string(&history[0].before).unwrap(),
        tables[4],
        "the four oldest entries must be trimmed away"
    );
    drop(history);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());

    // Eight undos walk the surviving entries back to tables[4]; a
    // ninth is inert because the trimmed entries are gone for good.
    for expected in (4..12).rev() {
        core.undo();
        assert_eq!(core.markers_json(), tables[expected]);
    }
    core.undo();
    assert_eq!(core.markers_json(), tables[4]);
    assert_eq!(
        core.marker_redo_history.lock().unwrap().len(),
        8,
        "redo holds exactly the entries undo moved out of the capped history"
    );

    for expected in 5..=12 {
        core.redo();
        assert_eq!(core.markers_json(), tables[expected]);
    }
    assert_eq!(core.marker_history.lock().unwrap().len(), 8);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

/// Round-35 P2-1 (group boundary, integrated): nine marker moves in
/// three native-depth groups of 2/2/5 against a cap of 8 drain
/// exactly one oldest entry, partially draining the depth-1 group;
/// bundled undo/redo then walk the survivors exactly.
#[test]
fn marker_history_trim_partially_drains_oldest_group() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.set_undo_max_depth(8), "live setter must apply");
    let _ = seed_marker_table_without_history(&core);

    seed_one_native_step(&core);
    assert!(core.move_marker(7, 8.0, None));
    let after_first_depth1_move = core.markers_json();
    assert!(core.move_marker(8, 24.0, None));
    let after_first_group = core.markers_json();

    seed_one_native_step(&core);
    assert!(core.move_marker(7, 10.0, None));
    assert!(core.move_marker(8, 26.0, None));
    let after_second_group = core.markers_json();

    seed_one_native_step(&core);
    assert!(core.move_marker(7, 12.0, None));
    assert!(core.move_marker(8, 28.0, None));
    assert!(core.move_marker(7, 14.0, None));
    assert!(core.move_marker(8, 30.0, None));
    assert!(core.move_marker(7, 16.0, None));
    let after_third_group = core.markers_json();

    let history = core.marker_history.lock().unwrap();
    let depths: Vec<u32> = history
        .iter()
        .map(|entry| entry.depth_after)
        .collect();
    assert_eq!(
        depths,
        [1, 2, 2, 3, 3, 3, 3, 3],
        "trim must drain exactly to the cap, not a whole group past it"
    );
    drop(history);

    core.undo();
    assert_eq!(core.markers_json(), after_second_group);
    core.undo();
    assert_eq!(core.markers_json(), after_first_group);
    // Undoing the depth-1 native step bundles its one survivor,
    // installing that survivor's `before`: the trimmed first move
    // (marker 7 to beat 8) stays applied, the survivor's move
    // (marker 8 to beat 24) is undone.
    core.undo();
    assert_eq!(core.markers_json(), after_first_depth1_move);
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 8);

    core.redo();
    assert_eq!(core.markers_json(), after_first_group);
    core.redo();
    assert_eq!(core.markers_json(), after_second_group);
    core.redo();
    assert_eq!(core.markers_json(), after_third_group);
    assert_eq!(core.marker_history.lock().unwrap().len(), 8);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

/// Poisons a mutex by panicking while holding its guard (dev/test
/// profiles unwind; release is panic=abort so this is test-only).
fn poison_test_mutex<T>(mutex: &std::sync::Mutex<T>) {
    // Dev/test profiles unwind (release is panic=abort), so a panic
    // while holding the guard poisons it for real.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = mutex.lock().unwrap();
        panic!("intentional poison for marker history parity test");
    }));
}

#[test]
fn marker_record_with_poisoned_history_preserves_redo() {
    // Round-35 P3: a dropped snapshot (poisoned history lock) must
    // not clear the redo stack — recording nothing destroys nothing.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let _seeded = seed_marker_table_without_history(&core);
    assert!(core.move_marker(7, 8.0, None));
    core.undo();
    assert_eq!(
        core.marker_redo_history.lock().unwrap().len(),
        1,
        "seed: one redo entry armed"
    );
    poison_test_mutex(&core.marker_history);
    assert!(core.move_marker(7, 12.0, None), "the edit itself applies");
    assert_eq!(
        core.marker_redo_history.lock().unwrap().len(),
        1,
        "poisoned history drops the snapshot but must preserve redo"
    );
}

#[test]
fn chord_record_with_poisoned_history_preserves_redo() {
    // Round-35 P3 chord parity (batch 410 markers): a dropped
    // snapshot (poisoned chord_history) must not clear chord redo.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
    assert!(core.move_chord_event(0, 480));
    core.undo();
    assert_eq!(
        core.chord_redo_history.lock().unwrap().len(),
        1,
        "seed: one chord redo entry armed"
    );
    poison_test_mutex(&core.chord_history);
    // After the undo the chord is back at tick 0; moving it applies
    // the edit (its snapshot recording is what the poison drops).
    assert!(core.move_chord_event(0, 960), "the edit itself applies");
    assert_eq!(
        core.chord_redo_history.lock().unwrap().len(),
        1,
        "poisoned history drops the snapshot but must preserve redo"
    );
}

#[test]
fn chord_diagnostic_undo_with_poisoned_track_restores_entry_and_reports_failure() {
    // Round-35 P3 chord parity: install failure at depth 0 returns
    // the entry to history and reports chord_undo_restore_failed
    // instead of ok:true over a stack-hop that did not happen.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
    assert!(core.move_chord_event(0, 480));
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = core.chord_track.lock_recover();
        panic!("intentional poison for chord install failure");
    }));
    let result: serde_json::Value =
        serde_json::from_str(&core.undo_diagnostic_json()).unwrap();
    assert_eq!(result["ok"], false, "diagnostic undo: {result}");
    assert_eq!(result["code"], "chord_undo_restore_failed");
    assert_eq!(result["retryable"], true);
    assert_eq!(
        core.chord_history.lock().unwrap().len(),
        2,
        "failed install must return the entry to chord history"
    );
    assert_eq!(
        core.chord_redo_history.lock().unwrap().len(),
        0,
        "failed install must not stack-hop into redo"
    );
}

#[test]
fn marker_group_undo_with_poisoned_table_restores_group_and_purged_redo() {
    // Round-35 P3: install failure inside the bundled-group undo
    // restores both the popped group (to history) and the
    // same-depth redo entries purged for it (to redo) — nothing is
    // lost, mirroring comping's restore-on-failure.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    let _seeded = seed_marker_table_without_history(&core);
    seed_one_native_step(&core);
    assert!(core.move_marker(7, 8.0, None));
    // A branched-future redo entry at the same depth (as if an
    // earlier undo/redo round-trip left one): the group undo would
    // purge it on success — on install failure it must come back.
    let stale = core.marker_history.lock().unwrap().last().unwrap().clone();
    core.marker_redo_history.lock().unwrap().push(stale);
    // `markers` is a RevisionedMutex: poison its inner mutex by
    // panicking while holding a recovering guard.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = core.markers.lock_recover();
        panic!("intentional poison for marker table install failure");
    }));
    core.undo();
    assert_eq!(
        core.marker_history.lock().unwrap().len(),
        1,
        "failed install must restore the group to history"
    );
    assert_eq!(
        core.marker_redo_history.lock().unwrap().len(),
        1,
        "failed install must restore the purged same-depth redo entry"
    );
}

#[test]
#[test]
fn project_rollback_capture_restores_seeded_project() {
    // Round-36 P3: the public capture/restore pair (template starter
    // transaction) snapshots the outgoing project and restores it
    // verbatim after a destructive new_project.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let track = core.add_audio_track();
    assert_ne!(track, 0);
    assert!(core.set_track_name(track, "KeepMe"));
    assert!(core.upsert_marker(7, "Chorus", 4.0, "#646496"));
    let markers_before = core.markers_json();
    let capture = core
        .capture_project_rollback()
        .expect("capture must succeed with an engine attached");
    core.new_project();
    assert_ne!(
        core.markers_json(),
        markers_before,
        "new_project must clear the seeded markers before restore"
    );
    assert!(core.restore_project_rollback(&capture));
    assert_eq!(core.markers_json(), markers_before);
    assert!(
        core.get_project_layout_json().contains("KeepMe"),
        "restored project must carry the seeded track"
    );
}

/// Round-35 P2-1 (integrated trigger): cap 8 with 20 moves at native
/// depth 1 followed by one move at depth 2 keeps 8 entries (7 depth-1
/// survivors + the depth-2 entry) instead of draining all 20 depth-1
/// entries. Undoing the depth-2 step bundles the depth-2 entry;
/// undoing the depth-1 step bundles the surviving depth-1 entries,
/// installing the earliest survivor's `before` — the thirteen
/// trimmed-away earliest moves stay applied, as under any cap trim.
#[test]
fn marker_history_trim_p2_1_trigger_keeps_surviving_depth1_group() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.set_undo_max_depth(8), "live setter must apply");
    let seeded = seed_marker_table_without_history(&core);
    let mut tables = vec![seeded.clone()];

    seed_one_native_step(&core);
    for step in 0..20 {
        assert!(core.move_marker(7, 5.0 + f64::from(step), None));
        tables.push(core.markers_json());
    }

    seed_one_native_step(&core);
    assert!(core.move_marker(7, 25.0, None));
    let after_depth2_move = core.markers_json();

    let history = core.marker_history.lock().unwrap();
    let depths: Vec<u32> = history
        .iter()
        .map(|entry| entry.depth_after)
        .collect();
    assert_eq!(
        depths,
        [1, 1, 1, 1, 1, 1, 1, 2],
        "recording the depth-2 move must drain exactly one oldest entry"
    );
    assert_eq!(
        serde_json::to_string(&history[0].before).unwrap(),
        tables[13],
        "the earliest survivor is the 14th depth-1 move"
    );
    drop(history);

    // Native undo of the depth-2 step bundles the depth-2 entry.
    core.undo();
    assert_eq!(core.markers_json(), tables[20]);

    // Native undo of the depth-1 step bundles the seven survivors,
    // installing the earliest survivor's `before` (tables[13]). The
    // thirteen trimmed-away earliest moves remain applied — declared
    // cap semantics, not a resurrection of the seeded table.
    core.undo();
    assert_eq!(core.markers_json(), tables[13]);
    assert_ne!(core.markers_json(), seeded);
    assert!(core.marker_history.lock().unwrap().is_empty());
    assert_eq!(core.marker_redo_history.lock().unwrap().len(), 8);

    core.redo();
    assert_eq!(core.markers_json(), tables[20]);
    core.redo();
    assert_eq!(core.markers_json(), after_depth2_move);
    assert_eq!(core.marker_history.lock().unwrap().len(), 8);
    assert!(core.marker_redo_history.lock().unwrap().is_empty());
}

/// Round-34 P3-11: `add_chord_event` (the former inline recorder)
/// trims through the shared recorder at the undo-depth cap; undo
/// walks the surviving entries and redo restores them within cap.
#[test]
fn chord_history_is_trimmed_to_undo_depth_cap() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    drain_native_history(&core);
    assert!(core.set_undo_max_depth(8), "live setter must apply");
    assert_eq!(core.undo_max_depth(), 8);
    assert_eq!(core.undo_depth(), 0, "chord adds must not add native depth");
    let mut tables = vec![core.chord_track_json()];

    for step in 0..12 {
        assert!(core.add_chord_event(
            480 * u64::from(step as u32 + 1),
            60,
            vec![0, 4, 7],
            &format!("C{}", step + 1),
        ));
        tables.push(core.chord_track_json());
    }
    let history = core.chord_history.lock().unwrap();
    assert_eq!(history.len(), 8, "chord history must stop at the cap");
    assert_eq!(
        serde_json::to_string(&history[0].before).unwrap(),
        tables[4],
        "the four oldest entries must be trimmed away"
    );
    drop(history);
    assert!(core.chord_redo_history.lock().unwrap().is_empty());

    for expected in (4..12).rev() {
        core.undo();
        assert_eq!(core.chord_track_json(), tables[expected]);
    }
    core.undo();
    assert_eq!(core.chord_track_json(), tables[4]);
    assert_eq!(
        core.chord_redo_history.lock().unwrap().len(),
        8,
        "redo holds exactly the entries undo moved out of the capped history"
    );

    for expected in 5..=12 {
        core.redo();
        assert_eq!(core.chord_track_json(), tables[expected]);
    }
    assert_eq!(core.chord_history.lock().unwrap().len(), 8);
    assert!(core.chord_redo_history.lock().unwrap().is_empty());
}

fn groove_contract(id: u32) -> crate::project_contracts::GrooveMapContract {
    crate::project_contracts::GrooveMapContract {
        id,
        name: format!("Groove {id}"),
        points: vec![
            crate::project_contracts::GroovePointContract {
                source_tick: 0,
                tick_offset: 10,
                velocity_mult: 1.0,
            },
            crate::project_contracts::GroovePointContract {
                source_tick: 960,
                tick_offset: -20,
                velocity_mult: 1.5,
            },
        ],
        length_ticks: 0,
    }
}

#[test]
fn groove_templates_survive_document_and_core_round_trip() {
    let fixture = CoreProjectLoadFixture::new("groove-roundtrip");
    let mut wrapped = groove_contract(3);
    wrapped.length_ticks = 3_840;
    assert!(fixture.core.upsert_groove(groove_contract(1)));
    assert!(fixture.core.upsert_groove(wrapped.clone()));

    let document = fixture.document();
    assert_eq!(
        document.groove_templates.iter().map(|g| g.id).collect::<Vec<_>>(),
        vec![1, 3],
        "the snapshot must carry templates in canonical id order"
    );
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(raw.contains("groove_templates"), "templates must serialize: {raw}");

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.groove_templates, document.groove_templates);
    assert_eq!(loaded.groove_templates[1].length_ticks, 3_840);

    // Hydration through a fresh Core restores the mirror.
    fixture.core.load_project_v2(&fixture.path).unwrap();
    let grooves: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.grooves_json()).unwrap();
    assert_eq!(grooves.len(), 2);
    assert_eq!(grooves[0]["id"].as_u64(), Some(1));
    assert_eq!(grooves[1]["id"].as_u64(), Some(3));
    assert_eq!(grooves[1]["length_ticks"].as_u64(), Some(3_840));
    assert_eq!(grooves[1]["points"][0]["tick_offset"].as_i64(), Some(10));
}

#[test]
fn groove_templates_legacy_document_is_byte_identical_without_key() {
    let fixture = CoreProjectLoadFixture::new("groove-legacy");
    let document = fixture.document();
    assert!(document.groove_templates.is_empty());
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    assert!(
        !String::from_utf8_lossy(&first).contains("groove_templates"),
        "an empty template library must not serialize a key"
    );
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    let second_path = fixture
        .directory
        .join("resaved-legacy.hirari")
        .to_string_lossy()
        .into_owned();
    loaded.save_atomic(&second_path).unwrap();
    assert_eq!(std::fs::read(&second_path).unwrap(), first);
}

#[test]
fn groove_restore_canonicalizes_id_order() {
    let fixture = CoreProjectLoadFixture::new("groove-restore-order");
    assert!(fixture.core.restore_grooves_json(
        "[{\"id\":3,\"name\":\"C\",\"points\":[{\"source_tick\":0,\"tick_offset\":5,\"velocity_mult\":1.0}]},\
         {\"id\":1,\"name\":\"A\",\"points\":[{\"source_tick\":0,\"tick_offset\":-5}]}]"
    ));
    let grooves: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.grooves_json()).unwrap();
    let ids: Vec<u64> = grooves.iter().map(|g| g["id"].as_u64().unwrap()).collect();
    assert_eq!(ids, vec![1, 3]);
    // Legacy points without velocity_mult restore with the default 1.0.
    assert_eq!(grooves[0]["points"][0]["velocity_mult"].as_f64(), Some(1.0));
    // A duplicate tick inside one template is refused whole.
    assert!(!fixture.core.restore_grooves_json(
        "[{\"id\":9,\"name\":\"bad\",\"points\":[{\"source_tick\":0,\"tick_offset\":0},{\"source_tick\":0,\"tick_offset\":1}]}]"
    ));
    let after: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.grooves_json()).unwrap();
    assert_eq!(after.len(), 2, "a refused restore must leave the store untouched");
}

#[test]
fn groove_upsert_enforces_the_aggregate_point_limit() {
    let fixture = CoreProjectLoadFixture::new("groove-upsert-total");
    let big = |id: u32, count: u64| crate::project_contracts::GrooveMapContract {
        id,
        name: format!("Big {id}"),
        points: (0..count)
            .map(|source_tick| crate::project_contracts::GroovePointContract {
                source_tick,
                tick_offset: 0,
                velocity_mult: 1.0,
            })
            .collect(),
        length_ticks: 0,
    };
    assert!(fixture.core.upsert_groove(big(1, 600_000)));
    assert!(
        !fixture.core.upsert_groove(big(2, 400_001)),
        "a second template pushing the table past 1M points must be refused"
    );
    assert!(
        fixture.core.groove_template(2).is_none(),
        "the refused template must not be stored"
    );
    // Replacing frees the old template's points first.
    assert!(fixture.core.upsert_groove(big(1, 400_000)));
    assert!(
        fixture.core.upsert_groove(big(2, 600_000)),
        "exactly 1M total points is admitted"
    );
    assert!(
        !fixture.core.upsert_groove(big(2, 600_001)),
        "growing a stored template past the aggregate limit must be refused"
    );
    assert_eq!(
        fixture.core.groove_template(2).unwrap().points.len(),
        600_000,
        "a refused replace leaves the stored template untouched"
    );
}

#[test]
fn invalid_groove_templates_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("groove-invalid");
    let mut duplicate_tick = groove_contract(1);
    duplicate_tick.points[1].source_tick = 0;
    let mut offset_too_far = groove_contract(1);
    offset_too_far.points[0].tick_offset = 241;
    let mut nan_velocity = groove_contract(1);
    nan_velocity.points[0].velocity_mult = f32::NAN;
    let cases: Vec<Vec<crate::project_contracts::GrooveMapContract>> = vec![
        vec![groove_contract(1), groove_contract(1)],
        vec![duplicate_tick],
        vec![offset_too_far],
        vec![nan_velocity],
    ];
    for templates in cases {
        let mut document = fixture.document();
        document.groove_templates = templates;
        assert!(
            document.save_atomic(&fixture.path).is_err(),
            "an invalid groove library must be refused"
        );
        assert!(!std::path::Path::new(&fixture.path).exists());
    }
    // The live upsert path refuses the same shapes.
    assert!(!fixture.core.upsert_groove(groove_contract(0)));
    let bad = crate::project_contracts::GrooveMapContract {
        id: 5,
        name: "bad".into(),
        points: vec![crate::project_contracts::GroovePointContract {
            source_tick: 0,
            tick_offset: 241,
            velocity_mult: 1.0,
        }],
        length_ticks: 0,
    };
    assert!(!fixture.core.upsert_groove(bad));
}

fn hitpoint_contract(
    region_id: u32,
    source_sample: u64,
) -> crate::project_contracts::HitpointContract {
    crate::project_contracts::HitpointContract {
        region_id,
        source_sample,
        strength: 2.0,
        manual: true,
    }
}

fn seed_hitpoint_region(fixture: &CoreProjectLoadFixture) -> (u32, u32) {
    let track = fixture.core.add_audio_track();
    assert_ne!(track, 0);
    let wav = fixture.directory.join("hitpoint-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture.core.add_region(
        track,
        wav.to_string_lossy().as_ref(),
        0.0
    ));
    let region = fixture.region_id(track);
    assert_ne!(region, 0);
    (track, region)
}

#[test]
fn hitpoints_survive_document_and_core_round_trip() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-roundtrip");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_region_hitpoints(
        track,
        region,
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 2_400),
        ],
    ));

    let document = fixture.document();
    assert_eq!(document.hitpoints.len(), 2);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(raw.contains("hitpoints"), "hitpoints must serialize: {raw}");

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.hitpoints, document.hitpoints);

    // Hydration through the Core restores the mirror (ids re-resolved
    // through the post-load layout, like every other region keyed row).
    fixture.core.load_project_v2(&fixture.path).unwrap();
    let new_track = fixture.layout()[0]["id"].as_u64().unwrap() as u32;
    let new_region = fixture.region_id(new_track);
    let restored: Vec<u64> = fixture
        .core
        .region_hitpoints(new_track, new_region)
        .iter()
        .map(|hitpoint| hitpoint.source_sample)
        .collect();
    assert_eq!(restored, vec![1_200, 2_400]);
}

#[test]
fn hitpoints_legacy_document_is_byte_identical_without_key() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-legacy");
    let document = fixture.document();
    assert!(document.hitpoints.is_empty());
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    assert!(
        !String::from_utf8_lossy(&first).contains("hitpoints"),
        "an empty hitpoint set must not serialize a key"
    );
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    let second_path = fixture
        .directory
        .join("resaved-legacy.hirari")
        .to_string_lossy()
        .into_owned();
    loaded.save_atomic(&second_path).unwrap();
    assert_eq!(std::fs::read(&second_path).unwrap(), first);
}

#[test]
fn invalid_hitpoints_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-invalid");
    let (_track, region) = seed_hitpoint_region(&fixture);
    let mut nan_strength = hitpoint_contract(region, 1_200);
    nan_strength.strength = f32::NAN;
    let cases: Vec<Vec<crate::project_contracts::HitpointContract>> = vec![
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 1_200),
        ],
        vec![hitpoint_contract(999_999, 1_200)],
        vec![hitpoint_contract(region, 0)],
        vec![nan_strength],
    ];
    for hitpoints in cases {
        let _ = std::fs::remove_file(&fixture.path);
        let mut document = fixture.document();
        document.hitpoints = hitpoints;
        assert!(
            document.save_atomic(&fixture.path).is_err(),
            "an invalid hitpoint set must be refused"
        );
        assert!(!std::path::Path::new(&fixture.path).exists());
    }
}

#[test]
fn slice_at_hitpoints_splits_in_one_undo_step() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-slice");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_region_hitpoints(
        track,
        region,
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 2_400),
        ],
    ));
    let region_count = |fixture: &CoreProjectLoadFixture| {
        let layout = fixture.layout();
        layout
            .as_array()
            .unwrap()
            .iter()
            .find(|track_json| track_json["id"].as_u64() == Some(u64::from(track)))
            .and_then(|track_json| track_json["regions"].as_array())
            .map(|regions| regions.len())
            .unwrap_or(0)
    };
    assert_eq!(region_count(&fixture), 1);
    assert_eq!(
        fixture.core.slice_region_at_hitpoints(track, region, 0.0),
        Some(2),
        "two interior hitpoints must cut twice"
    );
    assert_eq!(region_count(&fixture), 3);
    // The mirror is untouched by slicing (absolute source frames);
    // one undo restores the single region and its hitpoints stay valid.
    fixture.core.undo();
    assert_eq!(region_count(&fixture), 1);
    assert_eq!(
        fixture.core.region_hitpoints(track, region).len(),
        2,
        "undoing the slice must leave the hitpoint mirror valid"
    );
    // Detection on the seeded tone runs to completion (any count,
    // including zero for steady material, is a successful analysis).
    assert!(fixture
        .core
        .detect_region_hitpoints(track, region, 0.5, 0)
        .is_some());
}

fn seed_hitpoint_region_with_hits(fixture: &CoreProjectLoadFixture) -> (u32, u32) {
    let (track, region) = seed_hitpoint_region(fixture);
    assert!(fixture.core.set_region_hitpoints(
        track,
        region,
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 2_400),
        ],
    ));
    (track, region)
}

#[test]
fn hitpoint_save_filter_trim_strands_then_undo_restores() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-trim-filter");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    // Trim keeping only the last fifth of the source: both seeded
    // points (fractions 0.25/0.5) fall outside the trimmed window.
    // (A 0.2..0.8 trim would keep both interior, stranding nothing.)
    assert!(fixture.core.set_region_trim(track, region, 0.6, 0.8));
    let document = fixture.document();
    assert!(
        document.hitpoints.is_empty(),
        "stranded hitpoints must be filtered out of the saved document: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after trimming hitpoints out of the window");
    assert_eq!(
        fixture.core.region_hitpoints(track, region).len(),
        2,
        "the mirror stays intact so undo can restore validity"
    );
    fixture.core.undo();
    let document = fixture.document();
    assert_eq!(
        document.hitpoints.len(),
        2,
        "undo must make the hitpoints interior again"
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after undoing the trim");
}

#[test]
fn hitpoint_save_filter_slip_past_edge() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-slip-filter");
    // Slip only accepts 1:1 source/timeline rates, so seed the tone at
    // the project rate instead of the shared helper's 48 kHz.
    let track = fixture.core.add_audio_track();
    assert_ne!(track, 0);
    let wav = fixture.directory.join("hitpoint-slip-tone.wav");
    let project_rate = fixture.core.get_sample_rate();
    assert!(project_rate > 0.0);
    write_test_tone_wav(&wav, project_rate as u32, 4_800);
    // Start 48000 timeline samples in (`add_region`'s start is in
    // samples): a slipped source offset must not exceed the region's
    // timeline position in the document builder's trim check.
    assert!(fixture.core.add_region(
        track,
        wav.to_string_lossy().as_ref(),
        48_000.0
    ));
    let region = fixture.region_id(track);
    assert_ne!(region, 0);
    assert!(fixture.core.set_region_hitpoints(
        track,
        region,
        vec![
            hitpoint_contract(region, 1_200),
            hitpoint_contract(region, 2_400),
        ],
    ));
    // Trim to the first half for slip headroom, then slip the source
    // window right past the first hitpoint.
    assert!(fixture.core.set_region_trim(track, region, 0.0, 0.5));
    assert!(fixture.core.slip_region(track, region, 2_000.0));
    let document = fixture.document();
    assert!(
        document.hitpoints.len() < 2,
        "slipped-out hitpoints must be filtered: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after slipping hitpoints out of the window");
    assert_eq!(fixture.core.region_hitpoints(track, region).len(), 2);
}

#[test]
fn hitpoint_save_filter_split_past_hitpoint() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-split-filter");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    let beat = fixture.core.samples_to_beats(1_600);
    assert!(fixture.core.split_region(track, region, beat));
    let document = fixture.document();
    assert!(
        document.hitpoints.len() < 2,
        "hitpoints past the split must be filtered: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after splitting past a hitpoint");
    assert_eq!(fixture.core.region_hitpoints(track, region).len(), 2);
}

#[test]
fn hitpoint_save_after_slice_without_undo() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-slice-filter");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    assert_eq!(fixture.core.slice_region_at_hitpoints(track, region, 0.0), Some(2));
    // No undo: the original region is now only the first slice. Its
    // window still contains the 1200 point; the 2400 point is stranded
    // and must be filtered at save.
    let document = fixture.document();
    assert_eq!(
        document.hitpoints,
        vec![hitpoint_contract(region, 1_200)],
        "hitpoints past the first slice must be filtered: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after slicing at hitpoints without undo");
    assert_eq!(fixture.core.region_hitpoints(track, region).len(), 2);
}

#[test]
fn hitpoint_remove_track_purges_mirror() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-remove-track");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    assert!(fixture.core.remove_track(track));
    assert!(
        fixture.core.region_hitpoints(track, region).is_empty(),
        "remove_track must purge the region's hitpoint mirror rows"
    );
    let document = fixture.document();
    assert!(document.hitpoints.is_empty());
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after remove_track");
}

#[test]
fn hitpoint_duplicate_clones_and_undo_filters() {
    let fixture = CoreProjectLoadFixture::new("hitpoint-duplicate");
    let (track, region) = seed_hitpoint_region_with_hits(&fixture);
    let duplicate_id = fixture.core.duplicate_region(track, region, 4.0);
    assert_ne!(duplicate_id, 0, "duplicate_region must succeed");
    assert_ne!(duplicate_id, region);
    let cloned: Vec<u64> = fixture
        .core
        .region_hitpoints(track, duplicate_id)
        .iter()
        .map(|hitpoint| hitpoint.source_sample)
        .collect();
    assert_eq!(
        cloned,
        vec![1_200, 2_400],
        "the duplicate must carry both hitpoints at the same source samples"
    );
    let document = fixture.document();
    assert_eq!(document.hitpoints.len(), 4);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed with the duplicated hitpoints");
    fixture.core.undo();
    // The duplicate region is gone; its cloned rows are stranded in the
    // mirror and must be filtered out of the document at save.
    let document = fixture.document();
    assert_eq!(
        document.hitpoints.len(),
        2,
        "only the original region's hitpoints may be saved after undo: {:?}",
        document.hitpoints
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after undoing the duplicate");
}

fn clip_bend_event(
    track_id: u32,
    region_id: u32,
    sample: u64,
    value: i32,
) -> crate::project_contracts::ClipControllerEventContract {
    crate::project_contracts::ClipControllerEventContract {
        track_id,
        region_id,
        kind: crate::project_contracts::ClipControllerKind::PitchBend,
        sample,
        value,
    }
}

fn clip_cc_event(
    track_id: u32,
    region_id: u32,
    number: u8,
    sample: u64,
    value: i32,
) -> crate::project_contracts::ClipControllerEventContract {
    crate::project_contracts::ClipControllerEventContract {
        track_id,
        region_id,
        kind: crate::project_contracts::ClipControllerKind::Cc { number },
        sample,
        value,
    }
}

#[test]
fn clip_controller_lanes_set_get_replace_and_dedup() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-lanes");
    let (track, region) = seed_hitpoint_region(&fixture);
    // Whole-lane replace sorts by sample and leaves other lanes alone.
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![
            clip_bend_event(track, region, 2_400, -1_000),
            clip_bend_event(track, region, 1_200, 500),
        ],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, region, 7, 1_200, 100)],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 11 },
        vec![clip_cc_event(track, 0, 11, 0, 64)],
    ));
    let bend = fixture
        .core
        .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend);
    assert_eq!(
        bend.iter().map(|event| event.sample).collect::<Vec<_>>(),
        vec![1_200, 2_400]
    );
    // Duplicate samples collapse last-wins within the lane replace.
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![
            clip_bend_event(track, region, 1_200, 1),
            clip_bend_event(track, region, 1_200, 2),
        ],
    ));
    let bend = fixture
        .core
        .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend);
    assert_eq!(bend.len(), 1);
    assert_eq!(bend[0].value, 2);
    // Replacing one lane with an empty batch clears only that lane.
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        Vec::new(),
    ));
    assert!(
        fixture
            .core
            .clip_controller_events_lane(track, region, ClipControllerKind::Cc { number: 7 })
            .is_empty()
    );
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(track, 0, ClipControllerKind::Cc { number: 11 })
            .len(),
        1,
        "the track-scoped lane must survive the region lane clear"
    );
    let whole: Vec<crate::project_contracts::ClipControllerEventContract> =
        serde_json::from_str(&fixture.core.clip_controller_events_json()).unwrap();
    assert_eq!(whole.len(), 2);
}

#[test]
fn clip_controller_invalid_values_are_refused() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-invalid");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(track, region, 1_200, 0)],
    ));
    let refused = [
        // Bend out of range in both directions.
        vec![clip_bend_event(track, region, 1_200, 8_192)],
        vec![clip_bend_event(track, region, 1_200, -8_193)],
        // Row belonging to a different lane than the replace target.
        vec![clip_bend_event(track, 0, 1_200, 0)],
        vec![clip_cc_event(track, region, 7, 1_200, 100)],
    ];
    for events in refused {
        assert!(!fixture.core.set_clip_controller_events(
            track,
            region,
            ClipControllerKind::PitchBend,
            events,
        ));
    }
    assert!(!fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, region, 7, 1_200, 128)],
    ));
    assert!(!fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, region, 7, 1_200, -1)],
    ));
    let mut bad_number = clip_cc_event(track, region, 7, 1_200, 100);
    bad_number.kind = ClipControllerKind::Cc { number: 128 };
    assert!(!fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 128 },
        vec![bad_number],
    ));
    // Unknown track / region lanes are refused fail-closed.
    assert!(!fixture.core.set_clip_controller_events(
        999_999,
        0,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(999_999, 0, 0, 0)],
    ));
    assert!(!fixture.core.set_clip_controller_events(
        track,
        999_999,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(track, 999_999, 0, 0)],
    ));
    // The diagnostic envelope names the refusal; the mirror is untouched.
    let diagnostic: serde_json::Value = serde_json::from_str(
        &fixture.core.set_clip_controller_events_diagnostic_json(
            track,
            region,
            ClipControllerKind::PitchBend,
            &[clip_bend_event(track, region, 1_200, 8_192)],
        ),
    )
    .unwrap();
    assert_eq!(diagnostic["ok"], false);
    assert_eq!(diagnostic["code"], "clip_controller_rejected");
    let bend = fixture
        .core
        .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend);
    assert_eq!(bend.len(), 1, "refused replaces must not mutate the lane");
    assert_eq!(bend[0].value, 0);
}

#[test]
fn clip_controller_events_survive_document_and_core_round_trip() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-roundtrip");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![
            clip_bend_event(track, region, 1_200, -2_000),
            clip_bend_event(track, region, 2_400, 2_000),
        ],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 1 },
        vec![clip_cc_event(track, 0, 1, 0, 127)],
    ));

    let document = fixture.document();
    assert_eq!(document.clip_controller_events.len(), 3);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(
        raw.contains("clip_controller_events") && raw.contains("pitch_bend"),
        "controller events must serialize: {raw}"
    );

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.clip_controller_events, document.clip_controller_events);

    // Hydration through the Core restores the mirror with ids remapped
    // to the fresh native graph; the track-scoped lane keeps region 0.
    fixture.core.load_project_v2(&fixture.path).unwrap();
    let new_track = fixture.layout()[0]["id"].as_u64().unwrap() as u32;
    let new_region = fixture.region_id(new_track);
    let bend = fixture
        .core
        .clip_controller_events_lane(new_track, new_region, ClipControllerKind::PitchBend);
    assert_eq!(
        bend,
        vec![
            clip_bend_event(new_track, new_region, 1_200, -2_000),
            clip_bend_event(new_track, new_region, 2_400, 2_000),
        ]
    );
    let cc = fixture
        .core
        .clip_controller_events_lane(new_track, 0, ClipControllerKind::Cc { number: 1 });
    assert_eq!(cc, vec![clip_cc_event(new_track, 0, 1, 0, 127)]);
}

#[test]
fn clip_controller_legacy_document_is_byte_identical_without_key() {
    let fixture = CoreProjectLoadFixture::new("clip-controller-legacy");
    let document = fixture.document();
    assert!(document.clip_controller_events.is_empty());
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    assert!(
        !String::from_utf8_lossy(&first).contains("clip_controller_events"),
        "an empty controller set must not serialize a key"
    );
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    let second_path = fixture
        .directory
        .join("resaved-legacy.hirari")
        .to_string_lossy()
        .into_owned();
    loaded.save_atomic(&second_path).unwrap();
    assert_eq!(std::fs::read(&second_path).unwrap(), first);
}

#[test]
fn invalid_clip_controller_documents_are_refused_before_the_write() {
    let fixture = CoreProjectLoadFixture::new("clip-controller-doc-invalid");
    let (track, region) = seed_hitpoint_region(&fixture);
    let other_track = fixture.core.add_audio_track();
    assert_ne!(other_track, 0);
    let cases: Vec<Vec<crate::project_contracts::ClipControllerEventContract>> = vec![
        vec![clip_bend_event(track, region, 1_200, 8_192)],
        vec![clip_bend_event(track, region, 1_200, -8_193)],
        vec![clip_cc_event(track, region, 7, 1_200, 128)],
        vec![{
            let mut event = clip_cc_event(track, region, 7, 1_200, 100);
            event.kind = crate::project_contracts::ClipControllerKind::Cc { number: 128 };
            event
        }],
        vec![clip_bend_event(999_999, 0, 0, 0)],
        vec![clip_bend_event(track, 999_999, 0, 0)],
        // Region bound to a different track than the row claims.
        vec![clip_bend_event(other_track, region, 1_200, 0)],
        // Not in canonical (track, region, kind, sample) order.
        vec![
            clip_bend_event(track, region, 2_400, 0),
            clip_bend_event(track, region, 1_200, 0),
        ],
        // Duplicate (track, region, kind, sample) key.
        vec![
            clip_bend_event(track, region, 1_200, 0),
            clip_bend_event(track, region, 1_200, 1),
        ],
    ];
    for events in cases {
        let _ = std::fs::remove_file(&fixture.path);
        let mut document = fixture.document();
        document.clip_controller_events = events;
        assert!(
            document.save_atomic(&fixture.path).is_err(),
            "an invalid controller set must be refused"
        );
        assert!(!std::path::Path::new(&fixture.path).exists());
    }
}

#[test]
fn clip_controller_remove_region_purges_and_save_stays_valid() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-remove-region");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(track, region, 1_200, 100)],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, 0, 7, 0, 90)],
    ));
    assert!(fixture.core.remove_region(track, region));
    assert!(
        fixture
            .core
            .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend)
            .is_empty(),
        "remove_region must purge region-bound rows"
    );
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(track, 0, ClipControllerKind::Cc { number: 7 })
            .len(),
        1,
        "track-scoped rows must survive region removal"
    );
    let document = fixture.document();
    assert_eq!(document.clip_controller_events.len(), 1);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after remove_region");
}

#[test]
fn clip_controller_remove_track_purges_and_save_stays_valid() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-remove-track");
    let (track, region) = seed_hitpoint_region(&fixture);
    let other_track = fixture.core.add_audio_track();
    assert_ne!(other_track, 0);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![clip_bend_event(track, region, 1_200, 100)],
    ));
    assert!(fixture.core.set_clip_controller_events(
        other_track,
        0,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(other_track, 0, 7, 0, 90)],
    ));
    assert!(fixture.core.remove_track(track));
    assert!(
        fixture
            .core
            .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend)
            .is_empty(),
        "remove_track must purge the track's controller rows"
    );
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(other_track, 0, ClipControllerKind::Cc { number: 7 })
            .len(),
        1,
        "other tracks' rows must survive"
    );
    let document = fixture.document();
    assert_eq!(document.clip_controller_events.len(), 1);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after remove_track");
}

#[test]
fn clip_controller_duplicate_region_clones_and_undo_filters() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-duplicate");
    let (track, region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::PitchBend,
        vec![
            clip_bend_event(track, region, 1_200, -500),
            clip_bend_event(track, region, 2_400, 500),
        ],
    ));
    assert!(fixture.core.set_clip_controller_events(
        track,
        region,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, region, 7, 1_200, 100)],
    ));
    let duplicate_id = fixture.core.duplicate_region(track, region, 4.0);
    assert_ne!(duplicate_id, 0, "duplicate_region must succeed");
    assert_ne!(duplicate_id, region);
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(track, duplicate_id, ClipControllerKind::PitchBend),
        vec![
            clip_bend_event(track, duplicate_id, 1_200, -500),
            clip_bend_event(track, duplicate_id, 2_400, 500),
        ],
        "the duplicate must carry the bend lane verbatim under its new id"
    );
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(
                track,
                duplicate_id,
                ClipControllerKind::Cc { number: 7 }
            ),
        vec![clip_cc_event(track, duplicate_id, 7, 1_200, 100)]
    );
    let document = fixture.document();
    assert_eq!(document.clip_controller_events.len(), 6);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed with the duplicated controller lanes");
    fixture.core.undo();
    // The duplicate region is gone; its cloned rows are stranded in the
    // mirror and must be filtered out of the document at save.
    let document = fixture.document();
    assert_eq!(
        document.clip_controller_events.len(),
        3,
        "only the original region's events may be saved after undo: {:?}",
        document.clip_controller_events
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after undoing the duplicate");
    assert_eq!(
        fixture
            .core
            .clip_controller_events_lane(track, region, ClipControllerKind::PitchBend)
            .len(),
        2,
        "the mirror stays intact so a redo can re-validate the clones"
    );
}

#[test]
fn clip_controller_new_project_clears_mirror() {
    use crate::project_contracts::ClipControllerKind;
    let fixture = CoreProjectLoadFixture::new("clip-controller-new-project");
    let (track, _region) = seed_hitpoint_region(&fixture);
    assert!(fixture.core.set_clip_controller_events(
        track,
        0,
        ClipControllerKind::Cc { number: 7 },
        vec![clip_cc_event(track, 0, 7, 0, 90)],
    ));
    fixture.core.new_project();
    assert_eq!(fixture.core.clip_controller_events_json(), "[]");
}

// The engine stores expression-map JSON as opaque bytes, so document
// order inside ExpressionMapPro (articulations and sound slots) must
// survive a full save/load cycle untouched. Lock that in: if the store
// ever starts normalizing, this fails instead of silently reordering.
#[test]
fn expression_map_pro_order_survives_a_reload() {
    use crate::expression_map::{ProArticulation, SoundSlot};
    let fixture = CoreProjectLoadFixture::new("expression-pro-order");
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    let articulation = |id: &str, name: &str| ProArticulation {
        id: id.to_string(),
        name: name.to_string(),
        role: crate::expression_map::ArticulationRole::Direction,
        group: 1,
        playback_technique: name.to_lowercase(),
        alias_for: None,
        fallback: None,
        remote_trigger: None,
    };
    let slot = |id: &str, articulation_id: &str| SoundSlot {
        id: id.to_string(),
        name: id.to_string(),
        articulation_ids: vec![articulation_id.to_string()],
        outputs: vec![crate::expression_map::MidiOutput::KeySwitch {
            note: 24,
            velocity: 100,
            length_ticks: 120,
        }],
        off_outputs: Vec::new(),
        channel: None,
        transpose: 0,
        velocity_scale: 1.0,
        pitch_range: None,
        velocity_range: None,
        add_on: false,
        note_length_ticks: None,
        attack_compensation_ticks: 0,
        separation_ticks: 0,
    };
    let mut document = fixture.document();
    document.tracks[0].expression_map_pro = Some(crate::expression_map::ExpressionMapPro {
        name: "Strings".to_string(),
        // Deliberately not alphabetical: order is authoring order.
        articulations: vec![
            articulation("pizz", "Pizzicato"),
            articulation("legato", "Legato"),
        ],
        sound_slots: vec![slot("pizz-slot", "pizz"), slot("legato-slot", "legato")],
        default_slot: Some("legato-slot".to_string()),
        remote_trigger_mode: crate::expression_map::RemoteTriggerMode::KeySwitch,
        latch_remote_triggers: false,
    });
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("the project must hydrate");
    let reloaded = fixture.document();
    let pro = reloaded.tracks[0]
        .expression_map_pro
        .as_ref()
        .expect("rich expression map must survive hydration");
    let articulation_ids: Vec<&str> = pro
        .articulations
        .iter()
        .map(|articulation| articulation.id.as_str())
        .collect();
    assert_eq!(articulation_ids, vec!["pizz", "legato"]);
    let slot_ids: Vec<&str> = pro
        .sound_slots
        .iter()
        .map(|slot| slot.id.as_str())
        .collect();
    assert_eq!(slot_ids, vec!["pizz-slot", "legato-slot"]);
}

// VariAudio pitch quantize: offsets snap so each segment's base pitch
// lands on the nearest project-scale tone (default C major), as one
// undo step, and re-running it is a no-op.
#[test]
fn quantize_region_audio_note_pitch_snaps_offsets_to_the_scale() {
    let fixture = CoreProjectLoadFixture::new("pitch-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("quantize-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    // Singular edits start segments with detected pitch 0, so the pitch
    // offset is the effective pitch: +40c snaps down to C, +150c is
    // equidistant between D and E and snaps up (quantize_note's rule).
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 40.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 150.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(offsets(&fixture), vec![40.0, 150.0]);
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![0.0, 200.0]);

    fixture.core.undo();
    assert_eq!(
        offsets(&fixture),
        vec![40.0, 150.0],
        "quantize must be a single undo step"
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(2)
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(0),
        "already-quantized segments must be untouched"
    );
    assert_eq!(offsets(&fixture), vec![0.0, 200.0]);
}

// Chromatic quantize snaps to the semitone grid, ignoring the project
// scale: a C# segment stays put even though C major would move it.
#[test]
fn quantize_region_audio_note_pitch_chromatic_ignores_the_scale() {
    let fixture = CoreProjectLoadFixture::new("pitch-quantize-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("quantize-chromatic-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    // +1300c is exactly C# (out of the default C-major scale); +40c is
    // between C and C#/D and snaps down to C on either grid.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 1300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 40.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch_chromatic(audio, region_id),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1300.0, 0.0]);

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![1300.0, 40.0]);
    // The scale-based quantize moves both (C# is out of C major).
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![1400.0, 0.0]);
}

// Formant flatten: anchor formant deviations zero out (pitch anchors
// preserved) as one undo step.
#[test]
fn flatten_region_audio_note_formant_zeroes_deviations_keeps_pitch() {
    let fixture = CoreProjectLoadFixture::new("segment-flatten-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("flatten-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 100.0));
    for (position, pitch, formant) in [(0.5, 0.0, 10.0), (1.0, 100.0, 30.0), (1.5, 0.0, 10.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, pitch, formant));
    }
    // Already-flat second segment must not count.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));

    assert_eq!(
        fixture.core.flatten_region_audio_note_formant(audio, region_id),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![0.0, 0.0, 0.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 100.0, 0.0], "pitch anchors must survive");
    assert_eq!(segments[0].formant_offset_cents, 100.0);

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 30.0, 10.0], "flatten must undo in one step");
}

// Formant smoothing: one [1,2,1]/4 pass over anchor formant deviations
// (endpoints fixed), pitch anchors untouched, one undo step.
#[test]
fn smooth_region_audio_note_formant_softens_anchor_jitter() {
    let fixture = CoreProjectLoadFixture::new("segment-smooth-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("smooth-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 3.5, 0.0, 80.0));
    for (position, pitch, formant) in [(0.5, 100.0, 10.0), (1.0, 0.0, 50.0), (1.5, 100.0, 10.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.smooth_region_audio_note_formant(audio, region_id),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 30.0, 10.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![100.0, 0.0, 100.0], "pitch anchors must survive");

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 50.0, 10.0], "smooth must undo in one step");
}

// Pitch-deviation scaling: anchor depths multiply by the factor
// (clamped), as one undo step.
#[test]
fn scale_region_audio_note_pitch_deviations_scales_depth() {
    let fixture = CoreProjectLoadFixture::new("segment-scale-pitch");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("scale-pitch-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for (position, cents) in [(0.5, 0.0), (1.0, 100.0), (1.5, -50.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, cents, 0.0));
    }
    let pitches = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.scale_region_audio_note_pitch_deviations(audio, region_id, f64::NAN),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_pitch_deviations(audio, region_id, 5.0),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_pitch_deviations(audio, region_id, 0.5),
        Some(1)
    );
    assert_eq!(pitches(&fixture), vec![0.0, 50.0, -25.0]);

    fixture.core.undo();
    assert_eq!(pitches(&fixture), vec![0.0, 100.0, -50.0], "scale must undo in one step");
    assert_eq!(
        fixture.core.scale_region_audio_note_pitch_deviations(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(pitches(&fixture), vec![0.0, 0.0, 0.0]);
}

// Formant-deviation scaling mirrors pitch scaling: anchor formant
// depths multiply by the factor, pitch anchors ride along untouched.
#[test]
fn scale_region_audio_note_formant_deviations_scales_depth() {
    let fixture = CoreProjectLoadFixture::new("segment-scale-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("scale-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for (position, pitch, formant) in [(0.5, 100.0, 0.0), (1.0, 0.0, 30.0), (1.5, 100.0, -15.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, pitch, formant));
    }
    let formants = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.formant_cents)
            .collect::<Vec<_>>()
    };
    let pitches = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.scale_region_audio_note_formant_deviations(audio, region_id, f64::NAN),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_formant_deviations(audio, region_id, 5.0),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_formant_deviations(audio, region_id, 0.5),
        Some(1)
    );
    assert_eq!(formants(&fixture), vec![0.0, 15.0, -7.5]);
    assert_eq!(pitches(&fixture), vec![100.0, 0.0, 100.0]);

    fixture.core.undo();
    assert_eq!(formants(&fixture), vec![0.0, 30.0, -15.0], "scale must undo in one step");
    assert_eq!(
        fixture.core.scale_region_audio_note_formant_deviations(audio, region_id, 2.0),
        Some(1)
    );
    assert_eq!(formants(&fixture), vec![0.0, 60.0, -30.0]);
}

// Exact pitch targeting: a segment's offset is solved so its base
// pitch (detected + offset) equals the requested note, refusing
// out-of-limit targets without changes.
#[test]
fn set_region_audio_note_segment_pitch_target_solves_offset() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-target");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("pitch-target-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    // Singular edits start with detected pitch 0.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 40.0, 0.0));
    let offset = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0].pitch_offset_cents
    };
    assert!(fixture.core.set_region_audio_note_segment_pitch_target(audio, region_id, 0.0, 12.0));
    assert_eq!(offset(&fixture), 1200.0);
    assert!(
        !fixture.core.set_region_audio_note_segment_pitch_target(audio, region_id, 0.0, 60.0),
        "a target needing +6000c must refuse"
    );
    assert_eq!(offset(&fixture), 1200.0);
    assert!(!fixture.core.set_region_audio_note_segment_pitch_target(audio, region_id, 9.0, 12.0));

    fixture.core.undo();
    assert_eq!(offset(&fixture), 40.0, "targeting must undo in one step");

    // With a real detected pitch (via document load), the solver
    // accounts for it: detected A4 (6900c) targeting B4 (7100c) needs
    // only +200c.
    let mut document = fixture.document();
    document.regions[0].audio_note_segments[0].detected_pitch_cents = 6900.0;
    document.save_atomic(&fixture.path).unwrap();
    fixture.core.load_project_v2(&fixture.path).unwrap();
    assert!(fixture.core.set_region_audio_note_segment_pitch_target(audio, region_id, 0.0, 71.0));
    assert_eq!(offset(&fixture), 200.0);
}

// Selected-segments pitch targeting: named segments' base pitches
// land exactly on the target in one undo step; unknown starts skip,
// duplicates apply once, over-limit segments refuse individually.
#[test]
fn set_region_audio_note_selected_pitch_target_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-target-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-target-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    // Detected pitch 0: offset == effective pitch in cents.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.set_region_audio_note_selected_pitch_target(audio, region_id, &[], 12.0),
        Some(0)
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_pitch_target(audio, region_id, &[0.0], 128.0),
        None,
        "target out of range must refuse"
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_pitch_target(audio, region_id, &[f64::NAN], 12.0),
        None
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_pitch_target(0, region_id, &[0.0], 12.0),
        None
    );
    // Target 12.0 (1200c): segments 0 and 2 land on it; unknown 9.0
    // skips; duplicate 0.0 applies once.
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target(audio, region_id, &[0.0, 9.0, 2.0, 0.0], 12.0),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![1200.0, 1200.0, 300.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![100.0, 200.0, 300.0]);

    // Target 127 (12700c) needs +12700 offsets: over the 4800 limit
    // for both selected segments, so each refuses individually.
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target(audio, region_id, &[0.0, 2.0], 127.0),
        Some(0),
        "over-limit segments refuse individually and are skipped"
    );
    assert_eq!(offsets(&fixture), vec![100.0, 200.0, 300.0]);

    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target(audio, region_id, &[0.0, 2.0], 12.0),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target(audio, region_id, &[9.0], 12.0),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .set_region_audio_note_selected_pitch_target_diagnostic_json(audio, region_id, &[f64::NAN], 12.0)
            .contains("audio_note_selected_pitch_target_rejected")
    );
}

// Exact formant targeting mirrors pitch targeting: the segment offset
// becomes the requested value, out-of-limit targets refuse, and the
// edit is one undo step.
#[test]
fn set_region_audio_note_segment_formant_target_sets_offset() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-target");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("formant-target-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.0, 0.0, 30.0));

    let formant = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0].formant_offset_cents
    };
    assert!(
        fixture
            .core
            .set_region_audio_note_segment_formant_target(audio, region_id, 0.0, -500.0)
    );
    assert_eq!(formant(&fixture), -500.0);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0, "anchor deviation rides along");
    assert!(
        !fixture
            .core
            .set_region_audio_note_segment_formant_target(audio, region_id, 0.0, 3000.0),
        "out-of-limit targets must refuse"
    );
    assert_eq!(formant(&fixture), -500.0);
    assert!(
        !fixture
            .core
            .set_region_audio_note_segment_formant_target(audio, region_id, 9.0, 0.0)
    );

    fixture.core.undo();
    assert_eq!(formant(&fixture), 100.0, "targeting must undo in one step");
}

// Selected-segments formant targeting: named segments' formant
// offsets become exactly the target in one undo step; unknown starts
// skip, duplicates apply once, out-of-range targets refuse wholesale.
#[test]
fn set_region_audio_note_selected_formant_target_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-target-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-target-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 300.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 0.0, 30.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.formant_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.set_region_audio_note_selected_formant_target(audio, region_id, &[], -500.0),
        Some(0)
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_formant_target(audio, region_id, &[0.0], 3000.0),
        None,
        "target out of range must refuse"
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_formant_target(audio, region_id, &[f64::NAN], -500.0),
        None
    );
    assert_eq!(
        fixture.core.set_region_audio_note_selected_formant_target(0, region_id, &[0.0], -500.0),
        None
    );
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_formant_target(audio, region_id, &[0.0, 9.0, 2.0, 0.0], -500.0),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![-500.0, -500.0, 300.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0, "anchor deviation rides along");

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![100.0, 200.0, 300.0]);

    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_formant_target(audio, region_id, &[0.0, 2.0], -500.0),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .set_region_audio_note_selected_formant_target(audio, region_id, &[9.0], -500.0),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .set_region_audio_note_selected_formant_target_diagnostic_json(audio, region_id, &[f64::NAN], -500.0)
            .contains("audio_note_selected_formant_target_rejected")
    );
}

// Timing quantization: segment boundaries snap to the beat grid via
// the tempo map as one undo step; anchors outside the new bounds drop.
#[test]
fn quantize_region_audio_note_timing_snaps_to_beat_grid() {
    let fixture = CoreProjectLoadFixture::new("segment-timing-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_tempo(120.0));
    let wav = fixture.directory.join("timing-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.1, 0.3, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.35, 0.45, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.1, 0.12, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.1, 0.28, 20.0, 0.0));

    assert_eq!(
        fixture.core.quantize_region_audio_note_timing(audio, region_id, 0.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_timing(audio, region_id, f64::NAN),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_timing(audio, region_id, 0.5),
        Some(2)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.0, 0.25));
    assert_eq!((segments[1].start_seconds, segments[1].end_seconds), (0.25, 0.5));
    assert_eq!(segments[0].anchors.len(), 1, "the out-of-bounds anchor must drop");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.12);

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.1, 0.3));
    assert_eq!(segments[0].anchors.len(), 2, "undo must restore dropped anchors");
}

// Segment trim: bounds move without rescaling anchors (out-of-bounds
// anchors drop), neighbour overlaps and disjoint moves refuse, and the
// trim is one undo step.
#[test]
fn trim_region_audio_note_segment_moves_bounds() {
    let fixture = CoreProjectLoadFixture::new("segment-trim");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("trim-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.25, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.75, 20.0, 0.0));

    // Overlapping the neighbour and disjoint moves refuse.
    assert!(!fixture.core.trim_region_audio_note_segment(audio, region_id, 0.0, 0.1, 1.5));
    assert!(!fixture.core.trim_region_audio_note_segment(audio, region_id, 0.0, 1.5, 1.8));
    assert!(fixture.core.trim_region_audio_note_segment(audio, region_id, 0.0, 0.1, 0.6));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.1, 0.6));
    assert_eq!(segments[0].anchors.len(), 1, "the 0.75 anchor must drop");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.25);
    assert_eq!((segments[1].start_seconds, segments[1].end_seconds), (1.0, 2.0));

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.0, 1.0));
    assert_eq!(segments[0].anchors.len(), 2, "trim must undo in one step");
}

// Selected-segments trim: named segments' bounds move together in
// one undo step through the timing plan; unknown/disjoint/overlapping
// specs skip individually, malformed specs refuse wholesale.
#[test]
fn trim_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-trim-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("trim-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.25, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.75, 20.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, 30.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(audio, region_id, &[(0.0, 0.5, 0.4)]),
        None,
        "malformed spec (end <= start) must refuse"
    );
    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(0, region_id, &[(0.0, 0.1, 0.6)]),
        None
    );
    // Segment 0 trims to (0.1, 0.6) dropping its 0.75 anchor; segment
    // at 2.0 trims to (2.2, 2.8); unknown 9.0 skips; the overlapping
    // spec for segment 1 (into segment 2's original span... its own
    // span is (1.0,2.0), proposed (1.5, 2.5) overlaps next original
    // start 2.0) skips; duplicate 0.0 spec applies once.
    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(0.0, 0.1, 0.6), (9.0, 9.1, 9.2), (1.0, 1.5, 2.5), (2.0, 2.2, 2.8), (0.0, 0.2, 0.7)]
        ),
        Some(2)
    );
    assert_eq!(bounds(&fixture), vec![(0.1, 0.6), (1.0, 2.0), (2.2, 2.8)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors.len(), 1, "out-of-bounds anchor must drop");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.25);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (1.0, 2.0), (2.0, 3.0)]);
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors.len(),
        2,
        "selected trim must undo in one step"
    );

    // Disjoint spec (no overlap with own span) skips; no-op spec
    // (already at bounds) does not count.
    assert_eq!(
        fixture.core.trim_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(0.0, 1.5, 1.8), (1.0, 1.0, 2.0)]
        ),
        Some(0)
    );
    assert!(
        fixture
            .core
            .trim_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(f64::NAN, 0.1, 0.6)])
            .contains("audio_note_selected_segments_trim_rejected")
    );
}

// Segment move: bounds and anchors translate together by the delta,
// neighbour overlaps and negative starts refuse, one undo step.
#[test]
fn move_region_audio_note_segment_translates_anchors() {
    let fixture = CoreProjectLoadFixture::new("segment-move");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("move-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.25, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.75, 20.0, 0.0));

    // Into the gap is fine; into the neighbour or before zero refuses.
    assert!(!fixture.core.move_region_audio_note_segment(audio, region_id, 0.0, 1.5));
    assert!(!fixture.core.move_region_audio_note_segment(audio, region_id, 0.0, -0.5));
    assert!(fixture.core.move_region_audio_note_segment(audio, region_id, 0.0, 0.5));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.5, 1.5));
    let positions: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.position_seconds)
        .collect();
    assert_eq!(positions, vec![0.75, 1.25]);
    assert_eq!((segments[1].start_seconds, segments[1].end_seconds), (2.0, 3.0));

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.0, 1.0), "move must undo in one step");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.25);
}

// Selected-segments move: named segments translate rigidly by
// per-spec deltas in one undo step under greedy final-layout
// acceptance. Chain moves into vacated starts keep each segment's
// curve attached to it; crossing (swap) moves skip.
#[test]
fn move_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-move-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("move-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 7.0, 8.0, 400.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.25, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, 20.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };
    let original = vec![(0.0, 1.0), (2.0, 3.0), (4.0, 5.0), (7.0, 8.0)];

    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(0.0, f64::NAN)]),
        None
    );
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(-1.0, 1.0)]),
        None
    );
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(0, region_id, &[(0.0, 1.0)]),
        None
    );
    // Unknown start skips; the valid spec moves alone.
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(9.0, 1.0), (0.0, 0.5)]),
        Some(1)
    );
    assert_eq!(bounds(&fixture), vec![(0.5, 1.5), (2.0, 3.0), (4.0, 5.0), (7.0, 8.0)]);
    fixture.core.undo();
    assert_eq!(bounds(&fixture), original);

    // Chain move: every segment shifts +2 into the start vacated by
    // its neighbour. Each curve must travel with its own segment
    // (identity is resolved before mutation, not by live start).
    // The duplicate A spec is deduped; unknown 9.0 skips.
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(0.0, 2.0), (2.0, 2.0), (4.0, 2.0), (9.0, 1.0), (0.0, 99.0)]
        ),
        Some(3)
    );
    assert_eq!(bounds(&fixture), vec![(2.0, 3.0), (4.0, 5.0), (6.0, 7.0), (7.0, 8.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[0].anchors[0].position_seconds, 2.25);
    assert_eq!(segments[1].pitch_offset_cents, 200.0);
    assert_eq!(segments[1].anchors[0].position_seconds, 4.5);
    assert_eq!(segments[2].pitch_offset_cents, 300.0);
    assert_eq!(segments[3].pitch_offset_cents, 400.0);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), original, "selected move must undo in one step");
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors[0].position_seconds,
        0.25
    );

    // Adjacent swap: both specs overlap the other's final range
    // under greedy acceptance, so both skip (v1 semantics).
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(0.0, 2.0), (2.0, -2.0)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    // Moves overlapping an unmoved neighbour on either side skip.
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(0.0, 1.5)]),
        Some(0)
    );
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(2.0, -1.5)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    // Zero delta and negative final start skip individually.
    assert_eq!(
        fixture.core.move_region_audio_note_selected_segments(audio, region_id, &[(7.0, 0.0), (0.0, -0.5)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    assert!(
        fixture
            .core
            .move_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(0.0, f64::NAN)])
            .contains("audio_note_selected_segments_move_rejected")
    );
}

// Segment duplication: a tuned segment copies to a new position with
// its curve shifted, overlaps refuse, one undo step.
#[test]
fn duplicate_region_audio_note_segment_copies_curve() {
    let fixture = CoreProjectLoadFixture::new("segment-duplicate");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("duplicate-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    // Overlapping the [2,3] neighbour and duplicating in place refuse.
    assert!(!fixture.core.duplicate_region_audio_note_segment(audio, region_id, 0.0, 1.5));
    assert!(!fixture.core.duplicate_region_audio_note_segment(audio, region_id, 0.0, 0.0));
    assert!(fixture.core.duplicate_region_audio_note_segment(audio, region_id, 0.0, 4.0));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3);
    let copy = segments
        .iter()
        .find(|segment| segment.start_seconds == 4.0)
        .expect("the copy must exist");
    assert_eq!(copy.end_seconds, 5.0);
    assert_eq!(copy.pitch_offset_cents, 100.0);
    assert_eq!(copy.anchors.len(), 1);
    assert_eq!(copy.anchors[0].position_seconds, 4.5);
    assert_eq!(copy.anchors[0].pitch_cents, 25.0);

    fixture.core.undo();
    assert_eq!(fixture.document().regions[0].audio_note_segments.len(), 2);
}

// Anchor timing quantization: anchor positions snap to the beat grid
// through the tempo map as one undo step.
#[test]
fn quantize_region_audio_note_anchor_timing_snaps_positions() {
    let fixture = CoreProjectLoadFixture::new("anchor-timing-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_tempo(120.0));
    let wav = fixture.directory.join("anchor-timing-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for position in [0.12, 0.28, 0.9] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, 10.0, 0.0));
    }
    let positions = |fixture: &CoreProjectLoadFixture| {
        // Anchors at the segment start (0.0 after snapping) may be
        // merged by normalization; read through the layout instead.
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.position_seconds)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_anchor_timing(audio, region_id, 0.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_anchor_timing(audio, region_id, 0.5),
        Some(3)
    );
    assert_eq!(positions(&fixture), vec![0.0, 0.25, 1.0]);

    fixture.core.undo();
    assert_eq!(positions(&fixture), vec![0.12, 0.28, 0.9], "quantize must undo in one step");
}

// Batch 453: notation voice persists on the note contract
// (additive field): voice 2..4 notes serialize with `"voice":n`,
// voice 1 (and legacy documents without the field) stay
// byte-identical, and validate() bounds the range.
#[test]
fn note_voice_persists_and_validates() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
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
    };
    assert!(note.validate().is_ok());
    // Voice 1 (0) is skipped on serialize — legacy bytes unchanged.
    let plain = serde_json::to_string(&note).unwrap();
    assert!(!plain.contains("\"voice\""), "voice 1 must not serialize: {plain}");
    // Voice 3 (stored 2) serializes and round-trips.
    note.voice = 2;
    assert!(note.validate().is_ok());
    let voiced = serde_json::to_string(&note).unwrap();
    assert!(voiced.contains("\"voice\":2"), "voice must serialize: {voiced}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&voiced).unwrap();
    assert_eq!(back.voice, 2);
    // Out-of-range voices refuse at validation.
    note.voice = 4;
    assert!(note.validate().is_err(), "voice 5 (stored 4) must refuse");
    // A legacy document without the field loads as voice 1.
    let legacy = voiced.replace(",\"voice\":2", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.voice, 0);
}

// Batch 456: the grace flag persists on the note contract
// (additive field): grace notes serialize with `"grace":true`,
// plain notes (and legacy documents without the field) stay
// byte-identical and load as non-grace.
#[test]
fn note_grace_persists_and_legacy_loads_plain() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(!plain.contains("\"grace\""), "plain note must not serialize grace: {plain}");
    note.grace = true;
    let graced = serde_json::to_string(&note).unwrap();
    assert!(graced.contains("\"grace\":true"), "grace must serialize: {graced}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&graced).unwrap();
    assert!(back.grace);
    // A legacy document without the field loads as non-grace.
    let legacy = graced.replace(",\"grace\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.grace);
}

// Batch 479: the stem-up override persists on the note contract
// (additive field): Some(true/false) serialize, None (and legacy
// documents without the field) stay byte-identical / load as None.
#[test]
fn note_stem_up_persists_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(!plain.contains("\"stem_up\""), "auto must not serialize: {plain}");
    note.stem_up = Some(true);
    let up = serde_json::to_string(&note).unwrap();
    assert!(up.contains("\"stem_up\":true"), "{up}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&up).unwrap();
    assert_eq!(back.stem_up, Some(true));
    note.stem_up = Some(false);
    let down = serde_json::to_string(&note).unwrap();
    assert!(down.contains("\"stem_up\":false"), "{down}");
    let legacy = down.replace(",\"stem_up\":false", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.stem_up, None);
}

// Batch 495: the fermata flag persists on the note contract
// (additive field): fermata notes serialize with
// `"fermata":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load as unmarked.
#[test]
fn note_fermata_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(!plain.contains("\"fermata\""), "plain note must not serialize fermata: {plain}");
    note.fermata = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"fermata\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.fermata);
    let legacy = marked.replace(",\"fermata\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.fermata);
}

// Batch 496: slur flags persist on the note contract
// (additive fields): set flags serialize, unset stays
// byte-identical, legacy documents load unmarked.
#[test]
fn note_slur_flags_persist_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("slur"),
        "plain note must not serialize slur flags: {plain}"
    );
    note.slur_start = true;
    note.slur_end = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(
        marked.contains("\"slur_start\":true") && marked.contains("\"slur_end\":true"),
        "{marked}"
    );
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.slur_start && back.slur_end);
    let legacy = marked
        .replace(",\"slur_start\":true", "")
        .replace(",\"slur_end\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.slur_start && !legacy_note.slur_end);
}

// Batch 498: the hairpin role persists on the note contract
// (additive field): nonzero roles serialize, zero stays
// byte-identical, legacy documents load as none, and validate
// bounds the role to 0..=4.
#[test]
fn note_hairpin_role_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("hairpin"),
        "plain note must not serialize hairpin: {plain}"
    );
    assert!(note.validate().is_ok());
    note.hairpin = 1;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"hairpin\":1"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.hairpin, 1);
    let legacy = marked.replace(",\"hairpin\":1", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.hairpin, 0);
    note.hairpin = 5;
    assert!(note.validate().is_err(), "role 5 must refuse validation");
}

// Batch 499: the breath flag persists on the note contract
// (additive field): marked notes serialize with
// `"breath":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load as unmarked.
#[test]
fn note_breath_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"breath\""),
        "plain note must not serialize breath: {plain}"
    );
    note.breath = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"breath\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.breath);
    let legacy = marked.replace(",\"breath\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.breath);
}

// Batch 502: the ottava role persists on the note contract
// (additive field): nonzero roles serialize, zero stays
// byte-identical, legacy documents load as none, and validate
// bounds the role to 0..=4.
#[test]
fn note_ottava_role_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 76,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("ottava"),
        "plain note must not serialize ottava: {plain}"
    );
    assert!(note.validate().is_ok());
    note.ottava = 1;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"ottava\":1"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.ottava, 1);
    let legacy = marked.replace(",\"ottava\":1", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.ottava, 0);
    // Batch 600: two-octave roles 5..=8 are valid; 9 refuses.
    note.ottava = 8;
    assert!(note.validate().is_ok(), "role 8 (15mb end) must validate");
    note.ottava = 9;
    assert!(note.validate().is_err(), "role 9 must refuse validation");
}

// Batch 511: the ornament mark persists on the note contract
// (additive field): nonzero marks serialize, zero stays
// byte-identical, legacy documents load as none, and validate
// bounds the mark to 0..=7.
#[test]
fn note_ornament_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("ornament"),
        "plain note must not serialize ornament: {plain}"
    );
    assert!(note.validate().is_ok());
    note.ornament = 2;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"ornament\":2"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.ornament, 2);
    let legacy = marked.replace(",\"ornament\":2", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.ornament, 0);
    note.ornament = 6;
    assert!(note.validate().is_ok(), "ornament 6 (shake) must validate");
    note.ornament = 7;
    assert!(note.validate().is_ok(), "ornament 7 (schleifer) must validate");
    note.ornament = 8;
    assert!(note.validate().is_err(), "ornament 8 must refuse validation");
}

// Batch 514: the arpeggio flag persists on the note contract
// (additive field): marked notes serialize with
// `"arpeggio":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load unmarked.
#[test]
fn note_arpeggio_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"arpeggio\""),
        "plain note must not serialize arpeggio: {plain}"
    );
    note.arpeggio = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"arpeggio\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.arpeggio);
    let legacy = marked.replace(",\"arpeggio\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.arpeggio);
}

// Batch 516: the tremolo slash count persists on the note
// contract (additive field): nonzero counts serialize, zero
// stays byte-identical, legacy documents load as none, and
// validate bounds the count to 0..=3.
#[test]
fn note_tremolo_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("tremolo"),
        "plain note must not serialize tremolo: {plain}"
    );
    assert!(note.validate().is_ok());
    note.tremolo = 2;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"tremolo\":2"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.tremolo, 2);
    let legacy = marked.replace(",\"tremolo\":2", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.tremolo, 0);
    note.tremolo = 4;
    assert!(note.validate().is_err(), "tremolo 4 must refuse validation");
}

// Batch 517: glissando flags persist on the note contract
// (additive fields): set flags serialize, unset stays
// byte-identical, legacy documents load unmarked.
#[test]
fn note_gliss_flags_persist_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("gliss"),
        "plain note must not serialize gliss flags: {plain}"
    );
    note.gliss_start = true;
    note.gliss_end = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(
        marked.contains("\"gliss_start\":true") && marked.contains("\"gliss_end\":true"),
        "{marked}"
    );
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.gliss_start && back.gliss_end);
    let legacy = marked
        .replace(",\"gliss_start\":true", "")
        .replace(",\"gliss_end\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.gliss_start && !legacy_note.gliss_end);
}

// Batch 518: the cue flag persists on the note contract
// (additive field): marked notes serialize with `"cue":true`,
// plain notes (and legacy documents without the field) stay
// byte-identical and load unmarked.
#[test]
fn note_cue_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"cue\""),
        "plain note must not serialize cue: {plain}"
    );
    note.cue = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"cue\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.cue);
    let legacy = marked.replace(",\"cue\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.cue);
}

// Batch 519: the harmonic flag persists on the note contract
// (additive field): marked notes serialize with
// `"harmonic":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load unmarked.
#[test]
fn note_harmonic_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"harmonic\""),
        "plain note must not serialize harmonic: {plain}"
    );
    note.harmonic = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"harmonic\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.harmonic);
    let legacy = marked.replace(",\"harmonic\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.harmonic);
}

// Batch 520: in-environment long-session soak (ignored by
// default; run explicitly with --ignored on a host). Repeatedly
// bounces a small project through the offline render path and
// pins the invariants a long session needs: every bounce
// succeeds, output size stays identical, and RSS growth after
// warm-up stays bounded (no per-bounce leak).
#[test]
#[ignore = "long-session soak: run explicitly with --ignored"]
fn long_session_bounce_soak_is_stable() {
    let fixture = CoreProjectLoadFixture::new("soak");
    let core = &fixture.core;
    let audio = core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("soak-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000 * 4);
    assert!(core.add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let midi = core.add_midi_track();
    assert_ne!(midi, 0);
    for beat in 0..8 {
        let start = core.beats_to_samples(f64::from(beat));
        core.set_midi_note(
            midi,
            60 + (beat % 4) as u8 * 2,
            90,
            start,
            core.beats_to_samples(f64::from(beat) + 0.9) - start,
        );
    }
    let rss_kb = || {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status.lines().find_map(|line| {
                    line.strip_prefix("VmRSS:")
                        .and_then(|rest| rest.trim().strip_suffix(" kB"))
                        .and_then(|value| value.trim().parse::<u64>().ok())
                })
            })
            .unwrap_or(0)
    };
    let bounce_path = fixture.directory.join("soak-bounce.wav");
    let mut expected_len: Option<u64> = None;
    let mut warm_rss_kb = 0u64;
    for iteration in 0..48 {
        assert!(
            core.bounce_project(bounce_path.to_str().unwrap(), 0),
            "soak bounce {iteration} must succeed"
        );
        let len = std::fs::metadata(&bounce_path).unwrap().len();
        assert!(len > 44, "soak bounce {iteration} wrote audio (len {len})");
        match expected_len {
            None => expected_len = Some(len),
            Some(expected) => assert_eq!(len, expected, "bounce {iteration} length drifted"),
        }
        if iteration == 2 {
            warm_rss_kb = rss_kb();
        }
    }
    let final_rss_kb = rss_kb();
    let growth_kb = final_rss_kb.saturating_sub(warm_rss_kb);
    eprintln!(
        "soak: warm_rss={warm_rss_kb} kB final_rss={final_rss_kb} kB growth={growth_kb} kB out_len={}",
        expected_len.unwrap_or(0)
    );
    assert!(
        growth_kb < 512 * 1024,
        "RSS growth over 48 bounces must stay bounded: {growth_kb} kB"
    );
    let _ = std::fs::remove_file(&bounce_path);
}

// Batch 549: large-project soak (ignored by default; run
// explicitly with --ignored on a host). Builds a 64-track
// project (32 audio regions + 32 MIDI tracks), then runs
// save -> load -> bounce cycles on fresh cores, pinning:
// every cycle succeeds, the track count survives the round
// trip, bounce length is identical, and RSS growth after
// the first cycle stays bounded.
#[test]
#[ignore = "large-project soak: run explicitly with --ignored"]
fn large_project_save_load_bounce_cycles_are_stable() {
    let fixture = CoreProjectLoadFixture::new("large-soak");
    let core = &fixture.core;
    let wav = fixture.directory.join("large-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000 * 4);
    for _ in 0..32 {
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(core.add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    }
    for track_index in 0..32u32 {
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        for beat in 0..16 {
            let start = core.beats_to_samples(f64::from(beat) * 2.0);
            core.set_midi_note(
                midi,
                48 + ((beat + track_index) % 24) as u8,
                90,
                start,
                core.beats_to_samples(f64::from(beat) * 2.0 + 0.9) - start,
            );
        }
    }
    assert_eq!(
        fixture.document().tracks.len(),
        64,
        "64 tracks before cycling"
    );

    let rss_kb = || {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status.lines().find_map(|line| {
                    line.strip_prefix("VmRSS:")
                        .and_then(|rest| rest.trim().strip_suffix(" kB"))
                        .and_then(|value| value.trim().parse::<u64>().ok())
                })
            })
            .unwrap_or(0)
    };
    let bounce_path = fixture.directory.join("large-soak-bounce.wav");
    let mut expected_len: Option<u64> = None;
    let mut warm_rss_kb = 0u64;
    for cycle in 0..6 {
        assert!(
            core.save_project(&fixture.path),
            "large soak save cycle {cycle} must succeed"
        );
        let fresh =
            crate::HirariCore::new_offline().expect("fresh offline Core must initialize");
        assert!(
            fresh.load_project(&fixture.path),
            "large soak load cycle {cycle} must succeed"
        );
        let document = fresh
            .project_document_snapshot_v2("large-soak", fresh.get_tempo())
            .expect("fresh document snapshot must succeed");
        assert_eq!(
            document.tracks.len(),
            64,
            "track count survived cycle {cycle}"
        );
        assert!(
            fresh.bounce_project(bounce_path.to_str().unwrap(), 0),
            "large soak bounce cycle {cycle} must succeed"
        );
        let len = std::fs::metadata(&bounce_path).unwrap().len();
        assert!(len > 44, "bounce cycle {cycle} wrote audio (len {len})");
        match expected_len {
            None => expected_len = Some(len),
            Some(expected) => {
                assert_eq!(len, expected, "bounce length drifted at cycle {cycle}")
            }
        }
        if cycle == 0 {
            warm_rss_kb = rss_kb();
        }
    }
    let final_rss_kb = rss_kb();
    let growth_kb = final_rss_kb.saturating_sub(warm_rss_kb);
    eprintln!(
        "large-soak: tracks=64 cycles=6 out_len={} warm_rss={warm_rss_kb} kB final_rss={final_rss_kb} kB growth={growth_kb} kB",
        expected_len.unwrap_or(0)
    );
    assert!(
        growth_kb < 512 * 1024,
        "RSS growth over 6 large cycles must stay bounded: {growth_kb} kB"
    );
    let _ = std::fs::remove_file(&bounce_path);
}

// Batch 554: the center-stem prototype wired as an explicit
// offline file separation. A synthetic stereo mix (centered
// 750 Hz tone + opposite-phase 2250 Hz tone at 48 kHz, both
// bin-centered for a 2048 FFT) must land the center tone in
// the vocal file and the side tone in the accompaniment,
// with the two outputs reconstructing the mix.
#[test]
fn center_stem_separation_writes_vocal_and_accompaniment_wavs() {
    let fixture = CoreProjectLoadFixture::new("center-sep");
    let core = &fixture.core;
    let frames = 16384usize;
    let mut mix = vec![0.0f32; frames * 2];
    for i in 0..frames {
        let t = i as f64 / 48_000.0;
        let center = 0.5 * (2.0 * std::f64::consts::PI * 750.0 * t).sin();
        let side = 0.5 * (2.0 * std::f64::consts::PI * 2250.0 * t).sin();
        mix[2 * i] = (center + side) as f32;
        mix[2 * i + 1] = (center - side) as f32;
    }
    let input_path = fixture.directory.join("mix.wav");
    crate::export::write_wav_pcm16(&input_path, &mix, 48_000, 2).expect("mix wav writes");
    let vocal_path = fixture.directory.join("vocal.wav");
    let accomp_path = fixture.directory.join("accompaniment.wav");
    let document: serde_json::Value = serde_json::from_str(
        &core.separate_center_stems_diagnostic_json(
            &input_path.to_string_lossy(),
            &vocal_path.to_string_lossy(),
            &accomp_path.to_string_lossy(),
        ),
    )
    .expect("diagnostic JSON parses");
    assert_eq!(document["ok"], true, "separation succeeds: {document}");
    assert_eq!(document["backend"], "classical_center_mask_v1");
    assert_eq!(document["frames"], frames);

    let decode = |path: &std::path::Path| {
        crate::preview_audio_runtime::decode_wav(path).expect("output wav decodes")
    };
    let (vocal, vocal_rate, vocal_channels, _) = decode(&vocal_path);
    let (accomp, _, accomp_channels, _) = decode(&accomp_path);
    assert_eq!((vocal_rate.round() as u32, vocal_channels), (48_000, 2));
    assert_eq!(accomp_channels, 2);
    assert_eq!(vocal.len(), mix.len());
    assert_eq!(accomp.len(), mix.len());

    // Reconstruction within PCM16 quantization + DSP residue.
    let mut max_err = 0.0f32;
    for i in 0..mix.len() {
        max_err = max_err.max((vocal[i] + accomp[i] - mix[i]).abs());
    }
    assert!(max_err < 0.01, "reconstruction error {max_err}");

    let band_energy = |samples: &[f32], hz: f64| -> f64 {
        let lo = frames / 4;
        let hi = frames - frames / 4;
        let mut total = 0.0f64;
        for channel in 0..2 {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for i in lo..hi {
                let phase = 2.0 * std::f64::consts::PI * hz * i as f64 / 48_000.0;
                let v = f64::from(samples[i * 2 + channel]);
                re += v * phase.cos();
                im -= v * phase.sin();
            }
            total += re * re + im * im;
        }
        total
    };
    let center_db =
        10.0 * (band_energy(&vocal, 750.0) / band_energy(&accomp, 750.0).max(1.0e-30)).log10();
    let side_db =
        10.0 * (band_energy(&accomp, 2250.0) / band_energy(&vocal, 2250.0).max(1.0e-30)).log10();
    eprintln!(
        "center-sep-file: center vocal/acc {center_db:.1} dB, side acc/vocal {side_db:.1} dB, max_err {max_err:e}"
    );
    assert!(center_db > 13.0, "center tone in vocal file: {center_db} dB");
    assert!(
        side_db > 13.0,
        "side tone in accompaniment file: {side_db} dB"
    );

    // Missing input fails as a diagnostic, not a panic.
    let failure: serde_json::Value = serde_json::from_str(
        &core.separate_center_stems_diagnostic_json(
            &fixture.directory.join("missing.wav").to_string_lossy(),
            &vocal_path.to_string_lossy(),
            &accomp_path.to_string_lossy(),
        ),
    )
    .expect("failure JSON parses");
    assert_eq!(failure["ok"], false, "missing input refused: {failure}");
}

// Batch 556: the four-plane separator wired as an offline
// file separation beside the input, measured through the
// PCM16 round trip on the synthetic band/click mix.
#[test]
fn four_stem_separation_writes_plane_wavs_beside_input() {
    let fixture = CoreProjectLoadFixture::new("four-sep");
    let core = &fixture.core;
    let frames = 16384usize;
    let click_starts = [2048usize, 6144, 10240, 14336];
    let mut mix = vec![0.0f32; frames * 2];
    let mut noise_state = 0x1234_5678u32;
    for i in 0..frames {
        let t = i as f64;
        let bass = 0.5 * (2.0 * std::f64::consts::PI * 2.0 * t / 2048.0).sin();
        let vocal = 0.5 * (2.0 * std::f64::consts::PI * 32.0 * t / 2048.0).sin();
        let side = 0.5 * (2.0 * std::f64::consts::PI * 96.0 * t / 2048.0).sin();
        let mut click = 0.0f64;
        for &cs in &click_starts {
            if i >= cs && i < cs + 128 {
                noise_state = noise_state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let n = ((noise_state >> 8) & 0xFFFF) as f64 / 32768.0 - 1.0;
                click += n * (1.0 - (i - cs) as f64 / 128.0);
            }
        }
        mix[2 * i] = (bass + vocal + side + click) as f32;
        mix[2 * i + 1] = (bass + vocal - side + click) as f32;
    }
    // Scale below PCM16 clipping so the file round trip is
    // quantization-only (the unscaled sum peaks near 2.5).
    for sample in &mut mix {
        *sample *= 0.3;
    }
    let input_path = fixture.directory.join("mix.wav");
    crate::export::write_wav_pcm16(&input_path, &mix, 48_000, 2).expect("mix wav writes");
    let document: serde_json::Value = serde_json::from_str(
        &core.separate_four_stems_diagnostic_json(&input_path.to_string_lossy()),
    )
    .expect("diagnostic JSON parses");
    assert_eq!(document["ok"], true, "separation succeeds: {document}");
    assert_eq!(document["backend"], "classical_four_stem_v1");
    assert_eq!(document["frames"], frames);

    let decode = |name: &str| {
        let path_str = document["paths"][name].as_str().expect("plane path present");
        let (samples, rate, channels, _) =
            crate::preview_audio_runtime::decode_wav(std::path::Path::new(path_str))
                .expect("plane wav decodes");
        assert_eq!((rate.round() as u32, channels), (48_000, 2), "{name} header");
        samples
    };
    let vocals = decode("vocals");
    let drums = decode("drums");
    let bass = decode("bass");
    let other = decode("other");
    for plane in [&vocals, &drums, &bass, &other] {
        assert_eq!(plane.len(), mix.len());
    }
    let mut max_err = 0.0f32;
    for i in 0..mix.len() {
        max_err = max_err.max((vocals[i] + drums[i] + bass[i] + other[i] - mix[i]).abs());
    }
    assert!(max_err < 0.01, "four-plane reconstruction error {max_err}");

    let band_energy = |samples: &[f32], bin: usize| -> f64 {
        let lo = frames / 4;
        let hi = frames - frames / 4;
        let mut total = 0.0f64;
        for ch in 0..2 {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for i in lo..hi {
                let phase = 2.0 * std::f64::consts::PI * bin as f64 * i as f64 / 2048.0;
                let v = f64::from(samples[i * 2 + ch]);
                re += v * phase.cos();
                im -= v * phase.sin();
            }
            total += re * re + im * im;
        }
        total
    };
    let db = |a: f64, b: f64| 10.0 * (a / b.max(1.0e-30)).log10();
    let bass_db = db(band_energy(&bass, 2), band_energy(&vocals, 2));
    let vocal_db = db(band_energy(&vocals, 32), band_energy(&other, 32));
    let other_db = db(band_energy(&other, 96), band_energy(&vocals, 96));
    eprintln!(
        "four-sep-file: bass {bass_db:.1} dB, vocal {vocal_db:.1} dB, other {other_db:.1} dB, max_err {max_err:e}"
    );
    assert!(bass_db > 13.0, "bass tone in bass file: {bass_db} dB");
    assert!(vocal_db > 13.0, "vocal tone in vocals file: {vocal_db} dB");
    assert!(other_db > 13.0, "side tone in other file: {other_db} dB");
}

// Batch 520/521: host audio/MIDI device enumeration probe
// (ignored by default; run explicitly with --ignored on a host
// with devices). Pins only the catalog contract (JSON arrays
// with uid/name entries when devices exist) — device counts
// are environment facts, printed for the record. Observed on
// the Linux dev host (2026-12-13): MIDI enumerates the real
// ALSA Midi Through endpoints. The audio catalog stays empty
// under cfg(test) by construction (engine_native.rs declines
// the device start on Linux tests) — NOT a backend failure:
// the ignored JACK duplex test in linux_jack_host_tests.rs
// drives the same PipeWire/JACK graph end to end.
#[test]
#[ignore = "requires host audio/MIDI devices: run explicitly with --ignored"]
fn host_devices_enumerate_on_this_machine() {
    // Live-driver core (not the offline fixture): the audio
    // catalog comes from the platform backend's enumeration.
    let core = crate::HirariCore::new().expect("live core must initialize");
    let audio_json = core.list_audio_devices_json();
    let audio: serde_json::Value = serde_json::from_str(&audio_json).unwrap();
    let audio_devices = audio.as_array().expect("audio catalog is an array");
    for device in audio_devices {
        assert!(device.get("uid").is_some(), "audio device entry: {device}");
        assert!(device.get("name").is_some(), "audio device entry: {device}");
    }
    eprintln!("audio devices ({}): {audio_json}", audio_devices.len());
    // The Linux JACK catalog only answers while the realtime
    // driver runs (view_list_devices_json gates on it), so
    // start playback and poll briefly before reporting.
    core.set_playing(true);
    let mut live_json = String::new();
    for _ in 0..50 {
        live_json = core.list_audio_devices_json();
        if live_json != "[]" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    eprintln!(
        "audio devices while playing (ready={}): {live_json}",
        core.is_audio_device_ready()
    );
    eprintln!(
        "driver diagnostic (silent_fallback={}): {}",
        core.is_silent_audio_fallback(),
        core.audio_driver_diagnostic_json()
    );
    if live_json != "[]" {
        let live: serde_json::Value = serde_json::from_str(&live_json).unwrap();
        let live_devices = live.as_array().expect("live audio catalog is an array");
        for device in live_devices {
            assert!(device.get("uid").is_some(), "live audio device entry: {device}");
            assert!(device.get("name").is_some(), "live audio device entry: {device}");
        }
    }
    core.set_playing(false);
    let midi_json = core.list_midi_devices_json();
    let midi: serde_json::Value = serde_json::from_str(&midi_json).unwrap();
    let midi_devices = midi.as_array().expect("midi catalog is an array");
    eprintln!("midi endpoints ({}): {midi_json}", midi_devices.len());
}

// Batch 522: the fingering digit persists on the note
// contract (additive field): nonzero digits serialize, zero
// stays byte-identical, legacy documents load as none, and
// validate bounds the digit to 0..=5.
#[test]
fn note_fingering_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("fingering"),
        "plain note must not serialize fingering: {plain}"
    );
    assert!(note.validate().is_ok());
    note.fingering = 3;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"fingering\":3"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.fingering, 3);
    let legacy = marked.replace(",\"fingering\":3", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.fingering, 0);
    note.fingering = 6;
    assert!(note.validate().is_err(), "fingering 6 must refuse validation");
}

// Batch 526: the let-ring flag persists on the note contract
// (additive field): marked notes serialize with
// `"let_ring":true`, plain notes (and legacy documents without
// the field) stay byte-identical and load unmarked.
#[test]
fn note_let_ring_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("let_ring"),
        "plain note must not serialize let_ring: {plain}"
    );
    note.let_ring = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"let_ring\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.let_ring);
    let legacy = marked.replace(",\"let_ring\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.let_ring);
}

// Batch 531: the slash-head flag persists on the note
// contract (additive field): marked notes serialize with
// `"slash_head":true`, plain notes (and legacy documents
// without the field) stay byte-identical and load unmarked.
#[test]
fn note_slash_head_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("slash_head"),
        "plain note must not serialize slash_head: {plain}"
    );
    note.slash_head = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"slash_head\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.slash_head);
    let legacy = marked.replace(",\"slash_head\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.slash_head);
}

// Batch 532: the string number persists on the note contract
// (additive field): nonzero digits serialize, zero stays
// byte-identical, legacy documents load as none, and validate
// bounds the digit to 0..=6.
#[test]
fn note_string_number_persists_validates_bounds_and_legacy_loads_none() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("string_number"),
        "plain note must not serialize string_number: {plain}"
    );
    assert!(note.validate().is_ok());
    note.string_number = 4;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"string_number\":4"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert_eq!(back.string_number, 4);
    let legacy = marked.replace(",\"string_number\":4", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert_eq!(legacy_note.string_number, 0);
    note.string_number = 7;
    assert!(note.validate().is_err(), "string 7 must refuse validation");
}

// Batch 533: the parenthesized flag persists on the note
// contract (additive field): marked notes serialize with
// `"parenthesized":true`, plain notes (and legacy documents
// without the field) stay byte-identical and load unmarked.
#[test]
fn note_parenthesized_persists_and_legacy_loads_unmarked() {
    let mut note = crate::project_contracts::MidiNoteContract {
        track_id: 1,
        region_id: 0,
        pitch: 64,
        midi_channel: 0,
        articulation: 0,
        velocity: 100,
        start_sample: 0,
        length_samples: 600,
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
    };
    let plain = serde_json::to_string(&note).unwrap();
    assert!(
        !plain.contains("\"parenthesized\""),
        "plain note must not serialize parenthesized: {plain}"
    );
    note.parenthesized = true;
    let marked = serde_json::to_string(&note).unwrap();
    assert!(marked.contains("\"parenthesized\":true"), "{marked}");
    let back: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&marked).unwrap();
    assert!(back.parenthesized);
    let legacy = marked.replace(",\"parenthesized\":true", "");
    let legacy_note: crate::project_contracts::MidiNoteContract =
        serde_json::from_str(&legacy).unwrap();
    assert!(!legacy_note.parenthesized);
}

// ARA2 region binding: the endpoint binds to a live engine region's
// real metadata, and unknown regions refuse.
#[test]
fn ara2_bind_region_document_uses_engine_metadata() {
    let fixture = CoreProjectLoadFixture::new("ara2-bind-region");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    assert_eq!(bound["sample_count"], 4_800);
    assert_eq!(bound["channels"], 2);
    let snapshot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_document_snapshot_json()).unwrap();
    assert_eq!(
        snapshot["document"]["region_id"],
        format!("track:{audio}:region:{region_id}")
    );
    assert_eq!(snapshot["document"]["sample_count"], 4_800);

    // The bound document accepts the analysis lifecycle.
    let requested = fixture.core.ara2_request_analysis_json(
        "{\"id\":\"pitch\",\"kind\":\"pitch\",\"start_sample\":0,\"end_sample\":4800}",
    );
    assert!(requested.contains("\"ok\":true"), "analysis request: {requested}");

    let missing: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, 999))
            .unwrap();
    assert_eq!(missing["ok"], false);
    assert_eq!(missing["code"], "ara2_source_unavailable");
}

// ARA2 pitch publishing: VariAudio segments become the bound
// document's note segments with sample-domain bounds and semitone
// pitches; publishing before binding refuses.
#[test]
fn ara2_publish_region_pitch_segments_from_vari_audio() {
    let fixture = CoreProjectLoadFixture::new("ara2-publish");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-publish-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.05, 0.1, 1300.0, 1200.0));

    let unbound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(unbound["ok"], false, "publish before bind must refuse: {unbound}");

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    let published: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(published["ok"], true, "publish must succeed: {published}");
    assert_eq!(published["segments"], 2);

    let snapshot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_document_snapshot_json()).unwrap();
    let segments = snapshot["document"]["note_segments"].as_array().unwrap();
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0]["start_sample"], 0);
    assert_eq!(segments[0]["end_sample"], 2_400);
    assert_eq!(segments[0]["pitch"], 12.0);
    assert_eq!(segments[1]["start_sample"], 2_400);
    assert_eq!(segments[1]["pitch"], 13.0);
    assert_eq!(segments[1]["formant"], 2.0);
}

// ARA2 replay: edited partner segments land back in the VariAudio
// store (pitch becomes detected, formant ratio becomes offset) as one
// undo step; replaying against a different region refuses.
#[test]
fn ara2_apply_region_pitch_segments_replays_into_the_store() {
    let fixture = CoreProjectLoadFixture::new("ara2-apply");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-apply-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.05, 0.1, 1300.0, 1200.0));

    // Unbound endpoint refuses.
    let unbound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_apply_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(unbound["code"], "ara2_document_unbound");

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    let edited = fixture.core.ara2_set_note_segments_json(
        "[{\"id\":\"n1\",\"start_sample\":0,\"end_sample\":2400,\"pitch\":24.0,\"gain_db\":0.0,\"formant\":2.0},\
         {\"id\":\"n2\",\"start_sample\":2400,\"end_sample\":4800,\"pitch\":36.0,\"gain_db\":0.0,\"formant\":0.5}]",
    );
    assert!(edited.contains("\"ok\":true"), "set segments: {edited}");

    let applied: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_apply_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(applied["ok"], true, "apply must succeed: {applied}");
    assert_eq!(applied["segments"], 2);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0].detected_pitch_cents, 2400.0);
    assert_eq!(segments[0].pitch_offset_cents, 0.0);
    assert_eq!(segments[0].formant_offset_cents, 1200.0);
    assert_eq!(segments[1].detected_pitch_cents, 3600.0);
    assert_eq!(segments[1].formant_offset_cents, -1200.0);

    // Wrong region refuses without changes.
    let mismatch: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_apply_region_pitch_segments_json(audio, 999))
            .unwrap();
    assert_eq!(mismatch["code"], "ara2_document_mismatch");

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].detected_pitch_cents, 0.0);
    assert_eq!(segments[0].pitch_offset_cents, 1200.0);
    assert_eq!(segments[1].pitch_offset_cents, 1300.0);
}

/// Linux-only: the X11 root window id (the parent the real plugin's
/// editor view attaches under in this test). Returns None on
/// non-Linux targets or when no display is reachable — the test
/// then skips, exactly like the multi-out fixture guard.
#[cfg(target_os = "linux")]
fn x11_root_window_id() -> Option<u64> {
    use std::ffi::c_void;
    #[link(name = "X11")]
    extern "C" {
        fn XOpenDisplay(display_name: *const std::ffi::c_char) -> *mut c_void;
        fn XDefaultRootWindow(display: *mut c_void) -> u64;
        fn XCloseDisplay(display: *mut c_void) -> i32;
    }
    unsafe {
        let display = XOpenDisplay(std::ptr::null());
        if display.is_null() {
            return None;
        }
        let root = XDefaultRootWindow(display);
        let _ = XCloseDisplay(display);
        (root != 0).then_some(root)
    }
}

/// Batch 451: real-fixture ARA editor lifecycle end to end.
/// Inserts the vendored ARATestPlugInAra2.vst3 (real ARA factory,
/// editor view, playback renderer) into the sandbox, binds the
/// live session to a real region, publishes a nonzero X11 parent,
/// and proves the whole chain through the public JSON surface:
/// worker probe reports the ARA factory, the live session binds
/// on restart, the editor view becomes available/created/
/// attached under the parent, and close detaches it honestly
/// (restarted away, stash cleared). Skips cleanly when the
/// fixture, the SDK worker, or an X display is unavailable.
#[cfg(target_os = "linux")]
#[test]
fn ara2_real_fixture_editor_lifecycle_attach_and_close() {
    // No explicit guard here: CoreProjectLoadFixture::new takes
    // native_engine_test_guard itself (the mutex is non-reentrant).
    let fixture_path = std::env::var_os("HIRARI_ARA_FIXTURE")
        .map(std::path::PathBuf::from)
        .filter(|path| path.exists())
        .or_else(|| {
            let candidate = std::path::PathBuf::from(
                "/home/aislopbox/work/Hirari-ara2test/plugins/ARATestPlugInAra2.vst3",
            );
            candidate.exists().then_some(candidate)
        });
    let Some(fixture_path) = fixture_path else {
        eprintln!("ARA lifecycle test skipped: no HIRARI_ARA_FIXTURE");
        return;
    };
    let Some(parent_handle) = x11_root_window_id() else {
        eprintln!("ARA lifecycle test skipped: no X11 display");
        return;
    };
    // Same admission contract as the multi-out fixture test: the
    // parent dir must be a scan root before admission runs.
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
    let fixture = CoreProjectLoadFixture::new("ara2-lifecycle");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-lifecycle-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .apply_audio_config(48_000, 512));
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    // Factory probe first: the worker must report the ARA factory
    // for this exact bundle (the capability gate auto-bind uses).

    let probed = crate::plugin_catalog::probe_worker_parameters(
        fixture_path.to_str().expect("fixture path is UTF-8"),
    )
    .expect("worker probe must answer for the ARA fixture");
    let probe_value: serde_json::Value =
        serde_json::from_str(&probed).expect("probe JSON parses");
    assert!(
        probe_value["ara_factory_id"]
            .as_str()
            .is_some_and(|id| id.contains("testplugin")),
        "probe must report the ARA test factory: {probe_value}"
    );
    assert!(
        fixture
            .core
            .add_sandboxed_plugin_silent(audio, fixture_path.to_str().unwrap()),
        "ARA fixture must insert into the sandbox"
    );

    // Bind the live session to the region (endpoint + worker cache).
    let bound_doc: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .ara2_bind_region_document_json("Aratest", audio, region_id),
    )
    .unwrap();
    assert_eq!(bound_doc["ok"], true, "endpoint bind: {bound_doc}");
    let bound_session: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(bound_session["ok"], true, "session bind: {bound_session}");

    // Publish the parent: this restarts the worker, which rebinds
    // the session and attaches the editor view under the parent.
    let parented: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_parent_json(audio, 0, parent_handle))
            .unwrap();
    assert_eq!(parented["ok"], true, "parent publish: {parented}");

    // Poll the mailbox view state until the attach lands (the worker
    // restart + bind is asynchronous).
    let mut state: serde_json::Value = serde_json::Value::Null;
    for _ in 0..200 {
        state =
            serde_json::from_str(&fixture.core.ara2_editor_view_state_json(audio, 0)).unwrap();
        if state["available"] == true && state["created"] == true && state["attached"] == true {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(state["ok"], true, "editor view state: {state}");
    assert_eq!(state["available"], true, "editor view must be available: {state}");
    assert_eq!(state["created"], true, "editor view must be created: {state}");
    assert_eq!(state["attached"], true, "editor view must attach under the parent: {state}");

    // Close: the live-attached editor must be restarted away, not
    // merely reported closed.
    let closed: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_close_editor_json(audio, 0)).unwrap();
    assert_eq!(closed["ok"], true, "close: {closed}");
    assert_eq!(closed["was_attached"], true, "close must see the live editor: {closed}");
    assert_eq!(closed["detached"], true, "close must detach: {closed}");
    assert_eq!(closed["restarted"], true, "close must restart the worker: {closed}");

    // And the view state agrees afterwards (no longer attached).
    let mut after: serde_json::Value = serde_json::Value::Null;
    for _ in 0..200 {
        after = serde_json::from_str(&fixture.core.ara2_editor_view_state_json(audio, 0)).unwrap();
        if after["attached"] != true {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_ne!(after["attached"], true, "editor must stay detached after close: {after}");
}

/// Batch 454: real-fixture ARA live-session data round trip.
/// Same fixture/bind/attach chain as batch 451, then proves the
/// two data paths the lifecycle test did not touch:
/// 1. harvest: publish the region audio window, request analysis
///    through the live session, harvest the plug-in's analyzed
///    notes and apply them into the region VariAudio store
///    (segments land with the test plug-in's pitch/gain);
/// 2. archive: store the live document archive, verify the
///    endpoint snapshot carries id+bytes, save the project,
///    reload into a fresh core, and verify the archive survived
///    the document round trip (seeded at the fresh bind).
/// Skips cleanly without the fixture, SDK worker, or X display.
#[cfg(target_os = "linux")]
#[test]
fn ara2_real_fixture_harvest_and_archive_round_trip() {
    // No explicit guard here: CoreProjectLoadFixture::new takes
    // native_engine_test_guard itself (the mutex is non-reentrant).
    let fixture_path = std::env::var_os("HIRARI_ARA_FIXTURE")
        .map(std::path::PathBuf::from)
        .filter(|path| path.exists())
        .or_else(|| {
            let candidate = std::path::PathBuf::from(
                "/home/aislopbox/work/Hirari-ara2test/plugins/ARATestPlugInAra2.vst3",
            );
            candidate.exists().then_some(candidate)
        });
    let Some(fixture_path) = fixture_path else {
        eprintln!("ARA harvest/archive test skipped: no HIRARI_ARA_FIXTURE");
        return;
    };
    let Some(parent_handle) = x11_root_window_id() else {
        eprintln!("ARA harvest/archive test skipped: no X11 display");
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
    let fixture = CoreProjectLoadFixture::new("ara2-harvest-archive");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-harvest-tone.wav");
    // 880 Hz-ish test tone at 48 kHz for a full second: long enough
    // for the plug-in analysis + harvest cycle to stage segments.
    write_test_tone_wav(&wav, 48_000, 48_000);
    assert!(fixture.core.apply_audio_config(48_000, 512));
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let probed = crate::plugin_catalog::probe_worker_parameters(
        fixture_path.to_str().expect("fixture path is UTF-8"),
    )
    .expect("worker probe must answer for the ARA fixture");
    let probe_value: serde_json::Value =
        serde_json::from_str(&probed).expect("probe JSON parses");
    assert!(
        probe_value["ara_factory_id"]
            .as_str()
            .is_some_and(|id| id.contains("testplugin")),
        "probe must report the ARA test factory: {probe_value}"
    );
    assert!(
        fixture
            .core
            .add_sandboxed_plugin_silent(audio, fixture_path.to_str().unwrap()),
        "ARA fixture must insert into the sandbox"
    );
    let bound_doc: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .ara2_bind_region_document_json("Aratest", audio, region_id),
    )
    .unwrap();
    assert_eq!(bound_doc["ok"], true, "endpoint bind: {bound_doc}");
    let bound_session: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, region_id)).unwrap();
    assert_eq!(bound_session["ok"], true, "session bind: {bound_session}");
    let parented: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_parent_json(audio, 0, parent_handle))
            .unwrap();
    assert_eq!(parented["ok"], true, "parent publish: {parented}");

    // Poll until the editor/session is live (same async restart as 451).
    let mut state: serde_json::Value = serde_json::Value::Null;
    for _ in 0..200 {
        state =
            serde_json::from_str(&fixture.core.ara2_editor_view_state_json(audio, 0)).unwrap();
        if state["available"] == true && state["created"] == true && state["attached"] == true {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(state["attached"], true, "editor must attach first: {state}");

    // 1) Harvest: publish the audio window, request pitch analysis,
    //    then harvest+apply (retrying while the worker stages it).
    let window: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .ara2_publish_region_audio_window_json(audio, 0, region_id, 0, 8_192),
    )
    .unwrap();
    assert_eq!(window["ok"], true, "audio window publish: {window}");
    let analysis = fixture.core.ara2_request_analysis_json(
        "{\"id\":\"pitch\",\"kind\":\"pitch\",\"start_sample\":0,\"end_sample\":8192}",
    );
    assert!(analysis.contains("\"ok\":true"), "analysis request: {analysis}");
    // Harvest is two-phase (ara2_harvest_and_apply_json doc): the
    // first call arms the mailbox flag (and copies the still-empty
    // staging); the worker stages on its process blocks and (batch
    // 454 worker fix) keeps the flag armed while the async analysis
    // is still running instead of publishing an empty snapshot. So:
    // arm, then drive process blocks (bounces) until the staged
    // snapshot is non-empty, polling the copy side between drives.
    let mut harvested: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id))
            .unwrap();
    if harvested["ok"] != true {
        assert_eq!(
            harvested["code"], "ara2_no_harvested_segments",
            "first call must arm the request honestly: {harvested}"
        );
        for iter in 0..24 {
            let bounce_path = fixture
                .directory
                .join(format!("harvest-drive-{iter}.wav"));
            assert!(
                fixture.core.bounce_project(bounce_path.to_str().unwrap(), 0),
                "drive bounce must render through the ARA slot"
            );
            harvested = serde_json::from_str(
                &fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id),
            )
            .unwrap();
            if harvested["ok"] == true {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    assert_eq!(harvested["ok"], true, "harvest+apply must succeed: {harvested}");
    let harvested_count = harvested["segments"].as_u64().expect("segments count");
    assert!(harvested_count >= 1, "plug-in must stage >=1 segment: {harvested}");
    // The harvested segments landed in the region VariAudio store.
    let stored = fixture.document().regions[0].audio_note_segments.clone();
    assert!(
        stored.len() as u64 >= harvested_count,
        "VariAudio store must carry the harvested segments: {stored:?}"
    );
    assert!(
        stored.iter().any(|seg| seg.detected_pitch_cents > 0.0),
        "harvested pitch must be positive: {stored:?}"
    );
    // Batch 466: re-harvesting the identical worker snapshot is a
    // deduped no-op (ok + unchanged, no second apply), both via
    // the direct call and via the bound-session poll entry point
    // the UI poll drives.
    let again: serde_json::Value = serde_json::from_str(
        &fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id),
    )
    .unwrap();
    assert_eq!(again["ok"], true, "repeat harvest must succeed: {again}");
    assert_eq!(
        again["unchanged"], true,
        "identical snapshot must dedup: {again}"
    );
    assert_eq!(again["segments"], harvested_count);
    let bound_poll: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_bound_session_json()).unwrap();
    assert_eq!(bound_poll["ok"], true, "bound poll harvest: {bound_poll}");
    assert_eq!(
        bound_poll["unchanged"], true,
        "bound poll must dedup too: {bound_poll}"
    );
    // Batch 480: the bound-session archive store the poll/close
    // paths auto-drive resolves the same slot and stores.
    let bound_store: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_store_bound_session_archive_json()).unwrap();
    assert_eq!(bound_store["ok"], true, "bound archive store: {bound_store}");
    assert!(
        bound_store["archive_bytes"].as_u64().is_some_and(|n| n > 0),
        "bound store must carry bytes: {bound_store}"
    );

    // 2) Archive: store from the live session, verify the endpoint
    //    snapshot carries a non-empty archive, then prove it
    //    survives save -> fresh load -> rebind seeding.
    // Archive stores run on the worker idle tick (no audio drive
    // needed — and a second drive bounce deadlocks against the
    // analysis thread, see the harvest note above), so just poll.
    let mut stored_archive: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .ara2_store_session_archive_json(audio, 0, region_id),
    )
    .unwrap();
    if stored_archive["ok"] != true {
        for _ in 0..120 {
            stored_archive = serde_json::from_str(
                &fixture
                    .core
                    .ara2_store_session_archive_json(audio, 0, region_id),
            )
            .unwrap();
            if stored_archive["ok"] == true {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    assert_eq!(stored_archive["ok"], true, "archive store: {stored_archive}");
    let archive_bytes = stored_archive["archive_bytes"]
        .as_u64()
        .expect("archive byte count");
    assert!(archive_bytes > 0, "archive must be non-empty: {stored_archive}");

    assert!(fixture.core.save_project(&fixture.path));
    let fresh = crate::HirariCore::new_offline().expect("fresh offline core");
    fresh
        .load_project_v2(&fixture.path)
        .expect("ARA project must load into a fresh core");
    let snapshot: serde_json::Value =
        serde_json::from_str(&fresh.ara2_document_snapshot_json()).unwrap();
    let archive_id = snapshot["document"]["archive_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        archive_id.contains("testplugin"),
        "archive id must survive the reload: {snapshot}"
    );
    // Rebind the session in the fresh core: the persisted archive
    // must seed the fresh worker (archive_bytes > 0 reported).
    let fresh_layout: serde_json::Value =
        serde_json::from_str(&fresh.get_project_layout_json()).unwrap();
    let fresh_track = fresh_layout
        .as_array()
        .expect("layout array")
        .iter()
        .find(|track| track["id"].as_u64() == Some(u64::from(audio)) || track["regions"].is_array())
        .and_then(|track| track["id"].as_u64())
        .map(|id| id as u32)
        .unwrap_or(audio);
    let fresh_region = fresh
        .get_project_layout_json()
        .parse::<serde_json::Value>()
        .ok()
        .and_then(|layout| {
            layout
                .as_array()?
                .iter()
                .find(|track| track["id"].as_u64() == Some(u64::from(fresh_track)))
                .and_then(|track| track["regions"].as_array())
                .and_then(|regions| regions.first())
                .and_then(|region| region["id"].as_u64())
                .map(|id| id as u32)
        })
        .unwrap_or(region_id);
    let rebound: serde_json::Value =
        serde_json::from_str(&fresh.ara2_bind_session_json(fresh_track, 0, fresh_region)).unwrap();
    assert_eq!(rebound["ok"], true, "fresh rebind: {rebound}");
    assert!(
        rebound["archive_bytes"].as_u64().is_some_and(|n| n > 0),
        "persisted archive must seed the fresh bind: {rebound}"
    );
}

// ARA2 session persistence: the bound document (with published
// segments) is part of the project file and comes back on load;
// invalid persisted state refuses at save.
#[test]
fn ara2_document_persists_with_the_project() {
    let fixture = CoreProjectLoadFixture::new("ara2-persist");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-persist-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    let published: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_pitch_segments_json(audio, region_id))
            .unwrap();
    assert_eq!(published["ok"], true, "publish must succeed: {published}");

    let mut document = fixture.document();
    let saved = document.ara2_document.clone().expect("build must carry ARA2 state");
    assert_eq!(saved.note_segments.len(), 1);
    assert_eq!(saved.note_segments[0].pitch, 12.0);
    document.save_atomic(&fixture.path).unwrap();

    fixture.core.ara2_unbind_document_json();
    assert!(fixture.core.ara2_document_snapshot_json().contains("\"document\":null"));
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project must hydrate");
    let snapshot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_document_snapshot_json()).unwrap();
    assert_eq!(snapshot["document"]["note_segments"][0]["pitch"], 12.0);

    // A persisted segment outside the bound sample count refuses at save.
    let mut invalid = fixture.document();
    invalid.ara2_document.as_mut().unwrap().sample_count = 10;
    let bad_path = fixture.directory.join("bad.hirari");
    let error = invalid
        .save_atomic(bad_path.to_str().unwrap())
        .expect_err("out-of-range ARA2 segments must refuse");
    assert!(
        error.to_string().contains("ARA2"),
        "the refusal must name the ARA2 state: {error}"
    );
    assert!(!bad_path.exists());
}

// Analysis finalize drives the bound ARA2 document: pitch analysis
// becomes Ready and the fresh segments are published automatically.
#[test]
fn ara2_analysis_finalize_publishes_pitch_segments() {
    let fixture = CoreProjectLoadFixture::new("ara2-auto-publish");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-analysis-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");
    let requested = fixture.core.ara2_request_analysis_json(
        "{\"id\":\"pitch\",\"kind\":\"pitch\",\"start_sample\":0,\"end_sample\":48000}",
    );
    assert!(requested.contains("\"ok\":true"), "request: {requested}");

    assert!(fixture
        .core
        .analyze_region_audio_note_segments(audio, region_id, 48_000.0));

    let snapshot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_document_snapshot_json()).unwrap();
    assert_eq!(snapshot["document"]["analyses"]["pitch"], "Ready");
    let segments = snapshot["document"]["note_segments"].as_array().unwrap();
    assert!(!segments.is_empty(), "analysis must publish segments: {snapshot}");
    let pitch = segments[0]["pitch"].as_f64().unwrap();
    assert!(
        (pitch - 69.0).abs() < 1.0,
        "440 Hz tone must publish near A4 (69), got {pitch}"
    );
}

// ARA2 mailbox window publish: argument bounds refuse first, an
// out-of-range window refuses, and a track without a sandbox plug-in
// reports the missing slot instead of pretending to publish.
#[test]
fn ara2_publish_region_audio_window_validates_and_reports_missing_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-publish-window");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-window-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_audio_window_json(
            audio, 0, region_id, 0, 0,
        ))
        .unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let oversized: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_audio_window_json(
            audio, 0, region_id, 0, 8_193,
        ))
        .unwrap();
    assert_eq!(oversized["code"], "invalid_ara2_audio_request");

    let out_of_bounds: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_audio_window_json(
            audio, 0, region_id, 4_700, 512,
        ))
        .unwrap();
    assert_eq!(out_of_bounds["code"], "ara2_range_out_of_bounds");
    assert_eq!(out_of_bounds["available_frames"], 4_800);

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_publish_region_audio_window_json(
            audio, 0, region_id, 0, 512,
        ))
        .unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 live-session request: invalid ids refuse, unknown regions
// refuse, and a track without a sandbox plug-in reports the missing
// slot (the request would otherwise land in the worker mailbox).
#[test]
fn ara2_bind_session_validates_and_reports_missing_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-bind-session");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-session-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, 0)).unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let missing_region: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, 999)).unwrap();
    assert_eq!(missing_region["code"], "ara2_source_unavailable");

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_session_json(audio, 0, region_id)).unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");

    let unbind_missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_unbind_session_json(audio, 0, region_id)).unwrap();
    assert_eq!(unbind_missing_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 harvest-and-apply: invalid ids refuse, an unbound endpoint
// refuses, and a bound document without a sandbox plug-in reports
// the missing slot.
#[test]
fn ara2_harvest_and_apply_validates_binding_and_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-harvest-window");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-harvest-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_and_apply_json(audio, 0, 0)).unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let unbound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(unbound["code"], "ara2_document_unbound");

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_harvest_and_apply_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 archive store: invalid ids refuse, an unbound endpoint
// refuses, and a bound document without a sandbox plug-in reports
// the missing slot.
#[test]
fn ara2_store_session_archive_validates_binding_and_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-store-archive");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("ara2-archive-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_store_session_archive_json(audio, 0, 0)).unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let unbound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_store_session_archive_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(unbound["code"], "ara2_document_unbound");

    let bound: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_bind_region_document_json("melodyne", audio, region_id))
            .unwrap();
    assert_eq!(bound["ok"], true, "bind must succeed: {bound}");

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_store_session_archive_json(audio, 0, region_id))
            .unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 editor-view state: an invalid track refuses, and a track
// without a sandbox plug-in reports the missing slot.
#[test]
fn ara2_editor_view_state_validates_and_reports_missing_slot() {
    let fixture = CoreProjectLoadFixture::new("ara2-editor-view");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_editor_view_state_json(0, 0)).unwrap();
    assert_eq!(invalid["code"], "invalid_ara2_audio_request");

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_editor_view_state_json(audio, 0)).unwrap();
    assert_eq!(missing_slot["ok"], false);
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");

    let invalid_parent: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_parent_json(0, 0, 42)).unwrap();
    assert_eq!(invalid_parent["code"], "invalid_ara2_audio_request");
    let missing_parent_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_parent_json(audio, 0, 42)).unwrap();
    assert_eq!(missing_parent_slot["code"], "ara2_sandbox_slot_unavailable");
}

// ARA2 editor content-scale publish + resize ack: invalid inputs
// refuse before slot resolution and a missing slot reports the
// slot code for both new diagnostics.
#[test]
fn ara2_editor_content_scale_and_resize_ack_diagnostics() {
    let fixture = CoreProjectLoadFixture::new("ara2-editor-scale");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    let invalid_track: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_content_scale_json(0, 0, 1.5)).unwrap();
    assert_eq!(invalid_track["code"], "invalid_ara2_audio_request");
    let invalid_track_ack: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_ack_editor_resize_json(0, 0)).unwrap();
    assert_eq!(invalid_track_ack["code"], "invalid_ara2_audio_request");

    // Rejected scales never reach slot resolution: non-finite and
    // out-of-window values keep the previously published scale.
    for scale in [f64::NAN, f64::INFINITY, 0.0, 0.1, 100.0] {
        let rejected: serde_json::Value =
            serde_json::from_str(&fixture.core.ara2_set_editor_content_scale_json(audio, 0, scale))
                .unwrap();
        assert_eq!(
            rejected["code"], "invalid_ara2_editor_content_scale",
            "scale {scale} must be rejected"
        );
    }

    let missing_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_set_editor_content_scale_json(audio, 0, 1.5))
            .unwrap();
    assert_eq!(missing_slot["code"], "ara2_sandbox_slot_unavailable");
    let missing_ack_slot: serde_json::Value =
        serde_json::from_str(&fixture.core.ara2_ack_editor_resize_json(audio, 0)).unwrap();
    assert_eq!(missing_ack_slot["code"], "ara2_sandbox_slot_unavailable");

    // The ok-path handshake fields (`content_scale`,
    // `resize_requested` in `ara2_editor_view_state_json`) forward
    // the host-level size state proven by the sandbox-host tests;
    // a live slot needs the plugin-edit fixture context this
    // project fixture does not provide, so this test pins the
    // refusal surface deterministically.
}

// Tempo detection: a 126 BPM click region detects within tolerance,
// detection alone leaves the project tempo untouched, and applying
// moves the project tempo to the detected value.
#[test]
fn detect_region_tempo_finds_click_tempo_and_applies() {
    let fixture = CoreProjectLoadFixture::new("tempo-detect");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let sample_rate = 48_000u32;
    let frames = sample_rate * 8;
    let beat = sample_rate as f64 * 60.0 / 126.0;
    let mut mono = vec![0.0f32; frames as usize];
    let mut position = 0.0f64;
    while (position as usize) < frames as usize {
        let start = position as usize;
        for i in 0..(sample_rate as usize * 3 / 100) {
            if start + i >= mono.len() {
                break;
            }
            let decay = (-(i as f64) / (sample_rate as f64 * 0.008)).exp();
            let noise = ((i * 37 + 11) % 13) as f32 / 13.0 - 0.5;
            mono[start + i] = (0.9 * decay as f32) * (0.5 + noise);
        }
        position += beat;
    }
    let mut wav = Vec::with_capacity(44 + frames as usize * 4);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(frames * 4).to_le_bytes());
    for sample in &mono {
        let pcm = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
        wav.extend_from_slice(&pcm.to_le_bytes());
    }
    let wav_path = fixture.directory.join("tempo-clicks.wav");
    std::fs::write(&wav_path, &wav).expect("fixture wav must be writable");
    assert!(fixture
        .core
        .add_region(audio, wav_path.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.detect_region_tempo_json(0, 0, false)).unwrap();
    assert_eq!(invalid["code"], "invalid_tempo_detection_request");
    let missing: serde_json::Value =
        serde_json::from_str(&fixture.core.detect_region_tempo_json(audio, 999, false)).unwrap();
    assert_eq!(missing["code"], "tempo_source_unavailable");

    let before = fixture.core.get_tempo();
    let detected: serde_json::Value =
        serde_json::from_str(&fixture.core.detect_region_tempo_json(audio, region_id, false))
            .unwrap();
    assert_eq!(detected["ok"], true, "detection must succeed: {detected}");
    let bpm = detected["bpm"].as_f64().expect("bpm field");
    assert!((bpm - 126.0).abs() <= 2.0, "expected ~126 BPM, got {bpm}");
    assert!(detected["confidence"].as_f64().unwrap() > 0.5);
    assert_eq!(detected["applied"], false);
    assert_eq!(fixture.core.get_tempo(), before);

    let applied: serde_json::Value =
        serde_json::from_str(&fixture.core.detect_region_tempo_json(audio, region_id, true))
            .unwrap();
    assert_eq!(applied["ok"], true, "apply must succeed: {applied}");
    assert_eq!(applied["applied"], true);
    assert!((f64::from(fixture.core.get_tempo()) - 126.0).abs() <= 2.0);
}

// Video track kind: creation accepts code 5, rejects 6, layout
// reports the Video type, and the kind survives a project save/load.
#[test]
fn video_track_kind_persists_and_round_trips() {
    let fixture = CoreProjectLoadFixture::new("video-track-kind");

    let unsupported: serde_json::Value =
        serde_json::from_str(&fixture.core.add_track_diagnostic_json(6)).unwrap();
    assert_eq!(unsupported["code"], "unsupported_track_type");

    let video = fixture.core.add_video_track();
    assert_ne!(video, 0);
    let layout: serde_json::Value =
        serde_json::from_str(&fixture.core.get_project_layout_json()).unwrap();
    let tracks = layout.as_array().expect("layout tracks array");
    let track = tracks
        .iter()
        .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(video)))
        .expect("video track in layout");
    assert_eq!(track["type"], "Video");

    fixture
        .document()
        .save_atomic(&fixture.path)
        .expect("project save must succeed");
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project load must succeed");
    let layout: serde_json::Value =
        serde_json::from_str(&fixture.core.get_project_layout_json()).unwrap();
    let tracks = layout.as_array().expect("layout tracks array after load");
    let track = tracks
        .iter()
        .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(video)))
        .expect("video track in layout after load");
    assert_eq!(track["type"], "Video");
}

// Video clip binding: a region on a Video track maps timeline
// seconds to clip-local seconds, positions outside the clip refuse,
// and preview sync reports the same mapping.
#[test]
fn video_clip_at_maps_timeline_to_clip_local_time() {
    let fixture = CoreProjectLoadFixture::new("video-clip-map");
    assert!(fixture.core.apply_audio_config(48_000, 512));
    let video = fixture.core.add_video_track();
    assert_ne!(video, 0);
    let wav = fixture.directory.join("video-clip-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000);
    assert!(
        fixture
            .core
            .add_region(video, wav.to_string_lossy().as_ref(), 48_000.0),
        "video region must be created"
    );
    let region_id = fixture.region_id(video);

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(-1.0)).unwrap();
    assert_eq!(invalid["code"], "invalid_video_request");

    let before: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(0.5)).unwrap();
    assert_eq!(before["code"], "no_video_clip_at_position");

    let clip: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(1.5)).unwrap();
    assert_eq!(clip["ok"], true, "clip lookup must succeed: {clip}");
    assert_eq!(clip["track_id"], video);
    assert_eq!(clip["region_id"], region_id);
    let clip_seconds = clip["clip_seconds"].as_f64().expect("clip_seconds");
    assert!(
        (clip_seconds - 0.5).abs() <= 0.02,
        "expected ~0.5 clip seconds, got {clip_seconds}"
    );
    assert!(clip["path"]
        .as_str()
        .unwrap_or_default()
        .ends_with("video-clip-tone.wav"));

    let synced: serde_json::Value =
        serde_json::from_str(&fixture.core.sync_video_preview_json(1.5)).unwrap();
    assert_eq!(synced["ok"], true, "preview sync must succeed: {synced}");
    assert!(
        (synced["clip_seconds"].as_f64().unwrap() - 0.5).abs() <= 0.02,
        "sync must use clip-local time: {synced}"
    );
    let unsynced: serde_json::Value =
        serde_json::from_str(&fixture.core.sync_video_preview_json(0.5)).unwrap();
    assert_eq!(unsynced["code"], "no_video_clip_at_position");

    // Warp: ratio 2.0 plays the clip twice as fast, halving its
    // timeline span — timeline 1.25s (0.25s in) is clip-local 0.5s.
    assert!(fixture.core.set_region_warp_ratio(video, region_id, 2.0));
    let warped: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(1.25)).unwrap();
    assert_eq!(warped["ok"], true, "warped clip lookup must succeed: {warped}");
    let warped_seconds = warped["clip_seconds"].as_f64().expect("clip_seconds");
    assert!(
        (warped_seconds - 0.5).abs() <= 0.02,
        "expected ~0.5 warped clip seconds, got {warped_seconds}"
    );
}

// Video regions are created without audio decoding: a non-audio file
// still becomes a mappable clip, and a wav-backed clip keeps mapping
// after a save/load cycle.
#[test]
fn add_video_region_creates_clip_without_audio_decode() {
    let fixture = CoreProjectLoadFixture::new("video-region-add");
    assert!(fixture.core.apply_audio_config(48_000, 512));
    let video = fixture.core.add_video_track();
    assert_ne!(video, 0);
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    let mp4 = fixture.directory.join("clip.mp4");
    std::fs::write(&mp4, b"not-a-real-video").expect("fixture media must be writable");
    let mp4_path = mp4.to_string_lossy().into_owned();

    let invalid: serde_json::Value =
        serde_json::from_str(&fixture.core.add_video_region_json(video, &mp4_path, -1.0, 4.0))
            .unwrap();
    assert_eq!(invalid["code"], "invalid_video_request");
    let missing: serde_json::Value = serde_json::from_str(
        &fixture.core.add_video_region_json(video, "/nonexistent/clip.mp4", 0.0, 4.0),
    )
    .unwrap();
    assert_eq!(missing["code"], "video_source_not_found");
    let wrong_track: serde_json::Value =
        serde_json::from_str(&fixture.core.add_video_region_json(audio, &mp4_path, 0.0, 4.0))
            .unwrap();
    assert_eq!(wrong_track["code"], "not_video_track");

    let added: serde_json::Value = serde_json::from_str(
        &fixture.core.add_video_region_json(video, &mp4_path, 2.0, 4.0),
    )
    .unwrap();
    assert_eq!(added["ok"], true, "video region add must succeed: {added}");
    assert!(added["region_id"].as_u64().unwrap() > 0);

    let clip: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(3.0)).unwrap();
    assert_eq!(clip["ok"], true, "clip lookup must succeed: {clip}");
    assert!((clip["clip_seconds"].as_f64().unwrap() - 1.0).abs() <= 0.02);
    assert!(clip["path"]
        .as_str()
        .unwrap_or_default()
        .ends_with("clip.mp4"));

    let wav = fixture.directory.join("video-region-tone.wav");
    write_test_tone_wav(&wav, 48_000, 48_000);
    let added_wav: serde_json::Value = serde_json::from_str(
        &fixture.core.add_video_region_json(video, &wav.to_string_lossy(), 8.0, 1.0),
    )
    .unwrap();
    assert_eq!(added_wav["ok"], true, "wav video region add: {added_wav}");

    fixture
        .document()
        .save_atomic(&fixture.path)
        .expect("project save must succeed");
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project load must succeed");
    let after: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(8.5)).unwrap();
    assert_eq!(after["ok"], true, "wav clip must survive reload: {after}");
    assert!((after["clip_seconds"].as_f64().unwrap() - 0.5).abs() <= 0.02);

    // The non-audio mp4 clip also survives: hydration re-inserts it
    // without decoding instead of failing the load.
    let mp4_after: serde_json::Value =
        serde_json::from_str(&fixture.core.video_clip_at_json(3.0)).unwrap();
    assert_eq!(mp4_after["ok"], true, "mp4 clip must survive reload: {mp4_after}");
    assert!((mp4_after["clip_seconds"].as_f64().unwrap() - 1.0).abs() <= 0.02);
}

// Per-segment timing quantization: only the named segment snaps to
// the beat grid; neighbours stay put.
#[test]
fn quantize_region_audio_note_segment_timing_snaps_one_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-timing-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_tempo(120.0));
    let wav = fixture.directory.join("segment-timing-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.1, 0.3, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.35, 0.45, 0.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_timing(audio, region_id, 9.0, 0.5),
        None,
        "unknown segment must refuse"
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_timing(audio, region_id, 0.1, 0.5),
        Some(1)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 0.25), (0.35, 0.45)]);
    // Already snapped: a second pass moves nothing.
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_timing(audio, region_id, 0.0, 0.5),
        Some(0)
    );

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.1, 0.3), (0.35, 0.45)]);
}

// Anchor removal completes the anchor trio (set/move/remove): deleting
// one anchor leaves the rest, refuses unknown positions, and undoes
// as one step.
#[test]
fn remove_region_audio_note_anchor_deletes_one_point() {
    let fixture = CoreProjectLoadFixture::new("anchor-remove");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("anchor-remove-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for (position, cents) in [(0.5, 50.0), (1.0, 100.0), (1.5, -50.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, cents, 0.0));
    }
    let positions = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.position_seconds)
            .collect::<Vec<_>>()
    };
    assert!(!fixture.core.remove_region_audio_note_anchor(audio, region_id, 0.0, 0.75));
    assert_eq!(positions(&fixture), vec![0.5, 1.0, 1.5]);
    assert!(fixture.core.remove_region_audio_note_anchor(audio, region_id, 0.0, 1.0));
    assert_eq!(positions(&fixture), vec![0.5, 1.5]);

    fixture.core.undo();
    assert_eq!(positions(&fixture), vec![0.5, 1.0, 1.5], "removal must undo in one step");
}

// Anchor-level quantization: curve peaks snap to the scale (or the
// chromatic grid) by adjusting anchor deviations only.
#[test]
fn quantize_region_audio_note_anchors_snaps_peaks() {
    let fixture = CoreProjectLoadFixture::new("anchor-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("anchor-quantize-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    for (position, cents) in [(0.5, 40.0), (1.0, 1300.0), (1.5, 0.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, cents, 0.0));
    }
    let pitches = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0].audio_note_segments[0]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    // Scale (C major): +40c -> C (0), +1300c (C#) -> E (1400, tie up).
    assert_eq!(
        fixture.core.quantize_region_audio_note_anchors(audio, region_id),
        Some(1)
    );
    assert_eq!(pitches(&fixture), vec![0.0, 1400.0, 0.0]);

    fixture.core.undo();
    assert_eq!(pitches(&fixture), vec![40.0, 1300.0, 0.0]);
    // Chromatic: +1300c is already on-grid and stays; +40c snaps to C.
    assert_eq!(
        fixture.core.quantize_region_audio_note_anchors_chromatic(audio, region_id),
        Some(1)
    );
    assert_eq!(pitches(&fixture), vec![0.0, 1300.0, 0.0]);
}

// Per-segment anchor quantization: only the named segment's curve
// snaps to the scale; the neighbouring segment is untouched.
#[test]
fn quantize_region_audio_note_segment_anchors_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-anchor-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 0.0, 0.0));
    for (segment_start, position, cents) in [(0.0, 0.5, 40.0), (0.0, 1.0, 1300.0), (3.0, 3.5, 40.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, segment_start, position, cents, 0.0));
    }
    let anchor_pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchors(audio, region_id, 9.0),
        None,
        "unknown segment must refuse"
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchors(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(anchor_pitches(&fixture, 0), vec![0.0, 1400.0]);
    assert_eq!(anchor_pitches(&fixture, 1), vec![40.0], "neighbour segment untouched");

    fixture.core.undo();
    assert_eq!(anchor_pitches(&fixture, 0), vec![40.0, 1300.0]);
}

// Per-segment anchor timing quantization: only the named segment's
// anchors snap to the beat grid; the neighbour segment is untouched.
#[test]
fn quantize_region_audio_note_segment_anchor_timing_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-timing");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_tempo(120.0));
    let wav = fixture.directory.join("segment-anchor-timing-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.12, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.28, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 3.12, 10.0, 0.0));

    let positions = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.position_seconds)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchor_timing(audio, region_id, 9.0, 0.5),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchor_timing(audio, region_id, 0.0, 0.5),
        Some(2)
    );
    assert_eq!(positions(&fixture, 0), vec![0.0, 0.25]);
    assert_eq!(positions(&fixture, 1), vec![3.12], "neighbour segment untouched");

    fixture.core.undo();
    assert_eq!(positions(&fixture, 0), vec![0.12, 0.28]);
}

// Per-segment chromatic anchor quantization: semitone-grid snapping
// that ignores the project scale, as one undo step.
#[test]
fn quantize_region_audio_note_segment_anchors_chromatic_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-anchor-chromatic-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 0.0, 0.0));
    for (segment_start, position, cents) in [(0.0, 0.5, 40.0), (0.0, 1.0, 1300.0), (3.0, 3.5, 40.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, segment_start, position, cents, 0.0));
    }
    let pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchors_chromatic(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_anchors_chromatic(audio, region_id, 0.0),
        Some(1)
    );
    // +40c snaps to C; +1300c (C#) is already on the chromatic grid.
    assert_eq!(pitches(&fixture, 0), vec![0.0, 1300.0]);
    assert_eq!(pitches(&fixture, 1), vec![40.0], "neighbour segment untouched");

    fixture.core.undo();
    assert_eq!(pitches(&fixture, 0), vec![40.0, 1300.0]);
}

// Per-segment base-pitch quantize: only the named segment's pitch
// offset snaps to the scale (anchors ride along), neighbours stay,
// unknown segments refuse, and the edit is one undo step.
#[test]
fn quantize_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-quantize");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-quantize-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 40.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![0.0, 100.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![40.0, 100.0]);

    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(0),
        "already on-scale segment must not count again"
    );
    // +100c is equidistant from C and D; ties resolve up to D (+200c).
    fixture.core.undo();
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 2.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![0.0, 200.0]);
}

// Chromatic per-segment base quantize snaps to the semitone grid
// regardless of project key; the scale variant picks differently.
#[test]
fn quantize_region_audio_note_segment_pitch_chromatic_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-chromatic-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 1340.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 40.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch_chromatic(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch_chromatic(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1300.0, 40.0]);

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![1340.0, 40.0]);

    // Nearest C-major tone to +1340c is D4 (+1400c), not C#.
    assert_eq!(
        fixture.core.quantize_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1400.0, 40.0]);
}

// Selected-segments batch quantize: only named segments snap, in one
// undo step; unknown starts skip, duplicates apply once, an empty
// selection is Some(0) with no undo entry.
#[test]
fn quantize_region_audio_note_selected_pitch_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-quantize-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-quantize-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 40.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 40.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_pitch(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_pitch(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_pitch(audio, region_id, &[-1.0]),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_pitch(0, region_id, &[0.0]),
        None
    );

    // Reversed order, an unknown start, a duplicate, and an
    // in-tolerance duplicate: segments 0 and 2 snap once each.
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[2.0, 0.0, 9.0, 0.0, 2.0 + 5e-10]),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![0.0, 200.0, 40.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    // The whole batch is a single undo step.
    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![40.0, 100.0, 40.0]);

    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already on-scale segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_pitch_quantize_rejected")
    );
}

// Chromatic selected quantize snaps to the semitone grid regardless
// of project key; unknown starts skip.
#[test]
fn quantize_region_audio_note_selected_pitch_chromatic_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-selected-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-selected-chromatic-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 1340.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 40.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch_chromatic(audio, region_id, &[0.0, 9.0]),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1300.0, 40.0]);

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![1340.0, 40.0]);

    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch(audio, region_id, &[0.0]),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![1400.0, 40.0]);
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch_chromatic(audio, region_id, &[]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .quantize_region_audio_note_selected_pitch_chromatic_diagnostic_json(audio, region_id, &[0.0])
            .contains("quantize_region_audio_note_selected_pitch_chromatic")
    );
}

// Per-segment formant shift: one segment's offset moves (clamped),
// the neighbour stays, saturated shifts report zero.
#[test]
fn shift_region_audio_note_segment_formant_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 2300.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 0.0, 30.0));

    let formants = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.formant_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_formant(audio, region_id, 9.0, 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_formant(audio, region_id, 0.0, 500.0),
        Some(1)
    );
    assert_eq!(formants(&fixture), vec![600.0, 2300.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0, "anchor deviation rides along");

    assert_eq!(
        fixture.core.shift_region_audio_note_segment_formant(audio, region_id, 2.0, 500.0),
        Some(1)
    );
    assert_eq!(formants(&fixture), vec![600.0, 2400.0]);
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_formant(audio, region_id, 2.0, 500.0),
        Some(0),
        "saturated segment must not count again"
    );

    // The saturated shift recorded a no-op entry; the first undo pops
    // that, the second pops the real B shift.
    fixture.core.undo();
    fixture.core.undo();
    assert_eq!(formants(&fixture), vec![600.0, 2300.0]);
}

// Selected-segments anchor quantize: only named segments' anchor
// curves snap, in one undo step; unknown starts skip, duplicates
// apply once, empty selection is Some(0) with no undo entry.
#[test]
fn quantize_region_audio_note_selected_anchors_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-quantize-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-anchor-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 6.0, 8.0, 100.0, 0.0));
    for (segment_start, position, cents) in [(0.0, 0.5, 40.0), (0.0, 1.0, 1300.0), (3.0, 3.5, 40.0), (6.0, 6.5, 40.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, segment_start, position, cents, 0.0));
    }
    let anchor_pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };
    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_anchors(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_anchors(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.quantize_region_audio_note_selected_anchors(0, region_id, &[0.0]),
        None
    );

    // Reversed order, unknown 9.0 skipped, duplicate applied once:
    // segments 0 and 3 snap; segment 6 untouched.
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors(audio, region_id, &[3.0, 0.0, 9.0, 0.0]),
        Some(2)
    );
    // Effective pitches include the +100c base offset: +140c snaps to
    // D (+200c), +1400c is already D.
    assert_eq!(anchor_pitches(&fixture, 0), vec![100.0, 1300.0]);
    assert_eq!(anchor_pitches(&fixture, 1), vec![100.0]);
    assert_eq!(anchor_pitches(&fixture, 2), vec![40.0], "neighbour segment untouched");
    assert_eq!(offsets(&fixture), vec![100.0, 100.0, 100.0], "base offsets unchanged");

    fixture.core.undo();
    assert_eq!(anchor_pitches(&fixture, 0), vec![40.0, 1300.0]);
    assert_eq!(anchor_pitches(&fixture, 1), vec![40.0]);

    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors(audio, region_id, &[0.0, 3.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors(audio, region_id, &[0.0, 3.0]),
        Some(0),
        "already on-scale segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_anchor_quantize_rejected")
    );
}

// Chromatic selected anchor quantize snaps to the semitone grid
// regardless of project key.
#[test]
fn quantize_region_audio_note_selected_anchors_chromatic_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-anchor-selected-chromatic");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-anchor-selected-chromatic-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 0.0, 0.0));
    for (segment_start, position, cents) in [(0.0, 0.5, 40.0), (0.0, 1.0, 1300.0), (3.0, 3.5, 40.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, segment_start, position, cents, 0.0));
    }
    let anchor_pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };

    // +40c snaps to C; +1300c (C#) is already on the chromatic grid.
    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors_chromatic(audio, region_id, &[0.0, 9.0]),
        Some(1)
    );
    assert_eq!(anchor_pitches(&fixture, 0), vec![0.0, 1300.0]);
    assert_eq!(anchor_pitches(&fixture, 1), vec![40.0], "neighbour segment untouched");

    fixture.core.undo();
    assert_eq!(anchor_pitches(&fixture, 0), vec![40.0, 1300.0]);

    assert_eq!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors_chromatic(audio, region_id, &[]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .quantize_region_audio_note_selected_anchors_chromatic_diagnostic_json(audio, region_id, &[0.0])
            .contains("quantize_region_audio_note_selected_anchors_chromatic")
    );
}

// Selected-segments formant shift: only named segments move (clamped),
// in one undo step; unknown starts skip, duplicates apply once,
// saturated segments do not count.
#[test]
fn shift_region_audio_note_selected_formant_shifts_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-selected-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 2300.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 0.0, 30.0));

    let formants = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.formant_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[], 500.0),
        Some(0)
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[0.0], 2401.0),
        None,
        "delta out of range must refuse"
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[f64::NAN], 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[-1.0], 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(0, region_id, &[0.0], 500.0),
        None
    );

    // Unknown 9.0 skips; duplicates (exact and in-tolerance) apply once;
    // segment B clamps 2300 + 500 -> 2400 and counts once.
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(
            audio,
            region_id,
            &[0.0, 9.0, 2.0, 0.0, 2.0 + 5e-10],
            500.0
        ),
        Some(2)
    );
    assert_eq!(formants(&fixture), vec![600.0, 2400.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0, "anchor deviation rides along");

    // The whole batch is a single undo step.
    fixture.core.undo();
    assert_eq!(formants(&fixture), vec![100.0, 2300.0]);

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0], 500.0),
        Some(2)
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0], 500.0),
        Some(1),
        "saturated segment must not count again"
    );
    assert_eq!(formants(&fixture), vec![1100.0, 2400.0]);
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[2.0], 500.0),
        Some(0),
        "saturated segment must not count again"
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_formant(audio, region_id, &[9.0], 500.0),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .shift_region_audio_note_selected_formant_diagnostic_json(audio, region_id, &[f64::NAN], 500.0)
            .contains("audio_note_selected_formant_shift_rejected")
    );
}

// Selected-segments pitch shift: only named segments move (clamped),
// in one undo step; unknown starts skip, duplicates apply once,
// saturated segments do not count.
#[test]
fn shift_region_audio_note_selected_pitch_shifts_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-selected-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 4700.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[], 500.0),
        Some(0)
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[0.0], 4801.0),
        None,
        "delta out of range must refuse"
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[f64::NAN], 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(0, region_id, &[0.0], 500.0),
        None
    );

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(
            audio,
            region_id,
            &[0.0, 9.0, 2.0, 0.0, 2.0 + 5e-10],
            500.0
        ),
        Some(2)
    );
    assert_eq!(offsets(&fixture), vec![600.0, 4800.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![100.0, 4700.0]);

    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0], 500.0),
        Some(2)
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0], 500.0),
        Some(1),
        "saturated segment must not count again"
    );
    assert_eq!(offsets(&fixture), vec![1100.0, 4800.0]);
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[2.0], 500.0),
        Some(0),
        "saturated segment must not count again"
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_selected_pitch(audio, region_id, &[9.0], 500.0),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .shift_region_audio_note_selected_pitch_diagnostic_json(audio, region_id, &[f64::NAN], 500.0)
            .contains("audio_note_selected_pitch_shift_rejected")
    );
}

// Per-segment pitch shift mirrors formant shift: one segment's offset
// moves (clamped), neighbours stay, saturated shifts report zero.
#[test]
fn shift_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 4700.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_pitch(audio, region_id, 9.0, 500.0),
        None
    );
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_pitch(audio, region_id, 0.0, 500.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![600.0, 4700.0]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "anchor deviation rides along");

    assert_eq!(
        fixture.core.shift_region_audio_note_segment_pitch(audio, region_id, 2.0, 500.0),
        Some(1)
    );
    assert_eq!(offsets(&fixture), vec![600.0, 4800.0]);
    assert_eq!(
        fixture.core.shift_region_audio_note_segment_pitch(audio, region_id, 2.0, 500.0),
        Some(0),
        "saturated segment must not count again"
    );

    // Saturated no-op entry pops first, then the real B shift.
    fixture.core.undo();
    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![600.0, 4700.0]);
}

// Segment reset returns the named segment to its detected pitch and
// formant: offsets and anchor deviations zero out (positions kept),
// neighbours stay, and an already-clean segment reports zero.
#[test]
fn reset_region_audio_note_segment_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-reset");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segment(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_segment(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].formant_offset_cents),
        (0.0, 0.0)
    );
    assert_eq!(
        (segments[0].anchors[0].pitch_cents, segments[0].anchors[0].formant_cents),
        (0.0, 0.0)
    );
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (300.0, 400.0),
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.reset_region_audio_note_segment(audio, region_id, 0.0),
        Some(0),
        "already-clean segment must not count again"
    );

    // No-op reset entry pops first, then the real reset.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].formant_offset_cents),
        (100.0, 200.0)
    );
    assert_eq!(
        (segments[0].anchors[0].pitch_cents, segments[0].anchors[0].formant_cents),
        (25.0, -10.0)
    );
}

// Region-wide reset returns every segment to its detected pitch and
// formant in one undo step (segments and anchor positions kept);
// already-clean segments do not count.
#[test]
fn reset_region_audio_note_segments_resets_all_segments() {
    let fixture = CoreProjectLoadFixture::new("segments-reset-all");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segments-reset-all-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    assert_eq!(fixture.core.reset_region_audio_note_segments(audio, region_id), Some(0));
    assert_eq!(fixture.core.reset_region_audio_note_segments(0, region_id), None);

    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segments(audio, region_id),
        Some(2),
        "only the two edited segments count"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3, "segments are kept, not cleared");
    for segment in segments.iter() {
        assert_eq!(
            (segment.pitch_offset_cents, segment.formant_offset_cents),
            (0.0, 0.0)
        );
    }
    assert_eq!(
        (segments[0].anchors[0].pitch_cents, segments[0].anchors[0].formant_cents),
        (0.0, 0.0)
    );
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].anchors[0].pitch_cents, segments[1].anchors[0].formant_cents),
        (0.0, 0.0)
    );

    assert_eq!(
        fixture.core.reset_region_audio_note_segments(audio, region_id),
        Some(0)
    );

    // No-op reset entry pops first, then the real reset.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].formant_offset_cents),
        (100.0, 200.0)
    );
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (300.0, 400.0)
    );
    assert_eq!(
        (segments[1].anchors[0].pitch_cents, segments[1].anchors[0].formant_cents),
        (-40.0, 15.0)
    );
}

// Selected-segments reset: only named segments return to detected
// pitch/formant in one undo step; unknown starts skip, duplicates
// apply once, already-clean segments do not count.
#[test]
fn reset_region_audio_note_selected_segment_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 500.0, 600.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 4.0, 4.5, 70.0, -70.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].formant_offset_cents),
        (0.0, 0.0)
    );
    assert_eq!(
        (segments[0].anchors[0].pitch_cents, segments[0].anchors[0].formant_cents),
        (0.0, 0.0)
    );
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (0.0, 0.0)
    );
    assert_eq!(
        (segments[2].pitch_offset_cents, segments[2].formant_offset_cents),
        (500.0, 600.0),
        "neighbour segment untouched"
    );
    assert_eq!(
        (segments[2].anchors[0].pitch_cents, segments[2].anchors[0].formant_cents),
        (70.0, -70.0),
        "neighbour anchors untouched"
    );

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[1].pitch_offset_cents),
        (100.0, 300.0)
    );

    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-clean segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_segment_reset_rejected")
    );
}

// Selected-segments pitch-only reset: only named segments' pitch
// sides return to detected values in one undo step; formant sides
// survive, unknown starts skip, duplicates apply once.
#[test]
fn reset_region_audio_note_selected_segment_pitch_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-selected-pitch");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-selected-pitch-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 500.0, 600.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 4.0, 4.5, 70.0, -70.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_pitch(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_pitch(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_pitch(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 0.0);
    assert_eq!(segments[0].formant_offset_cents, 200.0, "formant offset kept");
    assert_eq!(segments[0].anchors[0].pitch_cents, 0.0);
    assert_eq!(segments[0].anchors[0].formant_cents, -10.0, "formant anchor kept");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(segments[1].pitch_offset_cents, 0.0);
    assert_eq!(segments[1].formant_offset_cents, 400.0, "formant offset kept");
    assert_eq!(
        (segments[2].pitch_offset_cents, segments[2].anchors[0].pitch_cents),
        (500.0, 70.0),
        "neighbour segment untouched"
    );

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[1].pitch_offset_cents),
        (100.0, 300.0)
    );

    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-clean segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_pitch_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_segment_pitch_reset_rejected")
    );
}

// Selected-segments formant-only reset: only named segments' formant
// sides return to detected values in one undo step; pitch sides
// survive, unknown starts skip, duplicates apply once.
#[test]
fn reset_region_audio_note_selected_segment_formant_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-selected-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-selected-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 500.0, 600.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 4.0, 4.5, 70.0, -70.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_formant(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_formant(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_selected_segment_formant(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].formant_offset_cents, 0.0);
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "pitch offset kept");
    assert_eq!(segments[0].anchors[0].formant_cents, 0.0);
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "pitch anchor kept");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(segments[1].formant_offset_cents, 0.0);
    assert_eq!(segments[1].pitch_offset_cents, 300.0, "pitch offset kept");
    assert_eq!(
        (segments[2].formant_offset_cents, segments[2].anchors[0].formant_cents),
        (600.0, -70.0),
        "neighbour segment untouched"
    );

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].formant_offset_cents, segments[1].formant_offset_cents),
        (200.0, 400.0)
    );

    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-clean segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .reset_region_audio_note_selected_segment_formant_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_segment_formant_reset_rejected")
    );
}

// Component reset: pitch-only reset zeroes one segment's pitch offset
// and anchor pitch deviations while the formant side survives intact.
#[test]
fn reset_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-pitch");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-pitch-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segment_pitch(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 0.0);
    assert_eq!(segments[0].formant_offset_cents, 200.0, "formant offset kept");
    assert_eq!(segments[0].anchors[0].pitch_cents, 0.0);
    assert_eq!(segments[0].anchors[0].formant_cents, -10.0, "formant anchor kept");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (300.0, 400.0),
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.reset_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(0)
    );
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[0].anchors[0].pitch_cents),
        (100.0, 25.0)
    );
}

// Component reset: formant-only reset zeroes one segment's formant
// offset and anchor formant deviations while the pitch side survives.
#[test]
fn reset_region_audio_note_segment_formant_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-reset-formant");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-reset-formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segment_formant(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.reset_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].formant_offset_cents, 0.0);
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "pitch offset kept");
    assert_eq!(segments[0].anchors[0].formant_cents, 0.0);
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "pitch anchor kept");
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "anchor position kept");
    assert_eq!(
        (segments[1].pitch_offset_cents, segments[1].formant_offset_cents),
        (300.0, 400.0),
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.reset_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(0)
    );
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].formant_offset_cents, segments[0].anchors[0].formant_cents),
        (200.0, -10.0)
    );
}

// Region-wide pitch-only reset: every pitch side returns to detected
// values in one undo step; formant sides and clean segments are left.
#[test]
fn reset_region_audio_note_segments_pitch_only_pitch() {
    let fixture = CoreProjectLoadFixture::new("segments-reset-pitch-all");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segments-reset-pitch-all-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert_eq!(fixture.core.reset_region_audio_note_segments_pitch(audio, region_id), Some(0));
    assert_eq!(fixture.core.reset_region_audio_note_segments_pitch(0, region_id), None);

    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 400.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segments_pitch(audio, region_id),
        Some(2),
        "only the two pitch-dirty segments count"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3, "segments are kept, not cleared");
    assert!(segments.iter().all(|segment| segment.pitch_offset_cents == 0.0));
    assert_eq!(segments[0].formant_offset_cents, 200.0, "formant offsets kept");
    assert_eq!(segments[2].formant_offset_cents, 400.0, "formant offsets kept");
    assert_eq!(segments[0].anchors[0].pitch_cents, 0.0);
    assert_eq!(segments[0].anchors[0].formant_cents, -10.0, "formant anchors kept");
    assert_eq!(segments[1].anchors[0].pitch_cents, 0.0);
    assert_eq!(segments[1].anchors[0].formant_cents, 15.0, "formant anchors kept");

    assert_eq!(
        fixture.core.reset_region_audio_note_segments_pitch(audio, region_id),
        Some(0)
    );
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].pitch_offset_cents, segments[1].pitch_offset_cents),
        (100.0, 300.0)
    );
}

// Region-wide formant-only reset mirrors pitch-only reset.
#[test]
fn reset_region_audio_note_segments_formant_only_formant() {
    let fixture = CoreProjectLoadFixture::new("segments-reset-formant-all");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segments-reset-formant-all-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 400.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, -10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, -40.0, 15.0));

    assert_eq!(
        fixture.core.reset_region_audio_note_segments_formant(audio, region_id),
        Some(2),
        "only the two formant-dirty segments count"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3, "segments are kept, not cleared");
    assert!(segments.iter().all(|segment| segment.formant_offset_cents == 0.0));
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "pitch offsets kept");
    assert_eq!(segments[2].pitch_offset_cents, 300.0, "pitch offsets kept");
    assert_eq!(segments[0].anchors[0].formant_cents, 0.0);
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0, "pitch anchors kept");
    assert_eq!(segments[1].anchors[0].formant_cents, 0.0);
    assert_eq!(segments[1].anchors[0].pitch_cents, -40.0, "pitch anchors kept");

    assert_eq!(
        fixture.core.reset_region_audio_note_segments_formant(audio, region_id),
        Some(0)
    );
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(
        (segments[0].formant_offset_cents, segments[1].formant_offset_cents),
        (200.0, 400.0)
    );
}

// Per-segment pitch smoothing mirrors the region-wide pass: only the
// named segment's interior anchors move (endpoints and formants
// untouched), short segments report zero, unknown segments refuse.
#[test]
fn smooth_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-smooth");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-smooth-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 0.0, 10.0),
        (0.0, 0.5, 100.0, 20.0),
        (0.0, 0.9, 0.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 100.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.25, 0.0, 0.0),
        (4.0, 4.75, 100.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_pitch(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_pitch(audio, region_id, 4.0),
        Some(0),
        "two anchors cannot smooth"
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 50.0, 0.0]);
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 20.0, 30.0], "formant anchors untouched");
    assert_eq!(
        segments[1].anchors[1].pitch_cents, 100.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1),
        "smoothing an already-smoothed curve still converges"
    );

    // Second smoothing pops first, then the real one.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].pitch_cents, 100.0);
}

// Selected-segments pitch smoothing: only named segments' interior
// anchors move (endpoints/formants untouched), in one undo step;
// unknown starts skip, duplicates apply once, short segments report 0.
#[test]
fn smooth_region_audio_note_selected_pitch_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-smooth-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-smooth-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 0.0, 10.0),
        (0.0, 0.5, 100.0, 20.0),
        (0.0, 0.9, 0.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 100.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.25, 0.0, 0.0),
        (4.0, 4.75, 100.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }
    let pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_pitch(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_pitch(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_pitch(0, region_id, &[0.0]),
        None
    );
    // Segment 4.0 has only two anchors and cannot smooth; unknown 9.0
    // skips; the duplicate 0.0 applies once.
    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_pitch(audio, region_id, &[0.0, 9.0, 2.0, 0.0, 4.0]),
        Some(2)
    );
    assert_eq!(pitches(&fixture, 0), vec![0.0, 50.0, 0.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 50.0, 0.0]);
    assert_eq!(pitches(&fixture, 2), vec![0.0, 100.0], "short segment unchanged");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 20.0, 30.0], "formant anchors untouched");

    fixture.core.undo();
    assert_eq!(pitches(&fixture, 0), vec![0.0, 100.0, 0.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 100.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_pitch(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .smooth_region_audio_note_selected_pitch_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_pitch_smooth_rejected")
    );
}

// Selected-segments formant smoothing: only named segments' interior
// formant anchors move (endpoints/pitch untouched), in one undo step;
// unknown starts skip, duplicates apply once, short segments report 0.
#[test]
fn smooth_region_audio_note_selected_formant_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-smooth-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-smooth-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 100.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 0.0),
        (0.0, 0.5, 20.0, 100.0),
        (0.0, 0.9, 30.0, 0.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 100.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.25, 0.0, 0.0),
        (4.0, 4.75, 0.0, 100.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }
    let formants_of = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.formant_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_formant(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_formant(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_selected_formant(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_formant(audio, region_id, &[0.0, 9.0, 2.0, 0.0, 4.0]),
        Some(2)
    );
    assert_eq!(formants_of(&fixture, 0), vec![0.0, 50.0, 0.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 50.0, 0.0]);
    assert_eq!(formants_of(&fixture, 2), vec![0.0, 100.0], "short segment unchanged");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![10.0, 20.0, 30.0], "pitch anchors untouched");

    fixture.core.undo();
    assert_eq!(formants_of(&fixture, 0), vec![0.0, 100.0, 0.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 100.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .smooth_region_audio_note_selected_formant(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .smooth_region_audio_note_selected_formant_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_formant_smooth_rejected")
    );
}

// Per-segment formant smoothing mirrors pitch smoothing: only the
// named segment's interior formant anchors move (endpoints and pitch
// anchors untouched), short segments report zero, unknown segments
// refuse.
#[test]
fn smooth_region_audio_note_segment_formant_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-smooth");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-smooth-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 100.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 0.0),
        (0.0, 0.5, 20.0, 100.0),
        (0.0, 0.9, 30.0, 0.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 100.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.25, 0.0, 0.0),
        (4.0, 4.75, 0.0, 100.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_formant(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_formant(audio, region_id, 4.0),
        Some(0),
        "two anchors cannot smooth"
    );
    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![0.0, 50.0, 0.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![10.0, 20.0, 30.0], "pitch anchors untouched");
    assert_eq!(
        segments[1].anchors[1].formant_cents, 100.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.smooth_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(1),
        "smoothing an already-smoothed curve still converges"
    );

    // Second smoothing pops first, then the real one.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].formant_cents, 100.0);
}

// Per-segment pitch flatten mirrors the region-wide pass: only the
// named segment's anchor pitch deviations zero out (formant anchors
// preserved), already-flat segments report zero, unknown segments
// refuse.
#[test]
fn flatten_region_audio_note_segment_pitch_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-flatten");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-flatten-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 5.0),
        (0.0, 0.5, -40.0, 15.0),
        (0.0, 0.9, 30.0, 25.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 80.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_pitch(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 0.0, 0.0]);
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, 15.0, 25.0], "formant anchors untouched");
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "segment offset kept");
    assert_eq!(
        segments[1].anchors[1].pitch_cents, 80.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_pitch(audio, region_id, 0.0),
        Some(0),
        "already-flat segment must not count again"
    );

    // No-op flatten pops first, then the real flatten.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].pitch_cents, -40.0);
}

// Selected-segments pitch flatten: only named segments' anchor pitch
// deviations zero out (formant anchors and offsets kept), in one undo
// step; unknown starts skip, duplicates apply once, flat segments
// do not count.
#[test]
fn flatten_region_audio_note_selected_pitch_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-flatten-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-flatten-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 200.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 5.0),
        (0.0, 0.5, -40.0, 15.0),
        (0.0, 0.9, 30.0, 25.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 80.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.5, 60.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }
    let pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_pitch(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_pitch(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_pitch(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    assert_eq!(pitches(&fixture, 0), vec![0.0, 0.0, 0.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 0.0, 0.0]);
    assert_eq!(pitches(&fixture, 2), vec![60.0], "neighbour segment untouched");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, 15.0, 25.0], "formant anchors untouched");
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "segment offset kept");

    fixture.core.undo();
    assert_eq!(pitches(&fixture, 0), vec![10.0, -40.0, 30.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 80.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-flat segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .flatten_region_audio_note_selected_pitch_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_pitch_flatten_rejected")
    );
}

// Selected-segments formant flatten: only named segments' anchor
// formant deviations zero out (pitch anchors and offsets kept), in
// one undo step; unknown starts skip, duplicates apply once,
// already-flat segments do not count.
#[test]
fn flatten_region_audio_note_selected_formant_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-flatten-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-flatten-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 200.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 200.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 5.0, 10.0),
        (0.0, 0.5, 15.0, -40.0),
        (0.0, 0.9, 25.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 80.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.5, 0.0, 60.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }
    let formants_of = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.formant_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_formant(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_formant(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_selected_formant(0, region_id, &[0.0]),
        None
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant(audio, region_id, &[0.0, 9.0, 2.0, 0.0]),
        Some(2)
    );
    assert_eq!(formants_of(&fixture, 0), vec![0.0, 0.0, 0.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 0.0, 0.0]);
    assert_eq!(formants_of(&fixture, 2), vec![60.0], "neighbour segment untouched");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, 15.0, 25.0], "pitch anchors untouched");
    assert_eq!(segments[0].formant_offset_cents, 200.0, "segment offset kept");

    fixture.core.undo();
    assert_eq!(formants_of(&fixture, 0), vec![10.0, -40.0, 30.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 80.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0]),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant(audio, region_id, &[0.0, 2.0]),
        Some(0),
        "already-flat segments must not count again"
    );
    assert_eq!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant(audio, region_id, &[9.0]),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .flatten_region_audio_note_selected_formant_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_formant_flatten_rejected")
    );
}

// Per-segment formant flatten mirrors pitch flatten: only the named
// segment's anchor formant deviations zero out (pitch anchors
// preserved), already-flat segments report zero, unknown segments
// refuse.
#[test]
fn flatten_region_audio_note_segment_formant_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-flatten");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-flatten-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 100.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 5.0, 10.0),
        (0.0, 0.5, 15.0, -40.0),
        (0.0, 0.9, 25.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 80.0),
        (2.0, 2.9, 0.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_formant(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![0.0, 0.0, 0.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, 15.0, 25.0], "pitch anchors untouched");
    assert_eq!(segments[0].formant_offset_cents, 100.0, "segment offset kept");
    assert_eq!(
        segments[1].anchors[1].formant_cents, 80.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.flatten_region_audio_note_segment_formant(audio, region_id, 0.0),
        Some(0),
        "already-flat segment must not count again"
    );

    // No-op flatten pops first, then the real flatten.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].formant_cents, -40.0);
}

// Per-segment pitch-deviation scaling mirrors the region-wide pass:
// only the named segment's anchor pitch deviations scale (formant
// anchors untouched), out-of-range factors and unknown segments
// refuse, factor 1 reports zero.
#[test]
fn scale_region_audio_note_segment_pitch_deviations_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-scale");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-scale-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 5.0),
        (0.0, 0.5, -40.0, 15.0),
        (0.0, 0.9, 30.0, 25.0),
        (2.0, 2.5, 80.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 9.0, 0.5),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 0.0, 5.0),
        None,
        "factor out of range must refuse"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 0.0, 0.5),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, -20.0, 15.0]);
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, 15.0, 25.0], "formant anchors untouched");
    assert_eq!(
        segments[1].anchors[0].pitch_cents, 80.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 0.0, 1.0),
        Some(0),
        "factor 1 must not count"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_pitch_deviations(audio, region_id, 0.0, 0.0),
        Some(1),
        "factor 0 flattens the segment"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].pitch_cents, 0.0);

    // Zero-scale pops first, then the factor-1 no-op.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].pitch_cents, -20.0);
}

// Selected-segments pitch-deviation scaling: only named segments'
// anchor pitch deviations scale, in one undo step; unknown starts
// skip, duplicates apply once, factor 1 reports zero.
#[test]
fn scale_region_audio_note_selected_pitch_deviations_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-scale-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-pitch-scale-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 100.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 10.0, 5.0),
        (0.0, 0.5, -40.0, 15.0),
        (0.0, 0.9, 30.0, 25.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 80.0, 0.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.5, 60.0, 0.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }
    let pitches = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[], 0.5),
        Some(0)
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[0.0], 5.0),
        None,
        "factor out of range must refuse"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[f64::NAN], 0.5),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_pitch_deviations(0, region_id, &[0.0], 0.5),
        None
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[0.0, 9.0, 2.0, 0.0], 0.5),
        Some(2)
    );
    assert_eq!(pitches(&fixture, 0), vec![5.0, -20.0, 15.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 40.0, 0.0]);
    assert_eq!(pitches(&fixture, 2), vec![60.0], "neighbour segment untouched");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, 15.0, 25.0], "formant anchors untouched");
    assert_eq!(segments[0].pitch_offset_cents, 100.0, "segment offset kept");

    fixture.core.undo();
    assert_eq!(pitches(&fixture, 0), vec![10.0, -40.0, 30.0]);
    assert_eq!(pitches(&fixture, 1), vec![0.0, 80.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[0.0, 2.0], 0.5),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[0.0, 2.0], 1.0),
        Some(0),
        "factor 1 must not count"
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations(audio, region_id, &[9.0], 0.5),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .scale_region_audio_note_selected_pitch_deviations_diagnostic_json(audio, region_id, &[f64::NAN], 0.5)
            .contains("audio_note_selected_pitch_scale_rejected")
    );
}

// Per-segment formant-deviation scaling mirrors pitch scaling: only
// the named segment's anchor formant deviations scale (pitch anchors
// untouched), out-of-range factors and unknown segments refuse,
// factor 1 reports zero.
#[test]
fn scale_region_audio_note_segment_formant_deviations_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-scale");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-scale-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 0.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 5.0, 10.0),
        (0.0, 0.5, 15.0, -40.0),
        (0.0, 0.9, 25.0, 30.0),
        (2.0, 2.5, 0.0, 80.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }

    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 9.0, 0.5),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 0.0, 5.0),
        None,
        "factor out of range must refuse"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 0.0, 0.5),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![5.0, -20.0, 15.0]);
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, 15.0, 25.0], "pitch anchors untouched");
    assert_eq!(
        segments[1].anchors[0].formant_cents, 80.0,
        "neighbour untouched"
    );

    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 0.0, 1.0),
        Some(0),
        "factor 1 must not count"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_segment_formant_deviations(audio, region_id, 0.0, 0.0),
        Some(1),
        "factor 0 flattens the segment"
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].formant_cents, 0.0);

    // Zero-scale pops first, then the factor-1 no-op.
    fixture.core.undo();
    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[1].formant_cents, -20.0);
}

// Selected-segments formant-deviation scaling: only named segments'
// anchor formant deviations scale, in one undo step; unknown starts
// skip, duplicates apply once, factor 1 reports zero.
#[test]
fn scale_region_audio_note_selected_formant_deviations_only_selected_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-scale-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("segment-formant-scale-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 0.0, 100.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 0.0, 100.0));
    for (start, position, pitch, formant) in [
        (0.0, 0.1, 5.0, 10.0),
        (0.0, 0.5, 15.0, -40.0),
        (0.0, 0.9, 25.0, 30.0),
        (2.0, 2.1, 0.0, 0.0),
        (2.0, 2.5, 0.0, 80.0),
        (2.0, 2.9, 0.0, 0.0),
        (4.0, 4.5, 0.0, 60.0),
    ] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, start, position, pitch, formant));
    }
    let formants_of = |fixture: &CoreProjectLoadFixture, segment: usize| {
        fixture.document().regions[0].audio_note_segments[segment]
            .anchors
            .iter()
            .map(|anchor| anchor.formant_cents)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.scale_region_audio_note_selected_formant_deviations(audio, region_id, &[], 0.5),
        Some(0)
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_formant_deviations(audio, region_id, &[0.0], 5.0),
        None,
        "factor out of range must refuse"
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_formant_deviations(audio, region_id, &[f64::NAN], 0.5),
        None
    );
    assert_eq!(
        fixture.core.scale_region_audio_note_selected_formant_deviations(0, region_id, &[0.0], 0.5),
        None
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations(audio, region_id, &[0.0, 9.0, 2.0, 0.0], 0.5),
        Some(2)
    );
    assert_eq!(formants_of(&fixture, 0), vec![5.0, -20.0, 15.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 40.0, 0.0]);
    assert_eq!(formants_of(&fixture, 2), vec![60.0], "neighbour segment untouched");
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![5.0, 15.0, 25.0], "pitch anchors untouched");
    assert_eq!(segments[0].formant_offset_cents, 100.0, "segment offset kept");

    fixture.core.undo();
    assert_eq!(formants_of(&fixture, 0), vec![10.0, -40.0, 30.0]);
    assert_eq!(formants_of(&fixture, 1), vec![0.0, 80.0, 0.0]);

    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations(audio, region_id, &[0.0, 2.0], 0.5),
        Some(2)
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations(audio, region_id, &[0.0, 2.0], 1.0),
        Some(0),
        "factor 1 must not count"
    );
    assert_eq!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations(audio, region_id, &[9.0], 0.5),
        Some(0),
        "unknown starts are skipped, not rejected"
    );
    assert!(
        fixture
            .core
            .scale_region_audio_note_selected_formant_deviations_diagnostic_json(audio, region_id, &[f64::NAN], 0.5)
            .contains("audio_note_selected_formant_scale_rejected")
    );
}

// VariAudio segment extraction: segments become canonical MIDI notes on
// the same region as one undo step, carrying the quantized pitch when
// extraction runs after pitch quantization.
#[test]
fn extract_region_audio_note_midi_creates_notes_in_one_undo_step() {
    let fixture = CoreProjectLoadFixture::new("segment-extract");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("extract-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    assert_eq!(
        fixture.core.extract_region_audio_note_midi(audio, region_id),
        Some(0),
        "a region without segments extracts nothing"
    );
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.05, 0.1, 1300.0, 0.0));
    // Anchors on the second segment must ride into the extracted note's
    // pitch curve: 0 at the segment start, rising to +100c by mid-segment.
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.05, 0.05, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.05, 0.075, 100.0, 0.0));

    let notes = |fixture: &CoreProjectLoadFixture| {
        let mut notes = fixture.document().midi_notes;
        notes.sort_by_key(|note| note.start_sample);
        notes
    };
    assert_eq!(
        fixture.core.extract_region_audio_note_midi(audio, region_id),
        Some(2)
    );
    let extracted = notes(&fixture);
    assert_eq!(extracted.len(), 2);
    // Segment seconds are source seconds; the offline project runs at
    // 44.1 kHz, so 0.05 s lands on 2205 timeline samples, not 2400.
    let half = (0.05 * fixture.document().sample_rate).round() as u64;
    assert_eq!(extracted[0].pitch, 12);
    assert_eq!(extracted[0].start_sample, 0);
    assert_eq!(extracted[0].length_samples, half);
    assert_eq!(extracted[0].region_id, region_id);
    assert_eq!(extracted[1].pitch, 13);
    assert_eq!(extracted[1].start_sample, half);
    assert!(
        extracted[0].pitch_curve_cents.is_empty(),
        "on-grid anchorless segments carry no curve"
    );
    let curve = &extracted[1].pitch_curve_cents;
    assert_eq!(curve.len(), 16);
    assert_eq!(curve[0], 0);
    assert_eq!(curve[15], 100);
    assert!(
        curve[8] > 50,
        "curve must interpolate the anchor rise: {curve:?}"
    );

    fixture.core.undo();
    assert!(
        notes(&fixture).is_empty(),
        "extraction must be a single undo step"
    );

    // After pitch quantization the extracted notes land on the scale.
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(1)
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_midi(audio, region_id),
        Some(2)
    );
    let quantized = notes(&fixture);
    let pitches: Vec<u8> = quantized.iter().map(|note| note.pitch).collect();
    assert_eq!(pitches, vec![12, 14]);
}

// Per-segment extraction: only the named segment becomes a note, as
// one undo step; unknown/invalid segment starts refuse.
#[test]
fn extract_region_audio_note_segment_midi_only_that_segment() {
    let fixture = CoreProjectLoadFixture::new("segment-extract-single");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("extract-single-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);

    assert_eq!(
        fixture.core.extract_region_audio_note_midi(audio, region_id),
        Some(0)
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.0),
        None
    );

    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 0.05, 1200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.05, 0.1, 1300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.05, 0.05, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.05, 0.075, 100.0, 0.0));

    let notes = |fixture: &CoreProjectLoadFixture| {
        let mut notes = fixture.document().midi_notes;
        notes.sort_by_key(|note| note.start_sample);
        notes
    };
    let half = (0.05 * fixture.document().sample_rate).round() as u64;

    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 9.0),
        None
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, -1.0),
        None
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, f64::NAN),
        None
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(0, region_id, 0.05),
        None
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi_diagnostic_json(audio, region_id, 9.0),
        "{\"code\":\"audio_note_segment_midi_extract_rejected\",\"retryable\":false}"
    );

    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.05),
        Some(1)
    );
    let extracted = notes(&fixture);
    assert_eq!(extracted.len(), 1, "neighbour segment must not be extracted");
    assert_eq!(extracted[0].pitch, 13);
    assert_eq!(extracted[0].track_id, audio);
    assert_eq!(extracted[0].region_id, region_id);
    assert_eq!(extracted[0].start_sample, half);
    assert_eq!(extracted[0].length_samples, half);
    let curve = &extracted[0].pitch_curve_cents;
    assert_eq!(curve.len(), 16);
    assert_eq!(curve[0], 0);
    assert_eq!(curve[15], 100);
    assert!(curve[8] > 50, "curve must interpolate the anchor rise: {curve:?}");

    fixture.core.undo();
    assert!(notes(&fixture).is_empty(), "extraction must be a single undo step");

    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi_diagnostic_json(audio, region_id, 0.05),
        format!(
            "{{\"ok\":true,\"operation\":\"extract_region_audio_note_segment_midi\",\"track_id\":{},\"region_id\":{},\"extracted\":1}}",
            audio, region_id
        )
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.05),
        Some(1)
    );
    assert_eq!(notes(&fixture).len(), 1, "re-extraction upserts, still one note");

    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.0),
        Some(1)
    );
    let both = notes(&fixture);
    let pitches: Vec<u8> = both.iter().map(|note| note.pitch).collect();
    assert_eq!(pitches, vec![12, 13]);
    assert!(
        both[0].pitch_curve_cents.is_empty(),
        "on-grid anchorless segments carry no curve"
    );

    fixture.core.undo();
    fixture.core.undo();
    assert!(notes(&fixture).is_empty());
    assert_eq!(
        fixture.core.quantize_region_audio_note_pitch(audio, region_id),
        Some(1)
    );
    assert_eq!(
        fixture.core.extract_region_audio_note_segment_midi(audio, region_id, 0.05),
        Some(1)
    );
    let quantized = notes(&fixture);
    assert_eq!(quantized.len(), 1);
    assert_eq!(quantized[0].pitch, 14);
    assert_eq!(quantized[0].pitch_curve_cents[15], 100);
}

// A host running hydration off the UI thread can cancel a load; the
// previous project must stay fully open either way, and an unset flag
// must not change the ordinary load path.
#[test]
fn cancelled_project_load_leaves_the_previous_project_intact() {
    let fixture = CoreProjectLoadFixture::new("load-cancelled-early");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "keep-me"));
    let before = fixture.layout();
    let document = fixture.document();
    document.save_atomic(&fixture.path).unwrap();

    let cancel = std::sync::atomic::AtomicBool::new(true);
    let error = fixture
        .core
        .load_project_v2_cancellable(&fixture.path, &cancel)
        .expect_err("a pre-cancelled load must abort");
    assert!(
        error.to_string().contains("cancelled"),
        "the refusal must name the cancellation: {error}"
    );
    assert_eq!(fixture.layout(), before, "nothing may have been mutated");

    cancel.store(false, std::sync::atomic::Ordering::SeqCst);
    fixture
        .core
        .load_project_v2_cancellable(&fixture.path, &cancel)
        .expect("an unset flag must load normally");
    assert_eq!(fixture.layout(), before);
}

#[test]
fn load_cancelled_mid_import_rolls_back_to_the_previous_project() {
    let fixture = CoreProjectLoadFixture::new("load-cancelled-mid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "keep-me"));
    let previous = fixture.document();
    previous.save_atomic(&fixture.path).unwrap();
    let wav = fixture.directory.join("load-cancel-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    for index in 0..300u32 {
        assert!(fixture.core.add_region(
            audio,
            wav.to_string_lossy().as_ref(),
            f64::from(index) * 0.01,
        ));
    }
    let candidate_path = fixture.directory.join("candidate.hirari");
    fixture.document().save_atomic(candidate_path.to_str().unwrap()).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("previous project must reload");
    let before = fixture.layout();

    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        fixture
            .core
            .load_project_v2_cancellable(candidate_path.to_str().unwrap(), &cancel)
    });
    let error = result.expect_err("the load must abort once cancelled");
    assert!(
        error.to_string().contains("cancelled"),
        "the refusal must name the cancellation: {error}"
    );
    assert_eq!(
        fixture.layout(),
        before,
        "a cancelled load must roll back to the previous project"
    );
}

// Load progress reporting: monotonic (done,total) pairs ending exactly
// at the document-derived total, and no reports when pre-cancelled.
#[test]
fn load_progress_reports_monotonically_to_completion() {
    let fixture = CoreProjectLoadFixture::new("load-progress");
    let audio = fixture.core.add_audio_track();
    let midi = fixture.core.add_midi_track();
    assert_ne!(audio, 0);
    assert_ne!(midi, 0);
    let wav = fixture.directory.join("progress-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    assert!(fixture
        .core
        .add_region(midi, wav.to_string_lossy().as_ref(), 0.0));
    let document = fixture.document();
    document.save_atomic(&fixture.path).unwrap();
    let expected_total = (3 * document.regions.len() + document.tracks.len() + 1) as u32;

    let events = std::sync::Mutex::new(Vec::new());
    let cancel = std::sync::atomic::AtomicBool::new(false);
    fixture
        .core
        .load_project_v2_cancellable_with_progress(&fixture.path, &cancel, &|done, total| {
            events.lock().unwrap().push((done, total));
        })
        .expect("progress load must succeed");
    let events = events.lock().unwrap();
    assert!(!events.is_empty());
    assert!(events.iter().all(|&(_, total)| total == expected_total));
    let dones: Vec<u32> = events.iter().map(|(done, _)| *done).collect();
    assert_eq!(*dones.last().unwrap(), expected_total);
    assert!(
        dones.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "progress must advance by one per unit: {dones:?}"
    );

    let events = std::sync::Mutex::new(Vec::new());
    let cancel = std::sync::atomic::AtomicBool::new(true);
    let error = fixture
        .core
        .load_project_v2_cancellable_with_progress(&fixture.path, &cancel, &|done, total| {
            events.lock().unwrap().push((done, total));
        })
        .expect_err("pre-cancelled load must abort");
    assert!(error.to_string().contains("cancelled"));
    assert!(events.lock().unwrap().is_empty(), "no progress before the first unit");
}

// Worker-backed load: start queues on a thread, progress reaches the
// document total, poll returns the result, and a second start is
// refused while the slot is occupied.
#[test]
fn project_load_worker_reports_progress_and_applies() {
    let fixture = CoreProjectLoadFixture::new("load-worker");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "worker-keep"));
    let wav = fixture.directory.join("load-worker-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let document = fixture.document();
    document.save_atomic(&fixture.path).unwrap();
    let expected_total = (3 * document.regions.len() + document.tracks.len() + 1) as u32;
    let before = fixture.layout();

    assert!(!fixture.core.project_load_active());
    assert_eq!(fixture.core.project_load_progress(), None);
    fixture
        .core
        .start_project_load(&fixture.path)
        .expect("load worker must queue");
    assert!(
        fixture.core.start_project_load(&fixture.path).is_err(),
        "a second start must be refused while the slot is occupied"
    );

    let mut last_progress = (0u32, 0u32);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let result = loop {
        if let Some(progress) = fixture.core.project_load_progress() {
            last_progress = progress;
        }
        if let Some(result) = fixture.core.poll_project_load() {
            break result;
        }
        assert!(std::time::Instant::now() < deadline, "load worker never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    result.expect("worker load must succeed");
    assert_eq!(last_progress, (expected_total, expected_total));
    assert!(!fixture.core.project_load_active());
    assert_eq!(fixture.core.project_load_progress(), None);
    assert_eq!(fixture.layout(), before);
}

// Worker-backed load cancellation: cancelling a large load reports the
// cancellation through poll and leaves the previous project intact.
#[test]
fn project_load_worker_cancel_rolls_back() {
    let fixture = CoreProjectLoadFixture::new("load-worker-cancel");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "keep-me"));
    let previous = fixture.document();
    previous.save_atomic(&fixture.path).unwrap();
    let wav = fixture.directory.join("load-worker-cancel-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    for index in 0..300u32 {
        assert!(fixture.core.add_region(
            audio,
            wav.to_string_lossy().as_ref(),
            f64::from(index) * 0.01,
        ));
    }
    let candidate_path = fixture.directory.join("candidate.hirari");
    fixture.document().save_atomic(candidate_path.to_str().unwrap()).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("previous project must reload");
    let before = fixture.layout();

    fixture
        .core
        .start_project_load(candidate_path.to_str().unwrap())
        .expect("load worker must queue");
    fixture.core.cancel_project_load();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let result = loop {
        if let Some(result) = fixture.core.poll_project_load() {
            break result;
        }
        assert!(std::time::Instant::now() < deadline, "load worker never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    let error = result.expect_err("the cancelled load must abort");
    assert!(
        error.to_string().contains("cancelled"),
        "the refusal must name the cancellation: {error}"
    );
    assert_eq!(fixture.layout(), before, "previous project must stay intact");
}

// Worker-backed backup restore: start queues on a thread, a second
// start (or a load) is refused while the slot is occupied, poll
// returns the result, and the restored generation replaces the
// current project. A cancel racing a re-restore of the same
// generation resolves to either outcome with that generation intact.
#[test]
fn backup_restore_worker_restores_generation_and_refuses_concurrent_start() {
    let fixture = CoreProjectLoadFixture::new("backup-restore-worker");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    assert!(fixture.core.set_track_name(audio, "gen-one"));
    assert!(fixture.core.save_project(&fixture.path));
    assert!(fixture.core.set_track_name(audio, "gen-two"));
    assert!(fixture.core.save_project(&fixture.path));
    assert!(std::path::Path::new(&format!("{}.bak.1", fixture.path)).is_file());

    assert!(!fixture.core.backup_restore_active());
    fixture
        .core
        .start_project_backup_restore(&fixture.path, 1)
        .expect("restore worker must queue");
    assert!(
        fixture.core.start_project_backup_restore(&fixture.path, 1).is_err(),
        "a second restore start must be refused while the slot is occupied"
    );
    assert!(
        fixture.core.start_project_load(&fixture.path).is_err(),
        "a load start must be refused while a restore is active"
    );

    let mut last_progress = (0u32, 0u32);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let result = loop {
        if let Some(progress) = fixture.core.backup_restore_progress() {
            last_progress = progress;
        }
        if let Some(result) = fixture.core.poll_backup_restore() {
            break result;
        }
        assert!(std::time::Instant::now() < deadline, "restore worker never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    result.expect("worker restore must succeed");
    assert!(
        last_progress.1 > 0 && last_progress.0 == last_progress.1,
        "restore must report through completion (ARUA thirds or v2 units), got {last_progress:?}"
    );
    assert_eq!(fixture.core.backup_restore_progress(), None);
    assert!(!fixture.core.backup_restore_active());
    let layout = fixture.layout();
    let layout_text = serde_json::to_string(&layout).unwrap();
    assert!(layout_text.contains("gen-one"), "generation one must be restored: {layout_text}");
    assert!(!layout_text.contains("gen-two"), "generation two must be gone: {layout_text}");

    // Cancel racing a re-restore of the same generation: either the
    // restore lands or it rolls back — both leave gen-one in place.
    fixture
        .core
        .start_project_backup_restore(&fixture.path, 1)
        .expect("second restore must queue");
    let _ = fixture.core.cancel_backup_restore();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let result = loop {
        if let Some(result) = fixture.core.poll_backup_restore() {
            break result;
        }
        assert!(std::time::Instant::now() < deadline, "restore worker never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    match &result {
        Ok(()) => {}
        Err(error) => assert!(
            error.to_string().contains("cancelled"),
            "a refused re-restore must name the cancellation: {error}"
        ),
    }
    let layout_text = serde_json::to_string(&fixture.layout()).unwrap();
    assert!(layout_text.contains("gen-one"), "gen-one must survive either outcome: {layout_text}");
}

// Region.base_start must round-trip through the JSON document path:
// a slip edit moves source_offset without touching start/base_start,
// so re-deriving the origin from the trim on load would absorb the
// slip into the untrimmed origin. Legacy documents without the field
// still load through the derivation.
#[test]
fn slipped_region_base_start_survives_document_round_trip() {
    let fixture = CoreProjectLoadFixture::new("region-base-start");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("base-start-tone.wav");
    write_test_tone_wav(&wav, 48_000, 9_600);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 48_000.0));
    let mut document = fixture.document();
    assert_eq!(document.regions.len(), 1);
    assert_eq!(document.regions[0].start, 48_000);
    // Slip the source window by 2400 samples (and trim the region to
    // 4800 so the slipped window stays inside the 9600-frame source);
    // timeline position and untrimmed origin stay put.
    document.regions[0].length = 4_800;
    document.regions[0].source_length = 4_800;
    document.regions[0].source_offset = 2_400;
    document.regions[0].base_start = Some(48_000);
    document.save_atomic(&fixture.path).unwrap();

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.regions[0].base_start, Some(48_000));

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("stored base_start load must succeed");
    let after = fixture.document();
    // The loader re-anchors the window at stored origin + timeline
    // trim; the 2400-sample slip at 48k source / 44.1k engine rate is
    // a 2205-sample timeline trim.
    assert_eq!(
        after.regions[0].start,
        48_000 + 2_205,
        "window must anchor at the stored origin plus the timeline trim"
    );
    assert_eq!(after.regions[0].base_start, Some(48_000));
    assert_eq!(after.regions[0].source_offset, 2_400);

    // Legacy shape (no base_start key): derivation still loads. The
    // engine's trim application re-anchors the window, so for this
    // shape the derived load lands where the stored load did — the
    // stored field's value is in snapshot fidelity for later edits.
    let mut legacy = fixture.document();
    legacy.regions[0].base_start = None;
    legacy.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("legacy derivation load must succeed");
    let legacy_after = fixture.document();
    assert_eq!(legacy_after.regions[0].base_start, Some(48_000));
    assert_eq!(legacy_after.regions[0].start, after.regions[0].start);
    assert_eq!(legacy_after.regions[0].source_offset, 2_400);
}

// Shaped automation lanes canonicalize on document load: a Step
// segment bakes to linear sub-points (the form the engine stores),
// so the first resave already carries the stable form and
// save -> load -> save is byte-identical from there on.
#[test]
fn shaped_automation_lane_is_canonical_after_first_resave() {
    use crate::project_contracts::{AutomationPointContract, Curve, Shape};
    let fixture = CoreProjectLoadFixture::new("shaped-lane");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let mut document = fixture.document();
    assert_eq!(document.tracks.len(), 1);
    document.tracks[0].volume_automation = vec![
        AutomationPointContract {
            time: 0.0,
            value: 0.0,
            curve: Curve::Shaped(Shape::Step),
        },
        AutomationPointContract {
            time: 48_000.0,
            value: 1.0,
            curve: Curve::Shortcut(0.0),
        },
    ];
    document.save_atomic(&fixture.path).unwrap();

    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    let lane = &loaded.tracks[0].volume_automation;
    assert!(lane.len() > 2, "step segment must bake on load: {lane:?}");
    assert!(
        lane.iter()
            .all(|point| matches!(point.curve, Curve::Shortcut(_))),
        "canonical lane must be all shortcuts: {lane:?}"
    );

    let second_path = fixture.directory.join("second.hirari");
    let second_text = second_path.to_string_lossy().into_owned();
    loaded.save_atomic(&second_text).unwrap();
    let loaded2 = crate::project::ProjectDocument::load(&second_text).unwrap();
    let third_path = fixture.directory.join("third.hirari");
    let third_text = third_path.to_string_lossy().into_owned();
    loaded2.save_atomic(&third_text).unwrap();
    assert_eq!(
        std::fs::read(&second_text).unwrap(),
        std::fs::read(&third_text).unwrap(),
        "save -> load -> save must be byte-identical after canonicalization"
    );
}

#[test]
fn test_tone_state_reads_back_through_core() {
    let fixture = CoreProjectLoadFixture::new("test-tone-state");
    assert!(!fixture.core.is_test_tone_enabled());
    fixture.core.set_test_tone(true);
    assert!(fixture.core.is_test_tone_enabled());
    fixture.core.set_test_tone(false);
    assert!(!fixture.core.is_test_tone_enabled());
}

// Segment split: one segment becomes two at the cut, anchors partition
// across the halves, out-of-range cuts are refused, and the split is a
// single undo step.
#[test]
fn split_region_audio_note_segment_partitions_anchors() {
    let fixture = CoreProjectLoadFixture::new("segment-split");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("split-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 50.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.5, 80.0, 0.0));

    assert!(!fixture.core.split_region_audio_note_segment(audio, region_id, 0.0, 0.0));
    assert!(!fixture.core.split_region_audio_note_segment(audio, region_id, 0.0, 2.0));
    assert!(!fixture.core.split_region_audio_note_segment(audio, region_id, 9.0, 1.0));
    assert!(fixture.core.split_region_audio_note_segment(audio, region_id, 0.0, 1.0));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 2);
    assert_eq!((segments[0].start_seconds, segments[0].end_seconds), (0.0, 1.0));
    assert_eq!((segments[1].start_seconds, segments[1].end_seconds), (1.0, 2.0));
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[1].pitch_offset_cents, 100.0);
    assert_eq!(segments[0].anchors.len(), 1);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5);
    assert_eq!(segments[1].anchors.len(), 1);
    assert_eq!(segments[1].anchors[0].position_seconds, 1.5);

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 1, "split must be a single undo step");
    assert_eq!(segments[0].anchors.len(), 2);
}

// Selected-segments split: named segments split at their spec cuts
// in one undo step; unknown starts and out-of-span cuts skip,
// duplicate specs apply once.
#[test]
fn split_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-split-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("split-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 5.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 50.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.5, 80.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 3.5, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 4.5, 90.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(audio, region_id, &[(f64::NAN, 1.0)]),
        None
    );
    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(0, region_id, &[(0.0, 1.0)]),
        None
    );
    // Reversed order, unknown 9.0 skips, duplicate 0.0 applies once.
    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(3.0, 4.0), (9.0, 9.5), (0.0, 1.0), (0.0, 0.5)]
        ),
        Some(2)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (1.0, 2.0), (3.0, 4.0), (4.0, 5.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors.len(), 1);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5);
    assert_eq!(segments[1].anchors.len(), 1);
    assert_eq!(segments[1].anchors[0].position_seconds, 1.5);
    assert_eq!(segments[1].pitch_offset_cents, 100.0);
    assert_eq!(segments[3].anchors[0].position_seconds, 4.5);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.0, 2.0), (3.0, 5.0)]);
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors.len(),
        2,
        "selected split must undo in one step"
    );

    // Cut at the segment start is not strictly inside: skips.
    assert_eq!(
        fixture.core.split_region_audio_note_selected_segments(audio, region_id, &[(0.0, 0.0), (9.0, 9.5)]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .split_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(f64::NAN, 1.0)])
            .contains("audio_note_selected_segments_split_rejected")
    );
}

// Selected-segments duplicate: named segments copy to per-spec
// starts in one undo step; unknown starts, in-place specs, and
// overlapping copies skip individually, duplicate sources apply once.
#[test]
fn duplicate_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-duplicate-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("duplicate-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 10.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 4.0, 5.0, 300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 10.0, 11.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 20.0, 21.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(audio, region_id, &[(f64::NAN, 6.0)]),
        None
    );
    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(audio, region_id, &[(0.0, -1.0)]),
        None
    );
    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(0, region_id, &[(0.0, 6.0)]),
        None
    );
    // Endpoint-touching copy (4,3) is allowed; unknown 9.0 and the
    // in-place (10,10) skip; the overlapping copy of 20.0 into the
    // inserted [8,9] skips; duplicate source 0.0 applies once.
    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(4.0, 3.0), (9.0, 9.0), (2.0, 6.0), (0.0, 8.0), (0.0, 20.0), (10.0, 10.0), (20.0, 8.5)]
        ),
        Some(3)
    );
    assert_eq!(
        bounds(&fixture),
        vec![(0.0, 1.0), (2.0, 3.0), (3.0, 4.0), (4.0, 5.0), (6.0, 7.0), (8.0, 9.0), (10.0, 11.0), (20.0, 21.0)]
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[2].pitch_offset_cents, 300.0, "endpoint copy keeps source curve");
    assert_eq!(segments[4].pitch_offset_cents, 200.0);
    assert_eq!(segments[5].pitch_offset_cents, 100.0);
    assert_eq!(segments[5].formant_offset_cents, 10.0);
    assert_eq!(segments[5].anchors.len(), 1);
    assert_eq!(segments[5].anchors[0].position_seconds, 8.5);
    assert_eq!(segments[5].anchors[0].pitch_cents, 25.0);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5, "source untouched");

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (2.0, 3.0), (4.0, 5.0), (10.0, 11.0), (20.0, 21.0)]);
    assert_eq!(fixture.document().regions[0].audio_note_segments.len(), 5, "selected duplicate must undo in one step");

    assert_eq!(
        fixture.core.duplicate_region_audio_note_selected_segments(audio, region_id, &[(9.0, 9.0), (10.0, 10.0)]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .duplicate_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(f64::NAN, 6.0)])
            .contains("audio_note_selected_segments_duplicate_rejected")
    );
}

// Segment join: contiguous segments merge with duration-weighted
// offsets and merged anchors, as one undo step; gaps refuse.
#[test]
fn join_region_audio_note_segment_merges_contiguous_segments() {
    let fixture = CoreProjectLoadFixture::new("segment-join");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("join-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 10.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 200.0, 30.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 50.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 1.0, 1.5, 80.0, 0.0));

    // The [3,4] segment is separated by a gap and must refuse.
    assert!(!fixture.core.join_region_audio_note_segment(audio, region_id, 1.0));
    assert!(fixture.core.join_region_audio_note_segment(audio, region_id, 0.0));

    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 2);
    let merged = &segments[0];
    assert_eq!((merged.start_seconds, merged.end_seconds), (0.0, 2.0));
    assert_eq!(merged.pitch_offset_cents, 150.0);
    assert_eq!(merged.formant_offset_cents, 20.0);
    assert_eq!(merged.anchors.len(), 2);
    assert_eq!(merged.anchors[0].position_seconds, 0.5);
    assert_eq!(merged.anchors[1].position_seconds, 1.5);
    // Nothing left to join at the merged start (next segment is gapped).
    assert!(!fixture.core.join_region_audio_note_segment(audio, region_id, 0.0));

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments.len(), 3, "join must be a single undo step");
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[1].pitch_offset_cents, 200.0);
}

// Selected-segments join: named segments join their contiguous
// successors in one undo step; descending processing collapses a
// selected run onto its leftmost segment. Unknown starts, missing
// successors, and gapped successors skip individually.
#[test]
fn join_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-join-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("join-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 10.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 200.0, 30.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 300.0, 50.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 400.0, 70.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 5.0, 6.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 50.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, 80.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(audio, region_id, &[f64::NAN]),
        None
    );
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(0, region_id, &[0.0]),
        None
    );
    // No successor at 5.0 and unknown 9.0: both skip, nothing changes.
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(audio, region_id, &[9.0, 5.0]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (1.0, 2.0), (2.0, 3.0), (3.0, 4.0), (5.0, 6.0)]);
    // Reversed order with a duplicate and an unknown: the contiguous
    // run 0..4 collapses onto its leftmost segment.
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(
            audio,
            region_id,
            &[2.0, 9.0, 0.0, 1.0, 1.0]
        ),
        Some(3)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 4.0), (5.0, 6.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 250.0);
    assert_eq!(segments[0].formant_offset_cents, 40.0);
    assert_eq!(segments[0].anchors.len(), 2);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5);
    assert_eq!(segments[0].anchors[1].position_seconds, 2.5);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), vec![(0.0, 1.0), (1.0, 2.0), (2.0, 3.0), (3.0, 4.0), (5.0, 6.0)]);
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors.len(),
        1,
        "selected join must undo in one step"
    );

    // Segment at 3.0 has a gapped successor (5.0), so it skips.
    assert_eq!(
        fixture.core.join_region_audio_note_selected_segments(audio, region_id, &[3.0]),
        Some(0)
    );
    assert!(
        fixture
            .core
            .join_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[f64::NAN])
            .contains("audio_note_selected_segments_join_rejected")
    );
}

// Selected-segments warp: named segments re-bound with anchors
// rescaled affinely in one undo step, accepted over the final
// layout. Unknown starts, duplicate sources, and proposals
// overlapping another segment's final range skip individually.
#[test]
fn warp_region_audio_note_selected_segments_only_selected() {
    let fixture = CoreProjectLoadFixture::new("segment-warp-selected");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("warp-selected-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 2.0, 3.0, 200.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 5.0, 6.0, 300.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 8.0, 9.0, 400.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.25, 10.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.75, 20.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 2.0, 2.5, 30.0, 0.0));

    let bounds = |fixture: &CoreProjectLoadFixture| {
        fixture.document().regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| (segment.start_seconds, segment.end_seconds))
            .collect::<Vec<_>>()
    };
    let original = vec![(0.0, 1.0), (2.0, 3.0), (5.0, 6.0), (8.0, 9.0)];

    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[]),
        Some(0)
    );
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[(0.0, f64::NAN, 2.0)]),
        None
    );
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[(0.0, 0.0, 90_000.0)]),
        None
    );
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(0, region_id, &[(0.0, 0.0, 2.0)]),
        None
    );
    // C stretches in place, A stretches x2 (anchors .25/.75 -> .5/1.5),
    // B shrinks x0.5 (anchor 2.5 -> 2.25). Unknown 9.0 skips and the
    // duplicate A spec is deduped.
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(5.0, 5.0, 7.0), (9.0, 9.0, 10.0), (0.0, 0.0, 2.0), (2.0, 2.0, 2.5), (0.0, 0.0, 3.0)]
        ),
        Some(3)
    );
    assert_eq!(bounds(&fixture), vec![(0.0, 2.0), (2.0, 2.5), (5.0, 7.0), (8.0, 9.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[0].anchors[0].position_seconds, 0.5);
    assert_eq!(segments[0].anchors[0].pitch_cents, 10.0);
    assert_eq!(segments[0].anchors[1].position_seconds, 1.5);
    assert_eq!(segments[1].pitch_offset_cents, 200.0);
    assert_eq!(segments[1].anchors[0].position_seconds, 2.25);
    assert_eq!(segments[2].pitch_offset_cents, 300.0);

    fixture.core.undo();
    assert_eq!(bounds(&fixture), original, "selected warp must undo in one step");
    assert_eq!(
        fixture.document().regions[0].audio_note_segments[0].anchors[0].position_seconds,
        0.25
    );

    // Vacated move: A warps into B's original range while B warps
    // away — final-layout acceptance allows it in any spec order,
    // and each curve stays with its own segment.
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(
            audio,
            region_id,
            &[(0.0, 2.0, 3.0), (2.0, 3.0, 4.0)]
        ),
        Some(2)
    );
    assert_eq!(bounds(&fixture), vec![(2.0, 3.0), (3.0, 4.0), (5.0, 6.0), (8.0, 9.0)]);
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].pitch_offset_cents, 100.0);
    assert_eq!(segments[0].anchors[0].position_seconds, 2.25);
    assert_eq!(segments[1].pitch_offset_cents, 200.0);
    assert_eq!(segments[1].anchors[0].position_seconds, 3.5);
    fixture.core.undo();
    assert_eq!(bounds(&fixture), original);

    // A proposal overlapping an unmoved segment's range skips.
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[(8.0, 1.5, 2.5)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    // A ~no-op warp counts as unselected.
    assert_eq!(
        fixture.core.warp_region_audio_note_selected_segments(audio, region_id, &[(0.0, 0.0, 1.0)]),
        Some(0)
    );
    assert_eq!(bounds(&fixture), original);
    assert!(
        fixture
            .core
            .warp_region_audio_note_selected_segments_diagnostic_json(audio, region_id, &[(0.0, f64::NAN, 2.0)])
            .contains("audio_note_selected_segments_warp_rejected")
    );
}

// Pitch-curve smoothing: one [1,2,1]/4 pass over anchor deviations per
// segment (endpoints fixed), as one undo step.
#[test]
fn smooth_region_audio_note_pitch_softens_anchor_jitter() {
    let fixture = CoreProjectLoadFixture::new("segment-smooth");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("smooth-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 0.0, 0.0));
    // A lone 2-anchor segment must stay untouched by smoothing.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 3.0, 3.5, 80.0, 0.0));
    for (position, cents) in [(0.5, 0.0), (1.0, 100.0), (1.5, 0.0)] {
        assert!(fixture
            .core
            .set_region_audio_note_anchor(audio, region_id, 0.0, position, cents, 0.0));
    }

    assert_eq!(
        fixture.core.smooth_region_audio_note_pitch(audio, region_id),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 50.0, 0.0]);
    assert_eq!(segments[1].anchors.len(), 1, "short segments are untouched");

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 100.0, 0.0], "smooth must undo in one step");
}

// Pitch flatten: anchor pitch deviations zero out (formants preserved)
// as one undo step; already-flat segments do not count.
#[test]
fn flatten_region_audio_note_pitch_zeroes_deviations_keeps_formants() {
    let fixture = CoreProjectLoadFixture::new("segment-flatten");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("flatten-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 2.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 0.0, 10.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.0, 100.0, 30.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 1.5, 0.0, 10.0));
    // A second, already-flat segment must not count as flattened.
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, 0.0));

    assert_eq!(
        fixture.core.flatten_region_audio_note_pitch(audio, region_id),
        Some(1)
    );
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 0.0, 0.0]);
    let formants: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    assert_eq!(formants, vec![10.0, 30.0, 10.0], "formants must survive flatten");

    fixture.core.undo();
    let segments = &fixture.document().regions[0].audio_note_segments;
    let pitches: Vec<f64> = segments[0]
        .anchors
        .iter()
        .map(|anchor| anchor.pitch_cents)
        .collect();
    assert_eq!(pitches, vec![0.0, 100.0, 0.0], "flatten must undo in one step");
}

// Whole-region formant shift: every segment offset moves by the delta
// with clamping at the formant limit, as one undo step.
#[test]
fn shift_region_audio_note_formant_clamps_and_counts() {
    let fixture = CoreProjectLoadFixture::new("segment-formant-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("formant-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 0.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 0.0, 2300.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, 0.0, -2300.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 0.0, 30.0));

    let formants = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.formant_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(fixture.core.shift_region_audio_note_formant(audio, region_id, f64::NAN), None);
    assert_eq!(fixture.core.shift_region_audio_note_formant(audio, region_id, 3000.0), None);
    assert_eq!(
        fixture.core.shift_region_audio_note_formant(audio, region_id, 500.0),
        Some(3)
    );
    assert_eq!(formants(&fixture), vec![500.0, 2400.0, -1800.0]);
    // Anchor formant deviations are relative and ride along unchanged.
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].formant_cents, 30.0);

    assert_eq!(
        fixture.core.shift_region_audio_note_formant(audio, region_id, 500.0),
        Some(2),
        "the saturated segment must not count again"
    );
    assert_eq!(formants(&fixture), vec![1000.0, 2400.0, -1300.0]);

    fixture.core.undo();
    assert_eq!(formants(&fixture), vec![500.0, 2400.0, -1800.0]);
}

// Whole-region pitch shift: every segment offset moves by the delta
// with clamping at the pitch limit, as one undo step.
#[test]
fn shift_region_audio_note_pitch_clamps_and_counts() {
    let fixture = CoreProjectLoadFixture::new("segment-pitch-shift");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("pitch-shift-tone.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region_id = fixture.region_id(audio);
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 0.0, 1.0, 100.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 1.0, 2.0, 4700.0, 0.0));
    assert!(fixture.core.set_region_audio_note_segment(audio, region_id, 3.0, 4.0, -4700.0, 0.0));
    assert!(fixture.core.set_region_audio_note_anchor(audio, region_id, 0.0, 0.5, 25.0, 0.0));

    let offsets = |fixture: &CoreProjectLoadFixture| {
        fixture
            .document()
            .regions[0]
            .audio_note_segments
            .iter()
            .map(|segment| segment.pitch_offset_cents)
            .collect::<Vec<_>>()
    };
    assert_eq!(fixture.core.shift_region_audio_note_pitch(audio, region_id, f64::NAN), None);
    assert_eq!(fixture.core.shift_region_audio_note_pitch(audio, region_id, 5000.0), None);
    assert_eq!(
        fixture.core.shift_region_audio_note_pitch(audio, region_id, 500.0),
        Some(3)
    );
    assert_eq!(offsets(&fixture), vec![600.0, 4800.0, -4200.0]);
    // Anchor deviations are relative and ride along unchanged.
    let segments = &fixture.document().regions[0].audio_note_segments;
    assert_eq!(segments[0].anchors[0].pitch_cents, 25.0);

    assert_eq!(
        fixture.core.shift_region_audio_note_pitch(audio, region_id, 500.0),
        Some(2),
        "the saturated segment must not count again"
    );
    assert_eq!(offsets(&fixture), vec![1100.0, 4800.0, -3700.0]);

    fixture.core.undo();
    assert_eq!(offsets(&fixture), vec![600.0, 4800.0, -4200.0]);
}

// Mirror-stranding lifecycle (round 11): deleting a track or region
// strands rows in Core mirrors that the native snapshot no longer
// references. Save must prune those rows from the document only, so
// the file validates while undo can still restore the mirror rows.

#[test]
fn midi_notes_save_filter_remove_track_then_undo_restores() {
    let fixture = CoreProjectLoadFixture::new("midi-note-strand");
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    let note = midi_contract(midi, 60, 0, "stranded lyric");
    assert!(fixture.core.replace_midi_note_contracts(vec![note], false));
    assert!(fixture.core.midi_notes_json().contains("stranded lyric"));

    assert!(fixture.core.remove_track(midi));
    assert!(
        fixture.core.midi_notes_json().contains("stranded lyric"),
        "remove_track must not purge the scheduled-note mirror"
    );
    let document = fixture.document();
    assert!(
        document.midi_notes.is_empty(),
        "stranded notes must be filtered out of the saved document: {:?}",
        document.midi_notes
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after remove_track strands the note");
    let saved = crate::project::ProjectDocument::load(&fixture.path)
        .expect("the saved document must parse");
    assert!(
        saved.midi_notes.is_empty(),
        "no dead notes may be written to the file: {:?}",
        saved.midi_notes
    );

    fixture.core.undo();
    assert!(
        fixture.core.midi_notes_json().contains("stranded lyric"),
        "undo must bring the note back in midi_notes_json: {}",
        fixture.core.midi_notes_json()
    );
    let restored = fixture.document();
    assert_eq!(
        restored.midi_notes.len(),
        1,
        "undo must make the note saveable again: {:?}",
        restored.midi_notes
    );
    assert_eq!(restored.midi_notes[0].lyric, "stranded lyric");
    restored
        .save_atomic(&fixture.path)
        .expect("save must succeed after undo restores track and note");
}

#[test]
fn comping_save_filter_prunes_deleted_track_region() {
    let fixture = CoreProjectLoadFixture::new("comp-strand-track");
    let keeper = fixture.core.add_audio_track();
    let gone = fixture.core.add_audio_track();
    assert_ne!(keeper, 0);
    assert_ne!(gone, 0);
    let wav_keeper = fixture.directory.join("comp-keeper.wav");
    write_test_tone_wav(&wav_keeper, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(keeper, wav_keeper.to_string_lossy().as_ref(), 0.0));
    let region_keeper = fixture.region_id(keeper);
    let wav_gone = fixture.directory.join("comp-gone.wav");
    write_test_tone_wav(&wav_gone, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(gone, wav_gone.to_string_lossy().as_ref(), 0.0));
    let region_gone = fixture.region_id(gone);
    assert!(fixture.core.register_comp_take_with_regions(
        741,
        "Two Track Take",
        0,
        4_800,
        vec![
            crate::comping::TakeRegion {
                track_id: keeper,
                region_id: region_keeper,
            },
            crate::comping::TakeRegion {
                track_id: gone,
                region_id: region_gone,
            },
        ],
    ));
    assert!(fixture.core.set_comp_segments(&[(741, 0, 4_800, 0)]));

    assert!(fixture.core.remove_track(gone));
    let mirror_before_save = fixture.core.comping_snapshot_json();
    let document = fixture.document();
    assert_eq!(
        fixture.core.comping_snapshot_json(),
        mirror_before_save,
        "the save-time prune must not touch the comping mirror"
    );
    assert_eq!(document.comp_takes.len(), 1);
    assert_eq!(
        document.comp_takes[0].regions,
        vec![crate::project_contracts::CompTakeRegionContract {
            track_id: keeper,
            region_id: region_keeper,
        }],
        "the take must survive with only the keeper region: {:?}",
        document.comp_takes[0].regions
    );
    assert_eq!(document.comp_segments.len(), 1);
    assert_eq!(document.comp_segments[0].take_id, 741);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after pruning the deleted track's comp region");
    assert_eq!(
        fixture.core.comping_snapshot_json(),
        mirror_before_save,
        "saving must not rewrite the comping mirror"
    );

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed");
    let reloaded = fixture.document();
    assert_eq!(reloaded.comp_takes.len(), 1);
    assert_eq!(reloaded.comp_takes[0].regions.len(), 1);
    let surviving = &reloaded.comp_takes[0].regions[0];
    assert!(
        reloaded
            .regions
            .iter()
            .any(|region| region.id == surviving.region_id
                && region.track_id == surviving.track_id),
        "the surviving take region must exist in the reloaded document"
    );
    assert_eq!(reloaded.comp_segments.len(), 1);
    assert_eq!(reloaded.comp_segments[0].take_id, 741);
}

#[test]
fn comping_save_filter_drops_take_when_its_region_deleted() {
    let fixture = CoreProjectLoadFixture::new("comp-strand-region");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);
    let wav = fixture.directory.join("comp-region.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(audio, wav.to_string_lossy().as_ref(), 0.0));
    let region = fixture.region_id(audio);
    assert!(fixture.core.register_comp_take_with_regions(
        742,
        "Region Take",
        0,
        4_800,
        vec![crate::comping::TakeRegion {
            track_id: audio,
            region_id: region,
        }],
    ));
    assert!(fixture.core.set_comp_segments(&[(742, 0, 4_800, 0)]));

    assert!(fixture.core.remove_region(audio, region));
    let mirror_before_save = fixture.core.comping_snapshot_json();
    let document = fixture.document();
    assert!(
        document.comp_takes.is_empty(),
        "a take left with no surviving region must be dropped: {:?}",
        document.comp_takes
    );
    assert!(
        document.comp_segments.is_empty(),
        "segments referencing a dropped take must be dropped: {:?}",
        document.comp_segments
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after pruning the deleted region's take");
    assert_eq!(
        fixture.core.comping_snapshot_json(),
        mirror_before_save,
        "saving must not rewrite the comping mirror"
    );

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed");
    let reloaded = fixture.document();
    assert!(reloaded.comp_takes.is_empty());
    assert!(reloaded.comp_segments.is_empty());
}

#[test]
fn step_patterns_purged_on_region_then_track_delete() {
    let fixture = CoreProjectLoadFixture::new("step-pattern-strand");
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    let wav = fixture.directory.join("step-pattern.wav");
    write_test_tone_wav(&wav, 48_000, 4_800);
    assert!(fixture
        .core
        .add_region(midi, wav.to_string_lossy().as_ref(), 0.0));
    let region = fixture.region_id(midi);
    let patterns = vec![
        crate::project::StepSequencerPatternContract {
            track_id: midi,
            region_id: 0,
            lane_pitches: [36, 38, 42, 46, 40, 45],
            resolution: 16,
            feel: 0,
            lane_steps: [128; 6],
        },
        crate::project::StepSequencerPatternContract {
            track_id: midi,
            region_id: region,
            lane_pitches: [36, 38, 42, 46, 40, 45],
            resolution: 16,
            feel: 0,
            lane_steps: [128; 6],
        },
    ];
    assert!(fixture.core.set_step_sequencer_patterns_json(
        &serde_json::to_string(&patterns).expect("patterns must serialize")
    ));
    assert_eq!(fixture.document().step_sequencer_patterns.len(), 2);

    assert!(fixture.core.remove_region(midi, region));
    let mirror: Vec<crate::project::StepSequencerPatternContract> =
        serde_json::from_str(&fixture.core.step_sequencer_patterns_json()).unwrap();
    assert_eq!(
        mirror.len(),
        1,
        "only the region-bound pattern may be purged: {mirror:?}"
    );
    assert_eq!(mirror[0].track_id, midi);
    assert_eq!(
        mirror[0].region_id, 0,
        "the track-scoped pattern must survive region deletion"
    );
    fixture
        .document()
        .save_atomic(&fixture.path)
        .expect("save must succeed after region deletion purges its pattern");

    assert!(fixture.core.remove_track(midi));
    assert_eq!(
        fixture.core.step_sequencer_patterns_json(),
        "[]",
        "remove_track must purge the track-scoped pattern too"
    );
    let document = fixture.document();
    assert!(document.step_sequencer_patterns.is_empty());
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed after track deletion purges its patterns");

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed cleanly");
    assert!(fixture.document().step_sequencer_patterns.is_empty());
}

#[test]
fn aux_ids_restore_rejects_dead_and_save_prunes_stranded() {
    let fixture = CoreProjectLoadFixture::new("aux-strand");
    let aux = fixture.core.add_aux_track();
    assert_ne!(aux, 0);
    let live: Vec<u32> = serde_json::from_str(&fixture.core.aux_track_ids_json()).unwrap();
    assert_eq!(live, vec![aux]);

    assert!(!fixture.core.restore_aux_track_ids_json(
        &serde_json::to_string(&vec![aux, 999_999]).expect("ids must serialize")
    ));
    let live_after: Vec<u32> =
        serde_json::from_str(&fixture.core.aux_track_ids_json()).unwrap();
    assert_eq!(
        live_after,
        vec![aux],
        "a rejected restore must not mutate the Aux mirror"
    );

    // Strand a dead ID directly in the mirror, as a bypassed purge or a
    // pre-validation snapshot would; the save-time prune must drop it.
    fixture
        .core
        .aux_track_ids
        .lock()
        .unwrap()
        .insert(999_999);
    let document = fixture.document();
    assert_eq!(
        document.aux_track_ids,
        vec![aux],
        "save must prune the dead Aux ID: {:?}",
        document.aux_track_ids
    );
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed with a stranded Aux ID pruned");

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed");
    let reloaded = fixture.document();
    assert_eq!(reloaded.aux_track_ids.len(), 1);
    assert!(
        reloaded
            .tracks
            .iter()
            .any(|track| track.id == reloaded.aux_track_ids[0]),
        "the reloaded Aux ID must reference a live track"
    );
}

#[test]
fn track_stack_save_prunes_stranded_member() {
    let fixture = CoreProjectLoadFixture::new("stack-strand");
    let keeper = fixture.core.add_audio_track();
    let gone = fixture.core.add_audio_track();
    assert_ne!(keeper, 0);
    assert_ne!(gone, 0);
    assert!(fixture
        .core
        .upsert_track_stack(743, "Strand Stack", &[keeper, gone], 1.0, false));
    let mut both = vec![keeper, gone];
    both.sort_unstable();

    // Delete through the engine directly so the Core stack mirror is
    // stranded with a dead member (the purge bypass).
    assert!(
        fixture
            .core
            .engine_opt()
            .expect("engine must exist")
            .remove_track(gone),
        "direct engine delete must succeed and strand the stack member"
    );
    let mirror: Vec<crate::project_contracts::TrackStackContract> =
        serde_json::from_str(&fixture.core.track_stacks_json()).unwrap();
    assert_eq!(
        mirror[0].member_track_ids, both,
        "precondition: the mirror still lists the dead member"
    );

    let document = fixture.document();
    assert_eq!(document.track_stacks.len(), 1);
    assert_eq!(
        document.track_stacks[0].member_track_ids,
        vec![keeper],
        "save must prune the dead stack member: {:?}",
        document.track_stacks[0].member_track_ids
    );
    assert_eq!(document.track_stack_base_volumes.len(), 1);
    assert_eq!(document.track_stack_base_volumes[0].track_id, keeper);
    document
        .save_atomic(&fixture.path)
        .expect("save must succeed with the stranded stack member pruned");
    let mirror_after: Vec<crate::project_contracts::TrackStackContract> =
        serde_json::from_str(&fixture.core.track_stacks_json()).unwrap();
    assert_eq!(
        mirror_after[0].member_track_ids, both,
        "the save-time prune must not rewrite the stack mirror"
    );

    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("save plus reload must succeed");
    let reloaded = fixture.document();
    assert_eq!(reloaded.track_stacks.len(), 1);
    assert_eq!(reloaded.track_stacks[0].member_track_ids.len(), 1);
    assert!(
        reloaded
            .tracks
            .iter()
            .any(|track| track.id == reloaded.track_stacks[0].member_track_ids[0]),
        "the reloaded stack member must reference a live track"
    );
}

// Track visuals (packed color + hide) mirror the chord-follow lifecycle:
// the core mirror overlays the document tracks at save, load rebuilds it
// with native-id remapping, and legacy documents stay byte-identical.
#[test]
fn track_visuals_survive_project_round_trip_and_legacy_documents_stay_default() {
    let fixture = CoreProjectLoadFixture::new("track-visual-roundtrip");
    let colored = fixture.core.add_audio_track();
    let hidden_only = fixture.core.add_midi_track();
    let plain = fixture.core.add_audio_track();
    assert_ne!(colored, 0);
    assert_ne!(hidden_only, 0);
    assert_ne!(plain, 0);
    assert!(fixture.core.set_track_name(colored, "Visual Colored"));
    assert!(fixture.core.set_track_name(hidden_only, "Visual Hidden"));
    assert!(fixture.core.set_track_name(plain, "Visual Plain"));
    assert!(fixture.core.set_track_color(colored, 0x33_66_CC));
    assert!(fixture.core.set_track_hidden(colored, true));
    assert!(fixture.core.set_track_hidden(hidden_only, true));
    assert_eq!(fixture.core.track_color(colored), Some(0x33_66_CC));
    assert!(fixture.core.track_hidden(colored));
    assert_eq!(fixture.core.track_color(hidden_only), None);
    assert!(fixture.core.track_hidden(hidden_only));
    assert_eq!(fixture.core.track_color(plain), None);
    assert!(!fixture.core.track_hidden(plain));

    // The saved document carries the attributes on the tracks only.
    let mut document = fixture.document();
    let saved_colored = document
        .tracks
        .iter()
        .find(|track| track.id == colored)
        .expect("the colored track must be in the document");
    assert_eq!(saved_colored.color, Some(0x33_66_CC));
    assert!(saved_colored.hidden);
    let saved_hidden = document
        .tracks
        .iter()
        .find(|track| track.id == hidden_only)
        .expect("the hidden track must be in the document");
    assert_eq!(saved_hidden.color, None);
    assert!(saved_hidden.hidden);
    let saved_plain = document
        .tracks
        .iter()
        .find(|track| track.id == plain)
        .expect("the plain track must be in the document");
    assert_eq!(saved_plain.color, None);
    assert!(!saved_plain.hidden);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(raw.contains("\"color\": 3368652"), "color must serialize: {raw}");
    assert!(raw.contains("\"hidden\": true"), "hide must serialize: {raw}");

    // Reload remaps native track ids; the mirror follows the remap.
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project with track visuals must hydrate");
    let reloaded_colored = fixture.track_id("Visual Colored");
    let reloaded_hidden = fixture.track_id("Visual Hidden");
    let reloaded_plain = fixture.track_id("Visual Plain");
    assert_eq!(fixture.core.track_color(reloaded_colored), Some(0x33_66_CC));
    assert!(fixture.core.track_hidden(reloaded_colored));
    assert_eq!(fixture.core.track_color(reloaded_hidden), None);
    assert!(fixture.core.track_hidden(reloaded_hidden));
    assert_eq!(fixture.core.track_color(reloaded_plain), None);
    assert!(!fixture.core.track_hidden(reloaded_plain));
    let mirror: Vec<crate::project_contracts::TrackVisualContract> =
        serde_json::from_str(&fixture.core.track_visuals_json()).unwrap();
    assert_eq!(mirror.len(), 2, "exactly the two non-default tracks: {mirror:?}");
    assert!(mirror.iter().any(|row| row.track_id == reloaded_colored
        && row.color == Some(0x33_66_CC)
        && row.hidden));
    assert!(mirror.iter().any(|row| row.track_id == reloaded_hidden
        && row.color.is_none()
        && row.hidden));

    // Legacy document: no color/hidden keys in the layout, fields load
    // as defaults and reserialize without the keys (byte-stable).
    let legacy = crate::project::ProjectDocument::from_layout_json(
        "Legacy",
        120.0,
        48_000.0,
        r#"[{"id":1,"name":"Keys","type":"Midi","volume":1.0,"pan":0.0,"regions":[]}]"#,
    )
    .expect("legacy layout must load");
    assert_eq!(legacy.tracks[0].color, None);
    assert!(!legacy.tracks[0].hidden);
    let reserialized = serde_json::to_string(&legacy).unwrap();
    let value: serde_json::Value = serde_json::from_str(&reserialized).unwrap();
    let track = value["tracks"][0].as_object().expect("track object");
    assert!(!track.contains_key("color"), "legacy track must stay key-free: {track:?}");
    assert!(!track.contains_key("hidden"), "legacy track must stay key-free: {track:?}");
    assert!(!reserialized.contains("\"hidden\""), "legacy document must stay byte-stable");
    document = legacy;
    document.save_atomic(&fixture.path).unwrap();
    let first = std::fs::read(&fixture.path).unwrap();
    let loaded = crate::project::ProjectDocument::load(&fixture.path).unwrap();
    assert_eq!(loaded.tracks[0].color, None);
    assert!(!loaded.tracks[0].hidden);
    let second_path = fixture
        .directory
        .join("resaved-legacy-visual.hirari")
        .to_string_lossy()
        .into_owned();
    loaded.save_atomic(&second_path).unwrap();
    assert_eq!(std::fs::read(&second_path).unwrap(), first);
}

#[test]
fn track_visual_setters_reject_invalid_color_and_unknown_track() {
    let fixture = CoreProjectLoadFixture::new("track-visual-invalid");
    let audio = fixture.core.add_audio_track();
    assert_ne!(audio, 0);

    // Packed 0x00RRGGBB only: the top byte must be zero.
    assert!(!fixture.core.set_track_color(audio, 0x1_000000));
    let rejected: serde_json::Value =
        serde_json::from_str(&fixture.core.set_track_color_diagnostic_json(audio, 0x1_000000))
            .unwrap();
    assert_eq!(rejected["ok"], false);
    assert_eq!(rejected["code"], "invalid_track_color");
    assert_eq!(fixture.core.track_color(audio), None);
    assert_eq!(fixture.core.track_visuals_json(), "[]");

    // The boundary itself is accepted.
    assert!(fixture.core.set_track_color(audio, 0xFF_FFFF));
    assert_eq!(fixture.core.track_color(audio), Some(0xFF_FFFF));

    // Unknown and zero tracks are refused by both setters.
    assert!(!fixture.core.set_track_color(999_999, 0x112233));
    assert!(!fixture.core.set_track_hidden(999_999, true));
    assert!(!fixture.core.set_track_color(0, 0x112233));
    assert!(!fixture.core.set_track_hidden(0, true));
    let unknown: serde_json::Value =
        serde_json::from_str(&fixture.core.set_track_hidden_diagnostic_json(999_999, true))
            .unwrap();
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["code"], "track_not_found");
    let invalid_id: serde_json::Value =
        serde_json::from_str(&fixture.core.set_track_color_diagnostic_json(0, 0x112233)).unwrap();
    assert_eq!(invalid_id["code"], "invalid_track_id");

    // Unhiding a colored track keeps its color row; unhiding a
    // colorless track drops the row entirely.
    assert!(fixture.core.set_track_hidden(audio, true));
    assert!(fixture.core.set_track_hidden(audio, false));
    assert_eq!(fixture.core.track_color(audio), Some(0xFF_FFFF));
    assert!(!fixture.core.track_hidden(audio));
    let midi = fixture.core.add_midi_track();
    assert_ne!(midi, 0);
    assert!(fixture.core.set_track_hidden(midi, true));
    assert!(fixture.core.set_track_hidden(midi, false));
    let mirror: Vec<serde_json::Value> =
        serde_json::from_str(&fixture.core.track_visuals_json()).unwrap();
    assert!(
        mirror.iter().all(|row| row["track_id"].as_u64() != Some(u64::from(midi))),
        "a cleared colorless row must be dropped: {mirror:?}"
    );

    // The document validator is fail-closed at the same bound.
    let mut document = fixture.document();
    document.tracks[0].color = Some(0x1_000000);
    let error = document
        .save_atomic(&fixture.path)
        .expect_err("an out-of-range track color must be refused");
    assert!(
        error.to_string().contains("color"),
        "the refusal must name the color: {error}"
    );
    assert!(!std::path::Path::new(&fixture.path).exists());
}

#[test]
fn track_visuals_follow_track_lifetime() {
    let fixture = CoreProjectLoadFixture::new("track-visual-lifetime");
    let removed = fixture.core.add_audio_track();
    let kept = fixture.core.add_midi_track();
    assert_ne!(removed, 0);
    assert_ne!(kept, 0);
    assert!(fixture.core.set_track_color(removed, 0xAA_BB_CC));
    assert!(fixture.core.set_track_hidden(removed, true));
    assert!(fixture.core.set_track_color(kept, 0x11_2233));

    assert!(fixture.core.remove_track(removed));
    let mirror: Vec<crate::project_contracts::TrackVisualContract> =
        serde_json::from_str(&fixture.core.track_visuals_json()).unwrap();
    assert_eq!(mirror.len(), 1, "removal must purge the mirror row: {mirror:?}");
    assert_eq!(mirror[0].track_id, kept);
    assert_eq!(mirror[0].color, Some(0x11_2233));

    // Saving after the removal stays valid and carries no stale row.
    let document = fixture.document();
    assert!(document.tracks.iter().all(|track| track.id != removed));
    assert!(document
        .tracks
        .iter()
        .all(|track| track.color.is_none_or(|color| color <= 0xFF_FFFF)));
    document.save_atomic(&fixture.path).unwrap();
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("a project saved after removal must hydrate");
    // Native ids are remapped on load (the kept track may reuse the
    // removed track's old id), so address the survivor through the
    // reloaded document instead of the stale pre-remap id.
    let reloaded = fixture.document();
    assert_eq!(reloaded.tracks.len(), 1);
    let survivor = reloaded.tracks[0].id;
    assert_eq!(fixture.core.track_color(survivor), Some(0x11_2233));
    assert!(!fixture.core.track_hidden(survivor));
    let mirror: Vec<crate::project_contracts::TrackVisualContract> =
        serde_json::from_str(&fixture.core.track_visuals_json()).unwrap();
    assert_eq!(mirror.len(), 1);
    assert_eq!(mirror[0].track_id, survivor);

    // new_project clears the mirror.
    assert!(fixture.core.set_track_hidden(survivor, true));
    fixture.core.new_project();
    assert_eq!(fixture.core.track_visuals_json(), "[]");
    assert_eq!(fixture.core.track_color(survivor), None);
    assert!(!fixture.core.track_hidden(survivor));
}

// Input-monitor tri-state (Auto/In/Off): the engine runtime is the
// live truth, the core mirror + document track field persist it. Non-
// Auto modes serialize on the track; legacy documents stay key-free.
#[test]
fn input_monitor_modes_survive_project_round_trip_and_legacy_documents_stay_default() {
    let fixture = CoreProjectLoadFixture::new("input-monitor-roundtrip");
    let off_track = fixture.core.add_audio_track();
    let in_track = fixture.core.add_audio_track();
    let auto_track = fixture.core.add_midi_track();
    assert_ne!(off_track, 0);
    assert_ne!(in_track, 0);
    assert_ne!(auto_track, 0);
    assert!(fixture.core.set_track_name(off_track, "Monitor Off"));
    assert!(fixture.core.set_track_name(in_track, "Monitor In"));
    assert!(fixture.core.set_track_name(auto_track, "Monitor Auto"));

    // Fresh tracks read Auto from the engine, never a guessed default.
    assert_eq!(fixture.core.track_input_monitor_mode(off_track), Some(0));

    // Diagnostic twin accepts Off and reports the stored mode back.
    let accepted: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_input_monitor_mode_diagnostic_json(off_track, 2, 0, 1),
    )
    .unwrap();
    assert_eq!(accepted["ok"], true, "diagnostic must accept: {accepted}");
    assert_eq!(accepted["input_monitor_mode"], 2);
    let read_back: serde_json::Value =
        serde_json::from_str(&fixture.core.track_input_monitor_mode_diagnostic_json(off_track))
            .unwrap();
    assert_eq!(read_back["ok"], true);
    assert_eq!(read_back["input_monitor_mode"], 2);

    assert!(fixture.core.set_track_input_monitor_mode_channels(in_track, 1, 0, 1));
    assert_eq!(fixture.core.track_input_monitor_mode(off_track), Some(2));
    assert_eq!(fixture.core.track_input_monitor_mode(in_track), Some(1));
    assert_eq!(fixture.core.track_input_monitor_mode(auto_track), Some(0));

    // Invalid mode / unknown track are refused by setter and diagnostic.
    assert!(!fixture.core.set_track_input_monitor_mode_channels(in_track, 3, 0, 1));
    assert_eq!(fixture.core.track_input_monitor_mode(in_track), Some(1));
    let invalid_mode: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_input_monitor_mode_diagnostic_json(in_track, 3, 0, 1),
    )
    .unwrap();
    assert_eq!(invalid_mode["ok"], false);
    assert_eq!(invalid_mode["code"], "invalid_input_monitor_mode");
    assert!(!fixture.core.set_track_input_monitor_mode_channels(999_999, 1, 0, 1));
    let unknown: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_input_monitor_mode_diagnostic_json(999_999, 1, 0, 1),
    )
    .unwrap();
    assert_eq!(unknown["code"], "track_not_found");
    assert_eq!(fixture.core.track_input_monitor_mode(999_999), None);

    // The saved document carries the modes on exactly the non-Auto tracks.
    let document = fixture.document();
    let saved_off = document
        .tracks
        .iter()
        .find(|track| track.id == off_track)
        .expect("the Off track must be in the document");
    assert_eq!(saved_off.input_monitor_mode, 2);
    let saved_in = document
        .tracks
        .iter()
        .find(|track| track.id == in_track)
        .expect("the In track must be in the document");
    assert_eq!(saved_in.input_monitor_mode, 1);
    let saved_auto = document
        .tracks
        .iter()
        .find(|track| track.id == auto_track)
        .expect("the Auto track must be in the document");
    assert_eq!(saved_auto.input_monitor_mode, 0);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(
        raw.contains("\"input_monitor_mode\": 2"),
        "Off mode must serialize: {raw}"
    );

    // Reload remaps native ids; mirror and engine both follow the remap.
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project with monitor modes must hydrate");
    let reloaded_off = fixture.track_id("Monitor Off");
    let reloaded_in = fixture.track_id("Monitor In");
    let reloaded_auto = fixture.track_id("Monitor Auto");
    assert_eq!(fixture.core.track_input_monitor_mode(reloaded_off), Some(2));
    assert_eq!(fixture.core.track_input_monitor_mode(reloaded_in), Some(1));
    assert_eq!(fixture.core.track_input_monitor_mode(reloaded_auto), Some(0));
    let mirror: Vec<crate::project_contracts::TrackInputMonitorContract> =
        serde_json::from_str(&fixture.core.input_monitor_modes_json()).unwrap();
    assert_eq!(mirror.len(), 2, "exactly the two non-Auto tracks: {mirror:?}");
    assert!(mirror
        .iter()
        .any(|row| row.track_id == reloaded_off && row.input_monitor_mode == 2));
    assert!(mirror
        .iter()
        .any(|row| row.track_id == reloaded_in && row.input_monitor_mode == 1));

    // Removal purges the mirror row; new_project clears the table.
    assert!(fixture.core.remove_track(reloaded_off));
    let mirror: Vec<crate::project_contracts::TrackInputMonitorContract> =
        serde_json::from_str(&fixture.core.input_monitor_modes_json()).unwrap();
    assert_eq!(mirror.len(), 1, "removal must purge the mirror row: {mirror:?}");
    assert_eq!(mirror[0].track_id, reloaded_in);
    fixture.core.new_project();
    assert_eq!(fixture.core.input_monitor_modes_json(), "[]");

    // Legacy document: no mode key, loads as Auto, resaves key-free.
    let legacy = crate::project::ProjectDocument::from_layout_json(
        "Legacy",
        120.0,
        48_000.0,
        r#"[{"id":1,"name":"Keys","type":"Midi","volume":1.0,"pan":0.0,"regions":[]}]"#,
    )
    .expect("legacy layout must load");
    assert_eq!(legacy.tracks[0].input_monitor_mode, 0);
    let reserialized = serde_json::to_string(&legacy).unwrap();
    assert!(
        !reserialized.contains("input_monitor_mode"),
        "legacy document must stay byte-stable: {reserialized}"
    );

    // The document validator refuses an out-of-range mode fail-closed.
    let mut invalid = legacy.clone();
    invalid.tracks[0].input_monitor_mode = 3;
    let error = invalid
        .save_atomic(&fixture.path)
        .expect_err("an out-of-range monitor mode must be refused");
    assert!(
        error.to_string().contains("input monitor"),
        "the refusal must name the mode: {error}"
    );
}

// Track deactivation (round-14 P3): the engine runtime is the live
// truth, the core mirror + document track field persist it. Deactivated
// tracks serialize on the track; legacy documents stay key-free.
#[test]
fn track_deactivation_survives_project_round_trip_and_legacy_documents_stay_default() {
    let fixture = CoreProjectLoadFixture::new("track-deactivate-roundtrip");
    let off_track = fixture.core.add_audio_track();
    let live_track = fixture.core.add_midi_track();
    assert_ne!(off_track, 0);
    assert_ne!(live_track, 0);
    assert!(fixture.core.set_track_name(off_track, "Deactivated"));
    assert!(fixture.core.set_track_name(live_track, "Live"));

    // Fresh tracks read active from the engine, never a guessed default.
    assert_eq!(fixture.core.track_deactivated(off_track), Some(false));
    assert_eq!(fixture.core.track_deactivated(live_track), Some(false));

    // Diagnostic twin accepts deactivation and reports the flag back.
    let accepted: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_deactivated_diagnostic_json(off_track, true),
    )
    .unwrap();
    assert_eq!(accepted["ok"], true, "diagnostic must accept: {accepted}");
    assert_eq!(accepted["deactivated"], true);
    let read_back: serde_json::Value =
        serde_json::from_str(&fixture.core.track_deactivated_diagnostic_json(off_track)).unwrap();
    assert_eq!(read_back["ok"], true);
    assert_eq!(read_back["deactivated"], true);

    // The bool facade reads/writes the same engine flag; the mirror
    // follows every bridge write path.
    assert!(fixture.core.set_track_deactivated(live_track, true));
    assert!(fixture.core.set_track_deactivated(live_track, false));
    assert_eq!(fixture.core.track_deactivated(off_track), Some(true));
    assert_eq!(fixture.core.track_deactivated(live_track), Some(false));
    let mirror: Vec<crate::project_contracts::TrackDeactivatedContract> =
        serde_json::from_str(&fixture.core.deactivated_tracks_json()).unwrap();
    assert_eq!(mirror.len(), 1, "exactly the deactivated track: {mirror:?}");
    assert!(mirror
        .iter()
        .any(|row| row.track_id == off_track && row.deactivated));

    // Unknown tracks are refused by the facade, the diagnostic setter
    // and the diagnostic getter.
    assert!(!fixture.core.set_track_deactivated(999_999, true));
    let unknown: serde_json::Value = serde_json::from_str(
        &fixture
            .core
            .set_track_deactivated_diagnostic_json(999_999, true),
    )
    .unwrap();
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["code"], "track_not_found");
    assert_eq!(fixture.core.track_deactivated(999_999), None);
    let unknown_read: serde_json::Value =
        serde_json::from_str(&fixture.core.track_deactivated_diagnostic_json(999_999)).unwrap();
    assert_eq!(unknown_read["code"], "track_not_found");

    // The saved document carries the flag on exactly the deactivated track.
    let document = fixture.document();
    let saved_off = document
        .tracks
        .iter()
        .find(|track| track.id == off_track)
        .expect("the deactivated track must be in the document");
    assert!(saved_off.deactivated);
    let saved_live = document
        .tracks
        .iter()
        .find(|track| track.id == live_track)
        .expect("the live track must be in the document");
    assert!(!saved_live.deactivated);
    document.save_atomic(&fixture.path).unwrap();
    let raw = String::from_utf8(std::fs::read(&fixture.path).unwrap()).unwrap();
    assert!(
        raw.contains("\"deactivated\": true"),
        "deactivation must serialize: {raw}"
    );

    // Reload remaps native ids; mirror and engine both follow the remap.
    fixture
        .core
        .load_project_v2(&fixture.path)
        .expect("project with deactivation must hydrate");
    let reloaded_off = fixture.track_id("Deactivated");
    let reloaded_live = fixture.track_id("Live");
    assert_eq!(fixture.core.track_deactivated(reloaded_off), Some(true));
    assert_eq!(fixture.core.track_deactivated(reloaded_live), Some(false));
    let mirror: Vec<crate::project_contracts::TrackDeactivatedContract> =
        serde_json::from_str(&fixture.core.deactivated_tracks_json()).unwrap();
    assert_eq!(mirror.len(), 1, "exactly the deactivated track: {mirror:?}");
    assert!(mirror
        .iter()
        .any(|row| row.track_id == reloaded_off && row.deactivated));

    // Reactivation writes through the engine and clears the mirror row.
    assert!(fixture.core.set_track_deactivated(reloaded_off, false));
    assert_eq!(fixture.core.track_deactivated(reloaded_off), Some(false));
    assert_eq!(fixture.core.deactivated_tracks_json(), "[]");
    assert!(fixture.core.set_track_deactivated(reloaded_off, true));

    // Removal purges the mirror row; new_project clears the table.
    assert!(fixture.core.remove_track(reloaded_off));
    assert_eq!(fixture.core.deactivated_tracks_json(), "[]");
    assert!(fixture.core.set_track_deactivated(reloaded_live, true));
    fixture.core.new_project();
    assert_eq!(fixture.core.deactivated_tracks_json(), "[]");

    // Legacy document: no deactivated key, loads as active, resaves
    // key-free (byte-identical for this field).
    let legacy = crate::project::ProjectDocument::from_layout_json(
        "Legacy",
        120.0,
        48_000.0,
        r#"[{"id":1,"name":"Keys","type":"Midi","volume":1.0,"pan":0.0,"regions":[]}]"#,
    )
    .expect("legacy layout must load");
    assert!(!legacy.tracks[0].deactivated);
    let reserialized = serde_json::to_string(&legacy).unwrap();
    assert!(
        !reserialized.contains("deactivated"),
        "legacy document must stay byte-stable: {reserialized}"
    );
}

// --- Missing / changed plugin placeholders (round-14 P1-1) ---

struct MissingSlotSpec {
    path: String,
    plugin_id: String,
    binary_hash: String,
    vendor: Option<String>,
    plugin_version: String,
    state_blob: Vec<u8>,
    gui_state: Vec<u8>,
    editor_open: bool,
    parameter_values: Vec<f32>,
    bypassed: bool,
}

fn plugin_format_for_test_path(path: &str) -> crate::project_contracts::PluginFormat {
    use crate::project_contracts::PluginFormat;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".clap") {
        PluginFormat::Clap
    } else if lower.ends_with(".vst3") {
        PluginFormat::Vst3
    } else if lower.ends_with(".component") {
        PluginFormat::AudioUnit
    } else {
        PluginFormat::BuiltIn
    }
}

fn document_with_sandbox_slots(
    fixture: &CoreProjectLoadFixture,
    audio: u32,
    slots: Vec<MissingSlotSpec>,
) -> crate::project::ProjectDocument {
    let mut document = fixture.document();
    let schema = crate::project::PLUGIN_STATE_SCHEMA_VERSION;
    let track = document
        .tracks
        .iter_mut()
        .find(|track| track.id == audio)
        .expect("the audio track must be in the document");
    track.plugin_types = vec![u32::MAX; slots.len()];
    track.plugin_bypasses = slots.iter().map(|slot| slot.bypassed).collect();
    track.plugin_parameter_values = slots
        .iter()
        .map(|slot| slot.parameter_values.clone())
        .collect();
    track.plugin_states = vec![Vec::new(); slots.len()];
    track.plugin_gui_states = slots.iter().map(|slot| slot.gui_state.clone()).collect();
    track.plugin_state_versions = vec![schema; slots.len()];
    track.sandbox_plugin_paths = slots.iter().map(|slot| slot.path.clone()).collect();
    track.sandbox_plugin_states = slots.iter().map(|slot| slot.state_blob.clone()).collect();
    track.sandbox_plugin_state_versions = vec![schema; slots.len()];
    document
        .plugin_instances
        .retain(|instance| instance.track_id != audio);
    for (slot_index, spec) in slots.into_iter().enumerate() {
        document.plugin_instances.push(crate::project_contracts::PluginInstanceContract {
            instance_id: format!("track:{audio}:slot:{slot_index}"),
            track_id: audio,
            slot_index: slot_index as u32,
            format: plugin_format_for_test_path(&spec.path),
            bundle_path: spec.path,
            plugin_id: spec.plugin_id,
            bus_layout: Vec::new(),
            output_buses: Vec::new(),
            component_ids: Vec::new(),
            input_channels: 0,
            output_channels: 2,
            sidechain_channels: 0,
            parameter_ids: Vec::new(),
            parameter_values: spec.parameter_values,
            latency_samples: 0,
            state_blob: spec.state_blob,
            gui_state: spec.gui_state,
            editor_open: spec.editor_open,
            bypassed: spec.bypassed,
            offline: false,
            quarantined: false,
            binary_hash: spec.binary_hash,
            capability: "sandbox".to_owned(),
            vendor: spec.vendor.clone(),
            plugin_version: spec.plugin_version.clone(),
            architecture: std::env::consts::ARCH.to_owned(),
            state_schema_version: schema,
            state_generation: 0,
            kind: None,
        });
    }
    document
}

fn copy_plugin_fixture(source: &std::path::Path, destination: &std::path::Path) {
    if source.is_dir() {
        std::fs::create_dir_all(destination).unwrap();
        for entry in std::fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            copy_plugin_fixture(&entry.path(), &destination.join(entry.file_name()));
        }
    } else {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::copy(source, destination).unwrap();
    }
}

struct PluginPathsGuard(Option<std::ffi::OsString>);

impl PluginPathsGuard {
    fn set(value: &str) -> Self {
        let previous = std::env::var_os("HIRARI_PLUGIN_PATHS");
        std::env::set_var("HIRARI_PLUGIN_PATHS", value);
        Self(previous)
    }
}

impl Drop for PluginPathsGuard {
    fn drop(&mut self) {
        match &self.0 {
            Some(previous) => std::env::set_var("HIRARI_PLUGIN_PATHS", previous),
            None => std::env::remove_var("HIRARI_PLUGIN_PATHS"),
        }
    }
}

fn missing_plugins(fixture: &CoreProjectLoadFixture) -> serde_json::Value {
    serde_json::from_str(&fixture.core.missing_plugins_json()).expect("missing diagnostic is JSON")
}

fn changed_plugins(fixture: &CoreProjectLoadFixture) -> serde_json::Value {
    serde_json::from_str(&fixture.core.changed_plugins_json()).expect("changed diagnostic is JSON")
}

fn sandbox_fixture_env() -> Option<std::path::PathBuf> {
    let path = std::env::var_os("HIRARI_CLAP_FIXTURE")
        .or_else(|| std::env::var_os("HIRARI_VST3_FIXTURE"))?;
    let path = std::path::PathBuf::from(path);
    path.exists().then_some(path)
}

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
