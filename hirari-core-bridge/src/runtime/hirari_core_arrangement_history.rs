pub(crate) type MidiTransactionBaseline = (
    u32,
    Vec<MidiNoteContract>,
    HashMap<(u32, u32, u8, u64), u16>,
);

/// Captures authoring state lazily for any native transaction that contains a
/// MIDI mutation. Operation-name allowlists cannot cover future or plugin-driven
/// transaction names, and the baseline must predate the first native publish.
pub(crate) fn ensure_midi_transaction_baseline(
    engine: &crate::AudioEngine,
    pending: &mut Option<MidiTransactionBaseline>,
    notes: &[MidiNoteContract],
    rates: &HashMap<(u32, u32, u8, u64), u16>,
) {
    if pending.is_none() && engine.is_undo_transaction_active() {
        *pending = Some((engine.get_undo_count(), notes.to_vec(), rates.clone()));
    }
}

impl HirariCore {
    /// Replay native history and reconcile MIDI authoring state without a
    /// writer-visible gap. Authoring locks precede the edit gate, matching the
    /// publication/reset order; native callbacks deliberately do not reacquire
    /// the gate while this proof is alive.
    fn apply_native_history_with_midi_authoring(&self, redo: bool) -> (bool, bool) {
        let Some(engine) = self.engine_opt() else {
            return (false, false);
        };
        let Ok(mut pending) = self.midi_note_transaction_before.lock() else {
            return (false, false);
        };
        let Ok(mut metadata) = self.scheduled_midi_notes.lock() else {
            return (false, false);
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return (false, false);
        };
        let Ok(mut history) = self.midi_lyric_history.lock() else {
            return (false, false);
        };
        let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
        let native_entry_id = engine.undo_top_entry_id(redo);
        let applied = if redo {
            engine.redo_with_midi_gate(&gate)
        } else {
            engine.undo_with_midi_gate(&gate)
        };
        if !applied {
            return (false, false);
        }
        if !engine.is_undo_transaction_active() {
            pending.take();
        }
        let authoring_synced = Self::reconcile_midi_authoring_after_history_locked(
            engine,
            native_entry_id,
            redo,
            &mut metadata,
            &mut rates,
            &mut history,
        );
        (true, authoring_synced)
    }

    fn undo_comping_history_at_native_depth(&self, depth: u32) -> bool {
        let mut group = Vec::new();
        if let Ok(mut history) = self.comping_history.lock() {
            while history
                .last()
                .is_some_and(|entry| entry.native_undo_depth == Some(depth))
            {
                if let Some(entry) = history.pop() {
                    group.push(entry);
                }
            }
        }
        if group.is_empty() {
            return true;
        }
        let target = &group
            .last()
            .expect("non-empty comping history group")
            .before;
        let restored =
            self.restore_comping_snapshot_json(&serde_json::to_string(target).unwrap_or_default());
        if !restored {
            if let Ok(mut history) = self.comping_history.lock() {
                history.extend(group.into_iter().rev());
            }
            return false;
        }
        if let Ok(mut redo) = self.comping_redo_history.lock() {
            redo.extend(group);
        }
        true
    }

    fn redo_comping_history_at_native_depth(&self, depth: u32) -> bool {
        let mut group = Vec::new();
        if let Ok(mut redo) = self.comping_redo_history.lock() {
            while redo
                .last()
                .is_some_and(|entry| entry.native_undo_depth == Some(depth))
            {
                if let Some(entry) = redo.pop() {
                    group.push(entry);
                }
            }
        }
        if group.is_empty() {
            return true;
        }
        let target = &group.last().expect("non-empty comping redo group").after;
        let restored =
            self.restore_comping_snapshot_json(&serde_json::to_string(target).unwrap_or_default());
        if !restored {
            if let Ok(mut redo) = self.comping_redo_history.lock() {
                redo.extend(group.into_iter().rev());
            }
            return false;
        }
        if let Ok(mut history) = self.comping_history.lock() {
            history.extend(group);
        }
        true
    }

