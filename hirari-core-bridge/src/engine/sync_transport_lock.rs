#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncLockState {
    Idle,
    Acquiring,
    Locked,
    DroppedOut,
    Inhibited,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct TimecodeLockPreferences {
    pub lock_frames: u16,
    pub drop_out_frames: u16,
    pub inhibit_restart_ms: u32,
    pub auto_detect_frame_rate: bool,
    pub project_fps: u8,
}

impl Default for TimecodeLockPreferences {
    fn default() -> Self {
        Self {
            lock_frames: 16,
            drop_out_frames: 10,
            inhibit_restart_ms: 500,
            auto_detect_frame_rate: false,
            project_fps: 30,
        }
    }
}

impl TimecodeLockPreferences {
    /// Host-routing preferences when the caller carries no project
    /// frame rate: the defaults above with auto-detection on. The
    /// nominal `project_fps: 30` stays as the fallback label, but the
    /// lock engine adopts the first valid wire rate it sees (24, 25,
    /// 29 for 29.97 drop-frame, or 30 — see `TimecodeLockEngine::ingest`),
    /// so a host-configured MTC follower can lock DF/25/24 streams
    /// instead of rejecting every frame against a hard-coded 30.
    /// Host path only: per-core/manual defaults remain the strict
    /// `Default` above.
    pub fn host_auto_detect() -> Self {
        Self {
            auto_detect_frame_rate: true,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimecodeLockEngine {
    pub preferences: TimecodeLockPreferences,
    pub state: SyncLockState,
    pub detected_fps: Option<u8>,
    pub current: Option<Timecode>,
    consecutive_frames: u16,
    missing_frames: u16,
    last_frame_index: Option<u64>,
    inhibit_until_ms: u64,
}

impl TimecodeLockEngine {
    pub fn new(preferences: TimecodeLockPreferences) -> Result<Self, &'static str> {
        if !preferences.validate() {
            return Err("invalid timecode lock preferences");
        }
        Ok(Self {
            preferences,
            state: SyncLockState::Idle,
            detected_fps: None,
            current: None,
            consecutive_frames: 0,
            missing_frames: 0,
            last_frame_index: None,
            inhibit_until_ms: 0,
        })
    }

    /// Clears lock/acquisition state back to `Idle`, preserving the
    /// configured preferences. Used on follower reconfiguration so a
    /// stale `Locked` state, consecutive count, or inhibit window can
    /// never survive a source/protocol switch.
    pub fn reset(&mut self) {
        self.state = SyncLockState::Idle;
        self.detected_fps = None;
        self.current = None;
        self.consecutive_frames = 0;
        self.missing_frames = 0;
        self.last_frame_index = None;
        self.inhibit_until_ms = 0;
    }

    /// Feed one complete MTC frame. Lock is acquired only after the configured
    /// number of consecutive frames; discontinuities restart acquisition.
    pub fn ingest(
        &mut self,
        timecode: Timecode,
        now_ms: u64,
    ) -> Result<SyncLockState, &'static str> {
        timecode.validate()?;
        if now_ms < self.inhibit_until_ms {
            self.state = SyncLockState::Inhibited;
            return Ok(self.state);
        }
        if self.preferences.auto_detect_frame_rate {
            // Adopted-rate semantics: the first valid wire rate
            // (24/25/29/30) becomes the detected rate this acquisition
            // locks against, whatever the nominal `project_fps` says.
            // A later frame at a *different* rate is a source rate
            // change, never a silent chase: acquisition restarts from
            // this frame at the new rate (the frame counts as the
            // first of the new run, so a Locked engine drops to
            // Acquiring until `lock_frames` consecutive frames at the
            // new rate arrive). Rates with no MTC wire code are
            // rejected even here — generic label rates exist for the
            // manual `Timecode` domain, not for wire lock.
            match self.detected_fps {
                None => {
                    if !valid_sync_fps(timecode.fps) {
                        self.state = SyncLockState::Idle;
                        return Err("incoming timecode frame rate mismatch");
                    }
                    self.detected_fps = Some(timecode.fps);
                }
                Some(detected) if detected == timecode.fps => {}
                Some(_) => {
                    if !valid_sync_fps(timecode.fps) {
                        self.state = SyncLockState::Idle;
                        self.consecutive_frames = 0;
                        self.last_frame_index = None;
                        self.detected_fps = None;
                        return Err("incoming timecode frame rate mismatch");
                    }
                    self.consecutive_frames = 0;
                    self.last_frame_index = None;
                    self.missing_frames = 0;
                    self.detected_fps = Some(timecode.fps);
                }
            }
        } else if timecode.fps != self.preferences.project_fps {
            self.state = SyncLockState::Idle;
            return Err("incoming timecode frame rate mismatch");
        } else {
            self.detected_fps = Some(timecode.fps);
        }
        // DF-aware continuity: for fps=29 this is the drop-corrected
        // count, so 00:00:59;29 -> 00:01:00;02 differs by 1 (not the
        // nominal label jump of 3) and Locked survives the boundary.
        // A project_fps of 29 now matches decoded DF frames (fps=29).
        let index = timecode.continuity_index();
        let consecutive = self
            .last_frame_index
            .is_none_or(|previous| index == previous.saturating_add(1));
        if consecutive {
            self.consecutive_frames = self.consecutive_frames.saturating_add(1);
        } else {
            self.consecutive_frames = 1;
        }
        self.last_frame_index = Some(index);
        self.current = Some(timecode);
        self.missing_frames = 0;
        self.state = if self.consecutive_frames >= self.preferences.lock_frames {
            SyncLockState::Locked
        } else {
            SyncLockState::Acquiring
        };
        Ok(self.state)
    }

    /// Called by the host when expected frames did not arrive. Crossing the
    /// dropout threshold stops transport and inhibits immediate relocking.
    pub fn report_missing_frames(&mut self, frames: u16, now_ms: u64) -> SyncLockState {
        if self.state == SyncLockState::Idle {
            return self.state;
        }
        self.missing_frames = self.missing_frames.saturating_add(frames);
        if self.missing_frames > self.preferences.drop_out_frames {
            self.state = SyncLockState::DroppedOut;
            self.consecutive_frames = 0;
            self.last_frame_index = None;
            self.inhibit_until_ms =
                now_ms.saturating_add(u64::from(self.preferences.inhibit_restart_ms));
        }
        self.state
    }

    pub fn position_samples(&self, sample_rate: f64) -> Option<u64> {
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return None;
        }
        let timecode = self.current?;
        // DF-corrected index at the true 29.97 rate for fps=29; the
        // nominal index at `fps` for every other rate (unchanged).
        let samples =
            timecode.frame_index() as f64 * sample_rate / timecode.effective_frame_rate();
        (samples.is_finite() && samples <= u64::MAX as f64).then_some(samples.round() as u64)
    }

