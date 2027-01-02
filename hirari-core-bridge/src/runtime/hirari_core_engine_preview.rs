/// The routing edge as it was when the mixer send control was pressed.
#[derive(Clone, Copy, Debug)]
pub struct MixerSendDrag(crate::routing_edit_host::HirariRoutingEditPayload);

impl MixerSendDrag {
    pub fn gain(self) -> f32 {
        self.0.gain
    }
}

impl HirariCore {
    pub fn set_preview_synth_engine(&self, engine: u32) {
        if let Some(audio) = self.engine_opt() {
            audio.set_preview_synth_engine(engine.min(5));
        }
    }

    pub fn set_preview_synth_engine_diagnostic_json(&self, engine: u32) -> String {
        if engine > 5 {
            let error = crate::bridge_error::BridgeError::new(
                "unsupported_preview_synth",
                "preview synth engine must be 0 to 5",
            );
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(audio) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        audio.set_preview_synth_engine(engine);
        format!("{{\"ok\":true,\"preview_synth_engine\":{engine}}}")
    }

    /// Catalog of built-in synth engines and selectable poly/FM presets.
    pub fn preview_synth_presets_json(&self) -> String {
        serde_json::json!({
            "ok": true,
            "engines": ["SINE", "SAW MIX", "TRI MIX", "POLY", "FM", "WAVE"],
            "presets": crate::preview_poly_presets::descriptors_json(),
            "parameters": crate::preview_poly_presets::parameters_list_json(),
        })
        .to_string()
    }

    /// Selects one built-in poly/FM preset and switches the preview synth to
    /// that preset's engine. Returns the preset name, engine and key parameters.
    pub fn set_preview_synth_preset_json(&self, preset: u32) -> String {
        if preset >= crate::preview_poly_presets::PRESET_COUNT {
            return serde_json::json!({"ok": false, "code": "invalid_preset"}).to_string();
        }
        let Some(audio) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let engine = crate::preview_poly_presets::preset_engine(preset);
        audio.set_preview_synth_poly_preset(preset);
        audio.set_preview_synth_engine(engine);
        let params = crate::preview_poly_presets::preset_params(preset);
        serde_json::json!({
            "ok": true,
            "operation": "set_preview_synth_preset",
            "preset": preset,
            "name": crate::preview_poly_presets::preset_name(preset),
            "engine": engine,
            "model": match params.model {
                crate::preview_poly_presets::SynthModel::Fm => "fm",
                crate::preview_poly_presets::SynthModel::Wave => "wave",
                crate::preview_poly_presets::SynthModel::Analog => "analog",
            },
            "cutoff_hz": params.cutoff_hz,
            "resonance": params.resonance,
            "parameters": crate::preview_poly_presets::params_json(&params),
        })
        .to_string()
    }

    /// Current built-in poly/FM parameter snapshot plus the editable parameter
    /// metadata table (name, range) for editor controls.
    pub fn preview_synth_parameters_json(&self) -> String {
        let Some(audio) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let preset = audio.preview_synth_poly_preset();
        let mut params = crate::preview_poly_presets::preset_params(preset);
        for (id, value) in audio
            .preview_synth_poly_snapshot()
            .into_iter()
            .enumerate()
        {
            crate::preview_poly_presets::set_parameter_value(&mut params, id as u32, value);
        }
        serde_json::json!({
            "ok": true,
            "preset": preset,
            "name": crate::preview_poly_presets::preset_name(preset),
            "engine": crate::preview_poly_presets::preset_engine(preset),
            "model": match params.model {
                crate::preview_poly_presets::SynthModel::Fm => "fm",
                crate::preview_poly_presets::SynthModel::Wave => "wave",
                crate::preview_poly_presets::SynthModel::Analog => "analog",
            },
            "params": crate::preview_poly_presets::params_json(&params),
            "parameters": crate::preview_poly_presets::parameters_list_json(),
        })
        .to_string()
    }

    /// Sets one built-in poly/FM parameter by numeric id with range validation.
    pub fn set_preview_synth_parameter_json(&self, id: u32, value: f32) -> String {
        let Some(name) = crate::preview_poly_presets::parameter_name(id) else {
            return serde_json::json!({"ok": false, "code": "invalid_parameter"}).to_string();
        };
        let Some((min, max)) = crate::preview_poly_presets::parameter_range(id) else {
            return serde_json::json!({"ok": false, "code": "invalid_parameter"}).to_string();
        };
        if !value.is_finite() || !(min..=max).contains(&value) {
            return serde_json::json!({"ok": false, "code": "invalid_parameter_value"})
                .to_string();
        }
        let Some(audio) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if !audio.set_preview_synth_poly_parameter(id, value) {
            return serde_json::json!({"ok": false, "code": "invalid_parameter_value"})
                .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "set_preview_synth_parameter",
            "parameter": id,
            "name": name,
            "value": value,
        })
        .to_string()
    }

