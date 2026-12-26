//! Host-driven region edits.
//!
//! Region storage stays in the C++ engine because it owns the audio buffers
//! and the immutable snapshot the audio callback reads. This module owns the
//! edit policy and the undo capture: it reads the current state through a host
//! callback, decides, asks the host to apply, and records exactly one undo
//! entry. The C++ side keeps no per-field edit code.
//!
//! Every callback here runs on the control thread. Nothing in this module is
//! reachable from the audio callback.

#[path = "region_replay_recording.rs"]
mod replay_recording;
pub(crate) use replay_recording::*;

use std::ffi::c_char;

use crate::audio_note_curve::{
    hirari_audio_note_curve_component_anchor, hirari_audio_note_curve_move_anchor,
    HirariAudioNoteAnchor,
};
use crate::vari_audio::{
    hirari_region_vari_audio_store_clear_segments, hirari_region_vari_audio_store_new,
    hirari_region_vari_audio_store_remove, hirari_region_vari_audio_store_split,
    hirari_region_vari_audio_store_upsert, hirari_region_vari_audio_store_upsert_anchor,
    hirari_region_vari_audio_store_warp, vari_store_clone, vari_store_release, vari_store_restore,
    vari_store_view, HirariAudioNoteSegment, HirariRegionVariAudioStore,
};
use std::os::raw::c_void;
use std::ptr;
use std::slice;
use std::sync::{Mutex, OnceLock};

use crate::region_comp_ranges::{hirari_region_comp_ranges_validate, NativeCompRange};
use crate::region_mutations::hirari_region_sync_move_positions;
use crate::region_processing::{
    hirari_free_range_edits, hirari_region_fade_samples, hirari_region_range_edits_apply,
    hirari_region_set_slip_geometry, hirari_region_set_trim_geometry,
    hirari_region_set_warp_ratio_geometry, HirariRegionScalarDecision, HirariRegionScalarEdit,
    HirariRegionScalarField, NativeRangeEdit, NativeRegionGeometry,
};
use crate::region_split::{
    hirari_region_duplicate_state, hirari_region_split_plan, hirari_region_split_plan_free,
    HirariRegionSplitInput, HirariRegionSplitOutput,
};
use crate::region_warp::{
    hirari_free_warp_markers, hirari_region_normalize_warp_markers, HirariWarpMarker,
};
use crate::undo_transaction::{
    hirari_undo_manager_commit, hirari_undo_manager_discard_native_callback,
    hirari_undo_manager_register_native_callback,
};

/// Payload op: write the policy-controlled scalar fields in place.
pub const HIRARI_REGION_EDIT_INPLACE: i32 = 2;
/// Payload op: replace the region's editable state and republish it.
pub const HIRARI_REGION_EDIT_STATE: i32 = 1;
/// Payload op: write the geometry fields Rust computed for a trim or warp
/// ratio edit and replace the warp markers from `blob`.
pub const HIRARI_REGION_EDIT_GEOMETRY: i32 = 14;
/// Payload op: remove the region and drop its cached peaks.
pub const HIRARI_REGION_EDIT_REMOVE: i32 = 12;
/// Payload op: put a removed region back from a host-held snapshot handle. The
/// host takes ownership of the handle when the payload is recorded for undo.
pub const HIRARI_REGION_EDIT_RESTORE: i32 = 13;
/// Payload op: replace only the warp markers from `blob`, leaving the editable
/// state alone. Timing jobs (alignment, quantize) commit through this.
pub const HIRARI_REGION_EDIT_MARKERS: i32 = 15;
/// Payload op: store the range-edit list packed in `blob` exactly as given.
pub const HIRARI_REGION_EDIT_RANGE_EDITS: i32 = 16;
/// Payload op: store the comp-range batch packed in `blob` plus `managed`
/// exactly as given.
pub const HIRARI_REGION_EDIT_COMP_RANGES: i32 = 17;
/// Payload op: commit an owned F0 analysis result (blob) into the region's
/// note table when the region still matches `state` at `generation`. The host
/// takes the analysis handle over on every path.
pub const HIRARI_REGION_EDIT_PITCH_COMMIT: i32 = 19;
pub const HIRARI_REGION_EDIT_TRANSFER: i32 = 20;
/// Payload op: swap in a decoded audio handle. The blob starts with the owned
/// handle followed by the path bytes; the resolved rates and timeline geometry
/// travel in the payload state.
pub const HIRARI_REGION_EDIT_REPLACE_AUDIO: i32 = 18;
const REPLACE_AUDIO_HEADER_BYTES: usize = 8;
const _: () = assert!(std::mem::size_of::<usize>() == 8);

