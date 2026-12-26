

impl HirariCore {


    /// Restores the Rust marker/chord TABLES after a legacy/backup
    /// success (round-36 gap closure; histories already cleared by
    /// the gate above):
    /// - Chords: ARUA carries none, so the previous project's chord
    ///   table is cleared outright — leaving it would show project
    ///   A's chords in B and persist them into B's next v2 save.
    /// - Markers: converted from the decoded native tail markers
    ///   (sample/name/color:u32) — sequential ids in sample order,
    ///   beat via the freshly loaded tempo map, color low 24 bits
    ///   as `#rrggbb`, point markers (ARUA has no ranges). Entries
    ///   failing MarkerContract validation (empty/oversize names)
    ///   are skipped with a warn, never failing the load. A decode
    ///   that disagrees with the just-succeeded native load also
    ///   only warns (table keeps pre-load contents — the strictly
    ///   worse fallback, logged loudly).
    /// Conversion goes through `restore_markers_json` (the
    /// non-recording boundary), so load undo semantics are unchanged.
    fn restore_legacy_tables_after_load(&self, path: &str) {
        self.chord_track.lock_recover().clear();
        let state = crate::native_project_load(path);
        if !state.valid {
            log::warn!(
                "legacy load of {path}: native re-decode invalid after successful load; \
                 Rust marker table keeps pre-load contents"
            );
            return;
        }
        let mut native = state.markers.clone();
        native.sort_by_key(|marker| marker.sample);
        let mut converted = Vec::with_capacity(native.len());
        for marker in &native {
            let candidate = crate::project_contracts::MarkerContract {
                id: 1,
                label: marker.name.clone(),
                beat: self.samples_to_beats(marker.sample),
                color: format!("#{:06x}", marker.color & 0x00FF_FFFF),
                end_beat: None,
            };
            match candidate.validate() {
                Ok(()) => converted.push(candidate),
                Err(error) => {
                    log::warn!(
                        "skipping legacy marker {:?} at sample {}: {error}",
                        marker.name,
                        marker.sample
                    );
                }
            }
        }
        for (index, marker) in converted.iter_mut().enumerate() {
            marker.id = index as u32 + 1;
        }
        match serde_json::to_string(&converted) {
            Ok(json) => {
                self.restore_markers_json(&json);
            }
            Err(error) => {
                log::warn!("legacy marker conversion serialization failed: {error}");
            }
        }
    }

    /// Pushes the Rust marker table into the native arrangement
    /// document before a legacy save (round-36): the ARUA writer
    /// encodes markers from the arrangement document, so Rust-side
    /// edits (drag/rename from the markers card) would otherwise be
    /// lost on legacy save. Ranged markers persist as their start
    /// point (ARUA has no ranges — declared format limitation).
    /// Best-effort by design: no engine/no arrangement handle → the
    /// native markers simply stay as they were.
    fn sync_rust_markers_to_arrangement_document(&self) {
        let Some(engine) = self.engine_opt() else {
            return;
        };
        let arrangement = crate::engine_session::handle_of_host(
            crate::audio_engine_delegate_ext::host(engine),
            crate::engine_session::H_ARRANGEMENT_DOCUMENT,
        );
        if arrangement.is_null() {
            return;
        }
        let markers: Vec<crate::project_contracts::MarkerContract> =
            self.markers.lock_recover().iter().cloned().collect();
        unsafe {
            crate::arrangement_document::hirari_arrangement_document_reset_markers(arrangement);
        }
        for marker in &markers {
            let color = u32::from_str_radix(marker.color.trim_start_matches('#'), 16)
                .map(|value| value & 0x00FF_FFFF)
                .unwrap_or(0);
            let sample = self.beats_to_samples(marker.beat);
            unsafe {
                crate::arrangement_document::hirari_arrangement_document_upsert_marker(
                    arrangement,
                    sample,
                    marker.label.as_ptr(),
                    marker.label.len(),
                    color,
                );
            }
        }
    }

