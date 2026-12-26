

impl HirariCore {

    /// Renames an audio region as one undoable region-history entry;
    /// empty/overlong (>128 bytes)/NUL names and locked regions refuse.
    pub fn set_region_name(&self, tid: u32, rid: u32, name: &str) -> bool {
        let name = name.trim();
        if tid == 0 || rid == 0 || name.is_empty() || name.len() > 128 || name.contains('\0') {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.set_region_name(tid, rid, name))
    }

    pub fn set_region_trim(&self, tid: u32, rid: u32, start_norm: f32, end_norm: f32) -> bool {
        if !start_norm.is_finite()
            || !end_norm.is_finite()
            || !(0.0..=1.0).contains(&start_norm)
            || !(0.0..=1.0).contains(&end_norm)
            || start_norm >= end_norm
        {
            return false;
        }
        self.engine_opt()
            .is_some_and(|e| e.set_region_trim(tid, rid, start_norm, end_norm))
    }

    /// Replaces a region's warp markers from parallel slices (source,
    /// timeline, transient). The engine normalizes, refuses locked regions
    /// and records its own undo entry; the UI feeds it from the drag and
    /// wraps the gesture in a transaction.
    pub fn set_region_warp_markers(
        &self,
        tid: u32,
        rid: u32,
        source_samples: &[u64],
        timeline_samples: &[u64],
        transient_flags: &[u8],
    ) -> bool {
        if tid == 0
            || rid == 0
            || source_samples.len() != timeline_samples.len()
            || source_samples.len() != transient_flags.len()
        {
            return false;
        }
        self.engine_opt().is_some_and(|e| {
            e.set_region_warp_markers(tid, rid, source_samples, timeline_samples, transient_flags)
        })
    }

    pub fn set_region_warp_ratio(&self, tid: u32, rid: u32, ratio: f64) -> bool {
        if !ratio.is_finite() || !(0.5..=2.0).contains(&ratio) {
            return false;
        }
        self.engine_opt()
            .is_some_and(|e| e.set_region_warp_ratio(tid, rid, ratio))
    }
    pub fn set_region_pitch_preserve_warp(&self, tid: u32, rid: u32, enabled: bool) -> bool {
        if tid == 0 || rid == 0 {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.set_region_pitch_preserve_warp(tid, rid, enabled))
    }

    pub fn set_region_pitch_semitones(&self, tid: u32, rid: u32, semitones: f32) -> bool {
        if !semitones.is_finite() || !(-48.0..=48.0).contains(&semitones) {
            return false;
        }
        self.engine_opt()
            .is_some_and(|e| e.set_region_pitch_semitones(tid, rid, semitones))
    }

