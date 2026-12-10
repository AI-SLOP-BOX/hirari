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

/// Sorted, deduplicated exact-hash relink candidates: every non-quarantined
/// catalog row whose `binary_hash` equals `stored_hash`, plus the stored
/// path itself when the binary currently at that path hashes to
/// `stored_hash` (`stored_path_hash_matches`, computed by the caller via
/// the shared `binary_hash_for_path`) and is not quarantined
/// (`stored_path_quarantined` — the caller folds the catalog quarantine
/// store's hash check and path check into this one flag; see the call
/// site). The stored path receives exactly the catalog rows' quarantine
/// gate: a quarantined binary at the stored path is never a candidate,
/// even though its hash matches (round-19 C-R1). An empty `stored_hash`
/// yields no candidates (the caller then falls through to the portable
/// stage), matching the pre-existing guard.
fn hash_relink_candidate_paths(
    catalog: &[crate::plugin_catalog::InstalledPlugin],
    stored_path: &str,
    stored_hash: &str,
    stored_path_hash_matches: bool,
    stored_path_quarantined: bool,
) -> Vec<String> {
    if stored_hash.is_empty() {
        return Vec::new();
    }
    let mut paths: Vec<String> = catalog
        .iter()
        .filter(|plugin| plugin.binary_hash == stored_hash && !plugin.quarantined)
        .map(|plugin| plugin.path.clone())
        .collect();
    if stored_path_hash_matches
        && !stored_path_quarantined
        && !paths.iter().any(|path| path == stored_path)
    {
        paths.push(stored_path.to_owned());
    }
    paths.sort();
    paths.dedup();
    paths
}

/// The move that returns a just-appended placeholder to `slot`, or `None`
/// when no move may (or need) run. `count_after_append` is the chain
/// length after the append, so the placeholder sits at index
/// `count_after_append - 1` (append semantics of
/// `add_sandboxed_plugin_silent`). A move is required exactly when that
/// index differs from `slot`:
///
/// - second-from-last slot: appended index is `slot + 1`, so the move
///   `(slot + 1, slot)` must run;
/// - last slot: appended index already equals `slot`, no move runs —
///   the engine rejects `move_plugin(x, x)` outright
///   (`hirari_plugin_edit_move` returns false for `from == to`), so a
///   `count >= slot + 1` guard would attempt that rejected move and
///   still skip the bypass restore; `appended != slot` is the exact
///   condition `move_plugin(from, to)` (remove-then-insert) is both
///   defined and needed for.
///
/// Round-19 C-R2: the previous guard compared the *count* with
/// `> slot + 1` and reported `placeholder_restored: true` on append
/// success alone. That skipped the bypass restore in the last-slot
/// case and, worse, reported a restored placeholder when the move
/// itself failed — leaving the placeholder at the end of the chain,
/// filtered out of `missing_plugins_json`, and un-retryable
/// (`relink_placeholder_not_at_slot`).
fn placeholder_restore_move(count_after_append: u32, slot: u32) -> Option<(u32, u32)> {
    let appended_index = count_after_append.checked_sub(1)?;
    (appended_index != slot).then_some((appended_index, slot))
}

/// Re-appends a missing placeholder (silently, as the loader does) and
/// returns it to `slot`, re-applying the forced bypass the loader gave
/// it. Returns `true` only when the placeholder is verified back at the
/// slot afterwards (same sandbox-slot identity `missing_plugins_json`
/// and the relink entry check use), so `placeholder_restored` /
/// `placeholder_intact` never claim a slot the graph does not hold.
/// The missing-placeholder registry entry is deliberately untouched
/// here: only a successful relink consumes it, so a failed restore
/// still retains the stored identity/state for a later retry once the
/// slot question is resolved.
fn restore_missing_placeholder_at_slot(
    core: &HirariCore,
    host: *mut std::ffi::c_void,
    track_id: u32,
    slot: u32,
    placeholder_path: &str,
) -> bool {
    if !core.add_sandboxed_plugin_silent(track_id, placeholder_path) {
        return false;
    }
    let count_after_append = plugin_chain_count(host, track_id);
    if let Some((from_index, to_index)) = placeholder_restore_move(count_after_append, slot) {
        if !core.move_plugin(track_id, from_index, to_index) {
            return false;
        }
    }
    let _ = core.set_plugin_bypass(track_id, slot, true);
    crate::plugin_sandbox_maintenance::sandbox_slots(host)
        .iter()
        .any(|existing| {
            existing.track_id == track_id
                && existing.plugin_index == slot
                && existing.path == placeholder_path
        })
}

/// One `relink_all_missing_plugin_json` result row, mirroring the single
/// relink response shape. Additive round-19 fields: `parameters_applied`
/// threaded from the per-slot single relink (the single success response
/// carries the count; refusals, which never applied parameters, carry
/// `null` here exactly like `state_applied`), and `placeholder_restored`
/// passthrough so a batch move/insert failure reports the same restore
/// honesty as the single relink. Existing card consumers read `code` /
/// `match_kind` / `matches` and ignore unknown fields.
fn relink_all_result_entry(
    track_id: u32,
    slot: u32,
    succeeded: bool,
    value: &serde_json::Value,
) -> serde_json::Value {
    let code = value
        .get("code")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let previous_path = value
        .get("previous_path")
        .or_else(|| value.get("path"))
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    serde_json::json!({
        "track_id": track_id,
        "slot": slot,
        "ok": succeeded,
        "code": code,
        "match_kind": value.get("match_kind").cloned().unwrap_or(serde_json::Value::Null),
        "previous_path": previous_path,
        "new_path": value.get("new_path").cloned().unwrap_or(serde_json::Value::Null),
        "new_binary_hash": value.get("new_binary_hash").cloned().unwrap_or(serde_json::Value::Null),
        "matches": value.get("matches").cloned().unwrap_or(serde_json::json!(0)),
        "candidate_paths": value.get("candidate_paths").cloned().unwrap_or(serde_json::json!([])),
        "state_applied": value.get("state_applied").cloned().unwrap_or(serde_json::Value::Null),
        "parameters_applied": value.get("parameters_applied").cloned().unwrap_or(serde_json::Value::Null),
        "placeholder_restored": value.get("placeholder_restored").cloned().unwrap_or(serde_json::Value::Null),
    })
}

