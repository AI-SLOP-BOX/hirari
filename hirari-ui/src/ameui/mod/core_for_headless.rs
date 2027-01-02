

// Session autosave cadence (round-15 P3-12) is the persisted
// `autosave_interval_secs` preference (`ui_shared::preferences`,
// default 300s, 0 = off), mirrored into `autosave_interval_secs` state
// at startup and read by `poll_autosave`. The autosave is atomic
// (`save_project` writes through the same transactional path as a
// manual save) and cheap compared to playback, so the poll can afford
// it on the UI thread.

// Tests must never race the machine's physical audio device; the bridge
// honors cfg!(test) the same way for its own unit tests.
#[cfg(test)]
fn core_for_headless() -> Option<Rc<HirariCore>> {
    hirari_core_bridge::HirariCore::new_offline()
        .ok()
        .map(Rc::new)
}

/// Build the app on the event-loop (main) thread, where the engine must live.
/// In unit test builds this never opens a physical audio device.
pub fn create_app(
    context: &StateContext,
    recovery_notice: Option<std::path::PathBuf>,
    crash_notice: Option<std::path::PathBuf>,
) -> HirariAmeApp {
    let (recovery_sender, recovery_results) = std::sync::mpsc::channel();
    let preview_screen = std::env::var("HIRARI_PREVIEW_SCREEN").unwrap_or_default();
    let preview_screen = match preview_screen.as_str() {
        "ARRANGE" | "MIXER" | "MIDI" | "AUDIO" | "PLUGINS" | "MASTER" | "PROJECT" => preview_screen,
        _ => "ARRANGE".to_owned(),
    };
    #[cfg(test)]
    let (core, status) = match core_for_headless() {
        Some(core) => (Some(core), String::from("ENGINE READY")),
        None => (None, String::from("ENGINE INIT FAILED")),
    };
    #[cfg(not(test))]
    let (core, status) = match HirariCore::new() {
        Ok(core) => (Some(Rc::new(core)), String::from("ENGINE READY")),
        Err(error) => {
            log::error!("native engine init failed: {error}");
            (None, format!("ENGINE INIT FAILED: {error}"))
        }
    };
    // Durable audio preferences apply once, right after the engine exists and
    // before the first poll: the stored device UID is matched against the
    // live catalog (runtime IDs are not stable), and rate/buffer preferences
    // fall back to `apply_audio_config` when the device is absent.
    let applied_settings_status = core.as_ref().and_then(|core| {
        let stored = crate::settings::load_audio()?;
        let catalog = core.list_audio_devices_json();
        let devices = parse_audio_devices(&catalog);
        let target = devices
            .iter()
            .find(|device| device.uid == stored.device_uid)
            .cloned();
        let applied = match &target {
            Some(device) => {
                core.select_audio_device(device.id, stored.sample_rate, stored.buffer_size)
            }
            None => core.apply_audio_config(stored.sample_rate, stored.buffer_size),
        };
        if applied {
            if stored.low_latency_mode {
                core.set_low_latency_mode(true);
            }
            let index = target
                .as_ref()
                .and_then(|device| devices.iter().position(|entry| entry.id == device.id))
                .unwrap_or(0) as u32;
            Some((stored, index))
        } else {
            log::warn!("stored audio settings were rejected by the engine; defaults stay active");
            None
        }
    });
    // Stored external-sync settings restore the same way: any
    // stored block — enabled or disabled — configures the engine
    // once, right after the audio preferences and before the first
    // poll mirrors it into the AUDIO card. A disabled block still
    // routes through `configure_external_sync_from_settings_json`:
    // the per-core sync adopts the stored protocol/source with
    // `enabled: false` (and the host follower resets), so the
    // poll-mirrored cycler paint shows the stored choices instead
    // of the engine defaults — otherwise the first press would
    // overwrite the stored protocol/source with painted defaults.
    // Only an absent (or corrupt, already warned about in
    // `settings`) block configures nothing, leaving the legacy
    // auto-detect fallback as the absent-settings behavior.
    if let Some(core) = &core {
        if let Some(stored) = crate::settings::load_external_sync() {
            match stored.to_json() {
                Ok(json) => {
                    let response = core.configure_external_sync_from_settings_json(&json);
                    let accepted: serde_json::Value =
                        serde_json::from_str(&response).unwrap_or_default();
                    if !accepted["ok"].as_bool().unwrap_or(false) {
                        log::warn!(
                            "stored external sync settings were rejected by the engine; defaults stay active"
                        );
                    }
                }
                Err(error) => {
                    log::warn!(
                        "stored external sync settings invalid ({error}); defaults stay active"
                    );
                }
            }
        }
    }
    // Round-15 P3-12 persisted mirrors: the engine already read the
    // undo depth from the same file at creation; the autosave due
    // instant starts one interval out (immediately past-due when off,
    // where the poll's interval gate keeps it inert until re-enabled).
    let initial_autosave_interval_secs =
        crate::ui_shared::preferences::load_autosave_interval_secs();
    let initial_undo_max_depth = crate::ui_shared::preferences::load_undo_max_depth();
    let initial_synth_patch =
        crate::ameui::cards::synth_card::synth_patch_from_core(core.as_deref());
    let app = HirariAmeApp {
        core,
        plots: PlotFrameStore::default(),
        playing: context.state(false),
        transport_commands: Rc::new(RefCell::new(Vec::new())),
        recording_routes: None,
        recording_inputs: context.state(Vec::new()),
        recording_active: context.state(false),
        recording_processing: context.state(false),
        pending_recording: None,
        transport_feedback: context.state(None),
        poll_mirror_errors: RefCell::new(HashMap::new()),
        transport_time_mode: context.state(0u32),
        loop_enabled: context.state(false),
        arranger_sections: context.state(Vec::<ArrangeSection>::new()),
        cycle_start_beats: context.state(0.0f32),
        cycle_end_beats: context.state(0.0f32),
        metronome_enabled: context.state(false),
        precount_bars: context.state(1u32),
        input_quantize_midi: context.state(false),
        tempo: context.state(120.0f32),
        playhead_beats: context.state(0.0f64),
        device_sample_rate: context.state(0.0),
        sample_rate: context.state(
            applied_settings_status
                .as_ref()
                .map(|(settings, _)| f64::from(settings.sample_rate))
                .unwrap_or(0.0),
        ),
        audio_buffer: context.state(
            applied_settings_status
                .as_ref()
                .map(|(settings, _)| settings.buffer_size)
                .unwrap_or(256),
        ),
        low_latency_mode: context.state(
            applied_settings_status
                .as_ref()
                .is_some_and(|(settings, _)| settings.low_latency_mode),
        ),
        ext_sync_protocol: context.state(0),
        ext_sync_source: context.state(0),
        ext_sync_enabled: context.state(false),
        ext_sync_readout: context.state("EXTERNAL SYNC OFF".to_owned()),
        ext_sync_midi_endpoints: context.state(Vec::new()),
        ext_sync_endpoints_filled: context.state(false),
        audio_ready: context.state(false),
        io_latency_ms: context.state(0.0f32),
        device_count: context.state(0u32),
        audio_devices: context.state(Vec::<AudioDevice>::new()),
        device_index: context.state(
            applied_settings_status
                .as_ref()
                .map(|(_, index)| *index)
                .unwrap_or(0),
        ),
        master_peak: context.state(0.0f32),
        mixer_peaks: context.state(Vec::new()),
        mixer_peak_holds: context.state(Vec::new()),
        mixer_peak_hold_ages: context.state(Vec::new()),
        master_peak_holds: context.state(Vec::new()),
        master_peak_hold_ages: context.state(Vec::new()),
        vca_groups: context.state(Vec::<(u32, f32, Vec<u32>)>::new()),
        show_vca: context.state(false),
        mixer_snapshots: context.state(Vec::<(String, String)>::new()),
        mixer_snapshot_recall_index: context.state(Option::<u32>::None),
        show_snapshots: context.state(false),
        show_native_mixer_controls: context.state(false),
        master_gain: context.state(1.0f32),
        show_genesis: context.state(true),
        exit_requested: context.state(false),
        tracks: context.state(Vec::<ArrangeTrack>::new()),
        markers: context.state(Vec::<ArrangeMarker>::new()),
        repeat_sections: context.state(Vec::<ArrangeRepeatSection>::new()),
        drum_lane_names: context.state(Vec::<ArrangeDrumLaneName>::new()),
        measure_starts: context.state(Vec::<MeasureStart>::new()),
        timeline_end_beats: context.state(128.0f32),
        arrange_zoom: context.state(1.0f32),
        arrange_scroll_beats: context.state(0.0f32),
        arrange_grid_visible: context.state(true),
        arrange_tool: context.state(0u32),
        sync_link_source: context.state(None),
        arrange_snap_division: context.state(16.0f32),
        arrange_locked: context.state(false),
        auto_mode: context.state(false),
        auto_lane: context.state(0u32),
        auto_record_mode: context.state(0u32),
        auto_point: context.state(None),
        auto_points: context.state(Vec::new()),
        auto_track: context.state(0u32),
        auto_clipboard: context.state(Vec::new()),
        auto_clipboard_origin: context.state(0.0f32),
        export_format: context.state(0u32),
        export_auto_separate: context.state(false),
        export_tail_index: context.state(2u32),
        stem_export_active: context.state(false),
        render_caption: context.state(String::new()),
        export_queue_count: context.state(0),
        export_queue_readout: context.state("QUEUE · 0 JOBS".to_owned()),
        pending_export_queue: new_dialog_slot(),
        stack_selected_id: context.state(0u32),
        stack_gain: context.state(1.0f32),
        stack_collapsed: context.state(false),
        stack_muted: context.state(false),
        stack_solo: context.state(false),
        stack_name: context.state(String::new()),
        flex_sync_group_text: context.state("0".to_owned()),
        flex_quantize_strength: context.state(1.0f32),
        flex_quantize_grid: context.state(2u32),
        flex_quantize_swing: context.state(0.0f32),
        comping_takes: context.state(Vec::new()),
        comp_crossfade: context.state(0.01f32),
        show_midi: context.state(false),
        midi_monitor_filter: context.state(0),
        midi_monitor_rows: context.state(8),
        midi_armed_macro: context.state(0u32),
        midi_status: context.state("MIDI INPUT OFF".to_owned()),
        show_mpe: context.state(false),
        mpe_status: context.state("MPE READY".to_owned()),
        show_note_expr: context.state(false),
        note_expr_status: context.state("NOTE EXPRESSION READY".to_owned()),
        show_spotlight: context.state(false),
        spotlight_query: context.state(String::new()),
        spotlight_recent: context.state(Vec::new()),
        spotlight_pending: context.state(Vec::new()),
        spotlight_generation: context.state(0u32),
        screen_fade: context.state(1.0f32),
        screen_fade_from: context.state("ARRANGE".to_owned()),
        workspace_screen: context.state(preview_screen.clone()),
        viewport_height: context.state(800u32),
        viewport_width: context.state(1440u32),
        arrange_canvas_width: context.state(0u32),
        arrange_header_width: context.state(0u32),
        monitor_mode: context.state((0u32, 0u32)),
        focus_mode: context.state(crate::ui_shared::preferences::load_focus_mode()),
        mixer_show_hidden: context.state(crate::ui_shared::preferences::load_mixer_show_hidden()),
        mixer_scroll_offset: context.state(0.0f64),
        mixer_strip_width_percent: context
            .state(crate::ui_shared::preferences::load_mixer_strip_width_percent()),
        mixer_linked_tracks: context.state(Vec::new()),
        mixer_linked_generation: Cell::new(0),
        vertical_rail: context.state(false),
        compact_layout: context.state(false),
        narrow_layout: context.state(false),
        openutau_scoop: context.state(0.35f32),
        openutau_vibrato: context.state(0.45f32),
        openutau_dynamics: context.state(0.60f32),
        openutau_consonants: context.state(0.50f32),
        show_notation: context.state(false),
        show_chords: context.state(false),
        show_control_room: context.state(false),
        control_room_speakers: context.state(Vec::new()),
        control_room_speaker_index: context.state(0u32),
        control_room_speaker_gains: context.state(Vec::new()),
        control_room_dim: context.state(false),
        control_room_dim_db: context.state(-20.0f32),
        talkback_enabled: context.state(false),
        talkback_gain: context.state(1.0f32),
        test_tone_enabled: context.state(false),
        control_room_cues: context.state(Vec::new()),
        control_room_active_cue: context.state(None),
        show_step_seq: context.state(false),
        key_signature_events: context.state(Vec::new()),
        step_seq_patterns: context.state(Vec::new()),
        step_page: context.state(1u32),
        step_velocity: context.state(100.0f32),
        step_probability: context.state(100.0f32),
        step_gate: context.state(80.0f32),
        step_seq_scale: context.state(0u32),
        synth_engine: context.state(1u32),
        synth_macros: context.state([0.5f32; 8]),
        synth_preset: context.state(0u32),
        synth_patch: context.state(initial_synth_patch),
        show_diagnostics: context.state(false),
        watchdog_trips: context.state(0u32),
        moufu_address: context.state(load_moufu_address().unwrap_or_default()),
        moufu_status: context.state("MOUFU NOT CONFIGURED".to_owned()),
        moufu_entity_labels: context.state(Vec::new()),
        moufu_entity_ids: context.state(Vec::new()),
        moufu_entity_selected: context.state(0u32),
        moufu_link_labels: context.state(Vec::new()),
        moufu_link_ids: context.state(Vec::new()),
        moufu_link_selected: context.state(0u32),
        moufu_preview: context.state("No linked project state received.".to_owned()),
        moufu_remote_source: context.state(String::new()),
        // The connector is started with the same env var+settings the dock
        // app honors (HIRARI_MOUFU_ADDR, else the persisted address).
        moufu_publisher: hirari_moufu_adapter::MoufuPublisher::start_from_env().map(|publisher| {
            let address = load_moufu_address().unwrap_or_default();
            if !address.trim().is_empty() {
                let _ = publisher.set_address(Some(address.trim()));
            }
            publisher
        }),
        moufu_outbound_link_ids: std::sync::Mutex::new(std::collections::HashSet::new()),
        moufu_last_revision: std::sync::Mutex::new(None),
        moufu_remote_versions: std::sync::Mutex::new(std::collections::HashMap::new()),
        pending_video_load: new_dialog_slot(),
        video_asset: context.state(None),
        moufu_has_outbound: std::sync::atomic::AtomicBool::new(false),
        ticker_started: std::sync::atomic::AtomicBool::new(false),
        show_moufu: context.state(false),
        show_insights: context.state(false),
        workspace_layout_name: context.state(String::new()),
        audio_track_version_name: context.state(String::new()),
        tempo_event_selected: context.state(0u32),
        tempo_event_ramp: context.state(true),
        quantize_strength: context.state(0u32),
        groove_templates: context.state(Vec::new()),
        groove_selected: context.state(0u32),
        tempo_drag: None,
        tempo_graph_click: None,
        tempo_graph_bounds: None,
        tempo_taps: std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::new())),
        integrated_lufs: context.state(-120.0f32),
        true_peak_l: context.state(0.0f32),
        true_peak_r: context.state(0.0f32),
        selected_clip: context.state(None),
        selected_clips: context.state(Vec::new()),
        arrange_clip_clipboard: context.state(None),
        strip_settings_clipboard: context.state(None),
        selected_midi_onsets: Cell::new(None),
        clip_peaks: context.state(HashMap::new()),
        piano_track: context.state(0u32),
        show_sampler: context.state(false),
        sampler_status: context.state("SAMPLER READY".to_owned()),
        sampler_env_preset: context.state(0u32),
        sampler_filter_mode: context.state(0u32),
        sampler_cutoff: context.state(1.0f32),
        sampler_resonance: context.state(0.0f32),
        sampler_start: context.state(0.0f32),
        sampler_end: context.state(1.0f32),
        sampler_reverse: context.state(false),
        sampler_round_robin: context.state(false),
        sampler_velocity: context.state(100.0f32),
        sampler_velocity_split: context.state(false),
        sampler_key_split: context.state(false),
        sampler_gain: context.state(0.0f32),
        sampler_tune: context.state(0.0f32),
        show_arpeggiator: context.state(false),
        arpeggiator_status: context.state("ARPEGGIATOR READY".to_owned()),
        arp_rate_index: context.state(2u32),
        arp_pattern_index: context.state(0u32),
        arp_gate_percent: context.state(75u32),
        show_chord_pads: context.state(false),
        chord_pad_status: context.state("CHORD PADS READY".to_owned()),
        chord_pad_voicing: context.state(0u32),
        show_midi_modifiers: context.state(false),
        midi_modifier_status: context.state("MIDI MODIFIERS READY".to_owned()),
        spatial_layout: context.state("7.1.4".to_owned()),
        spatial_status: context.state("SPATIAL READY".to_owned()),
        add_track_kind: context.state(0u32),
        piano_notes: context.state(Vec::<PianoNote>::new()),
        piano_notes_clipboard: context.state(Vec::<PianoNote>::new()),
        piano_notes_clipboard_origin: context.state(0.0f32),
        drum_mode: context.state(false),
        notation_input_voice: context.state(0u8),
        chord_root: context.state(60u32),
        chord_quality: context.state(0u32),
        chord_length: context.state(4.0f32),
        chord_inversion: context.state(0u32),
        progression_preset: context.state(0u32),
        arp_pattern: context.state(0u32),
        arp_steps: context.state(8u32),
        arp_octaves: context.state(1u32),
        map_articulation_id: context.state(1u32),
        add_plugin_type: context.state(0u32),
        selected_plugin: context.state(0u32),
        ara_editor_parent: context.state(0u64),
        ara_editor_parent_published: false,
        ara_editor_content_scale_published: 0.0,
        editor_content_scale: 0.0,
        window_manager: std::cell::RefCell::new(None),
        plugin_parameter_page: context.state(None),
        plugin_parameter_query: context.state(String::new()),
        selected_note: context.state(None),
        selected_notes: context.state(Vec::new()),
        variaudio_segments: context.state(Vec::new()),
        variaudio_cursor: context.state(0),
        variaudio_all: context.state(false),
        variaudio_anchors: context.state(Vec::new()),
        variaudio_anchor_cursor: context.state(0),
        variaudio_target_pitch: context.state(69.0),
        variaudio_formant_target: context.state(0.0),
        status: context.state(status),
        waveform_image: None,
        waveform_texture: None,
        spectrum_image: None,
        spectrum_texture: None,
        show_spectrum: context.state(true),
        video_image: None,
        video_texture: None,
        video_frame: None,
        video_size: None,
        video_revision: std::sync::Mutex::new(0),
        canvas_draw_errors: HashMap::new(),
        openutau_caption: context.state(String::new()),
        openutau_source: new_dialog_slot(),
        openutau_render: new_dialog_slot(),
        pending_openutau: Rc::new(RefCell::new(None)),
        openutau_source_path: context.state(None),
        openutau_render_path: context.state(None),
        pending_musicxml: new_dialog_slot(),
        show_sends: context.state(false),
        send_source: context.state(0u32),
        send_dest: context.state(0u32),
        send_gain: context.state(0.5f32),
        send_pre: context.state(false),
        send_enabled: context.state(false),
        sidechain_source: context.state(0u32),
        sidechain_dest: context.state(0u32),
        sidechain_plugin: context.state(0u32),
        sidechain_tap: context.state(2u32),
        show_video: context.state(false),
        arrange_geometry: arrange_canvas_geometry(0.0, 0.0, 128.0, 0, 1.0, 0.0),
        mixer_gesture: None,
        mixer_active_linked: Vec::new(),
        eq_dock_drag: None,
        eq_dock_bounds: None,
        eq_dock_click: None,
        strip_eq_drag: None,
        strip_eq_click: None,
        warp_working: None,
        arranger_lane_drag: None,
        mixer_canvas_height: 0.0,
        mixer_canvas_scale_x: 1.0,
        mixer_effective_scale_percent: Cell::new(0),
        piano_geometry: piano_roll_geometry(0.0, 0.0, 128.0, &[]),
        piano_edit: None,
        piano_velocity_drag: None,
        piano_marquee: None,
        notation_marquee: None,
        arrange_marquee: None,
        piano_canvas_height: 0.0,
        auto_edit: None,
        seeking: false,
        panning: false,
        panning_crossed: false,
        pan_last_x: 0.0,
        down_x: 0.0,
        down_y: 0.0,
        down_clip: None,
        down_mode: LaneDrag::Seek,
        arrange_active_pointer_id: None,
        move_clip: None,
        move_copy: false,
        move_start_beat: 0.0,
        move_midi_onsets: None,
        move_destination: None,
        move_audio_across_tracks: false,
        move_delta_beats: 0.0,
        trim_clip: None,
        trim_edge: TrimEdge::Left,
        trim_delta_beats: 0.0,
        slip_clip: None,
        slip_down_x: 0.0,
        slip_delta_beats: 0.0,
        clip_fade_drag: None,
        clip_fade_preview: None,
        clip_gain_drag: None,
        clip_gain_preview: None,
        waveform_requests: HashMap::new(),
        failed_waveforms: HashSet::new(),
        waveform_sources: HashMap::new(),
        project_path: Rc::new(RefCell::new(None)),
        untitled_project_name: context.state("UNTITLED SESSION"),
        pending_open: new_dialog_slot(),
        pending_save: new_dialog_slot(),
        save_dialog_open: context.state(false),
        pending_score_export: new_dialog_slot(),
        score_export_dialog_open: context.state(false),
        score_export_pdf: context.state(false),
        score_export_all_pages: context.state(false),
        score_export_vector: context.state(false),
        pending_center_stem: new_dialog_slot(),
        center_stem_dialog_open: context.state(false),
        recovery_results,
        recovery_sender,
        recovery_import: RefCell::new(None),
        recovery_candidates: context.state(Vec::new()),
        recovery_target: context.state(None),
        recovery_source: context.state(None),
        recovery_busy: context.state(false),
        recovery_initial_scan: Cell::new(false),
        recovery_caption: context.state("Looking for recordings to recover…".to_owned()),
        pending_preset: Rc::new(RefCell::new(VecDeque::new())),
        pending_library: new_dialog_slot(),
        pending_marker_export: new_dialog_slot(),
        marker_export_dialog_open: context.state(false),
        pending_template: new_dialog_slot(),
        pending_midi: new_dialog_slot(),
        pending_midi_import: new_dialog_slot(),
        pending_midi_monitor_export: new_dialog_slot(),
        pending_musicxml_import: new_dialog_slot(),
        pending_daw_import: new_dialog_slot(),
        pending_ableton_import: new_dialog_slot(),
        pending_cd_delivery: new_dialog_slot(),
        pending_ddp_package: new_dialog_slot(),
        bwf_metadata: context.state(crate::ameui::cards::export_card::BwfMetadataForm::default()),
        migration_report: context.state(String::new()),
        pending_archive: new_dialog_slot(),
        audio_export_request: RefCell::new(None),
        render_in_place: RefCell::new(None),
        freeze_track_name: context.state(None),
        freeze_progress: context.state(0),
        freeze_cancelling: context.state(false),
        project_load_request: context.state(None),
        save_request: context.state(None),
        archive_request: context.state(None),
        pending_export: context.state(None),
        note_import_request: context.state(None),
        project_load_progress: context.state((0, 0)),
        project_load_cancelling: context.state(false),
        backup_generations: context.state(Vec::new()),
        backup_restore_request: context.state(None),
        backup_restore_cancelling: context.state(false),
        backup_restore_progress: context.state((0, 0)),
        audio_export_dialog_result: new_dialog_slot(),
        audio_export_destination: context.state(None),
        audio_export_scratch: context.state(None),
        audio_export_active: context.state(false),
        audio_export_cancelling: context.state(false),
        single_loudness_settle: Rc::new(RefCell::new(None)),
        single_loudness_generation: Cell::new(0),
        library_assets: context.state(Vec::<LibraryAsset>::new()),
        library_query: context.state(String::new()),
        arrange_bounds: (0.0, 0.0, 0.0, 0.0),
        arrange_canvas_scrolls: false,
        arrange_overview_width: 0.0,
        arrange_overview_grab: None,
        library_ticket: std::sync::Arc::new(std::sync::Mutex::new(None)),
        dirty_playhead: Cell::new(f64::NAN),
        dirty_zoom: Cell::new(-1.0),
        dirty_scroll: Cell::new(-1.0),
        dirty_selected: Cell::new(Some((u32::MAX, 0))),
        dirty_piano: Cell::new((0, 424_242)),
        dirty_layout: Rc::new(Cell::new(424_242)),
        dirty_layout_seen: Cell::new(424_243),
        // Sentinels differ from every plausible first snapshot, so
        // the first poll bumps both scene revisions (as the cells
        // above already guarantee for playhead/zoom/layout).
        dirty_drum_mode: Cell::new(true),
        dirty_note_selection: Cell::new((
            Some(usize::MAX),
            usize::MAX,
            Some(usize::MAX),
            Some(usize::MAX),
        )),
        dirty_cycle: Cell::new((f32::NAN, f32::NAN)),
        dirty_selected_clips: Cell::new((usize::MAX, Some(i32::MAX))),
        dirty_move_drag: Cell::new((Some((u32::MAX, i32::MAX)), i32::MAX)),
        dirty_slip_drag: Cell::new((Some((u32::MAX, i32::MAX)), i32::MAX)),
        arrange_scene_revision: Cell::new(0),
        piano_scene_revision: Cell::new(0),
        arrange_layout_revision: Cell::new(0),
        pending_import: None,
        midi_input_started: false,
        midi_running_status: HashMap::new(),
        midi_retrospective: Rc::new(std::cell::RefCell::new(VecDeque::new())),
        midi_insert_pending: Rc::new(std::cell::RefCell::new(None)),
        tick: 0,
        autosave_due: Cell::new(
            std::time::Instant::now()
                + std::time::Duration::from_secs(initial_autosave_interval_secs),
        ),
        autosave_interval_secs: context.state(initial_autosave_interval_secs),
        undo_max_depth: context.state(initial_undo_max_depth),
        recovery_notice,
        crash_notice,
        recovery_seen: Cell::new(false),
        dirty_baseline: Cell::new(None),
        project_transition: RefCell::new(None),
        close_confirm: context.state(false),
        show_shortcut_help: context.state(false),
        show_undo_history_overlay: context.state(false),
        arrange_auto_scroll: context.state(true),
        arrange_hover_clip: context.state((0u32, 0i32)),
        arrange_hover_track: context.state(0u32),
        arrange_hover_marker: context.state(0u32),
        arrange_hover_auto: context.state((0u32, 0u32)),
        tempo_hover_event: context.state(-1i32),
        notation_hover_note: context.state(None),
        arrange_hover_handle: context.state((0u32, 0i32, 0u8)),
        piano_hover_controller: context.state(None),
        arrange_hover_section: context.state(0u32),
        mixer_hover_track: context.state(0u32),
        piano_hover_note: context.state(None),
        modal_fade: context.state(1.0f32),
        modal_open_prev: context.state(false),
        track_rename_target: context.state(0u32),
        track_rename_text: context.state(String::new()),
        marker_rename_target: context.state(0u32),
        marker_rename_text: context.state(String::new()),
        clip_rename_track: context.state(0u32),
        clip_rename_clip: context.state(0i32),
        clip_rename_text: context.state(String::new()),
        goto_position_open: context.state(false),
        goto_position_text: context.state(String::new()),
        about_open: context.state(false),
    };
    // The initial project state is clean by definition; every later durable
    // save/open/new updates the baseline again (close_guard).
    app.mark_project_clean();
    // A bundled starter arrangement can be opened directly for visual review
    // without changing the normal first-run Genesis flow.
    if let Ok(template) = std::env::var("HIRARI_PREVIEW_TEMPLATE") {
        if let Some(core) = app.core.as_ref() {
            match create_template_project(core, template.trim()) {
                Ok(()) => {
                    let tracks = parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
                        core.samples_to_beats(samples)
                    });
                    if template.trim() == "ELECTRONIC" {
                        app.untitled_project_name.set("Mesa Bloom");
                        let preview_track = if preview_screen == "MIDI" {
                            "Chords"
                        } else {
                            "Vocals"
                        };
                        if let Some(track) = tracks.iter().find(|track| track.name == preview_track)
                        {
                            app.piano_track.set(track.id);
                            if preview_screen == "AUDIO" {
                                if let Some(clip) = track.clips.iter().find(|clip| !clip.midi) {
                                    app.selected_clip.set(Some((track.id, clip.id)));
                                }
                            }
                        }
                    }
                    app.refresh_arrange_state(core);
                    app.playhead_beats
                        .set(core.samples_to_beats(core.get_playhead()));
                    app.tempo.set(core.get_tempo());
                    app.sample_rate.set(core.get_sample_rate());
                    app.show_genesis.set(false);
                    app.mark_project_clean();
                    app.status.set(format!("{} PREVIEW", template.trim()));
                }
                Err(error) => eprintln!("Hirari preview template failed: {error}"),
            }
        }
    }
    app
}

/// Run the AmeUI shell. Called from `main` under the `ameui` feature.
pub fn run(recovery_notice: Option<std::path::PathBuf>, crash_notice: Option<std::path::PathBuf>) {
    if let Err(error) = ame_ui::app::run_with(move |context| {
        create_app(context, recovery_notice.clone(), crash_notice.clone())
    }) {
        eprintln!("Hirari AmeUI event loop failed: {error}");
    }
}

#[cfg(test)]
#[path = "../visual_audit.rs"]
mod visual_audit;

#[cfg(test)]
impl HirariAmeApp {
    pub(crate) fn audit_track_count(&self) -> usize {
        self.tracks.get().len()
    }
}
