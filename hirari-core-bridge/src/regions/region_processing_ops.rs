//! Per-region processing history operations.
//!
//! Exposes append and clear operations directly on the Rust-owned `region_store`
//! without bouncing through the C++ `HirariUnifiedEngine` layer.

use std::ffi::c_void;
use crate::region_processing_history::HirariEventStep;
use crate::region_store::{
    hirari_region_store_append_processing, hirari_region_store_clear_processing,
};
use crate::track_session::TrackSession;

/// Appends a processing step to a region within a track.
pub fn append_region_processing(
    host: *mut c_void,
    tid: u32,
    rid: u32,
    step_id: u32,
    operation: &str,
    parameter: f32,
    enabled: bool,
) -> bool {
    let Some(session) = TrackSession::open(host, tid) else {
        return false;
    };
    let step = HirariEventStep {
        id: step_id,
        operation: operation.as_ptr(),
        operation_len: operation.len(),
        parameter,
        enabled,
    };
    unsafe { hirari_region_store_append_processing(session.track(), rid, step) }
}

/// Clears all processing steps from a region within a track.
pub fn clear_region_processing(host: *mut c_void, tid: u32, rid: u32) -> bool {
    let Some(session) = TrackSession::open(host, tid) else {
        return false;
    };
    hirari_region_store_clear_processing(session.track(), rid)
}

/// Replaces a region's whole processing history with a saved table.
///
/// Project load owns every step for a region, so it installs the table in one
/// call: appending one at a time would publish the track's render inputs once
/// per step. The store still applies its own admissibility policy to each
/// entry and rejects the whole call if any step fails it.
pub fn set_region_processing(
    host: *mut c_void,
    tid: u32,
    rid: u32,
    steps: &[(u32, &str, f32, bool)],
) -> bool {
    let Some(session) = TrackSession::open(host, tid) else {
        return false;
    };
    let entries: Vec<HirariEventStep> = steps
        .iter()
        .map(|(id, operation, parameter, enabled)| HirariEventStep {
            id: *id,
            operation: operation.as_ptr(),
            operation_len: operation.len(),
            parameter: *parameter,
            enabled: *enabled,
        })
        .collect();
    unsafe {
        crate::region_store::hirari_region_store_set_processing(
            session.track(),
            rid,
            entries.as_ptr(),
            entries.len(),
        )
    }
}

/// Replaces a region's VariAudio note table in one store publication.
pub fn set_region_audio_note_segments(
    host: *mut c_void,
    tid: u32,
    rid: u32,
    segments: &Vec<crate::ffi::NativeNoteSegment>,
) -> bool {
    let Some(session) = TrackSession::open(host, tid) else {
        return false;
    };
    crate::region_store::replace_notes(session.track(), rid, segments)
}
