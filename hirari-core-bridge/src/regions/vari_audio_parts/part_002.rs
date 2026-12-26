

/// Smooths one segment's anchor formant curve with a [1, 2, 1] / 4
/// binomial pass (endpoints fixed, pitch anchors untouched).
/// Segments with fewer than three anchors cannot change. Returns
/// `None` when no segment starts at `segment_start`, otherwise
/// whether its anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_smooth_segment_formant_anchors(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
) -> Option<bool> {
    if store.is_null() || !segment_start.is_finite() {
        return None;
    }
    let segment = (*store)
        .segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)?;
    if segment.anchors.len() < 3 {
        return Some(false);
    }
    let current: Vec<f64> = segment
        .anchors
        .iter()
        .map(|anchor| anchor.formant_cents)
        .collect();
    let mut smoothed = current.clone();
    for index in 1..current.len() - 1 {
        smoothed[index] = (current[index - 1] + 2.0 * current[index] + current[index + 1]) / 4.0;
    }
    if smoothed
        .iter()
        .zip(&current)
        .all(|(next, previous)| (next - previous).abs() <= 1e-12)
    {
        return Some(false);
    }
    for (anchor, value) in segment.anchors.iter_mut().zip(smoothed) {
        anchor.formant_cents = value;
    }
    Some(true)
}

/// Scales every segment's anchor pitch deviations by `factor`
/// (clamped to the pitch-offset limit), so a curve's depth can be
/// reduced (factor < 1, e.g. taming vibrato) or exaggerated (> 1).
/// Formant anchors are untouched. Returns the number of segments whose
/// anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_scale_pitch_deviations(
    store: *mut HirariRegionVariAudioStore,
    factor: f64,
) -> usize {
    if store.is_null() || !factor.is_finite() {
        return 0;
    }
    let limit = crate::dsp_limits::MAX_PITCH_CENTS;
    let mut changed = 0;
    for segment in &mut (*store).segments {
        let mut moved = false;
        for anchor in &mut segment.anchors {
            if !anchor.pitch_cents.is_finite() {
                continue;
            }
            let scaled = (anchor.pitch_cents * factor).clamp(-limit, limit);
            if (scaled - anchor.pitch_cents).abs() > 1e-12 {
                anchor.pitch_cents = scaled;
                moved = true;
            }
        }
        if moved {
            segment.rebuild_prefix();
            changed += 1;
        }
    }
    changed
}

/// Scales one segment's anchor pitch deviations by `factor`
/// (clamped to the pitch-offset limit), so its curve depth can be
/// reduced (factor < 1, e.g. taming vibrato) or exaggerated (> 1).
/// Formant anchors are untouched. Returns `None` when no segment
/// starts at `segment_start`, otherwise whether its anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_scale_segment_pitch_deviations(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    factor: f64,
) -> Option<bool> {
    if store.is_null() || !segment_start.is_finite() || !factor.is_finite() {
        return None;
    }
    let segment = (*store)
        .segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)?;
    let limit = crate::dsp_limits::MAX_PITCH_CENTS;
    let mut moved = false;
    for anchor in &mut segment.anchors {
        if !anchor.pitch_cents.is_finite() {
            continue;
        }
        let scaled = (anchor.pitch_cents * factor).clamp(-limit, limit);
        if (scaled - anchor.pitch_cents).abs() > 1e-12 {
            anchor.pitch_cents = scaled;
            moved = true;
        }
    }
    if moved {
        segment.rebuild_prefix();
    }
    Some(moved)
}

/// Scales every segment's anchor formant deviations by `factor`
/// (clamped to the formant limit). Pitch anchors are untouched and no
/// integral prefix rebuild is needed (formant does not feed it).
/// Returns the number of segments whose anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_scale_formant_deviations(
    store: *mut HirariRegionVariAudioStore,
    factor: f64,
) -> usize {
    if store.is_null() || !factor.is_finite() {
        return 0;
    }
    let limit = crate::dsp_limits::MAX_FORMANT_CENTS;
    let mut changed = 0;
    for segment in &mut (*store).segments {
        let mut moved = false;
        for anchor in &mut segment.anchors {
            if !anchor.formant_cents.is_finite() {
                continue;
            }
            let scaled = (anchor.formant_cents * factor).clamp(-limit, limit);
            if (scaled - anchor.formant_cents).abs() > 1e-12 {
                anchor.formant_cents = scaled;
                moved = true;
            }
        }
        if moved {
            changed += 1;
        }
    }
    changed
}

