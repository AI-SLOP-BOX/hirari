

impl HirariCore {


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
            
                muted: false,});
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
}
