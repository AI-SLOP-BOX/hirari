impl HirariCore {
    fn track_spatial_position(&self, tid: u32) -> Option<(f32, f32, f32)> {
        if tid == 0 {
            return None;
        }
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let track = layout.as_array()?.iter().find(|track| {
            track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
        })?;
        let read = |name: &str| -> f32 {
            track
                .get(name)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0) as f32
        };
        Some((read("spatial_x"), read("spatial_y"), read("spatial_z")))
    }

    /// The track's spatial position, angles and speaker gains for
    /// `layout_name` (`stereo`, `quad`, `5.1`, `7.1`, `7.1.4`).
    pub fn track_spatial_json(&self, tid: u32, layout_name: &str) -> String {
        let Some(layout) = crate::spatial_audio::SpatialLayout::parse(layout_name) else {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_spatial_layout",
                "track_id": tid,
            })
            .to_string();
        };
        let Some((x, y, z)) = self.track_spatial_position(tid) else {
            return serde_json::json!({
                "ok": false,
                "code": "no_track",
                "track_id": tid,
            })
            .to_string();
        };
        let Some((speakers, azimuth, elevation)) =
            crate::spatial_audio::speaker_gains(layout, x, y, z)
        else {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_spatial_position",
                "track_id": tid,
            })
            .to_string();
        };
        let speakers: Vec<serde_json::Value> = speakers
            .iter()
            .map(|(name, gain)| serde_json::json!({"name": name, "gain": gain}))
            .collect();
        serde_json::json!({
            "ok": true,
            "track_id": tid,
            "layout": layout.name(),
            "x": x,
            "y": y,
            "z": z,
            "azimuth_deg": azimuth,
            "elevation_deg": elevation,
            "speakers": speakers,
        })
        .to_string()
    }

    /// Sets the track spatial position from cube coordinates clamped to
    /// -100..=100; non-finite coordinates are refused before the engine
    /// is touched.
    pub fn set_track_spatial_position(&self, tid: u32, x: f32, y: f32, z: f32) -> bool {
        if tid == 0 || ![x, y, z].iter().all(|value| value.is_finite()) {
            return false;
        }
        let limit = crate::spatial_audio::SPATIAL_COORDINATE_LIMIT;
        self.set_spatial_position(
            tid,
            x.clamp(-limit, limit),
            y.clamp(-limit, limit),
            z.clamp(-limit, limit),
        )
    }

    /// Synthesizes the 128-tap binaural HRTF kernel for the track's
    /// spatial position and installs it on the holographic panner.
    pub fn apply_spatial_hrtf(&self, tid: u32) -> bool {
        let Some((x, y, z)) = self.track_spatial_position(tid) else {
            return false;
        };
        let Some((left, right)) =
            crate::spatial_audio::binaural_kernel(x, y, z, self.get_sample_rate())
        else {
            return false;
        };
        self.set_hrtf_kernel(tid, left, right)
    }

    pub fn apply_spatial_hrtf_diagnostic_json(&self, tid: u32) -> String {
        let Some((x, y, z)) = self.track_spatial_position(tid) else {
            return serde_json::json!({
                "ok": false,
                "code": "no_track",
                "track_id": tid,
            })
            .to_string();
        };
        let Some((azimuth, elevation)) = crate::spatial_audio::spatial_angles(x, y, z) else {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_spatial_position",
                "track_id": tid,
            })
            .to_string();
        };
        let Some((left, right)) =
            crate::spatial_audio::binaural_kernel(x, y, z, self.get_sample_rate())
        else {
            return serde_json::json!({
                "ok": false,
                "code": "spatial_hrtf_rejected",
                "track_id": tid,
            })
            .to_string();
        };
        let taps = left.len();
        if !self.set_hrtf_kernel(tid, left, right) {
            return serde_json::json!({
                "ok": false,
                "code": "spatial_hrtf_rejected",
                "track_id": tid,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "track_id": tid,
            "taps": taps,
            "x": x,
            "y": y,
            "z": z,
            "azimuth_deg": azimuth,
            "elevation_deg": elevation,
        })
        .to_string()
    }

    pub fn clear_spatial_hrtf(&self, tid: u32) -> bool {
        self.clear_hrtf_kernel(tid)
    }
}

#[cfg(test)]
mod spatial_core_tests {
    use crate::HirariCore;

    #[test]
    fn core_spatial_api_reports_angles_gains_and_installs_the_hrtf_kernel() {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);

        let default_state: serde_json::Value =
            serde_json::from_str(&core.track_spatial_json(track, "7.1.4")).expect("spatial JSON");
        assert_eq!(default_state["ok"], true);
        assert_eq!(default_state["x"], 0.0);
        assert_eq!(default_state["y"], 0.0);
        assert_eq!(default_state["z"], 0.0);
        assert_eq!(default_state["azimuth_deg"], 0.0);
        assert_eq!(default_state["elevation_deg"], 0.0);
        assert_eq!(
            default_state["speakers"]
                .as_array()
                .expect("speakers")
                .len(),
            12
        );

        // Non-finite positions are refused; in-range values reach the layout.
        assert!(!core.set_track_spatial_position(track, f32::NAN, 0.0, 0.0));
        assert!(core.set_track_spatial_position(track, 60.0, 20.0, 10.0));
        let right: serde_json::Value =
            serde_json::from_str(&core.track_spatial_json(track, "stereo")).expect("spatial JSON");
        assert_eq!(right["x"], 60.0);
        assert!(right["azimuth_deg"].as_f64().expect("azimuth") > 60.0);
        let speakers = right["speakers"].as_array().expect("speakers");
        let left_gain = speakers[0]["gain"].as_f64().expect("left gain");
        let right_gain = speakers[1]["gain"].as_f64().expect("right gain");
        assert!(right_gain > left_gain);

        // Height positions reach the overhead speakers in 7.1.4.
        assert!(core.set_track_spatial_position(track, 0.0, 1.0, 100.0));
        let height: serde_json::Value =
            serde_json::from_str(&core.track_spatial_json(track, "7.1.4")).expect("spatial JSON");
        let speakers = height["speakers"].as_array().expect("speakers");
        let top_left = speakers
            .iter()
            .find(|speaker| speaker["name"] == "Ltf")
            .expect("Ltf")["gain"]
            .as_f64()
            .expect("Ltf gain");
        assert!(top_left > 0.5, "overhead Ltf gain {top_left}");

        let diagnostic: serde_json::Value =
            serde_json::from_str(&core.apply_spatial_hrtf_diagnostic_json(track))
                .expect("hrtf JSON");
        assert_eq!(diagnostic["ok"], true);
        assert_eq!(diagnostic["taps"], 128);
        assert!(diagnostic["elevation_deg"].as_f64().expect("elevation") > 80.0);
        assert!(core.apply_spatial_hrtf(track));
        assert!(core.clear_spatial_hrtf(track));

        // Unknown layouts and missing tracks answer with stable codes.
        let unknown: serde_json::Value =
            serde_json::from_str(&core.track_spatial_json(track, "9.1.6")).expect("spatial JSON");
        assert_eq!(unknown["ok"], false);
        assert_eq!(unknown["code"], "invalid_spatial_layout");
        let missing: serde_json::Value =
            serde_json::from_str(&core.track_spatial_json(0, "7.1.4")).expect("spatial JSON");
        assert_eq!(missing["code"], "no_track");
        let missing_hrtf: serde_json::Value =
            serde_json::from_str(&core.apply_spatial_hrtf_diagnostic_json(0)).expect("hrtf JSON");
        assert_eq!(missing_hrtf["code"], "no_track");
    }
}
