impl HirariCore {
    /// Address of the Control Room runtime the native audio callback renders with.
    ///
    /// The object is implemented in Rust (`control_room_runtime.rs`) but is
    /// created and destroyed by the engine's `ControlRoom` member, so its
    /// lifetime is exactly `engine`'s and `&self` keeps it alive for every call
    /// below. A zero address means the engine handle was never created; each
    /// `hirari_control_room_*` entry point treats a null handle the way the
    /// deleted null-`m_engine` C++ branches did (false for mutators, `-20.0` /
    /// `0` / `0.0` for the getter defaults), so behaviour matches either way.
    ///
    /// Everything below calls the very functions the C++ forwarding shims used
    /// to invoke -- only the route is shorter. Two operations still consult the
    /// engine for facts Rust does not own: `bus_track_exists`, which answers
    /// against the native track list where a cue's bus target must resolve.
    #[inline]
    fn control_room_handle(&self) -> *mut std::ffi::c_void {
        self.control_room_state as *mut std::ffi::c_void
    }

    pub fn audio_output_channel_count(&self) -> u32 {
        crate::audio_driver_view::output_channel_count(self.driver_handle())
    }

    pub fn add_control_room_speaker(&self, name: &str, gain: f32) -> bool {
        !name.trim().is_empty()
            && name.len() <= 128
            && gain.is_finite()
            && (0.0..=4.0).contains(&gain)
            && unsafe {
                crate::control_room_runtime::hirari_control_room_add_speaker(
                    self.control_room_handle(),
                    name.as_ptr(),
                    name.len(),
                    gain,
                )
            }
            && self.control_room.lock().map(|mut state| {
                let added = state.add_monitor_output(name);
                let index = state.monitor_outputs.len().saturating_sub(1);
                if added { let _ = state.set_output_gain(index, gain); }
                added
            }).unwrap_or(false)
    }
    pub fn select_control_room_speaker(&self, index: u32) -> bool {
        let native = unsafe {
            crate::control_room_runtime::hirari_control_room_select_speaker(
                self.control_room_handle(),
                index as usize,
            )
        };
        let model = self.control_room.lock().map(|mut state| state.select_output(index as usize)).unwrap_or(false);
        native && model
    }
    pub fn remove_control_room_speaker(&self, index: u32) -> bool {
        let native = unsafe {
            crate::control_room_runtime::hirari_control_room_remove_speaker(
                self.control_room_handle(),
                index as usize,
            )
        };
        let model = self.control_room.lock()
            .map(|mut state| state.remove_monitor_output(index as usize))
            .unwrap_or(false);
        native && model
    }
    pub fn set_control_room_speaker_gain(&self, index: u32, gain: f32) -> bool {
        gain.is_finite()
            && (0.0..=4.0).contains(&gain)
            && unsafe {
                crate::control_room_runtime::hirari_control_room_set_speaker_gain(
                    self.control_room_handle(),
                    index as usize,
                    gain,
                )
            }
            && self.control_room.lock().map(|mut state| state.set_output_gain(index as usize, gain)).unwrap_or(false)
    }
    pub fn set_control_room_speaker_enabled(&self, index: u32, enabled: bool) -> bool {
        let native = unsafe {
            crate::control_room_runtime::hirari_control_room_set_speaker_enabled(
                self.control_room_handle(),
                index as usize,
                enabled,
            )
        };
        let model = self.control_room.lock().map(|mut state| state.set_output_enabled(index as usize, enabled)).unwrap_or(false);
        native && model
    }
    pub fn upsert_control_room_cue(&self, id: u32, gain: f32, enabled: bool) -> bool {
        id != 0
            && gain.is_finite()
            && (0.0..=4.0).contains(&gain)
            && unsafe {
                crate::control_room_runtime::hirari_control_room_upsert_cue(
                    self.control_room_handle(),
                    id,
                    gain,
                    enabled,
                )
            }
            && self.control_room.lock().map(|mut state| state.upsert_cue(id, gain, enabled)).unwrap_or(false)
    }
    pub fn remove_control_room_cue(&self, id: u32) -> bool {
        let native = id != 0 && unsafe {
            crate::control_room_runtime::hirari_control_room_remove_cue(self.control_room_handle(), id)
        };
        let model = id != 0 && self.control_room.lock()
            .map(|mut state| state.remove_cue(id))
            .unwrap_or(false);
        native && model
    }
    pub fn set_control_room_cue_enabled(&self, id: u32, enabled: bool) -> bool {
        let native = id != 0 && unsafe {
            crate::control_room_runtime::hirari_control_room_set_cue_enabled(
                self.control_room_handle(),
                id,
                enabled,
            )
        };
        let model = id != 0 && self.control_room.lock()
            .map(|mut state| state.set_cue_enabled(id, enabled))
            .unwrap_or(false);
        native && model
    }
    pub fn set_control_room_cue_bus_track(&self, cue_id: u32, bus_track_id: Option<u32>) -> bool {
        if bus_track_id == Some(0) { return false; }
        let bus = bus_track_id.unwrap_or(0);
        // A non-zero bus target must resolve to a real BusTrack in the native
        // track list. HirariUnifiedEngine used to enforce that inline before
        // forwarding; the list is C++-owned, so it now answers through the one
        // accessor added for it while the write goes straight to the runtime.
        let native = (bus == 0
            || self.engine_opt().is_some_and(|engine| engine.bus_track_exists(bus)))
            && unsafe {
                crate::control_room_runtime::hirari_control_room_set_cue_bus(
                    self.control_room_handle(),
                    cue_id,
                    bus,
                )
            };
        native && self.control_room.lock()
            .map(|mut state| state.set_cue_bus_track(cue_id, bus_track_id))
            .unwrap_or(false)
    }
    pub fn set_control_room_cue_output_channel(
        &self,
        cue_id: u32,
        output_channel: Option<u32>,
    ) -> bool {
        if output_channel.is_some_and(|channel| {
            channel > 30 || (channel != 0 && channel & 1 != 0)
        }) {
            return false;
        }
        let native = unsafe {
            crate::control_room_runtime::hirari_control_room_set_cue_output(
                self.control_room_handle(),
                cue_id,
                output_channel.unwrap_or(0),
            )
        };
        native && self.control_room.lock()
            .map(|mut state| state.set_cue_output_channel(cue_id, output_channel))
            .unwrap_or(false)
    }
    pub fn set_control_room_cue_click_enabled(&self, cue_id: u32, enabled: bool) -> bool {
        let native = unsafe {
            crate::control_room_runtime::hirari_control_room_set_cue_click(
                self.control_room_handle(),
                cue_id,
                enabled,
            )
        };
        native && self.control_room.lock()
            .map(|mut state| state.set_cue_click_enabled(cue_id, enabled))
            .unwrap_or(false)
    }
    pub fn control_room_cue_gain(&self, id: u32) -> f32 {
        unsafe { crate::control_room_runtime::hirari_control_room_cue_gain(self.control_room_handle(), id) }
    }
    pub fn select_control_room_cue(&self, id: Option<u32>) -> bool {
        let native_id = id.unwrap_or(0);
        // Selecting a cue is only legal when its bus target resolves to a real
        // BusTrack. The engine used to look that up itself before committing;
        // the lookup order below mirrors it exactly -- read the cue's bus from
        // the runtime, reject a zero or missing target, then commit.
        if native_id != 0 {
            let bus_track_id = unsafe {
                crate::control_room_runtime::hirari_control_room_cue_bus(
                    self.control_room_handle(),
                    native_id,
                )
            };
            if bus_track_id == 0
                || !self.engine_opt().is_some_and(|engine| engine.bus_track_exists(bus_track_id))
            {
                return false;
            }
        }
        let committed = unsafe {
            crate::control_room_runtime::hirari_control_room_select_cue(
                self.control_room_handle(),
                native_id,
            )
        };
        if !committed {
            return false;
        }
        self.control_room.lock()
            .map(|mut state| state.select_cue(id))
            .unwrap_or(false)
    }
    pub fn selected_control_room_cue(&self) -> Option<u32> {
        self.control_room.lock_recover().active_cue
    }
    pub fn control_room_validate(&self) -> bool {
        unsafe { crate::control_room_runtime::hirari_control_room_validate(self.control_room_handle()) }
    }
    pub fn set_control_room_dim(&self, enabled: bool) {
        unsafe { crate::control_room_runtime::hirari_control_room_set_dim(self.control_room_handle(), enabled) };
        if let Ok(mut state) = self.control_room.lock() { state.dim = enabled; }
    }
    pub fn set_control_room_dim_db(&self, db: f32) -> bool {
        if !db.is_finite() || !(-60.0..=0.0).contains(&db) {
            return false;
        }
        let applied = unsafe {
            crate::control_room_runtime::hirari_control_room_set_dim_db(self.control_room_handle(), db)
        };
        if !applied {
            return false;
        }
        self.control_room.lock().map(|mut state| state.set_dim_db(db)).unwrap_or(false)
    }
    pub fn control_room_dim_db(&self) -> f32 {
        self.control_room
            .lock()
            .map(|state| state.dim_db)
            .unwrap_or(-20.0)
    }
    pub fn set_control_room_talkback(&self, enabled: bool, gain: f32) {
        if gain.is_finite() {
            let gain = gain.clamp(0.0, 4.0);
            unsafe {
                crate::control_room_runtime::hirari_control_room_set_talkback(
                    self.control_room_handle(),
                    enabled,
                    gain,
                )
            };
            if let Ok(mut state) = self.control_room.lock() {
                state.talkback = enabled;
                state.talkback_gain = gain;
            }
        }
    }
    pub fn set_control_room_talkback_input_channel(&self, channel: u32) -> bool {
        channel < 32
            && unsafe {
                crate::control_room_runtime::hirari_control_room_set_talkback_channel(
                    self.control_room_handle(),
                    channel,
                )
            }
            && self.control_room.lock().map(|mut state| {
                state.talkback_input_channel = channel;
                true
            }).unwrap_or(false)
    }
    pub fn control_room_talkback_input_channel(&self) -> u32 {
        unsafe {
            crate::control_room_runtime::hirari_control_room_talkback_channel(self.control_room_handle())
        }
    }
    pub fn control_room_dimmed(&self) -> bool {
        unsafe { crate::control_room_runtime::hirari_control_room_is_dimmed(self.control_room_handle()) }
    }
    pub fn control_room_talkback_enabled(&self) -> bool {
        unsafe {
            crate::control_room_runtime::hirari_control_room_talkback_enabled(self.control_room_handle())
        }
    }
    pub fn control_room_monitor_gain(&self) -> f32 {
        unsafe { crate::control_room_runtime::hirari_control_room_monitor_gain(self.control_room_handle()) }
    }

    pub fn set_automation_data(
        &self,
        track_id: u32,
        param_id: u32,
        packed_points: Vec<f64>,
    ) -> bool {
        let changed = self
            .engine_opt()
            .is_some_and(|engine| engine.set_automation_data(track_id, param_id, packed_points));
        if changed {
            self.publish_production_event(
                crate::production_events::ProductionEvent::AutomationChanged {
                    target: format!("audio.track.{track_id}.parameter.{param_id}"),
                },
            );
        }
        changed
    }