/// The editable part of a region. Mirrors the C++ `HirariRegionState` byte for
/// byte; audio buffers, note edits and processing history stay in C++.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariRegionState {
    pub start: u64,
    pub len: u64,
    pub base_start: u64,
    pub base_length: u64,
    pub source_offset: u64,
    pub base_source_offset: u64,
    pub source_length: u64,
    pub fade_in_samples: u64,
    pub fade_out_samples: u64,
    pub warp_ratio: f64,
    pub source_sample_rate: f64,
    pub timeline_sample_rate: f64,
    pub clip_gain: f32,
    pub pitch_semitones: f32,
    pub loop_count: u32,
    pub sync_group: u32,
    pub muted: bool,
    pub reverse: bool,
    pub locked: bool,
    pub pitch_preserve_warp: bool,
    pub fade_in_shape: u8,
    pub fade_out_shape: u8,
}

const _: () = assert!(std::mem::size_of::<HirariRegionState>() == 120);

// Bitwise float comparison: a region whose rate is NaN is still the same
// region, and the tests compare states that crossed the C++ ABI.
impl PartialEq for HirariRegionState {
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start
            && self.len == other.len
            && self.base_start == other.base_start
            && self.base_length == other.base_length
            && self.source_offset == other.source_offset
            && self.base_source_offset == other.base_source_offset
            && self.source_length == other.source_length
            && self.fade_in_samples == other.fade_in_samples
            && self.fade_out_samples == other.fade_out_samples
            && self.warp_ratio.to_bits() == other.warp_ratio.to_bits()
            && self.source_sample_rate.to_bits() == other.source_sample_rate.to_bits()
            && self.timeline_sample_rate.to_bits() == other.timeline_sample_rate.to_bits()
            && self.clip_gain.to_bits() == other.clip_gain.to_bits()
            && self.pitch_semitones.to_bits() == other.pitch_semitones.to_bits()
            && self.loop_count == other.loop_count
            && self.sync_group == other.sync_group
            && self.muted == other.muted
            && self.reverse == other.reverse
            && self.locked == other.locked
            && self.pitch_preserve_warp == other.pitch_preserve_warp
            && self.fade_in_shape == other.fade_in_shape
            && self.fade_out_shape == other.fade_out_shape
    }
}

/// Source frames consumed per project-timeline frame. The replace-audio
/// geometry, the split/trim mapping and the spectral-stretch decision all read
/// this one function, including the fallbacks for unset rates.
pub(crate) fn source_frames_per_timeline_frame(
    warp_ratio: f64,
    source_sample_rate: f64,
    timeline_sample_rate: f64,
) -> f64 {
    let source_rate = if source_sample_rate.is_finite() && source_sample_rate > 0.0 {
        source_sample_rate
    } else {
        timeline_sample_rate
    };
    let timeline_rate = if timeline_sample_rate.is_finite() && timeline_sample_rate > 0.0 {
        timeline_sample_rate
    } else {
        source_rate
    };
    let conversion = source_rate / timeline_rate;
    let effective = warp_ratio * conversion;
    if effective.is_finite() && effective > 0.0 {
        effective
    } else {
        warp_ratio
    }
}

impl HirariRegionState {
    pub(crate) fn source_frames_per_timeline_frame(&self) -> f64 {
        source_frames_per_timeline_frame(
            self.warp_ratio,
            self.source_sample_rate,
            self.timeline_sample_rate,
        )
    }
}

/// One reversible edit. The C++ host applies `HIRARI_REGION_EDIT_SCALAR` through
/// the track's scalar path and `HIRARI_REGION_EDIT_STATE` by replacing the
/// editable state and republishing (the same normalisation `addRegion` runs).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariRegionEditPayload {
    pub track_id: u32,
    pub region_id: u32,
    pub op: i32,
    /// Packed payload, or an owned note-table snapshot handle for
    /// `HIRARI_REGION_EDIT_NOTE_STORE`. The host takes ownership in that case.
    pub blob: *const u8,
    pub blob_len: usize,
    pub state: HirariRegionState,
    /// Comp-range batch flag; unused by the other ops.
    pub managed: bool,
    /// Region-table generation the payload was decided against; 0 skips the
    /// staleness check. Only the pitch commit reads it.
    pub generation: u64,
    /// Destination track for a cross-track region transfer.
    pub destination_track_id: u32,
}

