//! Rust-owned process supervisor for the isolated plugin worker.
//!
//! The worker (a separate OS process) is the only component allowed to load
//! VST3/AU/CLAP binaries. This module owns everything on the host side of that
//! boundary: spawning and reaping the helper, the control/status pipes, the
//! shared-memory mailbox, request/response framing and validation, timeouts,
//! restart policy, and teardown.
//!
//! The C++ side is the engine's `ProcessSandboxProcessor` DSP boundary only; it
//! names this host directly instead of forwarding through another C++ wrapper.

use std::cell::UnsafeCell;
use std::ffi::{c_char, c_void, CString};
use std::path::Path;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicPtr, AtomicU32, AtomicU64, AtomicU8, Ordering,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hirari_plugin_protocol::{
    hirari_midi_extended_ring_init, hirari_midi_extended_ring_push, state_checksum, validate_state,
    MAX_STATE_BYTES, RING_STORAGE_BYTES, STATE_ERROR_NONE, STATE_PROTOCOL_VERSION,
};

pub use hirari_plugin_protocol::mailbox::AUDIO_BLOCK_PROTOCOL_VERSION;
pub use hirari_plugin_protocol::mailbox::{
    MAX_ARA_ARCHIVE_BYTES, MAX_ARA_NOTE_SEGMENTS, MAX_CHANNELS, MAX_FRAMES, MAX_MIDI_EVENTS,
    MAX_MIDI_PAYLOAD_BYTES, MAX_PARAMETER_CHANGES,
};

pub const FAILURE_NONE: u8 = 0;
pub const FAILURE_MISSING_HELPER: u8 = 1;
pub const FAILURE_INVALID_PLUGIN_PATH: u8 = 2;
pub const FAILURE_SPAWN_FAILED: u8 = 3;
pub const FAILURE_HANDSHAKE_TIMEOUT: u8 = 4;
pub const FAILURE_PLUGIN_LOAD_FAILED: u8 = 5;
pub const FAILURE_PLUGIN_ABI_INVALID: u8 = 6;
pub const FAILURE_PLUGIN_INSTANCE_FAILED: u8 = 7;
pub const FAILURE_SECURITY_SETUP_FAILED: u8 = 8;
pub const FAILURE_PLUGIN_FORMAT_UNSUPPORTED: u8 = 9;
pub const FAILURE_PLUGIN_QUARANTINED: u8 = 10;
pub const FAILURE_PROCESS_EXITED: u8 = 11;
pub const FAILURE_PROCESS_HUNG: u8 = 12;
pub const FAILURE_PROCESS_FAILED: u8 = 13;
pub const FAILURE_UNSUPPORTED_PLATFORM: u8 = 14;

pub const STATE_ERROR_NONE_CODE: u8 = 0;
pub const STATE_ERROR_OVERSIZE: u8 = 1;
pub const STATE_ERROR_VERSION: u8 = 2;
pub const STATE_ERROR_CHECKSUM: u8 = 3;
pub const STATE_ERROR_PLUGIN: u8 = 4;
pub const STATE_ERROR_UNAVAILABLE: u8 = 5;
pub const STATE_ERROR_BUSY: u8 = 6;
pub const STATE_ERROR_TIMEOUT: u8 = 7;

// The mailbox layout has exactly one owner: `hirari_plugin_protocol::mailbox`.
// The host and the isolated worker map the same shm object, so a second
// definition here could drift silently and corrupt the protocol.
pub use hirari_plugin_protocol::mailbox::{
    AraNoteSegmentStaging, SharedAudioBlock, StereoBlock, WireMidiEvent, WireParameterChange,
    MAX_AUX_OUTPUT_BUSES,
};

#[derive(Clone, Copy)]
struct Generation {
    project: u64,
    plugin: u64,
    audio: u64,
    state: u64,
}

impl Generation {
    fn valid(self) -> bool {
        self.project != 0 && self.plugin != 0 && self.audio != 0 && self.state != 0
    }
}

struct AudioState {
    sequence: u64,
    last_submitted: u64,
    pending_input: [[f32; MAX_FRAMES]; MAX_CHANNELS],
    pending_midi: [WireMidiEvent; MAX_MIDI_EVENTS],
    pending_midi_count: u32,
    pending_parameter_count: u32,
    pending_channels: u32,
    pending_frames: u32,
    pending_age_frames: u64,
    overrun_reported_for_sequence: bool,
    sequence_had_overrun: bool,
    completed_sequence_had_overrun: bool,
    output_midi: [WireMidiEvent; MAX_MIDI_EVENTS],
    output_midi_count: u32,
    /// Staged extra output-bus planes (protocol v15) for the last
    /// collected block, copied at the same collection point as the
    /// main stereo output so the worker cannot overwrite them while
    /// a later reader copies them out.
    aux_outputs: [StereoBlock; MAX_AUX_OUTPUT_BUSES],
    aux_output_count: u32,
}

