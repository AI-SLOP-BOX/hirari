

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
