
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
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
    hirari_track_frozen_store_retire, hirari_track_frozen_store_set_path,
    publish_frozen_wet_snapshot, republish_history_audio, FrozenHistoryRender,
};
use crate::track_process::hirari_track_freeze_render;
use crate::track_runtime::{hirari_track_runtime_reset_for_offline_render, runtime};
use crate::track_session::TrackSession;
use crate::wav_decoder_compat::hirari_track_freeze_read_float32;

/// Maximum freeze length the control plane will allocate. Two float channels at
/// this limit are about 512 MiB.
pub const MAX_FREEZE_SAMPLES: u64 = 64 * 1024 * 1024;

/// Whether a freeze may run at `sample_rate`: exactly the shared supported
/// range the freeze WAV writer and the frozen-store publication already
/// refuse outside of. The entrances below gate on this before acquiring the
/// track, so an out-of-range rate is refused up front instead of rendering
/// the whole offline graph for a writer/publication that must refuse it.
fn valid_freeze_sample_rate(sample_rate: u32) -> bool {
    (8_000..=384_000).contains(&sample_rate)
}

/// Default processor tail captured beyond the last region when freezing
/// to project end (the UI freeze-tail cycler's default), so reverb/delay
/// releases are flushed into the snapshot instead of being cut at the
/// region boundary. Callers may pass any tail up to the freeze length cap.
pub const FREEZE_TAIL_SECONDS: u64 = 2;

/// Frames per offline render block, so one freeze needs no more scratch than a
/// single block at a time.
const RENDER_BLOCK_FRAMES: u32 = 1024;

/// Interprets a UTF-8 byte path from the FFI boundary as an OS path: Unix
/// bytes are the OS path form, while Windows paths are UTF-8 text.
fn os_path(bytes: &[u8]) -> &Path {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        match std::str::from_utf8(bytes) {
            Ok(text) => Path::new(text),
            Err(_) => Path::new(""),
        }
    }
}

/// File identity pair used to detect a rewritten freeze artifact: device and
/// inode on Unix, creation time on Windows (whose file index API is unstable).
fn file_identity(metadata: &std::fs::Metadata) -> (u64, u64) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (metadata.dev(), metadata.ino())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Creation time stands in for the inode: a replaced artifact is a
        // new file even when its size and modified time coincide.
        (0, metadata.creation_time())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = metadata;
        (0, 0)
    }
}

#[derive(Default)]
pub(crate) struct FreezeProgress {
    stage: AtomicU8,
    percent: AtomicU8,
    /// Batch segment mapping: the worker freezes tracks sequentially in
    /// one job, so each track's raw 0..=100 render percent is mapped into
    /// its `segment_span`-wide slice of the job bar (base offset). A zero
    /// span (never segmented — every legacy single-track caller, and the
    /// default before the worker segments) maps raw percents identity.
    segment_base: AtomicU8,
    segment_span: AtomicU8,
    /// Cancel requested while a segment was COMMITTING (its publish had
    /// already won the gate and cannot be un-won): the in-flight publish
    /// completes and records its undo entry, and this latch stops the
    /// batch at the next segment boundary. It is never cleared for the
    /// life of the job — `set_segment` promotes it to CANCELLED instead
    /// of re-arming the publish gate past it.
    pending_cancel: AtomicBool,
}

impl FreezeProgress {
    const RUNNING: u8 = 0;
    const CANCELLED: u8 = 1;
    const COMMITTING: u8 = 2;

