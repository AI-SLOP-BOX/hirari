

impl HirariCore {


    pub fn flatten_region_audio_note_formant_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.flatten_region_audio_note_formant(tid, rid) {
            Some(flattened) => format!(
                "{{\"ok\":true,\"operation\":\"flatten_region_audio_note_formant\",\"track_id\":{},\"region_id\":{},\"flattened\":{}}}",
                tid, rid, flattened
            ),
            None => {
                "{\"code\":\"audio_note_formant_flatten_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Smooths every segment's anchor formant curve on the region with
    /// one [1, 2, 1] / 4 pass (endpoints and pitch anchors untouched),
    /// as one undo step. Returns the number of segments whose anchors
    /// moved, or `None` when unavailable.
    pub fn smooth_region_audio_note_formant(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.smooth_region_audio_note_formant(tid, rid))
    }

    pub fn smooth_region_audio_note_formant_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.smooth_region_audio_note_formant(tid, rid) {
            Some(smoothed) => format!(
                "{{\"ok\":true,\"operation\":\"smooth_region_audio_note_formant\",\"track_id\":{},\"region_id\":{},\"smoothed\":{}}}",
                tid, rid, smoothed
            ),
            None => {
                "{\"code\":\"audio_note_formant_smooth_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Scales every segment's anchor pitch deviations on the region by
    /// `factor` (0 = flatten, 1 = unchanged, >1 = exaggerated), as one
    /// undo step. Returns the number of segments whose anchors moved,
    /// or `None` when unavailable or the factor is out of range.
    pub fn scale_region_audio_note_pitch_deviations(
        &self,
        tid: u32,
        rid: u32,
        factor: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !factor.is_finite() || !(0.0..=4.0).contains(&factor) {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.scale_region_audio_note_pitch_deviations(tid, rid, factor))
    }

    pub fn scale_region_audio_note_pitch_deviations_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        factor: f64,
    ) -> String {
        match self.scale_region_audio_note_pitch_deviations(tid, rid, factor) {
            Some(scaled) => format!(
                "{{\"ok\":true,\"operation\":\"scale_region_audio_note_pitch_deviations\",\"track_id\":{},\"region_id\":{},\"scaled\":{}}}",
                tid, rid, scaled
            ),
            None => {
                "{\"code\":\"audio_note_pitch_scale_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Scales one segment's anchor pitch deviations by `factor`
    /// (0 = flatten, 1 = unchanged, >1 = exaggerated), as one undo
    /// step. Formant anchors are untouched. Returns `Some(1)` when
    /// it moved, `Some(0)` when unchanged, `None` when
    /// unavailable/unknown/invalid or the factor is out of range.
    pub fn scale_region_audio_note_segment_pitch_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        factor: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !factor.is_finite()
            || !(0.0..=4.0).contains(&factor)
        {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.scale_region_audio_note_segment_pitch_deviations(tid, rid, segment_start, factor)
        })
    }

    pub fn scale_region_audio_note_segment_pitch_deviations_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        factor: f64,
    ) -> String {
        match self.scale_region_audio_note_segment_pitch_deviations(tid, rid, segment_start, factor) {
            Some(scaled) => format!(
                "{{\"ok\":true,\"operation\":\"scale_region_audio_note_segment_pitch_deviations\",\"track_id\":{},\"region_id\":{},\"scaled\":{}}}",
                tid, rid, scaled
            ),
            None => {
                "{\"code\":\"audio_note_segment_pitch_scale_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Scales the named segments' anchor pitch deviations by
    /// `factor` (0 = flatten, 1 = unchanged, >1 = exaggerated), as
    /// one undo step. Formant anchors are untouched. Unknown starts
    /// are skipped; returns the number of segments that moved. An
    /// empty selection is `Some(0)` with no undo entry; invalid
    /// starts or an out-of-range factor refuse.
    pub fn scale_region_audio_note_selected_pitch_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        factor: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !factor.is_finite() || !(0.0..=4.0).contains(&factor) {
            return None;
        }
        if segment_starts.is_empty() {
            return Some(0);
        }
        if segment_starts
            .iter()
            .any(|start| !start.is_finite() || *start < 0.0)
        {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.scale_region_audio_note_selected_pitch_deviations(
                tid,
                rid,
                segment_starts,
                factor,
            )
        })
    }

    pub fn scale_region_audio_note_selected_pitch_deviations_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        factor: f64,
    ) -> String {
        match self.scale_region_audio_note_selected_pitch_deviations(tid, rid, segment_starts, factor) {
            Some(scaled) => format!(
                "{{\"ok\":true,\"operation\":\"scale_region_audio_note_selected_pitch_deviations\",\"track_id\":{},\"region_id\":{},\"scaled\":{}}}",
                tid, rid, scaled
            ),
            None => {
                "{\"code\":\"audio_note_selected_pitch_scale_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Scales one segment's anchor formant deviations by `factor`
    /// (0 = flatten, 1 = unchanged, >1 = exaggerated), as one undo
    /// step. Pitch anchors are untouched. Returns `Some(1)` when
    /// it moved, `Some(0)` when unchanged, `None` when
    /// unavailable/unknown/invalid or the factor is out of range.
    pub fn scale_region_audio_note_segment_formant_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        factor: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !factor.is_finite()
            || !(0.0..=4.0).contains(&factor)
        {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.scale_region_audio_note_segment_formant_deviations(
                tid,
                rid,
                segment_start,
                factor,
            )
        })
    }

    pub fn scale_region_audio_note_segment_formant_deviations_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        factor: f64,
    ) -> String {
        match self.scale_region_audio_note_segment_formant_deviations(tid, rid, segment_start, factor) {
            Some(scaled) => format!(
                "{{\"ok\":true,\"operation\":\"scale_region_audio_note_segment_formant_deviations\",\"track_id\":{},\"region_id\":{},\"scaled\":{}}}",
                tid, rid, scaled
            ),
            None => {
                "{\"code\":\"audio_note_segment_formant_scale_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Scales the named segments' anchor formant deviations by
    /// `factor` (0 = flatten, 1 = unchanged, >1 = exaggerated), as
    /// one undo step. Pitch anchors are untouched. Unknown starts
    /// are skipped; returns the number of segments that moved. An
    /// empty selection is `Some(0)` with no undo entry; invalid
    /// starts or an out-of-range factor refuse.
    pub fn scale_region_audio_note_selected_formant_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        factor: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !factor.is_finite() || !(0.0..=4.0).contains(&factor) {
            return None;
        }
        if segment_starts.is_empty() {
            return Some(0);
        }
        if segment_starts
            .iter()
            .any(|start| !start.is_finite() || *start < 0.0)
        {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.scale_region_audio_note_selected_formant_deviations(
                tid,
                rid,
                segment_starts,
                factor,
            )
        })
    }

    pub fn scale_region_audio_note_selected_formant_deviations_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        factor: f64,
    ) -> String {
        match self.scale_region_audio_note_selected_formant_deviations(tid, rid, segment_starts, factor) {
            Some(scaled) => format!(
                "{{\"ok\":true,\"operation\":\"scale_region_audio_note_selected_formant_deviations\",\"track_id\":{},\"region_id\":{},\"scaled\":{}}}",
                tid, rid, scaled
            ),
            None => {
                "{\"code\":\"audio_note_selected_formant_scale_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Scales every segment's anchor formant deviations on the region
    /// by `factor` (0 = flatten, 1 = unchanged, >1 = exaggerated) as
    /// one undo step. Pitch anchors are untouched. Returns the number
    /// of segments whose anchors moved, or `None` when unavailable or
    /// the factor is out of range.
    pub fn scale_region_audio_note_formant_deviations(
        &self,
        tid: u32,
        rid: u32,
        factor: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !factor.is_finite() || !(0.0..=4.0).contains(&factor) {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.scale_region_audio_note_formant_deviations(tid, rid, factor))
    }

    pub fn scale_region_audio_note_formant_deviations_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        factor: f64,
    ) -> String {
        match self.scale_region_audio_note_formant_deviations(tid, rid, factor) {
            Some(scaled) => format!(
                "{{\"ok\":true,\"operation\":\"scale_region_audio_note_formant_deviations\",\"track_id\":{},\"region_id\":{},\"scaled\":{}}}",
                tid, rid, scaled
            ),
            None => {
                "{\"code\":\"audio_note_formant_scale_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Sets one segment's pitch offset so its base pitch
    /// (detected + offset) lands exactly on `target_pitch` (a MIDI
    /// note number, fractional values allowed), as one undo step.
    /// Refuses when the required offset would exceed the pitch limit.
    pub fn set_region_audio_note_segment_pitch_target(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        target_pitch: f64,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !target_pitch.is_finite()
            || !(0.0..=127.0).contains(&target_pitch)
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_region_audio_note_segment_pitch_target(tid, rid, segment_start, target_pitch)
        })
    }

    pub fn set_region_audio_note_segment_pitch_target_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        target_pitch: f64,
    ) -> String {
        if self.set_region_audio_note_segment_pitch_target(tid, rid, segment_start, target_pitch) {
            format!("{{\"ok\":true,\"operation\":\"set_region_audio_note_segment_pitch_target\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_segment_pitch_target_rejected\",\"retryable\":false}".to_owned()
        }
    }

    /// Sets the named segments' pitch offsets so each base pitch
    /// (detected + offset) lands exactly on `target_pitch` (a MIDI
    /// note number, fractional values allowed), as one undo step.
    /// Segments whose required offset would exceed the pitch limit
    /// refuse individually and are skipped; unknown starts are
    /// skipped. Returns the number of segments set. An empty
    /// selection is `Some(0)` with no undo entry; invalid
    /// starts/target refuse.
    pub fn set_region_audio_note_selected_pitch_target(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        target_pitch: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !target_pitch.is_finite()
            || !(0.0..=127.0).contains(&target_pitch)
        {
            return None;
        }
        if segment_starts.is_empty() {
            return Some(0);
        }
        if segment_starts
            .iter()
            .any(|start| !start.is_finite() || *start < 0.0)
        {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.set_region_audio_note_selected_pitch_target(
                tid,
                rid,
                segment_starts,
                target_pitch,
            )
        })
    }

    pub fn set_region_audio_note_selected_pitch_target_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        target_pitch: f64,
    ) -> String {
        match self.set_region_audio_note_selected_pitch_target(tid, rid, segment_starts, target_pitch) {
            Some(set) => format!(
                "{{\"ok\":true,\"operation\":\"set_region_audio_note_selected_pitch_target\",\"track_id\":{},\"region_id\":{},\"set\":{}}}",
                tid, rid, set
            ),
            None => {
                "{\"code\":\"audio_note_selected_pitch_target_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Sets one segment's formant offset to exactly `target_cents`
    /// (clamped range ±2400), as one undo step. Anchor deviations are
    /// relative and ride along. Refuses out-of-limit targets.
    pub fn set_region_audio_note_segment_formant_target(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        target_cents: f64,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !target_cents.is_finite()
            || target_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_region_audio_note_segment_formant_target(
                tid,
                rid,
                segment_start,
                target_cents,
            )
        })
    }

    pub fn set_region_audio_note_segment_formant_target_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        target_cents: f64,
    ) -> String {
        if self.set_region_audio_note_segment_formant_target(tid, rid, segment_start, target_cents)
        {
            format!("{{\"ok\":true,\"operation\":\"set_region_audio_note_segment_formant_target\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_segment_formant_target_rejected\",\"retryable\":false}"
                .to_owned()
        }
    }

    /// Sets the named segments' formant offsets to exactly
    /// `target_cents` (clamped range ±2400), as one undo step.
    /// Anchor deviations ride along. Unknown starts are skipped;
    /// returns the number of segments set. An empty selection is
    /// `Some(0)` with no undo entry; invalid starts or an
    /// out-of-range target refuse.
    pub fn set_region_audio_note_selected_formant_target(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        target_cents: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !target_cents.is_finite()
            || target_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
        {
            return None;
        }
        if segment_starts.is_empty() {
            return Some(0);
        }
        if segment_starts
            .iter()
            .any(|start| !start.is_finite() || *start < 0.0)
        {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.set_region_audio_note_selected_formant_target(
                tid,
                rid,
                segment_starts,
                target_cents,
            )
        })
    }

    pub fn set_region_audio_note_selected_formant_target_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        target_cents: f64,
    ) -> String {
        match self.set_region_audio_note_selected_formant_target(tid, rid, segment_starts, target_cents) {
            Some(set) => format!(
                "{{\"ok\":true,\"operation\":\"set_region_audio_note_selected_formant_target\",\"track_id\":{},\"region_id\":{},\"set\":{}}}",
                tid, rid, set
            ),
            None => {
                "{\"code\":\"audio_note_selected_formant_target_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Removes one anchor at `position_seconds` from the named segment,
    /// as one undo step.
    pub fn remove_region_audio_note_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        position_seconds: f64,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !position_seconds.is_finite()
            || position_seconds < segment_start
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.remove_region_audio_note_anchor(tid, rid, segment_start, position_seconds)
        })
    }

    pub fn remove_region_audio_note_anchor_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        position_seconds: f64,
    ) -> String {
        if self.remove_region_audio_note_anchor(tid, rid, segment_start, position_seconds) {
            format!("{{\"ok\":true,\"operation\":\"remove_region_audio_note_anchor\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_anchor_not_found\",\"retryable\":false}".to_owned()
        }
    }

    /// Snaps every segment boundary on the region to the project beat
    /// grid (`grid_beats` spacing, e.g. 0.25 for sixteenth notes at the
    /// current meter), as one undo step. Segments whose snapped bounds
    /// would invert or overlap a neighbour are left unchanged; anchors
    /// falling outside the new bounds are dropped. Returns the number
    /// of segments moved, or `None` when unavailable/invalid grid.
    pub fn quantize_region_audio_note_timing(
        &self,
        tid: u32,
        rid: u32,
        grid_beats: f64,
    ) -> Option<usize> {
        self.quantize_region_audio_note_timing_inner(tid, rid, grid_beats, None)
    }

    /// Selected-segment variant of
    /// [`Self::quantize_region_audio_note_timing`]: only the named
    /// segments snap to the grid; neighbours stay put and still bound
    /// acceptance. An empty selection is `Some(0)` with no undo entry;
    /// invalid starts refuse.
    pub fn quantize_region_audio_note_selected_timing(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        grid_beats: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        if segment_starts.is_empty() {
            return Some(0);
        }
        if segment_starts
            .iter()
            .any(|start| !start.is_finite() || *start < 0.0)
        {
            return None;
        }
        self.quantize_region_audio_note_timing_inner(tid, rid, grid_beats, Some(segment_starts))
    }

    fn quantize_region_audio_note_timing_inner(
        &self,
        tid: u32,
        rid: u32,
        grid_beats: f64,
        selected: Option<&[f64]>,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !grid_beats.is_finite() || grid_beats <= 0.0 || grid_beats > 64.0
        {
            return None;
        }
        let engine = self.engine_opt()?;
        let project_rate = engine.get_sample_rate();
        if !project_rate.is_finite() || project_rate <= 0.0 {
            return None;
        }
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let region = layout
            .as_array()?
            .iter()
            .find(|track| {
                track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
            })?
            .get("regions")?
            .as_array()?
            .iter()
            .find(|region| {
                region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(rid))
            })?;
        let warp_ratio = region
            .get("warp_ratio")
            .and_then(serde_json::Value::as_f64)
            .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
            .unwrap_or(1.0);
        let region_start = region.get("start")?.as_u64()? as f64;
        let to_timeline_samples = |seconds: f64| -> Option<u64> {
            let timeline = region_start + seconds * project_rate / warp_ratio;
            if !timeline.is_finite() || timeline < 0.0 || timeline > u64::MAX as f64 {
                return None;
            }
            Some(timeline.round() as u64)
        };
        let snap_seconds = |seconds: f64| -> Option<f64> {
            let beat = self.samples_to_beats(to_timeline_samples(seconds)?);
            if !beat.is_finite() {
                return None;
            }
            let snapped_beat = (beat / grid_beats).round() * grid_beats;
            let snapped_samples = self.beats_to_samples(snapped_beat) as f64;
            let snapped_seconds = (snapped_samples - region_start) * warp_ratio / project_rate;
            if !snapped_seconds.is_finite() || snapped_seconds < 0.0 {
                return None;
            }
            Some(snapped_seconds)
        };
        let mut bounds: Vec<(f64, f64)> = Vec::new();
        if let Some(segments) = region.get("audio_note_segments").and_then(|v| v.as_array()) {
            for segment in segments {
                let (Some(start), Some(end)) = (
                    segment.get("start").and_then(serde_json::Value::as_f64),
                    segment.get("end").and_then(serde_json::Value::as_f64),
                ) else {
                    continue;
                };
                if start.is_finite() && end.is_finite() && end > start {
                    bounds.push((start, end));
                }
            }
        }
        let mut plan: Vec<(f64, f64, f64)> = Vec::new();
        let mut previous_end: Option<f64> = None;
        for (index, &(start, end)) in bounds.iter().enumerate() {
            let is_selected = selected
                .is_none_or(|sel| sel.iter().any(|candidate| (candidate - start).abs() < 1e-9));
            if !is_selected {
                previous_end = Some(end);
                continue;
            }
            let next_start = bounds.get(index + 1).map(|next| next.0);
            let accepted = snap_seconds(start).and_then(|snapped_start| {
                snap_seconds(end).map(|snapped_end| (snapped_start, snapped_end))
            });
            let mut result_end = end;
            if let Some((snapped_start, snapped_end)) = accepted {
                let overlaps_previous =
                    previous_end.is_some_and(|previous| snapped_start < previous);
                let overlaps_next = next_start.is_some_and(|next| snapped_end > next);
                if snapped_start < snapped_end && !overlaps_previous && !overlaps_next {
                    if (snapped_start - start).abs() > 1e-12 || (snapped_end - end).abs() > 1e-12 {
                        plan.push((start, snapped_start, snapped_end));
                    }
                    result_end = snapped_end;
                }
            }
            previous_end = Some(result_end);
        }
        if plan.is_empty() {
            return Some(0);
        }
        engine.quantize_region_audio_note_timing(tid, rid, &plan)
    }

    pub fn quantize_region_audio_note_timing_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        grid_beats: f64,
    ) -> String {
        match self.quantize_region_audio_note_timing(tid, rid, grid_beats) {
            Some(quantized) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_timing\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, quantized
            ),
            None => {
                "{\"code\":\"audio_note_timing_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }
}
