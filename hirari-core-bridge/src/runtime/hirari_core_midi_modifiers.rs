impl HirariCore {
    fn track_midi_modifier_values(&self, tid: u32) -> Option<(f32, f32, f32)> {
        if tid == 0 {
            return None;
        }
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let track = layout.as_array()?.iter().find(|track| {
            track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
        })?;
        let read = |name: &str, default: f32| -> f32 {
            track
                .get(name)
                .and_then(serde_json::Value::as_f64)
                .map_or(default, |value| value as f32)
        };
        Some((
            read("midi_transpose", 0.0),
            read("midi_velocity_shift", 0.0),
            read("midi_velocity_scale", 1.0),
        ))
    }

    /// The track's per-track MIDI modifiers (transpose semitones,
    /// velocity shift, velocity scale) as JSON.
    pub fn track_midi_modifiers_json(&self, tid: u32) -> String {
        let Some((transpose, velocity_shift, velocity_scale)) =
            self.track_midi_modifier_values(tid)
        else {
            return serde_json::json!({
                "ok": false,
                "code": "no_track",
                "track_id": tid,
            })
            .to_string();
        };
        serde_json::json!({
            "ok": true,
            "track_id": tid,
            "transpose": transpose,
            "velocity_shift": velocity_shift,
            "velocity_scale": velocity_scale,
        })
        .to_string()
    }

    /// Sets the per-track MIDI modifiers applied to note playback and
    /// live audition: transpose in -48..=48 semitones, velocity shift
    /// in -100..=100 and velocity scale in 0.25..=4.0. Non-finite or
    /// out-of-range values are refused before the engine is touched.
    pub fn set_track_midi_modifiers(
        &self,
        tid: u32,
        transpose: f32,
        velocity_shift: f32,
        velocity_scale: f32,
    ) -> bool {
        if tid == 0
            || !transpose.is_finite()
            || !velocity_shift.is_finite()
            || !velocity_scale.is_finite()
            || !(-crate::track_runtime::MIDI_MODIFIER_MAX_TRANSPOSE
                ..=crate::track_runtime::MIDI_MODIFIER_MAX_TRANSPOSE)
                .contains(&transpose)
            || !(-crate::track_runtime::MIDI_MODIFIER_MAX_VELOCITY_SHIFT
                ..=crate::track_runtime::MIDI_MODIFIER_MAX_VELOCITY_SHIFT)
                .contains(&velocity_shift)
            || !(crate::track_runtime::MIDI_MODIFIER_MIN_SCALE
                ..=crate::track_runtime::MIDI_MODIFIER_MAX_SCALE)
                .contains(&velocity_scale)
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_track_midi_modifiers(tid, transpose, velocity_shift, velocity_scale)
        })
    }

    /// Clears the track's MIDI modifiers back to the neutral values.
    pub fn reset_track_midi_modifiers(&self, tid: u32) -> bool {
        self.set_track_midi_modifiers(tid, 0.0, 0.0, 1.0)
    }
}

#[cfg(test)]
mod midi_modifier_core_tests {
    use crate::HirariCore;

    #[test]
    fn core_midi_modifier_api_round_trips_and_refuses_out_of_range_values() {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let neutral: serde_json::Value =
            serde_json::from_str(&core.track_midi_modifiers_json(track)).expect("modifier JSON");
        assert_eq!(neutral["ok"], true);
        assert_eq!(neutral["transpose"], 0.0);
        assert_eq!(neutral["velocity_shift"], 0.0);
        assert_eq!(neutral["velocity_scale"], 1.0);

        assert!(core.set_track_midi_modifiers(track, 12.0, -20.0, 0.5));
        let state: serde_json::Value =
            serde_json::from_str(&core.track_midi_modifiers_json(track)).expect("modifier JSON");
        assert_eq!(state["transpose"], 12.0);
        assert_eq!(state["velocity_shift"], -20.0);
        assert_eq!(state["velocity_scale"], 0.5);

        assert!(!core.set_track_midi_modifiers(track, f32::NAN, 0.0, 1.0));
        assert!(!core.set_track_midi_modifiers(track, 49.0, 0.0, 1.0));
        assert!(!core.set_track_midi_modifiers(track, 0.0, 101.0, 1.0));
        assert!(!core.set_track_midi_modifiers(track, 0.0, 0.0, 0.1));
        assert!(!core.set_track_midi_modifiers(0, 1.0, 0.0, 1.0));
        let unchanged: serde_json::Value =
            serde_json::from_str(&core.track_midi_modifiers_json(track)).expect("modifier JSON");
        assert_eq!(unchanged["transpose"], 12.0);
        assert_eq!(unchanged["velocity_shift"], -20.0);
        assert_eq!(unchanged["velocity_scale"], 0.5);

        assert!(core.reset_track_midi_modifiers(track));
        let reset: serde_json::Value =
            serde_json::from_str(&core.track_midi_modifiers_json(track)).expect("modifier JSON");
        assert_eq!(reset["transpose"], 0.0);
        assert_eq!(reset["velocity_shift"], 0.0);
        assert_eq!(reset["velocity_scale"], 1.0);
        let missing: serde_json::Value =
            serde_json::from_str(&core.track_midi_modifiers_json(0)).expect("modifier JSON");
        assert_eq!(missing["code"], "no_track");
    }

    #[test]
    fn track_midi_modifiers_survive_a_save_and_load_round_trip() {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.set_track_midi_modifiers(track, 7.0, 15.0, 0.75));
        let path = std::env::temp_dir().join(format!(
            "hirari-midi-modifiers-roundtrip-{}-{}.hirari",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let path_text = path.to_string_lossy().into_owned();
        assert!(core.save_project(&path_text), "save must succeed");

        let loaded = HirariCore::new().expect("second core");
        assert!(loaded.apply_audio_config(48_000, 512));
        assert!(loaded.load_project(&path_text), "load must succeed");
        let _ = std::fs::remove_file(&path);
        let layout: serde_json::Value =
            serde_json::from_str(&loaded.get_project_layout_json()).expect("layout JSON");
        let loaded_track = layout
            .as_array()
            .and_then(|tracks| tracks.first())
            .and_then(|track| track.get("id"))
            .and_then(serde_json::Value::as_u64)
            .expect("loaded track must have an id") as u32;
        let state: serde_json::Value =
            serde_json::from_str(&loaded.track_midi_modifiers_json(loaded_track))
                .expect("modifier JSON");
        assert_eq!(state["ok"], true);
        assert_eq!(state["transpose"], 7.0);
        assert_eq!(state["velocity_shift"], 15.0);
        assert_eq!(state["velocity_scale"], 0.75);
    }
}