/// Allocate and zero `T` directly in its final heap location. Passing a large
/// initialized aggregate to `Box::new` still materializes a stack temporary,
/// which can overflow the small stacks used by host/test threads.
///
/// # Safety
///
/// The all-zero bit pattern must be valid for `T`.
unsafe fn zeroed_box<T>() -> Box<T> {
    let allocation = Box::<T>::new_uninit();
    let pointer = Box::into_raw(allocation).cast::<T>();
    unsafe { pointer.write_bytes(0, 1) };
    unsafe { Box::from_raw(pointer) }
}

impl AudioState {
    fn reset_for_new_worker(&mut self) {
        self.sequence = 0;
        self.last_submitted = 0;
        self.pending_midi_count = 0;
        self.pending_parameter_count = 0;
        self.pending_channels = 0;
        self.pending_frames = 0;
        self.pending_age_frames = 0;
        self.overrun_reported_for_sequence = false;
        self.sequence_had_overrun = false;
        self.completed_sequence_had_overrun = false;
        self.output_midi_count = 0;
        self.aux_output_count = 0;
    }
}

struct ParameterQueue {
    // The Box and array are shared immutably; only an individually published
    // slot is mutable. Keeping UnsafeCell per slot avoids creating overlapping
    // references to the Box while producer and consumer access different slots.
    slots: Box<[UnsafeCell<WireParameterChange>; MAX_PARAMETER_CHANGES]>,
    write: AtomicU64,
    read: AtomicU64,
}

pub(crate) struct StateControl {
    generation: Generation,
    sequence: u64,
    cache: Vec<u8>,
}

/// Host-side ARA session request + archive cache. The worker binds
/// (and restores) at load from the fresh shared mapping, so the
/// request and the persisted archive must live here across restarts
/// and be re-seeded into each new mapping before spawn.
pub(crate) struct AraSessionCache {
    enabled: bool,
    sample_count: u64,
    sample_rate: f64,
    channels: u32,
    archive_id: String,
    archive: Vec<u8>,
    /// Host native parent window handle for editor-view attach
    /// (X11 Window ID on Linux, NSView pointer on macOS; 0 = none).
    editor_parent_handle: u64,
    /// Sanitized host-published editor content scale (`f32` bits;
    /// 0 = unknown). Mirrors `editor_parent_handle`: cached here so
    /// every fresh mapping is seeded before spawn, and mirrored into
    /// a live worker's mailbox on change.
    editor_content_scale_bits: u32,
}

impl Default for AraSessionCache {
    fn default() -> Self {
        Self {
            enabled: false,
            sample_count: 0,
            sample_rate: 0.0,
            channels: 0,
            archive_id: String::new(),
            archive: Vec::new(),
            editor_parent_handle: 0,
            editor_content_scale_bits: 0,
        }
    }
}

pub(crate) struct Control {
    plugin_path: String,
    requested_format: String,
    sample_rate: f64,
    max_block_size: u32,
    channels: u32,
    pid: i32,
    control_fd: i32,
    status_fd: i32,
    shared_fd: i32,
    shared_name: String,
    mapped: *mut SharedAudioBlock,
    mapped_len: usize,
    restart_attempts: u32,
    next_restart_time: Option<Instant>,
    last_heartbeat: u64,
    last_completed_sequence: u64,
    last_heartbeat_time: Instant,
    last_progress_time: Instant,
    /// When the current worker process started; a long stable run
    /// earns back the automatic-restart budget (see poll_health).
    worker_started_at: Instant,
    /// PIDs of former workers that have not been reaped yet (killed as a
    /// group but still our zombies). Kept so a deferred teardown can reap
    /// them before their pid/pgid could ever be reused.
    unreaped_pids: Vec<i32>,
    /// A teardown stopped with the shared mapping still held by audio
    /// calls (or an unreaped child); `close_ipc_fds`/`release_shared`
    /// must be retried via `retry_deferred_locked` instead of running
    /// inline.
    deferred_release: bool,
}