    /// Clears all per-parameter overrides on the active built-in synth preset.
    pub fn reset_preview_synth_parameters_json(&self) -> String {
        let Some(audio) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        audio.reset_preview_synth_poly_parameters();
        let preset = audio.preview_synth_poly_preset();
        let params = crate::preview_poly_presets::preset_params(preset);
        serde_json::json!({
            "ok": true,
            "operation": "reset_preview_synth_parameters",
            "preset": preset,
            "parameters": crate::preview_poly_presets::params_json(&params),
        })
        .to_string()
    }

    pub fn set_route(&self, source_id: u32, dest_id: u32, enabled: bool) -> bool {
        if source_id == dest_id {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.set_route(source_id, dest_id, enabled))
    }

    pub fn set_route_gain(&self, source_id: u32, dest_id: u32, gain: f32, enabled: bool) -> bool {
        if source_id == dest_id
            || !gain.is_finite()
            || !(0.0..=2.0).contains(&gain)
            || (enabled && gain <= 0.0)
        {
            return false;
        }
        self.engine_opt()
            .is_some_and(|engine| engine.set_route_gain(source_id, dest_id, gain, enabled))
    }

    pub fn set_send_route(
        &self,
        source_id: u32,
        dest_id: u32,
        gain: f32,
        pre_fader: bool,
        enabled: bool,
    ) -> bool {
        if source_id == dest_id
            || !gain.is_finite()
            || !(0.0..=2.0).contains(&gain)
            || (enabled && gain <= 0.0)
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_send_route(source_id, dest_id, gain, pre_fader, enabled)
        })
    }

    pub fn begin_mixer_send_drag(&self, source: u32, destination: u32) -> Option<MixerSendDrag> {
        crate::routing_edit_host::capture_send_route(self.engine_opt()?, source, destination)
            .map(MixerSendDrag)
    }

    pub fn preview_mixer_send_drag(&self, drag: MixerSendDrag, gain: f32) -> bool {
        self.engine_opt().is_some_and(|engine| {
            crate::routing_edit_host::update_send_drag(engine, drag.0, gain, false)
        })
    }

    pub fn finish_mixer_send_drag(&self, drag: MixerSendDrag, gain: f32) -> bool {
        self.engine_opt().is_some_and(|engine| {
            crate::routing_edit_host::update_send_drag(engine, drag.0, gain, true)
        })
    }

    pub fn cancel_mixer_send_drag(&self, drag: MixerSendDrag) {
        self.preview_mixer_send_drag(drag, drag.gain());
    }

    pub fn set_route_gain_diagnostic_json(
        &self,
        source_id: u32,
        dest_id: u32,
        gain: f32,
        enabled: bool,
    ) -> String {
        if source_id == dest_id {
            return "{\"code\":\"route_self_loop\",\"retryable\":false}".to_owned();
        }
        if !gain.is_finite() || !(0.0..=2.0).contains(&gain) || (enabled && gain <= 0.0) {
            return "{\"code\":\"invalid_route_gain\",\"retryable\":false}".to_owned();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if self.set_route_gain(source_id, dest_id, gain, enabled) {
            return format!(
                "{{\"ok\":true,\"source_id\":{source_id},\"dest_id\":{dest_id},\"gain\":{gain},\"enabled\":{enabled}}}"
            );
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "route_gain_rejected",
                "audio route gain was rejected by the graph",
            )
            .object(format!("route:{source_id}->{dest_id}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn set_route_diagnostic_json(&self, source_id: u32, dest_id: u32, enabled: bool) -> String {
        if source_id == dest_id {
            return "{\"code\":\"route_self_loop\",\"retryable\":false}".to_owned();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if self.set_route(source_id, dest_id, enabled) {
            return format!("{{\"ok\":true,\"source_id\":{source_id},\"dest_id\":{dest_id}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "route_rejected",
                "route was rejected by the graph",
            )
            .object(format!("route:{source_id}->{dest_id}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn set_feedback_route(
        &self,
        source_id: u32,
        dest_id: u32,
        gain: f32,
        enabled: bool,
    ) -> bool {
        if source_id == dest_id || !gain.is_finite() || !(0.0..=2.0).contains(&gain) {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.set_feedback_route(source_id, dest_id, gain, enabled)
        })
    }

    pub fn set_feedback_route_diagnostic_json(
        &self,
        source_id: u32,
        dest_id: u32,
        gain: f32,
        enabled: bool,
    ) -> String {
        if source_id == dest_id {
            return "{\"code\":\"route_self_loop\",\"retryable\":false}".to_owned();
        }
        if !gain.is_finite() || !(0.0..=2.0).contains(&gain) {
            return "{\"code\":\"invalid_route_gain\",\"retryable\":false}".to_owned();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if self.set_feedback_route(source_id, dest_id, gain, enabled) {
            return format!("{{\"ok\":true,\"source_id\":{source_id},\"dest_id\":{dest_id}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "feedback_route_rejected",
                "feedback route was rejected",
            )
            .object(format!("route:{source_id}->{dest_id}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn set_sidechain_link(
        &self,
        source_id: u32,
        dest_id: u32,
        plugin_index: u32,
        tap_point: u32,
        enabled: bool,
    ) -> bool {
        if source_id == dest_id || tap_point > 2 {
            return false;
        }
        self.engine_opt()
            .map(|engine| {
                engine.set_sidechain_link(source_id, dest_id, plugin_index, tap_point, enabled)
            })
            .unwrap_or(false)
    }

    pub fn set_sidechain_link_diagnostic_json(
        &self,
        source_id: u32,
        dest_id: u32,
        plugin_index: u32,
        tap_point: u32,
        enabled: bool,
    ) -> String {
        if source_id == dest_id {
            return "{\"code\":\"sidechain_self_loop\",\"retryable\":false}".to_owned();
        }
        if tap_point > 2 {
            return "{\"code\":\"invalid_sidechain_tap\",\"retryable\":false}".to_owned();
        }
        if self.set_sidechain_link(source_id, dest_id, plugin_index, tap_point, enabled) {
            return format!("{{\"ok\":true,\"source_id\":{source_id},\"dest_id\":{dest_id},\"plugin_index\":{plugin_index}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "sidechain_rejected",
                "sidechain link was rejected",
            )
            .object(format!(
                "sidechain:{source_id}->{dest_id}/plugin:{plugin_index}"
            ))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn has_sidechain_link(&self, source_id: u32, dest_id: u32, plugin_index: u32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.has_sidechain_link(source_id, dest_id, plugin_index))
    }
    /// Address of the Rust driver host the engine owns, or zero when there is no
    /// engine to own one. Every driver value below is read from that host
    /// through `audio_driver_view`; the `AudioEngine` forwarders that relayed
    /// them one C++ layer at a time are gone, and a zero handle answers exactly
    /// as their absent-`m_driver` branches did.
    pub(crate) fn driver_handle(&self) -> usize {
        self.engine_opt()
            .map_or(0, crate::audio_engine_delegate_ext::driver_host)
    }
    pub fn is_audio_device_ready(&self) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.is_audio_device_ready())
    }
    pub fn get_audio_output_peak(&self) -> f32 {
        crate::audio_driver_view::output_peak(self.driver_handle())
    }
    pub fn get_audio_callback_count(&self) -> u64 {
        crate::audio_driver_view::callback_count(self.driver_handle())
    }
    /// Measured input-path latency in seconds (device + unit properties
    /// plus one callback buffer), for recording compensation and UI.
    pub fn io_latency_seconds(&self) -> f64 {
        crate::audio_driver_view::io_latency_seconds(self.driver_handle())
    }
    pub fn get_dropped_input_blocks(&self) -> u64 {
        crate::audio_driver_view::dropped_input_blocks(self.driver_handle())
    }
    /// Returns `(device_ready, silent_fallback, dropped_input_blocks)` from
    /// one control-side snapshot for recording diagnostics and telemetry.
    pub fn audio_input_health(&self) -> (bool, bool, u64) {
        (
            self.is_audio_device_ready(),
            self.is_silent_audio_fallback(),
            self.get_dropped_input_blocks(),
        )
    }
    pub fn try_reconnect_audio_device(&self) {
        if let Some(e) = self.engine_opt() {
            e.try_reconnect_audio_device();
        }
    }
    pub fn try_reconnect_audio_device_diagnostic_json(&self) -> String {
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        self.try_reconnect_audio_device();
        self.audio_driver_diagnostic_json()
    }
    pub fn get_sample_rate(&self) -> f64 {
        self.engine_opt().map_or(0.0, |e| e.get_sample_rate())
    }
    /// The live driver clock, which may differ from the project timeline rate.
    pub fn audio_device_sample_rate(&self) -> Option<f64> {
        let engine = self.engine_opt()?;
        engine.is_driver_running().then(|| {
            crate::audio_driver_host::hirari_audio_driver_host_sample_rate(
                self.driver_handle() as *mut std::ffi::c_void,
            )
        })
    }

    pub fn get_audio_input_channel_count(&self) -> u16 {
        crate::audio_driver_view::input_channel_count(self.driver_handle())
            .min(u32::from(u16::MAX)) as u16
    }
    /// Returns the native CoreAudio device catalog. The empty catalog is a
    /// valid result on offline/non-macOS backends.
    pub fn list_audio_devices_json(&self) -> String {
        crate::audio_driver_view::list_devices_json(self.driver_handle())
    }
    /// Stable CoreAudio UID for the device currently feeding the input callback.
    /// Empty means that the platform backend does not expose a physical endpoint.
    pub fn audio_input_device_uid(&self) -> String {
        crate::audio_driver_view::selected_device_uid(self.driver_handle())
    }
    pub fn audio_input_device_name(&self) -> String {
        let uid = self.audio_input_device_uid();
        if uid.is_empty() { return String::new(); }
        serde_json::from_str::<serde_json::Value>(&self.list_audio_devices_json())
            .ok()
            .and_then(|catalog| catalog.as_array().cloned())
            .and_then(|devices| devices.into_iter().find(|device| {
                device.get("uid").and_then(serde_json::Value::as_str) == Some(uid.as_str())
            }))
            .and_then(|device| device.get("name").and_then(serde_json::Value::as_str).map(str::to_owned))
            .unwrap_or_default()
    }
    /// Returns the CoreAudio element names for the selected input endpoint.
    /// Older device catalogs and non-CoreAudio backends fall back to numbered
    /// input labels so channel assignments remain usable.
    pub fn audio_device_input_channel_names(&self, uid: &str) -> Vec<String> {
        let device = serde_json::from_str::<serde_json::Value>(&self.list_audio_devices_json())
            .ok()
            .and_then(|catalog| catalog.as_array().cloned())
            .and_then(|devices| {
                devices.into_iter().find(|device| {
                    device.get("uid").and_then(serde_json::Value::as_str) == Some(uid)
                })
            });
        let count = device
            .as_ref()
            .and_then(|device| device.get("input_channels"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
            .min(32) as usize;
        let names = device
            .and_then(|device| device.get("input_channel_names").cloned())
            .and_then(|names| serde_json::from_value::<Vec<String>>(names).ok())
            .unwrap_or_default();
        (0..count)
            .map(|index| {
                names
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| format!("Input {}", index + 1))
            })
            .collect()
    }
    /// Selects a CoreAudio device and rebuilds the callback/engine boundary
    /// atomically at the requested format.
    pub fn select_audio_device(&self, device_id: u32, sample_rate: u32, buffer_size: u32) -> bool {
        if !matches!(sample_rate, 44_100 | 48_000 | 88_200 | 96_000 | 192_000)
            || !matches!(buffer_size, 32 | 64 | 128 | 256 | 512 | 1024 | 2048)
            || self.recording_preview_active()
        {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.select_audio_device(device_id, sample_rate as f64, buffer_size)
        })
    }
    fn apply_audio_config_outcome(
        &self,
        sample_rate: u32,
        buffer_size: u32,
    ) -> crate::engine_config::ApplyConfigOutcome {
        use crate::engine_config::ApplyConfigOutcome;
        if !matches!(sample_rate, 44_100 | 48_000 | 88_200 | 96_000 | 192_000)
            || !matches!(buffer_size, 32 | 64 | 128 | 256 | 512 | 1024 | 2048)
        {
            return ApplyConfigOutcome::Rejected;
        }
        // Reconfiguration changes the native audio generation and capture
        // format. Do not invalidate an active recording spool mid-session.
        if self.recording_preview_active() {
            return ApplyConfigOutcome::Rejected;
        }
        let Some(engine) = self.engine_opt() else {
            return ApplyConfigOutcome::Rejected;
        };
        if engine.is_playing() {
            crate::engine_transport::set_playing(engine, engine.get_core(), false);
        }
        engine.try_apply_config_outcome(engine.get_tempo(), sample_rate, buffer_size)
    }

    pub fn apply_audio_config(&self, sample_rate: u32, buffer_size: u32) -> bool {
        self.apply_audio_config_outcome(sample_rate, buffer_size)
            == crate::engine_config::ApplyConfigOutcome::Applied
    }
    pub fn apply_audio_config_diagnostic_json(&self, sample_rate: u32, buffer_size: u32) -> String {
        if !matches!(sample_rate, 44_100 | 48_000 | 88_200 | 96_000 | 192_000) {
            return "{\"code\":\"unsupported_sample_rate\",\"retryable\":false}".to_owned();
        }
        if !matches!(buffer_size, 32 | 64 | 128 | 256 | 512 | 1024 | 2048) {
            return "{\"code\":\"unsupported_buffer_size\",\"retryable\":false}".to_owned();
        }
        if self.recording_preview_active() {
            return "{\"code\":\"recording_active\",\"retryable\":false}".to_owned();
        }
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        match self.apply_audio_config_outcome(sample_rate, buffer_size) {
            crate::engine_config::ApplyConfigOutcome::Applied => serde_json::json!({
                "ok": true,
                "sample_rate": sample_rate,
                "buffer_size": buffer_size,
                "audio_generation": self.audio_config_generation(),
            })
            .to_string(),
            crate::engine_config::ApplyConfigOutcome::PrepareFailed => serde_json::json!({
                "ok": false,
                "code": "prepare_failed",
                "retryable": true,
                "sample_rate": sample_rate,
                "buffer_size": buffer_size,
                "audio_generation": self.audio_config_generation(),
                "project_generation": self.project_generation(),
            })
            .to_string(),
            crate::engine_config::ApplyConfigOutcome::Rejected => serde_json::json!({
                "ok": false,
                "code": "audio_config_rejected",
                "retryable": true,
                "driver": serde_json::from_str::<serde_json::Value>(&self.audio_driver_diagnostic_json())
                    .unwrap_or_else(|_| serde_json::json!({"status": "unknown", "error_code": 0})),
                "project_generation": self.project_generation(),
                "audio_generation": self.audio_config_generation(),
            }).to_string(),
        }
    }
}
