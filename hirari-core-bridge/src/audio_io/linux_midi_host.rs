//! Rust-owned ALSA-sequencer MIDI input host for Linux.
//!
//! This is the Linux counterpart of `mac_midi_host.rs` (CoreMIDI): the same
//! bounded input queue (1024 packets, incoming packet dropped and counted
//! when full), the same poll-JSON wire shape
//! (`[{"source_unique_id":N,"host_time":N,"data_hex":"…"}]`), the same
//! device-list JSON shape, and the same lifecycle (`start_input` creates
//! the client/port and connects every readable source, `stop_input`
//! tears them down and clears the queue; polling never starts the host).
//!
//! Differences forced by the platform:
//! * `libasound` is loaded at runtime via `libloading` (the same pattern
//!   `linux_jack_host.rs` uses for JACK), so headless machines without
//!   ALSA simply degrade to the stub answers (`false` / `"[]"` / `0`)
//!   instead of failing to link or load.
//! * Host timestamps are `CLOCK_MONOTONIC` nanoseconds. The consumers
//!   (`hirari_core_recording_preview::MidiRecordingSession::elapsed_samples`
//!   and the UI learn retrospective buffer) only ever compare packet
//!   timestamps against `hirari_core_midi_host_time_now()` through
//!   `hirari_core_midi_host_time_delta_samples`, so nanosecond units here
//!   are exactly what macOS achieves via its mach-timebase conversion.
//! * `source_unique_id` encodes the ALSA address as `(client << 8) | port`.
//! * Outbound send mirrors the macOS host's *addressed* semantics (verified
//!   in `mac_midi_host.rs::hirari_core_midi_send_message`): the caller's
//!   `unique_id` selects exactly one destination endpoint — macOS scans its
//!   destinations for a matching unique id and returns `false` when none
//!   matches — it does **not** broadcast. The Linux send therefore decodes
//!   `unique_id` back to an ALSA `(client, port)`, requires a writable MIDI
//!   port at that address, and emits the event with that explicit
//!   destination. ALSA delivers explicit-destination events directly (no
//!   subscription/connect is needed; subscriptions only route the
//!   `SUBSCRIBERS` broadcast address, which macOS never uses), so no
//!   hotplug rescan thread is needed on the send side either: the
//!   destination is re-validated against a fresh enumeration on every
//!   send. Like macOS, sends are capped at `MAX_PACKET_BYTES` (256) and
//!   return `false` for empty/oversized packets, an unknown destination,
//!   or any host failure (no `libasound`, no sequencer device, port
//!   creation or output failure). ALSA sequencer events are typed, so
//!   byte strings no typed event can represent (running status, undefined
//!   system statuses, data bytes ≥ 0x80, malformed SysEx framing) are
//!   rejected with `false` instead of being forwarded raw as macOS would.

use libloading::Library;
use std::collections::{HashSet, VecDeque};
use std::ffi::{c_char, c_int, c_short, c_uint, c_void, CStr, CString};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

const MAX_QUEUED_EVENTS: usize = 1024;
const MAX_PACKET_BYTES: usize = 256;
const POLL_TIMEOUT_MS: c_int = 100;
const MAX_EVENTS_PER_WAKEUP: usize = 4096;

// `snd_seq_open` stream modes: input reads subscribed ports, output
// writes events to explicit destinations.
const SEQ_OPEN_OUTPUT: c_int = 1;
const SEQ_OPEN_INPUT: c_int = 2;
// `SND_SEQ_QUEUE_DIRECT` (alsa/seq.h): deliver the event immediately,
// without queue scheduling — the send-side analogue of macOS `MIDISend`.
const QUEUE_DIRECT: u8 = 253;
// `flags` length bits (alsa/seq_event.h): fixed payloads carry their
// layout in the 12-byte data union; SysEx uses variable external data.
const EVENT_LENGTH_FIXED: u8 = 0 << 2;
const EVENT_LENGTH_VARIABLE: u8 = 1 << 2;
// snd_seq_poll_descriptors event mask for readability.
const SEQ_POLLIN: c_short = 0x0001;

// Port capabilities (alsa/seq.h).
const PORT_CAP_READ: c_uint = 1 << 0;
const PORT_CAP_WRITE: c_uint = 1 << 1;
const PORT_CAP_SUBS_READ: c_uint = 1 << 5;
const PORT_CAP_SUBS_WRITE: c_uint = 1 << 6;
// Port types that carry MIDI 1.0 messages (MIDI_GENERIC/GM/GS/XG/MT32/GM2/UMP).
const PORT_TYPE_MIDI_MASK: c_uint =
    (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7);
const PORT_TYPE_MIDI_GENERIC: c_uint = 1 << 1;
const PORT_TYPE_APPLICATION: c_uint = 1 << 20;

// Event types (alsa/seq_event.h, enum snd_seq_event_type).
const EVENT_NOTE: u8 = 5;
const EVENT_NOTEON: u8 = 6;
const EVENT_NOTEOFF: u8 = 7;
const EVENT_KEYPRESS: u8 = 8;
const EVENT_CONTROLLER: u8 = 10;
const EVENT_PGMCHANGE: u8 = 11;
const EVENT_CHANPRESS: u8 = 12;
const EVENT_PITCHBEND: u8 = 13;
const EVENT_CONTROL14: u8 = 14;
const EVENT_SONGPOS: u8 = 20;
const EVENT_SONGSEL: u8 = 21;
const EVENT_QFRAME: u8 = 22;
const EVENT_START: u8 = 30;
const EVENT_CONTINUE: u8 = 31;
const EVENT_STOP: u8 = 32;
const EVENT_CLOCK: u8 = 36;
const EVENT_TUNE_REQUEST: u8 = 40;
const EVENT_RESET: u8 = 41;
const EVENT_SENSING: u8 = 42;
const EVENT_CLIENT_START: u8 = 60;
const EVENT_PORT_CHANGE: u8 = 65;
const EVENT_SYSEX: u8 = 130;
// `flags` bit marking a UMP (MIDI 2.0) packet; not converted to MIDI 1.0 here.
const EVENT_FLAG_UMP: u8 = 1 << 5;

type SeqHandle = *mut c_void;
type SeqInfo = *mut c_void;

macro_rules! seq_api {
    ($($name:ident: $signature:ty),+ $(,)?) => {
        struct Api {
            $($name: $signature,)+
            _library: Library,
        }

        impl Api {
            fn load() -> Result<Self, ()> {
                let library = unsafe { Library::new("libasound.so.2") }.map_err(|_| ())?;
                // The ABI is the public ALSA sequencer C API. The library is
                // retained for as long as the copied function pointers are used.
                unsafe {
                    Ok(Self {
                        $($name: *library
                            .get::<$signature>(concat!("snd_seq_", stringify!($name), "\0").as_bytes())
                            .map_err(|_| ())?,)+
                        _library: library,
                    })
                }
            }
        }
    };
}

seq_api! {
    open: unsafe extern "C" fn(*mut SeqHandle, *const c_char, c_int, c_int) -> c_int,
    close: unsafe extern "C" fn(SeqHandle) -> c_int,
    client_id: unsafe extern "C" fn(SeqHandle) -> c_int,
    set_client_name: unsafe extern "C" fn(SeqHandle, *const c_char) -> c_int,
    create_simple_port: unsafe extern "C" fn(SeqHandle, *const c_char, c_uint, c_uint) -> c_int,
    connect_from: unsafe extern "C" fn(SeqHandle, c_int, c_int, c_int) -> c_int,
    query_next_client: unsafe extern "C" fn(SeqHandle, SeqInfo) -> c_int,
    query_next_port: unsafe extern "C" fn(SeqHandle, SeqInfo) -> c_int,
    client_info_malloc: unsafe extern "C" fn(*mut SeqInfo) -> c_int,
    client_info_free: unsafe extern "C" fn(SeqInfo),
    client_info_set_client: unsafe extern "C" fn(SeqInfo, c_int),
    client_info_get_client: unsafe extern "C" fn(*const c_void) -> c_int,
    client_info_get_name: unsafe extern "C" fn(*const c_void) -> *const c_char,
    port_info_malloc: unsafe extern "C" fn(*mut SeqInfo) -> c_int,
    port_info_free: unsafe extern "C" fn(SeqInfo),
    port_info_set_client: unsafe extern "C" fn(SeqInfo, c_int),
    port_info_set_port: unsafe extern "C" fn(SeqInfo, c_int),
    port_info_get_port: unsafe extern "C" fn(*const c_void) -> c_int,
    port_info_get_name: unsafe extern "C" fn(*const c_void) -> *const c_char,
    port_info_get_capability: unsafe extern "C" fn(*const c_void) -> c_uint,
    port_info_get_type: unsafe extern "C" fn(*const c_void) -> c_uint,
    poll_descriptors_count: unsafe extern "C" fn(SeqHandle, c_short) -> c_int,
    poll_descriptors: unsafe extern "C" fn(SeqHandle, *mut libc::pollfd, c_uint, c_short) -> c_int,
    event_input: unsafe extern "C" fn(SeqHandle, *mut *mut SeqEvent) -> c_int,
    free_event: unsafe extern "C" fn(*mut SeqEvent) -> c_int,
    // Returns the number of bytes consumed (>= 0) or a negative errno
    // (`int` in alsa/seq.h — an `isize` signature would misread a
    // negative error return as a large positive `usize`-range value).
    event_output_direct: unsafe extern "C" fn(SeqHandle, *mut SeqEvent) -> c_int,
}

