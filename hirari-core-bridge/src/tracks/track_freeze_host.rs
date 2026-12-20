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
//!
//! Freeze capture variants (UI labels `DRY`/`WET`, named after the Render in
//! Place cycler but with freeze-specific tap points — do not conflate):
//! DRY (default) captures `process` output before the finalise stage, so
//! fader/pan/automation/EQ/VCA/PDC apply live on frozen playback; this is
//! the historical behaviour and every legacy entry point keeps it. WET
//! applies the same `finalize` the live graph runs to the capture block
//! (chunked through the work buffer; see `render_block`), baking the strip
//! into the snapshot, and marks the store wet so playback skips the strip
//! (see `track_runtime_impl`). RIP's DRY is the post-EQ pre-fader tap and
//! RIP's WET the post-fader work buffer; freeze DRY is pre-EQ (pre-finalise)
//! and freeze WET is exactly the live work buffer after finalize. Mute
//! gate: both captures run with `freeze_capture`, bypassing the live mute
//! gate exactly as dry capture always has; live playback of either kind
//! still honours mute, and a deactivated track captures silence in both.
//!
//! Range freeze semantics (padded, the only mapping the frozen store can
//! express): the store carries no start-offset field and frozen playback
//! indexes the snapshot by playhead directly (`hirari_audio_buffer_render_frozen`
//! copies from `playhead`), so a range freeze of `[start, end)` publishes a
//! snapshot of length `end + tail` whose samples before `start` are silence.
//! The offline render still walks the graph from playhead 0 (processors and
//! automation warm up exactly as in a full freeze), but `render_block` gates
//! every sample with playhead `< start` to zero, so regions there contribute
//! no audio to the snapshot; samples at/after `start` are the normal capture,
//! and the tail after `end` flushes processor decay. Playback past the
//! snapshot is silence, so outside `[start, end + tail)` a range-frozen track
//! is silent — the honest v1 for cycle-range freeze without a store offset.
//!
//! Sidechain staging: a target whose insert chain reads sidechain
//! detectors would otherwise capture whatever tap the last live block
//! published (stale, or silence if the gate was reset). `render_block`
//! therefore stages the whole closure feeding the target — detector
//! sources transitively, plus every track routed or sent into a source
//! (routing gains snapshotted at render build) — over the chunk's window
//! before the target processes, publishing through the same
//! `hirari_sidechain_engine_publish_source` the live graph walk uses (see
//! `FreezePlayback::stage_sidechain_sources` for the accumulation model:
//! one bounded walk per chunk in sub-chunk cadence, contributors and
//! detector sources rendering before the nodes they feed, route fanout
//! summed statelessly and send fanout into buses advanced through
//! freeze-local send-PDC kernels seeded from the live links (live delay
//! histories untouched) into later participants, cycle back-edges
//! contributing nothing). Participants render exactly as the live walk
//! renders them (mute, deactivation and a frozen snapshot honoured; the
//! target's own mute bypass is unchanged). The target's own routed-in
//! audio stays outside the capture, as before. Every participant
//! restarts its offline state at the render start and again at its end,
//! so the capture is deterministic from playhead zero and no offline
//! tail leaks into subsequent live playback.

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

