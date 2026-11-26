type MidiVibratoRates = HashMap<(u32, u32, u8, u64), u16>;

fn legacy_note_matches(note: &MidiNoteContract, track_id: u32, pitch: u8, start: u64) -> bool {
    note.track_id == track_id
        && note.region_id == 0
        && note.pitch == pitch
        && note.midi_channel == 0
        && note.start_sample == start
}

fn default_legacy_note(
    track_id: u32,
    pitch: u8,
    velocity: u8,
    start_sample: u64,
    length_samples: u64,
) -> MidiNoteContract {
    MidiNoteContract {
        track_id,
        region_id: 0,
        pitch,
        midi_channel: 0,
        articulation: 0,
        velocity,
        start_sample,
        length_samples,
        lyric: String::new(),
        phoneme: String::new(),
        pitch_curve_cents: Vec::new(),
        vibrato_depth_cents: 0,
        vibrato_rate_millihz: 5_000,
        portamento_samples: 0,
        probability: 100,
        repeat_count: 1,
    }
}

/// Keeps one metadata entry per stable native history identity. Numeric depth
/// repeats after redo invalidation and ring eviction, so it cannot safely
/// identify an authoring sidecar.
pub(crate) fn push_midi_history_entry(
    history: &mut Vec<crate::MidiLyricHistoryEntry>,
    native_entry_id: u64,
    before: Vec<MidiNoteContract>,
    after: Vec<MidiNoteContract>,
    before_vibrato_rates: MidiVibratoRates,
    after_vibrato_rates: MidiVibratoRates,
) {
    if native_entry_id == 0 {
        return;
    }
    history.retain(|entry| entry.native_entry_id != native_entry_id);
    history.push(crate::MidiLyricHistoryEntry {
        native_entry_id,
        before,
        after,
        before_vibrato_rates,
        after_vibrato_rates,
    });
    // The native ring keeps 128 entries. Older sidecars can never be selected
    // again, and bounding this mirror prevents invalidated redo branches from
    // retaining authoring snapshots forever.
    const MAX_MIDI_HISTORY_ENTRIES: usize = 128;
    let excess = history.len().saturating_sub(MAX_MIDI_HISTORY_ENTRIES);
    if excess > 0 {
        history.drain(..excess);
    }
}

impl HirariCore {
    /// Applies one legacy note upsert while holding the authoring locks across
    /// the native mutation. A rejected native edit therefore cannot leak a
    /// ghost lyric/articulation record, and no fallible metadata work remains
    /// after the native snapshot has already been published.
    pub(crate) fn upsert_midi_note_with(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
        record_undo: bool,
        build_contract: impl FnOnce(Option<&MidiNoteContract>) -> MidiNoteContract,
    ) -> Result<MidiNoteUpsertResult, ()> {
        let engine = self.engine_opt().ok_or(())?;
        let pending = self.midi_note_transaction_before.lock().map_err(|_| ())?;
        let inside_transaction = pending.is_some();
        let mut notes = self.scheduled_midi_notes.lock().map_err(|_| ())?;
        let mut rates = self.midi_vibrato_rates.lock().map_err(|_| ())?;
        let mut history = self.midi_lyric_history.lock().map_err(|_| ())?;

        let previous = notes
            .iter()
            .find(|note| legacy_note_matches(note, track_id, pitch, start_sample))
            .cloned();
        let mut desired = build_contract(previous.as_ref());
        desired.track_id = track_id;
        desired.region_id = 0;
        desired.pitch = pitch;
        desired.midi_channel = 0;
        desired.velocity = velocity;
        desired.start_sample = start_sample;
        desired.length_samples = length_samples;
        desired.portamento_samples = desired
            .portamento_samples
            .min(length_samples.min(u64::from(u32::MAX)) as u32);
        desired.validate().map_err(|_| ())?;

        let before_metadata = notes.clone();
        let before_rates = rates.clone();
        let mut after_metadata = before_metadata.clone();
        let mut replaced = false;
        after_metadata.retain_mut(|note| {
            if !legacy_note_matches(note, track_id, pitch, start_sample) {
                return true;
            }
            if replaced {
                return false;
            }
            *note = desired.clone();
            replaced = true;
            true
        });
        if !replaced {
            after_metadata.push(desired.clone());
        }
        let key = (track_id, 0, pitch, start_sample);
        let mut after_rates = before_rates.clone();
        after_rates.insert(key, desired.vibrato_rate_millihz);
        let metadata_changed = before_metadata != after_metadata || before_rates != after_rates;

        let native_entry_id_before = if record_undo && !inside_transaction {
            engine.undo_top_entry_id(false)
        } else {
            0
        };
        let native_result =
            engine.set_midi_note_checked(track_id, pitch, velocity, start_sample, length_samples);
        if native_result == MidiNoteUpsertResult::Rejected {
            return Ok(MidiNoteUpsertResult::Rejected);
        }
        if native_result == MidiNoteUpsertResult::Unchanged && !metadata_changed {
            return Ok(MidiNoteUpsertResult::Unchanged);
        }

        // Lyric/articulation-only edits do not move native undo depth. Anchor
        // them to a real native history entry by replaying the unchanged
        // realtime snapshot. Explicit transactions defer this to their end.
        if native_result == MidiNoteUpsertResult::Unchanged
            && metadata_changed
            && record_undo
            && !inside_transaction
        {
            let snapshot = engine.midi_notes_snapshot_checked().ok_or(())?;
            if !engine.replace_midi_notes(snapshot, true) {
                return Err(());
            }
        }

        *notes = after_metadata;
        *rates = after_rates;
        if record_undo && !inside_transaction {
            let native_entry_id = engine.undo_top_entry_id(false);
            if native_entry_id != 0 && native_entry_id != native_entry_id_before {
                push_midi_history_entry(
                    &mut history,
                    native_entry_id,
                    before_metadata,
                    notes.clone(),
                    before_rates,
                    rates.clone(),
                );
            }
        }
        Ok(MidiNoteUpsertResult::Accepted)
    }

