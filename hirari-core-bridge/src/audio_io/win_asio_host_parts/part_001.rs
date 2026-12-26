
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::Once;

use super::{InputBlock, ProcessCallback};
use crate::audio_input_queue::AudioInputBlockQueue;

type Handle = *mut c_void;
type Hkey = *mut c_void;
const HKEY_CURRENT_USER: Hkey = 0x8000_0001usize as Hkey;
const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002usize as Hkey;
const KEY_READ: u32 = 0x20019;
const KEY_WOW64_64KEY: u32 = 0x0100;
const KEY_WOW64_32KEY: u32 = 0x0200;
const ERROR_MORE_DATA: i32 = 234;
const ERROR_SUCCESS: i32 = 0;
const ASE_OK: i32 = 0;
const MAX_INPUT_CHANNELS: usize = 32;
const INPUT_QUEUE_FRAMES: u32 = 8192;
const FALLBACK_SAMPLE_RATE: f64 = 44_100.0;
const FALLBACK_BUFFER_SIZE: u32 = 512;
const DEFAULT_ASIO_SAMPLE_RATE: f64 = 48_000.0;
const DEFAULT_ASIO_BUFFER_SIZE: u32 = 512;
const STATUS_UNAVAILABLE: &[u8] = b"unavailable\0";
const STATUS_START_FAILED: &[u8] = b"start-failed\0";
const STATUS_RUNNING: &[u8] = b"running\0";
const STATUS_STOPPED: &[u8] = b"stopped\0";

/// `GUID` as `winapi`/`objbase.h` lays it out on Windows: `long` there is
/// 32 bits on both x86 and x64, unlike the Linux target where it is 64 bits.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// `IID_IClassFactory` is the same Guid everywhere; the COM allocation
/// never crosses targets here because this module is Windows-only.
const IID_ICLASS_FACTORY: Guid = Guid {
    data1: 1,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        key: Hkey,
        subkey: *const u16,
        options: u32,
        access: u32,
        result: *mut Hkey,
    ) -> i32;
    fn RegEnumKeyExW(
        key: Hkey,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        file_time: *mut c_void,
    ) -> i32;
    fn RegQueryValueExW(
        key: Hkey,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: Hkey) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const c_char) -> Handle;
    fn FreeLibrary(module: Handle) -> i32;
    fn GetProcAddress(
        module: Handle,
        name: *const c_char,
    ) -> Option<unsafe extern "system" fn() -> isize>;
    fn GetModuleHandleA(name: *const c_char) -> Handle;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitialize(reserved: *mut c_void) -> i32;
}

/// `ASIOBufferInfo` from `asio.h` (built with `#pragma pack(push,4)`):
/// `ASIOBool` and `long` are both 32 bits on Windows.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct AsioBufferInfo {
    is_input: i32,
    channel_num: i32,
    buffers: [Handle; 2],
}

/// `ASIOCallbacks` from `asio.h`. The order is `bufferSwitch`,
/// `sampleRateDidChange`, `asioMessage`, then `bufferSwitchTimeInfo`; a
/// time-info driver calls the last one instead of the first only after the
/// host answered `kAsioSupportsTimeInfo`, which this host leaves off.
#[repr(C)]
#[derive(Clone, Copy)]
struct AsioCallbacks {
    buffer_switch: Option<unsafe extern "system" fn(i32, i32)>,
    sample_rate_did_change: Option<unsafe extern "system" fn(f64)>,
    asio_message: Option<unsafe extern "system" fn(i32, i32, *mut c_void, *mut f64) -> i32>,
    buffer_switch_time_info:
        Option<unsafe extern "system" fn(*mut c_void, i32, i32) -> *mut c_void>,
}

struct DriverEntry {
    name: String,
    clsid: Guid,
    path: String,
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_string(bytes: &[u16]) -> String {
    let end = bytes
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(bytes.len());
    String::from_utf16_lossy(&bytes[..end])
}

unsafe fn query_string(key: Hkey, name: Option<&str>) -> Option<String> {
    let name = name.map(wide);
    let mut kind = 0u32;
    let mut bytes = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
            ptr::null_mut(),
            &mut kind,
            ptr::null_mut(),
            &mut bytes,
        )
    };
    if (status != ERROR_SUCCESS && status != ERROR_MORE_DATA) || bytes == 0 || bytes > 8192 {
        return None;
    }
    let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
    let mut length = bytes;
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
            ptr::null_mut(),
            &mut kind,
            buffer.as_mut_ptr().cast::<u8>(),
            &mut length,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    Some(wide_string(&buffer).trim_matches('"').trim().to_owned())
}

