

impl HirariCore {


    pub fn undo(&self) {
        if let Some(e) = self.engine_opt() {
            if e.get_undo_count() == 0 {
                if let Ok(mut history) = self.chord_history.lock() {
                    if let Some(entry) = history.pop() {
                        // Poison parity (round-35 P3, batch 410):
                        // move to redo only after install+push land.
                        let mut installed = false;
                        if let Ok(mut chords) = self.chord_track.lock() {
                            *chords = entry.before.clone();
                            installed = true;
                        }
                        let mut pushed = false;
                        if installed {
                            if let Ok(mut redo) = self.chord_redo_history.lock() {
                                redo.push(entry.clone());
                                pushed = true;
                            }
                        }
                        if !pushed {
                            history.push(entry);
                        }
                    }
                }
                if let Ok(mut history) = self.marker_history.lock() {
                    if let Some(entry) = history.pop() {
                        // Poison parity (round-35 P3), mirroring the
                        // comping block below: the entry moves to redo
                        // only after a successful install + push;
                        // otherwise it returns to history instead of
                        // stack-hopping without effect (or being dropped).
                        let mut installed = false;
                        if let Ok(mut markers) = self.markers.lock() {
                            *markers = entry.before.clone();
                            installed = true;
                        }
                        let mut pushed = false;
                        if installed {
                            if let Ok(mut redo) = self.marker_redo_history.lock() {
                                redo.push(entry.clone());
                                pushed = true;
                            }
                        }
                        if !pushed {
                            history.push(entry);
                        }
                    }
                }
                // Batch 483: key-event single pop (depth-0 path).
                if let Ok(mut history) = self.key_event_history.lock() {
                    if let Some(entry) = history.pop() {
                        let mut installed = false;
                        if let Ok(mut events) = self.key_signature_events.lock() {
                            *events = entry.before.clone();
                            installed = true;
                        }
                        let mut pushed = false;
                        if installed {
                            if let Ok(mut redo) = self.key_event_redo_history.lock() {
                                redo.push(entry.clone());
                                pushed = true;
                            }
                        }
                        if !pushed {
                            history.push(entry);
                        }
                    }
                }
                // Batch 573: repeat-section single pop (depth-0 path).
                if let Ok(mut history) = self.repeat_section_history.lock() {
                    if let Some(entry) = history.pop() {
                        let mut installed = false;
                        if let Ok(mut events) = self.repeat_sections.lock() {
                            *events = entry.before.clone();
                            installed = true;
                        }
                        let mut pushed = false;
                        if installed {
                            if let Ok(mut redo) = self.repeat_section_redo_history.lock() {
                                redo.push(entry.clone());
                                pushed = true;
                            }
                        }
                        if !pushed {
                            history.push(entry);
                        }
                    }
                }
                // Batch 603: drum-lane single pop (depth-0 path).
                if let Ok(mut history) = self.drum_lane_history.lock() {
                    if let Some(entry) = history.pop() {
                        let mut installed = false;
                        if let Ok(mut events) = self.drum_lane_names.lock() {
                            *events = entry.before.clone();
                            installed = true;
                        }
                        let mut pushed = false;
                        if installed {
                            if let Ok(mut redo) = self.drum_lane_redo_history.lock() {
                                redo.push(entry.clone());
                                pushed = true;
                            }
                        }
                        if !pushed {
                            history.push(entry);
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
                // Batch 574: keep the engine jump window in sync.
                self.publish_repeat_sections_to_engine();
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
            let _ = self.undo_marker_history_at_native_depth(depth_before);
            let _ = self.undo_key_event_history_at_native_depth(depth_before);
            let _ = self.undo_repeat_section_history_at_native_depth(depth_before);
            let _ = self.undo_drum_lane_history_at_native_depth(depth_before);
            // Batch 574: keep the engine jump window in sync.
            self.publish_repeat_sections_to_engine();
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
        let metadata = {
            let notes = self.scheduled_midi_notes.lock();
            let rates = self.midi_vibrato_rates.lock();
            let history = self.midi_lyric_history.lock();
            match (notes, rates, history) {
                (Ok(notes), Ok(rates), Ok(history)) => Some((notes, rates, history)),
                _ => None,
            }
        };
        let Some((notes, rates, mut history)) = metadata else {
            // A metadata lock failure must not leak the native transaction
            // or its authoring baseline: end the native transaction first
            // and take the pending baseline, losing only the lyric sidecar
            // that cannot be recorded without the after-state.
            let (ended, _) = engine.end_undo_transaction_with_entry_id();
            pending.take();
            log::warn!(
                "end_undo_transaction: MIDI metadata lock failed; ended native transaction ({ended}) without lyric sidecar"
            );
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
        // The native rollback must not depend on authoring locks: take the
        // MIDI edit gate and abort the native transaction unconditionally
        // before touching pending/notes/rates/history, so a poisoned or
        // contended authoring mutex cannot leave the transaction open.
        let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
        let was_active = engine.is_undo_transaction_active();
        let native_ok = engine.abort_undo_transaction_with_midi_gate(&gate);
        if engine.is_undo_transaction_active() {
            // The native transaction is still open (abort refused): keep
            // the authoring baseline so a later retry can still restore.
            log::warn!(
                "abort_undo_transaction: native transaction still active after abort (was_active={was_active}, native_ok={native_ok}); authoring restore skipped"
            );
            return native_ok || !was_active;
        }
        // Best-effort authoring restore. Poison is recovered via into_inner
        // in this abort path only, so the baseline can still be
        // restored/discarded instead of leaking the transaction.
        let mut poisoned = false;
        let mut pending = match self.midi_note_transaction_before.lock() {
            Ok(guard) => guard,
            Err(poisoned_guard) => {
                poisoned = true;
                poisoned_guard.into_inner()
            }
        };
        let mut notes = match self.scheduled_midi_notes.lock() {
            Ok(guard) => guard,
            Err(poisoned_guard) => {
                poisoned = true;
                poisoned_guard.into_inner()
            }
        };
        let mut rates = match self.midi_vibrato_rates.lock() {
            Ok(guard) => guard,
            Err(poisoned_guard) => {
                poisoned = true;
                poisoned_guard.into_inner()
            }
        };
        let mut history = match self.midi_lyric_history.lock() {
            Ok(guard) => guard,
            Err(poisoned_guard) => {
                poisoned = true;
                poisoned_guard.into_inner()
            }
        };
        if native_ok {
            if let Some((_, before, before_vibrato_rates)) = pending.take() {
                *notes = before;
                *rates = before_vibrato_rates;
            }
        } else {
            // A history/project reset discarded the native rollback
            // callbacks (or there was no transaction to abort). The edit
            // is no longer undoable, but its stale authoring baseline
            // must not make subsequent edits look permanently transactional.
            pending.take();
        }
        let live_native_entry_ids = engine.undo_live_entry_ids();
        crate::prune_midi_history_entries(&mut history, &live_native_entry_ids);
        if poisoned {
            log::warn!(
                "abort_undo_transaction: recovered poisoned MIDI authoring lock(s) during restore"
            );
        }
        native_ok || !was_active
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
                    // Poison parity (round-35 P3, batch 410): entry
                    // back on history + retryable failure unless
                    // install+push both landed.
                    let mut installed = false;
                    if let Ok(mut chords) = self.chord_track.lock() {
                        *chords = entry.before.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut redo) = self.chord_redo_history.lock() {
                            redo.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        history.push(entry);
                        return serde_json::json!({
                            "ok": false,
                            "code": "chord_undo_restore_failed",
                            "retryable": true,
                            "undo_depth": 0,
                        })
                        .to_string();
                    }
                    return serde_json::json!({"ok": true, "operation": "undo", "domain": "chord_track"}).to_string();
                }
            }
            if let Ok(mut history) = self.marker_history.lock() {
                if let Some(entry) = history.pop() {
                    // Poison parity (round-35 P3), mirroring the
                    // comping twin below: no install/push → entry back
                    // on history + retryable failure, never ok:true
                    // over a stack-hop that did not happen.
                    let mut installed = false;
                    if let Ok(mut markers) = self.markers.lock() {
                        *markers = entry.before.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut redo) = self.marker_redo_history.lock() {
                            redo.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        history.push(entry);
                        return serde_json::json!({
                            "ok": false,
                            "code": "marker_undo_restore_failed",
                            "retryable": true,
                            "undo_depth": 0,
                        })
                        .to_string();
                    }
                    return serde_json::json!({"ok": true, "operation": "undo", "domain": "markers"}).to_string();
                }
            }
            // Batch 483: key-event single pop (depth-0 path).
            if let Ok(mut history) = self.key_event_history.lock() {
                if let Some(entry) = history.pop() {
                    let mut installed = false;
                    if let Ok(mut events) = self.key_signature_events.lock() {
                        *events = entry.before.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut redo) = self.key_event_redo_history.lock() {
                            redo.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        history.push(entry);
                        return serde_json::json!({
                            "ok": false,
                            "code": "key_event_undo_restore_failed",
                            "retryable": true,
                            "undo_depth": 0,
                        })
                        .to_string();
                    }
                    return serde_json::json!({"ok": true, "operation": "undo", "domain": "key_signatures"}).to_string();
                }
            }
            // Batch 573: repeat-section single pop (depth-0 path).
            if let Ok(mut history) = self.repeat_section_history.lock() {
                if let Some(entry) = history.pop() {
                    let mut installed = false;
                    if let Ok(mut events) = self.repeat_sections.lock() {
                        *events = entry.before.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut redo) = self.repeat_section_redo_history.lock() {
                            redo.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        history.push(entry);
                        return serde_json::json!({
                            "ok": false,
                            "code": "repeat_section_undo_restore_failed",
                            "retryable": true,
                            "undo_depth": 0,
                        })
                        .to_string();
                    }
                    self.publish_repeat_sections_to_engine();
                    return serde_json::json!({"ok": true, "operation": "undo", "domain": "repeat_sections"}).to_string();
                }
            }
            // Batch 603: drum-lane single pop (depth-0 path).
            if let Ok(mut history) = self.drum_lane_history.lock() {
                if let Some(entry) = history.pop() {
                    let mut installed = false;
                    if let Ok(mut events) = self.drum_lane_names.lock() {
                        *events = entry.before.clone();
                        installed = true;
                    }
                    let mut pushed = false;
                    if installed {
                        if let Ok(mut redo) = self.drum_lane_redo_history.lock() {
                            redo.push(entry.clone());
                            pushed = true;
                        }
                    }
                    if !pushed {
                        history.push(entry);
                        return serde_json::json!({
                            "ok": false,
                            "code": "drum_lane_undo_restore_failed",
                            "retryable": true,
                            "undo_depth": 0,
                        })
                        .to_string();
                    }
                    return serde_json::json!({"ok": true, "operation": "undo", "domain": "drum_lanes"}).to_string();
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
        // Chord find-restore with failure detection (round-35 P3):
        // a matching entry whose install lock fails reports the
        // retryable failure instead of ok:true over a skipped
        // restore (the plain undo() path stays best-effort).
        let chord_entry = self
            .chord_history
            .lock()
            .ok()
            .and_then(|history| {
                history
                    .iter()
                    .find(|entry| entry.depth_after == before)
                    .cloned()
            });
        if let Some(entry) = chord_entry {
            match self.chord_track.lock() {
                Ok(mut chords) => {
                    *chords = entry.before.clone();
                }
                Err(_) => {
                    return serde_json::json!({
                        "ok": false,
                        "code": "chord_undo_restore_failed",
                        "retryable": true,
                        "undo_depth": engine.get_undo_count(),
                    })
                    .to_string();
                }
            }
        }
        if !self.undo_marker_history_at_native_depth(before) {
            return serde_json::json!({
                "ok": false,
                "code": "marker_undo_restore_failed",
                "retryable": true,
                "undo_depth": engine.get_undo_count(),
            })
            .to_string();
        }
        if !self.undo_key_event_history_at_native_depth(before) {
            return serde_json::json!({
                "ok": false,
                "code": "key_event_undo_restore_failed",
                "retryable": true,
                "undo_depth": engine.get_undo_count(),
            })
            .to_string();
        }
        if !self.undo_repeat_section_history_at_native_depth(before) {
            return serde_json::json!({
                "ok": false,
                "code": "repeat_section_undo_restore_failed",
                "retryable": true,
                "undo_depth": engine.get_undo_count(),
            })
            .to_string();
        }
        if !self.undo_drum_lane_history_at_native_depth(before) {
            return serde_json::json!({
                "ok": false,
                "code": "drum_lane_undo_restore_failed",
                "retryable": true,
                "undo_depth": engine.get_undo_count(),
            })
            .to_string();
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
}
