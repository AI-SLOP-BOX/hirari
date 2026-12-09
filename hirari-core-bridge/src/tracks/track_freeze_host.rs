//! Track freeze rendering: admission, the offline render, the disk artifact
//! and the snapshot the audio thread reads.
//!
//! The engine supplies only the three things that physically live with it:
//! suspending and draining audio callbacks, pinning the track so its stores cannot be freed
//! mid-render, and its current block size. Walking the track's own Rust runtime
//! block by block, writing and reading the Float32 WAV artifact, publishing the
//! immutable snapshot and dropping it are all decided here.
//!
//! Every entry point runs on the control thread. The render never holds the
//! engine's tracks lock: the handles it works through belong to a track the pin
//! keeps alive, and that lock is taken only for one `TrackSession` at a time.

use std::ffi::{c_void, OsStr};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::audio_buffer_ops::{
    hirari_audio_buffer_storage_channels, hirari_audio_buffer_storage_clear,
    hirari_audio_buffer_storage_create, hirari_audio_buffer_storage_destroy,
    hirari_audio_buffer_storage_read_pointer, hirari_audio_buffer_storage_reserve_buffer,
    hirari_audio_buffer_storage_resize, hirari_audio_buffer_storage_samples,
    hirari_audio_buffer_storage_write_pointer,
};
use crate::engine_block_host::FreezePlayback;
use crate::region_store::hirari_region_store_project_end;
use crate::track_frozen_store::{
    capture_history_render, hirari_track_frozen_store_clear, hirari_track_frozen_store_is_frozen,
    hirari_track_frozen_store_publish, hirari_track_frozen_store_retire,
    hirari_track_frozen_store_set_path, republish_history_audio, FrozenHistoryRender,
};
use crate::track_process::hirari_track_freeze_render;
use crate::track_runtime::{hirari_track_runtime_reset_for_offline_render, runtime};
use crate::track_session::TrackSession;
use crate::wav_decoder_compat::hirari_track_freeze_read_float32;

/// Maximum freeze length the control plane will allocate. Two float channels at
/// this limit are about 512 MiB.
pub const MAX_FREEZE_SAMPLES: u64 = 64 * 1024 * 1024;

/// Default processor tail captured beyond the last region when freezing
/// to project end (the UI freeze-tail cycler's default), so reverb/delay
/// releases are flushed into the snapshot instead of being cut at the
/// region boundary. Callers may pass any tail up to the freeze length cap.
pub const FREEZE_TAIL_SECONDS: u64 = 2;

/// Frames per offline render block, so one freeze needs no more scratch than a
/// single block at a time.
const RENDER_BLOCK_FRAMES: u32 = 1024;

#[derive(Default)]
pub(crate) struct FreezeProgress {
    stage: AtomicU8,
    percent: AtomicU8,
}

impl FreezeProgress {
    const RUNNING: u8 = 0;
    const CANCELLED: u8 = 1;
    const COMMITTING: u8 = 2;

    pub(crate) fn cancel(&self) -> bool {
        self.stage
            .compare_exchange(
                Self::RUNNING,
                Self::CANCELLED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.stage.load(Ordering::Acquire) == Self::CANCELLED
    }

    pub(crate) fn percent(&self) -> u8 {
        self.percent.load(Ordering::Relaxed)
    }

    fn update(&self, percent: u8) -> bool {
        self.percent.store(percent, Ordering::Relaxed);
        !self.cancelled()
    }

    fn begin_publish(&self) -> bool {
        // Only one of cancellation and committing can win.
        self.stage
            .compare_exchange(
                Self::RUNNING,
                Self::COMMITTING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }
}

/// Pins a track for the duration of one freeze operation. With `wait` set,
/// audio callbacks are suspended and drained until the pin is released.
pub type AcquireTrackFn = unsafe extern "C" fn(*mut c_void, u32, bool) -> *mut c_void;
/// Releases the pin returned by `acquire`.
pub type ReleaseTrackFn = unsafe extern "C" fn(*mut c_void);
/// Current engine block size, used as the minimum freeze length.
pub type BlockSizeFn = unsafe extern "C" fn(*mut c_void) -> u32;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct HirariTrackFreezeHostOps {
    pub acquire: Option<AcquireTrackFn>,
    pub release: Option<ReleaseTrackFn>,
    pub block_size: Option<BlockSizeFn>,
}

// The table only holds function pointers supplied by the native engine.
unsafe impl Send for HirariTrackFreezeHostOps {}
unsafe impl Sync for HirariTrackFreezeHostOps {}

/// Acquires the engine's freeze/format exclusion lock. `freeze_format` is a
/// `parking_lot::Mutex` (see `engine_native_core.rs`), which never poisons:
/// `lock` always returns the real guard, so a holder that panics (unwinding
/// and releasing the guard) cannot strand later acquirers or let a critical
/// section run unexcluded — the guarantee std-mutex callers get from
/// `unwrap_or_else(|e| e.into_inner())` recovery (cf. `MidiEditGateGuard`)
/// and `lock_tracks()`. Every blocking freeze-format acquisition goes
/// through here; the non-blocking `try_lock` history-replay sites below are
/// intentionally unchanged.
pub(crate) fn lock_freeze_format(
    mutex: &parking_lot::Mutex<()>,
) -> parking_lot::MutexGuard<'_, ()> {
    mutex.lock()
}

static HOST_OPS: OnceLock<Mutex<Option<HirariTrackFreezeHostOps>>> = OnceLock::new();

fn host_ops() -> Option<HirariTrackFreezeHostOps> {
    let slot = HOST_OPS.get()?;
    let guard = match slot.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            log::warn!("track freeze host ops lock poisoned; recovering installed ops");
            poisoned.into_inner()
        }
    };
    *guard
}