fn parse_clsid(value: &str) -> Option<Guid> {
    let hex: String = value.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 32 {
        return None;
    }
    Some(Guid {
        data1: u32::from_str_radix(&hex[0..8], 16).ok()?,
        data2: u16::from_str_radix(&hex[8..12], 16).ok()?,
        data3: u16::from_str_radix(&hex[12..16], 16).ok()?,
        data4: [
            u8::from_str_radix(&hex[16..18], 16).ok()?,
            u8::from_str_radix(&hex[18..20], 16).ok()?,
            u8::from_str_radix(&hex[20..22], 16).ok()?,
            u8::from_str_radix(&hex[22..24], 16).ok()?,
            u8::from_str_radix(&hex[24..26], 16).ok()?,
            u8::from_str_radix(&hex[26..28], 16).ok()?,
            u8::from_str_radix(&hex[28..30], 16).ok()?,
            u8::from_str_radix(&hex[30..32], 16).ok()?,
        ],
    })
}

fn clsid_string(clsid: &Guid) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        clsid.data1,
        clsid.data2,
        clsid.data3,
        clsid.data4[0],
        clsid.data4[1],
        clsid.data4[2],
        clsid.data4[3],
        clsid.data4[4],
        clsid.data4[5],
        clsid.data4[6],
        clsid.data4[7]
    )
}

fn enumerate_view(root: Hkey, view: u32) -> Vec<DriverEntry> {
    let mut drivers = Vec::new();
    let asio_key = wide("SOFTWARE\\ASIO");
    let mut key: Hkey = ptr::null_mut();
    if unsafe { RegOpenKeyExW(root, asio_key.as_ptr(), 0, KEY_READ | view, &mut key) }
        != ERROR_SUCCESS
    {
        return drivers;
    }
    let mut index = 0u32;
    loop {
        let mut name = [0u16; 256];
        let mut name_len = name.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        index += 1;
        let name = wide_string(&name[..name_len as usize]);
        let driver_key = wide(&format!("SOFTWARE\\ASIO\\{name}"));
        let mut subkey: Hkey = ptr::null_mut();
        if unsafe { RegOpenKeyExW(root, driver_key.as_ptr(), 0, KEY_READ | view, &mut subkey) }
            != ERROR_SUCCESS
        {
            continue;
        }
        let clsid = unsafe { query_string(subkey, Some("CLSID")) }
            .as_deref()
            .and_then(parse_clsid);
        let description = unsafe { query_string(subkey, Some("Description")) };
        unsafe { RegCloseKey(subkey) };
        let Some(clsid) = clsid else {
            continue;
        };
        let module_key = wide(&format!(
            "SOFTWARE\\Classes\\CLSID\\{}\\InprocServer32",
            clsid_string(&clsid)
        ));
        let mut module: Hkey = ptr::null_mut();
        if unsafe { RegOpenKeyExW(root, module_key.as_ptr(), 0, KEY_READ | view, &mut module) }
            != ERROR_SUCCESS
        {
            continue;
        }
        let path = unsafe { query_string(module, None) };
        unsafe { RegCloseKey(module) };
        let Some(path) = path else {
            continue;
        };
        drivers.push(DriverEntry {
            name: description
                .filter(|value| !value.is_empty())
                .unwrap_or(name),
            clsid,
            path,
        });
    }
    unsafe { RegCloseKey(key) };
    drivers.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    drivers.dedup_by(|a, b| a.name == b.name && a.clsid == b.clsid);
    drivers
}

/// Machine-wide `HKLM\SOFTWARE\ASIO` is the ASIO registration standard.
/// Per-user `HKCU\SOFTWARE\ASIO` entries are read only when no machine-wide
/// driver exists, so a development or per-user install needs no elevation.
fn enumerate_drivers() -> Vec<DriverEntry> {
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            let drivers = enumerate_view(root, view);
            if !drivers.is_empty() {
                return drivers;
            }
        }
    }
    Vec::new()
}

