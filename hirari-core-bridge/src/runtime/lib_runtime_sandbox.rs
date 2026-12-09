impl HirariCore {
    pub fn sandbox_statuses(&self) -> Vec<SandboxStatus> {
        self.engine_opt().map_or_else(Vec::new, |engine| {
            decode_sandbox_statuses(&engine.get_sandbox_statuses())
        })
    }

    pub fn sandbox_failure_kind(&self, code: u8) -> SandboxFailureKind {
        SandboxFailureKind::from_code(code)
    }

    pub fn last_sandbox_failure(&self, track_id: u32) -> u8 {
        self.engine_opt().map_or(0, |engine| {
            crate::plugin_sandbox_maintenance::last_sandbox_failure(
                crate::audio_engine_delegate_ext::host(engine),
                track_id,
            )
            .0
        })
    }

    /// Stable diagnostic envelope for one sandboxed plugin instance.
    pub fn sandbox_failure_diagnostic_json(&self, track_id: u32) -> String {
        let failure_code = self.last_sandbox_failure(track_id);
        let kind = self.sandbox_failure_kind(failure_code);
        let error = if matches!(kind, SandboxFailureKind::None) {
            None
        } else {
            Some(
                crate::bridge_error::BridgeError::new(
                    format!("sandbox_{}", kind.code()),
                    self.last_sandbox_failure_text(track_id),
                )
                .retryable(kind.retryable())
                .object(format!("track:{track_id}"))
                .at_generation(self.project_generation()),
            )
        };
        serde_json::json!({
            "ok": error.is_none(),
            "track_id": track_id,
            "failure_code": failure_code,
            "failure_kind": kind.code(),
            "message": error.as_ref().map(|value| value.message.as_str()),
            "error": error,
            "audio_generation": self.audio_config_generation(),
        })
        .to_string()
    }

    /// Plugins that could not be instantiated at load and are held as
    /// bypassed passthrough placeholders. Each entry carries the stored
    /// identity (`path`, `plugin_id`, `binary_hash`) a save re-emits and a
    /// relink matches on, plus the failure `reason`. Empty when the loaded
    /// project has no missing plugins (or no engine).
    pub fn missing_plugins_json(&self) -> String {
        let missing: Vec<serde_json::Value> =
            self.engine_opt().map_or_else(Vec::new, |engine| {
                let host = crate::audio_engine_delegate_ext::host(engine);
                let slots = crate::plugin_sandbox_maintenance::sandbox_slots(host);
                crate::project::active_missing_plugin_placeholders(host as usize)
                    .into_iter()
                    .filter(|entry| {
                        slots.iter().any(|slot| {
                            slot.track_id == entry.track_id
                                && slot.plugin_index == entry.slot
                                && slot.path == entry.placeholder_path
                        })
                    })
                    .map(|entry| {
                        serde_json::json!({
                            "track_id": entry.track_id,
                            "slot": entry.slot,
                            "path": entry.stored_path,
                            "plugin_id": entry.plugin_id,
                            "binary_hash": entry.binary_hash,
                            "reason": entry.reason,
                        })
                    })
                    .collect()
            });
        serde_json::json!({ "ok": true, "missing_plugins": missing }).to_string()
    }

    /// Plugins whose binary exists at the stored path but no longer hashes
    /// to the stored `binary_hash`. Their imported state was preserved and
    /// offered to the new binary; `state_applied` reports whether it took.
    pub fn changed_plugins_json(&self) -> String {
        let changed: Vec<serde_json::Value> =
            self.engine_opt().map_or_else(Vec::new, |engine| {
                let host = crate::audio_engine_delegate_ext::host(engine);
                let slots = crate::plugin_sandbox_maintenance::sandbox_slots(host);
                crate::project::active_changed_plugins(host as usize)
                    .into_iter()
                    .filter(|entry| {
                        slots.iter().any(|slot| {
                            slot.track_id == entry.track_id
                                && slot.plugin_index == entry.slot
                                && (entry.stored_path.is_empty() || slot.path == entry.stored_path)
                        })
                    })
                    .map(|entry| {
                        serde_json::json!({
                            "track_id": entry.track_id,
                            "slot": entry.slot,
                            "path": entry.stored_path,
                            "stored_hash": entry.stored_hash,
                            "current_hash": entry.current_hash,
                            "state_applied": entry.state_applied,
                        })
                    })
                    .collect()
            });
        serde_json::json!({ "ok": true, "changed_plugins": changed }).to_string()
    }

    /// Replaces one missing placeholder with the catalog binary whose
    /// content hash equals the stored `binary_hash`, regardless of where
    /// the bundle moved or what either side is named. Hash alignment: the
    /// stored hash and every catalog candidate come from the same identity
    /// function (`plugin_catalog::binary_identity` via `binary_hash_for_path`
    /// / catalog scan), so equality means byte-identical bundle content.
    /// The catalog id fingerprint (path-derived) is deliberately not used.
    /// Zero or multiple matches refuse and leave the placeholder intact.
    pub fn relink_missing_plugin_json(&self, track_id: u32, slot: u32) -> String {
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return serde_json::json!({
                "ok": false,
                "code": "project_transaction_busy",
                "retryable": true,
                "track_id": track_id,
                "slot": slot,
            })
            .to_string();
        };
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({
                "ok": false,
                "code": "engine_unavailable",
                "retryable": true,
                "track_id": track_id,
                "slot": slot,
            })
            .to_string();
        };
        let host = crate::audio_engine_delegate_ext::host(engine);
        let engine_host = host as usize;
        let Some(entry) = crate::project::active_missing_plugin_placeholders(engine_host)
            .into_iter()
            .find(|entry| entry.track_id == track_id && entry.slot == slot)
        else {
            return serde_json::json!({
                "ok": false,
                "code": "plugin_not_missing",
                "track_id": track_id,
                "slot": slot,
                "project_generation": self.project_generation(),
                "audio_generation": self.audio_config_generation(),
            })
            .to_string();
        };
        let refuse = |code: &str, matches: usize, candidate_paths: &[String]| {
            serde_json::json!({
                "ok": false,
                "code": code,
                "track_id": track_id,
                "slot": slot,
                "path": entry.stored_path,
                "plugin_id": entry.plugin_id,
                "binary_hash": entry.binary_hash,
                "matches": matches,
                "candidate_paths": candidate_paths,
                "project_generation": self.project_generation(),
                "audio_generation": self.audio_config_generation(),
            })
            .to_string()
        };
        if entry.binary_hash.is_empty() {
            return refuse("relink_no_stored_hash", 0, &[]);
        }
        // The placeholder must still occupy the slot; anything else means
        // the graph moved under the diagnostic and swapping is unsafe.
        let placeholder_present =
            crate::plugin_sandbox_maintenance::sandbox_slots(host).iter().any(|existing| {
                existing.track_id == track_id
                    && existing.plugin_index == slot
                    && existing.path == entry.placeholder_path
            });
        if !placeholder_present {
            return refuse("relink_placeholder_not_at_slot", 0, &[]);
        }
        let mut candidates: Vec<String> = crate::plugin_catalog::scan()
            .into_iter()
            .filter(|plugin| plugin.binary_hash == entry.binary_hash && !plugin.quarantined)
            .map(|plugin| plugin.path)
            .collect();
        if crate::plugin_catalog::binary_hash_for_path(&entry.stored_path).as_deref()
            == Some(entry.binary_hash.as_str())
            && !candidates.contains(&entry.stored_path)
        {
            candidates.push(entry.stored_path.clone());
        }
        candidates.sort();
        candidates.dedup();
        match candidates.len() {
            0 => return refuse("relink_no_match", 0, &candidates),
            1 => {}
            count => return refuse("relink_ambiguous", count, &candidates),
        }
        let candidate = candidates[0].clone();
        if !self.remove_plugin(track_id, slot) {
            return refuse("relink_remove_failed", 1, &candidates);
        }
        if !self.add_sandboxed_plugin(track_id, &candidate) {
            // Best effort: put the placeholder back where it was so a failed
            // relink never costs the user the slot.
            let restored = self.add_sandboxed_plugin_silent(track_id, &entry.placeholder_path);
            if restored {
                let back_index = plugin_chain_count(host, track_id);
                if back_index > slot + 1 && self.move_plugin(track_id, back_index - 1, slot) {
                    let _ = self.set_plugin_bypass(track_id, slot, true);
                }
            }
            return serde_json::json!({
                "ok": false,
                "code": "relink_insert_failed",
                "track_id": track_id,
                "slot": slot,
                "new_path": candidate,
                "placeholder_restored": restored,
            })
            .to_string();
        }
        let new_index = plugin_chain_count(host, track_id).saturating_sub(1);
        if new_index != slot && !self.move_plugin(track_id, new_index, slot) {
            return serde_json::json!({
                "ok": false,
                "code": "relink_move_failed",
                "track_id": track_id,
                "slot": slot,
                "new_path": candidate,
            })
            .to_string();
        }
        let state_applied = if entry.state_blob.is_empty() {
            true
        } else {
            let ordinal = crate::plugin_sandbox_maintenance::sandbox_slots(host)
                .into_iter()
                .find(|existing| existing.track_id == track_id && existing.plugin_index == slot)
                .map(|existing| existing.slot);
            match ordinal {
                Some(ordinal) => unsafe {
                    crate::plugin_sandbox_maintenance::set_sandbox_plugin_state(
                        host,
                        track_id,
                        ordinal,
                        &entry.state_blob,
                    )
                },
                None => false,
            }
        };
        let mut parameters_applied = 0u32;
        if let Some(engine) = self.engine_opt() {
            for (parameter_id, value) in entry.parameter_values.iter().copied().enumerate() {
                if engine.set_plugin_parameter_without_undo(
                    track_id,
                    slot,
                    parameter_id as u32,
                    value,
                ) {
                    parameters_applied += 1;
                }
            }
            // The editor blob rode the load stash; offer it to the real
            // plugin now so its editor reopens where it left off.
            if let Ok(stash) = self.plugin_gui_state_stash.lock() {
                if let Some(gui_state) = stash.get(&(track_id, slot)) {
                    let _ = engine.set_plugin_gui_state(track_id, slot, gui_state);
                }
            }
        }
        let _ = self.set_plugin_bypass(track_id, slot, entry.bypassed);
        crate::project::remove_active_missing_plugin_placeholder(engine_host, track_id, slot);
        serde_json::json!({
            "ok": state_applied,
            "code": if state_applied { "relinked" } else { "relink_state_rejected" },
            "track_id": track_id,
            "slot": slot,
            "previous_path": entry.stored_path,
            "new_path": candidate,
            "binary_hash": entry.binary_hash,
            "state_applied": state_applied,
            "parameters_applied": parameters_applied,
            "project_generation": self.project_generation(),
            "audio_generation": self.audio_config_generation(),
        })
        .to_string()
    }

    pub fn sandbox_plugin_paths(&self) -> Vec<String> {
        self.engine_opt().map_or_else(Vec::new, |engine| {
            crate::plugin_sandbox_maintenance::sandbox_plugin_paths(
                crate::audio_engine_delegate_ext::host(engine),
            )
        })
    }

    /// Reads a bounded plugin state blob on the control thread. The audio
    /// callback never enters this IPC path; callers use it for project save,
    /// restart recovery, and integration tests.
    pub fn sandbox_plugin_state(&self, track_id: u32, sandbox_index: u32) -> Vec<u8> {
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return Vec::new();
        };
        self.engine_opt().map_or_else(Vec::new, |engine| unsafe {
            crate::plugin_sandbox_maintenance::sandbox_plugin_state(
                crate::audio_engine_delegate_ext::host(engine),
                track_id,
                sandbox_index,
            )
        })
    }

    pub fn set_sandbox_plugin_state(
        &self,
        track_id: u32,
        sandbox_index: u32,
        state: &[u8],
    ) -> bool {
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return false;
        };
        self.engine_opt().is_some_and(|engine| unsafe {
            crate::plugin_sandbox_maintenance::set_sandbox_plugin_state(
                crate::audio_engine_delegate_ext::host(engine),
                track_id,
                sandbox_index,
                state,
            )
        })
    }

    pub fn sandbox_plugin_state_diagnostic(
        &self,
        track_id: u32,
        sandbox_index: u32,
        state: &[u8],
    ) -> SandboxStateDiagnostic {
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return SandboxStateDiagnostic {
                ok: false,
                code: 6,
                message: "project-transaction-busy".into(),
            };
        };
        if state.len() > 4 * 1024 * 1024 {
            return SandboxStateDiagnostic {
                ok: false,
                code: 1,
                message: "state-oversize".into(),
            };
        }
        let Some(engine) = self.engine_opt() else {
            return SandboxStateDiagnostic {
                ok: false,
                code: 5,
                message: "state-unavailable".into(),
            };
        };
        let host = crate::audio_engine_delegate_ext::host(engine);
        let ok = unsafe {
            crate::plugin_sandbox_maintenance::set_sandbox_plugin_state(
                host, track_id, sandbox_index, state,
            )
        };
        let (code, message) =
            crate::plugin_sandbox_maintenance::sandbox_state_error(host, track_id, sandbox_index);
        // An unresolved track answers with no text; the state-error table names
        // the fallback.
        let message = if message.is_empty() {
            "state-unavailable".to_owned()
        } else {
            message
        };
        SandboxStateDiagnostic { ok, code, message }
    }

    pub fn restart_sandboxed_plugin(&self, track_id: u32, sandbox_index: u32) -> bool {
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return false;
        };
        self.engine_opt()
            .is_some_and(|engine| engine.restart_sandboxed_plugin(track_id, sandbox_index))
    }

    pub fn retry_sandboxed_plugin(&self, track_id: u32, sandbox_index: u32) -> bool {
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return false;
        };
        self.engine_opt()
            .is_some_and(|engine| engine.retry_sandboxed_plugin(track_id, sandbox_index))
    }

    /// Structured recovery result for CLI/UI callers. The legacy bool methods
    /// remain available to bindings that only need a success flag.
    pub fn recover_sandboxed_plugin_diagnostic_json(
        &self,
        track_id: u32,
        sandbox_index: u32,
        restart: bool,
    ) -> String {
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return serde_json::json!({
                "ok": false,
                "code": "project_transaction_busy",
                "retryable": true,
                "track_id": track_id,
                "plugin_index": sandbox_index,
            })
            .to_string();
        };
        let Some(snapshot) = self.sandbox_snapshots().into_iter().find(|snapshot| {
            snapshot.track_id == track_id && snapshot.plugin_index == sandbox_index
        }) else {
            return serde_json::json!({
                "ok": false,
                "code": "sandbox_not_found",
                "retryable": false,
                "track_id": track_id,
                "plugin_index": sandbox_index,
                "project_generation": self.project_generation(),
                "audio_generation": self.audio_config_generation(),
            })
            .to_string();
        };
        let ok = if restart {
            self.engine_opt()
                .is_some_and(|engine| engine.restart_sandboxed_plugin(track_id, sandbox_index))
        } else if snapshot.can_retry {
            self.engine_opt()
                .is_some_and(|engine| engine.retry_sandboxed_plugin(track_id, sandbox_index))
        } else {
            false
        };
        let after = self
            .sandbox_snapshots()
            .into_iter()
            .find(|current| current.track_id == track_id && current.plugin_index == sandbox_index);
        if ok {
            return serde_json::json!({
                "ok": true,
                "restarted": restart,
                "recovery_mode": after.as_ref().map(|value| value.recovery_mode),
                "alive": after.as_ref().map(|value| value.alive),
                "failure": after.as_ref().map(|value| value.failure),
                "track_id": track_id,
                "plugin_index": sandbox_index,
                "project_generation": self.project_generation(),
                "audio_generation": self.audio_config_generation(),
            })
            .to_string();
        }
        let code = if !snapshot.can_retry && !restart {
            "sandbox_not_retryable"
        } else if snapshot.recovery_mode != 0 {
            "sandbox_recovery_failed"
        } else {
            "sandbox_restart_failed"
        };
        serde_json::json!({
            "ok": false,
            "code": code,
            "retryable": true,
            "failure": snapshot.failure,
            "recovery_mode": snapshot.recovery_mode,
            "alive": snapshot.alive,
            "track_id": track_id,
            "plugin_index": sandbox_index,
            "project_generation": self.project_generation(),
            "audio_generation": self.audio_config_generation(),
        })
        .to_string()
    }

    pub fn process_sandboxed_plugin_midi_block(
        &self,
        track_id: u32,
        sandbox_index: u32,
        frames: u32,
        midi_data: &[u8],
    ) -> Vec<u8> {
        self.engine_opt().map_or_else(Vec::new, |engine| {
            crate::plugin_sandbox_maintenance::process_sandbox_midi_block(
                crate::audio_engine_delegate_ext::host(engine),
                track_id,
                sandbox_index,
                frames,
                midi_data,
            )
        })
    }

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

/// Live chain length of one track, for slot arithmetic after remove/append
/// relink steps (the chain FFI is the only count the control plane has).
fn plugin_chain_count(host: *mut std::ffi::c_void, track_id: u32) -> u32 {
    crate::track_session::TrackSession::open(host, track_id).map_or(0, |session| unsafe {
        crate::effect_chain_host::hirari_effect_chain_count(session.chain())
    })
}
