impl HirariCore {
    pub fn enqueue_export_job_json(&self, job_json: &str) -> String {
        let Ok(job) = serde_json::from_str::<crate::export::ExportJob>(job_json) else {
            return r#"{"ok":false,"code":"invalid_export_job","retryable":false}"#.into();
        };
        let Ok(mut queue) = self.export_queue.lock() else {
            return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
        };
        let before = queue.jobs.len();
        queue.add_job(job);
        serde_json::json!({"ok":queue.jobs.len() > before,"queued":queue.jobs.len(),"error":queue.last_error}).to_string()
    }

    pub fn export_queue_snapshot_json(&self) -> String {
        let Ok(queue) = self.export_queue.lock() else {
            return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
        };
        serde_json::json!({"ok":true,"jobs":queue.jobs,"last_error":queue.last_error}).to_string()
    }

    /// Runs queued WAV jobs through the native project bounce graph. Formats
    /// that require an external encoder fail explicitly instead of consuming
    /// the queue as if delivery succeeded.
    pub fn execute_export_queue_json(&self, output_dir: &str) -> String {
        let output = std::path::Path::new(output_dir);
        if output.as_os_str().is_empty() || !output.is_dir() {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_export_directory",
                "retryable": false
            })
            .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        };
        let Ok(mut queue) = self.export_queue.lock() else {
            return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
        };
        let jobs = queue.jobs.clone();
        let mut completed = Vec::new();
        let mut completed_count = 0usize;
        for job in jobs {
            if !matches!(job.codec, crate::export::Codec::WAV) {
                queue.last_error = Some("external encoder required for requested codec".into());
                return serde_json::json!({"ok":false,"code":"external_encoder_required","completed":completed}).to_string();
            }
            let safe: String = job
                .name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            if safe.is_empty() {
                queue.last_error = Some("invalid export filename".into());
                return serde_json::json!({"ok":false,"code":"invalid_export_filename","completed":completed}).to_string();
            }
            // Never overwrite an existing render or collide two jobs with the
            // same display name.  The queue remains transactional: completed
            // jobs are removed only after every queued job has succeeded.
            let mut path = output.join(format!("{safe}.wav"));
            let mut suffix = 2usize;
            while path.exists()
                || completed
                    .iter()
                    .any(|item: &String| item == path.to_string_lossy().as_ref())
            {
                path = output.join(format!("{safe}_{suffix}.wav"));
                suffix += 1;
            }
            if !engine.bounce_project(path.to_string_lossy().as_ref(), 0) {
                queue.last_error = Some(format!("native bounce failed for {}", job.name));
                return serde_json::json!({"ok":false,"code":"bounce_failed","completed":completed}).to_string();
            }
            completed.push(path.to_string_lossy().to_string());
            completed_count += 1;
        }
        queue.jobs.drain(..completed_count);
        queue.last_error = None;
        serde_json::json!({"ok":true,"completed":completed}).to_string()
    }

    /// Destination for one queued job: the sync executor's safe-name and
    /// collision-suffix rules. The `completed` list the sync loop needs
    /// is unnecessary here — jobs run strictly one at a time, so every
    /// earlier job's file is already published on disk (or was dropped
    /// without a file) by the time the next destination is chosen.
    fn export_queue_destination_path(
        output: &std::path::Path,
        job_name: &str,
    ) -> Result<std::path::PathBuf, (&'static str, String)> {
        let safe: String = job_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if safe.is_empty() {
            return Err(("invalid_export_filename", "invalid export filename".into()));
        }
        let mut path = output.join(format!("{safe}.wav"));
        let mut suffix = 2usize;
        while path.exists() {
            path = output.join(format!("{safe}_{suffix}.wav"));
            suffix += 1;
        }
        Ok(path)
    }

    /// Starts the front queued job on the asynchronous bounce worker and
    /// returns immediately — the UI-side counterpart of
    /// `queue_audio_export`, so the poll that starts a job never renders.
    ///
    /// Semantics differ deliberately from the synchronous
    /// `execute_export_queue_json` above (which stays transactional for
    /// the CLI caller): the front job is *peeked*, not popped. It leaves
    /// the queue only when the UI settles it via
    /// `finish_export_queue_job_json` — `completed` removes exactly that
    /// job; `failed`/`cancelled` drop it and set/stop (see there).
    /// Pre-start validation failures (codec, filename, busy engine,
    /// unqueueable destination) remove nothing and keep the job queued.
    /// The queue lock is held only to peek and to stamp errors, never
    /// across the bounce.
    pub fn start_next_export_queue_job_json(&self, output_dir: &str) -> String {
        let output = std::path::Path::new(output_dir);
        if output.as_os_str().is_empty() || !output.is_dir() {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_export_directory",
                "retryable": false
            })
            .to_string();
        }
        let Some(_engine) = self.engine_opt() else {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        };
        // One bounce at a time: the render worker is the single-flight
        // guard the UI flags mirror, so refuse to stack a second queue
        // job onto an in-flight (or paused) bounce.
        if self
            .bounce_snapshot()
            .is_some_and(|snapshot| matches!(snapshot.state, 1 | 2 | 6))
        {
            let queued = self
                .export_queue
                .lock()
                .map(|queue| queue.jobs.len())
                .unwrap_or(0);
            return serde_json::json!({
                "ok": false,
                "code": "bounce_busy",
                "retryable": true,
                "queued": queued
            })
            .to_string();
        }
        // Short lock: peek the front job and resolve its destination.
        let (job, destination, queued) = {
            let Ok(mut queue) = self.export_queue.lock() else {
                return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
            };
            let Some(job) = queue.jobs.first().cloned() else {
                return serde_json::json!({"ok":true,"started":false,"queued":0}).to_string();
            };
            if !matches!(job.codec, crate::export::Codec::WAV) {
                queue.last_error = Some("external encoder required for requested codec".into());
                return serde_json::json!({
                    "ok": false,
                    "code": "external_encoder_required",
                    "queued": queue.jobs.len()
                })
                .to_string();
            }
            match Self::export_queue_destination_path(output, &job.name) {
                Ok(destination) => {
                    let queued = queue.jobs.len();
                    (job, destination, queued)
                }
                Err((code, message)) => {
                    queue.last_error = Some(message);
                    return serde_json::json!({
                        "ok": false,
                        "code": code,
                        "queued": queue.jobs.len()
                    })
                    .to_string();
                }
            }
        };
        // Same async machinery as the single-export path
        // (`queue_audio_export` → render worker): it re-validates the
        // destination and range, and the UI watches the bounce snapshot
        // for settle/cancel exactly like a single mix export. The job's
        // bit depth maps to the engine format selector numbering
        // (16→0, 24→3, 32→2) — the sync executor above always used
        // format 0, but the async path honors the queued job the way
        // the EXPORT card's format selector does.
        let format = match job.bit_depth {
            24 => 3,
            32 => 2,
            _ => 0,
        };
        match self.queue_audio_export(&destination, format, None, 0.0) {
            Ok(()) => {
                if let Ok(mut queue) = self.export_queue.lock() {
                    queue.last_error = None;
                }
                serde_json::json!({
                    "ok": true,
                    "started": true,
                    "name": job.name,
                    "destination": destination.to_string_lossy(),
                    "format": format,
                    "queued": queued
                })
                .to_string()
            }
            Err(error) => {
                let message = error.to_string();
                if let Ok(mut queue) = self.export_queue.lock() {
                    queue.last_error = Some(message.clone());
                }
                serde_json::json!({
                    "ok": false,
                    "code": "bounce_failed",
                    "error": message,
                    "name": job.name,
                    "queued": queued
                })
                .to_string()
            }
        }
    }

    /// Settles the in-flight front job after its async bounce ends.
    /// `outcome` is `"completed"`, `"failed"`, or `"cancelled"`.
    ///
    /// Only the front job is removed, and only when its name matches the
    /// job the UI started — jobs carry no id, and a mismatch means the
    /// queue changed underneath the run, so nothing is dropped blindly.
    /// A failed or cancelled job is *dropped* (not requeued): retaining
    /// it would retry the same failing bounce on the next poll forever.
    /// Remaining jobs stay queued and `failed` records `last_error`
    /// (the supplied `error`, or a synthesized bounce-failure line).
    /// This is the one deliberate deviation from the sync executor's
    /// all-or-nothing transaction, which the CLI path keeps.
    pub fn finish_export_queue_job_json(
        &self,
        job_name: &str,
        outcome: &str,
        error: Option<&str>,
    ) -> String {
        if !matches!(outcome, "completed" | "failed" | "cancelled") {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_export_outcome",
                "retryable": false
            })
            .to_string();
        }
        let Ok(mut queue) = self.export_queue.lock() else {
            return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
        };
        let removed = queue
            .jobs
            .first()
            .is_some_and(|front| front.name == job_name);
        if removed {
            queue.jobs.remove(0);
            match outcome {
                "failed" => {
                    queue.last_error = Some(
                        error
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("native bounce failed for {job_name}")),
                    );
                }
                _ => queue.last_error = None,
            }
        }
        serde_json::json!({
            "ok": true,
            "removed": removed,
            "outcome": outcome,
            "queued": queue.jobs.len()
        })
        .to_string()
    }

    /// Native editors need a processor that publishes a vendor UI. No node in the
    /// Rust plug-in chain does, so the open path declines and the parameter
    /// fallback stays the only editor surface — the same answers the deleted C++
    /// stubs gave, now decided where the chain itself lives.
    pub fn open_plugin_native_editor_json(&self, _track: u32, _plugin: u32, _parent: u64) -> String {
        if self.engine_opt().is_none() {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        }
        r#"{"ok":false,"code":"native_editor_unavailable","retryable":false}"#.into()
    }

    pub fn close_plugin_native_editor_json(&self, track: u32, plugin: u32) -> String {
        let wrapper_closed = self
            .native_editor_sessions
            .lock()
            .is_ok_and(|sessions| sessions.session(track, plugin) != 0 && sessions.forget(track, plugin));
        serde_json::json!({"ok":wrapper_closed,"track":track,"plugin":plugin}).to_string()
    }

    /// Whether a host still holds an editor window for this insert. The registry
    /// is the whole answer now that no processor publishes a vendor UI to close.
    pub fn plugin_native_editor_embedded(&self, track: u32, plugin: u32) -> bool {
        self.native_editor_sessions
            .lock()
            .is_ok_and(|sessions| sessions.embedded(track, plugin))
    }

    pub fn reset_sandboxed_plugin(&self, track_id: u32, index: u32) -> bool {
        self.restart_sandboxed_plugin(track_id, index)
    }
    pub fn plugin_editor_capability_diagnostic_json(&self, track: u32, index: u32) -> String {
        let native_editor = false;
        let embedded = self.plugin_native_editor_embedded(track, index);
        // Detecting a vendor editor is not the same thing as embedding its
        // HWND/NSView.  Keep that distinction explicit so clients cannot
        // accidentally present the parameter fallback as a native editor.
        serde_json::json!({
            "ok": true,
            "native_editor": native_editor,
            "embedded": embedded,
            "embedding": if native_editor { "ui_thread_required" } else { "parameter_only" },
            "host_state": if embedded { "embedded" } else if native_editor { "available_not_embedded" } else { "parameter_fallback" },
        })
        .to_string()
    }
    pub fn plugin_parameter_snapshot_json(&self, track: u32, plugin: u32) -> String {
        let parameters: Vec<_> = self
            .get_plugin_parameter_controls(track, plugin)
            .into_iter()
            .take(2048)
            .map(|parameter| serde_json::json!({
                "id": parameter.id,
                "name": parameter.name,
                "read_only": parameter.read_only,
                "normalized": self.get_plugin_parameter(track, plugin, parameter.id),
            }))
            .collect();
        let native_editor = false;
        let embedded = self.plugin_native_editor_embedded(track, plugin);
        serde_json::json!({
            "ok": true,
            "parameters": parameters,
            "native_editor": native_editor,
            "embedded": embedded,
            "host_state": if embedded { "embedded" } else if native_editor { "available_not_embedded" } else { "parameter_fallback" },
        })
        .to_string()
    }
    pub fn pause_render(&self) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.pause_bounce())
    }
    pub fn resume_render(&self) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.resume_bounce())
    }
    pub fn capture_mix_snapshot_json(&self, name: &str) -> String {
        self.take_mix_snapshot_json(name, &self.control_snapshot_json())
    }
    pub fn mix_snapshot_catalog_json(&self) -> String {
        let names = self
            .mix_snapshots
            .lock()
            .map(|s| s.list_names())
            .unwrap_or_default();
        serde_json::json!({"ok":true,"snapshots":names}).to_string()
    }
    pub fn remove_mix_snapshot_json(&self, index: usize) -> String {
        let ok = self
            .mix_snapshots
            .lock()
            .ok()
            .and_then(|mut s| {
                s.snapshots
                    .get(index)
                    .map(|x| x.name.clone())
                    .map(|name| s.remove_snapshot(&name))
            })
            .unwrap_or(false);
        serde_json::json!({"ok":ok,"index":index}).to_string()
    }
    pub fn select_control_room_output(&self, index: u32) -> bool {
        self.select_control_room_speaker(index)
    }
    pub fn add_control_room_output(&self, name: &str) -> bool {
        self.add_control_room_speaker(name, 1.0)
    }
    pub fn set_control_room_reference_track(&self, path: Option<String>) -> bool {
        self.control_room
            .lock()
            .map(|mut state| state.set_reference_track(path))
            .unwrap_or(false)
    }
    pub fn set_control_room_reference_enabled(&self, enabled: bool) -> bool {
        self.control_room
            .lock()
            .map(|mut state| state.set_reference_enabled(enabled))
            .unwrap_or(false)
    }
    /// Diagnostic twin of the sibling loudness reads (`get_master_loudness`
    /// in the arrangement-scale pass-throughs): publishes the live master
    /// meter's integrated/short-term values plus the loudness range.
    ///
    /// The range is computed bridge-side in the master meter itself:
    /// every audio block folds its K-weighted mean energy (the live
    /// analysis engine's momentary stat, its only energy read) into a
    /// ~400ms window, and `hirari_master_meter_loudness_range` gates
    /// the last 3600 window energies with the same BS.1770/EBU R128
    /// math as the offline `LoudnessAnalyzerEngine::loudness_range_lu`.
    /// Until at least 8 windows (~3.2s of audio) have accumulated — or
    /// the programme is silence — `loudness_range_lu` stays
    /// present-but-null with source `master_meter_insufficient_history`
    /// rather than an invented number; the master card leaves its
    /// caption unchanged while it is null. A meter reset/prepare
    /// clears the ring with the rest of the meter state.
    pub fn master_loudness_range_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        };
        let unified = crate::get_unified_engine(engine);
        let meter = crate::engine_analysis_reads::master_meter_data(unified);
        let range = unsafe {
            crate::master_meter::hirari_master_meter_loudness_range(
                unified.meter_state() as *const std::ffi::c_void,
            )
        }
        .filter(|range| range.is_finite() && (0.0..=70.0).contains(range));
        let (loudness_range_lu, source) = match range {
            Some(range) => (serde_json::json!(range), "master_meter_live_lra_ring"),
            None => (serde_json::Value::Null, "master_meter_insufficient_history"),
        };
        serde_json::json!({
            "ok": true,
            "integrated_lufs": meter.integrated,
            "short_term_lufs": meter.short_term,
            "loudness_range_lu": loudness_range_lu,
            "source": source,
        })
        .to_string()
    }
    pub fn render_queue_status_json(&self) -> String {
        match self.bounce_snapshot() {
            Some(snapshot) => serde_json::json!({"ok":true,"state":snapshot.state,"progress":snapshot.progress,"progress_available":snapshot.progress_available}).to_string(),
            None => r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into(),
        }
    }
    pub fn midi_clock_status_json(&self) -> String {
        match self.engine_opt() {
            Some(engine) => serde_json::json!({"ok":true,"ticks":engine.midi_clock_ticks(),"last_tick":engine.midi_clock_last_tick(),"bpm":engine.midi_clock_rate()}).to_string(),
            None => r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into(),
        }
    }
    pub fn midi_clock_tick_json(&self, timestamp: u64, bpm: Option<f64>) -> String {
        let Some(engine) = self.engine_opt() else {
            return r#"{"ok":false,"code":"engine_unavailable","retryable":true}"#.into();
        };
        if let Some(rate) = bpm.filter(|value| value.is_finite() && (20.0..=300.0).contains(value))
        {
            engine.set_midi_clock_rate(rate);
        }
        engine.midi_clock_tick(timestamp);
        let mut sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sync.clock_tick();
        serde_json::json!({"ok":true,"timestamp":timestamp,"ticks":engine.midi_clock_ticks(),"bpm":engine.midi_clock_rate(),"beat":sync.beat,"running":sync.running}).to_string()
    }
    pub fn external_sync_status_json(&self) -> String {
        let sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        serde_json::json!({"ok":true,"enabled":sync.enabled,"protocol":format!("{:?}", sync.protocol),"source":format!("{:?}", sync.source),"running":sync.running,"beat":sync.beat,"timecode":sync.timecode}).to_string()
    }
    pub fn configure_external_sync_json(
        &self,
        protocol: &str,
        source: &str,
        enabled: bool,
    ) -> String {
        let protocol = match protocol.trim().to_ascii_lowercase().as_str() {
            "midi" | "midi_clock" | "midiclock" => crate::sync_transport::SyncProtocol::MidiClock,
            "mtc" => crate::sync_transport::SyncProtocol::Mtc,
            "ltc" => crate::sync_transport::SyncProtocol::Ltc,
            _ => return r#"{"ok":false,"code":"invalid_sync_protocol","retryable":false}"#.into(),
        };
        let source = match source.trim().to_ascii_lowercase().as_str() {
            "internal" => crate::sync_transport::SyncSource::Internal,
            value
                if value
                    .strip_prefix("midi:")
                    .and_then(|id| id.parse::<u32>().ok())
                    .is_some() =>
            {
                crate::sync_transport::SyncSource::MidiPort(
                    value
                        .strip_prefix("midi:")
                        .and_then(|id| id.parse().ok())
                        .unwrap_or(0),
                )
            }
            value
                if value
                    .strip_prefix("audio:")
                    .and_then(|id| id.parse::<u32>().ok())
                    .is_some() =>
            {
                crate::sync_transport::SyncSource::AudioDevice(
                    value
                        .strip_prefix("audio:")
                        .and_then(|id| id.parse().ok())
                        .unwrap_or(0),
                )
            }
            value
                if value
                    .strip_prefix("network:")
                    .and_then(|id| id.parse::<u16>().ok())
                    .is_some() =>
            {
                crate::sync_transport::SyncSource::Network(
                    value
                        .strip_prefix("network:")
                        .and_then(|id| id.parse().ok())
                        .unwrap_or(0),
                )
            }
            _ => return r#"{"ok":false,"code":"invalid_sync_source","retryable":false}"#.into(),
        };
        let mut sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !source.validate()
            || (enabled
                && source == crate::sync_transport::SyncSource::Internal
                && protocol != crate::sync_transport::SyncProtocol::MidiClock)
        {
            return r#"{"ok":false,"code":"invalid_sync_configuration","retryable":false}"#.into();
        }
        sync.select_source(source);
        sync.configure(protocol, enabled);
        serde_json::json!({"ok":true,"enabled":sync.enabled,"protocol":format!("{:?}", sync.protocol),"source":format!("{:?}", sync.source),"running":sync.running}).to_string()
    }
    pub fn external_sync_mmc_json(&self, bytes: &[u8]) -> String {
        let Some(command) = crate::sync_transport::decode_mmc(bytes) else {
            return r#"{"ok":false,"code":"invalid_mmc_packet","retryable":false}"#.into();
        };
        let mut sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !sync.apply_mmc(command) {
            return r#"{"ok":false,"code":"sync_disabled","retryable":false}"#.into();
        }
        if let Some(engine) = self.engine_opt() {
            match command {
                crate::sync_transport::MmcCommand::Stop
                | crate::sync_transport::MmcCommand::RecordPunchOut => {
                    let _ = crate::engine_transport::try_set_playing(engine, engine.get_core(), false);
                }
                crate::sync_transport::MmcCommand::Play
                | crate::sync_transport::MmcCommand::DeferredPlay
                | crate::sync_transport::MmcCommand::RecordPunchIn
                | crate::sync_transport::MmcCommand::FastForward
                | crate::sync_transport::MmcCommand::Rewind => {
                    let rate = engine.get_sample_rate();
                    let bpm = engine.get_tempo();
                    if rate.is_finite() && bpm.is_finite() && rate > 0.0 && bpm > 0.0 {
                        let samples = (sync.beat * rate * 60.0 / f64::from(bpm)).round();
                        if samples.is_finite() && samples >= 0.0 {
                            engine.set_playhead(samples.min(u64::MAX as f64) as u64);
                        }
                    }
                    let _ = crate::engine_transport::try_set_playing(engine, engine.get_core(), true);
                }
            }
        }
        serde_json::json!({"ok":true,"operation":"mmc","running":sync.running,"beat":sync.beat})
            .to_string()
    }
    pub fn external_sync_mtc_json(&self, h: u8, m: u8, s: u8, f: u8, fps: u8) -> String {
        let timecode = crate::sync_transport::Timecode {
            hours: h,
            minutes: m,
            seconds: s,
            frames: f,
            fps,
        };
        let mut sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if sync.set_timecode(timecode).is_err() {
            return r#"{"ok":false,"code":"invalid_mtc_timecode","retryable":false}"#.into();
        }
        if let Some(engine) = self.engine_opt() {
            let rate = engine.get_sample_rate();
            if rate.is_finite() && rate > 0.0 {
                let samples =
                    (timecode.frame_index() as f64 * rate / f64::from(timecode.fps)).round();
                if samples.is_finite() && samples >= 0.0 {
                    engine.set_playhead(samples.min(u64::MAX as f64) as u64);
                }
            }
            let _ = crate::engine_transport::try_set_playing(engine, engine.get_core(), sync.running);
        }
        serde_json::json!({"ok":true,"operation":"mtc","running":sync.running,"timecode":timecode})
            .to_string()
    }
    pub fn export_midi_file(&self, path: &str) -> Result<usize, String> {
        let notes = self
            .scheduled_midi_notes
            .lock()
            .map_err(|_| "MIDI note state unavailable".to_owned())?
            .clone();
        let Some(engine) = self.engine_opt() else {
            return Err("audio engine unavailable".into());
        };
        let packed_tempo = self.tempo_read_events();
        if !packed_tempo.len().is_multiple_of(3) {
            return Err("native tempo map is malformed".into());
        }
        let mut tempo_map = packed_tempo
            .as_chunks::<3>()
            .0
            .iter()
            .map(|event| crate::project_contracts::TempoEventContract {
                beat: event[0],
                bpm: event[1],
                ramp: event[2] != 0.0,
            })
            .collect::<Vec<_>>();
        if tempo_map.is_empty() {
            tempo_map.push(crate::project_contracts::TempoEventContract {
                beat: 0.0,
                bpm: f64::from(engine.get_tempo()),
                ramp: false,
            });
        }
        let packed_time_signatures = self.tempo_read_signatures();
        if !packed_time_signatures.len().is_multiple_of(3) {
            return Err("native time signature map is malformed".into());
        }
        let mut time_signature_map = Vec::new();
        for event in packed_time_signatures.as_chunks::<3>().0 {
            if !event[0].is_finite()
                || !event[1].is_finite()
                || !event[2].is_finite()
                || event[1].fract() != 0.0
                || event[2].fract() != 0.0
                || event[1] < 0.0
                || event[2] < 0.0
            {
                return Err("native time signature map is invalid".into());
            }
            let time_signature = crate::project_contracts::TimeSignatureEventContract {
                beat: event[0],
                numerator: u8::try_from(event[1] as u64)
                    .map_err(|_| "native time signature numerator is out of range")?,
                denominator: u8::try_from(event[2] as u64)
                    .map_err(|_| "native time signature denominator is out of range")?,
            };
            time_signature
                .validate()
                .map_err(|error| error.to_string())?;
            time_signature_map.push(time_signature);
        }
        let mut positioned = Vec::with_capacity(notes.len());
        for note in notes {
            let end_sample = note
                .start_sample
                .checked_add(note.length_samples)
                .ok_or_else(|| "MIDI note end overflows".to_owned())?;
            positioned.push(crate::midi_file::MidiExportNote {
                start_beat: engine.samples_to_beats(note.start_sample),
                end_beat: engine.samples_to_beats(end_sample),
                note,
            });
        }
        crate::midi_file::write_standard_midi_with_maps(
            std::path::Path::new(path),
            &positioned,
            &tempo_map,
            &time_signature_map,
        )
    }
    pub fn set_midi_note_vibrato_rate_without_undo(
        &self,
        track: u32,
        pitch: u8,
        start: u64,
        rate: u16,
    ) -> bool {
        self.set_midi_note_vibrato_rate_for_region_without_undo(track, 0, pitch, start, rate)
    }

    pub fn set_midi_note_vibrato_rate_for_region_without_undo(
        &self,
        track: u32,
        region_id: u32,
        pitch: u8,
        start: u64,
        rate: u16,
    ) -> bool {
        if track == 0 || !(500..=20_000).contains(&rate) {
            return false;
        }
        let Ok(mut _pending) = self.midi_note_transaction_before.lock() else {
            return false;
        };
        let Ok(mut notes) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let Ok(_history) = self.midi_lyric_history.lock() else {
            return false;
        };
        let _gate = crate::midi_note_edit::MidiEditGateGuard::lock();
        let Some(note) = notes.iter_mut().find(|note| {
            note.track_id == track
                && note.region_id == region_id
                && note.pitch == pitch
                && note.start_sample == start
        }) else {
            return false;
        };
        note.vibrato_rate_millihz = rate;
        rates.insert((track, region_id, pitch, start), rate);
        true
    }
}