    /// Upserts a VariAudio-style pitch/formant segment on an audio region.
    /// Segment edits stay non-destructive and are consumed by the native
    /// renderer on the next published region snapshot.
    pub fn set_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        start_seconds: f64,
        end_seconds: f64,
        pitch_offset_cents: f64,
        formant_offset_cents: f64,
    ) -> bool {
        if !start_seconds.is_finite()
            || !end_seconds.is_finite()
            || end_seconds <= start_seconds
            || end_seconds - start_seconds > 24.0 * 60.0
            || !pitch_offset_cents.is_finite()
            || !formant_offset_cents.is_finite()
            || pitch_offset_cents.abs() > crate::dsp_limits::MAX_PITCH_CENTS
            || formant_offset_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_region_audio_note_segment(
                tid,
                rid,
                start_seconds,
                end_seconds,
                pitch_offset_cents,
                formant_offset_cents,
            )
        })
    }

    pub fn set_region_audio_note_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        start_seconds: f64,
        end_seconds: f64,
        pitch_offset_cents: f64,
        formant_offset_cents: f64,
    ) -> String {
        let valid = start_seconds.is_finite()
            && end_seconds.is_finite()
            && end_seconds > start_seconds
            && end_seconds - start_seconds <= 24.0 * 60.0
            && pitch_offset_cents.is_finite()
            && pitch_offset_cents.abs() <= crate::dsp_limits::MAX_PITCH_CENTS
            && formant_offset_cents.is_finite()
            && formant_offset_cents.abs() <= crate::dsp_limits::MAX_FORMANT_CENTS;
        if !valid {
            return "{\"code\":\"invalid_audio_note_segment\",\"retryable\":false}".to_owned();
        }
        if self.set_region_audio_note_segment(
            tid,
            rid,
            start_seconds,
            end_seconds,
            pitch_offset_cents,
            formant_offset_cents,
        ) {
            format!(
                "{{\"ok\":true,\"operation\":\"set_region_audio_note_segment\",\"track_id\":{},\"region_id\":{}}}",
                tid, rid
            )
        } else {
            "{\"code\":\"audio_note_segment_rejected\",\"retryable\":false}".to_owned()
        }
    }

    pub fn set_region_audio_note_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start_seconds: f64,
        position_seconds: f64,
        pitch_cents: f64,
        formant_cents: f64,
    ) -> bool {
        if !segment_start_seconds.is_finite()
            || segment_start_seconds < 0.0
            || !position_seconds.is_finite()
            || position_seconds < 0.0
            || !pitch_cents.is_finite()
            || pitch_cents.abs() > crate::dsp_limits::MAX_PITCH_CENTS
            || !formant_cents.is_finite()
            || formant_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_region_audio_note_anchor(
                tid,
                rid,
                segment_start_seconds,
                position_seconds,
                pitch_cents,
                formant_cents,
            )
        })
    }

    pub fn set_region_audio_note_anchor_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start_seconds: f64,
        position_seconds: f64,
        pitch_cents: f64,
        formant_cents: f64,
    ) -> String {
        if self.set_region_audio_note_anchor(
            tid,
            rid,
            segment_start_seconds,
            position_seconds,
            pitch_cents,
            formant_cents,
        ) {
            format!(
                "{{\"ok\":true,\"operation\":\"set_region_audio_note_anchor\",\"track_id\":{},\"region_id\":{}}}",
                tid, rid
            )
        } else {
            "{\"code\":\"audio_note_anchor_rejected\",\"retryable\":false}".to_owned()
        }
    }

    pub fn set_region_audio_note_formant_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start_seconds: f64,
        position_seconds: f64,
        formant_cents: f64,
    ) -> bool {
        if !segment_start_seconds.is_finite()
            || segment_start_seconds < 0.0
            || !position_seconds.is_finite()
            || position_seconds < 0.0
            || !formant_cents.is_finite()
            || formant_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_region_audio_note_formant_anchor(
                tid,
                rid,
                segment_start_seconds,
                position_seconds,
                formant_cents,
            )
        })
    }

    pub fn set_region_audio_note_pitch_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start_seconds: f64,
        position_seconds: f64,
        pitch_cents: f64,
    ) -> bool {
        if !segment_start_seconds.is_finite()
            || segment_start_seconds < 0.0
            || !position_seconds.is_finite()
            || position_seconds < 0.0
            || !pitch_cents.is_finite()
            || pitch_cents.abs() > crate::dsp_limits::MAX_PITCH_CENTS
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_region_audio_note_pitch_anchor(
                tid,
                rid,
                segment_start_seconds,
                position_seconds,
                pitch_cents,
            )
        })
    }

    pub fn move_region_audio_note_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start_seconds: f64,
        old_position_seconds: f64,
        new_position_seconds: f64,
        value_cents: f64,
        edit_formant: bool,
    ) -> bool {
        let limit = if edit_formant {
            crate::dsp_limits::MAX_FORMANT_CENTS
        } else {
            crate::dsp_limits::MAX_PITCH_CENTS
        };
        if !segment_start_seconds.is_finite()
            || segment_start_seconds < 0.0
            || !old_position_seconds.is_finite()
            || old_position_seconds < 0.0
            || !new_position_seconds.is_finite()
            || new_position_seconds < 0.0
            || !value_cents.is_finite()
            || value_cents.abs() > limit
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.move_region_audio_note_anchor(
                tid,
                rid,
                segment_start_seconds,
                old_position_seconds,
                new_position_seconds,
                value_cents,
                edit_formant,
            )
        })
    }

    /// Snaps every VariAudio segment on the region to the project scale:
    /// each segment's pitch offset is adjusted so its base pitch
    /// (detected + offset) lands on the nearest scale tone, as one undo
    /// step. Anchor deviations are relative and ride along. Returns the
    /// number of segments whose offset changed, or `None` when the
    /// region/engine is unavailable.
    pub fn quantize_region_audio_note_pitch(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        let (root_note, scale_mask) = {
            let tonal = self
                .tonal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (tonal.root_note, tonal.scale_type.scale_mask())
        };
        self.engine_opt().and_then(|engine| {
            engine.quantize_region_audio_note_pitch(tid, rid, root_note, scale_mask)
        })
    }

    /// Like [`Self::quantize_region_audio_note_pitch`] but snaps to the
    /// chromatic semitone grid regardless of the project scale — for
    /// material outside the current key, or when the key is unset.
    pub fn quantize_region_audio_note_pitch_chromatic(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.quantize_region_audio_note_pitch(tid, rid, 0, 0xFFF))
    }

    /// Snaps every anchor's effective pitch to the project scale by
    /// adjusting anchor deviations (segment bases stay put), as one
    /// undo step. Returns the number of segments whose anchors moved.
    pub fn quantize_region_audio_note_anchors(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        let (root_note, scale_mask) = {
            let tonal = self
                .tonal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (tonal.root_note, tonal.scale_type.scale_mask())
        };
        self.engine_opt().and_then(|engine| {
            engine.quantize_region_audio_note_anchors(tid, rid, root_note, scale_mask)
        })
    }

    /// Chromatic-grid variant of [`Self::quantize_region_audio_note_anchors`].
    pub fn quantize_region_audio_note_anchors_chromatic(
        &self,
        tid: u32,
        rid: u32,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.quantize_region_audio_note_anchors(tid, rid, 0, 0xFFF))
    }

    pub fn quantize_region_audio_note_anchors_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.quantize_region_audio_note_anchors(tid, rid) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_anchors\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_anchor_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Snaps one segment's anchor pitches to the project scale (see
    /// [`Self::quantize_region_audio_note_anchors`]), as one undo step.
    /// Returns `Some(1)` when the segment moved, `Some(0)` when it was
    /// already on-scale, `None` when unavailable/unknown segment.
    pub fn quantize_region_audio_note_segment_anchors(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        let (root_note, scale_mask) = {
            let tonal = self
                .tonal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (tonal.root_note, tonal.scale_type.scale_mask())
        };
        self.engine_opt().and_then(|engine| {
            engine.quantize_region_audio_note_segment_anchors(
                tid,
                rid,
                segment_start,
                root_note,
                scale_mask,
            )
        })
    }

    /// Chromatic-grid variant of
    /// [`Self::quantize_region_audio_note_segment_anchors`]: snaps the
    /// named segment's anchors to semitones regardless of project key.
    pub fn quantize_region_audio_note_segment_anchors_chromatic(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.quantize_region_audio_note_segment_anchors(tid, rid, segment_start, 0, 0xFFF)
        })
    }

    /// Snaps one segment's base pitch (detected + offset) to the
    /// project scale by adjusting only its pitch offset, as one undo
    /// step; anchor deviations ride along. Returns `Some(1)` when
    /// the segment moved, `Some(0)` when already on-scale, `None`
    /// when unavailable/unknown segment.
    pub fn quantize_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        let (root_note, scale_mask) = {
            let tonal = self
                .tonal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (tonal.root_note, tonal.scale_type.scale_mask())
        };
        self.engine_opt().and_then(|engine| {
            engine.quantize_region_audio_note_segment_pitch(
                tid,
                rid,
                segment_start,
                root_note,
                scale_mask,
            )
        })
    }

    /// Chromatic-grid variant of
    /// [`Self::quantize_region_audio_note_segment_pitch`]: snaps the
    /// named segment's base pitch to semitones regardless of project key.
    pub fn quantize_region_audio_note_segment_pitch_chromatic(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.quantize_region_audio_note_segment_pitch(tid, rid, segment_start, 0, 0xFFF)
        })
    }

    /// Snaps the base pitch of every named segment to the project
    /// scale, as one undo step. Unknown starts are skipped; returns
    /// the number of segments that moved. An empty selection is
    /// `Some(0)` with no undo entry; invalid starts refuse.
    pub fn quantize_region_audio_note_selected_pitch(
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
        let (root_note, scale_mask) = {
            let tonal = self
                .tonal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (tonal.root_note, tonal.scale_type.scale_mask())
        };
        self.engine_opt().and_then(|engine| {
            engine.quantize_region_audio_note_selected_pitch(
                tid,
                rid,
                segment_starts,
                root_note,
                scale_mask,
            )
        })
    }

    /// Chromatic-grid variant of
    /// [`Self::quantize_region_audio_note_selected_pitch`]: snaps the
    /// named segments' base pitches to semitones regardless of project key.
    pub fn quantize_region_audio_note_selected_pitch_chromatic(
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
            engine.quantize_region_audio_note_selected_pitch(tid, rid, segment_starts, 0, 0xFFF)
        })
    }

    /// Snaps the anchor pitch curves of every named segment to the
    /// project scale, as one undo step. Unknown starts are skipped;
    /// returns the number of segments whose anchors moved. An empty
    /// selection is `Some(0)` with no undo entry; invalid starts refuse.
    pub fn quantize_region_audio_note_selected_anchors(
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
        let (root_note, scale_mask) = {
            let tonal = self
                .tonal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (tonal.root_note, tonal.scale_type.scale_mask())
        };
        self.engine_opt().and_then(|engine| {
            engine.quantize_region_audio_note_selected_anchors(
                tid,
                rid,
                segment_starts,
                root_note,
                scale_mask,
            )
        })
    }

    /// Chromatic-grid variant of
    /// [`Self::quantize_region_audio_note_selected_anchors`]: snaps the
    /// named segments' anchor curves to semitones regardless of project key.
    pub fn quantize_region_audio_note_selected_anchors_chromatic(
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
            engine.quantize_region_audio_note_selected_anchors(tid, rid, segment_starts, 0, 0xFFF)
        })
    }

    pub fn quantize_region_audio_note_segment_anchors_chromatic_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.quantize_region_audio_note_segment_anchors_chromatic(tid, rid, segment_start) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_segment_anchors_chromatic\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_anchor_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn quantize_region_audio_note_segment_anchors_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.quantize_region_audio_note_segment_anchors(tid, rid, segment_start) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_segment_anchors\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_anchor_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn quantize_region_audio_note_segment_pitch_chromatic_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.quantize_region_audio_note_segment_pitch_chromatic(tid, rid, segment_start) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_segment_pitch_chromatic\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_pitch_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn quantize_region_audio_note_segment_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.quantize_region_audio_note_segment_pitch(tid, rid, segment_start) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_segment_pitch\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_pitch_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn quantize_region_audio_note_selected_pitch_chromatic_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.quantize_region_audio_note_selected_pitch_chromatic(tid, rid, segment_starts) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_selected_pitch_chromatic\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_pitch_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn quantize_region_audio_note_selected_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.quantize_region_audio_note_selected_pitch(tid, rid, segment_starts) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_selected_pitch\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_pitch_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn quantize_region_audio_note_selected_anchors_chromatic_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.quantize_region_audio_note_selected_anchors_chromatic(tid, rid, segment_starts) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_selected_anchors_chromatic\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_anchor_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn quantize_region_audio_note_selected_anchors_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.quantize_region_audio_note_selected_anchors(tid, rid, segment_starts) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_selected_anchors\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_anchor_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn quantize_region_audio_note_pitch_chromatic_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
    ) -> String {
        match self.quantize_region_audio_note_pitch_chromatic(tid, rid) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_pitch_chromatic\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_pitch_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }
}