/// Installs the native host callbacks. Passing null clears them.
#[no_mangle]
pub unsafe extern "C" fn hirari_track_freeze_host_install(ops: *const HirariTrackFreezeHostOps) {
    let slot = HOST_OPS.get_or_init(|| Mutex::new(None));
    let value = if ops.is_null() {
        None
    } else {
        Some(unsafe { std::ptr::read(ops) })
    };
    match slot.lock() {
        Ok(mut guard) => *guard = value,
        Err(poisoned) => {
            log::warn!("track freeze host ops lock poisoned; recovering to install ops");
            *poisoned.into_inner() = value;
        }
    }
}

/// Releases the pin when the freeze operation ends, even on an early return.
struct TrackPin {
    raw: *mut c_void,
    release: ReleaseTrackFn,
}

impl Drop for TrackPin {
    fn drop(&mut self) {
        unsafe { (self.release)(self.raw) };
    }
}

fn acquire(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    wait: bool,
) -> Option<TrackPin> {
    let acquire = ops.acquire?;
    let release = ops.release?;
    let raw = unsafe { acquire(host, track_id, wait) };
    if raw.is_null() {
        return None;
    }
    Some(TrackPin { raw, release })
}

/// A stereo render buffer with the engine's growth policy applied. It is freed
/// on any failure; a successful publication takes it through `into_handle`.
struct RenderStorage {
    handle: *mut c_void,
}

impl RenderStorage {
    fn new(channels: u32, samples: u32) -> Option<Self> {
        let handle = hirari_audio_buffer_storage_create();
        if unsafe { hirari_audio_buffer_storage_reserve_buffer(handle, channels, samples) } != 0
            || !unsafe { hirari_audio_buffer_storage_resize(handle, channels, samples) }
        {
            unsafe { hirari_audio_buffer_storage_destroy(handle) };
            return None;
        }
        Some(Self { handle })
    }

    fn frames(&self) -> u32 {
        unsafe { hirari_audio_buffer_storage_samples(self.handle) }
    }

    fn channel_count(&self) -> u32 {
        unsafe { hirari_audio_buffer_storage_channels(self.handle) }
    }

    fn write_plane(&self, channel: u32) -> *mut f32 {
        unsafe { hirari_audio_buffer_storage_write_pointer(self.handle, channel) }
    }

    fn read_plane(&self, channel: u32) -> *const f32 {
        unsafe { hirari_audio_buffer_storage_read_pointer(self.handle, channel, 0) }
    }

    fn into_handle(self) -> *mut c_void {
        let handle = self.handle;
        std::mem::forget(self);
        handle
    }
}

impl Drop for RenderStorage {
    fn drop(&mut self) {
        unsafe { hirari_audio_buffer_storage_destroy(self.handle) };
    }
}

/// The track runtime, scratch audio and timeline used by the offline loop.
struct OfflineRender<'a, 'engine> {
    runtime: *mut c_void,
    block: *mut c_void,
    playback: &'a FreezePlayback<'engine>,
    total_samples: u64,
    progress: Option<&'a FreezeProgress>,
}

