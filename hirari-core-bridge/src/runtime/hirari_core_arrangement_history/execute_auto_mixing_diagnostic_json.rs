

impl HirariCore {


    pub fn execute_auto_mixing_diagnostic_json(&self) -> String {
        let Some(_engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if self.apply_auto_mixing() {
            return "{\"ok\":true,\"operation\":\"execute_auto_mixing\"}".to_owned();
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "project_empty_or_rejected",
                "auto mixing requires at least one track",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn execute_auto_arrangement_diagnostic_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if engine.execute_auto_arrangement() {
            return "{\"ok\":true,\"operation\":\"execute_auto_arrangement\"}".to_owned();
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "project_empty_or_rejected",
                "auto arrangement requires at least one track",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

}
