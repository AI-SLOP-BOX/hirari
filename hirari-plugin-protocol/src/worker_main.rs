//! Isolated worker executable startup.
//!
//! The CLAP loader, AudioUnit host, mailbox mapping and control loop all live
//! in this crate, and the mailbox layout itself is in `mailbox`, so the worker
//! process is Rust from `main` down. VST3 is compiled from the official SDK
//! adapter only when `HIRARI_VST3_SDK` is set; without it, a VST3 request
//! fails closed here rather than reaching a format adapter.

use core::ffi::{c_char, c_void, CStr};
use core::sync::atomic::Ordering;
use std::ffi::CString;

use crate::mailbox::{self, SharedAudioBlock};

#[cfg(target_os = "macos")]
use crate::au_host::{
    hirari_au_instance_destroy, hirari_au_instance_latency, hirari_au_instance_load,
    hirari_au_instance_parameter_count, hirari_au_instance_parameter_info,
    hirari_au_instance_reset, hirari_au_process_block, hirari_au_set_sidechain_context,
    hirari_au_state_block,
};
/// C-ABI mirror of the shim's `OutputBusInfoOut` (vst3_shim.cpp).
#[cfg(vst3_sdk)]
#[repr(C)]
#[derive(Clone, Copy)]
struct Vst3OutputBusInfoOut {
    index: u32,
    channels: u32,
    speaker_arrangement: u64,
    bus_type: u32,
    flags: u32,
    name: [u8; 128],
}
#[cfg(vst3_sdk)]
impl Default for Vst3OutputBusInfoOut {
    fn default() -> Self {
        Self {
            index: 0,
            channels: 0,
            speaker_arrangement: 0,
            bus_type: 0,
            flags: 0,
            name: [0; 128],
        }
    }
}
#[cfg(vst3_sdk)]
const _: () = assert!(core::mem::size_of::<Vst3OutputBusInfoOut>() == 152);

#[cfg(vst3_sdk)]
extern "C" {
    fn hirari_worker_vst3_load(
        path: *const c_char,
        sample_rate: f64,
        max_frames: u32,
        midi_instrument: *mut bool,
    ) -> *mut c_void;
    fn hirari_worker_vst3_load_with_mailbox(
        path: *const c_char,
        sample_rate: f64,
        max_frames: u32,
        mailbox: *mut c_void,
        midi_instrument: *mut bool,
    ) -> *mut c_void;
    fn hirari_worker_vst3_ara_session_active(instance: *mut c_void) -> bool;
    fn hirari_worker_vst3_ara_store_archive(instance: *mut c_void, mailbox: *mut c_void) -> bool;
    fn hirari_worker_vst3_destroy(instance: *mut c_void);
    fn hirari_worker_vst3_latency(instance: *mut c_void) -> u32;
    fn hirari_worker_vst3_parameter_count(instance: *mut c_void) -> u32;
    fn hirari_worker_vst3_parameter_info(
        instance: *mut c_void,
        index: u32,
        out: *mut crate::mailbox::PluginParameterInfo,
    ) -> bool;
    fn hirari_worker_vst3_reset(
        instance: *mut c_void,
        sample_rate: f64,
        min_frames: u32,
        max_frames: u32,
    ) -> bool;
    fn hirari_worker_vst3_process(
        instance: *mut c_void,
        opaque: *mut c_void,
        channels: u32,
        frames: u32,
    ) -> bool;
    fn hirari_worker_vst3_state(instance: *mut c_void, opaque: *mut c_void, mode: u8) -> u16;
    fn hirari_worker_vst3_ara_factory_info(
        instance: *mut c_void,
        out_id: *mut c_char,
        capacity: u32,
        lowest: *mut u32,
        highest: *mut u32,
    ) -> bool;
    fn hirari_worker_vst3_class_info(
        path: *const c_char,
        out_name: *mut c_char,
        name_capacity: u32,
        out_vendor: *mut c_char,
        vendor_capacity: u32,
        out_version: *mut c_char,
        version_capacity: u32,
    ) -> bool;
    fn hirari_worker_vst3_output_bus_count(instance: *mut c_void) -> u32;
    fn hirari_worker_vst3_output_bus_info(
        instance: *mut c_void,
        index: u32,
        out: *mut Vst3OutputBusInfoOut,
    ) -> bool;
    fn hirari_worker_vst3_ara_probe_session(
        path: *const c_char,
        out_id: *mut c_char,
        capacity: u32,
        lowest: *mut u32,
        highest: *mut u32,
        rendered_frames: *mut u32,
        output_energy: *mut f64,
        mailbox: *mut c_void,
        samples_served: *mut u64,
    ) -> bool;
}
use crate::clap_events::{
    configure_plugin_io, hirari_clap_input_context_create, hirari_clap_input_context_destroy,
    hirari_clap_process_block, hirari_clap_state_block,
};
use crate::clap_loader::{
    hirari_clap_instance_destroy, hirari_clap_instance_latency, hirari_clap_instance_load,
    hirari_clap_instance_parameter_count, hirari_clap_instance_parameter_info,
    hirari_clap_instance_plugin, hirari_clap_instance_reset, hirari_clap_instance_state,
    hirari_plugin_resolve_image_path, hirari_plugin_resolved_image_free,
};
use crate::worker_runtime::{
    hirari_plugin_worker_apply_limits, hirari_plugin_worker_arm_parent_death,
    hirari_plugin_worker_close_unexpected_fds, hirari_plugin_worker_load_failure,
    hirari_plugin_worker_map_shared, hirari_plugin_worker_parse_args,
    hirari_plugin_worker_parse_error_text, hirari_plugin_worker_run,
    hirari_plugin_worker_unmap_shared, WorkerBackend, WorkerFaultConfig, WorkerLaunchOptions,
    WORKER_FORMAT_UNSUPPORTED,
};

const STATUS_READY: u8 = 0xA1;
const ERROR_LOAD: u8 = 0xB0;
const ERROR_ABI: u8 = 0xB1;
const ERROR_INSTANCE: u8 = 0xB2;
const ERROR_SECURITY: u8 = 0xB3;
const ERROR_UNSUPPORTED: u8 = 0xB4;
const STATE_ERROR_PLUGIN: u8 = 4;
const MAX_CHANNELS: u32 = 2;
const MAX_FRAMES: u32 = 8192;
const _: () = assert!(MAX_CHANNELS as usize == mailbox::MAX_CHANNELS);
const _: () = assert!(MAX_FRAMES as usize == mailbox::MAX_FRAMES);

const FORMAT_NONE: u8 = 0;
const FORMAT_CLAP: u8 = 1;
const FORMAT_AUDIO_UNIT: u8 = 2;
const FORMAT_VST3: u8 = 3;

