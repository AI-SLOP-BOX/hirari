//! Region mutation entry points (trim/warp/audio note segments/analysis),
//! split out of hirari_core_arrangement_regions.rs.
use super::*;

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

    pub fn quantize_region_audio_note_pitch_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.quantize_region_audio_note_pitch(tid, rid) {
            Some(changed) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_pitch\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, changed
            ),
            None => {
                "{\"code\":\"audio_note_pitch_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Extracts the region's VariAudio segments as MIDI notes on the
    /// same track/region (Cubase's "Create MIDI" from VariAudio): each
    /// segment becomes one note at the nearest semitone of its
    /// detected-plus-offset base pitch. Re-extraction upserts by
    /// (track, pitch, start), so it replaces rather than duplicates.
    /// One undo step for the whole extraction. Returns the number of
    /// notes extracted, or `None` when the region/engine is unavailable.
    pub fn extract_region_audio_note_midi(&self, tid: u32, rid: u32) -> Option<usize> {
        self.extract_region_audio_note_midi_inner(tid, rid, None)
    }

    /// Extracts one named VariAudio segment (matched by start time at
    /// 1e-9 s tolerance) as a MIDI note on the same track/region; see
    /// [`Self::extract_region_audio_note_midi`] for pitch, pitch-curve
    /// and upsert semantics. Neighbouring segments are untouched.
    /// Returns `Some(1)` when a note was extracted/upserted, `Some(0)`
    /// when the matched segment yields no valid note, `None` when the
    /// segment/region/engine is unavailable or `segment_start` is invalid.
    pub fn extract_region_audio_note_segment_midi(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.extract_region_audio_note_midi_inner(tid, rid, Some(segment_start))
    }

    fn extract_region_audio_note_midi_inner(
        &self,
        tid: u32,
        rid: u32,
        segment_start: Option<f64>,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        let engine = self.engine_opt()?;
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
        let segments = region.get("audio_note_segments")?.as_array()?;
        if let Some(target) = segment_start {
            let matched = segments.iter().any(|segment| {
                segment
                    .get("start")
                    .and_then(serde_json::Value::as_f64)
                    .is_some_and(|start| (start - target).abs() < 1e-9)
            });
            if !matched {
                return None;
            }
        }
        let project_rate = engine.get_sample_rate();
        if !project_rate.is_finite() || project_rate <= 0.0 {
            return None;
        }
        let warp_ratio = region
            .get("warp_ratio")
            .and_then(serde_json::Value::as_f64)
            .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
            .unwrap_or(1.0);
        let region_start = region.get("start")?.as_u64()?;
        let to_timeline = |seconds: f64| -> Option<u64> {
            // Segment times are source-seconds; the region maps source
            // samples onto the timeline at warp_ratio source samples per
            // timeline sample (rates cancel, leaving project seconds
            // scaled by 1/warp_ratio).
            let timeline = (seconds * project_rate / warp_ratio).round();
            if !timeline.is_finite() || timeline < 0.0 || timeline > u64::MAX as f64 {
                return None;
            }
            Some(timeline as u64)
        };
        let mut extracted = Vec::new();
        for segment in segments.iter().filter(|segment| {
            segment_start.is_none_or(|target| {
                segment
                    .get("start")
                    .and_then(serde_json::Value::as_f64)
                    .is_some_and(|start| (start - target).abs() < 1e-9)
            })
        }) {
            let start_seconds = segment.get("start")?.as_f64()?;
            let end_seconds = segment.get("end")?.as_f64()?;
            let detected = segment
                .get("detected_pitch_cents")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let offset = segment
                .get("pitch_offset_cents")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            if !start_seconds.is_finite()
                || !end_seconds.is_finite()
                || start_seconds < 0.0
                || end_seconds <= start_seconds
                || !detected.is_finite()
                || !offset.is_finite()
            {
                continue;
            }
            let pitch_cents = detected + offset;
            if !pitch_cents.is_finite() {
                continue;
            }
            let (Some(start_delta), Some(length)) = (
                to_timeline(start_seconds),
                to_timeline(end_seconds - start_seconds),
            ) else {
                continue;
            };
            let pitch = (pitch_cents / 100.0).round().clamp(0.0, 127.0) as u8;
            // Transfer the segment's anchor deviations into the note's
            // normalized pitch curve (16 evenly spaced points, contour
            // minus the rounded note pitch), mirroring
            // `hirari_audio_note_curve_at` interpolation. Anchorless
            // segments only carry a curve when the fractional residual
            // is nonzero, preserving exact pitch without new data.
            let mut anchors: Vec<(f64, f64)> = segment
                .get("anchors")
                .and_then(serde_json::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|anchor| {
                            Some((
                                anchor.get("position")?.as_f64()?,
                                anchor.get("pitch_cents")?.as_f64()?,
                            ))
                        })
                        .filter(|(position, cents)| position.is_finite() && cents.is_finite())
                        .collect()
                })
                .unwrap_or_default();
            anchors.sort_by(|left, right| left.0.total_cmp(&right.0));
            let deviation_at = |seconds: f64| -> f64 {
                if anchors.is_empty() {
                    return 0.0;
                }
                let upper = anchors.partition_point(|(position, _)| *position <= seconds);
                let (left, right) = if upper == 0 {
                    (anchors[0], anchors[0])
                } else if upper >= anchors.len() {
                    let last = anchors[anchors.len() - 1];
                    (last, last)
                } else {
                    (anchors[upper - 1], anchors[upper])
                };
                if left.0 == right.0 {
                    return left.1;
                }
                let t = ((seconds - left.0) / (right.0 - left.0)).clamp(0.0, 1.0);
                left.1 + (right.1 - left.1) * t
            };
            let contour_at = |normalized: f64| -> f64 {
                let seconds = start_seconds + normalized * (end_seconds - start_seconds);
                pitch_cents + deviation_at(seconds)
            };
            let pitch_curve_cents: Vec<i16> = if anchors.is_empty()
                && (contour_at(0.0) - f64::from(pitch) * 100.0).round() == 0.0
            {
                Vec::new()
            } else {
                (0..16)
                    .map(|index| {
                        let normalized = f64::from(index) / 15.0;
                        (contour_at(normalized) - f64::from(pitch) * 100.0)
                            .round()
                            .clamp(-32_767.0, 32_767.0) as i16
                    })
                    .collect()
            };
            extracted.push(crate::project_contracts::MidiNoteContract {
                track_id: tid,
                region_id: rid,
                pitch,
                midi_channel: 0,
                articulation: 0,
                velocity: 100,
                start_sample: region_start.saturating_add(start_delta),
                length_samples: length.max(1),
                lyric: String::new(),
                phoneme: String::new(),
                pitch_curve_cents,
                vibrato_depth_cents: 0,
                vibrato_rate_millihz: 5_000,
                portamento_samples: 0,
                probability: 100,
                repeat_count: 1,
                take_id: 0,
                voice: 0,
                grace: false,
                stem_up: None,
                fermata: false,
                volta: 0,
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
            });
        }
        let count = extracted.len();
        if count == 0 {
            return Some(0);
        }
        let published = self.mutate_midi_note_contracts(true, |notes| {
            for note in extracted {
                upsert_generated_midi_note(notes, note);
            }
            true
        });
        published.then_some(count)
    }

    pub fn extract_region_audio_note_midi_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.extract_region_audio_note_midi(tid, rid) {
            Some(extracted) => format!(
                "{{\"ok\":true,\"operation\":\"extract_region_audio_note_midi\",\"track_id\":{},\"region_id\":{},\"extracted\":{}}}",
                tid, rid, extracted
            ),
            None => {
                "{\"code\":\"audio_note_midi_extract_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    pub fn extract_region_audio_note_segment_midi_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.extract_region_audio_note_segment_midi(tid, rid, segment_start) {
            Some(extracted) => format!(
                "{{\"ok\":true,\"operation\":\"extract_region_audio_note_segment_midi\",\"track_id\":{},\"region_id\":{},\"extracted\":{}}}",
                tid, rid, extracted
            ),
            None => {
                "{\"code\":\"audio_note_segment_midi_extract_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Smooths every segment's anchor pitch curve on the region with
    /// one [1, 2, 1] / 4 pass (endpoints and formants untouched), as one
    /// undo step. Returns the number of segments whose anchors moved,
    /// or `None` when the region/engine is unavailable.
    pub fn smooth_region_audio_note_pitch(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.smooth_region_audio_note_pitch(tid, rid))
    }

    pub fn smooth_region_audio_note_pitch_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.smooth_region_audio_note_pitch(tid, rid) {
            Some(smoothed) => format!(
                "{{\"ok\":true,\"operation\":\"smooth_region_audio_note_pitch\",\"track_id\":{},\"region_id\":{},\"smoothed\":{}}}",
                tid, rid, smoothed
            ),
            None => {
                "{\"code\":\"audio_note_pitch_smooth_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Smooths one segment's anchor pitch curve with a [1, 2, 1] / 4
    /// pass (endpoints and formants untouched), as one undo step.
    /// Returns `Some(1)` when it moved, `Some(0)` when it cannot
    /// change (fewer than three anchors, or already smooth), `None`
    /// when unavailable/unknown/invalid.
    pub fn smooth_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.smooth_region_audio_note_segment_pitch(tid, rid, segment_start)
        })
    }

    pub fn smooth_region_audio_note_segment_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.smooth_region_audio_note_segment_pitch(tid, rid, segment_start) {
            Some(smoothed) => format!(
                "{{\"ok\":true,\"operation\":\"smooth_region_audio_note_segment_pitch\",\"track_id\":{},\"region_id\":{},\"smoothed\":{}}}",
                tid, rid, smoothed
            ),
            None => {
                "{\"code\":\"audio_note_segment_pitch_smooth_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Smooths the named segments' anchor pitch curves with a
    /// [1, 2, 1] / 4 pass (endpoints and formants untouched), as one
    /// undo step. Unknown starts are skipped; returns the number of
    /// segments that moved. An empty selection is `Some(0)` with no
    /// undo entry; invalid starts refuse.
    pub fn smooth_region_audio_note_selected_pitch(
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
            engine.smooth_region_audio_note_selected_pitch(tid, rid, segment_starts)
        })
    }

    pub fn smooth_region_audio_note_selected_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.smooth_region_audio_note_selected_pitch(tid, rid, segment_starts) {
            Some(smoothed) => format!(
                "{{\"ok\":true,\"operation\":\"smooth_region_audio_note_selected_pitch\",\"track_id\":{},\"region_id\":{},\"smoothed\":{}}}",
                tid, rid, smoothed
            ),
            None => {
                "{\"code\":\"audio_note_selected_pitch_smooth_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Smooths one segment's anchor formant curve with a [1, 2, 1] / 4
    /// pass (endpoints and pitch anchors untouched), as one undo
    /// step. Returns `Some(1)` when it moved, `Some(0)` when it
    /// cannot change (fewer than three anchors, or already smooth),
    /// `None` when unavailable/unknown/invalid.
    pub fn smooth_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.smooth_region_audio_note_segment_formant(tid, rid, segment_start)
        })
    }

    pub fn smooth_region_audio_note_segment_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.smooth_region_audio_note_segment_formant(tid, rid, segment_start) {
            Some(smoothed) => format!(
                "{{\"ok\":true,\"operation\":\"smooth_region_audio_note_segment_formant\",\"track_id\":{},\"region_id\":{},\"smoothed\":{}}}",
                tid, rid, smoothed
            ),
            None => {
                "{\"code\":\"audio_note_segment_formant_smooth_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Smooths the named segments' anchor formant curves with a
    /// [1, 2, 1] / 4 pass (endpoints and pitch anchors untouched), as
    /// one undo step. Unknown starts are skipped; returns the number
    /// of segments that moved. An empty selection is `Some(0)` with
    /// no undo entry; invalid starts refuse.
    pub fn smooth_region_audio_note_selected_formant(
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
            engine.smooth_region_audio_note_selected_formant(tid, rid, segment_starts)
        })
    }

    pub fn smooth_region_audio_note_selected_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.smooth_region_audio_note_selected_formant(tid, rid, segment_starts) {
            Some(smoothed) => format!(
                "{{\"ok\":true,\"operation\":\"smooth_region_audio_note_selected_formant\",\"track_id\":{},\"region_id\":{},\"smoothed\":{}}}",
                tid, rid, smoothed
            ),
            None => {
                "{\"code\":\"audio_note_selected_formant_smooth_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Flattens one segment's pitch curve to its base pitch
    /// (detected + offset) by zeroing its anchor pitch deviations;
    /// formant anchors are preserved. One undo step. Returns
    /// `Some(1)` when it moved, `Some(0)` when already flat, `None`
    /// when unavailable/unknown/invalid.
    pub fn flatten_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.flatten_region_audio_note_segment_pitch(tid, rid, segment_start)
        })
    }

    pub fn flatten_region_audio_note_segment_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.flatten_region_audio_note_segment_pitch(tid, rid, segment_start) {
            Some(flattened) => format!(
                "{{\"ok\":true,\"operation\":\"flatten_region_audio_note_segment_pitch\",\"track_id\":{},\"region_id\":{},\"flattened\":{}}}",
                tid, rid, flattened
            ),
            None => {
                "{\"code\":\"audio_note_segment_pitch_flatten_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Flattens the named segments' pitch curves to their base pitch
    /// (detected + offset) by zeroing anchor pitch deviations, as one
    /// undo step; formant anchors are preserved. Unknown starts are
    /// skipped; returns the number of segments that moved. An empty
    /// selection is `Some(0)` with no undo entry; invalid starts refuse.
    pub fn flatten_region_audio_note_selected_pitch(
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
            engine.flatten_region_audio_note_selected_pitch(tid, rid, segment_starts)
        })
    }

    pub fn flatten_region_audio_note_selected_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.flatten_region_audio_note_selected_pitch(tid, rid, segment_starts) {
            Some(flattened) => format!(
                "{{\"ok\":true,\"operation\":\"flatten_region_audio_note_selected_pitch\",\"track_id\":{},\"region_id\":{},\"flattened\":{}}}",
                tid, rid, flattened
            ),
            None => {
                "{\"code\":\"audio_note_selected_pitch_flatten_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Flattens every segment's pitch curve on the region to its base
    /// pitch (detected + offset) by zeroing anchor pitch deviations;
    /// formant anchors are preserved. One undo step. Returns the number
    /// of segments whose anchors moved, or `None` when unavailable.
    pub fn flatten_region_audio_note_pitch(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.flatten_region_audio_note_pitch(tid, rid))
    }

    pub fn flatten_region_audio_note_pitch_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        match self.flatten_region_audio_note_pitch(tid, rid) {
            Some(flattened) => format!(
                "{{\"ok\":true,\"operation\":\"flatten_region_audio_note_pitch\",\"track_id\":{},\"region_id\":{},\"flattened\":{}}}",
                tid, rid, flattened
            ),
            None => {
                "{\"code\":\"audio_note_pitch_flatten_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Shifts every segment's formant offset on the region by
    /// `delta_cents` (clamped to the formant limit), as one undo step.
    /// Anchor deviations are relative and ride along. Returns the
    /// number of segments whose formant offset moved, or `None` when
    /// the region/engine is unavailable or the delta is out of range.
    pub fn shift_region_audio_note_formant(
        &self,
        tid: u32,
        rid: u32,
        delta_cents: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !delta_cents.is_finite()
            || delta_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
        {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.shift_region_audio_note_formant(tid, rid, delta_cents))
    }

    pub fn shift_region_audio_note_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        delta_cents: f64,
    ) -> String {
        match self.shift_region_audio_note_formant(tid, rid, delta_cents) {
            Some(shifted) => format!(
                "{{\"ok\":true,\"operation\":\"shift_region_audio_note_formant\",\"track_id\":{},\"region_id\":{},\"shifted\":{}}}",
                tid, rid, shifted
            ),
            None => {
                "{\"code\":\"audio_note_formant_shift_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Shifts every segment's pitch offset on the region by
    /// `delta_cents` (clamped to the pitch-offset limit), as one undo
    /// step. Anchor deviations are relative and ride along. Returns
    /// the number of segments whose pitch offset moved, or `None`
    /// when the region/engine is unavailable or the delta is invalid.
    pub fn shift_region_audio_note_pitch(
        &self,
        tid: u32,
        rid: u32,
        delta_cents: f64,
    ) -> Option<usize> {
        if tid == 0
            || rid == 0
            || !delta_cents.is_finite()
            || delta_cents.abs() > crate::dsp_limits::MAX_PITCH_CENTS
        {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.shift_region_audio_note_pitch(tid, rid, delta_cents))
    }

    pub fn shift_region_audio_note_pitch_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        delta_cents: f64,
    ) -> String {
        match self.shift_region_audio_note_pitch(tid, rid, delta_cents) {
            Some(shifted) => format!(
                "{{\"ok\":true,\"operation\":\"shift_region_audio_note_pitch\",\"track_id\":{},\"region_id\":{},\"shifted\":{}}}",
                tid, rid, shifted
            ),
            None => {
                "{\"code\":\"audio_note_pitch_shift_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Flattens one segment's formant curve to its base offset by
    /// zeroing its anchor formant deviations; pitch anchors are
    /// preserved. One undo step. Returns `Some(1)` when it moved,
    /// `Some(0)` when already flat, `None` when
    /// unavailable/unknown/invalid.
    pub fn flatten_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        if tid == 0 || rid == 0 || !segment_start.is_finite() || segment_start < 0.0 {
            return None;
        }
        self.engine_opt().and_then(|engine| {
            engine.flatten_region_audio_note_segment_formant(tid, rid, segment_start)
        })
    }

    pub fn flatten_region_audio_note_segment_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> String {
        match self.flatten_region_audio_note_segment_formant(tid, rid, segment_start) {
            Some(flattened) => format!(
                "{{\"ok\":true,\"operation\":\"flatten_region_audio_note_segment_formant\",\"track_id\":{},\"region_id\":{},\"flattened\":{}}}",
                tid, rid, flattened
            ),
            None => {
                "{\"code\":\"audio_note_segment_formant_flatten_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Flattens the named segments' formant curves to their base
    /// offset by zeroing anchor formant deviations, as one undo
    /// step; pitch anchors are preserved. Unknown starts are
    /// skipped; returns the number of segments that moved. An empty
    /// selection is `Some(0)` with no undo entry; invalid starts refuse.
    pub fn flatten_region_audio_note_selected_formant(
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
            engine.flatten_region_audio_note_selected_formant(tid, rid, segment_starts)
        })
    }

    pub fn flatten_region_audio_note_selected_formant_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> String {
        match self.flatten_region_audio_note_selected_formant(tid, rid, segment_starts) {
            Some(flattened) => format!(
                "{{\"ok\":true,\"operation\":\"flatten_region_audio_note_selected_formant\",\"track_id\":{},\"region_id\":{},\"flattened\":{}}}",
                tid, rid, flattened
            ),
            None => {
                "{\"code\":\"audio_note_selected_formant_flatten_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Flattens every segment's formant curve on the region to its
    /// base offset by zeroing anchor formant deviations; pitch anchors
    /// are preserved. One undo step. Returns the number of segments
    /// whose anchors moved, or `None` when unavailable.
    pub fn flatten_region_audio_note_formant(&self, tid: u32, rid: u32) -> Option<usize> {
        if tid == 0 || rid == 0 {
            return None;
        }
        self.engine_opt()
            .and_then(|engine| engine.flatten_region_audio_note_formant(tid, rid))
    }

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

    /// Trims or extends one segment's bounds to `[new_start, new_end]`
    /// (source seconds), as one undo step. Unlike warp, anchors keep
    /// their absolute positions and those outside the new bounds drop.
    /// Refuses disjoint moves (use warp for those), overlaps with
    /// neighbouring segments, and unknown segments.
    pub fn trim_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
        new_end: f64,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !new_start.is_finite()
            || new_start < 0.0
            || !new_end.is_finite()
            || new_end <= new_start
        {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let layout: serde_json::Value = match serde_json::from_str(&self.get_project_layout_json())
        {
            Ok(value) => value,
            Err(_) => return false,
        };
        let Some(region) = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
                })
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| {
                regions.iter().find(|region| {
                    region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(rid))
                })
            })
        else {
            return false;
        };
        let Some(segments) = region.get("audio_note_segments").and_then(|v| v.as_array()) else {
            return false;
        };
        let mut bounds: Vec<(f64, f64)> = Vec::new();
        for segment in segments {
            if let (Some(start), Some(end)) = (
                segment.get("start").and_then(serde_json::Value::as_f64),
                segment.get("end").and_then(serde_json::Value::as_f64),
            ) {
                if start.is_finite() && end.is_finite() && end > start {
                    bounds.push((start, end));
                }
            }
        }
        let Some(index) = bounds
            .iter()
            .position(|(start, _)| (start - segment_start).abs() < 1e-9)
        else {
            return false;
        };
        let (orig_start, orig_end) = bounds[index];
        // A trim must keep overlapping the original span; disjoint
        // moves are warp's job (which rescales anchors instead).
        if new_start >= orig_end || new_end <= orig_start {
            return false;
        }
        if let Some(previous_end) = bounds.get(index.wrapping_sub(1)).map(|prev| prev.1) {
            if index > 0 && new_start < previous_end - 1e-9 {
                return false;
            }
        }
        if let Some(next_start) = bounds.get(index + 1).map(|next| next.0) {
            if new_end > next_start + 1e-9 {
                return false;
            }
        }
        engine.trim_region_audio_note_segment(tid, rid, orig_start, new_start, new_end)
    }

    /// Moves one segment by `delta_seconds` (anchors translate with
    /// it), as one undo step. Refuses moves that would start before
    /// zero or overlap a neighbouring segment.
    pub fn move_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_seconds: f64,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !delta_seconds.is_finite()
            || delta_seconds == 0.0
        {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let layout: serde_json::Value = match serde_json::from_str(&self.get_project_layout_json())
        {
            Ok(value) => value,
            Err(_) => return false,
        };
        let Some(region) = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
                })
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| {
                regions.iter().find(|region| {
                    region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(rid))
                })
            })
        else {
            return false;
        };
        let Some(segments) = region.get("audio_note_segments").and_then(|v| v.as_array()) else {
            return false;
        };
        let mut bounds: Vec<(f64, f64)> = Vec::new();
        for segment in segments {
            if let (Some(start), Some(end)) = (
                segment.get("start").and_then(serde_json::Value::as_f64),
                segment.get("end").and_then(serde_json::Value::as_f64),
            ) {
                if start.is_finite() && end.is_finite() && end > start {
                    bounds.push((start, end));
                }
            }
        }
        let Some(index) = bounds
            .iter()
            .position(|(start, _)| (start - segment_start).abs() < 1e-9)
        else {
            return false;
        };
        let (orig_start, orig_end) = bounds[index];
        let new_start = orig_start + delta_seconds;
        let new_end = orig_end + delta_seconds;
        if !new_start.is_finite() || new_start < 0.0 {
            return false;
        }
        if index > 0 && new_start < bounds[index - 1].1 - 1e-9 {
            return false;
        }
        if let Some(next_start) = bounds.get(index + 1).map(|next| next.0) {
            if new_end > next_start + 1e-9 {
                return false;
            }
        }
        engine.move_region_audio_note_segment(tid, rid, orig_start, delta_seconds)
    }

    pub fn move_region_audio_note_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_seconds: f64,
    ) -> String {
        if self.move_region_audio_note_segment(tid, rid, segment_start, delta_seconds) {
            format!("{{\"ok\":true,\"operation\":\"move_region_audio_note_segment\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_segment_move_rejected\",\"retryable\":false}".to_owned()
        }
    }

    pub fn trim_region_audio_note_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
        new_end: f64,
    ) -> String {
        if self.trim_region_audio_note_segment(tid, rid, segment_start, new_start, new_end) {
            format!("{{\"ok\":true,\"operation\":\"trim_region_audio_note_segment\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_segment_trim_rejected\",\"retryable\":false}".to_owned()
        }
    }

    /// Trims or extends the named segments to the given bounds
    /// (source seconds), as one undo step, through the same timing
    /// plan the single-segment trim uses. Specs whose segment is
    /// unknown, disjoint from its original span, or overlapping a
    /// neighbouring final bound are skipped individually; malformed
    /// specs refuse the whole call. Returns the number of segments
    /// actually trimmed. An empty selection is `Some(0)` with no
    /// undo entry.
    pub fn trim_region_audio_note_selected_segments(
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
        if specs.iter().any(|(orig, new_start, new_end)| {
            !orig.is_finite()
                || *orig < 0.0
                || !new_start.is_finite()
                || *new_start < 0.0
                || !new_end.is_finite()
                || *new_end <= *new_start
        }) {
            return None;
        }
        // Dedupe specs by original start within the store lookup tolerance.
        let mut deduped: Vec<(f64, f64, f64)> = Vec::new();
        for &spec in specs {
            if !deduped.iter().any(|kept| (kept.0 - spec.0).abs() < 1e-9) {
                deduped.push(spec);
            }
        }
        let engine = self.engine_opt()?;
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
        let mut bounds: Vec<(f64, f64)> = Vec::new();
        if let Some(segments) = region.get("audio_note_segments").and_then(|v| v.as_array()) {
            for segment in segments {
                if let (Some(start), Some(end)) = (
                    segment.get("start").and_then(serde_json::Value::as_f64),
                    segment.get("end").and_then(serde_json::Value::as_f64),
                ) {
                    if start.is_finite() && end.is_finite() && end > start {
                        bounds.push((start, end));
                    }
                }
            }
        }
        // Resolve specs to segment indices; unknown starts skip.
        let mut proposed: std::collections::HashMap<usize, (f64, f64)> =
            std::collections::HashMap::new();
        for &(orig_start, new_start, new_end) in &deduped {
            if let Some(index) = bounds
                .iter()
                .position(|(start, _)| (start - orig_start).abs() < 1e-9)
            {
                proposed.entry(index).or_insert((new_start, new_end));
            }
        }
        // Greedy final-layout acceptance in segment order, mirroring
        // quantize_region_audio_note_timing: a spec is skipped when
        // disjoint from its own span or overlapping the previous
        // final bound or the next segment's final start.
        let mut plan: Vec<(f64, f64, f64)> = Vec::new();
        let mut previous_end: Option<f64> = None;
        for (index, &(orig_start, orig_end)) in bounds.iter().enumerate() {
            let mut result_end = orig_end;
            if let Some(&(new_start, new_end)) = proposed.get(&index) {
                let next_bound = bounds.get(index + 1).map(|next| {
                    proposed
                        .get(&(index + 1))
                        .map(|final_next| final_next.0)
                        .unwrap_or(next.0)
                });
                let disjoint = new_start >= orig_end || new_end <= orig_start;
                let overlaps_previous =
                    previous_end.is_some_and(|previous| new_start < previous - 1e-9);
                let overlaps_next = next_bound.is_some_and(|next| new_end > next + 1e-9);
                if !disjoint && !overlaps_previous && !overlaps_next {
                    if (new_start - orig_start).abs() > 1e-12 || (new_end - orig_end).abs() > 1e-12
                    {
                        plan.push((orig_start, new_start, new_end));
                    }
                    result_end = new_end;
                }
            }
            previous_end = Some(result_end);
        }
        if plan.is_empty() {
            return Some(0);
        }
        engine.quantize_region_audio_note_timing(tid, rid, &plan)
    }

    pub fn trim_region_audio_note_selected_segments_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64, f64)],
    ) -> String {
        match self.trim_region_audio_note_selected_segments(tid, rid, specs) {
            Some(trimmed) => format!(
                "{{\"ok\":true,\"operation\":\"trim_region_audio_note_selected_segments\",\"track_id\":{},\"region_id\":{},\"trimmed\":{}}}",
                tid, rid, trimmed
            ),
            None => {
                "{\"code\":\"audio_note_selected_segments_trim_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Moves each named segment rigidly by its spec's delta
    /// (duration preserved by construction; anchors translate with
    /// the segment), as one undo step. Specs are `(segment_start,
    /// delta_seconds)` pairs. Acceptance is greedy over the final
    /// layout in segment order (trim-selected precedent): a spec is
    /// skipped when its final range would start before zero or
    /// overlap the previous segment's final end or the next
    /// segment's final start — crossing/swapping moves therefore
    /// skip. Unknown starts and ~zero deltas skip; malformed specs
    /// refuse the whole call. Returns the number of segments
    /// actually moved. An empty selection is `Some(0)` with no
    /// undo entry.
    pub fn move_region_audio_note_selected_segments(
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
            .any(|(orig, delta)| !orig.is_finite() || *orig < 0.0 || !delta.is_finite())
        {
            return None;
        }
        // Dedupe specs by original start within the store lookup tolerance.
        let mut deduped: Vec<(f64, f64)> = Vec::new();
        for &spec in specs {
            if !deduped.iter().any(|kept| (kept.0 - spec.0).abs() < 1e-9) {
                deduped.push(spec);
            }
        }
        let engine = self.engine_opt()?;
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
        let mut bounds: Vec<(f64, f64)> = Vec::new();
        if let Some(segments) = region.get("audio_note_segments").and_then(|v| v.as_array()) {
            for segment in segments {
                if let (Some(start), Some(end)) = (
                    segment.get("start").and_then(serde_json::Value::as_f64),
                    segment.get("end").and_then(serde_json::Value::as_f64),
                ) {
                    if start.is_finite() && end.is_finite() && end > start {
                        bounds.push((start, end));
                    }
                }
            }
        }
        // Resolve deltas to proposed final bounds by segment index;
        // unknown starts skip, first spec per segment wins.
        let mut proposed: std::collections::HashMap<usize, (f64, f64)> =
            std::collections::HashMap::new();
        for &(orig_start, delta) in &deduped {
            if let Some(index) = bounds
                .iter()
                .position(|(start, _)| (start - orig_start).abs() < 1e-9)
            {
                let (start, end) = bounds[index];
                proposed
                    .entry(index)
                    .or_insert((start + delta, end + delta));
            }
        }
        // Greedy final-layout acceptance in segment order: a spec is
        // skipped when its final range is invalid, overlaps the
        // previous final end, or overlaps the next segment's final
        // start. (No disjoint check — disjoint from origin is what
        // makes this a move.)
        let mut plan: Vec<(f64, f64, f64)> = Vec::new();
        let mut previous_end: Option<f64> = None;
        for (index, &(orig_start, orig_end)) in bounds.iter().enumerate() {
            let mut result_end = orig_end;
            if let Some(&(new_start, new_end)) = proposed.get(&index) {
                let next_bound = bounds.get(index + 1).map(|next| {
                    proposed
                        .get(&(index + 1))
                        .map(|final_next| final_next.0)
                        .unwrap_or(next.0)
                });
                let valid = new_start.is_finite()
                    && new_end.is_finite()
                    && new_start >= 0.0
                    && new_end > new_start;
                let overlaps_previous =
                    previous_end.is_some_and(|previous| new_start < previous - 1e-9);
                let overlaps_next = next_bound.is_some_and(|next| new_end > next + 1e-9);
                if valid && !overlaps_previous && !overlaps_next {
                    if (new_start - orig_start).abs() > 1e-12 || (new_end - orig_end).abs() > 1e-12
                    {
                        plan.push((orig_start, new_start, new_end));
                    }
                    result_end = new_end;
                }
            }
            previous_end = Some(result_end);
        }
        if plan.is_empty() {
            return Some(0);
        }
        engine.move_region_audio_note_selected_segments(tid, rid, &plan)
    }

    pub fn move_region_audio_note_selected_segments_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64)],
    ) -> String {
        match self.move_region_audio_note_selected_segments(tid, rid, specs) {
            Some(moved) => format!(
                "{{\"ok\":true,\"operation\":\"move_region_audio_note_selected_segments\",\"track_id\":{},\"region_id\":{},\"moved\":{}}}",
                tid, rid, moved
            ),
            None => {
                "{\"code\":\"audio_note_selected_segments_move_rejected\",\"retryable\":false}"
                    .to_owned()
            }
        }
    }

    /// Snaps every anchor position on the region to the project beat
    /// grid (`grid_beats` spacing) through the tempo map, as one undo
    /// step. Anchors whose snapped position would leave their segment
    /// or cross the previous accepted anchor stay put. Returns the
    /// number of anchors moved, or `None` when invalid/unavailable.
    pub fn quantize_region_audio_note_anchor_timing(
        &self,
        tid: u32,
        rid: u32,
        grid_beats: f64,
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
        let mut plan: Vec<(f64, f64, f64)> = Vec::new();
        if let Some(segments) = region.get("audio_note_segments").and_then(|v| v.as_array()) {
            for segment in segments {
                let (Some(seg_start), Some(seg_end)) = (
                    segment.get("start").and_then(serde_json::Value::as_f64),
                    segment.get("end").and_then(serde_json::Value::as_f64),
                ) else {
                    continue;
                };
                if !seg_start.is_finite() || !seg_end.is_finite() || seg_end <= seg_start {
                    continue;
                }
                let Some(anchors) = segment.get("anchors").and_then(|v| v.as_array()) else {
                    continue;
                };
                let mut positions: Vec<f64> = anchors
                    .iter()
                    .filter_map(|anchor| anchor.get("position").and_then(serde_json::Value::as_f64))
                    .filter(|position| position.is_finite())
                    .collect();
                positions.sort_by(|a, b| a.total_cmp(b));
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
            }
        }
        if plan.is_empty() {
            return Some(0);
        }
        engine.snap_region_audio_note_anchor_positions(tid, rid, &plan)
    }

    pub fn quantize_region_audio_note_anchor_timing_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        grid_beats: f64,
    ) -> String {
        match self.quantize_region_audio_note_anchor_timing(tid, rid, grid_beats) {
            Some(moved) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_anchor_timing\",\"track_id\":{},\"region_id\":{},\"moved\":{}}}",
                tid, rid, moved
            ),
            None => {
                "{\"code\":\"audio_note_anchor_timing_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Snaps one segment's boundaries to the project beat grid
    /// (`grid_beats` spacing) through the tempo map, as one undo step.
    /// Neighbours are left untouched; a snap that would invert the
    /// segment or overlap a neighbour leaves it unchanged (count 0).
    /// Anchors outside the new bounds drop. Returns `Some(1)` when the
    /// segment moved, `Some(0)` when it did not, `None` when the
    /// segment/region is unavailable or the grid is invalid.
    pub fn quantize_region_audio_note_segment_timing(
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
        let mut bounds: Vec<(f64, f64)> = Vec::new();
        for segment in segments {
            if let (Some(start), Some(end)) = (
                segment.get("start").and_then(serde_json::Value::as_f64),
                segment.get("end").and_then(serde_json::Value::as_f64),
            ) {
                if start.is_finite() && end.is_finite() && end > start {
                    bounds.push((start, end));
                }
            }
        }
        let index = bounds
            .iter()
            .position(|(start, _)| (start - segment_start).abs() < 1e-9)?;
        let (orig_start, orig_end) = bounds[index];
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
        let (Some(snapped_start), Some(snapped_end)) =
            (snap_seconds(orig_start), snap_seconds(orig_end))
        else {
            return Some(0);
        };
        if snapped_start >= snapped_end {
            return Some(0);
        }
        if index > 0 && snapped_start < bounds[index - 1].1 - 1e-9 {
            return Some(0);
        }
        if let Some(next_start) = bounds.get(index + 1).map(|next| next.0) {
            if snapped_end > next_start + 1e-9 {
                return Some(0);
            }
        }
        if (snapped_start - orig_start).abs() <= 1e-12 && (snapped_end - orig_end).abs() <= 1e-12 {
            return Some(0);
        }
        engine.quantize_region_audio_note_timing(
            tid,
            rid,
            &[(orig_start, snapped_start, snapped_end)],
        )
    }

    pub fn quantize_region_audio_note_segment_timing_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        grid_beats: f64,
    ) -> String {
        match self.quantize_region_audio_note_segment_timing(tid, rid, segment_start, grid_beats) {
            Some(quantized) => format!(
                "{{\"ok\":true,\"operation\":\"quantize_region_audio_note_segment_timing\",\"track_id\":{},\"region_id\":{},\"quantized\":{}}}",
                tid, rid, quantized
            ),
            None => {
                "{\"code\":\"audio_note_timing_quantize_rejected\",\"retryable\":false}".to_owned()
            }
        }
    }

    /// Duplicates one segment to `new_start` (duration and curve
    /// preserved, anchors shifted), as one undo step. Refuses copies
    /// that would overlap any existing segment.
    pub fn duplicate_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
    ) -> bool {
        if tid == 0
            || rid == 0
            || !segment_start.is_finite()
            || segment_start < 0.0
            || !new_start.is_finite()
            || new_start < 0.0
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.duplicate_region_audio_note_segment(tid, rid, segment_start, new_start)
        })
    }

    pub fn duplicate_region_audio_note_segment_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
    ) -> String {
        if self.duplicate_region_audio_note_segment(tid, rid, segment_start, new_start) {
            format!("{{\"ok\":true,\"operation\":\"duplicate_region_audio_note_segment\",\"track_id\":{},\"region_id\":{}}}", tid, rid)
        } else {
            "{\"code\":\"audio_note_segment_duplicate_rejected\",\"retryable\":false}".to_owned()
        }
    }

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