fn publish_audio(
    session: &TrackSession,
    rendered: RenderStorage,
    total_samples: u64,
    sample_rate: u32,
    cache_path: &[u8],
    wet: bool,
) -> bool {
    let frames = rendered.frames() as u64;
    let channels = rendered.channel_count();
    let audio = rendered.into_handle();
    // The store's publish generations stay 0/0 exactly as the dry FFI
    // publication always passed them; wet rides the store's own flag
    // (see `track_frozen_store`), not a generation slot.
    let accepted = unsafe {
        publish_frozen_wet_snapshot(
            session.frozen(),
            audio,
            channels,
            frames,
            total_samples,
            sample_rate,
            wet,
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
/// the snapshot under that path. A failed stream (cancel or IO error
/// mid-write), a failed wet-marker append, or a rejected publication leaves
/// neither an orphan file nor a half-published freeze behind: every failure
/// after the stream completes removes the file at `path`; a stream that
/// failed after its rename (post-rename dir-sync failure) also removes
/// it — `path` then holds this stream's unpublished content; and a
/// stream that failed before any rename removes the file only when this
/// stream created it (a pre-existing file the writer never replaced is
/// untouched). Either way the caller's unique render directory is empty
/// again and its `remove_dir` cleanup succeeds.
fn freeze_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    total_samples: u64,
    sample_rate: u32,
    artifact: Option<&[u8]>,
) -> bool {
    if total_samples == 0
        || !valid_freeze_sample_rate(sample_rate)
        || total_samples > MAX_FREEZE_SAMPLES
    {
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
        false,
        None,
    )
}

enum FreezeLength {
    Samples(u64),
    ProjectEnd { block_size: u32, tail_seconds: u64 },
    /// Padded range freeze of `[start, end)` plus a processor tail after
    /// `end`; see the module doc for the silence-before-start semantics.
    Range {
        start: u64,
        end: u64,
        tail_seconds: u64,
    },
}

fn render_and_publish(
    host: *mut c_void,
    track_id: u32,
    length: FreezeLength,
    sample_rate: u32,
    artifact: Option<Vec<u8>>,
    wet: bool,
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
    let (total_samples, silent_before) = match length {
        FreezeLength::Samples(samples) => (samples, 0),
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
            (
                if end == 0 {
                    fallback
                } else {
                    end.max(fallback)
                        .saturating_add(u64::from(sample_rate).saturating_mul(tail_seconds))
                },
                0,
            )
        }
        FreezeLength::Range {
            start,
            end,
            tail_seconds,
        } => {
            let tail_samples = u64::from(sample_rate).saturating_mul(tail_seconds);
            let Some(total) = range_freeze_total(start, end, tail_samples) else {
                return false;
            };
            (total, start)
        }
    };
    let Some(rendered) =
        render_offline(runtime, total_samples, &playback, progress, wet, silent_before)
    else {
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
        let artifact_path = os_path(path);
        // The streaming writer writes a temp sibling and renames it over
        // `path` only in `finish()`. The detailed outcome separates the
        // two failure shapes (round-35 P3): FailedBeforeRename (cancel/
        // IO mid-write — `path` still holds whatever was there before:
        // nothing in unique render directories, or a pre-existing file
        // an arbitrary-path caller supplied) from FailedAfterRename
        // (rename landed, parent-dir sync failed — `path` now holds
        // THIS stream's unpublished content).
        let artifact_existed_before = artifact_path.symlink_metadata().is_ok();
        match crate::export::write_freeze_audio_detailed(
            artifact_path,
            sample_rate,
            left,
            right,
            write_progress,
        ) {
            crate::export::FreezeAudioWrite::Completed => {}
            crate::export::FreezeAudioWrite::FailedAfterRename => {
                // This stream's own unpublished output replaced whatever
                // was at `path`: removing it is correct in both caller
                // shapes (unique-dir cleanup; arbitrary-path snapshot
                // must not point at unpublished content).
                let _ = std::fs::remove_file(artifact_path);
                return false;
            }
            crate::export::FreezeAudioWrite::FailedBeforeRename => {
                // Remove the artifact only when this stream created it: a
                // fresh file left by a post-rename sync failure would strand
                // the caller's unique render directory (its non-recursive
                // `remove_dir` cleanup on the Rejected outcome silently
                // fails on a non-empty directory — one leaked directory per
                // occurrence). A pre-existing file must survive: the writer
                // never renamed over it, and an existing snapshot may still
                // reference it. (The wet-marker and publish failures below
                // remove unconditionally because by then the stream has
                // completed and `path` holds this freeze's own output.)
                if !artifact_existed_before {
                    let _ = std::fs::remove_file(artifact_path);
                }
                return false;
            }
        }
        if wet && !append_wet_marker(path) {
            let _ = std::fs::remove_file(os_path(path));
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
                wet,
                Some(track),
                expected_layout,
            )
    };
    if published {
        return true;
    }
    if let Some(path) = &artifact {
        let _ = std::fs::remove_file(os_path(path));
    }
    false
}

/// Resolves a caller-supplied path the way `std::filesystem::absolute` did:
/// relative paths get the current directory prepended, nothing is canonicalised.
fn absolute_path(path: &[u8]) -> Option<Vec<u8>> {
    let resolved = std::path::absolute(os_path(path)).ok()?;
    if resolved.as_os_str().is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(resolved.into_os_string().into_vec())
    }
    #[cfg(not(unix))]
    {
        let text = resolved.to_string_lossy().into_owned();
        (!text.is_empty()).then(|| text.into_bytes())
    }
}