/// Scales one segment's anchor formant deviations by `factor`
/// (clamped to the formant-offset limit), so its curve depth can be
/// reduced or exaggerated. Pitch anchors are untouched. Returns
/// `None` when no segment starts at `segment_start`, otherwise
/// whether its anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_scale_segment_formant_deviations(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    factor: f64,
) -> Option<bool> {
    if store.is_null() || !segment_start.is_finite() || !factor.is_finite() {
        return None;
    }
    let segment = (*store)
        .segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)?;
    let limit = crate::dsp_limits::MAX_FORMANT_CENTS;
    let mut moved = false;
    for anchor in &mut segment.anchors {
        if !anchor.formant_cents.is_finite() {
            continue;
        }
        let scaled = (anchor.formant_cents * factor).clamp(-limit, limit);
        if (scaled - anchor.formant_cents).abs() > 1e-12 {
            anchor.formant_cents = scaled;
            moved = true;
        }
    }
    Some(moved)
}

/// Sets the named segment's pitch offset so its base pitch
/// (detected + offset) lands exactly on `target_pitch_cents`.
/// Refuses when the segment is unknown or the required offset would
/// exceed the pitch-offset limit, leaving the segment untouched.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_set_segment_pitch_target(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    target_pitch_cents: f64,
) -> bool {
    if store.is_null() || !segment_start.is_finite() || !target_pitch_cents.is_finite() {
        return false;
    }
    let segments = &mut (*store).segments;
    let Some(segment) = segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
    else {
        return false;
    };
    let new_offset = target_pitch_cents - segment.value.detected_pitch_cents;
    if !new_offset.is_finite() || new_offset.abs() > crate::dsp_limits::MAX_PITCH_CENTS {
        return false;
    }
    segment.value.pitch_offset_cents = new_offset;
    segment.rebuild_prefix();
    true
}

/// Sets the named segment's formant offset to exactly
/// `target_cents`, refusing out-of-limit targets without changes.
/// Anchor deviations are relative and ride along.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_set_segment_formant_target(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    target_cents: f64,
) -> bool {
    if store.is_null() || !segment_start.is_finite() || !target_cents.is_finite() {
        return false;
    }
    if target_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS {
        return false;
    }
    let segments = &mut (*store).segments;
    let Some(segment) = segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
    else {
        return false;
    };
    segment.value.formant_offset_cents = target_cents;
    true
}

/// Removes the anchor at `position_seconds` from the segment starting
/// at `segment_start`, rebuilding the segment's integral prefix.
/// Returns false when the segment or anchor is not found.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_remove_anchor(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    position_seconds: f64,
) -> bool {
    if store.is_null() || !segment_start.is_finite() || !position_seconds.is_finite() {
        return false;
    }
    let segments = &mut (*store).segments;
    let Some(segment) = segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
    else {
        return false;
    };
    let Some(index) = segment
        .anchors
        .iter()
        .position(|anchor| (anchor.position_seconds - position_seconds).abs() < 1e-9)
    else {
        return false;
    };
    segment.anchors.remove(index);
    segment.rebuild_prefix();
    true
}

