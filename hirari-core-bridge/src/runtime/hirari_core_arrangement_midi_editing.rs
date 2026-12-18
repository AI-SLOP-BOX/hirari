use crate::midi_note_edit::MidiNoteUpsertResult;

fn pack_midi_note_contracts(notes: &[MidiNoteContract]) -> Vec<u64> {
    pack_midi_note_contracts_filtered(notes, None)
}

/// Whether a lane-tagged note is audible under the current comp
/// (batch 421, MIDI comp step 2): untagged and region-owned notes
/// always play. A tagged lane note (`region_id == 0`) is muted only
/// when a comp segment covering its start selects a DIFFERENT lane
/// take on the same track; with no covering lane segment every pass
/// plays (the folded-lane behavior, unchanged until segments exist).
fn midi_note_audible_under_comp(
    note: &MidiNoteContract,
    comp: &crate::comping::CompingOrchestrator,
) -> bool {
    if note.take_id == 0 || note.region_id != 0 {
        return true;
    }
    comp.current_comp
        .iter()
        .filter(|segment| {
            segment.start <= note.start_sample
                && note.start_sample < segment.start.saturating_add(segment.len)
        })
        .find_map(|segment| {
            comp.takes
                .iter()
                .find(|take| take.id == segment.take_id)
                .filter(|take| {
                    take.lane
                        && take
                            .regions
                            .first()
                            .is_some_and(|region| region.track_id == note.track_id)
                })
        })
        .is_none_or(|take| take.id == note.take_id)
}

/// Playback strikes for one contract (batch 471 repeat_count
/// evaluation): a note with repeat_count N plays as N strikes
/// evenly dividing its length (strike k spans the k-th equal
/// slice via boundary flooring, so lengths sum exactly and each
/// is >= 1 sample when the count fits). The count clamps to
/// 1..=64 and to the note length in samples; repeat 1 is the
/// identity. Returns `(start, length)` per strike.
fn midi_note_playback_strikes(note: &MidiNoteContract) -> Vec<(u64, u64)> {
    let count = u64::from(note.repeat_count.clamp(1, 64).min(u16::MAX))
        .min(note.length_samples.max(1));
    if count <= 1 {
        return vec![(note.start_sample, note.length_samples)];
    }
    let length = note.length_samples;
    (0..count)
        .map(|k| {
            let start = length * k / count;
            let end = length * (k + 1) / count;
            (note.start_sample.saturating_add(start), (end - start).max(1))
        })
        .collect()
}

/// Packs the ENGINE-VISIBLE note list: authoring contracts minus
/// notes the comp filter mutes. Authoring metadata always keeps the
/// full list; every comparison against a live engine snapshot must
/// use this filtered pack (publish + history reconcile).
///
/// Batch 471: repeat_count expands here (see
/// `midi_note_playback_strikes`) so every comparison path sees the
/// same strikes. If expansion would exceed the packed-note cap,
/// the pack falls back to the unexpanded notes (declared: repeat
/// silently unavailable beyond the cap rather than truncating).
fn pack_midi_note_contracts_filtered(
    notes: &[MidiNoteContract],
    comp: Option<&crate::comping::CompingOrchestrator>,
) -> Vec<u64> {
    let mut order = (0..notes.len()).collect::<Vec<_>>();
    // Match the native store's stable start-sample ordering, including ties.
    order.sort_by_key(|&index| notes[index].start_sample);
    let audible: Vec<usize> = order
        .into_iter()
        .filter(|&index| {
            comp.is_none_or(|comp| midi_note_audible_under_comp(&notes[index], comp))
        })
        .collect();
    let expanded_count: usize = audible
        .iter()
        .map(|&index| midi_note_playback_strikes(&notes[index]).len())
        .sum();
    let expand = expanded_count <= crate::midi_note_edit::MAX_PACKED_NOTES;
    let mut packed: Vec<u64> = Vec::new();
    for index in audible {
        let note = &notes[index];
        let strikes: Vec<(u64, u64)> = if expand {
            midi_note_playback_strikes(note)
        } else {
            vec![(note.start_sample, note.length_samples)]
        };
        for (start, length) in strikes {
            packed.extend([
                u64::from(note.track_id),
                u64::from(note.pitch),
                u64::from(note.velocity),
                u64::from(note.midi_channel),
                start,
                length,
                u64::from(note.probability),
                u64::from(note.region_id),
                u64::from(note.articulation),
                u64::from(note.volta),
            ]);
        }
    }
    packed
}