// --- Portable (cross-OS) relink identity ---------------------------------
//
// A project saved on macOS stores the Mach-O bundle's content hash; the
// Linux build of the same plug-in (ELF `.so` inside the `.vst3` bundle,
// or a flat `.clap`) can never hash to it, so the exact-hash relink stage
// necessarily misses cross-OS. The portable identity below is the subset
// of catalog metadata that exists on BOTH sides without inventing
// anything:
//
// - name: the catalog derives `InstalledPlugin::name` from the bundle
//   file stem, and a save derives the stored `plugin_id` the same way,
//   so the stored path's stem is the same name on either OS. It is
//   compared under the catalog's own normalization (ASCII alphanumerics
//   lowercased, everything else dropped — `normalized` in the catalog
//   crate), so `Foo Bar.vst3` and `FooBar.vst3` agree while genuinely
//   different stems do not.
// - format: the extension classification both sides already use
//   (`vst3` / `clap` / `au` for `.component`), spelled as the catalog
//   spells it. Cross-format substitution (a saved AU matched to a VST3
//   build) is refused: the state blob and component identity belong to
//   the saved format.
// - vendor: compared only when BOTH sides actually report one. The
//   placeholder record persists the stored vendor/version when the
//   save reported one (legacy saves record none), but the
//   filesystem-only catalog scan leaves candidate `vendor` empty
//   (only a worker probe fills it), so in production relink the vendor
//   component is normally one-sided (stored only) and does not
//   discriminate: two same-name+format builds from different vendors
//   stay ambiguous and are refused rather than guessed between. (The
//   relink registration below must therefore never assert a stored
//   vendor onto a portable candidate the probe did not verify —
//   round-23 P2#4.)
// - version / architecture / bitness: deliberately absent. None is
//   persisted per placeholder in a form comparable across OSes (the
//   saved `architecture` is the saving host's, and a different-OS build
//   of the same plug-in version still differs), so requiring them
//   would defeat the fallback's purpose.

/// One side's portable identity: normalized name + format, plus the
/// vendor key when that side genuinely reports a vendor.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PortablePluginIdentity {
    /// Bundle stem as written (diagnostics only; matching uses `name_key`).
    name: String,
    name_key: String,
    /// Catalog spelling: `clap` / `vst3` / `au`.
    format: String,
    vendor_key: Option<String>,
}

