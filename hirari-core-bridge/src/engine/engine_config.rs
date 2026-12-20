//! The device-config transaction is Rust-owned.
//!
//! What used to be three C++ facade methods (`apply_config`, `apply_config_locked`,
//! `try_apply_config`), a `select_audio_device` forwarder, an `EngineConfig` struct
//! and the engine's `apply_config` relay is one policy here: the format bounds from
//! `audio_config_rules`, the play-state gate read straight from the engine-block
//! store, the driver reconfigure or the detached-graph prepare, and the generation
//! check that tells a caller whether the transaction actually landed. The only C++
//! piece left is the session mutex this module locks around a transaction, because
//! the destructor, shutdown and reconnect paths on that side take the same lock.

use std::os::raw::c_void;

use crate::audio_config_rules::apply_config_valid;
use crate::audio_device_mode::hirari_native_test_isolation;
#[cfg(not(target_os = "linux"))]
use crate::audio_driver_host::{
    hirari_audio_driver_host_buffer_size, hirari_audio_driver_host_sample_rate,
};
use crate::audio_driver_host::{
    hirari_audio_driver_host_is_running, hirari_audio_driver_host_select_device,
};
use crate::engine_block_host::{
    hirari_engine_block_device_block_frames, hirari_engine_block_generation,
    hirari_engine_block_is_playing,
};
use crate::tempo::hirari_tempo_map_set_current_bpm;

/// Outcome of one configuration transaction. `Applied` means the requested
/// format landed and is observable at a new generation; `Rejected` means the
/// request was refused before preparation (invalid format, playing transport,
/// or a running driver host that would not reconfigure); `PrepareFailed`
/// means the detached graph preparation itself failed, so the caller can
/// distinguish a retryable preparation failure from a plain rejection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyConfigOutcome {
    Applied,
    Rejected,
    PrepareFailed,
}

/// Holds the session lock for one configuration transaction. Two UI or CLI
/// callers must never interleave a device reconfigure with a second prepare, or
/// the published generation describes neither request.
struct ConfigLock<'a>(#[allow(dead_code)] parking_lot::MutexGuard<'a, ()>);

