impl HirariCore {
    pub fn save_project_v2(&self, path: &str, name: &str, bpm: f32) -> anyhow::Result<()> {
        let _project_transaction = self
            .project_transaction
            .lock()
            .map_err(|_| anyhow::anyhow!("project transaction lock poisoned"))?;
        let mut document = self.build_project_document_v2(name, bpm)?;
        Self::finalize_project_document_snapshot_v2(path, &mut document)?;
        document.save_atomic(path)?;
        self.acknowledge_saved_recordings(path, &document);
        Ok(())
    }

    /// Captures an immutable project document while holding the Core
    /// transaction lock without reading project or freeze files. UI clients
    /// can move file-dependent finalization, serialization, and publication
    /// to a worker after this call returns.
    pub fn project_document_snapshot_v2(
        &self,
        name: &str,
        bpm: f32,
    ) -> anyhow::Result<ProjectDocument> {
        let _project_transaction = self
            .project_transaction
            .lock()
            .map_err(|_| anyhow::anyhow!("project transaction lock poisoned"))?;
        self.build_project_document_v2(name, bpm)
    }

    /// Builds the typed project snapshot from a layout captured by the native
    /// engine snapshot worker. Revisions are checked both before and after
    /// Rust-owned state is copied, so edits during capture reject the save.
    pub fn project_document_snapshot_v2_from_native_layout(
        &self,
        name: &str,
        bpm: f32,
        native_revision: u64,
        project_revision: u64,
        layout_json: String,
    ) -> anyhow::Result<ProjectDocument> {
        let (layout, aux_track_ids) = self.project_layout_snapshot_from_native_json(layout_json);
        self.project_document_snapshot_v2_from_normalized_layout_seed(
            name,
            bpm,
            native_revision,
            project_revision,
            layout,
            aux_track_ids,
            None,
        )
    }

    /// Enriches a layout document seed parsed by a worker with Core-owned
    /// session state, while checking both project revisions around capture.
    pub fn project_document_snapshot_v2_from_layout_seed(
        &self,
        name: &str,
        bpm: f32,
        native_revision: u64,
        project_revision: u64,
        layout: String,
        aux_track_ids: String,
        document_seed: ProjectDocument,
    ) -> anyhow::Result<ProjectDocument> {
        self.project_document_snapshot_v2_from_normalized_layout_seed(
            name,
            bpm,
            native_revision,
            project_revision,
            layout,
            aux_track_ids,
            Some(document_seed),
        )
    }

    fn project_document_snapshot_v2_from_normalized_layout_seed(
        &self,
        name: &str,
        bpm: f32,
        native_revision: u64,
        project_revision: u64,
        layout: String,
        aux_track_ids: String,
        document_seed: Option<ProjectDocument>,
    ) -> anyhow::Result<ProjectDocument> {
        let _project_transaction = self
            .project_transaction
            .lock()
            .map_err(|_| anyhow::anyhow!("project transaction lock poisoned"))?;
        let Some(engine) = self.engine_opt() else {
            return Err(anyhow::anyhow!("AudioEngine is unavailable"));
        };
        if engine.get_project_state_revision() != native_revision
            || self.project_state_revision() != project_revision
            || document_seed.as_ref().is_some_and(|document| {
                (document.sample_rate - engine.get_sample_rate()).abs() > 0.5
            })
        {
            return Err(anyhow::anyhow!(
                "project changed before snapshot capture completed"
            ));
        }
        self.build_project_document_v2_with_layout(
            name,
            bpm,
            Some((
                layout,
                native_revision,
                project_revision,
                aux_track_ids,
                document_seed,
            )),
        )
    }

