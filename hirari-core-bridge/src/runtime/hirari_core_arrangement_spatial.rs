impl HirariCore {
    pub fn set_spatial_position(&self, tid: u32, x: f32, y: f32, z: f32) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.set_spatial_position(tid, x, y, z))
    }

    /// Installs a bounded measured HRTF impulse-response pair on one track.
    /// The copy happens on the control plane; the realtime panner only reads
    /// its fixed-size kernel. Empty/mismatched/non-finite data is rejected by
    /// the native kernel contract.
    pub fn set_hrtf_kernel(&self, tid: u32, left: Vec<f32>, right: Vec<f32>) -> bool {
        if left.is_empty() || left.len() != right.len() || left.len() > 128
            || left.iter().chain(right.iter()).any(|sample| !sample.is_finite())
        {
            return false;
        }
        self.engine_opt()
            .is_some_and(|e| e.set_hrtf_kernel(tid, left, right))
    }

    pub fn clear_hrtf_kernel(&self, tid: u32) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.clear_hrtf_kernel(tid))
    }

    /// Loads one measured HRTF pair from a provider payload. The payload is
    /// intentionally simple (`{"left":[...],"right":[...]}`) so an app can
    /// adapt SOFA/database lookups without coupling the core to a file format.
    pub fn set_hrtf_kernel_json(&self, tid: u32, payload: &str) -> String {
        let value = match serde_json::from_str::<serde_json::Value>(payload) {
            Ok(value) => value,
            Err(_) => return r#"{"ok":false,"code":"invalid_hrtf_payload","retryable":false}"#.into(),
        };
        let to_samples = |name: &str| -> Option<Vec<f32>> {
            value.get(name)?.as_array()?.iter().map(|sample| {
                let value = sample.as_f64()? as f32;
                value.is_finite().then_some(value)
            }).collect()
        };
        let Some(left) = to_samples("left") else {
            return r#"{"ok":false,"code":"invalid_hrtf_left","retryable":false}"#.into();
        };
        let Some(right) = to_samples("right") else {
            return r#"{"ok":false,"code":"invalid_hrtf_right","retryable":false}"#.into();
        };
        if self.set_hrtf_kernel(tid, left.clone(), right.clone()) {
            serde_json::json!({"ok":true,"track":tid,"taps":left.len()}).to_string()
        } else {
            r#"{"ok":false,"code":"hrtf_kernel_rejected","retryable":false}"#.into()
        }
    }
    pub fn set_track_armed(&self, tid: u32, armed: bool) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.set_track_armed(tid, armed))
    }

    pub fn set_track_input_monitor(&self, tid: u32, enabled: bool) -> bool {
        let applied = self
            .engine_opt()
            .is_some_and(|e| e.set_track_input_monitor(tid, enabled));
        if applied {
            self.sync_input_monitor_mirror(
                tid,
                if enabled {
                    crate::project_contracts::INPUT_MONITOR_MODE_IN
                } else {
                    crate::project_contracts::INPUT_MONITOR_MODE_OFF
                },
            );
        }
        applied
    }

    pub fn set_track_input_monitor_channels(
        &self, tid: u32, enabled: bool, left: u32, right: u32,
    ) -> bool {
        let applied = left < 32
            && right < 32
            && self
                .engine_opt()
                .is_some_and(|e| e.set_track_input_monitor_channels(tid, enabled, left, right));
        if applied {
            self.sync_input_monitor_mirror(
                tid,
                if enabled {
                    crate::project_contracts::INPUT_MONITOR_MODE_IN
                } else {
                    crate::project_contracts::INPUT_MONITOR_MODE_OFF
                },
            );
        }
        applied
    }

    // --- Input-monitor tri-state (Auto/In/Off) ---
    //
    // The engine runtime (`TrackRuntime::input_monitor_mode`) is the
    // live truth: `track_input_monitor_mode` reads it and the inspector
    // displays it, so switching tracks can never reset the display to
    // Auto. The sorted mirror table below carries the same modes for
    // document persistence (mirroring `TrackVisualContract`): save
    // overlays it onto document tracks, load/rollback restore it with
    // native-id remapping and push it back into the engine. Only
    // non-Auto modes get a row; no row means Auto. The legacy bool
    // setters above sync here too (enable = In, disable = Off) so every
    // bridge write path keeps the mirror truthful.

    fn layout_contains_track(&self, track_id: u32) -> bool {
        if track_id == 0 {
            return false;
        }
        let Ok(layout) =
            serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return false;
        };
        layout.as_array().is_some_and(|tracks| {
            tracks.iter().any(|track| {
                track.get("id").and_then(serde_json::Value::as_u64)
                    == Some(u64::from(track_id))
            })
        })
    }

    fn input_monitor_track_exists(&self, track_id: u32) -> bool {
        self.layout_contains_track(track_id)
    }

    fn sync_input_monitor_mirror(&self, track_id: u32, mode: u8) {
        if track_id == 0 || mode > crate::project_contracts::INPUT_MONITOR_MODE_OFF {
            return;
        }
        let Ok(mut rows) = self.input_monitor_modes.lock() else {
            return;
        };
        rows.retain(|row| row.track_id != track_id);
        if mode != crate::project_contracts::INPUT_MONITOR_MODE_AUTO {
            rows.push(crate::project_contracts::TrackInputMonitorContract {
                track_id,
                input_monitor_mode: mode,
            });
            rows.sort_by_key(|row| row.track_id);
        }
    }

    pub fn input_monitor_modes_json(&self) -> String {
        self.input_monitor_modes
            .lock()
            .ok()
            .and_then(|rows| serde_json::to_string(&*rows).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Restores the monitor-mode table from document tracks at
    /// load/rollback time. Rows are canonicalized to sorted, unique,
    /// non-Auto rows.
    pub fn restore_input_monitor_modes_json(&self, snapshot: &str) -> bool {
        let Ok(mut rows) =
            serde_json::from_str::<Vec<crate::project_contracts::TrackInputMonitorContract>>(
                snapshot,
            )
        else {
            return false;
        };
        if rows.len() > 4096 {
            return false;
        }
        let mut ids = HashSet::new();
        if rows
            .iter()
            .any(|row| row.validate().is_err() || !ids.insert(row.track_id))
        {
            return false;
        }
        rows.retain(|row| {
            row.input_monitor_mode != crate::project_contracts::INPUT_MONITOR_MODE_AUTO
        });
        rows.sort_by_key(|row| row.track_id);
        let Ok(mut current) = self.input_monitor_modes.lock() else {
            return false;
        };
        *current = rows;
        true
    }

    /// Pushes the restored mirror modes into the engine runtimes,
    /// deriving each track's focus pair from its restored audio-input
    /// assignment (defaulting to channels 0/1). Used at load and
    /// rollback, after the mirror and the assignments are restored.
    /// A track whose engine write is refused keeps its mirror row;
    /// the next save still records the intended mode.
    pub(crate) fn push_input_monitor_modes_to_engine(&self) {
        let Some(engine) = self.engine_opt() else {
            return;
        };
        let Ok(rows) = self.input_monitor_modes.lock() else {
            return;
        };
        let assignments = self.audio_input_assignments();
        for row in rows.iter() {
            let channels = assignments
                .iter()
                .find(|assignment| assignment.track_id == row.track_id)
                .map(|assignment| assignment.channels.as_slice());
            let left = channels.map_or(0, |channels| u32::from(channels[0]));
            let right = channels.map_or(1, |channels| {
                u32::from(*channels.get(1).unwrap_or(&channels[0]))
            });
            let _ = engine.set_track_input_monitor_mode_channels(
                row.track_id,
                u32::from(row.input_monitor_mode),
                left,
                right,
            );
        }
    }

    /// The track's live input-monitor mode from the engine runtime
    /// (0=Auto, 1=In, 2=Off), or `None` when there is no engine/track —
    /// never a guessed Auto. Falls back to the persistence mirror only
    /// when no engine answers, so a mode restored at load still reads
    /// back before the engine push lands.
    pub fn track_input_monitor_mode(&self, track_id: u32) -> Option<u32> {
        if let Some(engine) = self.engine_opt() {
            if let Some(mode) = engine.track_input_monitor_mode(track_id) {
                return Some(mode);
            }
        }
        if self.engine_opt().is_some() {
            return None;
        }
        self.input_monitor_modes.lock().ok().and_then(|rows| {
            rows.iter()
                .find(|row| row.track_id == track_id)
                .map(|row| u32::from(row.input_monitor_mode))
        })
    }

    fn set_track_input_monitor_mode_checked(
        &self,
        track_id: u32,
        mode: u32,
        left: u32,
        right: u32,
    ) -> Result<(), &'static str> {
        if track_id == 0 {
            return Err("invalid_track_id");
        }
        if mode > crate::project_contracts::INPUT_MONITOR_MODE_OFF as u32 {
            return Err("invalid_input_monitor_mode");
        }
        if left >= 32 || right >= 32 {
            return Err("invalid_input_monitor_channels");
        }
        if !self.input_monitor_track_exists(track_id) {
            return Err("track_not_found");
        }
        let Some(engine) = self.engine_opt() else {
            return Err("engine_unavailable");
        };
        if !engine.set_track_input_monitor_mode_channels(track_id, mode, left, right) {
            return Err("track_not_found_or_rejected");
        }
        self.sync_input_monitor_mirror(track_id, mode as u8);
        Ok(())
    }

    pub fn set_track_input_monitor_mode_channels(
        &self, tid: u32, mode: u32, left: u32, right: u32,
    ) -> bool {
        self.set_track_input_monitor_mode_checked(tid, mode, left, right)
            .is_ok()
    }

    pub fn set_track_input_monitor_mode(&self, tid: u32, mode: u32) -> bool {
        self.set_track_input_monitor_mode_channels(tid, mode, 0, 1)
    }

    pub fn set_track_input_monitor_mode_diagnostic_json(
        &self, tid: u32, mode: u32, left: u32, right: u32,
    ) -> String {
        match self.set_track_input_monitor_mode_checked(tid, mode, left, right) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "set_track_input_monitor_mode",
                "track_id": tid,
                "input_monitor_mode": mode,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
            })
            .to_string(),
        }
    }

    pub fn track_input_monitor_mode_diagnostic_json(&self, track_id: u32) -> String {
        if track_id == 0 {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_track_id",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string();
        }
        match self.track_input_monitor_mode(track_id) {
            Some(mode) => serde_json::json!({
                "ok": true,
                "operation": "track_input_monitor_mode",
                "track_id": track_id,
                "input_monitor_mode": mode,
            })
            .to_string(),
            None => serde_json::json!({
                "ok": false,
                "code": "track_not_found",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }

    // --- Track deactivation (Cubase-style CPU offload) ---
    //
    // The engine runtime (`TrackRuntime::deactivated`) is the live
    // truth: `track_deactivated` reads it and the inspector displays
    // it, so switching tracks shows each track's real state. The
    // sorted mirror table below carries the same flags for document
    // persistence (mirroring `TrackInputMonitorContract`): save
    // overlays it onto document tracks (engine authoritative when it
    // answers), load/rollback restore it with native-id remapping and
    // push it back into the engine. Only deactivated tracks get a row;
    // no row means active. A deactivated track renders silence and
    // runs no DSP/plugins — frozen playback and freeze captures
    // included — but keeps all data, automation and settings, and
    // reactivation restores processing exactly. Deactivation never
    // touches the frozen store: frozen+deactivated is silent solely
    // because the runtime gate precedes the frozen branch, and
    // unfreezing while deactivated reaches the same silent branch.

    fn sync_deactivated_mirror(&self, track_id: u32, deactivated: bool) {
        if track_id == 0 {
            return;
        }
        let Ok(mut rows) = self.deactivated_tracks.lock() else {
            return;
        };
        rows.retain(|row| row.track_id != track_id);
        if deactivated {
            rows.push(crate::project_contracts::TrackDeactivatedContract {
                track_id,
                deactivated: true,
            });
            rows.sort_by_key(|row| row.track_id);
        }
    }

    pub fn deactivated_tracks_json(&self) -> String {
        self.deactivated_tracks
            .lock()
            .ok()
            .and_then(|rows| serde_json::to_string(&*rows).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Restores the deactivation table from document tracks at
    /// load/rollback time. Rows are canonicalized to sorted, unique,
    /// deactivated-only rows.
    pub fn restore_deactivated_tracks_json(&self, snapshot: &str) -> bool {
        let Ok(mut rows) =
            serde_json::from_str::<Vec<crate::project_contracts::TrackDeactivatedContract>>(
                snapshot,
            )
        else {
            return false;
        };
        if rows.len() > 4096 {
            return false;
        }
        let mut ids = HashSet::new();
        if rows
            .iter()
            .any(|row| row.validate().is_err() || !ids.insert(row.track_id))
        {
            return false;
        }
        rows.retain(|row| row.deactivated);
        rows.sort_by_key(|row| row.track_id);
        let Ok(mut current) = self.deactivated_tracks.lock() else {
            return false;
        };
        *current = rows;
        true
    }

    /// Pushes the restored mirror flags into the engine runtimes. Used
    /// at load and rollback, after the mirror is restored; the tracks
    /// were just (re)created with fresh runtimes, so active tracks
    /// already read false and only deactivated rows need the push. A
    /// track whose engine write is refused keeps its mirror row; the
    /// next save still records the intended flag.
    pub(crate) fn push_deactivated_tracks_to_engine(&self) {
        let Some(engine) = self.engine_opt() else {
            return;
        };
        let Ok(rows) = self.deactivated_tracks.lock() else {
            return;
        };
        for row in rows.iter() {
            let _ = engine.set_track_deactivated(row.track_id, row.deactivated);
        }
    }

    /// The track's live deactivation flag from the engine runtime, or
    /// `None` when there is no engine/track — never a guessed active.
    /// Falls back to the persistence mirror only when no engine
    /// answers, so a flag restored at load still reads back before the
    /// engine push lands.
    pub fn track_deactivated(&self, track_id: u32) -> Option<bool> {
        if let Some(engine) = self.engine_opt() {
            if let Some(deactivated) = engine.track_deactivated(track_id) {
                return Some(deactivated);
            }
        }
        if self.engine_opt().is_some() {
            return None;
        }
        self.deactivated_tracks.lock().ok().and_then(|rows| {
            rows.iter()
                .find(|row| row.track_id == track_id)
                .map(|row| row.deactivated)
        })
    }

    fn set_track_deactivated_checked(
        &self,
        track_id: u32,
        deactivated: bool,
    ) -> Result<(), &'static str> {
        if track_id == 0 {
            return Err("invalid_track_id");
        }
        if !self.layout_contains_track(track_id) {
            return Err("track_not_found");
        }
        let Some(engine) = self.engine_opt() else {
            return Err("engine_unavailable");
        };
        if !engine.set_track_deactivated(track_id, deactivated) {
            return Err("track_not_found_or_rejected");
        }
        self.sync_deactivated_mirror(track_id, deactivated);
        Ok(())
    }

    pub fn set_track_deactivated(&self, tid: u32, deactivated: bool) -> bool {
        self.set_track_deactivated_checked(tid, deactivated).is_ok()
    }

    pub fn set_track_deactivated_diagnostic_json(
        &self,
        tid: u32,
        deactivated: bool,
    ) -> String {
        match self.set_track_deactivated_checked(tid, deactivated) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "set_track_deactivated",
                "track_id": tid,
                "deactivated": deactivated,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": tid,
            })
            .to_string(),
        }
    }

    pub fn track_deactivated_diagnostic_json(&self, track_id: u32) -> String {
        if track_id == 0 {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_track_id",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string();
        }
        match self.track_deactivated(track_id) {
            Some(deactivated) => serde_json::json!({
                "ok": true,
                "operation": "track_deactivated",
                "track_id": track_id,
                "deactivated": deactivated,
            })
            .to_string(),
            None => serde_json::json!({
                "ok": false,
                "code": "track_not_found",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }

    pub fn set_mute(&self, tid: u32, m: bool) {
        let _ = self.set_mute_checked(tid, m);
    }
    /// Bool-returning mute facade for UI callers that must surface a
    /// refusal (missing engine or rejected track) instead of discarding
    /// it like the legacy void `set_mute`.
    pub fn set_mute_checked(&self, tid: u32, m: bool) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.set_track_mute(tid, m))
    }
    pub fn set_mute_diagnostic_json(&self, tid: u32, m: bool) -> String {
        self.set_track_toggle_diagnostic_json("mute", tid, |engine, id| {
            engine.set_track_mute(id, m)
        })
    }
    pub fn set_solo(&self, tid: u32, s: bool) {
        let _ = self.set_solo_checked(tid, s);
    }
    /// Bool-returning solo facade for UI callers that must surface a
    /// refusal (missing engine or rejected track) instead of discarding
    /// it like the legacy void `set_solo`.
    pub fn set_solo_checked(&self, tid: u32, s: bool) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.set_track_solo(tid, s))
    }
    pub fn set_solo_diagnostic_json(&self, tid: u32, s: bool) -> String {
        self.set_track_toggle_diagnostic_json("solo", tid, |engine, id| {
            engine.set_track_solo(id, s)
        })
    }

    fn set_track_toggle_diagnostic_json<F>(&self, field: &str, tid: u32, apply: F) -> String
    where
        F: FnOnce(&crate::AudioEngine, u32) -> bool,
    {
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if apply(engine, tid) {
            return format!("{{\"ok\":true,\"field\":\"{field}\",\"track_id\":{tid}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                format!("track {tid} rejected {field} update"),
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation())
        };
        serde_json::to_string(&result).unwrap_or_else(|_| {
            "{\"code\":\"diagnostic_serialization_failed\",\"retryable\":false}".to_owned()
        })
    }

    pub fn set_phase_invert(&self, tid: u32, inverted: bool) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.set_phase_invert(tid, inverted))
    }

    pub fn execute_vocal_remover(&self, tid: u32) {
        if let Some(e) = self.engine_opt() {
            let host = crate::engine_event_ops::host_from_core(crate::get_unified_engine(e));
            let _ = crate::engine_event_ops::execute_vocal_remover(host, tid);
        }
    }

    pub fn execute_vocal_remover_diagnostic_json(&self, tid: u32) -> String {
        if tid == 0 {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "invalid_track_id",
                    "track id must be non-zero",
                )
                .object(format!("track:{tid}")),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let host = crate::engine_event_ops::host_from_core(crate::get_unified_engine(engine));
        if crate::engine_event_ops::execute_vocal_remover(host, tid) {
            return format!(
                "{{\"ok\":true,\"operation\":\"execute_vocal_remover\",\"track_id\":{tid}}}"
            );
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                "vocal remover requires an existing stereo track",
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    pub fn set_articulation_map(&self, tid: u32, map: String) {
        // The native engine stores the map identity, not its display name.
        let mut hash = 2166136261u32;
        for byte in map.as_bytes() {
            hash = (hash ^ u32::from(*byte)).wrapping_mul(16777619);
        }
        if let Some(e) = self.engine_opt() {
            let _ = e.set_articulation_map(tid, hash);
        }
    }

    pub fn set_midi_expression_map(
        &self,
        tid: u32,
        mut entries: Vec<crate::project_contracts::ExpressionMapEntry>,
        edited_articulation_id: u8,
    ) -> bool {
        if tid == 0 || entries.len() > 255 {
            return false;
        }
        let mut seen = std::collections::HashSet::with_capacity(entries.len());
        let mut seen_names = std::collections::HashSet::with_capacity(entries.len());
        let mut packed = Vec::with_capacity(entries.len() * 6);
        let mut json_entries = Vec::with_capacity(entries.len());
        for entry in &mut entries {
            if entry.name.trim().is_empty() {
                entry.name = format!("Articulation {}", entry.articulation_id);
            }
            if entry.articulation_id == 0 || entry.name.len() > 128 || entry.name.contains('\0') ||
                entry.channel > 15 || entry.group > 16 ||
                (entry.group == 0 && !entry.transition_off_outputs.is_empty()) ||
                entry.outputs.len() + entry.off_outputs.len() + entry.transition_off_outputs.len()
                    + usize::from(entry.group != 0) > 16 ||
                !seen_names.insert(entry.name.trim().to_ascii_lowercase()) ||
                entry.outputs.iter().chain(&entry.off_outputs)
                    .chain(&entry.transition_off_outputs).any(|output| !output.validate()) ||
                !seen.insert(entry.articulation_id) {
                return false;
            }
            if entry.group != 0 {
                packed.extend([entry.articulation_id as u32, entry.channel as u32, 16, entry.group as u32, 0, 0]);
            }
            for (output, off_phase) in entry.outputs.iter().map(|output| (output, false))
                .chain(entry.off_outputs.iter().map(|output| (output, true))) {
                use crate::project_contracts::ExpressionMapOutput as Output;
                let (base_kind, a, b, c) = match output {
                    Output::KeySwitch { note, velocity, length_ticks } => (
                        1, *note as u32, *velocity as u32, *length_ticks,
                    ),
                    Output::ProgramChange { bank_msb, bank_lsb, program } => (
                        2, *program as u32, bank_msb.unwrap_or(255) as u32, bank_lsb.unwrap_or(255) as u32,
                    ),
                    Output::ControlChange { controller, value } => (3, *controller as u32, *value as u32, 0),
                    Output::ChannelPressure { value } => (4, *value as u32, 0, 0),
                    Output::PitchBend { value } => {
                        let bend = (*value as i32 + 8192) as u32;
                        (5, bend & 0x7f, (bend >> 7) & 0x7f, 0)
                    }
                };
                let kind = base_kind + if off_phase { 5 } else { 0 };
                packed.extend([entry.articulation_id as u32, entry.channel as u32, kind, a, b, c]);
            }
            for output in &entry.transition_off_outputs {
                use crate::project_contracts::ExpressionMapOutput as Output;
                let (base_kind, a, b, c) = match output {
                    Output::KeySwitch { note, velocity, length_ticks } =>
                        (1, *note as u32, *velocity as u32, *length_ticks),
                    Output::ProgramChange { bank_msb, bank_lsb, program } =>
                        (2, *program as u32, bank_msb.unwrap_or(255) as u32,
                            bank_lsb.unwrap_or(255) as u32),
                    Output::ControlChange { controller, value } => (3, *controller as u32, *value as u32, 0),
                    Output::ChannelPressure { value } => (4, *value as u32, 0, 0),
                    Output::PitchBend { value } => {
                        let bend = (*value as i32 + 8192) as u32;
                        (5, bend & 0x7f, (bend >> 7) & 0x7f, 0)
                    }
                };
                packed.extend([entry.articulation_id as u32, entry.channel as u32,
                    base_kind + 10, a, b, c]);
            }
            json_entries.push(entry.clone());
        }
        let Ok(json) = serde_json::to_string(&json_entries) else { return false };
        let applied = self.engine_opt().is_some_and(|engine| {
            engine.set_expression_map(tid, packed, json, u32::from(edited_articulation_id))
        });
        if applied {
            if let Ok(mut maps) = self.expression_maps.lock() {
                maps.insert(tid, json_entries);
            }
        }
        applied
    }

    /// Legacy expression-map entries for one track (batch 482):
    /// the notation painter's articulation-name source. Empty
    /// when the track never had a map applied.
    pub fn midi_expression_map_entries(
        &self,
        tid: u32,
    ) -> Vec<crate::project_contracts::ExpressionMapEntry> {
        self.expression_maps
            .lock()
            .ok()
            .and_then(|maps| maps.get(&tid).cloned())
            .unwrap_or_default()
    }

    /// Stores a validated track-local rich expression map in the native
    /// project layout. MIDI playback continues to use the separately lowered
    /// 1.0 articulation table until all rich slot transition semantics are
    /// supported by the real-time event path.
    pub fn set_midi_expression_map_pro(
        &self,
        tid: u32,
        map: crate::expression_map::ExpressionMapPro,
    ) -> bool {
        if tid == 0 || !map.validate() {
            return false;
        }
        let Ok(entries) = map.to_midi_expression_entries() else { return false };
        let Ok(json) = map.to_json() else { return false };
        let Some(engine) = self.engine_opt() else { return false };
        self.begin_undo_transaction("Import MIDI Expression Map");
        if !self.set_midi_expression_map(tid, entries, 0) ||
            !engine.set_expression_map_pro(tid, json) {
            let _ = self.abort_undo_transaction();
            return false;
        }
        self.end_undo_transaction()
    }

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