impl<'a> ConfigLock<'a> {
    fn new(engine: &'a crate::AudioEngine) -> ConfigLock<'a> {
        ConfigLock(engine.config_guard())
    }
}

fn driver_host(engine: &crate::AudioEngine) -> *mut c_void {
    engine.audio_driver_host() as *mut c_void
}

/// The engine-block handle is zero exactly when this session owns no graph, which
/// is the guard the deleted C++ `!m_engine` checks made.
fn block_state(engine: &crate::AudioEngine) -> *const c_void {
    engine.engine_block_state() as *const c_void
}

/// The device block length the graph is prepared for, read from the store the
/// engine itself prepares: the deleted C++ accessor only relayed this value.
pub fn block_frames(engine: &crate::AudioEngine) -> u32 {
    let block = block_state(engine);
    if block.is_null() {
        return 0;
    }
    unsafe { hirari_engine_block_device_block_frames(block) }
}

fn generation(engine: &crate::AudioEngine) -> u64 {
    let block = block_state(engine);
    if block.is_null() {
        return 0;
    }
    unsafe { hirari_engine_block_generation(block) }
}

fn tempo_state(engine: &crate::AudioEngine) -> *mut c_void {
    engine.tempo_state() as *mut c_void
}

/// Mutable pinned view of the session engine. The wrapper owns exactly one engine
/// object for its whole lifetime and never moves it, so pinning is stable.
///
/// # Safety
/// Same contract as [`crate::audio_engine_delegate_ext::pinned`]: the caller must
/// hold exclusive control-plane access to the engine. Config transactions take
/// `config_lock` first, so only one runs at a time and no audio callback runs
/// during the quiesce/prepare sequence.
#[allow(clippy::mut_from_ref)]
unsafe fn pinned_core(
    engine: &crate::AudioEngine,
) -> core::pin::Pin<&mut crate::HirariUnifiedEngine> {
    unsafe {
        core::pin::Pin::new_unchecked(
            &mut *(crate::audio_engine_delegate_ext::host(engine)
                as *mut crate::HirariUnifiedEngine),
        )
    }
}

/// Rebuilds the graph at the format the device negotiated. Device selection has to
/// run the same quiesce/prepare sequence as any other reconfiguration, so the
/// sequence lives here once instead of in a per-driver-branch copy. The tempo map
/// keeps its current tempo; only the format changes.
#[cfg(not(target_os = "linux"))]
fn apply_negotiated_driver_config(engine: &crate::AudioEngine) -> bool {
    let host = driver_host(engine);
    if host.is_null() || block_state(engine).is_null() {
        return false;
    }
    engine.get_core().join_audio_callbacks();
    // The engine prepared its buffers from an integral rate, so the truncated
    // driver rate is what the graph sees.
    let sample_rate = f64::from(hirari_audio_driver_host_sample_rate(host) as u32);
    let block_size = hirari_audio_driver_host_buffer_size(host);
    unsafe { pinned_core(engine) }.prepare_to_play(sample_rate, block_size)
}

/// The transaction itself. Returns whether the requested format was applied; a
/// running device host is rebuilt together with the graph so the callback can never
/// keep the previous format, and an engine that owns no running device (CLI renders,
/// automation, isolated tests, a platform with no backend) has nothing to
/// reconfigure, so its detached graph is prepared directly.
fn apply_config_locked(engine: &crate::AudioEngine, tempo: f32, sr: u32, bs: u32) -> bool {
    apply_config_locked_outcome(engine, tempo, sr, bs) == ApplyConfigOutcome::Applied
}

fn apply_config_locked_outcome(
    engine: &crate::AudioEngine,
    tempo: f32,
    sr: u32,
    bs: u32,
) -> ApplyConfigOutcome {
    let block = block_state(engine);
    if block.is_null() || !apply_config_valid(tempo, f64::from(sr), bs) {
        return ApplyConfigOutcome::Rejected;
    }
    // A configuration transition is a stop-the-world control operation. Do not
    // silently stop a live transport here: callers must perform the explicit
    // transport transition first, and this check runs while the session lock is
    // held so a concurrent start cannot slip between the UI preflight and the
    // driver reconfiguration.
    if unsafe { hirari_engine_block_is_playing(block) } != 0 {
        return ApplyConfigOutcome::Rejected;
    }
    let host = driver_host(engine);
    if !hirari_native_test_isolation() && hirari_audio_driver_host_is_running(host) {
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        return if crate::audio_driver_host::hirari_audio_driver_host_reconfigure(
            host,
            f64::from(sr),
            bs,
        ) {
            ApplyConfigOutcome::Applied
        } else {
            ApplyConfigOutcome::Rejected
        };
        #[cfg(target_os = "linux")]
        return if crate::audio_driver_host::linux::configure_processing(host as usize, sr, || {
            prepare_engine(engine, tempo, sr, bs)
        }) {
            ApplyConfigOutcome::Applied
        } else {
            ApplyConfigOutcome::Rejected
        };
        #[cfg(target_os = "windows")]
        return if crate::audio_driver_host::win_asio::configure_processing(
            host as usize,
            f64::from(sr),
            bs,
            || prepare_engine(engine, tempo, sr, bs),
        ) {
            ApplyConfigOutcome::Applied
        } else {
            ApplyConfigOutcome::Rejected
        };
    }
    if prepare_engine(engine, tempo, sr, bs) {
        ApplyConfigOutcome::Applied
    } else {
        ApplyConfigOutcome::PrepareFailed
    }
}

fn prepare_engine(
    engine: &crate::AudioEngine,
    tempo: f32,
    sample_rate: u32,
    block_size: u32,
) -> bool {
    engine.get_core().join_audio_callbacks();
    unsafe { hirari_tempo_map_set_current_bpm(tempo_state(engine), tempo) };
    unsafe { pinned_core(engine) }.prepare_to_play(f64::from(sample_rate), block_size)
}

/// The void entry point every caller that does not need the outcome uses. Invalid
/// requests quiesce nothing and advance no generation.
pub fn apply_config(engine: &crate::AudioEngine, tempo: f32, sr: u32, bs: u32) {
    let _lock = ConfigLock::new(engine);
    let _ = apply_config_locked(engine, tempo, sr, bs);
}

/// The reporting entry point: the transaction must both land and be observable as a
/// new generation at the requested format. There is no separate device-reconciliation
/// step, because `apply_config_locked` already rebuilds a running host with the graph.
pub fn try_apply_config_outcome(
    engine: &crate::AudioEngine,
    tempo: f32,
    sr: u32,
    bs: u32,
) -> ApplyConfigOutcome {
    let core = engine.get_core();
    if block_state(engine).is_null() || !apply_config_valid(tempo, f64::from(sr), bs) {
        return ApplyConfigOutcome::Rejected;
    }
    let _lock = ConfigLock::new(engine);
    let before = generation(engine);
    match apply_config_locked_outcome(engine, tempo, sr, bs) {
        ApplyConfigOutcome::Applied => {
            if generation(engine) != before
                && (core.get_sample_rate() - f64::from(sr)).abs() < 0.5
                && block_frames(engine) == bs
            {
                ApplyConfigOutcome::Applied
            } else {
                ApplyConfigOutcome::Rejected
            }
        }
        outcome => outcome,
    }
}

pub fn try_apply_config(engine: &crate::AudioEngine, tempo: f32, sr: u32, bs: u32) -> bool {
    try_apply_config_outcome(engine, tempo, sr, bs) == ApplyConfigOutcome::Applied
}

/// Selects a device and applies the format it negotiated as one answer, then checks
/// that the graph really ended up at that format.
pub fn select_audio_device(
    engine: &crate::AudioEngine,
    device_id: u32,
    sample_rate: f64,
    buffer_size: u32,
) -> bool {
    let host = driver_host(engine);
    if host.is_null() || block_state(engine).is_null() {
        return false;
    }
    if !hirari_audio_driver_host_select_device(host, device_id, sample_rate, buffer_size)
        || !hirari_audio_driver_host_is_running(host)
    {
        return false;
    }
    #[cfg(target_os = "linux")]
    return try_apply_config(engine, engine.get_tempo(), sample_rate as u32, buffer_size);

    #[cfg(not(target_os = "linux"))]
    {
        apply_negotiated_driver_config(engine)
            && (engine.get_core().get_sample_rate() - sample_rate).abs() < 0.5
            && block_frames(engine) == hirari_audio_driver_host_buffer_size(host)
    }
}

impl crate::AudioEngine {
    pub fn apply_config(&self, tempo: f32, sr: u32, bs: u32) {
        apply_config(self, tempo, sr, bs);
    }

