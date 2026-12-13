//! Transport, preview and VCA assignment served straight from the Rust-owned
//! stores. The deleted C++ `HirariUnifiedEngine` methods were one-line
//! forwarders onto this engine-block store, plus the stop-time quiescence the
//! device callback needs: drain the in-flight callbacks, then release each
//! track's retired region and freeze buffers on the control thread.

use crate::audio_driver_host;
use crate::engine_block_host::{self, hirari_engine_block_track_table};
use crate::engine_track_table;
use crate::realtime_vca_manager::hirari_vca_assign_track;
use crate::region_store;
use crate::track_session::{self, TrackSession};
use crate::AudioEngine;
use crate::HirariUnifiedEngine;
use std::ffi::c_void;

fn block(core: &HirariUnifiedEngine) -> *mut c_void {
    core.engine_block_state() as *mut c_void
}

fn address(core: &HirariUnifiedEngine) -> *mut c_void {
    core as *const HirariUnifiedEngine as *mut c_void
}

fn sampler(core: &HirariUnifiedEngine) -> *mut c_void {
    core.preview_sampler() as *mut c_void
}

pub fn is_playing(core: &HirariUnifiedEngine) -> bool {
    unsafe { engine_block_host::hirari_engine_block_is_playing(block(core) as *const c_void) != 0 }
}

/// The audio-range overflow flag published by the block's render gate.
pub fn range_overflowed(core: &HirariUnifiedEngine) -> bool {
    unsafe {
        engine_block_host::hirari_engine_block_range_overflowed(block(core) as *const c_void) != 0
    }
}

pub fn playhead(core: &HirariUnifiedEngine) -> u64 {
    unsafe { engine_block_host::hirari_engine_block_playhead(block(core) as *const c_void) }
}

pub fn set_playhead(core: &HirariUnifiedEngine, pos: u64) {
    unsafe { engine_block_host::hirari_engine_block_set_playhead(block(core), pos) };
}

pub fn loop_enabled(core: &HirariUnifiedEngine) -> bool {
    unsafe {
        engine_block_host::hirari_engine_block_loop_enabled(block(core) as *const c_void) != 0
    }
}

pub fn set_loop(core: &HirariUnifiedEngine, enabled: bool) {
    unsafe {
        engine_block_host::hirari_engine_block_set_loop(block(core), u8::from(enabled));
    }
}

pub fn cycle_start(core: &HirariUnifiedEngine) -> u64 {
    unsafe { engine_block_host::hirari_engine_block_cycle_start(block(core) as *const c_void) }
}

pub fn cycle_end(core: &HirariUnifiedEngine) -> u64 {
    unsafe { engine_block_host::hirari_engine_block_cycle_end(block(core) as *const c_void) }
}

pub fn set_cycle_range(
    core: &HirariUnifiedEngine,
    start_sample: u64,
    end_sample: u64,
    enabled: bool,
) -> bool {
    unsafe {
        engine_block_host::hirari_engine_block_set_cycle(
            block(core),
            start_sample,
            end_sample,
            u8::from(enabled),
        ) != 0
    }
}

/// Publishes authored repeat sections (batch 574) for
/// realtime transport jumps. Returns how many were stored
/// (capped by the block window; see
/// `hirari_engine_block_set_repeat_sections`).
pub fn set_repeat_sections(core: &HirariUnifiedEngine, sections: &[(u64, u64)]) -> usize {
    let starts: Vec<u64> = sections.iter().map(|(start, _)| *start).collect();
    let ends: Vec<u64> = sections.iter().map(|(_, end)| *end).collect();
    unsafe {
        engine_block_host::hirari_engine_block_set_repeat_sections(
            block(core),
            starts.as_ptr(),
            ends.as_ptr(),
            sections.len() as u32,
        ) as usize
    }
}

pub fn set_test_tone(core: &HirariUnifiedEngine, enabled: bool) {
    unsafe {
        engine_block_host::hirari_engine_block_set_test_tone(block(core), u8::from(enabled));
    }
}

pub fn is_test_tone_enabled(core: &HirariUnifiedEngine) -> bool {
    unsafe { engine_block_host::hirari_engine_block_is_test_tone(block(core)) }
}

/// Control-thread quiescence: the deleted C++ join yielded until the device
/// callback retired its in-flight count; the engine still owns that counter.
fn join_audio_callbacks(core: &HirariUnifiedEngine) {
    core.join_audio_callbacks();
}