    pub fn undo(&self) {
        if let Some(e) = self.engine_opt() {
            if e.get_undo_count() == 0 {
                if let Ok(mut history) = self.chord_history.lock() {
                    if let Some(entry) = history.pop() {
                        if let Ok(mut chords) = self.chord_track.lock() {
                            *chords = entry.before.clone();
                        }
                        if let Ok(mut redo) = self.chord_redo_history.lock() {
                            redo.push(entry);
                        }
                    }
                }
                if let Ok(mut history) = self.comping_history.lock() {
                    if history
                        .last()
                        .is_some_and(|entry| entry.native_undo_depth.is_none_or(|depth| depth == 0))
                    {
                        if let Some(entry) = history.pop() {
                            let restored = self.restore_comping_snapshot_json(
                                &serde_json::to_string(&entry.before).unwrap_or_default(),
                            );
                            if restored {
                                if let Ok(mut redo) = self.comping_redo_history.lock() {
                                    redo.push(entry);
                                }
                            } else {
                                // Restore failed: the entry must stay on
                                // the undo stack, not move to redo as if
                                // the undo had happened.
                                history.push(entry);
                            }
                        }
                    }
                }
                return;
            }
            let depth_before = e.get_undo_count();
            let (applied, _) = self.apply_native_history_with_midi_authoring(false);
            if !applied {
                return;
            }
            let _ = self.undo_comping_history_at_native_depth(depth_before);
            if let Ok(history) = self.chord_history.lock() {
                if let Some(entry) = history
                    .iter()
                    .find(|entry| entry.depth_after == depth_before)
                {
                    if let Ok(mut chords) = self.chord_track.lock() {
                        *chords = entry.before.clone();
                    }
                }
            }
        }
    }

    /// Drops the authoring half of an unfinished MIDI transaction after a
    /// project/history reset has discarded its native callbacks.
    pub(crate) fn reset_midi_authoring_transaction(&self) {
        if let Ok(mut pending) = self.midi_note_transaction_before.lock() {
            pending.take();
        }
    }

    pub fn begin_undo_transaction(&self, name: &str) {
        let Some(engine) = self.engine_opt() else {
            return;
        };
        // The native manager rolls back an unfinished transaction when a new
        // one begins. Restore the matching authoring baseline first, otherwise
        // the replacement transaction would capture already-mutated metadata.
        let Ok(pending) = self.midi_note_transaction_before.lock() else {
            return;
        };
        let authoring_transaction_active = pending.is_some();
        let native_transaction_active = engine.is_undo_transaction_active();
        drop(pending);
        if authoring_transaction_active {
            if native_transaction_active {
                if !self.abort_undo_transaction() {
                    return;
                }
            } else {
                // A project/history reset can clear the native transaction
                // without walking through this authoring layer. Do not let its
                // stale baseline make later edits look permanently grouped.
                self.reset_midi_authoring_transaction();
            }
        }
        let tracks_midi_metadata = matches!(
            name,
            "Edit MIDI Notes"
                | "Import MIDI"
                | "Import MusicXML Score"
                | "Split Region"
                | "Split Selected Clips"
                | "Split Clips With Crossfade"
                | "Split Regions At Silence"
                | "Move Region"
                | "Move Region Between Tracks"
                | "Move Region Sync Group"
                | "Move Selected Clips"
                | "Duplicate Region"
                | "Duplicate Selected Clips"
                | "Paste Clips"
                | "Remove Region"
                | "Remove Selected Clips"
                | "Arrange Flatten"
                | "Arrange Section Move"
                | "Arrange Section Delete"
                | "Arrange Section Repeat"
                | "Arrange Section Copy"
        );
        if tracks_midi_metadata {
            // Keep the same pending -> notes -> rates -> history order used by
            // MIDI mutations. A failed capture must not start a native
            // transaction whose authoring state cannot later be restored.
            let Ok(mut pending) = self.midi_note_transaction_before.lock() else {
                return;
            };
            let Ok(notes) = self.scheduled_midi_notes.lock() else {
                return;
            };
            let Ok(rates) = self.midi_vibrato_rates.lock() else {
                return;
            };
            *pending = Some((engine.get_undo_count(), notes.clone(), rates.clone()));
        }
        engine.begin_undo_transaction(name);
    }