    /// Legacy ARUA load with boundary cancellation: the flag is
    /// checked at entry, while waiting for the project-transaction
    /// lock (a cancelled waiter never acquires it), after the
    /// rollback checkpoint (nothing
    /// mutated yet), and between/after the native-load and sidecar
    /// stages. A cancel observed after mutation flows through the
    /// same rollback tail as a load failure and reports `Cancelled`
    /// only when rollback completed. The native reader and the
    /// checkpoint save themselves remain uninterruptible.
    pub(crate) fn load_project_with_outcome_cancellable(
        &self,
        path: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<(), ProjectLoadFailure> {
        let _project_transaction =
            match lock_project_transaction_cancellable(&self.project_transaction, cancel) {
                Ok(guard) => guard,
                Err(ProjectTransactionLockFailure::Poisoned) => {
                    return Err(ProjectLoadFailure::ProjectRejected);
                }
                Err(ProjectTransactionLockFailure::Cancelled) => {
                    return Err(ProjectLoadFailure::Cancelled);
                }
            };
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ProjectLoadFailure::Cancelled);
        }
        if path.trim().is_empty() {
            return Err(ProjectLoadFailure::InvalidPath);
        }
        if !std::fs::metadata(path)
            .map(|meta| meta.is_file() && meta.len() > 0)
            .unwrap_or(false)
        {
            return Err(ProjectLoadFailure::ProjectNotFound);
        }
        // Validate optional sidecars before mutating the native graph. Missing
        // sidecars remain backward-compatible and mean an empty collection;
        // malformed sidecars must never leave the project half-loaded.
        for sidecar in [
            Self::comping_sidecar_path(path),
            Self::midi_sidecar_path(path),
        ] {
            if !sidecar.is_file() {
                continue;
            }
            let Ok(contents) = std::fs::read_to_string(&sidecar) else {
                return Err(ProjectLoadFailure::ProjectRejected);
            };
            if serde_json::from_str::<serde_json::Value>(&contents).is_err() {
                return Err(ProjectLoadFailure::ProjectRejected);
            }
        }
        let Some(engine) = self.engine_opt() else {
            return Err(ProjectLoadFailure::ProjectRejected);
        };
        let rollback_path = std::env::temp_dir().join(format!(
            "hirari-load-rollback-{}-{}.native",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        let rollback_path_text = rollback_path.to_string_lossy().into_owned();
        if !engine.save_project(&rollback_path_text) {
            let _ = std::fs::remove_file(&rollback_path);
            return Err(ProjectLoadFailure::CheckpointFailed);
        }
        let previous_comping = self.comping_snapshot_json();
        let previous_midi = self.midi_events_json();
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = std::fs::remove_file(&rollback_path);
            return Err(ProjectLoadFailure::Cancelled);
        }
        let mut cancelled = false;
        let mut stage_ok = engine.load_project(path);
        if stage_ok {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                cancelled = true;
                stage_ok = false;
            } else {
                stage_ok = self.load_comping_sidecar(path);
            }
        }
        if stage_ok {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                cancelled = true;
                stage_ok = false;
            } else {
                stage_ok = self.load_midi_sidecar(path);
            }
        }
        if stage_ok && cancel.load(std::sync::atomic::Ordering::SeqCst) {
            cancelled = true;
            stage_ok = false;
        }
        if stage_ok && !self.clear_marker_chord_comping_histories() {
            // Poisoned history lock: refuse through the rollback
            // tail below (finalize's rollback_error pattern). The
            // clear is all-or-nothing and runs before any tail
            // mutation, so the rollback leaves the outgoing
            // project's histories and stashes untouched.
            stage_ok = false;
        }
        if stage_ok {
            // Convert the loaded project's native markers into the
            // Rust table and clear the (format-absent) chord table —
            // see restore_legacy_tables_after_load.
            self.restore_legacy_tables_after_load(path);
            // Legacy loads carry no stashed GUI blobs; drop any from
            // a previous project so they cannot overlay this one.
            if let Ok(mut stash) = self.plugin_gui_state_stash.lock() {
                stash.clear();
            }
            if let Ok(mut pending) = self.plugin_gui_state_stash_pending.lock() {
                pending.clear();
            }
            if let Ok(mut stash) = self.plugin_editor_open_stash.lock() {
                stash.clear();
            }
            if let Ok(mut pending) = self.plugin_editor_open_stash_pending.lock() {
                pending.clear();
            }
            self.bump_load_generation();
            self.release_unsaved_recordings();
            if let Ok(mut history) = self.midi_lyric_history.lock() {
                history.clear();
            }
            // The ARUA container carries no note fields, so the notes now in
            // Core belong to whatever was open before this load. Leaving them
            // in place showed the previous project's piano roll in this one,
            // and the next save would have written them into a project that
            // never contained them. Clients that do have a note source (the
            // UI reads `<project>.midi.json`) re-hydrate right after this
            // call returns.
            self.clear_midi_notes();
            let _ = std::fs::remove_file(&rollback_path);
            return Ok(());
        }

        // A sidecar failure must not leave the native graph or either
        // auxiliary state store half-hydrated. Restore all three snapshots
        // before exposing the failed load to callers.
        let native_restored = engine.load_project(&rollback_path_text);
        let comping_restored = self.restore_comping_snapshot_json(&previous_comping);
        let midi_restored = self.set_midi_events_json(&previous_midi);
        let _ = std::fs::remove_file(&rollback_path);
        if project_load_rollback_complete(native_restored, comping_restored, midi_restored) {
            // The rollback reload recreated the sandbox workers
            // detached; bump so the editor-open envelope differs from
            // the pre-load one and the UI re-attaches the previous
            // project's editors (their stash was never cleared: the
            // clear above runs only on the success path).
            self.bump_load_generation();
            if cancelled {
                Err(ProjectLoadFailure::Cancelled)
            } else {
                Err(ProjectLoadFailure::ProjectRejected)
            }
        } else {
            Err(ProjectLoadFailure::RollbackFailed)
        }
    }

    pub fn load_project_diagnostic_json(&self, path: &str) -> String {
        self.load_project_diagnostic_json_cancellable(
            path,
            &std::sync::atomic::AtomicBool::new(false),
        )
    }

    /// Diagnostic form of the cancellable legacy load: same JSON
    /// contract as [`Self::load_project_diagnostic_json`], but a set
    /// `cancel` flag surfaces as the `project_load_cancelled`
    /// diagnostic (retryable: false) instead of being unreachable.
    pub fn load_project_diagnostic_json_cancellable(
        &self,
        path: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> String {
        let result = match self.load_project_with_outcome_cancellable(path, cancel) {
            Ok(()) => Ok(serde_json::json!({
                "ok": true,
                "path": path,
                "generation": self.project_generation(),
            })),
            Err(ProjectLoadFailure::InvalidPath) => Err(crate::bridge_error::BridgeError::new(
                "invalid_path",
                "project path must not be empty",
            )),
            Err(ProjectLoadFailure::ProjectNotFound) => Err(crate::bridge_error::BridgeError::new(
                "project_not_found",
                "project file does not exist",
            )),
            Err(ProjectLoadFailure::CheckpointFailed) => {
                Err(crate::bridge_error::BridgeError::new(
                    project_load_failure_code(ProjectLoadFailure::CheckpointFailed),
                    "could not checkpoint the active session before loading",
                )
                .retryable(true)
                .at_generation(self.project_generation()))
            }
            Err(ProjectLoadFailure::RollbackFailed) => Err(crate::bridge_error::BridgeError::new(
                project_load_failure_code(ProjectLoadFailure::RollbackFailed),
                "project loading failed and the previous session could not be fully restored",
            )
            .retryable(true)
            .at_generation(self.project_generation())),
            Err(ProjectLoadFailure::Cancelled) => Err(crate::bridge_error::BridgeError::new(
                project_load_failure_code(ProjectLoadFailure::Cancelled),
                "project load cancelled",
            )
            .retryable(false)
            .at_generation(self.project_generation())),
            Err(ProjectLoadFailure::ProjectRejected) => Err(crate::bridge_error::BridgeError::new(
                "project_load_failed",
                "project or sidecar hydration failed",
            )
            .retryable(false)
            .at_generation(self.project_generation())),
        };
        match result {
            Ok(value) => value.to_string(),
            Err(error) => serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"serialization_error\"}".to_owned()),
        }
    }

    /// Returns valid on-disk recovery generations as JSON so the UI can show
    /// recoverable snapshots without duplicating filesystem scanning logic.
    pub fn recovery_candidates_json(&self, path: &str) -> String {
        if path.trim().is_empty() {
            return "[]".to_owned();
        }
        crate::persistence::PersistenceOrchestrator::recovery_candidates(path)
            .ok()
            .and_then(|candidates| serde_json::to_string(&candidates).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Loads one validated backup generation into the native engine. The
    /// generation is numeric, so callers cannot make this API escape the
    /// project's own `.bak.N` recovery set.
    pub fn restore_project_backup(&self, path: &str, generation: u32) -> bool {
        self.restore_project_backup_cancellable(
            path,
            generation,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .is_ok()
    }

    /// Cancellable backup restore with the same boundary semantics as
    /// `load_project_with_outcome_cancellable`: the flag is checked at
    /// entry (before the `.before-restore` snapshot, so a pre-cancelled
    /// call is side-effect free), while waiting for the
    /// project-transaction lock (a cancelled waiter never acquires
    /// it), after the rollback checkpoint
    /// (nothing mutated yet), and between/after the native-load and
    /// sidecar stages. A cancel observed after mutation flows through
    /// the same rollback tail as a restore failure and reports
    /// `Cancelled` only when rollback completed. JSON (v2) candidates
    /// divert to the cancellable v2 load. The native reader and the
    /// checkpoint save themselves remain uninterruptible.
    pub(crate) fn restore_project_backup_cancellable(
        &self,
        path: &str,
        generation: u32,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<(), ProjectLoadFailure> {
        self.restore_project_backup_cancellable_with_progress(
            path,
            generation,
            cancel,
            &|_, _| {},
        )
    }

    /// Progress-reporting variant: `report(done, total)` is called at
    /// stage boundaries. Legacy ARUA candidates report in thirds
    /// (checkpoint, native load, sidecars); JSON candidates forward
    /// the v2 load's own unit reports.
    pub(crate) fn restore_project_backup_cancellable_with_progress(
        &self,
        path: &str,
        generation: u32,
        cancel: &std::sync::atomic::AtomicBool,
        report: &(dyn Fn(u32, u32) + Send + Sync),
    ) -> Result<(), ProjectLoadFailure> {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ProjectLoadFailure::Cancelled);
        }
        if path.trim().is_empty() {
            return Err(ProjectLoadFailure::InvalidPath);
        }
        let Ok(candidates) = crate::persistence::PersistenceOrchestrator::recovery_candidates(path)
        else {
            return Err(ProjectLoadFailure::ProjectNotFound);
        };
        let Some(candidate) = candidates
            .into_iter()
            .find(|candidate| candidate.generation == generation)
        else {
            return Err(ProjectLoadFailure::ProjectNotFound);
        };
        // Preserve the currently open project before any restore is attempted.
        // A restore request can fail after this point (an unreadable or
        // unrecognized candidate, a sidecar that will not parse, or a failure
        // inside the native loader), and the user must always be able to get
        // back to the project they had open. Take the snapshot before the
        // candidate is inspected so it exists for every restore attempt that
        // reaches this point, not only for the ones that get far enough to
        // mutate engine state.
        let current_path = std::path::Path::new(path);
        if current_path.is_file() {
            let before_restore = std::path::PathBuf::from(format!("{path}.before-restore"));
            let _ = std::fs::copy(current_path, before_restore);
        }
        if first_non_whitespace_byte(&candidate.path) == Some(b'{') {
            return self
                .load_project_v2_cancellable_with_progress(
                    candidate.path.to_string_lossy().as_ref(),
                    cancel,
                    report,
                )
                .map_err(|_| {
                    if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                        ProjectLoadFailure::Cancelled
                    } else {
                        ProjectLoadFailure::ProjectRejected
                    }
                });
        }
        if !has_arua_project_header(&candidate.path) {
            return Err(ProjectLoadFailure::ProjectRejected);
        }
        let _project_transaction =
            match lock_project_transaction_cancellable(&self.project_transaction, cancel) {
                Ok(guard) => guard,
                Err(ProjectTransactionLockFailure::Poisoned) => {
                    return Err(ProjectLoadFailure::ProjectRejected);
                }
                Err(ProjectTransactionLockFailure::Cancelled) => {
                    return Err(ProjectLoadFailure::Cancelled);
                }
            };
        let Some(engine) = self.engine_opt() else {
            return Err(ProjectLoadFailure::ProjectRejected);
        };
        let candidate_comping_path = format!("{path}.comping.json.bak.{generation}");
        let candidate_midi_path = format!("{path}.midi-events.json.bak.{generation}");
        let candidate_comping = match std::fs::read_to_string(candidate_comping_path) {
            Ok(value) if serde_json::from_str::<serde_json::Value>(&value).is_ok() => value,
            Ok(_) => return Err(ProjectLoadFailure::ProjectRejected),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                "{\"takes\":[],\"current_comp\":[]}".to_owned()
            }
            Err(_) => return Err(ProjectLoadFailure::ProjectRejected),
        };
        let candidate_midi = match std::fs::read_to_string(candidate_midi_path) {
            Ok(value) if serde_json::from_str::<serde_json::Value>(&value).is_ok() => value,
            Ok(_) => return Err(ProjectLoadFailure::ProjectRejected),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "[]".to_owned(),
            Err(_) => return Err(ProjectLoadFailure::ProjectRejected),
        };
        let rollback_path = std::env::temp_dir().join(format!(
            "hirari-backup-restore-{}-{}.native",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        let rollback_path_text = rollback_path.to_string_lossy().into_owned();
        if !engine.save_project(&rollback_path_text) {
            let _ = std::fs::remove_file(&rollback_path);
            return Err(ProjectLoadFailure::CheckpointFailed);
        }
        let previous_comping = self.comping_snapshot_json();
        let previous_midi = self.midi_events_json();
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = std::fs::remove_file(&rollback_path);
            return Err(ProjectLoadFailure::Cancelled);
        }
        report(1, 3);
        let mut cancelled = false;
        let mut stage_ok = engine.load_project(candidate.path.to_string_lossy().as_ref());
        if stage_ok {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                cancelled = true;
                stage_ok = false;
            } else {
                report(2, 3);
                stage_ok = self.restore_comping_snapshot_json(&candidate_comping);
            }
        }
        if stage_ok {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                cancelled = true;
                stage_ok = false;
            } else {
                stage_ok = self.set_midi_events_json(&candidate_midi);
            }
        }
        if stage_ok && cancel.load(std::sync::atomic::Ordering::SeqCst) {
            cancelled = true;
            stage_ok = false;
        }
        if stage_ok && !self.clear_marker_chord_comping_histories() {
            // Poisoned history lock: refuse through the rollback
            // tail below (finalize's rollback_error pattern). The
            // clear is all-or-nothing and runs before any tail
            // mutation, so the rollback leaves the outgoing
            // project's histories and stashes untouched.
            stage_ok = false;
        }
        if stage_ok {
            report(3, 3);
        }
        if stage_ok {
            // Convert the restored generation's native markers and
            // clear the format-absent chord table (see
            // restore_legacy_tables_after_load).
            self.restore_legacy_tables_after_load(
                &candidate.path.to_string_lossy(),
            );
            // Same reasoning as `load_project_with_outcome`: a restored ARUA
            // generation has no note fields, so any notes still scheduled are
            // the previously open project's. Rolling back below does not need
            // to restore them because nothing was cleared on failure.
            self.clear_midi_notes();
            // Legacy backup generations carry no editor-open flags:
            // clear the previous project's stash (mirroring legacy
            // load) so its slots cannot attach/stamp into the
            // restored project (round-25 D2), and bump the load
            // generation so the UI published-set resets.
            if let Ok(mut stash) = self.plugin_editor_open_stash.lock() {
                stash.clear();
            }
            if let Ok(mut pending) = self.plugin_editor_open_stash_pending.lock() {
                pending.clear();
            }
            self.bump_load_generation();
            let _ = std::fs::remove_file(&rollback_path);
            return Ok(());
        }
        let native_restored = engine.load_project(&rollback_path_text);
        let comping_restored = self.restore_comping_snapshot_json(&previous_comping);
        let midi_restored = self.set_midi_events_json(&previous_midi);
        let _ = std::fs::remove_file(&rollback_path);
        if project_load_rollback_complete(native_restored, comping_restored, midi_restored) {
            // Same reasoning as the legacy-load rollback tail: the
            // reload recreated the workers detached, so bump the load
            // generation to reset the UI published set and re-attach
            // the restored project's editors from their (never
            // cleared on this path) stash.
            self.bump_load_generation();
            if cancelled {
                Err(ProjectLoadFailure::Cancelled)
            } else {
                Err(ProjectLoadFailure::ProjectRejected)
            }
        } else {
            Err(ProjectLoadFailure::RollbackFailed)
        }
    }

}
