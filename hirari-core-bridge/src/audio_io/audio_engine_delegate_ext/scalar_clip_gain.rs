
use std::ffi::c_void;

use crate::{
    control_edit_host, layout_gather, plugin_edit_host, plugin_sandbox_maintenance,
    region_edit_host, region_jobs,
};

use crate::realtime_vca_manager::{
    hirari_vca_add_group, hirari_vca_clear, hirari_vca_get_cumulative_gain,
    hirari_vca_resolve_hierarchy, hirari_vca_snapshot_json,
};
use crate::region_alignment::HirariRegionAlignmentTargetId;
use crate::region_audio::{
    hirari_float_buffer_data, hirari_float_buffer_destroy, hirari_float_buffer_len,
    hirari_region_audio_channel_count, hirari_region_audio_interleaved_range,
    hirari_region_source_frame_count, hirari_region_source_sample_rate, hirari_region_waveform,
};
use crate::region_time_jobs::{hirari_region_finalize_quantize, hirari_region_quantize_status};
use crate::routing_edit_host::{
    hirari_routing_edit_set_feedback_route, hirari_routing_edit_set_phase_invert,
    hirari_routing_edit_set_route, hirari_routing_edit_set_route_gain,
    hirari_routing_edit_set_send_route, hirari_routing_edit_set_sidechain_link,
    hirari_routing_edit_set_track_armed, hirari_routing_edit_set_track_delay_samples,
};
use crate::track_edit_host::{
    hirari_track_add, hirari_track_duplicate, hirari_track_move, hirari_track_remove,
};
use crate::undo_edit_host::hirari_engine_sync_structural_changes;

// Scalar field ids shared with the C++ mirror in rust_ffi.hpp.
const SCALAR_CLIP_GAIN: i32 = 1;
const SCALAR_MUTED: i32 = 2;
const SCALAR_LOCKED: i32 = 8;
const SCALAR_REVERSE: i32 = 3;
const SCALAR_PITCH_SEMITONES: i32 = 4;
const SCALAR_LOOP_COUNT: i32 = 5;
const SCALAR_SYNC_GROUP: i32 = 6;
const SCALAR_FADES: i32 = 7;
const SCALAR_FADE_SHAPES: i32 = 10;
const SCALAR_PITCH_PRESERVE_WARP: i32 = 9;

fn core_mut(engine: &crate::AudioEngine) -> *mut crate::HirariUnifiedEngine {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    core as *mut crate::HirariUnifiedEngine
}

/// # Safety
/// `engine` must own a live unified engine (every `AudioEngine` does for its
/// whole lifetime) and the caller must have exclusive control-plane access:
/// this hands out a mutable view without proving exclusivity, so two overlapping
/// calls would alias. The engine is `!Send`/`!Sync` and every caller runs on the
/// session's owning thread; the audio callback reaches the graph through its
/// own driver-host pointer and never through this helper.
#[allow(clippy::mut_from_ref)]
unsafe fn pinned(engine: &crate::AudioEngine) -> core::pin::Pin<&mut crate::HirariUnifiedEngine> {
    unsafe { core::pin::Pin::new_unchecked(&mut *core_mut(engine)) }
}

pub(crate) fn host(engine: &crate::AudioEngine) -> *mut c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    core as *mut c_void
}

/// Address of the Rust driver host the engine constructed, for the reads in
/// `audio_driver_view`. Zero means no host -- off macOS there is never one, and
/// on macOS it is the absent host the deleted C++ null guards named.
pub(crate) fn driver_host(engine: &crate::AudioEngine) -> usize {
    engine.audio_driver_host()
}

fn learn_state(engine: &crate::AudioEngine) -> *const c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).midi_learn_state() as *const c_void }
}

fn preview_state(engine: &crate::AudioEngine) -> *mut c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).preview_synth_state() as *mut c_void }
}

fn pdc_state(engine: &crate::AudioEngine) -> *const c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).pdc_state() as *const c_void }
}

fn preview_sampler(engine: &crate::AudioEngine) -> *const c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).preview_sampler() as *const c_void }
}

fn metronome(engine: &crate::AudioEngine) -> *mut c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).metronome_state() as *mut c_void }
}

fn routing_engine(engine: &crate::AudioEngine) -> *const c_void {
    let core: *const crate::HirariUnifiedEngine = crate::get_unified_engine(engine);
    unsafe { (*core).routing_engine_state() as *const c_void }
}

fn bytes(text: &str) -> *const u8 {
    text.as_ptr()
}include!("add_track.rs");
include!("shift_region_audio_note_segment_formant.rs");
include!("smooth_region_audio_note_selected_pitch.rs");


/// Rust hands out owned float buffers; copying and releasing one here keeps the
/// single decoder path in Rust instead of keeping a C++ mirror of it.
#[path = "../audio_engine_delegate_mixer_ext.rs"]
mod mixer_ext;
