

impl HirariCore {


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
}