unsafe extern "C" {
    fn write(fd: i32, buffer: *const c_void, count: usize) -> isize;
}

#[cfg(unix)]
unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> i32;
}

/// Worker formatting calls are deliberately quiet unless the launcher asked for
/// the worker's debug trace.
fn debug_log(message: &str) {
    if std::env::var_os("HIRARI_PLUGIN_DEBUG").is_some() {
        eprintln!("[hirari-plugin-worker] {message}");
    }
}

unsafe fn write_all(fd: i32, mut bytes: &[u8]) -> bool {
    while !bytes.is_empty() {
        let written = unsafe { write(fd, bytes.as_ptr().cast::<c_void>(), bytes.len()) };
        if written > 0 {
            bytes = &bytes[written as usize..];
        } else if written < 0
            && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
        {
            continue;
        } else {
            return false;
        }
    }
    true
}

unsafe fn send_status(fd: i32, byte: u8) -> bool {
    unsafe { write_all(fd, &[byte]) }
}

fn capabilities_json() -> &'static str {
    if cfg!(vst3_sdk) {
        if cfg!(target_os = "macos") {
            "{\"clap\":true,\"au\":true,\"vst3\":true}\n"
        } else {
            "{\"clap\":true,\"au\":false,\"vst3\":true}\n"
        }
    } else if cfg!(target_os = "macos") {
        "{\"clap\":true,\"au\":true,\"vst3\":false}\n"
    } else {
        "{\"clap\":true,\"au\":false,\"vst3\":false}\n"
    }
}

struct WorkerContext {
    format: u8,
    mailbox: *mut SharedAudioBlock,
    clap_instance: *mut c_void,
    clap_plugin: *const c_void,
    clap_state: *const c_void,
    clap_input: *mut c_void,
    au_instance: *mut c_void,
    vst3_instance: *mut c_void,
    sample_rate: f64,
    min_frames: u32,
    max_frames: u32,
}

impl WorkerContext {
    /// The mailbox is mapped for the whole lifetime of the worker, so every
    /// backend callback may address it through `mailbox_ptr` directly.
    /// SAFETY: `mailbox` must be non-null (checked by each caller) and the
    /// mapping outlives the worker; dereferencing yields an exclusive view
    /// because the worker is the sole writer of the block's mutable fields.
    fn mailbox_ptr(&self) -> *mut SharedAudioBlock {
        self.mailbox
    }
}

extern "C" fn backend_reset(opaque: *mut c_void) -> bool {
    let Some(context) = (unsafe { (opaque as *mut WorkerContext).as_mut() }) else {
        return false;
    };
    let mut reset_ok = true;
    if !context.clap_plugin.is_null() {
        reset_ok = unsafe {
            let reset = hirari_clap_instance_reset(
                context.clap_instance,
                context.sample_rate,
                context.min_frames,
                context.max_frames,
            );
            if reset {
                configure_plugin_io(context.clap_input, context.clap_instance);
            }
            reset
        } && reset_ok;
    }
    #[cfg(target_os = "macos")]
    if !context.au_instance.is_null() {
        reset_ok = unsafe {
            hirari_au_instance_reset(
                context.au_instance,
                context.sample_rate,
                context.min_frames,
                context.max_frames,
            )
        } && reset_ok;
    }
    #[cfg(vst3_sdk)]
    if !context.vst3_instance.is_null() {
        reset_ok = unsafe {
            hirari_worker_vst3_reset(
                context.vst3_instance,
                context.sample_rate,
                context.min_frames,
                context.max_frames,
            )
        } && reset_ok;
    }
    reset_ok
}

extern "C" fn backend_state(opaque: *mut c_void, mode: u8) -> u16 {
    let Some(context) = (unsafe { (opaque as *mut WorkerContext).as_mut() }) else {
        return u16::from(STATE_ERROR_PLUGIN) << 8;
    };
    if context.mailbox.is_null() {
        return u16::from(STATE_ERROR_PLUGIN) << 8;
    }
    // SAFETY: `mailbox` was checked non-null above; see `mailbox_ptr`.
    let block = unsafe { &mut *context.mailbox_ptr() };
    if !context.clap_state.is_null() && !context.clap_plugin.is_null() {
        return unsafe {
            hirari_clap_state_block(
                context.clap_plugin,
                context.clap_state,
                context.clap_input,
                mode,
                block.state.as_mut_ptr(),
                core::ptr::addr_of_mut!(block.state_size),
                core::ptr::addr_of_mut!(block.state_version),
                core::ptr::addr_of_mut!(block.state_checksum),
                context.sample_rate,
                context.min_frames,
                context.max_frames,
            )
        };
    }
    #[cfg(target_os = "macos")]
    if !context.au_instance.is_null() {
        return unsafe {
            hirari_au_state_block(
                context.au_instance,
                mode,
                block.state.as_mut_ptr(),
                core::ptr::from_mut(&mut block.state_size).cast::<c_void>(),
                core::ptr::from_mut(&mut block.state_version).cast::<c_void>(),
                core::ptr::from_mut(&mut block.state_checksum).cast::<c_void>(),
            )
        };
    }
    #[cfg(vst3_sdk)]
    if !context.vst3_instance.is_null() {
        return unsafe {
            hirari_worker_vst3_state(context.vst3_instance, block as *mut _ as *mut c_void, mode)
        };
    }
    u16::from(STATE_ERROR_PLUGIN) << 8
}

/// Idle archive hook: stores the live ARA document archive into the
/// mailbox staging cells when the host requested a new sequence.
extern "C" fn backend_archive(opaque: *mut c_void, shared: *mut c_void) -> bool {
    let Some(context) = (unsafe { (opaque as *mut WorkerContext).as_mut() }) else {
        return false;
    };
    #[cfg(vst3_sdk)]
    if !context.vst3_instance.is_null() {
        return unsafe { hirari_worker_vst3_ara_store_archive(context.vst3_instance, shared) };
    }
    let _ = shared;
    true
}

unsafe fn clear_output(context: &mut WorkerContext) {
    // SAFETY: callers guard `mailbox.is_null()`; see `mailbox_ptr`.
    let output = unsafe { &mut *context.mailbox_ptr() }
        .output
        .samples
        .as_mut_ptr()
        .cast::<f32>();
    unsafe { output.write_bytes(0, MAX_CHANNELS as usize * MAX_FRAMES as usize) };
}