    /// Resolves file-backed data after the Core snapshot has been captured.
    /// This is intentionally independent of HirariCore so UI saves can run it
    /// on the serialization worker.
    pub fn finalize_project_document_snapshot_v2(
        path: &str,
        document: &mut ProjectDocument,
    ) -> anyhow::Result<()> {
        // Native layout JSON does not contain control-plane identity. Keep the
        // UUID from the existing canonical document when editing an existing
        // project; otherwise history and external automation see a new project
        // after every save.
        if std::path::Path::new(path).is_file() {
            match ProjectDocument::load(path) {
                Ok(existing) => document.project_id = existing.project_id,
                Err(error) => {
                    // A legacy ARUA container predates the typed document and
                    // carries no project_id to preserve, so overwriting it is
                    // the migration to v2. Propagating this read error made
                    // every legacy project unsavable from the UI: the save
                    // target already *is* a file that is not JSON, so the
                    // first Save after opening one always failed. Any other
                    // read failure still stops the save rather than silently
                    // reassigning identity to a project that had one.
                    if !crate::native_project::is_native_project(path).unwrap_or(false) {
                        return Err(error);
                    }
                }
            }
        }
        for artifact in &mut document.freeze_artifacts {
            let original_path = std::path::PathBuf::from(&artifact.path);
            let bytes = std::fs::read(&original_path)
                .with_context(|| format!("freeze cache is unreadable: {}", artifact.path))?;
            artifact.content_checksum = PersistenceOrchestrator::calculate_checksum(&bytes);
            let project_parent = std::path::Path::new(path)
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."));
            if let (Ok(parent), Ok(cache)) = (
                std::fs::canonicalize(project_parent),
                std::fs::canonicalize(&original_path),
            ) {
                if let Ok(relative) = cache.strip_prefix(&parent) {
                    artifact.path = relative.to_string_lossy().into_owned();
                }
            }
        }
        // Region media under the project directory is stored relative to
        // it (mirroring the freeze artifacts above) so the saved project
        // folder stays portable when moved; media outside the project
        // directory keeps its canonical absolute path. Relative paths
        // resolve against the project directory again at load.
        let project_parent = std::path::Path::new(path)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        crate::project::relativize_region_paths_for_project(document, project_parent);
        Ok(())
    }

    fn build_project_document_v2(&self, name: &str, bpm: f32) -> anyhow::Result<ProjectDocument> {
        self.build_project_document_v2_with_layout(name, bpm, None)
    }