/// Reads one COM vtable entry as a typed function pointer. The slot index is
/// the ABI position in `iasiodrv.h`: IUnknown occupies 0..=2, then `IASIO`.
unsafe fn slot<T: Copy>(object: Handle, index: usize) -> T {
    debug_assert_eq!(
        std::mem::size_of::<T>(),
        std::mem::size_of::<*const c_void>()
    );
    let vtable = unsafe { *(object as *const *const *const c_void) };
    let entry = unsafe { *vtable.add(index) };
    unsafe { std::mem::transmute_copy(&entry) }
}

struct Host {
    process: Option<ProcessCallback>,
    context: *mut c_void,
    asio: Handle,
    module: Handle,
    selected: usize,
    sample_rate: f64,
    buffer_size: u32,
    input_channels: u32,
    output_channels: u32,
    input_latency: AtomicU32,
    output_latency: AtomicU32,
    buffers: Vec<AsioBufferInfo>,
    running: AtomicBool,
    callbacks: AtomicU64,
    output_peak: AtomicU32,
    dropped_input: AtomicU64,
    last_error: AtomicU32,
    input_queue: AudioInputBlockQueue,
}

static CURRENT: AtomicPtr<Host> = AtomicPtr::new(ptr::null_mut());
static COM_INIT: Once = Once::new();
static CALLBACKS: AsioCallbacks = AsioCallbacks {
    buffer_switch: Some(asio_buffer_switch),
    sample_rate_did_change: Some(asio_sample_rate_did_change),
    asio_message: Some(asio_message),
    buffer_switch_time_info: Some(asio_buffer_switch_time_info),
};

unsafe extern "system" fn asio_buffer_switch(index: i32, _direct: i32) {
    let host = CURRENT.load(Ordering::Acquire);
    let Some(host) = (unsafe { host.as_ref() }) else {
        return;
    };
    if !host.running.load(Ordering::Acquire) || !(0..2).contains(&index) {
        return;
    }
    let frames = host.buffer_size;
    if frames == 0 || frames > crate::engine_native::MAX_AUDIO_BLOCK_SIZE {
        return;
    }
    let output_count = host.output_channels as usize;
    let input_count = host.input_channels as usize;
    if output_count == 0 || output_count + input_count > host.buffers.len() {
        return;
    }
    let mut outputs = [ptr::null_mut::<f32>(); 2];
    for (channel, output) in outputs.iter_mut().enumerate().take(output_count.min(2)) {
        *output = host.buffers[channel].buffers[index as usize] as *mut f32;
    }
    let output_planes = output_count.min(2);
    if outputs[..output_planes].iter().any(|plane| plane.is_null()) {
        return;
    }
    // The driver hands the host its next output half unfilled; a block that
    // is skipped from here on still leaves silence rather than stale audio.
    for output in outputs.iter().take(output_planes) {
        unsafe { ptr::write_bytes(*output, 0, frames as usize) };
    }
    let mut inputs = [ptr::null::<f32>(); MAX_INPUT_CHANNELS];
    for (channel, input) in inputs.iter_mut().enumerate().take(input_count) {
        *input = host.buffers[output_count + channel].buffers[index as usize] as *const f32;
    }
    let inputs = if input_count > 0 && inputs[..input_count].iter().any(|plane| plane.is_null()) {
        host.input_queue.note_dropped_block();
        &inputs[..0]
    } else {
        &inputs[..input_count]
    };
    if !inputs.is_empty() {
        unsafe {
            host.input_queue
                .push_planar(inputs.as_ptr(), inputs.len() as u32, frames);
        }
    }
    if let Some(process) = host.process {
        unsafe {
            process(
                inputs.as_ptr(),
                inputs.len() as u32,
                outputs.as_ptr(),
                output_planes as u32,
                frames,
                host.context,
            );
        }
    }
    host.callbacks.fetch_add(1, Ordering::Relaxed);
    let mut peak = 0.0f32;
    for output in outputs.iter().take(output_planes) {
        for frame in 0..frames as usize {
            let sample = unsafe { *(*output).add(frame) };
            if sample.is_finite() {
                peak = peak.max(sample.abs());
            }
        }
    }
    host.output_peak.store(peak.to_bits(), Ordering::Relaxed);
}

