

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
