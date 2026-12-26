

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
}