fn api() -> Result<&'static Api, ()> {
    static API: OnceLock<Result<Api, ()>> = OnceLock::new();
    API.get_or_init(Api::load).as_ref().map_err(|error| *error)
}

/// `snd_seq_addr_t`: one client byte and one port byte.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SeqAddr {
    client: u8,
    port: u8,
}

/// `snd_seq_timestamp_t` (real-time arm; only its size matters here).
#[repr(C)]
#[derive(Clone, Copy)]
struct SeqRealTime {
    sec: u32,
    nsec: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
union SeqTimestamp {
    tick: u32,
    time: SeqRealTime,
}

/// `snd_seq_event_t`. The data union is kept as raw bytes and decoded by
/// offset, mirroring the `snd_seq_ev_*_t` layouts in alsa/seq_event.h.
#[repr(C)]
struct SeqEvent {
    event_type: u8,
    flags: u8,
    tag: u8,
    queue: u8,
    time: SeqTimestamp,
    source: SeqAddr,
    dest: SeqAddr,
    data: [u8; 12],
}

// Verified against alsa/seq_event.h on the Linux builder: the timestamp
// union is 8 bytes (sec+nsec arm), so the event is 28 bytes with the
// data union at offset 16.
const _: () = assert!(std::mem::size_of::<SeqEvent>() == 28);
const _: () = assert!(std::mem::offset_of!(SeqEvent, data) == 16);

struct MidiInputEvent {
    source: i32,
    host_time: u64,
    data: Vec<u8>,
}

struct MidiInputState {
    queue: VecDeque<MidiInputEvent>,
    thread: Option<JoinHandle<()>>,
    stop: Option<Arc<AtomicBool>>,
}

static INPUT_STATE: Mutex<MidiInputState> = Mutex::new(MidiInputState {
    queue: VecDeque::new(),
    thread: None,
    stop: None,
});
static DROPPED_INPUT_EVENTS: AtomicU64 = AtomicU64::new(0);

fn lock_input() -> std::sync::MutexGuard<'static, MidiInputState> {
    INPUT_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The ALSA address encoding behind `source_unique_id` / the send-side
/// unique id: `(client << 8) | port`, always a positive `i32`.
fn encode_source(client: u8, port: u8) -> i32 {
    ((u32::from(client) << 8) | u32::from(port)) as i32
}

#[cfg(test)]
fn decode_source(source: i32) -> (u8, u8) {
    (((source >> 8) & 0xff) as u8, (source & 0xff) as u8)
}

/// Bounded-queue admission shared by the event thread and the tests:
/// identical to macOS — an over-long packet is dropped and counted, a
/// full queue drops the incoming packet and counts it, an empty packet
/// is ignored silently.
fn push_bounded(queue: &mut VecDeque<MidiInputEvent>, dropped: &AtomicU64, event: MidiInputEvent) {
    if event.data.is_empty() {
        return;
    }
    if event.data.len() > MAX_PACKET_BYTES || queue.len() >= MAX_QUEUED_EVENTS {
        dropped.fetch_add(1, Ordering::Relaxed);
        return;
    }
    queue.push_back(event);
}

fn push_event(source: i32, host_time: u64, data: Vec<u8>) {
    let mut state = lock_input();
    push_bounded(
        &mut state.queue,
        &DROPPED_INPUT_EVENTS,
        MidiInputEvent {
            source,
            host_time,
            data,
        },
    );
}

fn append_json_string(json: &mut String, value: &str) {
    json.push('"');
    for character in value.chars() {
        match character {
            '"' => json.push_str("\\\""),
            '\\' => json.push_str("\\\\"),
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            control if (control as u32) < 0x20 => {
                json.push_str(&format!("\\u{:04x}", control as u32));
            }
            other => json.push(other),
        }
    }
    json.push('"');
}

/// Drains `queue` into the macOS poll-JSON shape. Shared by the poll
/// entry point and the shape round-trip test.
fn poll_json_from_queue(queue: &mut VecDeque<MidiInputEvent>) -> String {
    let mut json = String::from("[");
    let mut first = true;
    while let Some(event) = queue.pop_front() {
        if !first {
            json.push(',');
        }
        first = false;
        json.push_str(&format!(
            "{{\"source_unique_id\":{},\"host_time\":{},\"data_hex\":\"",
            event.source, event.host_time
        ));
        for byte in event.data {
            json.push_str(&format!("{byte:02x}"));
        }
        json.push_str("\"}");
    }
    json.push(']');
    json
}

/// `snd_seq_ev_note_t` payload layout, shared by the input decoder tests
/// and the output encoder below.
fn note_data(channel: u8, note: u8, velocity: u8, off_velocity: u8) -> [u8; 12] {
    let mut data = [0u8; 12];
    data[0] = channel;
    data[1] = note;
    data[2] = velocity;
    data[3] = off_velocity;
    data
}

/// `snd_seq_ev_ctrl_t` payload layout, shared by the input decoder tests
/// and the output encoder below.
fn ctrl_data(channel: u8, param: u32, value: i32) -> [u8; 12] {
    let mut data = [0u8; 12];
    data[0] = channel;
    data[4..8].copy_from_slice(&param.to_le_bytes());
    data[8..12].copy_from_slice(&value.to_le_bytes());
    data
}

fn ctrl_param(data: &[u8; 12]) -> u32 {
    u32::from_le_bytes([data[4], data[5], data[6], data[7]])
}

fn ctrl_value(data: &[u8; 12]) -> i32 {
    i32::from_le_bytes([data[8], data[9], data[10], data[11]])
}

/// Converts one sequencer event's payload (the raw 12-byte data union,
/// plus the SysEx bytes for variable-length events) into MIDI 1.0
/// packets for the shared queue. Pure, so the unit tests feed synthetic
/// ALSA-shaped payloads through the exact code the event thread runs.
fn decode_seq_event(
    event_type: u8,
    flags: u8,
    data: &[u8; 12],
    sysex: Option<&[u8]>,
) -> Vec<Vec<u8>> {
    if flags & EVENT_FLAG_UMP != 0 {
        return Vec::new();
    }
    let channel = data[0] & 0x0f;
    let seven_bit = |value: i32| (value & 0x7f) as u8;
    match event_type {
        EVENT_NOTEON => vec![vec![0x90 | channel, data[1] & 0x7f, data[2] & 0x7f]],
        EVENT_NOTEOFF => vec![vec![0x80 | channel, data[1] & 0x7f, data[3] & 0x7f]],
        // NOTE carries a duration; emit the note-on (velocity 0 reads as
        // note-off in every consumer) and let the off arrive as its own
        // sequencer event when the sender schedules one.
        EVENT_NOTE => vec![vec![0x90 | channel, data[1] & 0x7f, data[2] & 0x7f]],
        EVENT_KEYPRESS => vec![vec![0xa0 | channel, data[1] & 0x7f, data[2] & 0x7f]],
        EVENT_CONTROLLER => vec![vec![
            0xb0 | channel,
            (ctrl_param(data) & 0x7f) as u8,
            seven_bit(ctrl_value(data)),
        ]],
        EVENT_CONTROL14 => {
            let param = ctrl_param(data);
            let value = ctrl_value(data);
            if param > 0x7f {
                return Vec::new();
            }
            vec![
                vec![0xb0 | channel, param as u8, ((value >> 7) & 0x7f) as u8],
                vec![0xb0 | channel, (param as u8) + 32, (value & 0x7f) as u8],
            ]
        }
        EVENT_PGMCHANGE => vec![vec![0xc0 | channel, seven_bit(ctrl_value(data))]],
        EVENT_CHANPRESS => vec![vec![0xd0 | channel, seven_bit(ctrl_value(data))]],
        EVENT_PITCHBEND => {
            let wheel = (ctrl_value(data) + 8192).clamp(0, 0x3fff) as u32;
            vec![vec![
                0xe0 | channel,
                (wheel & 0x7f) as u8,
                ((wheel >> 7) & 0x7f) as u8,
            ]]
        }
        EVENT_SONGPOS => {
            let beats = ctrl_value(data) as u32;
            vec![vec![
                0xf2,
                (beats & 0x7f) as u8,
                ((beats >> 7) & 0x7f) as u8,
            ]]
        }
        EVENT_SONGSEL => vec![vec![0xf3, seven_bit(ctrl_value(data))]],
        EVENT_QFRAME => vec![vec![0xf1, seven_bit(ctrl_value(data))]],
        EVENT_START => vec![vec![0xfa]],
        EVENT_CONTINUE => vec![vec![0xfb]],
        EVENT_STOP => vec![vec![0xfc]],
        EVENT_CLOCK => vec![vec![0xf8]],
        EVENT_TUNE_REQUEST => vec![vec![0xf6]],
        EVENT_RESET => vec![vec![0xff]],
        EVENT_SENSING => vec![vec![0xfe]],
        EVENT_SYSEX => sysex.map_or_else(Vec::new, |bytes| vec![bytes.to_vec()]),
        _ => Vec::new(),
    }
}

/// One outbound sequencer event before the send-time fields (source,
/// destination, SysEx pointer) are filled in. For SysEx, `data[0..4]`
/// holds the `snd_seq_ev_ext_t` length and the pointer is patched in by
/// `build_seq_event` — the same packed layout `process_event` reads back
/// on the input side.
struct EncodedSeqEvent {
    event_type: u8,
    data: [u8; 12],
}

/// The ALSA address behind a send-side `unique_id` (the inverse of
/// `encode_source`). Ids above the 16-bit `(client << 8) | port` space
/// cannot name an ALSA port and are rejected.
fn decode_destination(unique_id: u32) -> Option<SeqAddr> {
    if unique_id > 0xffff {
        return None;
    }
    Some(SeqAddr {
        client: ((unique_id >> 8) & 0xff) as u8,
        port: (unique_id & 0xff) as u8,
    })
}

fn seven_bit_bytes(data: &[u8]) -> bool {
    data.iter().all(|byte| *byte < 0x80)
}

/// Converts one MIDI 1.0 packet into the sequencer event the input side
/// would decode it from — the exact inverse of `decode_seq_event`
/// (note-off velocity is written to both note fields, as the kernel's
/// MIDI encoder accepts either). Pure, so the unit tests feed synthetic
/// packets through the exact code the send path runs. Returns `None`
/// for packets no typed ALSA event can represent (see the module docs).
fn encode_seq_event(data: &[u8]) -> Option<EncodedSeqEvent> {
    let status = *data.first()?;
    let channel = status & 0x0f;
    let fixed = |event_type: u8, payload: [u8; 12]| Some(EncodedSeqEvent {
        event_type,
        data: payload,
    });
    match status & 0xf0 {
        0x80 if data.len() == 3 && seven_bit_bytes(&data[1..]) => fixed(
            EVENT_NOTEOFF,
            note_data(channel, data[1], data[2], data[2]),
        ),
        0x90 if data.len() == 3 && seven_bit_bytes(&data[1..]) => fixed(
            EVENT_NOTEON,
            note_data(channel, data[1], data[2], 0),
        ),
        0xa0 if data.len() == 3 && seven_bit_bytes(&data[1..]) => fixed(
            EVENT_KEYPRESS,
            note_data(channel, data[1], data[2], 0),
        ),
        0xb0 if data.len() == 3 && seven_bit_bytes(&data[1..]) => {
            fixed(EVENT_CONTROLLER, ctrl_data(channel, u32::from(data[1]), i32::from(data[2])))
        }
        0xc0 if data.len() == 2 && data[1] < 0x80 => {
            fixed(EVENT_PGMCHANGE, ctrl_data(channel, 0, i32::from(data[1])))
        }
        0xd0 if data.len() == 2 && data[1] < 0x80 => {
            fixed(EVENT_CHANPRESS, ctrl_data(channel, 0, i32::from(data[1])))
        }
        0xe0 if data.len() == 3 && seven_bit_bytes(&data[1..]) => {
            let wheel = i32::from(data[1]) | (i32::from(data[2]) << 7);
            fixed(EVENT_PITCHBEND, ctrl_data(channel, 0, wheel - 8192))
        }
        0xf0 => match status {
            // SysEx must be framed `F0 … F7` with 7-bit interior bytes
            // (`snd_seq_ev_set_sysex` contract); MMC/MTC packets qualify.
            0xf0 if data.len() >= 2
                && data[data.len() - 1] == 0xf7
                && seven_bit_bytes(&data[1..data.len() - 1]) =>
            {
                let mut payload = [0u8; 12];
                payload[0..4].copy_from_slice(&(data.len() as u32).to_le_bytes());
                fixed(EVENT_SYSEX, payload)
            }
            0xf1 if data.len() == 2 && data[1] < 0x80 => {
                fixed(EVENT_QFRAME, ctrl_data(0, 0, i32::from(data[1])))
            }
            0xf2 if data.len() == 3 && seven_bit_bytes(&data[1..]) => {
                let beats = i32::from(data[1]) | (i32::from(data[2]) << 7);
                fixed(EVENT_SONGPOS, ctrl_data(0, 0, beats))
            }
            0xf3 if data.len() == 2 && data[1] < 0x80 => {
                fixed(EVENT_SONGSEL, ctrl_data(0, 0, i32::from(data[1])))
            }
            0xf6 if data.len() == 1 => fixed(EVENT_TUNE_REQUEST, [0u8; 12]),
            0xf8 if data.len() == 1 => fixed(EVENT_CLOCK, [0u8; 12]),
            0xfa if data.len() == 1 => fixed(EVENT_START, [0u8; 12]),
            0xfb if data.len() == 1 => fixed(EVENT_CONTINUE, [0u8; 12]),
            0xfc if data.len() == 1 => fixed(EVENT_STOP, [0u8; 12]),
            0xfe if data.len() == 1 => fixed(EVENT_SENSING, [0u8; 12]),
            0xff if data.len() == 1 => fixed(EVENT_RESET, [0u8; 12]),
            _ => None,
        },
        _ => None,
    }
}

/// Fills the send-time fields of `encoded` into a wire `SeqEvent`,
/// mirroring the `snd_seq_ev_*` macros in alsa/seqmid.h: direct queue,
/// source port only (the kernel fills the source client from the
/// handle), explicit destination, and for SysEx the variable-length
/// flags plus the packed external-data pointer. `sysex_ptr` is only
/// read for SysEx events and must stay valid until the output call.
fn build_seq_event(
    encoded: &EncodedSeqEvent,
    source_port: u8,
    dest: SeqAddr,
    sysex_ptr: *const u8,
) -> SeqEvent {
    let mut data = encoded.data;
    let flags = if encoded.event_type == EVENT_SYSEX {
        // `snd_seq_ev_ext_t` is packed: len (u32) at 0, ptr at offset 4.
        unsafe {
            (data.as_mut_ptr().add(4) as *mut usize).write_unaligned(sysex_ptr as usize)
        };
        EVENT_LENGTH_VARIABLE
    } else {
        EVENT_LENGTH_FIXED
    };
    SeqEvent {
        event_type: encoded.event_type,
        flags,
        tag: 0,
        queue: QUEUE_DIRECT,
        time: SeqTimestamp { tick: 0 },
        source: SeqAddr {
            client: 0,
            port: source_port,
        },
        dest,
        data,
    }
}

struct SeqPort {
    addr: SeqAddr,
    name: String,
    client_name: String,
    readable: bool,
    writable: bool,
}

fn info_string(value: *const c_char) -> String {
    if value.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(value) }
        .to_string_lossy()
        .into_owned()
}

