

impl HirariCore {

    /// Copies a whole arrangement section to `target_start_beat`. Same
    /// atomicity rules as the other section edits (fully-inside regions,
    /// sync groups as one unit, locked regions refuse). Returns the number
    /// of copied regions (0 = refused).
    pub fn arranger_section_copy(
        &self,
        start_beat: f64,
        end_beat: f64,
        target_start_beat: f64,
    ) -> usize {
        if !start_beat.is_finite()
            || !end_beat.is_finite()
            || !target_start_beat.is_finite()
            || end_beat <= start_beat
            || target_start_beat < 0.0
        {
            return 0;
        }
        let start_sample = self.beats_to_samples(start_beat.max(0.0));
        let end_sample = self.beats_to_samples(end_beat.max(0.0));
        let target_sample = self.beats_to_samples(target_start_beat.max(0.0));
        let Some(regions) = section_regions(self) else {
            return 0;
        };
        let Some(participants) = section_participants(&regions, start_sample, end_sample) else {
            return 0;
        };
        let Some(engine) = self.engine_opt() else {
            return 0;
        };
        let delta = i128::from(target_sample) - i128::from(start_sample);
        // Every destination must be representable before any write.
        let mut targets = Vec::with_capacity(participants.len());
        for region in &participants {
            let Some(target) = shifted_sample(region.start_sample, delta) else {
                return 0;
            };
            targets.push((region.track_id, region.region_id, target));
        }
        if engine.is_undo_transaction_active() {
            return 0;
        }
        self.begin_undo_transaction("Arrange Section Copy");
        if !engine.is_undo_transaction_active() {
            return 0;
        }
        let mut written = 0usize;
        for (tid, rid, target) in targets {
            let target_beat = self.samples_to_beats(target);
            if self.duplicate_region(tid, rid, target_beat) == 0 {
                let _ = self.abort_undo_transaction();
                return 0;
            }
            written += 1;
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return 0;
        }
        written
    }

    /// Flattens the arranger chain: every persisted section is copied, in
    /// timeline order, into a linear run appended after the current
    /// content (the Cubase "flatten as a copy" shape). One undo entry for
    /// the whole bake. Returns the number of copied regions (0 = refused).
    pub fn arranger_flatten(&self) -> usize {
        self.arranger_flatten_with_replace(false)
    }

    /// Cubase's "flatten + remove": bake the chain linearly and then delete
    /// the source regions, all inside the one undo entry. Returns the
    /// number of copied regions (0 = refused).
    pub fn arranger_flatten_in_place(&self) -> usize {
        self.arranger_flatten_with_replace(true)
    }

    fn arranger_flatten_with_replace(&self, replace: bool) -> usize {
        let Some(engine) = self.engine_opt() else {
            return 0;
        };
        let Some(regions) = section_regions(self) else {
            return 0;
        };
        // The cursor starts after the furthest content, so copies can
        // never collide with the source arrangement.
        let mut cursor = regions
            .iter()
            .map(|region| region.start_sample.saturating_add(region.len))
            .max()
            .unwrap_or(0);
        let segments = self
            .arranger_sections
            .lock()
            .ok()
            .map(|sections| sections.clone())
            .unwrap_or_default();
        // Plan the entire edit before registering any undo callbacks.
        let mut copies = Vec::new();
        for segment in &segments {
            let start = segment.start_sample;
            let end = segment.end_sample;
            let Some(participants) = section_participants(&regions, start, end) else {
                return 0;
            };
            let Some(next_cursor) = cursor.checked_add(end - start) else {
                return 0;
            };
            for region in participants {
                let target = cursor + (region.start_sample - start);
                copies.push((region, self.samples_to_beats(target)));
            }
            cursor = next_cursor;
        }
        if copies.is_empty() || engine.is_undo_transaction_active() {
            return 0;
        }

        self.begin_undo_transaction("Arrange Flatten");
        if !engine.is_undo_transaction_active() {
            return 0;
        }
        for (region, beat) in &copies {
            if self.duplicate_region(region.track_id, region.region_id, *beat) == 0 {
                let _ = self.abort_undo_transaction();
                return 0;
            }
        }
        if replace {
            for (region, _) in &copies {
                if !self.remove_region(region.track_id, region.region_id) {
                    let _ = self.abort_undo_transaction();
                    return 0;
                }
            }
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return 0;
        }
        copies.len()
    }