fn midi_contracts_from_packed(
    packed: &[u64],
    previous: &[MidiNoteContract],
) -> Option<Vec<MidiNoteContract>> {
    if packed.len() % 10 != 0 {
        return None;
    }
    let mut synced = Vec::with_capacity(packed.len() / 10);
    for chunk in packed.chunks_exact(10) {
        let previous = previous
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
                previous.iter().find(|note| {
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
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: chunk[9].min(2) as u8,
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
        };
        if note.validate().is_err() {
            return None;
        }
        synced.push(note);
    }
    Some(synced)
}

fn midi_rates_for_notes(
    notes: &[MidiNoteContract],
) -> HashMap<(u32, u32, u8, u64), u16> {
    notes
        .iter()
        .map(|note| {
            (
                (note.track_id, note.region_id, note.pitch, note.start_sample),
                note.vibrato_rate_millihz,
            )
        })
        .collect()
}

/// Replace a generated realtime note while retaining the authoring fields that
/// are not represented in the packed native snapshot.
fn upsert_generated_midi_note(notes: &mut Vec<MidiNoteContract>, mut generated: MidiNoteContract) {
    let previous = notes
        .iter()
        .find(|note| {
            note.track_id == generated.track_id
                && note.pitch == generated.pitch
                && note.start_sample == generated.start_sample
        })
        .cloned();
    if let Some(previous) = previous {
        generated.lyric = previous.lyric;
        generated.phoneme = previous.phoneme;
        generated.pitch_curve_cents = previous.pitch_curve_cents;
        generated.vibrato_depth_cents = previous.vibrato_depth_cents;
        generated.vibrato_rate_millihz = previous.vibrato_rate_millihz;
        generated.portamento_samples = previous
            .portamento_samples
            .min(generated.length_samples.min(u64::from(u32::MAX)) as u32);
        generated.repeat_count = previous.repeat_count;
    }
    notes.retain(|note| {
        !(note.track_id == generated.track_id
            && note.pitch == generated.pitch
            && note.start_sample == generated.start_sample)
    });
    notes.push(generated);
}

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
        self.mutate_midi_note_contracts(true, |notes| {
            let Some(note) = notes.iter_mut().find(|note| {
                note.track_id == track_id
                    && note.region_id == 0
                    && note.pitch == pitch
                    && note.start_sample == start_sample
            }) else {
                return false;
            };
            note.phoneme = phoneme.to_owned();
            note.pitch_curve_cents = pitch_curve_cents.to_vec();
            note.vibrato_depth_cents = vibrato_depth_cents;
            note.portamento_samples = portamento_samples
                .min(note.length_samples.min(u64::from(u32::MAX)) as u32);
            true
        })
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
        &self,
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
        // Comp-filtered engine view (batch 421): authoring metadata
        // below keeps EVERY note; only the packed snapshot the engine
        // schedules drops notes muted by an active lane segment.
        // Every comparison against the live engine snapshot must use
        // this same filtered pack.
        let comp_view = self.comping.lock().ok().map(|comp| (*comp).clone());
        let packed = pack_midi_note_contracts_filtered(&notes, comp_view.as_ref());
        let Some(native_before) = engine.midi_notes_snapshot_checked() else {
            return false;
        };
        // Authoring metadata can match while realtime state was changed through
        // a lower-level API. A no-op is safe only when both representations do.
        if notes == *metadata && native_before == packed {
            return true;
        }
        let before_metadata = if native_before
            == pack_midi_note_contracts_filtered(metadata, comp_view.as_ref())
        {
            metadata.clone()
        } else {
            let Some(before) = midi_contracts_from_packed(&native_before, metadata) else {
                return false;
            };
            before
        };
        let before_rates = midi_rates_for_notes(&before_metadata);
        let native_already_matches = native_before == packed;
        let registered = if record_undo && native_already_matches && !inside_transaction {
            // A standalone metadata-only contract replacement still needs a
            // real native undo anchor, just like a lyric-only legacy upsert.
            // Inside a transaction, end_undo_transaction owns that anchor.
            engine.replace_midi_notes_force_undo_with_entry_id(packed)
        } else {
            engine.replace_midi_notes_with_entry_id(packed, record_undo)
        };
        let native_entry_id = match registered {
            Ok(entry_id) => entry_id,
            Err(()) => return false,
        };
        self.publish_midi_expressions(engine, &notes);
        let next_rates = midi_rates_for_notes(&notes);
        *metadata = notes;
        *rates = next_rates;
        if let Some(native_entry_id) = native_entry_id {
            let live_native_entry_ids = engine.undo_live_entry_ids();
            push_midi_history_entry(
                history,
                native_entry_id,
                before_metadata,
                metadata.clone(),
                before_rates,
                rates.clone(),
                &live_native_entry_ids,
            );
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
        let Ok(mut pending) = self.midi_note_transaction_before.lock() else {
            return false;
        };
        let Ok(mut metadata) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let Ok(mut history) = self.midi_lyric_history.lock() else {
            return false;
        };
        crate::ensure_midi_transaction_baseline(engine, &mut pending, &metadata, &rates);
        let inside_transaction = pending.is_some();
        self.publish_midi_note_contracts(
            engine,
            notes,
            record_undo,
            inside_transaction,
            &mut metadata,
            &mut rates,
            &mut history,
        )
    }

    /// Derive and publish a contract edit from one locked authoring snapshot.
    /// Generators and metadata editors use this instead of reading metadata,
    /// dropping its lock, and later replacing a potentially stale list.
    pub(crate) fn mutate_midi_note_contracts(
        &self,
        record_undo: bool,
        mutate: impl FnOnce(&mut Vec<MidiNoteContract>) -> bool,
    ) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Ok(mut pending) = self.midi_note_transaction_before.lock() else {
            return false;
        };
        let Ok(mut metadata) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let Ok(mut history) = self.midi_lyric_history.lock() else {
            return false;
        };
        crate::ensure_midi_transaction_baseline(engine, &mut pending, &metadata, &rates);
        let inside_transaction = pending.is_some();
        let mut notes = metadata.clone();
        if !mutate(&mut notes)
            || notes.len() > 100_000
            || notes.iter().any(|note| note.validate().is_err())
        {
            return false;
        }
        self.publish_midi_note_contracts(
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

    /// Reconcile authoring metadata after a gate-held native history replay.
    /// The caller holds every authoring lock and the MIDI edit gate, so reset,
    /// redo invalidation, and another MIDI publication cannot interleave.
    fn reconcile_midi_authoring_after_history_locked(
        &self,
        engine: &crate::AudioEngine,
        native_entry_id: u64,
        redo: bool,
        metadata: &mut Vec<MidiNoteContract>,
        rates: &mut HashMap<(u32, u32, u8, u64), u16>,
        history: &mut Vec<crate::MidiLyricHistoryEntry>,
    ) -> bool {
        let Some(packed) = engine.midi_notes_snapshot_checked() else {
            return false;
        };
        let live_native_entry_ids = engine.undo_live_entry_ids();
        crate::prune_midi_history_entries(history, &live_native_entry_ids);
        let target = (native_entry_id != 0)
            .then(|| {
                history
                    .iter()
                    .find(|entry| entry.native_entry_id == native_entry_id)
                    .cloned()
            })
            .flatten();
        // The live engine snapshot is comp-filtered (batch 421), so
        // the equality proof must pack through the same filter with
        // the CURRENT comp view.
        let comp_view = self.comping.lock().ok().map(|comp| (*comp).clone());
        let restored = target.and_then(|entry| {
            let (notes, entry_rates) = if redo {
                (entry.after, entry.after_vibrato_rates)
            } else {
                (entry.before, entry.before_vibrato_rates)
            };
            (pack_midi_note_contracts_filtered(&notes, comp_view.as_ref()) == packed)
                .then_some((notes, entry_rates))
        });
        let Some((notes, next_rates)) = restored.or_else(|| {
            midi_contracts_from_packed(&packed, metadata)
                .map(|notes| {
                    let next_rates = midi_rates_for_notes(&notes);
                    (notes, next_rates)
                })
        }) else {
            return false;
        };
        *metadata = notes;
        *rates = next_rates;
        true
    }

    pub fn clear_midi_note_metadata(&self) -> bool {
        let Ok(mut _pending) = self.midi_note_transaction_before.lock() else {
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
        let _gate = crate::midi_note_edit::MidiEditGateGuard::lock();
        _pending.take();
        notes.clear();
        rates.clear();
        history.clear();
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
                        serde_json::Value::String(self.drum_lane_label(note.pitch)),
                    );
                }
                value
            })
            .collect::<Vec<_>>();
        serde_json::to_string(&enriched).unwrap_or_else(|_| "[]".to_owned())
    }
}

impl HirariCore {
    fn publish_midi_expressions(&self, engine: &crate::AudioEngine, notes: &[MidiNoteContract]) {
        let events = crate::midi_expression_playback::playback_expressions_from_notes(notes);
        let _ = engine.publish_midi_expressions(events);
    }
}
