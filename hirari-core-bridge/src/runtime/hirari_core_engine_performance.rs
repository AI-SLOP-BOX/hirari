impl HirariCore {
    /// Engine callback performance counters as JSON:
    /// `{ok, dsp_load, dsp_load_peak, callback_count, budget_overruns}`.
    pub fn engine_performance_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"ok\":false,\"code\":\"engine_unavailable\"}".to_owned();
        };
        let (dsp_load, dsp_load_peak, callback_count, budget_overruns) =
            crate::engine_analysis_reads::engine_performance_snapshot(
                engine,
                crate::get_unified_engine(engine),
            );
        serde_json::json!({
            "ok": true,
            "dsp_load": dsp_load,
            "dsp_load_peak": dsp_load_peak,
            "callback_count": callback_count,
            "budget_overruns": budget_overruns,
        })
        .to_string()
    }

    /// Clears the engine's peak load, callback count and budget overrun
    /// counters (the latest measured load stays readable until the next block).
    pub fn reset_engine_performance_metrics(&self) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        crate::engine_analysis_reads::reset_engine_performance_snapshot(
            engine,
            crate::get_unified_engine(engine),
        )
    }
}
