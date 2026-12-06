// ============================================================
// Hirari VariAudio note-segment ownership: Rust holds the full
// authoritative table for a Region. C++ `Region::audioNoteSegments`
// is gone; Region keeps only an opaque store pointer plus the
// immutable rendered snapshot (see `region_processing.rs` and
// `core/engine/track_part_*.inc` for the FFI users).
//
// Every behavior below is a 1:1 port of the C++ it replaces
// (`core/editing/audio_note_segment.hpp` and the `Track`
// mutators): validation, clamp bounds, overlap/dedup rules, anchor
// window surgery, sort order, and derived projection rebuilds all
// match the old paths exactly so callers and serialization observe
// no semantic change.
//
// Realtime contract: the audio thread never touches the store.
// `HirariVariAudioFrozen` is an immutable snapshot built on the
// control thread and retained via a shared handle. Its curve views
// point into the snapshot's own backing arrays and are stable for
// its lifetime. No allocation, no lock on the audio thread.
// ============================================================

use crate::audio_note_curve::{
    hirari_audio_note_curve_build_integral_prefix, hirari_audio_note_curve_normalize_anchors,
    hirari_audio_note_curve_upsert_anchor, hirari_audio_note_curve_warp_anchors,
    hirari_audio_note_rebuild_phase_prefixes, hirari_audio_note_upsert_segment_slot,
    HirariAudioNoteAnchor, HirariAudioNoteCurveView, HirariAudioNoteSegmentRange,
};

use std::slice;

// ============================================================
// Characterized C++ behavior (all confirmed by code inspection).
// Any fix must first prove it reproduces these exact rules.
// ============================================================
//
// insert (Track::upsertAudioNoteSegment):
//   - reject if !segment.valid() or analysis gate running.
//   - slot search: -2 defer overlap to analysis bridge ->
//     `hirari_audio_note_curve_finalize_analysis_job` in
//     Region; analysis bridge upserts it.
//   - slot = HirariAudioNoteUpsertSegmentSlot::Begin or PushBack:
//     Append to the end, then sort by startSeconds.
//   - slot = HirariAudioNoteUpsertSegmentSlot::Update:
//     overwrite segment index = slot.
//   - phase prefix rebuild after each change.
//   - publishRegionSnapshot.
//
// set (Track::setAudioNoteSegments):
//   - reject if > 4096 or analysis gate running.
//   - EVERY segment must pass valid(); one bad entry rejects the
//     whole batch (mirrors hirari_audio_note_validate_segments).
//   - after sorting, neighbouring overlap is rejected too.
//   - sort by startSeconds; rebuild phase prefixes.
//
// normalize/load (Track::normalizeRegionAdd):
//   - resize > 4096 truncates, invalid or >4096 anchors removed.
//   - anchors normalize (NaN/gain/clamp handled inside Rust).
//   - pitch central rebuild; sort by startSeconds; phase rebuild.
//
// upsert anchor (Track::upsertAudioNoteAnchor):
//   - reject if NaN/Inf/negative seconds, >4800 pitch,
//     >2400 formant, no matching segment at 1e-9 tolerance.
//   - cap: 4096 anchors unless the exact same position exists.
//   - upsert + phase rebuild.
//
// clear/warp/remove: same validation as C++ (NaN checks, 4096
// caps, -2 handling for overlap, 1e-9 positional match).
//
// pitch-at query (Track::audioNotePitchCents):
//   - find newest anchor-range match, else 0 except when empty.
//
// ranges projection: start/end/detected pitch.
//
// pitch-curve block: delegates to curve scheduler with exact
// zero-order fallback at silence.
//
// Serialize: rejected on null view pointers when counts are
// nonzero; IDs not persisted (C++ `id` is implicit).
//

/// Upper bound on the number of note segments a store may hold.
const STORE_CAP: usize = 4096;
/// Shared with project admission: a saved table past this cap would be
/// truncated on the way back in.
pub(crate) const MAX_NOTE_SEGMENTS: usize = STORE_CAP;

/// Canonical representation of a VariAudio note segment.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariAudioNoteSegment {
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub detected_pitch_cents: f64,
    pub pitch_offset_cents: f64,
    pub formant_offset_cents: f64,
}