    pub fn set_automation_data_diagnostic_json(
        &self,
        track_id: u32,
        param_id: u32,
        packed_points: Vec<f64>,
    ) -> String {
        if !packed_points.len().is_multiple_of(3) {
            return "{\"code\":\"invalid_automation_points\",\"retryable\":false}".to_owned();
        }
        if packed_points.len() > 24_576 || packed_points.iter().any(|value| !value.is_finite()) {
            return "{\"code\":\"non_finite_automation_points\",\"retryable\":false}".to_owned();
        }
        if param_id > 1 {
            return "{\"code\":\"unsupported_automation_parameter\",\"retryable\":false}".to_owned();
        }
        let (min_value, max_value) = if param_id == 0 {
            (0.0, 2.0)
        } else {
            (-1.0, 1.0)
        };
        let mut previous_time = f64::NEG_INFINITY;
        for triple in packed_points.as_chunks::<3>().0 {
            if triple[0] < 0.0
                || triple[0].fract() != 0.0
                || triple[0] <= previous_time
                || !(min_value..=max_value).contains(&triple[1])
                || !(-1.0..=1.0).contains(&triple[2])
            {
                return "{\"code\":\"invalid_automation_range\",\"retryable\":false}".to_owned();
            }
            previous_time = triple[0];
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if self.set_automation_data(track_id, param_id, packed_points) {
            return format!("{{\"ok\":true,\"track_id\":{track_id},\"parameter_id\":{param_id}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "automation_rejected",
                "automation data was rejected by the native graph",
            )
            .object(format!("track:{track_id}/parameter:{param_id}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn set_track_delay_automation_diagnostic_json(
        &self,
        track_id: u32,
        packed_points: Vec<f64>,
    ) -> String {
        if !packed_points.len().is_multiple_of(3)
            || packed_points.len() > 24_576
            || packed_points.iter().any(|value| !value.is_finite())
        {
            return "{\"code\":\"invalid_track_delay_automation\",\"retryable\":false}".to_owned();
        }
        let mut previous_time = f64::NEG_INFINITY;
        for triple in packed_points.as_chunks::<3>().0 {
            if triple[0] < 0.0
                || triple[0].fract() != 0.0
                || triple[0] <= previous_time
                || triple[1] < 0.0
                || triple[1] > 1.0
                || triple[2] < -1.0
                || triple[2] > 1.0
            {
                return "{\"code\":\"invalid_track_delay_automation_range\",\"retryable\":false}"
                    .to_owned();
            }
            previous_time = triple[0];
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if engine.set_track_delay_automation(track_id, packed_points) {
            return format!("{{\"ok\":true,\"track_id\":{track_id},\"operation\":\"set_track_delay_automation\"}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "track_delay_automation_rejected",
                "track delay automation was rejected",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn set_plugin_parameter(
        &self,
        track_id: u32,
        plugin_index: u32,
        parameter_id: u32,
        value: f32,
    ) -> bool {
        if !value.is_finite() {
            return false;
        }
        let normalized = value.clamp(0.0, 1.0);
        let applied = self.engine_opt().is_some_and(|engine| {
            engine.set_plugin_parameter(track_id, plugin_index, parameter_id, normalized)
        });
        if applied {
            if let Ok(mut events) = self.plugin_parameter_events.lock() {
                if events.len() >= 256 {
                    events.drain(..64);
                }
                events.push(PluginParameterEvent {
                    track_id,
                    plugin_index,
                    parameter_id,
                    value: normalized,
                });
            }
        }
        applied
    }

    pub fn set_plugin_automation(
        &self,
        track_id: u32,
        plugin_index: u32,
        parameter_id: u32,
        packed_points: Vec<f64>,
    ) -> bool {
        self.engine_opt().is_some_and(|engine| {
            engine.set_plugin_automation(track_id, plugin_index, parameter_id, packed_points)
        })
    }

    pub fn set_plugin_parameter_diagnostic_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        parameter_id: u32,
        value: f32,
    ) -> String {
        if !value.is_finite() {
            return "{\"code\":\"non_finite_parameter\",\"retryable\":false}".to_owned();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let normalized = value.clamp(0.0, 1.0);
        if self.set_plugin_parameter(track_id, plugin_index, parameter_id, normalized) {
            return format!("{{\"ok\":true,\"track_id\":{track_id},\"plugin_index\":{plugin_index},\"parameter_id\":{parameter_id},\"value\":{normalized}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "plugin_parameter_rejected",
                "plugin parameter update was rejected",
            )
            .object(format!(
                "track:{track_id}/plugin:{plugin_index}/parameter:{parameter_id}"
            ))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    /// Analyze a bounded audio window and apply the resulting compressor
    /// settings as one user-facing undo transaction. The target plugin is
    /// expected to expose the internal Compressor parameter contract
    /// (0=threshold, 1=ratio, 2=attack, 3=release).
    pub fn apply_dynamics_suggestion_diagnostic_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        samples: Vec<f32>,
    ) -> String {
        if track_id == 0
            || samples.len() > 262_144
            || samples.iter().any(|sample| !sample.is_finite())
        {
            return serde_json::json!({
                "code": "invalid_dynamics_target",
                "retryable": false,
            })
            .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let params = crate::dynamics::DynamicsOrchestrator.suggest_parameters(&samples);
        let normalized = [
            ((params.threshold_db + 60.0) / 60.0).clamp(0.0, 1.0),
            ((params.ratio - 1.0) / 19.0).clamp(0.0, 1.0),
            ((params.attack_ms - 0.1) / 99.9).clamp(0.0, 1.0),
            ((params.release_ms - 5.0) / 995.0).clamp(0.0, 1.0),
        ];
        engine.begin_undo_transaction("Dynamics Assistant");
        for (parameter_id, value) in normalized.iter().copied().enumerate() {
            if !self.set_plugin_parameter(track_id, plugin_index, parameter_id as u32, value) {
                let _ = engine.abort_undo_transaction();
                return serde_json::json!({
                    "code": "dynamics_apply_rejected",
                    "retryable": false,
                    "track_id": track_id,
                    "plugin_index": plugin_index,
                    "parameter_id": parameter_id,
                })
                .to_string();
            }
        }
        if !engine.end_undo_transaction() {
            let _ = engine.abort_undo_transaction();
            return "{\"code\":\"dynamics_transaction_failed\",\"retryable\":true}".to_owned();
        }
        serde_json::json!({
            "ok": true,
            "operation": "apply_dynamics_suggestion",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "threshold_db": params.threshold_db,
            "ratio": params.ratio,
            "attack_ms": params.attack_ms,
            "release_ms": params.release_ms,
            "sample_count": samples.len(),
        })
        .to_string()
    }

    pub fn drain_plugin_parameter_events(&self) -> Vec<PluginParameterEvent> {
        self.plugin_parameter_events
            .lock()
            .map(|mut events| std::mem::take(&mut *events))
            .unwrap_or_default()
    }

    pub fn get_plugin_parameter(&self, track_id: u32, plugin_index: u32, parameter_id: u32) -> f32 {
        self.engine_opt().map_or(0.0, |engine| {
            engine.get_plugin_parameter(track_id, plugin_index, parameter_id)
        })
    }
    pub fn get_plugin_parameter_count(&self, track_id: u32, plugin_index: u32) -> u32 {
        self.engine_opt().map_or(0, |engine| {
            engine.get_plugin_parameter_count(track_id, plugin_index)
        })
    }
    /// Parameter IDs in display order. External plug-ins may use sparse IDs.
    pub fn get_plugin_parameter_ids(&self, track_id: u32, plugin_index: u32) -> Vec<u32> {
        self.engine_opt().map_or_else(Vec::new, |engine| {
            crate::engine_analysis_reads::plugin_parameter_ids(
                crate::get_unified_engine(engine),
                track_id,
                plugin_index,
            )
        })
    }

    pub fn get_plugin_parameter_controls(
        &self,
        track_id: u32,
        plugin_index: u32,
    ) -> Vec<crate::plugin_parameters::PluginParameterControl> {
        self.engine_opt().map_or_else(Vec::new, |engine| {
            crate::engine_analysis_reads::plugin_parameter_controls(
                crate::get_unified_engine(engine),
                track_id,
                plugin_index,
            )
        })
    }

    pub fn get_plugin_parameter_name(
        &self,
        track_id: u32,
        plugin_index: u32,
        parameter_id: u32,
    ) -> String {
        self.engine_opt().map_or_else(String::new, |engine| {
            engine.get_plugin_parameter_name(track_id, plugin_index, parameter_id)
        })
    }

    pub fn save_plugin_preset(&self, track_id: u32, plugin_index: u32, path: &str) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.save_plugin_preset(track_id, plugin_index, path))
    }

    pub fn save_plugin_preset_diagnostic_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        path: &str,
    ) -> String {
        if track_id == 0 || path.trim().is_empty() {
            return serde_json::json!({"code":"invalid_plugin_preset_target","retryable":false})
                .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if engine.save_plugin_preset(track_id, plugin_index, path) {
            return serde_json::json!({"ok":true,"operation":"save_plugin_preset","track_id":track_id,"plugin_index":plugin_index,"path":path}).to_string();
        }
        serde_json::json!({"code":"plugin_preset_save_failed","retryable":false,"track_id":track_id,"plugin_index":plugin_index}).to_string()
    }

    pub fn load_plugin_preset(&self, track_id: u32, plugin_index: u32, path: &str) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.load_plugin_preset(track_id, plugin_index, path))
    }

    pub fn load_plugin_preset_diagnostic_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        path: &str,
    ) -> String {
        if track_id == 0 || path.trim().is_empty() {
            return serde_json::json!({"code":"invalid_plugin_preset_target","retryable":false})
                .to_string();
        }
        if !std::path::Path::new(path).is_file() {
            return serde_json::json!({"code":"plugin_preset_not_found","retryable":false,"path":path}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if engine.load_plugin_preset(track_id, plugin_index, path) {
            return serde_json::json!({"ok":true,"operation":"load_plugin_preset","track_id":track_id,"plugin_index":plugin_index,"path":path}).to_string();
        }
        serde_json::json!({"code":"plugin_preset_load_failed","retryable":false,"track_id":track_id,"plugin_index":plugin_index}).to_string()
    }

    // ------------------------------------------------------------------
    // Whole-track presets: save / list / apply a track's insert chain
    // (built-in plugin types, bypass flags, normalized parameter values)
    // plus strip settings (volume, pan, mute, solo) as a named JSON file
    // in the track-presets directory. The file format and directory
    // conventions live in `support::templates` next to `TrackDef`.
    //
    // Capture scope truth: sandbox (third-party) slots ride the document
    // as `SANDBOX_KIND` (`u32::MAX`) plugin types with their bundle paths
    // in a parallel list, so the preset plugin records the kind as-is and
    // this module adds the path back as a `sandbox_plugin_path` field on
    // that plugin's JSON object (see
    // `inject_sandbox_plugin_paths`). The `TrackPresetFile` struct itself
    // has no path field and ignores the extra key, so version-1 readers
    // are unaffected; apply copies here read it back and insert the slot
    // through `add_sandboxed_plugin` after the same admission pre-check a
    // normal insert performs. A preset whose sandbox slot carries no
    // admissible path (a file/clipboard written before the sidecar
    // existed, a missing bundle, a quarantined one) is refused by name
    // before any mutation instead of failing mid-transaction. Sends,
    // automation, regions, and the track name are not captured; the
    // target keeps its own name and routing.
    // ------------------------------------------------------------------

    /// Builds the in-memory preset file for one snapshot track: its
    /// insert chain (types, bypasses, parameters in order) plus strip
    /// settings, under `preset_name`. Shared by the file save below and
    /// the strip-settings clipboard capture, so both capture exactly
    /// the same state.
    fn track_preset_file_for_track(
        track: &crate::project::ProjectTrack,
        preset_name: String,
    ) -> crate::templates::TrackPresetFile {
        crate::templates::TrackPresetFile {
            format: crate::templates::TRACK_PRESET_FORMAT.to_owned(),
            version: crate::templates::TRACK_PRESET_VERSION,
            name: preset_name,
            source_track_name: track.name.clone(),
            track_kind: crate::templates::normalize_track_preset_kind(&track.track_type),
            volume: track.volume,
            pan: track.pan,
            muted: track.muted,
            solo: track.solo,
            plugins: track
                .plugin_types
                .iter()
                .enumerate()
                .map(|(index, plugin_type)| crate::templates::TrackPresetPlugin {
                    plugin_type: *plugin_type,
                    bypassed: track.plugin_bypasses.get(index).copied().unwrap_or(false),
                    parameters: track
                        .plugin_parameter_values
                        .get(index)
                        .cloned()
                        .unwrap_or_default(),
                })
                .collect(),
        }
    }

    /// JSON key under which a sandbox preset slot carries its bundle
    /// path. `TrackPresetPlugin` has no path field (its shape lives in
    /// `support::templates`), so capture in this module injects the key
    /// into the serialized plugin object and apply reads it back;
    /// readers that only know the struct ignore the unknown key.
    const SANDBOX_PRESET_PATH_KEY: &str = "sandbox_plugin_path";

    /// JSON key under which a strip-settings clipboard capture carries
    /// the source track id at the preset document's top level. Additive
    /// like [`Self::SANDBOX_PRESET_PATH_KEY`]: `TrackPresetFile` has no
    /// source-id field (that shape lives in `support::templates`) and
    /// ignores the unknown key, so version-1 readers are unaffected.
    /// The core paste reads it back to refuse a paste onto the source
    /// track itself before any mutation (a self-paste would otherwise
    /// remove and re-add the whole chain, restarting sandbox workers
    /// and reverting live tweaks made after the copy). Only the
    /// in-memory clipboard capture injects it; a saved preset file
    /// applied to its source track stays a deliberate apply.
    const SOURCE_TRACK_ID_PRESET_KEY: &str = "source_track_id";

    /// Returns `preset_json` with `source_track_id` injected at the top
    /// level, for the strip-settings clipboard capture in
    /// [`Self::capture_track_strip_preset_json`].
    fn inject_source_track_id(
        preset_json: &str,
        source_track_id: u32,
    ) -> Result<String, String> {
        let mut value: serde_json::Value =
            serde_json::from_str(preset_json).map_err(|error| error.to_string())?;
        let Some(object) = value.as_object_mut() else {
            return Err("track preset json is not an object".to_owned());
        };
        object.insert(
            Self::SOURCE_TRACK_ID_PRESET_KEY.to_owned(),
            serde_json::json!(source_track_id),
        );
        serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
    }

    /// Reads the additive `source_track_id` back out of preset JSON
    /// (see [`Self::SOURCE_TRACK_ID_PRESET_KEY`]). `None` when the key
    /// is absent (a preset file, or a clipboard captured before the key
    /// existed), malformed, or zero: no source is known, so the paste
    /// plans every target as before.
    fn source_track_id_from_preset_json(preset_json: &str) -> Option<u32> {
        let value: serde_json::Value = serde_json::from_str(preset_json).ok()?;
        value
            .get(Self::SOURCE_TRACK_ID_PRESET_KEY)?
            .as_u64()
            .and_then(|track_id| u32::try_from(track_id).ok())
            .filter(|track_id| *track_id != 0)
    }

    /// Returns `preset_json` with every sandbox slot's bundle path
    /// injected under [`Self::SANDBOX_PRESET_PATH_KEY`], taken from
    /// `track.sandbox_plugin_paths` in sandbox-slot order (the same
    /// ordinal pairing project validation enforces). A preset without
    /// sandbox slots is returned byte-identical. A slot whose path the
    /// document does not carry stays without the key, so the apply-side
    /// planning refuses it by name instead of guessing a bundle.
    fn inject_sandbox_plugin_paths(
        preset_json: &str,
        preset: &crate::templates::TrackPresetFile,
        track: &crate::project::ProjectTrack,
    ) -> Result<String, String> {
        if !preset.plugins.iter().any(|plugin| {
            plugin.plugin_type == crate::effect_chain_nodes::SANDBOX_KIND
        }) {
            return Ok(preset_json.to_owned());
        }
        let mut value: serde_json::Value =
            serde_json::from_str(preset_json).map_err(|error| error.to_string())?;
        let Some(plugins) = value
            .get_mut("plugins")
            .and_then(serde_json::Value::as_array_mut)
        else {
            return Err("track preset json carries no plugins array".to_owned());
        };
        let mut sandbox_ordinal = 0usize;
        for (index, plugin) in preset.plugins.iter().enumerate() {
            if plugin.plugin_type != crate::effect_chain_nodes::SANDBOX_KIND {
                continue;
            }
            let path = track.sandbox_plugin_paths.get(sandbox_ordinal).cloned();
            sandbox_ordinal += 1;
            if let (Some(path), Some(slot)) = (path, plugins.get_mut(index)) {
                slot[Self::SANDBOX_PRESET_PATH_KEY] = serde_json::json!(path);
            }
        }
        serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
    }

    /// Rewrites a just-saved preset file so its sandbox slots carry
    /// their bundle paths (the file counterpart of the strip capture
    /// injection). Presets without sandbox slots are left untouched.
    ///
    /// The rewrite is atomic: the injected JSON goes to a temp sibling
    /// in the same directory, is flushed+synced, and is renamed over
    /// the preset file (see [`Self::atomic_replace_preset_file_text`]).
    /// On ANY failure here — read, injection, temp write/fsync, or
    /// rename — the just-published preset file stays byte-identical
    /// (valid version-1 JSON without the sidecar; its sandbox slots
    /// are then refused by name at apply instead of guessing a
    /// bundle) and the error is returned for the caller to report.
    /// The preset file itself is never deleted or truncated in place:
    /// a crash, power loss, or full disk mid-injection can no longer
    /// corrupt a previously-good preset.
    fn persist_sandbox_plugin_paths_in_preset_file(
        path: &std::path::Path,
        preset: &crate::templates::TrackPresetFile,
        track: &crate::project::ProjectTrack,
    ) -> Result<(), String> {
        if !preset.plugins.iter().any(|plugin| {
            plugin.plugin_type == crate::effect_chain_nodes::SANDBOX_KIND
        }) {
            return Ok(());
        }
        let text =
            std::fs::read_to_string(path).map_err(|error| error.to_string())?;
        let injected = Self::inject_sandbox_plugin_paths(&text, preset, track)?;
        Self::atomic_replace_preset_file_text(path, &injected)
    }

    /// Atomically replaces the contents of the preset file at `path`
    /// with `text`, mirroring `save_track_preset_file` in
    /// `support::templates` exactly: the temp sibling is named
    /// `<path>.tmp-<pid>-<sequence>` in the SAME directory as `path`,
    /// written via create+truncate+write with flush+`sync_all`, then
    /// renamed over `path`. (Local mirror, deliberately not a shared
    /// helper: `templates.rs` owns the preset-file writer and stays
    /// untouched; the only divergence is the sequence counter living
    /// in this function instead of a module static.)
    ///
    /// On any failure the temp sibling is removed and `path` is left
    /// exactly as it was — rename is the only step that touches it,
    /// and it either fully replaces it or leaves it intact.
    fn atomic_replace_preset_file_text(
        path: &std::path::Path,
        text: &str,
    ) -> Result<(), String> {
        // Test fault seam: simulates a temp write/fsync/rename failure
        // in the injection window, which a read-only directory cannot
        // reproduce through the full save (the initial publish needs
        // the same directory writable). Armed only by this module's
        // tests, on their own thread.
        #[cfg(test)]
        if SANDBOX_PRESET_INJECTION_FAULT.with(|fault| fault.get()) {
            return Err(
                "injected sandbox preset atomic-replace failure (test fault seam)"
                    .to_owned(),
            );
        }
        static SANDBOX_PRESET_TEMP_SEQUENCE: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let mut temporary = path.as_os_str().to_os_string();
        temporary.push(format!(
            ".tmp-{}-{}",
            std::process::id(),
            SANDBOX_PRESET_TEMP_SEQUENCE
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let temporary = std::path::PathBuf::from(temporary);
        let written = (|| -> std::io::Result<()> {
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&temporary)?;
            file.write_all(text.as_bytes())?;
            file.write_all(b"\n")?;
            file.flush()?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temporary, path)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        written.map_err(|error| error.to_string())
    }

    /// Reads the per-plugin sandbox paths back out of preset JSON (a
    /// file's raw text or a strip clipboard): one entry per preset
    /// plugin, `Some(path)` only for sandbox slots whose object carries
    /// the sidecar key. Unparseable JSON or a plugin count that does not
    /// match the validated preset yields no paths, so sandbox slots are
    /// refused by name at planning time.
    fn sandbox_plugin_paths_from_preset_json(
        preset_json: &str,
        preset: &crate::templates::TrackPresetFile,
    ) -> Vec<Option<String>> {
        let mut paths = vec![None; preset.plugins.len()];
        let Ok(value) = serde_json::from_str::<serde_json::Value>(preset_json) else {
            return paths;
        };
        let Some(plugins) = value.get("plugins").and_then(serde_json::Value::as_array) else {
            return paths;
        };
        if plugins.len() != preset.plugins.len() {
            return paths;
        }
        for (index, plugin) in preset.plugins.iter().enumerate() {
            if plugin.plugin_type == crate::effect_chain_nodes::SANDBOX_KIND {
                paths[index] = plugins[index]
                    .get(Self::SANDBOX_PRESET_PATH_KEY)
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
            }
        }
        paths
    }

    /// The first preset sandbox slot the interactive insert would refuse
    /// for a reason planning can see, as `(plugin_index, code, path,
    /// admission)`: no recorded path, or the same admission outcome
    /// `add_sandboxed_plugin_impl` refuses on (missing/invalid path,
    /// unsupported extension, quarantined, unadmitted, or a non-builtin
    /// path that is not an existing regular file/bundle directory).
    /// `None` when every sandbox slot can be inserted as recorded.
    /// Checking here, before any transaction opens, is what turns a
    /// would-be mid-apply `add_plugin` failure into a named per-target
    /// skip; a slot that only fails at insert time still aborts the
    /// caller's transaction exactly as a refused built-in step does.
    fn preset_sandbox_refusal(
        preset: &crate::templates::TrackPresetFile,
        sandbox_paths: &[Option<String>],
    ) -> Option<(usize, &'static str, Option<String>, &'static str)> {
        for (index, plugin) in preset.plugins.iter().enumerate() {
            if plugin.plugin_type != crate::effect_chain_nodes::SANDBOX_KIND {
                continue;
            }
            let Some(Some(path)) = sandbox_paths.get(index) else {
                return Some((
                    index,
                    "track_preset_sandbox_plugin_path_missing",
                    None,
                    "missing-path",
                ));
            };
            let admission = Self::plugin_path_admission(path);
            if matches!(
                admission,
                "missing-path"
                    | "invalid-path"
                    | "unsupported-extension"
                    | "quarantined"
                    | "unadmitted-plugin"
            ) {
                return Some((
                    index,
                    "track_preset_sandbox_plugin_not_admitted",
                    Some(path.clone()),
                    admission,
                ));
            }
            if admission == "builtin" {
                continue;
            }
            if crate::plugin_catalog::is_quarantined_path(path) {
                return Some((
                    index,
                    "track_preset_sandbox_plugin_not_admitted",
                    Some(path.clone()),
                    "quarantined",
                ));
            }
            match std::fs::symlink_metadata(path) {
                Err(_) => {
                    return Some((
                        index,
                        "track_preset_sandbox_plugin_not_admitted",
                        Some(path.clone()),
                        "missing-path",
                    ));
                }
                Ok(metadata)
                    if metadata.file_type().is_symlink()
                        || (!metadata.is_file() && !metadata.is_dir()) =>
                {
                    return Some((
                        index,
                        "track_preset_sandbox_plugin_not_admitted",
                        Some(path.clone()),
                        "invalid-path",
                    ));
                }
                Ok(_) => {}
            }
        }
        None
    }

    /// Saves the current chain + strip settings of `track_id` as a named
    /// track preset in the default track-presets directory. An empty
    /// `name` defaults to the track's own name.
    pub fn save_track_preset_json(&self, track_id: u32, name: &str) -> String {
        match crate::templates::ensure_track_presets_dir() {
            Some(dir) => self.save_track_preset_json_in_dir(track_id, name, &dir.to_string_lossy()),
            None => "{\"code\":\"track_preset_dir_unavailable\",\"retryable\":true}".to_owned(),
        }
    }

    /// Directory-explicit twin of [`Self::save_track_preset_json`] (the
    /// test and embedding seam; the file format is identical).
    pub fn save_track_preset_json_in_dir(&self, track_id: u32, name: &str, dir: &str) -> String {
        if track_id == 0 || name.contains('\0') {
            return serde_json::json!({"code":"invalid_track_preset_target","retryable":false})
                .to_string();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let document =
            match self.project_document_snapshot_v2("Track Preset Capture", self.get_tempo()) {
                Ok(document) => document,
                Err(error) => {
                    return serde_json::json!({
                        "code": "track_preset_capture_failed",
                        "retryable": true,
                        "message": error.to_string(),
                    })
                    .to_string();
                }
            };
        let Some(track) = document.tracks.iter().find(|track| track.id == track_id) else {
            return serde_json::json!({
                "code": "track_not_found",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string();
        };
        let preset_name = if name.trim().is_empty() {
            track.name.trim().to_owned()
        } else {
            name.trim().to_owned()
        };
        if !crate::templates::track_preset_name_is_valid(&preset_name) {
            return serde_json::json!({
                "code": "invalid_track_preset_name",
                "retryable": false,
                "name": preset_name,
            })
            .to_string();
        }
        let preset = Self::track_preset_file_for_track(track, preset_name);
        let kind = preset.track_kind.clone();
        let plugin_count = preset.plugins.len();
        let preset_name = preset.name.clone();
        let source_track_name = preset.source_track_name.clone();
        match crate::templates::save_track_preset_file(std::path::Path::new(dir), &preset) {
            Ok(path) => {
                // The saved struct json has no sandbox path field; record
                // the paths in the file now or a later apply could only
                // refuse the slots by name. The injection is atomic
                // (temp sibling + sync + rename), so on failure the
                // just-published preset file is KEPT byte-identical:
                // valid version-1 JSON without the sidecar, still
                // usable for its built-in slots, with sandbox slots
                // refused by name at apply.
                //
                // Response honesty — failure-with-preset-kept: this
                // keeps the `track_preset_save_failed` code and the
                // no-`ok` failure shape this branch returned before,
                // rather than `ok:true` plus a warning field. The UI
                // save path only branches on `ok` (success clears the
                // draft; anything else shows the message), so a
                // success-with-warning would be painted as a plain
                // SAVED and the degraded sandbox slots would go
                // unmentioned. The failure `message` says the file was
                // kept and where, and `preset_kept`/`path` say it
                // machine-readably.
                if let Err(error) =
                    Self::persist_sandbox_plugin_paths_in_preset_file(&path, &preset, track)
                {
                    return serde_json::json!({
                        "code": "track_preset_save_failed",
                        "retryable": false,
                        "message": format!(
                            "the preset file was saved and kept at {} without its sandbox plugin paths ({error}); sandbox slots will be refused by name on apply",
                            path.to_string_lossy()
                        ),
                        "preset_kept": true,
                        "path": path.to_string_lossy(),
                        "name": preset_name,
                        "kind": kind,
                        "plugin_count": plugin_count,
                        "source_track_name": source_track_name,
                    })
                    .to_string();
                }
                serde_json::json!({
                    "ok": true,
                    "operation": "save_track_preset",
                    "track_id": track_id,
                    "name": preset_name,
                    "kind": kind,
                    "path": path.to_string_lossy(),
                    "plugin_count": plugin_count,
                    "source_track_name": source_track_name,
                })
                .to_string()
            }
            Err(error) => serde_json::json!({
                "code": "track_preset_save_failed",
                "retryable": false,
                "message": error.to_string(),
            })
            .to_string(),
        }
    }

    /// Lists the loadable track presets in the default track-presets
    /// directory (`name`, `kind`, `path`, `plugin_count`,
    /// `source_track_name` per entry). A missing directory lists empty.
    pub fn list_track_presets_json(&self) -> String {
        match crate::templates::track_presets_dir() {
            Some(dir) => self.list_track_presets_json_in_dir(&dir.to_string_lossy()),
            None => "{\"ok\":false,\"code\":\"track_preset_dir_unavailable\",\"retryable\":true}"
                .to_owned(),
        }
    }

    /// Directory-explicit twin of [`Self::list_track_presets_json`].
    pub fn list_track_presets_json_in_dir(&self, dir: &str) -> String {
        let presets: Vec<serde_json::Value> =
            crate::templates::list_track_preset_entries(std::path::Path::new(dir))
                .iter()
                .map(|entry| {
                    serde_json::json!({
                        "name": entry.name,
                        "kind": entry.kind,
                        "path": entry.path.to_string_lossy(),
                        "plugin_count": entry.plugin_count,
                        "source_track_name": entry.source_track_name,
                    })
                })
                .collect();
        serde_json::json!({
            "ok": true,
            "operation": "list_track_presets",
            "dir": dir,
            "presets": presets,
        })
        .to_string()
    }

    /// Applies the preset named by `name_or_path` (a preset file path, or
    /// a preset name in the default track-presets directory) to
    /// `track_id`: the target's chain is replaced by the preset's chain
    /// and its strip settings are set from the preset, as ONE native undo
    /// transaction (`Apply Track Preset`). A preset whose kind does not
    /// match the target track's kind is refused by code before anything
    /// is mutated, and so is a transaction that cannot be opened (one
    /// is already active, or the begin silently opened none): that
    /// refusal names that nothing was applied. Sandbox slots insert
    /// through the sandboxed path with
    /// their recorded bundle path; a slot with no admissible recorded
    /// path is likewise refused by code before the transaction opens,
    /// matching the strip paste's per-target planning.
    pub fn apply_track_preset_json(&self, track_id: u32, name_or_path: &str) -> String {
        self.apply_track_preset_in_dir(
            track_id,
            name_or_path,
            crate::templates::track_presets_dir().as_deref(),
        )
    }

    /// Directory-explicit twin of [`Self::apply_track_preset_json`].
    pub fn apply_track_preset_json_in_dir(
        &self,
        track_id: u32,
        name_or_path: &str,
        dir: &str,
    ) -> String {
        self.apply_track_preset_in_dir(track_id, name_or_path, Some(std::path::Path::new(dir)))
    }

    fn apply_track_preset_in_dir(
        &self,
        track_id: u32,
        name_or_path: &str,
        dir: Option<&std::path::Path>,
    ) -> String {
        if track_id == 0 || name_or_path.trim().is_empty() || name_or_path.contains('\0') {
            return serde_json::json!({"code":"invalid_track_preset_target","retryable":false})
                .to_string();
        }
        // Resolve the preset file first: an existing path wins, a bare
        // name resolves inside the presets directory.
        let resolved = if std::path::Path::new(name_or_path.trim()).is_file() {
            Some(std::path::PathBuf::from(name_or_path.trim()))
        } else {
            match dir {
                Some(dir) => crate::templates::resolve_track_preset_path(dir, name_or_path),
                None => None,
            }
        };
        let Some(path) = resolved else {
            return serde_json::json!({
                "code": "track_preset_not_found",
                "retryable": false,
                "name_or_path": name_or_path,
            })
            .to_string();
        };
        let preset = match crate::templates::load_track_preset_file(&path) {
            Ok(preset) => preset,
            Err(error) => {
                return serde_json::json!({
                    "code": "track_preset_invalid",
                    "retryable": false,
                    "path": path.to_string_lossy(),
                    "message": error.to_string(),
                })
                .to_string();
            }
        };
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let document =
            match self.project_document_snapshot_v2("Track Preset Apply", self.get_tempo()) {
                Ok(document) => document,
                Err(error) => {
                    return serde_json::json!({
                        "code": "track_preset_capture_failed",
                        "retryable": true,
                        "message": error.to_string(),
                    })
                    .to_string();
                }
            };
        let Some(target) = document.tracks.iter().find(|track| track.id == track_id) else {
            return serde_json::json!({
                "code": "track_not_found",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string();
        };
        let track_kind = crate::templates::normalize_track_preset_kind(&target.track_type);
        let preset_kind = crate::templates::normalize_track_preset_kind(&preset.track_kind);
        if !preset_kind.eq_ignore_ascii_case(&track_kind) {
            return serde_json::json!({
                "code": "track_preset_kind_mismatch",
                "retryable": false,
                "track_id": track_id,
                "preset_kind": preset_kind,
                "track_kind": track_kind,
            })
            .to_string();
        }
        // Sandbox slots are planned before the transaction opens, with
        // the same named refusal the strip paste reports per target: a
        // preset file written before the path sidecar existed (or naming
        // a bundle this machine cannot admit) must not fail halfway
        // through replacing the chain.
        let raw_preset_json = std::fs::read_to_string(&path).unwrap_or_default();
        let sandbox_paths =
            Self::sandbox_plugin_paths_from_preset_json(&raw_preset_json, &preset);
        if let Some((plugin_index, code, sandbox_path, admission)) =
            Self::preset_sandbox_refusal(&preset, &sandbox_paths)
        {
            return serde_json::json!({
                "code": code,
                "retryable": false,
                "track_id": track_id,
                "name": preset.name,
                "plugin_index": plugin_index,
                "sandbox_plugin_path": sandbox_path,
                "admission": admission,
            })
            .to_string();
        }
        let existing_count = target.plugin_types.len();
        let plugin_count = preset.plugins.len();
        // One native undo transaction around the whole replacement: the
        // native manager groups every recorded op between begin/end into
        // a single `Apply Track Preset` step, and abort rolls the chain
        // back. Core-side mapping remaps from remove_plugin are not part
        // of the native rollback; they follow the slots the remove
        // actually performed. Availability is verified the established
        // way (regions/render-in-place precedent): an already-active
        // transaction belongs to another edit, and
        // `begin_undo_transaction` silently opens nothing on a poisoned
        // authoring lock or after a failed prior-transaction abort, so
        // both refusals land before any mutation, naming that nothing
        // was applied.
        if self
            .engine_opt()
            .is_some_and(|engine| engine.is_undo_transaction_active())
        {
            return serde_json::json!({
                "code": "track_preset_apply_transaction_unavailable",
                "retryable": true,
                "track_id": track_id,
                "name": preset.name,
                "message": "an undo transaction is already active; nothing was applied",
            })
            .to_string();
        }
        self.begin_undo_transaction("Apply Track Preset");
        if !self
            .engine_opt()
            .is_some_and(|engine| engine.is_undo_transaction_active())
        {
            return serde_json::json!({
                "code": "track_preset_apply_transaction_unavailable",
                "retryable": true,
                "track_id": track_id,
                "name": preset.name,
                "message": "the apply undo transaction could not be opened; nothing was applied",
            })
            .to_string();
        }
        let applied =
            self.apply_track_preset_to_track(&preset, &sandbox_paths, track_id, existing_count);
        if !applied {
            let rolled_back = self.abort_undo_transaction();
            let message = if rolled_back {
                "a preset apply step was refused; the apply was rolled back"
            } else {
                "a preset apply step was refused and the apply undo transaction could not be aborted; mutations may be partially applied without undo grouping"
            };
            return serde_json::json!({
                "code": "track_preset_apply_failed",
                "retryable": false,
                "track_id": track_id,
                "name": preset.name,
                "rolled_back": rolled_back,
                "message": message,
            })
            .to_string();
        }
        if !self.end_undo_transaction() {
            let rolled_back = self.abort_undo_transaction();
            let message = if rolled_back {
                "the apply undo transaction could not be committed; the change was rolled back"
            } else {
                "the apply undo transaction could not be committed and could not be aborted; mutations may be partially applied without undo grouping"
            };
            return serde_json::json!({
                "code": "track_preset_apply_failed",
                "retryable": true,
                "track_id": track_id,
                "name": preset.name,
                "rolled_back": rolled_back,
                "message": message,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "apply_track_preset",
            "track_id": track_id,
            "name": preset.name,
            "kind": preset_kind,
            "path": path.to_string_lossy(),
            "plugin_count": plugin_count,
        })
        .to_string()
    }

    /// Replaces one track's chain + strip settings from `preset` WITHOUT
    /// opening an undo transaction: the caller owns the transaction, so
    /// the single-track preset apply and the multi-track strip paste
    /// share this exact mutation sequence (remove the old chain, add
    /// the preset chain with bypasses + parameters, then fader/pan/
    /// mute/solo). Built-in slots go through `add_plugin`; a sandbox
    /// slot (`SANDBOX_KIND`) goes through `add_sandboxed_plugin` with its
    /// recorded bundle path from `sandbox_paths` (parallel to
    /// `preset.plugins`) — `add_plugin` refuses that kind by design,
    /// which is what used to abort a whole paste mid-transaction.
    /// Callers plan admission first (`preset_sandbox_refusal`), so a
    /// missing path here is a planning bug turned safe refusal. Returns
    /// false at the first refused step; the caller aborts its
    /// transaction (and reports honestly when that abort fails).
    fn apply_track_preset_to_track(
        &self,
        preset: &crate::templates::TrackPresetFile,
        sandbox_paths: &[Option<String>],
        track_id: u32,
        existing_count: usize,
    ) -> bool {
        for _ in 0..existing_count {
            if !self.remove_plugin(track_id, 0) {
                return false;
            }
        }
        for (slot, plugin) in preset.plugins.iter().enumerate() {
            let index = slot as u32;
            let added = if plugin.plugin_type == crate::effect_chain_nodes::SANDBOX_KIND {
                match sandbox_paths.get(slot).and_then(|path| path.as_deref()) {
                    Some(path) => self.add_sandboxed_plugin(track_id, path),
                    None => return false,
                }
            } else {
                self.add_plugin(track_id, plugin.plugin_type)
            };
            if !added {
                return false;
            }
            let parameter_ids = self.get_plugin_parameter_ids(track_id, index);
            for (position, value) in plugin.parameters.iter().enumerate() {
                let parameter_id = parameter_ids
                    .get(position)
                    .copied()
                    .unwrap_or(position as u32);
                if !self.set_plugin_parameter(track_id, index, parameter_id, *value) {
                    return false;
                }
            }
            if !self.set_plugin_bypass(track_id, index, plugin.bypassed) {
                return false;
            }
        }
        self.set_track_fader(track_id, preset.volume);
        self.set_track_pan(track_id, preset.pan);
        self.set_mute(track_id, preset.muted);
        self.set_solo(track_id, preset.solo);
        true
    }

    /// Captures `track_id`'s chain + strip settings as an in-memory
    /// preset JSON (the strip-settings clipboard copy): the same
    /// document-snapshot capture `save_track_preset_json` writes to a
    /// file, but returned as `preset_json` for
    /// [`Self::paste_track_strip_preset_json`] instead of persisted. The
    /// preset name is the source track's name when that is a valid
    /// preset name, else a fixed fallback (the clipboard needs a name
    /// that validates; the source name still rides along separately).
    /// The source track id rides inside `preset_json` as the additive
    /// `source_track_id` key so the paste can refuse a paste onto the
    /// source track itself (see [`Self::paste_track_strip_preset_json`]).
    pub fn capture_track_strip_preset_json(&self, track_id: u32) -> String {
        if track_id == 0 {
            return serde_json::json!({"code":"invalid_track_preset_target","retryable":false})
                .to_string();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let document =
            match self.project_document_snapshot_v2("Track Strip Capture", self.get_tempo()) {
                Ok(document) => document,
                Err(error) => {
                    return serde_json::json!({
                        "code": "track_preset_capture_failed",
                        "retryable": true,
                        "message": error.to_string(),
                    })
                    .to_string();
                }
            };
        let Some(track) = document.tracks.iter().find(|track| track.id == track_id) else {
            return serde_json::json!({
                "code": "track_not_found",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string();
        };
        let preset_name = if crate::templates::track_preset_name_is_valid(&track.name) {
            track.name.trim().to_owned()
        } else {
            "Copied Strip".to_owned()
        };
        let preset = Self::track_preset_file_for_track(track, preset_name);
        let kind = preset.track_kind.clone();
        let plugin_count = preset.plugins.len();
        let source_track_name = preset.source_track_name.clone();
        // Sandbox slots keep their bundle path in the clipboard JSON so
        // the paste can re-insert the same plugin; without it the slot
        // would arrive as a bare `SANDBOX_KIND` marker with no bundle.
        // The source track id rides along the same way, so a paste back
        // onto the source track itself can be refused before mutation.
        let preset_json = preset
            .to_json()
            .and_then(|json| Self::inject_sandbox_plugin_paths(&json, &preset, track))
            .and_then(|json| Self::inject_source_track_id(&json, track_id));
        match preset_json {
            Ok(preset_json) => serde_json::json!({
                "ok": true,
                "operation": "capture_track_strip_preset",
                "track_id": track_id,
                "kind": kind,
                "source_track_name": source_track_name,
                "plugin_count": plugin_count,
                "preset_json": preset_json,
            })
            .to_string(),
            Err(error) => serde_json::json!({
                "code": "track_preset_capture_failed",
                "retryable": false,
                "message": error,
            })
            .to_string(),
        }
    }

    /// Pastes a captured strip-settings preset (`preset_json` from
    /// [`Self::capture_track_strip_preset_json`]) onto every track in
    /// `target_track_ids` (deduplicated, order preserved) under ONE
    /// native undo transaction (`Paste Strip Settings`): one undo
    /// restores every pasted track. Kind mismatches and unknown ids are
    /// refused per track BEFORE the transaction opens and reported in
    /// `skipped` (with both kinds for a mismatch); the matching tracks
    /// still paste. A target equal to the clipboard's source track
    /// (the additive `source_track_id` the capture injected) is
    /// likewise skipped by name (`track_strip_paste_to_source_track`)
    /// before any mutation: pasting a track onto itself would remove
    /// and re-add its whole chain — restarting sandbox workers,
    /// losing plugin state beyond the captured parameters, and
    /// reverting tweaks made after the copy — for no change. The
    /// source check runs after the existence check, so a source track
    /// deleted since the copy still reports `track_not_found`. Other
    /// targets in the same call still paste as one transaction. Sandbox slots are planned the same way: a slot with
    /// no recorded bundle path, or one the normal insert admission
    /// would refuse (missing file, quarantined, unadmitted), skips its
    /// targets by name (`plugin_index` + admission) before anything is
    /// mutated, while an admissible sandbox slot pastes through
    /// `add_sandboxed_plugin` like any other slot. A refused mutation
    /// step aborts the whole transaction, so a failed paste changes
    /// nothing. When no target is applicable no transaction is opened
    /// at all. Transaction availability is verified before any mutation
    /// (a pre-existing transaction, or a begin that silently opened
    /// none, refuses with `track_strip_paste_transaction_unavailable`
    /// naming that nothing was applied); when an abort cannot roll a
    /// failed paste back, `rolled_back` is false and the message says
    /// mutations may be partially applied instead of claiming a
    /// rollback.
    pub fn paste_track_strip_preset_json(&self, preset_json: &str, target_track_ids: &[u32]) -> String {
        let preset = match crate::templates::TrackPresetFile::from_json(preset_json) {
            Ok(preset) => preset,
            Err(error) => {
                return serde_json::json!({
                    "code": "track_strip_clipboard_invalid",
                    "retryable": false,
                    "message": error,
                })
                .to_string();
            }
        };
        if target_track_ids.is_empty() {
            return serde_json::json!({
                "code": "track_strip_paste_no_targets",
                "retryable": false,
            })
            .to_string();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let document =
            match self.project_document_snapshot_v2("Track Strip Paste", self.get_tempo()) {
                Ok(document) => document,
                Err(error) => {
                    return serde_json::json!({
                        "code": "track_preset_capture_failed",
                        "retryable": true,
                        "message": error.to_string(),
                    })
                    .to_string();
                }
            };
        let preset_kind = crate::templates::normalize_track_preset_kind(&preset.track_kind);
        // Sandbox admission is a property of the preset, planned once
        // here: every kind-matching target carries the same refusal (or
        // none), so a sandbox slot can no longer surface mid-transaction
        // as an `add_plugin` failure that rolls back targets already
        // pasted. Admissible slots insert via `add_sandboxed_plugin`.
        let sandbox_paths = Self::sandbox_plugin_paths_from_preset_json(preset_json, &preset);
        let sandbox_refusal = Self::preset_sandbox_refusal(&preset, &sandbox_paths);
        // The clipboard's source track, when the capture recorded one:
        // pasting onto it is refused in the planning loop below, before
        // any transaction opens.
        let source_track_id = Self::source_track_id_from_preset_json(preset_json);
        let mut planned: Vec<(u32, String, usize)> = Vec::new();
        let mut skipped: Vec<serde_json::Value> = Vec::new();
        let mut seen: Vec<u32> = Vec::new();
        for &target_id in target_track_ids {
            if seen.contains(&target_id) {
                continue;
            }
            seen.push(target_id);
            if target_id == 0 {
                skipped.push(serde_json::json!({
                    "track_id": target_id,
                    "track_name": "",
                    "code": "invalid_track_id",
                }));
                continue;
            }
            let Some(target) = document.tracks.iter().find(|track| track.id == target_id) else {
                skipped.push(serde_json::json!({
                    "track_id": target_id,
                    "track_name": "",
                    "code": "track_not_found",
                }));
                continue;
            };
            // Paste-to-self is a chain rebuild, not a no-op: refuse it
            // here, before the transaction, leaving the source chain
            // (and any post-copy tweaks) exactly as it is. Runs after
            // the existence check above so a source deleted since the
            // copy reports `track_not_found` instead.
            if source_track_id == Some(target_id) {
                skipped.push(serde_json::json!({
                    "track_id": target_id,
                    "track_name": target.name,
                    "code": "track_strip_paste_to_source_track",
                    "source_track_id": target_id,
                }));
                continue;
            }
            let track_kind = crate::templates::normalize_track_preset_kind(&target.track_type);
            if !preset_kind.eq_ignore_ascii_case(&track_kind) {
                skipped.push(serde_json::json!({
                    "track_id": target_id,
                    "track_name": target.name,
                    "code": "track_preset_kind_mismatch",
                    "preset_kind": preset_kind,
                    "track_kind": track_kind,
                }));
                continue;
            }
            if let Some((plugin_index, code, sandbox_path, admission)) = &sandbox_refusal {
                skipped.push(serde_json::json!({
                    "track_id": target_id,
                    "track_name": target.name,
                    "code": code,
                    "plugin_index": plugin_index,
                    "sandbox_plugin_path": sandbox_path,
                    "admission": admission,
                }));
                continue;
            }
            planned.push((target_id, target.name.clone(), target.plugin_types.len()));
        }
        if planned.is_empty() {
            return serde_json::json!({
                "ok": false,
                "code": "track_strip_paste_no_applicable_tracks",
                "retryable": false,
                "source_track_name": preset.source_track_name,
                "kind": preset_kind,
                "applied": [],
                "skipped": skipped,
            })
            .to_string();
        }
        // One transaction around every target: the native manager groups
        // every recorded op between begin/end into a single
        // `Paste Strip Settings` step. The per-track apply helper opens
        // no transaction of its own (a nested begin would roll this one
        // back), so the whole paste is exactly one undo step.
        // Availability is verified the established way (regions/
        // render-in-place precedent): an already-active transaction
        // belongs to another edit, and `begin_undo_transaction`
        // silently opens nothing on a poisoned authoring lock or after
        // a failed prior-transaction abort, so both refusals land
        // before any mutation, naming that nothing was applied.
        if self
            .engine_opt()
            .is_some_and(|engine| engine.is_undo_transaction_active())
        {
            return serde_json::json!({
                "ok": false,
                "code": "track_strip_paste_transaction_unavailable",
                "retryable": true,
                "source_track_name": preset.source_track_name,
                "kind": preset_kind,
                "applied": [],
                "skipped": skipped,
                "message": "an undo transaction is already active; nothing was applied",
            })
            .to_string();
        }
        self.begin_undo_transaction("Paste Strip Settings");
        if !self
            .engine_opt()
            .is_some_and(|engine| engine.is_undo_transaction_active())
        {
            return serde_json::json!({
                "ok": false,
                "code": "track_strip_paste_transaction_unavailable",
                "retryable": true,
                "source_track_name": preset.source_track_name,
                "kind": preset_kind,
                "applied": [],
                "skipped": skipped,
                "message": "the paste undo transaction could not be opened; nothing was applied",
            })
            .to_string();
        }
        let mut failed_track_id = 0u32;
        for (target_id, _, existing_count) in &planned {
            if !self.apply_track_preset_to_track(&preset, &sandbox_paths, *target_id, *existing_count)
            {
                failed_track_id = *target_id;
                break;
            }
        }
        if failed_track_id != 0 {
            let rolled_back = self.abort_undo_transaction();
            let message = if rolled_back {
                "a paste step was refused; the whole paste was rolled back"
            } else {
                "a paste step was refused and the paste undo transaction could not be aborted; mutations may be partially applied without undo grouping"
            };
            return serde_json::json!({
                "ok": false,
                "code": "track_strip_paste_failed",
                "retryable": false,
                "failed_track_id": failed_track_id,
                "source_track_name": preset.source_track_name,
                "kind": preset_kind,
                "applied": [],
                "skipped": skipped,
                "rolled_back": rolled_back,
                "message": message,
            })
            .to_string();
        }
        if !self.end_undo_transaction() {
            let rolled_back = self.abort_undo_transaction();
            let message = if rolled_back {
                "the paste undo transaction could not be committed; the change was rolled back"
            } else {
                "the paste undo transaction could not be committed and could not be aborted; mutations may be partially applied without undo grouping"
            };
            return serde_json::json!({
                "ok": false,
                "code": "track_strip_paste_failed",
                "retryable": true,
                "failed_track_id": planned.first().map(|(track_id, _, _)| *track_id).unwrap_or(0),
                "source_track_name": preset.source_track_name,
                "kind": preset_kind,
                "applied": [],
                "skipped": skipped,
                "rolled_back": rolled_back,
                "message": message,
            })
            .to_string();
        }
        let applied: Vec<serde_json::Value> = planned
            .iter()
            .map(|(track_id, track_name, _)| {
                serde_json::json!({"track_id": track_id, "track_name": track_name})
            })
            .collect();
        serde_json::json!({
            "ok": true,
            "operation": "paste_track_strip_preset",
            "source_track_name": preset.source_track_name,
            "kind": preset_kind,
            "plugin_count": preset.plugins.len(),
            "applied": applied,
            "skipped": skipped,
        })
        .to_string()
    }
}

/// Test fault seam for the sandbox sidecar injection in
/// `save_track_preset_json_in_dir`: when armed on the calling thread,
/// `atomic_replace_preset_file_text` fails as if its temp
/// write/fsync/rename had failed, so a test can drive the full save
/// through the injection-failure branch (which a read-only directory
/// cannot reach — the initial atomic publish needs the directory
/// writable). Thread-local so parallel tests never arm each other;
/// production builds do not carry it.
#[cfg(test)]
thread_local! {
    static SANDBOX_PRESET_INJECTION_FAULT: std::cell::Cell<bool> = const {
        std::cell::Cell::new(false)
    };
}

#[cfg(test)]
mod track_preset_tests {
    use super::*;

    fn preset_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-track-preset-core-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("preset fixture dir");
        dir
    }

    fn document_track(core: &crate::HirariCore, track_id: u32) -> crate::project::ProjectTrack {
        let document = core
            .project_document_snapshot_v2("Track Preset Test", core.get_tempo())
            .expect("document snapshot must succeed");
        document
            .tracks
            .into_iter()
            .find(|track| track.id == track_id)
            .expect("track must be in the document snapshot")
    }

    fn parse(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json} must parse: {error}"))
    }

    /// Seeds a source track (compressor with two non-default parameters,
    /// a bypassed reverb, non-default strip) in `core` and saves it as
    /// preset `VocalChain` into `dir`. Returns the source track id.
    fn seed_and_save(core: &crate::HirariCore, dir: &std::path::Path) -> u32 {
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.set_track_name(source, "Source Vox"));
        assert!(core.add_plugin(source, 1), "compressor must add");
        assert!(core.add_plugin(source, 7), "reverb must add");
        assert!(core.set_plugin_parameter(source, 0, 0, 0.25));
        assert!(core.set_plugin_parameter(source, 0, 1, 0.6));
        assert!(core.set_plugin_bypass(source, 1, true));
        core.set_track_fader(source, 0.42);
        core.set_track_pan(source, -0.3);
        core.set_mute(source, true);

        let saved = parse(&core.save_track_preset_json_in_dir(
            source,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(saved["ok"], true, "save must succeed: {saved}");
        assert_eq!(saved["name"], "VocalChain");
        assert_eq!(saved["kind"], "Audio");
        assert_eq!(saved["plugin_count"], 2);
        assert!(
            dir.join("VocalChain.trackpreset").is_file(),
            "the preset file must be written"
        );
        source
    }

    #[test]
    fn save_apply_roundtrip_replaces_chain_and_strip_as_one_undo_step() {
        let dir = preset_temp_dir("roundtrip");
        let source_core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&source_core, &dir);

        // A fresh core proves the preset file itself carries the chain:
        // nothing is shared with the capturing core.
        let core = crate::HirariCore::new_offline().expect("offline core");
        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.set_track_name(target, "Target Vox"));
        // Pre-existing chain the apply must replace, not append to.
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");

        let depth_before = core.undo_depth();
        let applied = parse(&core.apply_track_preset_json_in_dir(
            target,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(applied["ok"], true, "apply must succeed: {applied}");
        assert_eq!(applied["name"], "VocalChain");
        assert_eq!(applied["plugin_count"], 2);

        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![1, 7],
            "the preset chain must replace the old chain: {:?}",
            after.plugin_types
        );
        assert_eq!(after.plugin_bypasses, vec![false, true]);
        let parameters = after
            .plugin_parameter_values
            .first()
            .expect("compressor parameters must persist");
        assert!(
            parameters
                .first()
                .is_some_and(|value| (value - 0.25).abs() < 1e-4),
            "parameter 0 must round-trip: {parameters:?}"
        );
        assert!(
            parameters
                .get(1)
                .is_some_and(|value| (value - 0.6).abs() < 1e-4),
            "parameter 1 must round-trip: {parameters:?}"
        );
        assert!(
            (after.volume - 0.42).abs() < 1e-4,
            "fader must apply: {}",
            after.volume
        );
        assert!(
            (after.pan + 0.3).abs() < 1e-4,
            "pan must apply: {}",
            after.pan
        );
        assert!(after.muted, "mute is part of the captured strip settings");

        // Exactly one undo step covers the whole replacement, and one
        // undo restores the pre-apply chain.
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "apply must record exactly one undo step"
        );
        core.undo();
        let undone = document_track(&core, target);
        assert_eq!(
            undone.plugin_types,
            vec![2],
            "one undo must restore the pre-apply chain: {:?}",
            undone.plugin_types
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_refuses_kind_mismatch_missing_and_corrupt_presets_by_code() {
        let dir = preset_temp_dir("refusals");
        let source_core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&source_core, &dir);

        let core = crate::HirariCore::new_offline().expect("offline core");
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);

        let mismatch = parse(&core.apply_track_preset_json_in_dir(
            instrument,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(mismatch["code"], "track_preset_kind_mismatch", "{mismatch}");
        assert_eq!(mismatch["preset_kind"], "Audio");
        assert_eq!(mismatch["track_kind"], "Instrument");
        assert!(
            document_track(&core, instrument).plugin_types.is_empty(),
            "a refused apply must not touch the target chain"
        );

        let missing = parse(&core.apply_track_preset_json_in_dir(
            instrument,
            "NoSuchPreset",
            &dir.to_string_lossy(),
        ));
        assert_eq!(missing["code"], "track_preset_not_found", "{missing}");

        let corrupt = dir.join("Corrupt.trackpreset");
        std::fs::write(&corrupt, b"not a preset").unwrap();
        let invalid = parse(&core.apply_track_preset_json_in_dir(
            instrument,
            corrupt.to_str().unwrap(),
            &dir.to_string_lossy(),
        ));
        assert_eq!(invalid["code"], "track_preset_invalid", "{invalid}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_refuses_unknown_tracks_and_bad_names_and_empty_name_defaults() {
        let dir = preset_temp_dir("save-refusals");
        let core = crate::HirariCore::new_offline().expect("offline core");

        let unknown =
            parse(&core.save_track_preset_json_in_dir(999_999, "X", &dir.to_string_lossy()));
        assert_eq!(unknown["code"], "track_not_found", "{unknown}");

        let zero = parse(&core.save_track_preset_json_in_dir(0, "X", &dir.to_string_lossy()));
        assert_eq!(zero["code"], "invalid_track_preset_target", "{zero}");

        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Defaults"));
        let traversal =
            parse(&core.save_track_preset_json_in_dir(track, "../escape", &dir.to_string_lossy()));
        assert_eq!(
            traversal["code"], "invalid_track_preset_name",
            "{traversal}"
        );

        // Empty name defaults to the track name.
        let defaulted =
            parse(&core.save_track_preset_json_in_dir(track, "", &dir.to_string_lossy()));
        assert_eq!(defaulted["ok"], true, "{defaulted}");
        assert_eq!(defaulted["name"], "Defaults");
        assert!(dir.join("Defaults.trackpreset").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_parses_saved_presets_and_empty_dirs() {
        let dir = preset_temp_dir("list");
        let core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&core, &dir);

        let listed = parse(&core.list_track_presets_json_in_dir(&dir.to_string_lossy()));
        assert_eq!(listed["ok"], true, "{listed}");
        let presets = listed["presets"].as_array().expect("presets array");
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0]["name"], "VocalChain");
        assert_eq!(presets[0]["kind"], "Audio");
        assert_eq!(presets[0]["plugin_count"], 2);
        assert_eq!(presets[0]["source_track_name"], "Source Vox");
        assert!(presets[0]["path"]
            .as_str()
            .is_some_and(|path| path.ends_with("VocalChain.trackpreset")));

        let empty =
            parse(&core.list_track_presets_json_in_dir(&dir.join("missing").to_string_lossy()));
        assert_eq!(empty["ok"], true, "{empty}");
        assert_eq!(empty["presets"].as_array().expect("presets array").len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Seeds a source audio track with a two-plugin chain and a
    /// non-default strip, captures it in memory (no file), and returns
    /// `(source_id, preset_json)`.
    fn seed_and_capture_strip(core: &crate::HirariCore) -> (u32, String) {
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.set_track_name(source, "Source Vox"));
        assert!(core.add_plugin(source, 1), "compressor must add");
        assert!(core.add_plugin(source, 7), "reverb must add");
        assert!(core.set_plugin_parameter(source, 0, 0, 0.25));
        assert!(core.set_plugin_bypass(source, 1, true));
        core.set_track_fader(source, 0.42);
        core.set_track_pan(source, -0.3);
        core.set_mute(source, true);

        let captured = parse(&core.capture_track_strip_preset_json(source));
        assert_eq!(captured["ok"], true, "capture must succeed: {captured}");
        assert_eq!(captured["kind"], "Audio");
        assert_eq!(captured["source_track_name"], "Source Vox");
        assert_eq!(captured["plugin_count"], 2);
        let preset_json = captured["preset_json"]
            .as_str()
            .expect("capture must carry the preset json")
            .to_owned();
        (source, preset_json)
    }

    #[test]
    fn strip_paste_applies_to_two_tracks_refuses_mismatch_as_one_undo() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (_source, preset_json) = seed_and_capture_strip(&core);

        let target_a = core.add_audio_track();
        assert_ne!(target_a, 0);
        assert!(core.set_track_name(target_a, "Target A"));
        assert!(core.add_plugin(target_a, 2), "gate must add as the old chain");
        let target_b = core.add_audio_track();
        assert_ne!(target_b, 0);
        assert!(core.set_track_name(target_b, "Target B"));
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Keys Inst"));

        let depth_before = core.undo_depth();
        let pasted = parse(&core.paste_track_strip_preset_json(
            &preset_json,
            &[target_a, target_b, instrument],
        ));
        assert_eq!(pasted["ok"], true, "paste must succeed: {pasted}");
        let applied = pasted["applied"].as_array().expect("applied array");
        assert_eq!(applied.len(), 2, "both audio targets paste: {pasted}");
        assert_eq!(applied[0]["track_name"], "Target A");
        assert_eq!(applied[1]["track_name"], "Target B");
        let skipped = pasted["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "the instrument is refused: {pasted}");
        assert_eq!(skipped[0]["track_id"], instrument);
        assert_eq!(skipped[0]["track_name"], "Keys Inst");
        assert_eq!(skipped[0]["code"], "track_preset_kind_mismatch");
        assert_eq!(skipped[0]["preset_kind"], "Audio");
        assert_eq!(skipped[0]["track_kind"], "Instrument");

        for target in [target_a, target_b] {
            let after = document_track(&core, target);
            assert_eq!(after.plugin_types, vec![1, 7], "chain must come from the source");
            assert_eq!(after.plugin_bypasses, vec![false, true]);
            assert!(
                (after.volume - 0.42).abs() < 1e-4,
                "fader must paste: {}",
                after.volume
            );
            assert!((after.pan + 0.3).abs() < 1e-4, "pan must paste: {}", after.pan);
            assert!(after.muted, "mute is part of the copied strip");
        }
        assert!(
            document_track(&core, instrument).plugin_types.is_empty(),
            "the refused instrument must stay untouched"
        );

        // Exactly one undo step covers the whole multi-track paste, and
        // one undo restores every pasted track.
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "paste must record exactly one undo step"
        );
        core.undo();
        assert_eq!(
            document_track(&core, target_a).plugin_types,
            vec![2],
            "one undo must restore target A's pre-paste chain"
        );
        assert!(
            document_track(&core, target_b).plugin_types.is_empty(),
            "one undo must restore target B's pre-paste chain"
        );
        assert!(
            (document_track(&core, target_a).volume - 0.42).abs() > 1e-4,
            "one undo must restore target A's pre-paste fader"
        );
    }

    #[test]
    fn strip_capture_and_paste_refuse_empty_invalid_and_mismatch_only() {
        let core = crate::HirariCore::new_offline().expect("offline core");

        let zero = parse(&core.capture_track_strip_preset_json(0));
        assert_eq!(zero["code"], "invalid_track_preset_target", "{zero}");
        let unknown = parse(&core.capture_track_strip_preset_json(999_999));
        assert_eq!(unknown["code"], "track_not_found", "{unknown}");

        let (_source, preset_json) = seed_and_capture_strip(&core);
        let no_targets = parse(&core.paste_track_strip_preset_json(&preset_json, &[]));
        assert_eq!(no_targets["code"], "track_strip_paste_no_targets", "{no_targets}");

        let invalid = parse(&core.paste_track_strip_preset_json("not a preset", &[1]));
        assert_eq!(invalid["code"], "track_strip_clipboard_invalid", "{invalid}");

        // Mismatch-only paste: nothing applicable, no undo entry, and the
        // refusal still names the track and both kinds.
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Only Keys"));
        let depth_before = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[instrument]));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(refused["code"], "track_strip_paste_no_applicable_tracks", "{refused}");
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0]["track_name"], "Only Keys");
        assert_eq!(skipped[0]["code"], "track_preset_kind_mismatch");
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a fully refused paste must record no undo entry"
        );
        assert!(
            document_track(&core, instrument).plugin_types.is_empty(),
            "the refused paste must leave the instrument untouched"
        );
    }

    /// Paste-to-self must refuse BEFORE any mutation: the clipboard
    /// carries the source track id, so pasting onto the source track
    /// itself is skipped by name instead of removing and re-adding the
    /// whole chain (which would restart sandbox workers, drop plugin
    /// state beyond the captured parameters, and revert tweaks made
    /// after the copy) and minting an undo entry for a no-change paste.
    #[test]
    fn strip_paste_to_source_track_refuses_before_mutation_preserving_live_tweaks() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, preset_json) = seed_and_capture_strip(&core);

        // The capture records the source track id inside the preset
        // JSON itself, so the core paste (not just the UI clipboard)
        // knows which track is the source.
        let preset_value: serde_json::Value =
            serde_json::from_str(&preset_json).expect("preset json must parse");
        assert_eq!(
            preset_value["source_track_id"], source,
            "the clipboard preset must carry its source track id: {preset_value}"
        );

        // Live tweaks made AFTER the copy: a self-paste rebuild would
        // revert every one of these to the captured values.
        assert!(core.set_plugin_parameter(source, 0, 0, 0.9));
        assert!(core.set_plugin_bypass(source, 1, false));
        core.set_track_fader(source, 0.11);
        core.set_mute(source, false);

        let other = core.add_audio_track();
        assert_ne!(other, 0);
        assert!(core.set_track_name(other, "Other Vox"));

        let depth_before = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[source]));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(
            refused["code"], "track_strip_paste_no_applicable_tracks",
            "{refused}"
        );
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{refused}");
        assert_eq!(skipped[0]["track_id"], source);
        assert_eq!(skipped[0]["track_name"], "Source Vox");
        assert_eq!(skipped[0]["code"], "track_strip_paste_to_source_track");
        assert_eq!(skipped[0]["source_track_id"], source);
        assert_eq!(
            refused["applied"].as_array().expect("applied array").len(),
            0,
            "{refused}"
        );
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a refused self-paste must record no undo entry"
        );

        // The chain is untouched: post-copy tweaks survive verbatim
        // (a remove + re-add rebuild would have restored the captured
        // 0.25 / bypassed / 0.42 / muted chain).
        let after = document_track(&core, source);
        assert_eq!(after.plugin_types, vec![1, 7]);
        assert_eq!(
            after.plugin_bypasses,
            vec![false, false],
            "the post-copy unbypass must survive the refused self-paste"
        );
        let parameter = after
            .plugin_parameter_values
            .first()
            .and_then(|values| values.first())
            .copied();
        assert!(
            parameter.is_some_and(|value| (value - 0.9).abs() < 1e-4),
            "the post-copy parameter tweak must survive: {parameter:?}"
        );
        assert!(
            (after.volume - 0.11).abs() < 1e-4,
            "the post-copy fader tweak must survive: {}",
            after.volume
        );
        assert!(
            !after.muted,
            "the post-copy unmute must survive the refused self-paste"
        );

        // Mixed targets: the source is still skipped by name while the
        // other track pastes the captured values as one undo step.
        let pasted = parse(&core.paste_track_strip_preset_json(
            &preset_json,
            &[source, other],
        ));
        assert_eq!(pasted["ok"], true, "paste to the other track: {pasted}");
        let applied = pasted["applied"].as_array().expect("applied array");
        assert_eq!(applied.len(), 1, "{pasted}");
        assert_eq!(applied[0]["track_id"], other);
        let skipped = pasted["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{pasted}");
        assert_eq!(skipped[0]["track_id"], source);
        assert_eq!(skipped[0]["code"], "track_strip_paste_to_source_track");
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "the mixed paste is still exactly one undo step"
        );
        let other_after = document_track(&core, other);
        assert_eq!(other_after.plugin_types, vec![1, 7]);
        assert_eq!(other_after.plugin_bypasses, vec![false, true]);
        assert!(
            (other_after.volume - 0.42).abs() < 1e-4,
            "the other track receives the captured (pre-tweak) fader: {}",
            other_after.volume
        );
        assert!(other_after.muted, "the other track receives the captured mute");
        let source_after = document_track(&core, source);
        assert!(
            (source_after.volume - 0.11).abs() < 1e-4,
            "the source stays tweaked after the mixed paste: {}",
            source_after.volume
        );

        // Source deleted since the copy: the target slot no longer
        // exists, so the existing not-found refusal covers it (the
        // source check runs after the existence check).
        assert!(core.remove_track(source), "source track must delete");
        let depth_after_delete = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[source]));
        assert_eq!(refused["ok"], false, "{refused}");
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{refused}");
        assert_eq!(skipped[0]["track_id"], source);
        assert_eq!(
            skipped[0]["code"], "track_not_found",
            "a deleted source must report not-found, not the source refusal: {refused}"
        );
        assert_eq!(
            core.undo_depth(),
            depth_after_delete,
            "the not-found refusal must record no undo entry"
        );
    }

    /// The same refusal protects a sandbox chain: a self-paste would
    /// remove and re-insert the sandbox slot (restarting its worker),
    /// so post-copy tweaks to the slot and strip must survive and the
    /// recorded bundle path must stay put.
    #[test]
    fn strip_paste_to_source_track_leaves_sandbox_chain_untouched() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, preset_json) = seed_and_capture_sandbox_strip(&core);

        assert!(core.set_plugin_bypass(source, 1, false));
        core.set_track_fader(source, 0.13);

        let depth_before = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[source]));
        assert_eq!(refused["ok"], false, "{refused}");
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{refused}");
        assert_eq!(skipped[0]["code"], "track_strip_paste_to_source_track");
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a refused sandbox self-paste must record no undo entry"
        );
        let after = document_track(&core, source);
        assert_eq!(
            after.plugin_types,
            vec![1, crate::effect_chain_nodes::SANDBOX_KIND],
            "the sandbox chain must not be rebuilt: {:?}",
            after.plugin_types
        );
        assert_eq!(
            after.sandbox_plugin_paths,
            vec!["builtin://passthrough".to_owned()]
        );
        assert_eq!(
            after.plugin_bypasses,
            vec![false, false],
            "the post-copy unbypass of the sandbox slot must survive"
        );
        assert!(
            (after.volume - 0.13).abs() < 1e-4,
            "the post-copy fader tweak must survive: {}",
            after.volume
        );
    }