/// Chunk id marking a wet freeze artifact on disk. The project document
/// model (outside this host's ownership) carries frozen path/length/rate
/// but no wet flag, so the artifact itself carries it: `restore_from_file`
/// — the path project load, rollback and the restore edit all funnel
/// through — reads the marker back by walking RIFF chunks past `data`.
/// Dry artifacts are byte-identical to the historical writer output; only
/// wet artifacts gain this chunk (and the RIFF size to match).
const FREEZE_WET_CHUNK_ID: &[u8; 4] = b"hirw";

fn append_wet_marker(path: &[u8]) -> bool {
    use std::io::{Read, Seek, SeekFrom, Write};
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(os_path(path))
    else {
        return false;
    };
    let mut riff = [0u8; 4];
    let mut riff_size = [0u8; 4];
    if file.read_exact(&mut riff).is_err()
        || &riff != b"RIFF"
        || file.read_exact(&mut riff_size).is_err()
    {
        return false;
    }
    let declared = u64::from(u32::from_le_bytes(riff_size));
    let Ok(file_len) = file.seek(SeekFrom::End(0)) else {
        return false;
    };
    // One payload byte (the wet flag) plus its even-alignment pad byte.
    const MARKER_TOTAL: u64 = 8 + 1 + 1;
    if file_len != declared + 8 {
        return false;
    }
    let Ok(new_riff_size) = u32::try_from(declared + MARKER_TOTAL) else {
        return false;
    };
    if file.seek(SeekFrom::End(0)).is_err()
        || file.write_all(FREEZE_WET_CHUNK_ID).is_err()
        || file.write_all(&1u32.to_le_bytes()).is_err()
        || file.write_all(&[1u8, 0]).is_err()
        || file.seek(SeekFrom::Start(4)).is_err()
        || file.write_all(&new_riff_size.to_le_bytes()).is_err()
    {
        return false;
    }
    file.flush().is_ok()
}

/// Whether a freeze artifact carries the wet marker chunk. Walks chunk
/// headers only (payloads are seeked over), so a 512 MiB cache costs a
/// handful of reads. Any malformed header reads as dry — the historical
/// meaning — never as wet.
pub(crate) fn freeze_artifact_is_wet(path: &[u8]) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(os_path(path)) else {
        return false;
    };
    let mut header = [0u8; 12];
    if file.read_exact(&mut header).is_err()
        || &header[0..4] != b"RIFF"
        || &header[8..12] != b"WAVE"
    {
        return false;
    }
    let riff_size = u64::from(u32::from_le_bytes(header[4..8].try_into().unwrap()));
    let Ok(file_len) = file.seek(SeekFrom::End(0)) else {
        return false;
    };
    let bound = file_len.min(if riff_size == u32::MAX as u64 {
        file_len
    } else {
        riff_size + 8
    });
    let mut offset = 12u64;
    while offset + 8 <= bound {
        let mut chunk = [0u8; 8];
        if file.seek(SeekFrom::Start(offset)).is_err()
            || file.read_exact(&mut chunk).is_err()
        {
            return false;
        }
        let size = u64::from(u32::from_le_bytes(chunk[4..8].try_into().unwrap()));
        if &chunk[0..4] == FREEZE_WET_CHUNK_ID {
            if size == 0 {
                return false;
            }
            let mut flag = [0u8; 1];
            return file.read_exact(&mut flag).is_ok() && flag[0] == 1;
        }
        let Some(next) = offset
            .checked_add(8)
            .and_then(|end| end.checked_add(size))
            .and_then(|end| end.checked_add(size & 1))
        else {
            return false;
        };
        offset = next;
    }
    false
}

