impl HirariCore {
    pub fn set_midi_events_json(&self, snapshot: &str) -> bool {
        let Ok(events) = serde_json::from_str::<Vec<midi::MIDIEvent>>(snapshot) else {
            return false;
        };
        if events.iter().any(|event| !event.validate()) {
            return false;
        }
        let mut events = events;
        if !midi::MIDIOrchestrator::normalize_events(&mut events) {
            return false;
        }
        let Ok(mut current) = self.midi_events.lock() else {
            return false;
        };
        *current = events;
        true
    }

    /// Structured counterpart for CLI/UI callers. The legacy bool API remains
    /// for ABI compatibility, but parse, validation, normalization, and lock
    /// failures must not collapse into the same silent `false` result.
    pub fn set_midi_events_diagnostic_json(&self, snapshot: &str) -> String {
        let events = match serde_json::from_str::<Vec<midi::MIDIEvent>>(snapshot) {
            Ok(events) => events,
            Err(error) => {
                return serde_json::json!({
                    "code": "invalid_midi_snapshot",
                    "message": error.to_string(),
                    "retryable": false
                })
                .to_string();
            }
        };
        if events.iter().any(|event| !event.validate()) {
            return serde_json::json!({
                "code": "invalid_midi_event",
                "message": "one or more MIDI events failed validation",
                "retryable": false
            })
            .to_string();
        }
        let mut normalized = events;
        if !midi::MIDIOrchestrator::normalize_events(&mut normalized) {
            return serde_json::json!({
                "code": "midi_normalization_rejected",
                "message": "MIDI event normalization was rejected",
                "retryable": false
            })
            .to_string();
        }
        let Ok(mut current) = self.midi_events.lock() else {
            return serde_json::json!({
                "code": "midi_state_unavailable",
                "message": "MIDI state lock is poisoned",
                "retryable": true
            })
            .to_string();
        };
        *current = normalized;
        serde_json::json!({"ok": true, "operation": "set_midi_events"}).to_string()
    }

    pub fn apply_midi_swing(&self, subdivision_beats: f32, amount: f32) -> bool {
        let Ok(mut events) = self.midi_events.lock() else {
            return false;
        };
        let result = midi::MIDIOrchestrator::apply_swing(&mut events, subdivision_beats, amount);
        drop(events);
        result && self.apply_swing_scheduled_midi(subdivision_beats, amount)
    }

    /// Runs one scheduled-note transform against the locked authoring snapshot
    /// and publishes full contracts once. This keeps lyrics, phonemes, curves,
    /// vibrato rates, and native undo history aligned when positions change.
    fn transform_scheduled_midi_notes(
        &self,
        transform: impl FnOnce(&mut Vec<crate::project_contracts::MidiNoteContract>) -> bool,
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
        let mut updated = metadata.clone();
        if !transform(&mut updated) {
            return false;
        }
        // Do not short-circuit when the authoring mirror is unchanged: publish
        // owns the "no-op is safe only when both representations match" check,
        // so it also repairs native state that a lower-level API diverged.
        Self::publish_midi_note_contracts(
            engine,
            updated,
            true,
            inside_transaction,
            &mut metadata,
            &mut rates,
            &mut history,
        )
    }

    fn apply_swing_scheduled_midi(&self, subdivision_beats: f32, amount: f32) -> bool {
        let subdivision = self.beats_to_samples(subdivision_beats as f64);
        if subdivision == 0 {
            return false;
        }
        self.transform_scheduled_midi_notes(|notes| {
            for note in notes {
                let cell = note.start_sample / subdivision;
                if !cell.is_multiple_of(2) {
                    let offset = (subdivision as f64 * 0.5 * amount as f64).round();
                    let next = note.start_sample as f64 + offset;
                    if !next.is_finite() || next < 0.0 || next > u64::MAX as f64 {
                        return false;
                    }
                    note.start_sample = next as u64;
                }
            }
            true
        })
    }

