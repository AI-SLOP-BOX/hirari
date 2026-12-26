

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