unsafe extern "C" fn reset_offline(context: *mut c_void) -> bool {
    let context = unsafe { &*(context as *const OfflineRender) };
    if context.runtime.is_null() {
        return false;
    }
    unsafe { hirari_track_runtime_reset_for_offline_render(context.runtime) };
    context.playback.reset_notes();
    true
}

unsafe extern "C" fn render_block(
    context: *mut c_void,
    left: *mut f32,
    right: *mut f32,
    frames: u32,
    playhead: u64,
) -> bool {
    let context = unsafe { &*(context as *const OfflineRender) };
    if context.progress.is_some_and(|job| {
        !job.update(((playhead + u64::from(frames)) * 85 / context.total_samples) as u8)
    }) {
        return false;
    }
    let Some(runtime) = runtime(context.runtime) else {
        return false;
    };
    let block = context.block;
    if block.is_null()
        || left.is_null()
        || right.is_null()
        || frames == 0
        || unsafe { hirari_audio_buffer_storage_channels(block) } < 2
        || unsafe { hirari_audio_buffer_storage_samples(block) } < frames
    {
        return false;
    }
    unsafe {
        hirari_audio_buffer_storage_clear(block, 0, hirari_audio_buffer_storage_samples(block));
        // Capture the signal before the mixer gates and strip. The live
        // mixer will apply those controls when playing the frozen audio.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            context.playback.stage(context.runtime, playhead, frames);
            runtime.process(block, frames, playhead, true, true, false);
        }))
        .is_err()
        {
            return false;
        }
        let source_left = hirari_audio_buffer_storage_read_pointer(block, 0, 0);
        let source_right = hirari_audio_buffer_storage_read_pointer(block, 1, 0);
        if source_left.is_null() || source_right.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(source_left, left, frames as usize);
        std::ptr::copy_nonoverlapping(source_right, right, frames as usize);
    }
    true
}

/// Drives the track's graph offline into a fresh immutable snapshot. The plugin
/// state it walks is mutated here, which is why the caller must have drained the
/// audio callback first.
fn render_offline(
    runtime: *mut c_void,
    total_samples: u64,
    playback: &FreezePlayback<'_>,
    progress: Option<&FreezeProgress>,
) -> Option<RenderStorage> {
    if runtime.is_null()
        || total_samples == 0
        || total_samples > MAX_FREEZE_SAMPLES
        || progress.is_some_and(FreezeProgress::cancelled)
    {
        return None;
    }
    let rendered = RenderStorage::new(2, total_samples as u32)?;
    let block = RenderStorage::new(2, RENDER_BLOCK_FRAMES)?;
    let context = OfflineRender {
        runtime,
        block: block.handle,
        playback,
        total_samples,
        progress,
    };
    let complete = unsafe {
        hirari_track_freeze_render(
            total_samples,
            RENDER_BLOCK_FRAMES,
            rendered.write_plane(0),
            rendered.write_plane(1),
            rendered.frames() as usize,
            &context as *const OfflineRender as *mut c_void,
            Some(reset_offline),
            Some(render_block),
        )
    };
    context.playback.reset_notes();
    unsafe { hirari_track_runtime_reset_for_offline_render(runtime) };
    complete.then_some(rendered)
}

/// Publishes a rendered snapshot and bumps the layout revision. The storage is
/// only handed to the store once the publication is accepted, so a track that
/// disappeared mid-render cannot leak its render.
fn publish(
    host: *mut c_void,
    track_id: u32,
    rendered: RenderStorage,
    total_samples: u64,
    sample_rate: u32,
    cache_path: &[u8],
    expected_track: Option<*mut c_void>,
    expected_layout: Option<u64>,
) -> bool {
    let Some(session) = TrackSession::open(host, track_id) else {
        return false;
    };
    if expected_track.is_some_and(|track| session.track() != track)
        || expected_layout.is_some_and(|revision| {
            (unsafe { crate::layout_gather::project_layout_revision(host) }) != revision
        })
    {
        return false;
    }
    if !publish_audio(&session, rendered, total_samples, sample_rate, cache_path) {
        return false;
    }
    // All publishers hold a freeze pin that has drained the callback.
    unsafe { hirari_track_frozen_store_retire(session.frozen()) };
    session.mark_layout();
    true
}

