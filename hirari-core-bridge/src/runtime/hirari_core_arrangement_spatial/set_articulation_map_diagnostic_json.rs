impl HirariCore {


    pub fn set_articulation_map_diagnostic_json(&self, tid: u32, map: &str) -> String {
        if tid == 0 || map.trim().is_empty() || map.contains('\0') {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "invalid_articulation_map",
                    "track id or articulation map is invalid",
                )
                .object(format!("track:{tid}")),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let mut hash = 2166136261u32;
        for byte in map.as_bytes() {
            hash = (hash ^ u32::from(*byte)).wrapping_mul(16777619);
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if engine.set_articulation_map(tid, hash) {
            return format!(
                "{{\"ok\":true,\"operation\":\"set_articulation_map\",\"track_id\":{tid}}}"
            );
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                "articulation map target was rejected",
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn execute_mixing_advice(&self, _title: String) {
        self.execute_auto_mixing();
    }

    pub fn execute_mixing_advice_diagnostic_json(&self, title: String) -> String {
        let title = title.trim();
        if title.is_empty() {
            let result = crate::bridge_error::BridgeError::new(
                "invalid_mixing_advice_title",
                "mixing advice title must not be empty",
            )
            .at_generation(self.project_generation());
            return serde_json::to_string(&result)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(_engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if self.apply_auto_mixing() {
            return serde_json::json!({
                "ok": true,
                "operation": "execute_mixing_advice",
                "title": title,
                "generation": self.project_generation(),
            })
            .to_string();
        } else {
            crate::bridge_error::BridgeError::new(
                "project_empty_or_rejected",
                "mixing advice requires at least one track",
            )
            .at_generation(self.project_generation())
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn set_track_eq(&self, tid: u32, lb: f32, lc: f32, hb: f32, hc: f32) {
        if let Some(e) = self.engine_opt() {
            e.set_track_eq(tid, lb, lc, hb, hc);
        }
    }

}