fn freeze_to_project_end_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
    tail_seconds: u64,
    artifact: Option<Vec<u8>>,
    wet: bool,
    progress: Option<&FreezeProgress>,
) -> bool {
    if !valid_freeze_sample_rate(sample_rate) {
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
        wet,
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
    wet: bool,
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
            wet,
            progress,
        )
    })
}

fn freeze_range_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
    start: u64,
    end: u64,
    tail_seconds: u64,
    artifact: Option<Vec<u8>>,
    wet: bool,
    progress: Option<&FreezeProgress>,
) -> bool {
    if !valid_freeze_sample_rate(sample_rate) || range_freeze_total(start, end, 0).is_none() {
        return false;
    }
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    render_and_publish(
        host,
        track_id,
        FreezeLength::Range {
            start,
            end,
            tail_seconds,
        },
        sample_rate,
        artifact,
        wet,
        progress,
    )
}

/// Padded freeze of `[start, end)` plus `tail_seconds` of processor tail
/// after `end`, streamed to `path` and published under it (see the module
/// doc for the silence-before-start semantics). `host` is a live engine on
/// the control thread.
pub(crate) unsafe fn freeze_range_to_file(
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
    start: u64,
    end: u64,
    tail_seconds: u64,
    path: &str,
    wet: bool,
    progress: Option<&FreezeProgress>,
) -> bool {
    let Some(artifact) = absolute_path(path.as_bytes()).filter(|_| !path.is_empty()) else {
        return false;
    };
    host_ops().is_some_and(|ops| {
        freeze_range_impl(
            &ops,
            host,
            track_id,
            sample_rate,
            start,
            end,
            tail_seconds,
            Some(artifact),
            wet,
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
        || !valid_freeze_sample_rate(sample_rate)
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
            freeze_artifact_is_wet(path),
            None,
            None,
        )
    })
}

fn decode_freeze(path: &[u8], total_samples: u64, sample_rate: u32) -> Option<RenderStorage> {
    if path.is_empty()
        || !valid_freeze_sample_rate(sample_rate)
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
pub(crate) struct FreezeCacheStamp {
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
        let file = std::fs::metadata(os_path(path)).ok()?;
        let (device, inode) = file_identity(&file);
        file.is_file().then_some(Self {
            device,
            inode,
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
                render.wet,
            )
        })
    };
    if published {
        unsafe { hirari_track_frozen_store_retire(session.frozen()) };
        session.mark_layout();
    }
    published
}

/// Outcome of a freeze edit recorded in undo history. The batch worker
/// needs the third variant to report honestly: a plain `false` cannot
/// distinguish "nothing was applied" from "applied, but neither the
/// history record nor its rollback succeeded".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FreezeEditOutcome {
    /// The edit applied and its history entry was recorded (or the edit
    /// changed no freeze state, so there was nothing to record).
    Recorded,
    /// The edit did not take effect: refused up front, failed, or
    /// rolled back after the history record failed.
    Rejected,
    /// The edit applied but stands without a history entry: either
    /// recording failed and rolling back failed too, or the post-edit
    /// history snapshot itself could not be captured. The track is
    /// left in its post-edit state with no undo entry, and
    /// `freeze_history_rejected` is set so the UI poll surfaces the
    /// divergence.
    AppliedUnrecorded,
}

