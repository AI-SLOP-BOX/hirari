

impl HirariCore {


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
    ///
    /// Non-WAV jobs carry a `pending_encode` (scratch WAV + final codec
    /// path) stashed at start. A `completed` settle encodes the scratch
    /// to the final path (without holding the queue lock) before the
    /// job leaves the queue; an encode failure drops the job like a
    /// failed bounce and records `last_error` + `encode_failed`.
    /// Failed/cancelled settles delete the scratch best-effort.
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
        // Phase 1 (short lock): verify the front job and take its
        // pending encode, if any. Encoding never holds the lock.
        let (front_job, pending_encode, pending_cleanup) = {
            let Ok(mut queue) = self.export_queue.lock() else {
                return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
            };
            let Some(front) = queue.jobs.first() else {
                return serde_json::json!({
                    "ok": true,
                    "removed": false,
                    "outcome": outcome,
                    "queued": 0
                })
                .to_string();
            };
            if front.name != job_name {
                return serde_json::json!({
                    "ok": true,
                    "removed": false,
                    "outcome": outcome,
                    "queued": queue.jobs.len()
                })
                .to_string();
            }
            let front_job = front.clone();
            let taken = if queue
                .pending_encode
                .as_ref()
                .is_some_and(|pending| pending.job_name == job_name)
            {
                queue.pending_encode.take()
            } else {
                None
            };
            if outcome == "completed" {
                (front_job, taken, None)
            } else {
                (front_job, None, taken)
            }
        };
        if let Some(pending) = &pending_cleanup {
            let _ = std::fs::remove_file(&pending.scratch_wav);
        }
        if outcome == "completed" {
            if let Some(pending) = pending_encode {
                let result = Self::encode_export_queue_render(
                    &front_job,
                    &pending.scratch_wav,
                    &pending.final_path,
                );
                let _ = std::fs::remove_file(&pending.scratch_wav);
                let Ok(mut queue) = self.export_queue.lock() else {
                    return r#"{"ok":false,"code":"export_queue_unavailable","retryable":true}"#.into();
                };
                let removed = queue
                    .jobs
                    .first()
                    .is_some_and(|front| front.name == job_name);
                if !removed {
                    return serde_json::json!({
                        "ok": true,
                        "removed": false,
                        "outcome": outcome,
                        "queued": queue.jobs.len()
                    })
                    .to_string();
                }
                queue.jobs.remove(0);
                return match result {
                    Ok(loudness) => {
                        queue.last_error = None;
                        let mut document = serde_json::json!({
                            "ok": true,
                            "removed": true,
                            "outcome": outcome,
                            "queued": queue.jobs.len(),
                            "destination": pending.final_path.to_string_lossy(),
                            "encoded": true
                        });
                        // Batch 427: the encode's own loudness outcome
                        // rides the settle response — the poll captions
                        // from it directly (no scratch recompute).
                        if let Some(outcome) = loudness {
                            document["loudness"] =
                                Self::loudness_outcome_document(&outcome, front_job.lufs_target);
                        }
                        document.to_string()
                    }
                    Err(message) => {
                        let _ = std::fs::remove_file(&pending.final_path);
                        queue.last_error = Some(message.clone());
                        serde_json::json!({
                            "ok": true,
                            "removed": true,
                            "outcome": "failed",
                            "code": "encode_failed",
                            "error": message,
                            "encode_failed": true,
                            "queued": queue.jobs.len()
                        })
                        .to_string()
                    }
                };
            }
        }
        // Normal settle: WAV completion, or failed/cancelled.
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
    ///
    /// `cumulative_true_peak_dbtp` (additive, round-21 P2#2) is the
    /// analysis engine's cumulative peak (`stats[3]`): the maximum
    /// sample peak in dBTP since the last meter reset/prepare,
    /// which resets with the same generation as integrated and
    /// short-term and never decays. It is deliberately distinct
    /// from the master meter's decayed per-block true peaks
    /// (`true_peak_l`/`true_peak_r`, ×0.999/block) behind the polled
    /// display state: those fall far below the programme peak
    /// after a pause, so the loudness-preset ceiling must be
    /// computed from this cumulative value, not from them. The
    /// value publishes verbatim while finite and in physical range
    /// (−100 dBTP is the engine's no-programme floor); anything
    /// else publishes null, and preset consumers refuse on null
    /// rather than guess a ceiling.
    ///
    /// `generation` (additive) is the master meter's
    /// cumulative-readings generation, read through
    /// `hirari_master_meter_generation_value`: 0 at meter creation
    /// and incremented by one on every meter reset — `prepare`
    /// routes through reset, so exactly once per prepare — and
    /// never by processing audio. The readings in this payload
    /// (integrated/short-term, cumulative peak, loudness range)
    /// accumulated only since the reset that produced the reported
    /// generation, so consumers can tell when they re-based. The
    /// field publishes the getter's value verbatim, or null when
    /// there is no live meter state to read it from.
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
        // Cumulative peak from the same analysis stats the meter
        // reads above (`stats[3]`); `master_meter_data` discards
        // it, so read the stats array here (a null meter state
        // leaves the freshly-created sentinels, peak at the −100
        // floor). Published only while finite and in the same
        // physical range the UI parser accepts; otherwise null.
        let mut stats = [-70.0f32, -70.0, -70.0, -100.0];
        unsafe {
            crate::master_meter::hirari_master_meter_analysis_stats(
                unified.meter_state() as *const std::ffi::c_void,
                stats.as_mut_ptr(),
            )
        };
        let cumulative_true_peak_dbtp = stats[3];
        let cumulative_true_peak_dbtp = if cumulative_true_peak_dbtp.is_finite()
            && (-100.0..=60.0).contains(&cumulative_true_peak_dbtp)
        {
            serde_json::json!(cumulative_true_peak_dbtp)
        } else {
            serde_json::Value::Null
        };
        // Meter generation from the same live meter the range and
        // stats above were read from: the core accessor returns
        // `None` for a null meter state, published as null rather
        // than the FFI wrapper's `u64::MAX` sentinel so a missing
        // meter never masquerades as a reachable generation.
        let generation = unsafe {
            crate::master_meter::hirari_master_meter_generation_value(
                unified.meter_state() as *const std::ffi::c_void,
            )
        };
        let generation = match generation {
            Some(generation) => serde_json::json!(generation),
            None => serde_json::Value::Null,
        };
        serde_json::json!({
            "ok": true,
            "integrated_lufs": meter.integrated,
            "short_term_lufs": meter.short_term,
            "loudness_range_lu": loudness_range_lu,
            "cumulative_true_peak_dbtp": cumulative_true_peak_dbtp,
            "source": source,
            "generation": generation,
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
    /// Legacy external-sync configure route (the AUDIO card passes
    /// protocol/source/enabled only). Routes to the host follower
    /// with host auto-detect preferences: no project rate is carried
    /// on this route, so the follower adopts the first valid wire
    /// rate (24/25/29/30) instead of rejecting non-30 streams.
    /// Production callers that persist sync settings should use
    /// [`Self::configure_external_sync_with_prefs_json`] (or the
    /// settings-document route below) so stored preferences —
    /// including a real `project_fps` and `mmc_device_id` — thread
    /// through instead of this auto-detect fallback.
    pub fn configure_external_sync_json(
        &self,
        protocol: &str,
        source: &str,
        enabled: bool,
    ) -> String {
        self.configure_external_sync_with_prefs_inner(
            protocol,
            source,
            enabled,
            crate::sync_transport::TimecodeLockPreferences::host_auto_detect(),
            0x7f,
        )
    }

    /// Preferences-aware variant of
    /// [`Self::configure_external_sync_json`]: `preferences_json` is
    /// parsed additively by `parse_host_sync_preferences` (flat
    /// fragment or a `SyncProjectSettings` document; `None`/absent
    /// fields = the legacy host auto-detect defaults above). Invalid
    /// preferences reject before either the per-core sync state or
    /// the host follower is touched. Explicit strict preferences
    /// (e.g. `project_fps: 30` with auto-detect off) keep their
    /// meaning: a mismatched stream stays honestly unlocked.
    pub fn configure_external_sync_with_prefs_json(
        &self,
        protocol: &str,
        source: &str,
        enabled: bool,
        preferences_json: Option<&str>,
    ) -> String {
        match parse_host_sync_preferences(preferences_json) {
            Ok((preferences, mmc_device_id)) => self.configure_external_sync_with_prefs_inner(
                protocol,
                source,
                enabled,
                preferences,
                mmc_device_id,
            ),
            Err(_) => r#"{"ok":false,"code":"invalid_sync_preferences","retryable":false}"#.into(),
        }
    }

    /// Settings-document configure route: parses a full
    /// `SyncProjectSettings` JSON document (the shape the AUDIO
    /// card persists in the shared UI preferences file and restores
    /// at startup) and routes its source/protocol/enabled, nested
    /// timecode preferences, and `mmc_device_id` to both the
    /// per-core sync state and the process-global host follower.
    /// A malformed or invalid document rejects with
    /// `invalid_sync_preferences` before either side is touched;
    /// absent/corrupt stored settings never reach this route (the
    /// caller falls back to the legacy auto-detect route).
    pub fn configure_external_sync_from_settings_json(&self, settings_json: &str) -> String {
        let settings = match crate::sync_transport::SyncProjectSettings::from_json(
            settings_json.trim(),
        ) {
            Ok(settings) => settings,
            Err(_) => {
                return r#"{"ok":false,"code":"invalid_sync_preferences","retryable":false}"#
                    .into()
            }
        };
        self.configure_external_sync_with_enums_inner(
            settings.source,
            settings.protocol,
            settings.enabled,
            settings.timecode,
            settings.mmc_device_id,
        )
    }

    fn configure_external_sync_with_prefs_inner(
        &self,
        protocol: &str,
        source: &str,
        enabled: bool,
        preferences: crate::sync_transport::TimecodeLockPreferences,
        mmc_device_id: u8,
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
        self.configure_external_sync_with_enums_inner(
            source,
            protocol,
            enabled,
            preferences,
            mmc_device_id,
        )
    }

    fn configure_external_sync_with_enums_inner(
        &self,
        source: crate::sync_transport::SyncSource,
        protocol: crate::sync_transport::SyncProtocol,
        enabled: bool,
        preferences: crate::sync_transport::TimecodeLockPreferences,
        mmc_device_id: u8,
    ) -> String {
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
        // Route the validated configuration to the process-global host
        // follower the device taps feed: enabling arms it with the same
        // parsed source/protocol enums, disabling resets it to the
        // disabled default so no stale lock or beat survives.
        if enabled {
            // Route the MMC device id this entry point resolved:
            // the stored `SyncProjectSettings` id on the settings /
            // prefs-aware routes, broadcast `0x7f` (accept-any, the
            // pre-filter behavior) on the legacy route that carries
            // no id. The lock preferences routed alongside are
            // likewise the resolved values: explicit stored prefs,
            // or host auto-detect on the legacy route.
            crate::sync_transport::configure_host_external_sync(
                source,
                protocol,
                true,
                mmc_device_id,
                preferences,
            );
        } else {
            crate::sync_transport::reset_host_external_sync();
        }
        // A fresh configuration starts a fresh chase edge: the next
        // locked+running observation may auto-start once.
        HOST_SYNC_WAS_CHASEABLE.store(false, std::sync::atomic::Ordering::SeqCst);
        serde_json::json!({"ok":true,"enabled":sync.enabled,"protocol":format!("{:?}", sync.protocol),"source":format!("{:?}", sync.source),"running":sync.running,"project_fps":preferences.project_fps,"auto_detect_frame_rate":preferences.auto_detect_frame_rate,"mmc_device_id":mmc_device_id}).to_string()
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
                // `frame_index()` is DF-corrected for fps=29, so the
                // divisor must be the true playback rate
                // (30000/1001), not the nominal label rate 29 —
                // dividing by 29 placed the playhead ~+3.3% late
                // (round-21 P2#4). `effective_frame_rate()` returns
                // `fps` unchanged for every non-drop rate, matching
                // the follower paths.
                let samples = (timecode.frame_index() as f64 * rate
                    / timecode.effective_frame_rate())
                    .round();
                if samples.is_finite() && samples >= 0.0 {
                    engine.set_playhead(samples.min(u64::MAX as f64) as u64);
                }
            }
            let _ = crate::engine_transport::try_set_playing(engine, engine.get_core(), sync.running);
        }
        serde_json::json!({"ok":true,"operation":"mtc","running":sync.running,"timecode":timecode})
            .to_string()
    }
}
