#[derive(Clone, Copy)]
struct ArrangementRegionState {
    track_id: u32,
    region_id: u32,
    start_sample: u64,
    sync_group: u32,
}

fn arrangement_region_states(core: &HirariCore) -> Option<Vec<ArrangementRegionState>> {
    let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json()).ok()?;
    let tracks = layout.as_array()?;
    let mut states = Vec::new();
    for track in tracks {
        let Some(track_id) = track
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
        else {
            continue;
        };
        let Some(regions) = track.get("regions").and_then(serde_json::Value::as_array) else {
            continue;
        };
        for region in regions {
            let Some(region_id) = region
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
            else {
                continue;
            };
            let Some(start_sample) = region.get("start").and_then(serde_json::Value::as_u64) else {
                continue;
            };
            let sync_group = region
                .get("sync_group")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0);
            states.push(ArrangementRegionState {
                track_id,
                region_id,
                start_sample,
                sync_group,
            });
        }
    }
    Some(states)
}

fn shifted_sample(sample: u64, delta: i128) -> Option<u64> {
    if delta >= 0 {
        sample.checked_add(u64::try_from(delta).ok()?)
    } else {
        sample.checked_sub(u64::try_from(-delta).ok()?)
    }
}

impl HirariCore {
    /// Move the live region and any region-bound MIDI as a single undo step.
    pub fn move_audio_region_to_track(&self, source: u32, destination: u32, region: u32, delta_beats: f64) -> bool {
        if source == destination || region == 0 || !delta_beats.is_finite() {
            return false;
        }
        let Some(engine) = self.engine_opt() else { return false; };
        if !matches!(engine.get_core().track_type_for_id(destination),
            Some(crate::engine_track::TRACK_TYPE_AUDIO | crate::engine_track::TRACK_TYPE_VOCAL))
        {
            return false;
        }
        // A comp take binds track identity and recorded ranges as a unit.
        let Ok(comp) = self.comping.lock() else { return false; };
        if comp.takes.iter().any(|take| take.regions.iter().any(|link| link.track_id == source && link.region_id == region)) {
            return false;
        }
        drop(comp);
        let Some(old_start) = arrangement_region_states(self).and_then(|states| states.into_iter()
            .find(|item| item.track_id == source && item.region_id == region).map(|item| item.start_sample)) else {
            return false;
        };
        let start = if delta_beats == 0.0 { old_start } else {
            self.beats_to_samples((self.samples_to_beats(old_start) + delta_beats).max(0.0))
        };
        let delta = i128::from(start) - i128::from(old_start);
        // The region and its MIDI links share a rollback boundary. Leave an
        // existing edit transaction to its owner.
        if engine.is_undo_transaction_active() {
            return false;
        }
        self.begin_undo_transaction("Move Region Between Tracks");
        if !engine.is_undo_transaction_active() {
            return false;
        }
        let moved = crate::region_edit_host::transfer_region(engine.get_core().host(), source, destination, region, start);
        let moved = moved && self.mutate_midi_note_contracts(true, |notes| {
            for note in notes.iter_mut().filter(|note| note.track_id == source && note.region_id == region) {
                let Some(target) = shifted_sample(note.start_sample, delta) else { return false; };
                note.track_id = destination;
                note.start_sample = target;
            }
            true
        });
        if !moved {
            let _ = self.abort_undo_transaction();
            return false;
        }
        self.end_undo_transaction()
    }

    pub(crate) fn move_region_to_sample(&self, tid: u32, rid: u32, start_sample: u64) -> bool {
        tid != 0
            && rid != 0
            && self
                .engine_opt()
                .is_some_and(|engine| engine.move_region(tid, rid, start_sample as f64))
    }

    pub(crate) fn split_region_at_sample_with_right_id(
        &self,
        tid: u32,
        rid: u32,
        split_sample: u64,
    ) -> u32 {
        if tid == 0 || rid == 0 {
            return 0;
        }
        self.engine_opt().map_or(0, |engine| {
            engine.split_region_with_right_id(tid, rid, split_sample as f64)
        })
    }