/// The catalog's name normalization, mirrored exactly: ASCII
/// alphanumerics kept, lowercased, everything else dropped.
fn portable_name_key(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Last path segment, splitting on both separators so a Windows-saved
/// path still reads correctly on a POSIX host (and vice versa).
fn portable_last_segment(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The bundle stem of `path` (last segment minus its final extension).
fn portable_path_stem(path: &str) -> &str {
    let segment = portable_last_segment(path);
    match segment.rfind('.') {
        // A leading dot is an extension-only segment (".vst3"): no stem.
        Some(0) => "",
        None => segment,
        Some(index) => &segment[..index],
    }
}

/// Format of a stored/candidate path by extension, in catalog spelling.
/// Manual segment parsing (not `Path::extension`) so a path saved on
/// another OS still classifies on this host.
fn portable_format_for_path(path: &str) -> Option<String> {
    let segment = portable_last_segment(path);
    let (_, extension) = segment.rsplit_once('.')?;
    if extension.eq_ignore_ascii_case("vst3") {
        Some("vst3".to_owned())
    } else if extension.eq_ignore_ascii_case("clap") {
        Some("clap".to_owned())
    } else if extension.eq_ignore_ascii_case("component") {
        Some("au".to_owned())
    } else {
        None
    }
}

/// Normalized vendor key, or `None` when the vendor is unreported
/// (empty/blank) or carries the registry's `unknown` sentinel — an
/// unreported vendor must never compare equal to (or against) a real one.
fn portable_vendor_key(vendor: &str) -> Option<String> {
    let key = portable_name_key(vendor);
    (!key.is_empty() && key != "unknown").then_some(key)
}

/// Portable identity of a stored (missing) plug-in from its persisted
/// path/id. `None` when no format can be derived from the stored path
/// (the format is never guessed from the id) or the name normalizes to
/// empty.
fn portable_identity_for_stored_path(
    stored_path: &str,
    plugin_id: &str,
) -> Option<PortablePluginIdentity> {
    portable_identity_for_stored_path_with_vendor(stored_path, plugin_id, None)
}

/// [`portable_identity_for_stored_path`] with a caller-known vendor.
/// Production relink passes the placeholder's persisted vendor
/// (`entry.vendor`, `None` only for legacy saves that recorded none),
/// so a reported vendor discriminates same-name candidates whenever
/// the candidate side reports one too.
fn portable_identity_for_stored_path_with_vendor(
    stored_path: &str,
    plugin_id: &str,
    vendor: Option<&str>,
) -> Option<PortablePluginIdentity> {
    let format = portable_format_for_path(stored_path)?;
    let stem = portable_path_stem(stored_path);
    let name = if stem.trim().is_empty() {
        plugin_id.trim()
    } else {
        stem
    };
    let name_key = portable_name_key(name);
    if name_key.is_empty() {
        return None;
    }
    Some(PortablePluginIdentity {
        name: name.to_owned(),
        name_key,
        format,
        vendor_key: vendor.and_then(portable_vendor_key),
    })
}

/// Portable identity of one catalog candidate. The catalog `name` is
/// already the bundle stem; a blank name falls back to its path stem.
/// `None` for formats outside the catalog's set or an empty name key.
fn portable_identity_for_candidate(
    plugin: &crate::plugin_catalog::InstalledPlugin,
) -> Option<PortablePluginIdentity> {
    let format = plugin.format.trim().to_ascii_lowercase();
    if !matches!(format.as_str(), "clap" | "vst3" | "au") {
        return None;
    }
    let name = if plugin.name.trim().is_empty() {
        portable_path_stem(&plugin.path)
    } else {
        plugin.name.trim()
    };
    let name_key = portable_name_key(name);
    if name_key.is_empty() {
        return None;
    }
    Some(PortablePluginIdentity {
        name: name.to_owned(),
        name_key,
        format,
        vendor_key: portable_vendor_key(&plugin.vendor),
    })
}

/// Name+format must match exactly; vendor must match when both sides
/// report one (a one-sided vendor never blocks: it is unreported, not
/// evidence of a different plug-in).
fn portable_identity_matches(
    stored: &PortablePluginIdentity,
    candidate: &PortablePluginIdentity,
) -> bool {
    stored.name_key == candidate.name_key
        && stored.format == candidate.format
        && match (&stored.vendor_key, &candidate.vendor_key) {
            (Some(stored_vendor), Some(candidate_vendor)) => stored_vendor == candidate_vendor,
            _ => true,
        }
}

/// Sorted, deduplicated paths of the non-quarantined catalog entries
/// whose portable identity matches `stored`. The caller decides:
/// exactly one path relinks, zero refuses `relink_no_match`, several
/// refuse `relink_ambiguous` with this list — never a silent pick.
fn portable_relink_candidate_paths(
    stored: &PortablePluginIdentity,
    catalog: &[crate::plugin_catalog::InstalledPlugin],
) -> Vec<String> {
    let mut paths: Vec<String> = catalog
        .iter()
        .filter(|plugin| !plugin.quarantined)
        .filter_map(|plugin| {
            let candidate = portable_identity_for_candidate(plugin)?;
            portable_identity_matches(stored, &candidate).then(|| plugin.path.clone())
        })
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Cleans one relink binary hash for equality/binding, mirroring
/// `clean_plugin_probe_binary_hash` in the contracts crate (trimmed,
/// lowercased; blank/oversize/control-carrying is absent).
fn clean_relink_binary_hash(value: &str) -> Option<String> {
    let text = value.trim();
    (!text.is_empty()
        && text.len() <= 256
        && !text.chars().any(|character| character.is_control()))
    .then(|| text.to_ascii_lowercase())
}

/// Registers the descriptor identity (vendor/version) of a successful
/// relink candidate under the candidate path, so the save-time stamp
/// (`stamp_plugin_probe_identities`, keyed by bundle path) finds it on
/// the next save.
///
/// Round-21 P2#3: the relink insert (`add_sandboxed_plugin`) performs
/// admission+insert only — unlike the named-insert/diagnostic paths it
/// never probes, so nothing registered the candidate's identity; load
/// had seeded the registry only under the *stored* path. After a
/// portable relink to a new path the placeholder (the stamp's other
/// source) is removed, the stamp lookup for the new path missed, and
/// the resaved instance carried `vendor: None` — losing the very
/// discrimination a later cross-OS relink needs (it would then accept
/// a different-vendor build one-sided).
///
/// Round-23 P2#3+P2#4 (batch 334): the round-21 registration was
/// hash-blind and its carryover premise was vacuous in production.
/// The portable matcher never compares vendor (the filesystem scan
/// leaves candidate vendor empty), so "the match decision asserted
/// the vendor" asserted nothing: a unique same-name+format
/// different-vendor candidate whose probe fails (or AU, which
/// reports no vendor) inherited the stored vendor under the
/// candidate path bound to the candidate hash, and the resave
/// persisted the wrong vendor permanently. Symmetrically, the
/// same-path branch assumed hash-stage byte-identity but also fired
/// for portable-stage same-path candidates (binary replaced in
/// place, hash changed): with no newer probe it left the load-seeded
/// `H_old` binding in place (stamp miss, vendor dropped), and with a
/// probe already run it legacy-merged placeholder values over the
/// `H_new`-bound probed truth (stamp hit, stale vendor persisted
/// onto the new binary). Exact decision table (`byte_identical` =
/// `match_kind == "binary_hash"` with a non-empty candidate hash
/// equal to the stored hash — hash equality proves byte-identity;
/// every registration is hash-bound to `candidate_binary_hash` via
/// `register_plugin_probe_identity_with_hash`, never the legacy
/// hash-less form):
///
/// | # | condition | registration |
/// |---|---|---|
/// | 1 | `candidate == entry.stored_path` and byte-identical | placeholder vendor+version, hash-bound; no probe |
/// | 2 | catalog row reports a vendor | catalog vendor+version, hash-bound; no probe |
/// | 3 | probe reports a vendor (hash-aware lookup at the candidate path hits) | probed vendor+version win, (re)bound to candidate hash |
/// | 4 | probe reports no vendor and byte-identical (moved copy found by the hash stage) | stored vendor carried (vendor only), hash-bound |
/// | 5 | otherwise — portable different-path, or same-path with a replaced binary (hash differs), probe reporting no vendor or unavailable | NO stored-vendor carry: hash-only registration (binds candidate hash; clears stale fields on hash change) — or nothing when the candidate hash is empty |
///
/// Row 5 is the P2#4 fix: a portable match judged only name+format
/// (candidate vendor unreported in production), so it carries no
/// evidence about the candidate's vendor; asserting the stored
/// vendor would fabricate identity. Row 4 keeps the carry only
/// where the hash stage proved byte-identity. A same-path candidate
/// whose hash differs is NOT row 1: it falls through to rows 2/3/5
/// exactly like a portable candidate (P2#3). The row-3 lookup is
/// hash-aware so a load-seeded `H_old` entry at the candidate path
/// is never mistaken for probe truth, and a probe that already ran
/// (registered `H_new` truth) is preserved rather than overwritten
/// by placeholder values. Version is not carried in rows 4/5: the
/// portable matcher never compares version; row 4's vendor-only
/// carry preserves the pre-existing hash-stage behavior. A
/// failing/empty probe never fails the relink: registration is
/// best-effort identity bookkeeping after the committed swap.
fn register_relinked_plugin_identity(
    entry: &crate::project::MissingPluginPlaceholder,
    candidate: &str,
    candidate_binary_hash: &str,
    match_kind: &str,
    catalog_vendor: &str,
    catalog_version: &str,
    probe: impl FnOnce(&str),
) {
    let clean = crate::project_contracts::clean_plugin_probe_identity_text;
    let placeholder_vendor = entry.vendor.as_deref().and_then(clean);
    let placeholder_version = clean(&entry.plugin_version).unwrap_or_default();
    let candidate_hash = clean_relink_binary_hash(candidate_binary_hash);
    let stored_hash = clean_relink_binary_hash(&entry.binary_hash);
    let byte_identical = match_kind == "binary_hash"
        && candidate_hash.is_some()
        && candidate_hash == stored_hash;
    let hash_binding = candidate_hash.as_deref();
    let register = |vendor: Option<&str>, version: &str| {
        crate::project_contracts::register_plugin_probe_identity_with_hash(
            candidate,
            vendor,
            version,
            hash_binding,
        );
    };
    // Row 1: same-path byte-identical (hash equality proves identity).
    if candidate == entry.stored_path && byte_identical {
        register(placeholder_vendor.as_deref(), &placeholder_version);
        return;
    }
    // Row 2: catalog-reported vendor wins without probing.
    if let Some(vendor) = clean(catalog_vendor) {
        let version = clean(catalog_version).unwrap_or_default();
        register(Some(vendor.as_str()), &version);
        return;
    }
    // Row 3: probe the candidate first; a probe-reported vendor is
    // the candidate binary's own truth. The lookup is hash-aware so a
    // stale load-seeded entry bound to the old hash cannot masquerade
    // as probe truth, and an already-run probe's truth survives.
    probe(candidate);
    if let Some(probed) =
        crate::project_contracts::plugin_probe_identity_for_path_and_hash(candidate, hash_binding)
    {
        if let Some(vendor) = probed.vendor.as_deref() {
            register(Some(vendor), &probed.version);
            return;
        }
    }
    // Row 4: byte-identical moved copy (hash stage) — carry vendor only.
    if byte_identical {
        register(placeholder_vendor.as_deref(), "");
        return;
    }
    // Row 5: no carry. Hash-only binding (or nothing when the
    // candidate hash is empty, per the contracts no-op rule).
    register(None, "");
}

#[cfg(test)]
mod portable_relink_identity_tests {
    use super::*;

    fn candidate(
        name: &str,
        format: &str,
        path: &str,
        binary_hash: &str,
    ) -> crate::plugin_catalog::InstalledPlugin {
        crate::plugin_catalog::InstalledPlugin {
            id: format!("{name}.{format}.test"),
            name: name.to_owned(),
            format: format.to_owned(),
            path: path.to_owned(),
            installed: true,
            sandboxed: true,
            capability: "sandbox-ready".to_owned(),
            binary_hash: binary_hash.to_owned(),
            binary_bytes: 42,
            modified_unix_seconds: 1,
            quarantined: false,
            tags: vec![format.to_owned()],
            favorite: false,
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        }
    }

    #[test]
    fn portable_identity_matches_the_same_plugin_across_os_and_arch() {
        // Saved on macOS (bundle path, Mach-O hash, arm64 host arch in
        // the project); installed on Linux as a different-content
        // bundle. Name+format agree, hash/arch/version do not — the
        // portable stage must still find exactly this candidate.
        let stored = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            "FooSynth",
        )
        .expect("a .vst3 stored path yields a portable identity");
        assert_eq!(stored.name, "FooSynth");
        assert_eq!(stored.format, "vst3");

        let linux_build = candidate(
            "FooSynth",
            "vst3",
            "/usr/lib/vst3/FooSynth.vst3",
            &"11".repeat(32),
        );
        let mut probed = linux_build.clone();
        probed.architecture = "x86_64".to_owned();
        probed.bitness = 64;
        probed.version = "2.4.1".to_owned();
        let catalog = vec![probed];
        assert_eq!(
            portable_relink_candidate_paths(&stored, &catalog),
            vec!["/usr/lib/vst3/FooSynth.vst3".to_owned()],
            "different hash/arch/version/bundle location must not block the portable match"
        );
    }

    #[test]
    fn portable_identity_refuses_a_same_name_plugin_from_a_different_vendor() {
        // Both sides report a vendor and they disagree: the candidate
        // is a genuinely different plug-in that happens to share the
        // bundle name, so it must not match.
        let stored = portable_identity_for_stored_path_with_vendor(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            "FooSynth",
            Some("Acme Audio"),
        )
        .expect("stored identity with vendor");
        let mut other_vendor = candidate(
            "FooSynth",
            "vst3",
            "/usr/lib/vst3/FooSynth.vst3",
            &"22".repeat(32),
        );
        other_vendor.vendor = "OtherWorks".to_owned();
        assert_eq!(
            portable_relink_candidate_paths(&stored, &[other_vendor]),
            Vec::<String>::new(),
            "a reported vendor mismatch must refuse the candidate"
        );

        // Same vendor (modulo case/punctuation normalization) matches.
        let mut same_vendor = candidate(
            "FooSynth",
            "vst3",
            "/home/user/.vst3/FooSynth.vst3",
            &"33".repeat(32),
        );
        same_vendor.vendor = "acme-audio".to_owned();
        assert_eq!(
            portable_relink_candidate_paths(&stored, &[same_vendor]),
            vec!["/home/user/.vst3/FooSynth.vst3".to_owned()]
        );
    }

    #[test]
    fn portable_identity_does_not_block_on_a_one_sided_vendor() {
        // The filesystem scan leaves candidate vendor empty (unreported,
        // not a different vendor), so a stored vendor alone cannot
        // refuse the only name+format candidate; the registry's
        // `unknown` sentinel is likewise unreported.
        let stored = portable_identity_for_stored_path_with_vendor(
            "/Library/Audio/Plug-Ins/CLAP/BarFx.clap",
            "BarFx",
            Some("Acme Audio"),
        )
        .expect("stored identity with vendor");
        let unreported = candidate(
            "BarFx",
            "clap",
            "/usr/lib/clap/BarFx.clap",
            &"44".repeat(32),
        );
        let mut sentinel = unreported.clone();
        sentinel.vendor = "unknown".to_owned();
        sentinel.path = "/home/user/.clap/BarFx.clap".to_owned();
        assert_eq!(
            portable_relink_candidate_paths(&stored, &[unreported, sentinel]),
            vec![
                "/home/user/.clap/BarFx.clap".to_owned(),
                "/usr/lib/clap/BarFx.clap".to_owned(),
            ],
            "unreported vendors match, and two such candidates stay visible as ambiguous"
        );
    }

    #[test]
    fn portable_identity_reports_ambiguity_instead_of_picking() {
        let stored = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            "FooSynth",
        )
        .expect("stored identity");
        let catalog = vec![
            candidate(
                "FooSynth",
                "vst3",
                "/usr/lib/vst3/FooSynth.vst3",
                &"55".repeat(32),
            ),
            candidate(
                "FooSynth",
                "vst3",
                "/opt/plugins/FooSynth.vst3",
                &"66".repeat(32),
            ),
            candidate(
                "OtherFx",
                "vst3",
                "/usr/lib/vst3/OtherFx.vst3",
                &"77".repeat(32),
            ),
        ];
        assert_eq!(
            portable_relink_candidate_paths(&stored, &catalog),
            vec![
                "/opt/plugins/FooSynth.vst3".to_owned(),
                "/usr/lib/vst3/FooSynth.vst3".to_owned(),
            ],
            "every same name+format candidate is reported (sorted) so the caller can refuse ambiguous"
        );
    }

    #[test]
    fn portable_identity_requires_the_same_format() {
        // A saved AU (.component) must not substitute a VST3/CLAP build
        // of the same stem, and a saved VST3 must not take the CLAP.
        let stored_au = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/Components/FooSynth.component",
            "FooSynth",
        )
        .expect("AU stored identity");
        assert_eq!(stored_au.format, "au");
        let catalog = vec![
            candidate(
                "FooSynth",
                "vst3",
                "/usr/lib/vst3/FooSynth.vst3",
                &"55".repeat(32),
            ),
            candidate(
                "FooSynth",
                "clap",
                "/usr/lib/clap/FooSynth.clap",
                &"66".repeat(32),
            ),
        ];
        assert_eq!(
            portable_relink_candidate_paths(&stored_au, &catalog),
            Vec::<String>::new(),
            "cross-format builds never portable-match"
        );
    }

    #[test]
    fn portable_identity_uses_catalog_name_normalization() {
        // Spaces/punctuation/case in the saved bundle stem normalize
        // exactly like catalog names do.
        let stored = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/VST3/Foo Bar (FX).vst3",
            "Foo Bar (FX)",
        )
        .expect("stored identity");
        let catalog = vec![candidate(
            "FooBarFX",
            "vst3",
            "/usr/lib/vst3/FooBarFX.vst3",
            &"88".repeat(32),
        )];
        assert_eq!(
            portable_relink_candidate_paths(&stored, &catalog),
            vec!["/usr/lib/vst3/FooBarFX.vst3".to_owned()]
        );
        assert_eq!(portable_name_key("Foo Bar (FX)"), "foobarfx");
    }

    #[test]
    fn portable_identity_skips_quarantined_candidates() {
        let stored = portable_identity_for_stored_path(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            "FooSynth",
        )
        .expect("stored identity");
        let mut quarantined = candidate(
            "FooSynth",
            "vst3",
            "/usr/lib/vst3/FooSynth.vst3",
            &"99".repeat(32),
        );
        quarantined.quarantined = true;
        assert_eq!(
            portable_relink_candidate_paths(&stored, &[quarantined]),
            Vec::<String>::new(),
            "a quarantined binary is never a relink target"
        );
    }

    #[test]
    fn portable_identity_is_none_without_a_derivable_format_or_name() {
        assert_eq!(
            portable_identity_for_stored_path("/opt/plugins/Foo.so", "Foo.so"),
            None,
            "an unclassified extension yields no portable identity (never guessed)"
        );
        assert_eq!(
            portable_identity_for_stored_path("", "FooSynth"),
            None,
            "no stored path means no derivable format"
        );
        assert_eq!(
            portable_identity_for_stored_path("/Library/Audio/Plug-Ins/VST3/.vst3", ""),
            None,
            "an empty normalized name yields no identity"
        );
    }

    #[test]
    fn portable_identity_reads_windows_saved_paths_on_any_host() {
        // A project saved on Windows carries backslash paths; the stem
        // and format must still derive when opened elsewhere.
        let stored = portable_identity_for_stored_path(
            r"C:\Program Files\Steinberg\VST3\WinFx.vst3",
            "WinFx",
        )
        .expect("windows-saved identity");
        assert_eq!(stored.name, "WinFx");
        assert_eq!(stored.format, "vst3");
        let catalog = vec![candidate(
            "WinFx",
            "vst3",
            "/usr/lib/vst3/WinFx.vst3",
            &"aa".repeat(32),
        )];
        assert_eq!(
            portable_relink_candidate_paths(&stored, &catalog),
            vec!["/usr/lib/vst3/WinFx.vst3".to_owned()]
        );
    }
}

