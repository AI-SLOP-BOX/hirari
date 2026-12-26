impl HirariCore {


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