impl HirariAudioNoteSegment {
    fn valid(self) -> bool {
        if !self.start_seconds.is_finite()
            || !self.end_seconds.is_finite()
            || self.end_seconds <= self.start_seconds
            || !self.detected_pitch_cents.is_finite()
            || !self.pitch_offset_cents.is_finite()
            || !self.formant_offset_cents.is_finite()
        {
            return false;
        }
        true
    }

    /// Delegates to the single, tested implementation of the C++ slot rule
    /// (`hirari_audio_note_upsert_segment_slot`). Returns the replacement
    /// index, `-1` for "append", or `-2` when the interval conflicts with an
    /// existing segment. Do not reimplement this logic here: the tolerance,
    /// the same-start replacement rule and the overlap rejection all have to
    /// stay identical to the FFI the C++ callers use.
    fn slot(self, ranges: &[HirariAudioNoteSegmentRange]) -> i64 {
        unsafe {
            hirari_audio_note_upsert_segment_slot(
                ranges.as_ptr(),
                ranges.len(),
                self.start_seconds,
                self.end_seconds,
            )
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Segment {
    value: HirariAudioNoteSegment,
    anchors: Vec<HirariAudioNoteAnchor>,
    integral_prefix: Vec<f64>,
    correction_before_seconds: f64,
}

impl Segment {
    fn normalize(&mut self) {
        let count = unsafe {
            hirari_audio_note_curve_normalize_anchors(
                self.anchors.as_mut_ptr(),
                self.anchors.len(),
                self.value.start_seconds,
                self.value.end_seconds,
            )
        };
        if count == usize::MAX {
            return;
        }
        self.anchors.truncate(count);
    }

    fn rebuild_prefix(&mut self) {
        self.integral_prefix.resize(self.anchors.len(), 0.0);
        unsafe {
            hirari_audio_note_curve_build_integral_prefix(
                self.anchors.as_ptr(),
                self.anchors.len(),
                self.value.pitch_offset_cents,
                self.integral_prefix.as_mut_ptr(),
            )
        };
    }
}

/// Rust owns the note segments for one region. C++ only ever holds the opaque
/// store pointer plus a frozen snapshot; it never indexes the table itself.
#[repr(C)]
pub struct HirariRegionVariAudioStore {
    segments: Vec<Segment>,
}

/// What the edit bridge needs to compute a curve anchor without exposing the
/// table's internals: the segment bounds, its offsets and a copy of its anchors.
pub(crate) struct VariSegmentView {
    pub start: f64,
    pub end: f64,
    pub detected_pitch: f64,
    pub pitch_offset: f64,
    pub formant_offset: f64,
    pub anchors: Vec<HirariAudioNoteAnchor>,
}

/// Clones a table into a fresh handle. The caller owns the result and releases
/// it with `hirari_region_vari_audio_store_clear`.
pub(crate) unsafe fn vari_store_clone(
    store: *mut HirariRegionVariAudioStore,
) -> *mut HirariRegionVariAudioStore {
    if store.is_null() {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(HirariRegionVariAudioStore {
        segments: (*store).segments.clone(),
    }))
}

pub(crate) unsafe fn vari_store_restore(
    destination: *mut HirariRegionVariAudioStore,
    snapshot: *mut HirariRegionVariAudioStore,
) -> bool {
    if destination.is_null() || snapshot.is_null() {
        return false;
    }
    (*destination).segments = (*snapshot).segments.clone();
    true
}

pub(crate) unsafe fn vari_store_release(store: *mut HirariRegionVariAudioStore) {
    if !store.is_null() {
        let _ = Box::from_raw(store);
    }
}

/// Snaps every segment's base pitch (detected + pitch offset) to the
/// nearest tone of the given scale, adjusting only the segment offset so
/// anchor deviations ride along unchanged. Ties resolve upward, matching
/// `TonalOrchestrator::quantize_note`. Segments whose corrected offset
/// would exceed the pitch-offset limit are left untouched. Returns the
/// number of segments whose offset changed.
///
/// # Safety
/// `store` must be null or a valid store pointer.
/// Nearest scale tone (in cents) to `effective_cents`; ties resolve
/// upward, matching `TonalOrchestrator::quantize_note`.
fn nearest_scale_tone_cents(effective_cents: f64, root_note: i32, scale_mask: u16) -> Option<f64> {
    let root = root_note.rem_euclid(12);
    let mut best: Option<(f64, f64)> = None;
    for semitone in 0..=127i32 {
        let relative = (semitone - root).rem_euclid(12) as u32;
        if scale_mask & (1u16 << relative) == 0 {
            continue;
        }
        let target = f64::from(semitone) * 100.0;
        let distance = (target - effective_cents).abs();
        match best {
            None => best = Some((distance, target)),
            Some((best_distance, best_target))
                if distance < best_distance
                    || (distance == best_distance && target > best_target) =>
            {
                best = Some((distance, target));
            }
            _ => {}
        }
    }
    best.map(|(_, target)| target)
}

fn quantize_pitch_in_segment(segment: &mut Segment, root_note: i32, scale_mask: u16) -> bool {
    let value = segment.value;
    if !value.valid() {
        return false;
    }
    let effective = value.detected_pitch_cents + value.pitch_offset_cents;
    if !effective.is_finite() {
        return false;
    }
    let Some(target) = nearest_scale_tone_cents(effective, root_note, scale_mask) else {
        return false;
    };
    if (target - effective).abs() < 1e-9 {
        return false;
    }
    let new_offset = value.pitch_offset_cents + (target - effective);
    if !new_offset.is_finite() || new_offset.abs() > crate::dsp_limits::MAX_PITCH_CENTS {
        return false;
    }
    segment.value.pitch_offset_cents = new_offset;
    segment.rebuild_prefix();
    true
}

pub(crate) unsafe fn vari_store_quantize_pitch(
    store: *mut HirariRegionVariAudioStore,
    root_note: i32,
    scale_mask: u16,
) -> usize {
    if store.is_null() {
        return 0;
    }
    let mut changed = 0;
    for segment in &mut (*store).segments {
        if quantize_pitch_in_segment(segment, root_note, scale_mask) {
            changed += 1;
        }
    }
    changed
}

/// Quantizes one segment's base pitch (detected + offset) to the
/// nearest scale tone by adjusting only its pitch offset; anchor
/// deviations ride along. Returns `None` when no segment starts at
/// `segment_start`, otherwise whether it moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_quantize_segment_pitch(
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
    Some(quantize_pitch_in_segment(segment, root_note, scale_mask))
}

/// Splits the segment starting at `segment_start` into two segments at
/// `at_seconds`, keeping detected pitch and offsets on both halves and
/// partitioning anchors at the cut (an anchor exactly on the cut belongs
/// to both halves, preserving curve continuity). Returns false when no
/// segment starts there or the cut is not strictly inside it.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_split_segment(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
    at_seconds: f64,
) -> bool {
    if store.is_null() || !segment_start.is_finite() || !at_seconds.is_finite() {
        return false;
    }
    let segments = &mut (*store).segments;
    let Some(index) = segments
        .iter()
        .position(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
    else {
        return false;
    };
    let segment = &segments[index];
    if at_seconds <= segment.value.start_seconds || at_seconds >= segment.value.end_seconds {
        return false;
    }
    let mut left = segment.clone();
    left.value.end_seconds = at_seconds;
    left.anchors
        .retain(|anchor| anchor.position_seconds <= at_seconds);
    left.rebuild_prefix();
    let mut right = segment.clone();
    right.value.start_seconds = at_seconds;
    right
        .anchors
        .retain(|anchor| anchor.position_seconds >= at_seconds);
    right.rebuild_prefix();
    segments[index] = left;
    segments.insert(index + 1, right);
    true
}

/// Joins the segment starting at `segment_start` with the following
/// segment into one. The pair must be contiguous (gap under a
/// microsecond); detected pitch and both offsets become the
/// duration-weighted average of the pair, and anchors merge in time
/// order. Returns false when no such segment, no successor, or a gap
/// exists.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_join_segment(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
) -> bool {
    if store.is_null() || !segment_start.is_finite() {
        return false;
    }
    let segments = &mut (*store).segments;
    let Some(index) = segments
        .iter()
        .position(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)
    else {
        return false;
    };
    if index + 1 >= segments.len() {
        return false;
    }
    let (left, right) = (&segments[index], &segments[index + 1]);
    if (right.value.start_seconds - left.value.end_seconds).abs() > 1e-6 {
        return false;
    }
    let weighted = |a: f64, b: f64, dur_a: f64, dur_b: f64| -> f64 {
        (a * dur_a + b * dur_b) / (dur_a + dur_b)
    };
    let dur_left = left.value.end_seconds - left.value.start_seconds;
    let dur_right = right.value.end_seconds - right.value.start_seconds;
    let mut merged = left.clone();
    merged.value.end_seconds = right.value.end_seconds;
    merged.value.detected_pitch_cents = weighted(
        left.value.detected_pitch_cents,
        right.value.detected_pitch_cents,
        dur_left,
        dur_right,
    );
    merged.value.pitch_offset_cents = weighted(
        left.value.pitch_offset_cents,
        right.value.pitch_offset_cents,
        dur_left,
        dur_right,
    );
    merged.value.formant_offset_cents = weighted(
        left.value.formant_offset_cents,
        right.value.formant_offset_cents,
        dur_left,
        dur_right,
    );
    merged.anchors.extend(right.anchors.iter().copied());
    merged
        .anchors
        .sort_by(|a, b| a.position_seconds.total_cmp(&b.position_seconds));
    merged.rebuild_prefix();
    segments[index] = merged;
    segments.remove(index + 1);
    true
}

/// Smooths every segment's anchor pitch deviations with one pass of
/// [1, 2, 1] / 4 binomial filtering over consecutive anchors in
/// position order (endpoints fixed, formant anchors untouched).
/// Segments with fewer than three anchors cannot change. Returns the
/// number of segments whose anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_smooth_pitch_anchors(
    store: *mut HirariRegionVariAudioStore,
) -> usize {
    if store.is_null() {
        return 0;
    }
    let mut changed = 0;
    for segment in &mut (*store).segments {
        if segment.anchors.len() < 3 {
            continue;
        }
        let current: Vec<f64> = segment
            .anchors
            .iter()
            .map(|anchor| anchor.pitch_cents)
            .collect();
        let mut smoothed = current.clone();
        for index in 1..current.len() - 1 {
            smoothed[index] =
                (current[index - 1] + 2.0 * current[index] + current[index + 1]) / 4.0;
        }
        if smoothed
            .iter()
            .zip(&current)
            .any(|(next, previous)| (next - previous).abs() > 1e-12)
        {
            for (anchor, value) in segment.anchors.iter_mut().zip(smoothed) {
                anchor.pitch_cents = value;
            }
            segment.rebuild_prefix();
            changed += 1;
        }
    }
    changed
}

