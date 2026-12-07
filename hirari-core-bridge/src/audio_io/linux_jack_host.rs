//! JACK client for Linux, including PipeWire's JACK compatibility layer.
//! The server drives the native planar callback. Loading JACK at runtime
//! leaves headless editing and rendering usable on systems without a server.

use super::{InputBlock, ProcessCallback};
use crate::audio_input_queue::AudioInputBlockQueue;
use libloading::Library;
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, c_ulong, c_void, CStr, CString};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

#[path = "linux_jack_rate_bridge.rs"]
mod rate_bridge;
#[path = "linux_jack_resampler.rs"]
mod resampler;
use rate_bridge::RateBridge;

const INPUT: c_ulong = 1;
const OUTPUT: c_ulong = 2;
const PHYSICAL: c_ulong = 4;
const MAX_CHANNELS: usize = 32;
const CAPTURE_FRAMES: usize = 8192;
const DEFAULT_DEVICE_ID: u32 = 1;
const AUDIO_TYPE: &CStr = c"32 bit float mono audio";

type Client = *mut c_void;
type Port = *mut c_void;

macro_rules! jack_api {
    ($($name:ident: $signature:ty),+ $(,)?) => {
        struct Api {
            $($name: $signature,)+
            _library: Library,
        }

        impl Api {
            fn load() -> Result<Self, c_int> {
                let library = unsafe { Library::new("libjack.so.0") }.map_err(|_| -libc::ENOENT)?;
                // The ABI is the public JACK C API. The library is retained
                // for as long as the copied function pointers are used.
                unsafe {
                    Ok(Self {
                        $($name: *library
                            .get::<$signature>(concat!("jack_", stringify!($name), "\0").as_bytes())
                            .map_err(|_| -libc::ENOSYS)?,)+
                        _library: library,
                    })
                }
            }
        }
    };
}

#[repr(C)]
#[derive(Default)]
struct LatencyRange {
    min: u32,
    max: u32,
}

jack_api! {
    client_open: unsafe extern "C" fn(*const c_char, u32, *mut u32, ...) -> Client,
    client_close: unsafe extern "C" fn(Client) -> c_int,
    activate: unsafe extern "C" fn(Client) -> c_int,
    deactivate: unsafe extern "C" fn(Client) -> c_int,
    get_sample_rate: unsafe extern "C" fn(Client) -> u32,
    get_buffer_size: unsafe extern "C" fn(Client) -> u32,
    set_process_callback: unsafe extern "C" fn(Client, unsafe extern "C" fn(u32, *mut c_void) -> c_int, *mut c_void) -> c_int,
    set_sample_rate_callback: unsafe extern "C" fn(Client, unsafe extern "C" fn(u32, *mut c_void) -> c_int, *mut c_void) -> c_int,
    on_shutdown: unsafe extern "C" fn(Client, unsafe extern "C" fn(*mut c_void), *mut c_void),
    set_xrun_callback: unsafe extern "C" fn(Client, unsafe extern "C" fn(*mut c_void) -> c_int, *mut c_void) -> c_int,
    get_ports: unsafe extern "C" fn(Client, *const c_char, *const c_char, c_ulong) -> *mut *const c_char,
    port_register: unsafe extern "C" fn(Client, *const c_char, *const c_char, c_ulong, c_ulong) -> Port,
    port_get_buffer: unsafe extern "C" fn(Port, u32) -> *mut c_void,
    port_get_latency_range: unsafe extern "C" fn(Port, u32, *mut LatencyRange),
    port_name: unsafe extern "C" fn(Port) -> *const c_char,
    port_connected: unsafe extern "C" fn(Port) -> c_int,
    connect: unsafe extern "C" fn(Client, *const c_char, *const c_char) -> c_int,
    free: unsafe extern "C" fn(*mut c_void),
}

fn api() -> Result<&'static Api, c_int> {
    static API: OnceLock<Result<Api, c_int>> = OnceLock::new();
    API.get_or_init(Api::load).as_ref().map_err(|error| *error)
}

struct Realtime {
    api: &'static Api,
    process: ProcessCallback,
    context: *mut c_void,
    inputs: Vec<Port>,
    outputs: [Port; 2],
    input_count: AtomicU32,
    queue: AudioInputBlockQueue,
    running: AtomicBool,
    enabled: AtomicBool,
    active_callbacks: AtomicU32,
    project_rate: AtomicU32,
    bridge: UnsafeCell<Option<RateBridge>>,
    rate: u32,
    quantum: AtomicU32,
    callback_count: AtomicU64,
    peak: AtomicU32,
    error: AtomicI32,
}

