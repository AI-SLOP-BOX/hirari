impl HirariCore {


    pub fn load_video_diagnostic_json(&self, path: &str) -> String {
        let path = std::path::Path::new(path);
        if path.as_os_str().is_empty() || path.to_string_lossy().contains('\0') {
            let result = crate::bridge_error::BridgeError::new(
                "invalid_video_path",
                "video path is empty or invalid",
            );
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if !path.is_file() {
            let result = crate::bridge_error::BridgeError::new(
                "video_not_found",
                "video path does not refer to a regular file",
            )
            .retryable(true);
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let result = if crate::video_system::video_service()
            .load_video(path.to_string_lossy().as_ref())
        {
            return "{\"ok\":true,\"operation\":\"load_video\"}".to_owned();
        } else {
            crate::bridge_error::BridgeError::new(
                "video_load_rejected",
                "video loading was rejected",
            )
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    fn track_diagnostic<F>(&self, op: &str, tid: u32, valid: bool, apply: F) -> String
    where
        F: FnOnce(&crate::AudioEngine) -> bool,
    {
        if tid == 0 || !valid {
            let result = crate::bridge_error::BridgeError::new(
                "invalid_track_command",
                format!("{op} received an invalid target or value"),
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if apply(engine) {
            return format!("{{\"ok\":true,\"operation\":\"{op}\",\"track_id\":{tid}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                format!("{op} was rejected"),
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation())
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn set_spatial_position_diagnostic_json(&self, tid: u32, x: f32, y: f32, z: f32) -> String {
        let valid = x.is_finite()
            && y.is_finite()
            && z.is_finite()
            && (-1.0..=1.0).contains(&x)
            && (-1.0..=1.0).contains(&y)
            && (-1.0..=1.0).contains(&z);
        self.track_diagnostic("set_spatial_position", tid, valid, |e| {
            e.set_spatial_position(tid, x, y, z)
        })
    }

    pub fn set_track_armed_diagnostic_json(&self, tid: u32, armed: bool) -> String {
        self.track_diagnostic("set_track_armed", tid, true, |e| {
            e.set_track_armed(tid, armed)
        })
    }

    pub fn set_phase_invert_diagnostic_json(&self, tid: u32, inverted: bool) -> String {
        self.track_diagnostic("set_phase_invert", tid, true, |e| {
            e.set_phase_invert(tid, inverted)
        })
    }

    pub fn set_track_eq_diagnostic_json(
        &self,
        tid: u32,
        low_gain: f32,
        low_cut: f32,
        high_gain: f32,
        high_cut: f32,
    ) -> String {
        let valid = [low_gain, low_cut, high_gain, high_cut]
            .iter()
            .all(|value| value.is_finite())
            && (-24.0..=24.0).contains(&low_gain)
            && (0.0..=1.0).contains(&low_cut)
            && (-24.0..=24.0).contains(&high_gain)
            && (0.0..=1.0).contains(&high_cut);
        if tid == 0 || !valid {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "invalid_track_command",
                    "set_track_eq received an invalid target or value",
                )
                .object(format!("track:{tid}"))
                .at_generation(self.project_generation()),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "engine_unavailable",
                    "audio engine unavailable",
                )
                .retryable(true),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        };
        if engine.set_track_eq(tid, low_gain, low_cut, high_gain, high_cut) {
            format!("{{\"ok\":true,\"operation\":\"set_track_eq\",\"track_id\":{tid}}}")
        } else {
            serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "track_not_found_or_rejected",
                    "set_track_eq was rejected",
                )
                .object(format!("track:{tid}"))
                .at_generation(self.project_generation()),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
        }
    }

}