/// Enumerates sequencer ports with the direction the host needs:
/// readable MIDI ports (subscribable sources) for input, writable MIDI
/// ports for the device list. `my_client` is excluded either way.
fn enumerate_ports(api: &Api, handle: SeqHandle, my_client: c_int) -> Vec<SeqPort> {
    let mut ports = Vec::new();
    let mut client_info: SeqInfo = ptr::null_mut();
    let mut port_info: SeqInfo = ptr::null_mut();
    if unsafe { (api.client_info_malloc)(&mut client_info) } != 0
        || unsafe { (api.port_info_malloc)(&mut port_info) } != 0
    {
        if !client_info.is_null() {
            unsafe { (api.client_info_free)(client_info) };
        }
        if !port_info.is_null() {
            unsafe { (api.port_info_free)(port_info) };
        }
        return ports;
    }
    unsafe { (api.client_info_set_client)(client_info, -1) };
    while unsafe { (api.query_next_client)(handle, client_info) } == 0 {
        let client = unsafe { (api.client_info_get_client)(client_info) };
        if client < 0 || client > 0xff || client == my_client {
            continue;
        }
        let client_name = info_string(unsafe { (api.client_info_get_name)(client_info) });
        unsafe {
            (api.port_info_set_client)(port_info, client);
            (api.port_info_set_port)(port_info, -1);
        }
        while unsafe { (api.query_next_port)(handle, port_info) } == 0 {
            let port = unsafe { (api.port_info_get_port)(port_info) };
            let capability = unsafe { (api.port_info_get_capability)(port_info) };
            let port_type = unsafe { (api.port_info_get_type)(port_info) };
            let readable_midi = capability & PORT_CAP_READ != 0
                && capability & PORT_CAP_SUBS_READ != 0
                && port_type & PORT_TYPE_MIDI_MASK != 0;
            let writable_midi = capability & PORT_CAP_WRITE != 0
                && capability & PORT_CAP_SUBS_WRITE != 0
                && port_type & PORT_TYPE_MIDI_MASK != 0;
            if port < 0 || port > 0xff || !(readable_midi || writable_midi) {
                continue;
            }
            let name = info_string(unsafe { (api.port_info_get_name)(port_info) });
            ports.push(SeqPort {
                addr: SeqAddr {
                    client: client as u8,
                    port: port as u8,
                },
                name,
                client_name: client_name.clone(),
                readable: readable_midi,
                writable: writable_midi,
            });
        }
    }
    unsafe {
        (api.client_info_free)(client_info);
        (api.port_info_free)(port_info);
    }
    ports
}

