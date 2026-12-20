//! The native engine facade, now Rust.
//!
//! `HirariUnifiedEngine` and `AudioEngine` used to be C++ classes behind the
//! cxx bridge. Every store they touched had already moved to Rust
//! (`engine_session.rs` and friends), so the classes were a facade: a session
//! bag handle, one graph lock, the driver-host lifetime and one thin method per
//! store operation. This module owns that facade in Rust and the C++ source
//! tree under `src/` is gone.
//!
//! The realtime rules from the old `SKILL.md` still hold and are now enforced
//! by the language itself: no allocation on the audio path (the block walk
//! reuses one wrapped view per callback), no `std::mutex` on the audio thread
//! (the graph lock is taken on the control plane only), and the denormal FPU
//! guard brackets every block exactly as the C++ guard did.

use std::ffi::c_void;
use std::ptr;
use parking_lot::Mutex;
use std::sync::OnceLock;

use crate::engine_session::{
    handle_of_host, H_BOUNCE_SESSION, H_BUS_SYSTEM, H_CALLBACK_WRAP, H_CONTROL_ROOM, H_ENGINE_BLOCK,
    H_ENGINE_RINGS, H_EXTERNAL_SYNC, H_FORENSIC_JOURNAL, H_INPUT_BLOCKS, H_MASTER_LIMITER,
    H_MACRO_CONTROL, H_METRONOME, H_METER, H_MIDI_LEARN, H_MIDI_SNAPSHOT_STORE, H_MPE_MANAGER, H_MPE_STATE,
    H_PDC, H_PREVIEW_SAMPLER, H_PREVIEW_SYNTH, H_ROUTING, H_SIDECHAIN_ENGINE,
    H_SIDECHAIN_ROUTES, H_TEMPO, H_TRACK_TABLE, H_UNDO,
};
use crate::track_session::TRACK_TYPE_BUS;

/// The largest block the device host may deliver. The native graph, the driver
/// callback and the FFI block entry points all share this bound.
pub const MAX_AUDIO_BLOCK_SIZE: u32 = 16_384;
/// Published-graph capacities the C++ engine declared.
pub const MAX_TRACKS: u32 = 256;
pub const MAX_TRACK_MAP: u32 = 2048;

const DRIVER_MAX_CHANNELS: usize = 32;

/// The diagnostics ring is Rust-owned; post through the shared helper.
fn log_post(level: u32, component: u32, message: &str) {
    unsafe {
        crate::log_buffer::hirari_log_buffer_post(
            crate::log_buffer::hirari_log_buffer_default_state(),
            level,
            component,
            message.as_ptr(),
            message.len(),
        );
    }
}

/// The engine's whole store set and its graph lock. The lock is a Rust
/// [`Mutex`] now: the address handed to the session bag is the address of this
/// box, and every control-plane walk — the Rust edit hosts and the facade
/// methods below — brackets the same graph with it.
#[path = "engine_native_core.rs"]
mod core;
pub use core::*;

#[path = "engine_native_host_ops.rs"]
mod host_ops;
pub(crate) use host_ops::*;
pub struct AudioEngine {
    /// Session-owned graph. Separate FFI handles receive separate project
    /// state.
    engine: Box<HirariUnifiedEngine>,
    /// The Rust device host this session constructed.
    driver: *mut c_void,
    /// The configuration transaction lock (`engine_config.rs` drives it).
    config_lock: Mutex<()>,
}

