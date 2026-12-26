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
        let missing: Vec<serde_json::Value> = self.engine_opt().map_or_else(Vec::new, |engine| {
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
                    let portable =
                        portable_identity_for_stored_path(&entry.stored_path, &entry.plugin_id);
                    serde_json::json!({
                        "track_id": entry.track_id,
                        "slot": entry.slot,
                        "path": entry.stored_path,
                        "plugin_id": entry.plugin_id,
                        "binary_hash": entry.binary_hash,
                        "reason": entry.reason,
                        // The portable (cross-OS) identity a relink
                        // falls back to when the stored binary hash
                        // matches nothing on this machine: the bundle
                        // stem/name and format derived from the stored
                        // path, empty when neither can be derived.
                        "portable_name": portable
                            .as_ref()
                            .map(|identity| identity.name.as_str())
                            .unwrap_or_default(),
                        "portable_format": portable
                            .as_ref()
                            .map(|identity| identity.format.as_str())
                            .unwrap_or_default(),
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

    /// Replaces one missing placeholder with a catalog binary, trying two
    /// identities in order:
    ///
    /// 1. Exact binary hash: the catalog binary whose content hash equals
    ///    the stored `binary_hash`, regardless of where the bundle moved
    ///    or what either side is named. Hash alignment: the stored hash
    ///    and every catalog candidate come from the same identity
    ///    function (`plugin_catalog::binary_identity` via
    ///    `binary_hash_for_path` / catalog scan), so equality means
    ///    byte-identical bundle content. The catalog id fingerprint
    ///    (path-derived) is deliberately not used.
    /// 2. Portable identity (cross-OS fallback): when no binary hashes
    ///    to the stored value — the normal case for a project saved on
    ///    another OS/arch, whose embedded binary necessarily differs —
    ///    the normalized bundle name + format derived from the stored
    ///    path must match exactly one non-quarantined catalog entry
    ///    (see [`portable_identity_for_stored_path`]). Version and
    ///    architecture are deliberately not compared: neither is
    ///    persisted per placeholder, and both differ across OS builds
    ///    of the same plug-in.
    ///
    /// Zero matches at the attempted stage refuse with
    /// `relink_no_match`; multiple matches refuse with
    /// `relink_ambiguous` and the candidate paths listed — a relink
    /// never silently picks one of several. Every refusal leaves the
    /// placeholder intact. The response names the stage that decided
    /// (`match_kind`: `binary_hash` / `portable_identity`) so callers
    /// can report an honest cross-OS substitution.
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
        // The portable identity is derived before the refusal closure so
        // every refusal can name it. The placeholder's persisted vendor
        // (when the save recorded one) discriminates candidates; absent
        // vendor falls back to name+format exactly as before.
        let portable_identity = portable_identity_for_stored_path_with_vendor(
            &entry.stored_path,
            &entry.plugin_id,
            entry.vendor.as_deref(),
        );
        let refuse = |code, matches, candidate_paths, match_kind| {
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
                "match_kind": match_kind,
                "portable_name": portable_identity
                    .as_ref()
                    .map(|identity| identity.name.as_str())
                    .unwrap_or_default(),
                "portable_format": portable_identity
                    .as_ref()
                    .map(|identity| identity.format.as_str())
                    .unwrap_or_default(),
                "project_generation": self.project_generation(),
                "audio_generation": self.audio_config_generation(),
            })
            .to_string()
        };
        // The placeholder must still occupy the slot; anything else means
        // the graph moved under the diagnostic and swapping is unsafe.
        let placeholder_present = crate::plugin_sandbox_maintenance::sandbox_slots(host)
            .iter()
            .any(|existing| {
                existing.track_id == track_id
                    && existing.plugin_index == slot
                    && existing.path == entry.placeholder_path
            });
        if !placeholder_present {
            return refuse("relink_placeholder_not_at_slot", 0, &Vec::new(), None);
        }
        // One catalog scan serves both stages. The scan walks the
        // current machine's effective roots (platform defaults, env,
        // persisted folders), so a stored path from another OS needs
        // no translation: candidates are whatever this OS installed.
        let catalog = crate::plugin_catalog::scan();
        let mut hash_candidates: Vec<String> = Vec::new();
        if !entry.binary_hash.is_empty() {
            // The stored-path candidate gets the same quarantine gate as a
            // catalog row (round-19 C-R1): pushing it unchecked when its
            // current hash matches would resurrect a quarantined binary
            // that the catalog filter just excluded. The store is keyed by
            // binary hash, so `is_quarantined_hash` decides by the stored
            // hash identity even when the stored path is cross-OS or
            // unscanned; `is_quarantined_path` recomputes the canonical
            // binary identity from the concrete path as defence in depth
            // (it returns false for a non-existent path, but then the
            // hash-match check below is false too, so the candidate is
            // never pushed from a path that cannot be checked).
            let stored_path_quarantined =
                crate::plugin_catalog::is_quarantined_hash(&entry.binary_hash)
                    || crate::plugin_catalog::is_quarantined_path(&entry.stored_path);
            let stored_path_hash_matches =
                crate::plugin_catalog::binary_hash_for_path(&entry.stored_path).as_deref()
                    == Some(entry.binary_hash.as_str());
            hash_candidates = hash_relink_candidate_paths(
                &catalog,
                &entry.stored_path,
                &entry.binary_hash,
                stored_path_hash_matches,
                stored_path_quarantined,
            );
        }
        let (candidate, match_kind, candidate_binary_hash) = match hash_candidates.len() {
            1 => (
                hash_candidates[0].clone(),
                "binary_hash",
                entry.binary_hash.clone(),
            ),
            // Byte-identical candidates at several paths are genuinely
            // ambiguous; the portable stage must not override that by
            // picking one of them.
            count if count > 1 => {
                return refuse(
                    "relink_ambiguous",
                    count,
                    &hash_candidates,
                    Some("binary_hash"),
                );
            }
            _ => {
                // No exact hash (cross-OS binary, changed build, or a
                // legacy project with no stored hash): fall back to the
                // portable name+format identity.
                let Some(identity) = &portable_identity else {
                    return refuse("relink_no_portable_identity", 0, &Vec::new(), None);
                };
                let portable_candidates = portable_relink_candidate_paths(identity, &catalog);
                match portable_candidates.len() {
                    1 => {
                        let chosen = portable_candidates[0].clone();
                        let chosen_hash = catalog
                            .iter()
                            .find(|plugin| plugin.path == chosen)
                            .map(|plugin| plugin.binary_hash.clone())
                            .unwrap_or_default();
                        (chosen, "portable_identity", chosen_hash)
                    }
                    0 => {
                        return refuse(
                            "relink_no_match",
                            0,
                            &portable_candidates,
                            Some("portable_identity"),
                        );
                    }
                    count => {
                        return refuse(
                            "relink_ambiguous",
                            count,
                            &portable_candidates,
                            Some("portable_identity"),
                        );
                    }
                }
            }
        };
        let selected_paths = vec![candidate.clone()];
        if !self.remove_plugin(track_id, slot) {
            return refuse("relink_remove_failed", 1, &selected_paths, Some(match_kind));
        }
        if !self.add_sandboxed_plugin(track_id, &candidate) {
            // Best effort: put the placeholder back where it was so a failed
            // relink never costs the user the slot.
            let restored = restore_missing_placeholder_at_slot(
                self,
                host,
                track_id,
                slot,
                &entry.placeholder_path,
            );
            return serde_json::json!({
                "ok": false,
                "code": "relink_insert_failed",
                "track_id": track_id,
                "slot": slot,
                "new_path": candidate,
                "new_binary_hash": candidate_binary_hash,
                "match_kind": match_kind,
                "placeholder_restored": restored,
                "placeholder_intact": restored,
            })
            .to_string();
        }
        let new_index = plugin_chain_count(host, track_id).saturating_sub(1);
        if new_index != slot && !self.move_plugin(track_id, new_index, slot) {
            // The candidate is in (at the end) but could not be moved to
            // the slot. Leaving it there would mutate the graph, strand
            // the missing-placeholder registry entry (its slot no longer
            // holds the placeholder) and contradict "refusals leave the
            // placeholder intact". Restore instead: remove the candidate
            // from where it sits, then re-append the placeholder and
            // move it back to the slot. The registry entry is retained
            // either way (only a successful relink consumes it), so the
            // stored identity/state survive; `placeholder_intact` is
            // false only when this restore also fails.
            let restored = self.remove_plugin(track_id, new_index)
                && restore_missing_placeholder_at_slot(
                    self,
                    host,
                    track_id,
                    slot,
                    &entry.placeholder_path,
                );
            return serde_json::json!({
                "ok": false,
                "code": "relink_move_failed",
                "track_id": track_id,
                "slot": slot,
                "new_path": candidate,
                "new_binary_hash": candidate_binary_hash,
                "match_kind": match_kind,
                "placeholder_restored": restored,
                "placeholder_intact": restored,
            })
            .to_string();
        }
        // Round-21 P2#3: register the candidate's descriptor identity
        // under its (possibly new) path so the next save stamps it onto
        // the live instance. Only the committed swap reaches here —
        // every refusal above restores the placeholder and must not
        // register. See `register_relinked_plugin_identity`.
        let candidate_catalog = catalog.iter().find(|plugin| plugin.path == candidate);
        let catalog_vendor = candidate_catalog.map_or("", |plugin| plugin.vendor.as_str());
        let catalog_version = candidate_catalog.map_or("", |plugin| plugin.version.as_str());
        register_relinked_plugin_identity(
            &entry,
            &candidate,
            &candidate_binary_hash,
            match_kind,
            catalog_vendor,
            catalog_version,
            |probe_path| {
                self.probe_and_register_plugin_metadata(probe_path);
            },
        );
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
            "new_binary_hash": candidate_binary_hash,
            "match_kind": match_kind,
            "portable_name": portable_identity
                .as_ref()
                .map(|identity| identity.name.as_str())
                .unwrap_or_default(),
            "portable_format": portable_identity
                .as_ref()
                .map(|identity| identity.format.as_str())
                .unwrap_or_default(),
            "state_applied": state_applied,
            "parameters_applied": parameters_applied,
            "project_generation": self.project_generation(),
            "audio_generation": self.audio_config_generation(),
        })
        .to_string()
    }

    /// Relinks every missing placeholder, one at a time, through
    /// [`Self::relink_missing_plugin_json`] (exact hash first, portable
    /// identity second — see its docs). Each outcome is reported
    /// per-plugin in `results` with the same `code`/`match_kind` the
    /// single relink produced, so a partial run honestly names which
    /// slots relinked and which refused (and why); a refusal never
    /// stops later slots from being attempted. Successful swaps keep
    /// their slot index, so the snapshot of targets taken here stays
    /// valid across iterations. This method deliberately does not hold
    /// the project-transaction lock itself: the per-plugin call takes
    /// it (the mutex is not reentrant).
    pub fn relink_all_missing_plugin_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({
                "ok": false,
                "code": "engine_unavailable",
                "retryable": true,
                "total": 0,
                "relinked": 0,
                "refused": 0,
                "results": [],
                "project_generation": self.project_generation(),
                "audio_generation": self.audio_config_generation(),
            })
            .to_string();
        };
        let host = crate::audio_engine_delegate_ext::host(engine);
        let slots = crate::plugin_sandbox_maintenance::sandbox_slots(host);
        let targets: Vec<(u32, u32)> =
            crate::project::active_missing_plugin_placeholders(host as usize)
                .into_iter()
                .filter(|entry| {
                    slots.iter().any(|slot| {
                        slot.track_id == entry.track_id
                            && slot.plugin_index == entry.slot
                            && slot.path == entry.placeholder_path
                    })
                })
                .map(|entry| (entry.track_id, entry.slot))
                .collect();
        let mut results: Vec<serde_json::Value> = Vec::new();
        let mut relinked = 0usize;
        for (track_id, slot) in targets {
            let raw = self.relink_missing_plugin_json(track_id, slot);
            let value: serde_json::Value = serde_json::from_str(&raw).unwrap_or_else(|_| {
                serde_json::json!({
                    "ok": false,
                    "code": "invalid_engine_response",
                    "track_id": track_id,
                    "slot": slot,
                })
            });
            let code = value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            // `relink_state_rejected` swapped the placeholder in with a
            // refused state blob: relinked, not refused (the single
            // relink's `ok` is false there by design).
            let succeeded = matches!(code.as_str(), "relinked" | "relink_state_rejected");
            if succeeded {
                relinked += 1;
            }
            results.push(relink_all_result_entry(track_id, slot, succeeded, &value));
        }
        let total = results.len();
        let refused = total - relinked;
        serde_json::json!({
            "ok": refused == 0,
            "code": if refused == 0 { "relink_all_complete" } else { "relink_all_partial" },
            "total": total,
            "relinked": relinked,
            "refused": refused,
            "results": results,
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
}