// --- Round-19 relink hardening (C-R1 / C-R2 / move-failure / parameters) ---
//
// The engine-touching production paths compose the pure helpers above
// (`hash_relink_candidate_paths`, `placeholder_restore_move`,
// `relink_all_result_entry`) with `add_sandboxed_plugin*` /
// `move_plugin` / `remove_plugin`. There is no move-failure fault seam
// in the engine (`move_plugin` is only reachable-false via the rejected
// `from == to` and out-of-range indexes, both excluded before the call
// site), and the quarantine store is process-global, so the restore /
// move-failure sequences are exercised here as exact remove-then-insert
// chain simulations (the engine move's documented semantics) driven by
// the production helpers, with the production quarantine flags passed
// in explicitly. Engine-level relink coverage stays in
// `lib_tests_project_roundtrip.rs` (missing / hash / no-match cases).
#[cfg(test)]
mod relink_hardening_tests {
    use super::*;

    fn candidate(path: &str, binary_hash: &str, quarantined: bool) -> crate::plugin_catalog::InstalledPlugin {
        crate::plugin_catalog::InstalledPlugin {
            id: "test.plugin".to_owned(),
            name: "test".to_owned(),
            format: "vst3".to_owned(),
            path: path.to_owned(),
            installed: true,
            sandboxed: true,
            capability: "sandbox-ready".to_owned(),
            binary_hash: binary_hash.to_owned(),
            binary_bytes: 42,
            modified_unix_seconds: 1,
            quarantined,
            tags: vec!["vst3".to_owned()],
            favorite: false,
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        }
    }