extern "C" fn backend_process(
    opaque: *mut c_void,
    _shared: *mut c_void,
    channels: u32,
    frames: u32,
) -> bool {
    let Some(context) = (unsafe { (opaque as *mut WorkerContext).as_mut() }) else {
        return false;
    };
    if context.format == FORMAT_NONE || context.mailbox.is_null() {
        return context.format == FORMAT_NONE;
    }
    // SAFETY: `mailbox` was checked non-null above; see `mailbox_ptr`.
    let block = unsafe { &mut *context.mailbox_ptr() };
    let input = block.input.samples.as_mut_ptr().cast::<f32>();
    let output = block.output.samples.as_mut_ptr().cast::<f32>();
    let samples = (channels as usize).saturating_mul(frames as usize);
    unsafe { core::ptr::copy_nonoverlapping(input, output, samples) };
    #[cfg(target_os = "macos")]
    let (midi_count, parameter_count) = (
        block.midi_events.load(Ordering::Acquire),
        block.parameter_changes.load(Ordering::Acquire),
    );
    match context.format {
        FORMAT_CLAP => unsafe {
            hirari_clap_process_block(
                context.clap_plugin,
                context.clap_input,
                block,
                channels,
                frames,
            )
        },
        #[cfg(target_os = "macos")]
        FORMAT_AUDIO_UNIT => {
            // Attach the mailbox sidechain planes so input bus 1 (where the
            // unit exposes a detector) receives this block's source.
            unsafe {
                hirari_au_set_sidechain_context(
                    context.au_instance,
                    block.sidechain_left.as_ptr(),
                    block.sidechain_right.as_ptr(),
                    block.sidechain_frames.load(Ordering::Acquire),
                );
            }
            let processed = unsafe {
                hirari_au_process_block(
                    context.au_instance,
                    input,
                    output,
                    channels,
                    frames,
                    core::ptr::from_mut(&mut block.midi).cast::<c_void>(),
                    midi_count,
                    core::ptr::from_mut(&mut block.parameter_change).cast::<c_void>(),
                    parameter_count,
                )
            };
            if !processed {
                unsafe { clear_output(context) };
            }
            processed
        }
        #[cfg(vst3_sdk)]
        FORMAT_VST3 => unsafe {
            hirari_worker_vst3_process(
                context.vst3_instance,
                context.mailbox as *mut c_void,
                channels,
                frames,
            )
        },
        _ => true,
    }
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0000}'..='\u{001f}' => {
                out.push_str(&format!("\\u{:04x}", character as u32));
            }
            _ => out.push(character),
        }
    }
    out
}

/// One VST3 audio output bus in the probe manifest. Discovery only:
/// the sandbox chain still renders bus 0, so this shapes the routing
/// follow-up (per-bus taps/auxes) without building it. `bus_type` is
/// the raw VST3 `BusTypes` value (0 main, 1 aux); `flags` are the raw
/// `BusInfo::BusFlags` bits (1 default-active, 2 control-voltage —
/// routing must never send a CV bus to speakers).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct OutputBusDescriptor {
    index: u32,
    name: String,
    channels: u32,
    speaker_arrangement: u64,
    bus_type: u32,
    flags: u32,
}

/// Best-effort layout label for one output bus. The raw
/// `speaker_arrangement` bitmask is authoritative; this guess only
/// names the common cases (VST3 speaker bits: L=1<<0, R=1<<1, C=1<<2,
/// M=1<<19) and falls back to the channel count when a plug-in
/// reports no arrangement. Anything else is `custom`.
fn output_bus_layout_guess(channels: u32, speaker_arrangement: u64) -> &'static str {
    const SPEAKER_C: u64 = 1 << 2;
    const SPEAKER_M: u64 = 1 << 19;
    const SPEAKER_LR: u64 = 0x3;
    if speaker_arrangement == SPEAKER_LR {
        return "stereo";
    }
    if speaker_arrangement == SPEAKER_C || speaker_arrangement == SPEAKER_M {
        return "mono";
    }
    if speaker_arrangement != 0 {
        return if speaker_arrangement.count_ones() == 1 {
            "mono"
        } else {
            "custom"
        };
    }
    match channels {
        1 => "mono",
        2 => "stereo",
        _ => "unknown",
    }
}

fn output_bus_type_name(bus_type: u32) -> &'static str {
    match bus_type {
        0 => "main",
        1 => "aux",
        _ => "unknown",
    }
}

/// Plug-in identity metadata the `--params` probe reports alongside
/// the parameters. `vendor`/`version` come only from a format
/// descriptor that actually provides them (CLAP descriptor fields,
/// VST3 class info); formats without descriptor access (AU here)
/// leave them empty and the JSON omits them rather than inventing
/// values. `architecture`/`bitness` describe the host the probe
/// executed in — a plug-in binary only reaches this code through a
/// slice the host process could load — never a claim about other
/// slices packed into a universal binary.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ProbeMetadata {
    vendor: String,
    version: String,
    architecture: String,
    bitness: u8,
}

fn host_architecture() -> &'static str {
    if std::env::consts::ARCH.is_empty() {
        "unknown"
    } else {
        std::env::consts::ARCH
    }
}

fn host_bitness() -> u8 {
    if core::mem::size_of::<usize>() >= 8 {
        64
    } else {
        32
    }
}

fn executed_probe_metadata() -> ProbeMetadata {
    ProbeMetadata {
        vendor: String::new(),
        version: String::new(),
        architecture: host_architecture().to_owned(),
        bitness: host_bitness(),
    }
}

/// NUL-trimmed lossy decode of a fixed probe buffer filled by the
/// VST3 shim (the class-info getter writes NUL-terminated text).
fn probe_buffer_string(buffer: &[u8]) -> String {
    let end = buffer
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end]).into_owned()
}