    pub fn apply_midi_swing_diagnostic_json(&self, subdivision_beats: f32, amount: f32) -> String {
        let result = if !subdivision_beats.is_finite()
            || !(0.001..=16.0).contains(&subdivision_beats)
            || !amount.is_finite()
            || !(-1.0..=1.0).contains(&amount)
        {
            crate::bridge_error::BridgeError::new(
                "invalid_midi_swing",
                "subdivision and swing amount are out of range",
            )
        } else {
            match self.midi_events.lock() {
                Err(_) => crate::bridge_error::BridgeError::new(
                    "midi_state_unavailable",
                    "MIDI state lock is poisoned",
                )
                .retryable(true),
                Ok(mut events) => {
                    if midi::MIDIOrchestrator::apply_swing(&mut events, subdivision_beats, amount) {
                        drop(events);
                        if !self.apply_swing_scheduled_midi(subdivision_beats, amount) {
                            return serde_json::json!({"ok":false,"code":"scheduled_midi_swing_rejected","retryable":false}).to_string();
                        }
                        return "{\"ok\":true,\"operation\":\"apply_midi_swing\"}".to_owned();
                    }
                    crate::bridge_error::BridgeError::new(
                        "midi_swing_rejected",
                        "MIDI swing operation was rejected",
                    )
                }
            }
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    fn quantize_scheduled_midi(&self, grid_beats: f32, strength: f32) -> bool {
        let grid_samples = self.beats_to_samples(grid_beats as f64);
        if grid_samples == 0 {
            return false;
        }
        self.transform_scheduled_midi_notes(|notes| {
            for note in notes {
                let target = ((note.start_sample as f64 / grid_samples as f64).round()
                    * grid_samples as f64) as u64;
                let position = note.start_sample as f64
                    + (target as f64 - note.start_sample as f64) * strength as f64;
                if !position.is_finite() || position < 0.0 || position > u64::MAX as f64 {
                    return false;
                }
                note.start_sample = position.round() as u64;
            }
            true
        })
    }

    pub fn quantize_midi(&self, grid_beats: f32, strength: f32) -> bool {
        let Ok(mut events) = self.midi_events.lock() else {
            return false;
        };
        let result = midi::MIDIOrchestrator::quantize(&mut events, grid_beats, strength);
        drop(events);
        result && self.quantize_scheduled_midi(grid_beats, strength)
    }

    pub fn quantize_midi_diagnostic_json(&self, grid_beats: f32, strength: f32) -> String {
        if !grid_beats.is_finite()
            || !(0.001..=16.0).contains(&grid_beats)
            || !strength.is_finite()
            || !(0.0..=1.0).contains(&strength)
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_midi_quantize",
                "retryable": false,
            })
            .to_string();
        }
        let Ok(mut events) = self.midi_events.lock() else {
            return serde_json::json!({
                "ok": false,
                "code": "midi_state_unavailable",
                "retryable": true,
            })
            .to_string();
        };
        if !midi::MIDIOrchestrator::quantize(&mut events, grid_beats, strength) {
            return serde_json::json!({
                "ok": false,
                "code": "midi_quantize_rejected",
                "retryable": false,
            })
            .to_string();
        }
        let event_count = events.len();
        drop(events);
        if !self.quantize_scheduled_midi(grid_beats, strength) {
            return serde_json::json!({
                "ok": false,
                "code": "scheduled_midi_quantize_rejected",
                "retryable": false,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "quantize_midi",
            "grid_beats": grid_beats,
            "strength": strength,
            "event_count": event_count,
        })
        .to_string()
    }

    pub fn humanize_midi(&self, timing_beats: f32, velocity: i16, seed: u64) -> bool {
        let Ok(mut events) = self.midi_events.lock() else {
            return false;
        };
        let result = midi::MIDIOrchestrator::humanize(&mut events, timing_beats, velocity, seed);
        drop(events);
        result && self.humanize_scheduled_midi(timing_beats, velocity, seed)
    }