    pub(crate) fn build_project_document_v2_with_layout(
        &self,
        name: &str,
        bpm: f32,
        async_layout: Option<(String, u64, u64, String, Option<ProjectDocument>)>,
    ) -> anyhow::Result<ProjectDocument> {
        let Some(engine) = self.engine_opt() else {
            return Err(anyhow::anyhow!("AudioEngine is unavailable"));
        };
        // Use one canonical layout snapshot for document construction and
        // retain its native fingerprint plus Aux identity for the final
        // stale-save check.
        let (
            layout,
            native_layout_fingerprint,
            aux_track_ids_snapshot,
            expected_revisions,
            document_seed,
        ) = match async_layout {
            Some((layout, native_revision, project_revision, aux_ids, document_seed)) => (
                layout,
                None,
                aux_ids,
                Some((native_revision, project_revision)),
                document_seed,
            ),
            None => {
                let (layout, fingerprint, aux_ids) = self.project_layout_snapshot_for_save();
                (layout, Some(fingerprint), aux_ids, None, None)
            }
        };
        let save_generation = crate::command_api::snapshot_generation(layout.as_bytes());
        // The engine is authoritative after interactive edits.  The caller's
        // BPM is retained only as a legacy fallback for an unavailable or
        // invalid engine value; otherwise a UI/CLI tempo edit could be lost
        // on the next save even though the native tempo map was updated.
        let engine_bpm = engine.get_tempo();
        let persisted_bpm = if engine_bpm.is_finite() && (20.0..=300.0).contains(&engine_bpm) {
            engine_bpm
        } else {
            bpm
        };
        let mut document = match document_seed {
            Some(document) => document,
            None => ProjectDocument::from_layout_json(
                name,
                persisted_bpm,
                engine.get_sample_rate(),
                layout.as_str(),
            )?,
        };
        // Fill empty GUI-state slots from the load stash: engine node
        // kinds hold no editor blobs, so without this the container
        // would round-trip them as empty on every save.
        if let Ok(stash) = self.plugin_gui_state_stash.lock() {
            if !stash.is_empty() {
                for track in &mut document.tracks {
                    for (index, gui_state) in track.plugin_gui_states.iter_mut().enumerate() {
                        if gui_state.is_empty() {
                            if let Some(blob) = stash.get(&(track.id, index as u32)) {
                                *gui_state = blob.clone();
                            }
                        }
                    }
                }
            }
        }
        document.audio_routes =
            serde_json::from_str(engine.get_routing_snapshot_json().as_str())
                .map_err(|_| anyhow::anyhow!("native routing snapshot is malformed"))?;
        // Multi-output aux bindings live only in the live-session
        // registry (ENABLE OUTPUTS deliberately creates no kernel
        // route — fanout would sum the source's main pair), so the
        // kernel snapshot above cannot carry them and every save
        // would silently drop them. Merge each live binding for this
        // engine as a bus-indexed route row; hydration re-registers
        // the registry from these rows instead of applying them
        // through the kernel. Document-only prune, like the
        // save-time filters below: a binding whose source track,
        // destination track, or source sandbox slot is absent from
        // this snapshot (track/slot removed after ENABLE) stays in
        // the registry for undo but is not persisted.
        {
            let engine_key = engine.engine_block_state();
            if engine_key != 0 {
                let tracks_by_id: std::collections::HashMap<
                    u32,
                    &crate::project::ProjectTrack,
                > = document.tracks.iter().map(|track| (track.id, track)).collect();
                for binding in crate::project_contracts::aux_output_bindings_for_engine(engine_key)
                {
                    let slot_live = tracks_by_id
                        .get(&binding.source_track_id)
                        .is_some_and(|track| {
                            track
                                .plugin_types
                                .get(binding.plugin_index as usize)
                                .is_some_and(|kind| *kind == u32::MAX)
                        })
                        && tracks_by_id.contains_key(&binding.destination_track_id);
                    if slot_live {
                        document.audio_routes.push(crate::project_contracts::AudioRouteContract {
                            source_id: binding.source_track_id,
                            destination_id: binding.destination_track_id,
                            gain: binding.gain,
                            send: false,
                            pre_fader: false,
                            source_bus_index: binding.source_bus_index,
                            source_plugin_index: binding.plugin_index,
                        });
                    }
                }
            }
        }
        document.cycle_start_sample = engine.cycle_start();
        document.cycle_end_sample = engine.cycle_end();
        document.cycle_enabled =
            engine.is_loop_enabled() && document.cycle_end_sample > document.cycle_start_sample;
        // Punch points have no native register; the Core mirror is
        // authoritative, exactly as the cycle range is engine-authoritative
        // above. Both ride the document so load/rollback restore them.
        let punch_points = self.punch_points_snapshot();
        document.punch_start_sample = punch_points.start_sample;
        document.punch_end_sample = punch_points.end_sample;
        document.punch_enabled = punch_points.enabled;
        // Batch 477: the key-signature timeline mirror is
        // authoritative for the document field (like punch points).
        document.key_signature_events = self.key_signature_events_snapshot();
        document.metronome_enabled = engine.is_metronome_enabled();
        document.master_gain = engine.get_master_gain();
        // Root and scale are control-plane state, not engine state. This
        // snapshot used to read them straight off the native engine
        // (`engine.tonal_root()` / `engine.tonal_scale_type()`); since the
        // tonality moved into Core, it reads the Core-owned copy instead.
        document.metadata.key_root = self.tonal_root();
        document.metadata.scale_type = self.tonal_scale_type();
        // Freeze metadata is derived from the native layout and the cache
        // file, then stamped with the same project/audio generations as the
        // document being saved. Content checksums are read by the publication
        // worker after this Core snapshot has been released.
        let project_generation = save_generation.max(1);
        let audio_generation = engine.get_audio_config_generation().max(1);
        for artifact in &mut document.freeze_artifacts {
            artifact.project_generation = project_generation;
            artifact.audio_generation = audio_generation;
        }
        // Persist the renderable graph as part of the canonical document.
        // Target IDs are stable track IDs, while the audio configuration
        // generation prevents a saved target from being reused after a
        // device-format change without revalidation.
        let offline_generation = engine.get_audio_config_generation().max(1);
        document.render_targets = document
            .tracks
            .iter()
            .map(|track| RenderTargetContract {
                target_id: format!("track:{}", track.id),
                kind: if matches!(track.track_type.as_str(), "Bus" | "Aux") {
                    RenderTargetKind::Bus
                } else {
                    RenderTargetKind::Track
                },
                source_id: track.id,
                pre_fader: false,
                include_inserts: true,
                include_tail: true,
                offline_generation,
            })
            .chain(std::iter::once(RenderTargetContract {
                target_id: "master".to_owned(),
                kind: RenderTargetKind::Master,
                source_id: 0,
                pre_fader: false,
                include_inserts: true,
                include_tail: true,
                offline_generation,
            }))
            .collect();
        // Save-time filters below prune mirror rows stranded by track or
        // region removal (including undo of a removal whose Core-side
        // purge is not replayed). They touch only this document clone;
        // the mirrors stay intact so undo can restore validity.
        let project_track_ids: std::collections::HashSet<u32> =
            document.tracks.iter().map(|track| track.id).collect();
        let region_owners: std::collections::HashMap<u32, u32> = document
            .regions
            .iter()
            .map(|region| (region.id, region.track_id))
            .collect();
        document.step_sequencer_patterns = self
            .step_sequencer_patterns
            .lock()
            .map_err(|_| anyhow::anyhow!("step-sequencer pattern lock poisoned"))?
            .clone();
        document.step_sequencer_patterns.retain(|pattern| {
            project_track_ids.contains(&pattern.track_id)
                && (pattern.region_id == 0
                    || region_owners.get(&pattern.region_id) == Some(&pattern.track_id))
        });
        document.openutau_vocals = self
            .openutau_vocals
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenUtau metadata lock poisoned"))?
            .clone();
        document.audio_input_assignments = self
            .audio_input_assignments
            .lock()
            .map_err(|_| anyhow::anyhow!("audio input assignment lock poisoned"))?
            .clone();
        let (track_stacks, track_stack_base_volumes) = {
            let stacks = self
                .track_stacks
                .lock()
                .map_err(|_| anyhow::anyhow!("Track stack metadata lock poisoned"))?;
            let bases = self
                .track_stack_base_volumes
                .lock()
                .map_err(|_| anyhow::anyhow!("Track stack base-volume lock poisoned"))?;
            // Prune stranded members first so baselines are derived from
            // the surviving set only; a dead member's missing baseline
            // must not reject the whole save.
            let mut pruned_stacks = stacks.clone();
            for stack in &mut pruned_stacks {
                stack
                    .member_track_ids
                    .retain(|track_id| project_track_ids.contains(track_id));
            }
            pruned_stacks.retain(|stack| !stack.member_track_ids.is_empty());
            let member_ids = pruned_stacks
                .iter()
                .flat_map(|stack| stack.member_track_ids.iter().copied())
                .collect::<std::collections::BTreeSet<_>>();
            let persisted_bases = member_ids
                .into_iter()
                .map(|track_id| {
                    let base_volume = bases
                        .get(&track_id)
                        .copied()
                        .ok_or_else(|| anyhow::anyhow!("Track Stack baseline is missing for track {track_id}"))?;
                    Ok(crate::project_contracts::TrackStackBaseVolumeContract {
                        track_id,
                        base_volume,
                    })
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            (pruned_stacks, persisted_bases)
        };
        document.track_stacks = track_stacks;
        document.track_stack_base_volumes = track_stack_base_volumes;
        document.markers = self
            .markers
            .lock()
            .map_err(|_| anyhow::anyhow!("Arrangement marker lock poisoned"))?
            .clone();
        document.repeat_sections = self
            .repeat_sections
            .lock()
            .map_err(|_| anyhow::anyhow!("Repeat section lock poisoned"))?
            .clone();
        document.drum_lane_names = self
            .drum_lane_names
            .lock()
            .map_err(|_| anyhow::anyhow!("Drum lane name lock poisoned"))?
            .clone();
        document.arranger_sections = self
            .arranger_sections
            .lock()
            .map_err(|_| anyhow::anyhow!("Arranger section lock poisoned"))?
            .clone();
        document.groove_templates = self
            .groove_templates
            .lock()
            .map_err(|_| anyhow::anyhow!("Groove template lock poisoned"))?
            .clone();
        document.hitpoints = self
            .hitpoints
            .lock()
            .map_err(|_| anyhow::anyhow!("Hitpoint lock poisoned"))?
            .clone();
        // Save-time filter: mirror rows stranded by geometry edits
        // (trim/slip/split/slice), undo, or region removal reference
        // regions or source windows that no longer exist. Drop them
        // from the document only — the mirror stays intact so undo can
        // restore validity. `validate()` stays fail-closed for direct
        // document writes.
        {
            let windows: std::collections::HashMap<u32, (u64, Option<u64>)> = document
                .regions
                .iter()
                .map(|region| {
                    let source_length = if region.source_length > 0 {
                        region.source_length
                    } else {
                        region.length
                    };
                    (
                        region.id,
                        (
                            region.source_offset,
                            region.source_offset.checked_add(source_length),
                        ),
                    )
                })
                .collect();
            document.hitpoints.retain(|hitpoint| {
                windows.get(&hitpoint.region_id).is_some_and(|(offset, end)| {
                    end.is_some_and(|end| {
                        hitpoint.source_sample > *offset && hitpoint.source_sample < end
                    })
                })
            });
        }
        document.clip_controller_events = self
            .clip_controller_events
            .lock()
            .map_err(|_| anyhow::anyhow!("Clip controller event lock poisoned"))?
            .clone();
        // Same document-only filter contract as hitpoints/notes: rows
        // stranded by track/region removal (including undo of a
        // removal whose Core-side purge is not replayed) are dropped
        // from this document clone only; the mirror stays intact so
        // undo can restore validity. Survivors are re-sorted into the
        // canonical (track, region, kind, sample) order `validate()`
        // requires.
        {
            let before = document.clip_controller_events.len();
            document.clip_controller_events.retain(|event| {
                project_track_ids.contains(&event.track_id)
                    && (event.region_id == 0
                        || region_owners.get(&event.region_id) == Some(&event.track_id))
            });
            let dropped = before.saturating_sub(document.clip_controller_events.len());
            if dropped > 0 {
                log::warn!(
                    "save-time filter dropped {dropped} clip controller event(s) referencing removed tracks or regions"
                );
            }
            document
                .clip_controller_events
                .sort_by_key(|event| {
                    (
                        event.track_id,
                        event.region_id,
                        event.kind,
                        event.sample,
                    )
                });
        }
        document.vca_groups = serde_json::from_str(engine.get_vca_snapshot_json().as_str())
            .map_err(|_| anyhow::anyhow!("VCA snapshot is malformed"))?;
        for group in &mut document.vca_groups {
            group
                .track_ids
                .retain(|track_id| project_track_ids.contains(track_id));
        }
        document
            .vca_groups
            .retain(|group| !group.track_ids.is_empty());
        // Aux IDs are the snapshot captured at save start. Parse it once
        // and retain only live tracks; assigning the raw snapshot (or
        // filtering a stale document list first) let a stranded dead ID
        // reach the validator unchecked.
        let snapshot_aux_ids: Vec<u32> = serde_json::from_str(&aux_track_ids_snapshot)
            .map_err(|_| anyhow::anyhow!("Aux track metadata is malformed"))?;
        document.aux_track_ids = snapshot_aux_ids
            .into_iter()
            .filter(|track_id| project_track_ids.contains(track_id))
            .collect();
        document.macro_mappings = self
            .macro_mappings
            .lock()
            .map_err(|_| anyhow::anyhow!("Macro mapping lock poisoned"))?
            .clone();
        document.macro_values = unsafe {
            crate::macro_mapping::hirari_macro_control_snapshot(
                engine.get_core().macro_control_state() as *const std::ffi::c_void,
            )
        }
        .ok_or_else(|| anyhow::anyhow!("failed to snapshot native Macro controls"))?
        .to_vec();
        document.midi_learn_mappings = self
            .midi_learn_mappings
            .lock()
            .map_err(|_| anyhow::anyhow!("MIDI mapping lock poisoned"))?
            .clone();
        document.midi_notes = self
            .scheduled_midi_notes
            .lock()
            .map_err(|_| anyhow::anyhow!("MIDI note lock poisoned"))?
            .clone();
        {
            let before = document.midi_notes.len();
            document.midi_notes.retain(|note| {
                project_track_ids.contains(&note.track_id)
                    && (note.region_id == 0
                        || region_owners.get(&note.region_id) == Some(&note.track_id))
            });
            let dropped = before.saturating_sub(document.midi_notes.len());
            if dropped > 0 {
                log::warn!(
                    "save-time filter dropped {dropped} scheduled MIDI note(s) referencing removed tracks or regions"
                );
            }
        }
        document.chord_track = self
            .chord_track
            .lock()
            .map_err(|_| anyhow::anyhow!("chord track lock poisoned"))?
            .clone();
        // Chord-follow opt-ins ride on the document tracks; the core
        // mirror is authoritative at save time (the native layout JSON
        // carries no such flag).
        {
            let followers = self
                .chord_follow_tracks
                .lock()
                .map_err(|_| anyhow::anyhow!("chord follow lock poisoned"))?
                .clone();
            for track in &mut document.tracks {
                track.follow_chord_track = followers.iter().any(|row| {
                    row.track_id == track.id && row.follow_chord_track
                });
            }
        }
        // Track visuals ride on the document tracks the same way; the
        // core mirror is authoritative at save time (the native layout
        // JSON carries neither attribute). Only existing tracks are
        // overlaid, and a track with no row resets to the defaults so
        // a legacy-loaded document resaves without the fields.
        {
            let visuals = self
                .track_visuals
                .lock()
                .map_err(|_| anyhow::anyhow!("track visual lock poisoned"))?
                .clone();
            for track in &mut document.tracks {
                match visuals.iter().find(|row| row.track_id == track.id) {
                    Some(row) => {
                        track.color = row.color;
                        track.hidden = row.hidden;
                    }
                    None => {
                        track.color = None;
                        track.hidden = false;
                    }
                }
            }
        }
        // Input-monitor modes ride on the document tracks the same way.
        // Unlike the pure-mirror attributes above, the engine runtime
        // holds the live mode, so it is authoritative when it answers;
        // the core mirror is the fallback for a track the engine no
        // longer resolves. No engine answer and no row means Auto, so
        // legacy-loaded documents resave without the field.
        {
            let modes = self
                .input_monitor_modes
                .lock()
                .map_err(|_| anyhow::anyhow!("input monitor lock poisoned"))?
                .clone();
            for track in &mut document.tracks {
                let mode = self
                    .track_input_monitor_mode(track.id)
                    .and_then(|mode| u8::try_from(mode).ok())
                    .or_else(|| {
                        modes
                            .iter()
                            .find(|row| row.track_id == track.id)
                            .map(|row| row.input_monitor_mode)
                    })
                    .unwrap_or(crate::project_contracts::INPUT_MONITOR_MODE_AUTO);
                track.input_monitor_mode = mode;
            }
        }
        // Deactivation flags ride on the document tracks the same way.
        // The engine runtime holds the live flag, so it is authoritative
        // when it answers; the core mirror is the fallback for a track
        // the engine no longer resolves. No engine answer and no row
        // means active, so legacy-loaded documents resave without the
        // field.
        {
            let rows = self
                .deactivated_tracks
                .lock()
                .map_err(|_| anyhow::anyhow!("track deactivation lock poisoned"))?
                .clone();
            for track in &mut document.tracks {
                track.deactivated = self.track_deactivated(track.id).unwrap_or_else(|| {
                    rows.iter()
                        .find(|row| row.track_id == track.id)
                        .map(|row| row.deactivated)
                        .unwrap_or(false)
                });
            }
        }
        document.midi_events = self
            .midi_events
            .lock()
            .map_err(|_| anyhow::anyhow!("MIDI event lock poisoned"))?
            .clone();
        // Comping is part of the editable arrangement, not merely a UI cache.
        // Persist the typed representation in the canonical project document
        // so project_v2 does not silently lose the chosen take sections.
        let comping_snapshot = self.comping_snapshot_json();
        let comping_state: crate::comping::CompingOrchestrator =
            serde_json::from_str(&comping_snapshot)
                .map_err(|_| anyhow::anyhow!("comping state is not serializable"))?;
        if !comping_state.audit_comping() {
            return Err(anyhow::anyhow!("comping state failed validation"));
        }
        // Document-only prune: take links to removed regions are dropped
        // here, the comping mirror is untouched. A take left with no
        // surviving region is dropped, and segments referencing a
        // dropped take must go too — the validator bails on a segment
        // that names an unknown take.
        let mut comp_takes = Vec::new();
        let mut retained_comp_take_ids = std::collections::HashSet::new();
        for take in &comping_state.takes {
            let had_regions = !take.regions.is_empty();
            let regions: Vec<crate::project_contracts::CompTakeRegionContract> = take
                .regions
                .iter()
                .filter(|region| {
                    // Lane binding (region 0) has no region owner to
                    // check: it survives verbatim (finalize validates
                    // the track exists); audio regions must still be
                    // owned by the named track.
                    (take.lane && region.region_id == 0)
                        || region_owners.get(&region.region_id) == Some(&region.track_id)
                })
                .map(|region| crate::project_contracts::CompTakeRegionContract {
                    track_id: region.track_id,
                    region_id: region.region_id,
                })
                .collect();
            if had_regions && regions.is_empty() {
                continue;
            }
            retained_comp_take_ids.insert(take.id);
            comp_takes.push(crate::project_contracts::CompTakeContract {
                id: take.id,
                name: take.name.clone(),
                start_sample: take.start_sample,
                end_sample: take.end_sample,
                regions,
                lane: take.lane,
            });
        }
        document.comp_takes = comp_takes;
        document.comp_segments = comping_state
            .current_comp
            .iter()
            .filter(|segment| retained_comp_take_ids.contains(&segment.take_id))
            .map(|segment| crate::project_contracts::CompSegmentContract {
                take_id: segment.take_id,
                start_sample: segment.start,
                length_samples: segment.len,
                crossfade_samples: segment.crossfade_samples,
            })
            .collect();
        let tempo_values = self.get_tempo_events();
        if !tempo_values.len().is_multiple_of(3) {
            return Err(anyhow::anyhow!("native tempo map returned malformed data"));
        }
        document.tempo_events = tempo_values
            .as_chunks::<3>()
            .0
            .iter()
            .map(|event| crate::project_contracts::TempoEventContract {
                beat: event[0],
                bpm: event[1],
                ramp: event[2] != 0.0,
            })
            .collect();
        let signature_values = self.get_time_signature_events();
        if !signature_values.len().is_multiple_of(3) {
            return Err(anyhow::anyhow!(
                "native time signature map returned malformed data"
            ));
        }
        document.time_signature_events = signature_values
            .as_chunks::<3>()
            .0
            .iter()
            .map(
                |event| crate::project_contracts::TimeSignatureEventContract {
                    beat: event[0],
                    numerator: event[1] as u8,
                    denominator: event[2] as u8,
                },
            )
            .collect();
        let stale = if let Some((native_revision, project_revision)) = expected_revisions {
            engine.get_project_state_revision() != native_revision
                || self.project_state_revision() != project_revision
        } else {
            self.native_project_layout_fingerprint() != native_layout_fingerprint.unwrap_or(0)
                || self.aux_track_ids_json() != aux_track_ids_snapshot
        };
        if stale {
            return Err(anyhow::anyhow!(
                "project changed while it was being serialized; save was rejected"
            ));
        }
        let control_room = self
            .control_room
            .lock()
            .map_err(|_| anyhow::anyhow!("control room lock poisoned"))?
            .clone();
        if !control_room.validate() {
            return Err(anyhow::anyhow!("control room state is invalid"));
        }
        // Keep the monitor graph in the canonical project document so the
        // project save is self-contained and cannot silently drop it.
        document.control_room = Some(control_room);
        // Mixer snapshots are session state: a save that loses them makes
        // recall useless after a reload.
        document.mix_snapshots = self
            .mix_snapshots
            .lock()
            .map_err(|_| anyhow::anyhow!("mixer snapshot lock poisoned"))?
            .snapshots
            .clone();
        document.ara2_document = self
            .ara2_protocol
            .lock()
            .map_err(|_| anyhow::anyhow!("ARA2 state lock poisoned"))?
            .snapshot();
        // Probe-reported descriptor identity (vendor/version) rides
        // the plugin instances, but hydration rebuilds those from
        // the live layout with neither field. Stamp them from the
        // missing-placeholder records (stored identity, missing
        // slots) and the path-keyed probe registry (probed this
        // session or carried from the loaded document) so an
        // admitted plug-in saves the vendor its probe reported and
        // a cross-OS relink can discriminate on it later. Unreported
        // stays `None`/empty, which serializes identically to legacy.
        {
            let placeholders = crate::project::active_missing_plugin_placeholders(
                crate::audio_engine_delegate_ext::host(engine) as usize,
            );
            crate::project_contracts::stamp_plugin_probe_identities(
                &mut document.plugin_instances,
                &placeholders,
            );
        }
        // Editor-open state rides the instances the same way, but
        // it is per-slot session state, not a binary property:
        // union the load-stashed set with every sandbox slot whose
        // editor is live-attached right now (the mailbox attached
        // bit behind `ara2_editor_view_state_json`), keep the union
        // as the active stash, and stamp it onto the instances.
        // The union only *adds* slots with no seeded entry (never
        // overwrites one, never removes), so a headless save must
        // not erase the open intent a loaded document carried.
        // Entries are keyed by the plug-in identity they were
        // seeded for, and the stamp below prunes any entry whose
        // slot is gone or now holds a different plug-in
        // (remove/replace/move), so the intent can never stamp
        // onto a replacement instance. The writeback MERGES the
        // stamp's prune decisions into the live stash instead of
        // replacing it wholesale (round-33 P3-2): a concurrent
        // editor close (stable-API thread) removing a slot while
        // this save computes must not be resurrected by the
        // writeback, and entries added/replaced in the window
        // survive for the next save to evaluate.
        {
            let mut open = self
                .plugin_editor_open_stash
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            // Identity snapshot the stamp decision is computed
            // against; the writeback only prunes live entries that
            // still carry exactly this identity.
            let stamp_base = open.clone();
            let mut attached = Vec::new();
            for snapshot in self.sandbox_snapshots() {
                let state: serde_json::Value = serde_json::from_str(
                    &self.ara2_editor_view_state_json(
                        snapshot.track_id,
                        snapshot.plugin_index,
                    ),
                )
                .unwrap_or_default();
                if state["attached"].as_bool() == Some(true) {
                    attached.push((snapshot.track_id, snapshot.plugin_index));
                }
            }
            crate::project_contracts::union_live_editor_open(
                &mut open,
                &document.plugin_instances,
                &attached,
            );
            crate::project_contracts::stamp_plugin_editor_open(
                &mut document.plugin_instances,
                &mut open,
            );
            // Merge-prune writeback (see block comment + the pure
            // helper): the stamp's prune decisions land on the live
            // stash without resurrecting concurrent closes.
            let mut stash = self
                .plugin_editor_open_stash
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            crate::project_contracts::apply_editor_open_stamp_writeback(
                &mut stash, &stamp_base, &open,
            );
        }
        Ok(document)
    }
}
