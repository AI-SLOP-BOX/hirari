/// Deterministic external MIDI Clock/MTC/LTC transport conversion.

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub enum SyncProtocol {
    MidiClock,
    Mtc,
    Ltc,
}
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub enum SyncSource {
    Internal,
    MidiPort(u32),
    AudioDevice(u32),
    Network(u16),
}
impl SyncSource {
    pub fn validate(self) -> bool {
        match self {
            Self::Internal => true,
            Self::MidiPort(id) | Self::AudioDevice(id) => id != 0,
            Self::Network(port) => port != 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MmcCommand {
    Stop,
    Play,
    DeferredPlay,
    RecordPunchIn,
    RecordPunchOut,
    FastForward,
    Rewind,
}

/// Decodes a standard MIDI Machine Control universal-real-time packet.
pub fn decode_mmc(bytes: &[u8]) -> Option<MmcCommand> {
    // Universal real-time SysEx: F0 7F <device-id> 06 <command> F7.
    if bytes.len() != 6
        || bytes[0] != 0xf0
        || bytes[1] != 0x7f
        || bytes[2] > 0x7f
        || bytes[3] != 0x06
        || bytes[5] != 0xf7
    {
        return None;
    }
    match bytes[4] {
        0x01 => Some(MmcCommand::Stop),
        0x02 => Some(MmcCommand::Play),
        0x03 => Some(MmcCommand::DeferredPlay),
        0x05 => Some(MmcCommand::RecordPunchIn),
        0x06 => Some(MmcCommand::RecordPunchOut),
        0x04 => Some(MmcCommand::FastForward),
        0x09 => Some(MmcCommand::Rewind),
        _ => None,
    }
}

pub fn encode_mmc(device_id: u8, command: MmcCommand) -> Option<[u8; 6]> {
    if device_id > 0x7f {
        return None;
    }
    let code = match command {
        MmcCommand::Stop => 0x01,
        MmcCommand::Play => 0x02,
        MmcCommand::DeferredPlay => 0x03,
        MmcCommand::FastForward => 0x04,
        MmcCommand::RecordPunchIn => 0x05,
        MmcCommand::RecordPunchOut => 0x06,
        MmcCommand::Rewind => 0x09,
    };
    Some([0xf0, 0x7f, device_id, 0x06, code, 0xf7])
}

/// Encode the MMC Locate "target" command used when the project cursor moves
/// while external synchronization is active.
pub fn encode_mmc_locate(device_id: u8, timecode: Timecode, subframes: u8) -> Option<[u8; 13]> {
    // Rates outside the MTC wire domain have no faithful representation;
    // refuse rather than emit labels a receiver would have to guess at.
    if device_id > 0x7f
        || subframes > 99
        || timecode.validate().is_err()
        || fps_code(timecode.fps).is_none()
    {
        return None;
    }
    Some([
        0xf0,
        0x7f,
        device_id,
        0x06,
        0x44,
        0x06,
        0x01,
        timecode.hours,
        timecode.minutes,
        timecode.seconds,
        timecode.frames,
        subframes,
        0xf7,
    ])
}

pub fn decode_mmc_locate(bytes: &[u8]) -> Option<(u8, Timecode, u8)> {
    if bytes.len() != 13
        || bytes[0] != 0xf0
        || bytes[1] != 0x7f
        || bytes[2] > 0x7f
        || bytes[3..7] != [0x06, 0x44, 0x06, 0x01]
        || bytes[12] != 0xf7
        || bytes[11] > 99
    {
        return None;
    }
    // MMC Locate does not carry a frame-rate code. Validate the position
    // against the project/default rate supplied by this boundary (30 fps).
    let timecode = Timecode {
        hours: bytes[7],
        minutes: bytes[8],
        seconds: bytes[9],
        frames: bytes[10],
        fps: 30,
    };
    timecode.validate().ok()?;
    Some((bytes[2], timecode, bytes[11]))
}

/// Host-independent external transport state machine. Device adapters feed
/// MIDI clock ticks or MTC frames here; the UI can consume one coherent state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExternalSyncController {
    pub source: SyncSource,
    pub protocol: SyncProtocol,
    pub enabled: bool,
    pub running: bool,
    pub beat: f64,
    pub timecode: Option<Timecode>,
}
impl Default for ExternalSyncController {
    fn default() -> Self {
        Self {
            source: SyncSource::Internal,
            protocol: SyncProtocol::MidiClock,
            enabled: false,
            running: false,
            beat: 0.0,
            timecode: None,
        }
    }
}
impl ExternalSyncController {
    pub fn select_source(&mut self, source: SyncSource) {
        if source.validate() {
            self.source = source;
            self.running = false;
        }
    }
    pub fn configure(&mut self, protocol: SyncProtocol, enabled: bool) {
        self.protocol = protocol;
        self.enabled = enabled;
        if !enabled {
            self.running = false;
        }
    }
    /// Clears transport position while keeping source/protocol/enabled.
    /// Used by reconfiguration so no beat/timecode survives a switch.
    pub fn reset(&mut self) {
        self.running = false;
        self.beat = 0.0;
        self.timecode = None;
    }
    pub fn start(&mut self) {
        if self.enabled {
            self.running = true;
        }
    }
    pub fn stop(&mut self) {
        self.running = false;
    }
    pub fn set_beat(&mut self, beat: f64) -> Result<(), &'static str> {
        if !beat.is_finite() || beat < 0.0 {
            return Err("invalid sync beat");
        }
        self.beat = beat;
        Ok(())
    }
    pub fn apply_mmc(&mut self, command: MmcCommand) -> bool {
        if !self.enabled {
            return false;
        }
        match command {
            MmcCommand::Stop | MmcCommand::RecordPunchOut => self.stop(),
            MmcCommand::Play | MmcCommand::DeferredPlay | MmcCommand::RecordPunchIn => self.start(),
            MmcCommand::FastForward => {
                self.running = true;
                self.beat = (self.beat + 4.0).min(f64::MAX);
            }
            MmcCommand::Rewind => {
                self.running = true;
                self.beat = (self.beat - 4.0).max(0.0);
            }
        }
        true
    }
    pub fn clock_tick(&mut self) {
        if self.enabled && self.protocol == SyncProtocol::MidiClock {
            self.running = true;
            self.beat = (self.beat + 1.0 / 24.0).min(f64::MAX);
        }
    }
    pub fn set_timecode(&mut self, tc: Timecode) -> Result<(), &'static str> {
        tc.validate()?;
        self.timecode = Some(tc);
        if self.enabled && self.protocol == SyncProtocol::Mtc {
            self.running = true;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Timecode {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
    pub fps: u8,
}

impl Timecode {
    /// `fps == 29` denotes SMPTE 29.97 drop-frame: labels count at a
    /// nominal 30/s (frame numbers 0..=29, with `;00`/`;01` skipped at
    /// most minute boundaries) while the true rate is 30000/1001.
    /// `fps == 30` is non-drop 30. No extra flag field is carried, so
    /// 24/25/30 construction sites and JSON stay byte-identical.
    pub fn is_drop_frame(&self) -> bool {
        self.fps == 29
    }

    /// Labels-per-second used by nominal counting: 30 for drop-frame.
    fn nominal_fps(&self) -> u8 {
        if self.fps == 29 {
            30
        } else {
            self.fps
        }
    }

    /// True playback rate: 29.97 (30000/1001) for drop-frame, else `fps`.
    pub fn effective_frame_rate(&self) -> f64 {
        if self.fps == 29 {
            30_000.0 / 1_001.0
        } else {
            f64::from(self.fps)
        }
    }

    /// Label-domain validation. The `fps` value itself is not restricted
    /// to the MTC wire domain: generic label rates are a supported
    /// feature (`from_frame_index` and the manual JSON MTC boundary
    /// share the frame-rate range the timeline contract admits,
    /// 1..=240), the sync lock restricts the project rate separately
    /// (`valid_sync_fps`), and the MTC wire encoders below refuse
    /// rates that have no wire code.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.hours > 23
            || self.minutes > 59
            || self.seconds > 59
            || self.fps == 0
            || self.fps > 240
            || self.frames >= self.nominal_fps()
        {
            return Err("invalid timecode");
        }
        // Drop-frame labels `;00`/`;01` at second 0 do not exist when
        // the total minute is not a multiple of ten. Such labels are
        // exactly the ones the DF correction in `frame_index`
        // (`nominal - 2 * (total_minutes - total_minutes / 10)`) would
        // map onto a valid label's index (e.g. `00:01:00;00` onto
        // `00:00:59;28`), breaking lock continuity, so reject them.
        // `hours * 60` is a multiple of ten, so this is also
        // `minutes % 10 != 0`. Non-drop rates (incl. fps=30) keep
        // `;00`/`;01` at every minute boundary.
        if self.fps == 29 && self.seconds == 0 && self.frames < 2 {
            let total_minutes = self.hours as u64 * 60 + self.minutes as u64;
            if total_minutes % 10 != 0 {
                return Err("invalid drop-frame timecode");
            }
        }
        Ok(())
    }

    /// Nominal label count (30-based for drop-frame), before any
    /// dropped-label correction.
    fn nominal_frame_index(&self) -> u64 {
        (((self.hours as u64 * 60 + self.minutes as u64) * 60 + self.seconds as u64)
            * u64::from(self.nominal_fps()))
            + self.frames as u64
    }

    /// Continuous frame count. For drop-frame (`fps == 29`) this is the
    /// DF-corrected index: nominal 30-based index minus 2 per dropped
    /// minute, i.e. `2 * (total_minutes - total_minutes / 10)`, so
    /// `00:00:59;29 -> 00:01:00;02` differs by exactly 1. All other
    /// rates (including non-drop 30) return the nominal index unchanged.
    pub fn frame_index(&self) -> u64 {
        if self.fps == 29 {
            let total_minutes = self.hours as u64 * 60 + self.minutes as u64;
            let dropped = 2 * (total_minutes - total_minutes / 10);
            self.nominal_frame_index().saturating_sub(dropped)
        } else {
            self.nominal_frame_index()
        }
    }

    /// Index used for lock continuity: DF-corrected for drop-frame,
    /// nominal otherwise. Equals [`Self::frame_index`] by construction,
    /// named at call sites so the DF correction is explicit.
    pub fn continuity_index(&self) -> u64 {
        self.frame_index()
    }

    /// Returns the nominal 30-fps frame count for SMPTE 29.97 drop-frame
    /// timecode. The two skipped frame numbers at most minute boundaries are
    /// excluded; non-29.97 timecodes use the ordinary frame index.
    pub fn drop_frame_index(&self) -> Result<u64, &'static str> {
        self.validate()?;
        if self.fps == 29 {
            // frame_index() is already DF-corrected; do not subtract twice.
            return Ok(self.frame_index());
        }
        if self.fps != 30 {
            return Ok(self.frame_index());
        }
        // Legacy fps==30 helper semantics: interpret the labels as DF.
        let total_minutes = self.hours as u64 * 60 + self.minutes as u64;
        let dropped = 2 * (total_minutes - total_minutes / 10);
        Ok(self.nominal_frame_index().saturating_sub(dropped))
    }

    pub fn from_drop_frame_index(mut index: u64) -> Result<Self, &'static str> {
        // Drop-frame timecodes carry fps=29 (nominal-30 labels, 29.97 rate).
        let fps = 29u8;
        let frames_per_ten_minutes = 17_982u64;
        let ten_minute_blocks = index / frames_per_ten_minutes;
        index %= frames_per_ten_minutes;
        let mut minute = 0u64;
        for candidate in 0..10u64 {
            // Minute 0 carries 1800 frames; minutes 1..=9 carry 1798
            // (their ;00/;01 labels are dropped, including minute 9,
            // whose successor minute 10 is the next ten-minute block).
            let capacity = if candidate == 0 { 1_800 } else { 1_798 };
            if index < capacity {
                minute = candidate;
                break;
            }
            index -= capacity;
        }
        let total_minutes = ten_minute_blocks * 10 + minute;
        let nominal_frame =
            ten_minute_blocks * 18_000 + minute * 1_800 + index + if minute > 0 { 2 } else { 0 };
        let hours = ((total_minutes / 60) % 24) as u8;
        let minutes = (total_minutes % 60) as u8;
        let seconds = ((nominal_frame / 30) % 60) as u8;
        let frames = (nominal_frame % 30) as u8;
        Self {
            hours,
            minutes,
            seconds,
            frames,
            fps,
        }
        .validate()?;
        Ok(Self {
            hours,
            minutes,
            seconds,
            frames,
            fps,
        })
    }