/// Smooths one segment's anchor pitch curve with a [1, 2, 1] / 4
/// binomial pass (endpoints fixed, formant anchors untouched).
/// Segments with fewer than three anchors cannot change. Returns
/// `None` when no segment starts at `segment_start`, otherwise
/// whether its anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_smooth_segment_pitch_anchors(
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
        .map(|anchor| anchor.pitch_cents)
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
        anchor.pitch_cents = value;
    }
    segment.rebuild_prefix();
    Some(true)
}

/// Flattens every segment's pitch curve to its base pitch by zeroing
/// anchor pitch deviations (formant anchors are preserved), so the
/// segment renders at detected + offset throughout. Returns the number
/// of segments whose anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_flatten_pitch_anchors(
    store: *mut HirariRegionVariAudioStore,
) -> usize {
    if store.is_null() {
        return 0;
    }
    let mut changed = 0;
    for segment in &mut (*store).segments {
        if segment
            .anchors
            .iter()
            .any(|anchor| anchor.pitch_cents.abs() > 1e-12)
        {
            for anchor in &mut segment.anchors {
                anchor.pitch_cents = 0.0;
            }
            segment.rebuild_prefix();
            changed += 1;
        }
    }
    changed
}

/// Flattens one segment's pitch curve to its base pitch by zeroing
/// its anchor pitch deviations (formant anchors are preserved), so
/// the segment renders at detected + offset throughout. Returns
/// `None` when no segment starts at `segment_start`, otherwise
/// whether its anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_flatten_segment_pitch_anchors(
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
    if !segment
        .anchors
        .iter()
        .any(|anchor| anchor.pitch_cents.abs() > 1e-12)
    {
        return Some(false);
    }
    for anchor in &mut segment.anchors {
        anchor.pitch_cents = 0.0;
    }
    segment.rebuild_prefix();
    Some(true)
}