fn publish_audio(
    session: &TrackSession,
    rendered: RenderStorage,
    total_samples: u64,
    sample_rate: u32,
    cache_path: &[u8],
) -> bool {
    let frames = rendered.frames() as u64;
    let channels = rendered.channel_count();
    let audio = rendered.into_handle();
    let accepted = unsafe {
        hirari_track_frozen_store_publish(
            session.frozen(),
            audio,
            channels,
            frames,
            total_samples,
            sample_rate,
            0,
            0,
            cache_path.as_ptr(),
            cache_path.len(),
        )
    };
    if !accepted {
        unsafe { hirari_audio_buffer_storage_destroy(audio) };
    }
    accepted
}

/// Renders the freeze, streams it to `artifact` when one is given, and publishes
/// the snapshot under that path. A rejected publication leaves neither an orphan
/// file nor a half-published freeze behind.
fn freeze_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    total_samples: u64,
    sample_rate: u32,
    artifact: Option<&[u8]>,
) -> bool {
    if total_samples == 0 || sample_rate == 0 || total_samples > MAX_FREEZE_SAMPLES {
        return false;
    }
    let artifact = match artifact {
        Some(path) => match absolute_path(path) {
            Some(absolute) => Some(absolute),
            None => return false,
        },
        None => None,
    };
    // A freeze render mutates processor state while producing its immutable
    // snapshot, so it must never overlap the live callback or another graph
    // hydration.
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    render_and_publish(
        host,
        track_id,
        FreezeLength::Samples(total_samples),
        sample_rate,
        artifact,
        None,
    )
}

enum FreezeLength {
    Samples(u64),
    ProjectEnd { block_size: u32, tail_seconds: u64 },
}

fn render_and_publish(
    host: *mut c_void,
    track_id: u32,
    length: FreezeLength,
    sample_rate: u32,
    artifact: Option<Vec<u8>>,
    progress: Option<&FreezeProgress>,
) -> bool {
    let Some(session) = TrackSession::open(host, track_id) else {
        return false;
    };
    let runtime = session.runtime();
    let track = session.track();
    let expected_layout =
        progress.map(|_| unsafe { crate::layout_gather::project_layout_revision(host) });
    drop(session);
    let Some(playback) = (unsafe { FreezePlayback::new(host, track, track_id, sample_rate) })
    else {
        return false;
    };
    let total_samples = match length {
        FreezeLength::Samples(samples) => samples,
        FreezeLength::ProjectEnd {
            block_size,
            tail_seconds,
        } => {
            let mut region_end = 0;
            if !unsafe { hirari_region_store_project_end(track, &mut region_end) } {
                return false;
            }
            let end = region_end.max(playback.track_end());
            let fallback = u64::from(block_size.max(1)) * 2;
            if end == 0 {
                fallback
            } else {
                end.max(fallback)
                    .saturating_add(u64::from(sample_rate).saturating_mul(tail_seconds))
            }
        }
    };
    let Some(rendered) = render_offline(runtime, total_samples, &playback, progress) else {
        return false;
    };
    if let Some(path) = &artifact {
        let left = rendered.read_plane(0);
        let right = rendered.read_plane(1);
        if left.is_null() || right.is_null() {
            return false;
        }
        let frames = rendered.frames() as usize;
        let left = unsafe { std::slice::from_raw_parts(left, frames) };
        let right = unsafe { std::slice::from_raw_parts(right, frames) };
        let write_progress = |frames: usize| {
            progress.is_none_or(|job| job.update(85 + (frames as u64 * 14 / total_samples) as u8))
        };
        let streamed = crate::export::write_freeze_audio(
            Path::new(OsStr::from_bytes(path)),
            sample_rate,
            left,
            right,
            write_progress,
        );
        if !streamed {
            return false;
        }
    }
    // Serialize publication with MIDI edits, without holding their gate
    // during the render or disk write.
    let cache_path: &[u8] = artifact.as_deref().unwrap_or(&[]);
    let published = {
        let _midi_edit = crate::midi_note_edit::MidiEditGateGuard::lock();
        playback.notes_are_current()
            && progress.is_none_or(FreezeProgress::begin_publish)
            && publish(
                host,
                track_id,
                rendered,
                total_samples,
                sample_rate,
                cache_path,
                Some(track),
                expected_layout,
            )
    };
    if published {
        return true;
    }
    if let Some(path) = &artifact {
        let _ = std::fs::remove_file(Path::new(OsStr::from_bytes(path)));
    }
    false
}