    fn humanize_scheduled_midi(&self, timing_beats: f32, velocity: i16, mut seed: u64) -> bool {
        let max_offset = self.beats_to_samples(timing_beats.abs() as f64);
        self.transform_scheduled_midi_notes(|notes| {
            for note in notes {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let unit = ((seed >> 33) as f64 / (u32::MAX as f64)) * 2.0 - 1.0;
                let delta = (unit * max_offset as f64).round() as i128;
                let next = note.start_sample as i128 + delta;
                if next < 0 || next > u64::MAX as i128 {
                    return false;
                }
                note.start_sample = next as u64;
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let velocity_delta = ((seed >> 33) % (velocity.unsigned_abs() as u64 + 1)) as i16;
                let signed_delta = if seed & 1 == 0 {
                    velocity_delta
                } else {
                    -velocity_delta
                };
                note.velocity = (note.velocity as i16 + signed_delta).clamp(1, 127) as u8;
            }
            true
        })
    }

    pub fn humanize_midi_diagnostic_json(
        &self,
        timing_beats: f32,
        velocity: i16,
        seed: u64,
    ) -> String {
        let result = if !timing_beats.is_finite()
            || !(-4.0..=4.0).contains(&timing_beats)
            || !(-127..=127).contains(&velocity)
        {
            crate::bridge_error::BridgeError::new(
                "invalid_midi_humanize",
                "timing and velocity variation are out of range",
            )
        } else {
            match self.midi_events.lock() {
                Err(_) => crate::bridge_error::BridgeError::new(
                    "midi_state_unavailable",
                    "MIDI state lock is poisoned",
                )
                .retryable(true),
                Ok(mut events) => {
                    if midi::MIDIOrchestrator::humanize(&mut events, timing_beats, velocity, seed) {
                        drop(events);
                        if !self.humanize_scheduled_midi(timing_beats, velocity, seed) {
                            return serde_json::json!({"ok":false,"code":"scheduled_midi_humanize_rejected","retryable":false}).to_string();
                        }
                        return "{\"ok\":true,\"operation\":\"humanize_midi\"}".to_owned();
                    }
                    crate::bridge_error::BridgeError::new(
                        "midi_humanize_rejected",
                        "MIDI humanize operation was rejected",
                    )
                }
            }
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
}

impl HirariCore {
    /// Per-track quantize over the authoring snapshot (piano-roll scope):
    /// only the requested track's notes move, other tracks are untouched.
    /// Runs inside the engine's native MIDI undo history.
    pub fn quantize_track_midi(&self, track_id: u32, grid_beats: f32, strength: f32) -> bool {
        let grid_samples = self.beats_to_samples(grid_beats as f64);
        if grid_samples == 0 || !strength.is_finite() {
            return false;
        }
        self.transform_scheduled_midi_notes(|notes| {
            for note in notes.iter_mut().filter(|note| note.track_id == track_id) {
                let target = ((note.start_sample as f64 / grid_samples as f64).round()
                    * grid_samples as f64) as u64;
                let position = note.start_sample as f64
                    + (target as f64 - note.start_sample as f64) * strength as f64;
                if !position.is_finite() || position < 0.0 || position > u64::MAX as f64 {
                    return false;
                }
                note.start_sample = position.round() as u64;
            }
            true
        })
    }

    /// Per-track humanize: deterministic seeded timing/velocity jitter,
    /// confined to one track's authoring notes.
    pub fn humanize_track_midi(
        &self,
        track_id: u32,
        timing_beats: f32,
        velocity: i16,
        seed: u64,
    ) -> bool {
        let max_offset = self.beats_to_samples(timing_beats.abs() as f64);
        if !timing_beats.is_finite() {
            return false;
        }
        let mut local_seed = seed;
        self.transform_scheduled_midi_notes(|notes| {
            for note in notes.iter_mut().filter(|note| note.track_id == track_id) {
                local_seed = local_seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1);
                let unit = ((local_seed >> 33) as f64 / (u32::MAX as f64)) * 2.0 - 1.0;
                let delta = (unit * max_offset as f64).round() as i128;
                let next = note.start_sample as i128 + delta;
                if next < 0 || next > u64::MAX as i128 {
                    return false;
                }
                note.start_sample = next as u64;
                local_seed = local_seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1);
                let velocity_delta =
                    ((local_seed >> 33) % (velocity.unsigned_abs() as u64 + 1)) as i16;
                let signed_delta = if local_seed & 1 == 0 {
                    velocity_delta
                } else {
                    -velocity_delta
                };
                note.velocity = (note.velocity as i16 + signed_delta).clamp(1, 127) as u8;
            }
            true
        })
    }