    /// Engine `move_plugin` semantics: remove at `from`, insert at `to`.
    fn apply_move(chain: &mut Vec<&'static str>, from: usize, to: usize) {
        let moved = chain.remove(from);
        chain.insert(to, moved);
    }

    #[test]
    fn hash_candidates_exclude_a_quarantined_stored_path_even_when_its_hash_matches() {
        // C-R1 regression: the binary at the stored path hashes to the
        // stored hash but is quarantined. It must not be a candidate —
        // not when it is the only match (hash stage then refuses via
        // the portable/no-match path, placeholder intact), and not as a
        // second, ambiguity-inflating entry next to a valid moved copy.
        let hash = "ab".repeat(32);
        let stored_path = "/opt/plugins/FooSynth.vst3";
        let quarantined_at_stored = candidate(stored_path, &hash, true);

        assert_eq!(
            hash_relink_candidate_paths(
                &[quarantined_at_stored.clone()],
                stored_path,
                &hash,
                true,
                true,
            ),
            Vec::<String>::new(),
            "a quarantined binary at the stored path is never pushed as a candidate"
        );

        let moved_valid = candidate("/moved/FooSynth.vst3", &hash, false);
        assert_eq!(
            hash_relink_candidate_paths(
                &[quarantined_at_stored, moved_valid],
                stored_path,
                &hash,
                true,
                true,
            ),
            vec!["/moved/FooSynth.vst3".to_owned()],
            "excluding the quarantined stored path must not block a valid byte-identical copy elsewhere"
        );
    }

    #[test]
    fn hash_candidates_include_a_clean_stored_path_when_its_hash_matches() {
        let hash = "cd".repeat(32);
        let stored_path = "/opt/plugins/FooSynth.vst3";
        // Not in the catalog at all (unscanned root): the stored path is
        // still a candidate on hash match, as before.
        assert_eq!(
            hash_relink_candidate_paths(&[], stored_path, &hash, true, false),
            vec![stored_path.to_owned()]
        );
        // Hash mismatch at the stored path: never a candidate.
        assert_eq!(
            hash_relink_candidate_paths(&[], stored_path, &hash, false, false),
            Vec::<String>::new()
        );
        // Empty stored hash: no hash-stage candidates (portable fallback era).
        assert_eq!(
            hash_relink_candidate_paths(&[], stored_path, "", true, false),
            Vec::<String>::new()
        );
    }