/// Shifts every segment's formant offset by `delta_cents`, clamped to
/// the formant limit. Anchor deviations are relative and ride along.
/// Segments already saturated in the shift direction do not count.
/// Returns the number of segments whose formant offset moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_shift_formant(
    store: *mut HirariRegionVariAudioStore,
    delta_cents: f64,
) -> usize {
    if store.is_null() || !delta_cents.is_finite() || delta_cents == 0.0 {
        return 0;
    }
    let limit = crate::dsp_limits::MAX_FORMANT_CENTS;
    let mut changed = 0;
    for segment in &mut (*store).segments {
        let current = segment.value.formant_offset_cents;
        if !current.is_finite() {
            continue;
        }
        let shifted = (current + delta_cents).clamp(-limit, limit);
        if (shifted - current).abs() > 1e-12 {
            segment.value.formant_offset_cents = shifted;
            changed += 1;
        }
    }
    changed
}

/// Shifts every segment's pitch offset by `delta_cents`, clamped to
/// the pitch-offset limit, rebuilding each changed segment's integral
/// prefix. Anchor deviations are relative and ride along. Segments
/// already saturated in the shift direction do not count. Returns the
/// number of segments whose pitch offset moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_shift_pitch(
    store: *mut HirariRegionVariAudioStore,
    delta_cents: f64,
) -> usize {
    if store.is_null() || !delta_cents.is_finite() || delta_cents == 0.0 {
        return 0;
    }
    let limit = crate::dsp_limits::MAX_PITCH_CENTS;
    let mut changed = 0;
    for segment in &mut (*store).segments {
        let current = segment.value.pitch_offset_cents;
        if !current.is_finite() {
            continue;
        }
        let shifted = (current + delta_cents).clamp(-limit, limit);
        if (shifted - current).abs() > 1e-12 {
            segment.value.pitch_offset_cents = shifted;
            segment.rebuild_prefix();
            changed += 1;
        }
    }
    changed
}