// The payload only borrows a buffer (or hands over an opaque snapshot handle)
// for the duration of one host call; Rust never dereferences it.
unsafe impl Send for HirariRegionEditPayload {}
unsafe impl Sync for HirariRegionEditPayload {}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariRegionGroupMember {
    pub track_id: u32,
    pub region_id: u32,
    pub start: u64,
    pub base_start: u64,
    pub locked: bool,
}

pub type HirariRegionFindFn =
    unsafe extern "C" fn(*mut c_void, u32, u32, *mut HirariRegionState) -> bool;
pub type HirariRegionApplyFn =
    unsafe extern "C" fn(*mut c_void, *const HirariRegionEditPayload) -> bool;
pub type HirariRegionListGroupFn =
    unsafe extern "C" fn(*mut c_void, u32, *mut HirariRegionGroupMember, usize) -> usize;
/// Copies a region's warp markers into `out` and returns the total count. A
/// null or short buffer reports the count without writing, like the sync-group
/// listing.
pub type HirariRegionMarkersFn =
    unsafe extern "C" fn(*mut c_void, u32, u32, *mut HirariWarpMarker, usize) -> usize;
/// Copies a region's range edits into `out` and returns the total count, with
/// the same count-then-copy contract as the warp-marker listing.
pub type HirariRegionRangeEditsFn =
    unsafe extern "C" fn(*mut c_void, u32, u32, *mut NativeRangeEdit, usize) -> usize;
pub type HirariRegionNoteEditFn =
    unsafe extern "C" fn(*mut c_void, *mut HirariRegionVariAudioStore) -> bool;
pub type HirariRegionNoteEditHostFn =
    unsafe extern "C" fn(*mut c_void, u32, u32, *mut c_void, HirariRegionNoteEditFn) -> bool;
pub type HirariRegionRecordUndoFn = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const HirariRegionEditPayload,
    usize,
    *const HirariRegionEditPayload,
    usize,
    bool,
    bool,
) -> bool;
/// Copies the whole region (audio, history, note edits) into an owned host
/// handle, or returns null when the region does not exist.
pub type HirariRegionSnapshotFn = unsafe extern "C" fn(*mut c_void, u32, u32) -> *mut c_void;
/// Frees a handle from `HirariRegionSnapshotFn` that was never recorded.
pub type HirariRegionReleaseSnapshotFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
/// Retains a region's decoded audio in an immutable host handle so a worker
/// thread can read it after the control thread moves on. Null when the region
/// has no decoded audio.
pub type HirariRegionRetainAudioFn = unsafe extern "C" fn(*mut c_void, u32, u32) -> *mut c_void;
/// Reports a retained handle's channel count. With room in `out`, also writes
/// the channel pointers and the total sample count.
pub type HirariRegionAudioViewFn =
    unsafe extern "C" fn(*mut c_void, *mut *const f32, usize, *mut u64) -> u32;
/// Releases a handle from `HirariRegionRetainAudioFn`.
pub type HirariRegionReleaseAudioFn = unsafe extern "C" fn(*mut c_void);
/// Reports a track's region-table generation and published snapshot identity.
/// Returns false when the track is no longer part of the project.
pub type HirariRegionTrackTokenFn =
    unsafe extern "C" fn(*mut c_void, u32, *mut u64, *mut usize) -> bool;
/// Lists track ids in engine order. Reports the total even when `out` is short.
pub type HirariRegionListTracksFn = unsafe extern "C" fn(*mut c_void, *mut u32, usize) -> usize;
/// Lists one track's region ids in storage order.
pub type HirariRegionListRegionsFn =
    unsafe extern "C" fn(*mut c_void, u32, *mut u32, usize) -> usize;