    #[test]
    fn second_last_placeholder_restores_to_its_slot_after_insert_failure() {
        // Chain [A, B, P(slot 2), C]: remove P, candidate insert fails,
        // placeholder re-appended at the end (index 3), then the restore
        // move must run — appended index slot+1 differs from slot.
        let slot = 2usize;
        let mut chain = vec!["A", "B", "P", "C"];
        chain.remove(slot);
        chain.push("P");
        assert_eq!(chain, vec!["A", "B", "C", "P"]);
        let (from, to) = placeholder_restore_move(chain.len() as u32, slot as u32)
            .expect("second-from-last restore must move the appended placeholder");
        assert_eq!((from, to), (3, 2));
        apply_move(&mut chain, from as usize, to as usize);
        assert_eq!(
            chain,
            vec!["A", "B", "P", "C"],
            "placeholder back at its slot: missing_plugins_json sees it and a retry is accepted"
        );
        assert_eq!(chain[slot], "P");
    }

    #[test]
    fn placeholder_restore_move_is_exact_for_every_slot() {
        // Exhaustive: for every chain length and slot, remove + append +
        // production move decision restores the original order. The last
        // slot needs no move (appended index == slot; the engine rejects
        // move(x, x)); every other slot moves exactly once from the end.
        for count in 1..=6u32 {
            for slot in 0..count {
                let mut chain: Vec<&'static str> = if count == 1 {
                    vec!["P"]
                } else if slot == 0 {
                    let mut names = vec!["P"];
                    names.extend(["A", "B", "C", "D", "E"].into_iter().take((count - 1) as usize));
                    names
                } else {
                    let mut names: Vec<&'static str> =
                        ["A", "B", "C", "D", "E"].into_iter().take((slot) as usize).collect();
                    names.push("P");
                    names.extend(["F", "G", "H", "I", "J"].into_iter().take((count - 1 - slot) as usize));
                    names
                };
                let original = chain.clone();
                chain.remove(slot as usize);
                chain.push("P");
                match placeholder_restore_move(chain.len() as u32, slot) {
                    Some((from, to)) => {
                        assert_eq!(to, slot, "count {count} slot {slot}");
                        assert_eq!(from as usize, chain.len() - 1, "count {count} slot {slot}");
                        apply_move(&mut chain, from as usize, to as usize);
                    }
                    None => {
                        assert_eq!(
                            slot,
                            count - 1,
                            "only the last slot may skip the move (count {count} slot {slot})"
                        );
                    }
                }
                assert_eq!(chain, original, "count {count} slot {slot} must round-trip");
                assert_eq!(chain[slot as usize], "P");
            }
        }
        assert_eq!(placeholder_restore_move(0, 0), None, "empty chain: no move");
    }

    #[test]
    fn move_failure_restore_sequence_restores_the_original_chain() {
        // Candidate appended at the end, move to the slot fails (simulated:
        // no engine fault seam exists). The production restore sequence —
        // remove the candidate at its appended index, re-append the
        // placeholder, apply `placeholder_restore_move` — must reproduce
        // the original chain, which is what makes
        // `placeholder_intact: true` honest and a retry possible.
        let slot = 1usize;
        let original = vec!["A", "P", "B"];
        let mut chain = original.clone();
        chain.remove(slot); // placeholder removed for the swap
        chain.push("X"); // candidate appended; move(X -> slot) fails: no-op
        let candidate_index = chain.len() - 1;
        chain.remove(candidate_index);
        chain.push("P");
        let (from, to) = placeholder_restore_move(chain.len() as u32, slot as u32)
            .expect("move-failure restore must move the placeholder back");
        apply_move(&mut chain, from as usize, to as usize);
        assert_eq!(chain, original, "graph restored exactly after a failed move");
    }

    #[test]
    fn relink_all_entry_carries_parameters_applied_from_single_relink() {
        let single_ok = serde_json::json!({
            "ok": true,
            "code": "relinked",
            "track_id": 7,
            "slot": 2,
            "previous_path": "/old/Foo.vst3",
            "new_path": "/new/Foo.vst3",
            "new_binary_hash": "ef".repeat(32),
            "match_kind": "binary_hash",
            "state_applied": true,
            "parameters_applied": 3,
        });
        let entry = relink_all_result_entry(7, 2, true, &single_ok);
        assert_eq!(entry["parameters_applied"], 3, "per-slot count threaded through: {entry}");
        assert_eq!(entry["ok"], true);
        assert_eq!(entry["code"], "relinked");

        // Refusals never applied parameters: null (mirroring state_applied),
        // never a fabricated 0 that looks like a successful no-param relink.
        let single_refused = serde_json::json!({
            "ok": false,
            "code": "relink_move_failed",
            "track_id": 7,
            "slot": 2,
            "new_path": "/new/Foo.vst3",
            "match_kind": "binary_hash",
            "placeholder_restored": true,
        });
        let refused_entry = relink_all_result_entry(7, 2, false, &single_refused);
        assert!(
            refused_entry["parameters_applied"].is_null(),
            "absent in the single response stays null: {refused_entry}"
        );
        assert_eq!(
            refused_entry["placeholder_restored"], true,
            "restore honesty threaded through relink_all: {refused_entry}"
        );
    }
}

// --- Round-21 P2#3 / round-23 P2#3+P2#4: relink identity registration ---
//
// The engine-touching swap itself stays covered by the roundtrip relink
// tests (`lib_tests_project_roundtrip.rs`); these tests pin the identity
// registration seam: a successful relink must key the candidate path in
// the probe registry so the save-time stamp (placeholder record removed
// by then) re-emits the vendor onto the new instance instead of resaving
// `None` — but only a vendor the candidate binary actually verified
// (catalog/probe) or byte-identity proved. The probe step is injected,
// so probe success/failure is simulated by registering (or not)
// exactly what the real `probe_and_register_plugin_metadata` would
// register: hash-bound to the candidate binary's hash. Registry paths
// are unique per test (the registry is process-global).
//
// Semantics changed in round-23 (batch 334), declared per test below:
// the round-21 portable-probe-failure carryover test now asserts NO
// carry (hash-only), and the same-path test is split into
// byte-identical carry vs replaced-binary no-carry.
#[cfg(test)]
mod relink_identity_registration_tests {
    use super::*;
    use std::cell::Cell;

