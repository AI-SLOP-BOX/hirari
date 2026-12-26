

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
