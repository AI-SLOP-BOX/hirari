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
    if device_id > 0x7f || subframes > 99 || timecode.validate().is_err() {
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

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.hours > 23
            || self.minutes > 59
            || self.seconds > 59
            || self.fps == 0
            || self.frames >= self.nominal_fps()
        {
            return Err("invalid timecode");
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
        if fps == 0 || fps > 120 {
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
        let nibble = match part {
            0 => self.frames & 0x0f,
            1 => self.frames >> 4,
            2 => self.seconds & 0x0f,
            3 => self.seconds >> 4,
            4 => self.minutes & 0x0f,
            5 => self.minutes >> 4,
            6 => self.hours & 0x0f,
            _ => (self.hours >> 4) | fps_code(self.fps) << 1,
        };
        Ok((part << 4) | nibble)
    }

    /// Universal real-time MTC Full Frame message for locate/chase setup.
    pub fn mtc_full_frame(&self, device_id: u8) -> Result<[u8; 10], &'static str> {
        self.validate()?;
        if device_id > 0x7f {
            return Err("invalid MTC device id");
        }
        let hours_and_rate = self.hours | (fps_code(self.fps) << 5);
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

fn fps_code(fps: u8) -> u8 {
    // 29 is SMPTE 29.97 drop-frame (code 3); 30 is non-drop (code 2).
    // 24/25/30 codes are unchanged, so their bytes are identical.
    match fps {
        24 => 0,
        25 => 1,
        30 => 2,
        29 => 3,
        _ => 3,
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
}