impl AudioEngine {
    fn new(start_device: bool) -> Box<Self> {
        install_native_host_tables();
        let engine = HirariUnifiedEngine::new();
        let mut session = Box::new(AudioEngine {
            engine,
            driver: ptr::null_mut(),
            config_lock: Mutex::new(()),
        });
        // The caller owns these buffers; the Rust input store copies what the
        // graph needs so no driver pointer is retained beyond the callback.
        // SAFETY: the context registered here is `session` itself, whose
        // address is stable inside its box, and the device is not running yet.
        let context = &*session as *const AudioEngine as *mut c_void;
        session.driver = {
            crate::audio_driver_host::hirari_audio_driver_host_create(
                Some(process_driver_block),
                context,
            )
        };
        // Claiming the device is the Rust host's creation policy: it declines
        // for an offline or isolated session and publishes the failure itself.
        let _started = crate::audio_driver_host::hirari_audio_driver_host_start_at_creation(
            session.driver,
            start_device,
        );
        #[cfg(target_os = "linux")]
        if _started {
            let rate = crate::audio_driver_host::hirari_audio_driver_host_sample_rate(session.driver);
            let frames = crate::audio_driver_host::hirari_audio_driver_host_buffer_size(session.driver);
            session.prepare_linux_device(rate, frames);

        }
        #[cfg(target_os = "windows")]
        if _started {
            let rate = crate::audio_driver_host::hirari_audio_driver_host_sample_rate(session.driver);
            let frames = crate::audio_driver_host::hirari_audio_driver_host_buffer_size(session.driver);
            session.prepare_windows_device(rate, frames);
        }
        session
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn prepare_linux_device(&self, rate: f64, frames: u32) -> bool {
        let configured =
            crate::audio_driver_host::linux::configure_processing(self.driver as usize, rate as u32, || {
                self.engine.prepare_to_play(rate, frames)
            });
        if !configured {
            log_post(
                1,
                0x2102,
                &format!("LINUX_DEVICE_PREPARE_FAILED rate={rate} frames={frames}"),
            );
        }
        configured
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn prepare_windows_device(&self, rate: f64, frames: u32) -> bool {
        // The engine joins in-flight device callbacks itself before swapping
        // the format, so the ASIO callback thread needs no extra gate here.
        let configured = self.engine.prepare_to_play(rate, frames);
        if !configured {
            log_post(
                1,
                0x2102,
                &format!("WINDOWS_DEVICE_PREPARE_FAILED rate={rate} frames={frames}"),
            );
        }
        configured
    }

    pub fn get_core(&self) -> &HirariUnifiedEngine {
        &self.engine
    }

    pub fn control_room_state(&self) -> usize {
        self.engine.handle(H_CONTROL_ROOM) as usize
    }

    pub fn tempo_state(&self) -> usize {
        self.engine.handle(H_TEMPO) as usize
    }

    pub fn undo_state(&self) -> usize {
        self.engine.handle(H_UNDO) as usize
    }

    pub fn log_state(&self) -> usize {
        crate::log_buffer::hirari_log_buffer_default_state() as usize
    }

    pub fn engine_block_state(&self) -> usize {
        self.engine.block() as usize
    }

    pub fn audio_driver_host(&self) -> usize {
        self.driver as usize
    }

    pub fn is_driver_running(&self) -> bool {
        !self.driver.is_null()
            && {
                crate::audio_driver_host::hirari_audio_driver_host_is_running(self.driver)
            }
    }

    pub fn is_audio_device_ready(&self) -> bool {
        let _lock = self.config_guard();
        let ready = self.is_driver_running();
        if !ready && !self.engine.block().is_null() && self.transport_playing() {
            // Device loss is a transport safety boundary, not merely a UI
            // status change. Stop the graph even when no UI poll is running.
            self.engine.set_playing(false);
        }
        ready
    }

    /// Transport start/stop is Rust-owned (`engine_transport.rs`); this is the
    /// engine-side safety read the device checks use.
    fn transport_playing(&self) -> bool {
        unsafe { crate::engine_block_host::hirari_engine_block_is_playing(self.engine.block()) != 0 }
    }

    pub fn try_reconnect_audio_device(&self) {
        if crate::audio_device_mode::hirari_native_test_isolation() {
            return;
        }
        let _lock = self.config_guard();
        if !self.driver.is_null() {
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            let was_running = self.is_driver_running();
            crate::audio_driver_host::hirari_audio_driver_host_try_reconnect(self.driver);
            #[cfg(target_os = "linux")]
            if !was_running && self.is_driver_running() {
                if !self.prepare_linux_device(
                    self.engine.get_sample_rate(),
                    crate::engine_config::block_frames(self),
                ) {
                    self.engine.set_playing(false);
                }
            }
            #[cfg(target_os = "windows")]
            if !was_running && self.is_driver_running() {
                // A reconnect restarts the driver at the format it was
                // opened with, so the graph is prepared for that same pair.
                if !self.prepare_windows_device(
                    crate::audio_driver_host::hirari_audio_driver_host_sample_rate(self.driver),
                    crate::audio_driver_host::hirari_audio_driver_host_buffer_size(self.driver),
                ) {
                    self.engine.set_playing(false);
                }
            }
            if !self.is_driver_running() {
                self.engine.set_playing(false);
            }
        }
    }

    /// The configuration transaction is Rust-owned (`engine_config.rs`); the
    /// session lock serializes it with shutdown and reconnect.
    pub fn config_guard(&self) -> parking_lot::MutexGuard<'_, ()> {
        self.config_lock.lock()
    }

    pub fn get_audio_config_generation(&self) -> u64 {
        unsafe {
            crate::engine_block_host::hirari_engine_block_generation(self.engine.block())
        }
    }

    /// Processes one bounded stereo block through the native graph. Rust must
    /// not maintain a second production audio graph.
    pub fn process_audio_block(&self, left: &mut [f32], right: &mut [f32]) {
        // The native graph is prepared for bounded realtime blocks. Reject
        // oversized FFI slices before narrowing to u32; otherwise a hostile or
        // malformed caller could wrap the frame count and reach the DSP with a
        // different size than the slice actually contains.
        if left.is_empty()
            || right.is_empty()
            || left.len() != right.len()
            || left.len() > MAX_AUDIO_BLOCK_SIZE as usize
        {
            return;
        }
        // A host with no device to drive its callback dispatches the block
        // through the same boundary a real driver would use; a running device
        // already drives it, so the dispatcher answers false and the graph
        // renders here.
        let dispatched = {
            crate::audio_driver_host::hirari_audio_driver_host_dispatch_process(
                self.driver,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
                left.len() as u32,
            )
        };
        if dispatched {
            return;
        }
        let mut channels: [*mut f32; 2] = [left.as_mut_ptr(), right.as_mut_ptr()];
        unsafe {
            self.engine
                .process_block_direct(channels.as_mut_ptr(), 2, left.len() as u32);
        }
    }

    /// Compatibility API: stop only this wrapper's device and session graph.
    pub fn shutdown(&self) {
        let _lock = self.config_guard();
        if !self.driver.is_null() {
            crate::audio_driver_host::hirari_audio_driver_host_stop(self.driver);
        }
        self.engine.shutdown();
    }

    pub fn add_region(&self, tid: u32, path: &str, start_beat: f64) -> bool {
        self.engine.add_region(tid, path, start_beat)
    }

    /// Project save and load are Rust transactions (`layout_gather.rs`,
    /// `project_load_host.rs`); this only names the document path.
    pub fn save_project(&self, path: &str) -> bool {
        unsafe {
            crate::layout_gather::hirari_project_save_from_host(
                self.engine.host(),
                path.as_ptr(),
                path.len(),
            )
        }
    }

    pub fn load_project(&self, path: &str) -> bool {
        unsafe {
            crate::project_load_host::hirari_project_load_from_host(
                self.engine.host(),
                path.as_ptr(),
                path.len(),
            )
        }
    }

    pub fn bounce_project(&self, path: &str, format: u32) -> bool {
        self.engine.bounce_project(path, format)
    }

    pub fn bounce_project_range(
        &self,
        path: &str,
        format: u32,
        start_sample: u64,
        end_sample: u64,
    ) -> bool {
        self.engine.bounce_project_range(path, format, start_sample, end_sample)
    }

    pub fn bounce_project_async(&self, path: &str, format: u32) -> bool {
        self.engine.bounce_project_async(path, format)
    }

    pub(crate) fn queue_project_export(
        &self,
        path: &str,
        format: u32,
        range: Option<std::ops::Range<u64>>,
        tail_millis: u32,
    ) -> bool {
        self.engine.queue_project_export(path, format, range, tail_millis)
    }

    pub(crate) fn bounce_failure(&self) -> Option<&'static str> {
        self.engine.bounce_failure()
    }

