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
            // Peer tempo is the linked machines' project tempo: the
            // shared 20..=300 BPM range, scaled by the field's 1e6
            // factor so it admits exactly what `send_transport` admits.
            || !(20_000_000..=300_000_000).contains(&peer.tempo_micros_bpm)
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
            // The shared project BPM range, like the peer entrance in
            // `upsert_peer`; packet micros must stay peer-admissible.
            || !(20.0..=300.0).contains(&tempo_bpm)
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
        // Drop timing/lock/pulse history (beat position is retained for
        // Continue). Previously only `locked` cleared, so a later path
        // that set `running` directly (MMC FastForward) resurrected the
        // stale pulse count/smoothed interval and relocked instantly.
        self.reset_timing();
    }
    /// Full reset to the default follower: no beat, tempo, lock, or
    /// pulse history. Used on follower reconfiguration.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    /// Song Position Pointer seek: `beat = sixteenth_notes / 4`.
    /// This is a pure position seek — it touches nothing else, so
    /// pulse history, smoothed interval/`bpm`, `locked`, and
    /// `running` all survive. That is the lock semantics for SPP:
    /// the master repositioned the song, not the clock, so a locked
    /// follower stays locked at the new beat (there is no relock
    /// window for a mid-stream SPP). Callers that also see a
    /// following Start arm it separately; see
    /// `ExternalSyncFollower::on_data_byte`.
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
    /// Configured device id (named for MMC): `0x7f` (broadcast/any)
    /// accepts every addressed device; otherwise only matching or
    /// broadcast SysEx — MMC commands/locates and MTC full frames —
    /// are applied (see `sysex_device_accepted`).
    pub mmc_device_id: u8,
    /// Configured nominal project frame rate from the timecode lock
    /// preferences (`30` unless the routing layer carried a real
    /// project rate). With auto-detection on, the rate the follower
    /// actually locks against is `detected_fps`, not this nominal.
    pub project_fps: u8,
    /// Wire rate adopted by the timecode lock engine (auto-detect) or
    /// matched against `project_fps` (strict), once a frame at that
    /// rate has been ingested; `None` before any frame or after a
    /// reconfiguration reset.
    pub detected_fps: Option<u8>,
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

