impl HirariCore {
    pub fn new() -> anyhow::Result<Self> {
        // Unit tests must never race the machine's physical audio device.
        // Relying only on an environment variable is order-dependent: a test
        // can construct HirariCore before the shared test guard has a chance to
        // set it.  Compile-time test isolation makes bare `cargo test` safe as
        // well as the CMake/CI entry points that set the variable explicitly.
        let isolated =
            cfg!(test) || std::env::var("HIRARI_NATIVE_TEST_ISOLATION").as_deref() == Ok("1");
        Self::new_with_mode(isolated)
    }

    /// Construct the Core without opening a physical audio device.
    ///
    /// CLI, server, test, and automation clients should use this entry point
    /// so headless operation never depends on machine audio configuration.
    pub fn new_offline() -> anyhow::Result<Self> {
        Self::new_with_mode(true)
    }

    fn new_with_mode(isolated: bool) -> anyhow::Result<Self> {
        let engine = if isolated {
            crate::new_audio_engine_offline()
        } else {
            crate::new_audio_engine()
        };
        // A `Box` engine cannot be null; the allocation failure the C++
        // constructor guarded is a panic at construction time now.

        let engine_ref = &*engine;
        if isolated {
            engine_ref.new_project();
            let _ = engine_ref.remove_track(1);
            // `new_project` starts the transport, and
            // `AudioEngine::apply_config_locked` refuses to reconfigure a
            // playing engine. The void `apply_config` wrapper discards that
            // refusal, so without this pause every offline/CLI/test core
            // stayed at the engine's default 44100 and any project saved at
            // another rate (e.g. `hirari project init <proj> 48000`) failed
            // to load with "loaded engine sample rate differs from project".
            crate::engine_transport::set_playing(engine_ref, engine_ref.get_core(), false);
        }
        // Engine bootstrap/template setup is not a user edit and must not
        // appear as the first undoable action of a new Core instance.
        engine_ref.clear_undo_history();

        let control_room_state = engine_ref.control_room_state();
        let tempo_state = engine_ref.tempo_state();
        let undo_state = engine_ref.undo_state();
        let log_state = engine_ref.log_state();

        Ok(Self {
            engine,
            control_room_state,
            tempo_state,
            undo_state,
            log_state,
            preview_audio: std::sync::Mutex::new(preview_audio_runtime::PreviewAudioRuntime::new()),
            sampler: std::sync::Mutex::new(SamplerState::new()),
            recording_session: std::sync::Arc::new(std::sync::Mutex::new(None)),
            midi_recording_session: std::sync::Mutex::new(None),
            punch_points: RevisionedMutex::new(PunchPoints::default()),
            recorder_poller_started: std::sync::atomic::AtomicBool::new(false),
            recorder_poller: std::sync::Mutex::new(None),
            recorder_stop: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            recorder_error: std::sync::Arc::new(std::sync::Mutex::new(None)),
            unsaved_captures: std::sync::Mutex::new(Vec::new()),
            comping: RevisionedMutex::new(comping::CompingOrchestrator::new()),
            aux_track_ids: RevisionedMutex::new(HashSet::new()),
            midi_events: RevisionedMutex::new(Vec::new()),
            scheduled_midi_notes: RevisionedMutex::new(Vec::new()),
            midi_vibrato_rates: std::sync::Mutex::new(HashMap::new()),
            midi_note_transaction_before: std::sync::Mutex::new(None),
            midi_monitor: std::sync::Mutex::new(crate::midi_monitor::MidiMonitor::new()),
            midi_monitor_capture_enabled: std::sync::atomic::AtomicBool::new(true),
            review_notes: std::sync::Mutex::new(crate::review_notes::ReviewNoteStore::new()),
            control_room: RevisionedMutex::new(crate::control_room::ControlRoomState::default()),
            track_versions: std::sync::Mutex::new(crate::track_versions::TrackVersionState::default()),
            audio_track_versions: std::sync::Mutex::new(crate::audio_track_versions::AudioTrackVersionState::default()),
            score_system_breaks: RevisionedMutex::new(Vec::new()),
            score_page_breaks: RevisionedMutex::new(Vec::new()),
            score_publication: RevisionedMutex::new(crate::score_publication::ScorePublicationDocument::default()),
            workspace_layouts: RevisionedMutex::new(crate::workspace::WorkspaceRegistry::default()),
            chord_track: RevisionedMutex::new(Vec::new()),
            chord_follow_tracks: RevisionedMutex::new(Vec::new()),
            track_visuals: RevisionedMutex::new(Vec::new()),
            input_monitor_modes: RevisionedMutex::new(Vec::new()),
            deactivated_tracks: RevisionedMutex::new(Vec::new()),
            midi_lyric_history: std::sync::Mutex::new(Vec::new()),
            chord_history: std::sync::Mutex::new(Vec::new()),
            chord_redo_history: std::sync::Mutex::new(Vec::new()),
            marker_history: std::sync::Mutex::new(Vec::new()),
            marker_redo_history: std::sync::Mutex::new(Vec::new()),
            key_event_history: std::sync::Mutex::new(Vec::new()),
            key_event_redo_history: std::sync::Mutex::new(Vec::new()),
            repeat_section_history: std::sync::Mutex::new(Vec::new()),
            repeat_section_redo_history: std::sync::Mutex::new(Vec::new()),
            drum_lane_history: std::sync::Mutex::new(Vec::new()),
            drum_lane_redo_history: std::sync::Mutex::new(Vec::new()),
            comping_history: std::sync::Mutex::new(Vec::new()),
            comping_redo_history: std::sync::Mutex::new(Vec::new()),
            plugin_parameter_events: std::sync::Mutex::new(Vec::with_capacity(64)),
            project_transaction: Default::default(),
            freeze_worker: Default::default(),
            project_load_worker: Default::default(),
            project_save_worker: Default::default(),
            project_archive_worker: Default::default(),
            project_export_worker: Default::default(),
            project_import_worker: Default::default(),
            backup_restore_worker: Default::default(),
            plugin_gui_state_stash: Default::default(),
            plugin_gui_state_stash_pending: Default::default(),
            plugin_editor_open_stash: Default::default(),
            plugin_editor_open_stash_pending: Default::default(),
            load_generation: std::sync::atomic::AtomicU64::new(0),
            step_sequencer_patterns: RevisionedMutex::new(Vec::new()),
            openutau_vocals: RevisionedMutex::new(Vec::new()),
            audio_input_assignments: RevisionedMutex::new(Vec::new()),
            track_stacks: RevisionedMutex::new(Vec::new()),
            track_stack_base_volumes: Default::default(),
            track_stack_muted_members: Default::default(),
            track_stack_solo_members: Default::default(),
            markers: RevisionedMutex::new(vec![
                MarkerContract {
                    id: 1,
                    label: "START".to_owned(),
                    beat: 0.0,
                    color: "#646496".to_owned(),
                    end_beat: None,
                },
                MarkerContract {
                    id: 2,
                    label: "DEVELOPMENT".to_owned(),
                    beat: 32.0,
                    color: "#966464".to_owned(),
                    end_beat: None,
                },
            ]),
            repeat_sections: RevisionedMutex::new(Vec::new()),
            drum_lane_names: RevisionedMutex::new(Vec::new()),
            key_signature_events: RevisionedMutex::new(Vec::new()),
            expression_maps: RevisionedMutex::new(HashMap::new()),
            arranger_sections: RevisionedMutex::new(Vec::new()),
            groove_templates: RevisionedMutex::new(Vec::new()),
            hitpoints: RevisionedMutex::new(Vec::new()),
            clip_controller_events: RevisionedMutex::new(Vec::new()),
            macro_mappings: RevisionedMutex::new(Vec::new()),
            midi_learn_mappings: RevisionedMutex::new(Vec::new()),
            mix_snapshots: std::sync::Mutex::new(crate::snapshots::SnapshotOrchestrator::new()),
            midi_pickup_acquired: std::sync::Mutex::new(HashSet::new()),
            production_events: std::sync::Arc::new(std::sync::Mutex::new(
                crate::production_events::EventHub::default(),
            )),
            external_sync: std::sync::Mutex::new(
                crate::sync_transport::ExternalSyncController::default(),
            ),
            export_queue: std::sync::Mutex::new(crate::export::ExportOrchestrator::new()),
            advanced_export: std::sync::Mutex::new(crate::advanced_export_engine::ExportOrchestrator::new()),
            stem_batch: std::sync::Mutex::new(None),
            ara2_protocol: std::sync::Mutex::new(crate::ara2_protocol::Ara2ProtocolEndpoint::default()),
            tonal: std::sync::Mutex::new(crate::tonal_sync::TonalOrchestrator::new()),
            native_editor_sessions: std::sync::Mutex::new(
                crate::native_editor_sessions::SessionRegistry::new(),
            ),
        })
    }

