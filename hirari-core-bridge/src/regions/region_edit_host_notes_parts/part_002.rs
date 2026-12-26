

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