/// Subscribes this client's input port to every readable MIDI source not
/// already subscribed, and forgets subscriptions whose port vanished so
/// a reappearing address is subscribed afresh. Runs once at thread start
/// and after every poll timeout / announce event (hotplug).
fn scan_and_subscribe(
    api: &Api,
    handle: SeqHandle,
    my_client: c_int,
    my_port: c_int,
    subscribed: &mut HashSet<SeqAddr>,
) {
    let ports = enumerate_ports(api, handle, my_client);
    let mut current = HashSet::new();
    for port in &ports {
        if !port.readable {
            continue;
        }
        current.insert(port.addr);
        if subscribed.contains(&port.addr) {
            continue;
        }
        // `snd_seq_connect_from` reports -EBUSY when the subscription
        // already exists (e.g. made before a thread restart): success.
        let status = unsafe {
            (api.connect_from)(
                handle,
                my_port,
                c_int::from(port.addr.client),
                c_int::from(port.addr.port),
            )
        };
        if status == 0 || status == -libc::EBUSY {
            subscribed.insert(port.addr);
        }
    }
    subscribed.retain(|addr| current.contains(addr));
}

struct OwnedSeq {
    api: &'static Api,
    handle: SeqHandle,
}

// The input handle is created, used, and closed on the one event thread
// after `start_input` hands it over; the output handle is only ever used
// under `OUTPUT_STATE`'s lock (and never dropped — it lives in a static
// for the process lifetime). Either way no two threads touch a handle at
// once.
unsafe impl Send for OwnedSeq {}

impl Drop for OwnedSeq {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { (self.api.close)(self.handle) };
        }
    }
}

fn open_seq_client(api: &Api, mode: c_int) -> Option<SeqHandle> {
    let mut handle: SeqHandle = ptr::null_mut();
    // Non-blocking mode: the event thread polls its handle, and the
    // output side must never block a caller on a full sequencer queue.
    if unsafe { (api.open)(&mut handle, c"default".as_ptr(), mode, 1) } != 0
        || handle.is_null()
    {
        return None;
    }
    Some(handle)
}

fn open_seq(api: &Api) -> Option<(SeqHandle, c_int)> {
    let handle = open_seq_client(api, SEQ_OPEN_INPUT)?;
    let _ = unsafe { (api.set_client_name)(handle, c"Hirari".as_ptr()) };
    let port = unsafe {
        (api.create_simple_port)(
            handle,
            c"Hirari Input".as_ptr(),
            PORT_CAP_READ | PORT_CAP_SUBS_READ,
            PORT_TYPE_MIDI_GENERIC | PORT_TYPE_APPLICATION,
        )
    };
    if port < 0 {
        unsafe { (api.close)(handle) };
        return None;
    }
    Some((handle, port))
}

/// Opens the dedicated output client — a *separate* sequencer client from
/// the input one (the input handle is `SEQ_OPEN_INPUT` and owned by the
/// event thread's poll loop; sharing it would race the send path) — with
/// the writable, subscribable output port (`WRITE | SUBS_WRITE`, the same
/// capabilities aplaymidi-style senders use). Explicit-destination events
/// need no subscription, so nothing connects this port anywhere.
fn open_seq_output(api: &Api) -> Option<(SeqHandle, c_int)> {
    let handle = open_seq_client(api, SEQ_OPEN_OUTPUT)?;
    let _ = unsafe { (api.set_client_name)(handle, c"Hirari".as_ptr()) };
    let port = unsafe {
        (api.create_simple_port)(
            handle,
            c"Hirari Output".as_ptr(),
            PORT_CAP_WRITE | PORT_CAP_SUBS_WRITE,
            PORT_TYPE_MIDI_GENERIC | PORT_TYPE_APPLICATION,
        )
    };
    if port < 0 {
        unsafe { (api.close)(handle) };
        return None;
    }
    Some((handle, port))
}

struct MidiOutputState {
    seq: Option<OwnedSeq>,
    port: c_int,
}

static OUTPUT_STATE: Mutex<MidiOutputState> = Mutex::new(MidiOutputState {
    seq: None,
    port: -1,
});

fn lock_output() -> std::sync::MutexGuard<'static, MidiOutputState> {
    OUTPUT_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Lazily creates the output client/port on first send and reuses it for
/// the process lifetime (mirroring the input lifecycle, minus a stop:
/// there is no stop-output entry point, and the static holder is never
/// dropped). A failed creation leaves the state empty so the next send
/// retries; headless machines without a sequencer stay at `None`.
fn ensure_output_port(
    state: &mut MidiOutputState,
) -> Option<(&'static Api, SeqHandle, c_int)> {
    if state.seq.is_none() {
        let api = api().ok()?;
        let (handle, port) = open_seq_output(api)?;
        state.seq = Some(OwnedSeq { api, handle });
        state.port = port;
    }
    let seq = state.seq.as_ref()?;
    Some((seq.api, seq.handle, state.port))
}

/// The send path behind `hirari_core_midi_send_message`: encode, resolve
/// the addressed destination against a fresh writable-port enumeration
/// (macOS `destination == 0` → `false`), then deliver immediately.
fn send_message_bytes(unique_id: u32, data: &[u8]) -> bool {
    if data.is_empty() || data.len() > MAX_PACKET_BYTES {
        return false;
    }
    let Some(encoded) = encode_seq_event(data) else {
        return false;
    };
    let Some(dest) = decode_destination(unique_id) else {
        return false;
    };
    let mut state = lock_output();
    let Some((api, handle, port)) = ensure_output_port(&mut state) else {
        return false;
    };
    if !(0..=0xff).contains(&port) {
        return false;
    }
    let my_client = unsafe { (api.client_id)(handle) };
    let ports = enumerate_ports(api, handle, my_client);
    if !ports.iter().any(|candidate| candidate.addr == dest && candidate.writable) {
        return false;
    }
    let mut event = build_seq_event(&encoded, port as u8, dest, data.as_ptr());
    (unsafe { (api.event_output_direct)(handle, &mut event) }) >= 0
}