/// Opaque host handle. The engine's audio thread calls `process`/`stage_*`
/// through a shared reference while control-thread lifecycle methods are
/// serialized by `control`; all cross-thread state is atomic or guarded.
pub struct SandboxHost {
    control: Mutex<Control>,
    state: Mutex<StateControl>,
    shared: AtomicPtr<SharedAudioBlock>,
    process_alive: AtomicBool,
    /// Lock-free snapshot of `Control.pid` for the contended `Box`-path
    /// drop fallback (round-21 S1 residual): that path may not lock
    /// `control`, so it reads this mirror, probes the pid with
    /// `WNOWAIT` (still our running/zombie child), and SIGKILLs the
    /// worker group before deliberately leaking the plain fds/mapping.
    /// Writers -- every `Control.pid` transition, all under the
    /// control lock except construction and the contended-drop clear:
    /// `SandboxHost::new` (-1), `start_locked` at spawn (= child),
    /// `stop_locked` pid<=0/reap-success exits (-1),
    /// `poll_health_locked` leader-exit site (-1), `retry_deferred_locked`
    /// completion (-1), `take_drop_finisher_resources` extraction (-1,
    /// before the finisher reaps), `drop_teardown_locked` final (-1),
    /// and the contended leak path itself (clears after signalling).
    /// Parked/deferred branches intentionally leave the mirror equal
    /// to `control.pid` (still our child). Readers probe before
    /// signalling, so a mirror left stale by a reap between snapshot
    /// and signal resolves to `Absent` and is never signalled.
    worker_pid_mirror: AtomicI32,
    // Drain counters live in their own allocations (round-18 P1-1/P2-6):
    // access guards and the detached drop finisher each hold an `Arc`
    // clone, so a guard that outlives the host allocation (descheduled
    // audio thread resumed after drop) still decrements valid memory,
    // and the finisher can poll drain after the host is gone. Loads /
    // `fetch_add` / `fetch_sub` through the `Arc` deref are unchanged.
    process_calls: Arc<AtomicU32>,
    shared_users: Arc<AtomicU32>,
    state_transition: AtomicBool,
    failure: AtomicU8,
    last_state_error: AtomicU8,
    last_process_overrun: AtomicBool,
    sample_rate_bits: AtomicU64,
    configured_channels: AtomicU32,
    // Keep the large fixed-capacity staging buffers off the constructor's
    // stack. They are allocated once during host creation; the audio callback
    // only accesses the stable heap allocations.
    audio: UnsafeCell<Box<AudioState>>,
    parameters: ParameterQueue,
    // Lifecycle recovery state. The processor object in C++ only forwards the
    // facts (late block, missing output); the streak, the latch and the
    // prepared configuration are decided here.
    recovery_failed: AtomicBool,
    consecutive_overruns: AtomicU32,
    prepared_rate_bits: AtomicU64,
    prepared_block: AtomicU32,
    /// Processor latency in samples, published by the worker at load time
    /// and read by the PDC solve through the chain node.
    latency_samples: AtomicU32,
    /// Sidechain delivery context: engine gate plus the (destination track,
    /// plugin index) link key. Null gate disables sidechain input.
    sidechain_gate: AtomicPtr<c_void>,
    sidechain_track: AtomicU32,
    sidechain_plugin: AtomicU32,
    parameter_cache: crate::plugin_parameter_snapshot::Snapshot,
    /// ARA session request + archive cache, re-seeded into every new
    /// shared mapping at worker start (see `AraSessionCache`).
    ara_session: Mutex<AraSessionCache>,
}

// SAFETY: The audio-thread-owned `audio` cell is only touched by `process`,
// `reset_staged_midi`, `stage_input_midi`, and the output accessors, which the
// engine calls from its single audio callback. Control-thread lifecycle
// operations serialize through `control`; shared-memory operations also pin
// the mapping with `shared_users` until their access ends.
unsafe impl Send for SandboxHost {}
unsafe impl Sync for SandboxHost {}

static SHARED_NAME_COUNTER: AtomicU64 = AtomicU64::new(0);

fn lock_control<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn sequence_reached(completed: u64, requested: u64) -> bool {
    (completed.wrapping_sub(requested) as i64) >= 0
}

/// Initial rate for a freshly constructed host, before any gated
/// prepare/reconfigure can run (the worker takes it as-is at spawn):
/// supported rates pass through, everything else falls back to
/// 44.1 kHz, the previous normalization for non-finite/non-positive
/// input. Admission matches the shared rate range used by
/// prepare/reconfigure.
fn normalized_initial_sample_rate(sample_rate: f64) -> f64 {
    if crate::dsp_limits::is_supported_sample_rate(sample_rate) {
        sample_rate
    } else {
        44_100.0
    }
}