/// Resolves a caller-supplied path the way `std::filesystem::absolute` did:
/// relative paths get the current directory prepended, nothing is canonicalised.
fn absolute_path(path: &[u8]) -> Option<Vec<u8>> {
    let resolved = std::path::absolute(Path::new(OsStr::from_bytes(path))).ok()?;
    if resolved.as_os_str().is_empty() {
        return None;
    }
    Some(resolved.into_os_string().into_vec())
}

fn freeze_to_project_end_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
    tail_seconds: u64,
    artifact: Option<Vec<u8>>,
    progress: Option<&FreezeProgress>,
) -> bool {
    if sample_rate == 0 {
        return false;
    }
    let Some(block_size) = ops.block_size else {
        return false;
    };
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    let block_size = unsafe { block_size(host) };
    render_and_publish(
        host,
        track_id,
        FreezeLength::ProjectEnd {
            block_size,
            tail_seconds,
        },
        sample_rate,
        artifact,
        progress,
    )
}

/// `host` is a live engine on the control thread.
pub(crate) unsafe fn freeze_project_end_to_file(
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
    tail_seconds: u64,
    path: &str,
    progress: Option<&FreezeProgress>,
) -> bool {
    let Some(artifact) = absolute_path(path.as_bytes()).filter(|_| !path.is_empty()) else {
        return false;
    };
    host_ops().is_some_and(|ops| {
        freeze_to_project_end_impl(
            &ops,
            host,
            track_id,
            sample_rate,
            tail_seconds,
            Some(artifact),
            progress,
        )
    })
}

fn freeze_to_file_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    path: &[u8],
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    if path.is_empty() {
        return false;
    }
    freeze_impl(ops, host, track_id, total_samples, sample_rate, Some(path))
}

fn restore_from_file_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    path: &[u8],
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    if path.is_empty()
        || total_samples == 0
        || sample_rate == 0
        || total_samples > MAX_FREEZE_SAMPLES
    {
        return false;
    }
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    decode_freeze(path, total_samples, sample_rate).is_some_and(|rendered| {
        publish(
            host,
            track_id,
            rendered,
            total_samples,
            sample_rate,
            path,
            None,
            None,
        )
    })
}

fn decode_freeze(path: &[u8], total_samples: u64, sample_rate: u32) -> Option<RenderStorage> {
    if path.is_empty()
        || sample_rate == 0
        || total_samples == 0
        || total_samples > MAX_FREEZE_SAMPLES
    {
        return None;
    }
    // Restoring reads the exact published artifact rather than re-rendering the
    // live graph: a plugin may be nondeterministic or have changed version since
    // the cache was produced. Rate agreement and length admission are enforced by
    // the Rust freeze reader, which widens a mono artifact to stereo.
    let rendered = RenderStorage::new(2, total_samples as u32)?;
    let decoded = unsafe {
        hirari_track_freeze_read_float32(
            path.as_ptr(),
            path.len(),
            sample_rate,
            total_samples,
            rendered.write_plane(0),
            rendered.write_plane(1),
        )
    };
    decoded.then_some(rendered)
}

#[derive(Clone, PartialEq, Eq)]
struct FreezeCacheStamp {
    device: u64,
    inode: u64,
    size: u64,
    modified: std::time::SystemTime,
}

impl FreezeCacheStamp {
    fn read(path: &[u8]) -> Option<Self> {
        if path.is_empty() {
            return None;
        }
        let file = std::fs::metadata(Path::new(OsStr::from_bytes(path))).ok()?;
        file.is_file().then_some(Self {
            device: file.dev(),
            inode: file.ino(),
            size: file.len(),
            modified: file.modified().ok()?,
        })
    }
}

#[derive(Clone)]
struct FreezeHistoryState {
    render: FrozenHistoryRender,
    cache_stamp: Option<FreezeCacheStamp>,
}

impl FreezeHistoryState {
    fn cache_is_current(&self) -> bool {
        self.render.path.is_empty()
            || self.cache_stamp.as_ref().is_some_and(|expected| {
                FreezeCacheStamp::read(&self.render.path).as_ref() == Some(expected)
            })
    }
}