unsafe extern "system" fn asio_sample_rate_did_change(_rate: f64) {}

/// The ASIO 2 message selectors this host answers. `kAsioEngineVersion`
/// reports version 2, `kAsioSelectorSupported` advertises the selectors we
/// handle, and `kAsioLatenciesChanged` refreshes the stored latency pair.
/// `kAsioSupportsTimeInfo` deliberately answers 0 so drivers keep calling
/// `bufferSwitch` instead of `bufferSwitchTimeInfo`.
unsafe extern "system" fn asio_message(
    selector: i32,
    value: i32,
    _message: *mut c_void,
    _opt: *mut f64,
) -> i32 {
    match selector {
        1 => match value {
            1 | 2 | 6 => 1,
            _ => 0,
        },
        2 => 2,
        6 => {
            let host = CURRENT.load(Ordering::Acquire);
            if let Some(host) = unsafe { host.as_ref() } {
                if !host.asio.is_null() {
                    let get_latencies: unsafe extern "system" fn(
                        Handle,
                        *mut i32,
                        *mut i32,
                    ) -> i32 = unsafe { slot(host.asio, 10) };
                    let mut input_latency = 0i32;
                    let mut output_latency = 0i32;
                    if unsafe { get_latencies(host.asio, &mut input_latency, &mut output_latency) }
                        == ASE_OK
                    {
                        host.input_latency
                            .store(input_latency.max(0) as u32, Ordering::Relaxed);
                        host.output_latency
                            .store(output_latency.max(0) as u32, Ordering::Relaxed);
                    }
                }
            }
            0
        }
        _ => 0,
    }
}

unsafe extern "system" fn asio_buffer_switch_time_info(
    params: *mut c_void,
    index: i32,
    direct: i32,
) -> *mut c_void {
    unsafe { asio_buffer_switch(index, direct) };
    params
}

impl Host {
    fn new(process: Option<ProcessCallback>, context: *mut c_void) -> Self {
        Self {
            process,
            context,
            asio: ptr::null_mut(),
            module: ptr::null_mut(),
            selected: usize::MAX,
            sample_rate: FALLBACK_SAMPLE_RATE,
            buffer_size: FALLBACK_BUFFER_SIZE,
            input_channels: 0,
            output_channels: 0,
            input_latency: AtomicU32::new(0),
            output_latency: AtomicU32::new(0),
            buffers: Vec::new(),
            running: AtomicBool::new(false),
            callbacks: AtomicU64::new(0),
            output_peak: AtomicU32::new(0),
            dropped_input: AtomicU64::new(0),
            last_error: AtomicU32::new(0),
            input_queue: AudioInputBlockQueue::new(),
        }
    }

    fn close_driver(&mut self) {
        self.running.store(false, Ordering::Release);
        if !self.asio.is_null() {
            unsafe {
                if !self.buffers.is_empty() {
                    let stop: unsafe extern "system" fn(Handle) -> i32 = slot(self.asio, 8);
                    let _ = stop(self.asio);
                    let dispose: unsafe extern "system" fn(Handle) -> i32 = slot(self.asio, 20);
                    let _ = dispose(self.asio);
                }
                let release: unsafe extern "system" fn(Handle) -> u32 = slot(self.asio, 2);
                let _ = release(self.asio);
            }
            self.asio = ptr::null_mut();
        }
        if !self.module.is_null() {
            unsafe { FreeLibrary(self.module) };
            self.module = ptr::null_mut();
        }
        self.buffers.clear();
        self.input_channels = 0;
        self.output_channels = 0;
        self.refresh_current();
    }

    fn refresh_current(&self) {
        if CURRENT.load(Ordering::Acquire) == (self as *const Host).cast_mut() {
            CURRENT.store(ptr::null_mut(), Ordering::Release);
        }
    }