/// Returns the Rust-owned tempo map handle.
pub type HirariRegionTempoStateFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
/// Returns the Rust-owned undo history handle.
pub type HirariRegionUndoStateFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
/// Returns the project timeline sample rate.
pub type HirariRegionSampleRateFn = unsafe extern "C" fn(*mut c_void) -> f64;
/// Copies a region's source path into `out` and returns its byte length. A
/// null or short buffer reports the length without writing.
pub type HirariRegionPathFn = unsafe extern "C" fn(*mut c_void, u32, u32, *mut u8, usize) -> usize;
/// Inserts a freshly decoded region under the id the caller allocated. The
/// audio handle is consumed on every path. Returns the new region id, or 0 on
/// failure.
pub type HirariRegionInsertFn = unsafe extern "C" fn(
    *mut c_void,
    u32,
    usize,
    *const u8,
    usize,
    u64,
    f64,
    f64,
    u64,
    u32,
    *mut c_void,
) -> u32;
/// Reports the live track's identity, or 0 when the id is not in the project.
pub type HirariRegionTrackIdentityFn = unsafe extern "C" fn(*mut c_void, u32) -> usize;
/// Retains a track in an owned handle so a worker can use it safely.
pub type HirariRegionRetainTrackFn = unsafe extern "C" fn(*mut c_void, u32) -> *mut c_void;
/// Releases a handle from `HirariRegionRetainTrackFn`.
pub type HirariRegionReleaseTrackFn = unsafe extern "C" fn(*mut c_void);
/// Starts F0 analysis ownership on a retained track.
pub type HirariRegionPitchBeginFn = unsafe extern "C" fn(*mut c_void) -> bool;
/// Ends F0 analysis ownership on a retained track.
pub type HirariRegionPitchFinishFn = unsafe extern "C" fn(*mut c_void);
/// Copies a region's note table from a retained track into an owned store.
pub type HirariRegionNoteSnapshotFn = unsafe extern "C" fn(*mut c_void, u32) -> *mut c_void;
/// Clones a region under the id the caller allocated, optionally replacing its
/// editable state first, and adds the copy. Returns the new id, or 0 on failure.
pub type HirariRegionCloneFn =
    unsafe extern "C" fn(*mut c_void, u32, u32, *const HirariRegionState, u32) -> u32;
/// Copies a region's comp ranges into `out` and reports the managed flag,
/// with the same count-then-copy contract as the range-edit listing.
pub type HirariRegionCompRangesFn =
    unsafe extern "C" fn(*mut c_void, u32, u32, *mut NativeCompRange, usize, *mut bool) -> usize;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct HirariRegionHostOps {
    pub find_region: Option<HirariRegionFindFn>,
    pub apply_edit: Option<HirariRegionApplyFn>,
    pub list_sync_group: Option<HirariRegionListGroupFn>,
    pub record_undo: Option<HirariRegionRecordUndoFn>,
    pub note_edit: Option<HirariRegionNoteEditHostFn>,
    pub snapshot_region: Option<HirariRegionSnapshotFn>,
    pub release_snapshot: Option<HirariRegionReleaseSnapshotFn>,
    pub warp_markers: Option<HirariRegionMarkersFn>,
    pub range_edits: Option<HirariRegionRangeEditsFn>,
    pub retain_audio: Option<HirariRegionRetainAudioFn>,
    pub audio_view: Option<HirariRegionAudioViewFn>,
    pub release_audio: Option<HirariRegionReleaseAudioFn>,
    pub track_token: Option<HirariRegionTrackTokenFn>,
    pub list_tracks: Option<HirariRegionListTracksFn>,
    pub list_regions: Option<HirariRegionListRegionsFn>,
    pub tempo_state: Option<HirariRegionTempoStateFn>,
    pub undo_state: Option<HirariRegionUndoStateFn>,
    pub sample_rate: Option<HirariRegionSampleRateFn>,
    pub region_path: Option<HirariRegionPathFn>,
    pub insert_region: Option<HirariRegionInsertFn>,
    /// Stable instance for jobs that cross a scheduling or decode boundary.
    pub track_identity: Option<HirariRegionTrackIdentityFn>,
    pub retain_track: Option<HirariRegionRetainTrackFn>,
    pub release_track: Option<HirariRegionReleaseTrackFn>,
    pub pitch_begin: Option<HirariRegionPitchBeginFn>,
    pub pitch_finish: Option<HirariRegionPitchFinishFn>,
    pub note_snapshot: Option<HirariRegionNoteSnapshotFn>,
    pub clone_region: Option<HirariRegionCloneFn>,
    pub comp_ranges: Option<HirariRegionCompRangesFn>,
}