    pub fn move_region(&self, tid: u32, rid: u32, start: f64) -> bool {
        if tid == 0 || rid == 0 || !start.is_finite() || start < 0.0 {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Some(states) = arrangement_region_states(self) else {
            return false;
        };
        let Some(region) = states
            .iter()
            .find(|region| region.track_id == tid && region.region_id == rid)
        else {
            return false;
        };
        let start_sample = self.beats_to_samples(start);
        let delta = i128::from(start_sample) - i128::from(region.start_sample);
        let mut notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes.clone(),
            Err(_) => return false,
        };
        let mut changed_notes = false;
        for note in &mut notes {
            if note.track_id == tid && note.region_id == rid {
                let Some(next_start) = shifted_sample(note.start_sample, delta) else {
                    return false;
                };
                note.start_sample = next_start;
                if note.validate().is_err() {
                    return false;
                }
                changed_notes = true;
            }
        }
        let owns_transaction = !engine.is_undo_transaction_active();
        if owns_transaction {
            self.begin_undo_transaction("Move Region");
        }
        if !engine.move_region(tid, rid, start_sample as f64) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }
        if changed_notes && !self.replace_midi_note_contracts(notes, true) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }
        !owns_transaction || self.end_undo_transaction()
    }
    pub fn move_region_sync_group(&self, tid: u32, rid: u32, start: f64) -> bool {
        if tid == 0 || rid == 0 || !start.is_finite() || start < 0.0 {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Some(states) = arrangement_region_states(self) else {
            return false;
        };
        let Some(anchor) = states
            .iter()
            .find(|region| region.track_id == tid && region.region_id == rid)
        else {
            return false;
        };
        if anchor.sync_group == 0 {
            return false;
        }
        let group_regions = states
            .iter()
            .filter(|region| region.sync_group == anchor.sync_group)
            .map(|region| (region.track_id, region.region_id))
            .collect::<std::collections::HashSet<_>>();
        let start_sample = self.beats_to_samples(start);
        let delta = i128::from(start_sample) - i128::from(anchor.start_sample);
        let mut notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes.clone(),
            Err(_) => return false,
        };
        let mut changed_notes = false;
        for note in &mut notes {
            if group_regions.contains(&(note.track_id, note.region_id)) {
                let Some(next_start) = shifted_sample(note.start_sample, delta) else {
                    return false;
                };
                note.start_sample = next_start;
                if note.validate().is_err() {
                    return false;
                }
                changed_notes = true;
            }
        }
        let owns_transaction = !engine.is_undo_transaction_active();
        if owns_transaction {
            self.begin_undo_transaction("Move Region Sync Group");
        }
        if !engine.move_region_sync_group(tid, rid, start_sample as f64) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }
        if changed_notes && !self.replace_midi_note_contracts(notes, true) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }
        !owns_transaction || self.end_undo_transaction()
    }
    pub fn split_region(&self, tid: u32, rid: u32, beat: f64) -> bool {
        if tid == 0 || rid == 0 || !beat.is_finite() || beat <= 0.0 {
            return false;
        }
        let split_sample = self.beats_to_samples(beat.max(0.0));
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let owns_transaction = !engine.is_undo_transaction_active();
        if owns_transaction {
            self.begin_undo_transaction("Split Region");
        }
        let right_region_id = engine.split_region_with_right_id(tid, rid, split_sample as f64);
        if right_region_id == 0 {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }

        // Keep MIDI authoring ownership aligned with the new arrangement
        // regions. Notes beginning at or after the cut belong to the right
        // clip; notes that began before it retain their identity and timing.
        let mut notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes.clone(),
            Err(_) => {
                if owns_transaction {
                    let _ = self.abort_undo_transaction();
                }
                return false;
            }
        };
        let mut changed = false;
        for note in &mut notes {
            if note.track_id == tid && note.region_id == rid && note.start_sample >= split_sample {
                note.region_id = right_region_id;
                changed = true;
            }
        }
        if changed && !self.replace_midi_note_contracts(notes, true) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }
        if owns_transaction && !self.end_undo_transaction() {
            return false;
        }
        true
    }
    pub fn duplicate_region(&self, tid: u32, rid: u32, start: f64) -> u32 {
        if tid == 0 || rid == 0 || !start.is_finite() || start < 0.0 {
            return 0;
        }
        let Some(engine) = self.engine_opt() else {
            return 0;
        };
        let Some(states) = arrangement_region_states(self) else {
            return 0;
        };
        let Some(source) = states
            .iter()
            .find(|region| region.track_id == tid && region.region_id == rid)
        else {
            return 0;
        };
        let start_sample = self.beats_to_samples(start);
        let delta = i128::from(start_sample) - i128::from(source.start_sample);
        let source_notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes
                .iter()
                .filter(|note| note.track_id == tid && note.region_id == rid)
                .cloned()
                .collect::<Vec<_>>(),
            Err(_) => return 0,
        };
        let has_source_notes = !source_notes.is_empty();
        let owns_transaction = !engine.is_undo_transaction_active();
        if owns_transaction {
            self.begin_undo_transaction("Duplicate Region");
        }
        let duplicate_id = engine.duplicate_region(tid, rid, start_sample);
        if duplicate_id == 0 {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return 0;
        }
        if !self.clone_region_hitpoints(rid, duplicate_id) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return 0;
        }
        if !self.clone_region_clip_controller_events(tid, rid, duplicate_id) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return 0;
        }
        let mut notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes.clone(),
            Err(_) => {
                if owns_transaction {
                    let _ = self.abort_undo_transaction();
                }
                return 0;
            }
        };
        for mut note in source_notes {
            let Some(next_start) = shifted_sample(note.start_sample, delta) else {
                if owns_transaction {
                    let _ = self.abort_undo_transaction();
                }
                return 0;
            };
            note.region_id = duplicate_id;
            note.start_sample = next_start;
            if note.validate().is_err() {
                if owns_transaction {
                    let _ = self.abort_undo_transaction();
                }
                return 0;
            }
            notes.push(note);
        }
        if notes.len() > 100_000
            || (has_source_notes && !self.replace_midi_note_contracts(notes, true))
        {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return 0;
        }
        if owns_transaction && !self.end_undo_transaction() {
            return 0;
        }
        duplicate_id
    }
    pub fn remove_region(&self, tid: u32, rid: u32) -> bool {
        if tid == 0 || rid == 0 {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let mut notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes.clone(),
            Err(_) => return false,
        };
        let before_len = notes.len();
        notes.retain(|note| note.track_id != tid || note.region_id != rid);
        let changed_notes = notes.len() != before_len;
        // Region-bound step patterns die with their region; track-scoped
        // rows (region_id == 0) survive because `rid` is never zero here.
        let mut patterns = match self.step_sequencer_patterns.lock() {
            Ok(patterns) => patterns.clone(),
            Err(_) => return false,
        };
        let patterns_before_len = patterns.len();
        patterns.retain(|pattern| pattern.region_id != rid);
        let changed_patterns = patterns.len() != patterns_before_len;
        let owns_transaction = !engine.is_undo_transaction_active();
        if owns_transaction {
            self.begin_undo_transaction("Remove Region");
        }
        if !engine.remove_region(tid, rid) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }
        if changed_notes && !self.replace_midi_note_contracts(notes, true) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }
        if !self.purge_region_hitpoints(rid) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }
        if !self.purge_region_clip_controller_events(tid, rid) {
            if owns_transaction {
                let _ = self.abort_undo_transaction();
            }
            return false;
        }
        if changed_patterns {
            match self.step_sequencer_patterns.lock() {
                Ok(mut current) => *current = patterns,
                Err(_) => {
                    if owns_transaction {
                        let _ = self.abort_undo_transaction();
                    }
                    return false;
                }
            }
        }
        !owns_transaction || self.end_undo_transaction()
    }
    pub fn set_region_muted(&self, tid: u32, rid: u32, muted: bool) -> bool {
        if tid == 0 || rid == 0 {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.set_region_muted(tid, rid, muted))
    }
    pub fn set_region_locked(&self, tid: u32, rid: u32, locked: bool) -> bool {
        if tid == 0 || rid == 0 {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.set_region_locked(tid, rid, locked))
    }
    pub fn set_region_comp_ranges(
        &self,
        tid: u32,
        rid: u32,
        ranges: &[(u64, u64, u64, u64)],
        managed: bool,
    ) -> bool {
        // Admissibility is owned by the Rust core (hirari_region_comp_ranges_validate).
        // This layer used to re-implement part of it and silently skipped the
        // ordering and region-bounds checks, so an out-of-order batch could be
        // accepted here and rejected one layer down.
        if tid == 0 || rid == 0 || ranges.len() > 4096 {
            return false;
        }
        let mut packed = Vec::with_capacity(ranges.len().saturating_mul(4));
        for (start, end, fade_in, fade_out) in ranges {
            packed.extend_from_slice(&[*start, *end, *fade_in, *fade_out]);
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_region_comp_ranges(tid, rid, packed.as_slice(), managed)
        })
    }
    pub fn append_region_processing(
        &self,
        tid: u32,
        rid: u32,
        step_id: u32,
        operation: &str,
        parameter: f32,
        enabled: bool,
    ) -> bool {
        // Trivial, region-independent rejections only. Everything else
        // (operation size, parameter finiteness, the 4096-step cap) is
        // adjudicated by the Rust store the region owns.
        if tid == 0 || rid == 0 || step_id == 0 || operation.is_empty() {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| {
                engine.append_region_processing(tid, rid, step_id, operation, parameter, enabled)
            })
    }
    pub fn clear_region_processing(&self, tid: u32, rid: u32) -> bool {
        if tid == 0 || rid == 0 {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.clear_region_processing(tid, rid))
    }
    pub fn set_region_gain(&self, tid: u32, rid: u32, gain: f32) -> bool {
        if !gain.is_finite() || !(-24.0..=24.0).contains(&gain) {
            return false;
        }
        self.engine_opt()
            .is_some_and(|e| e.set_region_gain(tid, rid, gain))
    }
    pub fn set_region_range_edit(
        &self,
        tid: u32,
        rid: u32,
        start: u64,
        end: u64,
        gain: f32,
        fade_in: u32,
        fade_out: u32,
    ) -> bool {
        // Range-edit gain shares the engine apply / project admission cap
        // (`MAX_RANGE_EDIT_GAIN`): a loaded document may carry gains up to
        // that bound, so authoring must admit the same range.
        if tid == 0
            || rid == 0
            || start >= end
            || !gain.is_finite()
            || !(0.0..=crate::region_processing::MAX_RANGE_EDIT_GAIN).contains(&gain)
        {
            return false;
        }
        self.engine_opt().is_some_and(|e| {
            e.set_region_range_edit(tid, rid, start, end, gain, fade_in as u64, fade_out as u64)
        })
    }
    pub fn clear_region_range_edits(&self, tid: u32, rid: u32) -> bool {
        if tid == 0 || rid == 0 {
            return false;
        }
        self.engine_opt()
            .is_some_and(|e| e.clear_region_range_edits(tid, rid))
    }
    /// Slips the source media inside the clip by `delta_samples` while the
    /// timeline placement stays fixed; one undo entry, refused for locked
    /// or warped regions by the geometry policy.
    pub fn slip_region(&self, tid: u32, rid: u32, delta_samples: f64) -> bool {
        if tid == 0 || rid == 0 {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.slip_region(tid, rid, delta_samples))
    }
    pub fn set_region_fades(&self, tid: u32, rid: u32, fade_in: f32, fade_out: f32) -> bool {
        if !fade_in.is_finite()
            || !fade_out.is_finite()
            || !(0.0..=1.0).contains(&fade_in)
            || !(0.0..=1.0).contains(&fade_out)
        {
            return false;
        }
        self.engine_opt()
            .is_some_and(|e| e.set_region_fades(tid, rid, fade_in, fade_out))
    }
    pub fn set_region_fade_shapes(
        &self,
        tid: u32,
        rid: u32,
        fade_in_shape: u8,
        fade_out_shape: u8,
    ) -> bool {
        if fade_in_shape > 3 || fade_out_shape > 3 {
            return false;
        }
        self.engine_opt().is_some_and(|e| {
            e.set_region_fade_shapes(tid, rid, fade_in_shape, fade_out_shape)
        })
    }
    pub fn set_region_reverse(&self, tid: u32, rid: u32, reverse: bool) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.set_region_reverse(tid, rid, reverse))
    }

    pub fn set_region_sync_group(&self, tid: u32, rid: u32, group: u32) -> bool {
        if tid == 0 || rid == 0 {
            return false;
        }
        self.engine_opt()
            .is_some_and(|e| e.set_region_sync_group(tid, rid, group))
    }

    /// Apply one transient map to the selected region and every audio member
    /// of its sync group. Marker creation and application stay non-destructive
    /// and are recorded as one native undo transaction.
    pub fn quantize_region_sync_group(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_index: u8,
        swing: f32,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !strength.is_finite()
            || !(0.0..=1.0).contains(&strength)
            || !swing.is_finite()
            || !(-1.0..=1.0).contains(&swing)
        {
            return false;
        }
        const GRID_BEATS: [f64; 13] = [
            1.0,
            0.5,
            0.25,
            0.125,
            0.0625,
            2.0 / 3.0,
            1.0 / 3.0,
            1.0 / 6.0,
            1.0 / 12.0,
            1.5,
            0.75,
            0.375,
            0.1875,
        ];
        let Some(grid_beats) = GRID_BEATS.get(grid_index as usize).copied() else {
            return false;
        };
        self.engine_opt().is_some_and(|engine| {
            engine.quantize_region_sync_group(tid, rid, strength, grid_beats, swing)
        })
    }

    /// Groove variant of [`Self::quantize_region_sync_group`]: the named
    /// template's points (converted from 960-PPQN ticks to beats) replace
    /// swing entirely.
    pub fn quantize_region_sync_group_with_groove(
        &self,
        tid: u32,
        rid: u32,
        groove_id: u32,
        strength: f32,
        grid_index: u8,
    ) -> bool {
        if tid == 0
            || rid == 0
            || groove_id == 0
            || !strength.is_finite()
            || !(0.0..=1.0).contains(&strength)
        {
            return false;
        }
        const GRID_BEATS: [f64; 13] = [
            1.0,
            0.5,
            0.25,
            0.125,
            0.0625,
            2.0 / 3.0,
            1.0 / 3.0,
            1.0 / 6.0,
            1.0 / 12.0,
            1.5,
            0.75,
            0.375,
            0.1875,
        ];
        let Some(grid_beats) = GRID_BEATS.get(grid_index as usize).copied() else {
            return false;
        };
        let Some(template) = self.groove_template(groove_id) else {
            return false;
        };
        let ppqn = crate::project_contracts::GROOVE_TICKS_PER_BEAT as f64;
        let points: Vec<crate::audio_quantizer::HirariAudioQuantizerGroovePoint> = template
            .points
            .iter()
            .map(|point| crate::audio_quantizer::HirariAudioQuantizerGroovePoint {
                tick_beats: point.source_tick as f64 / ppqn,
                offset_beats: f64::from(point.tick_offset) / ppqn,
            })
            .collect();
        let length_beats = template.length_ticks as f64 / ppqn;
        self.engine_opt().is_some_and(|engine| {
            engine.quantize_region_sync_group_groove(
                tid,
                rid,
                strength,
                grid_beats,
                &points,
                length_beats,
            )
        })
    }

    pub fn quantize_region_sync_group_with_groove_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        groove_id: u32,
        strength: f32,
        grid_index: u8,
    ) -> String {
        if tid == 0
            || rid == 0
            || groove_id == 0
            || !strength.is_finite()
            || !(0.0..=1.0).contains(&strength)
            || grid_index > 12
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_groove_quantize",
                "retryable": false,
                "groove_id": groove_id,
            })
            .to_string();
        }
        if self.groove_template(groove_id).is_none() {
            return serde_json::json!({
                "ok": false,
                "code": "groove_not_found",
                "retryable": false,
                "groove_id": groove_id,
            })
            .to_string();
        }
        if !self.quantize_region_sync_group_with_groove(tid, rid, groove_id, strength, grid_index)
        {
            return serde_json::json!({
                "ok": false,
                "code": "groove_quantize_rejected",
                "retryable": false,
                "groove_id": groove_id,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "quantize_region_sync_group_groove",
            "groove_id": groove_id,
            "grid_index": grid_index,
        })
        .to_string()
    }

    /// Hitpoints variant of [`Self::quantize_region_sync_group`]: the
    /// region's stored hitpoints (converted to timeline offsets) are
    /// the peaks for their grid cells. Refuses with no hitpoints,
    /// warped/looped/reversed regions, or existing warp markers.
    pub fn quantize_region_sync_group_with_hitpoints(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_index: u8,
        swing: f32,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !strength.is_finite()
            || !(0.0..=1.0).contains(&strength)
            || !swing.is_finite()
            || !(-1.0..=1.0).contains(&swing)
        {
            return false;
        }
        const GRID_BEATS: [f64; 13] = [
            1.0,
            0.5,
            0.25,
            0.125,
            0.0625,
            2.0 / 3.0,
            1.0 / 3.0,
            1.0 / 6.0,
            1.0 / 12.0,
            1.5,
            0.75,
            0.375,
            0.1875,
        ];
        let Some(grid_beats) = GRID_BEATS.get(grid_index as usize).copied() else {
            return false;
        };
        let Some(offsets) = self.hitpoint_timeline_offsets(tid, rid) else {
            return false;
        };
        self.engine_opt().is_some_and(|engine| {
            engine.quantize_region_sync_group_hitpoints(
                tid,
                rid,
                strength,
                grid_beats,
                swing,
                &offsets,
            )
        })
    }

    pub fn quantize_region_sync_group_with_hitpoints_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_index: u8,
        swing: f32,
    ) -> String {
        if tid == 0
            || rid == 0
            || !strength.is_finite()
            || !(0.0..=1.0).contains(&strength)
            || !swing.is_finite()
            || !(-1.0..=1.0).contains(&swing)
            || grid_index > 12
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_hitpoint_quantize",
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string();
        }
        if self.hitpoint_timeline_offsets(tid, rid).is_none() {
            return serde_json::json!({
                "ok": false,
                "code": "hitpoints_required",
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string();
        }
        if !self.quantize_region_sync_group_with_hitpoints(tid, rid, strength, grid_index, swing) {
            return serde_json::json!({
                "ok": false,
                "code": "hitpoint_quantize_rejected",
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "quantize_region_sync_group_hitpoints",
            "track_id": tid,
            "region_id": rid,
            "grid_index": grid_index,
        })
        .to_string()
    }

    pub fn region_quantize_status(&self, tid: u32, rid: u32) -> u8 {
        self.engine_opt()
            .map_or(0, |engine| engine.region_quantize_status(tid, rid))
    }

    pub fn finalize_region_quantize(&self, tid: u32, rid: u32) -> bool {
        tid != 0
            && rid != 0
            && self
                .engine_opt()
                .is_some_and(|engine| engine.finalize_region_quantize(tid, rid))
    }

    /// Analyze one or more selected takes against a reference take and queue
    /// non-destructive source-to-timeline warps. All regions must have the same
    /// unwarped sample span; final application is a separate UI-thread step.
    pub fn align_regions_to_reference(
        &self,
        reference_track: u32,
        reference_region: u32,
        targets: &[(u32, u32)],
    ) -> bool {
        if reference_track == 0 || reference_region == 0 || targets.is_empty() || targets.len() > 32
        {
            return false;
        }
        let mut target_tids = Vec::with_capacity(targets.len());
        let mut target_rids = Vec::with_capacity(targets.len());
        for &(track, region) in targets {
            if track == 0 || region == 0 || (track == reference_track && region == reference_region)
            {
                return false;
            }
            target_tids.push(track);
            target_rids.push(region);
        }
        let mut sorted = targets.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        if sorted.len() != targets.len() {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.align_regions_to_reference(
                reference_track,
                reference_region,
                &target_tids,
                &target_rids,
            )
        })
    }

    pub fn region_alignment_status(&self, reference_track: u32, reference_region: u32) -> u8 {
        if reference_track == 0 || reference_region == 0 {
            return 0;
        }
        self.engine_opt().map_or(0, |engine| {
            engine.region_alignment_status(reference_track, reference_region)
        })
    }

    pub fn finalize_region_alignment(&self, reference_track: u32, reference_region: u32) -> bool {
        reference_track != 0
            && reference_region != 0
            && self.engine_opt().is_some_and(|engine| {
                engine.finalize_region_alignment(reference_track, reference_region)
            })
    }
}