/// Bounded C-string read for plug-in-provided descriptor text:
/// mirrors the CLAP loader's `bounded_c_string` discipline (null /
/// near-null pointers and control bytes yield an empty string, the
/// read never crosses `max` bytes looking for a terminator).
unsafe fn bounded_probe_c_string(ptr: *const c_char, max: usize) -> String {
    if ptr.is_null() || (ptr as usize) <= 0x1000 {
        return String::new();
    }
    let mut bytes = Vec::with_capacity(max.min(64));
    for index in 0..max {
        let byte = unsafe { (ptr as *const u8).add(index).read() };
        if byte == 0 {
            break;
        }
        if byte < 0x09 || (0x0E..0x20).contains(&byte) {
            return String::new();
        }
        bytes.push(byte);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// ABI mirror of the CLAP plug-in descriptor's leading fields
/// (`clap_loader.rs`, kept in step with its `Descriptor` layout —
/// the flexible `features` array past `version_string` is not
/// modelled because the probe never reads it).
#[repr(C)]
struct ClapDescriptorMirror {
    version: [u32; 3],
    id: *const c_char,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    manual_url: *const c_char,
    support_url: *const c_char,
    version_string: *const c_char,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(core::mem::size_of::<ClapDescriptorMirror>() == 72);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(core::mem::size_of::<ClapDescriptorMirror>() == 40);

/// First field of the CLAP plug-in record; reading only it is safe
/// regardless of the remaining (loader-owned) layout.
#[repr(C)]
struct ClapPluginMirror {
    descriptor: *const ClapDescriptorMirror,
}

/// Vendor/version from the created CLAP plug-in's descriptor, via
/// the loader's existing `hirari_clap_instance_plugin` accessor.
/// Empty strings mean the descriptor did not provide a usable value.
unsafe fn clap_descriptor_vendor_version(plugin: *const c_void) -> (String, String) {
    if plugin.is_null() {
        return (String::new(), String::new());
    }
    let descriptor = unsafe { (*plugin.cast::<ClapPluginMirror>()).descriptor };
    if descriptor.is_null() {
        return (String::new(), String::new());
    }
    (
        unsafe { bounded_probe_c_string((*descriptor).vendor, 256) },
        unsafe { bounded_probe_c_string((*descriptor).version_string, 128) },
    )
}

fn probe_print(
    parameters: &[crate::mailbox::PluginParameterInfo],
    output_buses: &[OutputBusDescriptor],
    metadata: &ProbeMetadata,
    ara_factory: Option<(&str, u32, u32)>,
    ara_session_bound: bool,
    ara_rendered_frames: u32,
    ara_output_energy: f64,
    ara_audio_source: &str,
    ara_samples_served: u64,
) -> bool {
    let line = probe_json_line_with_metadata(
        parameters,
        output_buses,
        metadata,
        ara_factory,
        ara_session_bound,
        ara_rendered_frames,
        ara_output_energy,
        ara_audio_source,
        ara_samples_served,
    );
    unsafe { write_all(1, line.as_bytes()) }
}

#[allow(clippy::too_many_arguments, dead_code)]
fn probe_json_line(
    parameters: &[crate::mailbox::PluginParameterInfo],
    output_buses: &[OutputBusDescriptor],
    ara_factory: Option<(&str, u32, u32)>,
    ara_session_bound: bool,
    ara_rendered_frames: u32,
    ara_output_energy: f64,
    ara_audio_source: &str,
    ara_samples_served: u64,
) -> String {
    probe_json_line_with_metadata(
        parameters,
        output_buses,
        &ProbeMetadata::default(),
        ara_factory,
        ara_session_bound,
        ara_rendered_frames,
        ara_output_energy,
        ara_audio_source,
        ara_samples_served,
    )
}

#[allow(clippy::too_many_arguments)]
fn probe_json_line_with_metadata(
    parameters: &[crate::mailbox::PluginParameterInfo],
    output_buses: &[OutputBusDescriptor],
    metadata: &ProbeMetadata,
    ara_factory: Option<(&str, u32, u32)>,
    ara_session_bound: bool,
    ara_rendered_frames: u32,
    ara_output_energy: f64,
    ara_audio_source: &str,
    ara_samples_served: u64,
) -> String {
    let mut line = String::from("{\"parameters\":[");
    for (index, info) in parameters.iter().enumerate() {
        if index > 0 {
            line.push(',');
        }
        let name_len = info
            .name
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.name.len());
        let unit_len = info
            .unit
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.unit.len());
        // Parameter names arrive as plugin-provided UTF-8; decode them before
        // escaping so multibyte names keep their characters instead of being
        // Latin-1-mangled byte by byte.
        let name = String::from_utf8_lossy(&info.name[..name_len]);
        let unit = String::from_utf8_lossy(&info.unit[..unit_len]);
        line.push_str(&format!(
            "{{\"id\":{},\"name\":\"{}\",\"unit\":\"{}\",\"min\":{},\"max\":{},\"default\":{},\"flags\":{}}}",
            info.id,
            json_escape(&name),
            json_escape(&unit),
            info.min_value,
            info.max_value,
            info.default_value,
            info.flags,
        ));
    }
    line.push(']');
    // Output-bus manifest (discovery only). Always present so probe
    // consumers need no format branch: non-VST3 formats and plug-ins
    // whose enumeration failed report an empty array. Consumers must
    // treat an empty array as "unknown", not "no buses".
    line.push_str(",\"output_buses\":[");
    for (index, bus) in output_buses.iter().enumerate() {
        if index > 0 {
            line.push(',');
        }
        line.push_str(&format!(
            "{{\"index\":{},\"name\":\"{}\",\"channels\":{},\"layout\":\"{}\",\"speaker_arrangement\":{},\"bus_type\":\"{}\",\"flags\":{}}}",
            bus.index,
            json_escape(&bus.name),
            bus.channels,
            output_bus_layout_guess(bus.channels, bus.speaker_arrangement),
            bus.speaker_arrangement,
            output_bus_type_name(bus.bus_type),
            bus.flags,
        ));
    }
    line.push(']');
    // Identity metadata, additive and per-field optional: a format
    // that provided no vendor/version omits those keys entirely
    // (consumers must read absence as "unknown", never as a fact),
    // while arch/architecture/bitness are present on every real
    // probe line because the probe itself executed on this host.
    if !metadata.vendor.is_empty() {
        line.push_str(&format!(
            ",\"vendor\":\"{}\"",
            json_escape(&metadata.vendor)
        ));
    }
    if !metadata.version.is_empty() {
        line.push_str(&format!(
            ",\"version\":\"{}\"",
            json_escape(&metadata.version)
        ));
    }
    if !metadata.architecture.is_empty() {
        let architecture = json_escape(&metadata.architecture);
        line.push_str(&format!(
            ",\"arch\":\"{architecture}\",\"architecture\":\"{architecture}\""
        ));
    }
    if metadata.bitness != 0 {
        line.push_str(&format!(",\"bitness\":{}", metadata.bitness));
    }
    if let Some((factory_id, lowest, highest)) = ara_factory {
        line.push_str(&format!(
            ",\"ara_factory_id\":\"{}\",\"ara_api_lowest\":{},\"ara_api_highest\":{}",
            json_escape(factory_id),
            lowest,
            highest,
        ));
        if ara_session_bound {
            line.push_str(&format!(
                ",\"ara_session\":\"bound\",\"ara_rendered_frames\":{},\"ara_output_energy\":{:.6},\"ara_audio_source\":\"{}\",\"ara_samples_served\":{}",
                ara_rendered_frames, ara_output_energy, ara_audio_source, ara_samples_served,
            ));
        }
    }
    line.push_str("}\n");
    line
}

/// Reads a 48 kHz PCM16 WAV and downmixes it to mono floats for the
/// probe session's mailbox window (first window only; the live host
/// publishes region windows the same way).
fn decode_pcm16_wav_mono_48k(path: &str) -> Option<Vec<f32>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let u16le = |off: usize| -> Option<u16> {
        bytes
            .get(off..off + 2)
            .map(|s| u16::from_le_bytes([s[0], s[1]]))
    };
    let u32le = |off: usize| -> Option<u32> {
        bytes
            .get(off..off + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    let mut channels = 0u32;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut data: Option<(usize, usize)> = None;
    let mut off = 12usize;
    while off + 8 <= bytes.len() {
        let len = u32le(off + 4)? as usize;
        match &bytes[off..off + 4] {
            b"fmt " if len >= 16 => {
                channels = u32::from(u16le(off + 10)?);
                sample_rate = u32le(off + 12)?;
                bits = u16le(off + 22)?;
            }
            b"data" => {
                data = Some((off + 8, len));
                break;
            }
            _ => {}
        }
        off += 8 + len + (len & 1);
    }
    let (data_off, data_len) = data?;
    if channels == 0 || sample_rate != 48_000 || bits != 16 {
        return None;
    }
    let channels = channels as usize;
    let frames = (data_len / (2 * channels)).min(mailbox::MAX_ARA_AUDIO_FRAMES);
    let mut mono = Vec::with_capacity(frames);
    for frame in 0..frames {
        let mut sum = 0.0f32;
        for channel in 0..channels {
            let at = data_off + (frame * channels + channel) * 2;
            let sample = bytes.get(at..at + 2)?;
            sum += f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32768.0;
        }
        mono.push(sum / channels as f32);
    }
    Some(mono)
}

/// `--params` probe body. Returns the process exit status.
unsafe fn run_params_probe(path: &str) -> i32 {
    let lower = path.to_ascii_lowercase();
    let mut midi_instrument = false;
    let mut parameters: Vec<crate::mailbox::PluginParameterInfo> = Vec::new();
    let mut output_buses: Vec<OutputBusDescriptor> = Vec::new();
    let mut ara_factory: Option<(String, u32, u32)> = None;
    let mut ara_session_bound = false;
    let mut ara_rendered_frames = 0u32;
    let mut ara_output_energy = 0.0f64;
    let mut ara_audio_source = "tone";
    let mut ara_samples_served = 0u64;
    // Host arch/bitness are known before any format loads; vendor and
    // version are filled per format below only where a descriptor
    // provides them (CLAP, VST3). AU has no descriptor access here,
    // so it reports arch/bitness only.
    let mut metadata = executed_probe_metadata();
    if lower.ends_with(".vst3") {
        #[cfg(vst3_sdk)]
        unsafe {
            let cpath = CString::new(path).unwrap_or_default();
            let instance =
                hirari_worker_vst3_load(cpath.as_ptr(), 48_000.0, 512, &mut midi_instrument);
            if instance.is_null() {
                return 2;
            }
            let count = hirari_worker_vst3_parameter_count(instance).min(65_536);
            for index in 0..count {
                let mut info = crate::mailbox::PluginParameterInfo::default();
                if hirari_worker_vst3_parameter_info(instance, index, &mut info) {
                    parameters.push(info);
                }
            }
            // Output-bus discovery on the same loaded instance (free:
            // the component is already initialized and activated for
            // the parameter enumeration above).
            let bus_count = hirari_worker_vst3_output_bus_count(instance).min(256);
            for bus_index in 0..bus_count {
                let mut info = Vst3OutputBusInfoOut::default();
                if hirari_worker_vst3_output_bus_info(instance, bus_index, &mut info) {
                    let name_len = info
                        .name
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(info.name.len());
                    output_buses.push(OutputBusDescriptor {
                        index: info.index,
                        name: String::from_utf8_lossy(&info.name[..name_len]).into_owned(),
                        channels: info.channels,
                        speaker_arrangement: info.speaker_arrangement,
                        bus_type: info.bus_type,
                        flags: info.flags,
                    });
                }
            }
            let mut id_buffer = [0u8; 128];
            let mut lowest = 0u32;
            let mut highest = 0u32;
            if hirari_worker_vst3_ara_factory_info(
                instance,
                id_buffer.as_mut_ptr() as *mut c_char,
                id_buffer.len() as u32,
                &mut lowest,
                &mut highest,
            ) {
                let end = id_buffer
                    .iter()
                    .position(|byte| *byte == 0)
                    .unwrap_or(id_buffer.len());
                ara_factory = Some((
                    String::from_utf8_lossy(&id_buffer[..end]).into_owned(),
                    lowest,
                    highest,
                ));
            }
            // Per-class identity (name/vendor/version) from the
            // factory's class-info enumeration. The shim getter is
            // path-based like the ARA probe session below: it loads
            // the module and enumerates class infos without creating
            // an instance, so the loaded instance above is untouched.
            let mut class_name = [0u8; 128];
            let mut class_vendor = [0u8; 128];
            let mut class_version = [0u8; 128];
            if hirari_worker_vst3_class_info(
                cpath.as_ptr(),
                class_name.as_mut_ptr() as *mut c_char,
                class_name.len() as u32,
                class_vendor.as_mut_ptr() as *mut c_char,
                class_vendor.len() as u32,
                class_version.as_mut_ptr() as *mut c_char,
                class_version.len() as u32,
            ) {
                metadata.vendor = probe_buffer_string(&class_vendor);
                metadata.version = probe_buffer_string(&class_version);
            }
            hirari_worker_vst3_destroy(instance);
            if ara_factory.is_some() {
                let mut id_buffer = [0u8; 128];
                let mut lowest = 0u32;
                let mut highest = 0u32;
                // Host role for the probe: when HIRARI_ARA_AUDIO_WAV
                // names a 48 kHz PCM16 WAV, publish its first window
                // into a mailbox and serve the session from it,
                // exactly like the live host publishes region audio.
                let mut mailbox: Option<Box<SharedAudioBlock>> =
                    std::env::var_os("HIRARI_ARA_AUDIO_WAV")
                        .and_then(|path| path.into_string().ok())
                        .and_then(|path| decode_pcm16_wav_mono_48k(&path))
                        .map(|mono| {
                            let block: Box<SharedAudioBlock> =
                                unsafe { Box::new_zeroed().assume_init() };
                            block.publish_ara_audio_window(0, 1, &mono, &mono);
                            block
                        });
                if mailbox.is_some() {
                    ara_audio_source = "mailbox";
                }
                ara_session_bound = hirari_worker_vst3_ara_probe_session(
                    cpath.as_ptr(),
                    id_buffer.as_mut_ptr() as *mut c_char,
                    id_buffer.len() as u32,
                    &mut lowest,
                    &mut highest,
                    &mut ara_rendered_frames,
                    &mut ara_output_energy,
                    mailbox
                        .as_deref_mut()
                        .map_or(core::ptr::null_mut(), |block| {
                            core::ptr::from_mut(block).cast::<c_void>()
                        }),
                    &mut ara_samples_served,
                );
            }
        }
        #[cfg(not(vst3_sdk))]
        {
            return 2;
        }
    } else if lower.ends_with(".clap") {
        unsafe {
            let cpath = CString::new(path).unwrap_or_default();
            let image = resolve_plugin_image(cpath.as_ptr()).unwrap_or(cpath.clone());
            let mut instance: *mut c_void = core::ptr::null_mut();
            let result = hirari_clap_instance_load(
                image.as_ptr(),
                cpath.as_ptr(),
                48_000.0,
                1,
                512,
                &mut instance,
                &mut midi_instrument,
            );
            if result != 0 || instance.is_null() {
                return 2;
            }
            // Descriptor identity (vendor/version_string) via the
            // loader's plugin accessor; bounded reads, empty when the
            // descriptor provides nothing usable.
            let (vendor, version) = clap_descriptor_vendor_version(hirari_clap_instance_plugin(
                instance as *const c_void,
            ));
            metadata.vendor = vendor;
            metadata.version = version;
            let count = hirari_clap_instance_parameter_count(instance as *const c_void).min(65_536);
            for index in 0..count {
                let mut info = crate::mailbox::PluginParameterInfo::default();
                if hirari_clap_instance_parameter_info(instance as *const c_void, index, &mut info)
                {
                    parameters.push(info);
                }
            }
            hirari_clap_instance_destroy(instance);
        }
    } else if lower.ends_with(".component") {
        #[cfg(target_os = "macos")]
        unsafe {
            let cpath = CString::new(path).unwrap_or_default();
            let instance =
                hirari_au_instance_load(cpath.as_ptr(), 48_000.0, 512, 2, &mut midi_instrument);
            if instance.is_null() {
                return 2;
            }
            let count = hirari_au_instance_parameter_count(instance).min(65_536);
            for index in 0..count {
                let mut info = crate::mailbox::PluginParameterInfo::default();
                if hirari_au_instance_parameter_info(instance, index, &mut info) {
                    parameters.push(info);
                }
            }
            hirari_au_instance_destroy(instance);
        }
        #[cfg(not(target_os = "macos"))]
        {
            return 2;
        }
    } else {
        return 2;
    }
    if probe_print(
        &parameters,
        &output_buses,
        &metadata,
        ara_factory
            .as_ref()
            .map(|(id, lowest, highest)| (id.as_str(), *lowest, *highest)),
        ara_session_bound,
        ara_rendered_frames,
        ara_output_energy,
        ara_audio_source,
        ara_samples_served,
    ) {
        0
    } else {
        3
    }
}

unsafe fn resolve_plugin_image(plugin_path: *const c_char) -> Option<CString> {
    let resolved = unsafe { hirari_plugin_resolve_image_path(plugin_path) };
    if resolved.is_null() {
        return None;
    }
    let image = unsafe { CStr::from_ptr(resolved) }.to_owned();
    unsafe { hirari_plugin_resolved_image_free(resolved) };
    Some(image)
}

/// Worker entry point. Returns the process exit status the launcher observes.
pub unsafe fn worker_entry(argc: i32, argv: *const *const c_char) -> i32 {
    if argc < 1 || argv.is_null() {
        return 2;
    }
    let first_argument = if argc >= 2 {
        unsafe { *argv.add(1) }
    } else {
        core::ptr::null()
    };
    let first_argument = if first_argument.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(first_argument) }.to_bytes())
    };
    let capabilities_probe = first_argument == Some(b"--capabilities".as_slice());
    let params_probe = first_argument == Some(b"--params".as_slice());
    let preserved_ipc = [10_i32, 11, 12];
    let (preserved, preserved_count) = if capabilities_probe || params_probe {
        (&[][..], 0)
    } else {
        (&preserved_ipc[..], preserved_ipc.len())
    };
    // The launcher closes inherited descriptors too, but the worker verifies
    // its own boundary before any untrusted plugin code is entered.
    if !unsafe { hirari_plugin_worker_close_unexpected_fds(preserved.as_ptr(), preserved_count) } {
        return 11;
    }
    if capabilities_probe && argc == 2 {
        return if unsafe { write_all(1, capabilities_json().as_bytes()) } {
            0
        } else {
            3
        };
    }
    // One-shot parameter discovery probe: `--params <plugin-path>` loads
    // the plugin, enumerates its parameters and prints one JSON line, then
    // exits. It never maps the shared mailbox, so control-plane callers can
    // run it synchronously without realtime constraints. It is still
    // untrusted plugin execution and must pass the same hard limits.
    if params_probe && argc >= 3 {
        let path = unsafe { *argv.add(2) };
        if path.is_null() || !hirari_plugin_worker_apply_limits() {
            return 11;
        }
        let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else {
            return 2;
        };
        return unsafe { run_params_probe(path) };
    }
    if !hirari_plugin_worker_arm_parent_death() {
        return 11;
    }
    let mut options: WorkerLaunchOptions = unsafe { core::mem::zeroed() };
    let mut parse_error = 0_u32;
    if !unsafe { hirari_plugin_worker_parse_args(argc, argv, &mut options, &mut parse_error) } {
        let text = unsafe { CStr::from_ptr(hirari_plugin_worker_parse_error_text(parse_error)) };
        debug_log(&String::from_utf8_lossy(text.to_bytes()));
        return 2;
    }
    let control_fd = options.control_fd;
    let status_fd = options.status_fd;
    let plugin_path = options.plugin_path;
    let sample_rate = options.sample_rate;
    let min_frames = options.min_frames;
    let max_frames = options.max_frames;
    let channels = options.channels;

    if !hirari_plugin_worker_apply_limits() {
        unsafe { send_status(status_fd, ERROR_SECURITY) };
        return 11;
    }

    let mut mapping_error = 0_u32;
    let shared_bytes = core::mem::size_of::<SharedAudioBlock>();
    let shared = unsafe {
        hirari_plugin_worker_map_shared(
            options.shared_fd,
            options.shared_name,
            shared_bytes,
            &mut mapping_error,
        )
    };
    if shared.is_null() {
        if mapping_error == 2 {
            debug_log("shared audio block mapping failed");
            return 5;
        }
        debug_log("shared audio block descriptor and name are unavailable");
        return 4;
    }
    let mailbox = shared.cast::<SharedAudioBlock>();
    if unsafe { (*mailbox).protocol_version.load(Ordering::Acquire) }
        != mailbox::AUDIO_BLOCK_PROTOCOL_VERSION
    {
        unsafe {
            send_status(status_fd, ERROR_ABI);
            hirari_plugin_worker_unmap_shared(shared, shared_bytes);
        }
        return 12;
    }
    unsafe {
        (*mailbox)
            .active_sample_rate
            .store(sample_rate as u32, Ordering::Release);
        (*mailbox)
            .active_channels
            .store(channels, Ordering::Release);
    }

    let mut context = WorkerContext {
        format: FORMAT_NONE,
        mailbox,
        clap_instance: core::ptr::null_mut(),
        clap_plugin: core::ptr::null(),
        clap_state: core::ptr::null(),
        clap_input: core::ptr::null_mut(),
        au_instance: core::ptr::null_mut(),
        vst3_instance: core::ptr::null_mut(),
        sample_rate,
        min_frames,
        max_frames,
    };
    let mut midi_instrument = false;
    let mut plugin_handle: *mut c_void = core::ptr::null_mut();
    let mut image = CString::new("").unwrap();

    let formats = options.resolved_formats;
    if formats == WORKER_FORMAT_UNSUPPORTED {
        unsafe { send_status(status_fd, ERROR_UNSUPPORTED) };
        unsafe { hirari_plugin_worker_unmap_shared(shared, shared_bytes) };
        return 12;
    }
    let is_clap = formats & 1 != 0;
    let is_vst3 = formats & 2 != 0;
    let is_audio_unit = formats & 4 != 0;
    let builtin_passthrough = options.builtin_passthrough != 0;

    // VST3 hosting needs the SDK-built adapter; without it a VST3 request
    // fails closed with the same status byte the unsupported-SDK path
    // reported.
    #[cfg(not(vst3_sdk))]
    if formats & 2 != 0 {
        debug_log("VST3 hosting is not available in this worker");
        unsafe { send_status(status_fd, ERROR_UNSUPPORTED) };
        unsafe { hirari_plugin_worker_unmap_shared(shared, shared_bytes) };
        return 12;
    }
    #[cfg(vst3_sdk)]
    if formats & 2 != 0 {
        context.vst3_instance = unsafe {
            hirari_worker_vst3_load_with_mailbox(
                plugin_path,
                sample_rate,
                max_frames,
                context.mailbox.cast::<c_void>(),
                &mut midi_instrument,
            )
        };
        if context.vst3_instance.is_null() {
            unsafe { send_status(status_fd, ERROR_INSTANCE) };
            unsafe { hirari_plugin_worker_unmap_shared(shared, shared_bytes) };
            return 10;
        }
    }
    if is_audio_unit {
        #[cfg(target_os = "macos")]
        {
            context.au_instance = unsafe {
                hirari_au_instance_load(
                    plugin_path,
                    sample_rate,
                    max_frames,
                    channels,
                    &mut midi_instrument,
                )
            };
            if context.au_instance.is_null() {
                unsafe { send_status(status_fd, ERROR_INSTANCE) };
                unsafe { hirari_plugin_worker_unmap_shared(shared, shared_bytes) };
                return 10;
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            unsafe { send_status(status_fd, ERROR_UNSUPPORTED) };
            unsafe { hirari_plugin_worker_unmap_shared(shared, shared_bytes) };
            return 12;
        }
    }
    if !(builtin_passthrough || is_audio_unit) {
        if let Some(resolved) = unsafe { resolve_plugin_image(plugin_path) } {
            image = resolved;
        }
    }
    debug_log(if image.as_bytes().is_empty() {
        "plugin image empty"
    } else {
        "plugin image resolved"
    });
    if !(builtin_passthrough || is_audio_unit || is_clap || is_vst3) {
        #[cfg(unix)]
        {
            let image_ptr = if image.as_bytes().is_empty() {
                core::ptr::null()
            } else {
                image.as_ptr()
            };
            if !image_ptr.is_null() {
                plugin_handle = unsafe { dlopen(image_ptr, 2 | 4) };
            }
        }
    } else {
        plugin_handle = 1_usize as *mut c_void;
    }
    if plugin_handle.is_null() {
        debug_log("dlopen failed");
        unsafe { send_status(status_fd, ERROR_LOAD) };
        unsafe { hirari_plugin_worker_unmap_shared(shared, shared_bytes) };
        return 6;
    }
    #[cfg(unix)]
    if !(builtin_passthrough || is_audio_unit || is_clap || is_vst3) {
        // No Rust-owned adapter claims this binary outside the SDK-built
        // VST3 path, so an unknown image is always an ABI failure.
        unsafe { send_status(status_fd, ERROR_ABI) };
        unsafe {
            dlclose(plugin_handle);
            hirari_plugin_worker_unmap_shared(shared, shared_bytes);
        }
        return 7;
    }
    if is_clap && !builtin_passthrough {
        let load_result = unsafe {
            hirari_clap_instance_load(
                image.as_ptr(),
                plugin_path,
                sample_rate,
                min_frames,
                max_frames,
                &mut context.clap_instance,
                &mut midi_instrument,
            )
        };
        if load_result != 0 {
            let failure = hirari_plugin_worker_load_failure(load_result);
            unsafe { send_status(status_fd, (failure >> 8) as u8) };
            unsafe { hirari_plugin_worker_unmap_shared(shared, shared_bytes) };
            return (failure & 0xff) as i32;
        }
        context.clap_plugin = unsafe { hirari_clap_instance_plugin(context.clap_instance) };
        context.clap_state = unsafe { hirari_clap_instance_state(context.clap_instance) };
        if context.clap_plugin.is_null() {
            unsafe {
                hirari_clap_instance_destroy(context.clap_instance);
                hirari_plugin_worker_unmap_shared(shared, shared_bytes);
            }
            return 10;
        }
    }

    if !context.clap_plugin.is_null() {
        let mailbox = context.mailbox;
        context.clap_input = unsafe {
            hirari_clap_input_context_create(
                core::ptr::from_mut(&mut (*mailbox).output_midi_events).cast::<c_void>(),
                core::ptr::from_mut(&mut (*mailbox).output_midi_dropped).cast::<c_void>(),
                core::ptr::from_mut(&mut (*mailbox).output_midi).cast::<c_void>(),
            )
        };
        if context.clap_input.is_null() {
            unsafe {
                send_status(status_fd, ERROR_INSTANCE);
                hirari_clap_instance_destroy(context.clap_instance);
                hirari_plugin_worker_unmap_shared(shared, shared_bytes);
            }
            return 10;
        }
        unsafe { configure_plugin_io(context.clap_input, context.clap_instance) };
    }
    context.format = if !context.clap_plugin.is_null() {
        FORMAT_CLAP
    } else if !context.au_instance.is_null() {
        FORMAT_AUDIO_UNIT
    } else if !context.vst3_instance.is_null() {
        FORMAT_VST3
    } else {
        FORMAT_NONE
    };
    // Publish the processor's reported latency for host-side PDC before
    // READY, while the shared block is still exclusively owned here.
    let latency_samples = match context.format {
        FORMAT_CLAP => unsafe {
            hirari_clap_instance_latency(context.clap_instance as *const c_void)
        },
        #[cfg(target_os = "macos")]
        FORMAT_AUDIO_UNIT => unsafe { hirari_au_instance_latency(context.au_instance) },
        #[cfg(vst3_sdk)]
        FORMAT_VST3 => unsafe { hirari_worker_vst3_latency(context.vst3_instance) },
        _ => 0,
    };
    unsafe {
        (*context.mailbox)
            .midi_instrument
            .store(u8::from(midi_instrument), Ordering::Release);
        (*context.mailbox)
            .plugin_latency_samples
            .store(latency_samples, Ordering::Release);
    }
    // Publish whether the live ARA session bound, so the host can
    // report bind state without a control round-trip.
    #[cfg(vst3_sdk)]
    let ara_session_active = !context.vst3_instance.is_null()
        && unsafe { hirari_worker_vst3_ara_session_active(context.vst3_instance) };
    #[cfg(not(vst3_sdk))]
    let ara_session_active = false;
    unsafe {
        (*context.mailbox)
            .ara_session_active
            .store(u32::from(ara_session_active), Ordering::Release);
    }
    debug_log("sending ready");
    if !unsafe { send_status(status_fd, STATUS_READY) } {
        unsafe { destroy_worker_resources(&mut context, plugin_handle) };
        unsafe { hirari_plugin_worker_unmap_shared(shared, shared_bytes) };
        return 3;
    }

    let backend = WorkerBackend {
        reset: Some(backend_reset),
        state: Some(backend_state),
        process: Some(backend_process),
        archive: Some(backend_archive),
    };
    let faults = WorkerFaultConfig {
        crash_after_blocks: options.crash_after_blocks,
        delay_milliseconds: options.delay_milliseconds,
    };
    let _result = unsafe {
        hirari_plugin_worker_run(
            control_fd,
            shared,
            &mut context as *mut WorkerContext as *mut c_void,
            &backend,
            &faults,
        )
    };
    unsafe { destroy_worker_resources(&mut context, plugin_handle) };
    unsafe { hirari_plugin_worker_unmap_shared(shared, shared_bytes) };
    0
}

