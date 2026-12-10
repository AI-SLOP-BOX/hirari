include!("sync_transport_mtc.rs");
include!("sync_transport_lock.rs");
#[derive(Debug, Clone, PartialEq)]
pub struct MidiClockMaster {
    pub preferences: MidiClockPreferences,
    pub destinations: Vec<MidiClockDestination>,
    pub running: bool,
    pub beat: f64,
}

impl MidiClockMaster {
    pub fn transport_start(&mut self, beat: f64) -> Result<Vec<Vec<u8>>, &'static str> {
        if !beat.is_finite() || beat < 0.0 {
            return Err("invalid MIDI clock position");
        }
        self.beat = beat;
        self.running = true;
        let mut messages = Vec::new();
        if self.preferences.follows_project_position {
            let spp = (beat * 4.0).round().clamp(0.0, 16_383.0) as u16;
            messages.push(vec![0xf2, (spp & 0x7f) as u8, ((spp >> 7) & 0x7f) as u8]);
        }
        messages.push(vec![if self.preferences.always_send_start || beat == 0.0 {
            0xfa
        } else {
            0xfb
        }]);
        Ok(messages)
    }

    pub fn transport_stop(&mut self) -> Vec<Vec<u8>> {
        self.running = false;
        vec![vec![0xfc]]
    }

    pub fn clock_pulse(&mut self) -> Option<Vec<u8>> {
        if !self.running && !self.preferences.send_clock_in_stop {
            return None;
        }
        if self.running {
            self.beat = (self.beat + 1.0 / 24.0).min(f64::MAX);
        }
        Some(vec![0xf8])
    }

    pub fn active_ports(&self) -> Vec<u32> {
        let mut ports: Vec<_> = self
            .destinations
            .iter()
            .filter(|destination| destination.enabled)
            .map(|destination| destination.port_id)
            .collect();
        ports.sort_unstable();
        ports
    }

    pub fn audit(&self) -> bool {
        self.beat.is_finite()
            && self.beat >= 0.0
            && self.destinations.len() <= 256
            && self
                .destinations
                .iter()
                .all(|destination| destination.port_id != 0)
            && self
                .destinations
                .iter()
                .enumerate()
                .all(|(index, destination)| {
                    self.destinations[..index]
                        .iter()
                        .all(|previous| previous.port_id != destination.port_id)
                })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidiClockFollower {
    pub running: bool,
    pub beat: f64,
    pub bpm: Option<f64>,
    pub locked: bool,
    pulse_count: u32,
    last_pulse_us: Option<u64>,
    smoothed_interval_us: Option<f64>,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub enum SystemLinkTransferBits {
    Bits16,
    Bits24,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct VstSystemLinkSettings {
    pub device_id: u32,
    pub device_name: String,
    pub active: bool,
    pub online: bool,
    pub asio_input: String,
    pub asio_output: String,
    pub data_only: bool,
    pub offset_samples: i32,
    pub transfer_bits: SystemLinkTransferBits,
    pub midi_inputs: u8,
    pub midi_outputs: u8,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub enum SystemLinkTransport {
    Stop,
    Play,
    Record,
    Locate,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SystemLinkTransportPacket {
    pub origin_id: u32,
    pub sequence: u64,
    pub command: SystemLinkTransport,
    pub sample_position: u64,
    pub sample_rate: u32,
    pub tempo_micros_bpm: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SystemLinkMidiPacket {
    pub origin_id: u32,
    pub port: u8,
    pub sample_position: u64,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SystemLinkPeer {
    pub id: u32,
    pub name: String,
    pub online: bool,
    pub sample_rate: u32,
    pub tempo_micros_bpm: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VstSystemLinkRuntime {
    pub settings: VstSystemLinkSettings,
    pub peers: std::collections::BTreeMap<u32, SystemLinkPeer>,
    pub clock_locked: bool,
    pub receiving: bool,
    pub sending: bool,
    pub transport: SystemLinkTransport,
    pub sample_position: u64,
    next_sequence: u64,
    received_sequences: std::collections::BTreeMap<u32, u64>,
}

impl VstSystemLinkSettings {
    pub fn to_json(&self) -> Result<String, String> {
        if !self.validate() {
            return Err("invalid VST System Link settings".into());
        }
        serde_json::to_string(self).map_err(|error| error.to_string())
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let settings: Self = serde_json::from_str(json).map_err(|error| error.to_string())?;
        if settings.validate() {
            Ok(settings)
        } else {
            Err("invalid VST System Link settings".into())
        }
    }

    pub fn validate(&self) -> bool {
        let valid_text =
            |value: &str| !value.trim().is_empty() && value.len() <= 256 && !value.contains('\0');
        self.device_id != 0
            && valid_text(&self.device_name)
            && valid_text(&self.asio_input)
            && valid_text(&self.asio_output)
            && self.offset_samples.unsigned_abs() <= 1_000_000
            && self.midi_inputs <= 16
            && self.midi_outputs <= 16
            && (!self.online || self.active)
    }

    pub fn runtime(self) -> Result<VstSystemLinkRuntime, String> {
        if !self.validate() {
            return Err("invalid VST System Link settings".into());
        }
        Ok(VstSystemLinkRuntime {
            settings: self,
            peers: std::collections::BTreeMap::new(),
            clock_locked: false,
            receiving: false,
            sending: false,
            transport: SystemLinkTransport::Stop,
            sample_position: 0,
            next_sequence: 1,
            received_sequences: std::collections::BTreeMap::new(),
        })
    }
}

impl VstSystemLinkRuntime {
    pub fn set_clock_locked(&mut self, locked: bool) {
        self.clock_locked = locked;
        if !locked {
            self.settings.online = false;
            self.receiving = false;
            self.sending = false;
        }
    }

    pub fn set_online(&mut self, online: bool) -> bool {
        if online && (!self.settings.active || !self.clock_locked) {
            return false;
        }
        self.settings.online = online;
        if !online {
            self.receiving = false;
            self.sending = false;
        }
        true
    }

    pub fn upsert_peer(&mut self, peer: SystemLinkPeer) -> bool {
        if peer.id == 0
            || peer.id == self.settings.device_id
            || peer.name.trim().is_empty()
            || peer.name.len() > 256
            || peer.name.contains('\0')
            || !(8_000..=384_000).contains(&peer.sample_rate)
            || !(1_000_000..=999_000_000).contains(&peer.tempo_micros_bpm)
        {
            return false;
        }
        if self.peers.values().any(|existing| {
            existing.id != peer.id && existing.name.eq_ignore_ascii_case(&peer.name)
        }) {
            return false;
        }
        if self.peers.len() >= 256 && !self.peers.contains_key(&peer.id) {
            return false;
        }
        self.peers.insert(peer.id, peer);
        self.receiving = true;
        true
    }

    pub fn send_transport(
        &mut self,
        command: SystemLinkTransport,
        sample_position: u64,
        sample_rate: u32,
        tempo_bpm: f64,
    ) -> Result<SystemLinkTransportPacket, String> {
        if !self.ready()
            || !(8_000..=384_000).contains(&sample_rate)
            || !tempo_bpm.is_finite()
            || !(1.0..=999.0).contains(&tempo_bpm)
        {
            return Err("VST System Link is not ready".into());
        }
        let packet = SystemLinkTransportPacket {
            origin_id: self.settings.device_id,
            sequence: self.next_sequence,
            command,
            sample_position,
            sample_rate,
            tempo_micros_bpm: (tempo_bpm * 1_000_000.0).round() as u64,
        };
        self.next_sequence = self
            .next_sequence
            .checked_add(1)
            .ok_or_else(|| "System Link sequence overflow".to_owned())?;
        self.transport = command;
        self.sample_position = apply_sample_offset(sample_position, self.settings.offset_samples);
        self.sending = true;
        Ok(packet)
    }

    pub fn receive_transport(&mut self, packet: SystemLinkTransportPacket) -> bool {
        if !self.ready()
            || packet.origin_id == self.settings.device_id
            || self.peers.get(&packet.origin_id).is_none_or(|peer| {
                !peer.online
                    || peer.sample_rate != packet.sample_rate
                    || peer.tempo_micros_bpm != packet.tempo_micros_bpm
            })
            || self
                .received_sequences
                .get(&packet.origin_id)
                .is_some_and(|sequence| packet.sequence <= *sequence)
        {
            return false;
        }
        self.received_sequences
            .insert(packet.origin_id, packet.sequence);
        self.transport = packet.command;
        self.sample_position =
            apply_sample_offset(packet.sample_position, self.settings.offset_samples);
        self.receiving = true;
        true
    }

    pub fn send_midi(
        &mut self,
        port: u8,
        sample_position: u64,
        bytes: &[u8],
    ) -> Option<SystemLinkMidiPacket> {
        if !self.ready() || port >= self.settings.midi_outputs || !valid_midi_message(bytes) {
            return None;
        }
        self.sending = true;
        Some(SystemLinkMidiPacket {
            origin_id: self.settings.device_id,
            port,
            sample_position: apply_sample_offset(sample_position, self.settings.offset_samples),
            bytes: bytes.to_vec(),
        })
    }

    pub fn receive_midi(&mut self, packet: &SystemLinkMidiPacket) -> bool {
        if !self.ready()
            || !self.peers.contains_key(&packet.origin_id)
            || packet.port >= self.settings.midi_inputs
            || !valid_midi_message(&packet.bytes)
        {
            return false;
        }
        self.receiving = true;
        true
    }

    pub fn self_test(&self) -> bool {
        self.ready()
            && self.receiving
            && self.sending
            && self.peers.values().any(|peer| peer.online)
    }

    fn ready(&self) -> bool {
        self.settings.active && self.settings.online && self.clock_locked
    }
}

fn apply_sample_offset(position: u64, offset: i32) -> u64 {
    if offset < 0 {
        position.saturating_sub(offset.unsigned_abs() as u64)
    } else {
        position.saturating_add(offset as u64)
    }
}

fn valid_midi_message(bytes: &[u8]) -> bool {
    (1..=1024).contains(&bytes.len())
        && bytes[0] & 0x80 != 0
        && bytes
            .iter()
            .skip(1)
            .all(|byte| *byte < 0x80 || bytes[0] == 0xf0)
        && (bytes[0] != 0xf0 || bytes.last() == Some(&0xf7))
}


impl Default for MidiClockFollower {
    fn default() -> Self {
        Self {
            running: false,
            beat: 0.0,
            bpm: None,
            locked: false,
            pulse_count: 0,
            last_pulse_us: None,
            smoothed_interval_us: None,
        }
    }
}

impl MidiClockFollower {
    pub fn start(&mut self) {
        self.running = true;
        self.beat = 0.0;
        self.reset_timing();
    }
    pub fn continue_playback(&mut self) {
        self.running = true;
        self.reset_timing();
    }
    pub fn stop(&mut self) {
        self.running = false;
        self.locked = false;
    }
    pub fn set_song_position_pointer(&mut self, lsb: u8, msb: u8) -> bool {
        if lsb > 0x7f || msb > 0x7f {
            return false;
        }
        let sixteenth_notes = u16::from(lsb) | (u16::from(msb) << 7);
        self.beat = f64::from(sixteenth_notes) / 4.0;
        true
    }

    pub fn pulse(&mut self, timestamp_us: u64) -> bool {
        if !self.running {
            return false;
        }
        if let Some(previous) = self.last_pulse_us {
            let interval = timestamp_us.saturating_sub(previous);
            if interval == 0 || interval > 2_000_000 {
                self.reset_timing();
                self.last_pulse_us = Some(timestamp_us);
                return false;
            }
            let smoothed = self
                .smoothed_interval_us
                .map(|old| old * 0.85 + interval as f64 * 0.15)
                .unwrap_or(interval as f64);
            self.smoothed_interval_us = Some(smoothed);
            self.bpm = Some(60_000_000.0 / (smoothed * 24.0));
        }
        self.last_pulse_us = Some(timestamp_us);
        self.pulse_count = self.pulse_count.saturating_add(1);
        self.beat = (self.beat + 1.0 / 24.0).min(f64::MAX);
        self.locked = self.pulse_count >= 24 && self.bpm.is_some();
        true
    }

    pub fn poll_timeout(&mut self, now_us: u64) -> bool {
        let timed_out = self
            .last_pulse_us
            .is_some_and(|last| now_us.saturating_sub(last) > 2_000_000);
        if timed_out {
            self.locked = false;
            self.running = false;
            self.reset_timing();
        }
        timed_out
    }

    fn reset_timing(&mut self) {
        self.pulse_count = 0;
        self.last_pulse_us = None;
        self.smoothed_interval_us = None;
        self.bpm = None;
        self.locked = false;
    }
}

/// One message recognized by [`ExternalSyncFollower::feed`]. Non-sync
/// bytes (notes, controllers, song select, sensing, …) produce no event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalSyncFeedEvent {
    ClockTick,
    Started,
    Continued,
    Stopped,
    SongPosition,
    MtcQuarterFrame { part: u8 },
    MtcTimecode(Timecode),
    Mmc(MmcCommand),
    MmcLocate(Timecode),
}

/// Coherent follower state a host/UI poll can render or drive the engine
/// from. `beat`/`bpm` are the MIDI Clock follower's smoothed estimates
/// (also mirrored in `MidiClock` protocol); `timecode` is the last fully
/// assembled MTC position regardless of lock state; `locked` follows the
/// existing semantics per protocol (24 clock pulses / timecode lock frames).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExternalSyncSnapshot {
    pub source: SyncSource,
    pub protocol: SyncProtocol,
    pub enabled: bool,
    pub running: bool,
    pub locked: bool,
    pub beat: f64,
    pub bpm: Option<f64>,
    pub timecode: Option<Timecode>,
    pub clock_ticks: u64,
}

/// Engine-ready external position, gated on sync lock. The follower never
/// writes the tempo map (that authority is the history-tracked tempo edit
/// at the playhead); the poller converts `samples` with the engine's own
/// `set_playhead` / `try_set_playing`, exactly like the existing MMC/MTC
/// JSON boundaries in `ui_core_compat`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExternalSyncTransportPosition {
    pub samples: u64,
    pub beat: Option<f64>,
    pub bpm: Option<f64>,
    pub timecode: Option<Timecode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExternalSyncPending {
    None,
    QuarterFrame,
    SongPositionLsb,
    SongPositionMsb(u8),
}

/// Cap for one buffered SysEx (MMC is 6 bytes, MMC Locate 13, MTC full
/// frame 10). Longer messages are drained and discarded, never buffered
/// without bound on a host input thread.
const MAX_EXTERNAL_SYNC_SYSEX_BYTES: usize = 64;

/// Byte-stream follower for incoming external sync. Hosts feed raw MIDI
/// packets (realtime bytes may be interleaved anywhere, including inside
/// SysEx and between Song Position bytes, per the MIDI spec) plus a
/// microsecond timestamp; note data is ignored without disturbing the
/// message assembly, and a disabled follower ignores everything.
#[derive(Debug, Clone, PartialEq)]
pub struct ExternalSyncFollower {
    controller: ExternalSyncController,
    clock: MidiClockFollower,
    mtc: MtcDecoder,
    timecode_lock: TimecodeLockEngine,
    sysex: Vec<u8>,
    sysex_overflow: bool,
    pending: ExternalSyncPending,
    ticks: u64,
    last_timecode: Option<Timecode>,
    last_timecode_us: Option<u64>,
}

fn external_sync_lock_engine(
    preferences: TimecodeLockPreferences,
) -> TimecodeLockEngine {
    TimecodeLockEngine::new(preferences).unwrap_or_else(|_| TimecodeLockEngine {
        preferences: TimecodeLockPreferences::default(),
        state: SyncLockState::Idle,
        detected_fps: None,
        current: None,
        consecutive_frames: 0,
        missing_frames: 0,
        last_frame_index: None,
        inhibit_until_ms: 0,
    })
}

fn decode_mtc_full_frame(bytes: &[u8]) -> Option<Timecode> {
    // Universal real-time MTC Full Frame: F0 7F <device> 01 01 <hh|rate> mm ss ff F7.
    if bytes.len() != 10
        || bytes[0] != 0xf0
        || bytes[1] != 0x7f
        || bytes[2] > 0x7f
        || bytes[3] != 0x01
        || bytes[4] != 0x01
        || bytes[9] != 0xf7
    {
        return None;
    }
    let fps = match (bytes[5] >> 5) & 0x03 {
        0 => 24,
        1 => 25,
        _ => 30,
    };
    let timecode = Timecode {
        hours: bytes[5] & 0x1f,
        minutes: bytes[6],
        seconds: bytes[7],
        frames: bytes[8],
        fps,
    };
    timecode.validate().ok()?;
    Some(timecode)
}

impl Default for ExternalSyncFollower {
    fn default() -> Self {
        Self::new(SyncSource::Internal, SyncProtocol::MidiClock, false)
    }
}

impl ExternalSyncFollower {
    pub fn new(source: SyncSource, protocol: SyncProtocol, enabled: bool) -> Self {
        Self::with_timecode_preferences(
            source,
            protocol,
            enabled,
            TimecodeLockPreferences::default(),
        )
    }

    pub fn with_timecode_preferences(
        source: SyncSource,
        protocol: SyncProtocol,
        enabled: bool,
        preferences: TimecodeLockPreferences,
    ) -> Self {
        Self {
            controller: ExternalSyncController {
                source,
                protocol,
                enabled,
                running: false,
                beat: 0.0,
                timecode: None,
            },
            clock: MidiClockFollower::default(),
            mtc: MtcDecoder::default(),
            timecode_lock: external_sync_lock_engine(preferences),
            sysex: Vec::new(),
            sysex_overflow: false,
            pending: ExternalSyncPending::None,
            ticks: 0,
            last_timecode: None,
            last_timecode_us: None,
        }
    }

    pub fn from_settings(settings: &SyncProjectSettings) -> Option<Self> {
        if !settings.validate() {
            return None;
        }
        Some(Self::with_timecode_preferences(
            settings.source,
            settings.protocol,
            settings.enabled,
            settings.timecode,
        ))
    }

    pub fn controller(&self) -> &ExternalSyncController {
        &self.controller
    }

    /// Mirrors `ExternalSyncController::select_source`/`configure`
    /// semantics; any reconfiguration drops partial message assembly and
    /// disabling stops the clock follower.
    pub fn configure(&mut self, source: SyncSource, protocol: SyncProtocol, enabled: bool) {
        self.controller.select_source(source);
        self.controller.configure(protocol, enabled);
        self.pending = ExternalSyncPending::None;
        self.sysex.clear();
        self.sysex_overflow = false;
        self.mtc.reset();
        if !enabled {
            self.clock.stop();
            self.ticks = 0;
        }
    }

    fn is_locked(&self) -> bool {
        match self.controller.protocol {
            SyncProtocol::MidiClock => self.clock.locked,
            SyncProtocol::Mtc | SyncProtocol::Ltc => {
                self.timecode_lock.state == SyncLockState::Locked
            }
        }
    }

    pub fn snapshot(&self) -> ExternalSyncSnapshot {
        ExternalSyncSnapshot {
            source: self.controller.source,
            protocol: self.controller.protocol,
            enabled: self.controller.enabled,
            running: self.controller.running,
            locked: self.is_locked(),
            beat: self.clock.beat,
            bpm: self.clock.bpm,
            timecode: self.last_timecode.or(self.controller.timecode),
            clock_ticks: self.ticks,
        }
    }

    /// Locked external position for the engine poll. `None` until the
    /// follower is enabled, running, and locked (24 clock pulses, or the
    /// configured consecutive MTC frames), so an acquiring follower tracks
    /// position in [`Self::snapshot`] without moving the engine playhead.
    pub fn transport_position(
        &self,
        sample_rate: f64,
        current_bpm: f64,
    ) -> Option<ExternalSyncTransportPosition> {
        if !self.controller.enabled || !self.controller.running || !self.is_locked() {
            return None;
        }
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return None;
        }
        match self.controller.protocol {
            SyncProtocol::MidiClock => {
                if !current_bpm.is_finite() || current_bpm <= 0.0 {
                    return None;
                }
                let samples = self.clock.beat * sample_rate * 60.0 / current_bpm;
                if !samples.is_finite() || samples < 0.0 {
                    return None;
                }
                Some(ExternalSyncTransportPosition {
                    samples: samples.min(u64::MAX as f64) as u64,
                    beat: Some(self.clock.beat),
                    bpm: self.clock.bpm,
                    timecode: None,
                })
            }
            SyncProtocol::Mtc | SyncProtocol::Ltc => {
                let timecode = self.last_timecode.or(self.controller.timecode)?;
                let samples =
                    timecode.frame_index() as f64 * sample_rate / f64::from(timecode.fps);
                if !samples.is_finite() || samples < 0.0 {
                    return None;
                }
                Some(ExternalSyncTransportPosition {
                    samples: samples.min(u64::MAX as f64) as u64,
                    beat: None,
                    bpm: None,
                    timecode: Some(timecode),
                })
            }
        }
    }

    /// Clock-gap / MTC-dropout handling for host polls. Returns true when
    /// the timeout dropped a running follower (engine playing should stop).
    pub fn poll_timeout(&mut self, now_us: u64) -> bool {
        match self.controller.protocol {
            SyncProtocol::MidiClock => {
                let timed_out = self.clock.poll_timeout(now_us);
                if timed_out {
                    self.controller.running = false;
                }
                timed_out
            }
            SyncProtocol::Mtc | SyncProtocol::Ltc => {
                if !self.controller.running {
                    return false;
                }
                let Some(last) = self.last_timecode_us else {
                    return false;
                };
                if now_us.saturating_sub(last) <= 2_000_000 {
                    return false;
                }
                let missing = self
                    .timecode_lock
                    .preferences
                    .drop_out_frames
                    .saturating_add(1);
                self.timecode_lock
                    .report_missing_frames(missing, now_us / 1_000);
                self.controller.running = false;
                self.last_timecode_us = None;
                true
            }
        }
    }

    /// Feeds one host packet (or any stream slice; `timestamp_us` applies
    /// to the slice) and returns the sync messages it completed. Never
    /// fails and never touches the note queue: unrecognized bytes are
    /// ignored and a disabled follower returns an empty vec.
    pub fn feed(
        &mut self,
        bytes: &[u8],
        timestamp_us: u64,
    ) -> Vec<ExternalSyncFeedEvent> {
        let mut events = Vec::new();
        if !self.controller.enabled {
            return events;
        }
        for &byte in bytes {
            self.feed_byte(byte, timestamp_us, &mut events);
        }
        events
    }

    fn feed_byte(
        &mut self,
        byte: u8,
        timestamp_us: u64,
        events: &mut Vec<ExternalSyncFeedEvent>,
    ) {
        // System realtime bytes may appear anywhere — inside SysEx and
        // between Song Position / quarter-frame bytes — without
        // disturbing assembly.
        match byte {
            0xf8 => {
                self.on_clock_tick(timestamp_us, events);
                return;
            }
            0xfa => {
                self.on_start(events);
                return;
            }
            0xfb => {
                self.on_continue(events);
                return;
            }
            0xfc => {
                self.on_stop(events);
                return;
            }
            // Undefined realtime, active sensing, and system reset are
            // not transport sync; ignore them like note bytes.
            0xf9 | 0xfd | 0xfe | 0xff => return,
            _ => {}
        }
        if !self.sysex.is_empty() {
            if byte == 0xf7 {
                let mut complete = std::mem::take(&mut self.sysex);
                complete.push(0xf7);
                let overflow = std::mem::replace(&mut self.sysex_overflow, false);
                if !overflow {
                    self.on_sysex(&complete, timestamp_us, events);
                }
                return;
            }
            if byte < 0x80 {
                if !self.sysex_overflow && self.sysex.len() < MAX_EXTERNAL_SYNC_SYSEX_BYTES {
                    self.sysex.push(byte);
                } else {
                    self.sysex_overflow = true;
                }
                return;
            }
            // A non-realtime status byte aborts SysEx, then starts its
            // own message below.
            self.sysex.clear();
            self.sysex_overflow = false;
        }
        match byte {
            0xf0 => {
                self.pending = ExternalSyncPending::None;
                self.sysex.push(0xf0);
                self.sysex_overflow = false;
            }
            0xf1 => self.pending = ExternalSyncPending::QuarterFrame,
            0xf2 => self.pending = ExternalSyncPending::SongPositionLsb,
            // Channel voice, song select, tune request, undefined common,
            // and a standalone 0xF7 outside SysEx never feed the follower.
            0x80..=0xef | 0xf3..=0xf7 => self.pending = ExternalSyncPending::None,
            _ => self.on_data_byte(byte, timestamp_us, events),
        }
    }

    fn on_data_byte(
        &mut self,
        byte: u8,
        timestamp_us: u64,
        events: &mut Vec<ExternalSyncFeedEvent>,
    ) {
        match self.pending {
            ExternalSyncPending::None => {}
            ExternalSyncPending::QuarterFrame => {
                self.pending = ExternalSyncPending::None;
                if matches!(
                    self.controller.protocol,
                    SyncProtocol::Mtc | SyncProtocol::Ltc
                ) {
                    let part = byte >> 4;
                    match self.mtc.push(byte) {
                        Ok(Some(timecode)) => self.on_timecode(timecode, timestamp_us, events),
                        Ok(None) => events.push(ExternalSyncFeedEvent::MtcQuarterFrame { part }),
                        // Invalid assembled timecode: decoder already reset.
                        Err(_) => {}
                    }
                }
            }
            ExternalSyncPending::SongPositionLsb => {
                self.pending = ExternalSyncPending::SongPositionMsb(byte);
            }
            ExternalSyncPending::SongPositionMsb(lsb) => {
                self.pending = ExternalSyncPending::None;
                if self.controller.protocol == SyncProtocol::MidiClock
                    && self.clock.set_song_position_pointer(lsb, byte)
                {
                    self.controller.beat = self.clock.beat;
                    events.push(ExternalSyncFeedEvent::SongPosition);
                }
            }
        }
    }

    fn on_clock_tick(&mut self, timestamp_us: u64, events: &mut Vec<ExternalSyncFeedEvent>) {
        if self.controller.protocol != SyncProtocol::MidiClock {
            return;
        }
        if self.clock.pulse(timestamp_us) {
            self.ticks = self.ticks.saturating_add(1);
            self.controller.beat = self.clock.beat;
            self.controller.running = true;
            events.push(ExternalSyncFeedEvent::ClockTick);
        }
    }

    fn on_start(&mut self, events: &mut Vec<ExternalSyncFeedEvent>) {
        if self.controller.protocol == SyncProtocol::MidiClock {
            self.clock.start();
            self.ticks = 0;
            self.controller.beat = 0.0;
        }
        self.controller.running = true;
        events.push(ExternalSyncFeedEvent::Started);
    }

    fn on_continue(&mut self, events: &mut Vec<ExternalSyncFeedEvent>) {
        if self.controller.protocol == SyncProtocol::MidiClock {
            self.clock.continue_playback();
            self.controller.beat = self.clock.beat;
        }
        self.controller.running = true;
        events.push(ExternalSyncFeedEvent::Continued);
    }

    fn on_stop(&mut self, events: &mut Vec<ExternalSyncFeedEvent>) {
        self.clock.stop();
        self.controller.running = false;
        events.push(ExternalSyncFeedEvent::Stopped);
    }

    fn record_timecode(&mut self, timecode: Timecode, timestamp_us: u64) {
        self.last_timecode = Some(timecode);
        self.controller.timecode = Some(timecode);
        self.last_timecode_us = Some(timestamp_us);
        if matches!(self.controller.protocol, SyncProtocol::Mtc | SyncProtocol::Ltc) {
            self.controller.running = true;
            // A frame-rate mismatch keeps the assembled snapshot but
            // leaves the lock engine idle; ingest errors are not fatal
            // to a host input thread.
            let _ = self.timecode_lock.ingest(timecode, timestamp_us / 1_000);
        }
    }

    fn on_timecode(
        &mut self,
        timecode: Timecode,
        timestamp_us: u64,
        events: &mut Vec<ExternalSyncFeedEvent>,
    ) {
        self.record_timecode(timecode, timestamp_us);
        events.push(ExternalSyncFeedEvent::MtcTimecode(timecode));
    }

    fn on_sysex(
        &mut self,
        bytes: &[u8],
        timestamp_us: u64,
        events: &mut Vec<ExternalSyncFeedEvent>,
    ) {
        if let Some(command) = decode_mmc(bytes) {
            self.apply_mmc(command, events);
        } else if let Some((_, timecode, _subframes)) = decode_mmc_locate(bytes) {
            // Locate moves the assembled timecode (and, in timecode
            // modes, restarts lock acquisition at the new position). In
            // MIDI Clock mode no tempo is known here, so beat is left
            // to Song Position / clock ticks.
            self.record_timecode(timecode, timestamp_us);
            events.push(ExternalSyncFeedEvent::MmcLocate(timecode));
        } else if let Some(timecode) = decode_mtc_full_frame(bytes) {
            self.on_timecode(timecode, timestamp_us, events);
        }
        // All other SysEx is not external sync and is ignored.
    }

    fn apply_mmc(&mut self, command: MmcCommand, events: &mut Vec<ExternalSyncFeedEvent>) {
        // Mirrors `ExternalSyncController::apply_mmc` on the clock follower.
        match command {
            MmcCommand::Stop | MmcCommand::RecordPunchOut => {
                self.clock.stop();
                self.controller.running = false;
            }
            MmcCommand::Play | MmcCommand::DeferredPlay | MmcCommand::RecordPunchIn => {
                if self.controller.protocol == SyncProtocol::MidiClock {
                    self.clock.continue_playback();
                    self.controller.beat = self.clock.beat;
                }
                self.controller.running = true;
            }
            MmcCommand::FastForward => {
                self.controller.running = true;
                self.controller.beat = (self.controller.beat + 4.0).min(f64::MAX);
                if self.controller.protocol == SyncProtocol::MidiClock {
                    self.clock.beat = self.controller.beat;
                    self.clock.running = true;
                }
            }
            MmcCommand::Rewind => {
                self.controller.running = true;
                self.controller.beat = (self.controller.beat - 4.0).max(0.0);
                if self.controller.protocol == SyncProtocol::MidiClock {
                    self.clock.beat = self.controller.beat;
                    self.clock.running = true;
                }
            }
        }
        events.push(ExternalSyncFeedEvent::Mmc(command));
    }
}

/// Process-global follower behind the host input seam. The MIDI hosts
/// (ALSA sequencer / CoreMIDI) are process-global with no per-core handle,
/// so they feed this one follower; it is disabled until
/// [`configure_host_external_sync`] enables it, and feeding it never
/// consumes or alters the host note queue.
///
/// Wired call sites: macOS `mac_midi_host::midi_read_proc` and Linux
/// `linux_midi_host::process_event` (inside the `decode_seq_event`
/// loop, before `push_event`, `host_time / 1_000` µs). Activation via
/// `configure_host_external_sync` is routed from the external-sync
/// settings path (phase 2).
fn host_external_sync() -> &'static std::sync::Mutex<ExternalSyncFollower> {
    static HOST_FOLLOWER: std::sync::OnceLock<std::sync::Mutex<ExternalSyncFollower>> =
        std::sync::OnceLock::new();
    HOST_FOLLOWER.get_or_init(|| {
        std::sync::Mutex::new(ExternalSyncFollower::new(
            SyncSource::MidiPort(1),
            SyncProtocol::MidiClock,
            false,
        ))
    })
}

pub fn configure_host_external_sync(
    source: SyncSource,
    protocol: SyncProtocol,
    enabled: bool,
) {
    let mut follower = host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    follower.configure(source, protocol, enabled);
}

pub fn feed_external_sync_from_host(
    bytes: &[u8],
    timestamp_us: u64,
) -> ExternalSyncSnapshot {
    let mut follower = host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = follower.feed(bytes, timestamp_us);
    follower.snapshot()
}

pub fn host_external_sync_snapshot() -> ExternalSyncSnapshot {
    host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .snapshot()
}

pub fn reset_host_external_sync() {
    let mut follower = host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *follower = ExternalSyncFollower::default();
}

#[cfg(test)]
mod external_sync_feed_tests {
    use super::*;

    fn clock_follower() -> ExternalSyncFollower {
        ExternalSyncFollower::new(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true)
    }

    fn mtc_settings(fps: u8, lock_frames: u16) -> SyncProjectSettings {
        SyncProjectSettings {
            source: SyncSource::MidiPort(1),
            protocol: SyncProtocol::Mtc,
            enabled: true,
            timecode: TimecodeLockPreferences {
                lock_frames,
                drop_out_frames: 10,
                inhibit_restart_ms: 500,
                auto_detect_frame_rate: false,
                project_fps: fps,
            },
            midi_clock: MidiClockPreferences {
                follows_project_position: false,
                always_send_start: false,
                send_clock_in_stop: false,
            },
            midi_destinations: vec![],
            mmc_device_id: 0x7f,
        }
    }

    fn feed_mtc_tc(
        follower: &mut ExternalSyncFollower,
        tc: Timecode,
        start_us: u64,
    ) -> Vec<ExternalSyncFeedEvent> {
        let mut events = Vec::new();
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            events.extend(follower.feed(&[0xf1, data], start_us + u64::from(part) * 1_000));
        }
        events
    }

    #[test]
    fn clock_ticks_advance_one_24th_beat_and_lock_at_fixed_tempo() {
        let mut follower = clock_follower();
        assert_eq!(
            follower.feed(&[0xfa], 0),
            vec![ExternalSyncFeedEvent::Started]
        );
        assert_eq!(
            follower.feed(&[0xf8], 20_833),
            vec![ExternalSyncFeedEvent::ClockTick]
        );
        let after_first = follower.snapshot();
        assert!((after_first.beat - 1.0 / 24.0).abs() < 1e-9);
        assert!(!after_first.locked);
        // Transport position stays gated until lock, position still tracked.
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        let mut last_us = 20_833u64;
        for _ in 1..48 {
            last_us += 20_833;
            follower.feed(&[0xf8], last_us);
        }
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.clock_ticks, 48);
        assert!((snapshot.beat - 2.0).abs() < 1e-9, "beat {}", snapshot.beat);
        assert!(snapshot.locked);
        assert!(snapshot.running);
        assert!((snapshot.bpm.unwrap() - 120.0).abs() < 0.1);
        let position = follower.transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.samples, 48_000);
        assert_eq!(position.bpm, snapshot.bpm);
        assert_eq!(position.timecode, None);
    }

    #[test]
    fn start_resets_continue_keeps_beat_and_stop_halts_ticks() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=24u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        assert_eq!(
            follower.feed(&[0xfb], 600_000),
            vec![ExternalSyncFeedEvent::Continued]
        );
        let continued = follower.snapshot();
        assert!((continued.beat - 1.0).abs() < 1e-9);
        assert!(!continued.locked, "continue resets timing until relock");
        assert_eq!(
            follower.feed(&[0xfc], 700_000),
            vec![ExternalSyncFeedEvent::Stopped]
        );
        let stopped = follower.snapshot();
        assert!(!stopped.running && !stopped.locked);
        assert!(follower.feed(&[0xf8], 720_833).is_empty());
        assert_eq!(follower.snapshot().beat, stopped.beat);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        follower.feed(&[0xfa], 800_000);
        assert_eq!(follower.snapshot().beat, 0.0);
        assert_eq!(follower.snapshot().clock_ticks, 0);
    }

    #[test]
    fn song_position_sets_beat_with_realtime_interleaved() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        // 8 sixteenth notes = 2 beats; a clock tick between SPP bytes is
        // legal realtime interleave and must not corrupt the SPP value.
        let events = follower.feed(&[0xf2, 8, 0xf8, 0], 20_833);
        assert_eq!(
            events,
            vec![
                ExternalSyncFeedEvent::ClockTick,
                ExternalSyncFeedEvent::SongPosition
            ]
        );
        assert_eq!(follower.snapshot().beat, 2.0);
        assert_eq!(follower.snapshot().clock_ticks, 1);
    }

    #[test]
    fn mtc_quarter_frames_assemble_and_lock_after_one_frame() {
        let settings = mtc_settings(25, 1);
        let mut follower = ExternalSyncFollower::from_settings(&settings).unwrap();
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 25,
        };
        for part in 0..7u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            let events = follower.feed(&[0xf1, data], u64::from(part) * 1_000);
            assert_eq!(
                events,
                vec![ExternalSyncFeedEvent::MtcQuarterFrame { part }]
            );
            assert_eq!(follower.snapshot().timecode, None);
        }
        let events = feed_mtc_tc(&mut follower, tc, 0);
        assert!(events.contains(&ExternalSyncFeedEvent::MtcTimecode(tc)));
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.timecode, Some(tc));
        assert!(snapshot.locked && snapshot.running);
        let position = follower.transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.timecode, Some(tc));
        assert_eq!(
            position.samples,
            (tc.frame_index() as f64 * 48_000.0 / 25.0).round() as u64
        );
        assert_eq!(position.beat, None);
    }

    #[test]
    fn mtc_assembly_survives_interleaved_clock_and_waits_for_lock_frames() {
        let mut follower =
            ExternalSyncFollower::from_settings(&mtc_settings(30, 16)).unwrap();
        let tc = Timecode {
            hours: 0,
            minutes: 0,
            seconds: 1,
            frames: 0,
            fps: 30,
        };
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            follower.feed(&[0xf8], u64::from(part) * 5_000);
            follower.feed(&[0xf1, data], u64::from(part) * 5_000 + 1_000);
        }
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.timecode, Some(tc));
        assert!(!snapshot.locked, "one frame is below the 16-frame lock");
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
    }

    #[test]
    fn mmc_play_stop_locate_and_standalone_f7() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=24u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        let play = encode_mmc(0x7f, MmcCommand::Play).unwrap();
        assert_eq!(
            follower.feed(&play, 600_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        assert!(follower.snapshot().running);
        // Standalone 0xF7 outside SysEx is ignored, not a terminator/reset.
        assert!(follower.feed(&[0xf7], 610_000).is_empty());
        assert!(follower.snapshot().running);
        let locate_tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        let locate = encode_mmc_locate(7, locate_tc, 25).unwrap();
        assert_eq!(
            follower.feed(&locate, 620_000),
            vec![ExternalSyncFeedEvent::MmcLocate(locate_tc)]
        );
        assert_eq!(follower.snapshot().timecode, Some(locate_tc));
        let stop = encode_mmc(0x7f, MmcCommand::Stop).unwrap();
        follower.feed(&stop, 630_000);
        let snapshot = follower.snapshot();
        assert!(!snapshot.running && !snapshot.locked);
        assert!(follower.feed(&[0xf8], 650_833).is_empty());
    }

    #[test]
    fn sysex_aborted_by_status_byte_never_decodes_partial_mmc() {
        let mut follower = clock_follower();
        // A note-on status aborts the partial SysEx; the trailing bytes
        // are ordinary note/stray data, never a completed MMC Play.
        let events = follower.feed(&[0xf0, 0x7f, 0x7f, 0x06, 0x90, 60, 100, 0x02, 0xf7], 0);
        assert!(events.is_empty(), "{events:?}");
        assert!(!follower.snapshot().running);
        // But a realtime clock tick inside SysEx is legal interleave and
        // must not abort it: this MMC Play still decodes.
        follower.feed(&[0xfa], 0);
        let events = follower.feed(&[0xf0, 0x7f, 0xf8, 0x7f, 0x06, 0x02, 0xf7], 20_833);
        assert_eq!(
            events,
            vec![
                ExternalSyncFeedEvent::ClockTick,
                ExternalSyncFeedEvent::Mmc(MmcCommand::Play)
            ]
        );
        assert!(follower.snapshot().running);
    }

    #[test]
    fn non_sync_bytes_are_ignored() {
        let mut follower = clock_follower();
        for packet in [
            &[0x90, 60, 100][..],
            &[0x80, 60, 0][..],
            &[0xb0, 7, 127][..],
            &[0xe0, 0x00, 0x40][..],
            &[0xf3, 3][..],
            &[0xf6][..],
            &[0xfe][..],
            &[0xff][..],
            &[0xf4][..],
            &[0x3c][..],
        ] {
            assert!(follower.feed(packet, 1_000).is_empty(), "{packet:02x?}");
        }
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.beat, 0.0);
        assert_eq!(snapshot.timecode, None);
        assert!(!snapshot.running && !snapshot.locked);
    }

    #[test]
    fn disabled_follower_ignores_everything_until_configured() {
        let mut follower = ExternalSyncFollower::default();
        assert!(follower.feed(&[0xfa], 0).is_empty());
        assert!(follower.feed(&[0xf8], 20_833).is_empty());
        assert_eq!(follower.snapshot().beat, 0.0);
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true);
        follower.feed(&[0xfa], 0);
        follower.feed(&[0xf8], 20_833);
        assert!((follower.snapshot().beat - 1.0 / 24.0).abs() < 1e-9);
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::MidiClock, false);
        assert!(follower.feed(&[0xf8], 41_666).is_empty());
        assert!(!follower.snapshot().running);
    }

    #[test]
    fn clock_timeout_drops_lock_and_running() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=24u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        assert!(!follower.poll_timeout(24 * 20_833 + 1_000_000));
        assert!(follower.poll_timeout(24 * 20_833 + 3_000_000));
        let snapshot = follower.snapshot();
        assert!(!snapshot.running && !snapshot.locked);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
    }

    #[test]
    fn from_settings_rejects_invalid_sync_settings() {
        let mut settings = mtc_settings(30, 1);
        settings.mmc_device_id = 200;
        assert!(ExternalSyncFollower::from_settings(&settings).is_none());
    }

    #[test]
    fn host_global_seam_feeds_and_resets() {
        reset_host_external_sync();
        assert!(!host_external_sync_snapshot().enabled);
        feed_external_sync_from_host(&[0xfa], 0);
        assert_eq!(host_external_sync_snapshot().beat, 0.0);
        configure_host_external_sync(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true);
        feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=24u64 {
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.enabled && snapshot.locked && snapshot.running);
        assert!((snapshot.beat - 1.0).abs() < 1e-9);
        reset_host_external_sync();
        assert!(!host_external_sync_snapshot().enabled);
    }
}