    /// Merges imported notes into the canonical list and publishes the result
    /// once. Capacity is checked before native state changes, and imported
    /// lyrics/articulation survive because full contracts are retained.
    pub fn merge_midi_note_contracts(
        &self,
        imported: Vec<MidiNoteContract>,
    ) -> Result<usize, &'static str> {
        if imported.len() > 100_000 || imported.iter().any(|note| note.validate().is_err()) {
            return Err("invalid_midi_note");
        }
        if imported.is_empty() {
            return Ok(0);
        }
        let imported_count = imported.len();
        let engine = self.engine_opt().ok_or("midi_state_unavailable")?;
        let pending = self
            .midi_note_transaction_before
            .lock()
            .map_err(|_| "midi_state_unavailable")?;
        let inside_transaction = pending.is_some();
        let mut metadata = self
            .scheduled_midi_notes
            .lock()
            .map_err(|_| "midi_state_unavailable")?;
        let mut rates = self
            .midi_vibrato_rates
            .lock()
            .map_err(|_| "midi_state_unavailable")?;
        let mut history = self
            .midi_lyric_history
            .lock()
            .map_err(|_| "midi_state_unavailable")?;
        let mut merged = metadata.clone();
        for note in imported {
            let identity = |existing: &MidiNoteContract| {
                existing.track_id == note.track_id
                    && existing.region_id == note.region_id
                    && existing.pitch == note.pitch
                    && existing.midi_channel == note.midi_channel
                    && existing.start_sample == note.start_sample
            };
            if let Some(existing) = merged.iter_mut().find(|existing| identity(existing)) {
                *existing = note;
            } else {
                if merged.len() >= 100_000 {
                    return Err("midi_note_capacity_exceeded");
                }
                merged.push(note);
            }
        }
        if merged == *metadata {
            return Ok(imported_count);
        }
        if !Self::publish_midi_note_contracts(
            engine,
            merged,
            true,
            inside_transaction,
            &mut metadata,
            &mut rates,
            &mut history,
        ) {
            return Err("midi_note_rejected");
        }
        Ok(imported_count)
    }

    /// Clears native notes and authoring state as one history operation. An
    /// already-empty project is a successful no-op and does not pollute undo.
    pub(crate) fn clear_midi_notes_checked(&self) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let pending = self
            .midi_note_transaction_before
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let inside_transaction = pending.is_some();
        let Ok(mut notes) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let Ok(mut history) = self.midi_lyric_history.lock() else {
            return false;
        };
        let Some(native_snapshot) = engine.midi_notes_snapshot_checked() else {
            return false;
        };
        if native_snapshot.is_empty() && notes.is_empty() && rates.is_empty() {
            return true;
        }

        let before_metadata = notes.clone();
        let before_rates = rates.clone();
        let native_entry_id_before = if !inside_transaction {
            engine.undo_top_entry_id(false)
        } else {
            0
        };
        if !engine.clear_midi_notes_checked() {
            return false;
        }
        notes.clear();
        rates.clear();
        if !inside_transaction {
            let native_entry_id = engine.undo_top_entry_id(false);
            if native_entry_id != 0 && native_entry_id != native_entry_id_before {
                push_midi_history_entry(
                    &mut history,
                    native_entry_id,
                    before_metadata,
                    Vec::new(),
                    before_rates,
                    HashMap::new(),
                );
            }
        }
        true
    }
}