/// Flattens every segment's formant curve to its base offset by
/// zeroing anchor formant deviations (pitch anchors are preserved).
/// Returns the number of segments whose anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_flatten_formant_anchors(
    store: *mut HirariRegionVariAudioStore,
) -> usize {
    if store.is_null() {
        return 0;
    }
    let mut changed = 0;
    for segment in &mut (*store).segments {
        if segment
            .anchors
            .iter()
            .any(|anchor| anchor.formant_cents.abs() > 1e-12)
        {
            for anchor in &mut segment.anchors {
                anchor.formant_cents = 0.0;
            }
            changed += 1;
        }
    }
    changed
}

/// Flattens one segment's formant curve to its base offset by
/// zeroing its anchor formant deviations (pitch anchors are
/// preserved). Returns `None` when no segment starts at
/// `segment_start`, otherwise whether its anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_flatten_segment_formant_anchors(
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
    if !segment
        .anchors
        .iter()
        .any(|anchor| anchor.formant_cents.abs() > 1e-12)
    {
        return Some(false);
    }
    for anchor in &mut segment.anchors {
        anchor.formant_cents = 0.0;
    }
    Some(true)
}

/// Smooths every segment's anchor formant deviations with one pass of
/// [1, 2, 1] / 4 binomial filtering over consecutive anchors in
/// position order (endpoints fixed, pitch anchors untouched). Segments
/// with fewer than three anchors cannot change. Returns the number of
/// segments whose anchors moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_smooth_formant_anchors(
    store: *mut HirariRegionVariAudioStore,
) -> usize {
    if store.is_null() {
        return 0;
    }
    let mut changed = 0;
    for segment in &mut (*store).segments {
        if segment.anchors.len() < 3 {
            continue;
        }
        let current: Vec<f64> = segment
            .anchors
            .iter()
            .map(|anchor| anchor.formant_cents)
            .collect();
        let mut smoothed = current.clone();
        for index in 1..current.len() - 1 {
            smoothed[index] =
                (current[index - 1] + 2.0 * current[index] + current[index + 1]) / 4.0;
        }
        if smoothed
            .iter()
            .zip(&current)
            .any(|(next, previous)| (next - previous).abs() > 1e-12)
        {
            for (anchor, value) in segment.anchors.iter_mut().zip(smoothed) {
                anchor.formant_cents = value;
            }
            changed += 1;
        }
    }
    changed
}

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