struct Connection {
    api: &'static Api,
    client: Client,
    realtime: Option<Box<Realtime>>,
    // The connected ports and labels are immutable until client shutdown.
    input_names: Vec<String>,
    input_uid: String,
    sink_count: usize,
    scratch: Vec<f32>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(realtime) = &self.realtime {
            realtime.enabled.store(false, Ordering::Release);
            unsafe { (self.api.deactivate)(self.client) };
        }
        // JACK joins the client's callbacks before returning. Callback
        // storage and graph pointers stay valid until after this call.
        unsafe { (self.api.client_close)(self.client) };
    }
}

// Control calls and the queue's sole consumer serialize under Host::control.
// JACK invokes callbacks using only immutable port handles and atomic state.
unsafe impl Send for Connection {}

struct Host {
    callback: Option<ProcessCallback>,
    context: *mut c_void,
    control: Mutex<Option<Connection>>,
    error: AtomicI32,
}

fn host(handle: usize) -> Option<&'static Host> {
    // The caller holds the engine that owns this handle for the entire access.
    unsafe { (handle as *const Host).as_ref() }
}

impl Host {
    fn control(&self) -> std::sync::MutexGuard<'_, Option<Connection>> {
        self.control
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

impl Connection {
    fn open(process: ProcessCallback, context: *mut c_void) -> Result<Self, c_int> {
        let api = api()?;
        let mut error = 0;
        // JackNoStartServer: the DAW joins the user's existing audio graph.
        let client = unsafe { (api.client_open)(c"Hirari".as_ptr(), 1, &mut error) };
        if client.is_null() {
            return Err(if error == 0 {
                -libc::ENODEV
            } else {
                error as c_int
            });
        }
        let mut connection = Self {
            api,
            client,
            realtime: None,
            input_names: Vec::new(),
            input_uid: String::new(),
            sink_count: 0,
            scratch: Vec::new(),
        };
        let rate = unsafe { (api.get_sample_rate)(client) };
        let quantum = unsafe { (api.get_buffer_size)(client) };
        if !crate::audio_config_rules::sample_format_valid(f64::from(rate), quantum) {
            return Err(-libc::EINVAL);
        }
        let sinks = connection.physical_ports(INPUT, 2);
        if sinks.is_empty() {
            return Err(-libc::ENODEV);
        }
        let sources = connection.physical_ports(OUTPUT, MAX_CHANNELS);
        let inputs = (0..sources.len())
            .map(|channel| {
                let name = CString::new(format!("capture_{}", channel + 1)).unwrap();
                connection.register(&name, INPUT)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let outputs = [
            connection.register(c"playback_1", OUTPUT)?,
            connection.register(c"playback_2", OUTPUT)?,
        ];
        connection.sink_count = sinks.len();
        connection
            .scratch
            .resize(inputs.len() * CAPTURE_FRAMES, 0.0);
        let mut realtime = Box::new(Realtime {
            api,
            process,
            context,
            inputs,
            outputs,
            input_count: AtomicU32::new(0),
            queue: AudioInputBlockQueue::new(),
            running: AtomicBool::new(true),
            enabled: AtomicBool::new(false),
            active_callbacks: AtomicU32::new(0),
            project_rate: AtomicU32::new(rate),
            bridge: UnsafeCell::new(None),
            rate,
            quantum: AtomicU32::new(quantum),
            callback_count: AtomicU64::new(0),
            peak: AtomicU32::new(0),
            error: AtomicI32::new(0),
        });
        let arg = ptr::from_mut(&mut *realtime).cast();
        connection.realtime = Some(realtime);
        unsafe {
            if (api.set_process_callback)(client, process_block, arg) != 0
                || (api.set_sample_rate_callback)(client, sample_rate_changed, arg) != 0
                || (api.set_xrun_callback)(client, capture_discontinuity, arg) != 0
            {
                return Err(-libc::EIO);
            }
            (api.on_shutdown)(client, server_shutdown, arg);
            if (api.activate)(client) != 0 {
                return Err(-libc::EIO);
            }
        }
        let realtime = connection.realtime.as_ref().unwrap();
        for (index, sink) in sinks.iter().enumerate() {
            let source = unsafe { (api.port_name)(realtime.outputs[index]) };
            connection.link(source, sink.as_ptr())?;
        }
        let mut connected_names = Vec::new();
        for (source, input) in sources.iter().zip(&realtime.inputs) {
            let sink = unsafe { (api.port_name)(*input) };
            if connection.link(source.as_ptr(), sink).is_err() {
                break;
            }
            connected_names.push(source.to_string_lossy().into_owned());
        }
        realtime
            .input_count
            .store(connected_names.len() as u32, Ordering::Release);
        if !connected_names.is_empty() {
            // Include every port in the selected channel order. Different
            // devices or channel maps cannot silently reuse this assignment.
            let order = connected_names.join("\n");
            connection.input_uid = format!(
                "jack:{:016x}",
                crate::command_api::snapshot_generation(order.as_bytes())
            );
            connection.input_names = connected_names
                .into_iter()
                .map(|name| {
                    name.rsplit_once(':')
                        .map_or_else(|| name.clone(), |(_, port)| port.to_owned())
                })
                .collect();
        }
        Ok(connection)
    }

    fn register(&self, name: &CStr, flags: c_ulong) -> Result<Port, c_int> {
        let port = unsafe {
            (self.api.port_register)(self.client, name.as_ptr(), AUDIO_TYPE.as_ptr(), flags, 0)
        };
        if port.is_null() {
            Err(-libc::EIO)
        } else {
            Ok(port)
        }
    }

    fn physical_ports(&self, direction: c_ulong, limit: usize) -> Vec<CString> {
        let list = unsafe {
            (self.api.get_ports)(
                self.client,
                ptr::null(),
                AUDIO_TYPE.as_ptr(),
                PHYSICAL | direction,
            )
        };
        if list.is_null() {
            return Vec::new();
        }
        let mut ports = Vec::new();
        let mut device = None;
        for index in 0.. {
            let port = unsafe { *list.add(index) };
            if port.is_null() || ports.len() == limit {
                break;
            }
            let name = unsafe { CStr::from_ptr(port) };
            let group = name
                .to_bytes()
                .split(|byte| *byte == b':')
                .next()
                .unwrap_or_default();
            if device.get_or_insert(group) == &group {
                ports.push(name.to_owned());
            }
        }
        unsafe { (self.api.free)(list.cast()) };
        ports
    }

    fn link(&self, source: *const c_char, sink: *const c_char) -> Result<(), c_int> {
        if source.is_null() || sink.is_null() {
            return Err(-libc::EIO);
        }
        match unsafe { (self.api.connect)(self.client, source, sink) } {
            0 | libc::EEXIST => Ok(()),
            code => Err(code),
        }
    }
}

unsafe extern "C" fn sample_rate_changed(rate: u32, arg: *mut c_void) -> c_int {
    let realtime = unsafe { &*arg.cast::<Realtime>() };
    if rate != realtime.rate {
        realtime.error.store(-libc::ESTALE, Ordering::Relaxed);
        realtime.enabled.store(false, Ordering::Release);
        realtime.running.store(false, Ordering::Release);
    }
    0
}

unsafe extern "C" fn capture_discontinuity(arg: *mut c_void) -> c_int {
    // Preserve the existing recording policy: let the take end at the last
    // contiguous block instead of joining samples across an overrun.
    let realtime = unsafe { &*arg.cast::<Realtime>() };
    realtime.queue.note_dropped_block();
    0
}

unsafe extern "C" fn server_shutdown(arg: *mut c_void) {
    let realtime = unsafe { &*arg.cast::<Realtime>() };
    realtime.enabled.store(false, Ordering::Release);
    realtime.error.store(-libc::ENODEV, Ordering::Relaxed);
    realtime.running.store(false, Ordering::Release);
}

struct CallbackGuard<'a>(&'a AtomicU32);

impl Drop for CallbackGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

unsafe extern "C" fn process_block(frames: u32, arg: *mut c_void) -> c_int {
    let realtime = unsafe { &*arg.cast::<Realtime>() };
    let outputs = realtime
        .outputs
        .map(|port| unsafe { (realtime.api.port_get_buffer)(port, frames).cast::<f32>() });
    for output in outputs.into_iter().filter(|output| !output.is_null()) {
        unsafe { output.write_bytes(0, frames as usize) };
    }
    // Count admission before reading the pause flag. A control transition
    // that observes zero after disabling admission can replace the bridge.
    realtime.active_callbacks.fetch_add(1, Ordering::SeqCst);
    let _callback = CallbackGuard(&realtime.active_callbacks);
    if !realtime.enabled.load(Ordering::SeqCst)
        || !realtime.running.load(Ordering::Acquire)
        || frames == 0
        || frames > crate::engine_native::MAX_AUDIO_BLOCK_SIZE
        || outputs.iter().any(|output| output.is_null())
    {
        return 0;
    }
    realtime.quantum.store(frames, Ordering::Relaxed);
    let inputs = realtime.input_count.load(Ordering::Acquire);
    let mut planes = [ptr::null::<f32>(); MAX_CHANNELS];
    for (plane, port) in planes
        .iter_mut()
        .zip(&realtime.inputs)
        .take(inputs as usize)
    {
        *plane = unsafe { (realtime.api.port_get_buffer)(*port, frames).cast::<f32>() };
    }
    let inputs = if planes[..inputs as usize]
        .iter()
        .any(|plane| plane.is_null())
    {
        realtime.queue.note_dropped_block();
        0
    } else {
        inputs
    };
    let input = &planes[..inputs as usize];
    let render = |input: &[*const f32], output: [*mut f32; 2], frames: u32| {
        if !input.is_empty() {
            unsafe {
                realtime
                    .queue
                    .push_planar(input.as_ptr(), input.len() as u32, frames)
            };
        }
        unsafe {
            (realtime.process)(
                input.as_ptr(),
                input.len() as u32,
                output.as_ptr(),
                2,
                frames,
                realtime.context,
            )
        }
    };
    // JACK serializes process callbacks for this client. Control access is
    // possible only with admission disabled and no callback in flight.
    if let Some(bridge) = unsafe { &mut *realtime.bridge.get() } {
        unsafe { bridge.process(input, outputs, frames, render) };
    } else {
        let mut offset = 0;
        while offset < frames {
            let count = (frames - offset).min(CAPTURE_FRAMES as u32);
            let mut chunk = [ptr::null(); MAX_CHANNELS];
            for (plane, &source) in chunk.iter_mut().zip(input) {
                *plane = unsafe { source.add(offset as usize) };
            }
            render(
                &chunk[..input.len()],
                outputs.map(|plane| unsafe { plane.add(offset as usize) }),
                count,
            );
            offset += count;
        }
    }
    let mut peak = 0.0_f32;
    for output in outputs {
        for sample in unsafe { std::slice::from_raw_parts(output, frames as usize) } {
            peak = peak.max(sample.abs());
        }
    }
    realtime.peak.store(peak.to_bits(), Ordering::Relaxed);
    realtime.callback_count.fetch_add(1, Ordering::Relaxed);
    0
}

pub(super) fn create(callback: Option<ProcessCallback>, context: *mut c_void) -> *mut c_void {
    Box::into_raw(Box::new(Host {
        callback,
        context,
        control: Mutex::new(None),
        error: AtomicI32::new(0),
    }))
    .cast()
}

pub(super) unsafe fn destroy(host: *mut c_void) {
    if !host.is_null() {
        drop(unsafe { Box::from_raw(host.cast::<Host>()) });
    }
}

pub(super) fn start(handle: *mut c_void) -> bool {
    let Some(host) = host(handle as usize) else {
        return false;
    };
    let Some(callback) = host.callback else {
        return false;
    };
    let mut control = host.control();
    if control
        .as_ref()
        .and_then(|connection| connection.realtime.as_ref())
        .is_some_and(|state| state.running.load(Ordering::Acquire))
    {
        return true;
    }
    *control = None;
    match Connection::open(callback, host.context) {
        Ok(connection) => {
            host.error.store(0, Ordering::Relaxed);
            *control = Some(connection);
            true
        }
        Err(error) => {
            host.error.store(error, Ordering::Relaxed);
            false
        }
    }
}

pub(crate) fn configure_processing(
    handle: usize,
    project_rate: u32,
    prepare: impl FnOnce() -> bool,
) -> bool {
    let Some(host) = host(handle) else {
        return false;
    };
    let control = host.control();
    let Some(state) = control
        .as_ref()
        .and_then(|connection| connection.realtime.as_deref())
    else {
        return false;
    };
    if !state.running.load(Ordering::Acquire) {
        return false;
    }
    let bridge = (project_rate != state.rate)
        .then(|| RateBridge::new(state.rate, project_rate, state.inputs.len()));
    state.enabled.store(false, Ordering::SeqCst);
    while state.active_callbacks.load(Ordering::SeqCst) != 0 {
        std::thread::yield_now();
    }
    // Previous readers are drained. New callbacks write silence until the
    // audio graph agrees with the replacement bridge's clock.
    unsafe { *state.bridge.get() = bridge };
    state.project_rate.store(project_rate, Ordering::Relaxed);
    state.queue.discard_pending();
    let prepared = prepare();
    let running = state.running.load(Ordering::Acquire);
    // A failed preparation leaves callbacks silent (disabled) instead of
    // re-enabling processing against a graph prepared for another format.
    let enabled = running && prepared;
    state.enabled.store(enabled, Ordering::SeqCst);
    enabled
}

pub(super) fn stop(handle: *mut c_void) {
    if let Some(host) = host(handle as usize) {
        *host.control() = None;
    }
}

fn read_realtime<T>(handle: usize, fallback: T, read: impl FnOnce(&Realtime) -> T) -> T {
    let Some(host) = host(handle) else {
        return fallback;
    };
    host.control()
        .as_ref()
        .and_then(|connection| connection.realtime.as_deref())
        .map_or(fallback, read)
}

pub(super) fn is_running(handle: *mut c_void) -> bool {
    read_realtime(handle as usize, false, |state| {
        state.running.load(Ordering::Acquire)
    })
}

pub(super) fn sample_rate(handle: *mut c_void) -> f64 {
    read_realtime(handle as usize, 44_100.0, |state| f64::from(state.rate))
}

pub(super) fn buffer_size(handle: *mut c_void) -> u32 {
    read_realtime(handle as usize, 512, |state| {
        state.quantum.load(Ordering::Relaxed)
    })
}

pub(super) fn status(handle: *mut c_void) -> *const c_char {
    if is_running(handle) {
        c"running".as_ptr()
    } else if last_error_code(handle) != 0 {
        c"start-failed".as_ptr()
    } else {
        c"silent-fallback".as_ptr()
    }
}

pub(super) fn last_error_code(handle: *mut c_void) -> i32 {
    let Some(host) = host(handle as usize) else {
        return 0;
    };
    read_realtime(
        handle as usize,
        host.error.load(Ordering::Relaxed),
        |state| state.error.load(Ordering::Relaxed),
    )
}

pub(super) fn try_reconnect(handle: *mut c_void) {
    if !crate::audio_device_mode::hirari_audio_device_mode_offline()
        && !crate::audio_device_mode::hirari_native_test_isolation()
    {
        start(handle);
    }
}

pub(super) fn reconfigure(handle: *mut c_void, rate: f64, frames: u32) -> bool {
    // Changing the server clock/quantum here would also change every other
    // client's stream. Accept the negotiated format only.
    is_running(handle) && sample_rate(handle) == rate && buffer_size(handle) == frames
}

pub(super) fn select_device(handle: *mut c_void, id: u32, rate: f64, frames: u32) -> bool {
    id == DEFAULT_DEVICE_ID
        && is_running(handle)
        && crate::audio_config_rules::sample_format_valid(rate, frames)
}

pub(super) fn dispatch_process(
    handle: *mut c_void,
    left: *mut f32,
    right: *mut f32,
    frames: u32,
) -> bool {
    let Some(host) = host(handle as usize) else {
        return false;
    };
    let Some(process) = host.callback else {
        return false;
    };
    if is_running(handle) || left.is_null() || right.is_null() || frames == 0 {
        return false;
    }
    let outputs = [left, right];
    unsafe { process(ptr::null(), 0, outputs.as_ptr(), 2, frames, host.context) };
    true
}

pub(super) fn poll_input(handle: *mut c_void) -> InputBlock {
    let Some(host) = host(handle as usize) else {
        return InputBlock::default();
    };
    let mut control = host.control();
    let Some(connection) = control.as_mut() else {
        return InputBlock::default();
    };
    let Some(state) = connection.realtime.as_ref() else {
        return InputBlock::default();
    };
    let mut output = InputBlock::default();
    let mut frames = 0;
    let mut planes = [ptr::null_mut::<f32>(); MAX_CHANNELS];
    for (plane, scratch) in planes
        .iter_mut()
        .zip(connection.scratch.chunks_exact_mut(CAPTURE_FRAMES))
    {
        *plane = scratch.as_mut_ptr();
    }
    if unsafe {
        state.queue.poll(
            planes.as_ptr(),
            state.inputs.len() as u32,
            CAPTURE_FRAMES as u32,
            &mut output.channel_count,
            &mut frames,
            &mut output.dropped_blocks,
        )
    } {
        output.interleaved = crate::runtime_views::interleave_planar_audio_input(
            &connection.scratch,
            output.channel_count,
            frames,
            CAPTURE_FRAMES as u32,
        );
    }
    output
}

pub(super) fn discard_pending_input(handle: *mut c_void) {
    read_realtime(handle as usize, (), |state| state.queue.discard_pending());
}

pub(crate) fn view_status(handle: usize) -> String {
    unsafe { CStr::from_ptr(status(handle as *mut c_void)) }
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn view_error_code(handle: usize) -> i32 {
    last_error_code(handle as *mut c_void)
}

pub(crate) fn view_is_running(handle: usize) -> bool {
    is_running(handle as *mut c_void)
}

pub(crate) fn view_output_peak(handle: usize) -> f32 {
    read_realtime(handle, 0.0, |state| {
        f32::from_bits(state.peak.load(Ordering::Relaxed))
    })
}

pub(crate) fn view_callback_count(handle: usize) -> u64 {
    read_realtime(handle, 0, |state| {
        state.callback_count.load(Ordering::Relaxed)
    })
}

fn connected_inputs(state: &Realtime) -> u32 {
    let channels = state.input_count.load(Ordering::Acquire);
    if state.running.load(Ordering::Acquire)
        && state
            .inputs
            .iter()
            .take(channels as usize)
            .all(|port| unsafe { (state.api.port_connected)(*port) > 0 })
    {
        channels
    } else {
        0
    }
}

pub(crate) fn view_input_channel_count(handle: usize) -> u32 {
    read_realtime(handle, 0, connected_inputs)
}

pub(crate) fn view_output_channel_count(handle: usize) -> u32 {
    read_realtime(handle, 0, |state| {
        if !state.running.load(Ordering::Acquire) {
            return 0;
        }
        state
            .outputs
            .iter()
            .filter(|port| unsafe { (state.api.port_connected)(**port) > 0 })
            .count() as u32
    })
}

pub(crate) fn view_dropped_input_blocks(handle: usize) -> u64 {
    read_realtime(handle, 0, |state| state.queue.dropped_blocks())
}

pub(crate) fn view_io_latency_secs(handle: usize) -> f64 {
    read_realtime(handle, 0.0, |state| {
        let count = connected_inputs(state);
        let mut max = 0;
        for port in state.inputs.iter().take(count as usize) {
            let mut range = LatencyRange::default();
            // JackCaptureLatency: upstream latency measured at the input port.
            unsafe { (state.api.port_get_latency_range)(*port, 0, &mut range) };
            max = max.max(range.max);
        }
        let rate = f64::from(state.rate);
        let project_rate = f64::from(state.project_rate.load(Ordering::Relaxed));
        let filter_delay = if rate == project_rate {
            0.0
        } else {
            f64::from(resampler::DELAY_FRAMES) * (rate.recip() + project_rate.recip())
        };
        f64::from(max) / rate + filter_delay
    })
}

pub(crate) fn view_list_devices_json(handle: usize) -> String {
    let Some(host) = host(handle) else {
        return "[]".to_owned();
    };
    let control = host.control();
    let Some(connection) = control.as_ref() else {
        return "[]".to_owned();
    };
    let Some(state) = connection
        .realtime
        .as_ref()
        .filter(|state| state.running.load(Ordering::Acquire))
    else {
        return "[]".to_owned();
    };
    let input_channels = connected_inputs(state);
    serde_json::json!([{
        "id": DEFAULT_DEVICE_ID,
        "name": "JACK / PipeWire",
        "uid": connection.input_uid,
        "input_channel_names": connection.input_names,
        "input_channels": input_channels,
        "output_channels": connection.sink_count,
    }])
    .to_string()
}

pub(crate) fn view_selected_device_uid(handle: usize) -> String {
    let Some(host) = host(handle) else {
        return String::new();
    };
    host.control()
        .as_ref()
        .map_or_else(String::new, |connection| connection.input_uid.clone())
}

#[cfg(test)]
#[path = "linux_jack_host_tests.rs"]
mod tests;
