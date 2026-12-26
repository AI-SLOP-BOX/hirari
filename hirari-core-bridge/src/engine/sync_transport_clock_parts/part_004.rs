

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