/// Apply one freeze state while the caller excludes format changes. Leave
/// audio running if a cold cache needs decoding, and drain callbacks only
/// for the final publication.
fn apply_freeze_history(
    engine: &crate::HirariUnifiedEngine,
    track_id: u32,
    state: Option<&FreezeHistoryState>,
) -> bool {
    let Some(ops) = host_ops() else { return false };
    let host = engine.host();
    let Some(state) = state else {
        return unfreeze_impl(&ops, host, track_id);
    };
    let render = &state.render;
    if engine.get_sample_rate().round() as u32 != render.sample_rate || !state.cache_is_current() {
        return false;
    }
    let hot = render.audio();
    let decoded = if hot.is_none() {
        let Some(audio) = decode_freeze(&render.path, render.total_samples, render.sample_rate)
        else {
            return false;
        };
        if !state.cache_is_current() {
            return false;
        }
        Some(audio)
    } else {
        None
    };
    let Some(_pin) = acquire(&ops, host, track_id, true) else {
        return false;
    };
    let Some(session) = TrackSession::open(host, track_id) else {
        return false;
    };
    let published = if let Some(audio) = hot {
        unsafe { republish_history_audio(session.frozen(), render, audio) }
    } else {
        decoded.is_some_and(|audio| {
            publish_audio(
                &session,
                audio,
                render.total_samples,
                render.sample_rate,
                &render.path,
            )
        })
    };
    if published {
        unsafe { hirari_track_frozen_store_retire(session.frozen()) };
        session.mark_layout();
    }
    published
}

/// Record a control-plane freeze edit. Project hydration uses the raw
/// publication calls, so restoring a saved session adds no history.
pub(crate) fn edit_with_freeze_history(
    engine: &crate::HirariUnifiedEngine,
    track_id: u32,
    freezing: bool,
    edit: impl FnOnce() -> bool,
) -> bool {
    let Some(_format) = engine.freeze_format.try_lock() else {
        return false;
    };
    edit_with_freeze_history_at_current_format(engine, track_id, freezing, edit)
}

/// The background worker already holds the format lock.
pub(crate) fn edit_with_freeze_history_at_current_format(
    engine: &crate::HirariUnifiedEngine,
    track_id: u32,
    freezing: bool,
    edit: impl FnOnce() -> bool,
) -> bool {
    let snapshot = || {
        let session = TrackSession::open(engine.host(), track_id)?;
        let render = unsafe { capture_history_render(session.frozen()) };
        drop(session);
        Some(render.map(|render| FreezeHistoryState {
            cache_stamp: FreezeCacheStamp::read(&render.path),
            render,
        }))
    };
    let Some(before) = snapshot() else {
        return false;
    };
    if !edit() {
        return false;
    }
    let Some(after) = snapshot() else {
        return false;
    };
    if before.is_none() && after.is_none() {
        return true;
    }
    let host = engine.host() as usize;
    let log = crate::log_buffer::hirari_log_buffer_default_state();
    let replay = move |render: Option<&FreezeHistoryState>| {
        // History belongs to this engine. Do not block on the format lock:
        // Undo already holds the MIDI edit gate, which a freeze may need.
        let engine = unsafe { &*(host as *const crate::HirariUnifiedEngine) };
        let restored = engine
            .freeze_format
            .try_lock()
            .is_some_and(|_format| apply_freeze_history(engine, track_id, render));
        if !restored {
            engine
                .freeze_history_rejected
                .store(true, Ordering::Release);
            let message = b"Could not restore track freeze history: device format or freeze cache unavailable";
            unsafe {
                crate::log_buffer::hirari_log_buffer_post(
                    log,
                    1,
                    0x2102,
                    message.as_ptr(),
                    message.len(),
                );
            }
        }
        restored
    };
    let undo_state = engine.handle(crate::engine_session::H_UNDO);
    let undo_render = before.clone();
    if crate::undo_transaction::record_checked_action(
        undo_state,
        if freezing {
            "Freeze Track"
        } else {
            "Unfreeze Track"
        },
        move || replay(undo_render.as_ref()),
        move || replay(after.as_ref()),
    ) {
        return true;
    }
    if !apply_freeze_history(engine, track_id, before.as_ref()) {
        engine
            .freeze_history_rejected
            .store(true, Ordering::Release);
        log::warn!(
            "Could not roll back track freeze after history record failed; \
             freeze state may differ from history"
        );
    }
    false
}

fn set_cache_path_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    path: &[u8],
) -> bool {
    if path.is_empty() {
        return false;
    }
    let Some(_pin) = acquire(ops, host, track_id, false) else {
        return false;
    };
    let Some(session) = TrackSession::open(host, track_id) else {
        return false;
    };
    let recorded =
        unsafe { hirari_track_frozen_store_set_path(session.frozen(), path.as_ptr(), path.len()) };
    if recorded {
        session.mark_layout();
    }
    recorded
}