// The table only holds function pointers supplied by the native engine; it
// carries no data the Rust side mutates.
unsafe impl Send for HirariRegionHostOps {}
unsafe impl Sync for HirariRegionHostOps {}

static HOST_OPS: OnceLock<Mutex<Option<HirariRegionHostOps>>> = OnceLock::new();

pub(crate) fn host_ops() -> Option<HirariRegionHostOps> {
    let slot = HOST_OPS.get()?;
    let guard = match slot.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            log::warn!("region edit host ops lock poisoned; recovering installed ops");
            poisoned.into_inner()
        }
    };
    *guard
}

/// The graph lock keeps the address used as the store key live through the
/// operation, even if a concurrent stop reclaims detached tracks.
fn with_track_store<T>(host: *mut c_void, track_id: u32, read: impl FnOnce(*mut c_void) -> T) -> T {
    let session = crate::track_session::TrackSession::open(host, track_id);
    read(
        session
            .as_ref()
            .map_or(ptr::null_mut(), |track| track.track()),
    )
}

extern "C" fn store_find(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    out: *mut HirariRegionState,
) -> bool {
    with_track_store(host, track_id, |key| unsafe {
        crate::region_store::hirari_region_store_find(key, region_id, out)
    })
}

extern "C" fn store_apply_edit(host: *mut c_void, payload: *const HirariRegionEditPayload) -> bool {
    let Some(edit) = (unsafe { payload.as_ref() }) else {
        return false;
    };
    let Some(_graph) = crate::track_session::GraphLock::acquire(host) else {
        return false;
    };
    let key = unsafe { crate::track_session::find(host, edit.track_id) };
    if edit.op == HIRARI_REGION_EDIT_TRANSFER {
        let destination = unsafe { crate::track_session::find(host, edit.destination_track_id) };
        return crate::region_store::transfer_region(host, key, destination, edit);
    }
    unsafe { crate::region_store::hirari_region_store_apply_edit(host, key, payload) }
}

pub(crate) fn transfer_region(
    host: *mut c_void,
    source_id: u32,
    destination_id: u32,
    region_id: u32,
    start: u64,
) -> bool {
    let Some(ops) = host_ops() else {
        return false;
    };
    let (Some(find), Some(apply)) = (ops.find_region, ops.apply_edit) else {
        return false;
    };
    let mut before = HirariRegionState::default();
    if !unsafe { find(host, source_id, region_id, &mut before) }
        || before.locked
        || before.sync_group != 0
    {
        return false;
    }
    let after = if before.start == start {
        before
    } else {
        let Some(state) = comp_edits::moved_region_state(before, start) else {
            return false;
        };
        state
    };
    let redo = HirariRegionEditPayload {
        destination_track_id: destination_id,
        ..state_payload(source_id, region_id, HIRARI_REGION_EDIT_TRANSFER, after)
    };
    let undo = HirariRegionEditPayload {
        destination_track_id: source_id,
        ..state_payload(
            destination_id,
            region_id,
            HIRARI_REGION_EDIT_TRANSFER,
            before,
        )
    };
    if !unsafe { apply(host, &redo) } {
        return false;
    }
    if !record(
        &ops,
        host,
        b"Move Region Between Tracks\0",
        &[undo],
        &[redo],
        false,
    ) {
        let _ = unsafe { apply(host, &undo) };
        return false;
    }
    true
}

extern "C" fn store_list_sync_group(
    host: *mut c_void,
    group: u32,
    out: *mut HirariRegionGroupMember,
    capacity: usize,
) -> usize {
    unsafe { crate::region_store::hirari_region_store_list_sync_group(host, group, out, capacity) }
}

extern "C" fn store_note_edit(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    context: *mut c_void,
    mutate: HirariRegionNoteEditFn,
) -> bool {
    with_track_store(host, track_id, |key| unsafe {
        crate::region_store::hirari_region_store_note_edit(key, region_id, context, mutate)
    })
}