impl SandboxHost {
    fn new(
        plugin_path: String,
        sample_rate: f64,
        max_block_size: u32,
        channels: u32,
        requested_format: String,
    ) -> Box<Self> {
        let now = Instant::now();
        let normalized_rate = normalized_initial_sample_rate(sample_rate);
        Box::new(Self {
            control: Mutex::new(Control {
                plugin_path,
                requested_format,
                sample_rate: normalized_rate,
                max_block_size: max_block_size.clamp(1, MAX_FRAMES as u32),
                channels: channels.clamp(1, MAX_CHANNELS as u32),
                pid: -1,
                control_fd: -1,
                status_fd: -1,
                shared_fd: -1,
                shared_name: String::new(),
                mapped: std::ptr::null_mut(),
                mapped_len: std::mem::size_of::<SharedAudioBlock>(),
                restart_attempts: 0,
                next_restart_time: None,
                last_heartbeat: 0,
                last_completed_sequence: 0,
                last_heartbeat_time: now,
                last_progress_time: now,
                worker_started_at: now,
                unreaped_pids: Vec::new(),
                deferred_release: false,
            }),
            state: Mutex::new(StateControl {
                generation: Generation {
                    project: 0,
                    plugin: 0,
                    audio: 0,
                    state: 0,
                },
                sequence: 0,
                cache: Vec::new(),
            }),
            shared: AtomicPtr::new(std::ptr::null_mut()),
            process_alive: AtomicBool::new(false),
            worker_pid_mirror: AtomicI32::new(-1),
            process_calls: Arc::new(AtomicU32::new(0)),
            shared_users: Arc::new(AtomicU32::new(0)),
            state_transition: AtomicBool::new(false),
            failure: AtomicU8::new(FAILURE_NONE),
            last_state_error: AtomicU8::new(STATE_ERROR_NONE_CODE),
            last_process_overrun: AtomicBool::new(false),
            sample_rate_bits: AtomicU64::new(normalized_rate.to_bits()),
            configured_channels: AtomicU32::new(channels.clamp(1, MAX_CHANNELS as u32)),
            // SAFETY: AudioState and WireParameterChange contain only
            // integer/float/bool aggregates whose zero bit patterns are valid.
            audio: UnsafeCell::new(unsafe { zeroed_box::<AudioState>() }),
            parameters: ParameterQueue {
                slots: unsafe {
                    zeroed_box::<[UnsafeCell<WireParameterChange>; MAX_PARAMETER_CHANGES]>()
                },
                write: AtomicU64::new(0),
                read: AtomicU64::new(0),
            },
            recovery_failed: AtomicBool::new(false),
            consecutive_overruns: AtomicU32::new(0),
            prepared_rate_bits: AtomicU64::new(normalized_rate.to_bits()),
            prepared_block: AtomicU32::new(max_block_size.clamp(1, MAX_FRAMES as u32)),
            latency_samples: AtomicU32::new(0),
            sidechain_gate: AtomicPtr::new(std::ptr::null_mut()),
            sidechain_track: AtomicU32::new(0),
            sidechain_plugin: AtomicU32::new(0),
            parameter_cache: crate::plugin_parameter_snapshot::Snapshot::new(),
            ara_session: Mutex::new(AraSessionCache::default()),
        })
    }

    #[inline]
    fn audio_state(&self) -> &AudioState {
        // SAFETY: Audio-thread-only state; see the `SandboxHost` comment. The
        // Box keeps the staging allocation stable for the host's lifetime.
        unsafe { &**self.audio.get() }
    }

    #[inline]
    #[allow(clippy::mut_from_ref)] // audio-thread-only interior state by design
    fn audio_state_mut(&self) -> &mut AudioState {
        // SAFETY: Audio-thread-only state; see the `SandboxHost` comment. The
        // Box keeps the staging allocation stable for the host's lifetime.
        unsafe { &mut **self.audio.get() }
    }

    #[inline]
    fn shared(&self) -> *mut SharedAudioBlock {
        self.shared.load(Ordering::Acquire)
    }