    fn open_driver(&mut self, driver_index: usize, sample_rate: f64, buffer_size: u32) -> bool {
        self.close_driver();
        if !crate::dsp_limits::is_supported_sample_rate(sample_rate) {
            self.last_error.store(1, Ordering::Relaxed);
            return false;
        }
        let drivers = enumerate_drivers();
        let Some(entry) = drivers.get(driver_index) else {
            self.last_error.store(2, Ordering::Relaxed);
            return false;
        };
        COM_INIT.call_once(|| unsafe {
            let _ = CoInitialize(ptr::null_mut());
        });
        let path = match CString::new(entry.path.as_str()) {
            Ok(path) => path,
            Err(_) => {
                self.last_error.store(3, Ordering::Relaxed);
                return false;
            }
        };
        let module = unsafe { LoadLibraryA(path.as_ptr()) };
        if module.is_null() {
            self.last_error.store(3, Ordering::Relaxed);
            return false;
        }
        let Some(proc) =
            (unsafe { GetProcAddress(module, b"DllGetClassObject\0".as_ptr().cast::<c_char>()) })
        else {
            unsafe { FreeLibrary(module) };
            self.last_error.store(4, Ordering::Relaxed);
            return false;
        };
        let get_class: unsafe extern "system" fn(*const Guid, *const Guid, *mut Handle) -> i32 =
            unsafe { std::mem::transmute(proc) };
        let mut factory: Handle = ptr::null_mut();
        let hr = unsafe { get_class(&entry.clsid, &IID_ICLASS_FACTORY, &mut factory) };
        if hr < 0 || factory.is_null() {
            unsafe { FreeLibrary(module) };
            self.last_error.store(5, Ordering::Relaxed);
            return false;
        }
        let create_instance: unsafe extern "system" fn(
            Handle,
            *mut c_void,
            *const Guid,
            *mut Handle,
        ) -> i32 = unsafe { slot(factory, 3) };
        let mut asio: Handle = ptr::null_mut();
        let hr = unsafe { create_instance(factory, ptr::null_mut(), &entry.clsid, &mut asio) };
        unsafe {
            let release: unsafe extern "system" fn(Handle) -> u32 = slot(factory, 2);
            let _ = release(factory);
        }
        if hr < 0 || asio.is_null() {
            unsafe { FreeLibrary(module) };
            self.last_error.store(6, Ordering::Relaxed);
            return false;
        }
        let init: unsafe extern "system" fn(Handle, *mut c_void) -> i32 = unsafe { slot(asio, 3) };
        if unsafe { init(asio, GetModuleHandleA(ptr::null())) } == 0 {
            unsafe {
                let release: unsafe extern "system" fn(Handle) -> u32 = slot(asio, 2);
                let _ = release(asio);
                FreeLibrary(module);
            }
            self.last_error.store(7, Ordering::Relaxed);
            return false;
        }
        self.asio = asio;
        self.module = module;
        let get_channels: unsafe extern "system" fn(Handle, *mut i32, *mut i32) -> i32 =
            unsafe { slot(asio, 9) };
        let (mut inputs, mut outputs) = (0i32, 0i32);
        if unsafe { get_channels(asio, &mut inputs, &mut outputs) } != ASE_OK
            || inputs < 0
            || outputs < 2
            || inputs as usize > MAX_INPUT_CHANNELS
        {
            self.close_driver();
            self.last_error.store(8, Ordering::Relaxed);
            return false;
        }
        let can_rate: unsafe extern "system" fn(Handle, f64) -> i32 = unsafe { slot(asio, 12) };
        let set_rate: unsafe extern "system" fn(Handle, f64) -> i32 = unsafe { slot(asio, 14) };
        if unsafe { can_rate(asio, sample_rate) } != ASE_OK
            || unsafe { set_rate(asio, sample_rate) } != ASE_OK
        {
            self.close_driver();
            self.last_error.store(9, Ordering::Relaxed);
            return false;
        }
        let get_buffer_size: unsafe extern "system" fn(
            Handle,
            *mut i32,
            *mut i32,
            *mut i32,
            *mut i32,
        ) -> i32 = unsafe { slot(asio, 11) };
        let (mut minimum, mut maximum, mut preferred, mut granularity) = (0i32, 0i32, 0i32, 0i32);
        if unsafe {
            get_buffer_size(
                asio,
                &mut minimum,
                &mut maximum,
                &mut preferred,
                &mut granularity,
            )
        } != ASE_OK
            || minimum <= 0
            || maximum < minimum
        {
            self.close_driver();
            self.last_error.store(10, Ordering::Relaxed);
            return false;
        }
        let requested = buffer_size.min(i32::MAX as u32) as i32;
        let chosen = if (minimum..=maximum).contains(&requested) {
            requested
        } else if (minimum..=maximum).contains(&preferred) {
            preferred
        } else {
            minimum
        };
        self.buffer_size = chosen as u32;
        self.sample_rate = sample_rate;
        self.input_channels = inputs as u32;
        self.output_channels = 2;
        self.input_latency.store(0, Ordering::Relaxed);
        self.output_latency.store(0, Ordering::Relaxed);
        let get_latencies: unsafe extern "system" fn(Handle, *mut i32, *mut i32) -> i32 =
            unsafe { slot(asio, 10) };
        let mut input_latency = 0i32;
        let mut output_latency = 0i32;
        if unsafe { get_latencies(asio, &mut input_latency, &mut output_latency) } == ASE_OK {
            self.input_latency
                .store(input_latency.max(0) as u32, Ordering::Relaxed);
            self.output_latency
                .store(output_latency.max(0) as u32, Ordering::Relaxed);
        }
        let count = 2 + inputs as usize;
        let mut infos = vec![AsioBufferInfo::default(); count];
        for (channel, info) in infos.iter_mut().take(2).enumerate() {
            info.is_input = 0;
            info.channel_num = channel as i32;
        }
        for channel in 0..inputs as usize {
            let info = &mut infos[2 + channel];
            info.is_input = 1;
            info.channel_num = channel as i32;
        }
        let create_buffers: unsafe extern "system" fn(
            Handle,
            *mut AsioBufferInfo,
            i32,
            i32,
            *const AsioCallbacks,
        ) -> i32 = unsafe { slot(asio, 19) };
        if unsafe { create_buffers(asio, infos.as_mut_ptr(), count as i32, chosen, &CALLBACKS) }
            != ASE_OK
        {
            self.close_driver();
            self.last_error.store(11, Ordering::Relaxed);
            return false;
        }
        self.buffers = infos;
        self.selected = driver_index;
        self.callbacks.store(0, Ordering::Relaxed);
        self.output_peak.store(0, Ordering::Relaxed);
        self.dropped_input.store(0, Ordering::Relaxed);
        self.input_queue.reset();
        self.last_error.store(0, Ordering::Relaxed);
        true
    }