/// Record a control-plane freeze edit. Project hydration uses the raw
/// publication calls, so restoring a saved session adds no history.
/// Callers provide the freeze-format exclusion: the background worker
/// holds the format lock, and the synchronous helper try-locks it
/// (reporting `Rejected` when busy) before delegating here.
pub(crate) fn edit_with_freeze_history_at_current_format(
    engine: &crate::HirariUnifiedEngine,
    track_id: u32,
    freezing: bool,
    edit: impl FnOnce() -> bool,
) -> FreezeEditOutcome {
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
        return FreezeEditOutcome::Rejected;
    };
    if !edit() {
        return FreezeEditOutcome::Rejected;
    }
    let Some(after) = snapshot() else {
        // The edit applied (and may have published the freeze), but the
        // post-edit history snapshot could not be captured — the track
        // session vanished between the two snapshots. The post-edit
        // state stands with no undo entry, exactly like the
        // record-failed-and-rollback-failed branch below: reporting
        // Rejected would claim the track is unchanged (and let sync
        // callers bail + remove the render directory) while the freeze
        // actually stands published. Flag it for the UI poll and keep
        // the artifact, mirroring AppliedUnrecorded semantics.
        engine
            .freeze_history_rejected
            .store(true, Ordering::Release);
        log::warn!(
            "Track {track_id} freeze edit applied but its post-edit history snapshot \
             could not be captured; the edit stands without an undo entry"
        );
        return FreezeEditOutcome::AppliedUnrecorded;
    };
    if before.is_none() && after.is_none() {
        return FreezeEditOutcome::Recorded;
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
        return FreezeEditOutcome::Recorded;
    }
    if !apply_freeze_history(engine, track_id, before.as_ref()) {
        engine
            .freeze_history_rejected
            .store(true, Ordering::Release);
        log::warn!(
            "Could not roll back track freeze after history record failed; \
             freeze state may differ from history"
        );
        // The post-edit state stands without an undo entry: callers
        // must not count this track as not frozen.
        return FreezeEditOutcome::AppliedUnrecorded;
    }
    FreezeEditOutcome::Rejected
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
    is_frozen_impl_checked(ops, host, track_id).unwrap_or(false)
}