    pub fn from_frame_index(mut index: u64, fps: u8) -> Result<Self, &'static str> {
        if fps == 0 || fps > 240 {
            return Err("invalid timecode frame rate");
        }
        if fps == 29 {
            // Index is the DF-corrected continuous count for 29.97.
            return Self::from_drop_frame_index(index);
        }
        let frames = (index % fps as u64) as u8;
        index /= fps as u64;
        let seconds = (index % 60) as u8;
        index /= 60;
        let minutes = (index % 60) as u8;
        let hours = ((index / 60) % 24) as u8;
        Ok(Self {
            hours,
            minutes,
            seconds,
            frames,
            fps,
        })
    }

    /// Encodes the data byte of one MIDI Time Code quarter-frame message.
    /// Send it after status byte 0xF1; `part` is 0..=7.
    pub fn mtc_quarter_frame(&self, part: u8) -> Result<u8, &'static str> {
        self.validate()?;
        if part > 7 {
            return Err("invalid MTC quarter-frame part");
        }
        // Refuse rates with no wire code on every part, not only part 7,
        // so a partial frame is never emitted for an unencodable rate.
        let rate_code = fps_code(self.fps).ok_or("invalid MTC frame rate")?;
        let nibble = match part {
            0 => self.frames & 0x0f,
            1 => self.frames >> 4,
            2 => self.seconds & 0x0f,
            3 => self.seconds >> 4,
            4 => self.minutes & 0x0f,
            5 => self.minutes >> 4,
            6 => self.hours & 0x0f,
            _ => (self.hours >> 4) | rate_code << 1,
        };
        Ok((part << 4) | nibble)
    }

    /// Universal real-time MTC Full Frame message for locate/chase setup.
    pub fn mtc_full_frame(&self, device_id: u8) -> Result<[u8; 10], &'static str> {
        self.validate()?;
        if device_id > 0x7f {
            return Err("invalid MTC device id");
        }
        let rate_code = fps_code(self.fps).ok_or("invalid MTC frame rate")?;
        let hours_and_rate = self.hours | (rate_code << 5);
        Ok([
            0xf0,
            0x7f,
            device_id,
            0x01,
            0x01,
            hours_and_rate,
            self.minutes,
            self.seconds,
            self.frames,
            0xf7,
        ])
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct MtcDestination {
    pub port_id: u32,
    pub enabled: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct MtcOutputRouter {
    pub destinations: Vec<MtcDestination>,
    pub device_id: u8,
    pub follows_project_time: bool,
}

impl MtcOutputRouter {
    pub fn active_ports(&self) -> Vec<u32> {
        let mut ports = self
            .destinations
            .iter()
            .filter(|destination| destination.enabled)
            .map(|destination| destination.port_id)
            .collect::<Vec<_>>();
        ports.sort_unstable();
        ports
    }

    pub fn locate_messages(&self, timecode: Timecode) -> Result<Vec<(u32, Vec<u8>)>, &'static str> {
        if !self.validate() || !self.follows_project_time {
            return Err("MTC output is not configured to follow project time");
        }
        let message = timecode.mtc_full_frame(self.device_id)?.to_vec();
        Ok(self
            .active_ports()
            .into_iter()
            .map(|port| (port, message.clone()))
            .collect())
    }

    pub fn quarter_frame_messages(
        &self,
        timecode: Timecode,
        part: u8,
    ) -> Result<Vec<(u32, [u8; 2])>, &'static str> {
        if !self.validate() {
            return Err("invalid MTC output configuration");
        }
        let data = timecode.mtc_quarter_frame(part)?;
        Ok(self
            .active_ports()
            .into_iter()
            .map(|port| (port, [0xf1, data]))
            .collect())
    }

    pub fn validate(&self) -> bool {
        self.device_id <= 0x7f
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

fn fps_code(fps: u8) -> Option<u8> {
    // 29 is SMPTE 29.97 drop-frame (code 3); 30 is non-drop (code 2).
    // 24/25/30 codes are unchanged, so their bytes are identical.
    // No catch-all: rates outside the wire domain return `None` and
    // the encoders refuse them instead of silently emitting code 3.
    match fps {
        24 => Some(0),
        25 => Some(1),
        30 => Some(2),
        29 => Some(3),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MtcDecoder {
    parts: [u8; 8],
    received: u8,
}

impl MtcDecoder {
    pub fn reset(&mut self) {
        self.parts = [0; 8];
        self.received = 0;
    }
    pub fn received_parts(&self) -> u8 {
        self.received.count_ones() as u8
    }

    pub fn push(&mut self, data_byte: u8) -> Result<Option<Timecode>, &'static str> {
        let part = data_byte >> 4;
        if part > 7 {
            return Err("invalid MTC quarter-frame part");
        }
        self.parts[part as usize] = data_byte & 0x0f;
        self.received |= 1 << part;
        if self.received != 0xff {
            return Ok(None);
        }
        // Code 3 is no longer folded onto 30: it is 29.97 drop-frame,
        // carried as fps=29 (see Timecode::is_drop_frame). Codes above
        // 3 (garbage bit 3) keep the historical pooling onto 30.
        let fps = match self.parts[7] >> 1 {
            0 => 24,
            1 => 25,
            2 => 30,
            3 => 29,
            _ => 30,
        };
        let timecode = Timecode {
            frames: self.parts[0] | ((self.parts[1] & 1) << 4),
            seconds: self.parts[2] | ((self.parts[3] & 3) << 4),
            minutes: self.parts[4] | ((self.parts[5] & 3) << 4),
            hours: self.parts[6] | ((self.parts[7] & 1) << 4),
            fps,
        };
        self.reset();
        // Rejects out-of-range labels and nonexistent drop-frame
        // labels (`;00`/`;01` at dropped minute boundaries) instead of
        // assembling a colliding continuity index. The decoder is
        // already reset, so the next frame assembles cleanly.
        timecode.validate()?;
        Ok(Some(timecode))
    }
}

pub fn midi_clock_ticks_to_beats(ticks: u32) -> f64 {
    ticks as f64 / 24.0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts_clock_and_validates_timecode() {
        assert_eq!(midi_clock_ticks_to_beats(48), 2.0);
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        assert!(tc.validate().is_ok());
        assert_eq!(tc.frame_index(), 111702);
        assert_eq!(tc.drop_frame_index().unwrap(), 111590);
        assert!(Timecode { frames: 30, ..tc }.validate().is_err());
        let restored = Timecode::from_frame_index(tc.frame_index(), 30).unwrap();
        assert_eq!(restored, tc);
        // from_drop_frame_index now yields a true DF timecode (fps=29)
        // with the same labels; fps=30 non-drop above is unchanged.
        assert_eq!(
            Timecode::from_drop_frame_index(tc.drop_frame_index().unwrap()).unwrap(),
            Timecode { fps: 29, ..tc }
        );
        assert_eq!(tc.mtc_quarter_frame(0).unwrap(), 12);
        assert!(tc.mtc_quarter_frame(8).is_err());
        let mut decoder = MtcDecoder::default();
        let mut decoded = None;
        for part in 0..8 {
            decoded = decoder.push(tc.mtc_quarter_frame(part).unwrap()).unwrap();
        }
        assert_eq!(decoded, Some(tc));
    }
    #[test]
    fn decodes_mmc_transport_commands() {
        assert_eq!(
            decode_mmc(&[0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7]),
            Some(MmcCommand::Play)
        );
        assert_eq!(
            decode_mmc(&[0xf0, 0x7f, 0x7f, 0x06, 0x01, 0xf7]),
            Some(MmcCommand::Stop)
        );
        assert_eq!(decode_mmc(&[0xf0, 0x7f, 0x7f, 0x01, 0x02, 0xf7]), None);
        assert_eq!(decode_mmc(&[0xf0, 0x7f, 0x80, 0x06, 0x02, 0xf7]), None);
        assert_eq!(
            decode_mmc(&[0xf0, 0x7f, 0x7f, 0x06, 0x02, 0xf7, 0x00]),
            None
        );
    }

    #[test]
    fn mmc_locate_round_trips_project_cursor_position() {
        let timecode = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 30,
        };
        let packet = encode_mmc_locate(7, timecode, 25).unwrap();
        assert_eq!(decode_mmc_locate(&packet), Some((7, timecode, 25)));
        assert!(encode_mmc_locate(128, timecode, 0).is_none());
        assert!(encode_mmc_locate(7, timecode, 100).is_none());
    }

    #[test]
    fn routes_mtc_full_frame_and_quarter_frames_to_enabled_ports() {
        let router = MtcOutputRouter {
            destinations: vec![
                MtcDestination {
                    port_id: 9,
                    enabled: true,
                },
                MtcDestination {
                    port_id: 3,
                    enabled: false,
                },
                MtcDestination {
                    port_id: 7,
                    enabled: true,
                },
            ],
            device_id: 0x7f,
            follows_project_time: true,
        };
        let timecode = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 25,
        };
        let locate = router.locate_messages(timecode).unwrap();
        assert_eq!(
            locate.iter().map(|(port, _)| *port).collect::<Vec<_>>(),
            vec![7, 9]
        );
        assert!(locate
            .iter()
            .all(|(_, bytes)| bytes == &vec![0xf0, 0x7f, 0x7f, 0x01, 0x01, 0x21, 2, 3, 12, 0xf7]));
        assert_eq!(
            router.quarter_frame_messages(timecode, 0).unwrap(),
            vec![(7, [0xf1, 12]), (9, [0xf1, 12])]
        );
        assert!(router.quarter_frame_messages(timecode, 8).is_err());
        assert!(router.validate());
    }

    #[test]
    fn drop_frame_labels_round_trip_and_index_is_continuous() {
        // 00:00:59;29 -> 00:01:00;02 is one real frame (nominal +3).
        let before = Timecode {
            hours: 0,
            minutes: 0,
            seconds: 59,
            frames: 29,
            fps: 29,
        };
        let after = Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 2,
            fps: 29,
        };
        assert!(before.validate().is_ok() && after.validate().is_ok());
        assert!(before.is_drop_frame() && after.is_drop_frame());
        assert!(!Timecode { fps: 30, ..after }.is_drop_frame());
        assert_eq!(before.frame_index(), 1_799);
        assert_eq!(after.frame_index(), 1_800);
        assert_eq!(after.continuity_index() - before.continuity_index(), 1);
        assert_eq!(before.drop_frame_index().unwrap(), before.frame_index());
        assert_eq!(after.drop_frame_index().unwrap(), after.frame_index());
        // No drop at the ten-minute boundary: 00:09:59;29 -> 00:10:00;00.
        let nine = Timecode { minutes: 9, ..before };
        let ten = Timecode {
            minutes: 10,
            seconds: 0,
            frames: 0,
            fps: 29,
            ..before
        };
        assert_eq!(ten.frame_index() - nine.frame_index(), 1);
        assert_eq!(Timecode::from_frame_index(ten.frame_index(), 29).unwrap(), ten);
        assert_eq!(
            Timecode::from_drop_frame_index(ten.frame_index()).unwrap(),
            ten
        );
        assert_eq!(
            Timecode::from_drop_frame_index(after.frame_index()).unwrap(),
            after
        );
        // Effective rate is true 29.97; 25/30 are untouched.
        assert!((after.effective_frame_rate() - 30_000.0 / 1_001.0).abs() < 1e-12);
        assert_eq!(Timecode { fps: 30, ..after }.effective_frame_rate(), 30.0);
        assert_eq!(Timecode { fps: 25, ..after }.effective_frame_rate(), 25.0);
        // Non-drop 30 keeps its nominal index (byte-identical behaviour).
        let plain30 = Timecode { fps: 30, ..after };
        assert_eq!(plain30.frame_index(), 1_802);
    }

    #[test]
    fn drop_frame_encoder_round_trips_quarter_and_full_frame() {
        let tc = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 29,
        };
        // Quarter-frame: fps_code(29)=3 in bits 1..2 of part 7
        // (hours=1 contributes no high bit): 0x70 | (3 << 1).
        assert_eq!(tc.mtc_quarter_frame(7).unwrap(), 0x76);
        let mut decoder = MtcDecoder::default();
        let mut decoded = None;
        for part in 0..8 {
            decoded = decoder.push(tc.mtc_quarter_frame(part).unwrap()).unwrap();
        }
        assert_eq!(decoded, Some(tc));
        // Full frame: rate code 3 in bits 5..6 of the hours byte.
        let full = tc.mtc_full_frame(0x7f).unwrap();
        assert_eq!((full[5] >> 5) & 0x03, 3);
        assert_eq!(full[5] & 0x1f, tc.hours);
        // 25/30 encodings are byte-identical to before the DF fix.
        let tc30 = Timecode { fps: 30, ..tc };
        assert_eq!(tc30.mtc_quarter_frame(7).unwrap(), 0x74);
        assert_eq!((tc30.mtc_full_frame(0x7f).unwrap()[5] >> 5) & 0x03, 2);
        let tc25 = Timecode { fps: 25, ..tc };
        assert_eq!(tc25.mtc_quarter_frame(7).unwrap(), 0x72);
        assert_eq!(tc25.mtc_full_frame(0x7f).unwrap()[5], 0x21);
    }

    #[test]
    fn drop_frame_validate_rejects_nonexistent_labels() {
        let df = |hours: u8, minutes: u8, seconds: u8, frames: u8| Timecode {
            hours,
            minutes,
            seconds,
            frames,
            fps: 29,
        };
        // Valid across minute boundaries: last frame before a drop,
        // first label after a drop, and `;00`/`;01` at ten-minute
        // boundaries (including inside a later hour) where no drop is.
        for tc in [
            df(0, 0, 59, 29),
            df(0, 1, 0, 2),
            df(0, 10, 0, 0),
            df(0, 10, 0, 1),
            df(1, 10, 0, 0),
            df(0, 0, 0, 0),
            df(0, 0, 0, 1),
            df(0, 9, 59, 29),
            df(0, 1, 1, 0),
            df(0, 1, 1, 1),
        ] {
            assert!(tc.validate().is_ok(), "expected valid: {tc:?}");
        }
        // Nonexistent: `;00`/`;01` at second 0 of a dropped minute.
        for tc in [
            df(0, 1, 0, 0),
            df(0, 1, 0, 1),
            df(0, 9, 0, 1),
            df(0, 9, 0, 0),
            df(1, 1, 0, 0),
            df(0, 59, 0, 1),
        ] {
            assert!(tc.validate().is_err(), "expected invalid: {tc:?}");
        }
        // Those invalid labels are exactly the colliding ones: the
        // DF-corrected index of `00:01:00;00`/`;01` equals the valid
        // `00:00:59;28`/`;29` indexes respectively.
        assert_eq!(df(0, 1, 0, 0).frame_index(), df(0, 0, 59, 28).frame_index());
        assert_eq!(df(0, 1, 0, 1).frame_index(), df(0, 0, 59, 29).frame_index());
        assert_eq!(df(0, 1, 0, 0).continuity_index(), 1_798);
        // Non-drop rates keep `;00`/`;01` at every minute boundary.
        assert!(Timecode { fps: 30, ..df(0, 1, 0, 0) }.validate().is_ok());
        assert!(Timecode { fps: 30, ..df(0, 1, 0, 1) }.validate().is_ok());
        assert!(Timecode { fps: 25, ..df(0, 1, 0, 1) }.validate().is_ok());
        assert!(Timecode { fps: 24, ..df(0, 1, 0, 0) }.validate().is_ok());
    }

    #[test]
    fn encoders_refuse_unknown_fps_and_invalid_drop_frame_labels() {
        // `fps` stays a generic label rate in `validate()` (manual
        // JSON MTC and `from_frame_index` support rates beyond the
        // wire domain; see the index round-trip below), but no
        // encoder may emit a rate that has no MTC wire code.
        let tc48 = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 48,
        };
        assert!(tc48.validate().is_ok());
        assert_eq!(Timecode::from_frame_index(178_716, 48).unwrap(), tc48);
        for part in 0..8 {
            assert!(tc48.mtc_quarter_frame(part).is_err(), "part {part}");
        }
        assert!(tc48.mtc_full_frame(0x7f).is_err());
        assert!(encode_mmc_locate(7, tc48, 0).is_none());
        let router = MtcOutputRouter {
            destinations: vec![MtcDestination {
                port_id: 7,
                enabled: true,
            }],
            device_id: 0x7f,
            follows_project_time: true,
        };
        assert!(router.locate_messages(tc48).is_err());
        assert!(router.quarter_frame_messages(tc48, 0).is_err());
        assert!(router.quarter_frame_messages(tc48, 7).is_err());
        // fps=0 was already invalid at the label level.
        let tc0 = Timecode { fps: 0, ..tc48 };
        assert!(tc0.validate().is_err());
        assert!(tc0.mtc_full_frame(0x7f).is_err());

        // Nonexistent DF labels are refused by every emit path too
        // (via `validate()`), while the next valid label still emits.
        let bad_df = Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 0,
            fps: 29,
        };
        for part in 0..8 {
            assert!(bad_df.mtc_quarter_frame(part).is_err(), "part {part}");
        }
        assert!(bad_df.mtc_full_frame(0x7f).is_err());
        assert!(encode_mmc_locate(7, bad_df, 0).is_none());
        assert!(router.locate_messages(bad_df).is_err());
        assert!(router.quarter_frame_messages(bad_df, 0).is_err());
        let good_df = Timecode {
            frames: 2,
            ..bad_df
        };
        assert!(good_df.mtc_quarter_frame(7).is_ok());
        assert_eq!(good_df.mtc_full_frame(0x7f).unwrap()[5] >> 5, 3);
    }

    #[test]
    fn generic_frame_rates_follow_the_shared_timeline_range() {
        // Generic label rates admit the same 1..=240 frame-rate range
        // as the timeline contract, at both entry points: a rate the
        // manual JSON boundary validates must also be reconstructible
        // from its frame index (and vice versa), so the label domain
        // round-trips instead of stopping at an arbitrary 120.
        for fps in [48u8, 120, 121, 240] {
            let tc = Timecode {
                hours: 1,
                minutes: 2,
                seconds: 3,
                frames: 12,
                fps,
            };
            assert!(tc.validate().is_ok(), "fps {fps} must stay admitted");
            let index = (((1u64 * 60 + 2) * 60 + 3) * u64::from(fps)) + 12;
            assert_eq!(tc.frame_index(), index, "fps {fps}");
            assert_eq!(
                Timecode::from_frame_index(index, fps).unwrap(),
                tc,
                "fps {fps} must round-trip through its frame index"
            );
        }
        // Outside the shared range both entry points refuse, leaving
        // the previous in-range behaviour (including fps=120) intact.
        for fps in [0u8, 241, 255] {
            assert!(
                Timecode::from_frame_index(0, fps).is_err(),
                "fps {fps} must be refused by from_frame_index"
            );
            let tc = Timecode {
                hours: 1,
                minutes: 2,
                seconds: 3,
                frames: 12,
                fps,
            };
            assert!(tc.validate().is_err(), "fps {fps} must be refused by validate");
        }
        // The generic range is still not the wire domain: a 240 fps
        // label is valid timecode but has no MTC wire code to emit.
        let tc240 = Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 12,
            fps: 240,
        };
        assert_eq!(tc240.effective_frame_rate(), 240.0);
        assert!(tc240.mtc_quarter_frame(0).is_err());
        assert!(tc240.mtc_full_frame(0x7f).is_err());
    }

    #[test]
    fn wire_decoder_rejects_invalid_drop_frame_labels_and_recovers() {
        // Raw quarter-frame bytes for a label encoder cannot produce.
        fn raw(frames: u8, seconds: u8, minutes: u8, hours: u8, rate_code: u8) -> [u8; 8] {
            let nibbles = [
                frames & 0x0f,
                (frames >> 4) & 0x0f,
                seconds & 0x0f,
                (seconds >> 4) & 0x0f,
                minutes & 0x0f,
                (minutes >> 4) & 0x0f,
                hours & 0x0f,
                ((hours >> 4) & 0x01) | (rate_code << 1),
            ];
            let mut bytes = [0u8; 8];
            for (part, nibble) in nibbles.iter().enumerate() {
                bytes[part] = ((part as u8) << 4) | nibble;
            }
            bytes
        }
        // Code 3 (drop-frame) `00:01:00;00` and `00:01:00;01` assemble
        // cleanly through part 6 but the completed frame is rejected
        // (the existing invalid-frame path), leaving no partials.
        for frames in [0u8, 1] {
            let mut decoder = MtcDecoder::default();
            let bytes = raw(frames, 0, 1, 0, 3);
            for part in 0..7 {
                assert_eq!(decoder.push(bytes[part as usize]).unwrap(), None);
            }
            assert!(decoder.push(bytes[7]).is_err(), "frames {frames}");
            assert_eq!(decoder.received_parts(), 0);
        }
        // Recovery: the next valid DF frame `00:01:00;02` decodes.
        let valid = Timecode {
            hours: 0,
            minutes: 1,
            seconds: 0,
            frames: 2,
            fps: 29,
        };
        let mut decoder = MtcDecoder::default();
        let mut decoded = None;
        for byte in raw(2, 0, 1, 0, 3) {
            decoded = decoder.push(byte).unwrap();
        }
        assert_eq!(decoded, Some(valid));
        // Valid DF round-trip through the encoder is unchanged.
        let mut decoder = MtcDecoder::default();
        let mut decoded = None;
        for part in 0..8 {
            decoded = decoder.push(valid.mtc_quarter_frame(part).unwrap()).unwrap();
        }
        assert_eq!(decoded, Some(valid));
    }
}