    pub fn end_undo_transaction(&self) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Ok(mut pending) = self.midi_note_transaction_before.lock() else {
            return false;
        };
        let Some((_, before, before_rates)) = pending.clone() else {
            return engine.end_undo_transaction();
        };
        // Clearing native history also clears its active transaction. Do not
        // manufacture a standalone undo entry after that reset: it would have
        // no matching authoring sidecar and could not restore the lyric edit.
        if !engine.is_undo_transaction_active() {
            pending.take();
            return false;
        }
        let Ok(notes) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let Ok(mut history) = self.midi_lyric_history.lock() else {
            return false;
        };
        let after = notes.clone();
        let after_rates = rates.clone();
        let metadata_changed = before != after || before_rates != after_rates;
        if metadata_changed {
            // A metadata-only transaction has no native callback to make it
            // undoable. Replay the current realtime snapshot before closing
            // the group; this does not add another user-visible undo step.
            let Some(snapshot) = engine.midi_notes_snapshot_checked() else {
                drop(history);
                drop(rates);
                drop(notes);
                drop(pending);
                let _ = self.abort_undo_transaction();
                return false;
            };
            if !engine.replace_midi_notes_force_undo(snapshot) {
                drop(history);
                drop(rates);
                drop(notes);
                drop(pending);
                let _ = self.abort_undo_transaction();
                return false;
            }
        }
        let (ended, native_entry_id) = engine.end_undo_transaction_with_entry_id();
        pending.take();
        // Registration and transaction commit return their exact identities.
        // Never infer ownership from the current stack top: another operation
        // may have been recorded between the authoring edit and this commit.
        if metadata_changed && native_entry_id != 0 {
            let live_native_entry_ids = engine.undo_live_entry_ids();
            push_midi_history_entry(
                &mut history,
                native_entry_id,
                before,
                after,
                before_rates,
                after_rates,
                &live_native_entry_ids,
            );
        }
        ended
    }

    pub fn abort_undo_transaction(&self) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Ok(mut pending) = self.midi_note_transaction_before.lock() else {
            return false;
        };
        let Ok(mut notes) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let Ok(mut history) = self.midi_lyric_history.lock() else {
            return false;
        };
        let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
        if !engine.abort_undo_transaction_with_midi_gate(&gate) {
            // A history/project reset discards the native rollback callbacks.
            // The edit is no longer undoable, but its stale authoring baseline
            // must not make subsequent edits look permanently transactional.
            if !engine.is_undo_transaction_active() {
                pending.take();
                let live_native_entry_ids = engine.undo_live_entry_ids();
                crate::prune_midi_history_entries(&mut history, &live_native_entry_ids);
            }
            return false;
        }
        if let Some((_, before, before_vibrato_rates)) = pending.take() {
            *notes = before;
            *rates = before_vibrato_rates;
        }
        let live_native_entry_ids = engine.undo_live_entry_ids();
        crate::prune_midi_history_entries(&mut history, &live_native_entry_ids);
        true
    }

    pub fn set_automation_record_mode(&self, mode: u32) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let host = crate::engine_event_ops::host_from_core(crate::get_unified_engine(engine));
        crate::engine_event_ops::set_automation_record_mode(host, mode)
    }

    pub fn undo_diagnostic_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let before = engine.get_undo_count();
        if before == 0 {
            if let Ok(mut history) = self.chord_history.lock() {
                if let Some(entry) = history.pop() {
                    if let Ok(mut chords) = self.chord_track.lock() {
                        *chords = entry.before.clone();
                    }
                    if let Ok(mut redo) = self.chord_redo_history.lock() {
                        redo.push(entry);
                    }
                    return serde_json::json!({"ok": true, "operation": "undo", "domain": "chord_track"}).to_string();
                }
            }
            if let Ok(mut history) = self.comping_history.lock() {
                if history
                    .last()
                    .is_some_and(|entry| entry.native_undo_depth.is_none_or(|depth| depth == 0))
                {
                    if let Some(entry) = history.pop() {
                        let restored = self.restore_comping_snapshot_json(
                            &serde_json::to_string(&entry.before).unwrap_or_default(),
                        );
                        if !restored {
                            history.push(entry);
                            return serde_json::json!({
                                "ok": false,
                                "code": "comping_undo_restore_failed",
                                "retryable": true,
                                "undo_depth": 0,
                            })
                            .to_string();
                        }
                        if let Ok(mut redo) = self.comping_redo_history.lock() {
                            redo.push(entry);
                        }
                        return serde_json::json!({"ok": true, "operation": "undo", "domain": "comping"}).to_string();
                    }
                }
            }
            return serde_json::json!({
                "ok": false,
                "code": "undo_history_empty",
                "retryable": false,
                "undo_depth": 0,
            })
            .to_string();
        }
        let (applied, authoring_synced) = self.apply_native_history_with_midi_authoring(false);
        if !applied {
            return serde_json::json!({
                "ok": false,
                "code": "undo_history_empty",
                "retryable": false,
                "undo_depth": before,
            })
            .to_string();
        }
        if !self.undo_comping_history_at_native_depth(before) {
            return serde_json::json!({
                "ok": false,
                "code": "comping_undo_restore_failed",
                "retryable": true,
                "undo_depth": engine.get_undo_count(),
            })
            .to_string();
        }
        if let Ok(history) = self.chord_history.lock() {
            if let Some(entry) = history.iter().find(|entry| entry.depth_after == before) {
                if let Ok(mut chords) = self.chord_track.lock() {
                    *chords = entry.before.clone();
                }
            }
        }
        if !authoring_synced {
            return serde_json::json!({
                "ok": false,
                "code": "midi_authoring_sync_failed",
                "retryable": false,
                "undo_depth": engine.get_undo_count(),
            })
            .to_string();
        }
        serde_json::json!({"ok": true, "operation": "undo"}).to_string()
    }

    pub fn redo(&self) {
        if let Some(e) = self.engine_opt() {
            if e.get_redo_count() == 0 {
                if let Ok(mut redo) = self.chord_redo_history.lock() {
                    if let Some(entry) = redo.pop() {
                        if let Ok(mut chords) = self.chord_track.lock() {
                            *chords = entry.after.clone();
                        }
                        if let Ok(mut history) = self.chord_history.lock() {
                            history.push(entry);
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
        }
    }

    pub fn redo_diagnostic_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let before = engine.get_redo_count();
        if before == 0 {
            if let Ok(mut redo) = self.chord_redo_history.lock() {
                if let Some(entry) = redo.pop() {
                    if let Ok(mut chords) = self.chord_track.lock() {
                        *chords = entry.after.clone();
                    }
                    if let Ok(mut history) = self.chord_history.lock() {
                        history.push(entry);
                    }
                    return serde_json::json!({"ok": true, "operation": "redo", "domain": "chord_track"}).to_string();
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
        if let Ok(history) = self.chord_history.lock() {
            let depth_after = engine.get_undo_count();
            if let Some(entry) = history
                .iter()
                .find(|entry| entry.depth_after == depth_after)
            {
                if let Ok(mut chords) = self.chord_track.lock() {
                    *chords = entry.after.clone();
                }
            }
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

    pub fn execute_auto_mixing_diagnostic_json(&self) -> String {
        let Some(_engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if self.apply_auto_mixing() {
            return "{\"ok\":true,\"operation\":\"execute_auto_mixing\"}".to_owned();
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "project_empty_or_rejected",
                "auto mixing requires at least one track",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn execute_auto_arrangement_diagnostic_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if engine.execute_auto_arrangement() {
            return "{\"ok\":true,\"operation\":\"execute_auto_arrangement\"}".to_owned();
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "project_empty_or_rejected",
                "auto arrangement requires at least one track",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
}