/// Evidence-preserving probe (round-35 P3): `None` when the pin or
/// the track session is unavailable, so callers that must distinguish
/// "not frozen" from "could not look" (the sync freeze classifier)
/// never mistake a failed probe for a genuine `false`. The FFI
/// bool above keeps its historical collapse (`None` → `false`).
fn is_frozen_impl_checked(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
) -> Option<bool> {
    let _pin = acquire(ops, host, track_id, false)?;
    let session = TrackSession::open(host, track_id)?;
    Some(unsafe { hirari_track_frozen_store_is_frozen(session.frozen()) })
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
            false,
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

/// Cache-artifact identity for one track: outer `None` = pin/session
/// unavailable (no evidence), inner `None` = no published cache
/// artifact (unfrozen or pathless), `Some(stamp)` = the exact file
/// (device/inode/size/mtime) the frozen snapshot points at. Lets the
/// sync classifier tell a freshly published freeze from a rollback
/// that restored the PREVIOUS artifact (batch 426 degenerate case).
pub(crate) unsafe fn hirari_track_freeze_cache_stamp(
    host: *mut c_void,
    track_id: u32,
) -> Option<Option<FreezeCacheStamp>> {
    let ops = host_ops()?;
    let _pin = acquire(&ops, host, track_id, false)?;
    let session = TrackSession::open(host, track_id)?;
    let render = unsafe { capture_history_render(session.frozen()) };
    Some(
        render
            .as_ref()
            .and_then(|render| FreezeCacheStamp::read(&render.path)),
    )
}

/// Checked internal probe: `None` = pin/session unavailable (see
/// `is_frozen_impl_checked`). Internal Rust callers only.
pub(crate) unsafe fn hirari_track_is_frozen_checked(
    host: *mut c_void,
    track_id: u32,
) -> Option<bool> {
    match host_ops() {
        Some(ops) => is_frozen_impl_checked(&ops, host, track_id),
        None => None,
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

#[cfg(test)]
mod progress_segment_tests {
    use std::sync::atomic::Ordering;

    use super::FreezeProgress;

    #[test]
    fn segment_percent_partitions_the_bar_and_zero_span_is_identity() {
        // Never segmented (legacy single-track jobs): raw passes through.
        assert_eq!(FreezeProgress::segment_percent(0, 0, 0), 0);
        assert_eq!(FreezeProgress::segment_percent(0, 0, 73), 73);
        assert_eq!(FreezeProgress::segment_percent(0, 0, 100), 100);
        // Two segments: first ends at 50, second ends exactly at 100.
        assert_eq!(FreezeProgress::segment_percent(0, 50, 0), 0);
        assert_eq!(FreezeProgress::segment_percent(0, 50, 50), 25);
        assert_eq!(FreezeProgress::segment_percent(0, 50, 100), 50);
        assert_eq!(FreezeProgress::segment_percent(50, 50, 0), 50);
        assert_eq!(FreezeProgress::segment_percent(50, 50, 100), 100);
        // Three segments: 0..=33, 33..=66, 66..=100.
        assert_eq!(FreezeProgress::segment_percent(0, 33, 100), 33);
        assert_eq!(FreezeProgress::segment_percent(33, 33, 100), 66);
        assert_eq!(FreezeProgress::segment_percent(66, 34, 100), 100);
        // Raw percents above 100 saturate inside the segment.
        assert_eq!(FreezeProgress::segment_percent(50, 50, 255), 100);
    }

    #[test]
    fn set_segment_publishes_the_segment_base_and_scales_updates() {
        let progress = FreezeProgress::default();
        progress.set_segment(0, 2);
        assert_eq!(progress.percent(), 0);
        assert!(progress.update(100));
        assert_eq!(progress.percent(), 50);
        // Starting the next segment resets to its base, never backwards
        // past what the finished segment published.
        progress.set_segment(1, 2);
        assert_eq!(progress.percent(), 50);
        assert!(progress.update(50));
        assert_eq!(progress.percent(), 75);
        assert!(progress.update(100));
        assert_eq!(progress.percent(), 100);
        // A single-track job is one full-width segment: identity.
        progress.set_segment(0, 1);
        assert_eq!(progress.percent(), 0);
        assert!(progress.update(42));
        assert_eq!(progress.percent(), 42);
    }

    #[test]
    fn set_segment_rearms_publish_gate_without_resurrecting_cancel() {
        // Segment 1 publishes (RUNNING -> COMMITTING); segment 2 must
        // be able to publish again on the same shared progress.
        let progress = FreezeProgress::default();
        progress.set_segment(0, 2);
        assert!(progress.begin_publish(), "first segment publishes");
        assert!(!progress.begin_publish(), "stage stays COMMITTING");
        progress.set_segment(1, 2);
        assert!(progress.begin_publish(), "second segment publishes again");
        // A cancel between segments is never resurrected by re-arming.
        let cancelled = FreezeProgress::default();
        cancelled.set_segment(0, 2);
        assert!(cancelled.cancel());
        cancelled.set_segment(1, 2);
        assert!(cancelled.cancelled());
        assert!(!cancelled.update(10), "updates refuse after cancel");
        assert!(!cancelled.begin_publish(), "cancelled segment cannot publish");
    }

    #[test]
    fn cancel_during_committing_latches_and_stops_the_next_segment() {
        // Segment 1's publish wins the gate (RUNNING -> COMMITTING);
        // a cancel landing in that window cannot un-win it, so it
        // latches: the in-flight segment still completes, and the
        // latch stops the batch at the next segment boundary.
        let progress = FreezeProgress::default();
        progress.set_segment(0, 2);
        assert!(progress.begin_publish(), "first segment is committing");
        assert!(
            progress.cancel(),
            "cancel during COMMITTING is accepted as a latch"
        );
        assert!(progress.cancelled(), "latched cancel is observable");
        assert!(
            progress.pending_cancel.load(Ordering::Acquire),
            "the latch itself is set"
        );
        // The worker boundary for the next segment: set_segment must
        // not clear the latch or re-arm the publish gate past it.
        progress.set_segment(1, 2);
        assert!(
            progress.pending_cancel.load(Ordering::Acquire),
            "set_segment never clears a latched cancel"
        );
        assert!(progress.cancelled(), "cancel survives the boundary");
        assert!(
            !progress.begin_publish(),
            "the next segment cannot publish after a latched cancel"
        );
        assert!(!progress.update(50), "updates refuse after a latched cancel");
        // Idempotent: a repeated cancel stays accepted and cancelled.
        assert!(progress.cancel());
        assert!(progress.cancelled());
    }

    #[test]
    fn cancel_before_any_segment_is_never_resurrected_by_set_segment() {
        // Cancel requested before the worker's first segment (stage
        // still RUNNING): immediate, latched, and segment setup keeps
        // it cancelled.
        let progress = FreezeProgress::default();
        assert!(progress.cancel());
        progress.set_segment(0, 2);
        assert!(progress.cancelled());
        assert!(!progress.begin_publish());
        assert!(!progress.update(10));
    }
}

#[cfg(test)]
mod freeze_message_tests {
    use super::{
        freeze_applied_unrecorded_message, freeze_batch_failure_message,
        freeze_cancelled_message,
    };

    #[test]
    fn cancel_message_carries_the_frozen_count_for_batches_only() {
        // Single-track jobs keep the historical bare string.
        assert_eq!(freeze_cancelled_message(0, 1), "Track freeze cancelled");
        assert_eq!(
            freeze_cancelled_message(0, 2),
            "Track freeze cancelled (0 of 2 tracks frozen before the \
             cancellation; each frozen track can be unfrozen or undone individually)"
        );
        assert_eq!(
            freeze_cancelled_message(1, 3),
            "Track freeze cancelled (1 of 3 tracks frozen before the \
             cancellation; each frozen track can be unfrozen or undone individually)"
        );
    }

    #[test]
    fn failure_message_names_the_track_and_the_frozen_before_count() {
        assert_eq!(
            freeze_batch_failure_message(7, 0, 1),
            "The engine could not freeze this track"
        );
        assert_eq!(
            freeze_batch_failure_message(7, 1, 3),
            "The engine could not freeze track 7 (1 of 3 tracks frozen before \
             the failure; each frozen track can be unfrozen or undone individually)"
        );
    }

    #[test]
    fn applied_unrecorded_message_counts_the_published_track_as_frozen() {
        // History record and rollback both failed: the track stands
        // frozen, so the count includes it (frozen_before + 1). The
        // batch suffix claims undoability only for the previously
        // frozen (recorded) tracks; track 7 has no undo entry.
        let batch = freeze_applied_unrecorded_message(7, 1, 3);
        assert_eq!(
            batch,
            "Track 7 was frozen but its freeze history could not be recorded \
             (2 of 3 tracks frozen; each previously frozen track can be \
             unfrozen or undone individually, but track 7 stands frozen \
             without an undo entry (unfreeze it individually))"
        );
        assert!(
            !batch.contains("each frozen track can be unfrozen or undone individually"),
            "batch suffix must not claim undoability for the unrecorded track: {batch}"
        );
        // First track of a batch unrecorded: no recorded track exists,
        // so nothing may be described as undoable.
        let first = freeze_applied_unrecorded_message(7, 0, 3);
        assert_eq!(
            first,
            "Track 7 was frozen but its freeze history could not be recorded \
             (1 of 3 tracks frozen; it stands frozen without an undo entry \
             (unfreeze it individually))"
        );
        assert!(
            !first.contains("undone"),
            "no recorded track to undo in a first-track failure: {first}"
        );
        // Single-track (the sync diagnostic callers pass 0/1): honest
        // about the missing undo entry, with no undo claim at all.
        let single = freeze_applied_unrecorded_message(7, 0, 1);
        assert_eq!(
            single,
            "Track 7 was frozen but its freeze history could not be recorded; \
             it stands frozen without an undo entry (unfreeze it individually)"
        );
        assert!(
            !single.contains("undone"),
            "single unrecorded freeze must not claim undoability: {single}"
        );
    }
}

#[cfg(test)]
mod range_freeze_tests {
    use super::{apply_silent_before, range_freeze_total};

    #[test]
    fn range_total_is_end_plus_tail_and_rejects_empty_ranges() {
        assert_eq!(range_freeze_total(1_000, 3_000, 0), Some(3_000));
        assert_eq!(range_freeze_total(1_000, 3_000, 48_000), Some(51_000));
        assert_eq!(range_freeze_total(3_000, 3_000, 0), None);
        assert_eq!(range_freeze_total(3_001, 3_000, 0), None);
        assert_eq!(range_freeze_total(0, u64::MAX, 1), None);
        // A zero start is a full freeze: length is just end + tail.
        assert_eq!(range_freeze_total(0, 44_100, 0), Some(44_100));
    }

    #[test]
    fn silent_before_gates_whole_and_straddling_blocks() {
        // Entirely before the range: everything is gated.
        let mut block = [1.0f32; 8];
        apply_silent_before(&mut block, 0, 16);
        assert_eq!(block, [0.0; 8]);
        // Straddling: only samples before the start are gated, the rest
        // (inside the range) keep their captured audio.
        let mut block = [1.0f32; 8];
        apply_silent_before(&mut block, 12, 16);
        assert_eq!(block, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        // At/after the start and for full freezes: untouched.
        let mut block = [1.0f32; 8];
        apply_silent_before(&mut block, 16, 16);
        assert_eq!(block, [1.0; 8]);
        apply_silent_before(&mut block, 0, 0);
        assert_eq!(block, [1.0; 8]);
    }
}

#[cfg(test)]
mod freeze_rate_gate_tests {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{
        freeze_impl, freeze_range_impl, freeze_to_project_end_impl, restore_from_file_impl,
        valid_freeze_sample_rate, HirariTrackFreezeHostOps,
    };

    static ACQUIRE_CALLS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn spy_acquire(
        _host: *mut c_void,
        _track_id: u32,
        _wait: bool,
    ) -> *mut c_void {
        ACQUIRE_CALLS.fetch_add(1, Ordering::AcqRel);
        std::ptr::null_mut()
    }

    unsafe extern "C" fn noop_release(_raw: *mut c_void) {}

    unsafe extern "C" fn spy_block_size(_host: *mut c_void) -> u32 {
        512
    }

    fn spy_ops() -> HirariTrackFreezeHostOps {
        HirariTrackFreezeHostOps {
            acquire: Some(spy_acquire),
            release: Some(noop_release),
            block_size: Some(spy_block_size),
        }
    }

    #[test]
    fn freeze_rates_follow_the_shared_supported_range() {
        for accepted in [8_000u32, 44_100, 48_000, 384_000] {
            assert!(valid_freeze_sample_rate(accepted), "rate {accepted}");
        }
        for rejected in [0u32, 1, 7_999, 384_001, u32::MAX] {
            assert!(!valid_freeze_sample_rate(rejected), "rate {rejected}");
        }
    }

    #[test]
    fn out_of_range_rates_are_refused_before_the_track_is_acquired() {
        // The acquire spy returns null, so every entrance that admits the
        // rate stops at acquisition; the refusal this pins is observable
        // purely as "acquire was (not) reached". Out-of-range rates must
        // be refused before acquisition (no render is ever started for a
        // rate the freeze writer and the frozen store both refuse), while
        // an in-range rate still reaches acquisition exactly as before.
        let ops = spy_ops();
        let host = std::ptr::null_mut();
        for rejected in [1u32, 7_999, 384_001] {
            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!freeze_impl(&ops, host, 1, 100, rejected, None));
            assert_eq!(
                ACQUIRE_CALLS.load(Ordering::Acquire),
                0,
                "freeze {rejected}"
            );

            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!freeze_to_project_end_impl(
                &ops, host, 1, rejected, 2, None, false, None,
            ));
            assert_eq!(
                ACQUIRE_CALLS.load(Ordering::Acquire),
                0,
                "project-end {rejected}"
            );

            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!freeze_range_impl(
                &ops, host, 1, rejected, 0, 1_000, 0, None, false, None,
            ));
            assert_eq!(ACQUIRE_CALLS.load(Ordering::Acquire), 0, "range {rejected}");

            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!restore_from_file_impl(
                &ops,
                host,
                1,
                b"fake.wav",
                100,
                rejected
            ));
            assert_eq!(
                ACQUIRE_CALLS.load(Ordering::Acquire),
                0,
                "restore {rejected}"
            );
        }
        for accepted in [8_000u32, 48_000, 384_000] {
            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!freeze_impl(&ops, host, 1, 100, accepted, None));
            assert_eq!(
                ACQUIRE_CALLS.load(Ordering::Acquire),
                1,
                "freeze {accepted}"
            );
        }
    }
}
