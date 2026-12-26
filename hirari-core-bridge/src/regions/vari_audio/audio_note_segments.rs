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