fn process_event(event: *mut SeqEvent) -> bool {
    // Returns true when an announce event asks for a subscription rescan.
    if event.is_null() {
        return false;
    }
    let current = unsafe { &*event };
    if (EVENT_CLIENT_START..=EVENT_PORT_CHANGE).contains(&current.event_type) {
        return true;
    }
    let sysex_bytes: Vec<u8> = if current.event_type == EVENT_SYSEX {
        // `snd_seq_ev_ext_t` is packed: len (u32) at 0, ptr at offset 4.
        let len = u32::from_le_bytes(current.data[0..4].try_into().unwrap_or([0; 4])) as usize;
        let data_ptr =
            unsafe { (current.data.as_ptr().add(4) as *const usize).read_unaligned() as *const u8 };
        if data_ptr.is_null() || len == 0 || len > 4096 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(data_ptr, len) }.to_vec()
        }
    } else {
        Vec::new()
    };
    let sysex = (current.event_type == EVENT_SYSEX).then_some(sysex_bytes.as_slice());
    let source = encode_source(current.source.client, current.source.port);
    let host_time = monotonic_now_ns();
    for packet in decode_seq_event(current.event_type, current.flags, &current.data, sysex) {
        // External-sync tap (phase-1 wiring completed at landing): the
        // packet is still queued unchanged below, so note input is
        // unaffected; the follower ignores everything until configured.
        // Tagged with the encoded ALSA source address (the same
        // `source_unique_id` space the send side addresses), so a
        // MidiPort-configured follower only chases its configured port.
        crate::sync_transport::feed_external_sync_from_host_sourced(
            &packet,
            host_time / 1_000,
            Some(source as u32),
        );
        push_event(source, host_time, packet);
    }
    false
}

fn event_thread(owned: OwnedSeq, my_port: c_int, stop: Arc<AtomicBool>) {
    // `owned` owns the sequencer handle and closes it on drop, at thread
    // exit — the same teardown point as CoreMIDI's stop.
    let api = owned.api;
    let handle = owned.handle;
    let my_client = unsafe { (api.client_id)(handle) };
    if my_client < 0 || my_port < 0 {
        return;
    }
    let mut subscribed: HashSet<SeqAddr> = HashSet::new();
    scan_and_subscribe(api, handle, my_client, my_port, &mut subscribed);
    let mut descriptors: Vec<libc::pollfd> = Vec::new();
    while !stop.load(Ordering::Acquire) {
        let count = unsafe { (api.poll_descriptors_count)(handle, SEQ_POLLIN) };
        if count <= 0 {
            std::thread::sleep(std::time::Duration::from_millis(POLL_TIMEOUT_MS as u64));
            scan_and_subscribe(api, handle, my_client, my_port, &mut subscribed);
            continue;
        }
        descriptors.clear();
        descriptors.resize_with(count as usize, || libc::pollfd {
            fd: -1,
            events: 0,
            revents: 0,
        });
        let filled = unsafe {
            (api.poll_descriptors)(
                handle,
                descriptors.as_mut_ptr(),
                count as c_uint,
                SEQ_POLLIN,
            )
        };
        if filled <= 0 {
            std::thread::sleep(std::time::Duration::from_millis(POLL_TIMEOUT_MS as u64));
            scan_and_subscribe(api, handle, my_client, my_port, &mut subscribed);
            continue;
        }
        let ready = unsafe {
            libc::poll(
                descriptors.as_mut_ptr(),
                filled as libc::nfds_t,
                POLL_TIMEOUT_MS,
            )
        };
        let mut needs_scan = ready <= 0;
        if ready > 0 {
            for _ in 0..MAX_EVENTS_PER_WAKEUP {
                let mut event: *mut SeqEvent = ptr::null_mut();
                // `snd_seq_event_input` returns 1 when it hands back an
                // event, 0 when none is pending, and a negative errno on
                // failure — breaking on any nonzero code would discard
                // every event (live-verified against the builder's
                // sequencer while testing the send path below).
                if unsafe { (api.event_input)(handle, &mut event) } < 0 || event.is_null() {
                    break;
                }
                needs_scan |= process_event(event);
                unsafe { (api.free_event)(event) };
            }
        }
        if needs_scan {
            scan_and_subscribe(api, handle, my_client, my_port, &mut subscribed);
        }
    }
}

fn monotonic_ns(tv_sec: i64, tv_nsec: i64) -> u64 {
    if tv_sec < 0 || tv_nsec < 0 {
        return 0;
    }
    (tv_sec as u64).saturating_mul(1_000_000_000) + tv_nsec as u64
}

fn monotonic_now_ns() -> u64 {
    let mut timespec = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timespec) } != 0 {
        return 0;
    }
    monotonic_ns(timespec.tv_sec, timespec.tv_nsec)
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_list_devices_json() -> *mut c_char {
    let mut json = String::from("[");
    let Ok(api) = api() else {
        json.push(']');
        return into_c_string(json);
    };
    let Some(handle) = open_seq_client(api, SEQ_OPEN_INPUT) else {
        json.push(']');
        return into_c_string(json);
    };
    let my_client = unsafe { (api.client_id)(handle) };
    let ports = enumerate_ports(api, handle, my_client);
    unsafe { (api.close)(handle) };
    // One entry per direction endpoint, like the macOS source/destination
    // lists; a duplex ALSA port therefore appears twice.
    let mut first = true;
    let mut input_index = 0usize;
    let mut output_index = 0usize;
    for port in &ports {
        let name = if !port.name.is_empty() {
            port.name.clone()
        } else if !port.client_name.is_empty() {
            port.client_name.clone()
        } else {
            format!("{}:{}", port.addr.client, port.addr.port)
        };
        let unique_id = encode_source(port.addr.client, port.addr.port);
        let directions: [(&str, bool, &mut usize); 2] = [
            ("input", port.readable, &mut input_index),
            ("output", port.writable, &mut output_index),
        ];
        for (direction, present, index) in directions {
            if !present {
                continue;
            }
            if !first {
                json.push(',');
            }
            first = false;
            json.push_str(&format!(
                "{{\"id\":\"alsa:{unique_id}:{direction}\",\"name\":"
            ));
            append_json_string(&mut json, &name);
            json.push_str(&format!(
                ",\"direction\":\"{direction}\",\"index\":{index}}}"
            ));
            *index += 1;
        }
    }
    json.push(']');
    into_c_string(json)
}

/// # Safety
/// `data` must be valid for reads of `size` bytes, or null. Mirrors the
/// macOS host's signature and gates: null, empty, and over-256-byte
/// packets are rejected before the destination is even resolved.
#[no_mangle]
pub unsafe extern "C" fn hirari_core_midi_send_message(
    unique_id: u32,
    data: *const u8,
    size: usize,
) -> bool {
    if data.is_null() || size == 0 || size > MAX_PACKET_BYTES {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, size) };
    send_message_bytes(unique_id, bytes)
}

/// Retires the stored event thread when it has already finished (it
/// exited at once, e.g. `my_client < 0` in `event_thread`, or it
/// panicked), following the `poll_project_load` precedent of checking
/// `is_finished` before trusting the stored handle. Joining is safe
/// under the input lock here: a finished thread no longer touches the
/// state, so the join returns immediately instead of deadlocking on
/// `push_event`. Returns true when a finished thread was retired; a
/// still-running thread is left untouched.
fn retire_finished_input_thread(state: &mut MidiInputState) -> bool {
    let finished = state
        .thread
        .as_ref()
        .is_some_and(|thread| thread.is_finished());
    if !finished {
        return false;
    }
    if let Some(stop) = state.stop.take() {
        stop.store(true, Ordering::Release);
    }
    if let Some(thread) = state.thread.take() {
        let _ = thread.join();
    }
    true
}

