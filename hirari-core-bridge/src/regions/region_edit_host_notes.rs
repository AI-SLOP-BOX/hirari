//! Note edits on region note tables (F0/anchors/formants), split out of region_edit_host.rs.
use super::*;

pub(in crate::region_edit_host) struct NoteEditContext {
    inner: *mut c_void,
    mutate: HirariRegionNoteEditFn,
    before: *mut HirariRegionVariAudioStore,
    after: *mut HirariRegionVariAudioStore,
}

unsafe extern "C" fn note_edit_trampoline(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &mut *(context as *mut NoteEditContext);
    if store.is_null() {
        return false;
    }
    context.before = vari_store_clone(store);
    if !(context.mutate)(context.inner, store) {
        return false;
    }
    context.after = vari_store_clone(store);
    true
}

pub(in crate::region_edit_host) fn note_store_payload(
    track_id: u32,
    region_id: u32,
    snapshot: *mut HirariRegionVariAudioStore,
) -> HirariRegionEditPayload {
    HirariRegionEditPayload {
        track_id,
        region_id,
        op: HIRARI_REGION_EDIT_NOTE_STORE,
        blob: snapshot as *const u8,
        ..Default::default()
    }
}

pub(in crate::region_edit_host) fn note_action_name(
    prefix: &str,
    track_id: u32,
    region_id: u32,
) -> Vec<u8> {
    let mut name = format!("{prefix} {track_id}:{region_id}").into_bytes();
    name.push(0);
    name
}

/// Runs `mutate` under the host's region lock, then records the before/after
/// tables as one undo entry. The host takes ownership of both snapshots.
pub(in crate::region_edit_host) fn note_edit_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    name: &[u8],
    inner: *mut c_void,
    mutate: HirariRegionNoteEditFn,
    coalesce: bool,
) -> bool {
    let (Some(note_edit), Some(find)) = (ops.note_edit, ops.find_region) else {
        return false;
    };
    let mut state = HirariRegionState::default();
    // A locked clip refuses note edits, exactly as the move/trim/range-edit
    // host paths refuse theirs; every VariAudio mutation flows through this
    // entry. Analysis does not: it commits through the generation-guarded
    // pitch-commit payload, so re-analysis of a locked region still works.
    if !unsafe { find(host, track_id, region_id, &mut state) } || state.locked {
        return false;
    }
    let mut context = NoteEditContext {
        inner,
        mutate,
        before: std::ptr::null_mut(),
        after: std::ptr::null_mut(),
    };
    let applied = unsafe {
        note_edit(
            host,
            track_id,
            region_id,
            &mut context as *mut NoteEditContext as *mut c_void,
            note_edit_trampoline,
        )
    };
    if !applied || !can_record(ops) {
        unsafe {
            vari_store_release(context.before);
            vari_store_release(context.after);
        }
        return applied;
    }
    let undo = note_store_payload(track_id, region_id, context.before);
    let redo = note_store_payload(track_id, region_id, context.after);
    record(ops, host, name, &[undo], &[redo], coalesce);
    true
}

#[repr(C)]
pub(in crate::region_edit_host) struct AnchorContext {
    segment_start: f64,
    position: f64,
    pitch_cents: f64,
    formant_cents: f64,
}

unsafe extern "C" fn mutate_anchor(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const AnchorContext);
    hirari_region_vari_audio_store_upsert_anchor(
        store,
        context.segment_start,
        context.position,
        context.pitch_cents,
        context.formant_cents,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct ComponentContext {
    segment_start: f64,
    position: f64,
    cents: f64,
    formant: bool,
}

unsafe extern "C" fn mutate_component_anchor(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const ComponentContext);
    let Some(view) = vari_store_view(store, context.segment_start) else {
        return false;
    };
    if context.position < view.start || context.position > view.end {
        return false;
    }
    let mut anchor = HirariAudioNoteAnchor::default();
    if !hirari_audio_note_curve_component_anchor(
        view.anchors.as_ptr(),
        view.anchors.len(),
        view.start,
        view.end,
        context.position,
        context.cents,
        if context.formant { 1 } else { 0 },
        view.pitch_offset,
        view.formant_offset,
        &mut anchor,
    ) {
        return false;
    }
    hirari_region_vari_audio_store_upsert_anchor(
        store,
        context.segment_start,
        anchor.position_seconds,
        anchor.pitch_cents,
        anchor.formant_cents,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct RemoveContext {
    segment_start: f64,
}

unsafe extern "C" fn mutate_remove(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const RemoveContext);
    hirari_region_vari_audio_store_remove(store, context.segment_start)
}

unsafe extern "C" fn mutate_clear(
    _context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    hirari_region_vari_audio_store_clear_segments(store)
}

#[repr(C)]
pub(in crate::region_edit_host) struct WarpContext {
    segment_start: f64,
    new_start: f64,
    new_end: f64,
}

unsafe extern "C" fn mutate_warp(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const WarpContext);
    hirari_region_vari_audio_store_warp(
        store,
        context.segment_start,
        context.new_start,
        context.new_end,
    )
}

pub(in crate::region_edit_host) fn note_anchor_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    position: f64,
    pitch_cents: f64,
    formant_cents: f64,
) -> bool {
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !position.is_finite()
        || position < 0.0
        || !pitch_cents.is_finite()
        || pitch_cents.abs() > 4800.0
        || !formant_cents.is_finite()
        || formant_cents.abs() > 2400.0
    {
        return false;
    }
    let name = note_action_name("Edit Audio Pitch Curve", track_id, region_id);
    let mut context = AnchorContext {
        segment_start,
        position,
        pitch_cents,
        formant_cents,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut AnchorContext as *mut c_void,
        mutate_anchor,
        true,
    )
}

pub(in crate::region_edit_host) fn note_pitch_anchor_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    position: f64,
    pitch_cents: f64,
) -> bool {
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !position.is_finite()
        || position < 0.0
        || !pitch_cents.is_finite()
        || pitch_cents.abs() > 4800.0
    {
        return false;
    }
    let name = note_action_name("Edit Audio Pitch Curve", track_id, region_id);
    let mut context = ComponentContext {
        segment_start,
        position,
        cents: pitch_cents,
        formant: false,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ComponentContext as *mut c_void,
        mutate_component_anchor,
        true,
    )
}

pub(in crate::region_edit_host) fn note_formant_anchor_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    position: f64,
    formant_cents: f64,
) -> bool {
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !position.is_finite()
        || position < 0.0
        || !formant_cents.is_finite()
        || formant_cents.abs() > 2400.0
    {
        return false;
    }
    let name = note_action_name("Edit Audio Formant Curve", track_id, region_id);
    let mut context = ComponentContext {
        segment_start,
        position,
        cents: formant_cents,
        formant: true,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ComponentContext as *mut c_void,
        mutate_component_anchor,
        true,
    )
}

pub(in crate::region_edit_host) fn note_remove_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> bool {
    if !segment_start.is_finite() || segment_start < 0.0 {
        return false;
    }
    let mut context = RemoveContext { segment_start };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        b"Remove Audio Pitch Segment\0",
        &mut context as *mut RemoveContext as *mut c_void,
        mutate_remove,
        false,
    )
}

pub(in crate::region_edit_host) fn note_clear_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> bool {
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        b"Clear Audio Pitch Segments\0",
        std::ptr::null_mut(),
        mutate_clear,
        false,
    )
}

pub(in crate::region_edit_host) fn note_warp_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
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
    let mut context = WarpContext {
        segment_start,
        new_start,
        new_end,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        b"Warp Audio Pitch Segment\0",
        &mut context as *mut WarpContext as *mut c_void,
        mutate_warp,
        false,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct WarpSelectedContext {
    specs: Vec<(f64, f64, f64)>,
    changed: usize,
}

unsafe extern "C" fn mutate_warp_selected(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut WarpSelectedContext);
    context.changed = crate::vari_audio::vari_store_warp_selected(store, &context.specs);
    true
}

