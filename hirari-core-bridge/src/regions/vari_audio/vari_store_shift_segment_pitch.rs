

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

#[path = "../vari_audio_phase_prefixes.rs"]
mod phase_prefixes;
pub(crate) use phase_prefixes::*;
#[path = "../vari_audio_split.rs"]
mod split_src;
pub(crate) use split_src::*;

#[cfg(test)]
#[path = "../vari_audio_store_tests.rs"]
mod vari_audio_store_tests;