    fn placeholder(
        stored_path: &str,
        vendor: Option<&str>,
        plugin_version: &str,
    ) -> crate::project::MissingPluginPlaceholder {
        crate::project::MissingPluginPlaceholder {
            engine_host: 1,
            track_id: 1,
            slot: 0,
            placeholder_path: "builtin://hirari-relink-identity-test".into(),
            stored_path: stored_path.to_owned(),
            plugin_id: "FooSynth".into(),
            binary_hash: "ab".repeat(32),
            vendor: vendor.map(str::to_owned),
            plugin_version: plugin_version.to_owned(),
            state_blob: vec![],
            gui_state: vec![],
            parameter_values: vec![],
            bypassed: false,
            reason: "test".into(),
        }
    }

    /// The vendor the save-time stamp puts on a derived instance at
    /// `candidate` carrying `binary_hash`, with no placeholder record
    /// (the post-relink state: the placeholder was consumed by the
    /// swap). The hash rides along so the stamp's hash-binding rule
    /// is exercised exactly as at a real resave.
    fn stamped_vendor(candidate: &str, binary_hash: &str) -> Option<String> {
        let instance: crate::project_contracts::PluginInstanceContract =
            serde_json::from_str(&format!(
                r#"{{"instance_id":"track:1:slot:0","track_id":1,"format":"Vst3","bundle_path":{},"plugin_id":"FooSynth","binary_hash":{}}}"#,
                serde_json::to_string(candidate).expect("path serializes"),
                serde_json::to_string(binary_hash).expect("hash serializes")
            ))
            .expect("instance parses");
        let mut plugins = vec![instance];
        crate::project_contracts::stamp_plugin_probe_identities(&mut plugins, &[]);
        plugins[0].vendor.clone()
    }

