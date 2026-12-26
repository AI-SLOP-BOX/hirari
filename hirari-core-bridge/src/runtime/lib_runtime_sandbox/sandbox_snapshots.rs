impl HirariCore {


    pub fn sandbox_snapshots(&self) -> Vec<SandboxSnapshot> {
        let statuses = self.sandbox_statuses();
        let paths = self.sandbox_plugin_paths();
        statuses
            .into_iter()
            .enumerate()
            .map(|(index, status)| {
                let display_name = paths
                    .get(index)
                    .map(|path| safe_plugin_display_name(path))
                    .unwrap_or_else(|| "Plugin".to_string());
                SandboxSnapshot {
                    track_id: status.track_id,
                    plugin_index: status.plugin_index,
                    display_name,
                    alive: status.alive,
                    can_retry: status.can_retry,
                    failure: status.failure,
                    dropped_output_midi: status.dropped_output_midi,
                    mailbox_overruns: status.mailbox_overruns,
                    recovery_mode: status.recovery_mode,
                }
            })
            .collect()
    }

    pub fn maintain_sandboxes(&self, auto_restart: bool) -> u32 {
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return 0;
        };
        self.engine_opt()
            .map_or(0, |engine| engine.maintain_sandboxed_plugins(auto_restart))
    }

    /// Drains control-thread AU watchdog edges. The audio callback only sets
    /// an atomic edge; this poll is the sole place that consumes it.
    pub fn take_watchdog_trips(&self) -> u32 {
        self.engine_opt()
            .map_or(0, |engine| engine.take_watchdog_trips())
    }

    /// Attempts recovery for every failed sandbox and returns the number of
    /// workers the native host reported as recovered.
    pub fn recover_sandboxed_plugins(&self) -> u32 {
        self.maintain_sandboxes(true)
    }

    /// Reads all high-rate runtime indicators through one native snapshot.
    /// The UI can poll this once per frame without touching engine internals.
    pub fn runtime_health_snapshot(&self) -> RuntimeHealthSnapshot {
        let raw: Vec<f32> = self
            .engine_opt()
            .map(|engine| {
                crate::engine_analysis_reads::runtime_telemetry(
                    engine,
                    crate::get_unified_engine(engine),
                )
            })
            .unwrap_or_default();
        let value = |index: usize| raw.get(index).copied().unwrap_or(0.0);
        let (bounce_state, bounce_progress) = self.get_bounce_status().unwrap_or((0, 0.0));
        let sandbox_failures = self
            .sandbox_statuses()
            .iter()
            .filter(|status| !status.alive || status.failure != 0)
            .count() as u32;
        RuntimeHealthSnapshot {
            dsp_load: value(0).clamp(0.0, 4.0),
            peak_left: value(1).max(0.0),
            peak_right: value(2).max(0.0),
            correlation: value(3).clamp(-1.0, 1.0),
            active_voices: value(4).max(0.0) as u32,
            telemetry_count: value(5).max(0.0) as u32,
            telemetry_version: value(6).max(0.0) as u32,
            audio_device_ready: value(7) > 0.5,
            audio_silent_fallback: self.is_silent_audio_fallback(),
            audio_driver_status: match self.audio_driver_status().as_str() {
                "initialized" => "initialized",
                "running" => "running",
                "start-failed" => "start-failed",
                "stopped" => "stopped",
                "silent-fallback" => "silent-fallback",
                "unavailable" => "unavailable",
                _ => "unavailable",
            },
            playing: value(8) > 0.5,
            playhead: value(9).max(0.0) as u64,
            bounce_state,
            bounce_progress: bounce_progress.clamp(0.0, 1.0),
            sandbox_failures,
            audio_range_overflow: self
                .engine_opt()
                .is_some_and(|engine| engine.audio_range_overflowed()),
            non_finite_plugin_samples: self
                .engine_opt()
                .map_or(0, |engine| engine.non_finite_plugin_samples()),
        }
    }

    pub fn runtime_health_status_text(&self) -> &'static str {
        self.runtime_health_snapshot().status_text()
    }

}
