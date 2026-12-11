#[path = "hirari_core_project_loading_tracks.rs"]
mod tracks_;
#[path = "hirari_core_project_loading_regions.rs"]
mod regions_;

/// Monotonic load progress: handlers bump once per unit of work
/// (region asset resolved, track restored, region imported/restored,
/// finalize) against a total computed from the document up front, so
/// hosts running hydration off the UI thread can render a determinate
/// progress bar.
pub(crate) struct LoadProgress<'a> {
    step: std::sync::atomic::AtomicU32,
    total: u32,
    report: &'a (dyn Fn(u32, u32) + Send + Sync),
}

impl<'a> LoadProgress<'a> {
    pub(crate) fn bump(&self) {
        let done = self.step.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        (self.report)(done.min(self.total), self.total);
    }
}

impl HirariCore {
    pub fn load_project_v2(&self, path: &str) -> anyhow::Result<()> {
        self.load_project_v2_cancellable(
            path,
            &std::sync::atomic::AtomicBool::new(false),
        )
    }

    /// Cancellable project load for hosts that run hydration off the UI
    /// thread: setting `cancel` aborts at the next phase boundary, and
    /// a load still waiting for the project-transaction lock aborts
    /// there too, without ever acquiring it.
    /// Before the rollback snapshot exists the abort is a plain error
    /// (nothing was mutated); afterwards it flows through the same
    /// rollback as any hydration failure, so the previous project stays
    /// fully open.
    pub fn load_project_v2_cancellable(
        &self,
        path: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> anyhow::Result<()> {
        self.load_project_v2_cancellable_with_progress(path, cancel, &|_, _| {})
    }

    /// Cancellable load with progress reporting: `progress(done, total)`
    /// is called monotonically as units complete (region assets, tracks,
    /// region imports/restores, finalize). The total is computed from
    /// the loaded document before any mutation, so it is stable for the
    /// whole load; an aborted load simply stops reporting.
    pub fn load_project_v2_cancellable_with_progress(
        &self,
        path: &str,
        cancel: &std::sync::atomic::AtomicBool,
        report: &(dyn Fn(u32, u32) + Send + Sync),
    ) -> anyhow::Result<()> {
        let _project_transaction = match lock_project_transaction_cancellable(
            &self.project_transaction,
            cancel,
        ) {
            Ok(guard) => guard,
            Err(ProjectTransactionLockFailure::Poisoned) => {
                return Err(anyhow::anyhow!("project transaction lock poisoned"));
            }
            Err(ProjectTransactionLockFailure::Cancelled) => {
                return Err(anyhow::anyhow!("project load cancelled"));
            }
        };
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(anyhow::anyhow!("project load cancelled"));
        }
        self.plugin_gui_state_stash_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.plugin_editor_open_stash_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        let document = ProjectDocument::load(path)?;
        // Editor-open slots ride the same pending transaction as the
        // GUI blobs, but are seeded during track restore (with
        // NATIVE track ids, beside the GUI stash seeding in
        // restore_project_track_index) — collecting the persisted
        // ids here would key the stash by pre-remap track ids and
        // attach the wrong slots after any id remapping (round-25
        // P1-1). Commit still happens only on whole-load success.
        // Three counted units per region (asset resolution, import,
        // restore), one per track, and one for finalize.
        let total = document
            .regions
            .len()
            .saturating_mul(3)
            .saturating_add(document.tracks.len())
            .saturating_add(1);
        let progress = LoadProgress {
            step: std::sync::atomic::AtomicU32::new(0),
            total: u32::try_from(total).unwrap_or(u32::MAX),
            report,
        };
        let project_parent = std::path::Path::new(path)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let canonical_project_parent = std::fs::canonicalize(project_parent)
            .map_err(|error| anyhow::anyhow!("failed to resolve project directory: {error}"))?;
        let document = document;
        // Hardware inserts require a live device graph and latency compensation
        // plan. The portable project hydrator has no such runtime, so accepting
        // one would silently discard audible external routing.
        if !document.hardware_inserts.is_empty() {
            return Err(anyhow::anyhow!(
                "project hardware inserts require an active hardware routing session"
            ));
        }
        // Validate the sidecar before mutating native state. A malformed
        // monitor graph must never leave the currently loaded project
        // partially hydrated or make rollback impossible.
        let control_room_path = format!("{path}.control-room.json");
        let persisted_control_room = match document.control_room.clone() {
            Some(state) => {
                if !state.validate() {
                    return Err(anyhow::anyhow!("invalid embedded control room state"));
                }
                Some(state)
            }
            None => match std::fs::read(&control_room_path) {
            Ok(bytes) => {
                let state: crate::control_room::ControlRoomState = serde_json::from_slice(&bytes)
                    .map_err(|error| anyhow::anyhow!("invalid control room state: {error}"))?;
                if !state.validate() {
                    return Err(anyhow::anyhow!("invalid control room state"));
                }
                Some(state)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(anyhow::anyhow!("failed to read control room state: {error}")),
            },
        };
        // A project publishes a MIDI event sidecar next to itself. Validate it
        // under the same rule as the control-room state: a sidecar that exists
        // but cannot be parsed is corrupt project data, and silently ignoring it
        // would drop the user's events while reporting a successful open.
        // Validate before any native state is touched so a rejected project
        // leaves the currently open one intact.
        let midi_sidecar_path = format!("{path}.midi-events.json");
        match std::fs::read_to_string(&midi_sidecar_path) {
            Ok(contents) => {
                let events: Vec<midi::MIDIEvent> = serde_json::from_str(&contents)
                    .map_err(|error| anyhow::anyhow!("invalid MIDI event sidecar: {error}"))?;
                if events.iter().any(|event| !event.validate()) {
                    return Err(anyhow::anyhow!("invalid MIDI event sidecar"));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(anyhow::anyhow!(
                    "failed to read MIDI event sidecar: {error}"
                ))
            }
        }
        // A plugin binary is part of the cache identity, but a hash
        // mismatch is not data loss: the state blob and parameter values
        // were captured from the previous binary and may still apply (a
        // plugin update that kept its state format, or a tampered hash on
        // an unchanged binary). Track hydration therefore keeps them,
        // tries to apply them, and records the mismatch in the
        // changed-plugins diagnostic instead of silently clearing the
        // user's preset. If the new binary refuses the blob, that slot's
        // restore failure is downgraded and reported through the same
        // diagnostic (`state_applied: false`) rather than rolling back
        // the whole project; the blob is then NOT preserved across the
        // next save (the live plugin's state wins) — that is the one
        // scoped-down case, and it is visible in the diagnostic.
        // A binary that cannot be reached at all (`None`) is not a changed
        // plugin: track restoration records a missing placeholder for the
        // slot instead, which preserves blob/params verbatim on save.
        let mut changed_plugin_hashes: std::collections::HashMap<(u32, u32), (String, String)> =
            std::collections::HashMap::new();
        // Carry each stored output-bus manifest into the path-keyed
        // registry so hydration-from-engine stamps it back onto the
        // next save instead of dropping it to unknown.
        for plugin in &document.plugin_instances {
            if !plugin.output_buses.is_empty() && !plugin.bundle_path.trim().is_empty() {
                crate::project_contracts::register_plugin_output_buses(
                    &plugin.bundle_path,
                    plugin.output_buses.clone(),
                );
            }
        }
        for plugin in &document.plugin_instances {
            if plugin.binary_hash.is_empty() || plugin.bundle_path.trim().is_empty() {
                continue;
            }
            let bundle_path = std::path::Path::new(&plugin.bundle_path);
            let resolved_path = if bundle_path.is_absolute() {
                bundle_path.to_path_buf()
            } else {
                project_parent.join(bundle_path)
            };
            let current_hash = crate::plugin_catalog::binary_hash_for_path(
                resolved_path.to_string_lossy().as_ref(),
            );
            if let Some(current_hash) = current_hash {
                if current_hash != plugin.binary_hash {
                    changed_plugin_hashes.insert(
                        (plugin.track_id, plugin.slot_index),
                        (plugin.binary_hash.clone(), current_hash),
                    );
                }
            }
        }
        for artifact in &document.freeze_artifacts {
            let cache_path = std::path::Path::new(&artifact.path);
            let cache_path = if cache_path.is_absolute() || cache_path.is_file() {
                cache_path.to_path_buf()
            } else {
                project_parent.join(cache_path)
            };
            let bytes = std::fs::read(&cache_path).map_err(|error| {
                anyhow::anyhow!(
                    "freeze cache missing for track {} ({}): {}",
                    artifact.track_id,
                    cache_path.display(),
                    error
                )
            })?;
            let checksum = PersistenceOrchestrator::calculate_checksum(&bytes);
            if checksum != artifact.content_checksum {
                return Err(anyhow::anyhow!(
                    "freeze cache checksum mismatch for track {}",
                    artifact.track_id
                ));
            }
        }
        let engine = self
            .engine_opt()
            .ok_or_else(|| anyhow::anyhow!("AudioEngine is unavailable"))?;
        // Missing/changed plugin diagnostics are staged per load and only
        // committed when the load succeeds (below), so a rolled-back
        // candidate cannot displace the outgoing project's records.
        let engine_host = crate::audio_engine_delegate_ext::host(engine) as usize;
        crate::project::begin_plugin_load_diagnostics(engine_host);

        // The Rust ProjectDocument is JSON and is intentionally independent
        // from the legacy native binary serializer. Hydrate the native engine
        // through its typed FFI commands so no project field is silently lost.
        // Validate all filesystem inputs before mutating the current project.
        let mut resolved_region_paths = Vec::with_capacity(document.regions.len());
        for region in &document.regions {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(anyhow::anyhow!("project load cancelled"));
            }
            progress.bump();
            let path = std::path::Path::new(&region.path);
            if !path.is_absolute()
                && path
                    .components()
                    .any(|component| component == std::path::Component::ParentDir)
            {
                return Err(anyhow::anyhow!(
                    "project region asset escapes the project directory: {}",
                    region.path
                ));
            }
            let path = if path.is_absolute() {
                path.to_path_buf()
            } else {
                canonical_project_parent.join(path)
            };
            // Followed metadata: a final-component symlink to a regular
            // file is legitimate media (sample-library farms, media
            // relocated by hand), matching the WAV/freeze read gates.
            // The canonical target is validated just below, and for a
            // relative stored path it must still stay inside the project
            // directory, so a relative link cannot smuggle in an
            // external file. A broken symlink fails the followed
            // metadata lookup here and is reported as missing, naming
            // the stored asset, instead of blocking or panicking.
            let metadata = match std::fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(_) => {
                    return Err(anyhow::anyhow!(
                        "project region asset is missing: {}",
                        region.path
                    ));
                }
            };
            if !metadata.is_file() {
                return Err(anyhow::anyhow!(
                    "project region asset must resolve to a regular file: {}",
                    region.path
                ));
            }
            let canonical_asset = std::fs::canonicalize(&path).map_err(|error| {
                anyhow::anyhow!("failed to resolve project region asset {}: {error}", region.path)
            })?;
            if !std::path::Path::new(&region.path).is_absolute()
                && !canonical_asset.starts_with(&canonical_project_parent)
            {
                return Err(anyhow::anyhow!(
                    "project region asset escapes the project directory through a symlink: {}",
                    region.path
                ));
            }
            let canonical_metadata = std::fs::metadata(&canonical_asset).map_err(|error| {
                anyhow::anyhow!("failed to inspect project region asset {}: {error}", region.path)
            })?;
            if !canonical_metadata.is_file() {
                return Err(anyhow::anyhow!(
                    "project region asset must resolve to a regular file: {}",
                    region.path
                ));
            }
            resolved_region_paths.push(canonical_asset.to_string_lossy().into_owned());
        }

        let sample_rate = u32::try_from(document.sample_rate as u64)
            .map_err(|_| anyhow::anyhow!("project sample rate is out of range"))?;
        // Keep the current device block size if it is a usable one;
        // otherwise fall back to a standard offline block. A fresh engine
        // reports 0, and `max(1)` turned that into a 1-sample block, which
        // the native graph accepts but cannot render through — every bounce
        // of a just-loaded project came out full-length and silent.
        // This mirrors the validated set in `apply_audio_config`.
        let block_size = match crate::engine_config::block_frames(engine) {
            size @ (32 | 64 | 128 | 256 | 512 | 1024 | 2048) => size,
            _ => 1024,
        };

        // Hydration mutates the native graph incrementally. Keep a native
        // snapshot so a failed track/region restore cannot leave a partially
        // loaded project visible to audio, UI, or autosave.
        let rollback_path = std::env::temp_dir().join(format!(
            "hirari-hydrate-rollback-{}-{}.native",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        let rollback = self.capture_project_load_rollback(engine, rollback_path.clone())?;
        let rollback_error = |error: anyhow::Error| -> anyhow::Error {
            match self.restore_project_load_rollback(&rollback) {
                Ok(()) => error,
                Err(restore_error) => {
                    anyhow::anyhow!("{error}; project rollback failed: {restore_error}")
                }
            }
        };

        crate::engine_transport::set_playing(engine, engine.get_core(), false);
        // Candidate hydration is a native reset, not a Core new-project command:
        // keep the old mirrors out of the way, but do not run Core's broad mirror
        // reset until every candidate field has been validated. Authoring locks
        // precede the MIDI gate so realtime publication and metadata replacement
        // still happen in one critical section.
        let reset_result = (|| -> anyhow::Result<()> {
            let mut pending = self
                .midi_note_transaction_before
                .lock()
                .map_err(|_| anyhow::anyhow!("MIDI transaction lock poisoned"))?;
            let mut notes = self
                .scheduled_midi_notes
                .lock()
                .map_err(|_| anyhow::anyhow!("MIDI note lock poisoned"))?;
            let mut rates = self
                .midi_vibrato_rates
                .lock()
                .map_err(|_| anyhow::anyhow!("MIDI vibrato-rate lock poisoned"))?;
            let mut history = self
                .midi_lyric_history
                .lock()
                .map_err(|_| anyhow::anyhow!("MIDI history lock poisoned"))?;
            let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
            let mut reset_ok = false;
            engine.get_core().new_project_with_midi_reset_under_gate(&gate, || {
                reset_ok = engine.reset_midi_project_state_locked(Vec::new(), &gate);
                if reset_ok {
                    pending.take();
                    notes.clear();
                    rates.clear();
                    history.clear();
                }
                reset_ok
            });
            if reset_ok { Ok(()) } else { Err(anyhow::anyhow!("candidate MIDI project reset failed")) }
        })();
        if let Err(error) = reset_result {
            return Err(rollback_error(error));
        }
        // Mixer snapshots are project state: the previous project's snapshot
        // rack must not survive into this document. The restore step below
        // repopulates the store from the loaded document.
        *self
            .mix_snapshots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            crate::snapshots::SnapshotOrchestrator::new();
        // Same for the ARA2 endpoint: finalize restores it from the
        // loaded document (or leaves it unbound when absent).
        self.ara2_protocol
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .unbind_document();
        // Editor windows and any parked stems batch belong to the outgoing
        // project, exactly as in `new_project`.
        self.native_editor_sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        *self
            .stem_batch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        // new_project creates a starter track for an empty UI. Remove it so
        // the persisted track list is reproduced exactly. Track ID 1 is the
        // reserved bootstrap ID; zero is the invalid/stale-ID sentinel and
        // must never be used as a real removal target.
        engine.remove_track(1);
        // The void `apply_config` swallowed preparation failures: the
        // graph kept the previous format (or a half-prepared one) while
        // hydration continued and finalize could still pass. Surface the
        // outcome and roll the previous project back instead.
        match engine.try_apply_config_outcome(document.metadata.bpm, sample_rate, block_size) {
            crate::engine_config::ApplyConfigOutcome::Applied => {}
            crate::engine_config::ApplyConfigOutcome::Rejected
            | crate::engine_config::ApplyConfigOutcome::PrepareFailed => {
                return Err(rollback_error(anyhow::anyhow!(
                    "failed to apply loaded project audio configuration (sample rate {sample_rate}, block size {block_size})"
                )));
            }
        }
        // Keep the Core composition mirror and native musical scale in sync.
        // Both are project state even though only the Core copy is persisted.
        if !self.set_tonal_scale(document.metadata.key_root, document.metadata.scale_type)
            || !engine.set_project_scale(
                document.metadata.key_root,
                document.metadata.scale_type as i32,
            )
        {
            return Err(rollback_error(anyhow::anyhow!(
                "project contains an unsupported tonal scale"
            )));
        }
        self.tempo_clear_events(document.metadata.bpm as f64);
        self.tempo_clear_signatures();
        for event in &document.tempo_events {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(rollback_error(anyhow::anyhow!("project load cancelled")));
            }
            if !self.tempo_write_event(event.beat, event.bpm, event.ramp) {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains an invalid tempo event"
                )));
            }
        }
        for event in &document.time_signature_events {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(rollback_error(anyhow::anyhow!("project load cancelled")));
            }
            if !self.tempo_write_signature(event.beat, event.numerator, event.denominator) {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains an invalid time signature event"
                )));
            }
        }

        let native_track_ids = self.restore_project_track_index(
            &document,
            engine,
            sample_rate,
            &rollback_error,
            cancel,
            &progress,
            &changed_plugin_hashes,
        )?;

        let mut native_aux_ids = Vec::with_capacity(document.aux_track_ids.len());
        for persisted_id in &document.aux_track_ids {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(rollback_error(anyhow::anyhow!("project load cancelled")));
            }
            let Some(native_id) = native_track_ids.get(persisted_id).copied() else {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded Aux metadata references an unknown track"
                )));
            };
            if !engine.bus_track_exists(native_id) {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded Aux metadata references a non-bus track"
                )));
            }
            native_aux_ids.push(native_id);
        }
        native_aux_ids.sort_unstable();
        native_aux_ids.dedup();
        let aux_ids_json = serde_json::to_string(&native_aux_ids)
            .map_err(|_| rollback_error(anyhow::anyhow!("Aux track metadata is malformed")))?;
        if !self.restore_aux_track_ids_json(&aux_ids_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid Aux metadata"
            )));
        }

        let native_region_ids = self.restore_project_elements(
            &document, engine, sample_rate, &resolved_region_paths, &native_track_ids, &project_parent, &rollback_error, cancel, &progress,
        )?;

        self.finalize_loaded_project(
            &document,
            engine,
            &native_track_ids,
            &native_region_ids,
            &rollback_path,
            persisted_control_room,
            &rollback_error,
            cancel,
            &progress,
        )?;
        self.release_unsaved_recordings();
        crate::project::commit_plugin_load_diagnostics(engine_host);
        // Load succeeded: the pending GUI-state stash becomes active
        // (replacing any previous project's) for later snapshots.
        {
            let mut pending = self
                .plugin_gui_state_stash_pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut stash = self
                .plugin_gui_state_stash
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *stash = std::mem::take(&mut *pending);
        }
        {
            // The pending set is slot-only (seeded during track
            // restore with native ids); convert it to the active
            // identity map here, where the loaded document and the
            // persisted→native id remap are both in scope. Each
            // entry records the seeded plug-in's (plugin_id,
            // binary_hash) so a later remove/replace/move at that
            // slot prunes the intent at stamp time instead of
            // stamping it onto the replacement instance. A pending
            // slot with no matching document instance (cannot
            // happen for a seeded slot on a valid load) is dropped
            // rather than carried identity-less.
            let pending = std::mem::take(
                &mut *self
                    .plugin_editor_open_stash_pending
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
            );
            let mut persisted_by_native: std::collections::HashMap<u32, u32> =
                std::collections::HashMap::with_capacity(native_track_ids.len());
            for (persisted_id, native_id) in &native_track_ids {
                persisted_by_native.insert(*native_id, *persisted_id);
            }
            let mut identities: std::collections::HashMap<
                (u32, u32),
                crate::project_contracts::PluginEditorOpenIdentity,
            > = std::collections::HashMap::with_capacity(pending.len());
            for (native_id, slot_index) in pending {
                let Some(persisted_id) = persisted_by_native.get(&native_id).copied() else {
                    continue;
                };
                if let Some(instance) = document.plugin_instances.iter().find(|plugin| {
                    plugin.track_id == persisted_id && plugin.slot_index == slot_index
                }) {
                    identities.insert(
                        (native_id, slot_index),
                        crate::project_contracts::PluginEditorOpenIdentity::from_instance(
                            instance,
                        ),
                    );
                }
            }
            let mut stash = self
                .plugin_editor_open_stash
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *stash = identities;
        }
        self.bump_load_generation();
        Ok(())
    }
}
