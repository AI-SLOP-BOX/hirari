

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