pub(in crate::region_edit_host) fn note_warp_selected_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    specs: &[(f64, f64, f64)],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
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
    // Dedupe by original start within the store lookup tolerance so
    // a repeated start cannot be warped (or counted) twice.
    let mut deduped: Vec<(f64, f64, f64)> = Vec::new();
    for &spec in specs {
        if !deduped.iter().any(|kept| (kept.0 - spec.0).abs() < 1e-9) {
            deduped.push(spec);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Warp Audio Pitch Segments", track_id, region_id);
    let mut context = WarpSelectedContext {
        specs: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut WarpSelectedContext as *mut c_void,
        mutate_warp_selected,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct QuantizeContext {
    root_note: i32,
    scale_mask: u16,
    changed: usize,
}

unsafe extern "C" fn mutate_quantize(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut QuantizeContext);
    context.changed =
        crate::vari_audio::vari_store_quantize_pitch(store, context.root_note, context.scale_mask);
    true
}

pub(in crate::region_edit_host) fn note_quantize_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    root_note: i32,
    scale_mask: u16,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || scale_mask == 0 {
        return None;
    }
    let name = note_action_name("Quantize Audio Pitch", track_id, region_id);
    let mut context = QuantizeContext {
        root_note,
        scale_mask,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut QuantizeContext as *mut c_void,
        mutate_quantize,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct SplitContext {
    segment_start: f64,
    at_seconds: f64,
}

unsafe extern "C" fn mutate_split(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const SplitContext);
    crate::vari_audio::vari_store_split_segment(store, context.segment_start, context.at_seconds)
}

pub(in crate::region_edit_host) fn note_split_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    at_seconds: f64,
) -> bool {
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !at_seconds.is_finite()
        || at_seconds <= segment_start
    {
        return false;
    }
    let name = note_action_name("Split Audio Pitch Segment", track_id, region_id);
    let mut context = SplitContext {
        segment_start,
        at_seconds,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SplitContext as *mut c_void,
        mutate_split,
        false,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct SplitSelectedContext {
    specs: Vec<(f64, f64)>,
    changed: usize,
}

unsafe extern "C" fn mutate_split_selected(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SplitSelectedContext);
    let mut changed = 0;
    for &(segment_start, at_seconds) in &context.specs {
        // Skip-unknown/refused: the store returns false for unknown
        // starts and cuts not strictly inside the segment; neither
        // fails the batch nor counts. Left halves keep their start,
        // so later specs still resolve by original start.
        if crate::vari_audio::vari_store_split_segment(store, segment_start, at_seconds) {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_split_selected_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    specs: &[(f64, f64)],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if specs
        .iter()
        .any(|&(orig, at)| !orig.is_finite() || orig < 0.0 || !at.is_finite())
    {
        return None;
    }
    // Dedupe specs by original start within the store lookup
    // tolerance so a repeated start cannot be applied twice.
    let mut deduped: Vec<(f64, f64)> = Vec::new();
    for &spec in specs {
        if !deduped.iter().any(|kept| (kept.0 - spec.0).abs() < 1e-9) {
            deduped.push(spec);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Split Audio Pitch Segments", track_id, region_id);
    let mut context = SplitSelectedContext {
        specs: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SplitSelectedContext as *mut c_void,
        mutate_split_selected,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct JoinContext {
    segment_start: f64,
}

unsafe extern "C" fn mutate_join(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const JoinContext);
    crate::vari_audio::vari_store_join_segment(store, context.segment_start)
}

pub(in crate::region_edit_host) fn note_join_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> bool {
    if !segment_start.is_finite() || segment_start < 0.0 {
        return false;
    }
    let name = note_action_name("Join Audio Pitch Segments", track_id, region_id);
    let mut context = JoinContext { segment_start };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut JoinContext as *mut c_void,
        mutate_join,
        false,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct JoinSelectedContext {
    segment_starts: Vec<f64>,
    changed: usize,
}

unsafe extern "C" fn mutate_join_selected(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut JoinSelectedContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown/refused: the store returns false for unknown
        // starts, missing successors, and non-contiguous successors;
        // none of those fail the batch or count. Starts arrive
        // descending, so a selected run collapses onto its leftmost
        // segment and earlier (smaller) starts still resolve.
        if crate::vari_audio::vari_store_join_segment(store, segment_start) {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_join_selected_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice, then sort descending so
    // selected contiguous runs collapse leftward in one pass.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    deduped.sort_by(|a, b| b.total_cmp(a));
    let name = note_action_name("Join Audio Pitch Segments", track_id, region_id);
    let mut context = JoinSelectedContext {
        segment_starts: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut JoinSelectedContext as *mut c_void,
        mutate_join_selected,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct SmoothContext {
    changed: usize,
}

unsafe extern "C" fn mutate_smooth(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SmoothContext);
    context.changed = crate::vari_audio::vari_store_smooth_pitch_anchors(store);
    true
}

pub(in crate::region_edit_host) fn note_smooth_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    let name = note_action_name("Smooth Audio Pitch Curve", track_id, region_id);
    let mut context = SmoothContext { changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SmoothContext as *mut c_void,
        mutate_smooth,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct SmoothSegmentPitchContext {
    segment_start: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_smooth_segment_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SmoothSegmentPitchContext);
    match crate::vari_audio::vari_store_smooth_segment_pitch_anchors(store, context.segment_start) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_smooth_segment_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !segment_start.is_finite() || segment_start < 0.0 {
        return None;
    }
    let name = note_action_name("Smooth Audio Pitch Segment", track_id, region_id);
    let mut context = SmoothSegmentPitchContext {
        segment_start,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SmoothSegmentPitchContext as *mut c_void,
        mutate_smooth_segment_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct SmoothSelectedPitchContext {
    segment_starts: Vec<f64>,
    changed: usize,
}

unsafe extern "C" fn mutate_smooth_selected_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SmoothSelectedPitchContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and segments that
        // cannot change (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_smooth_segment_pitch_anchors(store, segment_start)
            == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_smooth_selected_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Smooth Audio Pitch Segments", track_id, region_id);
    let mut context = SmoothSelectedPitchContext {
        segment_starts: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SmoothSelectedPitchContext as *mut c_void,
        mutate_smooth_selected_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct SmoothSegmentFormantContext {
    segment_start: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_smooth_segment_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SmoothSegmentFormantContext);
    match crate::vari_audio::vari_store_smooth_segment_formant_anchors(store, context.segment_start)
    {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_smooth_segment_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !segment_start.is_finite() || segment_start < 0.0 {
        return None;
    }
    let name = note_action_name("Smooth Audio Formant Segment", track_id, region_id);
    let mut context = SmoothSegmentFormantContext {
        segment_start,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SmoothSegmentFormantContext as *mut c_void,
        mutate_smooth_segment_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct SmoothSelectedFormantContext {
    segment_starts: Vec<f64>,
    changed: usize,
}

unsafe extern "C" fn mutate_smooth_selected_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SmoothSelectedFormantContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and segments that
        // cannot change (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_smooth_segment_formant_anchors(store, segment_start)
            == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_smooth_selected_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Smooth Audio Formant Segments", track_id, region_id);
    let mut context = SmoothSelectedFormantContext {
        segment_starts: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SmoothSelectedFormantContext as *mut c_void,
        mutate_smooth_selected_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct FlattenSegmentPitchContext {
    segment_start: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_flatten_segment_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut FlattenSegmentPitchContext);
    match crate::vari_audio::vari_store_flatten_segment_pitch_anchors(store, context.segment_start)
    {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_flatten_segment_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !segment_start.is_finite() || segment_start < 0.0 {
        return None;
    }
    let name = note_action_name("Flatten Audio Pitch Segment", track_id, region_id);
    let mut context = FlattenSegmentPitchContext {
        segment_start,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut FlattenSegmentPitchContext as *mut c_void,
        mutate_flatten_segment_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct FlattenSelectedPitchContext {
    segment_starts: Vec<f64>,
    changed: usize,
}

unsafe extern "C" fn mutate_flatten_selected_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut FlattenSelectedPitchContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and already-flat
        // segments (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_flatten_segment_pitch_anchors(store, segment_start)
            == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_flatten_selected_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Flatten Audio Pitch Segments", track_id, region_id);
    let mut context = FlattenSelectedPitchContext {
        segment_starts: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut FlattenSelectedPitchContext as *mut c_void,
        mutate_flatten_selected_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct FlattenContext {
    changed: usize,
}

unsafe extern "C" fn mutate_flatten(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut FlattenContext);
    context.changed = crate::vari_audio::vari_store_flatten_pitch_anchors(store);
    true
}

pub(in crate::region_edit_host) fn note_flatten_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    let name = note_action_name("Flatten Audio Pitch Curve", track_id, region_id);
    let mut context = FlattenContext { changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut FlattenContext as *mut c_void,
        mutate_flatten,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ShiftFormantContext {
    delta_cents: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_shift_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ShiftFormantContext);
    context.changed = crate::vari_audio::vari_store_shift_formant(store, context.delta_cents);
    true
}

pub(in crate::region_edit_host) fn note_shift_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    delta_cents: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !delta_cents.is_finite()
        || delta_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
    {
        return None;
    }
    let name = note_action_name("Shift Audio Formant", track_id, region_id);
    let mut context = ShiftFormantContext {
        delta_cents,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ShiftFormantContext as *mut c_void,
        mutate_shift_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ShiftPitchContext {
    delta_cents: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_shift_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ShiftPitchContext);
    context.changed = crate::vari_audio::vari_store_shift_pitch(store, context.delta_cents);
    true
}

pub(in crate::region_edit_host) fn note_shift_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    delta_cents: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !delta_cents.is_finite()
        || delta_cents.abs() > crate::dsp_limits::MAX_PITCH_CENTS
    {
        return None;
    }
    let name = note_action_name("Shift Audio Pitch", track_id, region_id);
    let mut context = ShiftPitchContext {
        delta_cents,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ShiftPitchContext as *mut c_void,
        mutate_shift_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct FlattenSegmentFormantContext {
    segment_start: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_flatten_segment_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut FlattenSegmentFormantContext);
    match crate::vari_audio::vari_store_flatten_segment_formant_anchors(
        store,
        context.segment_start,
    ) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_flatten_segment_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !segment_start.is_finite() || segment_start < 0.0 {
        return None;
    }
    let name = note_action_name("Flatten Audio Formant Segment", track_id, region_id);
    let mut context = FlattenSegmentFormantContext {
        segment_start,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut FlattenSegmentFormantContext as *mut c_void,
        mutate_flatten_segment_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct FlattenSelectedFormantContext {
    segment_starts: Vec<f64>,
    changed: usize,
}

unsafe extern "C" fn mutate_flatten_selected_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut FlattenSelectedFormantContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and already-flat
        // segments (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_flatten_segment_formant_anchors(store, segment_start)
            == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_flatten_selected_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Flatten Audio Formant Segments", track_id, region_id);
    let mut context = FlattenSelectedFormantContext {
        segment_starts: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut FlattenSelectedFormantContext as *mut c_void,
        mutate_flatten_selected_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct FlattenFormantContext {
    changed: usize,
}

unsafe extern "C" fn mutate_flatten_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut FlattenFormantContext);
    context.changed = crate::vari_audio::vari_store_flatten_formant_anchors(store);
    true
}

pub(in crate::region_edit_host) fn note_flatten_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    let name = note_action_name("Flatten Audio Formant Curve", track_id, region_id);
    let mut context = FlattenFormantContext { changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut FlattenFormantContext as *mut c_void,
        mutate_flatten_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct SmoothFormantContext {
    changed: usize,
}

unsafe extern "C" fn mutate_smooth_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SmoothFormantContext);
    context.changed = crate::vari_audio::vari_store_smooth_formant_anchors(store);
    true
}

pub(in crate::region_edit_host) fn note_smooth_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    let name = note_action_name("Smooth Audio Formant Curve", track_id, region_id);
    let mut context = SmoothFormantContext { changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SmoothFormantContext as *mut c_void,
        mutate_smooth_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ScalePitchContext {
    factor: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_scale_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ScalePitchContext);
    context.changed = crate::vari_audio::vari_store_scale_pitch_deviations(store, context.factor);
    true
}

pub(in crate::region_edit_host) fn note_scale_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    factor: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !factor.is_finite() || !(0.0..=4.0).contains(&factor) {
        return None;
    }
    let name = note_action_name("Scale Audio Pitch Curve", track_id, region_id);
    let mut context = ScalePitchContext { factor, changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ScalePitchContext as *mut c_void,
        mutate_scale_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ScaleSegmentPitchContext {
    segment_start: f64,
    factor: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_scale_segment_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ScaleSegmentPitchContext);
    match crate::vari_audio::vari_store_scale_segment_pitch_deviations(
        store,
        context.segment_start,
        context.factor,
    ) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_scale_segment_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    factor: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !segment_start.is_finite()
        || segment_start < 0.0
        || !factor.is_finite()
        || !(0.0..=4.0).contains(&factor)
    {
        return None;
    }
    let name = note_action_name("Scale Audio Pitch Segment", track_id, region_id);
    let mut context = ScaleSegmentPitchContext {
        segment_start,
        factor,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ScaleSegmentPitchContext as *mut c_void,
        mutate_scale_segment_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ScaleSelectedPitchContext {
    segment_starts: Vec<f64>,
    factor: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_scale_selected_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ScaleSelectedPitchContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and unchanged segments
        // (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_scale_segment_pitch_deviations(
            store,
            segment_start,
            context.factor,
        ) == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_scale_selected_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
    factor: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !factor.is_finite() || !(0.0..=4.0).contains(&factor) {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Scale Audio Pitch Segments", track_id, region_id);
    let mut context = ScaleSelectedPitchContext {
        segment_starts: deduped,
        factor,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ScaleSelectedPitchContext as *mut c_void,
        mutate_scale_selected_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ScaleSegmentFormantContext {
    segment_start: f64,
    factor: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_scale_segment_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ScaleSegmentFormantContext);
    match crate::vari_audio::vari_store_scale_segment_formant_deviations(
        store,
        context.segment_start,
        context.factor,
    ) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_scale_segment_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    factor: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !segment_start.is_finite()
        || segment_start < 0.0
        || !factor.is_finite()
        || !(0.0..=4.0).contains(&factor)
    {
        return None;
    }
    let name = note_action_name("Scale Audio Formant Segment", track_id, region_id);
    let mut context = ScaleSegmentFormantContext {
        segment_start,
        factor,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ScaleSegmentFormantContext as *mut c_void,
        mutate_scale_segment_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ScaleSelectedFormantContext {
    segment_starts: Vec<f64>,
    factor: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_scale_selected_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ScaleSelectedFormantContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and unchanged segments
        // (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_scale_segment_formant_deviations(
            store,
            segment_start,
            context.factor,
        ) == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_scale_selected_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
    factor: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !factor.is_finite() || !(0.0..=4.0).contains(&factor) {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Scale Audio Formant Segments", track_id, region_id);
    let mut context = ScaleSelectedFormantContext {
        segment_starts: deduped,
        factor,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ScaleSelectedFormantContext as *mut c_void,
        mutate_scale_selected_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ScaleFormantContext {
    factor: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_scale_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ScaleFormantContext);
    context.changed = crate::vari_audio::vari_store_scale_formant_deviations(store, context.factor);
    true
}

pub(in crate::region_edit_host) fn note_scale_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    factor: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !factor.is_finite() || !(0.0..=4.0).contains(&factor) {
        return None;
    }
    let name = note_action_name("Scale Audio Formant Curve", track_id, region_id);
    let mut context = ScaleFormantContext { factor, changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ScaleFormantContext as *mut c_void,
        mutate_scale_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct TargetPitchContext {
    segment_start: f64,
    target_pitch_cents: f64,
}

unsafe extern "C" fn mutate_target_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const TargetPitchContext);
    crate::vari_audio::vari_store_set_segment_pitch_target(
        store,
        context.segment_start,
        context.target_pitch_cents,
    )
}

pub(in crate::region_edit_host) fn note_target_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    target_pitch: f64,
) -> bool {
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !target_pitch.is_finite()
        || !(0.0..=127.0).contains(&target_pitch)
    {
        return false;
    }
    let name = note_action_name("Set Audio Pitch Segment Pitch", track_id, region_id);
    let mut context = TargetPitchContext {
        segment_start,
        target_pitch_cents: target_pitch * 100.0,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut TargetPitchContext as *mut c_void,
        mutate_target_pitch,
        false,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct SetSelectedPitchTargetContext {
    segment_starts: Vec<f64>,
    target_pitch_cents: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_set_selected_pitch_target(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SetSelectedPitchTargetContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown/refused: the store returns false for unknown
        // starts and for segments whose required offset would
        // exceed the pitch limit; neither fails the batch nor counts.
        if crate::vari_audio::vari_store_set_segment_pitch_target(
            store,
            segment_start,
            context.target_pitch_cents,
        ) {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_set_selected_pitch_target_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
    target_pitch: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !target_pitch.is_finite()
        || !(0.0..=127.0).contains(&target_pitch)
    {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Set Audio Pitch Selected Segments", track_id, region_id);
    let mut context = SetSelectedPitchTargetContext {
        segment_starts: deduped,
        target_pitch_cents: target_pitch * 100.0,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SetSelectedPitchTargetContext as *mut c_void,
        mutate_set_selected_pitch_target,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct TargetFormantContext {
    segment_start: f64,
    target_cents: f64,
}

unsafe extern "C" fn mutate_target_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const TargetFormantContext);
    crate::vari_audio::vari_store_set_segment_formant_target(
        store,
        context.segment_start,
        context.target_cents,
    )
}

pub(in crate::region_edit_host) fn note_target_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    target_cents: f64,
) -> bool {
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !target_cents.is_finite()
        || target_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
    {
        return false;
    }
    let name = note_action_name("Set Audio Formant Segment", track_id, region_id);
    let mut context = TargetFormantContext {
        segment_start,
        target_cents,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut TargetFormantContext as *mut c_void,
        mutate_target_formant,
        false,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct SetSelectedFormantTargetContext {
    segment_starts: Vec<f64>,
    target_cents: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_set_selected_formant_target(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SetSelectedFormantTargetContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (store false) neither fail
        // the batch nor count.
        if crate::vari_audio::vari_store_set_segment_formant_target(
            store,
            segment_start,
            context.target_cents,
        ) {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_set_selected_formant_target_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
    target_cents: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !target_cents.is_finite()
        || target_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
    {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Set Audio Formant Selected Segments", track_id, region_id);
    let mut context = SetSelectedFormantTargetContext {
        segment_starts: deduped,
        target_cents,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SetSelectedFormantTargetContext as *mut c_void,
        mutate_set_selected_formant_target,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct RemoveAnchorContext {
    segment_start: f64,
    position_seconds: f64,
}

unsafe extern "C" fn mutate_remove_anchor(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const RemoveAnchorContext);
    crate::vari_audio::vari_store_remove_anchor(
        store,
        context.segment_start,
        context.position_seconds,
    )
}

pub(in crate::region_edit_host) fn note_remove_anchor_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    position_seconds: f64,
) -> bool {
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !position_seconds.is_finite()
        || position_seconds < segment_start
    {
        return false;
    }
    let name = note_action_name("Remove Audio Pitch Anchor", track_id, region_id);
    let mut context = RemoveAnchorContext {
        segment_start,
        position_seconds,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut RemoveAnchorContext as *mut c_void,
        mutate_remove_anchor,
        false,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct QuantizeAnchorsContext {
    root_note: i32,
    scale_mask: u16,
    changed: usize,
}

unsafe extern "C" fn mutate_quantize_anchors(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut QuantizeAnchorsContext);
    context.changed = crate::vari_audio::vari_store_quantize_anchor_pitch(
        store,
        context.root_note,
        context.scale_mask,
    );
    true
}

pub(in crate::region_edit_host) fn note_quantize_anchors_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    root_note: i32,
    scale_mask: u16,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || scale_mask == 0 {
        return None;
    }
    let name = note_action_name("Quantize Audio Pitch Curve", track_id, region_id);
    let mut context = QuantizeAnchorsContext {
        root_note,
        scale_mask,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut QuantizeAnchorsContext as *mut c_void,
        mutate_quantize_anchors,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct TimingQuantizeContext {
    plan: Vec<(f64, f64, f64)>,
    changed: usize,
}

unsafe extern "C" fn mutate_timing_quantize(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut TimingQuantizeContext);
    context.changed = crate::vari_audio::vari_store_apply_timing_plan(store, &context.plan);
    true
}

pub(in crate::region_edit_host) fn note_timing_quantize_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    plan: Vec<(f64, f64, f64)>,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    let name = note_action_name("Quantize Audio Timing", track_id, region_id);
    let mut context = TimingQuantizeContext { plan, changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut TimingQuantizeContext as *mut c_void,
        mutate_timing_quantize,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct MoveSelectedContext {
    plan: Vec<(f64, f64, f64)>,
    changed: usize,
}

unsafe extern "C" fn mutate_move_selected(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut MoveSelectedContext);
    context.changed = crate::vari_audio::vari_store_apply_move_plan(store, &context.plan);
    true
}

pub(in crate::region_edit_host) fn note_move_selected_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    plan: Vec<(f64, f64, f64)>,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if plan.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Move Audio Pitch Segments", track_id, region_id);
    let mut context = MoveSelectedContext { plan, changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut MoveSelectedContext as *mut c_void,
        mutate_move_selected,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct MoveSegmentContext {
    segment_start: f64,
    delta_seconds: f64,
}

unsafe extern "C" fn mutate_move_segment(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const MoveSegmentContext);
    crate::vari_audio::vari_store_move_segment(store, context.segment_start, context.delta_seconds)
}

pub(in crate::region_edit_host) fn note_move_segment_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    delta_seconds: f64,
) -> bool {
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !delta_seconds.is_finite()
        || delta_seconds == 0.0
    {
        return false;
    }
    let name = note_action_name("Move Audio Pitch Segment", track_id, region_id);
    let mut context = MoveSegmentContext {
        segment_start,
        delta_seconds,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut MoveSegmentContext as *mut c_void,
        mutate_move_segment,
        false,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct SnapAnchorsContext {
    plan: Vec<(f64, f64, f64)>,
    changed: usize,
}

unsafe extern "C" fn mutate_snap_anchors(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SnapAnchorsContext);
    let mut moved = 0;
    for &(segment_start, old_position, new_position) in &context.plan {
        moved += crate::vari_audio::vari_store_snap_anchor_positions(
            store,
            segment_start,
            &[(old_position, new_position)],
        );
    }
    context.changed = moved;
    true
}

pub(in crate::region_edit_host) fn note_snap_anchors_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    plan: Vec<(f64, f64, f64)>,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    let name = note_action_name("Quantize Audio Anchor Timing", track_id, region_id);
    let mut context = SnapAnchorsContext { plan, changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SnapAnchorsContext as *mut c_void,
        mutate_snap_anchors,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct DuplicateSegmentContext {
    segment_start: f64,
    new_start: f64,
}

unsafe extern "C" fn mutate_duplicate_segment(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const DuplicateSegmentContext);
    crate::vari_audio::vari_store_duplicate_segment(store, context.segment_start, context.new_start)
}

pub(in crate::region_edit_host) fn note_duplicate_segment_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    new_start: f64,
) -> bool {
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !new_start.is_finite()
        || new_start < 0.0
    {
        return false;
    }
    let name = note_action_name("Duplicate Audio Pitch Segment", track_id, region_id);
    let mut context = DuplicateSegmentContext {
        segment_start,
        new_start,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut DuplicateSegmentContext as *mut c_void,
        mutate_duplicate_segment,
        false,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct DuplicateSelectedContext {
    specs: Vec<(f64, f64)>,
    changed: usize,
}

unsafe extern "C" fn mutate_duplicate_selected(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut DuplicateSelectedContext);
    let mut changed = 0;
    for &(segment_start, new_start) in &context.specs {
        // Skip-unknown/refused: the store returns false for unknown
        // starts and copies that would overlap any live segment
        // (including earlier-inserted copies); neither fails the
        // batch nor counts. Sources never move and inserted copies
        // keep the store sorted, so later specs still resolve by
        // their original start.
        if crate::vari_audio::vari_store_duplicate_segment(store, segment_start, new_start) {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_duplicate_selected_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    specs: &[(f64, f64)],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if specs.iter().any(|&(orig, new_start)| {
        !orig.is_finite() || orig < 0.0 || !new_start.is_finite() || new_start < 0.0
    }) {
        return None;
    }
    // Dedupe by original start within the store lookup tolerance so
    // a repeated source cannot be duplicated twice (first spec wins).
    let mut deduped: Vec<(f64, f64)> = Vec::new();
    for &spec in specs {
        if !deduped.iter().any(|kept| (kept.0 - spec.0).abs() < 1e-9) {
            deduped.push(spec);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Duplicate Audio Pitch Segments", track_id, region_id);
    let mut context = DuplicateSelectedContext {
        specs: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut DuplicateSelectedContext as *mut c_void,
        mutate_duplicate_selected,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ReplaceSegmentsContext {
    segments: Vec<crate::ffi::NativeNoteSegment>,
}

unsafe extern "C" fn mutate_replace_segments(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &*(context as *const ReplaceSegmentsContext);
    crate::region_hydration::hirari_region_note_store_load_native(store as usize, &context.segments)
}

pub(in crate::region_edit_host) fn note_replace_segments_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segments: Vec<crate::ffi::NativeNoteSegment>,
) -> bool {
    if track_id == 0 || region_id == 0 {
        return false;
    }
    let name = note_action_name("Replace Audio Pitch Segments", track_id, region_id);
    let mut context = ReplaceSegmentsContext { segments };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ReplaceSegmentsContext as *mut c_void,
        mutate_replace_segments,
        false,
    )
}

#[repr(C)]
pub(in crate::region_edit_host) struct QuantizeSegmentAnchorsContext {
    segment_start: f64,
    root_note: i32,
    scale_mask: u16,
    changed: usize,
}

unsafe extern "C" fn mutate_quantize_segment_anchors(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut QuantizeSegmentAnchorsContext);
    match crate::vari_audio::vari_store_quantize_segment_anchors(
        store,
        context.segment_start,
        context.root_note,
        context.scale_mask,
    ) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_quantize_segment_anchors_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    root_note: i32,
    scale_mask: u16,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !segment_start.is_finite()
        || segment_start < 0.0
        || scale_mask == 0
    {
        return None;
    }
    let name = note_action_name("Quantize Audio Pitch Curve", track_id, region_id);
    let mut context = QuantizeSegmentAnchorsContext {
        segment_start,
        root_note,
        scale_mask,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut QuantizeSegmentAnchorsContext as *mut c_void,
        mutate_quantize_segment_anchors,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct QuantizeSegmentPitchContext {
    segment_start: f64,
    root_note: i32,
    scale_mask: u16,
    changed: usize,
}

unsafe extern "C" fn mutate_quantize_segment_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut QuantizeSegmentPitchContext);
    match crate::vari_audio::vari_store_quantize_segment_pitch(
        store,
        context.segment_start,
        context.root_note,
        context.scale_mask,
    ) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_quantize_segment_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    root_note: i32,
    scale_mask: u16,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !segment_start.is_finite()
        || segment_start < 0.0
        || scale_mask == 0
    {
        return None;
    }
    let name = note_action_name("Quantize Audio Pitch Segment", track_id, region_id);
    let mut context = QuantizeSegmentPitchContext {
        segment_start,
        root_note,
        scale_mask,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut QuantizeSegmentPitchContext as *mut c_void,
        mutate_quantize_segment_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct QuantizeSelectedPitchContext {
    segment_starts: Vec<f64>,
    root_note: i32,
    scale_mask: u16,
    changed: usize,
}

unsafe extern "C" fn mutate_quantize_selected_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut QuantizeSelectedPitchContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and already-on-scale
        // segments (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_quantize_segment_pitch(
            store,
            segment_start,
            context.root_note,
            context.scale_mask,
        ) == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_quantize_selected_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
    root_note: i32,
    scale_mask: u16,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || scale_mask == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Quantize Audio Pitch Segments", track_id, region_id);
    let mut context = QuantizeSelectedPitchContext {
        segment_starts: deduped,
        root_note,
        scale_mask,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut QuantizeSelectedPitchContext as *mut c_void,
        mutate_quantize_selected_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct QuantizeSelectedAnchorsContext {
    segment_starts: Vec<f64>,
    root_note: i32,
    scale_mask: u16,
    changed: usize,
}

unsafe extern "C" fn mutate_quantize_selected_anchors(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut QuantizeSelectedAnchorsContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and already-on-scale
        // segments (Some(false)) neither fail the batch nor count.
        // Changed counts segments moved, not anchors.
        if crate::vari_audio::vari_store_quantize_segment_anchors(
            store,
            segment_start,
            context.root_note,
            context.scale_mask,
        ) == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_quantize_selected_anchors_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
    root_note: i32,
    scale_mask: u16,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || scale_mask == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Quantize Audio Pitch Curves", track_id, region_id);
    let mut context = QuantizeSelectedAnchorsContext {
        segment_starts: deduped,
        root_note,
        scale_mask,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut QuantizeSelectedAnchorsContext as *mut c_void,
        mutate_quantize_selected_anchors,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ShiftSegmentFormantContext {
    segment_start: f64,
    delta_cents: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_shift_segment_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ShiftSegmentFormantContext);
    match crate::vari_audio::vari_store_shift_segment_formant(
        store,
        context.segment_start,
        context.delta_cents,
    ) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_shift_segment_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    delta_cents: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !segment_start.is_finite()
        || segment_start < 0.0
        || !delta_cents.is_finite()
        || delta_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
    {
        return None;
    }
    let name = note_action_name("Shift Audio Formant Segment", track_id, region_id);
    let mut context = ShiftSegmentFormantContext {
        segment_start,
        delta_cents,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ShiftSegmentFormantContext as *mut c_void,
        mutate_shift_segment_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ShiftSelectedSegmentFormantContext {
    segment_starts: Vec<f64>,
    delta_cents: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_shift_selected_segment_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ShiftSelectedSegmentFormantContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and saturated segments
        // (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_shift_segment_formant(
            store,
            segment_start,
            context.delta_cents,
        ) == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_shift_selected_segment_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
    delta_cents: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !delta_cents.is_finite()
        || delta_cents.abs() > crate::dsp_limits::MAX_FORMANT_CENTS
    {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Shift Audio Formant Selected Segments", track_id, region_id);
    let mut context = ShiftSelectedSegmentFormantContext {
        segment_starts: deduped,
        delta_cents,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ShiftSelectedSegmentFormantContext as *mut c_void,
        mutate_shift_selected_segment_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ShiftSegmentPitchContext {
    segment_start: f64,
    delta_cents: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_shift_segment_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ShiftSegmentPitchContext);
    match crate::vari_audio::vari_store_shift_segment_pitch(
        store,
        context.segment_start,
        context.delta_cents,
    ) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_shift_segment_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    delta_cents: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !segment_start.is_finite()
        || segment_start < 0.0
        || !delta_cents.is_finite()
        || delta_cents.abs() > crate::dsp_limits::MAX_PITCH_CENTS
    {
        return None;
    }
    let name = note_action_name("Shift Audio Pitch Segment", track_id, region_id);
    let mut context = ShiftSegmentPitchContext {
        segment_start,
        delta_cents,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ShiftSegmentPitchContext as *mut c_void,
        mutate_shift_segment_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ShiftSelectedSegmentPitchContext {
    segment_starts: Vec<f64>,
    delta_cents: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_shift_selected_segment_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ShiftSelectedSegmentPitchContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and saturated segments
        // (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_shift_segment_pitch(
            store,
            segment_start,
            context.delta_cents,
        ) == Some(true)
        {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_shift_selected_segment_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
    delta_cents: f64,
) -> Option<usize> {
    if track_id == 0
        || region_id == 0
        || !delta_cents.is_finite()
        || delta_cents.abs() > crate::dsp_limits::MAX_PITCH_CENTS
    {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Shift Audio Pitch Selected Segments", track_id, region_id);
    let mut context = ShiftSelectedSegmentPitchContext {
        segment_starts: deduped,
        delta_cents,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ShiftSelectedSegmentPitchContext as *mut c_void,
        mutate_shift_selected_segment_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ResetSegmentContext {
    segment_start: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_reset_segment(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ResetSegmentContext);
    match crate::vari_audio::vari_store_reset_segment(store, context.segment_start) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_reset_segment_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !segment_start.is_finite() || segment_start < 0.0 {
        return None;
    }
    let name = note_action_name("Reset Audio Segment", track_id, region_id);
    let mut context = ResetSegmentContext {
        segment_start,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ResetSegmentContext as *mut c_void,
        mutate_reset_segment,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ResetSelectedSegmentContext {
    segment_starts: Vec<f64>,
    changed: usize,
}

unsafe extern "C" fn mutate_reset_selected_segment(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ResetSelectedSegmentContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and already-clean
        // segments (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_reset_segment(store, segment_start) == Some(true) {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_reset_selected_segment_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Reset Audio Selected Segments", track_id, region_id);
    let mut context = ResetSelectedSegmentContext {
        segment_starts: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ResetSelectedSegmentContext as *mut c_void,
        mutate_reset_selected_segment,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ResetAllSegmentsContext {
    changed: usize,
}

unsafe extern "C" fn mutate_reset_all_segments(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ResetAllSegmentsContext);
    context.changed = crate::vari_audio::vari_store_reset_all_segments(store);
    true
}

pub(in crate::region_edit_host) fn note_reset_all_segments_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    let name = note_action_name("Reset Audio Segments", track_id, region_id);
    let mut context = ResetAllSegmentsContext { changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ResetAllSegmentsContext as *mut c_void,
        mutate_reset_all_segments,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ResetSegmentPitchContext {
    segment_start: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_reset_segment_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ResetSegmentPitchContext);
    match crate::vari_audio::vari_store_reset_segment_pitch(store, context.segment_start) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_reset_segment_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !segment_start.is_finite() || segment_start < 0.0 {
        return None;
    }
    let name = note_action_name("Reset Audio Pitch Segment", track_id, region_id);
    let mut context = ResetSegmentPitchContext {
        segment_start,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ResetSegmentPitchContext as *mut c_void,
        mutate_reset_segment_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ResetSelectedSegmentPitchContext {
    segment_starts: Vec<f64>,
    changed: usize,
}

unsafe extern "C" fn mutate_reset_selected_segment_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ResetSelectedSegmentPitchContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and already-clean
        // segments (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_reset_segment_pitch(store, segment_start) == Some(true) {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_reset_selected_segment_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Reset Audio Pitch Selected Segments", track_id, region_id);
    let mut context = ResetSelectedSegmentPitchContext {
        segment_starts: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ResetSelectedSegmentPitchContext as *mut c_void,
        mutate_reset_selected_segment_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ResetSegmentFormantContext {
    segment_start: f64,
    changed: usize,
}

unsafe extern "C" fn mutate_reset_segment_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ResetSegmentFormantContext);
    match crate::vari_audio::vari_store_reset_segment_formant(store, context.segment_start) {
        Some(true) => {
            context.changed = 1;
            true
        }
        Some(false) => true,
        None => false,
    }
}

pub(in crate::region_edit_host) fn note_reset_segment_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 || !segment_start.is_finite() || segment_start < 0.0 {
        return None;
    }
    let name = note_action_name("Reset Audio Formant Segment", track_id, region_id);
    let mut context = ResetSegmentFormantContext {
        segment_start,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ResetSegmentFormantContext as *mut c_void,
        mutate_reset_segment_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ResetSelectedSegmentFormantContext {
    segment_starts: Vec<f64>,
    changed: usize,
}

unsafe extern "C" fn mutate_reset_selected_segment_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ResetSelectedSegmentFormantContext);
    let mut changed = 0;
    for &segment_start in &context.segment_starts {
        // Skip-unknown: unknown starts (None) and already-clean
        // segments (Some(false)) neither fail the batch nor count.
        if crate::vari_audio::vari_store_reset_segment_formant(store, segment_start) == Some(true) {
            changed += 1;
        }
    }
    context.changed = changed;
    true
}

pub(in crate::region_edit_host) fn note_reset_selected_segment_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: &[f64],
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    if segment_starts
        .iter()
        .any(|start| !start.is_finite() || *start < 0.0)
    {
        return None;
    }
    // Dedupe within the store lookup tolerance so a repeated start
    // cannot be applied (or counted) twice.
    let mut deduped: Vec<f64> = Vec::new();
    for &start in segment_starts {
        if !deduped.iter().any(|kept| (kept - start).abs() < 1e-9) {
            deduped.push(start);
        }
    }
    if deduped.is_empty() {
        return Some(0);
    }
    let name = note_action_name("Reset Audio Formant Selected Segments", track_id, region_id);
    let mut context = ResetSelectedSegmentFormantContext {
        segment_starts: deduped,
        changed: 0,
    };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ResetSelectedSegmentFormantContext as *mut c_void,
        mutate_reset_selected_segment_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ResetAllSegmentsPitchContext {
    changed: usize,
}

unsafe extern "C" fn mutate_reset_all_segments_pitch(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ResetAllSegmentsPitchContext);
    context.changed = crate::vari_audio::vari_store_reset_all_segments_pitch(store);
    true
}

pub(in crate::region_edit_host) fn note_reset_all_segments_pitch_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    let name = note_action_name("Reset Audio Pitch Segments", track_id, region_id);
    let mut context = ResetAllSegmentsPitchContext { changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ResetAllSegmentsPitchContext as *mut c_void,
        mutate_reset_all_segments_pitch,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct ResetAllSegmentsFormantContext {
    changed: usize,
}

unsafe extern "C" fn mutate_reset_all_segments_formant(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut ResetAllSegmentsFormantContext);
    context.changed = crate::vari_audio::vari_store_reset_all_segments_formant(store);
    true
}

pub(in crate::region_edit_host) fn note_reset_all_segments_formant_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<usize> {
    if track_id == 0 || region_id == 0 {
        return None;
    }
    let name = note_action_name("Reset Audio Formant Segments", track_id, region_id);
    let mut context = ResetAllSegmentsFormantContext { changed: 0 };
    let applied = note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut ResetAllSegmentsFormantContext as *mut c_void,
        mutate_reset_all_segments_formant,
        false,
    );
    applied.then_some(context.changed)
}

#[repr(C)]
pub(in crate::region_edit_host) struct SegmentContext {
    start: f64,
    end: f64,
    pitch_cents: f64,
    formant_cents: f64,
}

unsafe extern "C" fn mutate_segment(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const SegmentContext);
    // Re-editing the same span keeps its detected pitch and curve anchors, the
    // way the C++ version reused the existing segment before overwriting the
    // offsets.
    let existing =
        vari_store_view(store, context.start).filter(|view| (view.end - context.end).abs() < 1e-9);
    let (detected_pitch, anchors) = match existing {
        Some(view) => (view.detected_pitch, view.anchors),
        None => (0.0, Vec::new()),
    };
    let segment = HirariAudioNoteSegment {
        start_seconds: context.start,
        end_seconds: context.end,
        detected_pitch_cents: detected_pitch,
        pitch_offset_cents: context.pitch_cents.clamp(-4800.0, 4800.0),
        formant_offset_cents: context.formant_cents.clamp(-2400.0, 2400.0),
    };
    hirari_region_vari_audio_store_upsert(store, segment, anchors.as_ptr(), anchors.len())
}

#[repr(C)]
pub(in crate::region_edit_host) struct MoveAnchorContext {
    segment_start: f64,
    old_position: f64,
    new_position: f64,
    value_cents: f64,
    formant: bool,
}

unsafe extern "C" fn mutate_move_anchor(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    let context = &*(context as *const MoveAnchorContext);
    let Some(view) = vari_store_view(store, context.segment_start) else {
        return false;
    };
    if context.new_position < view.start || context.new_position > view.end {
        return false;
    }
    let mut anchors = view.anchors;
    let moved = hirari_audio_note_curve_move_anchor(
        anchors.as_mut_ptr(),
        anchors.len(),
        view.start,
        view.end,
        context.old_position,
        context.new_position,
        context.value_cents,
        if context.formant { 1 } else { 0 },
        view.pitch_offset,
        view.formant_offset,
    );
    if moved > anchors.len() {
        return false;
    }
    anchors.truncate(moved);
    let segment = HirariAudioNoteSegment {
        start_seconds: view.start,
        end_seconds: view.end,
        detected_pitch_cents: view.detected_pitch,
        pitch_offset_cents: view.pitch_offset,
        formant_offset_cents: view.formant_offset,
    };
    hirari_region_vari_audio_store_upsert(store, segment, anchors.as_ptr(), anchors.len())
}

pub(in crate::region_edit_host) fn note_segment_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    start: f64,
    end: f64,
    pitch_cents: f64,
    formant_cents: f64,
) -> bool {
    if !start.is_finite()
        || !end.is_finite()
        || end <= start
        || end - start > 24.0 * 60.0
        || !pitch_cents.is_finite()
        || !formant_cents.is_finite()
        || pitch_cents.abs() > 4800.0
        || formant_cents.abs() > 2400.0
    {
        return false;
    }
    let name = note_action_name("Edit Audio Pitch Segments", track_id, region_id);
    let mut context = SegmentContext {
        start,
        end,
        pitch_cents,
        formant_cents,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut SegmentContext as *mut c_void,
        mutate_segment,
        true,
    )
}

pub(in crate::region_edit_host) fn note_move_anchor_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    old_position: f64,
    new_position: f64,
    value_cents: f64,
    formant: bool,
) -> bool {
    let max_cents = if formant { 2400.0 } else { 4800.0 };
    if !segment_start.is_finite()
        || segment_start < 0.0
        || !old_position.is_finite()
        || old_position < 0.0
        || !new_position.is_finite()
        || new_position < 0.0
        || !value_cents.is_finite()
        || value_cents.abs() > max_cents
    {
        return false;
    }
    let prefix = if formant {
        "Move Audio Formant Anchor"
    } else {
        "Move Audio Pitch Anchor"
    };
    let name = note_action_name(prefix, track_id, region_id);
    let mut context = MoveAnchorContext {
        segment_start,
        old_position,
        new_position,
        value_cents,
        formant,
    };
    note_edit_with(
        ops,
        host,
        track_id,
        region_id,
        &name,
        &mut context as *mut MoveAnchorContext as *mut c_void,
        mutate_move_anchor,
        true,
    )
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_segment(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    start: f64,
    end: f64,
    pitch_cents: f64,
    formant_cents: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_segment_with(
        &ops,
        host,
        track_id,
        region_id,
        start,
        end,
        pitch_cents,
        formant_cents,
    )
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_move_anchor(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    old_position: f64,
    new_position: f64,
    value_cents: f64,
    formant: bool,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_move_anchor_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        old_position,
        new_position,
        value_cents,
        formant,
    )
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_anchor(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    position: f64,
    pitch_cents: f64,
    formant_cents: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_anchor_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        position,
        pitch_cents,
        formant_cents,
    )
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_pitch_anchor(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    position: f64,
    pitch_cents: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_pitch_anchor_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        position,
        pitch_cents,
    )
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_formant_anchor(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    position: f64,
    formant_cents: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_formant_anchor_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        position,
        formant_cents,
    )
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_remove(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_remove_with(&ops, host, track_id, region_id, segment_start)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_clear(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_clear_with(&ops, host, track_id, region_id)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_quantize(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    root_note: i32,
    scale_mask: u16,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_quantize_with(&ops, host, track_id, region_id, root_note, scale_mask) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_split(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    at_seconds: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_split_with(&ops, host, track_id, region_id, segment_start, at_seconds)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_split_selected(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    specs: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && specs.is_null()) {
        return false;
    }
    let plan: Vec<(f64, f64)> = if count == 0 {
        Vec::new()
    } else {
        let flat = unsafe { std::slice::from_raw_parts(specs, count * 2) };
        flat.chunks_exact(2)
            .map(|chunk| (chunk[0], chunk[1]))
            .collect()
    };
    match note_split_selected_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_smooth(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_smooth_with(&ops, host, track_id, region_id) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_smooth_segment_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_smooth_segment_pitch_with(&ops, host, track_id, region_id, segment_start) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_smooth_selected_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_smooth_selected_pitch_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_smooth_segment_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_smooth_segment_formant_with(&ops, host, track_id, region_id, segment_start) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_smooth_selected_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_smooth_selected_formant_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_flatten_segment_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_flatten_segment_pitch_with(&ops, host, track_id, region_id, segment_start) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_flatten_selected_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_flatten_selected_pitch_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_flatten_segment_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_flatten_segment_formant_with(&ops, host, track_id, region_id, segment_start) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_flatten_selected_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_flatten_selected_formant_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_flatten(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_flatten_with(&ops, host, track_id, region_id) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_shift_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    delta_cents: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_shift_formant_with(&ops, host, track_id, region_id, delta_cents) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_shift_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    delta_cents: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_shift_pitch_with(&ops, host, track_id, region_id, delta_cents) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_flatten_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_flatten_formant_with(&ops, host, track_id, region_id) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_smooth_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_smooth_formant_with(&ops, host, track_id, region_id) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_scale_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    factor: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_scale_pitch_with(&ops, host, track_id, region_id, factor) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_scale_segment_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    factor: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_scale_segment_pitch_with(&ops, host, track_id, region_id, segment_start, factor) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_scale_selected_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    factor: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_scale_selected_pitch_with(&ops, host, track_id, region_id, &plan, factor) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_scale_segment_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    factor: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_scale_segment_formant_with(&ops, host, track_id, region_id, segment_start, factor) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_scale_selected_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    factor: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_scale_selected_formant_with(&ops, host, track_id, region_id, &plan, factor) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_scale_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    factor: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_scale_formant_with(&ops, host, track_id, region_id, factor) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_set_pitch_target(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    target_pitch: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_target_pitch_with(&ops, host, track_id, region_id, segment_start, target_pitch)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_set_selected_pitch_target(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    target_pitch: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_set_selected_pitch_target_with(&ops, host, track_id, region_id, &plan, target_pitch)
    {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_set_formant_target(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    target_cents: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_target_formant_with(&ops, host, track_id, region_id, segment_start, target_cents)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_set_selected_formant_target(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    target_cents: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_set_selected_formant_target_with(
        &ops,
        host,
        track_id,
        region_id,
        &plan,
        target_cents,
    ) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_remove_anchor(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    position_seconds: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_remove_anchor_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        position_seconds,
    )
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_quantize_anchors(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    root_note: i32,
    scale_mask: u16,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_quantize_anchors_with(&ops, host, track_id, region_id, root_note, scale_mask) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_quantize_timing(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    bounds: *const f64,
    triples: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if triples > crate::vari_audio::MAX_NOTE_SEGMENTS || (triples > 0 && bounds.is_null()) {
        return false;
    }
    let plan: Vec<(f64, f64, f64)> = if triples == 0 {
        Vec::new()
    } else {
        let flat = unsafe { std::slice::from_raw_parts(bounds, triples * 3) };
        flat.chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2]))
            .collect()
    };
    match note_timing_quantize_with(&ops, host, track_id, region_id, plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_move_segment(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    delta_seconds: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_move_segment_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        delta_seconds,
    )
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_move_selected(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    bounds: *const f64,
    triples: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if triples > crate::vari_audio::MAX_NOTE_SEGMENTS || (triples > 0 && bounds.is_null()) {
        return false;
    }
    let plan: Vec<(f64, f64, f64)> = if triples == 0 {
        Vec::new()
    } else {
        let flat = unsafe { std::slice::from_raw_parts(bounds, triples * 3) };
        flat.chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2]))
            .collect()
    };
    match note_move_selected_with(&ops, host, track_id, region_id, plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_snap_anchor_positions(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    moves: *const f64,
    triples: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if triples > crate::vari_audio::MAX_NOTE_SEGMENTS * 4096 || (triples > 0 && moves.is_null()) {
        return false;
    }
    let plan: Vec<(f64, f64, f64)> = if triples == 0 {
        Vec::new()
    } else {
        let flat = unsafe { std::slice::from_raw_parts(moves, triples * 3) };
        flat.chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2]))
            .collect()
    };
    match note_snap_anchors_with(&ops, host, track_id, region_id, plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_duplicate_segment(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    new_start: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_duplicate_segment_with(&ops, host, track_id, region_id, segment_start, new_start)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_duplicate_selected(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    specs: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && specs.is_null()) {
        return false;
    }
    let plan: Vec<(f64, f64)> = if count == 0 {
        Vec::new()
    } else {
        let flat = unsafe { std::slice::from_raw_parts(specs, count * 2) };
        flat.chunks_exact(2)
            .map(|chunk| (chunk[0], chunk[1]))
            .collect()
    };
    match note_duplicate_selected_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[repr(C)]
struct SegmentsReadContext {
    values: Vec<f64>,
}

unsafe extern "C" fn read_segments_trampoline(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let count = crate::vari_audio::hirari_region_vari_audio_store_count(store) as usize;
    if count > 8192 {
        return false;
    }
    let context = &mut *(context as *mut SegmentsReadContext);
    context.values.clear();
    context.values.reserve(count * 4);
    for index in 0..count {
        let mut segment = HirariAudioNoteSegment::default();
        if !crate::vari_audio::hirari_region_vari_audio_store_get(store, index as u32, &mut segment)
        {
            return false;
        }
        context.values.extend([
            segment.start_seconds,
            segment.end_seconds,
            segment.detected_pitch_cents,
            segment.pitch_offset_cents,
        ]);
    }
    true
}

/// Read-only VariAudio segment snapshot: writes up to `capacity` f64
/// values (4 per segment: start, end, detected pitch cents, pitch
/// offset cents) and the segment count to `out_count`. A null/too-small
/// buffer still reports the count and returns false, so callers can
/// size a second call. No undo entry is recorded.
///
/// # Safety
/// `host` must be the handle the installed region host ops expect;
/// `out` (when non-null) must be writable for `capacity` f64 values and
/// `out_count` must be writable.
#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_segments_snapshot(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    out: *mut f64,
    capacity: usize,
    out_count: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    let (Some(note_edit), Some(find)) = (ops.note_edit, ops.find_region) else {
        return false;
    };
    if track_id == 0 || region_id == 0 || out_count.is_null() {
        return false;
    }
    let mut state = HirariRegionState::default();
    if !unsafe { find(host, track_id, region_id, &mut state) } {
        return false;
    }
    let mut context = SegmentsReadContext { values: Vec::new() };
    let applied = unsafe {
        note_edit(
            host,
            track_id,
            region_id,
            &mut context as *mut SegmentsReadContext as *mut c_void,
            read_segments_trampoline,
        )
    };
    if !applied {
        return false;
    }
    let count = context.values.len() / 4;
    unsafe {
        *out_count = count;
    }
    if out.is_null() || capacity < context.values.len() {
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(context.values.as_ptr(), out, context.values.len());
    }
    true
}

#[repr(C)]
struct SegmentAnchorsReadContext {
    segment_start: f64,
    values: Vec<f64>,
}

unsafe extern "C" fn read_segment_anchors_trampoline(
    context: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    if store.is_null() {
        return false;
    }
    let context = &mut *(context as *mut SegmentAnchorsReadContext);
    let Some(view) = crate::vari_audio::vari_store_view(store, context.segment_start) else {
        return false;
    };
    if view.anchors.len() > 8192 {
        return false;
    }
    context.values.clear();
    context.values.reserve(view.anchors.len() * 3);
    for anchor in &view.anchors {
        context.values.extend([
            anchor.position_seconds,
            anchor.pitch_cents,
            anchor.formant_cents,
        ]);
    }
    true
}

/// Read-only anchor snapshot for one VariAudio segment: writes up to
/// `capacity` f64 values (3 per anchor: absolute position seconds,
/// pitch deviation cents, formant deviation cents) and the anchor
/// count to `out_count`. A null/too-small buffer still reports the
/// count and returns false. No undo entry is recorded.
///
/// # Safety
/// `host` must be the handle the installed region host ops expect;
/// `out` (when non-null) must be writable for `capacity` f64 values and
/// `out_count` must be writable.
#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_segment_anchors_snapshot(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    out: *mut f64,
    capacity: usize,
    out_count: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    let (Some(note_edit), Some(find)) = (ops.note_edit, ops.find_region) else {
        return false;
    };
    if track_id == 0
        || region_id == 0
        || !segment_start.is_finite()
        || segment_start < 0.0
        || out_count.is_null()
    {
        return false;
    }
    let mut state = HirariRegionState::default();
    if !unsafe { find(host, track_id, region_id, &mut state) } {
        return false;
    }
    let mut context = SegmentAnchorsReadContext {
        segment_start,
        values: Vec::new(),
    };
    let applied = unsafe {
        note_edit(
            host,
            track_id,
            region_id,
            &mut context as *mut SegmentAnchorsReadContext as *mut c_void,
            read_segment_anchors_trampoline,
        )
    };
    if !applied {
        return false;
    }
    let count = context.values.len() / 3;
    unsafe {
        *out_count = count;
    }
    if out.is_null() || capacity < context.values.len() {
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(context.values.as_ptr(), out, context.values.len());
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_replace_segments(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segments: *const f64,
    count: usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > 4096 || (count > 0 && segments.is_null()) {
        return false;
    }
    let converted: Vec<crate::ffi::NativeNoteSegment> = if count == 0 {
        Vec::new()
    } else {
        let flat = unsafe { std::slice::from_raw_parts(segments, count * 5) };
        flat.chunks_exact(5)
            .map(|chunk| crate::ffi::NativeNoteSegment {
                startSeconds: chunk[0],
                endSeconds: chunk[1],
                detectedPitchCents: chunk[2],
                pitchOffsetCents: chunk[3],
                formantOffsetCents: chunk[4],
                anchors: Vec::new(),
            })
            .collect()
    };
    note_replace_segments_with(&ops, host, track_id, region_id, converted)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_quantize_segment_anchors(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    root_note: i32,
    scale_mask: u16,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_quantize_segment_anchors_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        root_note,
        scale_mask,
    ) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_quantize_segment_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    root_note: i32,
    scale_mask: u16,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_quantize_segment_pitch_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        root_note,
        scale_mask,
    ) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_quantize_selected_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    root_note: i32,
    scale_mask: u16,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_quantize_selected_pitch_with(
        &ops, host, track_id, region_id, &plan, root_note, scale_mask,
    ) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_quantize_selected_anchors(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    root_note: i32,
    scale_mask: u16,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_quantize_selected_anchors_with(
        &ops, host, track_id, region_id, &plan, root_note, scale_mask,
    ) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_shift_segment_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    delta_cents: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_shift_segment_formant_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        delta_cents,
    ) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_shift_selected_segment_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    delta_cents: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_shift_selected_segment_formant_with(
        &ops,
        host,
        track_id,
        region_id,
        &plan,
        delta_cents,
    ) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_shift_segment_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    delta_cents: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_shift_segment_pitch_with(&ops, host, track_id, region_id, segment_start, delta_cents)
    {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_shift_selected_segment_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    delta_cents: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_shift_selected_segment_pitch_with(
        &ops,
        host,
        track_id,
        region_id,
        &plan,
        delta_cents,
    ) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_reset_segment(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_reset_segment_with(&ops, host, track_id, region_id, segment_start) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_reset_selected_segment(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_reset_selected_segment_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_reset_segments(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_reset_all_segments_with(&ops, host, track_id, region_id) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_reset_segment_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_reset_segment_pitch_with(&ops, host, track_id, region_id, segment_start) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_reset_selected_segment_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_reset_selected_segment_pitch_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_reset_segment_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_reset_segment_formant_with(&ops, host, track_id, region_id, segment_start) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_reset_selected_segment_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_reset_selected_segment_formant_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_reset_segments_pitch(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_reset_all_segments_pitch_with(&ops, host, track_id, region_id) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_reset_segments_formant(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    match note_reset_all_segments_formant_with(&ops, host, track_id, region_id) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_join(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_join_with(&ops, host, track_id, region_id, segment_start)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_join_selected(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_starts: *const f64,
    count: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if count > crate::vari_audio::MAX_NOTE_SEGMENTS || (count > 0 && segment_starts.is_null()) {
        return false;
    }
    let plan: Vec<f64> = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(segment_starts, count).to_vec() }
    };
    match note_join_selected_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_warp(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    segment_start: f64,
    new_start: f64,
    new_end: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    note_warp_with(
        &ops,
        host,
        track_id,
        region_id,
        segment_start,
        new_start,
        new_end,
    )
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_note_warp_selected(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    bounds: *const f64,
    triples: usize,
    changed_out: *mut usize,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    if triples > crate::vari_audio::MAX_NOTE_SEGMENTS || (triples > 0 && bounds.is_null()) {
        return false;
    }
    let plan: Vec<(f64, f64, f64)> = if triples == 0 {
        Vec::new()
    } else {
        let flat = unsafe { std::slice::from_raw_parts(bounds, triples * 3) };
        flat.chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2]))
            .collect()
    };
    match note_warp_selected_with(&ops, host, track_id, region_id, &plan) {
        Some(changed) => {
            if !changed_out.is_null() {
                unsafe { *changed_out = changed };
            }
            true
        }
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_note_store_restore(
    snapshot: *mut c_void,
    store: *mut HirariRegionVariAudioStore,
) -> bool {
    vari_store_restore(store, snapshot as *mut HirariRegionVariAudioStore)
}

#[cfg(test)]
mod locked_region_tests {
    use super::*;
    use crate::vari_audio::{
        hirari_region_vari_audio_store_get, hirari_region_vari_audio_store_new,
        hirari_region_vari_audio_store_upsert, vari_store_view, HirariAudioNoteSegment,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, OnceLock};

    static SERIAL: Mutex<()> = Mutex::new(());
    static NOTE_EDIT_CALLS: AtomicUsize = AtomicUsize::new(0);
    static NOTE_STORE: AtomicUsize = AtomicUsize::new(0);

    fn fake_state() -> &'static Mutex<HirariRegionState> {
        static STATE: OnceLock<Mutex<HirariRegionState>> = OnceLock::new();
        STATE.get_or_init(|| Mutex::new(HirariRegionState::default()))
    }

    unsafe extern "C" fn fake_find(
        _host: *mut c_void,
        _track_id: u32,
        _region_id: u32,
        out: *mut HirariRegionState,
    ) -> bool {
        unsafe { out.write(*fake_state().lock().unwrap()) };
        true
    }

    unsafe extern "C" fn fake_note_edit(
        _host: *mut c_void,
        _track_id: u32,
        _region_id: u32,
        context: *mut c_void,
        mutate: HirariRegionNoteEditFn,
    ) -> bool {
        NOTE_EDIT_CALLS.fetch_add(1, Ordering::SeqCst);
        let store = NOTE_STORE.load(Ordering::SeqCst) as *mut HirariRegionVariAudioStore;
        unsafe { mutate(context, store) }
    }

    fn seeded_store() -> *mut HirariRegionVariAudioStore {
        let store = unsafe { hirari_region_vari_audio_store_new() };
        let segment = HirariAudioNoteSegment {
            start_seconds: 0.0,
            end_seconds: 1.0,
            detected_pitch_cents: 42.0,
            pitch_offset_cents: 0.0,
            formant_offset_cents: 0.0,
        };
        let anchor = HirariAudioNoteAnchor {
            position_seconds: 0.5,
            pitch_cents: 50.0,
            formant_cents: 0.0,
        };
        assert!(unsafe { hirari_region_vari_audio_store_upsert(store, segment, &anchor, 1) });
        store
    }

    #[test]
    fn locked_region_refuses_note_mutations_but_unlocked_region_allows_them() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let host = 1usize as *mut c_void;
        let ops = HirariRegionHostOps {
            find_region: Some(fake_find),
            note_edit: Some(fake_note_edit),
            ..Default::default()
        };
        let store = seeded_store();
        NOTE_STORE.store(store as usize, Ordering::SeqCst);
        NOTE_EDIT_CALLS.store(0, Ordering::SeqCst);

        // Locked: both refusal shapes (bool and Option<count>) refuse before
        // the host note-edit callback runs, and the table is untouched.
        *fake_state().lock().unwrap() = HirariRegionState {
            len: 44_100,
            locked: true,
            ..Default::default()
        };
        assert!(!note_anchor_with(&ops, host, 1, 2, 0.0, 0.5, 100.0, 0.0));
        assert_eq!(note_smooth_with(&ops, host, 1, 2), None);
        assert_eq!(NOTE_EDIT_CALLS.load(Ordering::SeqCst), 0);
        let mut stored = HirariAudioNoteSegment::default();
        assert!(unsafe { hirari_region_vari_audio_store_get(store, 0, &mut stored) });
        assert_eq!(stored.detected_pitch_cents, 42.0);
        let view = unsafe { vari_store_view(store, 0.0) }.unwrap();
        assert_eq!(view.anchors.len(), 1);
        assert_eq!(view.anchors[0].pitch_cents, 50.0);

        // Unlocked: the same edits apply through the same choke point.
        fake_state().lock().unwrap().locked = false;
        assert!(note_anchor_with(&ops, host, 1, 2, 0.0, 0.5, 100.0, 0.0));
        assert_eq!(NOTE_EDIT_CALLS.load(Ordering::SeqCst), 1);
        let view = unsafe { vari_store_view(store, 0.0) }.unwrap();
        assert!(view
            .anchors
            .iter()
            .any(|anchor| anchor.pitch_cents == 100.0));

        NOTE_STORE.store(0, Ordering::SeqCst);
        unsafe { vari_store_release(store) };
    }
}