unsafe fn destroy_worker_resources(context: &mut WorkerContext, plugin_handle: *mut c_void) {
    unsafe {
        hirari_clap_input_context_destroy(context.clap_input);
        context.clap_input = core::ptr::null_mut();
        if !context.clap_instance.is_null() {
            hirari_clap_instance_destroy(context.clap_instance);
            context.clap_instance = core::ptr::null_mut();
        }
        #[cfg(target_os = "macos")]
        if !context.au_instance.is_null() {
            hirari_au_instance_destroy(context.au_instance);
            context.au_instance = core::ptr::null_mut();
        }
        #[cfg(vst3_sdk)]
        if !context.vst3_instance.is_null() {
            hirari_worker_vst3_destroy(context.vst3_instance);
            context.vst3_instance = core::ptr::null_mut();
        }
        #[cfg(unix)]
        if !plugin_handle.is_null() && plugin_handle != 1_usize as *mut c_void {
            dlclose(plugin_handle);
        }
    }
}

#[cfg(test)]
#[path = "worker_main_tests.rs"]
mod tests;

/// Probe-metadata shape tests (kept in this owned file beside the
/// probe rather than in `worker_main_tests.rs`): the metadata keys
/// appear only when the format/host actually provided them, and the
/// legacy no-metadata line stays byte-for-byte identical.
#[cfg(test)]
mod probe_metadata_tests {
    use super::*;

