

impl HirariCore {


    pub fn split_region_audio_note_selected_segments_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64)],
    ) -> String {
        match self.split_region_audio_note_selected_segments(tid, rid, specs) {
            Some(split) => format!(
                "{{\"ok\":true,\"operation\":\"split_region_audio_note_selected_segments\",\"track_id\":{},\"region_id\":{},\"split\":{}}}",
                tid, rid, split
            ),
            None => {
                "{\"code\":\"audio_note_selected_segments_split_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Joins the segment at `segment_start` with its immediate successor
    /// when the two are contiguous, as one undo step. Detected pitch
    /// and offsets become duration-weighted averages; anchors merge.
    pub fn join_region_audio_note_segment(&self, tid: u32, rid: u32, segment_start: f64) -> bool {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.join_region_audio_note_segment(tid, rid, segment_start))
    }

    pub fn join_region_audio_note_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        if self.join_region_audio_note_segment(tid, rid, segment_start) {
            format!("{{\"ok\":true,\"operation\":\"join_region_audio_note_segment\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_segment_join_rejected\",\"retryable\":false}".to_owned()
        }
    }

    /// Joins each named segment with its immediate successor when
    /// contiguous, as one undo step. Starts are processed in
    /// descending order, so a selected contiguous run collapses
    /// onto its leftmost segment. Detected pitch and offsets become
    /// duration-weighted averages; anchors merge. Unknown starts,
    /// missing successors, and non-contiguous successors are
    /// skipped individually; malformed starts refuse wholesale.
    /// Returns the number of joins applied. An empty selection is
    /// `Some(0)` with no undo entry.
    pub fn join_region_audio_note_selected_segments(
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
            engine.join_region_audio_note_selected_segments(tid, rid, segment_starts)
        })
    }

    pub fn join_region_audio_note_selected_segments_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.join_region_audio_note_selected_segments(tid, rid, segment_starts) {
            Some(joined) => format!(
                "{{\"ok\":true,\"operation\":\"join_region_audio_note_selected_segments\",\"track_id\":{},\"region_id\":{},\"joined\":{}}}",
                tid, rid, joined
            ),
            None => {
                "{\"code\":\"audio_note_selected_segments_join_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    pub fn split_region_audio_note_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        at_seconds: f64,
    ) -> String {
        if self.split_region_audio_note_segment(tid, rid, segment_start, at_seconds) {
            format!("{{\"ok\":true,\"operation\":\"split_region_audio_note_segment\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_segment_split_rejected\",\"retryable\":false}".to_owned()
        }
    }

    pub fn warp_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
        new_end: f64,
    ) -> bool {
        if !segment_start.is_finite()
            || segment_start < 0.0
            || !new_start.is_finite()
            || new_start < 0.0
            || !new_end.is_finite()
            || new_end <= new_start
            || new_end - new_start > 24.0 * 60.0
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.warp_region_audio_note_segment(tid, rid, segment_start, new_start, new_end)
        })
    }

    pub fn remove_region_audio_note_segment(&self, tid: u32, rid: u32, segment_start: f64) -> bool {
        if !segment_start.is_finite() || segment_start < 0.0 {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.remove_region_audio_note_segment(tid, rid, segment_start))
    }

    pub fn warp_region_audio_note_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
        new_end: f64,
    ) -> String {
        if self.warp_region_audio_note_segment(tid, rid, segment_start, new_start, new_end) {
            format!("{{\"ok\":true,\"operation\":\"warp_region_audio_note_segment\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_segment_warp_rejected\",\"retryable\":false}".to_owned()
        }
    }

    /// Warps each named segment to its spec's `(new_start, new_end)`
    /// (anchors rescaled affinely, values unchanged), as one undo
    /// step. Acceptance is over the final layout computed in the
    /// store: a spec whose proposed range would overlap any other
    /// segment's final range is skipped individually, so vacated
    /// moves and swaps succeed regardless of spec order. Unknown
    /// starts and ~no-op warps skip; malformed specs refuse
    /// wholesale. Returns the number of segments actually warped.
    /// An empty selection is `Some(0)` with no undo entry.
    pub fn warp_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64, f64)],
    ) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        if specs.is_empty() {
            return Some(0);
        }
        if specs.iter().any(|&(orig, new_start, new_end)| {
            !orig.is_finite()
                || orig < 0.0
                || !new_start.is_finite()
                || new_start < 0.0
                || !new_end.is_finite()
                || new_end <= new_start
                || new_end - new_start > 24.0 * 60.0
        }) {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.warp_region_audio_note_selected_segments(tid, rid, specs))
    }

    pub fn warp_region_audio_note_selected_segments_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64, f64)],
    ) -> String {
        match self.warp_region_audio_note_selected_segments(tid, rid, specs) {
            Some(warped) => format!(
                "{{\"ok\":true,\"operation\":\"warp_region_audio_note_selected_segments\",\"track_id\":{},\"region_id\":{},\"warped\":{}}}",
                tid, rid, warped
            ),
            None => {
                "{\"code\":\"audio_note_selected_segments_warp_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    pub fn remove_region_audio_note_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        if self.remove_region_audio_note_segment(tid, rid, segment_start) {
            format!("{{\"ok\":true,\"operation\":\"remove_region_audio_note_segment\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_segment_not_found\",\"retryable\":false}".to_owned()
        }
    }

    pub fn clear_region_audio_note_segments_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        if self.clear_region_audio_note_segments(tid, rid) {
            format!(
                "{{\"ok\":true,\"operation\":\"clear_region_audio_note_segments\",\"track_id\":{},\"region_id\":{}}}",
                tid, rid
            )
        } else {
            "{\"code\":\"audio_note_segments_not_found\",\"retryable\":false}".to_owned()
        }
    }

    pub fn analyze_region_audio_note_segments(&self, tid: u32, rid: u32, sample_rate: f64) -> bool {
        if !self.start_region_audio_note_analysis(tid, rid, sample_rate) {
            return false;
        }
        for _ in 0..5000 {
            match self.region_audio_note_analysis_status(tid, rid) {
                2 => return self.finalize_region_audio_note_analysis(tid, rid),
                3 => return true,
                4 => return false,
                _ => std::thread::sleep(std::time::Duration::from_millis(1)),
            }
        }
        false
    }

    /// Starts pitch detection on a bounded background worker. The caller must
    /// poll status and finalize the completed result on the control/UI thread
    /// so its mutation is recorded in Undo/Redo safely.
    pub fn start_region_audio_note_analysis(&self, tid: u32, rid: u32, sample_rate: f64) -> bool {
        if tid == 0
            || rid == 0
            || !sample_rate.is_finite()
            || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.start_region_audio_note_analysis(tid, rid, sample_rate))
    }

    pub fn region_audio_note_analysis_status(&self, tid: u32, rid: u32) -> u8 {
        self.engine_opt().map_or(0, |engine| {
            engine.region_audio_note_analysis_status(tid, rid)
        })
    }

    /// Snapshots one segment's VariAudio anchors as
    /// `(position_seconds, pitch_cents, formant_cents)` in store
    /// order. Empty for unknown or unanchored segments.
    pub fn region_audio_note_segment_anchors(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Vec<(f64, f64, f64)> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return Vec::new();
        }
        self.engine_opt().map_or_else(Vec::new, |engine| {
            engine.region_audio_note_segment_anchors(tid, rid, segment_start)
        })
    }

    /// Snapshots the region's VariAudio segments as
    /// `(start_seconds, end_seconds, detected_pitch_cents, pitch_offset_cents)`
    /// in store order. Empty after analysis-free regions and clears.
    pub fn region_audio_note_segments(&self, tid: u32, rid: u32) -> Vec<(f64, f64, f64, f64)> {
        if tid == 0 || rid == 0 {
            return Vec::new();
        }
        self.engine_opt().map_or_else(Vec::new, |engine| {
            engine.region_audio_note_segments(tid, rid)
        })
    }

    pub fn finalize_region_audio_note_analysis(&self, tid: u32, rid: u32) -> bool {
        let finalized = self
            .engine_opt()
            .is_some_and(|engine| engine.finalize_region_audio_note_analysis(tid, rid));
        if finalized {
            // If an ARA2 document is bound to this region, its pitch
            // analysis follows the fresh VariAudio result.
            self.publish_ara2_pitch_analysis_if_bound(tid, rid);
        }
        finalized
    }

    pub fn analyze_region_audio_note_segments_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        sample_rate: f64,
    ) -> String {
        if self.analyze_region_audio_note_segments(tid, rid, sample_rate) {
            format!(
                "{{\"ok\":true,\"operation\":\"analyze_region_audio_note_segments\",\"track_id\":{},\"region_id\":{}}}",
                tid, rid
            )
        } else {
            "{\"code\":\"audio_note_analysis_failed\",\"retryable\":true}".to_owned()
        }
    }

    pub fn set_region_loop_count(&self, tid: u32, rid: u32, count: u32) -> bool {
        if !(1..=1024).contains(&count) {
            return false;
        }
        self.engine_opt()
            .is_some_and(|e| e.set_region_loop_count(tid, rid, count))
    }

}