    pub fn audit(&self) -> bool {
        self.preferences.validate()
            && self.detected_fps.is_none_or(valid_sync_fps)
            && self
                .current
                .is_none_or(|timecode| timecode.validate().is_ok())
    }
}

impl TimecodeLockPreferences {
    pub fn validate(self) -> bool {
        self.lock_frames > 0
            && self.lock_frames <= 10_000
            && self.drop_out_frames > 0
            && self.drop_out_frames <= 10_000
            && self.inhibit_restart_ms <= 60_000
            && valid_sync_fps(self.project_fps)
    }
}

fn valid_sync_fps(fps: u8) -> bool {
    matches!(fps, 24 | 25 | 29 | 30)
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct MidiClockPreferences {
    pub follows_project_position: bool,
    pub always_send_start: bool,
    pub send_clock_in_stop: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct MidiClockDestination {
    pub port_id: u32,
    pub enabled: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SyncProjectSettings {
    pub source: SyncSource,
    pub protocol: SyncProtocol,
    pub enabled: bool,
    pub timecode: TimecodeLockPreferences,
    pub midi_clock: MidiClockPreferences,
    pub midi_destinations: Vec<MidiClockDestination>,
    pub mmc_device_id: u8,
}

impl SyncProjectSettings {
    pub fn validate(&self) -> bool {
        self.source.validate()
            && self.timecode.validate()
            && self.mmc_device_id <= 0x7f
            && self.midi_destinations.len() <= 256
            && self
                .midi_destinations
                .iter()
                .all(|destination| destination.port_id != 0)
            && self
                .midi_destinations
                .iter()
                .enumerate()
                .all(|(index, destination)| {
                    self.midi_destinations[..index]
                        .iter()
                        .all(|previous| previous.port_id != destination.port_id)
                })
            && (!self.enabled
                || self.source != SyncSource::Internal
                || self.protocol == SyncProtocol::MidiClock)
    }

    pub fn to_json(&self) -> Result<String, String> {
        if !self.validate() {
            return Err("invalid synchronization settings".into());
        }
        serde_json::to_string(self).map_err(|error| error.to_string())
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let value: Self = serde_json::from_str(json).map_err(|error| error.to_string())?;
        if value.validate() {
            Ok(value)
        } else {
            Err("invalid synchronization settings".into())
        }
    }

    pub fn create_midi_clock_master(&self) -> Option<MidiClockMaster> {
        (self.validate() && self.protocol == SyncProtocol::MidiClock).then(|| MidiClockMaster {
            preferences: self.midi_clock,
            destinations: self.midi_destinations.clone(),
            running: false,
            beat: 0.0,
        })
    }

    pub fn create_timecode_lock(&self) -> Result<TimecodeLockEngine, &'static str> {
        if !self.validate() || !matches!(self.protocol, SyncProtocol::Mtc | SyncProtocol::Ltc) {
            return Err("settings do not select timecode synchronization");
        }
        TimecodeLockEngine::new(self.timecode)
    }
}

#[cfg(test)]
mod auto_detect_adoption_tests {
    use super::*;

    fn tc(frames: u8, fps: u8) -> Timecode {
        Timecode {
            hours: 0,
            minutes: 0,
            seconds: 0,
            frames,
            fps,
        }
    }

    #[test]
    fn auto_detect_adopts_first_wire_rate_and_rejects_non_wire_rates() {
        // Host defaults: nominal project 30, auto-detect on, 3-frame lock.
        let mut engine = TimecodeLockEngine::new(TimecodeLockPreferences {
            lock_frames: 3,
            ..TimecodeLockPreferences::host_auto_detect()
        })
        .unwrap();
        // A generic label rate with no wire code never adopts.
        assert!(engine.ingest(tc(0, 48), 0).is_err());
        assert_eq!(engine.state, SyncLockState::Idle);
        assert_eq!(engine.detected_fps, None);
        // 25 fps adopts on the first frame and locks after 3.
        assert_eq!(engine.ingest(tc(0, 25), 40).unwrap(), SyncLockState::Acquiring);
        assert_eq!(engine.detected_fps, Some(25));
        assert_eq!(engine.ingest(tc(1, 25), 80).unwrap(), SyncLockState::Acquiring);
        assert_eq!(engine.ingest(tc(2, 25), 120).unwrap(), SyncLockState::Locked);
        assert!(engine.audit());
    }

    #[test]
    fn auto_detect_rate_change_restarts_acquisition_at_the_new_rate() {
        let mut engine = TimecodeLockEngine::new(TimecodeLockPreferences {
            lock_frames: 3,
            ..TimecodeLockPreferences::host_auto_detect()
        })
        .unwrap();
        for frame in 0..3u8 {
            engine.ingest(tc(frame, 25), u64::from(frame) * 40).unwrap();
        }
        assert_eq!(engine.state, SyncLockState::Locked);
        // Source switches to 30 fps mid-stream: lock drops to
        // Acquiring (never silently chases the new rate while Locked)
        // and the new rate is adopted from this frame.
        assert_eq!(engine.ingest(tc(3, 30), 120).unwrap(), SyncLockState::Acquiring);
        assert_eq!(engine.detected_fps, Some(30));
        assert_eq!(engine.ingest(tc(4, 30), 153).unwrap(), SyncLockState::Acquiring);
        assert_eq!(engine.ingest(tc(5, 30), 186).unwrap(), SyncLockState::Locked);
        assert!(engine.audit());
    }
}