    fn acquire_shared_access(&self) -> Option<SharedAccess> {
        // Keep access registration and gate checks in one total order with
        // teardown's close-and-drain sequence.
        self.shared_users.fetch_add(1, Ordering::SeqCst);
        if !self.process_alive.load(Ordering::SeqCst)
            || self.state_transition.load(Ordering::SeqCst)
        {
            self.shared_users.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        let ptr = self.shared.load(Ordering::Acquire);
        if ptr.is_null() {
            self.shared_users.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(SharedAccess {
            users: Arc::clone(&self.shared_users),
            ptr,
        })
    }

    fn acquire_audio_access(&self) -> Option<AudioAccess> {
        self.process_calls.fetch_add(1, Ordering::SeqCst);
        if !self.process_alive.load(Ordering::SeqCst)
            || self.state_transition.load(Ordering::SeqCst)
        {
            self.process_calls.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(AudioAccess {
            calls: Arc::clone(&self.process_calls),
        })
    }

    /// Clones of the drain-counter allocations for the detached drop
    /// finisher, which polls them after this host may already be gone.
    #[inline]
    fn drain_counters(&self) -> (Arc<AtomicU32>, Arc<AtomicU32>) {
        (
            Arc::clone(&self.process_calls),
            Arc::clone(&self.shared_users),
        )
    }

    /// The drain predicate shared with `wait_for_audio_calls`: no audio
    /// call (`process_calls`) and no shared-mapping user (`shared_users`)
    /// is live. Callers must publish `process_alive = false` first so no
    /// new guard can pass the acquire gate (acquire increments its
    /// counter SeqCst before checking the gate).
    #[inline]
    fn audio_calls_drained(&self) -> bool {
        self.process_calls.load(Ordering::SeqCst) == 0
            && self.shared_users.load(Ordering::SeqCst) == 0
    }

    #[inline]
    fn is_alive(&self) -> bool {
        self.process_alive.load(Ordering::Acquire)
    }

    #[inline]
    fn failure(&self) -> u8 {
        self.failure.load(Ordering::Acquire)
    }

    #[inline]
    fn sample_rate(&self) -> f64 {
        f64::from_bits(self.sample_rate_bits.load(Ordering::Acquire))
    }

    pub(crate) fn worker_pid(&self) -> i32 {
        lock_control(&self.control).pid
    }
}

impl Drop for SandboxHost {
    fn drop(&mut self) {
        // Ownership cases (round-18 P1-1/P2-6):
        // - Production (`Arc<SandboxHost>` via `SandboxNode`): the node's
        //   drop already ran `teardown_for_drop_arc` with an `Arc` clone,
        //   so this inline pass is normally a no-op (or detached the
        //   remaining plain resources to the finisher).
        // - Direct (`Box<SandboxHost>`, tests): this `&mut self` pass is
        //   the only teardown; it try-locks inline and, if audio calls
        //   outlive its bounded drain, detaches the plain resources to
        //   the drain-gated finisher before the allocation is freed.
        // - Contended try-lock here means another thread holds the
        //   control guard: reading `Control` without the lock (the old
        //   bitwise mutex transfer) is unsound with a live guard, so this
        //   path SIGKILLs the worker group from the lock-free
        //   `worker_pid_mirror` snapshot (probe-gated with `WNOWAIT` so a
        //   stale/reaped pid is never signalled), then deliberately
        //   leaks the plain fds/mapping (never closed or unmapped) and
        //   logs. The `Arc` path avoids this fallback by handing an
        //   `Arc` clone to a finisher thread that locks safely on its
        //   own thread.
        self.teardown_for_drop();
    }
}

#[cfg(unix)]
#[path = "plugin_sandbox_supervision.rs"]
mod supervision;
#[cfg(unix)]
use supervision::{
    configure_spawn_attributes, configure_spawn_file_actions, create_cloexec_pipe,
    observe_child_exit, signal_child_group, wait_for_child, ChildWait,
};
#[path = "plugin_sandbox_lifecycle.rs"]
mod lifecycle;
#[cfg(all(test, unix))]
#[path = "plugin_sandbox_lifecycle_tests.rs"]
mod lifecycle_tests;
#[path = "plugin_sandbox_process.rs"]
mod process;

pub(crate) struct TransitionGuard<'a> {
    flag: &'a AtomicBool,
}

/// Live shared-mapping access. Holds an `Arc` clone of the drain counter
/// instead of `&SandboxHost` (round-18 P1-1): decrementing through the
/// counter allocation stays valid even if the host itself was dropped
/// while this guard was descheduled, and the mapping pointer is never
/// dereferenced after release because `release_shared`/the drop finisher
/// run only once both counters read zero.
pub(crate) struct SharedAccess {
    users: Arc<AtomicU32>,
    ptr: *mut SharedAudioBlock,
}

pub(crate) struct AudioAccess {
    calls: Arc<AtomicU32>,
}

impl Drop for AudioAccess {
    fn drop(&mut self) {
        self.calls.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Drop for SharedAccess {
    fn drop(&mut self) {
        self.users.fetch_sub(1, Ordering::SeqCst);
    }
}

impl<'a> TransitionGuard<'a> {
    fn enter(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self { flag }
    }
}

impl Drop for TransitionGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

/// Lifecycle diagnostics are opt-in so normal host runs stay quiet.
fn debug_log(message: impl AsRef<str>) {
    if std::env::var_os("HIRARI_PLUGIN_DEBUG").is_some() {
        eprintln!("[hirari-plugin-host] {}", message.as_ref());
    }
}

#[cfg(unix)]
fn usleep(microseconds: u32) {
    unsafe {
        libc::usleep(microseconds as libc::c_uint);
    }
}

#[cfg(not(unix))]
fn usleep(_microseconds: u32) {}

#[cfg(unix)]
fn close_fd(fd: i32) {
    if fd >= 0 {
        unsafe {
            libc::close(fd);
        }
    }
}

#[cfg(unix)]
fn duplicate_spawn_source(descriptor: i32) -> i32 {
    unsafe { libc::fcntl(descriptor, libc::F_DUPFD_CLOEXEC, 100) }
}

#[cfg(unix)]
pub(crate) fn plugin_worker_environment_key_allowed(key: &std::ffi::OsStr) -> bool {
    let Some(key) = key.to_str() else {
        return false;
    };
    matches!(
        key,
        "HOME"
            | "USER"
            | "LOGNAME"
            | "PATH"
            | "TMPDIR"
            | "TMP"
            | "TEMP"
            | "LANG"
            | "LC_ALL"
            | "LC_CTYPE"
            | "TZ"
            | "XDG_CONFIG_HOME"
            | "XDG_CACHE_HOME"
            | "XDG_DATA_HOME"
            | "XDG_RUNTIME_DIR"
            | "DISPLAY"
            | "WAYLAND_DISPLAY"
            | "HIRARI_PLUGIN_KIND"
            | "HIRARI_PLUGIN_DEBUG"
            | "HIRARI_PLUGIN_TEST_FAULTS"
            | "HIRARI_PLUGIN_WORKER_CRASH_AFTER_BLOCKS"
            | "HIRARI_PLUGIN_WORKER_DELAY_MS"
            | "HIRARI_CLAP_FIXTURE_CRASH"
            | "HIRARI_CLAP_FIXTURE_DELAY_MS"
            | "HIRARI_CLAP_FIXTURE_STATE_DELAY_MS"
            // Generic equivalents the protocol worker reads first
            // (`env_var_os` / `env_var_os_nonempty` in plugin-protocol).
            // Mirrors the catalog probe allowlist so a feature/fault a
            // probe sees is also visible to the live worker. The
            // `AMEKIT_CLAP_FIXTURE_*` spellings are deliberately NOT
            // forwarded: no generic reader exists (the fixture plug-in
            // reads only the legacy names, in-process). Host-identity
            // variables (`*_PLUGIN_HOST_BIN`, `*_PLUGIN_HOST_PID`)
            // likewise stay excluded; the host injects its own pid.
            | "AMEKIT_PLUGIN_KIND"
            | "AMEKIT_PLUGIN_DEBUG"
            | "AMEKIT_PLUGIN_TEST_FAULTS"
            | "AMEKIT_PLUGIN_WORKER_CRASH_AFTER_BLOCKS"
            | "AMEKIT_PLUGIN_WORKER_DELAY_MS"
            // ARA bring-up diagnostics (stderr only in the adapter);
            // without forwarding, the live worker stayed silent while
            // probes (no env scrub) printed them (batch 454).
            | "HIRARI_ARA_DEBUG"
            | "AMEKIT_ARA_DEBUG"
    )
}

#[cfg(unix)]
pub(crate) fn configure_worker_command(command: &mut std::process::Command) {
    command.env_clear();
    for (key, value) in std::env::vars_os() {
        if plugin_worker_environment_key_allowed(&key) {
            command.env(key, value);
        }
    }
}

#[cfg(unix)]
fn spawn_environment() -> (Vec<CString>, Vec<*mut c_char>) {
    use std::os::unix::ffi::OsStrExt;
    let mut owned: Vec<CString> = Vec::new();
    for (key, value) in
        std::env::vars_os().filter(|(key, _)| plugin_worker_environment_key_allowed(key))
    {
        let mut entry = Vec::new();
        entry.extend_from_slice(key.as_os_str().as_bytes());
        entry.push(b'=');
        entry.extend_from_slice(value.as_os_str().as_bytes());
        if let Ok(entry) = CString::new(entry) {
            owned.push(entry);
        }
    }
    if let Ok(entry) = CString::new(format!("HIRARI_PLUGIN_HOST_PID={}", std::process::id())) {
        owned.push(entry);
    }
    let mut pointers: Vec<*mut c_char> = owned
        .iter()
        .map(|entry| entry.as_ptr() as *mut c_char)
        .collect();
    pointers.push(std::ptr::null_mut());
    (owned, pointers)
}

/// Configured-helper resolution in catalog probe order: the generic
/// `AMEKIT_PLUGIN_HOST_BIN` first, then the legacy
/// `HIRARI_PLUGIN_HOST_BIN`. An empty or non-executable spelling
/// falls through to the next candidate (and ultimately the sibling
/// lookup in [`resolve_helper_path`]), so this launch path agrees
/// with `worker_probe_candidates` in the catalog crate instead of
/// reporting a different worker (or a missing helper) than the probes.
#[cfg(unix)]
fn configured_helper_path(generic: Option<&str>, legacy: Option<&str>) -> Option<String> {
    for configured in [generic, legacy].into_iter().flatten() {
        if !configured.is_empty() && is_executable(configured) {
            return Some(configured.to_owned());
        }
    }
    None
}

#[cfg(unix)]
fn resolve_helper_path() -> Option<String> {
    if let Some(configured) = configured_helper_path(
        std::env::var("AMEKIT_PLUGIN_HOST_BIN").ok().as_deref(),
        std::env::var("HIRARI_PLUGIN_HOST_BIN").ok().as_deref(),
    ) {
        return Some(configured);
    }
    // Match the previous `_NSGetExecutablePath` behavior on macOS and the
    // sibling-lookup contract on other Unix targets. Cargo integration and
    // unit tests run out of `target/<profile>/deps`, one level below the
    // worker binary; without the parent lookup every sandbox test reports
    // `missing-helper` even though the binary was built next to it.
    // After `cargo clean` the worker is absent from both directories;
    // restore errors then carry a hint (see `sandbox_failure_hint` in
    // plugin_sandbox_status_text) naming the worker build command and
    // the AMEKIT_PLUGIN_HOST_BIN / HIRARI_PLUGIN_HOST_BIN override above.
    let executable = std::env::current_exe().ok()?;
    let siblings = [executable.parent()?, executable.parent()?.parent()?];
    for directory in siblings {
        let bundled = directory.join("hirari-plugin-host-worker");
        if let Some(bundled) = bundled.to_str().filter(|path| is_executable(path)) {
            return Some(bundled.to_string());
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(path: &str) -> bool {
    let Ok(name) = CString::new(path) else {
        return false;
    };
    unsafe { libc::access(name.as_ptr(), libc::X_OK) == 0 }
}

fn ready_timeout_ms() -> i32 {
    const DEFAULT_READY_TIMEOUT_MS: i64 = 30_000;
    match std::env::var("HIRARI_PLUGIN_READY_TIMEOUT_MS") {
        Ok(configured) => configured
            .parse::<i64>()
            .ok()
            .map(|value| value.clamp(1000, 120_000) as i32)
            .unwrap_or(DEFAULT_READY_TIMEOUT_MS as i32),
        Err(_) => DEFAULT_READY_TIMEOUT_MS as i32,
    }
}

fn format_for_path(path: &str) -> &'static str {
    let normalized = path.to_ascii_lowercase();
    if normalized.starts_with("builtin://") {
        "builtin"
    } else if normalized.ends_with(".clap") {
        "clap"
    } else if normalized.ends_with(".vst3") {
        "vst3"
    } else if normalized.ends_with(".component") {
        "au"
    } else {
        "auto"
    }
}

const MAX_SANDBOX_PLUGIN_PATH_BYTES: usize = 4096;

/// Byte-level counterpart of `format_for_path` for engine callers: the path
/// may be non-UTF-8, so acceptance only compares ASCII prefixes/suffixes.
pub(crate) fn path_supported(path: &str) -> bool {
    supported_bundle_path(path.as_bytes())
}

fn supported_bundle_path(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_SANDBOX_PLUGIN_PATH_BYTES || bytes.contains(&0) {
        return false;
    }
    let ends_with = |suffix: &[u8]| {
        bytes.len() >= suffix.len()
            && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
    };
    (bytes.len() >= b"builtin://".len()
        && bytes[..b"builtin://".len()].eq_ignore_ascii_case(b"builtin://"))
        || ends_with(b".vst3")
        || ends_with(b".component")
        || ends_with(b".clap")
}

/// Reports whether the engine should attempt to load this path as a sandboxed
/// plugin bundle. This module owns the accepted formats, so the engine no
/// longer normalises and re-checks the suffix itself.
#[no_mangle]
pub unsafe extern "C" fn hirari_plugin_sandbox_path_supported(
    path: *const u8,
    path_len: usize,
) -> bool {
    if path.is_null() || path_len == 0 {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, path_len) };
    supported_bundle_path(bytes)
}

#[cfg(test)]
#[path = "plugin_sandbox_host_path_policy_tests.rs"]
mod plugin_sandbox_host_path_policy_tests;

/// Parses one `--params` probe document into validated parameter records.
/// Malformed entries are skipped; the probe stays fail-open (an empty list
/// just means "no discovery", never a load failure).
pub(crate) fn parse_discovered_parameters(
    json: &str,
) -> Vec<crate::plugin_parameters::PluginParameter> {
    let Ok(document) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(parameters) = document
        .get("parameters")
        .and_then(|value| value.as_array())
    else {
        return Vec::new();
    };
    parameters
        .iter()
        .filter_map(|entry| {
            let id = entry.get("id")?.as_u64()? as u32;
            let name = entry.get("name")?.as_str()?.to_owned();
            let unit = entry.get("unit")?.as_str().unwrap_or("").to_owned();
            let min = entry.get("min")?.as_f64().unwrap_or(0.0);
            let max = entry.get("max")?.as_f64().unwrap_or(1.0);
            let default = entry.get("default")?.as_f64().unwrap_or(0.0);
            let flags = entry.get("flags")?.as_u64().unwrap_or(0);
            let parameter = crate::plugin_parameters::PluginParameter {
                id,
                name,
                unit,
                min,
                max,
                default,
                automatable: flags & 1 != 0,
                read_only: flags & 2 != 0,
            };
            parameter.validate().then_some(parameter)
        })
        .collect()
}

fn worker_format(plugin_path: &str, requested_format: &str) -> String {
    if requested_format.is_empty() || requested_format == "auto" {
        format_for_path(plugin_path).to_string()
    } else {
        requested_format.to_ascii_lowercase()
    }
}

fn new_sandbox_host(
    plugin_path: &str,
    sample_rate: f64,
    max_block_size: u32,
    channels: u32,
    requested_format: &str,
) -> Box<SandboxHost> {
    SandboxHost::new(
        plugin_path.to_string(),
        sample_rate,
        max_block_size,
        channels,
        requested_format.to_string(),
    )
}

/// Chain-owned worker node: the effect chain holds one of these per isolated
/// plugin slot and calls it directly. The C++ engine used to wrap the same host
/// in a `DSP::IProcessor` subclass; the marshalling below is that wrapper.
#[path = "plugin_sandbox_chain.rs"]
pub mod chain;

#[cfg(test)]
mod sandbox_host_initial_rate_tests {
    use super::*;

    #[test]
    fn initial_rate_passes_supported_rates_through_and_falls_back_otherwise() {
        for rate in [8_000.0, 44_100.0, 48_000.0, 192_000.0, 384_000.0] {
            assert_eq!(normalized_initial_sample_rate(rate), rate, "{rate}");
        }
        for rate in [
            0.0,
            -1.0,
            1.0,
            7_999.9,
            384_000.1,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert_eq!(normalized_initial_sample_rate(rate), 44_100.0, "{rate}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn new_host_uses_normalized_initial_rate_everywhere() {
        for (given, expected) in [(48_000.0, 48_000.0), (100.0, 44_100.0), (f64::NAN, 44_100.0)] {
            let host =
                SandboxHost::new("unused.clap".to_owned(), given, 64, 2, "CLAP".to_owned());
            assert_eq!(host.sample_rate(), expected, "{given}");
            assert_eq!(
                f64::from_bits(host.prepared_rate_bits.load(Ordering::Acquire)),
                expected,
                "{given}"
            );
            assert_eq!(lock_control(&host.control).sample_rate, expected, "{given}");
        }
    }
}