/// The start state machine behind `hirari_core_midi_start_input`, with
/// the spawn step injected so tests can drive it without ALSA: retire a
/// finished thread, report success without respawning when one is still
/// running, otherwise spawn and store the new thread. The queue is
/// never cleared here (only `stop_input` clears it).
fn start_input_locked<F>(state: &mut MidiInputState, spawn: F) -> bool
where
    F: FnOnce() -> Option<(JoinHandle<()>, Arc<AtomicBool>)>,
{
    retire_finished_input_thread(state);
    if state.thread.is_some() {
        return true;
    }
    match spawn() {
        Some((thread, stop)) => {
            state.thread = Some(thread);
            state.stop = Some(stop);
            true
        }
        None => false,
    }
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_start_input() -> bool {
    let mut state = lock_input();
    start_input_locked(&mut state, || {
        let api = api().ok()?;
        let (handle, port) = open_seq(api)?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let owned = OwnedSeq { api, handle };
        std::thread::Builder::new()
            .name("hirari-alsa-midi".to_owned())
            .spawn(move || event_thread(owned, port, thread_stop))
            .ok()
            .map(|thread| (thread, stop))
    })
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_stop_input() {
    let (thread, stop) = {
        let mut state = lock_input();
        state.queue.clear();
        (state.thread.take(), state.stop.take())
    };
    if let Some(stop) = stop {
        stop.store(true, Ordering::Release);
    }
    if let Some(thread) = thread {
        let _ = thread.join();
    }
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_poll_input_json() -> *mut c_char {
    let mut state = lock_input();
    into_c_string(poll_json_from_queue(&mut state.queue))
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_host_time_now() -> u64 {
    monotonic_now_ns()
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_host_time_delta_samples(
    start: u64,
    event: u64,
    sample_rate: f64,
) -> u64 {
    if event <= start || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return 0;
    }
    // Host times are CLOCK_MONOTONIC nanoseconds on Linux (see the
    // module docs), so elapsed frames are a plain ns-to-samples scale.
    let frames = (event - start) as f64 * sample_rate / 1_000_000_000.0;
    if !frames.is_finite() || frames <= 0.0 || frames >= u64::MAX as f64 {
        return 0;
    }
    (frames + 0.5) as u64
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_dropped_input_events() -> u64 {
    DROPPED_INPUT_EVENTS.load(Ordering::Relaxed)
}

/// # Safety
/// `value` must be null or a pointer returned by one of this module's string
/// getters, and must not be used again after this call.
#[no_mangle]
pub unsafe extern "C" fn hirari_core_midi_string_free(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

fn into_c_string(value: String) -> *mut c_char {
    match CString::new(value) {
        Ok(value) => value.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(source: i32, host_time: u64, data: &[u8]) -> MidiInputEvent {
        MidiInputEvent {
            source,
            host_time,
            data: data.to_vec(),
        }
    }

    #[test]
    fn queue_bound_drops_incoming_and_counts() {
        let mut queue = VecDeque::new();
        let dropped = AtomicU64::new(0);
        for index in 0..MAX_QUEUED_EVENTS {
            push_bounded(
                &mut queue,
                &dropped,
                event(1, index as u64, &[0x90, 60, 100]),
            );
        }
        assert_eq!(queue.len(), MAX_QUEUED_EVENTS);
        assert_eq!(dropped.load(Ordering::Relaxed), 0);
        // Full queue: the incoming packet is dropped (macOS policy),
        // the queued head is untouched.
        push_bounded(&mut queue, &dropped, event(1, 9_999, &[0x80, 60, 0]));
        assert_eq!(queue.len(), MAX_QUEUED_EVENTS);
        assert_eq!(dropped.load(Ordering::Relaxed), 1);
        assert_eq!(queue.front().map(|front| front.host_time), Some(0));
        // Over-long packets are dropped and counted; empty ones are not.
        push_bounded(
            &mut queue,
            &dropped,
            event(1, 1, &vec![0xf0; MAX_PACKET_BYTES + 1]),
        );
        push_bounded(&mut queue, &dropped, event(1, 1, &[]));
        assert_eq!(dropped.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn poll_json_shape_round_trip() {
        let mut queue = VecDeque::new();
        push_bounded(
            &mut queue,
            &AtomicU64::new(0),
            event(258, 1_000, &[0x90, 0x3c, 0x5a]),
        );
        push_bounded(
            &mut queue,
            &AtomicU64::new(0),
            event(258, 1_250, &[0x80, 0x3c, 0x00]),
        );
        let json = poll_json_from_queue(&mut queue);
        assert!(queue.is_empty());
        assert_eq!(
            json,
            "[{\"source_unique_id\":258,\"host_time\":1000,\"data_hex\":\"903c5a\"},\
             {\"source_unique_id\":258,\"host_time\":1250,\"data_hex\":\"803c00\"}]"
        );
        let parsed: Vec<serde_json::Value> =
            serde_json::from_str(&json).expect("poll JSON must parse");
        assert_eq!(parsed[0]["source_unique_id"], 258);
        assert_eq!(parsed[0]["host_time"], 1000);
        assert_eq!(parsed[0]["data_hex"], "903c5a");
        assert_eq!(poll_json_from_queue(&mut queue), "[]");
    }

    #[test]
    fn decode_note_and_pressure_events() {
        assert_eq!(
            decode_seq_event(EVENT_NOTEON, 0, &note_data(9, 60, 90, 0), None),
            vec![vec![0x99, 60, 90]]
        );
        assert_eq!(
            decode_seq_event(EVENT_NOTEOFF, 0, &note_data(0, 60, 0, 40), None),
            vec![vec![0x80, 60, 40]]
        );
        assert_eq!(
            decode_seq_event(EVENT_NOTE, 0, &note_data(0, 60, 90, 0), None),
            vec![vec![0x90, 60, 90]]
        );
        assert_eq!(
            decode_seq_event(EVENT_KEYPRESS, 0, &note_data(2, 60, 33, 0), None),
            vec![vec![0xa2, 60, 33]]
        );
    }

    #[test]
    fn decode_controller_family() {
        assert_eq!(
            decode_seq_event(EVENT_CONTROLLER, 0, &ctrl_data(1, 7, 100), None),
            vec![vec![0xb1, 7, 100]]
        );
        assert_eq!(
            decode_seq_event(EVENT_PGMCHANGE, 0, &ctrl_data(3, 0, 42), None),
            vec![vec![0xc3, 42]]
        );
        assert_eq!(
            decode_seq_event(EVENT_CHANPRESS, 0, &ctrl_data(0, 0, 77), None),
            vec![vec![0xd0, 77]]
        );
        // 14-bit control: MSB on the controller, LSB on controller + 32.
        assert_eq!(
            decode_seq_event(EVENT_CONTROL14, 0, &ctrl_data(0, 1, (64 << 7) | 32), None),
            vec![vec![0xb0, 1, 64], vec![0xb0, 33, 32]]
        );
    }

    #[test]
    fn decode_pitchbend_centres_and_clamps() {
        assert_eq!(
            decode_seq_event(EVENT_PITCHBEND, 0, &ctrl_data(0, 0, 0), None),
            vec![vec![0xe0, 0x00, 0x40]]
        );
        assert_eq!(
            decode_seq_event(EVENT_PITCHBEND, 0, &ctrl_data(0, 0, 8191), None),
            vec![vec![0xe0, 0x7f, 0x7f]]
        );
        assert_eq!(
            decode_seq_event(EVENT_PITCHBEND, 0, &ctrl_data(0, 0, -8192), None),
            vec![vec![0xe0, 0x00, 0x00]]
        );
        assert_eq!(
            decode_seq_event(EVENT_PITCHBEND, 0, &ctrl_data(0, 0, 99_000), None),
            vec![vec![0xe0, 0x7f, 0x7f]]
        );
    }

    #[test]
    fn decode_system_and_sysex_events() {
        assert_eq!(
            decode_seq_event(EVENT_CLOCK, 0, &ctrl_data(0, 0, 0), None),
            vec![vec![0xf8]]
        );
        assert_eq!(
            decode_seq_event(EVENT_START, 0, &ctrl_data(0, 0, 0), None),
            vec![vec![0xfa]]
        );
        assert_eq!(
            decode_seq_event(EVENT_STOP, 0, &ctrl_data(0, 0, 0), None),
            vec![vec![0xfc]]
        );
        assert_eq!(
            decode_seq_event(EVENT_SYSEX, 0, &[0u8; 12], Some(&[0xf0, 0x7e, 0xf7])),
            vec![vec![0xf0, 0x7e, 0xf7]]
        );
        assert!(decode_seq_event(EVENT_SYSEX, 0, &[0u8; 12], None).is_empty());
        // Announce and unknown types never reach the queue.
        assert!(decode_seq_event(EVENT_CLIENT_START, 0, &[0u8; 12], None).is_empty());
        assert!(decode_seq_event(255, 0, &[0u8; 12], None).is_empty());
        // UMP packets are not converted (documented follow-up).
        assert!(
            decode_seq_event(EVENT_NOTEON, EVENT_FLAG_UMP, &note_data(0, 60, 90, 0), None)
                .is_empty()
        );
    }

    #[test]
    fn source_encoding_round_trips() {
        for (client, port) in [(0u8, 0u8), (14, 0), (128, 3), (254, 255)] {
            assert_eq!(decode_source(encode_source(client, port)), (client, port));
        }
        assert!(encode_source(254, 255) > 0);
    }

    #[test]
    fn monotonic_ns_conversion() {
        assert_eq!(monotonic_ns(0, 0), 0);
        assert_eq!(monotonic_ns(2, 500), 2_000_000_500);
        assert_eq!(monotonic_ns(-1, 500), 0);
        assert_eq!(monotonic_ns(2, -1), 0);
    }

    #[test]
    fn host_time_delta_rejects_invalid_inputs() {
        assert_eq!(
            hirari_core_midi_host_time_delta_samples(10, 10, 48_000.0),
            0
        );
        assert_eq!(hirari_core_midi_host_time_delta_samples(10, 5, 48_000.0), 0);
        assert_eq!(hirari_core_midi_host_time_delta_samples(0, 10, f64::NAN), 0);
        assert_eq!(hirari_core_midi_host_time_delta_samples(0, 10, 0.0), 0);
    }

    #[test]
    fn host_time_delta_converts_nanoseconds() {
        // One second of nanoseconds at 48 kHz is exactly 48000 frames.
        assert_eq!(
            hirari_core_midi_host_time_delta_samples(1_000_000_000, 2_000_000_000, 48_000.0),
            48_000
        );
        assert_eq!(
            hirari_core_midi_host_time_delta_samples(0, 500_000_000, 48_000.0),
            24_000
        );
        // Sub-sample deltas round to zero (macOS rounds half up the same way).
        assert_eq!(hirari_core_midi_host_time_delta_samples(0, 1, 48_000.0), 0);
    }

    #[test]
    fn host_time_now_is_not_zero() {
        assert!(hirari_core_midi_host_time_now() > 0);
    }

    #[test]
    fn encode_channel_messages() {
        let encoded = encode_seq_event(&[0x99, 60, 90]).expect("note-on must encode");
        assert_eq!(encoded.event_type, EVENT_NOTEON);
        assert_eq!(&encoded.data[0..4], &[9, 60, 90, 0]);

        // Note-off velocity lands in both note fields (the input decoder
        // reads the off-velocity field).
        let encoded = encode_seq_event(&[0x81, 60, 40]).expect("note-off must encode");
        assert_eq!(encoded.event_type, EVENT_NOTEOFF);
        assert_eq!(&encoded.data[0..4], &[1, 60, 40, 40]);

        let encoded = encode_seq_event(&[0xa2, 60, 33]).expect("key pressure must encode");
        assert_eq!(encoded.event_type, EVENT_KEYPRESS);
        assert_eq!(&encoded.data[0..3], &[2, 60, 33]);

        let encoded = encode_seq_event(&[0xb1, 7, 100]).expect("controller must encode");
        assert_eq!(encoded.event_type, EVENT_CONTROLLER);
        assert_eq!(encoded.data[0], 1);
        assert_eq!(ctrl_param(&encoded.data), 7);
        assert_eq!(ctrl_value(&encoded.data), 100);

        let encoded = encode_seq_event(&[0xc3, 42]).expect("program change must encode");
        assert_eq!(encoded.event_type, EVENT_PGMCHANGE);
        assert_eq!(ctrl_value(&encoded.data), 42);

        let encoded = encode_seq_event(&[0xd0, 77]).expect("channel pressure must encode");
        assert_eq!(encoded.event_type, EVENT_CHANPRESS);
        assert_eq!(ctrl_value(&encoded.data), 77);

        // Pitch bend is recentred from the 0..=0x3fff wheel encoding.
        for (bytes, value) in [
            (&[0xe0, 0x00, 0x40][..], 0),
            (&[0xe0, 0x7f, 0x7f][..], 8191),
            (&[0xe0, 0x00, 0x00][..], -8192),
        ] {
            let encoded = encode_seq_event(bytes).expect("pitch bend must encode");
            assert_eq!(encoded.event_type, EVENT_PITCHBEND);
            assert_eq!(ctrl_value(&encoded.data), value);
        }
    }

    #[test]
    fn encode_system_messages() {
        for (bytes, event_type) in [
            (&[0xf8][..], EVENT_CLOCK),
            (&[0xfa][..], EVENT_START),
            (&[0xfb][..], EVENT_CONTINUE),
            (&[0xfc][..], EVENT_STOP),
            (&[0xf6][..], EVENT_TUNE_REQUEST),
            (&[0xfe][..], EVENT_SENSING),
            (&[0xff][..], EVENT_RESET),
        ] {
            let encoded = encode_seq_event(bytes).expect("system realtime must encode");
            assert_eq!(encoded.event_type, event_type);
        }
        let encoded = encode_seq_event(&[0xf1, 5]).expect("quarter frame must encode");
        assert_eq!(encoded.event_type, EVENT_QFRAME);
        assert_eq!(ctrl_value(&encoded.data), 5);

        let encoded = encode_seq_event(&[0xf2, 0x01, 0x02]).expect("song position must encode");
        assert_eq!(encoded.event_type, EVENT_SONGPOS);
        assert_eq!(ctrl_value(&encoded.data), 1 | (2 << 7));

        let encoded = encode_seq_event(&[0xf3, 9]).expect("song select must encode");
        assert_eq!(encoded.event_type, EVENT_SONGSEL);
        assert_eq!(ctrl_value(&encoded.data), 9);
    }

    #[test]
    fn encode_sysex_and_build_event() {
        // MMC Play, as produced by the external-sync encoder.
        let sysex = [0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7];
        let encoded = encode_seq_event(&sysex).expect("framed SysEx must encode");
        assert_eq!(encoded.event_type, EVENT_SYSEX);
        assert_eq!(
            u32::from_le_bytes(encoded.data[0..4].try_into().unwrap()),
            sysex.len() as u32
        );

        let dest = SeqAddr {
            client: 14,
            port: 2,
        };
        let event = build_seq_event(&encoded, 3, dest, sysex.as_ptr());
        assert_eq!(event.event_type, EVENT_SYSEX);
        assert_eq!(event.flags, EVENT_LENGTH_VARIABLE);
        assert_eq!(event.queue, QUEUE_DIRECT);
        assert_eq!(event.source.port, 3);
        assert_eq!(event.dest, dest);
        assert_eq!(
            u32::from_le_bytes(event.data[0..4].try_into().unwrap()),
            sysex.len() as u32
        );
        let ext_ptr =
            unsafe { (event.data.as_ptr().add(4) as *const usize).read_unaligned() };
        assert_eq!(ext_ptr, sysex.as_ptr() as usize);

        // Fixed events carry no variable-length flag or external pointer.
        let note = encode_seq_event(&[0x90, 60, 100]).expect("note-on must encode");
        let event = build_seq_event(&note, 3, dest, ptr::null());
        assert_eq!(event.flags, EVENT_LENGTH_FIXED);
        assert_eq!(event.queue, QUEUE_DIRECT);
        assert_eq!(&event.data[0..3], &[0, 60, 100]);
    }

    #[test]
    fn encode_rejects_unrepresentable_packets() {
        assert!(encode_seq_event(&[]).is_none());
        // Wrong lengths for the status byte.
        assert!(encode_seq_event(&[0x90, 60]).is_none());
        assert!(encode_seq_event(&[0x90, 60, 100, 0]).is_none());
        assert!(encode_seq_event(&[0xc0]).is_none());
        assert!(encode_seq_event(&[0xf8, 0]).is_none());
        // Data bytes must be 7-bit.
        assert!(encode_seq_event(&[0x90, 60, 0x80]).is_none());
        // Running status has no status byte to type the event.
        assert!(encode_seq_event(&[0x3c, 60, 100]).is_none());
        // Undefined system statuses.
        assert!(encode_seq_event(&[0xf4]).is_none());
        assert!(encode_seq_event(&[0xf7]).is_none());
        // SysEx framing: terminator required, interior must be 7-bit.
        assert!(encode_seq_event(&[0xf0, 0x7f]).is_none());
        assert!(encode_seq_event(&[0xf0, 0x80, 0xf7]).is_none());
    }

    #[test]
    fn encode_then_decode_round_trips() {
        let messages: [&[u8]; 11] = [
            &[0x90, 60, 0],
            &[0x80, 60, 40],
            &[0xa2, 60, 33],
            &[0xb1, 7, 100],
            &[0xc3, 42],
            &[0xd0, 77],
            &[0xe0, 0x00, 0x40],
            &[0xf1, 5],
            &[0xf2, 0x01, 0x02],
            &[0xf8],
            &[0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7],
        ];
        for message in messages {
            let encoded = encode_seq_event(message).expect("test message must encode");
            let sysex = (encoded.event_type == EVENT_SYSEX).then_some(message);
            let decoded = decode_seq_event(encoded.event_type, 0, &encoded.data, sysex);
            assert_eq!(decoded, vec![message.to_vec()], "round trip: {message:02x?}");
        }
    }

    #[test]
    fn destination_decoding_matches_source_encoding() {
        for (client, port) in [(0u8, 0u8), (14, 0), (128, 3), (254, 255)] {
            assert_eq!(
                decode_destination(encode_source(client, port) as u32),
                Some(SeqAddr { client, port })
            );
        }
        assert_eq!(decode_destination(0x1_0000), None);
    }

    #[test]
    fn send_gate_rejects_invalid_packets_and_unknown_destinations() {
        // C ABI gates (mirror macOS): null, empty, and oversize packets.
        assert!(!unsafe { hirari_core_midi_send_message(0, ptr::null(), 3) });
        assert!(!unsafe {
            hirari_core_midi_send_message(0, [0x90, 60, 100].as_ptr(), 0)
        });
        let oversize = vec![0xf0u8; MAX_PACKET_BYTES + 1];
        assert!(!unsafe {
            hirari_core_midi_send_message(0, oversize.as_ptr(), oversize.len())
        });

        // Malformed packets never reach the device layer.
        assert!(!send_message_bytes(0, &[]));
        assert!(!send_message_bytes(0, &[0x90, 60]));

        // 254:254 is the reserved ALSA broadcast address, never a
        // writable destination port, so the send must fail with `false`
        // whether or not a sequencer device exists (headless degradation).
        let broadcast = encode_source(254, 254) as u32;
        assert!(!send_message_bytes(broadcast, &[0x90, 60, 100]));
        assert!(!send_message_bytes(
            broadcast,
            &[0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7]
        ));
    }

    fn wait_thread_finished(state: &MidiInputState) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !state
            .thread
            .as_ref()
            .is_some_and(|thread| thread.is_finished())
        {
            assert!(
                std::time::Instant::now() < deadline,
                "stored thread never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn local_input_state(thread: JoinHandle<()>) -> MidiInputState {
        MidiInputState {
            queue: VecDeque::new(),
            thread: Some(thread),
            stop: Some(Arc::new(AtomicBool::new(false))),
        }
    }

    /// A stub event thread that runs until `release` is set, so tests can
    /// keep a "running" thread (or a respawned one) alive deterministically.
    fn stub_thread(
        release: Arc<AtomicBool>,
    ) -> (JoinHandle<()>, Arc<AtomicBool>) {
        let thread = std::thread::spawn(move || {
            while !release.load(Ordering::Acquire) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        (thread, Arc::new(AtomicBool::new(false)))
    }

    fn release_and_join(state: &mut MidiInputState, release: &AtomicBool) {
        release.store(true, Ordering::Release);
        if let Some(thread) = state.thread.take() {
            let _ = thread.join();
        }
        state.stop.take();
    }

    #[test]
    fn finished_thread_is_retired_and_start_respawns() {
        let mut state = local_input_state(std::thread::spawn(|| {}));
        let finished_id = state.thread.as_ref().unwrap().thread().id();
        push_bounded(
            &mut state.queue,
            &AtomicU64::new(0),
            event(258, 1_000, &[0x90, 0x3c, 0x5a]),
        );
        wait_thread_finished(&state);

        let release = Arc::new(AtomicBool::new(false));
        let release_in_spawn = Arc::clone(&release);
        let spawns = Arc::new(AtomicU64::new(0));
        let spawns_in_spawn = Arc::clone(&spawns);
        assert!(start_input_locked(&mut state, move || {
            spawns_in_spawn.fetch_add(1, Ordering::SeqCst);
            Some(stub_thread(release_in_spawn))
        }));

        assert_eq!(spawns.load(Ordering::SeqCst), 1, "start must respawn once");
        let respawned_id = state.thread.as_ref().unwrap().thread().id();
        assert_ne!(respawned_id, finished_id, "finished thread was kept");
        assert!(state.stop.is_some());
        // Starting never clears the queue (only stop does).
        assert_eq!(state.queue.len(), 1);
        assert_eq!(
            poll_json_from_queue(&mut state.queue),
            "[{\"source_unique_id\":258,\"host_time\":1000,\"data_hex\":\"903c5a\"}]"
        );
        release_and_join(&mut state, &release);
    }

    #[test]
    fn panicked_thread_is_retired_and_a_failed_respawn_does_not_stick() {
        let mut state = local_input_state(std::thread::spawn(|| panic!("event thread died")));
        wait_thread_finished(&state);

        // The respawn attempt fails (no ALSA on this machine, say): the
        // finished thread must still be gone so the next start retries
        // instead of reporting the dead thread as running forever.
        assert!(!start_input_locked(&mut state, || None));
        assert!(state.thread.is_none());
        assert!(state.stop.is_none());

        let release = Arc::new(AtomicBool::new(false));
        let release_in_spawn = Arc::clone(&release);
        assert!(start_input_locked(&mut state, move || {
            Some(stub_thread(release_in_spawn))
        }));
        assert!(state.thread.is_some());
        release_and_join(&mut state, &release);
    }

    #[test]
    fn running_thread_is_kept_and_start_does_not_respawn() {
        let release = Arc::new(AtomicBool::new(false));
        let (thread, stop) = stub_thread(Arc::clone(&release));
        let running_id = thread.thread().id();
        let mut state = MidiInputState {
            queue: VecDeque::new(),
            thread: Some(thread),
            stop: Some(stop),
        };

        let spawns = Arc::new(AtomicU64::new(0));
        let spawns_in_spawn = Arc::clone(&spawns);
        assert!(start_input_locked(&mut state, move || {
            spawns_in_spawn.fetch_add(1, Ordering::SeqCst);
            None
        }));
        assert_eq!(spawns.load(Ordering::SeqCst), 0, "running thread must be kept");
        assert_eq!(
            state.thread.as_ref().unwrap().thread().id(),
            running_id
        );
        release_and_join(&mut state, &release);
    }

    #[test]
    fn start_input_retires_an_injected_finished_thread() {
        // The entry-point regression: a stored finished handle must never
        // make start_input report success with MIDI input dead. With no
        // sequencer available the start fails, but the stale handle is
        // cleared so a later start can respawn.
        let finished = std::thread::spawn(|| {});
        let finished_id = finished.thread().id();
        while !finished.is_finished() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        {
            let mut state = lock_input();
            state.queue.clear();
            state.thread = Some(finished);
            state.stop = Some(Arc::new(AtomicBool::new(false)));
        }

        let started = hirari_core_midi_start_input();
        let stored_id = {
            let state = lock_input();
            state.thread.as_ref().map(|thread| thread.thread().id())
        };
        if started {
            assert_ne!(
                stored_id,
                Some(finished_id),
                "start reported success for the already-finished thread"
            );
        } else {
            assert_eq!(
                stored_id, None,
                "failed start must clear the finished thread so a retry can respawn"
            );
        }
        hirari_core_midi_stop_input();
    }
}
