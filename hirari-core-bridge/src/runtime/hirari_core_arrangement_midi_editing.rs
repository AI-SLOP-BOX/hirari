use crate::midi_note_edit::MidiNoteUpsertResult;

fn valid_legacy_note_fields(
    pitch: u8,
    velocity: u8,
    start_sample: u64,
    length_samples: u64,
) -> bool {
    pitch <= 127
        && (1..=127).contains(&velocity)
        && length_samples != 0
        && start_sample.checked_add(length_samples).is_some()
}

fn midi_upsert_succeeded(result: Result<MidiNoteUpsertResult, ()>) -> bool {
    matches!(
        result,
        Ok(MidiNoteUpsertResult::Accepted | MidiNoteUpsertResult::Unchanged)
    )
}

impl HirariCore {
    pub fn set_midi_note(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
    ) {
        let _ = self.set_midi_note_checked(track_id, pitch, velocity, start_sample, length_samples);
    }

    /// Reports whether a legacy note upsert changed state, was unchanged, or
    /// was rejected. UI callers can avoid presenting a rejected edit as done.
    pub fn set_midi_note_checked(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
    ) -> MidiNoteUpsertResult {
        if !valid_legacy_note_fields(pitch, velocity, start_sample, length_samples) {
            return MidiNoteUpsertResult::Rejected;
        }
        self.upsert_midi_note_with(
            track_id,
            pitch,
            velocity,
            start_sample,
            length_samples,
            true,
            |previous| {
                previous.cloned().unwrap_or_else(|| {
                    default_legacy_note(track_id, pitch, velocity, start_sample, length_samples)
                })
            },
        )
        .unwrap_or(MidiNoteUpsertResult::Rejected)
    }

    pub fn set_midi_note_diagnostic_json(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
    ) -> String {
        if !valid_legacy_note_fields(pitch, velocity, start_sample, length_samples) {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_midi_note",
                "retryable": false,
            })
            .to_string();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let result = self.upsert_midi_note_with(
            track_id,
            pitch,
            velocity,
            start_sample,
            length_samples,
            true,
            |previous| {
                previous.cloned().unwrap_or_else(|| {
                    default_legacy_note(track_id, pitch, velocity, start_sample, length_samples)
                })
            },
        );
        if result == Err(()) {
            return serde_json::json!({
                "ok": false,
                "code": "midi_state_unavailable",
                "retryable": true,
            })
            .to_string();
        }
        if result == Ok(MidiNoteUpsertResult::Rejected) {
            return serde_json::json!({
                "ok": false,
                "code": "midi_note_rejected",
                "retryable": true,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "set_midi_note",
            "track_id": track_id,
            "pitch": pitch,
            "velocity": velocity,
            "start_sample": start_sample,
            "length_samples": length_samples,
            "changed": result != Ok(MidiNoteUpsertResult::Unchanged),
        })
        .to_string()
    }

