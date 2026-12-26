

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
