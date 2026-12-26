

impl HirariCore {

    /// Live graph size as the layout publishes it (top-level array, or
    /// a `tracks` array object). `None` when no engine/layout is
    /// available, in which case adds keep their existing failure path
    /// (the engine call returns 0) instead of a cap refusal.
    fn live_track_count(&self) -> Option<usize> {
        let layout = self.get_project_layout_json();
        let value: serde_json::Value = serde_json::from_str(&layout).ok()?;
        match &value {
            serde_json::Value::Array(tracks) => Some(tracks.len()),
            serde_json::Value::Object(object) => object
                .get("tracks")
                .and_then(serde_json::Value::as_array)
                .map(Vec::len),
            _ => None,
        }
    }

    /// Whether one more track would exceed the publication cap,
    /// checked against the live count at this bridge boundary.
    fn track_add_at_cap(&self) -> bool {
        self.live_track_count()
            .is_some_and(crate::engine_track_table::track_add_would_exceed)
    }

    /// Track type codes are part of the native bridge contract. Keep the
    /// legacy numeric entry point for ABI compatibility, but reject unknown
    /// values before they reach the engine and expose named helpers below.
    pub fn add_track(&self, t_type: u32) -> u32 {
        if t_type > 5 {
            return 0;
        }
        // Refuse at the cap instead of creating a track publication
        // can never reach (it would exist but never sound). The
        // diagnostic variant reports the named `track_limit_exceeded`
        // code; this plain path warns and returns the usual 0.
        let live_count = self.live_track_count();
        if live_count.is_some_and(crate::engine_track_table::track_add_would_exceed) {
            log::warn!(
                "track add refused at cap: {} live tracks (max {})",
                live_count.unwrap_or_default(),
                crate::engine_track_table::MAX_ACTIVE_TRACKS
            );
            return 0;
        }
        let id = self.engine_opt().map_or(0, |e| e.add_track(t_type));
        if id != 0 {
            self.publish_production_event(crate::production_events::ProductionEvent::TrackAdded {
                track_id: id,
                name: format!("Track {id}"),
            });
        }
        // Beginner-friendly default routing: newly created signal tracks are
        // sent to the first available Bus. Bus/Vocal tracks remain un-routed
        // so the operation cannot create a cycle or a self-route.
        if id != 0 && matches!(t_type, 0..=2) {
            if let Some(engine) = self.engine_opt() {
                if let Ok(layout) =
                    serde_json::from_str::<serde_json::Value>(&engine.project_layout_json())
                {
                    if let Some(bus_id) = layout
                        .get("tracks")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|tracks| {
                            tracks.iter().find(|track| {
                                track.get("type").and_then(serde_json::Value::as_str) == Some("Bus")
                            })
                        })
                        .and_then(|track| track.get("id").and_then(serde_json::Value::as_u64))
                    {
                        let _ = engine.set_route_gain(id, bus_id as u32, 1.0, true);
                    }
                }
            }
        }
        id
    }

    pub fn add_audio_track(&self) -> u32 {
        self.add_track(0)
    }

    pub fn add_midi_track(&self) -> u32 {
        self.add_track(1)
    }

    pub fn add_instrument_track(&self) -> u32 {
        self.add_track(2)
    }

    pub fn add_bus_track(&self) -> u32 {
        self.add_track(3)
    }

    /// Aux channels share the native Bus signal type, but remain a distinct
    /// named operation for UI and automation clients.
    pub fn add_aux_track(&self) -> u32 {
        let id = self.add_bus_track();
        if id != 0 {
            if let Ok(mut aux_ids) = self.aux_track_ids.lock() {
                if aux_ids.insert(id) {
                    if let Some(engine) = self.engine_opt() {
                        engine.mark_project_layout_changed();
                    }
                }
            }
            // Keep Aux creation visibly distinct in the arrange/mixer views
            // even though the native signal path uses the shared BusTrack
            // implementation.
            let _ = self.set_track_name(id, &format!("Aux {}", id));
        }
        id
    }

    pub fn add_vocal_track(&self) -> u32 {
        self.add_track(4)
    }

    /// Video tracks carry picture, not signal: they share the silent
    /// non-MIDI runtime path (no audio regions render from them) and
    /// stay un-routed like Bus/Vocal tracks.
    pub fn add_video_track(&self) -> u32 {
        self.add_track(5)
    }

    pub fn aux_track_ids_json(&self) -> String {
        let mut ids = self
            .aux_track_ids
            .lock()
            .map(|value| value.iter().copied().collect::<Vec<_>>())
            .unwrap_or_default();
        ids.sort_unstable();
        serde_json::to_string(&ids).unwrap_or_else(|_| "[]".to_owned())
    }

    pub fn restore_aux_track_ids_json(&self, snapshot: &str) -> bool {
        let Ok(ids) = serde_json::from_str::<Vec<u32>>(snapshot) else {
            return false;
        };
        if ids.contains(&0) || ids.windows(2).any(|pair| pair[0] >= pair[1]) {
            return false;
        }
        // Existence is validated against the live layout, mirroring
        // `restore_audio_input_assignments_json`: a stranded dead ID
        // must never enter the mirror.
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Ok(layout) =
            serde_json::from_str::<serde_json::Value>(&engine.project_layout_json())
        else {
            return false;
        };
        let track_ids = layout
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|track| track.get("id").and_then(serde_json::Value::as_u64))
            .filter_map(|id| u32::try_from(id).ok())
            .collect::<std::collections::HashSet<_>>();
        if ids.iter().any(|id| !track_ids.contains(id)) {
            return false;
        }
        let Ok(mut current) = self.aux_track_ids.lock() else {
            return false;
        };
        let next = ids.into_iter().collect::<HashSet<_>>();
        if *current != next {
            *current = next;
            if let Some(engine) = self.engine_opt() {
                engine.mark_project_layout_changed();
            }
        }
        true
    }

    pub fn add_vca_group(&self, group_id: u32, gain: f32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.add_vca_group(group_id, gain))
    }

    pub fn assign_track_to_vca(&self, track_id: u32, group_id: u32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.assign_track_to_vca(track_id, group_id))
    }

    pub fn set_vca_group_gain(&self, group_id: u32, gain: f32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.set_vca_group_gain(group_id, gain))
    }

    pub fn get_vca_track_gain(&self, track_id: u32) -> f32 {
        self.engine_opt()
            .map_or(1.0, |engine| engine.get_vca_track_gain(track_id))
    }

    pub fn get_vca_snapshot_json(&self) -> String {
        self.engine_opt()
            .map(|engine| engine.get_vca_snapshot_json().to_string())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn clear_vca_groups(&self) {
        if let Some(engine) = self.engine_opt() {
            engine.clear_vca_groups();
        }
    }

    /// Publishes a native immutable freeze snapshot for a track.  This is a
    /// real graph operation, not merely a project flag: the native engine
    /// renders and owns the frozen audio before returning success.
    pub fn freeze_track_diagnostic_json(&self, track_id: u32, total_samples: u64) -> String {
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({
                "ok": false,
                "code": "engine_unavailable",
                "retryable": true,
            })
            .to_string();
        };
        let sample_rate = engine.get_sample_rate().round() as u32;
        if total_samples == 0 || sample_rate == 0 {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_freeze_range",
                "retryable": false,
            })
            .to_string();
        }
        if engine.freeze_track(track_id, total_samples, sample_rate) {
            return serde_json::json!({
                "ok": true,
                "operation": "freeze_track",
                "track_id": track_id,
                "total_samples": total_samples,
                "sample_rate": sample_rate,
                "audio_generation": engine.get_audio_config_generation(),
                "frozen": true,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": false,
            "code": "freeze_track_rejected",
            "track_id": track_id,
            "retryable": true,
        })
        .to_string()
    }

    pub fn freeze_track_to_project_end_diagnostic_json(&self, track_id: u32) -> String {
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok":false,"code":"engine_unavailable","retryable":true})
                .to_string();
        };
        let sample_rate = engine.get_sample_rate().round() as u32;
        if sample_rate == 0 || !engine.freeze_track_to_project_end(track_id, sample_rate) {
            return serde_json::json!({"ok":false,"code":"freeze_track_rejected","track_id":track_id}).to_string();
        }
        serde_json::json!({"ok":true,"operation":"freeze_track","track_id":track_id,"sample_rate":sample_rate,"scope":"project_end"}).to_string()
    }

    pub fn freeze_track_to_project_end(&self, track_id: u32) -> bool {
        self.engine_opt().is_some_and(|engine| {
            let sample_rate = engine.get_sample_rate().round() as u32;
            sample_rate != 0 && engine.freeze_track_to_project_end(track_id, sample_rate)
        })
    }

    pub fn unfreeze_track(&self, track_id: u32) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        match edit_with_freeze_history_sync(engine.get_core(), track_id, false, || {
            engine.unfreeze_track(track_id)
        }) {
            // The edit stands unfrozen without an undo entry (the host
            // has set `freeze_history_rejected` for the UI poll):
            // reporting failure here would claim the track is still
            // frozen when it is not.
            crate::track_freeze_host::FreezeEditOutcome::AppliedUnrecorded => {
                log::warn!(
                    "Track {track_id} was unfrozen but its unfreeze history could not be \
                     recorded; it can be frozen individually"
                );
                true
            }
            crate::track_freeze_host::FreezeEditOutcome::Recorded => true,
            crate::track_freeze_host::FreezeEditOutcome::Rejected => false,
        }
    }

    pub fn is_track_frozen(&self, track_id: u32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.is_track_frozen(track_id))
    }

    /// Freeze the track's entire timeline to a cache that project save can
    /// reference. Each freeze gets its own file so previous saves remain valid.
    pub fn freeze_track_with_cache(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!self.is_playing(), "Stop playback before freezing a track");
        let engine = self.engine_opt()
            .ok_or_else(|| anyhow::anyhow!("Audio engine is unavailable"))?;
        let directory = Self::create_render_in_place_directory(project_path)?;
        let path = directory.join("Freeze.wav");
        let outcome = path.to_str().map_or(
            crate::track_freeze_host::FreezeEditOutcome::Rejected,
            |path| {
                edit_with_freeze_history_sync(engine.get_core(), track_id, true, || unsafe {
                    crate::track_freeze_host::freeze_project_end_to_file(
                        engine.get_core().host(),
                        track_id,
                        engine.get_sample_rate().round() as u32,
                        crate::track_freeze_host::FREEZE_TAIL_SECONDS,
                        path,
                        false,
                        None,
                    )
                })
            },
        );
        finish_freeze_with_cache(outcome, track_id, &directory)
    }

    pub fn freeze_track_to_file_diagnostic_json(
        &self,
        track_id: u32,
        path: &str,
        total_samples: u64,
    ) -> String {
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable", "retryable": true}).to_string();
        };
        let sample_rate = engine.get_sample_rate().round() as u32;
        if path.trim().is_empty() || total_samples == 0 || sample_rate == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_freeze_request", "retryable": false}).to_string();
        }
        match edit_with_freeze_history_sync(engine.get_core(), track_id, true, || {
            engine.get_sample_rate().round() as u32 == sample_rate
                && engine.freeze_track_to_file(track_id, path, total_samples, sample_rate)
        }) {
            crate::track_freeze_host::FreezeEditOutcome::Recorded => serde_json::json!({
                "ok": true,
                "operation": "freeze_track",
                "track_id": track_id,
                "path": path,
                "total_samples": total_samples,
                "sample_rate": sample_rate,
                "audio_generation": engine.get_audio_config_generation(),
                "frozen": true,
            })
            .to_string(),
            // The freeze stands published without an undo entry (the
            // host has set `freeze_history_rejected` for the UI poll):
            // success, but flagged so callers do not assume undoable.
            crate::track_freeze_host::FreezeEditOutcome::AppliedUnrecorded => {
                log::warn!(
                    "{}",
                    crate::track_freeze_host::freeze_applied_unrecorded_message(track_id, 0, 1)
                );
                serde_json::json!({
                    "ok": true,
                    "operation": "freeze_track",
                    "track_id": track_id,
                    "path": path,
                    "total_samples": total_samples,
                    "sample_rate": sample_rate,
                    "audio_generation": engine.get_audio_config_generation(),
                    "frozen": true,
                    "freeze_history_recorded": false,
                })
                .to_string()
            }
            crate::track_freeze_host::FreezeEditOutcome::Rejected => serde_json::json!({"ok": false, "code": "freeze_track_file_rejected", "track_id": track_id, "retryable": true}).to_string(),
        }
    }

    pub fn unfreeze_track_diagnostic_json(&self, track_id: u32) -> String {
        let Some(_) = self.engine_opt() else {
            return serde_json::json!({
                "ok": false,
                "code": "engine_unavailable",
                "retryable": true,
            })
            .to_string();
        };
        if self.unfreeze_track(track_id) {
            return serde_json::json!({
                "ok": true,
                "operation": "unfreeze_track",
                "track_id": track_id,
                "frozen": false,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": false,
            "code": "track_not_found",
            "track_id": track_id,
            "retryable": false,
        })
        .to_string()
    }

    pub fn track_freeze_status_diagnostic_json(&self, track_id: u32) -> String {
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        serde_json::json!({
            "ok": true,
            "operation": "track_freeze_status",
            "track_id": track_id,
            "frozen": engine.is_track_frozen(track_id),
        })
        .to_string()
    }
    pub fn add_track_diagnostic_json(&self, t_type: u32) -> String {
        if t_type > 5 {
            return serde_json::json!({
                "ok": false,
                "code": "unsupported_track_type",
                "track_type": t_type,
                "supported_track_types": ["Audio", "Midi", "Instrument", "Bus", "Vocal", "Video"],
                "retryable": false,
            })
            .to_string();
        }
        if self.engine_none() {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "engine_unavailable",
                    "audio engine unavailable",
                )
                .retryable(true),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if let Some(live_count) = self.live_track_count() {
            if let Some(diagnostic) = track_limit_diagnostic_json(live_count, t_type) {
                return diagnostic;
            }
        }
        let track_id = self.add_track(t_type);
        if track_id != 0 {
            return format!("{{\"ok\":true,\"track_id\":{track_id}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "track_creation_failed",
                "track allocation failed",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    /// Moves a track to `to_index` (0-based engine table index) with
    /// one undo entry restoring the previous order.
    pub fn move_track(&self, id: u32, to_index: usize) -> bool {
        let _project_transaction = self
            .project_transaction
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.engine_opt()
            .is_some_and(|engine| engine.move_track(id, to_index))
    }

    pub fn remove_track(&self, id: u32) -> bool {
        // Input-assignment setters validate against this same graph while
        // holding the project transaction. Serialize removal so a route cannot
        // be published for a track that disappears between validation and commit.
        let _project_transaction = self
            .project_transaction
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Snapshot the track's region ids before removal so their
        // hitpoint mirror rows can be purged after success.
        let removed_region_ids: Vec<u32> =
            serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
                .ok()
                .and_then(|layout| {
                    layout
                        .as_array()?
                        .iter()
                        .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(id)))
                        .and_then(|track| track.get("regions"))
                        .and_then(serde_json::Value::as_array)
                        .map(|regions| {
                            regions
                                .iter()
                                .filter_map(|region| {
                                    region.get("id").and_then(serde_json::Value::as_u64)
                                })
                                .filter_map(|region_id| u32::try_from(region_id).ok())
                                .collect()
                        })
                })
                .unwrap_or_default();
        let removed = self.engine_opt().is_some_and(|e| e.remove_track(id));
        if !removed {
            return false;
        }
        for region_id in &removed_region_ids {
            let _ = self.purge_region_hitpoints(*region_id);
        }
        let _ = self.purge_track_clip_controller_events(id);
        if let Ok(mut followers) = self.chord_follow_tracks.lock() {
            followers.retain(|row| row.track_id != id);
        }
        if let Ok(mut visuals) = self.track_visuals.lock() {
            visuals.retain(|row| row.track_id != id);
        }
        if let Ok(mut modes) = self.input_monitor_modes.lock() {
            modes.retain(|row| row.track_id != id);
        }
        if let Ok(mut rows) = self.deactivated_tracks.lock() {
            rows.retain(|row| row.track_id != id);
        }
        let mut detached_cues = Vec::new();
        let mut restore_main_monitor = false;
        if let Ok(mut control_room) = self.control_room.lock() {
            for cue in &mut control_room.cues {
                if cue.bus_track_id == Some(id) {
                    detached_cues.push(cue.id);
                    cue.bus_track_id = None;
                }
            }
            if control_room
                .active_cue
                .is_some_and(|cue_id| detached_cues.contains(&cue_id))
            {
                control_room.active_cue = None;
                restore_main_monitor = true;
            }
        }
        if self.engine_opt().is_some() {
            let handle = self.control_room_handle();
            for cue_id in detached_cues {
                // Clearing the bus target needs no track-list lookup: the
                // native setter only validated non-zero targets.
                let _ = unsafe {
                    crate::control_room_runtime::hirari_control_room_set_cue_bus(handle, cue_id, 0)
                };
            }
            if restore_main_monitor {
                let _ = unsafe {
                    crate::control_room_runtime::hirari_control_room_select_cue(handle, 0)
                };
            }
        }
        if let Ok(mut aux_ids) = self.aux_track_ids.lock() {
            if aux_ids.remove(&id) {
                if let Some(engine) = self.engine_opt() {
                    engine.mark_project_layout_changed();
                }
            }
        }
        if let Ok(mut assignments) = self.audio_input_assignments.lock() {
            assignments.retain(|assignment| assignment.track_id != id);
        }
        if let Ok(mut patterns) = self.step_sequencer_patterns.lock() {
            patterns.retain(|pattern| pattern.track_id != id);
        }
        // Round-11 A4 follow-up: drop macro/MIDI-learn mappings that target
        // plugins on the removed track (helper lives with the plugin
        // wrappers; `macro:N` MIDI-learn targets are preserved there).
        self.purge_mappings_for_removed_track(id);
        if let Ok(mut stacks) = self.track_stacks.lock() {
            for stack in stacks.iter_mut() {
                stack.member_track_ids.retain(|member| *member != id);
            }
            stacks.retain(|stack| !stack.member_track_ids.is_empty());
        }
        if let Ok(mut bases) = self.track_stack_base_volumes.lock() {
            bases.remove(&id);
        }
        let _ = self.apply_track_stack_gains();
        true
    }
    pub fn remove_track_diagnostic_json(&self, id: u32) -> String {
        if self.engine_none() {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "engine_unavailable",
                    "audio engine unavailable",
                )
                .retryable(true),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if self.remove_track(id) {
            return format!("{{\"ok\":true,\"track_id\":{id}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                "track removal rejected",
            )
            .object(format!("track:{id}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    pub fn set_track_name(&self, id: u32, name: &str) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.set_track_name(id, name))
    }

    pub fn set_track_name_diagnostic_json(&self, id: u32, name: &str) -> String {
        if id == 0 || name.trim().is_empty() || name.contains('\0') || name.len() > 256 {
            let error = crate::bridge_error::BridgeError::new(
                "invalid_track_name",
                "track id or name is invalid",
            )
            .object(format!("track:{id}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if engine.set_track_name(id, name) {
            return format!("{{\"ok\":true,\"track_id\":{id}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                "track rename was rejected",
            )
            .object(format!("track:{id}"))
            .at_generation(self.project_generation())
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    // --- Track visuals (packed color + hide) ---
    //
    // A track opts into a color with `set_track_color` (packed
    // `0x00RRGGBB`; anything above `MAX_TRACK_COLOR` is refused) and into
    // being hidden with `set_track_hidden`. Both attributes are carried
    // on the document track (`ProjectTrack::color` skip-if-none,
    // `hidden` skip-if-false, so legacy files are byte-identical) via
    // the sorted mirror table below, overlaid at save and restored with
    // native-id remapping at load — the `TrackChordFollowContract`
    // precedent. The native engine owns no such fields (the layout JSON
    // carries neither, exactly like `follow_chord_track`), so this is
    // purely a control-plane mirror: hide has no engine behavior change
    // in this wave, and arrange filtering is the later UI wave.

    fn track_visual_track_exists(&self, track_id: u32) -> bool {
        if track_id == 0 {
            return false;
        }
        let Ok(layout) =
            serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return false;
        };
        layout.as_array().is_some_and(|tracks| {
            tracks.iter().any(|track| {
                track.get("id").and_then(serde_json::Value::as_u64)
                    == Some(u64::from(track_id))
            })
        })
    }

    pub fn track_visuals_json(&self) -> String {
        self.track_visuals
            .lock()
            .ok()
            .and_then(|rows| serde_json::to_string(&*rows).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Restores the visual table from document tracks at load/rollback
    /// time. Rows are canonicalized to sorted, unique, non-default rows
    /// (a row carrying neither a color nor `hidden` is dropped).
    pub fn restore_track_visuals_json(&self, snapshot: &str) -> bool {
        let Ok(mut rows) =
            serde_json::from_str::<Vec<crate::project_contracts::TrackVisualContract>>(
                snapshot,
            )
        else {
            return false;
        };
        if rows.len() > 4096 {
            return false;
        }
        let mut ids = HashSet::new();
        if rows
            .iter()
            .any(|row| row.validate().is_err() || !ids.insert(row.track_id))
        {
            return false;
        }
        rows.retain(|row| row.color.is_some() || row.hidden);
        rows.sort_by_key(|row| row.track_id);
        let Ok(mut current) = self.track_visuals.lock() else {
            return false;
        };
        *current = rows;
        true
    }

    pub fn track_color(&self, track_id: u32) -> Option<u32> {
        self.track_visuals.lock().ok().and_then(|rows| {
            rows.iter()
                .find(|row| row.track_id == track_id)
                .and_then(|row| row.color)
        })
    }

    pub fn track_hidden(&self, track_id: u32) -> bool {
        self.track_visuals.lock().is_ok_and(|rows| {
            rows.iter()
                .any(|row| row.track_id == track_id && row.hidden)
        })
    }

    fn set_track_color_checked(
        &self,
        track_id: u32,
        color: u32,
    ) -> Result<(), &'static str> {
        if track_id == 0 {
            return Err("invalid_track_id");
        }
        if color > crate::project_contracts::MAX_TRACK_COLOR {
            return Err("invalid_track_color");
        }
        if !self.track_visual_track_exists(track_id) {
            return Err("track_not_found");
        }
        let Ok(mut rows) = self.track_visuals.lock() else {
            return Err("track_visual_state_unavailable");
        };
        if let Some(row) = rows.iter_mut().find(|row| row.track_id == track_id) {
            row.color = Some(color);
        } else {
            rows.push(crate::project_contracts::TrackVisualContract {
                track_id,
                color: Some(color),
                hidden: false,
            });
            rows.sort_by_key(|row| row.track_id);
        }
        Ok(())
    }
}
