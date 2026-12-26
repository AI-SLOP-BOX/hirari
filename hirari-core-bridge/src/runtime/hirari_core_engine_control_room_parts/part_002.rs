impl HirariCore {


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
}