/// Shifts one segment's pitch offset by `delta_cents`, clamped to the
/// pitch-offset limit, rebuilding its integral prefix. Anchor
/// deviations are relative and ride along. Returns `None` when no
/// segment starts at `segment_start`, otherwise whether it moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_shift_segment_pitch(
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
    let current = segment.value.pitch_offset_cents;
    if !current.is_finite() {
        return Some(false);
    }
    let limit = crate::dsp_limits::MAX_PITCH_CENTS;
    let shifted = (current + delta_cents).clamp(-limit, limit);
    if (shifted - current).abs() <= 1e-12 {
        return Some(false);
    }
    segment.value.pitch_offset_cents = shifted;
    segment.rebuild_prefix();
    Some(true)
}

/// Resets the named segment to its detected pitch/formant: both
/// offsets and every anchor deviation go to zero (anchor positions
/// are kept), rebuilding the integral prefix. Returns `None` when no
/// segment starts at `segment_start`, otherwise whether it moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_reset_segment(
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
    let mut moved = false;
    if segment.value.pitch_offset_cents != 0.0 || segment.value.formant_offset_cents != 0.0 {
        segment.value.pitch_offset_cents = 0.0;
        segment.value.formant_offset_cents = 0.0;
        moved = true;
    }
    for anchor in &mut segment.anchors {
        if anchor.pitch_cents != 0.0 || anchor.formant_cents != 0.0 {
            anchor.pitch_cents = 0.0;
            anchor.formant_cents = 0.0;
            moved = true;
        }
    }
    if moved {
        segment.rebuild_prefix();
    }
    Some(moved)
}

