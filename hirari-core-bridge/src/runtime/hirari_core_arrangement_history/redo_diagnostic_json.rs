

impl HirariCore {


    pub fn redo(&self) {
        if let Some(e) = self.engine_opt() {
            if e.get_redo_count() == 0 {
                // Sequential locks + poison parity (round-35 P3,
                // batch 410): entry returns to redo unless
                // install+push both landed.
                let popped = self
                    .chord_redo_history
                    .lock()
                    .ok()
                    .and_then(|mut redo| redo.pop());
                if let Some(entry) = popped {
                    let mut installed = false;
                    if let Ok(mut chords) = self.chord_track.lock() {
                        *chords = entry.after.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut history) = self.chord_history.lock() {
                            history.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        if let Ok(mut redo) = self.chord_redo_history.lock() {
                            redo.push(entry);
                        }
                    }
                }
                // Sequential locks (pop, drop guard, install, push):
                // the previous nesting inverted undo()'s lock order
                // (redo→markers→history vs history→markers→redo).
                // Poison parity (round-35 P3): entry returns to redo
                // unless install+push both landed.
                let popped = self
                    .marker_redo_history
                    .lock()
                    .ok()
                    .and_then(|mut redo| redo.pop());
                if let Some(entry) = popped {
                    let mut installed = false;
                    if let Ok(mut markers) = self.markers.lock() {
                        *markers = entry.after.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut history) = self.marker_history.lock() {
                            history.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        if let Ok(mut redo) = self.marker_redo_history.lock() {
                            redo.push(entry);
                        }
                    }
                }
                // Batch 483: key-event single pop (depth-0 path).
                let popped = self
                    .key_event_redo_history
                    .lock()
                    .ok()
                    .and_then(|mut redo| redo.pop());
                if let Some(entry) = popped {
                    let mut installed = false;
                    if let Ok(mut events) = self.key_signature_events.lock() {
                        *events = entry.after.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut history) = self.key_event_history.lock() {
                            history.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        if let Ok(mut redo) = self.key_event_redo_history.lock() {
                            redo.push(entry);
                        }
                    }
                }
                // Batch 573: repeat-section single pop (depth-0 path).
                let popped = self
                    .repeat_section_redo_history
                    .lock()
                    .ok()
                    .and_then(|mut redo| redo.pop());
                if let Some(entry) = popped {
                    let mut installed = false;
                    if let Ok(mut events) = self.repeat_sections.lock() {
                        *events = entry.after.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut history) = self.repeat_section_history.lock() {
                            history.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        if let Ok(mut redo) = self.repeat_section_redo_history.lock() {
                            redo.push(entry);
                        }
                    }
                }
                // Batch 603: drum-lane single pop (depth-0 path).
                let popped = self
                    .drum_lane_redo_history
                    .lock()
                    .ok()
                    .and_then(|mut redo| redo.pop());
                if let Some(entry) = popped {
                    let mut installed = false;
                    if let Ok(mut events) = self.drum_lane_names.lock() {
                        *events = entry.after.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut history) = self.drum_lane_history.lock() {
                            history.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        if let Ok(mut redo) = self.drum_lane_redo_history.lock() {
                            redo.push(entry);
                        }
                    }
                }
                if let Ok(mut redo) = self.comping_redo_history.lock() {
                    if redo
                        .last()
                        .is_some_and(|entry| entry.native_undo_depth.is_none_or(|depth| depth == 0))
                    {
                        if let Some(entry) = redo.pop() {
                            let restored = self.restore_comping_snapshot_json(
                                &serde_json::to_string(&entry.after).unwrap_or_default(),
                            );
                            if restored {
                                if let Ok(mut history) = self.comping_history.lock() {
                                    history.push(entry);
                                }
                            } else {
                                redo.push(entry);
                            }
                        }
                    }
                }
                // Batch 574: keep the engine jump window in sync.
                self.publish_repeat_sections_to_engine();
                return;
            }
            let (applied, _) = self.apply_native_history_with_midi_authoring(true);
            if !applied {
                return;
            }
            let depth_after = e.get_undo_count();
            let _ = self.redo_comping_history_at_native_depth(depth_after);
            if let Ok(history) = self.chord_history.lock() {
                if let Some(entry) = history
                    .iter()
                    .find(|entry| entry.depth_after == depth_after)
                {
                    if let Ok(mut chords) = self.chord_track.lock() {
                        *chords = entry.after.clone();
                    }
                }
            }
            let _ = self.redo_marker_history_at_native_depth(depth_after);
            let _ = self.redo_key_event_history_at_native_depth(depth_after);
            let _ = self.redo_repeat_section_history_at_native_depth(depth_after);
            let _ = self.redo_drum_lane_history_at_native_depth(depth_after);
            // Batch 574: keep the engine jump window in sync.
            self.publish_repeat_sections_to_engine();
        }
    }

