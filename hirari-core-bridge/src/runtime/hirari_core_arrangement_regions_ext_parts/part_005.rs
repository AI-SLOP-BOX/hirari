

impl HirariCore {


    /// Duplicates each named segment to its spec's `new_start`
    /// (duration and curve preserved, anchors shifted), as one
    /// undo step. Unknown starts and copies that would overlap any
    /// live segment are skipped individually; malformed specs
    /// refuse wholesale. Returns the number of copies inserted.
    /// An empty selection is `Some(0)` with no undo entry.
    pub fn duplicate_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64)],
    ) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        if specs.is_empty() {
            return Some(0);
        }
        if specs.iter().any(|&(orig, new_start)| {
            !orig.is_finite() || orig < 0.0 || !new_start.is_finite() || new_start < 0.0
        }) {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.duplicate_region_audio_note_selected_segments(tid, rid, specs)
        })
    }

    pub fn duplicate_region_audio_note_selected_segments_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64)],
    ) -> String {
        match self.duplicate_region_audio_note_selected_segments(tid, rid, specs) {
            Some(duplicated) => format!(
                "{{\"ok\":true,\"operation\":\"duplicate_region_audio_note_selected_segments\",\"track_id\":{},\"region_id\":{},\"duplicated\":{}}}",
                tid, rid, duplicated
            ),
            None => {
                "{\"code\":\"audio_note_selected_segments_duplicate_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Snaps one segment's anchor positions to the project beat grid
    /// (`grid_beats` spacing) through the tempo map, as one undo step.
    /// Neighbouring segments are untouched. Returns the number of
    /// anchors moved, or `None` when unavailable/unknown segment.
    pub fn quantize_region_audio_note_segment_anchor_timing(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        grid_beats: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !grid_beats.is_finite()
            || grid_beats <= 0.0
            || grid_beats > 64.0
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
        let segments = region.get("audio_note_segments")?.as_array()?;
        let segment = segments.iter().find(|segment| {
            segment
                .get("start")
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|start| (start - segment_start).abs() < 1e-9)
        })?;
        let seg_start = segment.get("start")?.as_f64()?;
        let seg_end = segment.get("end")?.as_f64()?;
        if !seg_start.is_finite() || !seg_end.is_finite() || seg_end <= seg_start {
            return None;
        }
        let snap_seconds = |seconds: f64| -> Option<f64> {
            let timeline = region_start + seconds * project_rate / warp_ratio;
            if !timeline.is_finite() || timeline < 0.0 || timeline > u64::MAX as f64 {
                return None;
            }
            let beat = self.samples_to_beats(timeline.round() as u64);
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
        let mut positions: Vec<f64> = segment
            .get("anchors")
            .and_then(|v| v.as_array())
            .map(|anchors| {
                anchors
                    .iter()
                    .filter_map(|anchor| anchor.get("position").and_then(serde_json::Value::as_f64))
                    .filter(|position| position.is_finite())
                    .collect()
            })
            .unwrap_or_default();
        positions.sort_by(|a, b| a.total_cmp(b));
        let mut plan: Vec<(f64, f64, f64)> = Vec::new();
        let mut previous: Option<f64> = None;
        for old_position in positions {
            let Some(snapped) = snap_seconds(old_position) else {
                continue;
            };
            if snapped < seg_start || snapped > seg_end {
                continue;
            }
            if previous.is_some_and(|prev| snapped < prev - 1e-12) {
                continue;
            }
            if (snapped - old_position).abs() > 1e-12 {
                plan.push((seg_start, old_position, snapped));
            }
            previous = Some(snapped);
        }
        if plan.is_empty() {
            return Some(0);
        }
        engine.snap_region_audio_note_anchor_positions(tid, rid, &plan)
    }

    pub fn quantize_region_audio_note_segment_anchor_timing_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        grid_beats: f64,
    ) -> String {
        match self.quantize_region_audio_note_segment_anchor_timing(tid, rid, segment_start, grid_beats) {
            Some(moved) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_segment_anchor_timing\",\"track_id\":{},\"region_id\":{},\"moved\":{}}}",
                tid, rid, moved
            ),
            None => {
                "{\"code\":\"audio_note_anchor_timing_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Shifts one segment's formant offset by `delta_cents` (clamped
    /// to the formant limit), as one undo step. Anchor deviations ride
    /// along. Returns `Some(1)` when it moved, `Some(0)` when already
    /// saturated, `None` when unavailable/unknown segment/invalid.
    pub fn shift_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_cents: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !delta_cents.is_finite()
            || delta_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
        {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.shift_region_audio_note_segment_formant(tid, rid, segment_start, delta_cents)
        })
    }

    pub fn shift_region_audio_note_segment_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_cents: f64,
    ) -> String {
        match self.shift_region_audio_note_segment_formant(tid, rid, segment_start, delta_cents) {
            Some(shifted) => format!(
                "{{\"ok\":true,\"operation\":\"shift_region_audio_note_segment_formant\",\"track_id\":{},\"region_id\":{},\"shifted\":{}}}",
                tid, rid, shifted
            ),
            None => {
                "{\"code\":\"audio_note_segment_formant_shift_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Shifts the named segments' formant offsets by `delta_cents`
    /// (clamped to the formant limit), as one undo step. Unknown
    /// starts are skipped; returns the number of segments that moved.
    /// An empty selection is `Some(0)` with no undo entry; invalid
    /// starts or an out-of-range delta refuse.
    pub fn shift_region_audio_note_selected_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        delta_cents: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !delta_cents.is_finite()
            || delta_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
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
            engine.shift_region_audio_note_selected_formant(tid, rid, segment_starts, delta_cents)
        })
    }

    pub fn shift_region_audio_note_selected_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        delta_cents: f64,
    ) -> String {
        match self.shift_region_audio_note_selected_formant(tid, rid, segment_starts, delta_cents) {
            Some(shifted) => format!(
                "{{\"ok\":true,\"operation\":\"shift_region_audio_note_selected_formant\",\"track_id\":{},\"region_id\":{},\"shifted\":{}}}",
                tid, rid, shifted
            ),
            None => {
                "{\"code\":\"audio_note_selected_formant_shift_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Shifts one segment's pitch offset by `delta_cents` (clamped to
    /// the pitch limit), as one undo step. Anchor deviations ride
    /// along. Returns `Some(1)` when it moved, `Some(0)` when already
    /// saturated, `None` when unavailable/unknown/invalid.
    pub fn shift_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_cents: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !delta_cents.is_finite()
            || delta_cents.abs() > crate::dsp_limits::MAX_PITCH_CENTS
        {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.shift_region_audio_note_segment_pitch(tid, rid, segment_start, delta_cents)
        })
    }

    pub fn shift_region_audio_note_segment_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_cents: f64,
    ) -> String {
        match self.shift_region_audio_note_segment_pitch(tid, rid, segment_start, delta_cents) {
            Some(shifted) => format!(
                "{{\"ok\":true,\"operation\":\"shift_region_audio_note_segment_pitch\",\"track_id\":{},\"region_id\":{},\"shifted\":{}}}",
                tid, rid, shifted
            ),
            None => {
                "{\"code\":\"audio_note_segment_pitch_shift_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Shifts the named segments' pitch offsets by `delta_cents`
    /// (clamped to the pitch limit), as one undo step. Unknown
    /// starts are skipped; returns the number of segments that moved.
    /// An empty selection is `Some(0)` with no undo entry; invalid
    /// starts or an out-of-range delta refuse.
    pub fn shift_region_audio_note_selected_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        delta_cents: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !delta_cents.is_finite()
            || delta_cents.abs() > crate::dsp_limits::MAX_PITCH_CENTS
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
            engine.shift_region_audio_note_selected_pitch(tid, rid, segment_starts, delta_cents)
        })
    }

    pub fn shift_region_audio_note_selected_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        delta_cents: f64,
    ) -> String {
        match self.shift_region_audio_note_selected_pitch(tid, rid, segment_starts, delta_cents) {
            Some(shifted) => format!(
                "{{\"ok\":true,\"operation\":\"shift_region_audio_note_selected_pitch\",\"track_id\":{},\"region_id\":{},\"shifted\":{}}}",
                tid, rid, shifted
            ),
            None => {
                "{\"code\":\"audio_note_selected_pitch_shift_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Resets one segment to its detected pitch/formant, as one undo
    /// step: pitch/formant offsets and every anchor deviation go to
    /// zero (anchor positions kept). Returns `Some(1)` when it moved,
    /// `Some(0)` when already at the detected values, `None` when
    /// unavailable/unknown/invalid.
    pub fn reset_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.reset_region_audio_note_segment(tid, rid, segment_start))
    }

    pub fn reset_region_audio_note_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.reset_region_audio_note_segment(tid, rid, segment_start) {
            Some(reset) => format!(
                "{{\"ok\":true,\"operation\":\"reset_region_audio_note_segment\",\"track_id\":{},\"region_id\":{},\"reset\":{}}}",
                tid, rid, reset
            ),
            None => {
                "{\"code\":\"audio_note_segment_reset_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Resets the named segments to their detected pitch/formant,
    /// as one undo step: pitch/formant offsets and every anchor
    /// deviation go to zero (anchor positions kept). Unknown starts
    /// are skipped; returns the number of segments that moved. An
    /// empty selection is `Some(0)` with no undo entry; invalid
    /// starts refuse.
    pub fn reset_region_audio_note_selected_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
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
        self.engine_opt().and_then(|engine| {
            engine.reset_region_audio_note_selected_segment(tid, rid, segment_starts)
        })
    }

    pub fn reset_region_audio_note_selected_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.reset_region_audio_note_selected_segment(tid, rid, segment_starts) {
            Some(reset) => format!(
                "{{\"ok\":true,\"operation\":\"reset_region_audio_note_selected_segment\",\"track_id\":{},\"region_id\":{},\"reset\":{}}}",
                tid, rid, reset
            ),
            None => {
                "{\"code\":\"audio_note_selected_segment_reset_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Resets every segment in the region to its detected
    /// pitch/formant, as one undo step: pitch/formant offsets and
    /// every anchor deviation go to zero (segments and anchor
    /// positions kept). Returns the number of segments that moved,
    /// or `None` when unavailable/invalid.
    pub fn reset_region_audio_note_segments(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.reset_region_audio_note_segments(tid, rid))
    }

    pub fn reset_region_audio_note_segments_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.reset_region_audio_note_segments(tid, rid) {
            Some(reset) => format!(
                "{{\"ok\":true,\"operation\":\"reset_region_audio_note_segments\",\"track_id\":{},\"region_id\":{},\"reset\":{}}}",
                tid, rid, reset
            ),
            None => {
                "{\"code\":\"audio_note_segment_reset_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Resets one segment's pitch side to its detected pitch, as one
    /// undo step: pitch offset and anchor pitch deviations go to zero
    /// (anchor positions and the whole formant side kept). Returns
    /// `Some(1)` when it moved, `Some(0)` when already clean, `None`
    /// when unavailable/unknown/invalid.
    pub fn reset_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.reset_region_audio_note_segment_pitch(tid, rid, segment_start)
        })
    }

    pub fn reset_region_audio_note_segment_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.reset_region_audio_note_segment_pitch(tid, rid, segment_start) {
            Some(reset) => format!(
                "{{\"ok\":true,\"operation\":\"reset_region_audio_note_segment_pitch\",\"track_id\":{},\"region_id\":{},\"reset\":{}}}",
                tid, rid, reset
            ),
            None => {
                "{\"code\":\"audio_note_segment_pitch_reset_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Resets the named segments' pitch sides to their detected
    /// pitch, as one undo step: pitch offsets and anchor pitch
    /// deviations go to zero (anchor positions and the whole
    /// formant side kept). Unknown starts are skipped; returns the
    /// number of segments that moved. An empty selection is
    /// `Some(0)` with no undo entry; invalid starts refuse.
    pub fn reset_region_audio_note_selected_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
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
        self.engine_opt().and_then(|engine| {
            engine.reset_region_audio_note_selected_segment_pitch(tid, rid, segment_starts)
        })
    }

    pub fn reset_region_audio_note_selected_segment_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.reset_region_audio_note_selected_segment_pitch(tid, rid, segment_starts) {
            Some(reset) => format!(
                "{{\"ok\":true,\"operation\":\"reset_region_audio_note_selected_segment_pitch\",\"track_id\":{},\"region_id\":{},\"reset\":{}}}",
                tid, rid, reset
            ),
            None => {
                "{\"code\":\"audio_note_selected_segment_pitch_reset_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Resets one segment's formant side to its detected formant, as
    /// one undo step: formant offset and anchor formant deviations go
    /// to zero (anchor positions and the whole pitch side kept).
    /// Returns `Some(1)` when it moved, `Some(0)` when already clean,
    /// `None` when unavailable/unknown/invalid.
    pub fn reset_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.reset_region_audio_note_segment_formant(tid, rid, segment_start)
        })
    }

    pub fn reset_region_audio_note_segment_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.reset_region_audio_note_segment_formant(tid, rid, segment_start) {
            Some(reset) => format!(
                "{{\"ok\":true,\"operation\":\"reset_region_audio_note_segment_formant\",\"track_id\":{},\"region_id\":{},\"reset\":{}}}",
                tid, rid, reset
            ),
            None => {
                "{\"code\":\"audio_note_segment_formant_reset_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Resets the named segments' formant sides to their detected
    /// formant, as one undo step: formant offsets and anchor
    /// formant deviations go to zero (anchor positions and the
    /// whole pitch side kept). Unknown starts are skipped; returns
    /// the number of segments that moved. An empty selection is
    /// `Some(0)` with no undo entry; invalid starts refuse.
    pub fn reset_region_audio_note_selected_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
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
        self.engine_opt().and_then(|engine| {
            engine.reset_region_audio_note_selected_segment_formant(tid, rid, segment_starts)
        })
    }

    pub fn reset_region_audio_note_selected_segment_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.reset_region_audio_note_selected_segment_formant(tid, rid, segment_starts) {
            Some(reset) => format!(
                "{{\"ok\":true,\"operation\":\"reset_region_audio_note_selected_segment_formant\",\"track_id\":{},\"region_id\":{},\"reset\":{}}}",
                tid, rid, reset
            ),
            None => {
                "{\"code\":\"audio_note_selected_segment_formant_reset_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Resets every segment's pitch side to its detected pitch, as
    /// one undo step: pitch offsets and anchor pitch deviations go
    /// to zero (formant sides kept). Returns the number of segments
    /// that moved, or `None` when unavailable/invalid.
    pub fn reset_region_audio_note_segments_pitch(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.reset_region_audio_note_segments_pitch(tid, rid))
    }

    pub fn reset_region_audio_note_segments_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
    ) -> String {
        match self.reset_region_audio_note_segments_pitch(tid, rid) {
            Some(reset) => format!(
                "{{\"ok\":true,\"operation\":\"reset_region_audio_note_segments_pitch\",\"track_id\":{},\"region_id\":{},\"reset\":{}}}",
                tid, rid, reset
            ),
            None => {
                "{\"code\":\"audio_note_pitch_reset_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Resets every segment's formant side to its detected formant,
    /// as one undo step: formant offsets and anchor formant
    /// deviations go to zero (pitch sides kept). Returns the number
    /// of segments that moved, or `None` when unavailable/invalid.
    pub fn reset_region_audio_note_segments_formant(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.reset_region_audio_note_segments_formant(tid, rid))
    }

    pub fn reset_region_audio_note_segments_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
    ) -> String {
        match self.reset_region_audio_note_segments_formant(tid, rid) {
            Some(reset) => format!(
                "{{\"ok\":true,\"operation\":\"reset_region_audio_note_segments_formant\",\"track_id\":{},\"region_id\":{},\"reset\":{}}}",
                tid, rid, reset
            ),
            None => {
                "{\"code\":\"audio_note_formant_reset_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn clear_region_audio_note_segments(&self, tid: u32, rid: u32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.clear_region_audio_note_segments(tid, rid))
    }

    /// Splits one VariAudio segment at `at_seconds` (strictly inside the
    /// segment), as one undo step. Both halves keep the detected pitch
    /// and offsets; anchors partition at the cut.
    pub fn split_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        at_seconds: f64,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !at_seconds.is_finite()
            || at_seconds <= segment_start
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.split_region_audio_note_segment(tid, rid, segment_start, at_seconds)
        })
    }

    /// Splits each named segment at its spec's cut point, as one
    /// undo step. Both halves keep the detected pitch and offsets;
    /// anchors partition at the cut. Unknown starts and cuts not
    /// strictly inside their segment are skipped individually;
    /// malformed specs refuse wholesale. Returns the number of
    /// segments split. An empty selection is `Some(0)` with no
    /// undo entry.
    pub fn split_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64)],
    ) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        if specs.is_empty() {
            return Some(0);
        }
        if specs
            .iter()
            .any(|&(orig, at)| !orig.is_finite() || orig < 0.0 || !at.is_finite())
        {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.split_region_audio_note_selected_segments(tid, rid, specs))
    }
}