/// Snaps every anchor's effective pitch (detected + offset + anchor
/// deviation) to the nearest scale tone by adjusting only the anchor
/// deviation, so curve peaks land on the scale even when the segment
/// base already does. Returns the number of segments whose anchors
/// moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
fn quantize_anchors_in_segment(segment: &mut Segment, root_note: i32, scale_mask: u16) -> bool {
    let limit = crate::dsp_limits::MAX_PITCH_CENTS;
    let value = segment.value;
    if !value.valid() {
        return false;
    }
    let base = value.detected_pitch_cents + value.pitch_offset_cents;
    if !base.is_finite() {
        return false;
    }
    let mut moved = false;
    for anchor in &mut segment.anchors {
        if !anchor.pitch_cents.is_finite() {
            continue;
        }
        let effective = base + anchor.pitch_cents;
        let Some(target) = nearest_scale_tone_cents(effective, root_note, scale_mask) else {
            continue;
        };
        let delta = target - effective;
        if delta.abs() < 1e-9 {
            continue;
        }
        let adjusted = (anchor.pitch_cents + delta).clamp(-limit, limit);
        if (adjusted - anchor.pitch_cents).abs() > 1e-12 {
            anchor.pitch_cents = adjusted;
            moved = true;
        }
    }
    if moved {
        segment.rebuild_prefix();
    }
    moved
}

pub(crate) unsafe fn vari_store_quantize_anchor_pitch(
    store: *mut HirariRegionVariAudioStore,
    root_note: i32,
    scale_mask: u16,
) -> usize {
    if store.is_null() {
        return 0;
    }
    let mut changed = 0;
    for segment in &mut (*store).segments {
        if quantize_anchors_in_segment(segment, root_note, scale_mask) {
            changed += 1;
        }
    }
    changed
}

/// Quantizes one segment's anchors (see
/// `vari_store_quantize_anchor_pitch`). Returns `None` when no segment
/// starts at `segment_start`, otherwise whether it moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_quantize_segment_anchors(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    root_note: i32,
    scale_mask: u16,
) -> Option<bool> {
    if store.is_null() || !segment_start.is_finite() {
        return None;
    }
    let segment = (*store)
        .segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)?;
    Some(quantize_anchors_in_segment(segment, root_note, scale_mask))
}

/// Applies planned boundary moves `(segment_start, new_start, new_end)`
/// to the named segments, dropping anchors that fall outside their new
/// bounds and rebuilding integral prefixes. Entries whose segment is
/// missing or whose new bounds are invalid are skipped. Returns the
/// number of segments actually moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_apply_timing_plan(
    store: *mut HirariRegionVariAudioStore,
    plan: &[(f64, f64, f64)],
) -> usize {
    if store.is_null() {
        return 0;
    }
    let segments = &mut (*store).segments;
    let mut changed = 0;
    for &(segment_start, new_start, new_end) in plan {
        if !segment_start.is_finite()
            || !new_start.is_finite()
            || !new_end.is_finite()
            || new_end <= new_start
            || new_start < 0.0
        {
            continue;
        }
        let Some(segment) = segments
            .iter_mut()
            .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
        else {
            continue;
        };
        if (segment.value.start_seconds - new_start).abs() < 1e-12
            && (segment.value.end_seconds - new_end).abs() < 1e-12
        {
            continue;
        }
        segment.value.start_seconds = new_start;
        segment.value.end_seconds = new_end;
        segment.anchors.retain(|anchor| {
            anchor.position_seconds >= new_start && anchor.position_seconds <= new_end
        });
        segment.rebuild_prefix();
        changed += 1;
    }
    changed
}

/// Moves the named segment by `delta_seconds`, shifting its anchors by
/// the same amount so the curve translates rigidly. Refuses moves that
/// would start before zero. Returns false when the segment is missing.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_move_segment(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    delta_seconds: f64,
) -> bool {
    if store.is_null() || !segment_start.is_finite() || !delta_seconds.is_finite() {
        return false;
    }
    let segments = &mut (*store).segments;
    let Some(segment) = segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
    else {
        return false;
    };
    let new_start = segment.value.start_seconds + delta_seconds;
    if !new_start.is_finite() || new_start < 0.0 {
        return false;
    }
    segment.value.start_seconds = new_start;
    segment.value.end_seconds += delta_seconds;
    for anchor in &mut segment.anchors {
        anchor.position_seconds += delta_seconds;
    }
    segment.rebuild_prefix();
    true
}