    pub(crate) fn production_event_hub(
        &self,
    ) -> std::sync::Arc<std::sync::Mutex<crate::production_events::EventHub>> {
        self.production_events.clone()
    }

    pub(crate) fn publish_production_event(
        &self,
        event: crate::production_events::ProductionEvent,
    ) {
        if let Ok(mut hub) = self.production_events.lock() {
            let _ = hub.publish(self.project_generation(), event);
        }
    }

    pub fn audio_config_generation(&self) -> u64 {
        self.engine_opt()
            .map_or(0, |engine| engine.get_audio_config_generation())
    }

    /// Stable diagnostic envelope for UI, CLI, and future FFI callers.
    /// This keeps driver failure details and generation context together.
    pub fn audio_driver_diagnostic_json(&self) -> String {
        let reported_status = self.audio_driver_status();
        // The host's lifecycle state can briefly remain `running` while the
        // underlying callback has already stopped. Diagnostics must describe
        // the observable device state, not only the control-side state flag.
        let callback_ready = self
            .engine_opt()
            .is_some_and(|engine| engine.is_audio_device_ready());
        let status = if reported_status == "running" && !callback_ready {
            "stopped".to_owned()
        } else {
            reported_status
        };
        let error = match status.as_str() {
            "initialized" | "running" => None,
            "start-failed" => Some(
                crate::bridge_error::BridgeError::new(
                    "audio_device_start_failed",
                    "Audio device failed to start",
                )
                .retryable(true),
            ),
            "silent-fallback" => Some(
                crate::bridge_error::BridgeError::new(
                    "audio_device_silent_fallback",
                    "Audio is running in silent fallback mode",
                )
                .retryable(true),
            ),
            "stopped" => Some(
                crate::bridge_error::BridgeError::new(
                    "audio_device_stopped",
                    "Audio device is stopped",
                )
                .retryable(true),
            ),
            _ => Some(
                crate::bridge_error::BridgeError::new(
                    "audio_device_unavailable",
                    "Audio device is unavailable",
                )
                .retryable(true),
            ),
        };
        serde_json::json!({
            "ok": error.is_none() && callback_ready,
            "status": status,
            "error_code": crate::audio_driver_view::error_code(self.driver_handle()),
            "error": error,
            "project_generation": self.project_generation(),
            "audio_generation": self.audio_config_generation(),
        })
        .to_string()
    }
}
