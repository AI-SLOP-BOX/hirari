

#[path = "../region_geometry_edits.rs"]
mod geometry_edits;
pub use geometry_edits::*;

#[path = "../region_comp_edits.rs"]
mod comp_edits;
pub use comp_edits::*;

/// Renames a region, preserving its geometry, audio and edits as one
/// region-history entry. Refuses locked regions and invalid names.
pub(crate) fn edit_name_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    name: &[u8],
) -> bool {
    if track_id == 0
        || region_id == 0
        || name.is_empty()
        || name.len() > 128
        || name.contains(&0)
        || std::str::from_utf8(name).is_err()
    {
        return false;
    }
    let (Some(find), Some(apply)) = (ops.find_region, ops.apply_edit) else {
        return false;
    };
    let mut state = HirariRegionState::default();
    if !unsafe { find(host, track_id, region_id, &mut state) } || state.locked {
        return false;
    }
    let Some(old_name) =
        with_track_store(host, track_id, |key| crate::region_store::region_name(key, region_id))
    else {
        return false;
    };
    if old_name == name {
        return true;
    }
    let redo = HirariRegionEditPayload {
        blob: name.as_ptr(),
        blob_len: name.len(),
        ..state_payload(track_id, region_id, HIRARI_REGION_EDIT_NAME, state)
    };
    let undo = HirariRegionEditPayload {
        blob: old_name.as_ptr(),
        blob_len: old_name.len(),
        ..state_payload(track_id, region_id, HIRARI_REGION_EDIT_NAME, state)
    };
    if !unsafe { apply(host, &redo) } {
        return false;
    }
    if !record(ops, host, b"Rename Region\0", &[undo], &[redo], false) {
        let _ = unsafe { apply(host, &undo) };
        return false;
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_name(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    name: *const u8,
    name_len: usize,
) -> bool {
    if name_len == 0 || name.is_null() {
        return false;
    }
    let Some(ops) = host_ops() else {
        return false;
    };
    let bytes = unsafe { slice::from_raw_parts(name, name_len) };
    edit_name_with(&ops, host, track_id, region_id, bytes)
}

fn edit_remove_with(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> bool {
    if track_id == 0 || region_id == 0 {
        return false;
    }
    let (Some(find), Some(apply), Some(snapshot), Some(release)) = (
        ops.find_region,
        ops.apply_edit,
        ops.snapshot_region,
        ops.release_snapshot,
    ) else {
        return false;
    };
    let mut state = HirariRegionState::default();
    // A locked clip cannot be deleted; lock the region before archiving
    // it and every edit path (move, trim, delete) rejects consistently.
    if !unsafe { find(host, track_id, region_id, &mut state) } || state.locked {
        return false;
    }
    let handle = unsafe { snapshot(host, track_id, region_id) };
    if handle.is_null() {
        return false;
    }
    let remove = state_payload(track_id, region_id, HIRARI_REGION_EDIT_REMOVE, state);
    if !unsafe { apply(host, &remove) } {
        unsafe { release(host, handle) };
        return false;
    }
    let mut restore = state_payload(track_id, region_id, HIRARI_REGION_EDIT_RESTORE, state);
    restore.blob = handle as *const u8;
    if can_record(ops) {
        // The host takes ownership of the handle with the undo entry.
        record(ops, host, b"Remove Region\0", &[restore], &[remove], false);
    } else {
        unsafe { release(host, handle) };
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_remove(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    edit_remove_with(&ops, host, track_id, region_id)
}

/// Keeps a decoded handle alive until it is handed to the host.
struct DecodedAudio {
    ops: HirariRegionHostOps,
    handle: *mut c_void,
}

impl DecodedAudio {
    fn into_raw(self) -> *mut c_void {
        let handle = self.handle;
        std::mem::forget(self);
        handle
    }
}

impl Drop for DecodedAudio {
    fn drop(&mut self) {
        if let Some(release) = self.ops.release_audio {
            unsafe { release(self.handle) };
        }
    }
}

#[path = "../region_audio_replace_edits.rs"]
mod audio_replace_edits;
pub(crate) use audio_replace_edits::*;

fn read_comp_ranges(
    read: HirariRegionCompRangesFn,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> Option<(Vec<NativeCompRange>, bool)> {
    let mut managed = false;
    let required = unsafe { read(host, track_id, region_id, ptr::null_mut(), 0, &mut managed) };
    if required > 4096 {
        return None;
    }
    let mut ranges = vec![NativeCompRange::default(); required];
    if required == 0 {
        return Some((ranges, managed));
    }
    let actual = unsafe {
        read(
            host,
            track_id,
            region_id,
            ranges.as_mut_ptr(),
            required,
            &mut managed,
        )
    };
    (actual == required).then_some((ranges, managed))
}

pub unsafe extern "C" fn hirari_region_edit_scalar(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    field: i32,
    value_a: f32,
    value_b: f32,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    edit_scalar_with(&ops, host, track_id, region_id, field, value_a, value_b)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_move(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    start: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    edit_move_with(&ops, host, track_id, region_id, start)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_region_edit_move_sync_group(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    start: f64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    edit_move_sync_group_with(&ops, host, track_id, region_id, start)
}

/// Payload op: restore the note table from an owned Rust snapshot handle.
pub const HIRARI_REGION_EDIT_NOTE_STORE: i32 = 11;
/// Payload op: replace the region display name from `blob` bytes.
pub const HIRARI_REGION_EDIT_NAME: i32 = 21;

/// One note-table mutation plus the snapshots the trampoline collects while
/// the host holds the region lock.

#[path = "../region_edit_host_notes.rs"]
mod note_edits;
pub(in crate::region_edit_host) use note_edits::*;
pub use note_edits::{
    hirari_region_edit_note_anchor, hirari_region_edit_note_clear,
    hirari_region_edit_note_duplicate_segment, hirari_region_edit_note_duplicate_selected,
    hirari_region_edit_note_flatten, hirari_region_edit_note_flatten_formant,
    hirari_region_edit_note_flatten_segment_formant, hirari_region_edit_note_flatten_segment_pitch,
    hirari_region_edit_note_flatten_selected_formant,
    hirari_region_edit_note_flatten_selected_pitch, hirari_region_edit_note_formant_anchor,
    hirari_region_edit_note_join, hirari_region_edit_note_join_selected,
    hirari_region_edit_note_move_anchor, hirari_region_edit_note_move_segment,
    hirari_region_edit_note_move_selected, hirari_region_edit_note_pitch_anchor,
    hirari_region_edit_note_quantize, hirari_region_edit_note_quantize_anchors,
    hirari_region_edit_note_quantize_segment_anchors,
    hirari_region_edit_note_quantize_segment_pitch,
    hirari_region_edit_note_quantize_selected_anchors,
    hirari_region_edit_note_quantize_selected_pitch, hirari_region_edit_note_quantize_timing,
    hirari_region_edit_note_remove, hirari_region_edit_note_remove_anchor,
    hirari_region_edit_note_replace_segments, hirari_region_edit_note_reset_segment,
    hirari_region_edit_note_reset_segment_formant, hirari_region_edit_note_reset_segment_pitch,
    hirari_region_edit_note_reset_segments, hirari_region_edit_note_reset_segments_formant,
    hirari_region_edit_note_reset_segments_pitch, hirari_region_edit_note_reset_selected_segment,
    hirari_region_edit_note_reset_selected_segment_formant,
    hirari_region_edit_note_reset_selected_segment_pitch, hirari_region_edit_note_scale_formant,
    hirari_region_edit_note_scale_pitch, hirari_region_edit_note_scale_segment_formant,
    hirari_region_edit_note_scale_segment_pitch, hirari_region_edit_note_scale_selected_formant,
    hirari_region_edit_note_scale_selected_pitch, hirari_region_edit_note_segment,
    hirari_region_edit_note_segment_anchors_snapshot, hirari_region_edit_note_segments_snapshot,
    hirari_region_edit_note_set_formant_target, hirari_region_edit_note_set_pitch_target,
    hirari_region_edit_note_set_selected_formant_target,
    hirari_region_edit_note_set_selected_pitch_target, hirari_region_edit_note_shift_formant,
    hirari_region_edit_note_shift_pitch, hirari_region_edit_note_shift_segment_formant,
    hirari_region_edit_note_shift_segment_pitch,
    hirari_region_edit_note_shift_selected_segment_formant,
    hirari_region_edit_note_shift_selected_segment_pitch, hirari_region_edit_note_smooth,
    hirari_region_edit_note_smooth_formant, hirari_region_edit_note_smooth_segment_formant,
    hirari_region_edit_note_smooth_segment_pitch, hirari_region_edit_note_smooth_selected_formant,
    hirari_region_edit_note_smooth_selected_pitch, hirari_region_edit_note_snap_anchor_positions,
    hirari_region_edit_note_split, hirari_region_edit_note_split_selected,
    hirari_region_edit_note_warp, hirari_region_edit_note_warp_selected,
    hirari_region_note_store_restore,
};

#[cfg(test)]
#[path = "../region_edit_host_tests.rs"]
mod tests;

#[path = "../region_split_host.rs"]
mod split_host;
#[cfg(test)]
pub(in crate::region_edit_host) use split_host::*;
pub use split_host::{hirari_region_duplicate, hirari_region_split};
