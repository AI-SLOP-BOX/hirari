//! Track index restoration phase, split out of hirari_core_project_loading.rs.
use super::*;

impl HirariCore {
    /// Applies the typed articulation graph shared by candidate hydration and
    /// rollback. The native binary checkpoint deliberately does not own this
    /// state, so both paths must use the same packing rules.
    pub(super) fn restore_project_track_expression_map(
        &self,
        engine: &crate::AudioEngine,
        native_track_id: u32,
        track: &crate::project::ProjectTrack,
        rollback_error: &dyn Fn(anyhow::Error) -> anyhow::Error,
    ) -> anyhow::Result<()> {
        let mut effective_expression_map = track.expression_map.clone();
        for entry in &mut effective_expression_map {
            if entry.name.trim().is_empty() {
                entry.name = format!("Articulation {}", entry.articulation_id);
            }
            if entry.outputs.is_empty() {
                if let Some(note) = entry.keyswitch_pitch {
                    entry
                        .outputs
                        .push(crate::project_contracts::ExpressionMapOutput::KeySwitch {
                            note,
                            velocity: 127,
                            length_ticks: 0,
                        });
                }
            }
        }
        let mut expression_map = Vec::new();
        for entry in &effective_expression_map {
            for (output, off_phase) in entry
                .outputs
                .iter()
                .map(|output| (output, false))
                .chain(entry.off_outputs.iter().map(|output| (output, true)))
            {
                use crate::project_contracts::ExpressionMapOutput as Output;
                let (base_kind, a, b, c) = match output {
                    Output::KeySwitch {
                        note,
                        velocity,
                        length_ticks,
                    } => (1, *note as u32, *velocity as u32, *length_ticks),
                    Output::ProgramChange {
                        bank_msb,
                        bank_lsb,
                        program,
                    } => (
                        2,
                        *program as u32,
                        bank_msb.unwrap_or(255) as u32,
                        bank_lsb.unwrap_or(255) as u32,
                    ),
                    Output::ControlChange { controller, value } => {
                        (3, *controller as u32, *value as u32, 0)
                    }
                    Output::ChannelPressure { value } => (4, *value as u32, 0, 0),
                    Output::PitchBend { value } => {
                        let bend = (*value as i32 + 8192) as u32;
                        (5, bend & 0x7f, (bend >> 7) & 0x7f, 0)
                    }
                };
                let kind = base_kind + if off_phase { 5 } else { 0 };
                expression_map.extend([
                    entry.articulation_id as u32,
                    entry.channel as u32,
                    kind,
                    a,
                    b,
                    c,
                ]);
            }
        }
        let expression_map_json = serde_json::to_string(&effective_expression_map)
            .map_err(|error| rollback_error(anyhow::anyhow!(error)))?;
        if !engine.set_expression_map(native_track_id, expression_map, expression_map_json, 0) {
            return Err(rollback_error(anyhow::anyhow!(
                "native engine failed to apply the expression map for track {}",
                track.id
            )));
        }
        // Batch 482: mirror what the engine just accepted so the
        // notation painter can resolve articulation names.
        if let Ok(mut maps) = self.expression_maps.lock() {
            maps.insert(native_track_id, effective_expression_map.clone());
        }
        let expression_map_pro_json = track
            .expression_map_pro
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| rollback_error(anyhow::anyhow!(error)))?
            .unwrap_or_else(|| "null".to_owned());
        if !engine.set_expression_map_pro(native_track_id, expression_map_pro_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "native engine failed to apply the rich expression map for track {}",
                track.id
            )));
        }
        Ok(())
    }

    /// Stable reason code for a sandbox slot that failed to instantiate.
    /// Admission rejections keep their classifier string; engine failures
    /// keep the chain's failure text; the rest is derived from the path.
    fn missing_plugin_reason(path: &str, failure_text: &str) -> String {
        let admission = Self::plugin_path_admission(path);
        if matches!(
            admission,
            "missing-path"
                | "invalid-path"
                | "unsupported-extension"
                | "quarantined"
                | "unadmitted-plugin"
        ) {
            return admission.to_owned();
        }
        let text = failure_text.trim();
        if !text.is_empty() {
            return text.split_whitespace().next().unwrap_or(text).to_owned();
        }
        if !std::path::Path::new(path).exists() {
            "plugin-path-missing".to_owned()
        } else {
            "plugin-load-failed".to_owned()
        }
    }

    pub(super) fn restore_project_track_index(
        &self,
        document: &ProjectDocument,
        engine: &crate::AudioEngine,
        sample_rate: u32,
        rollback_error: &dyn Fn(anyhow::Error) -> anyhow::Error,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &super::LoadProgress,
        changed_plugin_hashes: &std::collections::HashMap<(u32, u32), (String, String)>,
    ) -> anyhow::Result<std::collections::HashMap<u32, u32>> {
        let _ = sample_rate; // kept for signature stability
                             // The silent built-in and sandboxed inserts below skip their
                             // per-instance structural publish, so the graph must be re-published
                             // on the way out of this
                             // function — including the failure paths, where a half-restored track
                             // table would otherwise stay unpublished until something else happens
                             // to sync it. Declared first so it drops last, after every track
                             // session is gone.
        let _publish_structure = PublishStructureOnExit(engine);
        // Carry each stored descriptor identity into the path-keyed
        // registry so the save-time stamp re-emits it onto the next
        // hydration instead of dropping it to unknown (the
        // output-bus manifest carry in the loader, mirrored for
        // vendor/version). Identity fields merge, so a stored-empty
        // vendor never erases a probed one. The stored instance
        // hash rides along as the entry's binding (empty stays
        // hash-less/legacy): a later stamp for a different-hash
        // instance at the same path then misses instead of
        // inheriting this document's vendor, and seeding a
        // different-hash instance invalidates the previous binary's
        // registered identity at that path.
        for plugin in &document.plugin_instances {
            crate::project_contracts::register_plugin_probe_identity_with_hash(
                &plugin.bundle_path,
                plugin.vendor.as_deref(),
                &plugin.plugin_version,
                Some(plugin.binary_hash.as_str()),
            );
        }
        let mut native_track_ids = std::collections::HashMap::with_capacity(document.tracks.len());
        let mut used_native_track_ids =
            std::collections::HashSet::with_capacity(document.tracks.len());
        for track in &document.tracks {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(rollback_error(anyhow::anyhow!("project load cancelled")));
            }
            progress.bump();
            let native_id = match ProjectDocument::native_track_type_code(&track.track_type) {
                Ok(track_type) => engine.add_track(track_type),
                Err(error) => {
                    return Err(rollback_error(error));
                }
            };
            if native_id == 0 {
                return Err(rollback_error(anyhow::anyhow!(
                    "native engine failed to create track {}",
                    track.id
                )));
            }
            if !used_native_track_ids.insert(native_id) {
                return Err(rollback_error(anyhow::anyhow!(
                    "native engine returned duplicate track id {native_id}"
                )));
            }
            if !engine.set_track_name(native_id, &track.name) {
                return Err(rollback_error(anyhow::anyhow!(
                    "native engine failed to name track {}",
                    track.id
                )));
            }
            self.restore_project_track_expression_map(engine, native_id, track, rollback_error)?;
            // Project loading is a control-thread state transition, not an
            // audio callback command. Applying these values immediately
            // prevents stale queued commands from overwriting later edits
            // when the first render/audio block drains the queue.
            if !engine.set_track_volume(native_id, track.volume)
                || !engine.set_track_pan(native_id, track.pan)
                || !engine.set_track_mute(native_id, track.muted)
                || !engine.set_track_solo(native_id, track.solo)
                || !engine.set_track_armed(native_id, track.record_armed)
                || !engine.set_phase_invert(native_id, track.phase_invert)
                || !engine.set_track_delay_samples(native_id, track.track_delay_samples)
                || !engine.set_spatial_position(
                    native_id,
                    track.spatial_x,
                    track.spatial_y,
                    track.spatial_z,
                )
                || !engine.set_track_midi_modifiers(
                    native_id,
                    track.midi_transpose.unwrap_or(0.0),
                    track.midi_velocity_shift.unwrap_or(0.0),
                    track.midi_velocity_scale.unwrap_or(1.0),
                    track.midi_velocity_compression.unwrap_or(0.0),
                    track.midi_velocity_limit.unwrap_or(127.0),
                )
            {
                return Err(rollback_error(anyhow::anyhow!(
                    "native engine failed to restore state for track {}",
                    track.id
                )));
            }
            let mut sandbox_index = 0u32;
            for (plugin_index, plugin_type) in track.plugin_types.iter().copied().enumerate() {
                if plugin_type == u32::MAX {
                    let Some(path) = track.sandbox_plugin_paths.get(sandbox_index as usize) else {
                        return Err(rollback_error(anyhow::anyhow!(
                            "sandbox plugin metadata is missing for track {}",
                            track.id
                        )));
                    };
                    let changed_hash = changed_plugin_hashes
                        .get(&(track.id, plugin_index as u32))
                        .cloned();
                    let engine_host = crate::audio_engine_delegate_ext::host(engine) as usize;
                    if !self.add_sandboxed_plugin_silent(native_id, path) {
                        // The binary vanished, moved, or will not start. Keep
                        // the slot — order, state blob, params, bypass, GUI
                        // and automation indexes — with a bypassed
                        // passthrough placeholder instead of aborting the
                        // whole project. The stored identity lives in the
                        // load-diagnostics registry (project_hydration) and
                        // is re-emitted verbatim on save, so a later machine
                        // (or a relink by binary hash) restores the real
                        // plugin with its state intact. The chain offers no
                        // dead-node representation: `hirari_effect_chain_add_sandbox`
                        // refuses missing paths and never pushes a node whose
                        // worker failed to start, and a dead SandboxHost
                        // refuses `set_state` outright, so a live bypassed
                        // `builtin://` passthrough node plus the registry is
                        // the representation that round-trips through save.
                        let (_, failure_text) =
                            crate::plugin_sandbox_maintenance::last_sandbox_failure(
                                crate::audio_engine_delegate_ext::host(engine),
                                native_id,
                            );
                        let reason = Self::missing_plugin_reason(path, &failure_text);
                        let instance = document.plugin_instances.iter().find(|plugin| {
                            plugin.track_id == track.id && plugin.slot_index == plugin_index as u32
                        });
                        let stored_plugin_id = instance
                            .map(|plugin| plugin.plugin_id.clone())
                            .filter(|id| !id.is_empty())
                            .unwrap_or_else(|| {
                                std::path::Path::new(path)
                                    .file_stem()
                                    .and_then(|value| value.to_str())
                                    .filter(|value| !value.is_empty())
                                    .unwrap_or("external-plugin")
                                    .to_owned()
                            });
                        let stored_hash = instance
                            .map(|plugin| plugin.binary_hash.clone())
                            .filter(|hash| !hash.is_empty())
                            .unwrap_or_else(|| {
                                crate::plugin_catalog::binary_hash_for_path(path)
                                    .unwrap_or_default()
                            });
                        // The stored descriptor identity rides the
                        // placeholder like the hash/id above: a save
                        // re-emits it verbatim and a cross-OS relink
                        // discriminates on it. Legacy instances carry
                        // neither (`None` / empty), which the matcher
                        // reads as unreported.
                        let stored_vendor = instance.and_then(|plugin| plugin.vendor.clone());
                        let stored_version = instance
                            .map(|plugin| plugin.plugin_version.clone())
                            .unwrap_or_default();
                        let placeholder_path = crate::project::register_missing_plugin_placeholder(
                            crate::project::MissingPluginPlaceholder {
                                engine_host,
                                track_id: native_id,
                                slot: plugin_index as u32,
                                placeholder_path: String::new(),
                                stored_path: path.to_owned(),
                                plugin_id: stored_plugin_id,
                                binary_hash: stored_hash,
                                vendor: stored_vendor,
                                plugin_version: stored_version,
                                state_blob: track
                                    .sandbox_plugin_states
                                    .get(sandbox_index as usize)
                                    .cloned()
                                    .unwrap_or_default(),
                                gui_state: track
                                    .plugin_gui_states
                                    .get(plugin_index)
                                    .cloned()
                                    .unwrap_or_default(),
                                parameter_values: track
                                    .plugin_parameter_values
                                    .get(plugin_index)
                                    .cloned()
                                    .unwrap_or_default(),
                                bypassed: track
                                    .plugin_bypasses
                                    .get(plugin_index)
                                    .copied()
                                    .unwrap_or(false),
                                reason,
                            },
                        );
                        if !self.add_sandboxed_plugin_silent(native_id, &placeholder_path) {
                            crate::project::remove_pending_missing_plugin_placeholder(
                                engine_host,
                                native_id,
                                plugin_index as u32,
                            );
                            let (_, admission) =
                                crate::plugin_sandbox_maintenance::last_sandbox_failure(
                                    crate::audio_engine_delegate_ext::host(engine),
                                    native_id,
                                );
                            let admission = if admission.is_empty() {
                                "track-not-found".to_owned()
                            } else {
                                admission
                            };
                            let admission =
                                match crate::plugin_sandbox_status_text::sandbox_failure_hint(
                                    &admission,
                                ) {
                                    Some(hint) => format!("{admission} ({hint})"),
                                    None => admission,
                                };
                            return Err(rollback_error(anyhow::anyhow!(
                                "native engine failed to restore sandbox plugin {plugin_index} on track {}: {}",
                                track.id, admission
                            )));
                        }
                        // Audible-safe regardless of the stored bypass: the
                        // processor is a passthrough and must never surprise
                        // the user with dry signal the plugin would have
                        // eaten. Save re-emits the stored bypass.
                        if !engine.set_plugin_bypass(native_id, plugin_index as u32, true) {
                            return Err(rollback_error(anyhow::anyhow!(
                                "native engine failed to restore bypass state for sandbox plugin {plugin_index} on track {}",
                                track.id
                            )));
                        }
                        if let Some((stored_hash, current_hash)) = &changed_hash {
                            crate::project::register_changed_plugin(
                                crate::project::ChangedPlugin {
                                    engine_host,
                                    track_id: native_id,
                                    slot: plugin_index as u32,
                                    stored_path: path.to_owned(),
                                    stored_hash: stored_hash.clone(),
                                    current_hash: current_hash.clone(),
                                    state_applied: false,
                                },
                            );
                        }
                        sandbox_index += 1;
                    } else {
                        if track
                            .plugin_bypasses
                            .get(plugin_index)
                            .copied()
                            .unwrap_or(false)
                            && !engine.set_plugin_bypass(native_id, plugin_index as u32, true)
                        {
                            return Err(rollback_error(anyhow::anyhow!(
                            "native engine failed to restore bypass state for sandbox plugin {plugin_index} on track {}",
                            track.id
                        )));
                        }
                        let mut state_applied = true;
                        if let Some(state) = track.sandbox_plugin_states.get(sandbox_index as usize)
                        {
                            if !state.is_empty()
                                && !unsafe {
                                    crate::plugin_sandbox_maintenance::set_sandbox_plugin_state(
                                        crate::audio_engine_delegate_ext::host(engine),
                                        native_id,
                                        sandbox_index,
                                        state,
                                    )
                                }
                            {
                                let (_, state_error) =
                                    crate::plugin_sandbox_maintenance::sandbox_state_error(
                                        crate::audio_engine_delegate_ext::host(engine),
                                        native_id,
                                        sandbox_index,
                                    );
                                let state_error = if state_error.is_empty() {
                                    "state-unavailable".to_owned()
                                } else {
                                    state_error
                                };
                                let state_error =
                                    match crate::plugin_sandbox_status_text::sandbox_failure_hint(
                                        &state_error,
                                    ) {
                                        Some(hint) => format!("{state_error} ({hint})"),
                                        None => state_error,
                                    };
                                // A changed binary may legitimately refuse a
                                // blob captured from its predecessor. The blob
                                // is preserved in the document up to this point
                                // and the refusal is reported via the
                                // changed-plugins diagnostic instead of
                                // rolling back the whole project.
                                if changed_hash.is_none() {
                                    return Err(rollback_error(anyhow::anyhow!(
                                    "native engine failed to restore sandbox plugin state {plugin_index} on track {}: {}",
                                    track.id, state_error
                                )));
                                }
                                state_applied = false;
                            }
                        }
                        sandbox_index += 1;
                        for (parameter_id, value) in track
                            .plugin_parameter_values
                            .get(plugin_index)
                            .into_iter()
                            .flatten()
                            .copied()
                            .enumerate()
                        {
                            if !engine.set_plugin_parameter_without_undo(
                                native_id,
                                plugin_index as u32,
                                parameter_id as u32,
                                value,
                            ) && changed_hash.is_none()
                            {
                                return Err(rollback_error(anyhow::anyhow!(
                                "native engine failed to restore parameter {parameter_id} for sandbox plugin {plugin_index} on track {}",
                                track.id
                            )));
                            }
                        }
                        if let Some((stored_hash, current_hash)) = &changed_hash {
                            crate::project::register_changed_plugin(
                                crate::project::ChangedPlugin {
                                    engine_host,
                                    track_id: native_id,
                                    slot: plugin_index as u32,
                                    stored_path: path.to_owned(),
                                    stored_hash: stored_hash.clone(),
                                    current_hash: current_hash.clone(),
                                    state_applied,
                                },
                            );
                        }
                    }
                } else {
                    if plugin_type > crate::internal_plugin_catalog::MAX_INTERNAL_PLUGIN_TYPE
                        || !engine.add_plugin_silent(native_id, plugin_type)
                    {
                        return Err(rollback_error(anyhow::anyhow!(
                            "native engine failed to restore unsupported plugin {plugin_index} on track {}",
                            track.id
                        )));
                    }
                    if let Some(state) = track.plugin_states.get(plugin_index) {
                        if !state.is_empty()
                            && !engine.set_plugin_state(native_id, plugin_index as u32, state)
                        {
                            return Err(rollback_error(anyhow::anyhow!(
                                "native engine failed to restore plugin state {plugin_index} on track {}",
                                track.id
                            )));
                        }
                    }
                    if track
                        .plugin_bypasses
                        .get(plugin_index)
                        .copied()
                        .unwrap_or(false)
                        && !engine.set_plugin_bypass(native_id, plugin_index as u32, true)
                    {
                        return Err(rollback_error(anyhow::anyhow!(
                            "native engine failed to restore bypass state for plugin {plugin_index} on track {}",
                            track.id
                        )));
                    }
                    for (parameter_id, value) in track
                        .plugin_parameter_values
                        .get(plugin_index)
                        .into_iter()
                        .flatten()
                        .copied()
                        .enumerate()
                    {
                        if !engine.set_plugin_parameter_without_undo(
                            native_id,
                            plugin_index as u32,
                            parameter_id as u32,
                            value,
                        ) {
                            return Err(rollback_error(anyhow::anyhow!(
                                "native engine failed to restore parameter {parameter_id} for plugin {plugin_index} on track {}",
                                track.id
                            )));
                        }
                    }
                }
                // The editor's own state is positional by slot for both kinds
                // of insert, so it is offered once here rather than in each
                // branch above. This is best-effort on purpose: the blob is
                // editor layout, never audio state, so a processor that will
                // not take it must not cost the user the project. The native
                // load path (`native_project_hydrate_plugins`) hands it over
                // the same way and ignores the result for the same reason.
                if let Some(state) = track.plugin_gui_states.get(plugin_index) {
                    if !state.is_empty() {
                        let _ = engine.set_plugin_gui_state(native_id, plugin_index as u32, state);
                        // Engine node kinds do not retain GUI blobs;
                        // stash verbatim (pending until load success)
                        // so the container round-trip preserves them.
                        if let Ok(mut pending) = self.plugin_gui_state_stash_pending.lock() {
                            pending.insert((native_id, plugin_index as u32), state.clone());
                        }
                    }
                }
                // Editor-open intent rides the same pending
                // transaction, seeded HERE with the native track id
                // (the GUI stash above keys native too) — collecting
                // persisted ids pre-hydration would attach the wrong
                // slots after id remapping (round-25 P1-1). Seeded
                // for restored and placeholder slots alike (a relink
                // later in the session inherits the intent); built-in
                // instances have no attachable editor and are dropped
                // by the format check, mirroring the seed helper.
                if let Some(instance) = document.plugin_instances.iter().find(|plugin| {
                    plugin.track_id == track.id && plugin.slot_index == plugin_index as u32
                }) {
                    if instance.editor_open
                        && instance.format != crate::project_contracts::PluginFormat::BuiltIn
                    {
                        if let Ok(mut pending) = self.plugin_editor_open_stash_pending.lock() {
                            pending.insert((native_id, plugin_index as u32));
                        }
                    }
                }
            }
            for (parameter_id, points) in [
                (0u32, &track.volume_automation),
                (1u32, &track.pan_automation),
            ] {
                if !points.is_empty() {
                    let triples = points
                        .iter()
                        .map(|point| (point.time, f64::from(point.value), point.curve))
                        .collect::<Vec<_>>();
                    let packed = crate::automation::curve_eval::pack_lane_triples(&triples);
                    if !engine.set_automation_data(native_id, parameter_id, packed) {
                        return Err(rollback_error(anyhow::anyhow!(
                            "native engine failed to restore automation {} for track {}",
                            parameter_id,
                            track.id
                        )));
                    }
                }
            }
            if !track.track_delay_automation.is_empty() {
                let triples = track
                    .track_delay_automation
                    .iter()
                    .map(|point| (point.time, f64::from(point.value), point.curve))
                    .collect::<Vec<_>>();
                let packed = crate::automation::curve_eval::pack_lane_triples(&triples);
                if !engine.set_track_delay_automation(native_id, packed) {
                    return Err(rollback_error(anyhow::anyhow!(
                        "native engine failed to restore track delay automation for track {}",
                        track.id
                    )));
                }
            }
            for lane in &track.plugin_automation {
                let packed = lane
                    .points
                    .iter()
                    .flat_map(|point| [point.sample as f64, point.normalized, point.curve])
                    .collect();
                if !self.set_plugin_automation(
                    native_id,
                    lane.plugin_index,
                    lane.parameter_id,
                    packed,
                ) {
                    return Err(rollback_error(anyhow::anyhow!(
                        "native engine failed to restore plugin parameter automation for track {} slot {} parameter {}",
                        track.id,
                        lane.plugin_index,
                        lane.parameter_id
                    )));
                }
            }
            native_track_ids.insert(track.id, native_id);
        }
        Ok(native_track_ids)
    }
}

/// Publishes the hydrated graph once, whichever way the track restore leaves.
/// The silent plugin inserts deliberately skip the per-instance structural walk,
/// so exactly one rebuild belongs to the loader.
struct PublishStructureOnExit<'a>(&'a crate::AudioEngine);

impl Drop for PublishStructureOnExit<'_> {
    fn drop(&mut self) {
        self.0.sync_structure_after_load();
    }
}