    /// Seeds a source audio track with a built-in plus a sandbox
    /// passthrough slot (bypassed) and captures it in memory. The
    /// passthrough URI is the sandbox insert CI can exercise without a
    /// third-party bundle; its recorded path must ride the capture.
    fn seed_and_capture_sandbox_strip(core: &crate::HirariCore) -> (u32, String) {
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.set_track_name(source, "Sandbox Source"));
        assert!(core.add_plugin(source, 1), "compressor must add");
        assert!(
            core.add_sandboxed_plugin(source, "builtin://passthrough"),
            "sandbox passthrough must add"
        );
        assert!(core.set_plugin_bypass(source, 1, true));
        core.set_track_fader(source, 0.42);
        core.set_mute(source, true);

        let captured = parse(&core.capture_track_strip_preset_json(source));
        assert_eq!(captured["ok"], true, "capture must succeed: {captured}");
        assert_eq!(captured["plugin_count"], 2);
        let preset_json = captured["preset_json"]
            .as_str()
            .expect("capture must carry the preset json")
            .to_owned();
        let preset_value: serde_json::Value =
            serde_json::from_str(&preset_json).expect("preset json must parse");
        assert_eq!(
            preset_value["plugins"][1]["plugin_type"],
            crate::effect_chain_nodes::SANDBOX_KIND,
            "the sandbox slot must record as SANDBOX_KIND: {preset_value}"
        );
        assert_eq!(
            preset_value["plugins"][1]["sandbox_plugin_path"],
            "builtin://passthrough",
            "the sandbox bundle path must ride the capture: {preset_value}"
        );
        (source, preset_json)
    }

    #[test]
    fn strip_paste_with_sandbox_slot_applies_to_two_tracks_as_one_undo() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (_source, preset_json) = seed_and_capture_sandbox_strip(&core);

        let target_a = core.add_audio_track();
        assert_ne!(target_a, 0);
        assert!(core.set_track_name(target_a, "Target A"));
        assert!(core.add_plugin(target_a, 2), "gate must add as the old chain");
        let target_b = core.add_audio_track();
        assert_ne!(target_b, 0);
        assert!(core.set_track_name(target_b, "Target B"));
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Keys Inst"));

        let depth_before = core.undo_depth();
        let pasted = parse(&core.paste_track_strip_preset_json(
            &preset_json,
            &[target_a, target_b, instrument],
        ));
        assert_eq!(pasted["ok"], true, "paste must succeed: {pasted}");
        assert_eq!(pasted["plugin_count"], 2);
        let applied = pasted["applied"].as_array().expect("applied array");
        assert_eq!(applied.len(), 2, "both audio targets paste: {pasted}");
        let skipped = pasted["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "only the instrument is refused: {pasted}");
        assert_eq!(skipped[0]["track_id"], instrument);
        assert_eq!(skipped[0]["code"], "track_preset_kind_mismatch");

        for target in [target_a, target_b] {
            let after = document_track(&core, target);
            assert_eq!(
                after.plugin_types,
                vec![1, crate::effect_chain_nodes::SANDBOX_KIND],
                "the sandbox slot must paste through the sandbox insert: {:?}",
                after.plugin_types
            );
            assert_eq!(
                after.sandbox_plugin_paths,
                vec!["builtin://passthrough".to_owned()],
                "the pasted sandbox slot must carry its bundle path"
            );
            assert_eq!(after.plugin_bypasses, vec![false, true]);
            assert!(
                (after.volume - 0.42).abs() < 1e-4,
                "fader must paste: {}",
                after.volume
            );
            assert!(after.muted, "mute is part of the copied strip");
        }
        assert!(
            document_track(&core, instrument)
                .sandbox_plugin_paths
                .is_empty(),
            "the refused instrument must stay untouched"
        );

        // Exactly one undo step covers the whole multi-track paste,
        // sandbox slots included, and one undo restores every target.
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "paste must record exactly one undo step"
        );
        core.undo();
        assert_eq!(
            document_track(&core, target_a).plugin_types,
            vec![2],
            "one undo must restore target A's pre-paste chain"
        );
        assert!(
            document_track(&core, target_a)
                .sandbox_plugin_paths
                .is_empty(),
            "one undo must remove target A's pasted sandbox slot"
        );
        assert!(
            document_track(&core, target_b).plugin_types.is_empty(),
            "one undo must restore target B's pre-paste chain"
        );
        assert!(
            document_track(&core, target_b)
                .sandbox_plugin_paths
                .is_empty(),
            "one undo must remove target B's pasted sandbox slot"
        );
    }

    #[test]
    fn sandbox_preset_single_apply_matches_paste_as_one_undo() {
        let dir = preset_temp_dir("sandbox-single");
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, _preset_json) = seed_and_capture_sandbox_strip(&core);

        let saved = parse(&core.save_track_preset_json_in_dir(
            source,
            "SandboxChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(saved["ok"], true, "save must succeed: {saved}");
        let file_text = std::fs::read_to_string(dir.join("SandboxChain.trackpreset"))
            .expect("the preset file must be readable");
        assert!(
            file_text.contains("\"sandbox_plugin_path\": \"builtin://passthrough\""),
            "the preset file must record the sandbox path: {file_text}"
        );

        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");
        let depth_before = core.undo_depth();
        let applied = parse(&core.apply_track_preset_json_in_dir(
            target,
            "SandboxChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(applied["ok"], true, "single apply must succeed: {applied}");
        assert_eq!(applied["plugin_count"], 2);

        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![1, crate::effect_chain_nodes::SANDBOX_KIND],
            "single apply must insert the sandbox slot like the paste: {:?}",
            after.plugin_types
        );
        assert_eq!(
            after.sandbox_plugin_paths,
            vec!["builtin://passthrough".to_owned()]
        );
        assert_eq!(after.plugin_bypasses, vec![false, true]);
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "single apply must record exactly one undo step"
        );
        core.undo();
        let undone = document_track(&core, target);
        assert_eq!(undone.plugin_types, vec![2], "one undo restores the old chain");
        assert!(
            undone.sandbox_plugin_paths.is_empty(),
            "one undo must remove the applied sandbox slot"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Injection failure must leave the just-published preset
    /// byte-identical: the atomic temp+sync+rename either replaces
    /// the file wholesale or leaves it untouched, and only the temp
    /// sibling is cleaned up. The kept file still loads sandboxless
    /// (its sandbox slot is then a named skip at apply, covered by
    /// the caller-level test below).
    #[test]
    fn sandbox_injection_failure_keeps_published_preset_byte_identical_and_loadable() {
        let dir = preset_temp_dir("sandbox-injection-kept");
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, _preset_json) = seed_and_capture_sandbox_strip(&core);
        let track = document_track(&core, source);
        assert_eq!(
            track.sandbox_plugin_paths,
            vec!["builtin://passthrough".to_owned()]
        );

        let preset =
            crate::HirariCore::track_preset_file_for_track(&track, "KeptChain".to_owned());
        let path = crate::templates::save_track_preset_file(&dir, &preset)
            .expect("preset must publish");
        let published = std::fs::read(&path).expect("published preset must be readable");
        assert!(
            !String::from_utf8_lossy(&published).contains("sandbox_plugin_path"),
            "the published struct json carries no sidecar yet"
        );

        SANDBOX_PRESET_INJECTION_FAULT.with(|fault| fault.set(true));
        let injected = crate::HirariCore::persist_sandbox_plugin_paths_in_preset_file(
            &path, &preset, &track,
        );
        SANDBOX_PRESET_INJECTION_FAULT.with(|fault| fault.set(false));
        assert!(
            injected.is_err(),
            "the armed fault must fail the injection: {injected:?}"
        );

        assert_eq!(
            std::fs::read(&path).expect("kept preset must be readable"),
            published,
            "a failed injection must leave the published preset byte-identical"
        );
        let names: Vec<String> = std::fs::read_dir(&dir)
            .expect("preset dir must list")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            vec!["KeptChain.trackpreset".to_owned()],
            "no temp sibling may remain: {names:?}"
        );

        let loaded = crate::templates::load_track_preset_file(&path)
            .expect("kept preset must still load");
        assert_eq!(
            loaded.plugins[1].plugin_type,
            crate::effect_chain_nodes::SANDBOX_KIND
        );

        // Disarmed, the same injection succeeds (the rename path).
        crate::HirariCore::persist_sandbox_plugin_paths_in_preset_file(&path, &preset, &track)
            .expect("injection must succeed once disarmed");
        let injected_text = std::fs::read_to_string(&path).expect("preset must be readable");
        assert!(
            injected_text.contains("\"sandbox_plugin_path\": \"builtin://passthrough\""),
            "the injected preset must record the sandbox path: {injected_text}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Caller contract for an injection failure during save:
    /// failure-with-preset-kept. The response is NOT `ok:true` (the
    /// UI branches only on `ok`, so a success-with-warning would
    /// paint as a plain SAVED and hide the degraded slots), it
    /// reports the same `track_preset_save_failed` code as before,
    /// and it says machine-readably (`preset_kept`) that the
    /// published sandboxless preset file remains on disk, loadable
    /// for its built-in slots and refused by name for its sandbox
    /// slot at apply. A later save with the fault disarmed succeeds
    /// cleanly and records the sidecar.
    #[test]
    fn sandbox_save_injection_failure_reports_failure_but_keeps_sandboxless_preset() {
        let dir = preset_temp_dir("sandbox-save-injection-kept");
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (source, _preset_json) = seed_and_capture_sandbox_strip(&core);

        SANDBOX_PRESET_INJECTION_FAULT.with(|fault| fault.set(true));
        let saved = parse(&core.save_track_preset_json_in_dir(
            source,
            "KeptChain",
            &dir.to_string_lossy(),
        ));
        SANDBOX_PRESET_INJECTION_FAULT.with(|fault| fault.set(false));

        assert_ne!(
            saved["ok"], true,
            "injection failure is a failure, not success-with-warning: {saved}"
        );
        assert_eq!(saved["code"], "track_preset_save_failed", "{saved}");
        assert_eq!(saved["preset_kept"], true, "{saved}");
        assert_eq!(saved["name"], "KeptChain");
        assert!(
            saved["path"]
                .as_str()
                .is_some_and(|path| path.ends_with("KeptChain.trackpreset")),
            "{saved}"
        );
        assert!(
            saved["message"]
                .as_str()
                .is_some_and(|message| message.contains("kept")),
            "the message must say the preset was kept: {saved}"
        );

        let path = dir.join("KeptChain.trackpreset");
        assert!(
            path.is_file(),
            "the published preset must be kept, not deleted"
        );
        let text = std::fs::read_to_string(&path).expect("kept preset must be readable");
        assert!(
            !text.contains("sandbox_plugin_path"),
            "the kept preset is sandboxless: {text}"
        );
        let loaded = crate::templates::load_track_preset_file(&path)
            .expect("kept preset must still load");
        assert_eq!(loaded.plugins.len(), 2);
        assert_eq!(
            loaded.plugins[1].plugin_type,
            crate::effect_chain_nodes::SANDBOX_KIND
        );

        // Sandboxless at apply: the sandbox slot is a named skip
        // before any mutation (built-in slots alone would apply).
        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");
        let depth_before = core.undo_depth();
        let refused = parse(&core.apply_track_preset_json_in_dir(
            target,
            "KeptChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(
            refused["code"], "track_preset_sandbox_plugin_path_missing",
            "{refused}"
        );
        assert_eq!(refused["plugin_index"], 1);
        assert_eq!(core.undo_depth(), depth_before);
        assert_eq!(
            document_track(&core, target).plugin_types,
            vec![2],
            "the refused apply must leave the chain untouched"
        );

        // Recovery: a clean save succeeds and records the sidecar.
        let saved = parse(&core.save_track_preset_json_in_dir(
            source,
            "KeptChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(saved["ok"], true, "{saved}");
        assert_ne!(
            saved["preset_kept"], true,
            "a clean success carries no kept-degraded marker: {saved}"
        );
        let text = std::fs::read_to_string(&path).expect("preset must be readable");
        assert!(
            text.contains("\"sandbox_plugin_path\": \"builtin://passthrough\""),
            "the recovered save must record the sandbox path: {text}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Real-filesystem failure of the atomic replace itself: with
    /// the preset directory read-only, temp creation fails, the
    /// original file stays byte-identical, and no temp sibling is
    /// left behind. (Skipped where directory permissions are not
    /// enforced for this user, e.g. root: the probe write detects
    /// that and the fault-seam tests above cover the semantics.)
    #[cfg(unix)]
    #[test]
    fn atomic_preset_replace_in_readonly_dir_preserves_original_bytes() {
        use std::os::unix::fs::PermissionsExt;

        let dir = preset_temp_dir("atomic-replace-readonly");
        let target = dir.join("AtomicChain.trackpreset");
        let original: Vec<u8> = b"ORIGINAL-PRESET-BYTES\n".to_vec();
        std::fs::write(&target, &original).expect("original preset must write");

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
            .expect("dir must be made read-only");
        if std::fs::write(dir.join(".probe"), b"x").is_ok() {
            let _ = std::fs::remove_file(dir.join(".probe"));
            let _ =
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let replaced =
            crate::HirariCore::atomic_replace_preset_file_text(&target, "REPLACED");
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));

        assert!(
            replaced.is_err(),
            "temp creation in a read-only dir must fail: {replaced:?}"
        );
        assert_eq!(
            std::fs::read(&target).expect("original preset must be readable"),
            original,
            "a failed atomic replace must preserve the original bytes"
        );
        let names: Vec<String> = std::fs::read_dir(&dir)
            .expect("preset dir must list")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            vec!["AtomicChain.trackpreset".to_owned()],
            "no temp sibling may remain: {names:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sandbox_preset_without_admitted_path_is_named_skip_not_mid_transaction_failure() {
        let core = crate::HirariCore::new_offline().expect("offline core");
        let (_source, preset_json) = seed_and_capture_sandbox_strip(&core);

        // A clipboard written before sandbox paths were recorded: the
        // slot is a bare SANDBOX_KIND marker with no sidecar path.
        let mut legacy: serde_json::Value =
            serde_json::from_str(&preset_json).expect("preset json must parse");
        legacy["plugins"][1]
            .as_object_mut()
            .expect("plugin object")
            .remove("sandbox_plugin_path");
        let legacy_json = serde_json::to_string(&legacy).expect("legacy preset serializes");

        let target_a = core.add_audio_track();
        assert_ne!(target_a, 0);
        assert!(core.add_plugin(target_a, 2), "gate must add as the old chain");
        let target_b = core.add_audio_track();
        assert_ne!(target_b, 0);

        let depth_before = core.undo_depth();
        let refused = parse(&core.paste_track_strip_preset_json(
            &legacy_json,
            &[target_a, target_b],
        ));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(
            refused["code"], "track_strip_paste_no_applicable_tracks",
            "{refused}"
        );
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 2, "both targets are skipped by name: {refused}");
        for (index, target) in [target_a, target_b].iter().enumerate() {
            assert_eq!(skipped[index]["track_id"], *target);
            assert_eq!(
                skipped[index]["code"],
                "track_preset_sandbox_plugin_path_missing",
                "{refused}"
            );
            assert_eq!(skipped[index]["plugin_index"], 1);
        }
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a fully refused paste must record no undo entry"
        );
        assert_eq!(
            document_track(&core, target_a).plugin_types,
            vec![2],
            "the refused paste must leave target A untouched (no rollback needed)"
        );
        assert!(
            document_track(&core, target_b).plugin_types.is_empty(),
            "the refused paste must leave target B untouched"
        );

        // A recorded path the insert admission refuses (missing bundle)
        // is likewise a planned skip, naming the admission outcome.
        let mut missing: serde_json::Value =
            serde_json::from_str(&preset_json).expect("preset json must parse");
        missing["plugins"][1]["sandbox_plugin_path"] =
            serde_json::json!("/definitely/missing/hirari-plugin.clap");
        let missing_json = serde_json::to_string(&missing).expect("preset serializes");
        let refused = parse(&core.paste_track_strip_preset_json(&missing_json, &[target_a]));
        assert_eq!(refused["ok"], false, "{refused}");
        let skipped = refused["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{refused}");
        assert_eq!(
            skipped[0]["code"],
            "track_preset_sandbox_plugin_not_admitted",
            "{refused}"
        );
        assert_eq!(skipped[0]["admission"], "missing-path", "{refused}");
        assert_eq!(skipped[0]["plugin_index"], 1);
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "the admission refusal must not open a transaction"
        );

        // Single apply parity: the same legacy file shape is refused by
        // the same code before any mutation, not by a rolled-back apply.
        let dir = preset_temp_dir("sandbox-legacy");
        std::fs::write(dir.join("LegacySandbox.trackpreset"), &legacy_json).unwrap();
        let refused = parse(&core.apply_track_preset_json_in_dir(
            target_a,
            "LegacySandbox",
            &dir.to_string_lossy(),
        ));
        assert_eq!(
            refused["code"], "track_preset_sandbox_plugin_path_missing",
            "{refused}"
        );
        assert_eq!(refused["plugin_index"], 1);
        assert_eq!(refused["track_id"], target_a);
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a refused single apply must record no undo entry"
        );
        assert_eq!(
            document_track(&core, target_a).plugin_types,
            vec![2],
            "the refused single apply must leave the chain untouched"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A poisoned MIDI authoring lock makes `begin_undo_transaction`
    /// return without opening anything; both the strip paste and the
    /// single-track preset apply must verify that and refuse BEFORE
    /// any mutation (no track change, no undo entry), instead of
    /// mutating ungrouped while claiming one undo step.
    #[test]
    fn strip_paste_and_preset_apply_refuse_when_authoring_lock_poisoned() {
        let dir = preset_temp_dir("poisoned-authoring-lock");
        let core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&core, &dir);
        let (_source, preset_json) = seed_and_capture_strip(&core);

        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.set_track_name(target, "Target Vox"));
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");
        core.set_track_fader(target, 0.8);

        let depth_before = core.undo_depth();

        // Poison the authoring-transaction mutex by panicking while
        // holding it (the abort-poison seam in arrangement_history).
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = core
                .midi_note_transaction_before
                .lock()
                .expect("pending lock before poisoning");
            panic!("poison midi_note_transaction_before for paste test");
        }));
        assert!(poisoned.is_err());

        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[target]));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(
            refused["code"], "track_strip_paste_transaction_unavailable",
            "{refused}"
        );
        assert_eq!(
            refused["message"],
            "the paste undo transaction could not be opened; nothing was applied",
            "{refused}"
        );
        assert_eq!(
            refused["applied"].as_array().expect("applied array").len(),
            0,
            "{refused}"
        );
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a paste refused before mutation must record no undo entry"
        );
        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![2],
            "the refused paste must leave the chain untouched: {:?}",
            after.plugin_types
        );
        assert!(
            (after.volume - 0.8).abs() < 1e-4,
            "the refused paste must leave the fader untouched: {}",
            after.volume
        );
        assert!(!after.muted, "the refused paste must not copy the source mute");

        // Single-track preset apply opens its own transaction the same
        // way, so it must verify and refuse by its own code too.
        let refused = parse(&core.apply_track_preset_json_in_dir(
            target,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(
            refused["code"], "track_preset_apply_transaction_unavailable",
            "{refused}"
        );
        assert_eq!(
            refused["message"],
            "the apply undo transaction could not be opened; nothing was applied",
            "{refused}"
        );
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "a refused single apply must record no undo entry"
        );
        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![2],
            "the refused single apply must leave the chain untouched"
        );
        assert!(
            (after.volume - 0.8).abs() < 1e-4,
            "the refused single apply must leave the fader untouched: {}",
            after.volume
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A transaction owned by another edit belongs to that edit: the
    /// paste and the single apply refuse before mutation by their
    /// transaction-unavailable codes and leave the owner's transaction
    /// active (a nested begin would abort and roll it back).
    #[test]
    fn strip_paste_and_preset_apply_refuse_while_transaction_already_active() {
        use crate::engine_edit_ext::TrackEditExt;

        let dir = preset_temp_dir("transaction-already-active");
        let core = crate::HirariCore::new_offline().expect("offline core");
        seed_and_save(&core, &dir);
        let (_source, preset_json) = seed_and_capture_strip(&core);

        let target = core.add_audio_track();
        assert_ne!(target, 0);
        assert!(core.set_track_name(target, "Target Vox"));
        assert!(core.add_plugin(target, 2), "gate must add as the old chain");
        core.set_track_fader(target, 0.8);

        let depth_before = core.undo_depth();

        core.begin_undo_transaction("Edit MIDI Notes");
        assert!(core.engine_opt().unwrap().is_undo_transaction_active());

        let refused = parse(&core.paste_track_strip_preset_json(&preset_json, &[target]));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(
            refused["code"], "track_strip_paste_transaction_unavailable",
            "{refused}"
        );
        assert_eq!(
            refused["message"],
            "an undo transaction is already active; nothing was applied",
            "{refused}"
        );
        assert!(
            core.engine_opt().unwrap().is_undo_transaction_active(),
            "the refused paste must not disturb the owner's transaction"
        );

        let refused = parse(&core.apply_track_preset_json_in_dir(
            target,
            "VocalChain",
            &dir.to_string_lossy(),
        ));
        assert_eq!(
            refused["code"], "track_preset_apply_transaction_unavailable",
            "{refused}"
        );
        assert_eq!(
            refused["message"],
            "an undo transaction is already active; nothing was applied",
            "{refused}"
        );
        assert!(
            core.engine_opt().unwrap().is_undo_transaction_active(),
            "the refused apply must not disturb the owner's transaction"
        );

        assert!(core.abort_undo_transaction());
        assert!(!core.engine_opt().unwrap().is_undo_transaction_active());
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "refusals before mutation must record no undo entry"
        );
        let after = document_track(&core, target);
        assert_eq!(
            after.plugin_types,
            vec![2],
            "the refusals must leave the chain untouched"
        );
        assert!(
            (after.volume - 0.8).abs() < 1e-4,
            "the refusals must leave the fader untouched: {}",
            after.volume
        );
        assert!(!after.muted, "the refusals must not copy the source mute");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