// ---------------------------------------------------------------------------
// Arranger sections (engine-level time-range operations)
//
// An arranger section is a time range applied to every track at once. The
// contract is the commercial one: only regions FULLY inside the range may
// participate, sync groups move as one unit (any member inside the range
// requires every member fully inside), and locked regions refuse the whole
// operation atomically - a section edit either lands whole or changes
// nothing. MIDI note contracts are re-parented alongside their regions.
// ---------------------------------------------------------------------------

/// One region's section-relevant geometry, parsed from the live layout.
#[derive(Clone, Copy, Debug)]
pub(super) struct SectionRegion {
    track_id: u32,
    region_id: u32,
    start_sample: u64,
    len: u64,
    sync_group: u32,
    locked: bool,
}

pub(super) fn section_regions(core: &HirariCore) -> Option<Vec<SectionRegion>> {
    let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json()).ok()?;
    let tracks = layout.as_array()?;
    let mut regions = Vec::new();
    for track in tracks {
        let Some(track_id) = track
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
        else {
            continue;
        };
        let Some(list) = track.get("regions").and_then(serde_json::Value::as_array) else {
            continue;
        };
        for region in list {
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
            let Some(len) = region.get("len").and_then(serde_json::Value::as_u64) else {
                continue;
            };
            regions.push(SectionRegion {
                track_id,
                region_id,
                start_sample,
                len,
                sync_group: region
                    .get("sync_group")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|value| u32::try_from(value).ok())
                    .unwrap_or(0),
                locked: region
                    .get("locked")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            });
        }
    }
    Some(regions)
}