/// Applies rigid move plans `(segment_start, new_start, new_end)`:
/// each named segment keeps its duration and its anchors translate
/// by the same delta as its bounds (unlike the timing plan, which
/// drops out-of-bounds anchors). Indices are resolved for every
/// entry before anything mutates, because a segment's start is its
/// identity here — re-resolving by start after an earlier entry
/// moved could hit the wrong segment. Entries naming unknown
/// segments, invalid bounds, a changed duration, or a ~zero delta
/// are skipped. Returns the number of segments actually moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_apply_move_plan(
    store: *mut HirariRegionVariAudioStore,
    plan: &[(f64, f64, f64)],
) -> usize {
    if store.is_null() {
        return 0;
    }
    let segments = &mut (*store).segments;
    let mut resolved: Vec<(usize, f64, f64)> = Vec::new();
    for &(segment_start, new_start, new_end) in plan {
        if !segment_start.is_finite()
            || !new_start.is_finite()
            || !new_end.is_finite()
            || new_end <= new_start
            || new_start < 0.0
        {
            continue;
        }
        let Some(index) = segments
            .iter()
            .position(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
        else {
            continue;
        };
        if resolved.iter().any(|(kept, _, _)| *kept == index) {
            continue;
        }
        resolved.push((index, new_start, new_end));
    }
    let mut changed = 0;
    for (index, new_start, new_end) in resolved {
        let segment = &mut segments[index];
        let duration = segment.value.end_seconds - segment.value.start_seconds;
        if ((new_end - new_start) - duration).abs() > 1e-9 {
            continue;
        }
        let delta = new_start - segment.value.start_seconds;
        if delta.abs() < 1e-12 {
            continue;
        }
        segment.value.start_seconds = new_start;
        segment.value.end_seconds = new_end;
        for anchor in &mut segment.anchors {
            anchor.position_seconds += delta;
        }
        segment.rebuild_prefix();
        changed += 1;
    }
    changed
}

/// Applies selected warp plans `(segment_start, new_start, new_end)`:
/// each named segment's bounds move and its anchors rescale
/// affinely (values unchanged, anchors never dropped). Acceptance
/// is over the FINAL layout: every segment's proposed final range
/// (its spec's range when selected, its current range otherwise) is
/// computed before anything mutates, and a spec whose proposed
/// range would overlap any other segment's final range is skipped —
/// so moves into vacated spots and swaps succeed regardless of spec
/// order, while mutually overlapping proposals all skip. Indices
/// are resolved before mutation (a segment's start is its identity;
/// warping changes the key). Unknown segments, invalid or ~no-op
/// bounds, and invalid current segments are skipped. Returns the
/// number of segments actually warped.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_warp_selected(
    store: *mut HirariRegionVariAudioStore,
    specs: &[(f64, f64, f64)],
) -> usize {
    if store.is_null() {
        return 0;
    }
    let segments = &mut (*store).segments;
    // Final ranges start from current bounds; selected segments
    // contribute their proposed ranges.
    let mut finals: Vec<(f64, f64)> = segments
        .iter()
        .map(|segment| (segment.value.start_seconds, segment.value.end_seconds))
        .collect();
    let mut resolved: Vec<(usize, f64, f64)> = Vec::new();
    for &(segment_start, new_start, new_end) in specs {
        if !segment_start.is_finite()
            || !new_start.is_finite()
            || !new_end.is_finite()
            || new_start < 0.0
            || new_end <= new_start
        {
            continue;
        }
        let Some(index) = segments
            .iter()
            .position(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
        else {
            continue;
        };
        if resolved.iter().any(|(kept, _, _)| *kept == index) {
            continue;
        }
        // A ~no-op warp counts as unselected (final = current).
        if (segments[index].value.start_seconds - new_start).abs() < 1e-12
            && (segments[index].value.end_seconds - new_end).abs() < 1e-12
        {
            continue;
        }
        resolved.push((index, new_start, new_end));
        finals[index] = (new_start, new_end);
    }
    let mut changed = 0;
    for (index, new_start, new_end) in resolved {
        let overlaps = finals
            .iter()
            .enumerate()
            .any(|(other, &(start, end))| other != index && new_start < end && start < new_end);
        if overlaps {
            continue;
        }
        let segment = &mut segments[index];
        if !segment.value.valid() {
            continue;
        }
        let old_start = segment.value.start_seconds;
        let old_end = segment.value.end_seconds;
        let old_span = old_end - old_start;
        let new_span = new_end - new_start;
        let scale = new_span / old_span;
        if !scale.is_finite() || scale <= 0.0 {
            continue;
        }
        for anchor in &mut segment.anchors {
            anchor.position_seconds = new_start + (anchor.position_seconds - old_start) * scale;
        }
        segment.value.start_seconds = new_start;
        segment.value.end_seconds = new_end;
        segment.rebuild_prefix();
        changed += 1;
    }
    if changed > 0 {
        (*store).rebuild_ordered();
        (*store).rebuild_derived();
    }
    changed
}

/// Applies planned anchor position moves `(old_position, new_position)`
/// to the segment starting at `segment_start`, then renormalizes the
/// segment's anchors (sort/dedup/drop out-of-bounds) and rebuilds its
/// integral prefix. Moves landing outside the segment bounds or naming
/// unknown anchors are skipped. Returns the number of anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_snap_anchor_positions(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    moves: &[(f64, f64)],
) -> usize {
    if store.is_null() || !segment_start.is_finite() {
        return 0;
    }
    let segments = &mut (*store).segments;
    let Some(segment) = segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
    else {
        return 0;
    };
    let mut moved = 0;
    for &(old_position, new_position) in moves {
        if !old_position.is_finite() || !new_position.is_finite() {
            continue;
        }
        if new_position < segment.value.start_seconds || new_position > segment.value.end_seconds {
            continue;
        }
        if let Some(anchor) = segment
            .anchors
            .iter_mut()
            .find(|anchor| (anchor.position_seconds - old_position).abs() < 1e-9)
        {
            if (anchor.position_seconds - new_position).abs() > 1e-12 {
                anchor.position_seconds = new_position;
                moved += 1;
            }
        }
    }
    if moved > 0 {
        segment.normalize();
        segment.rebuild_prefix();
    }
    moved
}