    // ---- Sample-editor destructive process ops: normalize / remove-DC / gain / silence ----
    //
    // Both ops process the region's audible source span
    // (`source_offset`..`+source_length`, effective length falling back
    // to the timeline `len`) at the source's native rate, read per
    // channel through the flatten-comp read pattern, then write the
    // processed span as a float WAV under Rendered Audio and swap it
    // into the same region inside one undo transaction, so region
    // identity and properties (fades, gain, position) survive and one
    // undo restores the original audio. Semantics decisions (v1):
    // - Normalize targets exactly 0 dBFS (peak 1.0); there is no
    //   headroom/limit parameter yet. Normalize-to-target is the same
    //   op with an explicit dBFS ceiling (finite and <= 0, else
    //   `invalid_target_dbfs` refuses before anything is read).
    // - Gain multiplies every sample by exactly 10^(dB/20) with no
    //   limiting/clamping (the float span may exceed 0 dBFS). Params
    //   must be finite with |dB| <= 48, else `invalid_gain_db` refuses
    //   before anything is read or written. A 0 dB gain, and any gain
    //   on an all-zero span, is a no-op success (`changed: false`, no
    //   transaction), mirroring the remove-DC no-op below.
    // - Silence zeroes the whole audible span; on an already-silent
    //   span it is a no-op success (`changed: false`, no transaction),
    //   again mirroring remove-DC rather than normalize.
    // - All ops process the whole audible span: the siblings take no
    //   selection range, so none of these do either (no range plumbing
    //   invented here).
    // - Refusals mirror the precedents: locked regions refuse
    //   (`region_locked`); looped, reversed, warped-ratio, warp-marked
    //   (hitpoint-slice refusal), or pitch-processed (flatten refusal)
    //   regions refuse as `unsupported_region` because the raw source
    //   span would not reproduce what playback hears.
    // - Normalize on an all-zero (or empty) span refuses with
    //   `region_silent`. Remove-DC on silence is a no-op success, as
    //   is any span whose per-channel |mean| is below 1e-6 on every
    //   channel: it returns true with `changed: false` and opens no
    //   undo transaction (an empty span still refuses `region_silent`
    //   for both ops, since there is nothing to process).
    // - Hitpoint mirror positions are expressed in original source
    //   frames and are not remapped across the swap in v1.

    /// Diagnostic twin shape shared by the process ops below.
    pub fn normalize_region_peak(&self, tid: u32, rid: u32) -> bool {
        self.process_region_audio_impl(tid, rid, RegionProcessOp::Normalize { target_dbfs: 0.0 })
            .is_ok()
    }

