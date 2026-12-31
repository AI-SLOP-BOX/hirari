impl HirariCore {
    /// Engine latency and plugin-delay-compensation report as JSON:
    /// `{ok, sample_rate, buffer_size, block_ms, master_latency_ms,
    /// low_latency_mode, tracks: [{track_id, latency_ms, pdc_compensation_ms}]}`.
    pub fn engine_latency_report_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"ok\":false,\"code\":\"engine_unavailable\"}".to_owned();
        };
        let sample_rate = engine.get_sample_rate();
        let buffer_size = self.get_buffer_size();
        let block_ms = if sample_rate.is_finite() && sample_rate > 0.0 {
            f64::from(buffer_size) * 1000.0 / sample_rate
        } else {
            0.0
        };
        let master_latency_ms = engine.get_latency_ms();
        let low_latency_mode = engine.low_latency_mode();
        let mut tracks = Vec::new();
        if let Ok(layout) = serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json()) {
            if let Some(entries) = layout.as_array() {
                for entry in entries.iter().take(256) {
                    let Some(track_id) = entry
                        .get("id")
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|id| u32::try_from(id).ok())
                    else {
                        continue;
                    };
                    tracks.push(serde_json::json!({
                        "track_id": track_id,
                        "latency_ms": engine.get_track_latency_ms(track_id),
                        "pdc_compensation_ms": engine.get_track_pdc_compensation_ms(track_id),
                    }));
                }
            }
        }
        serde_json::json!({
            "ok": true,
            "sample_rate": sample_rate,
            "buffer_size": buffer_size,
            "block_ms": block_ms,
            "master_latency_ms": master_latency_ms,
            "low_latency_mode": low_latency_mode,
            "tracks": tracks,
        })
        .to_string()
    }
}