/// Duplicates the segment starting at `segment_start` to `new_start`
/// (duration and curve preserved, anchors shifted by the same delta).
/// Refuses when the copy would overlap any existing segment (including
/// the source itself at delta 0).
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_duplicate_segment(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    new_start: f64,
) -> bool {
    if store.is_null() || !segment_start.is_finite() || !new_start.is_finite() || new_start < 0.0 {
        return false;
    }
    let segments = &mut (*store).segments;
    let Some(index) = segments
        .iter()
        .position(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
    else {
        return false;
    };
    let source = &segments[index];
    let delta = new_start - source.value.start_seconds;
    let new_end = source.value.end_seconds + delta;
    if segments.iter().any(|segment| {
        new_start < segment.value.end_seconds && segment.value.start_seconds < new_end
    }) {
        return false;
    }
    let mut copy = source.clone();
    copy.value.start_seconds = new_start;
    copy.value.end_seconds = new_end;
    for anchor in &mut copy.anchors {
        anchor.position_seconds += delta;
    }
    copy.rebuild_prefix();
    let insert_at = segments
        .iter()
        .position(|segment| segment.value.start_seconds > new_start)
        .unwrap_or(segments.len());
    segments.insert(insert_at, copy);
    true
}

/// Shifts one segment's formant offset by `delta_cents`, clamped to
/// the formant limit. Returns `None` when no segment starts at
/// `segment_start`, otherwise whether the offset moved. Anchor
/// deviations are relative and ride along.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_shift_segment_formant(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    delta_cents: f64,
) -> Option<bool> {
    if store.is_null() || !segment_start.is_finite() || !delta_cents.is_finite() {
        return None;
    }
    let segment = (*store)
        .segments
        .iter_mut()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)?;
    let current = segment.value.formant_offset_cents;
    if !current.is_finite() {
        return Some(false);
    }
    let limit = crate::dsp_limits::MAX_FORMANT_CENTS;
    let shifted = (current + delta_cents).clamp(-limit, limit);
    if (shifted - current).abs() <= 1e-12 {
        return Some(false);
    }
    segment.value.formant_offset_cents = shifted;
    Some(true)
}