#[path = "hirari_core_arrangement_regions_ext.rs"]
mod regions_ext;

#[cfg(test)]
mod region_range_edit_gain_tests {
    fn write_tone_wav(path: &std::path::Path, sample_rate: u32, frames: u32) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 4);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 4).to_le_bytes());
        for i in 0..frames {
            let sample =
                (i as f32 / sample_rate as f32 * 440.0 * 2.0 * std::f32::consts::PI).sin() * 0.5;
            let pcm = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
            wav.extend_from_slice(&pcm.to_le_bytes());
            wav.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn stored_range_edit_gain(core: &crate::HirariCore) -> f32 {
        let document = core
            .project_document_snapshot_v2("candidate", core.get_tempo())
            .expect("project document snapshot must succeed");
        let edit = document
            .regions
            .iter()
            .flat_map(|region| region.range_edits.iter())
            .next()
            .expect("range edit must be stored");
        edit.gain
    }

    #[test]
    fn range_edit_gain_gate_matches_the_shared_engine_cap() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let directory = std::env::temp_dir().join(format!(
            "hirari-range-edit-gain-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        let wav = directory.join("tone.wav");
        write_tone_wav(&wav, 48_000, 4_800);
        assert!(
            core.add_region(audio, wav.to_string_lossy().as_ref(), 0.0),
            "fixture region must be created"
        );
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout must be JSON");
        let region_id = layout
            .as_array()
            .expect("layout must be an array")
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(audio)))
            .and_then(|track| track["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|region| region["id"].as_u64())
            .map(|id| id as u32)
            .expect("fixture region must exist in layout");

        // Gains above the old 4.0 authoring cap but within the shared
        // engine/document cap (16.0) must be admitted and stored.
        assert!(
            core.set_region_range_edit(audio, region_id, 100, 500, 8.0, 10, 20),
            "gain 8.0 must be admitted"
        );
        assert_eq!(stored_range_edit_gain(&core), 8.0);
        assert!(
            core.set_region_range_edit(audio, region_id, 100, 500, 16.0, 10, 20),
            "gain 16.0 at the shared cap must be admitted"
        );
        assert_eq!(stored_range_edit_gain(&core), 16.0);

        for rejected in [16.001f32, -0.1, f32::NAN, f32::INFINITY] {
            assert!(
                !core.set_region_range_edit(audio, region_id, 100, 500, rejected, 10, 20),
                "gain {rejected} must be refused"
            );
        }
        assert_eq!(
            stored_range_edit_gain(&core),
            16.0,
            "a refused gain must leave the stored edit untouched"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