    pub fn try_apply_config(&self, tempo: f32, sr: u32, bs: u32) -> bool {
        try_apply_config(self, tempo, sr, bs)
    }

    pub fn try_apply_config_outcome(&self, tempo: f32, sr: u32, bs: u32) -> ApplyConfigOutcome {
        try_apply_config_outcome(self, tempo, sr, bs)
    }

    pub fn select_audio_device(&self, device_id: u32, sample_rate: f64, buffer_size: u32) -> bool {
        select_audio_device(self, device_id, sample_rate, buffer_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_detached_engine_applies_a_valid_format_and_rejects_an_invalid_one() {
        let engine = crate::new_audio_engine_offline();
        let before = generation(&engine);
        assert!(before > 0, "an offline session still owns its graph");
        // A rejected format answers false without quiescing anything or moving
        // the generation the caller compares against.
        assert!(!try_apply_config(&engine, 120.0, 0, 256));
        assert_eq!(generation(&engine), before);
        // A graph with no running device has nothing to reconfigure, so the
        // detached branch prepares it and the transaction reports the landing.
        assert!(try_apply_config(&engine, 120.0, 48_000, 128));
        assert_ne!(generation(&engine), before);
        assert_eq!(block_frames(&engine), 128);
        assert!((engine.get_core().get_sample_rate() - 48_000.0).abs() < 0.5);
    }

    #[test]
    fn a_failed_prepare_reports_prepare_failed_without_panicking() {
        let engine = crate::new_audio_engine_offline();
        let core = engine.get_core();
        // An invalid format is refused before any generation bump.
        let before = generation(&engine);
        assert!(!core.prepare_to_play(0.0, 256));
        assert_eq!(generation(&engine), before);

        // Force the track-preparation status the old code panicked on (3 =
        // exhausted allocation). The transaction must answer false /
        // PrepareFailed instead of unwinding, and must recover once the
        // seam is disarmed.
        core.set_forced_prepare_status_for_test(3);
        let outcome = try_apply_config_outcome(&engine, 120.0, 48_000, 128);
        let applied = try_apply_config(&engine, 120.0, 48_000, 128);
        core.set_forced_prepare_status_for_test(0);

        assert_eq!(outcome, ApplyConfigOutcome::PrepareFailed);
        assert!(!applied);
        assert!(try_apply_config(&engine, 120.0, 48_000, 128));
    }
}