/// Regions that the section edit would touch: every region fully inside the
/// range, plus - for any sync-grouped participant - the whole group, which
/// must also sit fully inside. A crossing region or a locked participant
/// refuses the whole section (None).
pub(super) fn section_participants(
    regions: &[SectionRegion],
    start_sample: u64,
    end_sample: u64,
) -> Option<Vec<SectionRegion>> {
    if end_sample <= start_sample {
        return None;
    }
    let mut picked = Vec::new();
    let mut groups = std::collections::BTreeSet::new();
    for region in regions {
        let region_end = region.start_sample.checked_add(region.len)?;
        if region.start_sample >= end_sample || region_end <= start_sample {
            continue;
        }
        if region.start_sample < start_sample || region_end > end_sample || region.locked {
            return None;
        }
        picked.push(*region);
        if region.sync_group != 0 {
            groups.insert(region.sync_group);
        }
    }
    if regions.iter().any(|region| {
        groups.contains(&region.sync_group)
            && !picked.iter().any(|picked| {
                picked.track_id == region.track_id && picked.region_id == region.region_id
            })
    }) {
        return None;
    }
    if picked.is_empty() {
        return None;
    }
    picked.sort_by_key(|r| (r.track_id, r.start_sample, r.region_id));
    picked.dedup_by(|a, b| a.track_id == b.track_id && a.region_id == b.region_id);
    Some(picked)
}