    fn start(&mut self) -> bool {
        if self.running.load(Ordering::Acquire) {
            return true;
        }
        if self.asio.is_null() {
            let drivers = enumerate_drivers();
            if drivers.is_empty()
                || !self.open_driver(0, DEFAULT_ASIO_SAMPLE_RATE, DEFAULT_ASIO_BUFFER_SIZE)
            {
                return false;
            }
        }
        // Publish the callback target before the driver may start calling
        // `bufferSwitch` from its own thread; a failed start rolls both back.
        CURRENT.store((self as *mut Host), Ordering::Release);
        self.running.store(true, Ordering::Release);
        let start: unsafe extern "system" fn(Handle) -> i32 = unsafe { slot(self.asio, 7) };
        if unsafe { start(self.asio) } != ASE_OK {
            self.running.store(false, Ordering::Release);
            self.refresh_current();
            self.close_driver();
            self.last_error.store(12, Ordering::Relaxed);
            return false;
        }
        true
    }
}

pub fn create(process: Option<ProcessCallback>, context: *mut c_void) -> Handle {
    Box::into_raw(Box::new(Host::new(process, context))).cast()
}

/// # Safety
/// `handle` is the handle `create` returned and is not used again afterwards.
pub unsafe fn destroy(handle: Handle) {
    if handle.is_null() {
        return;
    }
    let mut host = unsafe { Box::from_raw(handle.cast::<Host>()) };
    host.close_driver();
    drop(host);
}

pub fn start(handle: Handle) -> bool {
    unsafe { handle.cast::<Host>().as_mut() }.is_some_and(Host::start)
}
