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
        let authoring_synced = self.reconcile_midi_authoring_after_history_locked(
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

    /// Marker analogue of `undo_comping_history_at_native_depth`: every
    /// entry recorded at `depth` (the group of moves made while the
    /// native stack sat at this depth) is popped from history as one
    /// unit, the earliest entry's `before` table is installed, and the
    /// group moves to the marker redo stack so one native redo can
    /// restore the latest entry's `after`. Consuming the group —
    /// rather than copying the first matching entry and leaving it
    /// behind — is what stops a later undo at a reused depth from
    /// resurrecting an undone move or wholesale-replacing the table
    /// over edits marker history never recorded. Redo entries stamped
    /// with this depth belong to a branched-away future at the same
    /// depth (the native edit that replaced it cleared only the
    /// native redo stack), so they are dropped before the group is
    /// pushed; at most one group per depth is ever redoable.
    fn undo_marker_history_at_native_depth(&self, depth: u32) -> bool {
        // Poison parity (round-35 P3): every lock failure restores
        // what was already taken and reports false — the group is
        // never dropped, purged redo entries are never lost, and a
        // poisoned history lock no longer reports success after the
        // redo purge already ran. Success-path semantics (including
        // purging branched same-depth redo entries) are unchanged.
        let mut group = Vec::new();
        {
            let Ok(mut history) = self.marker_history.lock() else {
                return false;
            };
            while history
                .last()
                .is_some_and(|entry| entry.depth_after == depth)
            {
                if let Some(entry) = history.pop() {
                    group.push(entry);
                }
            }
        }
        // Capture the same-depth redo entries being purged so an
        // install failure can restore them verbatim.
        let mut purged = Vec::new();
        {
            let Ok(mut redo) = self.marker_redo_history.lock() else {
                if let Ok(mut history) = self.marker_history.lock() {
                    history.extend(group.into_iter().rev());
                }
                return false;
            };
            let mut keep = Vec::with_capacity(redo.len());
            for entry in redo.drain(..) {
                if entry.depth_after == depth {
                    purged.push(entry);
                } else {
                    keep.push(entry);
                }
            }
            *redo = keep;
        }
        if group.is_empty() {
            return true;
        }
        let target = &group
            .last()
            .expect("non-empty marker history group")
            .before;
        let installed = match self.markers.lock() {
            Ok(mut markers) => {
                *markers = target.clone();
                true
            }
            Err(_) => false,
        };
        if !installed {
            if let Ok(mut history) = self.marker_history.lock() {
                history.extend(group.into_iter().rev());
            }
            if let Ok(mut redo) = self.marker_redo_history.lock() {
                redo.extend(purged);
            }
            return false;
        }
        match self.marker_redo_history.lock() {
            Ok(mut redo) => {
                redo.extend(group);
                true
            }
            Err(_) => {
                // Installed, but the group cannot reach redo: put it
                // back on history (a later undo re-installs the same
                // before-table idempotently) and report honestly.
                // Poison-only path (release builds abort on panic).
                if let Ok(mut history) = self.marker_history.lock() {
                    history.extend(group.into_iter().rev());
                }
                false
            }
        }
    }

    fn redo_marker_history_at_native_depth(&self, depth: u32) -> bool {
        // Poison parity (round-35 P3): a poisoned redo lock reports
        // false instead of a vacuous success over an empty group,
        // and a failed history push after install restores the
        // group to redo rather than dropping it.
        let mut group = Vec::new();
        {
            let Ok(mut redo) = self.marker_redo_history.lock() else {
                return false;
            };
            while redo.last().is_some_and(|entry| entry.depth_after == depth) {
                if let Some(entry) = redo.pop() {
                    group.push(entry);
                }
            }
        }
        if group.is_empty() {
            return true;
        }
        let target = &group.last().expect("non-empty marker redo group").after;
        let installed = match self.markers.lock() {
            Ok(mut markers) => {
                *markers = target.clone();
                true
            }
            Err(_) => false,
        };
        if !installed {
            if let Ok(mut redo) = self.marker_redo_history.lock() {
                redo.extend(group.into_iter().rev());
            }
            return false;
        }
        match self.marker_history.lock() {
            Ok(mut history) => {
                history.extend(group);
                true
            }
            Err(_) => {
                if let Ok(mut redo) = self.marker_redo_history.lock() {
                    redo.extend(group.into_iter().rev());
                }
                false
            }
        }
    }

    /// Batch 483: key-event twin of
    /// `undo_marker_history_at_native_depth` (same bundled-group
    /// and poison-parity semantics).
    fn undo_key_event_history_at_native_depth(&self, depth: u32) -> bool {
        let mut group = Vec::new();
        {
            let Ok(mut history) = self.key_event_history.lock() else {
                return false;
            };
            while history
                .last()
                .is_some_and(|entry| entry.depth_after == depth)
            {
                if let Some(entry) = history.pop() {
                    group.push(entry);
                }
            }
        }
        let mut purged = Vec::new();
        {
            let Ok(mut redo) = self.key_event_redo_history.lock() else {
                if let Ok(mut history) = self.key_event_history.lock() {
                    history.extend(group.into_iter().rev());
                }
                return false;
            };
            let mut keep = Vec::with_capacity(redo.len());
            for entry in redo.drain(..) {
                if entry.depth_after == depth {
                    purged.push(entry);
                } else {
                    keep.push(entry);
                }
            }
            *redo = keep;
        }
        if group.is_empty() {
            return true;
        }
        let target = &group
            .last()
            .expect("non-empty key-event history group")
            .before;
        let installed = match self.key_signature_events.lock() {
            Ok(mut events) => {
                *events = target.clone();
                true
            }
            Err(_) => false,
        };
        if !installed {
            if let Ok(mut history) = self.key_event_history.lock() {
                history.extend(group.into_iter().rev());
            }
            if let Ok(mut redo) = self.key_event_redo_history.lock() {
                redo.extend(purged);
            }
            return false;
        }
        match self.key_event_redo_history.lock() {
            Ok(mut redo) => {
                redo.extend(group);
                true
            }
            Err(_) => {
                if let Ok(mut history) = self.key_event_history.lock() {
                    history.extend(group.into_iter().rev());
                }
                false
            }
        }
    }

    /// Batch 483: key-event twin of
    /// `redo_marker_history_at_native_depth`.
    fn redo_key_event_history_at_native_depth(&self, depth: u32) -> bool {
        let mut group = Vec::new();
        {
            let Ok(mut redo) = self.key_event_redo_history.lock() else {
                return false;
            };
            while redo.last().is_some_and(|entry| entry.depth_after == depth) {
                if let Some(entry) = redo.pop() {
                    group.push(entry);
                }
            }
        }
        if group.is_empty() {
            return true;
        }
        let target = &group.last().expect("non-empty key-event redo group").after;
        let installed = match self.key_signature_events.lock() {
            Ok(mut events) => {
                *events = target.clone();
                true
            }
            Err(_) => false,
        };
        if !installed {
            if let Ok(mut redo) = self.key_event_redo_history.lock() {
                redo.extend(group.into_iter().rev());
            }
            return false;
        }
        match self.key_event_history.lock() {
            Ok(mut history) => {
                history.extend(group);
                true
            }
            Err(_) => {
                if let Ok(mut redo) = self.key_event_redo_history.lock() {
                    redo.extend(group.into_iter().rev());
                }
                false
            }
        }
    }

    /// Batch 573: repeat-section twin of
    /// `undo_marker_history_at_native_depth` (same bundled-group
    /// and poison-parity semantics).
    fn undo_repeat_section_history_at_native_depth(&self, depth: u32) -> bool {
        let mut group = Vec::new();
        {
            let Ok(mut history) = self.repeat_section_history.lock() else {
                return false;
            };
            while history
                .last()
                .is_some_and(|entry| entry.depth_after == depth)
            {
                if let Some(entry) = history.pop() {
                    group.push(entry);
                }
            }
        }
        let mut purged = Vec::new();
        {
            let Ok(mut redo) = self.repeat_section_redo_history.lock() else {
                if let Ok(mut history) = self.repeat_section_history.lock() {
                    history.extend(group.into_iter().rev());
                }
                return false;
            };
            let mut keep = Vec::with_capacity(redo.len());
            for entry in redo.drain(..) {
                if entry.depth_after == depth {
                    purged.push(entry);
                } else {
                    keep.push(entry);
                }
            }
            *redo = keep;
        }
        if group.is_empty() {
            return true;
        }
        let target = &group
            .last()
            .expect("non-empty key-event history group")
            .before;
        let installed = match self.repeat_sections.lock() {
            Ok(mut events) => {
                *events = target.clone();
                true
            }
            Err(_) => false,
        };
        if !installed {
            if let Ok(mut history) = self.repeat_section_history.lock() {
                history.extend(group.into_iter().rev());
            }
            if let Ok(mut redo) = self.repeat_section_redo_history.lock() {
                redo.extend(purged);
            }
            return false;
        }
        // Batch 574: keep the engine jump window in sync.
        self.publish_repeat_sections_to_engine();
        match self.repeat_section_redo_history.lock() {
            Ok(mut redo) => {
                redo.extend(group);
                true
            }
            Err(_) => {
                if let Ok(mut history) = self.repeat_section_history.lock() {
                    history.extend(group.into_iter().rev());
                }
                false
            }
        }
    }

    /// Batch 573: repeat-section twin of
    /// `redo_marker_history_at_native_depth`.
    fn redo_repeat_section_history_at_native_depth(&self, depth: u32) -> bool {
        let mut group = Vec::new();
        {
            let Ok(mut redo) = self.repeat_section_redo_history.lock() else {
                return false;
            };
            while redo.last().is_some_and(|entry| entry.depth_after == depth) {
                if let Some(entry) = redo.pop() {
                    group.push(entry);
                }
            }
        }
        if group.is_empty() {
            return true;
        }
        let target = &group.last().expect("non-empty key-event redo group").after;
        let installed = match self.repeat_sections.lock() {
            Ok(mut events) => {
                *events = target.clone();
                true
            }
            Err(_) => false,
        };
        if !installed {
            if let Ok(mut redo) = self.repeat_section_redo_history.lock() {
                redo.extend(group.into_iter().rev());
            }
            return false;
        }
        // Batch 574: keep the engine jump window in sync.
        self.publish_repeat_sections_to_engine();
        match self.repeat_section_history.lock() {
            Ok(mut history) => {
                history.extend(group);
                true
            }
            Err(_) => {
                if let Ok(mut redo) = self.repeat_section_redo_history.lock() {
                    redo.extend(group.into_iter().rev());
                }
                false
            }
        }
    }

    /// Batch 603: drum-lane twin of
    /// `undo_marker_history_at_native_depth` (same bundled-group
    /// and poison-parity semantics).
    fn undo_drum_lane_history_at_native_depth(&self, depth: u32) -> bool {
        let mut group = Vec::new();
        {
            let Ok(mut history) = self.drum_lane_history.lock() else {
                return false;
            };
            while history
                .last()
                .is_some_and(|entry| entry.depth_after == depth)
            {
                if let Some(entry) = history.pop() {
                    group.push(entry);
                }
            }
        }
        let mut purged = Vec::new();
        {
            let Ok(mut redo) = self.drum_lane_redo_history.lock() else {
                if let Ok(mut history) = self.drum_lane_history.lock() {
                    history.extend(group.into_iter().rev());
                }
                return false;
            };
            let mut keep = Vec::with_capacity(redo.len());
            for entry in redo.drain(..) {
                if entry.depth_after == depth {
                    purged.push(entry);
                } else {
                    keep.push(entry);
                }
            }
            *redo = keep;
        }
        if group.is_empty() {
            return true;
        }
        let target = &group
            .last()
            .expect("non-empty key-event history group")
            .before;
        let installed = match self.drum_lane_names.lock() {
            Ok(mut events) => {
                *events = target.clone();
                true
            }
            Err(_) => false,
        };
        if !installed {
            if let Ok(mut history) = self.drum_lane_history.lock() {
                history.extend(group.into_iter().rev());
            }
            if let Ok(mut redo) = self.drum_lane_redo_history.lock() {
                redo.extend(purged);
            }
            return false;
        }
        // Batch 574: keep the engine jump window in sync.
        match self.drum_lane_redo_history.lock() {
            Ok(mut redo) => {
                redo.extend(group);
                true
            }
            Err(_) => {
                if let Ok(mut history) = self.drum_lane_history.lock() {
                    history.extend(group.into_iter().rev());
                }
                false
            }
        }
    }

    /// Batch 603: drum-lane twin of
    /// `redo_marker_history_at_native_depth`.
    fn redo_drum_lane_history_at_native_depth(&self, depth: u32) -> bool {
        let mut group = Vec::new();
        {
            let Ok(mut redo) = self.drum_lane_redo_history.lock() else {
                return false;
            };
            while redo.last().is_some_and(|entry| entry.depth_after == depth) {
                if let Some(entry) = redo.pop() {
                    group.push(entry);
                }
            }
        }
        if group.is_empty() {
            return true;
        }
        let target = &group.last().expect("non-empty key-event redo group").after;
        let installed = match self.drum_lane_names.lock() {
            Ok(mut events) => {
                *events = target.clone();
                true
            }
            Err(_) => false,
        };
        if !installed {
            if let Ok(mut redo) = self.drum_lane_redo_history.lock() {
                redo.extend(group.into_iter().rev());
            }
            return false;
        }
        // Batch 574: keep the engine jump window in sync.
        match self.drum_lane_history.lock() {
            Ok(mut history) => {
                history.extend(group);
                true
            }
            Err(_) => {
                if let Ok(mut redo) = self.drum_lane_redo_history.lock() {
                    redo.extend(group.into_iter().rev());
                }
                false
            }
        }
    }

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

#[cfg(test)]
mod abort_poison_tests {
    use crate::engine_edit_ext::TrackEditExt;

    /// Abort must roll the native transaction back even when the scheduled
    /// notes mutex is poisoned: the gate-held native abort runs before any
    /// authoring lock, and the restore recovers the poisoned guard.
    #[test]
    fn abort_with_poisoned_scheduled_notes_still_aborts_and_restores() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.replace_midi_note_contracts(
            vec![crate::project_contracts::MidiNoteContract {
                track_id: 1,
                region_id: 0,
                pitch: 60,
                midi_channel: 0,
                articulation: 0,
                velocity: 100,
                start_sample: 0,
                length_samples: 480,
                lyric: "base".to_owned(),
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
            }],
            false
        ));
        core.begin_undo_transaction("Edit MIDI Notes");
        assert!(core.engine_opt().unwrap().is_undo_transaction_active());
        assert!(core.set_midi_note_lyric(1, 60, 100, 0, 480, "first"));

        // Poison the scheduled-notes mutex by panicking while holding it.
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = core.scheduled_midi_notes.lock().expect("notes lock");
            panic!("poison scheduled_midi_notes for abort test");
        }));
        assert!(poisoned.is_err());

        assert!(core.abort_undo_transaction());
        assert!(!core.engine_opt().unwrap().is_undo_transaction_active());
        // The authoring baseline was restored through the recovered guard
        // and taken, even though the mutex remains poisoned (std poison is
        // sticky: into_inner recovers the data, not the flag).
        let restored = core
            .scheduled_midi_notes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].lyric, "base");
        drop(restored);
        assert!(
            core.midi_note_transaction_before
                .lock()
                .expect("pending lock")
                .is_none()
        );

        // The next transaction begins and ends normally. (A MIDI-metadata
        // transaction would still refuse its Ok-pattern scheduled lock
        // while the sticky poison flag stands, so this cycle uses a plain
        // transaction name that goes straight to the native manager.)
        core.begin_undo_transaction("Trim Selected Clips");
        assert!(core.engine_opt().unwrap().is_undo_transaction_active());
        assert!(core.end_undo_transaction());
    }
}