    /// Extracts a new groove template from one track's played notes in a
    /// sample range. Notes are snapped to the `grid_beats` grid in ticks;
    /// several notes on the same grid tick (a chord) are deduped by
    /// averaging their offsets, so the resulting points are strictly
    /// increasing as the contract requires. Returns the new template id
    /// (`max existing id + 1`), or `None` when the grid/range is invalid,
    /// no note overlaps, or the extracted template fails validation.
    pub fn extract_groove_from_midi(
        &self,
        track_id: u32,
        grid_beats: f32,
        start_sample: u64,
        end_sample: u64,
    ) -> Option<u32> {
        if track_id == 0
            || start_sample >= end_sample
            || !grid_beats.is_finite()
            || !(0.001..=16.0).contains(&grid_beats)
        {
            return None;
        }
        let grid = f64::from(grid_beats);
        let ppqn = crate::project_contracts::GROOVE_TICKS_PER_BEAT as f64;
        let mut by_grid: std::collections::BTreeMap<u64, (i64, u64)> =
            std::collections::BTreeMap::new();
        {
            let notes = self.scheduled_midi_notes.lock_recover();
            for note in notes.iter().filter(|note| {
                note.track_id == track_id
                    && note.start_sample < end_sample
                    && note.start_sample.saturating_add(note.length_samples) > start_sample
            }) {
                let beat = self.samples_to_beats(note.start_sample);
                if !beat.is_finite() || beat < 0.0 {
                    continue;
                }
                let played_tick = (beat * ppqn).round();
                let grid_tick = (beat / grid).round() * grid * ppqn;
                if !played_tick.is_finite()
                    || !grid_tick.is_finite()
                    || played_tick < 0.0
                    || grid_tick < 0.0
                    || played_tick > u64::MAX as f64
                    || grid_tick > u64::MAX as f64
                {
                    continue;
                }
                let played_tick = played_tick.round() as u64;
                let grid_tick = grid_tick.round() as u64;
                let offset = played_tick as i64 - grid_tick as i64;
                let entry = by_grid.entry(grid_tick).or_insert((0, 0));
                entry.0 += offset;
                entry.1 += 1;
            }
        }
        if by_grid.is_empty() {
            return None;
        }
        let grid_ticks: Vec<u64> = by_grid.keys().copied().collect();
        let played_ticks: Vec<u64> = by_grid
            .iter()
            .map(|(&grid_tick, &(sum, count))| {
                let averaged = (sum as f64 / count as f64).round() as i64;
                (grid_tick as i64 + averaged.clamp(-240, 240)).max(0) as u64
            })
            .collect();
        let mut orchestrator = crate::groove::GrooveOrchestrator::new();
        let index = orchestrator.extract_groove(&played_ticks, &grid_ticks);
        let extracted = orchestrator.library.get(index)?;
        if extracted.points.is_empty() {
            return None;
        }
        let next_id = self
            .groove_templates
            .lock()
            .ok()?
            .iter()
            .map(|groove| groove.id)
            .max()
            .map(|max| max.checked_add(1))
            .unwrap_or(Some(1))?;
        let contract = crate::project_contracts::GrooveMapContract {
            id: next_id,
            name: extracted.name.clone(),
            points: extracted
                .points
                .iter()
                .map(|point| crate::project_contracts::GroovePointContract {
                    source_tick: point.source_tick,
                    tick_offset: point.tick_offset,
                    velocity_mult: point.velocity_mult,
                })
                .collect(),
            length_ticks: 0,
        };
        self.upsert_groove(contract).then_some(next_id)
    }