    pub fn set_midi_note_lyric_diagnostic_json(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
        lyric: &str,
    ) -> String {
        if !valid_legacy_note_fields(pitch, velocity, start_sample, length_samples)
            || lyric.len() > 1_024
            || lyric.contains('\0')
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_midi_note_or_lyric",
                "retryable": false,
            })
            .to_string();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if !self.set_midi_note_lyric(
            track_id,
            pitch,
            velocity,
            start_sample,
            length_samples,
            lyric,
        ) {
            return serde_json::json!({
                "ok": false,
                "code": "midi_note_rejected",
                "retryable": true,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "set_midi_note",
            "track_id": track_id,
            "pitch": pitch,
            "velocity": velocity,
            "start_sample": start_sample,
            "length_samples": length_samples,
            "lyric": lyric,
        })
        .to_string()
    }

    /// Applies a lyric and its optional vocal articulation in one native
    /// upsert. A validation or capacity failure cannot leave the lyric applied
    /// while reporting that the articulation was rejected.
    pub fn set_midi_note_authoring_diagnostic_json(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
        lyric: &str,
        phoneme: &str,
        pitch_curve_cents: &[i16],
        vibrato_depth_cents: u16,
        portamento_samples: u32,
    ) -> String {
        if !valid_legacy_note_fields(pitch, velocity, start_sample, length_samples)
            || lyric.len() > 1_024
            || lyric.contains('\0')
            || phoneme.len() > 128
            || phoneme.contains('\0')
            || pitch_curve_cents.len() > 256
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_midi_note_or_articulation",
                "retryable": false,
            })
            .to_string();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let result = self.upsert_midi_note_with(
            track_id,
            pitch,
            velocity,
            start_sample,
            length_samples,
            true,
            |previous| {
                let mut note = previous.cloned().unwrap_or_else(|| {
                    default_legacy_note(track_id, pitch, velocity, start_sample, length_samples)
                });
                note.lyric = lyric.to_owned();
                if !phoneme.is_empty()
                    || !pitch_curve_cents.is_empty()
                    || vibrato_depth_cents != 0
                    || portamento_samples != 0
                {
                    note.phoneme = phoneme.to_owned();
                    note.pitch_curve_cents = pitch_curve_cents.to_vec();
                    note.vibrato_depth_cents = vibrato_depth_cents;
                    note.portamento_samples = portamento_samples;
                }
                note
            },
        );
        if result == Err(()) {
            return serde_json::json!({
                "ok": false,
                "code": "midi_state_unavailable",
                "retryable": true,
            })
            .to_string();
        }
        if result == Ok(MidiNoteUpsertResult::Rejected) {
            return serde_json::json!({
                "ok": false,
                "code": "midi_note_rejected",
                "retryable": true,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "set_midi_note",
            "track_id": track_id,
            "pitch": pitch,
            "velocity": velocity,
            "start_sample": start_sample,
            "length_samples": length_samples,
            "lyric": lyric,
        })
        .to_string()
    }

    /// Schedule a note and keep its vocal lyric in the canonical control
    /// plane. The native realtime note remains allocation-free.
    pub fn set_midi_note_lyric(
        &self,
        track_id: u32,
        pitch: u8,
        velocity: u8,
        start_sample: u64,
        length_samples: u64,
        lyric: &str,
    ) -> bool {
        if !valid_legacy_note_fields(pitch, velocity, start_sample, length_samples)
            || lyric.len() > 1_024
            || lyric.contains('\0')
        {
            return false;
        }
        midi_upsert_succeeded(self.upsert_midi_note_with(
            track_id,
            pitch,
            velocity,
            start_sample,
            length_samples,
            true,
            |previous| {
                let mut note = previous.cloned().unwrap_or_else(|| {
                    default_legacy_note(track_id, pitch, velocity, start_sample, length_samples)
                });
                note.lyric = lyric.to_owned();
                note
            },
        ))
    }

    /// Update non-destructive vocal articulation. Metadata-only edits replay
    /// the unchanged native snapshot so they receive a real undo entry.
    pub fn set_midi_note_articulation(
        &self,
        track_id: u32,
        pitch: u8,
        start_sample: u64,
        phoneme: &str,
        pitch_curve_cents: &[i16],
        vibrato_depth_cents: u16,
        portamento_samples: u32,
    ) -> bool {
        if pitch > 127
            || phoneme.len() > 128
            || phoneme.contains('\0')
            || pitch_curve_cents.len() > 256
        {
            return false;
        }
        let existing = self.scheduled_midi_notes.lock().ok().and_then(|notes| {
            notes
                .iter()
                .find(|note| {
                    note.track_id == track_id
                        && note.region_id == 0
                        && note.pitch == pitch
                        && note.start_sample == start_sample
                })
                .cloned()
        });
        let Some(mut note) = existing else {
            return false;
        };
        note.phoneme = phoneme.to_owned();
        note.pitch_curve_cents = pitch_curve_cents.to_vec();
        note.vibrato_depth_cents = vibrato_depth_cents;
        note.portamento_samples = portamento_samples;
        midi_upsert_succeeded(self.upsert_midi_note_with(
            track_id,
            pitch,
            note.velocity,
            start_sample,
            note.length_samples,
            true,
            |_| note,
        ))
    }

    /// Atomically replace the realtime MIDI snapshot. Each packed note is
    /// `[track, pitch, velocity, channel, start_sample, length_samples,
    /// probability_percent, region_id, articulation_id]`.
    pub fn replace_midi_notes(&self, packed: Vec<u64>, record_undo: bool) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.replace_midi_notes(packed, record_undo))
    }

    /// Publishes a fully validated contract list while the authoring-state
    /// locks are held. Keeping this primitive separate lets range edits derive
    /// their result from the locked snapshot instead of racing another edit
    /// between a metadata read and replacement.
    fn publish_midi_note_contracts(
        engine: &crate::AudioEngine,
        notes: Vec<MidiNoteContract>,
        record_undo: bool,
        inside_transaction: bool,
        metadata: &mut Vec<MidiNoteContract>,
        rates: &mut HashMap<(u32, u32, u8, u64), u16>,
        history: &mut Vec<crate::MidiLyricHistoryEntry>,
    ) -> bool {
        if notes.len() > 100_000 || notes.iter().any(|note| note.validate().is_err()) {
            return false;
        }
        let direct_before = if record_undo && !inside_transaction {
            Some((
                metadata.clone(),
                engine.undo_top_entry_id(false),
                rates.clone(),
            ))
        } else {
            None
        };
        let packed = notes
            .iter()
            .flat_map(|note| {
                [
                    u64::from(note.track_id),
                    u64::from(note.pitch),
                    u64::from(note.velocity),
                    u64::from(note.midi_channel),
                    note.start_sample,
                    note.length_samples,
                    u64::from(note.probability),
                    u64::from(note.region_id),
                    u64::from(note.articulation),
                ]
            })
            .collect::<Vec<_>>();
        if !engine.replace_midi_notes(packed, record_undo) {
            return false;
        }
        let next_rates = notes
            .iter()
            .map(|note| {
                (
                    (note.track_id, note.region_id, note.pitch, note.start_sample),
                    note.vibrato_rate_millihz,
                )
            })
            .collect();
        *metadata = notes;
        *rates = next_rates;
        if let Some((before, native_entry_id_before, before_rates)) = direct_before {
            let native_entry_id = engine.undo_top_entry_id(false);
            if native_entry_id != 0 && native_entry_id != native_entry_id_before {
                push_midi_history_entry(
                    history,
                    native_entry_id,
                    before,
                    metadata.clone(),
                    before_rates,
                    rates.clone(),
                );
            }
        }
        true
    }

    /// Replace realtime notes and authoring metadata as one undoable operation.
    pub fn replace_midi_note_contracts(
        &self,
        notes: Vec<MidiNoteContract>,
        record_undo: bool,
    ) -> bool {
        if notes.len() > 100_000 || notes.iter().any(|note| note.validate().is_err()) {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let pending = self
            .midi_note_transaction_before
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let inside_transaction = pending.is_some();
        let Ok(mut metadata) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let Ok(mut history) = self.midi_lyric_history.lock() else {
            return false;
        };
        Self::publish_midi_note_contracts(
            engine,
            notes,
            record_undo,
            inside_transaction,
            &mut metadata,
            &mut rates,
            &mut history,
        )
    }

    /// Return the nine-word packed realtime note snapshot used by
    /// `replace_midi_notes`.
    pub fn midi_notes_snapshot(&self) -> Vec<u64> {
        self.engine_opt()
            .map(|engine| engine.midi_notes_snapshot())
            .unwrap_or_default()
    }

    /// Reconcile authoring metadata after native undo/redo. Acquisition or
    /// malformed snapshot failures leave the last valid authoring state intact.
    fn sync_midi_note_metadata_from_engine(&self) -> bool {
        let Some(packed) = self
            .engine_opt()
            .and_then(|engine| engine.midi_notes_snapshot_checked())
        else {
            return false;
        };
        if packed.len() % 9 != 0 {
            return false;
        }
        let Ok(mut metadata) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let old = metadata.clone();
        let mut synced = Vec::with_capacity(packed.len() / 9);
        for chunk in packed.chunks_exact(9) {
            let previous = old
                .iter()
                .find(|note| {
                    note.track_id as u64 == chunk[0]
                        && note.region_id as u64 == chunk[7]
                        && note.pitch as u64 == chunk[1]
                        && note.velocity as u64 == chunk[2]
                        && note.midi_channel as u64 == chunk[3]
                        && note.start_sample == chunk[4]
                        && note.length_samples == chunk[5]
                })
                .or_else(|| {
                    old.iter().find(|note| {
                        note.track_id as u64 == chunk[0]
                            && note.region_id as u64 == chunk[7]
                            && note.pitch as u64 == chunk[1]
                            && note.midi_channel as u64 == chunk[3]
                            && note.start_sample == chunk[4]
                    })
                });
            let note = MidiNoteContract {
                region_id: chunk[7] as u32,
                midi_channel: chunk[3] as u8,
                articulation: chunk[8] as u8,
                track_id: chunk[0] as u32,
                pitch: chunk[1] as u8,
                velocity: chunk[2] as u8,
                start_sample: chunk[4],
                length_samples: chunk[5],
                lyric: previous.map(|note| note.lyric.clone()).unwrap_or_default(),
                phoneme: previous
                    .map(|note| note.phoneme.clone())
                    .unwrap_or_default(),
                pitch_curve_cents: previous
                    .map(|note| note.pitch_curve_cents.clone())
                    .unwrap_or_default(),
                vibrato_depth_cents: previous
                    .map(|note| note.vibrato_depth_cents)
                    .unwrap_or_default(),
                vibrato_rate_millihz: previous
                    .map(|note| note.vibrato_rate_millihz)
                    .unwrap_or(5_000),
                portamento_samples: previous
                    .map(|note| note.portamento_samples)
                    .unwrap_or_default()
                    .min(chunk[5].min(u64::from(u32::MAX)) as u32),
                probability: chunk[6] as u8,
                repeat_count: previous.map(|note| note.repeat_count).unwrap_or(1),
            };
            if note.validate().is_err() {
                return false;
            }
            synced.push(note);
        }
        let synced_rates = synced
            .iter()
            .map(|note| {
                (
                    (note.track_id, note.region_id, note.pitch, note.start_sample),
                    note.vibrato_rate_millihz,
                )
            })
            .collect();
        *metadata = synced;
        *rates = synced_rates;
        true
    }

    pub fn clear_midi_note_metadata(&self) -> bool {
        let Ok(mut notes) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        notes.clear();
        drop(notes);
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        rates.clear();
        true
    }

    /// Canonical authoring view for piano-roll and vocal editors.
    pub fn midi_notes_json(&self) -> String {
        let mut notes = self
            .scheduled_midi_notes
            .lock()
            .map(|notes| notes.clone())
            .unwrap_or_default();
        notes.sort_by_key(|note| (note.track_id, note.start_sample, note.pitch));
        let enriched = notes
            .into_iter()
            .map(|note| {
                let mut value =
                    serde_json::to_value(&note).unwrap_or_else(|_| serde_json::json!({}));
                if let Some(object) = value.as_object_mut() {
                    object.insert(
                        "vibrato_rate_millihz".to_owned(),
                        serde_json::Value::from(note.vibrato_rate_millihz),
                    );
                    object.insert(
                        "drum_lane".to_owned(),
                        serde_json::Value::String(
                            crate::piano_roll_editor::drum_lane_label(note.pitch).to_owned(),
                        ),
                    );
                }
                value
            })
            .collect::<Vec<_>>();
        serde_json::to_string(&enriched).unwrap_or_else(|_| "[]".to_owned())
    }
}