    pub fn redo_diagnostic_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let before = engine.get_redo_count();
        if before == 0 {
            // Sequential locks + poison parity (round-35 P3, batch 410).
            let popped = self
                .chord_redo_history
                .lock()
                .ok()
                .and_then(|mut redo| redo.pop());
            if let Some(entry) = popped {
                let mut installed = false;
                if let Ok(mut chords) = self.chord_track.lock() {
                    *chords = entry.after.clone();
                    installed = true;
                }
                let mut pushed = false;
                if installed {
                    if let Ok(mut history) = self.chord_history.lock() {
                        history.push(entry.clone());
                        pushed = true;
                    }
                }
                if !pushed {
                    if let Ok(mut redo) = self.chord_redo_history.lock() {
                        redo.push(entry);
                    }
                    return serde_json::json!({
                        "ok": false,
                        "code": "chord_redo_restore_failed",
                        "retryable": true,
                        "redo_depth": 0,
                    })
                    .to_string();
                }
                return serde_json::json!({"ok": true, "operation": "redo", "domain": "chord_track"}).to_string();
            }
            // Sequential locks + poison parity (round-35 P3),
            // mirroring the comping twin below.
            let popped = self
                .marker_redo_history
                .lock()
                .ok()
                .and_then(|mut redo| redo.pop());
            if let Some(entry) = popped {
                let mut installed = false;
                if let Ok(mut markers) = self.markers.lock() {
                    *markers = entry.after.clone();
                    installed = true;
                }
                let mut pushed = false;
                if installed {
                    if let Ok(mut history) = self.marker_history.lock() {
                        history.push(entry.clone());
                        pushed = true;
                    }
                }
                if !pushed {
                    if let Ok(mut redo) = self.marker_redo_history.lock() {
                        redo.push(entry);
                    }
                    return serde_json::json!({
                        "ok": false,
                        "code": "marker_redo_restore_failed",
                        "retryable": true,
                        "redo_depth": 0,
                    })
                    .to_string();
                }
                return serde_json::json!({"ok": true, "operation": "redo", "domain": "markers"}).to_string();
            }
            // Batch 483: key-event single pop (depth-0 path).
            let popped = self
                .key_event_redo_history
                .lock()
                .ok()
                .and_then(|mut redo| redo.pop());
            if let Some(entry) = popped {
                let mut installed = false;
                if let Ok(mut events) = self.key_signature_events.lock() {
                    *events = entry.after.clone();
                    installed = true;
                }
                let mut pushed = false;
                if installed {
                    if let Ok(mut history) = self.key_event_history.lock() {
                        history.push(entry.clone());
                        pushed = true;
                    }
                }
                if !pushed {
                    if let Ok(mut redo) = self.key_event_redo_history.lock() {
                        redo.push(entry);
                    }
                    return serde_json::json!({
                        "ok": false,
                        "code": "key_event_redo_restore_failed",
                        "retryable": true,
                        "redo_depth": 0,
                    })
                    .to_string();
                }
                return serde_json::json!({"ok": true, "operation": "redo", "domain": "key_signatures"}).to_string();
            }
            // Batch 573: repeat-section single pop (depth-0 path).
            let popped = self
                .repeat_section_redo_history
                .lock()
                .ok()
                .and_then(|mut redo| redo.pop());
            if let Some(entry) = popped {
                let mut installed = false;
                if let Ok(mut events) = self.repeat_sections.lock() {
                    *events = entry.after.clone();
                    installed = true;
                }
                let mut pushed = false;
                if installed {
                    if let Ok(mut history) = self.repeat_section_history.lock() {
                        history.push(entry.clone());
                        pushed = true;
                    }
                }
                if !pushed {
                    if let Ok(mut redo) = self.repeat_section_redo_history.lock() {
                        redo.push(entry);
                    }
                    return serde_json::json!({
                        "ok": false,
                        "code": "repeat_section_redo_restore_failed",
                        "retryable": true,
                        "redo_depth": 0,
                    })
                    .to_string();
                }
                self.publish_repeat_sections_to_engine();
                return serde_json::json!({"ok": true, "operation": "redo", "domain": "repeat_sections"}).to_string();
            }
            // Batch 603: drum-lane single pop (depth-0 path).
            let popped = self
                .drum_lane_redo_history
                .lock()
                .ok()
                .and_then(|mut redo| redo.pop());
            if let Some(entry) = popped {
                let mut installed = false;
                if let Ok(mut events) = self.drum_lane_names.lock() {
                    *events = entry.after.clone();
                    installed = true;
                }
                let mut pushed = false;
                if installed {
                    if let Ok(mut history) = self.drum_lane_history.lock() {
                        history.push(entry.clone());
                        pushed = true;
                    }
                }
                if !pushed {
                    if let Ok(mut redo) = self.drum_lane_redo_history.lock() {
                        redo.push(entry);
                    }
                    return serde_json::json!({
                        "ok": false,
                        "code": "drum_lane_redo_restore_failed",
                        "retryable": true,
                        "redo_depth": 0,
                    })
                    .to_string();
                }
                return serde_json::json!({"ok": true, "operation": "redo", "domain": "drum_lanes"}).to_string();
            }
            if let Ok(mut redo) = self.comping_redo_history.lock() {
                if redo
                    .last()
                    .is_some_and(|entry| entry.native_undo_depth.is_none_or(|depth| depth == 0))
                {
                    if let Some(entry) = redo.pop() {
                        let restored = self.restore_comping_snapshot_json(
                            &serde_json::to_string(&entry.after).unwrap_or_default(),
                        );
                        if !restored {
                            redo.push(entry);
                            return serde_json::json!({
                                "ok": false,
                                "code": "comping_redo_restore_failed",
                                "retryable": true,
                                "redo_depth": 0,
                            })
                            .to_string();
                        }
                        if let Ok(mut history) = self.comping_history.lock() {
                            history.push(entry);
                        }
                        return serde_json::json!({"ok": true, "operation": "redo", "domain": "comping"}).to_string();
                    }
                }
            }
            return serde_json::json!({
                "ok": false,
                "code": "redo_history_empty",
                "retryable": false,
                "redo_depth": 0,
            })
            .to_string();
        }
        let (applied, authoring_synced) = self.apply_native_history_with_midi_authoring(true);
        if !applied {
            return serde_json::json!({
                "ok": false,
                "code": "redo_history_empty",
                "retryable": false,
                "redo_depth": before,
            })
            .to_string();
        }
        let depth_after_native = engine.get_undo_count();
        if !self.redo_comping_history_at_native_depth(depth_after_native) {
            return serde_json::json!({
                "ok": false,
                "code": "comping_redo_restore_failed",
                "retryable": true,
                "undo_depth": depth_after_native,
            })
            .to_string();
        }
        // Chord find-restore with failure detection (round-35 P3),
        // mirroring the undo twin above.
        let chord_entry = self.chord_history.lock().ok().and_then(|history| {
            let depth_after = engine.get_undo_count();
            history
                .iter()
                .find(|entry| entry.depth_after == depth_after)
                .cloned()
        });
        if let Some(entry) = chord_entry {
            match self.chord_track.lock() {
                Ok(mut chords) => {
                    *chords = entry.after.clone();
                }
                Err(_) => {
                    return serde_json::json!({
                        "ok": false,
                        "code": "chord_redo_restore_failed",
                        "retryable": true,
                        "undo_depth": depth_after_native,
                    })
                    .to_string();
                }
            }
        }
        if !self.redo_marker_history_at_native_depth(depth_after_native) {
            return serde_json::json!({
                "ok": false,
                "code": "marker_redo_restore_failed",
                "retryable": true,
                "undo_depth": depth_after_native,
            })
            .to_string();
        }
        if !self.redo_key_event_history_at_native_depth(depth_after_native) {
            return serde_json::json!({
                "ok": false,
                "code": "key_event_redo_restore_failed",
                "retryable": true,
                "undo_depth": depth_after_native,
            })
            .to_string();
        }
        if !self.redo_repeat_section_history_at_native_depth(depth_after_native) {
            return serde_json::json!({
                "ok": false,
                "code": "repeat_section_redo_restore_failed",
                "retryable": true,
                "undo_depth": depth_after_native,
            })
            .to_string();
        }
        if !self.redo_drum_lane_history_at_native_depth(depth_after_native) {
            return serde_json::json!({
                "ok": false,
                "code": "drum_lane_redo_restore_failed",
                "retryable": true,
                "undo_depth": depth_after_native,
            })
            .to_string();
        }
        if !authoring_synced {
            return serde_json::json!({
                "ok": false,
                "code": "midi_authoring_sync_failed",
                "retryable": false,
                "undo_depth": depth_after_native,
            })
            .to_string();
        }
        serde_json::json!({"ok": true, "operation": "redo"}).to_string()
    }

    pub fn undo_depth(&self) -> u32 {
        self.engine_opt()
            .map_or(0, |engine| engine.get_undo_count())
    }

    pub fn redo_depth(&self) -> u32 {
        self.engine_opt()
            .map_or(0, |engine| engine.get_redo_count())
    }

    /// Name of the step `undo()` would revert (the undo-stack top), or
    /// empty when nothing is undoable. Read-only.
    pub fn undo_top_name(&self) -> String {
        if self.undo_state == 0 {
            return String::new();
        }
        unsafe {
            crate::undo_transaction::hirari_undo_manager_top_entry_name(
                self.undo_state as *const std::ffi::c_void,
                false,
            )
        }
    }

    /// Name of the step `redo()` would replay (the redo-stack top), or
    /// empty when nothing is redoable. Read-only.
    pub fn redo_top_name(&self) -> String {
        if self.undo_state == 0 {
            return String::new();
        }
        unsafe {
            crate::undo_transaction::hirari_undo_manager_top_entry_name(
                self.undo_state as *const std::ffi::c_void,
                true,
            )
        }
    }

    /// Read-only listing of the whole undo/redo history for the history
    /// panel: every committed entry in chronological order (undo stack,
    /// then the redoable future steps in replay order), the cursor
    /// (`current_index = undo_depth - 1`, so `-1` before the first step),
    /// and both depths. Each entry carries the name the transaction
    /// system recorded; `timestamp_ms` is present only where the stack
    /// stores one — standalone actions record the manager's monotonic
    /// milliseconds (elapsed since its clock origin, not wall-clock),
    /// while transaction entries store no timestamp and omit the field
    /// rather than borrowing a member action's time. An open transaction
    /// is flagged, never listed. Pure read: mutates, records, and
    /// replays nothing.
    pub fn undo_history_json(&self) -> String {
        if self.undo_state == 0 {
            return serde_json::json!({
                "ok": false,
                "code": "engine_unavailable",
                "retryable": true,
                "entries": [],
                "current_index": -1,
                "undo_depth": 0,
                "redo_depth": 0,
                "transaction_active": false,
            })
            .to_string();
        }
        let Some(listing) = (unsafe {
            crate::undo_transaction::hirari_undo_manager_history_listing(
                self.undo_state as *const std::ffi::c_void,
            )
        }) else {
            return serde_json::json!({
                "ok": false,
                "code": "engine_unavailable",
                "retryable": true,
                "entries": [],
                "current_index": -1,
                "undo_depth": 0,
                "redo_depth": 0,
                "transaction_active": false,
            })
            .to_string();
        };
        let entries: Vec<serde_json::Value> = listing
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let mut value = serde_json::json!({
                    "index": index,
                    "name": entry.name,
                });
                if let Some(timestamp_ms) = entry.timestamp_ms {
                    value["timestamp_ms"] = serde_json::json!(timestamp_ms);
                }
                value
            })
            .collect();
        serde_json::json!({
            "ok": true,
            "entries": entries,
            "current_index": listing.undo_depth as i64 - 1,
            "undo_depth": listing.undo_depth,
            "redo_depth": listing.redo_depth,
            "transaction_active": listing.transaction_active,
        })
        .to_string()
    }

    pub fn start_render(&self) {
        let path = std::env::temp_dir().join("hirari_master.wav");
        let Some(path_str) = path.to_str() else {
            report_hirari_log(0, "Render failed: output path is not valid UTF-8");
            return;
        };
        let Some(engine) = self.engine_opt() else {
            return;
        };
        if engine.bounce_project(path_str, 0) {
            report_hirari_log(2, &format!("Render completed: {}", path_str));
        } else {
            report_hirari_log(0, &format!("Render failed: {}", path_str));
        }
    }

    pub fn start_render_async(&self) -> bool {
        let path = std::env::temp_dir().join("hirari_master.wav");
        self.start_render_async_to(path.to_string_lossy().as_ref())
    }

    /// Starts an asynchronous render using an explicit output path. UI and
    /// concurrent callers should prefer this method over the legacy
    /// environment-based entry point so parallel renders cannot collide.
    pub fn start_render_async_to(&self, path: &str) -> bool {
        self.start_render_async_to_format(path, 0)
    }

    pub fn start_render_async_to_format(&self, path: &str, format: u32) -> bool {
        if !is_wav_output_path(path) {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        engine.bounce_project_async(path, format)
    }

    pub fn start_render_diagnostic_json(&self, path: &str) -> String {
        if !is_wav_output_path(path) {
            let result = crate::bridge_error::BridgeError::new(
                "invalid_render_path",
                "render output must be a supported WAV path",
            );
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if engine.bounce_project_async(path, 0) {
            return format!(
                "{{\"ok\":true,\"operation\":\"start_render\",\"path\":{}}}",
                serde_json::to_string(path).unwrap_or_default()
            );
        } else {
            crate::bridge_error::BridgeError::new(
                "render_rejected",
                "render could not be scheduled",
            )
            .retryable(true)
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    /// Returns the native bounce state and progress when the bridge is alive.
    /// `None` is intentionally distinct from a valid idle/zero-progress state.
    pub fn get_bounce_status(&self) -> Option<(u32, f32)> {
        self.bounce_snapshot()
            .map(|snapshot| (snapshot.state, snapshot.progress))
    }

    /// Returns render state even when the native progress provider cannot
    /// produce a finite value. This keeps an indeterminate render distinct
    /// from a disconnected engine.
    pub fn bounce_snapshot(&self) -> Option<BounceSnapshot> {
        let engine = self.engine_opt()?;
        let (progress, progress_available) =
            normalize_bounce_progress(engine.get_bounce_progress());
        Some(BounceSnapshot {
            state: engine.get_bounce_state(),
            progress,
            progress_available,
        })
    }

    pub fn cancel_render(&self) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.cancel_bounce())
    }

    pub fn cancel_render_diagnostic_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if engine.cancel_bounce() {
            return "{\"ok\":true,\"operation\":\"cancel_render\"}".to_owned();
        } else {
            crate::bridge_error::BridgeError::new(
                "render_not_active",
                "no active render accepted cancellation",
            )
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    /// Auto-mix gain staging. The target is the equal-power headroom for the
    /// current track count, every non-bus fader moves 20% of the way toward
    /// it, and the result stays inside the unity fader range.
    pub fn apply_auto_mixing(&self) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Ok(tracks) = serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return false;
        };
        let Some(tracks) = tracks.as_array() else {
            return false;
        };
        if tracks.is_empty() {
            return false;
        }
        let target = 1.0 / (tracks.len() as f32).sqrt();
        for track in tracks {
            let Some(id) = track.get("id").and_then(serde_json::Value::as_u64) else {
                continue;
            };
            if track.get("type").and_then(serde_json::Value::as_str) == Some("Bus") {
                continue;
            }
            let Some(current) = track.get("volume").and_then(serde_json::Value::as_f64) else {
                continue;
            };
            let next = (current as f32 * 0.8 + target * 0.2).clamp(0.0, 1.0);
            let _ = engine.set_track_volume(id as u32, next);
        }
        true
    }

    pub fn execute_auto_mixing(&self) {
        self.apply_auto_mixing();
    }
    pub fn execute_auto_arrangement(&self) {
        if let Some(e) = self.engine_opt() {
            let _ = e.execute_auto_arrangement();
        }
    }
}