    pub fn normalize_region_peak_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.process_region_audio_impl(
            tid,
            rid,
            RegionProcessOp::Normalize { target_dbfs: 0.0 },
        ) {
            Ok(outcome) => serde_json::json!({
                "ok": true,
                "operation": "normalize_region_peak",
                "track_id": tid,
                "region_id": rid,
                "peak_before": outcome.peak_before,
                "gain_applied": outcome.gain_applied,
                "changed": outcome.changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    pub fn remove_region_dc(&self, tid: u32, rid: u32) -> bool {
        self.process_region_audio_impl(tid, rid, RegionProcessOp::RemoveDc)
            .is_ok()
    }

    pub fn remove_region_dc_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.process_region_audio_impl(tid, rid, RegionProcessOp::RemoveDc) {
            Ok(outcome) => serde_json::json!({
                "ok": true,
                "operation": "remove_region_dc",
                "track_id": tid,
                "region_id": rid,
                "dc_removed": outcome.dc_removed,
                "changed": outcome.changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    /// Applies a fixed gain of `gain_db` (exact linear factor
    /// 10^(dB/20), no limiting) to the region's audible span. Refuses
    /// non-finite or |dB| > 48 params with `invalid_gain_db`.
    pub fn apply_region_gain_db(&self, tid: u32, rid: u32, gain_db: f64) -> bool {
        self.process_region_audio_impl(tid, rid, RegionProcessOp::Gain { db: gain_db })
            .is_ok()
    }

    pub fn apply_region_gain_db_diagnostic_json(&self, tid: u32, rid: u32, gain_db: f64) -> String {
        match self.process_region_audio_impl(tid, rid, RegionProcessOp::Gain { db: gain_db }) {
            Ok(outcome) => serde_json::json!({
                "ok": true,
                "operation": "apply_region_gain_db",
                "track_id": tid,
                "region_id": rid,
                "gain_db": gain_db,
                "peak_before": outcome.peak_before,
                "gain_applied": outcome.gain_applied,
                "changed": outcome.changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    /// Zeroes the region's whole audible span in place (one undo step).
    pub fn silence_region(&self, tid: u32, rid: u32) -> bool {
        self.process_region_audio_impl(tid, rid, RegionProcessOp::Silence)
            .is_ok()
    }

    pub fn silence_region_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.process_region_audio_impl(tid, rid, RegionProcessOp::Silence) {
            Ok(outcome) => serde_json::json!({
                "ok": true,
                "operation": "silence_region",
                "track_id": tid,
                "region_id": rid,
                "peak_before": outcome.peak_before,
                "changed": outcome.changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    /// Peak-normalizes the region's audible span to `target_dbfs`
    /// (must be finite and <= 0, else `invalid_target_dbfs` refuses).
    pub fn normalize_region_peak_to(&self, tid: u32, rid: u32, target_dbfs: f64) -> bool {
        self.process_region_audio_impl(tid, rid, RegionProcessOp::Normalize { target_dbfs })
            .is_ok()
    }

    pub fn normalize_region_peak_to_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        target_dbfs: f64,
    ) -> String {
        match self.process_region_audio_impl(tid, rid, RegionProcessOp::Normalize { target_dbfs }) {
            Ok(outcome) => serde_json::json!({
                "ok": true,
                "operation": "normalize_region_peak_to",
                "track_id": tid,
                "region_id": rid,
                "target_dbfs": target_dbfs,
                "peak_before": outcome.peak_before,
                "gain_applied": outcome.gain_applied,
                "changed": outcome.changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    fn process_region_audio_impl(
        &self,
        tid: u32,
        rid: u32,
        op: RegionProcessOp,
    ) -> Result<RegionProcessOutcome, &'static str> {
        op.validate()?;
        let plan = RegionProcessPlan::Fixed {
            ops: vec![op],
            undo_label: op.undo_label(),
            file_name: op.file_name(),
        };
        self.run_region_process(tid, rid, plan)
    }

    /// Applies the region's enabled processing-history steps in order to
    /// its audio in one undo step, then removes the applied steps from the
    /// chain (disabled/bypassed steps stay). The history publication
    /// happens inside the same undo transaction, so undo restores both
    /// the original audio and the pre-apply enabled steps.
    pub fn apply_region_processing_chain(&self, tid: u32, rid: u32) -> bool {
        self.run_region_process(tid, rid, RegionProcessPlan::FromHistory)
            .is_ok()
    }

    /// Renders the enabled DOP chain into the preview sampler without
    /// applying it (listening evaluation / A-B). `with_chain == false`
    /// auditions the unprocessed source for comparison.
    pub fn preview_region_processing_chain(&self, tid: u32, rid: u32) -> bool {
        self.run_region_process(tid, rid, RegionProcessPlan::PreviewFromHistory)
            .is_ok()
    }

    pub fn preview_region_source(&self, tid: u32, rid: u32) -> bool {
        self.run_region_process(tid, rid, RegionProcessPlan::DryPreview)
            .is_ok()
    }

    pub fn preview_region_processing_chain_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.run_region_process(tid, rid, RegionProcessPlan::PreviewFromHistory) {
            Ok(outcome) => serde_json::json!({
                "ok": true,
                "operation": "preview_region_processing_chain",
                "track_id": tid,
                "region_id": rid,
                "applied": outcome.applied,
                "changed": outcome.changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    pub fn preview_region_source_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.run_region_process(tid, rid, RegionProcessPlan::DryPreview) {
            Ok(outcome) => serde_json::json!({
                "ok": true,
                "operation": "preview_region_source",
                "track_id": tid,
                "region_id": rid,
                "applied": outcome.applied,
                "changed": outcome.changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    pub fn apply_region_processing_chain_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.run_region_process(tid, rid, RegionProcessPlan::FromHistory) {
            Ok(outcome) => serde_json::json!({
                "ok": true,
                "operation": "apply_region_processing_chain",
                "track_id": tid,
                "region_id": rid,
                "applied": outcome.applied,
                "changed": outcome.changed,
                "peak_before": outcome.peak_before,
                "gain_applied": outcome.gain_applied,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }
}
