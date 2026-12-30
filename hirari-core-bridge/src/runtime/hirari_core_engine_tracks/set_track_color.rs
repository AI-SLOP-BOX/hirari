

impl HirariCore {


    pub fn set_track_color(&self, track_id: u32, color: u32) -> bool {
        self.set_track_color_checked(track_id, color).is_ok()
    }

    pub fn set_track_color_diagnostic_json(&self, track_id: u32, color: u32) -> String {
        match self.set_track_color_checked(track_id, color) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "set_track_color",
                "track_id": track_id,
                "color": color,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }

    fn set_track_hidden_checked(
        &self,
        track_id: u32,
        hidden: bool,
    ) -> Result<(), &'static str> {
        if track_id == 0 {
            return Err("invalid_track_id");
        }
        if !self.track_visual_track_exists(track_id) {
            return Err("track_not_found");
        }
        let Ok(mut rows) = self.track_visuals.lock() else {
            return Err("track_visual_state_unavailable");
        };
        if hidden {
            if let Some(row) = rows.iter_mut().find(|row| row.track_id == track_id) {
                row.hidden = true;
            } else {
                rows.push(crate::project_contracts::TrackVisualContract {
                    track_id,
                    color: None,
                    hidden: true,
                });
                rows.sort_by_key(|row| row.track_id);
            }
        } else if let Some(position) =
            rows.iter().position(|row| row.track_id == track_id)
        {
            rows[position].hidden = false;
            // A row with neither attribute left is the default: drop it
            // so the table (and the saved document) stay minimal.
            if rows[position].color.is_none() {
                rows.remove(position);
            }
        }
        Ok(())
    }

    pub fn set_track_hidden(&self, track_id: u32, hidden: bool) -> bool {
        self.set_track_hidden_checked(track_id, hidden).is_ok()
    }

    pub fn set_track_hidden_diagnostic_json(&self, track_id: u32, hidden: bool) -> String {
        match self.set_track_hidden_checked(track_id, hidden) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "set_track_hidden",
                "track_id": track_id,
                "hidden": hidden,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }

    pub fn new_project(&self) {
        let _project_transaction = self
            .project_transaction
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stash = self
            .plugin_gui_state_stash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        stash.clear();
        let mut pending = self
            .plugin_gui_state_stash_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pending.clear();
        drop(stash);
        drop(pending);
        self.plugin_editor_open_stash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.plugin_editor_open_stash_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.bump_load_generation();
        if let Some(e) = self.engine_opt() {
            // Authoring locks always precede the edit gate. Keep all four
            // mirrors locked until the complete native reset is finished so no
            // writer can survive between realtime and metadata replacement.
            let mut pending = self
                .midi_note_transaction_before
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let mut notes = self.scheduled_midi_notes.lock_recover();
            let mut rates = self
                .midi_vibrato_rates
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let mut history = self
                .midi_lyric_history
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
            e.get_core().new_project_with_midi_reset_under_gate(&gate, || {
                let reset = e.reset_midi_project_state_locked(Vec::new(), &gate);
                if reset {
                    pending.take();
                    notes.clear();
                    rates.clear();
                    history.clear();
                }
                reset
            });
            e.publish_midi_expressions(Vec::new());
        } else {
            self.reset_midi_authoring_transaction();
            self.scheduled_midi_notes.lock_recover().clear();
            self.midi_vibrato_rates
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
            self.midi_lyric_history
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }
        // The native `new_project()` used to reset its own `TonalSync` member
        // to (root 0, Major). Now that the tonality lives here, this Core
        // mirror has to make the same reset or a fresh project would inherit
        // the previous project's key and scale.
        let mut tonal = self
            .tonal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *tonal = crate::tonal_sync::TonalOrchestrator::new();
        // Editor windows belong to the project that opened them, so the session
        // table resets with the rest of the project-scoped mirrors here.
        self.native_editor_sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        {
            let mut ids = self.aux_track_ids.lock_recover();
            if !ids.is_empty() {
                ids.clear();
                if let Some(engine) = self.engine_opt() {
                    engine.mark_project_layout_changed();
                }
            }
        }
        let mut events = self.midi_events.lock_recover();
        events.clear();
        self.release_unsaved_recordings();
        let mut session = self
            .recording_session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *session = None;
        // Punch locators are project-scoped like the cycle range the
        // native reset clears; a new project must not inherit them.
        self.restore_punch_points(None, None, false);
        let mut chords = self.chord_track.lock_recover();
        chords.clear();
        let mut history = self
            .chord_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        history.clear();
        let mut redo = self
            .chord_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        redo.clear();
        let mut history = self
            .marker_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        history.clear();
        let mut redo = self
            .marker_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        redo.clear();
        let mut key_history = self
            .key_event_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        key_history.clear();
        let mut key_redo = self
            .key_event_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        key_redo.clear();
        let mut repeat_history = self
            .repeat_section_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        repeat_history.clear();
        let mut repeat_redo = self
            .repeat_section_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        repeat_redo.clear();
        let mut drum_history = self
            .drum_lane_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drum_history.clear();
        let mut drum_redo = self
            .drum_lane_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drum_redo.clear();
        let mut history = self
            .comping_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        history.clear();
        let mut redo = self
            .comping_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        redo.clear();
        let mut comping = self.comping.lock_recover();
        *comping = crate::comping::CompingOrchestrator::new();
        let mut vocals = self.openutau_vocals.lock_recover();
        vocals.clear();
        let mut assignments = self.audio_input_assignments.lock_recover();
        assignments.clear();
        let mut patterns = self.step_sequencer_patterns.lock_recover();
        patterns.clear();
        let mut key_events = self.key_signature_events.lock_recover();
        key_events.clear();
        let mut expression_maps = self.expression_maps.lock_recover();
        expression_maps.clear();
        let mut stacks = self.track_stacks.lock_recover();
        stacks.clear();
        let mut bases = self
            .track_stack_base_volumes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        bases.clear();
        let mut mappings = self.macro_mappings.lock_recover();
        mappings.clear();
        let mut mappings = self.midi_learn_mappings.lock_recover();
        mappings.clear();
        let mut snapshots = self
            .mix_snapshots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *snapshots = crate::snapshots::SnapshotOrchestrator::new();
        // The ARA2 endpoint and any in-flight stems queue belong to the
        // outgoing project; a stale document binding or batch must not
        // survive into the fresh one.
        self.ara2_protocol
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .unbind_document();
        *self
            .stem_batch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        let mut acquired = self
            .midi_pickup_acquired
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        acquired.clear();
        let mut control_room = self.control_room.lock_recover();
        *control_room = crate::control_room::ControlRoomState::default();
        let mut external_sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *external_sync = crate::sync_transport::ExternalSyncController::default();
        {
            let mut queue = self
                .export_queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            queue.jobs.clear();
            queue.last_error = None;
        }
        self.advanced_export
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear_project_jobs();
        let mut events = self
            .plugin_parameter_events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        events.clear();
        let mut hitpoints = self.hitpoints.lock_recover();
        hitpoints.clear();
        let mut clip_controllers = self.clip_controller_events.lock_recover();
        clip_controllers.clear();
        let mut grooves = self.groove_templates.lock_recover();
        grooves.clear();
        let mut sections = self.arranger_sections.lock_recover();
        sections.clear();
        let mut followers = self.chord_follow_tracks.lock_recover();
        followers.clear();
        let mut visuals = self.track_visuals.lock_recover();
        visuals.clear();
        let mut modes = self.input_monitor_modes.lock_recover();
        modes.clear();
        let mut deactivated = self.deactivated_tracks.lock_recover();
        deactivated.clear();
        self.reset_markers();
        self.reset_repeat_sections();
        self.clear_track_versions();
        self.clear_audio_track_versions();
        self.clear_score_system_breaks();
        self.clear_score_page_breaks();
        self.clear_score_publication();
        self.clear_workspace_layouts();
        self.reset_drum_lane_names();
    }
    pub fn duplicate_track(&self, id: u32) -> u32 {
        // Duplication is a track add too: refuse at the cap rather
        // than create a copy publication can never reach.
        if self.track_add_at_cap() {
            log::warn!(
                "track duplication refused at cap: max {} live tracks",
                crate::engine_track_table::MAX_ACTIVE_TRACKS
            );
            return 0;
        }
        self.engine_opt().map_or(0, |e| e.duplicate_track(id))
    }

    pub fn duplicate_track_diagnostic_json(&self, id: u32) -> String {
        if id == 0 {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "invalid_track_id",
                    "track id must be non-zero",
                )
                .object(format!("track:{id}")),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if let Some(live_count) = self.live_track_count() {
            if crate::engine_track_table::track_add_would_exceed(live_count) {
                return serde_json::json!({
                    "ok": false,
                    "code": crate::engine_track_table::TRACK_LIMIT_CODE,
                    "source_track_id": id,
                    "live_tracks": live_count,
                    "max_tracks": crate::engine_track_table::MAX_ACTIVE_TRACKS,
                    "retryable": false,
                })
                .to_string();
            }
        }
        let new_id = engine.duplicate_track(id);
        if new_id != 0 {
            return format!("{{\"ok\":true,\"source_track_id\":{id},\"track_id\":{new_id}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                "track duplication was rejected",
            )
            .object(format!("track:{id}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    pub fn add_region(&self, tid: u32, path: &str, start: f64) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.add_region(tid, path, start))
    }

    pub fn add_region_diagnostic_json(&self, tid: u32, path: &str, start: f64) -> String {
        if tid == 0 || path.is_empty() || path.contains('\0') || !start.is_finite() || start < 0.0 {
            let error = crate::bridge_error::BridgeError::new(
                "invalid_region_input",
                "region target, path, or start position is invalid",
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if !Path::new(path).is_file() {
            let error = crate::bridge_error::BridgeError::new(
                "region_audio_not_found",
                "region audio path is not a regular file",
            )
            .object(path)
            .retryable(true);
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if engine.add_region(tid, path, start) {
            return format!("{{\"ok\":true,\"track_id\":{tid}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "region_add_rejected",
                "native engine rejected region insertion",
            )
            .object(format!("track:{tid}"))
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    pub fn add_region_at_beat(&self, tid: u32, path: &str, beat: f64) -> bool {
        self.add_region(tid, path, self.beats_to_samples(beat.max(0.0)) as f64)
    }
    /// Queue audio decoding off the UI thread. Returns zero when the request is invalid or rejected.
    pub fn queue_region_import_at_beat(&self, tid: u32, path: &str, beat: f64) -> u64 {
        if tid == 0 || path.is_empty() || path.contains('\0') || !beat.is_finite() || beat < 0.0 {
            return 0;
        }
        self.engine_opt().map_or(0, |engine| {
            engine.queue_region_import(tid, path, self.beats_to_samples(beat))
        })
    }
    /// Poll and commit a queued import. 0=pending, 1=committed, 2=failed/stale, 3=unknown ticket.
    pub fn complete_region_import(&self, ticket: u64) -> u8 {
        self.engine_opt()
            .map_or(3, |engine| engine.complete_region_import(ticket))
    }
    pub fn replace_region_audio(&self, tid: u32, rid: u32, path: &str) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.replace_region_audio(tid, rid, path))
    }

    pub fn replace_region_audio_diagnostic_json(&self, tid: u32, rid: u32, path: &str) -> String {
        if tid == 0 || rid == 0 || path.is_empty() || path.contains('\0') {
            let error = crate::bridge_error::BridgeError::new(
                "invalid_region_input",
                "track, region, or audio path is invalid",
            )
            .object(format!("track:{tid}/region:{rid}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if !Path::new(path).is_file() {
            let error = crate::bridge_error::BridgeError::new(
                "region_audio_not_found",
                "replacement audio path is not a regular file",
            )
            .object(path)
            .retryable(true);
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if engine.replace_region_audio(tid, rid, path) {
            return format!("{{\"ok\":true,\"track_id\":{tid},\"region_id\":{rid}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "region_replace_rejected",
                "native engine rejected audio replacement",
            )
            .object(format!("track:{tid}/region:{rid}"))
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

}