/// Reclaims retired audio only after blocking both device and offline reads.
fn reclaim_audio_after_stop(host: *mut c_void, block: *mut c_void) {
    let bounce =
        crate::engine_session::handle_of_host(host, crate::engine_session::H_BOUNCE_SESSION);
    let reservation =
        crate::bounce_driver::bounce_session(bounce).and_then(|session| session.reserve_freeze());
    unsafe { engine_block_host::hirari_engine_block_join_callbacks(block) };
    // Recording or render ownership can keep reading retired audio. A
    // subsequent stop or freeze operation can safely collect those buffers.
    let Some(_reservation) = reservation else {
        return;
    };
    let _guard = match track_session::GraphLock::acquire(host) {
        Some(guard) => guard,
        None => return,
    };
    let preview =
        crate::engine_session::handle_of_host(host, crate::engine_session::H_PREVIEW_SAMPLER);
    if !preview.is_null() {
        unsafe { crate::preview_sampler::hirari_preview_sampler_reclaim(preview) };
    }
    let table = unsafe { hirari_engine_block_track_table(block) };
    if table.is_null() {
        return;
    }
    let count = unsafe { engine_track_table::hirari_engine_track_count(table) };
    let pointers = unsafe { engine_track_table::hirari_engine_track_ptrs(table) };
    if pointers.is_null() {
        return;
    }
    // SAFETY: the table's buffer holds `count` entries while its lock is held.
    for &track in unsafe { std::slice::from_raw_parts(pointers, count) } {
        if !track.is_null() {
            region_store::hirari_region_store_trim_retired(track);
            unsafe {
                let frozen = crate::engine_track::hirari_track_storage(
                    track,
                    crate::engine_track::STORAGE_FROZEN,
                );
                crate::track_frozen_store::hirari_track_frozen_store_retire(frozen);
            }
        }
    }
    let retired = unsafe { engine_track_table::take_retired_tracks(table) };
    drop(_guard);
    drop(_reservation);
    // Plug-in and media destruction must run without the graph lock or
    // blocking device callbacks. History may still own some of these tracks.
    drop(retired);
}

/// The transport stop for a caller that holds only the engine address: the
/// project-load session runs on the control thread and has no cxx reference to
/// the engine object, only the host pointer its entry point was given.
pub fn stop_at_host(host: *mut c_void) {
    let block = crate::engine_session::handle_of_host(host, crate::engine_session::H_ENGINE_BLOCK);
    if block.is_null() {
        return;
    }
    unsafe { engine_block_host::hirari_engine_block_set_playing(block, 0) };
    reclaim_audio_after_stop(host, block);
}

/// Transport start/stop. Starting is gated on the driver actually running:
/// playing into a dead device would advance the timeline with nobody hearing
/// it. Stopping joins the callback, then trims the retired generations.
pub fn try_set_playing(engine: &AudioEngine, core: &HirariUnifiedEngine, playing: bool) -> bool {
    if playing
        && !audio_driver_host::hirari_audio_driver_host_is_running(
            engine.audio_driver_host() as *mut c_void
        )
    {
        return false;
    }
    if playing {
        unsafe { engine_block_host::hirari_engine_block_set_playing(block(core), 1) };
    } else {
        stop_at_host(address(core));
    }
    true
}

pub fn set_playing(engine: &AudioEngine, core: &HirariUnifiedEngine, playing: bool) {
    let _ = try_set_playing(engine, core, playing);
}

/// Swaps the preview-sampler buffer. Retired generations are reclaimed only
/// while the callback is quiescent, so a running preview never has its buffer
/// freed underneath it.
pub fn set_preview_sample(core: &HirariUnifiedEngine, samples: &[f32], source_rate: f64) {
    if samples.is_empty() || !source_rate.is_finite() || source_rate <= 0.0 {
        clear_preview_sample(core);
        return;
    }
    if !is_playing(core) {
        unsafe { crate::preview_sampler::hirari_preview_sampler_clear(sampler(core)) };
        join_audio_callbacks(core);
        unsafe { crate::preview_sampler::hirari_preview_sampler_reclaim(sampler(core)) };
    }
    unsafe {
        crate::preview_sampler::hirari_preview_sampler_set(
            sampler(core),
            samples.as_ptr(),
            samples.len(),
            source_rate,
        );
    }
}

pub fn clear_preview_sample(core: &HirariUnifiedEngine) {
    unsafe { crate::preview_sampler::hirari_preview_sampler_clear(sampler(core)) };
    if !is_playing(core) {
        join_audio_callbacks(core);
        unsafe { crate::preview_sampler::hirari_preview_sampler_reclaim(sampler(core)) };
    }
}

/// A track must exist live in the graph before the Rust VCA manager records
/// the assignment; id 0 on either side is never a valid pairing.
pub fn assign_track_to_vca(core: &HirariUnifiedEngine, track_id: u32, group_id: u32) -> bool {
    if track_id == 0 || group_id == 0 {
        return false;
    }
    TrackSession::open(address(core), track_id).is_some() && {
        hirari_vca_assign_track(track_id, group_id)
    }
}
