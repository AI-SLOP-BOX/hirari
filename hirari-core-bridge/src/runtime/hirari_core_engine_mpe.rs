use crate::mpe_manager::{
    hirari_mpe_manager_copy_voices, hirari_mpe_manager_enabled,
    hirari_mpe_manager_frequency_multiplier, hirari_mpe_manager_master_pitch_bend_range,
    hirari_mpe_manager_master_timbre, hirari_mpe_manager_pitch_bend_range,
    hirari_mpe_manager_set_enabled, hirari_mpe_manager_set_master_pitch_bend_range,
    hirari_mpe_manager_set_master_timbre, hirari_mpe_manager_set_note_pitch_bend_range,
    hirari_mpe_manager_voice_count, MpeVoiceSnapshot, MPE_MEMBER_VOICES,
};
use std::ffi::c_void;

impl HirariCore {
    /// The project's MPE voice router behind the engine's block state, or
    /// `None` when the engine is unavailable.
    fn mpe_manager_ptr(&self) -> Option<*mut c_void> {
        let engine = self.engine_opt()?;
        let state = crate::engine_native::get_unified_engine(engine).mpe_manager_state();
        if state == 0 {
            None
        } else {
            Some(state as *mut c_void)
        }
    }

    /// Turns MPE member-channel routing on or off for this project. Turning
    /// it off releases the sounding voices; the per-channel pitch bend
    /// sensitivity survives until the project changes.
    pub fn set_mpe_enabled(&self, enabled: bool) -> bool {
        self.mpe_manager_ptr()
            .is_some_and(|manager| unsafe { hirari_mpe_manager_set_enabled(manager, enabled) })
    }

    pub fn mpe_enabled(&self) -> bool {
        self.mpe_manager_ptr()
            .is_some_and(|manager| unsafe { hirari_mpe_manager_enabled(manager) })
    }

    pub fn mpe_voice_count(&self) -> u32 {
        self.mpe_manager_ptr().map_or(0, |manager| unsafe {
            hirari_mpe_manager_voice_count(manager)
        })
    }

    /// The zone-wide timbre offset from CC 74 on the master channel
    /// (0.0..=1.0); 0.0 when the engine is unavailable.
    pub fn mpe_master_timbre(&self) -> f32 {
        self.mpe_manager_ptr().map_or(0.0, |manager| unsafe {
            hirari_mpe_manager_master_timbre(manager)
        })
    }

    /// Sets the zone-wide master-channel timbre offset (0.0..=1.0).
    pub fn set_mpe_master_timbre(&self, value: f32) -> bool {
        self.mpe_manager_ptr()
            .is_some_and(|manager| unsafe { hirari_mpe_manager_set_master_timbre(manager, value) })
    }

    /// The zone's effective master-channel pitch-bend sensitivity
    /// (semitones); 0.0 when the engine is unavailable.
    pub fn mpe_master_pitch_bend_range(&self) -> f32 {
        self.mpe_manager_ptr().map_or(0.0, |manager| unsafe {
            hirari_mpe_manager_master_pitch_bend_range(manager)
        })
    }

    /// Sets the master-channel pitch-bend sensitivity (0.0..=96 semitones).
    pub fn set_mpe_master_pitch_bend_range(&self, semitones: f32) -> bool {
        self.mpe_manager_ptr().is_some_and(|manager| unsafe {
            hirari_mpe_manager_set_master_pitch_bend_range(manager, semitones)
        })
    }

    /// Sets the member channel's pitch-bend sensitivity (0.0..=96
    /// semitones for channels 2..=16).
    pub fn set_mpe_pitch_bend_range(&self, channel: u32, semitones: f32) -> bool {
        self.mpe_manager_ptr().is_some_and(|manager| unsafe {
            hirari_mpe_manager_set_note_pitch_bend_range(manager, channel, semitones)
        })
    }

    /// The effective pitch-bend sensitivity of member channel
    /// `channel` (2..=16); 0.0 for any other channel.
    pub fn mpe_pitch_bend_range(&self, channel: u32) -> f32 {
        self.mpe_manager_ptr().map_or(0.0, |manager| unsafe {
            hirari_mpe_manager_pitch_bend_range(manager, channel)
        })
    }

    /// The frequency ratio of one member channel's sounding note (channels
    /// 2..=16); 1.0 when the channel is silent or not a member channel.
    pub fn mpe_frequency_multiplier(&self, channel: u32) -> f64 {
        self.mpe_manager_ptr().map_or(1.0, |manager| unsafe {
            hirari_mpe_manager_frequency_multiplier(manager, channel)
        })
    }