impl HirariCore {
    /// Moves a whole arrangement section by `delta_beats`. Atomic: any region
    /// crossing the section edge, any locked region, or a sync group split by
    /// the range refuses the edit without touching anything.
    pub fn arranger_section_move(&self, start_beat: f64, end_beat: f64, delta_beats: f64) -> bool {
        if !start_beat.is_finite()
            || !end_beat.is_finite()
            || !delta_beats.is_finite()
            || delta_beats == 0.0
            || end_beat <= start_beat
        {
            return false;
        }
        let start_sample = self.beats_to_samples(start_beat.max(0.0));
        let end_sample = self.beats_to_samples(end_beat.max(0.0));
        let target_beat = start_beat.max(0.0) + delta_beats;
        if !target_beat.is_finite() || target_beat < 0.0 {
            return false;
        }
        let delta = i128::from(self.beats_to_samples(target_beat)) - i128::from(start_sample);
        if delta == 0 {
            return false;
        }
        let Some(regions) = section_regions(self) else {
            return false;
        };
        let Some(participants) = section_participants(&regions, start_sample, end_sample) else {
            return false;
        };
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        // Pre-check every destination for overflow before any write.
        let mut moves = Vec::with_capacity(participants.len());
        for region in &participants {
            let Some(target) = shifted_sample(region.start_sample, delta) else {
                return false;
            };
            moves.push((region.track_id, region.region_id, target));
        }
        if engine.is_undo_transaction_active() {
            return false;
        }
        self.begin_undo_transaction("Arrange Section Move");
        if !engine.is_undo_transaction_active() {
            return false;
        }
        for (tid, rid, target) in moves {
            if !self.move_region_to_sample(tid, rid, target) {
                let _ = self.abort_undo_transaction();
                return false;
            }
        }
        // Sync-grouped participants: keep note contracts with their regions.
        if !self.reparent_notes_after_section_move(&participants, delta) {
            let _ = self.abort_undo_transaction();
            return false;
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return false;
        }
        true
    }