fn unfreeze_impl(ops: &HirariTrackFreezeHostOps, host: *mut c_void, track_id: u32) -> bool {
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    let Some(session) = TrackSession::open(host, track_id) else {
        return false;
    };
    if !unsafe { hirari_track_frozen_store_is_frozen(session.frozen()) } {
        // A content edit may already have cleared the publication while a
        // callback still owned the old buffer. The pin now makes it safe to
        // collect that buffer too.
        unsafe { hirari_track_frozen_store_retire(session.frozen()) };
        return true;
    }
    unsafe {
        hirari_track_frozen_store_clear(session.frozen());
        hirari_track_frozen_store_retire(session.frozen());
    }
    // The offline freeze render left the live processors at their end state.
    // Flush that tail before the live graph resumes so stale delay/reverb
    // state cannot leak into the unfrozen playback.
    unsafe { hirari_track_runtime_reset_for_offline_render(session.runtime()) };
    let block = crate::engine_session::handle_of_host(host, crate::engine_session::H_ENGINE_BLOCK);
    crate::engine_block_host::request_track_midi_chase(block, session.runtime());
    session.mark_layout();
    true
}

fn is_frozen_impl(ops: &HirariTrackFreezeHostOps, host: *mut c_void, track_id: u32) -> bool {
    let Some(_pin) = acquire(ops, host, track_id, false) else {
        return false;
    };
    TrackSession::open(host, track_id)
        .is_some_and(|session| unsafe { hirari_track_frozen_store_is_frozen(session.frozen()) })
}

fn path_slice<'a>(path: *const u8, length: usize) -> &'a [u8] {
    if path.is_null() || length == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(path, length) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_freeze(
    host: *mut c_void,
    track_id: u32,
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    match host_ops() {
        Some(ops) => freeze_impl(&ops, host, track_id, total_samples, sample_rate, None),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_freeze_to_project_end(
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
) -> bool {
    match host_ops() {
        Some(ops) => freeze_to_project_end_impl(
            &ops,
            host,
            track_id,
            sample_rate,
            FREEZE_TAIL_SECONDS,
            None,
            None,
        ),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_freeze_to_file(
    host: *mut c_void,
    track_id: u32,
    path: *const u8,
    path_length: usize,
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    match host_ops() {
        Some(ops) => freeze_to_file_impl(
            &ops,
            host,
            track_id,
            path_slice(path, path_length),
            total_samples,
            sample_rate,
        ),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_restore_freeze(
    host: *mut c_void,
    track_id: u32,
    path: *const u8,
    path_length: usize,
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    match host_ops() {
        Some(ops) => restore_from_file_impl(
            &ops,
            host,
            track_id,
            path_slice(path, path_length),
            total_samples,
            sample_rate,
        ),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_set_freeze_cache_path(
    host: *mut c_void,
    track_id: u32,
    path: *const u8,
    path_length: usize,
) -> bool {
    match host_ops() {
        Some(ops) => set_cache_path_impl(&ops, host, track_id, path_slice(path, path_length)),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_unfreeze(host: *mut c_void, track_id: u32) -> bool {
    match host_ops() {
        Some(ops) => unfreeze_impl(&ops, host, track_id),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_is_frozen(host: *mut c_void, track_id: u32) -> bool {
    match host_ops() {
        Some(ops) => is_frozen_impl(&ops, host, track_id),
        None => false,
    }
}

#[cfg(test)]
mod freeze_format_lock_tests {
    use super::lock_freeze_format;

    #[test]
    fn lock_freeze_format_still_excludes_after_holder_panics() {
        let mutex = std::sync::Arc::new(parking_lot::Mutex::new(()));
        let holder = std::sync::Arc::clone(&mutex);
        let thread = std::thread::spawn(move || {
            let _guard = holder.lock();
            panic!("holder panics while holding the freeze format lock");
        });
        assert!(
            thread.join().is_err(),
            "the poisoning thread must have panicked"
        );

        let guard = lock_freeze_format(&mutex);
        assert!(
            mutex.try_lock().is_none(),
            "the recovered guard must still exclude other acquirers"
        );
        drop(guard);
        assert!(
            mutex.try_lock().is_some(),
            "the lock is free once the guard drops"
        );
    }
}