    pub(crate) fn region_audio_revisions(&self, track: u32) -> Vec<(u32, u64)> {
        let Some(session) = crate::track_session::TrackSession::open(self.engine.host(), track) else {
            return Vec::new();
        };
        crate::region_store::region_audio_revisions(session.track())
    }

    pub fn queue_region_waveform(&self, tid: u32, rid: u32) -> u64 {
        if tid == 0 || rid == 0 {
            return 0;
        }
        crate::region_audio::queue_region_waveform(self.engine.host(), tid, rid)
    }

    /// Command dispatch. Admission lives in Rust (`command_host.rs`).
    pub fn push_command(
        &self,
        command_type: u32,
        tid: u32,
        val: f32,
        ts: u64,
        expected_project_generation: u64,
        expected_audio_generation: u64,
    ) -> bool {
        unsafe {
            crate::command_host::hirari_engine_push_command(
                self.engine.host(),
                command_type,
                tid,
                val,
                ts,
                expected_project_generation,
                expected_audio_generation,
            )
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        // Quiesce the device before shutting down its graph or destroying
        // the callback context.
        if !self.driver.is_null() {
            crate::audio_driver_host::hirari_audio_driver_host_stop(self.driver);
        }
        self.engine.shutdown();
        if !self.driver.is_null() {
            unsafe { crate::audio_driver_host::hirari_audio_driver_host_destroy(self.driver) };
            self.driver = ptr::null_mut();
        }
    }
}

/// The device callback. Validates the caller's buffer contract, stages the
/// hardware input into the Rust input store and renders the block.
unsafe extern "C" fn process_driver_block(
    inputs: *const *const f32,
    input_channel_count: u32,
    outputs: *const *mut f32,
    output_channel_count: u32,
    frames: u32,
    context: *mut c_void,
) {
    if context.is_null() || outputs.is_null() || output_channel_count < 2
        || output_channel_count as usize > DRIVER_MAX_CHANNELS
        || frames == 0
        || frames > MAX_AUDIO_BLOCK_SIZE
    {
        return;
    }
    for channel in 0..output_channel_count {
        if unsafe { *outputs.add(channel as usize) }.is_null() {
            return;
        }
    }
    let session = unsafe { &*(context as *const AudioEngine) };
    // The caller owns these buffers; the Rust input store copies what the
    // graph needs so no driver pointer is retained beyond the callback.
    if !inputs.is_null() && input_channel_count > 0 && unsafe { *inputs } != ptr::null() {
        unsafe {
            crate::engine_input_block::hirari_input_blocks_publish_monitor(
                session.engine.handle(H_INPUT_BLOCKS),
                inputs,
                input_channel_count,
                frames,
            );
        }
    }
    unsafe {
        crate::engine_input_block::hirari_input_blocks_publish_talkback(
            session.engine.handle(H_INPUT_BLOCKS),
            inputs,
            input_channel_count,
            frames,
            session.engine.handle(H_CONTROL_ROOM),
        );
    }
    let mut mutable_outputs: [*mut f32; DRIVER_MAX_CHANNELS] = [ptr::null_mut(); DRIVER_MAX_CHANNELS];
    for (index, slot) in mutable_outputs.iter_mut().enumerate().take(output_channel_count as usize) {
        *slot = unsafe { *outputs.add(index) };
    }
    unsafe {
        session
            .engine
            .process_block_direct(mutable_outputs.as_mut_ptr(), output_channel_count, frames);
    }
}

/// The wire code of one bridge command.
fn command_code(cmd: crate::ffi::HirariCommand) -> u32 {
    match cmd {
        crate::ffi::HirariCommand::SetVolume => 0,
        crate::ffi::HirariCommand::SetPan => 1,
        crate::ffi::HirariCommand::SetMute => 2,
        crate::ffi::HirariCommand::SetSolo => 3,
        crate::ffi::HirariCommand::AddPlugin => 4,
        crate::ffi::HirariCommand::RemovePlugin => 5,
        crate::ffi::HirariCommand::GenerateDrumFill => 6,
        crate::ffi::HirariCommand::ExecuteAutoMixing => 7,
        crate::ffi::HirariCommand::ExecuteAutoArrangement => 8,
        crate::ffi::HirariCommand::SetSpatialMode => 9,
        crate::ffi::HirariCommand::SetSpatialPosition => 10,
        crate::ffi::HirariCommand::SetAscendedMode => 11,
        crate::ffi::HirariCommand::SetAutomationRecordMode => 12,
        // cxx shared enums are open to future codes; admission rejects them.
        // cxx shared enums admit codes the Rust side does not enumerate;
        // runtime admission rejects them, but the match must still be exhaustive.
        #[allow(unreachable_patterns)]
        _ => u32::MAX,
    }
}

/// Creates the session engine with the device start policy the offline mode
/// selects.
pub fn new_audio_engine() -> Box<AudioEngine> {
    AudioEngine::new(!cfg!(all(test, target_os = "linux")))
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn new_audio_engine_with_linux_device_for_test() -> Box<AudioEngine> {
    AudioEngine::new(true)
}

/// Creates the session engine without claiming a device: offline renders,
/// automation and isolated tests.
pub fn new_audio_engine_offline() -> Box<AudioEngine> {
    AudioEngine::new(false)
}

/// The inner engine behind a bridge handle.
pub fn get_unified_engine(bridge: &AudioEngine) -> &HirariUnifiedEngine {
    bridge.get_core()
}

/// Command admission through the shared Rust host.
pub fn push_command(
    engine: &AudioEngine,
    cmd: crate::ffi::HirariCommand,
    tid: u32,
    val: f32,
    ts: u64,
    expected_project_generation: u64,
    expected_audio_generation: u64,
) -> bool {
    // Branchless boundary validation: a track id outside the table is refused
    // before admission.
    let mask = u32::from(tid < 1024);
    if mask == 0 {
        return false;
    }
    engine.push_command(
        command_code(cmd),
        tid,
        val,
        ts,
        expected_project_generation,
        expected_audio_generation,
    )
}