#[cfg(test)]
mod export_queue_async_tests {
    use super::*;
    use std::path::PathBuf;

    fn queue_dir() -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("hirari-export-queue-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        folder
    }

    fn job(name: &str, codec: &str) -> String {
        serde_json::json!({
            "name": name,
            "codec": codec,
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": false,
            "lufs_target": -23.0,
        })
        .to_string()
    }

    fn enqueue(core: &HirariCore, name: &str, codec: &str) {
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job(name, codec))).unwrap();
        assert_eq!(response["ok"], true, "enqueue {name}: {response}");
    }

    fn queued_names(core: &HirariCore) -> Vec<String> {
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        snapshot["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|job| job["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// A one-beat instrument region so the async bounce has a real,
    /// non-empty project to render (mirrors the UI queue test setup).
    fn core_with_project() -> HirariCore {
        let core = HirariCore::new_offline().unwrap();
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(1.0);
        core.set_midi_note(track, 60, 100, start, length);
        core
    }

    #[test]
    fn export_queue_start_next_on_empty_queue_starts_nothing() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["started"], false);
        assert_eq!(response["queued"], 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_start_next_peeks_and_suffixes_collisions() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        // Pre-existing render forces the `_2` collision suffix (the
        // destination is the sanitized form of the job name).
        std::fs::write(dir.join("queue_a.wav"), b"existing").unwrap();
        enqueue(&core, "queue a", "WAV");
        enqueue(&core, "second", "WAV");
        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        assert_eq!(response["ok"], true, "start: {response}");
        assert_eq!(response["started"], true);
        assert_eq!(response["name"], "queue a");
        assert!(
            response["destination"]
                .as_str()
                .unwrap()
                .ends_with("queue_a_2.wav"),
            "sanitized collision destination: {response}"
        );
        // Peeked, not popped: both jobs are still queued while the
        // bounce is in flight.
        assert_eq!(response["queued"], 2);
        assert_eq!(queued_names(&core), ["queue a", "second"]);
        // Let the worker finish so its session is idle for drop, then
        // confirm: exactly the front job leaves the queue.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !core
            .get_bounce_status()
            .is_some_and(|(state, _)| state == 3)
        {
            assert!(std::time::Instant::now() < deadline, "bounce never completed");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("queue a", "completed", None))
                .unwrap();
        assert_eq!(settled["removed"], true);
        assert_eq!(queued_names(&core), ["second"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_finish_failed_and_cancelled_drop_only_the_front_job() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        enqueue(&core, "first", "WAV");
        enqueue(&core, "second", "WAV");
        enqueue(&core, "third", "WAV");

        // A mismatched name removes nothing (the queue changed under
        // the run, or the UI settled a stale job).
        let settled: serde_json::Value = serde_json::from_str(
            &core.finish_export_queue_job_json("second", "completed", None),
        )
        .unwrap();
        assert_eq!(settled["removed"], false);
        assert_eq!(queued_names(&core), ["first", "second", "third"]);

        // Failed: front dropped, error recorded, rest intact.
        let settled: serde_json::Value = serde_json::from_str(
            &core.finish_export_queue_job_json("first", "failed", Some("boom")),
        )
        .unwrap();
        assert_eq!(settled["removed"], true);
        assert_eq!(queued_names(&core), ["second", "third"]);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        assert_eq!(snapshot["last_error"], "boom");

        // Cancelled: front dropped, error cleared, rest intact.
        let settled: serde_json::Value = serde_json::from_str(
            &core.finish_export_queue_job_json("second", "cancelled", None),
        )
        .unwrap();
        assert_eq!(settled["removed"], true);
        assert_eq!(queued_names(&core), ["third"]);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        assert!(snapshot["last_error"].is_null(), "snapshot: {snapshot}");

        // Unknown outcome is rejected without touching the queue.
        let settled: serde_json::Value =
            serde_json::from_str(&core.finish_export_queue_job_json("third", "exploded", None))
                .unwrap();
        assert_eq!(settled["ok"], false);
        assert_eq!(queued_names(&core), ["third"]);
    }

    #[test]
    fn export_queue_start_next_rejects_non_wav_and_bad_directory() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = core_with_project();
        let dir = queue_dir();
        enqueue(&core, "lossy-ish", "FLAC");

        let missing = dir.join("missing");
        let response: serde_json::Value = serde_json::from_str(
            &core.start_next_export_queue_job_json(&missing.to_string_lossy()),
        )
        .unwrap();
        assert_eq!(response["ok"], false);
        assert_eq!(response["code"], "invalid_export_directory");

        let response: serde_json::Value =
            serde_json::from_str(&core.start_next_export_queue_job_json(&dir.to_string_lossy()))
                .unwrap();
        assert_eq!(response["ok"], false);
        assert_eq!(response["code"], "external_encoder_required");
        // Pre-start validation keeps the job queued and stamps the error.
        assert_eq!(queued_names(&core), ["lossy-ish"]);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        assert_eq!(
            snapshot["last_error"],
            "external encoder required for requested codec"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod loudness_range_diagnostic_tests {
    use super::*;

    #[test]
    fn master_loudness_range_reports_live_meter_without_inventing_a_range() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        let response: serde_json::Value =
            serde_json::from_str(&core.master_loudness_range_json()).unwrap();
        assert_eq!(response["ok"], true, "response: {response}");
        // No audio has reached the live meter yet, so its LRA ring is
        // empty: the field stays present-but-null instead of
        // fabricating a number the UI would present as real.
        assert!(response["loudness_range_lu"].is_null(), "response: {response}");
        assert_eq!(response["source"], "master_meter_insufficient_history");
        assert!(response["integrated_lufs"].as_f64().is_some());
        assert!(response["short_term_lufs"].as_f64().is_some());
    }

    #[test]
    fn master_loudness_range_publishes_after_audio_reaches_the_live_meter() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().unwrap();
        // Feed the engine's own master meter through the same process
        // entry the audio callback uses (engine_block finish_block),
        // loud / quiet / loud: enough 400ms windows for the getter's
        // minimum, spanning ~8 LU of level change.
        let engine = core.engine_opt().unwrap();
        let meter_state = crate::get_unified_engine(engine).meter_state() as *mut std::ffi::c_void;
        assert!(!meter_state.is_null());
        for amplitude in [0.5f32, 0.2, 0.5] {
            let samples: Vec<f32> = (0..96_000)
                .map(|i| {
                    amplitude
                        * ((2.0 * std::f32::consts::PI * 1_000.0 * i as f32) / 48_000.0).sin()
                })
                .collect();
            for chunk in samples.chunks(512) {
                unsafe {
                    crate::master_meter::hirari_master_meter_process(
                        meter_state,
                        chunk.as_ptr(),
                        chunk.as_ptr(),
                        chunk.len(),
                    );
                }
            }
        }
        let response: serde_json::Value =
            serde_json::from_str(&core.master_loudness_range_json()).unwrap();
        assert_eq!(response["ok"], true, "response: {response}");
        assert_eq!(response["source"], "master_meter_live_lra_ring", "response: {response}");
        let range = response["loudness_range_lu"]
            .as_f64()
            .unwrap_or_else(|| panic!("expected a numeric range: {response}"));
        assert!((4.0..12.0).contains(&range), "response: {response}");
    }
}