#[cfg(test)]
mod undo_history_tests {
    /// One named transaction wrapping a tempo change: the transaction
    /// name becomes the history entry's name and the tempo is the
    /// observable marker a jump lands on.
    fn seed_named_tempo(core: &crate::HirariCore, name: &str, bpm: f32) {
        core.begin_undo_transaction(name);
        assert!(core.set_tempo(bpm), "seed tempo change for {name} must apply");
        assert!(
            core.end_undo_transaction(),
            "seed transaction {name} must commit one entry"
        );
    }

    fn history_json(core: &crate::HirariCore) -> serde_json::Value {
        serde_json::from_str(&core.undo_history_json()).expect("history JSON must parse")
    }

    fn entry_names(history: &serde_json::Value) -> Vec<String> {
        history["entries"]
            .as_array()
            .expect("entries array")
            .iter()
            .map(|entry| {
                entry["name"]
                    .as_str()
                    .expect("entry name")
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn history_json_lists_named_transactions_in_order_and_tracks_the_cursor() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let baseline = history_json(&core);
        assert_eq!(baseline["ok"], serde_json::json!(true));
        let baseline_entries = entry_names(&baseline);
        let baseline_undo = baseline["undo_depth"].as_u64().expect("baseline undo depth");

        seed_named_tempo(&core, "History Step Alpha", 91.0);
        seed_named_tempo(&core, "History Step Beta", 101.0);
        seed_named_tempo(&core, "History Step Gamma", 111.0);
        assert_eq!(core.get_tempo(), 111.0);

        let history = history_json(&core);
        let names = entry_names(&history);
        // The three seeded transactions land in order after whatever the
        // fresh core already held, with sequential indices.
        assert_eq!(
            &names[baseline_entries.len()..],
            ["History Step Alpha", "History Step Beta", "History Step Gamma"]
        );
        for (position, entry) in history["entries"].as_array().expect("entries").iter().enumerate() {
            assert_eq!(
                entry["index"].as_u64().expect("entry index"),
                position as u64,
                "indices must be sequential in listing order"
            );
        }
        assert_eq!(
            history["undo_depth"].as_u64().expect("undo depth"),
            baseline_undo + 3
        );
        assert_eq!(history["redo_depth"].as_u64().expect("redo depth"), 0);
        assert_eq!(
            history["current_index"].as_i64().expect("current index"),
            history["undo_depth"].as_i64().expect("undo depth") - 1
        );
        assert_eq!(history["transaction_active"], serde_json::json!(false));
        // Transaction entries store no timestamp of their own: the field
        // is absent, never borrowed from a member action.
        for entry in &history["entries"].as_array().expect("entries")[baseline_entries.len()..] {
            assert!(entry.get("timestamp_ms").is_none(), "transaction entry {entry}");
        }
        assert_eq!(core.undo_top_name(), "History Step Gamma");
        assert_eq!(core.redo_top_name(), "");

        // The listing is a pure read: repeating it changes nothing.
        assert_eq!(history_json(&core), history);
        assert_eq!(core.undo_depth() as u64, history["undo_depth"].as_u64().unwrap());
        assert_eq!(core.get_tempo(), 111.0);

        // One undo moves the cursor back one step; Gamma becomes the
        // redoable future entry listed right after the cursor.
        core.undo();
        assert_eq!(core.get_tempo(), 101.0);
        assert_eq!(core.undo_top_name(), "History Step Beta");
        assert_eq!(core.redo_top_name(), "History Step Gamma");
        let history = history_json(&core);
        assert_eq!(
            history["current_index"].as_i64().expect("current index"),
            history["undo_depth"].as_i64().expect("undo depth") - 1
        );
        assert_eq!(history["redo_depth"].as_u64().expect("redo depth"), 1);
        let current = history["current_index"].as_u64().expect("current index") as usize;
        let entries = history["entries"].as_array().expect("entries");
        assert_eq!(entries[current + 1]["name"], "History Step Gamma");
        assert_eq!(entry_names(&history), names, "undo must not rewrite the listing");

        core.redo();
        assert_eq!(core.get_tempo(), 111.0);
        assert_eq!(core.undo_top_name(), "History Step Gamma");
        assert_eq!(core.redo_top_name(), "");
    }

    #[test]
    fn history_json_reports_timestamp_only_for_standalone_actions() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        // A bare tempo change is one standalone action ("Set Tempo")
        // recorded outside any transaction, so its entry carries the
        // timestamp the stack actually stored.
        assert!(core.set_tempo(97.0));
        let history = history_json(&core);
        let last = history["entries"]
            .as_array()
            .expect("entries")
            .last()
            .expect("the standalone action must list");
        assert_eq!(last["name"], "Set Tempo");
        assert!(
            last["timestamp_ms"].as_u64().is_some(),
            "standalone action must carry its stored timestamp_ms, got {last}"
        );
        assert_eq!(core.undo_top_name(), "Set Tempo");
    }
}