extern "C" fn store_snapshot_region(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> *mut c_void {
    with_track_store(host, track_id, |key| {
        crate::region_store::hirari_region_store_snapshot_region(key, region_id)
    })
}

extern "C" fn store_release_snapshot(_host: *mut c_void, handle: *mut c_void) {
    unsafe { crate::region_store::hirari_region_store_release_snapshot(handle) };
}

extern "C" fn store_warp_markers(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    out: *mut crate::region_warp::HirariWarpMarker,
    capacity: usize,
) -> usize {
    with_track_store(host, track_id, |key| unsafe {
        crate::region_store::hirari_region_store_warp_markers(key, region_id, out, capacity)
    })
}

extern "C" fn store_range_edits(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    out: *mut crate::region_processing::NativeRangeEdit,
    capacity: usize,
) -> usize {
    with_track_store(host, track_id, |key| unsafe {
        crate::region_store::hirari_region_store_range_edits(key, region_id, out, capacity)
    })
}

extern "C" fn store_comp_ranges(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    out: *mut crate::region_comp_ranges::NativeCompRange,
    capacity: usize,
    managed: *mut bool,
) -> usize {
    with_track_store(host, track_id, |key| unsafe {
        crate::region_store::hirari_region_store_comp_ranges(key, region_id, out, capacity, managed)
    })
}

extern "C" fn store_retain_audio(host: *mut c_void, track_id: u32, region_id: u32) -> *mut c_void {
    with_track_store(host, track_id, |key| {
        crate::region_store::hirari_region_store_retain_audio(key, region_id)
    })
}

extern "C" fn store_track_token(
    host: *mut c_void,
    track_id: u32,
    generation: *mut u64,
    snapshot: *mut usize,
) -> bool {
    with_track_store(host, track_id, |key| unsafe {
        crate::region_store::hirari_region_store_track_token(key, generation, snapshot)
    })
}

/// Lists a track's region ids for the host tables that address tracks by id.
#[no_mangle]
pub unsafe extern "C" fn hirari_region_store_list_regions(
    host: *mut c_void,
    track_id: u32,
    out: *mut u32,
    capacity: usize,
) -> usize {
    with_track_store(host, track_id, |key| {
        crate::region_store::hirari_region_store_list_track_regions(key, out, capacity)
    })
}

extern "C" fn store_region_path(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    out: *mut u8,
    capacity: usize,
) -> usize {
    with_track_store(host, track_id, |key| unsafe {
        crate::region_store::hirari_region_store_region_path(key, region_id, out, capacity)
    })
}

extern "C" fn store_insert_region(
    host: *mut c_void,
    track_id: u32,
    expected: usize,
    path: *const u8,
    length: usize,
    start: u64,
    source_rate: f64,
    timeline_rate: f64,
    duration: u64,
    region_id: u32,
    audio: *mut c_void,
) -> u32 {
    // Keep the graph locked from resolving the instance to inserting into
    // its store. A late decode must never commit into a detached track.
    with_track_store(host, track_id, |mut track| unsafe {
        if expected == 0 || crate::engine_track::track_instance(track) != expected {
            // The store also releases the incoming audio on rejection.
            track = ptr::null_mut();
        }
        crate::region_store::hirari_region_store_insert_region(
            track,
            path,
            length,
            start,
            source_rate,
            timeline_rate,
            duration,
            region_id,
            audio,
        )
    })
}

/// Inserts a video region (null audio) under a caller-allocated id,
/// guarded by the same track-identity check as the audio insert.
pub(crate) fn insert_video_region(
    host: *mut c_void,
    track_id: u32,
    expected: usize,
    path: &[u8],
    start: u64,
    source_rate: f64,
    timeline_rate: f64,
    length: u64,
    source_length: u64,
    region_id: u32,
) -> u32 {
    with_track_store(host, track_id, |mut track| unsafe {
        if expected == 0 || crate::engine_track::track_instance(track) != expected {
            track = ptr::null_mut();
        }
        crate::region_store::hirari_region_store_insert_video_region(
            track,
            path.as_ptr(),
            path.len(),
            start,
            source_rate,
            timeline_rate,
            length,
            source_length,
            region_id,
        )
    })
}

extern "C" fn store_clone_region(
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    state: *const HirariRegionState,
    new_id: u32,
) -> u32 {
    with_track_store(host, track_id, |key| unsafe {
        crate::region_store::hirari_region_store_clone_region(key, region_id, state, new_id)
    })
}

/// Installs the native host callbacks. Passing null clears them.
///
/// The region-data callbacks are answered by the Rust region store
/// (`region_store.rs`); the host table only supplies the callbacks that need
/// the native engine — decoded-buffer access, track listing, tempo, undo state
/// and media decoding.
#[no_mangle]
pub unsafe extern "C" fn hirari_region_host_install(ops: *const HirariRegionHostOps) {
    let slot = HOST_OPS.get_or_init(|| Mutex::new(None));
    let value = if ops.is_null() {
        None
    } else {
        let mut ops = unsafe { ptr::read(ops) };
        if crate::region_store::region_data_installed() {
            ops.find_region = Some(store_find);
            ops.apply_edit = Some(store_apply_edit);
            ops.list_sync_group = Some(store_list_sync_group);
            ops.note_edit = Some(store_note_edit);
            ops.snapshot_region = Some(store_snapshot_region);
            ops.release_snapshot = Some(store_release_snapshot);
            ops.warp_markers = Some(store_warp_markers);
            ops.range_edits = Some(store_range_edits);
            ops.comp_ranges = Some(store_comp_ranges);
            ops.retain_audio = Some(store_retain_audio);
            ops.track_token = Some(store_track_token);
            ops.list_regions = Some(hirari_region_store_list_regions);
            ops.region_path = Some(store_region_path);
            ops.insert_region = Some(store_insert_region);
            ops.clone_region = Some(store_clone_region);
        }
        Some(ops)
    };
    match slot.lock() {
        Ok(mut guard) => *guard = value,
        Err(poisoned) => {
            log::warn!("region edit host ops lock poisoned; recovering to install ops");
            *poisoned.into_inner() = value;
        }
    }
}

#[path = "region_scalar_core.rs"]
mod scalar_core;
pub(in crate::region_edit_host) use scalar_core::*;

fn state_with_geometry(
    state: HirariRegionState,
    geometry: &NativeRegionGeometry,
) -> HirariRegionState {
    let mut after = state;
    after.start = geometry.start;
    after.len = geometry.length;
    after.source_offset = geometry.source_offset;
    after.source_length = geometry.source_length;
    after.fade_in_samples = geometry.fade_in;
    after.fade_out_samples = geometry.fade_out;
    after.warp_ratio = geometry.warp_ratio;
    after
}

#[path = "region_warp_markers_core.rs"]
mod warp_markers_core;
pub(crate) use warp_markers_core::*;

fn geometry_payload(
    track_id: u32,
    region_id: u32,
    state: HirariRegionState,
    markers: &[HirariWarpMarker],
) -> HirariRegionEditPayload {
    HirariRegionEditPayload {
        track_id,
        region_id,
        op: HIRARI_REGION_EDIT_GEOMETRY,
        blob: if markers.is_empty() {
            ptr::null()
        } else {
            markers.as_ptr().cast()
        },
        blob_len: std::mem::size_of_val(markers),
        state,
        ..Default::default()
    }
}

/// Applies a validated geometry result and records one marker-aware undo entry.
fn commit_geometry(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
    before: HirariRegionState,
    geometry: NativeRegionGeometry,
    name: &[u8],
) -> bool {
    let Some(apply) = ops.apply_edit else {
        return false;
    };
    let Some(markers) = warp_markers_of(ops, host, track_id, region_id) else {
        return false;
    };
    let after = state_with_geometry(before, &geometry);
    let undo = geometry_payload(track_id, region_id, before, &markers);
    let redo = geometry_payload(track_id, region_id, after, &[]);
    if !unsafe { apply(host, &redo) } {
        return false;
    }
    record(ops, host, name, &[undo], &[redo], false);
    true
}

#[path = "region_geometry_edits.rs"]
mod geometry_edits;
pub use geometry_edits::*;

#[path = "region_comp_edits.rs"]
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

#[path = "region_audio_replace_edits.rs"]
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

#[path = "region_edit_host_notes.rs"]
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
#[path = "region_edit_host_tests.rs"]
mod tests;

#[path = "region_split_host.rs"]
mod split_host;
#[cfg(test)]
pub(in crate::region_edit_host) use split_host::*;
pub use split_host::{hirari_region_duplicate, hirari_region_split};
