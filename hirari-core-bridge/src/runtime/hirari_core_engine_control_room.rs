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
    // as `u32::MAX` plugin types with separate state paths, so they are
    // recorded as-is but cannot be recreated by `add_plugin` — applying
    // such a preset fails by code and rolls back (see below). Sends,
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
            Ok(path) => serde_json::json!({
                "ok": true,
                "operation": "save_track_preset",
                "track_id": track_id,
                "name": preset_name,
                "kind": kind,
                "path": path.to_string_lossy(),
                "plugin_count": plugin_count,
                "source_track_name": source_track_name,
            })
            .to_string(),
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
    /// is mutated.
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
        let existing_count = target.plugin_types.len();
        let plugin_count = preset.plugins.len();
        // One native undo transaction around the whole replacement: the
        // native manager groups every recorded op between begin/end into
        // a single `Apply Track Preset` step (the dynamics-assistant
        // precedent above), and abort rolls the chain back. Core-side
        // mapping remaps from remove_plugin are not part of the native
        // rollback; they follow the slots the remove actually performed.
        self.begin_undo_transaction("Apply Track Preset");
        let applied = self.apply_track_preset_to_track(&preset, track_id, existing_count);
        if !applied {
            let _ = self.abort_undo_transaction();
            return serde_json::json!({
                "code": "track_preset_apply_failed",
                "retryable": false,
                "track_id": track_id,
                "name": preset.name,
            })
            .to_string();
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return serde_json::json!({
                "code": "track_preset_apply_failed",
                "retryable": true,
                "track_id": track_id,
                "name": preset.name,
                "message": "the apply undo transaction could not be committed; the change was rolled back",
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
    /// mute/solo). Returns false at the first refused step; the caller
    /// aborts its transaction, rolling every track it touched back.
    fn apply_track_preset_to_track(
        &self,
        preset: &crate::templates::TrackPresetFile,
        track_id: u32,
        existing_count: usize,
    ) -> bool {
        for _ in 0..existing_count {
            if !self.remove_plugin(track_id, 0) {
                return false;
            }
        }
        for (index, plugin) in preset.plugins.iter().enumerate() {
            let index = index as u32;
            if !self.add_plugin(track_id, plugin.plugin_type) {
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
        match preset.to_json() {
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
    /// still paste. A refused mutation step aborts the whole
    /// transaction, so a failed paste changes nothing. When no target
    /// is applicable no transaction is opened at all.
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
        self.begin_undo_transaction("Paste Strip Settings");
        let mut failed_track_id = 0u32;
        for (target_id, _, existing_count) in &planned {
            if !self.apply_track_preset_to_track(&preset, *target_id, *existing_count) {
                failed_track_id = *target_id;
                break;
            }
        }
        if failed_track_id != 0 {
            let _ = self.abort_undo_transaction();
            return serde_json::json!({
                "ok": false,
                "code": "track_strip_paste_failed",
                "retryable": false,
                "failed_track_id": failed_track_id,
                "source_track_name": preset.source_track_name,
                "kind": preset_kind,
                "applied": [],
                "skipped": skipped,
                "message": "a paste step was refused; the whole paste was rolled back",
            })
            .to_string();
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return serde_json::json!({
                "ok": false,
                "code": "track_strip_paste_failed",
                "retryable": true,
                "failed_track_id": planned.first().map(|(track_id, _, _)| *track_id).unwrap_or(0),
                "source_track_name": preset.source_track_name,
                "kind": preset_kind,
                "applied": [],
                "skipped": skipped,
                "message": "the paste undo transaction could not be committed; the change was rolled back",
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
}