    #[test]
    fn portable_relink_probe_no_vendor_does_not_carry_the_stored_vendor() {
        // Round-23 P2#4 test (d) — SEMANTICS CHANGED from round-21:
        // portable relink (candidate path != stored path, catalog row
        // unreported, hash differs) whose probe reports no vendor
        // (failure / AU / unparseable) must NOT carry the stored
        // vendor under the candidate path. The portable matcher
        // judged only name+format, so it carries no vendor evidence;
        // registration is hash-only and the resave stamps `None`
        // instead of persisting a possibly-wrong vendor.
        let candidate = "/hirari-test-r23/portable-probe-no-vendor/FooSynth.vst3";
        let candidate_hash = "22".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            Some("Acme Audio"),
            "2.4.1",
        );
        let probed = Cell::new(false);
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &candidate_hash,
            "portable_identity",
            "",
            "",
            |path| {
                probed.set(true);
                assert_eq!(path, candidate, "the probe targets the candidate path");
                // Probe failure/AU: registers no vendor, exactly like
                // `probe_and_register_plugin_metadata` when the probe
                // reports no descriptor vendor.
            },
        );
        assert!(probed.get(), "a different-path relink with no catalog vendor must probe");
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path carries a hash-only registration");
        assert_eq!(
            identity.vendor, None,
            "the stored vendor must not be carried onto an unverified portable candidate"
        );
        assert_eq!(identity.version, "");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(candidate_hash.as_str()),
            "the hash-only entry binds the candidate hash"
        );
        assert_eq!(
            stamped_vendor(candidate, &candidate_hash),
            None,
            "the save stamp at the new path must emit no vendor"
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn hash_relink_to_a_new_path_carries_the_stored_vendor_when_the_probe_reports_none() {
        // Decision-table row 4: a byte-identical copy found by the
        // hash stage at a NEW path — hash equality proves identity,
        // so the stored vendor (vendor only) may carry even when the
        // probe reports none (e.g. AU).
        let candidate = "/hirari-test-r23/hash-moved-carry/FooSynth.vst3";
        let stored_hash = "ab".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            Some("Acme Audio"),
            "2.4.1",
        );
        assert_eq!(entry.binary_hash.as_str(), stored_hash.as_str());
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &stored_hash,
            "binary_hash",
            "",
            "",
            |_| {},
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(identity.vendor.as_deref(), Some("Acme Audio"));
        assert_eq!(
            identity.version, "",
            "the moved-copy carry is vendor-only: version stays unasserted"
        );
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(stored_hash.as_str())
        );
        assert_eq!(
            stamped_vendor(candidate, &stored_hash).as_deref(),
            Some("Acme Audio"),
            "byte-identical moved copy stamps the stored vendor"
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn same_path_byte_identical_relink_carries_the_placeholder_identity_without_probing() {
        // Round-23 P2#3 test (b): same path AND candidate hash == stored
        // hash (hash stage, byte-identical) — the placeholder identity
        // carries hash-bound and no probe is paid for.
        let candidate = "/hirari-test-r23/hash-same-path/FooSynth.vst3";
        let stored_hash = "ab".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(candidate, Some("Acme Audio"), "2.4.1");
        assert_eq!(entry.binary_hash.as_str(), stored_hash.as_str());
        let probed = Cell::new(false);
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &stored_hash,
            "binary_hash",
            "",
            "",
            |_| {
                probed.set(true);
            },
        );
        assert!(!probed.get(), "a byte-identical same-path relink must not probe");
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(identity.vendor.as_deref(), Some("Acme Audio"));
        assert_eq!(identity.version, "2.4.1");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(stored_hash.as_str()),
            "the carry is hash-bound to the stored hash"
        );
        assert_eq!(
            stamped_vendor(candidate, &stored_hash).as_deref(),
            Some("Acme Audio"),
            "the save stamp hits for the byte-identical binary"
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn same_path_replaced_binary_does_not_carry_the_stale_vendor() {
        // Round-23 P2#3 test (a): same path but the binary was replaced
        // in place (candidate hash != stored hash, portable stage) and
        // the probe reports no vendor. Load seeded the registry under
        // the stored path bound to the OLD hash with the stored vendor;
        // registration must not leave that binding alive nor re-assert
        // the placeholder vendor: the entry becomes hash-only bound to
        // the new hash and the resave stamp misses (vendor `None`).
        let candidate = "/hirari-test-r23/same-path-replaced/FooSynth.vst3";
        let old_hash = "11".repeat(32);
        let new_hash = "22".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        // Load-seeding simulation (restore_project_track_index): stored
        // identity bound to the stored (old) hash at the stored path.
        crate::project_contracts::register_plugin_probe_identity_with_hash(
            candidate,
            Some("Acme Audio"),
            "2.4.1",
            Some(old_hash.as_str()),
        );
        let mut entry = placeholder(candidate, Some("Acme Audio"), "2.4.1");
        entry.binary_hash = old_hash.clone();
        let probed = Cell::new(false);
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &new_hash,
            "portable_identity",
            "",
            "",
            |path| {
                probed.set(true);
                assert_eq!(path, candidate);
                // Probe unavailable/AU: registers no vendor.
            },
        );
        assert!(
            probed.get(),
            "a replaced same-path binary is treated like portable: probe before any carry"
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("a hash-only registration replaces the stale binding");
        assert_eq!(
            identity.vendor, None,
            "the stale placeholder vendor must not survive onto the replaced binary"
        );
        assert_eq!(identity.version, "", "the stale version must not survive either");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(new_hash.as_str()),
            "the entry is bound to the candidate (new) hash"
        );
        assert_eq!(
            stamped_vendor(candidate, &new_hash),
            None,
            "the resave stamp for the replaced binary emits no vendor"
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn same_path_replaced_binary_keeps_probe_truth_over_placeholder_values() {
        // Round-23 P2#3 defect (b): the probe already ran (during
        // insert) and registered the NEW binary's truth bound to the
        // new hash. Registration must preserve it — the legacy
        // same-path merge overwrote vendor/version with placeholder
        // stale values while the binding stayed at the new hash, so
        // the stamp persisted the OLD vendor onto the new binary.
        let candidate = "/hirari-test-r23/same-path-probe-truth/FooSynth.vst3";
        let old_hash = "33".repeat(32);
        let new_hash = "44".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        // Probe-first simulation: candidate truth bound to new hash.
        crate::project_contracts::register_plugin_probe_identity_with_hash(
            candidate,
            Some("New Works"),
            "5.0",
            Some(new_hash.as_str()),
        );
        let mut entry = placeholder(candidate, Some("Acme Audio"), "2.4.1");
        entry.binary_hash = old_hash;
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &new_hash,
            "portable_identity",
            "",
            "",
            |_| {
                // Already probed during insert: nothing new reported.
            },
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(
            identity.vendor.as_deref(),
            Some("New Works"),
            "probed truth must win over placeholder stale values"
        );
        assert_eq!(identity.version, "5.0");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(new_hash.as_str())
        );
        assert_eq!(
            stamped_vendor(candidate, &new_hash).as_deref(),
            Some("New Works")
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn relink_catalog_vendor_wins_without_probing() {
        // Round-23 test (e): a catalog row reporting a vendor is
        // decision-table row 2 — registered hash-bound as-is (winning
        // over the stored vendor) and the probe is not paid for.
        let candidate = "/hirari-test-r23/catalog-vendor/FooSynth.vst3";
        let candidate_hash = "55".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            Some("Acme Audio"),
            "2.4.1",
        );
        let probed = Cell::new(false);
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &candidate_hash,
            "portable_identity",
            "Catalog Works",
            "4.0",
            |_| {
                probed.set(true);
            },
        );
        assert!(!probed.get(), "a catalog-reported vendor must not be re-probed");
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(
            identity.vendor.as_deref(),
            Some("Catalog Works"),
            "the catalog vendor wins over the stored vendor"
        );
        assert_eq!(identity.version, "4.0");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(candidate_hash.as_str())
        );
        assert_eq!(
            stamped_vendor(candidate, &candidate_hash).as_deref(),
            Some("Catalog Works")
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn relink_probe_reported_vendor_is_the_candidate_truth() {
        // Round-23 test (c): decision-table row 3 — the probe reports
        // the candidate binary's own (different) vendor, hash-bound
        // exactly as `probe_and_register_plugin_metadata` registers
        // it: probed wins over the stored vendor, no carry.
        let candidate = "/hirari-test-r23/probe-vendor/FooSynth.vst3";
        let candidate_hash = "66".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder(
            "/Library/Audio/Plug-Ins/VST3/FooSynth.vst3",
            Some("Acme Audio"),
            "2.4.1",
        );
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &candidate_hash,
            "portable_identity",
            "",
            "",
            |path| {
                crate::project_contracts::register_plugin_probe_identity_with_hash(
                    path,
                    Some("Probed Works"),
                    "3.0",
                    Some(candidate_hash.as_str()),
                );
            },
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("the candidate path is registered");
        assert_eq!(identity.vendor.as_deref(), Some("Probed Works"));
        assert_eq!(identity.version, "3.0");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(candidate_hash.as_str())
        );
        assert_eq!(
            stamped_vendor(candidate, &candidate_hash).as_deref(),
            Some("Probed Works")
        );
        crate::project_contracts::clear_plugin_probe_identity(candidate);
    }

    #[test]
    fn relink_probe_failure_without_a_placeholder_vendor_registers_hash_only() {
        // No source reports a vendor: nothing is fabricated (the save
        // keeps the legacy `None`, and the relink itself already
        // succeeded — registration never fails it). Round-23: with a
        // candidate hash present the entry is hash-only (binds the
        // candidate hash, stamps nothing); with no candidate hash it
        // registers nothing at all.
        let candidate = "/hirari-test-r23/probe-failure-no-vendor/FooSynth.vst3";
        let candidate_hash = "77".repeat(32);
        crate::project_contracts::clear_plugin_probe_identity(candidate);
        let entry = placeholder("/Library/Audio/Plug-Ins/VST3/FooSynth.vst3", None, "");
        register_relinked_plugin_identity(
            &entry,
            candidate,
            &candidate_hash,
            "portable_identity",
            "",
            "",
            |_| {},
        );
        let identity = crate::project_contracts::plugin_probe_identity_for_path(candidate)
            .expect("a hash-only registration binds the candidate hash");
        assert_eq!(identity.vendor, None);
        assert_eq!(identity.version, "");
        assert_eq!(
            identity.binary_hash.as_deref(),
            Some(candidate_hash.as_str())
        );
        assert_eq!(stamped_vendor(candidate, &candidate_hash), None);
        crate::project_contracts::clear_plugin_probe_identity(candidate);

        let unhashed = "/hirari-test-r23/probe-failure-no-hash/FooSynth.vst3";
        crate::project_contracts::clear_plugin_probe_identity(unhashed);
        register_relinked_plugin_identity(&entry, unhashed, "", "portable_identity", "", "", |_| {});
        assert_eq!(
            crate::project_contracts::plugin_probe_identity_for_path(unhashed),
            None,
            "no vendor source and no candidate hash must register nothing"
        );
        crate::project_contracts::clear_plugin_probe_identity(unhashed);
    }
}