    fn metadata(vendor: &str, version: &str, architecture: &str, bitness: u8) -> ProbeMetadata {
        ProbeMetadata {
            vendor: vendor.to_owned(),
            version: version.to_owned(),
            architecture: architecture.to_owned(),
            bitness,
        }
    }

    #[test]
    fn probe_line_carries_descriptor_metadata_when_provided() {
        let line = probe_json_line_with_metadata(
            &[],
            &[],
            &metadata("Acme \"Audio\"", "1.2.3", "x86_64", 64),
            None,
            false,
            0,
            0.0,
            "tone",
            0,
        );
        assert!(line.contains("\"vendor\":\"Acme \\\"Audio\\\"\""), "{line}");
        assert!(line.contains("\"version\":\"1.2.3\""), "{line}");
        assert!(line.contains("\"arch\":\"x86_64\""), "{line}");
        assert!(line.contains("\"architecture\":\"x86_64\""), "{line}");
        assert!(line.contains("\"bitness\":64"), "{line}");
        assert!(
            line.starts_with("{\"parameters\":[],\"output_buses\":[]"),
            "{line}"
        );
        assert!(line.ends_with("}\n"), "{line}");
    }

    #[test]
    fn probe_line_omits_unprovided_vendor_and_version() {
        // AU-shaped probe: no descriptor access, so vendor/version
        // keys must be absent (absence = unknown) while the host
        // arch/bitness the probe executed under are still reported.
        let line = probe_json_line_with_metadata(
            &[],
            &[],
            &metadata("", "", "aarch64", 64),
            None,
            false,
            0,
            0.0,
            "tone",
            0,
        );
        assert!(!line.contains("\"vendor\""), "{line}");
        assert!(!line.contains("\"version\""), "{line}");
        assert!(line.contains("\"arch\":\"aarch64\""), "{line}");
        assert!(line.contains("\"bitness\":64"), "{line}");
    }

    #[test]
    fn legacy_probe_line_without_metadata_is_unchanged() {
        let line = probe_json_line(&[], &[], None, false, 0, 0.0, "tone", 0);
        assert_eq!(line, "{\"parameters\":[],\"output_buses\":[]}\n");
    }

    #[test]
    fn executed_metadata_reports_the_real_host() {
        let metadata = executed_probe_metadata();
        assert!(!metadata.architecture.is_empty(), "{metadata:?}");
        assert!(matches!(metadata.bitness, 32 | 64), "{}", metadata.bitness);
        assert_eq!(
            metadata.bitness,
            if core::mem::size_of::<usize>() >= 8 {
                64
            } else {
                32
            }
        );
        assert!(metadata.vendor.is_empty() && metadata.version.is_empty());
    }
}