    pub fn extract_groove_diagnostic_json(
        &self,
        track_id: u32,
        grid_beats: f32,
        start_sample: u64,
        end_sample: u64,
    ) -> String {
        if track_id == 0
            || start_sample >= end_sample
            || !grid_beats.is_finite()
            || !(0.001..=16.0).contains(&grid_beats)
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_groove_extract",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string();
        }
        match self.extract_groove_from_midi(track_id, grid_beats, start_sample, end_sample) {
            Some(groove_id) => serde_json::json!({
                "ok": true,
                "operation": "extract_groove",
                "track_id": track_id,
                "grid_beats": grid_beats,
                "groove_id": groove_id,
            })
            .to_string(),
            None => serde_json::json!({
                "ok": false,
                "code": "groove_extract_rejected",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }

    fn apply_groove_counts(
        &self,
        track_id: u32,
        range: Option<(u64, u64)>,
        groove_id: u32,
        strength: f32,
    ) -> Result<(usize, usize), &'static str> {
        if track_id == 0
            || groove_id == 0
            || !strength.is_finite()
            || !(0.0..=1.0).contains(&strength)
            || range.is_some_and(|(start, end)| start >= end)
        {
            return Err("invalid_groove_apply");
        }
        let Some(template) = self.groove_template(groove_id) else {
            return Err("groove_not_found");
        };
        let orchestrator = crate::groove::GrooveOrchestrator {
            library: vec![crate::groove::GrooveMap {
                name: template.name.clone(),
                points: template
                    .points
                    .iter()
                    .map(|point| crate::groove::GroovePoint {
                        source_tick: point.source_tick,
                        tick_offset: point.tick_offset,
                        velocity_mult: point.velocity_mult,
                    })
                    .collect(),
                length_ticks: template.length_ticks,
            }],
        };
        let ppqn = crate::project_contracts::GROOVE_TICKS_PER_BEAT as f64;
        let matched = std::cell::Cell::new(0usize);
        let changed = std::cell::Cell::new(0usize);
        let applied = self.transform_scheduled_midi_notes(|notes| {
            for note in notes.iter_mut().filter(|note| {
                note.track_id == track_id
                    && range.is_none_or(|(start, end)| {
                        note.start_sample < end
                            && note.start_sample.saturating_add(note.length_samples) > start
                    })
            }) {
                matched.set(matched.get() + 1);
                let beat = self.samples_to_beats(note.start_sample);
                let tick = beat * ppqn;
                if !tick.is_finite() || tick < 0.0 || tick > u64::MAX as f64 {
                    return false;
                }
                let mut positions = [tick.round() as u64];
                let mut velocities = [f32::from(note.velocity)];
                orchestrator.apply_groove(&mut positions, Some(&mut velocities), 0, strength);
                if !velocities[0].is_finite() {
                    return false;
                }
                let new_start = self.beats_to_samples(positions[0] as f64 / ppqn);
                let new_velocity = velocities[0].round().clamp(1.0, 127.0) as u8;
                if new_start != note.start_sample || new_velocity != note.velocity {
                    changed.set(changed.get() + 1);
                    note.start_sample = new_start;
                    note.velocity = new_velocity;
                }
            }
            true
        });
        if !applied {
            return Err("scheduled_midi_groove_rejected");
        }
        Ok((matched.get(), changed.get()))
    }

    /// Applies a groove template to every note of one track inside one
    /// native undo step, preserving lyrics and other note attributes.
    pub fn apply_groove_to_track_midi(
        &self,
        track_id: u32,
        groove_id: u32,
        strength: f32,
    ) -> bool {
        self.apply_groove_counts(track_id, None, groove_id, strength)
            .is_ok()
    }

    pub fn apply_groove_to_track_midi_diagnostic_json(
        &self,
        track_id: u32,
        groove_id: u32,
        strength: f32,
    ) -> String {
        match self.apply_groove_counts(track_id, None, groove_id, strength) {
            Ok((matched, changed)) => serde_json::json!({
                "ok": true,
                "operation": "apply_groove_midi_range",
                "matched": matched,
                "changed": changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
                "groove_id": groove_id,
            })
            .to_string(),
        }
    }

    pub fn apply_groove_to_midi_range(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        groove_id: u32,
        strength: f32,
    ) -> bool {
        self.apply_groove_counts(
            track_id,
            Some((start_sample, end_sample)),
            groove_id,
            strength,
        )
        .is_ok()
    }

    pub fn apply_groove_to_midi_range_diagnostic_json(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        groove_id: u32,
        strength: f32,
    ) -> String {
        match self.apply_groove_counts(
            track_id,
            Some((start_sample, end_sample)),
            groove_id,
            strength,
        ) {
            Ok((matched, changed)) => serde_json::json!({
                "ok": true,
                "operation": "apply_groove_midi_range",
                "matched": matched,
                "changed": changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
                "groove_id": groove_id,
            })
            .to_string(),
        }
    }

    /// Per-track swing: offsets every off-cell note of one track toward the
    /// following grid line by `amount` of half a cell (same contract as the
    /// project-wide [`HirariCore::apply_midi_swing`]).
    pub fn swing_track_midi(&self, track_id: u32, subdivision_beats: f32, amount: f32) -> bool {
        let subdivision = self.beats_to_samples(subdivision_beats as f64);
        if subdivision == 0 || !amount.is_finite() || !subdivision_beats.is_finite() {
            return false;
        }
        self.transform_scheduled_midi_notes(|notes| {
            for note in notes.iter_mut().filter(|note| note.track_id == track_id) {
                let cell = note.start_sample / subdivision;
                if !cell.is_multiple_of(2) {
                    let offset = (subdivision as f64 * 0.5 * amount as f64).round();
                    let next = note.start_sample as f64 + offset;
                    if !next.is_finite() || next < 0.0 || next > u64::MAX as f64 {
                        return false;
                    }
                    note.start_sample = next as u64;
                }
            }
            true
        })
    }
}

// Clip controller events (pitch bend + continuous controllers): a
// bridge-side mirror of `ProjectDocument::clip_controller_events`,
// canonically sorted by (track, region, kind, sample). Whole-lane
// replace mirrors the note-contract replace idiom above
// (`transform_scheduled_midi_notes`): validate the whole batch
// fail-closed before touching the mirror, then swap one lane in a
// single locked write. Unlike notes this is deliberately NOT recorded
// in the native undo history: note undo anchors in the engine's
// realtime note store (`replace_midi_notes_with_entry_id`), and the
// engine has no controller store to anchor an entry in — adding one
// is an engine-FFI change outside this wave. The mirror follows the
// hitpoint/groove/marker precedent instead: edits dirty the project
// revision through the `RevisionedMutex` only, and rollback captures
// the mirror verbatim so a failed load restores it exactly.

type ClipControllerKindContract = crate::project_contracts::ClipControllerKind;
type ClipControllerEventContractRow = crate::project_contracts::ClipControllerEventContract;

fn clip_controller_sort_key(
    event: &ClipControllerEventContractRow,
) -> (u32, u32, ClipControllerKindContract, u64) {
    (event.track_id, event.region_id, event.kind, event.sample)
}

fn clip_controller_kind_is_valid(kind: ClipControllerKindContract) -> bool {
    match kind {
        ClipControllerKindContract::PitchBend => true,
        ClipControllerKindContract::Cc { number } => number <= 127,
    }
}

fn clip_controller_diagnostic_json(
    operation: &str,
    track_id: u32,
    region_id: u32,
    kind: ClipControllerKindContract,
    result: Result<usize, &'static str>,
) -> String {
    match result {
        Ok(event_count) => serde_json::json!({
            "ok": true,
            "operation": operation,
            "track_id": track_id,
            "region_id": region_id,
            "kind": serde_json::to_value(kind).unwrap_or(serde_json::Value::Null),
            "event_count": event_count,
        })
        .to_string(),
        Err(code) => serde_json::json!({
            "ok": false,
            "code": code,
            "retryable": false,
            "track_id": track_id,
            "region_id": region_id,
            "kind": serde_json::to_value(kind).unwrap_or(serde_json::Value::Null),
        })
        .to_string(),
    }
}

impl HirariCore {
    /// Whether the lane's track (and region, when bound) exists in the
    /// live layout, returning the region's locked flag. `None` when the
    /// track or region is unknown; track-scoped lanes (`region_id == 0`)
    /// are never locked.
    fn clip_controller_lane_locked(&self, tid: u32, rid: u32) -> Option<bool> {
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let track = layout
            .as_array()?
            .iter()
            .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid)))?;
        if rid == 0 {
            return Some(false);
        }
        let region = track
            .get("regions")?
            .as_array()?
            .iter()
            .find(|region| region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(rid)))?;
        Some(
            region
                .get("locked")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        )
    }

    /// One lane's events in canonical (sample) order; empty when the
    /// lane holds none or the mirror lock is poisoned.
    pub fn clip_controller_events_lane(
        &self,
        track_id: u32,
        region_id: u32,
        kind: ClipControllerKindContract,
    ) -> Vec<ClipControllerEventContractRow> {
        if track_id == 0 || !clip_controller_kind_is_valid(kind) {
            return Vec::new();
        }
        self.clip_controller_events
            .lock()
            .map(|current| {
                current
                    .iter()
                    .filter(|event| {
                        event.track_id == track_id
                            && event.region_id == region_id
                            && event.kind == kind
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn clip_controller_events_json(&self) -> String {
        self.clip_controller_events
            .lock()
            .ok()
            .and_then(|value| serde_json::to_string(&*value).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Replace the whole mirror, refusing any batch that fails
    /// contract validation, canonical ordering, or the aggregate /
    /// per-lane caps. Used by project-load finalize after id remapping,
    /// mirroring `restore_hitpoints_json`.
    pub fn restore_clip_controller_events_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<ClipControllerEventContractRow>>(snapshot)
        else {
            return false;
        };
        if candidate.len() > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS {
            return false;
        }
        candidate.sort_by_key(clip_controller_sort_key);
        let mut lane_count = 0usize;
        let mut previous_lane: Option<(u32, u32, ClipControllerKindContract)> = None;
        let mut previous_key: Option<(u32, u32, ClipControllerKindContract, u64)> = None;
        for event in &candidate {
            if event.validate().is_err() {
                return false;
            }
            let key = clip_controller_sort_key(event);
            if previous_key.is_some_and(|previous| key <= previous) {
                return false;
            }
            previous_key = Some(key);
            let lane = (event.track_id, event.region_id, event.kind);
            lane_count = if previous_lane == Some(lane) {
                lane_count + 1
            } else {
                1
            };
            if lane_count > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS_PER_LANE {
                return false;
            }
            previous_lane = Some(lane);
        }
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    pub(crate) fn purge_region_clip_controller_events(&self, tid: u32, rid: u32) -> bool {
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return false;
        };
        current.retain(|event| !(event.track_id == tid && event.region_id == rid));
        true
    }

    pub(crate) fn purge_track_clip_controller_events(&self, tid: u32) -> bool {
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return false;
        };
        current.retain(|event| event.track_id != tid);
        true
    }

    /// Clone one region's rows onto a duplicate region (same track),
    /// mirroring `clone_region_hitpoints`. Count-safe: refuses rather
    /// than exceeding the project cap. Samples are absolute timeline
    /// samples and clone verbatim, like the hitpoint source samples.
    pub(crate) fn clone_region_clip_controller_events(
        &self,
        tid: u32,
        source_rid: u32,
        target_rid: u32,
    ) -> bool {
        if tid == 0 || source_rid == 0 || target_rid == 0 || source_rid == target_rid {
            return false;
        }
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return false;
        };
        let cloned: Vec<ClipControllerEventContractRow> = current
            .iter()
            .filter(|event| event.track_id == tid && event.region_id == source_rid)
            .cloned()
            .map(|mut event| {
                event.region_id = target_rid;
                event
            })
            .collect();
        if cloned.is_empty() {
            return true;
        }
        if current.len() + cloned.len() > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS {
            return false;
        }
        current.extend(cloned);
        current.sort_by_key(clip_controller_sort_key);
        true
    }

    fn set_clip_controller_events_inner(
        &self,
        track_id: u32,
        region_id: u32,
        kind: ClipControllerKindContract,
        events: &[ClipControllerEventContractRow],
    ) -> Result<usize, &'static str> {
        if track_id == 0 || !clip_controller_kind_is_valid(kind) {
            return Err("clip_controller_rejected");
        }
        let Some(locked) = self.clip_controller_lane_locked(track_id, region_id) else {
            return Err("clip_controller_lane_not_found");
        };
        if locked {
            return Err("clip_controller_rejected");
        }
        if events.len() > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS_PER_LANE {
            return Err("clip_controller_rejected");
        }
        // Fail-closed batch validation before any mutation: every row
        // must validate and belong to exactly this lane. Duplicate
        // samples collapse last-wins, matching the mirror's natural
        // (track, region, kind, sample) key.
        let mut by_sample: std::collections::BTreeMap<u64, ClipControllerEventContractRow> =
            std::collections::BTreeMap::new();
        for event in events {
            if event.validate().is_err()
                || event.track_id != track_id
                || event.region_id != region_id
                || event.kind != kind
            {
                return Err("clip_controller_rejected");
            }
            by_sample.insert(event.sample, event.clone());
        }
        let normalized: Vec<ClipControllerEventContractRow> = by_sample.into_values().collect();
        let count = normalized.len();
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return Err("clip_controller_rejected");
        };
        let others = current
            .iter()
            .filter(|event| {
                !(event.track_id == track_id
                    && event.region_id == region_id
                    && event.kind == kind)
            })
            .cloned()
            .collect::<Vec<_>>();
        if others.len() + count > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS {
            return Err("clip_controller_rejected");
        }
        let mut next = others;
        next.extend(normalized);
        next.sort_by_key(clip_controller_sort_key);
        *current = next;
        Ok(count)
    }

    /// Replace one controller lane wholesale. An empty batch clears
    /// the lane. Not recorded in the native undo history (see the
    /// module note above); the mirror revision still advances.
    pub fn set_clip_controller_events(
        &self,
        track_id: u32,
        region_id: u32,
        kind: ClipControllerKindContract,
        events: Vec<ClipControllerEventContractRow>,
    ) -> bool {
        self.set_clip_controller_events_inner(track_id, region_id, kind, &events)
            .is_ok()
    }

    pub fn set_clip_controller_events_diagnostic_json(
        &self,
        track_id: u32,
        region_id: u32,
        kind: ClipControllerKindContract,
        events: &[ClipControllerEventContractRow],
    ) -> String {
        clip_controller_diagnostic_json(
            "set_clip_controller_events",
            track_id,
            region_id,
            kind,
            self.set_clip_controller_events_inner(track_id, region_id, kind, events),
        )
    }
}
