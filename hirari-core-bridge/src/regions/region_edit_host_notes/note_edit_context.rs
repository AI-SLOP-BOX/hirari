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