    /// Requests cancellation and returns `true` whenever a cancel is in
    /// effect after the call: RUNNING transitions to CANCELLED at once,
    /// COMMITTING (a publish already in flight) latches `pending_cancel`
    /// so the worker stops at the next segment boundary after that
    /// publish completes and records, and an already-cancelled progress
    /// is idempotent. The latch is stored before the stage CAS so no
    /// interleaving with `set_segment` resurrects it: `set_segment`
    /// either observes the latch and promotes it to CANCELLED, or
    /// re-arms COMMITTING -> RUNNING first and this CAS then wins
    /// RUNNING -> CANCELLED. Consequently `cancel_track_freeze`
    /// returning `false` now means only "no live worker", which is what
    /// the UI's cancel-failed feedback reports.
    pub(crate) fn cancel(&self) -> bool {
        self.pending_cancel.store(true, Ordering::Release);
        let _ = self.stage.compare_exchange(
            Self::RUNNING,
            Self::CANCELLED,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        true
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.pending_cancel.load(Ordering::Acquire)
            || self.stage.load(Ordering::Acquire) == Self::CANCELLED
    }

    pub(crate) fn percent(&self) -> u8 {
        self.percent.load(Ordering::Relaxed)
    }

    /// Maps one segment's raw percent into the whole-job percent. Pure so
    /// the batch bar's monotonic segments are testable without a render:
    /// segments partition 0..=100 (`span == 0` is identity for callers
    /// that never segment), and a raw percent saturates only at the
    /// segment end — the last segment ends exactly at 100.
    fn segment_percent(base: u8, span: u8, raw: u8) -> u8 {
        if span == 0 {
            return raw;
        }
        (u16::from(base) + u16::from(raw.min(100)) * u16::from(span) / 100)
            .min(100) as u8
    }

    /// Points the bar at segment `index` of `total` sequential freezes
    /// and resets the published percent to that segment's base, so a
    /// batch bar never jumps backwards when the next track starts.
    pub(crate) fn set_segment(&self, index: usize, total: usize) {
        let (base, span) = if total <= 1 {
            (0, 100)
        } else {
            let base = (index * 100 / total) as u8;
            let span = (((index + 1) * 100 / total) as u8)
                .saturating_sub(base)
                .max(1);
            (base, span)
        };
        self.segment_base.store(base, Ordering::Relaxed);
        self.segment_span.store(span, Ordering::Relaxed);
        self.percent.store(base, Ordering::Relaxed);
        // Re-arm the publish gate for this segment: the previous
        // segment's publication moved the stage RUNNING -> COMMITTING,
        // and `begin_publish` only wins from RUNNING, so a reused
        // progress would reject every later track's snapshot. The CAS
        // only ever resurrects COMMITTING — a cancel that landed
        // between segments (stage CANCELLED) stays cancelled, and the
        // worker's boundary checks still stop the batch.
        //
        // A cancel latched while the previous segment was COMMITTING
        // is promoted to CANCELLED here instead of being re-armed past:
        // the latch itself is never cleared, `cancelled()` observes it
        // (and the promoted stage), and the in-flight publish that
        // raced the cancel has already completed and recorded by the
        // time the worker reaches this boundary.
        if self.pending_cancel.load(Ordering::Acquire) {
            if self
                .stage
                .compare_exchange(
                    Self::COMMITTING,
                    Self::CANCELLED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_err()
            {
                let _ = self.stage.compare_exchange(
                    Self::RUNNING,
                    Self::CANCELLED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
        } else {
            let _ = self.stage.compare_exchange(
                Self::COMMITTING,
                Self::RUNNING,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
    }

    fn update(&self, percent: u8) -> bool {
        let mapped = Self::segment_percent(
            self.segment_base.load(Ordering::Relaxed),
            self.segment_span.load(Ordering::Relaxed),
            percent,
        );
        self.percent.store(mapped, Ordering::Relaxed);
        !self.cancelled()
    }

    fn begin_publish(&self) -> bool {
        // Only one of cancellation and committing can win. A latched
        // `pending_cancel` deliberately does not un-win a publish that
        // takes this CAS: that segment completes and records, and the
        // latch stops the batch at the next segment boundary instead.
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

/// Cancellation report for the freeze worker. Single-track jobs keep the
/// historical bare string byte-identical; a batch carries the frozen
/// count in the same shape as the failure report, so a mid-batch cancel
/// names how many tracks were already frozen.
pub(crate) fn freeze_cancelled_message(frozen: usize, total: usize) -> String {
    if total <= 1 {
        return "Track freeze cancelled".to_owned();
    }
    format!(
        "Track freeze cancelled ({frozen} of {total} tracks frozen before the \
         cancellation; each frozen track can be unfrozen or undone individually)"
    )
}

/// Render/edit failure report for one batch segment. `frozen` counts the
/// tracks completed before this segment; single-track jobs keep the
/// historical string byte-identical.
pub(crate) fn freeze_batch_failure_message(track_id: u32, frozen: usize, total: usize) -> String {
    if total <= 1 {
        return "The engine could not freeze this track".to_owned();
    }
    format!(
        "The engine could not freeze track {track_id} \
         ({frozen} of {total} tracks frozen before the failure; \
         each frozen track can be unfrozen or undone individually)"
    )
}

/// Report for a segment whose edit applied but whose history could not
/// be recorded and rolled back (`FreezeEditOutcome::AppliedUnrecorded`):
/// the track was left published/frozen without an undo entry, so the
/// count includes it (`frozen_before + 1`) instead of reporting it as
/// not frozen. The `freeze_history_rejected` flag is set alongside for
/// the UI poll. Undoability is claimed only for the previously frozen
/// (recorded) tracks; this track stands frozen without an undo entry
/// and can only be unfrozen individually.
pub(crate) fn freeze_applied_unrecorded_message(
    track_id: u32,
    frozen_before: usize,
    total: usize,
) -> String {
    let frozen = frozen_before + 1;
    if total <= 1 {
        return format!(
            "Track {track_id} was frozen but its freeze history could not be \
             recorded; it stands frozen without an undo entry \
             (unfreeze it individually)"
        );
    }
    if frozen_before == 0 {
        return format!(
            "Track {track_id} was frozen but its freeze history could not be \
             recorded ({frozen} of {total} tracks frozen; \
             it stands frozen without an undo entry (unfreeze it individually))"
        );
    }
    format!(
        "Track {track_id} was frozen but its freeze history could not be \
         recorded ({frozen} of {total} tracks frozen; \
         each previously frozen track can be unfrozen or undone individually, \
         but track {track_id} stands frozen without an undo entry \
         (unfreeze it individually))"
    )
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
    wet: bool,
    /// Padded range freeze: samples before this playhead are gated to
    /// silence in the snapshot (0 for full freezes). See the module doc.
    silent_before: u64,
}

/// Zeroes the samples of one rendered block whose timeline position is
/// before `silent_before`. A block straddling the boundary keeps its
/// samples at/after it; a block entirely before it becomes silence.
/// Pure so the padded-range gating is unit-testable without a graph.
fn apply_silent_before(samples: &mut [f32], playhead: u64, silent_before: u64) {
    if silent_before == 0 || playhead >= silent_before {
        return;
    }
    let gated = (silent_before - playhead).min(samples.len() as u64) as usize;
    samples[..gated].fill(0.0);
}

/// Snapshot length of a padded range freeze: `end + tail`, or `None` for
/// an empty/inverted range or an overflowing end.
fn range_freeze_total(start: u64, end: u64, tail_samples: u64) -> Option<u64> {
    if start >= end {
        return None;
    }
    end.checked_add(tail_samples)
}

/// Applies the live finalise (strip) stage to one captured block for a
/// wet freeze. The capture block is not the runtime work buffer, and the
/// offline render block (1024 frames) can exceed the work buffer's
/// device-block capacity, so driving `process` with live-output semantics
/// would be rejected by the block-capacity gate. Instead the block is
/// staged through the work buffer in work-capacity chunks and the real
/// `TrackRuntime::finalize` runs per chunk at its playhead offset; the
/// strip stages are per-sample stateful (smoothing, EQ shelf state, PDC
/// delay line, automation hints evaluated by sample time), so chunked
/// application is the same signal the live graph produces. A work buffer
/// that cannot address a stereo chunk fails the freeze rather than
/// silently publishing a mislabelled dry snapshot as wet.
fn apply_wet_strip(
    runtime: &crate::track_runtime::TrackRuntime,
    source_left: *mut f32,
    source_right: *mut f32,
    frames: u32,
    playhead: u64,
) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let work = runtime.work_storage();
        if work.is_null()
            || unsafe { hirari_audio_buffer_storage_channels(work) } < 2
        {
            return false;
        }
        let capacity = unsafe { hirari_audio_buffer_storage_samples(work) };
        if capacity == 0 {
            return false;
        }
        let mut offset = 0u32;
        while offset < frames {
            let chunk = capacity.min(frames - offset);
            let Some(tap) = runtime.work(chunk) else {
                return false;
            };
            unsafe {
                std::ptr::copy_nonoverlapping(
                    source_left.add(offset as usize),
                    tap.left,
                    chunk as usize,
                );
                std::ptr::copy_nonoverlapping(
                    source_right.add(offset as usize),
                    tap.right,
                    chunk as usize,
                );
            }
            runtime.finalize(chunk, playhead + u64::from(offset));
            unsafe {
                std::ptr::copy_nonoverlapping(
                    tap.left,
                    source_left.add(offset as usize),
                    chunk as usize,
                );
                std::ptr::copy_nonoverlapping(
                    tap.right,
                    source_right.add(offset as usize),
                    chunk as usize,
                );
            }
            offset += chunk;
        }
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn reset_offline(context: *mut c_void) -> bool {
    let context = unsafe { &*(context as *const OfflineRender) };
    if context.runtime.is_null() {
        return false;
    }
    unsafe { hirari_track_runtime_reset_for_offline_render(context.runtime) };
    context.playback.reset_notes();
    context.playback.reset_sidechain_sources();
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
        // mixer will apply those controls when playing the frozen audio,
        // unless this is a wet capture, which applies the strip to the
        // block below (see `apply_wet_strip`) and marks the snapshot wet
        // so playback skips the strip.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // Stage this window's sidechain taps before the target's chain
            // reads them (see the module doc): sources render and publish
            // in dependency order, then the target's own gate is armed so
            // the sandbox submit copies this chunk's detector signal.
            runtime.set_sidechain_gate(context.playback.sidechain_gate());
            context.playback.stage_sidechain_sources(playhead, frames);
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
        if context.wet
            && !apply_wet_strip(
                runtime,
                source_left.cast_mut(),
                source_right.cast_mut(),
                frames,
                playhead,
            )
        {
            return false;
        }
        std::ptr::copy_nonoverlapping(source_left, left, frames as usize);
        std::ptr::copy_nonoverlapping(source_right, right, frames as usize);
        // Padded range freeze: the graph ran (above) so its state warms up,
        // but audio before the range start is gated out of the snapshot.
        if context.silent_before > 0 {
            let frame_count = frames as usize;
            apply_silent_before(
                std::slice::from_raw_parts_mut(left, frame_count),
                playhead,
                context.silent_before,
            );
            apply_silent_before(
                std::slice::from_raw_parts_mut(right, frame_count),
                playhead,
                context.silent_before,
            );
        }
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
    wet: bool,
    silent_before: u64,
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
        wet,
        silent_before,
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
    context.playback.reset_sidechain_sources();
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
    wet: bool,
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
    if !publish_audio(
        &session,
        rendered,
        total_samples,
        sample_rate,
        cache_path,
        wet,
    ) {
        return false;
    }
    // All publishers hold a freeze pin that has drained the callback.
    unsafe { hirari_track_frozen_store_retire(session.frozen()) };
    session.mark_layout();
    true
}