    /// Re-parents MIDI notes of section-moved regions by the same delta.
    fn reparent_notes_after_section_move(
        &self,
        participants: &[SectionRegion],
        delta: i128,
    ) -> bool {
        let touched: std::collections::HashSet<(u32, u32)> = participants
            .iter()
            .map(|r| (r.track_id, r.region_id))
            .collect();
        let mut notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes.clone(),
            Err(_) => return false,
        };
        let mut changed = false;
        for note in &mut notes {
            if touched.contains(&(note.track_id, note.region_id)) {
                let Some(next) = shifted_sample(note.start_sample, delta) else {
                    return false;
                };
                note.start_sample = next;
                if note.validate().is_err() {
                    return false;
                }
                changed = true;
            }
        }
        !changed || self.replace_midi_note_contracts(notes, true)
    }

    /// Deletes a whole arrangement section. Same atomicity contract as the
    /// section move.
    pub fn arranger_section_delete(&self, start_beat: f64, end_beat: f64) -> bool {
        if !start_beat.is_finite() || !end_beat.is_finite() || end_beat <= start_beat {
            return false;
        }
        let start_sample = self.beats_to_samples(start_beat.max(0.0));
        let end_sample = self.beats_to_samples(end_beat.max(0.0));
        let Some(regions) = section_regions(self) else {
            return false;
        };
        let Some(participants) = section_participants(&regions, start_sample, end_sample) else {
            return false;
        };
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        if engine.is_undo_transaction_active() {
            return false;
        }
        self.begin_undo_transaction("Arrange Section Delete");
        if !engine.is_undo_transaction_active() {
            return false;
        }
        for region in &participants {
            if !self.remove_region(region.track_id, region.region_id) {
                let _ = self.abort_undo_transaction();
                return false;
            }
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return false;
        }
        true
    }

    /// Repeats a whole arrangement section: `copies - 1` copies are placed
    /// immediately after the source range, each shifted by the range length.
    /// Returns the number of copies written (0 = refused).
    pub fn arranger_section_repeat(&self, start_beat: f64, end_beat: f64, copies: u32) -> usize {
        if !start_beat.is_finite()
            || !end_beat.is_finite()
            || end_beat <= start_beat
            || copies < 2
            || copies > 64
        {
            return 0;
        }
        let start_sample = self.beats_to_samples(start_beat.max(0.0));
        let end_sample = self.beats_to_samples(end_beat.max(0.0));
        let Some(regions) = section_regions(self) else {
            return 0;
        };
        let Some(participants) = section_participants(&regions, start_sample, end_sample) else {
            return 0;
        };
        let Some(engine) = self.engine_opt() else {
            return 0;
        };
        let range = end_sample - start_sample;
        if engine.is_undo_transaction_active() {
            return 0;
        }
        self.begin_undo_transaction("Arrange Section Repeat");
        if !engine.is_undo_transaction_active() {
            return 0;
        }
        let mut written = 0usize;
        for copy in 1..copies {
            let offset = match shifted_sample(0, i128::from(range) * i128::from(copy)) {
                Some(offset) if offset > 0 => offset,
                _ => {
                    let _ = self.abort_undo_transaction();
                    return 0;
                }
            };
            for region in &participants {
                let Some(target) = shifted_sample(region.start_sample, i128::from(offset)) else {
                    let _ = self.abort_undo_transaction();
                    return 0;
                };
                // duplicate_region has its own transaction guard; nesting
                // keeps everything in one undo entry.
                let target_beat = self.samples_to_beats(target);
                if self.duplicate_region(region.track_id, region.region_id, target_beat) == 0 {
                    let _ = self.abort_undo_transaction();
                    return 0;
                }
                written += 1;
            }
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return 0;
        }
        written
    }
}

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

    fn run_region_process(
        &self,
        tid: u32,
        rid: u32,
        plan: RegionProcessPlan,
    ) -> Result<RegionProcessOutcome, &'static str> {
        use crate::region_jobs::PreparedRegionAudio;

        if tid == 0 || rid == 0 {
            return Err("no_region");
        }
        // Param refusals for fixed ops come before any engine/project
        // access: an invalid op must not touch (or even read) the region.
        if let RegionProcessPlan::Fixed { ops, .. } = &plan {
            for op in ops {
                op.validate()?;
            }
        }
        let _project = self
            .project_transaction
            .lock()
            .map_err(|_| "project_busy")?;
        let engine = self.engine_opt().ok_or("engine_unavailable")?;
        if engine.is_undo_transaction_active() {
            return Err("undo_transaction_active");
        }
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).map_err(|_| "no_region")?;
        let region = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
                })
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| {
                regions.iter().find(|region| {
                    region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(rid))
                })
            })
            .ok_or("no_region")?
            .clone();
        if region
            .get("locked")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
        {
            return Err("region_locked");
        }
        let loop_count = region
            .get("loop_count")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        let reverse = region
            .get("reverse")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let warp_ratio = region
            .get("warp_ratio")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);
        let pitch = region
            .get("pitch_semitones")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let has_warp_markers = region
            .get("warp_markers")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|markers| !markers.is_empty());
        if loop_count != 1
            || reverse
            || !warp_ratio.is_finite()
            || (warp_ratio - 1.0).abs() > 1.0e-9
            || has_warp_markers
            || !pitch.is_finite()
            || pitch.abs() > 1.0e-6
        {
            return Err("unsupported_region");
        }
        let len = region
            .get("len")
            .or_else(|| region.get("length"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let source_length = region
            .get("source_length")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let span_frames = if source_length > 0 {
            source_length
        } else {
            len
        };
        if span_frames == 0 {
            return Err("region_silent");
        }
        let source_offset = region
            .get("source_offset")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let channels = engine.get_region_channel_count(tid, rid);
        if channels == 0 || channels > 32 {
            return Err("region_audio_read_failed");
        }
        // Bound the in-memory span (flatten's 64M-frame take cap, counted
        // in samples here so multi-channel spans stay bounded too).
        const MAX_PROCESS_SAMPLES: u64 = 64 * 1024 * 1024;
        if span_frames
            .checked_mul(u64::from(channels))
            .map_or(true, |samples| samples > MAX_PROCESS_SAMPLES)
        {
            return Err("region_span_too_large");
        }
        let source_rate = engine.get_region_sample_rate(tid, rid);
        if !source_rate.is_finite() || !(8_000.0..=384_000.0).contains(&source_rate) {
            return Err("unsupported_region");
        }
        let rounded_rate = source_rate.round();
        if (source_rate - rounded_rate).abs() > 0.5 {
            return Err("unsupported_region");
        }
        let rate_u32 = rounded_rate as u32;
        if rate_u32 == 0 {
            return Err("unsupported_region");
        }

        // Resolve the ops and the persisted history before reading audio:
        // an unknown operation or empty chain must leave the region alone.
        let (ops, undo_label, file_name, kept_steps) = match plan {
            RegionProcessPlan::Fixed {
                ops,
                undo_label,
                file_name,
            } => (ops, undo_label, file_name, None),
            RegionProcessPlan::FromHistory => {
                let history = region
                    .get("processing_history")
                    .and_then(serde_json::Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut ops = Vec::new();
                let mut kept = Vec::new();
                for step in &history {
                    let id = step
                        .get("id")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0) as u32;
                    let operation = step
                        .get("operation")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    let parameter = step
                        .get("parameter")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0) as f32;
                    let enabled = step
                        .get("enabled")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    if !enabled {
                        kept.push((id, operation.to_owned(), parameter, false));
                        continue;
                    }
                    let op = RegionProcessOp::from_processing_step(operation, parameter)
                        .ok_or("unsupported_processing_operation")?;
                    op.validate()?;
                    ops.push(op);
                }
                if ops.is_empty() {
                    return Err("no_enabled_processing_steps");
                }
                (ops, "Apply Processing Chain", "chain", Some(kept))
            }
        };

        // Read the audible span per channel at the native source rate,
        // in bounded chunks (the flatten-comp pattern).
        let channels_usize = channels as usize;
        let span_usize = usize::try_from(span_frames).map_err(|_| "region_span_too_large")?;
        let mut interleaved = vec![0.0f32; span_usize * channels_usize];
        const READ_CHUNK_FRAMES: u64 = 8192;
        let mut written: u64 = 0;
        while written < span_frames {
            let frames = (span_frames - written).min(READ_CHUNK_FRAMES);
            let start_frame = source_offset
                .checked_add(written)
                .ok_or("region_audio_read_failed")?;
            let audio = engine.get_region_audio_interleaved_range(
                tid,
                rid,
                start_frame,
                frames as u32,
                channels,
            );
            if audio.len() != frames as usize * channels_usize {
                return Err("region_audio_read_failed");
            }
            let base = written as usize * channels_usize;
            interleaved[base..base + audio.len()].copy_from_slice(&audio);
            written += frames;
        }

        let mut outcome = RegionProcessOutcome {
            peak_before: 0.0,
            gain_applied: 0.0,
            dc_removed: Vec::new(),
            changed: false,
            applied: 0,
        };
        for op in ops {
            match op {
                RegionProcessOp::Normalize { target_dbfs } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if peak == 0.0 || !peak.is_finite() {
                        return Err("region_silent");
                    }
                    let target_linear = 10f64.powf(target_dbfs / 20.0) as f32;
                    let gain = target_linear / peak;
                    for sample in &mut interleaved {
                        *sample = (*sample * gain).clamp(-1.0, 1.0);
                    }
                    if outcome.applied == 0 {
                        outcome.peak_before = peak;
                    }
                    outcome.gain_applied = gain;
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::Gain { db } => {
                    // Exact linear factor, no clamping/limiting: samples
                    // above 0 dBFS stay above it in the float span.
                    let factor = 10f64.powf(db / 20.0) as f32;
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if outcome.applied == 0 {
                        outcome.peak_before = peak;
                    }
                    outcome.gain_applied = factor;
                    if factor == 1.0 || peak == 0.0 {
                        // No-op step (0 dB, or silence stays silence):
                        // it applies nothing and changes nothing.
                        continue;
                    }
                    for sample in &mut interleaved {
                        *sample *= factor;
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::Silence => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if outcome.applied == 0 {
                        outcome.peak_before = peak;
                    }
                    if peak == 0.0 {
                        continue;
                    }
                    for sample in &mut interleaved {
                        *sample = 0.0;
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::RemoveDc => {
                    let mut means = vec![0.0f64; channels_usize];
                    for frame in 0..span_usize {
                        for channel in 0..channels_usize {
                            means[channel] +=
                                f64::from(interleaved[frame * channels_usize + channel]);
                        }
                    }
                    for mean in &mut means {
                        *mean /= span_frames as f64;
                    }
                    outcome.dc_removed = means.clone();
                    if means.iter().all(|mean| mean.abs() < 1.0e-6) {
                        // No-op success (this also covers all-zero silence).
                        continue;
                    }
                    for frame in 0..span_usize {
                        for channel in 0..channels_usize {
                            interleaved[frame * channels_usize + channel] -= means[channel] as f32;
                        }
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::PitchShift {
                    semitones,
                    preserve_formant,
                } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if semitones.abs() < 1.0e-9 || peak == 0.0 {
                        continue;
                    }
                    pitch_shift_interleaved(
                        &mut interleaved,
                        channels_usize,
                        span_usize,
                        source_rate,
                        semitones as f32,
                        preserve_formant,
                    )?;
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::FormantShift { semitones } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    if semitones.abs() < 1.0e-9 || peak == 0.0 {
                        continue;
                    }
                    formant_shift_interleaved(
                        &mut interleaved,
                        channels_usize,
                        span_usize,
                        source_rate,
                        semitones as f32,
                    )?;
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::FadeIn { seconds } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    let frames = ((f64::from(seconds) * f64::from(rate_u32)).round() as usize)
                        .clamp(2, span_usize);
                    if seconds <= 0.0 || peak == 0.0 || span_usize <= 1 {
                        continue;
                    }
                    for frame in 0..frames {
                        let phase = std::f64::consts::PI * frame as f64 / frames as f64;
                        let gain = (0.5 - 0.5 * phase.cos()) as f32;
                        for channel in 0..channels_usize {
                            interleaved[frame * channels_usize + channel] *= gain;
                        }
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::FadeOut { seconds } => {
                    let peak = interleaved
                        .iter()
                        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                    let frames = ((f64::from(seconds) * f64::from(rate_u32)).round() as usize)
                        .clamp(2, span_usize);
                    if seconds <= 0.0 || peak == 0.0 || span_usize <= 1 {
                        continue;
                    }
                    for frame in 0..frames {
                        let phase = std::f64::consts::PI * frame as f64 / frames as f64;
                        let gain = (0.5 - 0.5 * phase.cos()) as f32;
                        let target = span_usize - 1 - frame;
                        for channel in 0..channels_usize {
                            interleaved[target * channels_usize + channel] *= gain;
                        }
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
                RegionProcessOp::Reverse => {
                    if span_usize <= 1 {
                        continue;
                    }
                    for frame in 0..span_usize / 2 {
                        let other = span_usize - 1 - frame;
                        for channel in 0..channels_usize {
                            interleaved.swap(
                                frame * channels_usize + channel,
                                other * channels_usize + channel,
                            );
                        }
                    }
                    outcome.applied += 1;
                    outcome.changed = true;
                }
            }
        }
        if !outcome.changed {
            return Ok(outcome);
        }

        // Write the processed span where rendered audio lives, prove it
        // decodes through the same PreparedRegionAudio pipeline flatten
        // uses, then swap it into the region inside one undo
        // transaction. `PreparedRegionAudio::commit` creates a *new*
        // region (the flatten shape), so the in-place swap goes through
        // `replace_region_audio`, which preserves region identity and
        // properties; on any failure the transaction aborts and the
        // written file is removed.
        let directory = Self::create_render_in_place_directory(None)
            .map_err(|_| "region_process_storage_failed")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "region_process_storage_failed")?
            .as_nanos();
        let path = directory.join(format!(
            "region-process-{file_name}-{}-{stamp}.wav",
            std::process::id()
        ));
        let cleanup = |path: &std::path::Path, directory: &std::path::Path| {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_dir(directory);
        };
        let write_result = (|| -> Result<(), &'static str> {
            let mut writer = crate::recording_stream::StreamingRecordingWriter::create_float32(
                &path,
                rate_u32,
                channels as u16,
            )
            .map_err(|_| "region_process_storage_failed")?;
            writer
                .append_interleaved(&interleaved)
                .map_err(|_| "region_process_storage_failed")?;
            writer
                .finalize()
                .map(|_| ())
                .map_err(|_| "region_process_storage_failed")
        })();
        if let Err(code) = write_result {
            cleanup(&path, &directory);
            return Err(code);
        }
        let path_str = match path.to_str() {
            Some(path_str) => path_str.to_owned(),
            None => {
                cleanup(&path, &directory);
                return Err("region_process_storage_failed");
            }
        };
        if PreparedRegionAudio::decode(&path_str).is_none() {
            cleanup(&path, &directory);
            return Err("region_replace_failed");
        }
        self.begin_undo_transaction(undo_label);
        if !engine.is_undo_transaction_active() {
            cleanup(&path, &directory);
            return Err("region_replace_failed");
        }
        if !self.replace_region_audio(tid, rid, &path_str) {
            let _ = self.abort_undo_transaction();
            cleanup(&path, &directory);
            return Err("region_replace_failed");
        }
        if let Some(kept) = kept_steps {
            let borrowed: Vec<(u32, &str, f32, bool)> = kept
                .iter()
                .map(|(id, operation, parameter, enabled)| {
                    (*id, operation.as_str(), *parameter, *enabled)
                })
                .collect();
            if !engine.set_region_processing_history(tid, rid, &borrowed) {
                let _ = self.abort_undo_transaction();
                cleanup(&path, &directory);
                return Err("processing_history_update_failed");
            }
        }
        if self.end_undo_transaction() {
            Ok(outcome)
        } else {
            let _ = self.abort_undo_transaction();
            cleanup(&path, &directory);
            Err("region_replace_failed")
        }
    }

    // ---- Direct Offline Processing chain editing ----

    fn read_region_processing_steps(
        &self,
        tid: u32,
        rid: u32,
    ) -> Option<Vec<(u32, String, f32, bool)>> {
        if tid == 0 || rid == 0 {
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
            })?
            .clone();
        let mut steps = Vec::new();
        if let Some(history) = region
            .get("processing_history")
            .and_then(serde_json::Value::as_array)
        {
            for step in history {
                let id = step.get("id").and_then(serde_json::Value::as_u64)? as u32;
                let operation = step
                    .get("operation")
                    .and_then(serde_json::Value::as_str)?
                    .to_owned();
                let parameter = step.get("parameter").and_then(serde_json::Value::as_f64)? as f32;
                let enabled = step.get("enabled").and_then(serde_json::Value::as_bool)?;
                steps.push((id, operation, parameter, enabled));
            }
        }
        Some(steps)
    }

    fn write_region_processing_steps(
        &self,
        tid: u32,
        rid: u32,
        steps: &[(u32, String, f32, bool)],
    ) -> bool {
        if steps.len() > crate::region_processing_history::STEP_CAP {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let borrowed: Vec<(u32, &str, f32, bool)> = steps
            .iter()
            .map(|(id, operation, parameter, enabled)| {
                (*id, operation.as_str(), *parameter, *enabled)
            })
            .collect();
        engine.set_region_processing_history(tid, rid, &borrowed)
    }

    /// The persisted processing chain of one region for panels and
    /// diagnostics: `{ "ok": bool, "track_id", "region_id", "steps": [
    /// { "id", "operation", "parameter", "enabled" } ] }`.
    pub fn region_processing_history_json(&self, tid: u32, rid: u32) -> String {
        match self.read_region_processing_steps(tid, rid) {
            Some(steps) => {
                let steps: Vec<serde_json::Value> = steps
                    .iter()
                    .map(|(id, operation, parameter, enabled)| {
                        serde_json::json!({
                            "id": id,
                            "operation": operation,
                            "parameter": parameter,
                            "enabled": enabled,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "ok": true,
                    "track_id": tid,
                    "region_id": rid,
                    "steps": steps,
                })
                .to_string()
            }
            None => serde_json::json!({
                "ok": false,
                "code": "no_region",
                "track_id": tid,
                "region_id": rid,
            })
            .to_string(),
        }
    }

    /// Inserts a processing step, or replaces the step with the same id.
    /// The chain edit is a direct store publication, not an undo entry.
    pub fn upsert_region_processing_step(
        &self,
        tid: u32,
        rid: u32,
        step_id: u32,
        operation: &str,
        parameter: f32,
        enabled: bool,
    ) -> bool {
        if tid == 0
            || rid == 0
            || step_id == 0
            || operation.is_empty()
            || operation.len() > crate::region_processing_history::OPERATION_MAX
            || !parameter.is_finite()
        {
            return false;
        }
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        if let Some(step) = steps.iter_mut().find(|(id, ..)| *id == step_id) {
            *step = (step_id, operation.to_owned(), parameter, enabled);
        } else {
            if steps.len() >= crate::region_processing_history::STEP_CAP {
                return false;
            }
            steps.push((step_id, operation.to_owned(), parameter, enabled));
        }
        self.write_region_processing_steps(tid, rid, &steps)
    }

    /// Flips one processing step between enabled and bypassed.
    pub fn toggle_region_processing_step(&self, tid: u32, rid: u32, step_id: u32) -> bool {
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        let Some(step) = steps.iter_mut().find(|(id, ..)| *id == step_id) else {
            return false;
        };
        step.3 = !step.3;
        self.write_region_processing_steps(tid, rid, &steps)
    }

    /// Moves one processing step by `offset` positions in the chain.
    pub fn move_region_processing_step(
        &self,
        tid: u32,
        rid: u32,
        step_id: u32,
        offset: i32,
    ) -> bool {
        if offset == 0 {
            return false;
        }
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        let Some(index) = steps.iter().position(|(id, ..)| *id == step_id) else {
            return false;
        };
        let target = index as i64 + i64::from(offset);
        if target < 0 || target >= steps.len() as i64 {
            return false;
        }
        steps.swap(index, target as usize);
        self.write_region_processing_steps(tid, rid, &steps)
    }

    /// Removes one processing step from the chain.
    pub fn remove_region_processing_step(&self, tid: u32, rid: u32, step_id: u32) -> bool {
        let Some(mut steps) = self.read_region_processing_steps(tid, rid) else {
            return false;
        };
        let Some(index) = steps.iter().position(|(id, ..)| *id == step_id) else {
            return false;
        };
        steps.remove(index);
        self.write_region_processing_steps(tid, rid, &steps)
    }
}

/// What one process run should apply: a single fixed op (the sample-editor
/// buttons) or the region's persisted enabled processing-history chain.
enum RegionProcessPlan {
    Fixed {
        ops: Vec<RegionProcessOp>,
        undo_label: &'static str,
        file_name: &'static str,
    },
    FromHistory,
}

/// One destructive sample-editor process op; see
/// `process_region_audio_impl` for the shared span/swap/refusal
/// semantics. `Normalize` covers both the legacy 0 dBFS op
/// (`target_dbfs: 0.0`) and normalize-to-target.
#[derive(Clone, Copy)]
enum RegionProcessOp {
    Normalize {
        target_dbfs: f64,
    },
    RemoveDc,
    Gain {
        db: f64,
    },
    Silence,
    Reverse,
    PitchShift {
        semitones: f64,
        preserve_formant: bool,
    },
    FormantShift {
        semitones: f64,
    },
    FadeIn {
        seconds: f64,
    },
    FadeOut {
        seconds: f64,
    },
}

impl RegionProcessOp {
    /// Maps one persisted processing-history step (`operation` name and
    /// `parameter`) to its audio op; unknown names return `None`.
    fn from_processing_step(operation: &str, parameter: f32) -> Option<RegionProcessOp> {
        let name = operation.trim().to_ascii_lowercase();
        let op = match name.as_str() {
            "gain" | "gain_db" | "region_gain" => RegionProcessOp::Gain {
                db: f64::from(parameter),
            },
            "normalize" | "normalize_peak" | "normalize_peak_to" => RegionProcessOp::Normalize {
                target_dbfs: f64::from(parameter),
            },
            "remove_dc" | "dc" | "dc_offset" => RegionProcessOp::RemoveDc,
            "silence" => RegionProcessOp::Silence,
            "reverse" => RegionProcessOp::Reverse,
            "pitch_shift" | "pitchshift" | "pitch-shift" | "pitch" => RegionProcessOp::PitchShift {
                semitones: f64::from(parameter),
                preserve_formant: false,
            },
            "pitch_shift_formant"
            | "pitch_shift_preserve_formant"
            | "pitch_preserve_formant"
            | "formant_pitch_shift" => RegionProcessOp::PitchShift {
                semitones: f64::from(parameter),
                preserve_formant: true,
            },
            "formant_shift" | "formantshift" | "formant-shift" | "formant" => {
                RegionProcessOp::FormantShift {
                    semitones: f64::from(parameter),
                }
            }
            "fade_in" | "fadein" | "fade-in" => RegionProcessOp::FadeIn {
                seconds: f64::from(parameter),
            },
            "fade_out" | "fadeout" | "fade-out" => RegionProcessOp::FadeOut {
                seconds: f64::from(parameter),
            },
            _ => return None,
        };
        Some(op)
    }

    /// Param bounds, refused before any region access: gain must be
    /// finite with |dB| <= 48 (reject, not clamp — house style is to
    /// refuse absurd values with feedback); normalize targets must be
    /// finite and <= 0 dBFS.
    fn validate(&self) -> Result<(), &'static str> {
        match *self {
            RegionProcessOp::Gain { db } if !db.is_finite() || db.abs() > 48.0 => {
                Err("invalid_gain_db")
            }
            RegionProcessOp::Normalize { target_dbfs }
                if !target_dbfs.is_finite() || target_dbfs > 0.0 =>
            {
                Err("invalid_target_dbfs")
            }
            RegionProcessOp::PitchShift { semitones, .. }
                if !semitones.is_finite() || semitones.abs() > 24.0 =>
            {
                Err("invalid_pitch_semitones")
            }
            RegionProcessOp::FormantShift { semitones }
                if !semitones.is_finite() || semitones.abs() > 24.0 =>
            {
                Err("invalid_formant_semitones")
            }
            RegionProcessOp::FadeIn { seconds } | RegionProcessOp::FadeOut { seconds }
                if !seconds.is_finite() || !(0.0..=10.0).contains(&seconds) =>
            {
                Err("invalid_fade_seconds")
            }
            _ => Ok(()),
        }
    }

    fn file_name(&self) -> &'static str {
        match *self {
            RegionProcessOp::Normalize { target_dbfs } if target_dbfs == 0.0 => "normalize",
            RegionProcessOp::Normalize { .. } => "normalize-to",
            RegionProcessOp::RemoveDc => "remove-dc",
            RegionProcessOp::Gain { .. } => "gain",
            RegionProcessOp::Silence => "silence",
            RegionProcessOp::Reverse => "reverse",
            RegionProcessOp::PitchShift {
                preserve_formant: true,
                ..
            } => "pitch-shift-formant",
            RegionProcessOp::PitchShift { .. } => "pitch-shift",
            RegionProcessOp::FormantShift { .. } => "formant-shift",
            RegionProcessOp::FadeIn { .. } => "fade-in",
            RegionProcessOp::FadeOut { .. } => "fade-out",
        }
    }

    fn undo_label(&self) -> &'static str {
        match *self {
            RegionProcessOp::Normalize { target_dbfs } if target_dbfs == 0.0 => {
                "Normalize Region Peak"
            }
            RegionProcessOp::Normalize { .. } => "Normalize Region Peak To",
            RegionProcessOp::RemoveDc => "Remove Region DC",
            RegionProcessOp::Gain { .. } => "Apply Region Gain",
            RegionProcessOp::Silence => "Silence Region",
            RegionProcessOp::Reverse => "Reverse Region",
            RegionProcessOp::PitchShift {
                preserve_formant: true,
                ..
            } => "Formant-Preserving Pitch Shift Region",
            RegionProcessOp::PitchShift { .. } => "Pitch Shift Region",
            RegionProcessOp::FormantShift { .. } => "Formant Shift Region",
            RegionProcessOp::FadeIn { .. } => "Fade In Region",
            RegionProcessOp::FadeOut { .. } => "Fade Out Region",
        }
    }
}

/// Outcome of a successful process op; see `process_region_audio_impl`.
struct RegionProcessOutcome {
    peak_before: f32,
    gain_applied: f32,
    dc_removed: Vec<f64>,
    changed: bool,
    applied: usize,
}

/// Offline spectral pitch shift of interleaved audio through the
/// Signalsmith stretch kernel (pitch-only transpose, formant compensation
/// off, length preserved): the target receives the same timeline length,
/// and the kernel's analysis/synthesis latency is primed with silence so
/// output sample 0 lines up with input sample 0. Silent input is left
/// untouched by the caller; a kernel setup failure refuses the op before
/// anything is written.
fn pitch_shift_interleaved(
    interleaved: &mut [f32],
    channels: usize,
    span: usize,
    sample_rate: f64,
    semitones: f32,
    preserve_formant: bool,
) -> Result<(), &'static str> {
    spectral_stretch_interleaved(
        interleaved,
        channels,
        span,
        sample_rate,
        semitones,
        0.0,
        preserve_formant,
    )
}

/// Offline formant shift (no transposition): moves the spectral envelope
/// while the fundamental stays in place, same length and latency
/// alignment as the pitch shift.
fn formant_shift_interleaved(
    interleaved: &mut [f32],
    channels: usize,
    span: usize,
    sample_rate: f64,
    semitones: f32,
) -> Result<(), &'static str> {
    spectral_stretch_interleaved(
        interleaved,
        channels,
        span,
        sample_rate,
        0.0,
        semitones,
        false,
    )
}

fn spectral_stretch_interleaved(
    interleaved: &mut [f32],
    channels: usize,
    span: usize,
    sample_rate: f64,
    transpose_semitones: f32,
    formant_semitones: f32,
    formant_compensation: bool,
) -> Result<(), &'static str> {
    if channels == 0 || span == 0 {
        return Ok(());
    }
    if interleaved.len() != span * channels {
        return Err("pitch_shift_failed");
    }
    let mut kernel = crate::signalsmith_stretch::SignalsmithStretch::new();
    kernel.preset_default(channels, sample_rate as f32, true);
    kernel.set_transpose_semitones(transpose_semitones, 0.0);
    kernel.set_formant_semitones(formant_semitones, formant_compensation);
    // The kernel delays its output by input_latency + output_latency
    // samples: prepend that much silence, then write each output sample
    // back latency_pad earlier so the result lines up with the input.
    let latency_pad = (kernel.input_latency().max(0) + kernel.output_latency().max(0)) as usize;
    let chunk = 64usize;
    let total = latency_pad.checked_add(span).ok_or("pitch_shift_failed")?;
    let mut inputs: Vec<Vec<f32>> = vec![vec![0.0f32; chunk]; channels];
    let mut outputs: Vec<Vec<f32>> = vec![vec![0.0f32; chunk]; channels];
    let mut offset = 0usize;
    while offset < total {
        let frames = (total - offset).min(chunk);
        for (channel, buffer) in inputs.iter_mut().enumerate() {
            for (index, sample) in buffer[..frames].iter_mut().enumerate() {
                let global = offset + index;
                *sample = if global < span {
                    interleaved[global * channels + channel]
                } else {
                    0.0
                };
            }
        }
        for buffer in &mut outputs {
            for sample in &mut buffer[..frames] {
                *sample = 0.0;
            }
        }
        {
            let input_slices: Vec<&[f32]> = inputs.iter().map(|b| &b[..frames]).collect();
            let mut output_slices: Vec<&mut [f32]> =
                outputs.iter_mut().map(|b| &mut b[..frames]).collect();
            kernel.process(&input_slices, frames, &mut output_slices, frames);
        }
        for (channel, buffer) in outputs.iter().enumerate() {
            for (index, sample) in buffer[..frames].iter().enumerate() {
                let global = offset + index;
                if global >= latency_pad {
                    let target = global - latency_pad;
                    if target < span {
                        interleaved[target * channels + channel] =
                            if sample.is_finite() { *sample } else { 0.0 };
                    }
                }
            }
        }
        offset += frames;
    }
    Ok(())
}

#[cfg(test)]
mod region_process_tests {
    use super::*;

    /// Writes a mono PCM16 WAV whose samples come from `sample`.
    fn write_process_fixture_wav(path: &std::path::Path, frames: u32, sample: impl Fn(u32) -> i16) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for frame in 0..frames {
            wav.extend_from_slice(&sample(frame).to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn fixture_directory(test: &str) -> std::path::PathBuf {
        let unique = format!(
            "hirari-region-process-{test}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let directory = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        directory
    }

    /// Seeds one mono region from `sample` at 48 kHz and returns its
    /// (track, region) ids.
    fn seed_region(
        core: &HirariCore,
        directory: &std::path::Path,
        frames: u32,
        sample: impl Fn(u32) -> i16,
    ) -> (u32, u32) {
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = directory.join("seed.wav");
        write_process_fixture_wav(&wav, frames, sample);
        assert!(
            core.add_region(track, wav.to_str().expect("wav path"), 0.0),
            "seed region import must succeed"
        );
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let region_id = layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
            .and_then(|entry| entry["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|region| region["id"].as_u64())
            .expect("seeded region must appear in layout") as u32;
        (track, region_id)
    }

    fn read_region_samples(core: &HirariCore, track: u32, region: u32, frames: u32) -> Vec<f32> {
        let response = core.ara2_read_region_audio_json(track, region, 0, frames, 1);
        let value: serde_json::Value = serde_json::from_str(&response).expect("ara2 read response");
        value["samples"]
            .as_array()
            .expect("ara2 samples must be an array")
            .iter()
            .map(|sample| sample.as_f64().unwrap_or(f64::NAN) as f32)
            .collect()
    }

    fn peak(samples: &[f32]) -> f32 {
        samples
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
    }

    fn mean(samples: &[f32]) -> f64 {
        if samples.is_empty() {
            return 0.0;
        }
        samples.iter().map(|sample| f64::from(*sample)).sum::<f64>() / samples.len() as f64
    }

    #[test]
    fn normalize_region_peak_scales_to_unity_and_undoes_in_one_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("normalize");
        // Alternating +0.25 / -0.25 (8192/32768), peak 0.25.
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        let before = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before.len(), 4_800);
        assert!((peak(&before) - 0.25).abs() < 0.01, "seed peak {before:?}");

        assert!(core.normalize_region_peak(track, region));
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after.len(), 4_800);
        assert!(
            (peak(&after) - 1.0).abs() < 0.01,
            "normalized peak must be ~1.0, got {}",
            peak(&after)
        );

        // One undo restores the original samples in place (same region).
        core.undo();
        let undone = read_region_samples(&core, track, region, 4_800);
        assert_eq!(undone.len(), 4_800);
        assert!(
            (peak(&undone) - 0.25).abs() < 0.01,
            "undo must restore the original peak, got {}",
            peak(&undone)
        );

        // The diagnostic twin reports the measured peak and gain on a
        // fresh application of the same op.
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.normalize_region_peak_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "normalize_region_peak");
        assert_eq!(diagnostic["track_id"], track as u64);
        assert_eq!(diagnostic["region_id"], region as u64);
        let peak_before = diagnostic["peak_before"].as_f64().expect("peak_before");
        let gain = diagnostic["gain_applied"].as_f64().expect("gain_applied");
        assert!(
            (peak_before - 0.25).abs() < 0.01,
            "peak_before {peak_before}"
        );
        assert!((gain - 4.0).abs() < 0.1, "gain_applied {gain}");
        assert_eq!(diagnostic["changed"], true);
        let renormalized = read_region_samples(&core, track, region, 4_800);
        assert!(
            (peak(&renormalized) - 1.0).abs() < 0.01,
            "diagnostic application must normalize too"
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn remove_region_dc_subtracts_the_per_channel_mean() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dc");
        // Constant +0.25: pure DC offset, mean == peak == 0.25.
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8192);
        assert!((mean(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01);

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.remove_region_dc_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "remove_region_dc");
        assert_eq!(diagnostic["changed"], true);
        let removed = diagnostic["dc_removed"]
            .as_array()
            .expect("dc_removed must be an array");
        assert_eq!(removed.len(), 1);
        assert!(
            (removed[0].as_f64().expect("dc value") - 0.25).abs() < 0.01,
            "dc_removed must report the subtracted mean"
        );

        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after.len(), 4_800);
        assert!(
            mean(&after).abs() < 0.002,
            "mean after DC removal must be ~0, got {}",
            mean(&after)
        );
        assert!(
            peak(&after) < 0.002,
            "constant-offset removal must leave silence, got peak {}",
            peak(&after)
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn remove_region_dc_is_noop_true_when_dc_is_negligible() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dc-noop");
        // Alternating ±0.25 has exactly zero mean.
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        let before = read_region_samples(&core, track, region, 4_800);

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.remove_region_dc_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["changed"], false);
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before, after, "no-op DC removal must not touch samples");

        // The boolean twin agrees (still a no-op success).
        assert!(core.remove_region_dc(track, region));

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn normalize_region_peak_refuses_silence_with_region_silent_code() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("silent");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 0);

        assert!(!core.normalize_region_peak(track, region));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.normalize_region_peak_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "region_silent");

        // Unknown ids refuse as no_region before any audio is read.
        assert!(!core.normalize_region_peak(0, 0));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.normalize_region_peak_diagnostic_json(0, 0))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "no_region");

        // DC removal on the same silent region is the documented
        // no-op success, in contrast to the normalize refusal.
        assert!(core.remove_region_dc(track, region));

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn normalize_and_remove_dc_refuse_locked_region_with_code() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("locked");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8192);
        assert!(core.set_region_locked(track, region, true));
        let before = read_region_samples(&core, track, region, 4_800);

        assert!(!core.normalize_region_peak(track, region));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.normalize_region_peak_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        assert!(!core.remove_region_dc(track, region));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.remove_region_dc_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before, after, "locked refusal must not touch samples");

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn apply_region_gain_db_doubles_at_plus_6db_and_undoes_in_one_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("gain");
        // Alternating +0.25 / -0.25 (8192/32768), peak 0.25.
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        assert!((peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01);

        // +6.0206 dB is a linear factor of (just over) 2.
        assert!(core.apply_region_gain_db(track, region, 6.0206));
        let after = read_region_samples(&core, track, region, 4_800);
        assert!(
            (peak(&after) - 0.5).abs() < 0.005,
            "gain +6.0206 dB must roughly double the peak, got {}",
            peak(&after)
        );
        // Each sample is the original times the exact factor (no
        // clamping/limiting on the way).
        let factor = 10f64.powf(6.0206 / 20.0) as f32;
        assert!(
            (after[0] - 0.25 * factor).abs() < 0.005,
            "gained sample must be original * 10^(dB/20), got {}",
            after[0]
        );

        // One undo restores the original samples in place.
        core.undo();
        assert!(
            (peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01,
            "undo must restore the original peak"
        );

        // 0 dB gain is the documented no-op success.
        assert!(core.apply_region_gain_db(track, region, 0.0));
        assert!(
            (peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01,
            "0 dB gain must not change samples"
        );

        // The diagnostic twin reports the parameter and linear factor
        // on a fresh application of the same op.
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.apply_region_gain_db_diagnostic_json(track, region, 6.0206))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "apply_region_gain_db");
        assert_eq!(diagnostic["track_id"], track as u64);
        assert_eq!(diagnostic["region_id"], region as u64);
        assert!(
            (diagnostic["gain_db"].as_f64().expect("gain_db") - 6.0206).abs() < 1.0e-9,
            "gain_db must echo the parameter"
        );
        assert!(
            (diagnostic["gain_applied"].as_f64().expect("gain_applied") - 2.0).abs() < 0.01,
            "gain_applied must be the linear factor ~2"
        );
        assert!(
            (diagnostic["peak_before"].as_f64().expect("peak_before") - 0.25).abs() < 0.01,
            "peak_before must report the pre-gain peak"
        );
        assert_eq!(diagnostic["changed"], true);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn silence_region_zeroes_the_span_and_undoes_in_one_step() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("silence-op");
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        assert!((peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01);

        assert!(core.silence_region(track, region));
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after.len(), 4_800);
        assert!(
            peak(&after) < 0.001,
            "silence must zero every sample, got peak {}",
            peak(&after)
        );

        // One undo restores the original samples in place.
        core.undo();
        assert!(
            (peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01,
            "undo must restore the original peak"
        );

        // Diagnostic application reports the change; silencing the
        // (again) silent span is then the documented no-op success.
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.silence_region_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "silence_region");
        assert_eq!(diagnostic["changed"], true);
        assert!(
            (diagnostic["peak_before"].as_f64().expect("peak_before") - 0.25).abs() < 0.01,
            "peak_before must report the pre-silence peak"
        );
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.silence_region_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["changed"], false);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn normalize_region_peak_to_target_dbfs_peaks_at_target_and_undoes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("normalize-to");
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        assert!((peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01);

        // -6.0206 dBFS is a peak of (just under) 0.5.
        assert!(core.normalize_region_peak_to(track, region, -6.0206));
        let after = read_region_samples(&core, track, region, 4_800);
        assert!(
            (peak(&after) - 0.5).abs() < 0.005,
            "normalize-to -6.0206 dBFS must peak at ~0.5, got {}",
            peak(&after)
        );

        // One undo restores the original samples in place.
        core.undo();
        assert!(
            (peak(&read_region_samples(&core, track, region, 4_800)) - 0.25).abs() < 0.01,
            "undo must restore the original peak"
        );

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.normalize_region_peak_to_diagnostic_json(track, region, -6.0206),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "normalize_region_peak_to");
        assert!(
            (diagnostic["target_dbfs"].as_f64().expect("target_dbfs") + 6.0206).abs() < 1.0e-9,
            "target_dbfs must echo the parameter"
        );
        assert!(
            (diagnostic["peak_before"].as_f64().expect("peak_before") - 0.25).abs() < 0.01,
            "peak_before must report the pre-normalize peak"
        );
        assert!(
            (diagnostic["gain_applied"].as_f64().expect("gain_applied") - 2.0).abs() < 0.01,
            "gain_applied must scale 0.25 to the 0.5 target"
        );
        assert_eq!(diagnostic["changed"], true);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn new_process_ops_refuse_invalid_params_without_mutation() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("invalid-params");
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame % 2 == 0 {
                8192
            } else {
                -8192
            }
        });
        let before = read_region_samples(&core, track, region, 4_800);

        // Gain: NaN, infinity, and absurd magnitudes refuse.
        for gain_db in [f64::NAN, f64::INFINITY, 999.0, -999.0] {
            assert!(
                !core.apply_region_gain_db(track, region, gain_db),
                "gain {gain_db} must refuse"
            );
            let diagnostic: serde_json::Value = serde_json::from_str(
                &core.apply_region_gain_db_diagnostic_json(track, region, gain_db),
            )
            .expect("diagnostic JSON");
            assert_eq!(diagnostic["ok"], false);
            assert_eq!(diagnostic["code"], "invalid_gain_db");
        }

        // Normalize-to: positive targets and non-finite params refuse.
        for target_dbfs in [3.0, f64::NAN, f64::INFINITY] {
            assert!(
                !core.normalize_region_peak_to(track, region, target_dbfs),
                "target {target_dbfs} must refuse"
            );
            let diagnostic: serde_json::Value = serde_json::from_str(
                &core.normalize_region_peak_to_diagnostic_json(track, region, target_dbfs),
            )
            .expect("diagnostic JSON");
            assert_eq!(diagnostic["ok"], false);
            assert_eq!(diagnostic["code"], "invalid_target_dbfs");
        }

        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before, after, "invalid params must not touch samples");

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn normalize_region_peak_to_refuses_silence_like_normalize() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("normalize-to-silent");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 0);

        // Same refusal as 0 dBFS normalize: there is no peak to scale.
        assert!(!core.normalize_region_peak_to(track, region, -1.0));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.normalize_region_peak_to_diagnostic_json(track, region, -1.0),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "region_silent");

        // Gain and silence on the silent span are no-op successes
        // (silence stays silence under any finite gain).
        assert!(core.apply_region_gain_db(track, region, 6.0));
        assert!(core.silence_region(track, region));
        assert!(
            peak(&read_region_samples(&core, track, region, 4_800)) < 0.001,
            "silent span must stay silent"
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn gain_silence_and_normalize_to_refuse_locked_region_with_code() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("locked-new-ops");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8192);
        assert!(core.set_region_locked(track, region, true));
        let before = read_region_samples(&core, track, region, 4_800);

        assert!(!core.apply_region_gain_db(track, region, 3.0));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.apply_region_gain_db_diagnostic_json(track, region, 3.0))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        assert!(!core.silence_region(track, region));
        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.silence_region_diagnostic_json(track, region))
                .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        assert!(!core.normalize_region_peak_to(track, region, -1.0));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.normalize_region_peak_to_diagnostic_json(track, region, -1.0),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "region_locked");

        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before, after, "locked refusal must not touch samples");

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_applies_enabled_steps_in_order_and_keeps_bypassed_steps() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-chain");
        // Asymmetric signal: +0.5 on the first frame, +0.125 on the last,
        // +0.25 in between, so reverse is visible.
        let (track, region) = seed_region(&core, &directory, 4_800, |frame| {
            if frame == 0 {
                16_384
            } else if frame == 4_799 {
                4_096
            } else {
                8_192
            }
        });
        let before = read_region_samples(&core, track, region, 4_800);
        assert_eq!(before.len(), 4_800);

        assert!(core.append_region_processing(track, region, 1, "gain", -6.0, true));
        assert!(core.append_region_processing(track, region, 2, "reverse", 0.0, true));
        assert!(core.append_region_processing(track, region, 3, "normalize", 0.0, false));

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["operation"], "apply_region_processing_chain");
        assert_eq!(diagnostic["applied"], 2);
        assert_eq!(diagnostic["changed"], true);

        // Gain then reverse: the last frame (0.125) is scaled by the
        // -6 dB factor and lands first; the first frame (0.5) lands last.
        // The bypassed normalize must not run, so the peak stays ~0.25.
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after.len(), 4_800);
        let factor = 10f32.powf(-6.0 / 20.0);
        assert!(
            (after[0] - 0.125 * factor).abs() < 0.01,
            "first {}",
            after[0]
        );
        assert!(
            (after[4_799] - 0.5 * factor).abs() < 0.01,
            "last {}",
            after[4_799]
        );
        assert!(
            (after[2_400] - 0.25 * factor).abs() < 0.01,
            "middle {}",
            after[2_400]
        );
        assert!(
            (peak(&after) - 0.5 * factor).abs() < 0.01,
            "peak {}",
            peak(&after)
        );

        // The applied steps left the chain; the bypassed step remains.
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps array");
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0]["id"], 3);
        assert_eq!(steps[0]["operation"], "normalize");
        assert_eq!(steps[0]["enabled"], false);

        // A second apply has no enabled step and refuses before writing.
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "no_enabled_processing_steps");
        let after_refusal = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after, after_refusal);

        // Undo restores the original audio in place and brings the
        // applied steps back into the history (same undo transaction).
        core.undo();
        let undone = read_region_samples(&core, track, region, 4_800);
        assert_eq!(undone, before, "undo must restore the original samples");

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_rejects_unknown_operation_before_writing() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-unknown");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8_192);
        let before = read_region_samples(&core, track, region, 4_800);
        let depth_before = core.undo_depth();

        assert!(core.append_region_processing(track, region, 1, "gain", 3.0, true));
        assert!(core.append_region_processing(track, region, 2, "explode", 0.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "unsupported_processing_operation");

        // Nothing was written: samples and the whole history are intact.
        let after = read_region_samples(&core, track, region, 4_800);
        assert_eq!(after, before);
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        assert_eq!(history["steps"].as_array().expect("steps").len(), 2);
        assert_eq!(core.undo_depth(), depth_before);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_step_editing_upserts_toggles_moves_and_removes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-edit");
        let (track, region) = seed_region(&core, &directory, 4_800, |_| 8_192);

        assert!(!core.upsert_region_processing_step(track, region, 0, "gain", 0.0, true));
        assert!(!core.upsert_region_processing_step(track, region, 1, "", 0.0, true));
        assert!(!core.upsert_region_processing_step(track, region, 1, "gain", f32::NAN, true));
        assert!(core.upsert_region_processing_step(track, region, 1, "gain", -6.0, true));
        assert!(core.upsert_region_processing_step(track, region, 2, "normalize", -3.0, true));
        assert!(core.upsert_region_processing_step(track, region, 3, "reverse", 0.0, true));
        // Replacing an existing id updates it in place.
        assert!(core.upsert_region_processing_step(track, region, 2, "normalize", -1.0, true));

        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        let ops: Vec<&str> = history["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .map(|step| step["operation"].as_str().expect("operation"))
            .collect();
        assert_eq!(ops, vec!["gain", "normalize", "reverse"]);
        assert_eq!(history["steps"][1]["parameter"], -1.0);

        // Toggle bypasses one step; moving reorders; removing deletes.
        assert!(core.toggle_region_processing_step(track, region, 2));
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        assert_eq!(history["steps"][1]["enabled"], false);
        assert!(!core.toggle_region_processing_step(track, region, 99));

        assert!(core.move_region_processing_step(track, region, 3, -1));
        assert!(!core.move_region_processing_step(track, region, 1, -1));
        assert!(!core.move_region_processing_step(track, region, 3, 2));
        assert!(!core.move_region_processing_step(track, region, 3, 0));
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        let ids: Vec<u64> = history["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .map(|step| step["id"].as_u64().expect("id"))
            .collect();
        assert_eq!(ids, vec![1, 3, 2]);

        assert!(core.remove_region_processing_step(track, region, 1));
        assert!(!core.remove_region_processing_step(track, region, 1));
        assert!(core.remove_region_processing_step(track, region, 3));
        assert!(core.remove_region_processing_step(track, region, 2));
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON");
        assert!(history["steps"].as_array().expect("steps").is_empty());

        // Unknown regions answer with the refusal shape.
        let missing: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(0, 0)).expect("history JSON");
        assert_eq!(missing["ok"], false);
        assert_eq!(missing["code"], "no_region");

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_pitch_shift_moves_a_sine_by_octaves() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-pitch");
        let frames: u32 = 24_000;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            let sine = (frame as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin();
            (sine * 0.5 * 32_767.0) as i16
        });
        let before = read_region_samples(&core, track, region, frames);
        assert!(peak(&before) > 0.4, "seed sine must carry signal");
        let frequency_of = |samples: &[f32]| -> f32 {
            let mut previous = 0.0f32;
            let mut crossings = 0u32;
            for sample in samples {
                if previous <= 0.0 && *sample > 0.0 {
                    crossings += 1;
                }
                previous = *sample;
            }
            crossings as f32 * 48_000.0 / samples.len() as f32
        };
        let seed_hz = frequency_of(&before);
        assert!((seed_hz - 440.0).abs() < 10.0, "seed {seed_hz} Hz");

        // +12 semitones moves 440 Hz to ~880 Hz in place.
        assert!(core.append_region_processing(track, region, 1, "pitch_shift", 12.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let octave_up = read_region_samples(&core, track, region, frames);
        assert_eq!(octave_up.len(), frames as usize);
        assert!(octave_up.iter().all(|sample| sample.is_finite()));
        assert!(peak(&octave_up) > 0.2, "shifted sine must carry signal");
        let up_hz = frequency_of(&octave_up);
        assert!((up_hz - 880.0).abs() < 15.0, "octave up {up_hz} Hz");

        // Undo restores the source and the applied step; clearing the
        // restored history lets -12 semitones move it to ~220 Hz alone.
        core.undo();
        let restored = read_region_samples(&core, track, region, frames);
        assert_eq!(restored, before);
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, region))
                .expect("history JSON after undo");
        assert_eq!(history["steps"].as_array().expect("steps").len(), 1);
        assert_eq!(history["steps"][0]["operation"], "pitch_shift");
        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(track, region, 2, "pitch_shift", -12.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let octave_down = read_region_samples(&core, track, region, frames);
        let down_hz = frequency_of(&octave_down);
        assert!((down_hz - 220.0).abs() < 12.0, "octave down {down_hz} Hz");

        // Out-of-range pitch is refused before the audio is touched.
        let kept = read_region_samples(&core, track, region, frames);
        assert!(core.append_region_processing(track, region, 3, "pitch_shift", 30.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_pitch_semitones");
        let after_refusal = read_region_samples(&core, track, region, frames);
        assert_eq!(after_refusal, kept);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_formant_preserving_pitch_shift_keeps_octaves() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-pitch-formant");
        let frames: u32 = 24_000;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            let sine = (frame as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin();
            (sine * 0.5 * 32_767.0) as i16
        });
        let before = read_region_samples(&core, track, region, frames);
        let frequency_of = |samples: &[f32]| -> f32 {
            let mut previous = 0.0f32;
            let mut crossings = 0u32;
            for sample in samples {
                if previous <= 0.0 && *sample > 0.0 {
                    crossings += 1;
                }
                previous = *sample;
            }
            crossings as f32 * 48_000.0 / samples.len() as f32
        };

        assert!(core.append_region_processing(track, region, 1, "pitch_shift_formant", 12.0, true));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["applied"], 1);
        let octave_up = read_region_samples(&core, track, region, frames);
        assert!(octave_up.iter().all(|sample| sample.is_finite()));
        assert!(peak(&octave_up) > 0.2, "formant shift must carry signal");
        let up_hz = frequency_of(&octave_up);
        assert!((up_hz - 880.0).abs() < 15.0, "formant octave up {up_hz} Hz");

        // Undo brings back the source and the formant step; clear then
        // shift an octave down with formants preserved.
        core.undo();
        assert_eq!(read_region_samples(&core, track, region, frames), before);
        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(
            track,
            region,
            2,
            "pitch_shift_formant",
            -12.0,
            true
        ));
        assert!(core.apply_region_processing_chain(track, region));
        let octave_down = read_region_samples(&core, track, region, frames);
        assert!(octave_down.iter().all(|sample| sample.is_finite()));
        assert!(peak(&octave_down) > 0.2, "formant shift must carry signal");
        let down_hz = frequency_of(&octave_down);
        assert!(
            (down_hz - 220.0).abs() < 12.0,
            "formant octave down {down_hz} Hz"
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_formant_shift_changes_the_harmonic_balance() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-formant");
        let frames: u32 = 24_000;
        let (track, region) = seed_region(&core, &directory, frames, |frame| {
            let seconds = frame as f32 / 48_000.0;
            let mut sample = 0.0f32;
            for harmonic in 1..=8 {
                let phase = std::f32::consts::TAU * 220.0 * harmonic as f32 * seconds;
                sample += phase.sin() / harmonic as f32;
            }
            (sample * 0.08 * 32_767.0) as i16
        });
        let before = read_region_samples(&core, track, region, frames);
        let frequency_of = |samples: &[f32]| -> f32 {
            let mut previous = 0.0f32;
            let mut crossings = 0u32;
            for sample in samples {
                if previous <= 0.0 && *sample > 0.0 {
                    crossings += 1;
                }
                previous = *sample;
            }
            crossings as f32 * 48_000.0 / samples.len() as f32
        };
        assert!((frequency_of(&before) - 220.0).abs() < 10.0);

        assert!(core.append_region_processing(track, region, 1, "formant_shift", 12.0, true));
        assert!(core.apply_region_processing_chain(track, region));
        let after = read_region_samples(&core, track, region, frames);
        assert_eq!(after.len(), frames as usize);
        assert!(after.iter().all(|sample| sample.is_finite()));
        assert!(peak(&after) > 0.05, "formant shift must carry signal");
        // Shifting the formant up brightens the harmonic stack: the
        // zero-crossing rate rises from the 220 Hz fundamental rate even
        // though no transposition was requested.
        let brightened = frequency_of(&after);
        assert!(
            brightened > 300.0,
            "formant shift up must brighten the stack, got {brightened} Hz"
        );
        // ...while the spectral envelope move changes the waveform.
        let changed = before
            .iter()
            .zip(&after)
            .filter(|(left, right)| (*left - *right).abs() > 0.005)
            .count();
        assert!(
            changed > frames as usize / 4,
            "formant shift must reshape the waveform ({changed} samples changed)"
        );

        // Out-of-range formant is refused before the audio is touched.
        let kept = after.clone();
        assert!(core.append_region_processing(track, region, 2, "formant_shift", 30.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_formant_semitones");
        assert_eq!(read_region_samples(&core, track, region, frames), kept);

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn processing_chain_fades_shape_the_edges_without_touching_the_body() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let directory = fixture_directory("dop-fades");
        let frames = 24_000u32;
        let (track, region) = seed_region(&core, &directory, frames, |_| 16_384);
        let before = read_region_samples(&core, track, region, frames);

        assert!(core.append_region_processing(track, region, 1, "fade_in", 0.01, true));
        assert!(core.apply_region_processing_chain(track, region));
        let faded_in = read_region_samples(&core, track, region, frames);
        assert_eq!(faded_in.len(), frames as usize);
        assert!(faded_in.iter().all(|sample| sample.is_finite()));
        assert!(faded_in[0].abs() < 0.01, "first {}", faded_in[0]);
        assert!((faded_in[240] - 0.25).abs() < 0.02, "mid {}", faded_in[240]);
        assert!((faded_in[480] - 0.5).abs() < 0.01, "end {}", faded_in[480]);
        assert!(
            (faded_in[12_000] - 0.5).abs() < 0.01,
            "body {}",
            faded_in[12_000]
        );
        assert_eq!(
            &faded_in[481..],
            &before[481..],
            "fade-in must keep the body"
        );

        // Undo restores the source; then fade-out mirrors over the tail.
        core.undo();
        assert_eq!(read_region_samples(&core, track, region, frames), before);
        assert!(core.clear_region_processing(track, region));
        assert!(core.append_region_processing(track, region, 2, "fade_out", 0.01, true));
        assert!(core.apply_region_processing_chain(track, region));
        let faded_out = read_region_samples(&core, track, region, frames);
        assert!(faded_out[frames as usize - 1].abs() < 0.01);
        assert!((faded_out[frames as usize - 241] - 0.25).abs() < 0.02);
        assert!((faded_out[0] - 0.5).abs() < 0.01);
        assert_eq!(
            &faded_out[..frames as usize - 481],
            &before[..frames as usize - 481]
        );

        // A fade longer than ten seconds is refused before the audio is touched.
        assert!(core.append_region_processing(track, region, 3, "fade_in", 11.0, true));
        assert!(!core.apply_region_processing_chain(track, region));
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.apply_region_processing_chain_diagnostic_json(track, region),
        )
        .expect("diagnostic JSON");
        assert_eq!(diagnostic["code"], "invalid_fade_seconds");
        assert_eq!(read_region_samples(&core, track, region, frames), faded_out);

        let _ = std::fs::remove_dir_all(&directory);
    }
}