/// SysEx broadcast device id (MMC and Universal real-time, including
/// MTC full frame). A follower configured with this id accepts SysEx
/// addressed to any device (the `SyncProjectSettings` default and the
/// host-routing default); a specifically configured follower
/// additionally accepts broadcast-addressed messages.
const MMC_BROADCAST_DEVICE_ID: u8 = 0x7f;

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
    mmc_device_id: u8,
    /// A Song Position Pointer received while the transport was not
    /// running arms the next Start: masters commonly send SPP
    /// immediately before Start (or Stop + SPP + Start) to start at
    /// the located position instead of beat 0 — including this
    /// crate's own `MidiClockMaster` with `always_send_start`. The
    /// SPP itself already seeks `clock.beat`; this flag only stops
    /// the following Start's beat reset from discarding that seek.
    /// Consumed by Start (starts at the seeked beat)/Continue/MMC
    /// Play, cleared by Stop/MMC Stop/MMC Locate/timeout/
    /// reconfiguration, and never set by an SPP that arrives while
    /// running (a mid-stream jump, which applies immediately and
    /// must not resurrect at the next plain Start). An accepted MMC
    /// Locate disarms it: the Locate is the latest reposition
    /// command and supersedes the stale SPP arm, so in MIDI Clock
    /// mode (where Locate never seeks the beat) the next Start
    /// begins at beat 0 as it would without the SPP.
    spp_arms_next_start: bool,
    /// Feed timestamp of the SPP that armed `spp_arms_next_start`
    /// (`Some` exactly while armed). The clock follower's own
    /// timeout cannot expire an armed follower — arming only
    /// happens stopped, with timing reset, so `last_pulse_us` is
    /// `None` — therefore `ExternalSyncFollower::poll_timeout`
    /// expires the arm by this timestamp instead (see there).
    /// Poll-driven expiry alone is not enough: the engine poll
    /// early-returns during load/backup/freeze, so an arm could
    /// survive arbitrarily long there. The consume sites (Start,
    /// Continue, MMC) therefore re-check the arm age against the
    /// current feed timestamp via `expire_spp_arm_if_stale`.
    spp_armed_at_us: Option<u64>,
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
    // Code 3 is 29.97 drop-frame (fps=29), not pooled onto 30.
    let fps = match (bytes[5] >> 5) & 0x03 {
        0 => 24,
        1 => 25,
        2 => 30,
        _ => 29,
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
            mmc_device_id: MMC_BROADCAST_DEVICE_ID,
            spp_arms_next_start: false,
            spp_armed_at_us: None,
        }
    }

    pub fn from_settings(settings: &SyncProjectSettings) -> Option<Self> {
        if !settings.validate() {
            return None;
        }
        let mut follower = Self::with_timecode_preferences(
            settings.source,
            settings.protocol,
            settings.enabled,
            settings.timecode,
        );
        follower.mmc_device_id = settings.mmc_device_id;
        Some(follower)
    }

    pub fn controller(&self) -> &ExternalSyncController {
        &self.controller
    }

    /// Mirrors `ExternalSyncController::select_source`/`configure`
    /// semantics and performs a FULL follower reset on every call:
    /// any source/protocol/enabled change (and any re-application of
    /// the same triple) drops partial message assembly, clock
    /// timing/lock/pulse history and beat, controller beat/timecode,
    /// the last assembled timecode, and the timecode lock (back to
    /// `Idle`, inhibit cleared). Nothing from the previous protocol
    /// can leak into the new one: relock always needs fresh pulses /
    /// consecutive frames. Lock preferences are preserved.
    pub fn configure(&mut self, source: SyncSource, protocol: SyncProtocol, enabled: bool) {
        self.configure_with_mmc_device_id(
            source,
            protocol,
            enabled,
            MMC_BROADCAST_DEVICE_ID,
        );
    }

    /// [`Self::configure`] plus the configured device id recorded for
    /// the SysEx addressing filter in `on_sysex` — MMC and MTC full
    /// frame alike (`0x7f` = broadcast/any; see
    /// `sysex_device_accepted`). Stored verbatim: settings
    /// validation already bounds it to `<= 0x7f`, and an out-of-range
    /// id simply matches no addressed device (broadcast still does).
    pub fn configure_with_mmc_device_id(
        &mut self,
        source: SyncSource,
        protocol: SyncProtocol,
        enabled: bool,
        mmc_device_id: u8,
    ) {
        self.mmc_device_id = mmc_device_id;
        self.controller.select_source(source);
        self.controller.configure(protocol, enabled);
        self.controller.reset();
        self.clock.reset();
        self.timecode_lock.reset();
        self.pending = ExternalSyncPending::None;
        self.sysex.clear();
        self.sysex_overflow = false;
        self.mtc.reset();
        self.ticks = 0;
        self.last_timecode = None;
        self.last_timecode_us = None;
        self.disarm_spp_next_start();
    }

    /// [`Self::configure_with_mmc_device_id`] plus replacement of the
    /// timecode lock preferences (lock/dropout frames, inhibit,
    /// auto-detect, nominal project fps) before the same full reset.
    /// Invalid preferences fall back to the strict defaults via
    /// `external_sync_lock_engine`, matching
    /// [`Self::with_timecode_preferences`]; routing layers that need
    /// rejection instead of fallback validate before calling (the
    /// `ui_core_compat` prefs route does).
    pub fn configure_with_mmc_device_and_timecode_preferences(
        &mut self,
        source: SyncSource,
        protocol: SyncProtocol,
        enabled: bool,
        mmc_device_id: u8,
        preferences: TimecodeLockPreferences,
    ) {
        self.timecode_lock = external_sync_lock_engine(preferences);
        self.configure_with_mmc_device_id(source, protocol, enabled, mmc_device_id);
    }

    fn arm_spp_next_start(&mut self, timestamp_us: u64) {
        self.spp_arms_next_start = true;
        self.spp_armed_at_us = Some(timestamp_us);
    }

    fn disarm_spp_next_start(&mut self) {
        self.spp_arms_next_start = false;
        self.spp_armed_at_us = None;
    }

    /// Expires an SPP arm strictly older than the same 2 s window
    /// `poll_timeout` uses, judged against `now_us` (a poll time or
    /// the current feed timestamp). Only the flag/timestamp clear;
    /// the seeked beat itself is retained — Start is what resets it
    /// to 0 when it treats the arm as gone, while Continue/MMC Play
    /// preserve the beat regardless (see `on_start`/`on_continue`).
    fn expire_spp_arm_if_stale(&mut self, now_us: u64) {
        if self.spp_arms_next_start
            && self
                .spp_armed_at_us
                .is_some_and(|armed_at| now_us.saturating_sub(armed_at) > 2_000_000)
        {
            self.disarm_spp_next_start();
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
            mmc_device_id: self.mmc_device_id,
            project_fps: self.timecode_lock.preferences.project_fps,
            detected_fps: self.timecode_lock.detected_fps,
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
                // DF-corrected index at the true 29.97 rate for fps=29;
                // nominal index at `fps` otherwise (unchanged).
                let samples = timecode.frame_index() as f64 * sample_rate
                    / timecode.effective_frame_rate();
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
    /// In MIDI Clock mode an SPP arm older than the same 2 s window
    /// also expires here, silently: the follower was stopped, so that
    /// alone does not report a running-timeout drop. (Consume sites
    /// re-check the same age against their feed timestamp, so this
    /// poll path is a backstop, not the only expiry.)
    pub fn poll_timeout(&mut self, now_us: u64) -> bool {
        match self.controller.protocol {
            SyncProtocol::MidiClock => {
                // An armed SPP implies `last_pulse_us == None` (the arm
                // is only set while stopped, and every transition to
                // stopped resets clock timing), so the clock timeout
                // below cannot fire while armed; expire by arm age.
                self.expire_spp_arm_if_stale(now_us);
                let timed_out = self.clock.poll_timeout(now_us);
                if timed_out {
                    self.controller.running = false;
                    self.disarm_spp_next_start();
                }
                timed_out
            }
            SyncProtocol::Mtc | SyncProtocol::Ltc => {
                // No arm expiry needed here: SPP never arms outside
                // MIDI Clock mode, and reconfiguration clears it.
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
    ///
    /// Untagged feed: bytes carry no origin port, so the port filter
    /// never drops them (see [`Self::feed_sourced`]). This is the
    /// legacy door for tests and non-host callers.
    pub fn feed(
        &mut self,
        bytes: &[u8],
        timestamp_us: u64,
    ) -> Vec<ExternalSyncFeedEvent> {
        self.feed_sourced(bytes, timestamp_us, None)
    }

    /// Source-tagged feed: `source_port` is the origin port id in the
    /// same `MidiPort(u32)` space the follower was configured with
    /// (hosts pass their endpoint/source id).
    ///
    /// Filtering is packet-level: when the configured source is
    /// `MidiPort(id)` and `source_port` is `Some(origin)` with
    /// `origin != id`, the whole slice is dropped before any byte
    /// reaches message assembly (clock, MTC, MMC and Song Position
    /// alike), so a rejected port can neither lock the follower nor
    /// disturb a partial message from the configured port. `None`
    /// (untagged) is always accepted, and when the configured source
    /// is `Internal`/`Network`/`AudioDevice` every tag is accepted:
    /// only `MidiPort` filters by port.
    pub fn feed_sourced(
        &mut self,
        bytes: &[u8],
        timestamp_us: u64,
        source_port: Option<u32>,
    ) -> Vec<ExternalSyncFeedEvent> {
        let mut events = Vec::new();
        if !self.controller.enabled || !self.source_port_accepted(source_port) {
            return events;
        }
        for &byte in bytes {
            self.feed_byte(byte, timestamp_us, &mut events);
        }
        events
    }

    fn source_port_accepted(&self, source_port: Option<u32>) -> bool {
        match (self.controller.source, source_port) {
            (SyncSource::MidiPort(configured), Some(origin)) => origin == configured,
            _ => true,
        }
    }

    /// SysEx device-addressing filter, shared by MMC and MTC full
    /// frame: a broadcast-configured follower (`0x7f`, the
    /// settings/host-routing default) accepts every device id; a
    /// specifically configured follower accepts its own device id and
    /// broadcast (`0x7f`), per Universal SysEx addressing
    /// (`F0 7F <device> ...` — MMC `06 ...` and MTC full frame
    /// `01 01 ...` alike). Gating before `on_timecode`/`apply_mmc`
    /// means a rejected frame leaves no timecode record and never
    /// reaches timecode-lock ingest. MTC quarter frames carry no
    /// device byte at all and cannot be filtered here; their gate is
    /// the packet-level port filter in `feed_sourced`, and that path
    /// is unchanged. Applies regardless of port tagging.
    fn sysex_device_accepted(&self, device_id: u8) -> bool {
        self.mmc_device_id == MMC_BROADCAST_DEVICE_ID
            || device_id == self.mmc_device_id
            || device_id == MMC_BROADCAST_DEVICE_ID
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
                self.on_start(timestamp_us, events);
                return;
            }
            0xfb => {
                self.on_continue(timestamp_us, events);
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
                    // Mid-stream (running): the seek above is the whole
                    // story — lock/timing preserved, position jumps now.
                    // While stopped: also arm the next Start so a
                    // following 0xFA starts at this beat instead of
                    // resetting to 0 (see `spp_arms_next_start`).
                    if !self.controller.running {
                        self.arm_spp_next_start(timestamp_us);
                    }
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

    fn on_start(&mut self, timestamp_us: u64, events: &mut Vec<ExternalSyncFeedEvent>) {
        if self.controller.protocol == SyncProtocol::MidiClock {
            // Consume-site age check: poll-driven expiry cannot run
            // while the engine poll early-returns (load/backup/
            // freeze), so a stale arm must not be honored here.
            // Judged against this Start byte's feed timestamp with
            // the same strictly-greater 2 s window as `poll_timeout`;
            // an expired arm is treated as unarmed, so the `else`
            // branch below resets the beat to 0 via `clock.start()`.
            self.expire_spp_arm_if_stale(timestamp_us);
            if self.spp_arms_next_start {
                // SPP immediately before Start: start AT the SPP beat.
                // `continue_playback` preserves the seeked beat while
                // resetting timing/lock exactly like a fresh start
                // (24 pulses to relock; position gated meanwhile) —
                // the same shape as the Continue a master sends after
                // SPP when it does not use Start.
                self.disarm_spp_next_start();
                self.clock.continue_playback();
            } else {
                self.clock.start();
            }
            self.ticks = 0;
            self.controller.beat = self.clock.beat;
        }
        self.controller.running = true;
        events.push(ExternalSyncFeedEvent::Started);
    }

    fn on_continue(&mut self, timestamp_us: u64, events: &mut Vec<ExternalSyncFeedEvent>) {
        if self.controller.protocol == SyncProtocol::MidiClock {
            // Consume-site age check (see `on_start`), but Continue
            // semantics are unchanged by expiry: Continue already
            // preserves the SPP-seeked beat via `continue_playback`
            // with or without an arm, so a stale arm only clears the
            // flag here — it must not reset the beat like Start does.
            self.expire_spp_arm_if_stale(timestamp_us);
            // Continue already preserves the SPP-seeked beat; consume
            // the arm so a later plain Start still restarts at 0.
            self.disarm_spp_next_start();
            self.clock.continue_playback();
            self.controller.beat = self.clock.beat;
        }
        self.controller.running = true;
        events.push(ExternalSyncFeedEvent::Continued);
    }

    fn on_stop(&mut self, events: &mut Vec<ExternalSyncFeedEvent>) {
        // Stop disarms a pending SPP locate: a Start after this Stop
        // restarts at beat 0 unless a new SPP arrives after the Stop.
        self.disarm_spp_next_start();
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
        // `decode_mmc`/`decode_mmc_locate`/`decode_mtc_full_frame`
        // guarantee the framing, so `bytes[2]`/the returned id is the
        // addressed device. All three SysEx kinds honor the configured
        // device filter (`sysex_device_accepted`); the packet-level
        // port filter in `feed_sourced` still applies first.
        if let Some(command) = decode_mmc(bytes) {
            if self.sysex_device_accepted(bytes[2]) {
                self.apply_mmc(command, timestamp_us, events);
            }
        } else if let Some((device_id, timecode, _subframes)) = decode_mmc_locate(bytes) {
            if self.sysex_device_accepted(device_id) {
                // Locate moves the assembled timecode (and, in timecode
                // modes, restarts lock acquisition at the new position, so
                // position comes from the locate timecode there). In
                // MIDI Clock mode no tempo is known here, so beat is left
                // to Song Position / clock ticks. Either way an accepted
                // Locate is the latest reposition command: it disarms a
                // stale SPP arm, so a following Start in clock mode begins
                // at beat 0 (Locate ignored for beat, as before) instead
                // of resurrecting the superseded SPP beat. In timecode
                // modes the arm is never set, so this is a no-op there.
                self.disarm_spp_next_start();
                self.record_timecode(timecode, timestamp_us);
                events.push(ExternalSyncFeedEvent::MmcLocate(timecode));
            }
        } else if let Some(timecode) = decode_mtc_full_frame(bytes) {
            // `bytes[2]` is the full-frame device byte (validated
            // `<= 0x7f` by the decoder): same gate as MMC above.
            if self.sysex_device_accepted(bytes[2]) {
                self.on_timecode(timecode, timestamp_us, events);
            }
        }
        // All other SysEx is not external sync and is ignored.
    }

    fn apply_mmc(
        &mut self,
        command: MmcCommand,
        timestamp_us: u64,
        events: &mut Vec<ExternalSyncFeedEvent>,
    ) {
        // Consume-site age check (see `on_start`), judged against
        // this MMC packet's feed timestamp. MMC semantics are
        // otherwise unchanged by expiry, like Continue: Play
        // preserves the seeked beat via `continue_playback`, Stop
        // stops, and FastForward/Rewind seek ±4 beats over the
        // retained `controller.beat` — expiry only clears the flag,
        // it never resets the beat here.
        self.expire_spp_arm_if_stale(timestamp_us);
        // Every MMC transport command consumes/disarms a pending SPP
        // locate (MMC Locate, handled in `on_sysex`, disarms too):
        // Play continues from the seeked beat, Stop drops it, and
        // FastForward/Rewind seek ±4 beats over it.
        self.disarm_spp_next_start();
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
                    // Seek, then enter via continue_playback(): it sets
                    // running and resets timing/lock/pulses, so stale
                    // pre-stop timing cannot relock on the next pulse.
                    // (Setting clock.running directly resurrected it.)
                    self.clock.beat = self.controller.beat;
                    self.clock.continue_playback();
                }
            }
            MmcCommand::Rewind => {
                self.controller.running = true;
                self.controller.beat = (self.controller.beat - 4.0).max(0.0);
                if self.controller.protocol == SyncProtocol::MidiClock {
                    self.clock.beat = self.controller.beat;
                    self.clock.continue_playback();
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
/// loop, before `push_event`, `host_time / 1_000` µs). Both taps tag
/// packets with their endpoint source id via
/// `feed_external_sync_from_host_sourced`, so a `MidiPort`-configured
/// follower only chases its configured port. Activation via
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

/// Host-path counterpart of [`ExternalSyncFollower::from_settings`]:
/// arms the process-global follower with the caller's timecode lock
/// preferences (including any real `project_fps`) instead of the
/// strict defaults. The `ui_core_compat` routing layer passes
/// `TimecodeLockPreferences::host_auto_detect()` when its caller
/// carried no settings, so DF (fps=29) and 24/25 fps host streams
/// lock; a caller that does carry a project rate passes it here
/// verbatim (strict `project_fps: 30` + a DF stream then honestly
/// stays unlocked — see the lock engine's mismatch handling).
pub fn configure_host_external_sync(
    source: SyncSource,
    protocol: SyncProtocol,
    enabled: bool,
    mmc_device_id: u8,
    preferences: TimecodeLockPreferences,
) {
    let mut follower = host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    follower.configure_with_mmc_device_and_timecode_preferences(
        source,
        protocol,
        enabled,
        mmc_device_id,
        preferences,
    );
}

/// Untagged host feed (legacy): no origin port, so a `MidiPort`
/// follower accepts these bytes. Kept for tests and any caller that
/// cannot tag its packets; the device taps use the sourced seam.
pub fn feed_external_sync_from_host(
    bytes: &[u8],
    timestamp_us: u64,
) -> ExternalSyncSnapshot {
    feed_external_sync_from_host_sourced(bytes, timestamp_us, None)
}

/// Source-tagged host feed: `source_port` is the origin endpoint id
/// in the configured `MidiPort(u32)` space (CoreMIDI unique id on
/// macOS, encoded ALSA `(client << 8) | port` on Linux — the same ids
/// the send path addresses). See [`ExternalSyncFollower::feed_sourced`]
/// for the filter semantics.
pub fn feed_external_sync_from_host_sourced(
    bytes: &[u8],
    timestamp_us: u64,
    source_port: Option<u32>,
) -> ExternalSyncSnapshot {
    let mut follower = host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = follower.feed_sourced(bytes, timestamp_us, source_port);
    follower.snapshot()
}

pub fn host_external_sync_snapshot() -> ExternalSyncSnapshot {
    host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .snapshot()
}

/// Host-global [`ExternalSyncFollower::transport_position`]: locked
/// external position for the engine poll, or `None` until the global
/// follower is enabled, running, and locked (24 clock pulses, or the
/// configured consecutive MTC frames). Delegates to the follower
/// method on the locked global, so conversion math lives in exactly
/// one place.
pub fn host_transport_position(
    sample_rate: f64,
    current_bpm: f64,
) -> Option<ExternalSyncTransportPosition> {
    host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .transport_position(sample_rate, current_bpm)
}

/// Host-global [`ExternalSyncFollower::poll_timeout`]: expires a
/// stale clock/timecode lock on the global follower. Returns true
/// when the timeout dropped a running follower (engine playing
/// should stop). Delegates to the follower method under the same
/// lock as the rest of the host seam.
pub fn host_poll_external_sync_timeout(now_us: u64) -> bool {
    host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .poll_timeout(now_us)
}

/// Monotonic microseconds on the since-boot epoch the MIDI hosts use
/// for feed timestamps (`CLOCK_MONOTONIC`), for timeout comparisons
/// against `host_poll_external_sync_timeout` callers.
pub fn host_monotonic_now_us() -> u64 {
    #[cfg(unix)]
    {
        let mut timespec = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timespec) } == 0
            && timespec.tv_sec >= 0
            && timespec.tv_nsec >= 0
        {
            return (timespec.tv_sec as u64)
                .saturating_mul(1_000_000)
                .saturating_add((timespec.tv_nsec as u64) / 1_000);
        }
    }
    #[cfg(not(unix))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(0)
    }
    #[cfg(unix)]
    {
        0
    }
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
    fn spp_while_locked_jumps_position_and_preserves_lock() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        let locked = follower.snapshot();
        assert!(locked.locked && locked.running);
        assert!((locked.beat - 2.0).abs() < 1e-9, "beat {}", locked.beat);
        assert_eq!(
            follower.transport_position(48_000.0, 120.0).unwrap().samples,
            48_000
        );
        // SPP to beat 8 (32 sixteenth notes) mid-stream: the chase
        // repositions immediately and timing/lock are preserved (the
        // clock itself never paused), so position jumps sample-exactly.
        assert_eq!(
            follower.feed(&[0xf2, 32, 0], 48 * 20_833 + 1_000),
            vec![ExternalSyncFeedEvent::SongPosition]
        );
        let jumped = follower.snapshot();
        assert_eq!(jumped.beat, 8.0);
        assert!(jumped.locked && jumped.running);
        assert!((jumped.bpm.unwrap() - 120.0).abs() < 0.1);
        assert_eq!(jumped.clock_ticks, 48);
        let position = follower.transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.samples, 192_000); // 8.0 beats * 48_000 * 60 / 120
        assert_eq!(position.beat, Some(8.0));
        // Clock continues from the new beat, still locked.
        follower.feed(&[0xf8], 49 * 20_833);
        let advanced = follower.snapshot();
        assert!(advanced.locked);
        assert!((advanced.beat - (8.0 + 1.0 / 24.0)).abs() < 1e-9);
        let samples = follower
            .transport_position(48_000.0, 120.0)
            .unwrap()
            .samples;
        assert!((192_000..=193_001).contains(&samples), "samples {samples}");
    }

    #[test]
    fn spp_before_start_is_kept_and_position_gated_until_lock() {
        let mut follower = clock_follower();
        // SPP to beat 8 before any Start (the common song-start
        // locate): beat is set, but the follower is neither running
        // nor locked, so no transport position is published yet.
        assert_eq!(
            follower.feed(&[0xf2, 32, 0], 0),
            vec![ExternalSyncFeedEvent::SongPosition]
        );
        let armed = follower.snapshot();
        assert_eq!(armed.beat, 8.0);
        assert!(!armed.running && !armed.locked);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        // Start right after SPP starts AT the SPP beat (not beat 0),
        // with timing reset like any fresh start: position stays
        // gated until 24 pulses relock.
        assert_eq!(
            follower.feed(&[0xfa], 1_000),
            vec![ExternalSyncFeedEvent::Started]
        );
        let started = follower.snapshot();
        assert_eq!(started.beat, 8.0);
        assert!(started.running && !started.locked);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        for index in 1..=23u64 {
            follower.feed(&[0xf8], 1_000 + index * 20_833);
        }
        let acquiring = follower.snapshot();
        assert!(!acquiring.locked);
        assert!((acquiring.beat - (8.0 + 23.0 / 24.0)).abs() < 1e-9);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        follower.feed(&[0xf8], 1_000 + 24 * 20_833);
        let locked = follower.snapshot();
        assert!(locked.locked && locked.running);
        assert!((locked.beat - 9.0).abs() < 1e-9, "beat {}", locked.beat);
        let samples = follower
            .transport_position(48_000.0, 120.0)
            .unwrap()
            .samples;
        assert!((215_999..=216_001).contains(&samples), "samples {samples}");
    }

    #[test]
    fn spp_interleaved_with_ticks_while_locked_keeps_lock_and_timing() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        // A realtime tick between the SPP data bytes is legal
        // interleave: it counts toward timing, then SPP seeks to
        // exactly beat 8 without disturbing lock or smoothed tempo.
        let events = follower.feed(&[0xf2, 32, 0xf8, 0], 49 * 20_833);
        assert_eq!(
            events,
            vec![
                ExternalSyncFeedEvent::ClockTick,
                ExternalSyncFeedEvent::SongPosition
            ]
        );
        let jumped = follower.snapshot();
        assert_eq!(jumped.beat, 8.0);
        assert!(jumped.locked && jumped.running);
        assert!((jumped.bpm.unwrap() - 120.0).abs() < 0.1);
        assert_eq!(
            follower.transport_position(48_000.0, 120.0).unwrap().samples,
            192_000
        );
        for index in 50..=73u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        let continued = follower.snapshot();
        assert!(continued.locked && continued.running);
        assert!((continued.beat - 9.0).abs() < 1e-9, "beat {}", continued.beat);
        let samples = follower
            .transport_position(48_000.0, 120.0)
            .unwrap()
            .samples;
        assert!((215_999..=216_001).contains(&samples), "samples {samples}");
    }

    #[test]
    fn start_without_spp_after_stop_still_restarts_at_beat_zero() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        // An SPP jump while running applies immediately but does not
        // arm the next Start: Stop + Start restarts at beat 0.
        follower.feed(&[0xf2, 32, 0], 49 * 20_833);
        assert_eq!(follower.snapshot().beat, 8.0);
        follower.feed(&[0xfc], 50 * 20_833);
        follower.feed(&[0xfa], 51 * 20_833);
        let restarted = follower.snapshot();
        assert_eq!(restarted.beat, 0.0);
        assert_eq!(restarted.clock_ticks, 0);
        assert!(restarted.running && !restarted.locked);
        // SPP while stopped arms the next Start, but an intervening
        // Stop disarms it: the following Start is again from beat 0
        // (the beat retained across Stop is not a pending locate).
        follower.feed(&[0xfc], 52 * 20_833);
        follower.feed(&[0xf2, 32, 0], 53 * 20_833);
        assert_eq!(follower.snapshot().beat, 8.0);
        follower.feed(&[0xfc], 54 * 20_833);
        follower.feed(&[0xfa], 55 * 20_833);
        assert_eq!(follower.snapshot().beat, 0.0);
    }

    #[test]
    fn mmc_locate_disarms_spp_arm_in_clock_mode() {
        let mut follower = clock_follower();
        follower.configure_with_mmc_device_id(
            SyncSource::MidiPort(1),
            SyncProtocol::MidiClock,
            true,
            7,
        );
        // Stopped -> SPP to beat 8 arms the next Start.
        follower.feed(&[0xfc], 0);
        assert_eq!(
            follower.feed(&[0xf2, 32, 0], 1_000),
            vec![ExternalSyncFeedEvent::SongPosition]
        );
        assert_eq!(follower.snapshot().beat, 8.0);
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        // A Locate for another device is ignored entirely: no event,
        // no timecode, and no disarm (only accepted commands apply).
        let wrong_locate = encode_mmc_locate(8, tc, 0).unwrap();
        assert!(follower.feed(&wrong_locate, 2_000).is_empty());
        assert_eq!(follower.snapshot().timecode, None);
        // The accepted Locate records its timecode but, in clock mode,
        // does not seek the beat; as the latest reposition command it
        // disarms the stale SPP arm.
        let locate = encode_mmc_locate(7, tc, 0).unwrap();
        assert_eq!(
            follower.feed(&locate, 3_000),
            vec![ExternalSyncFeedEvent::MmcLocate(tc)]
        );
        let located = follower.snapshot();
        assert_eq!(located.timecode, Some(tc));
        assert_eq!(located.beat, 8.0, "clock-mode locate does not move beat");
        assert!(!located.running);
        // Start now begins at beat 0, not at the superseded SPP beat.
        assert_eq!(
            follower.feed(&[0xfa], 4_000),
            vec![ExternalSyncFeedEvent::Started]
        );
        let started = follower.snapshot();
        assert_eq!(started.beat, 0.0);
        assert_eq!(started.clock_ticks, 0);
        assert!(started.running && !started.locked);
        // A fresh SPP after the Locate re-arms normally.
        follower.feed(&[0xfc], 5_000);
        follower.feed(&[0xf2, 32, 0], 6_000);
        follower.feed(&[0xfa], 7_000);
        assert_eq!(follower.snapshot().beat, 8.0);
    }

    #[test]
    fn spp_arm_expires_after_two_second_poll_timeout_in_clock_mode() {
        // Within the window (exactly 2 s is not > 2 s) the arm survives
        // a poll: Start still begins at the SPP beat.
        let mut fresh = clock_follower();
        fresh.feed(&[0xf2, 32, 0], 0);
        assert!(!fresh.poll_timeout(2_000_000));
        fresh.feed(&[0xfa], 2_000_000);
        assert_eq!(fresh.snapshot().beat, 8.0);
        // Past the window the arm expires. Expiry alone reports false
        // (the follower was stopped, so nothing running was dropped);
        // the seeked beat remains in the snapshot, but the pending
        // locate is gone, so Start restarts at beat 0.
        let mut stale = clock_follower();
        stale.feed(&[0xf2, 32, 0], 0);
        assert!(!stale.poll_timeout(2_000_001));
        let expired = stale.snapshot();
        assert_eq!(expired.beat, 8.0);
        assert!(!expired.running && !expired.locked);
        stale.feed(&[0xfa], 2_000_002);
        assert_eq!(stale.snapshot().beat, 0.0);
    }

    #[test]
    fn spp_arm_expires_at_start_without_any_poll_timeout() {
        // Freeze/load simulation: NO `poll_timeout` calls at all (the
        // engine poll early-returns there); only feed timestamps
        // advance. Exactly 2 s is not > 2 s, so a within-window Start
        // still honors the arm and begins at the SPP beat.
        let mut fresh = clock_follower();
        fresh.feed(&[0xf2, 32, 0], 0);
        assert_eq!(
            fresh.feed(&[0xfa], 2_000_000),
            vec![ExternalSyncFeedEvent::Started]
        );
        let fresh_started = fresh.snapshot();
        assert_eq!(fresh_started.beat, 8.0);
        assert!(fresh_started.running && !fresh_started.locked);
        // Past the window the arm is expired at the consume site:
        // Start treats it as unarmed and resets the beat to 0, even
        // though no poll ever expired it. The seeked beat is still
        // visible before Start (expiry clears only the flag).
        let mut stale = clock_follower();
        stale.feed(&[0xf2, 32, 0], 0);
        assert_eq!(stale.snapshot().beat, 8.0);
        // A stopped clock tick is ignored, but its timestamp shows
        // feed time advancing >2 s past the arm with no poll in between.
        assert!(stale.feed(&[0xf8], 3_000_000).is_empty());
        assert_eq!(stale.snapshot().beat, 8.0);
        assert_eq!(
            stale.feed(&[0xfa], 3_000_001),
            vec![ExternalSyncFeedEvent::Started]
        );
        let stale_started = stale.snapshot();
        assert_eq!(stale_started.beat, 0.0);
        assert_eq!(stale_started.clock_ticks, 0);
        assert!(stale_started.running && !stale_started.locked);
    }

    #[test]
    fn continue_and_mmc_play_with_expired_arm_preserve_beat() {
        // Declared current Continue semantics: Continue preserves the
        // SPP-seeked beat via `continue_playback` with or without an
        // arm, so expiry does NOT reset it (unlike Start). A stale
        // arm only loses its flag, so a later plain Start restarts
        // at 0 — exactly as any Continue already disarmed it.
        let mut continued = clock_follower();
        continued.feed(&[0xf2, 32, 0], 0);
        assert_eq!(
            continued.feed(&[0xfb], 3_000_000),
            vec![ExternalSyncFeedEvent::Continued]
        );
        let continued_snap = continued.snapshot();
        assert_eq!(continued_snap.beat, 8.0);
        assert!(continued_snap.running && !continued_snap.locked);
        assert_eq!(
            continued.feed(&[0xfa], 3_100_000),
            vec![ExternalSyncFeedEvent::Started]
        );
        assert_eq!(continued.snapshot().beat, 0.0);
        // MMC Play takes the same `continue_playback` path, so it
        // likewise preserves the beat on an expired arm (and on a
        // fresh one); expiry changes nothing observable there.
        let play = encode_mmc(0x7f, MmcCommand::Play).unwrap();
        let mut stale_mmc = clock_follower();
        stale_mmc.feed(&[0xf2, 32, 0], 0);
        assert_eq!(
            stale_mmc.feed(&play, 3_000_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        assert_eq!(stale_mmc.snapshot().beat, 8.0);
        assert!(stale_mmc.snapshot().running);
        let mut fresh_mmc = clock_follower();
        fresh_mmc.feed(&[0xf2, 32, 0], 0);
        assert_eq!(
            fresh_mmc.feed(&play, 1_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        assert_eq!(fresh_mmc.snapshot().beat, 8.0);
        assert!(fresh_mmc.snapshot().running);
    }

    #[test]
    fn mmc_locate_sets_position_in_mtc_mode() {
        // Unchanged by the clock-mode disarm: in MTC mode the locate
        // timecode drives the assembled/locked position.
        let mut follower =
            ExternalSyncFollower::from_settings(&mtc_settings(30, 1)).unwrap();
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        let locate = encode_mmc_locate(0x7f, tc, 0).unwrap();
        assert_eq!(
            follower.feed(&locate, 0),
            vec![ExternalSyncFeedEvent::MmcLocate(tc)]
        );
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.timecode, Some(tc));
        assert_eq!(snapshot.beat, 0.0);
        assert!(snapshot.running && snapshot.locked, "{snapshot:?}");
        let position = follower.transport_position(48_000.0, 120.0).unwrap();
        assert_eq!(position.timecode, Some(tc));
        assert_eq!(
            position.samples,
            (tc.frame_index() as f64 * 48_000.0 / 30.0).round() as u64
        );
        assert_eq!(position.beat, None);
    }

    #[test]
    fn spp_in_mtc_mode_does_not_move_clock_beat() {
        // MTC-mode SPP behavior is unchanged: SPP is a MIDI Clock
        // locate and never feeds the clock follower/timecode here.
        let mut follower =
            ExternalSyncFollower::from_settings(&mtc_settings(30, 1)).unwrap();
        assert!(follower.feed(&[0xf2, 32, 0], 0).is_empty());
        let snapshot = follower.snapshot();
        assert_eq!(snapshot.beat, 0.0);
        assert_eq!(snapshot.timecode, None);
        assert!(!snapshot.running && !snapshot.locked);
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
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        assert!(!host_external_sync_snapshot().enabled);
        feed_external_sync_from_host(&[0xfa], 0);
        assert_eq!(host_external_sync_snapshot().beat, 0.0);
        configure_host_external_sync(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true, 0x7f, TimecodeLockPreferences::default());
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

    #[test]
    fn host_wrappers_match_direct_follower_clock_position_and_timeout() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        configure_host_external_sync(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true, 0x7f, TimecodeLockPreferences::default());
        let mut direct = clock_follower();
        direct.feed(&[0xfa], 0);
        feed_external_sync_from_host(&[0xfa], 0);
        // Below the 24-pulse lock both report no position, identically.
        for index in 1..=23u64 {
            direct.feed(&[0xf8], index * 20_833);
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        assert_eq!(
            host_transport_position(48_000.0, 120.0),
            direct.transport_position(48_000.0, 120.0)
        );
        assert!(host_transport_position(48_000.0, 120.0).is_none());
        assert_eq!(host_external_sync_snapshot(), direct.snapshot());
        direct.feed(&[0xf8], 24 * 20_833);
        feed_external_sync_from_host(&[0xf8], 24 * 20_833);
        for index in 25..=48u64 {
            direct.feed(&[0xf8], index * 20_833);
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        assert_eq!(
            host_transport_position(48_000.0, 120.0),
            direct.transport_position(48_000.0, 120.0)
        );
        assert_eq!(
            host_transport_position(48_000.0, 120.0).unwrap().samples,
            48_000
        );
        assert_eq!(host_external_sync_snapshot(), direct.snapshot());
        // Invalid rates reject identically through both doors.
        for (sample_rate, bpm) in [(0.0, 120.0), (48_000.0, 0.0), (f64::NAN, 120.0), (48_000.0, f64::NAN)] {
            assert_eq!(
                host_transport_position(sample_rate, bpm),
                direct.transport_position(sample_rate, bpm),
                "sample_rate={sample_rate} bpm={bpm}"
            );
            assert!(host_transport_position(sample_rate, bpm).is_none());
        }
        // Timeout transitions are identical: quiet inside the 2 s
        // window, drops running/lock past it.
        let last_us = 48 * 20_833;
        assert_eq!(
            host_poll_external_sync_timeout(last_us + 1_000_000),
            direct.poll_timeout(last_us + 1_000_000)
        );
        assert!(!host_poll_external_sync_timeout(last_us + 1_000_000));
        assert_eq!(
            host_poll_external_sync_timeout(last_us + 3_000_000),
            direct.poll_timeout(last_us + 3_000_000)
        );
        assert!(host_external_sync_snapshot().enabled);
        assert!(!host_external_sync_snapshot().running);
        assert!(!host_external_sync_snapshot().locked);
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        assert_eq!(host_external_sync_snapshot(), direct.snapshot());
        reset_host_external_sync();
    }

    #[test]
    fn host_poll_timeout_unlocks_stale_clock_lock_via_wrapper() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        configure_host_external_sync(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true, 0x7f, TimecodeLockPreferences::default());
        feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=24u64 {
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        let locked = host_external_sync_snapshot();
        assert!(locked.enabled && locked.running && locked.locked);
        assert!(host_transport_position(48_000.0, 120.0).is_some());
        let last_us = 24 * 20_833;
        assert!(!host_poll_external_sync_timeout(last_us + 1_000_000));
        assert!(host_external_sync_snapshot().locked);
        assert!(host_poll_external_sync_timeout(last_us + 3_000_000));
        let stale = host_external_sync_snapshot();
        assert!(stale.enabled && !stale.running && !stale.locked, "{stale:?}");
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        // Already timed out: a second poll is a quiet no-op.
        assert!(!host_poll_external_sync_timeout(last_us + 4_000_000));
        reset_host_external_sync();
    }

    #[test]
    fn host_wrappers_disabled_report_no_position_and_no_timeout() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        assert!(!host_external_sync_snapshot().enabled);
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=24u64 {
            feed_external_sync_from_host(&[0xf8], index * 20_833);
        }
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        assert!(!host_poll_external_sync_timeout(24 * 20_833 + 3_000_000));
        let snapshot = host_external_sync_snapshot();
        assert!(!snapshot.enabled && !snapshot.running && !snapshot.locked);
        assert_eq!(snapshot.beat, 0.0);
    }

    #[test]
    fn host_wrappers_match_direct_follower_mtc_position_and_timeout() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        configure_host_external_sync(SyncSource::MidiPort(1), SyncProtocol::Mtc, true, 0x7f, TimecodeLockPreferences::default());
        // The host seam configures with default timecode preferences
        // (30 fps project, 16-frame lock), matching a default direct
        // follower.
        let mut direct = ExternalSyncFollower::new(SyncSource::MidiPort(1), SyncProtocol::Mtc, true);
        let mut last_completed_us = 0u64;
        for frame in 0..16u8 {
            let tc = Timecode {
                hours: 0,
                minutes: 0,
                seconds: 0,
                frames: frame,
                fps: 30,
            };
            let start_us = u64::from(frame) * 33_333;
            feed_mtc_tc(&mut direct, tc, start_us);
            for part in 0..8u8 {
                let data = tc.mtc_quarter_frame(part).unwrap();
                feed_external_sync_from_host(&[0xf1, data], start_us + u64::from(part) * 1_000);
            }
            last_completed_us = start_us + 7_000;
            assert_eq!(
                host_transport_position(48_000.0, 120.0),
                direct.transport_position(48_000.0, 120.0),
                "frame {frame}"
            );
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.enabled && snapshot.running && snapshot.locked, "{snapshot:?}");
        assert_eq!(snapshot.source, SyncSource::MidiPort(1));
        assert_eq!(snapshot.protocol, SyncProtocol::Mtc);
        assert_eq!(snapshot.timecode.unwrap().frames, 15);
        assert_eq!(snapshot.bpm, None);
        assert_eq!(
            host_transport_position(48_000.0, 120.0),
            direct.transport_position(48_000.0, 120.0)
        );
        assert_eq!(host_transport_position(48_000.0, 120.0).unwrap().samples, 24_000);
        assert_eq!(snapshot, direct.snapshot());
        // MTC dropout through the wrapper mirrors the direct follower.
        assert_eq!(
            host_poll_external_sync_timeout(last_completed_us + 1_000_000),
            direct.poll_timeout(last_completed_us + 1_000_000)
        );
        assert!(!host_poll_external_sync_timeout(last_completed_us + 1_000_000));
        assert_eq!(
            host_poll_external_sync_timeout(last_completed_us + 3_000_000),
            direct.poll_timeout(last_completed_us + 3_000_000)
        );
        let dropped = host_external_sync_snapshot();
        assert!(!dropped.running && !dropped.locked, "{dropped:?}");
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        reset_host_external_sync();
    }

    #[test]
    fn protocol_switch_clears_stale_clock_and_timecode_state() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        let locked = follower.snapshot();
        assert!(locked.locked && locked.running);
        assert!((locked.beat - 2.0).abs() < 1e-9 && locked.bpm.is_some());
        assert_eq!(locked.clock_ticks, 48);
        // MidiClock -> MTC: no stale beat/bpm/lock/timecode survives.
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::Mtc, true);
        let switched = follower.snapshot();
        assert_eq!(switched.protocol, SyncProtocol::Mtc);
        assert!(switched.enabled && !switched.running && !switched.locked);
        assert_eq!(switched.beat, 0.0);
        assert_eq!(switched.bpm, None);
        assert_eq!(switched.timecode, None);
        assert_eq!(switched.clock_ticks, 0);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        // Assemble an MTC timecode, then switch back: it is cleared too.
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        feed_mtc_tc(&mut follower, tc, 2_000_000);
        assert_eq!(follower.snapshot().timecode, Some(tc));
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true);
        let back = follower.snapshot();
        assert_eq!(back.timecode, None);
        assert_eq!(back.beat, 0.0);
        assert!(!back.running && !back.locked && back.bpm.is_none());
        // Relock requires 24 fresh pulses at the old tempo, not fewer.
        follower.feed(&[0xfa], 3_000_000);
        for index in 1..=23u64 {
            follower.feed(&[0xf8], 3_000_000 + index * 20_833);
        }
        assert!(!follower.snapshot().locked, "23 fresh pulses must not relock");
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        follower.feed(&[0xf8], 3_000_000 + 24 * 20_833);
        assert!(follower.snapshot().locked);
        // A source-only switch is a reconfiguration and resets as well.
        follower.configure(SyncSource::MidiPort(2), SyncProtocol::MidiClock, true);
        let source_switched = follower.snapshot();
        assert_eq!(source_switched.source, SyncSource::MidiPort(2));
        assert!(!source_switched.running && !source_switched.locked);
        assert_eq!(source_switched.beat, 0.0);
        assert_eq!(source_switched.bpm, None);
    }

    #[test]
    fn mmc_fast_forward_after_stop_does_not_resurrect_stale_timing() {
        let mut follower = clock_follower();
        follower.feed(&[0xfa], 0);
        for index in 1..=48u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
        let last_us = 48 * 20_833;
        let stop = encode_mmc(0x7f, MmcCommand::Stop).unwrap();
        follower.feed(&stop, last_us + 20_833);
        let stopped = follower.snapshot();
        assert!(!stopped.running && !stopped.locked && stopped.bpm.is_none());
        // FastForward <2 s after the pre-stop pulses: the old code set
        // clock.running directly and relocked on the very next pulse.
        let ff = encode_mmc(0x7f, MmcCommand::FastForward).unwrap();
        follower.feed(&ff, last_us + 41_666);
        let forwarded = follower.snapshot();
        assert!(forwarded.running && !forwarded.locked);
        assert_eq!(forwarded.bpm, None);
        assert!((forwarded.beat - 6.0).abs() < 1e-9, "beat {}", forwarded.beat);
        follower.feed(&[0xf8], last_us + 62_499);
        assert!(!follower.snapshot().locked, "first post-FF pulse must not relock");
        for tick in 2..=23u64 {
            follower.feed(&[0xf8], last_us + 41_666 + tick * 20_833);
        }
        assert!(!follower.snapshot().locked, "23 fresh pulses must not relock");
        follower.feed(&[0xf8], last_us + 41_666 + 24 * 20_833);
        assert!(follower.snapshot().locked);
        // MMC Play after Stop likewise goes through continue_playback:
        // timing resets, so one tick cannot relock either.
        follower.feed(&stop, last_us + 1_000_000);
        let play = encode_mmc(0x7f, MmcCommand::Play).unwrap();
        follower.feed(&play, last_us + 1_020_833);
        assert!(!follower.snapshot().locked && follower.snapshot().bpm.is_none());
        follower.feed(&[0xf8], last_us + 1_041_666);
        assert!(!follower.snapshot().locked);
    }

    #[test]
    fn drop_frame_stream_stays_locked_across_minute_boundary() {
        // project_fps=29 must match decoded DF frames (fps=29).
        let mut follower = ExternalSyncFollower::from_settings(&mtc_settings(29, 3)).unwrap();
        let labels: [(u8, u8, u8); 5] = [
            (0, 59, 27),
            (0, 59, 28),
            (0, 59, 29),
            (1, 0, 2),
            (1, 0, 3),
        ];
        let mut boundary_position: Option<u64> = None;
        for (index, (minutes, seconds, frames)) in labels.iter().enumerate() {
            let tc = Timecode {
                hours: 0,
                minutes: *minutes,
                seconds: *seconds,
                frames: *frames,
                fps: 29,
            };
            feed_mtc_tc(&mut follower, tc, index as u64 * 40_000);
            let snapshot = follower.snapshot();
            assert_eq!(snapshot.timecode, Some(tc), "frame {index}");
            if index >= 2 {
                assert!(snapshot.locked && snapshot.running, "frame {index}: {snapshot:?}");
            } else {
                assert!(!snapshot.locked, "frame {index} below 3-frame lock");
            }
            if index == 2 {
                boundary_position = Some(
                    follower
                        .transport_position(48_000.0, 120.0)
                        .unwrap()
                        .samples,
                );
            }
            if index == 3 {
                let after = follower.transport_position(48_000.0, 120.0).unwrap();
                let delta = after.samples - boundary_position.unwrap();
                // One real 29.97 frame at 48 kHz = 1601.6 samples, not the
                // nominal 3-label jump (~4805 samples at 29.97).
                assert!((1600..=1603).contains(&delta), "position delta {delta}");
                assert_eq!(after.timecode, Some(tc));
            }
        }
        // Full-frame DF round-trips through the SysEx decoder as fps=29.
        let tc = Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 2,
            fps: 29,
        };
        assert_eq!(
            decode_mtc_full_frame(&tc.mtc_full_frame(0x7f).unwrap()),
            Some(tc)
        );
    }

    #[test]
    fn sourced_feed_port2_ignores_port1_clock_and_locks_on_port2() {
        let mut follower = ExternalSyncFollower::new(
            SyncSource::MidiPort(2),
            SyncProtocol::MidiClock,
            true,
        );
        // Port 1 chatter (a whole start + 48 ticks) never registers.
        assert!(follower.feed_sourced(&[0xfa], 0, Some(1)).is_empty());
        for index in 1..=48u64 {
            assert!(follower
                .feed_sourced(&[0xf8], index * 20_833, Some(1))
                .is_empty());
        }
        let ignored = follower.snapshot();
        assert!(!ignored.running && !ignored.locked);
        assert_eq!(ignored.beat, 0.0);
        assert_eq!(ignored.clock_ticks, 0);
        assert!(follower.transport_position(48_000.0, 120.0).is_none());
        // The configured port 2 locks normally.
        assert_eq!(
            follower.feed_sourced(&[0xfa], 0, Some(2)),
            vec![ExternalSyncFeedEvent::Started]
        );
        for index in 1..=24u64 {
            follower.feed_sourced(&[0xf8], index * 20_833, Some(2));
        }
        let locked = follower.snapshot();
        assert!(locked.running && locked.locked);
        assert_eq!(locked.clock_ticks, 24);
        assert!(follower.transport_position(48_000.0, 120.0).is_some());
    }

    #[test]
    fn sourced_feed_wrong_port_does_not_assemble_mtc() {
        // `mtc_settings` configures MidiPort(1); a full timecode from
        // port 2 must not assemble (packet-level drop, no partials).
        let mut follower = ExternalSyncFollower::from_settings(&mtc_settings(25, 1)).unwrap();
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 25,
        };
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            assert!(follower
                .feed_sourced(&[0xf1, data], u64::from(part) * 1_000, Some(2))
                .is_empty());
        }
        assert_eq!(follower.snapshot().timecode, None);
        let events = {
            let mut events = Vec::new();
            for part in 0..8u8 {
                let data = tc.mtc_quarter_frame(part).unwrap();
                events.extend(
                    follower.feed_sourced(&[0xf1, data], u64::from(part) * 1_000, Some(1)),
                );
            }
            events
        };
        assert!(events.contains(&ExternalSyncFeedEvent::MtcTimecode(tc)));
        assert_eq!(follower.snapshot().timecode, Some(tc));
    }

    #[test]
    fn sourced_feed_non_midi_port_sources_accept_any_tag() {
        // Only MidiPort filters by port: Internal/Network/AudioDevice
        // configurations accept every origin tag.
        for source in [
            SyncSource::Internal,
            SyncSource::Network(8000),
            SyncSource::AudioDevice(3),
        ] {
            let mut follower =
                ExternalSyncFollower::new(source, SyncProtocol::MidiClock, true);
            follower.feed_sourced(&[0xfa], 0, Some(999));
            for index in 1..=24u64 {
                follower.feed_sourced(&[0xf8], index * 20_833, Some(4242));
            }
            let snapshot = follower.snapshot();
            assert!(snapshot.running && snapshot.locked, "{source:?}: {snapshot:?}");
        }
    }

    #[test]
    fn untagged_feed_is_unchanged_for_midi_port_configuration() {
        let mut follower = ExternalSyncFollower::new(
            SyncSource::MidiPort(2),
            SyncProtocol::MidiClock,
            true,
        );
        follower.feed(&[0xfa], 0);
        for index in 1..=24u64 {
            follower.feed(&[0xf8], index * 20_833);
        }
        assert!(follower.snapshot().locked);
    }

    #[test]
    fn mmc_device_id_filters_other_devices_but_accepts_broadcast_and_matching() {
        let mut follower = clock_follower();
        follower.configure_with_mmc_device_id(
            SyncSource::MidiPort(1),
            SyncProtocol::MidiClock,
            true,
            7,
        );
        assert_eq!(follower.snapshot().mmc_device_id, 7);
        // Addressed to device 8: ignored entirely (no event, no state).
        let wrong_play = encode_mmc(8, MmcCommand::Play).unwrap();
        assert!(follower.feed(&wrong_play, 0).is_empty());
        assert!(!follower.snapshot().running);
        // Broadcast 0x7F: accepted per MMC spec.
        let broadcast_play = encode_mmc(0x7f, MmcCommand::Play).unwrap();
        assert_eq!(
            follower.feed(&broadcast_play, 1_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        assert!(follower.snapshot().running);
        // Wrong-device Stop must not stop us; matching Stop does.
        let wrong_stop = encode_mmc(8, MmcCommand::Stop).unwrap();
        assert!(follower.feed(&wrong_stop, 2_000).is_empty());
        assert!(follower.snapshot().running);
        let matching_stop = encode_mmc(7, MmcCommand::Stop).unwrap();
        assert_eq!(
            follower.feed(&matching_stop, 3_000),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Stop)]
        );
        assert!(!follower.snapshot().running);
        // Locate honors the same filter.
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        let wrong_locate = encode_mmc_locate(9, tc, 0).unwrap();
        assert!(follower.feed(&wrong_locate, 4_000).is_empty());
        assert_eq!(follower.snapshot().timecode, None);
        let matching_locate = encode_mmc_locate(7, tc, 0).unwrap();
        assert_eq!(
            follower.feed(&matching_locate, 5_000),
            vec![ExternalSyncFeedEvent::MmcLocate(tc)]
        );
        assert_eq!(follower.snapshot().timecode, Some(tc));
        // Broadcast-configured (the default) accepts any addressed
        // device, preserving the pre-filter behavior for settings
        // that never named a device.
        let mut any_device = clock_follower();
        assert_eq!(any_device.snapshot().mmc_device_id, 0x7f);
        let addressed_play = encode_mmc(3, MmcCommand::Play).unwrap();
        assert_eq!(
            any_device.feed(&addressed_play, 0),
            vec![ExternalSyncFeedEvent::Mmc(MmcCommand::Play)]
        );
        // Plain `configure` is a full reset back to broadcast/any.
        follower.configure(SyncSource::MidiPort(1), SyncProtocol::MidiClock, true);
        assert_eq!(follower.snapshot().mmc_device_id, 0x7f);
        // `from_settings` carries the settings device id through.
        let mut settings = mtc_settings(30, 1);
        settings.mmc_device_id = 7;
        let from_settings = ExternalSyncFollower::from_settings(&settings).unwrap();
        assert_eq!(from_settings.snapshot().mmc_device_id, 7);
    }

    #[test]
    fn mtc_full_frame_honors_device_filter_in_mtc_mode_quarter_frames_unchanged() {
        // Semantics table (MTC mode, lock_frames=1 so a single accepted
        // frame locks — any ingest of a rejected frame would show):
        // configured=7: wire 8 ignored, wire 7 accepted, wire 0x7f
        // accepted; unconfigured (0x7f): wire 8 accepted. Quarter
        // frames have no device byte and stay unfiltered.
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 25,
        };
        let mtc_follower = |mmc_device_id: u8| {
            let mut settings = mtc_settings(25, 1);
            settings.mmc_device_id = mmc_device_id;
            ExternalSyncFollower::from_settings(&settings).unwrap()
        };
        // Wrong device: no event, no timecode record, no lock ingest.
        let mut wrong = mtc_follower(7);
        let wrong_frame = tc.mtc_full_frame(8).unwrap().to_vec();
        assert!(wrong.feed(&wrong_frame, 0).is_empty());
        let ignored = wrong.snapshot();
        assert_eq!(ignored.timecode, None);
        assert!(!ignored.running && !ignored.locked);
        assert!(wrong.transport_position(48_000.0, 120.0).is_none());
        // Matching device and broadcast both accepted when configured.
        for wire_device in [7, 0x7f] {
            let mut accepted = mtc_follower(7);
            let frame = tc.mtc_full_frame(wire_device).unwrap().to_vec();
            assert_eq!(
                accepted.feed(&frame, 0),
                vec![ExternalSyncFeedEvent::MtcTimecode(tc)],
                "wire device {wire_device:#x}"
            );
            let snapshot = accepted.snapshot();
            assert_eq!(snapshot.timecode, Some(tc));
            assert!(snapshot.running && snapshot.locked);
            assert_eq!(
                accepted
                    .transport_position(48_000.0, 120.0)
                    .unwrap()
                    .timecode,
                Some(tc)
            );
        }
        // Unconfigured (broadcast default): any addressed device accepted.
        let mut any_device = mtc_follower(0x7f);
        assert_eq!(any_device.snapshot().mmc_device_id, 0x7f);
        let frame = tc.mtc_full_frame(8).unwrap().to_vec();
        assert_eq!(
            any_device.feed(&frame, 0),
            vec![ExternalSyncFeedEvent::MtcTimecode(tc)]
        );
        assert!(any_device.snapshot().locked);
        // Port filter still gates full frames before device assembly:
        // matching device on the wrong port is dropped whole.
        let mut wrong_port = mtc_follower(7);
        let frame = tc.mtc_full_frame(7).unwrap().to_vec();
        assert!(wrong_port.feed_sourced(&frame, 0, Some(2)).is_empty());
        assert_eq!(wrong_port.snapshot().timecode, None);
        assert!(!wrong_port.snapshot().locked);
        // Quarter frames carry no device byte: unchanged, still
        // assemble and lock a device-configured follower.
        let mut quarter = mtc_follower(7);
        let events = feed_mtc_tc(&mut quarter, tc, 0);
        assert!(events.contains(&ExternalSyncFeedEvent::MtcTimecode(tc)));
        assert!(quarter.snapshot().locked);
        assert_eq!(quarter.snapshot().timecode, Some(tc));
    }

    #[test]
    fn host_sourced_seam_filters_wrong_port_and_stores_mmc_device() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        configure_host_external_sync(SyncSource::MidiPort(2), SyncProtocol::MidiClock, true, 7, TimecodeLockPreferences::default());
        assert_eq!(host_external_sync_snapshot().mmc_device_id, 7);
        // Port 1 through the sourced seam: no start, no lock, no ticks.
        feed_external_sync_from_host_sourced(&[0xfa], 0, Some(1));
        for index in 1..=24u64 {
            feed_external_sync_from_host_sourced(&[0xf8], index * 20_833, Some(1));
        }
        let ignored = host_external_sync_snapshot();
        assert!(!ignored.running && !ignored.locked);
        assert_eq!(ignored.clock_ticks, 0);
        // Port 2 locks; the device filter applies even untagged.
        feed_external_sync_from_host_sourced(&[0xfa], 0, Some(2));
        for index in 1..=24u64 {
            feed_external_sync_from_host_sourced(&[0xf8], index * 20_833, Some(2));
        }
        assert!(host_external_sync_snapshot().locked);
        let wrong_stop = encode_mmc(8, MmcCommand::Stop).unwrap();
        feed_external_sync_from_host(&wrong_stop, 600_000);
        assert!(host_external_sync_snapshot().running);
        let matching_stop = encode_mmc(7, MmcCommand::Stop).unwrap();
        feed_external_sync_from_host(&matching_stop, 620_000);
        assert!(!host_external_sync_snapshot().running);
        reset_host_external_sync();
    }

    fn feed_host_mtc_tc(tc: Timecode, start_us: u64) {
        for part in 0..8u8 {
            let data = tc.mtc_quarter_frame(part).unwrap();
            feed_external_sync_from_host(&[0xf1, data], start_us + u64::from(part) * 1_000);
        }
    }

    #[test]
    fn host_configure_seam_locks_drop_frame_stream_via_auto_detect() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        // The host fallback route (no project rate carried by the
        // caller): nominal 30, auto-detect on. A DF wire stream
        // (fps=29) must lock against adopted 29, unlike the old
        // strict-default seam which rejected every DF frame.
        configure_host_external_sync(
            SyncSource::MidiPort(1),
            SyncProtocol::Mtc,
            true,
            0x7f,
            TimecodeLockPreferences {
                lock_frames: 3,
                ..TimecodeLockPreferences::host_auto_detect()
            },
        );
        let labels: [(u8, u8, u8); 5] = [(0, 59, 27), (0, 59, 28), (0, 59, 29), (1, 0, 2), (1, 0, 3)];
        let mut boundary_position: Option<u64> = None;
        for (index, (minutes, seconds, frames)) in labels.iter().enumerate() {
            let tc = Timecode {
                hours: 0,
                minutes: *minutes,
                seconds: *seconds,
                frames: *frames,
                fps: 29,
            };
            feed_host_mtc_tc(tc, 1_000_000 + index as u64 * 40_000);
            let snapshot = host_external_sync_snapshot();
            assert_eq!(snapshot.project_fps, 30, "nominal default stands");
            assert_eq!(snapshot.detected_fps, Some(29), "frame {index}");
            if index >= 2 {
                assert!(snapshot.locked && snapshot.running, "frame {index}: {snapshot:?}");
            } else {
                assert!(!snapshot.locked, "frame {index} below 3-frame lock");
            }
            if index == 2 {
                boundary_position = Some(
                    host_transport_position(48_000.0, 120.0).unwrap().samples,
                );
            }
            if index == 3 {
                let after = host_transport_position(48_000.0, 120.0).unwrap();
                let delta = after.samples - boundary_position.unwrap();
                assert!((1600..=1603).contains(&delta), "DF boundary delta {delta}");
                assert_eq!(after.timecode, Some(tc));
            }
        }
        reset_host_external_sync();
    }

    #[test]
    fn host_configure_seam_locks_24_and_25fps_streams_via_auto_detect() {
        let _guard = crate::tests::native_engine_test_guard();
        for fps in [24u8, 25u8] {
            reset_host_external_sync();
            configure_host_external_sync(
                SyncSource::MidiPort(1),
                SyncProtocol::Mtc,
                true,
                0x7f,
                TimecodeLockPreferences {
                    lock_frames: 3,
                    ..TimecodeLockPreferences::host_auto_detect()
                },
            );
            for index in 0..3u64 {
                let tc = Timecode::from_frame_index(100 + index, fps).unwrap();
                feed_host_mtc_tc(tc, 2_000_000 + index * 40_000);
            }
            let snapshot = host_external_sync_snapshot();
            assert!(snapshot.enabled && snapshot.running && snapshot.locked, "fps {fps}: {snapshot:?}");
            assert_eq!(snapshot.detected_fps, Some(fps), "fps {fps}");
            let expected = ((102.0 * 48_000.0) / f64::from(fps)).round() as u64;
            assert_eq!(
                host_transport_position(48_000.0, 120.0).unwrap().samples,
                expected,
                "fps {fps}"
            );
        }
        reset_host_external_sync();
    }

    #[test]
    fn host_configure_seam_strict_30_rejects_drop_frame_honestly() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        // Declared design for explicit preferences: strict
        // project_fps=30 + auto-detect off (a caller that really did
        // carry a 30 fps project) + a DF stream => honest idle, never
        // a false lock; the assembled timecode is still tracked.
        configure_host_external_sync(
            SyncSource::MidiPort(1),
            SyncProtocol::Mtc,
            true,
            0x7f,
            TimecodeLockPreferences {
                lock_frames: 3,
                ..TimecodeLockPreferences::default()
            },
        );
        let mut last_tc = Timecode {
            hours: 0,
            minutes: 0,
            seconds: 0,
            frames: 0,
            fps: 29,
        };
        for index in 0..5u64 {
            last_tc = Timecode::from_frame_index(1_795 + index, 29).unwrap();
            feed_host_mtc_tc(last_tc, 3_000_000 + index * 40_000);
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.enabled && !snapshot.locked, "DF vs strict 30: {snapshot:?}");
        assert_eq!(snapshot.project_fps, 30);
        assert_eq!(snapshot.detected_fps, None);
        assert_eq!(snapshot.timecode, Some(last_tc));
        assert_eq!(host_transport_position(48_000.0, 120.0), None);
        // The same follower locks a genuine 30 fps stream, so the
        // idle above is rate honesty, not a broken seam.
        for index in 0..3u64 {
            let tc = Timecode::from_frame_index(900 + index, 30).unwrap();
            feed_host_mtc_tc(tc, 4_000_000 + index * 33_333);
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.locked && snapshot.running, "{snapshot:?}");
        assert_eq!(snapshot.detected_fps, Some(30));
        reset_host_external_sync();
    }

    #[test]
    fn host_configure_seam_explicit_29_preferences_lock_drop_frame() {
        let _guard = crate::tests::native_engine_test_guard();
        reset_host_external_sync();
        // Preferred plumbing: preferences carrying a real project
        // rate route through the seam verbatim and lock DF strictly.
        configure_host_external_sync(
            SyncSource::MidiPort(1),
            SyncProtocol::Mtc,
            true,
            0x7f,
            TimecodeLockPreferences {
                lock_frames: 3,
                project_fps: 29,
                ..TimecodeLockPreferences::default()
            },
        );
        for index in 0..3u64 {
            let tc = Timecode::from_frame_index(1_798 + index, 29).unwrap();
            feed_host_mtc_tc(tc, 5_000_000 + index * 40_000);
        }
        let snapshot = host_external_sync_snapshot();
        assert!(snapshot.locked && snapshot.running, "{snapshot:?}");
        assert_eq!(snapshot.project_fps, 29);
        assert_eq!(snapshot.detected_fps, Some(29));
        assert!(host_transport_position(48_000.0, 120.0).is_some());
        reset_host_external_sync();
    }
}