    /// The sounding member-channel voices as a JSON array, in channel order.
    pub fn mpe_voices_json(&self) -> String {
        let Some(manager) = self.mpe_manager_ptr() else {
            return "[]".to_owned();
        };
        let mut voices = [MpeVoiceSnapshot::default(); MPE_MEMBER_VOICES];
        let count =
            unsafe { hirari_mpe_manager_copy_voices(manager, voices.as_mut_ptr(), voices.len()) };
        let voices: Vec<_> = voices[..count]
            .iter()
            .map(|voice| {
                serde_json::json!({
                    "channel": voice.channel,
                    "note": voice.note,
                    "pressure": voice.pressure,
                    "timbre": voice.timbre,
                    "pitch_bend": voice.pitch_bend,
                    "pitch_bend_range_semitones": voice.pitch_bend_range_semitones,
                })
            })
            .collect();
        serde_json::to_string(&voices).unwrap_or_else(|_| "[]".to_owned())
    }

    /// The router's live state for panels and diagnostics:
    /// `{ "enabled": bool, "voice_count": u32, "voices": [...] }`.
    pub fn mpe_state_json(&self) -> String {
        let voices: serde_json::Value =
            serde_json::from_str(&self.mpe_voices_json()).unwrap_or(serde_json::Value::Null);
        serde_json::json!({
            "enabled": self.mpe_enabled(),
            "voice_count": self.mpe_voice_count(),
            "voices": voices,
        })
        .to_string()
    }
}

#[cfg(test)]
mod mpe_core_tests {
    use crate::HirariCore;

    #[test]
    fn core_mpe_api_controls_the_project_voice_router() {
        let core = HirariCore::new().expect("core must initialize");
        assert!(!core.mpe_enabled());
        assert_eq!(core.mpe_voice_count(), 0);
        assert_eq!(core.mpe_voices_json(), "[]");
        assert_eq!(core.mpe_frequency_multiplier(2), 1.0);
        let state: serde_json::Value =
            serde_json::from_str(&core.mpe_state_json()).expect("state JSON must parse");
        assert_eq!(state["enabled"], serde_json::json!(false));
        assert_eq!(state["voice_count"], serde_json::json!(0));
        assert_eq!(state["voices"], serde_json::json!([]));

        assert!(core.set_mpe_enabled(true));
        assert!(core.mpe_enabled());
        let state: serde_json::Value =
            serde_json::from_str(&core.mpe_state_json()).expect("state JSON must parse");
        assert_eq!(state["enabled"], serde_json::json!(true));

        // The zone timbre offset is gated to 0..=1 and starts cleared.
        assert_eq!(core.mpe_master_timbre(), 0.0);
        assert!(!core.set_mpe_master_timbre(f32::NAN));
        assert!(!core.set_mpe_master_timbre(-0.1));
        assert!(!core.set_mpe_master_timbre(1.1));
        assert!(core.set_mpe_master_timbre(0.5));
        assert_eq!(core.mpe_master_timbre(), 0.5);

        // Zone and note pitch-bend sensitivity readouts and the master
        // range setter follow the same shared 0..=96 range.
        assert_eq!(core.mpe_master_pitch_bend_range(), 2.0);
        assert_eq!(core.mpe_pitch_bend_range(2), 48.0);
        assert!(!core.set_mpe_master_pitch_bend_range(f32::NAN));
        assert!(!core.set_mpe_master_pitch_bend_range(96.5));
        assert!(core.set_mpe_master_pitch_bend_range(6.0));
        assert_eq!(core.mpe_master_pitch_bend_range(), 6.0);
        assert_eq!(core.mpe_pitch_bend_range(2), 48.0);
        assert_eq!(core.mpe_pitch_bend_range(3), 48.0);
        assert_eq!(core.mpe_pitch_bend_range(1), 0.0);

        // A new project clears the router in place and turns MPE back off.
        core.new_project();
        assert!(!core.mpe_enabled());
        assert_eq!(core.mpe_voice_count(), 0);
        assert_eq!(core.mpe_master_pitch_bend_range(), 2.0);
        assert_eq!(core.mpe_master_timbre(), 0.0);
        assert!(core.set_mpe_enabled(true));
        assert!(core.mpe_enabled());
    }
}