/// Resets every segment in the store to its detected pitch/formant:
/// both offsets and every anchor deviation go to zero (anchor
/// positions are kept), rebuilding each moved segment's integral
/// prefix. Returns the number of segments that moved. Unlike
/// clearing, the segments themselves are kept.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_reset_all_segments(
    store: *mut HirariRegionVariAudioStore,
) -> usize {
    if store.is_null() {
        return 0;
    }
    let mut changed = 0;
    for segment in &mut (*store).segments {
        let mut moved = false;
        if segment.value.pitch_offset_cents != 0.0 || segment.value.formant_offset_cents != 0.0 {
            segment.value.pitch_offset_cents = 0.0;
            segment.value.formant_offset_cents = 0.0;
            moved = true;
        }
        for anchor in &mut segment.anchors {
            if anchor.pitch_cents != 0.0 || anchor.formant_cents != 0.0 {
                anchor.pitch_cents = 0.0;
                anchor.formant_cents = 0.0;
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

/// Resets one segment's pitch side to its detected pitch: the pitch
/// offset and every anchor pitch deviation go to zero (anchor
/// positions and the whole formant side are kept), rebuilding the
/// integral prefix. Returns `None` when no segment starts at
/// `segment_start`, otherwise whether it moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_reset_segment_pitch(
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
    let mut moved = false;
    if segment.value.pitch_offset_cents != 0.0 {
        segment.value.pitch_offset_cents = 0.0;
        moved = true;
    }
    for anchor in &mut segment.anchors {
        if anchor.pitch_cents != 0.0 {
            anchor.pitch_cents = 0.0;
            moved = true;
        }
    }
    if moved {
        segment.rebuild_prefix();
    }
    Some(moved)
}

/// Resets one segment's formant side to its detected formant: the
/// formant offset and every anchor formant deviation go to zero
/// (anchor positions and the whole pitch side are kept). Returns
/// `None` when no segment starts at `segment_start`, otherwise
/// whether it moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_reset_segment_formant(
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
    let mut moved = false;
    if segment.value.formant_offset_cents != 0.0 {
        segment.value.formant_offset_cents = 0.0;
        moved = true;
    }
    for anchor in &mut segment.anchors {
        if anchor.formant_cents != 0.0 {
            anchor.formant_cents = 0.0;
            moved = true;
        }
    }
    Some(moved)
}

/// Resets every segment's pitch side to its detected pitch: pitch
/// offsets and anchor pitch deviations go to zero (formant sides
/// kept), rebuilding each moved segment's integral prefix. Returns
/// the number of segments that moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_reset_all_segments_pitch(
    store: *mut HirariRegionVariAudioStore,
) -> usize {
    if store.is_null() {
        return 0;
    }
    let mut changed = 0;
    for segment in &mut (*store).segments {
        let mut moved = false;
        if segment.value.pitch_offset_cents != 0.0 {
            segment.value.pitch_offset_cents = 0.0;
            moved = true;
        }
        for anchor in &mut segment.anchors {
            if anchor.pitch_cents != 0.0 {
                anchor.pitch_cents = 0.0;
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

/// Resets every segment's formant side to its detected formant:
/// formant offsets and anchor formant deviations go to zero (pitch
/// sides kept). Returns the number of segments that moved.
///
/// # Safety
/// `store` must be null or a valid store pointer.
pub(crate) unsafe fn vari_store_reset_all_segments_formant(
    store: *mut HirariRegionVariAudioStore,
) -> usize {
    if store.is_null() {
        return 0;
    }
    let mut changed = 0;
    for segment in &mut (*store).segments {
        let mut moved = false;
        if segment.value.formant_offset_cents != 0.0 {
            segment.value.formant_offset_cents = 0.0;
            moved = true;
        }
        for anchor in &mut segment.anchors {
            if anchor.formant_cents != 0.0 {
                anchor.formant_cents = 0.0;
                moved = true;
            }
        }
        if moved {
            changed += 1;
        }
    }
    changed
}

pub(crate) unsafe fn vari_store_view(
    store: *mut HirariRegionVariAudioStore,
    segment_start: f64,
) -> Option<VariSegmentView> {
    if store.is_null() {
        return None;
    }
    let segment = (*store)
        .segments
        .iter()
        .find(|segment| (segment.value.start_seconds - segment_start).abs() < 1e-9)?;
    Some(VariSegmentView {
        start: segment.value.start_seconds,
        end: segment.value.end_seconds,
        detected_pitch: segment.value.detected_pitch_cents,
        pitch_offset: segment.value.pitch_offset_cents,
        formant_offset: segment.value.formant_offset_cents,
        anchors: segment.anchors.clone(),
    })
}

/// Immutable rendered snapshot prepared on the control thread and read
/// on the audio thread. Curve views point into the snapshot's own
/// backing arrays and are stable for its lifetime.
#[repr(C)]
pub struct HirariVariAudioFrozen {
    anchors: Vec<HirariAudioNoteAnchor>,
    integral_prefix: Vec<f64>,
    curves: Vec<HirariAudioNoteCurveView>,
    ranges: Vec<HirariAudioNoteSegmentRange>,
}
impl HirariVariAudioFrozen {
    /// Segments of the immutable projection, for control-side readers such as
    /// the project-layout serializer.
    pub(crate) fn segment_views(
        &self,
    ) -> impl Iterator<Item = (&HirariAudioNoteCurveView, &HirariAudioNoteSegmentRange)> {
        self.curves.iter().zip(self.ranges.iter())
    }

    /// Build the frozen snapshot: flatten anchors/prefix per segment,
    /// resolve curve view pointers into the frozen backing arrays.
    fn build(store: &HirariRegionVariAudioStore) -> Self {
        // Pass 1 fills the backing arrays and records where each segment's
        // slice starts. The views are only resolved in pass 2, once every
        // array has its final length: taking `as_ptr()` while the Vec is still
        // growing hands out pointers that the next `extend_from_slice` can
        // invalidate by reallocating.
        let segment_count = store.segments.len();
        let anchor_total: usize = store.segments.iter().map(|s| s.anchors.len()).sum();
        let prefix_total: usize = store.segments.iter().map(|s| s.integral_prefix.len()).sum();
        let mut frozen = Self {
            anchors: Vec::with_capacity(anchor_total),
            integral_prefix: Vec::with_capacity(prefix_total),
            curves: Vec::with_capacity(segment_count),
            ranges: Vec::with_capacity(segment_count),
        };
        let mut anchor_offsets: Vec<usize> = Vec::with_capacity(segment_count);
        let mut prefix_offsets: Vec<usize> = Vec::with_capacity(segment_count);
        for segment in store.segments.iter() {
            frozen.ranges.push(HirariAudioNoteSegmentRange {
                start_seconds: segment.value.start_seconds,
                end_seconds: segment.value.end_seconds,
                detected_pitch_cents: segment.value.detected_pitch_cents,
            });
            anchor_offsets.push(frozen.anchors.len());
            prefix_offsets.push(frozen.integral_prefix.len());
            frozen.anchors.extend_from_slice(&segment.anchors);
            frozen
                .integral_prefix
                .extend_from_slice(&segment.integral_prefix);
        }
        for (index, segment) in store.segments.iter().enumerate() {
            frozen.curves.push(HirariAudioNoteCurveView {
                anchors: unsafe { frozen.anchors.as_ptr().add(anchor_offsets[index]) },
                anchor_count: segment.anchors.len(),
                integral_prefix: unsafe {
                    frozen.integral_prefix.as_ptr().add(prefix_offsets[index])
                },
                start_seconds: segment.value.start_seconds,
                end_seconds: segment.value.end_seconds,
                pitch_offset_cents: segment.value.pitch_offset_cents,
                correction_before_seconds: segment.correction_before_seconds,
                formant_offset_cents: segment.value.formant_offset_cents,
            });
        }
        frozen
    }
}

impl HirariRegionVariAudioStore {
    fn ranges(&self) -> Vec<HirariAudioNoteSegmentRange> {
        // Projection used by the slot/overlap rules. Kept conservative with the
        // clip: only start/end/detected pitch participate in the edit policy.
        self.segments
            .iter()
            .map(|segment| HirariAudioNoteSegmentRange {
                start_seconds: segment.value.start_seconds,
                end_seconds: segment.value.end_seconds,
                detected_pitch_cents: segment.value.detected_pitch_cents,
            })
            .collect()
    }

    fn rebuild_derived(&mut self) {
        // Integral prefix per segment, then phase prefixes across all.
        for segment in self.segments.iter_mut() {
            segment.rebuild_prefix();
        }
        rebuild_phase_prefixes(self);
    }

    fn rebuild_ordered(&mut self) {
        // `valid()` already rejects non-finite starts, so `partial_cmp` cannot
        // observe NaN here; total_cmp keeps that invariant explicit.
        self.segments.sort_by(|left, right| {
            left.value
                .start_seconds
                .total_cmp(&right.value.start_seconds)
        });
    }

    /// Replaces the table from flattened C input without applying any edit
    /// policy. The store is only touched once the whole batch has been built,
    /// so a rejected batch leaves the previous table intact.
    fn replace_raw(
        &mut self,
        values: &[HirariAudioNoteSegment],
        flat: &[HirariAudioNoteAnchor],
        offsets: &[usize],
        counts: &[usize],
    ) -> bool {
        debug_assert_eq!(values.len(), offsets.len());
        debug_assert_eq!(values.len(), counts.len());
        let mut restored: Vec<Segment> = Vec::with_capacity(values.len());
        for (index, value) in values.iter().enumerate() {
            let offset = offsets[index];
            let count = counts[index];
            if count > 4096 || offset.checked_add(count).is_none_or(|end| end > flat.len()) {
                return false;
            }
            let mut entry = Segment {
                value: *value,
                anchors: Vec::new(),
                integral_prefix: Vec::new(),
                correction_before_seconds: 0.0,
            };
            if count > 0 {
                entry
                    .anchors
                    .extend_from_slice(&flat[offset..offset + count]);
            }
            restored.push(entry);
        }
        self.segments = restored;
        true
    }

    /// Region-add / project-load policy: cap the table, drop malformed
    /// segments, normalize each anchor window, sort, rebuild the phases.
    /// Unlike `set`, nothing is rejected wholesale; bad entries are dropped.
    fn normalize(&mut self) {
        if self.segments.len() > STORE_CAP {
            self.segments.truncate(STORE_CAP);
        }
        self.segments.retain(|segment| segment.value.valid());
        for segment in self.segments.iter_mut() {
            segment.normalize();
            segment.rebuild_prefix();
        }
        self.rebuild_ordered();
        self.rebuild_derived();
    }
}

#[path = "vari_audio_phase_prefixes.rs"]
mod phase_prefixes;
pub(crate) use phase_prefixes::*;
#[path = "vari_audio_split.rs"]
mod split_src;
pub(crate) use split_src::*;

#[cfg(test)]
#[path = "vari_audio_store_tests.rs"]
mod vari_audio_store_tests;
