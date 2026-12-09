impl ProjectDocument {
    pub fn from_layout_json(
        name: impl Into<String>,
        bpm: f32,
        sample_rate: f64,
        layout_json: &str,
    ) -> Result<Self> {
        Self::from_layout_json_inner(name, bpm, sample_rate, layout_json, None)
    }

    /// [`Self::from_layout_json`] for a save whose project file lives at
    /// `project_path`: region media under the project directory is stored
    /// relative to it (see [`canonical_media_path`]), so the saved folder
    /// stays portable when moved. Media outside the project directory
    /// stays absolute.
    pub fn from_layout_json_for_project(
        name: impl Into<String>,
        bpm: f32,
        sample_rate: f64,
        layout_json: &str,
        project_path: &std::path::Path,
    ) -> Result<Self> {
        let project_dir = project_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        Self::from_layout_json_inner(
            name,
            bpm,
            sample_rate,
            layout_json,
            Some(project_dir.to_path_buf()),
        )
    }

    fn from_layout_json_inner(
        name: impl Into<String>,
        bpm: f32,
        sample_rate: f64,
        layout_json: &str,
        project_dir: Option<std::path::PathBuf>,
    ) -> Result<Self> {
        let layout_tracks: Vec<LayoutTrack> =
            serde_json::from_str(layout_json).context("project layout JSON is malformed")?;
        let mut regions = Vec::new();
        let mut warp_markers = Vec::new();
        let mut tracks = Vec::with_capacity(layout_tracks.len());
        let mut freeze_artifacts = Vec::new();
        let mut sidechain_routes = Vec::new();
        let mut feedback_routes = Vec::new();
        let mut track_ids = HashSet::with_capacity(layout_tracks.len());

        for track in layout_tracks {
            if !track_ids.insert(track.id) {
                bail!("duplicate track id {}", track.id);
            }
            let track_id = track.id;
            for route in &track.sidechain_routes {
                if route.source_id == route.destination_id
                    || route.destination_id != track_id
                    || route.tap_point > 2
                {
                    bail!("invalid sidechain route for track {track_id}");
                }
                sidechain_routes.push(route.clone());
            }
            for route in &track.feedback_routes {
                if route.source_id == route.destination_id
                    || route.source_id != track_id
                    || !route.gain.is_finite()
                    || !(0.0..=2.0).contains(&route.gain)
                {
                    bail!("invalid feedback route for track {track_id}");
                }
                feedback_routes.push(route.clone());
            }
            if track.frozen && !track.frozen_path.trim().is_empty() {
                let bytes = std::fs::read(&track.frozen_path)
                    .with_context(|| format!("frozen audio cache is unreadable: {}", track.frozen_path))?;
                let total_samples = track.frozen_total_samples;
                let sample_rate = track.frozen_sample_rate;
                if total_samples == 0 || sample_rate == 0 {
                    bail!("frozen audio metadata is invalid for track {track_id}");
                }
                freeze_artifacts.push(FreezeArtifactContract {
                    track_id,
                    project_generation: 1,
                    audio_generation: 1,
                    total_samples,
                    sample_rate,
                    path: track.frozen_path.clone(),
                    content_checksum: crate::persistence::PersistenceOrchestrator::calculate_checksum(&bytes),
                });
            }
            tracks.push(ProjectTrack {
                id: track.id,
                name: track.name,
                track_type: track.track_type,
                volume: track.volume,
                pan: track.pan,
                spatial_x: track.spatial_x,
                spatial_y: track.spatial_y,
                spatial_z: track.spatial_z,
                muted: track.muted,
                solo: track.solo,
                record_armed: track.record_armed,
                phase_invert: track.phase_invert,
                follow_chord_track: track.follow_chord_track,
                color: track.color,
                hidden: track.hidden,
                input_monitor_mode: track.input_monitor_mode,
                deactivated: track.deactivated,
                track_delay_samples: track.track_delay_samples,
                volume_automation: track.volume_automation.clone(),
                pan_automation: track.pan_automation.clone(),
                track_delay_automation: track.track_delay_automation.clone(),
                plugin_automation: track.plugin_automation.clone(),
                plugin_types: track.plugin_types.clone(),
                plugin_bypasses: plugin_bypasses(&track.plugin_bypasses, track.plugin_types.len())?,
                plugin_parameter_values: plugin_parameter_values(
                    &track.plugin_parameter_values,
                    track.plugin_types.len(),
                )?,
                plugin_states: track
                    .plugin_state_hex
                    .iter()
                    .map(|encoded| decode_hex(encoded))
                    .collect::<Result<Vec<_>>>()?,
                plugin_gui_states: {
                    let decoded = track.plugin_gui_state_hex
                        .iter()
                        .map(|encoded| decode_hex(encoded))
                        .collect::<Result<Vec<_>>>()?;
                    if decoded.is_empty() { vec![Vec::new(); track.plugin_types.len()] } else { decoded }
                },
                plugin_state_versions: state_versions(
                    &track.plugin_state_versions,
                    track.plugin_state_hex.len(),
                )?,
                sandbox_plugin_paths: track.sandbox_plugin_paths.clone(),
                sandbox_plugin_states: track
                    .sandbox_plugin_state_hex
                    .iter()
                    .map(|encoded| decode_hex(encoded))
                    .collect::<Result<Vec<_>>>()?,
                sandbox_plugin_state_versions: state_versions(
                    &track.sandbox_plugin_state_versions,
                    track.sandbox_plugin_state_hex.len(),
                )?,
                expression_map: track.expression_map.iter().cloned().map(|mut entry| {
                    if entry.name.trim().is_empty() {
                        entry.name = format!("Articulation {}", entry.articulation_id);
                    }
                    if entry.outputs.is_empty() {
                        if let Some(note) = entry.keyswitch_pitch {
                            entry.outputs.push(crate::project_contracts::ExpressionMapOutput::KeySwitch {
                                note, velocity: 127, length_ticks: 0,
                            });
                        }
                    }
                    entry
                }).collect(),
                expression_map_pro: track.expression_map_pro.clone(),
            });
            for region in track.regions {
                for (index, marker) in region.warp_markers.iter().enumerate() {
                    warp_markers.push(WarpMarkerContract {
                        marker_id: format!("region:{}:warp:{index}", region.id),
                        region_id: region.id,
                        source_sample: region.source_offset.saturating_add(marker.source_sample),
                        timeline_sample: region.start.saturating_add(marker.timeline_sample),
                        algorithm: "linear-anchor-map".into(),
                        pitch_semitones: 0.0,
                        transient: marker.transient,
                        analysis_generation: 0,
                        cache_generation: 0,
                    });
                }
                regions.push(ProjectRegion {
                    id: region.id,
                    track_id,
                    name: region.name,
                    path: region.path,
                    start: region.start,
                    length: region.len,
                    source_length: region.source_length,
                    source_sample_rate: if region.source_sample_rate == 0 {
                        sample_rate.round().clamp(8_000.0, 384_000.0) as u32
                    } else {
                        region.source_sample_rate
                    },
                    source_offset: region.source_offset,
                    base_source_offset: region.base_source_offset,
                    base_length: region.base_length,
                    base_start: region.base_start,
                    muted: region.muted,
                    locked: region.locked,
                    clip_gain: region.clip_gain,
                    fade_in_samples: region.fade_in_samples,
                    fade_out_samples: region.fade_out_samples,
                    fade_in_shape: region.fade_in_shape,
                    fade_out_shape: region.fade_out_shape,
                    warp_ratio: region.warp_ratio,
                    pitch_preserve_warp: region.pitch_preserve_warp,
                    pitch_semitones: region.pitch_semitones,
                    reverse: region.reverse,
                    loop_count: region.loop_count,
                    sync_group: region.sync_group,
                    processing_history: region.processing_history.clone(),
                    range_edits: region.range_edits.clone(),
                    audio_note_segments: region.audio_note_segments.clone(),
                });
            }
        }

        // Missing-plugin placeholders (see `register_missing_plugin_placeholder`):
        // the live chain holds a bypassed passthrough node under a synthetic
        // `builtin://` path, so re-emit the stored identity/state/params here,
        // where the saved document is derived from layout. Without this the
        // first save after a load on a machine without the plugin installed
        // would silently rewrite the slot to the placeholder and lose the
        // state blob it was meant to preserve.
        for track in &mut tracks {
            let mut sandbox_ordinal = 0usize;
            for slot_index in 0..track.plugin_types.len() {
                if track.plugin_types[slot_index] != u32::MAX {
                    continue;
                }
                let placeholder_path = track
                    .sandbox_plugin_paths
                    .get(sandbox_ordinal)
                    .cloned()
                    .unwrap_or_default();
                if let Some(entry) = missing_plugin_placeholder_for_path(&placeholder_path) {
                    if let Some(path) = track.sandbox_plugin_paths.get_mut(sandbox_ordinal) {
                        *path = entry.stored_path.clone();
                    }
                    if let Some(state) = track.sandbox_plugin_states.get_mut(sandbox_ordinal) {
                        *state = entry.state_blob.clone();
                    }
                    if let Some(values) = track.plugin_parameter_values.get_mut(slot_index) {
                        *values = entry.parameter_values.clone();
                    }
                    if let Some(gui_state) = track.plugin_gui_states.get_mut(slot_index) {
                        *gui_state = entry.gui_state.clone();
                    }
                    if let Some(bypassed) = track.plugin_bypasses.get_mut(slot_index) {
                        *bypassed = entry.bypassed;
                    }
                }
                sandbox_ordinal += 1;
            }
        }

        let mut plugin_instances = Vec::new();
        for track in &tracks {
            let mut sandbox_index = 0usize;
            for (slot_index, plugin_type) in track.plugin_types.iter().copied().enumerate() {
                let (mut format, mut bundle_path, mut plugin_id, state_blob, capability, mut binary_hash) =
                    if plugin_type == u32::MAX {
                        let path = track
                            .sandbox_plugin_paths
                            .get(sandbox_index)
                            .cloned()
                            .unwrap_or_default();
                        let id = std::path::Path::new(&path)
                            .file_stem()
                            .and_then(|value| value.to_str())
                            .filter(|value| !value.is_empty())
                            .unwrap_or("external-plugin")
                            .to_owned();
                        let state = track
                            .sandbox_plugin_states
                            .get(sandbox_index)
                            .cloned()
                            .unwrap_or_default();
                        let binary_hash = crate::plugin_catalog::binary_hash_for_path(&path)
                            .unwrap_or_default();
                        sandbox_index += 1;
                        (
                            plugin_format_for_path(&path),
                            path,
                            id,
                            state,
                            "sandbox".to_owned(),
                            binary_hash,
                        )
                    } else {
                        (
                            PluginFormat::BuiltIn,
                            format!("builtin://{plugin_type}"),
                            format!("builtin:{plugin_type}"),
                            track
                                .plugin_states
                                .get(slot_index)
                                .cloned()
                                .unwrap_or_default(),
                            "builtin".to_owned(),
                            String::new(),
                        )
                    };
                // A placeholder slot re-emits its stored identity verbatim:
                // the file-stem plugin id and the freshly computed hash of a
                // path that does not exist on this machine would both be
                // wrong (empty hash, derived id) and would break relink.
                if let Some(entry) = missing_plugin_placeholder_for_path(&bundle_path).or_else(|| {
                    // The track overlay above already replaced the marker
                    // path with the stored one, so match the record by its
                    // (native track, slot, stored path) identity instead.
                    missing_plugin_placeholder_for_stored_slot(
                        track.id,
                        slot_index as u32,
                        &bundle_path,
                    )
                }) {
                    format = plugin_format_for_path(&entry.stored_path);
                    bundle_path = entry.stored_path.clone();
                    plugin_id = entry.plugin_id.clone();
                    binary_hash = entry.binary_hash.clone();
                }
                let output_buses =
                    crate::project_contracts::plugin_output_buses_for_path(&bundle_path);
                plugin_instances.push(PluginInstanceContract {
                    instance_id: format!("track:{}:slot:{}", track.id, slot_index),
                    track_id: track.id,
                    slot_index: slot_index as u32,
                    format,
                    bundle_path,
                    plugin_id,
                    bus_layout: Vec::new(),
                    // Stamp the probe-reported output-bus manifest
                    // registered for this binary (probe at insert /
                    // strip display, or carried from the loaded
                    // document): hydration rebuilds instances from
                    // live tracks, so without this the manifest
                    // would silently drop to unknown on save.
                    output_buses,
                    component_ids: Vec::new(),
                    input_channels: 0,
                    output_channels: 2,
                    sidechain_channels: 0,
                    parameter_ids: Vec::new(),
                    parameter_values: track
                        .plugin_parameter_values
                        .get(slot_index)
                        .cloned()
                        .unwrap_or_default(),
                    latency_samples: 0,
                    state_blob,
                    gui_state: track.plugin_gui_states.get(slot_index).cloned().unwrap_or_default(),
                    bypassed: track.plugin_bypasses.get(slot_index).copied().unwrap_or(false),
                    offline: false,
                    quarantined: false,
                    binary_hash,
                    capability,
                    plugin_version: String::new(),
                    architecture: std::env::consts::ARCH.to_owned(),
                    state_schema_version: PLUGIN_STATE_SCHEMA_VERSION,
                    state_generation: 0,
                    kind: None,
                });
            }
        }

        let document = Self {
            schema_version: PROJECT_SCHEMA_VERSION,
            contract_version: PROJECT_CONTRACT_VERSION,
            project_id: new_project_id(),
            metadata: ProjectMetadata {
                name: name.into(),
                version: PROJECT_SCHEMA_VERSION,
                bpm,
                tracks_count: track_ids.len() as u32,
                key_root: 0,
                scale_type: 0,
            },
            sample_rate,
            master_gain: 1.0,
            cycle_start_sample: 0,
            cycle_end_sample: 0,
            cycle_enabled: false,
            punch_start_sample: None,
            punch_end_sample: None,
            punch_enabled: false,
            metronome_enabled: false,
            aux_track_ids: Vec::new(),
            tracks,
            regions,
            plugin_instances,
            midi_learn_mappings: Vec::new(),
            midi_notes: Vec::new(),
            chord_track: Vec::new(),
            midi_events: Vec::new(),
            tempo_events: Vec::new(),
            time_signature_events: Vec::new(),
            macro_mappings: Vec::new(),
            macro_values: Vec::new(),
            warp_markers,
            render_targets: Vec::new(),
            freeze_artifacts,
            sidechain_routes,
            feedback_routes,
            audio_routes: Vec::new(),
            audio_input_assignments: Vec::new(),
            step_sequencer_patterns: Vec::new(),
            openutau_vocals: Vec::new(),
            comp_takes: Vec::new(),
            comp_segments: Vec::new(),
            track_stacks: Vec::new(),
            track_stack_base_volumes: Vec::new(),
            markers: Vec::new(),
            arranger_sections: Vec::new(),
            groove_templates: Vec::new(),
            hitpoints: Vec::new(),
            clip_controller_events: Vec::new(),
            vca_groups: Vec::new(),
            hardware_inserts: Vec::new(),
            control_room: None,
            mix_snapshots: Vec::new(),
            ara2_document: None,
        };
        let mut document = document;
        if let Some(project_dir) = &project_dir {
            relativize_region_paths_for_project(&mut document, project_dir);
        }
        document.canonicalize_automation_lanes();
        document.validate()?;
        Ok(document)
    }
}

/// Resolves a stored media path the way project loading does: absolute
/// paths are used as-is, relative paths resolve against the project
/// directory. With no project directory a relative path stays as-is
/// (process-relative), matching the pre-portability behaviour.
pub(crate) fn resolve_media_path(
    stored: &str,
    project_dir: Option<&std::path::Path>,
) -> std::path::PathBuf {
    let path = std::path::Path::new(stored);
    if path.is_absolute() {
        return path.to_path_buf();
    }
    match project_dir {
        Some(dir) => dir.join(path),
        None => path.to_path_buf(),
    }
}

/// Canonicalizes a media path for the document when the file is reachable
/// on disk; unreachable paths (foreign archives, moved media) keep their
/// literal form so a save never invents a path.
///
/// When `project_dir` is given and the canonicalized file lies strictly
/// under the canonicalized project directory, the path is stored
/// relative to that directory (the portable form a moved project folder
/// resolves again at load). Files outside the project directory stay
/// absolute (their canonical form). A relative path containing a `..`
/// component is returned literally so document validation keeps
/// refusing escaping paths instead of this helper laundering them into
/// absolute ones.
pub(crate) fn canonical_media_path(
    path: &str,
    project_dir: Option<&std::path::Path>,
) -> String {
    if path.is_empty() || path.contains('\0') {
        return path.to_owned();
    }
    let stored = std::path::Path::new(path);
    if !stored.is_absolute()
        && stored
            .components()
            .any(|component| component == std::path::Component::ParentDir)
    {
        return path.to_owned();
    }
    let candidate = resolve_media_path(path, project_dir);
    let Ok(canonical_asset) = std::fs::canonicalize(&candidate) else {
        return path.to_owned();
    };
    if let Some(dir) = project_dir {
        if let Ok(canonical_dir) = std::fs::canonicalize(dir) {
            if canonical_asset != canonical_dir {
                if let Ok(relative) = canonical_asset.strip_prefix(&canonical_dir) {
                    if !relative.as_os_str().is_empty() {
                        let text = relative.to_string_lossy().into_owned();
                        return if cfg!(windows) {
                            text.replace('\\', "/")
                        } else {
                            text
                        };
                    }
                }
            }
        }
    }
    canonical_asset.to_string_lossy().into_owned()
}

/// Rewrites every region path in `document` through
/// [`canonical_media_path`] against `project_dir`: media under the
/// project directory becomes relative, media outside it stays
/// (canonical) absolute, and unreachable paths keep their literal form.
/// Idempotent, so a document already stored relative round-trips
/// unchanged through a second save.
pub(crate) fn relativize_region_paths_for_project(
    document: &mut ProjectDocument,
    project_dir: &std::path::Path,
) {
    for region in &mut document.regions {
        region.path = canonical_media_path(&region.path, Some(project_dir));
    }
}

/// Synthetic worker path handed to the chain for a missing plugin slot. The
/// worker treats every `builtin://` path as its passthrough body, and the
/// suffix makes the path unique per slot (the chain rejects duplicate
/// sandbox paths on one track) and recognizable at save time.
pub(crate) const MISSING_PLUGIN_PLACEHOLDER_PREFIX: &str = "builtin://hirari-missing-plugin-";

/// Stored identity of one sandbox slot whose binary could not be
/// instantiated at load. The live slot is a bypassed passthrough placeholder
/// node; this record is what a save re-emits (above) and what a relink
/// matches against the catalog by `binary_hash`.
#[derive(Clone, Debug)]
pub(crate) struct MissingPluginPlaceholder {
    pub engine_host: usize,
    /// Native (engine) track id, the id every runtime API addresses.
    pub track_id: u32,
    /// Chain slot index (`plugin_types` position), not sandbox ordinal.
    pub slot: u32,
    pub placeholder_path: String,
    pub stored_path: String,
    pub plugin_id: String,
    pub binary_hash: String,
    pub state_blob: Vec<u8>,
    pub gui_state: Vec<u8>,
    pub parameter_values: Vec<f32>,
    pub bypassed: bool,
    pub reason: String,
}

/// One slot whose binary exists at the stored path but whose content hash
/// no longer matches the hash captured when the project was saved.
#[derive(Clone, Debug)]
pub(crate) struct ChangedPlugin {
    pub engine_host: usize,
    pub track_id: u32,
    pub slot: u32,
    pub stored_path: String,
    pub stored_hash: String,
    pub current_hash: String,
    /// Whether the preserved state blob was actually accepted by the new
    /// binary during load. When false the blob could not be applied; it is
    /// reported here instead of being silently dropped (see loading.rs).
    pub state_applied: bool,
}

#[derive(Default)]
struct PluginLoadDiagnostics {
    missing: Vec<MissingPluginPlaceholder>,
    changed: Vec<ChangedPlugin>,
}

fn pending_plugin_load_diagnostics() -> &'static std::sync::Mutex<PluginLoadDiagnostics> {
    static PENDING: std::sync::OnceLock<std::sync::Mutex<PluginLoadDiagnostics>> =
        std::sync::OnceLock::new();
    PENDING.get_or_init(|| std::sync::Mutex::new(PluginLoadDiagnostics::default()))
}

fn active_plugin_load_diagnostics() -> &'static std::sync::Mutex<PluginLoadDiagnostics> {
    static ACTIVE: std::sync::OnceLock<std::sync::Mutex<PluginLoadDiagnostics>> =
        std::sync::OnceLock::new();
    ACTIVE.get_or_init(|| std::sync::Mutex::new(PluginLoadDiagnostics::default()))
}

fn lock_diagnostics(
    diagnostics: &'static std::sync::Mutex<PluginLoadDiagnostics>,
) -> std::sync::MutexGuard<'static, PluginLoadDiagnostics> {
    diagnostics
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

static PLACEHOLDER_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Starts a load's diagnostics collection: only entries registered after
/// this point can be committed, so a rolled-back load never displaces the
/// diagnostics of the project it failed to replace.
pub(crate) fn begin_plugin_load_diagnostics(engine_host: usize) {
    let mut pending = lock_diagnostics(pending_plugin_load_diagnostics());
    pending.missing.retain(|entry| entry.engine_host != engine_host);
    pending.changed.retain(|entry| entry.engine_host != engine_host);
}

/// Promotes the pending diagnostics of a successful load to the active set
/// consulted by save and by the diagnostic APIs.
pub(crate) fn commit_plugin_load_diagnostics(engine_host: usize) {
    let pending = lock_diagnostics(pending_plugin_load_diagnostics());
    let mut active = lock_diagnostics(active_plugin_load_diagnostics());
    active.missing.retain(|entry| entry.engine_host != engine_host);
    active.changed.retain(|entry| entry.engine_host != engine_host);
    let moved_missing: Vec<MissingPluginPlaceholder> = pending
        .missing
        .iter()
        .filter(|entry| entry.engine_host == engine_host)
        .cloned()
        .collect();
    active.missing.extend(moved_missing);
    let moved_changed: Vec<ChangedPlugin> = pending
        .changed
        .iter()
        .filter(|entry| entry.engine_host == engine_host)
        .cloned()
        .collect();
    active.changed.extend(moved_changed);
}

/// Records one missing slot in the pending set and returns the synthetic
/// placeholder path to insert into the chain.
pub(crate) fn register_missing_plugin_placeholder(
    mut entry: MissingPluginPlaceholder,
) -> String {
    let sequence = PLACEHOLDER_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    entry.placeholder_path = format!("{MISSING_PLUGIN_PLACEHOLDER_PREFIX}{sequence}");
    let placeholder_path = entry.placeholder_path.clone();
    let mut pending = lock_diagnostics(pending_plugin_load_diagnostics());
    pending.missing.retain(|existing| {
        !(existing.engine_host == entry.engine_host
            && existing.track_id == entry.track_id
            && existing.slot == entry.slot)
    });
    pending.missing.push(entry);
    placeholder_path
}

pub(crate) fn remove_pending_missing_plugin_placeholder(
    engine_host: usize,
    track_id: u32,
    slot: u32,
) {
    let mut pending = lock_diagnostics(pending_plugin_load_diagnostics());
    pending.missing.retain(|entry| {
        !(entry.engine_host == engine_host && entry.track_id == track_id && entry.slot == slot)
    });
}

pub(crate) fn register_changed_plugin(entry: ChangedPlugin) {
    let mut pending = lock_diagnostics(pending_plugin_load_diagnostics());
    pending.changed.retain(|existing| {
        !(existing.engine_host == entry.engine_host
            && existing.track_id == entry.track_id
            && existing.slot == entry.slot)
    });
    pending.changed.push(entry);
}

/// Active missing slots for one engine, in registration (slot) order.
pub(crate) fn active_missing_plugin_placeholders(engine_host: usize) -> Vec<MissingPluginPlaceholder> {
    lock_diagnostics(active_plugin_load_diagnostics())
        .missing
        .iter()
        .filter(|entry| entry.engine_host == engine_host)
        .cloned()
        .collect()
}

/// Active changed plugins for one engine, in registration (slot) order.
pub(crate) fn active_changed_plugins(engine_host: usize) -> Vec<ChangedPlugin> {
    lock_diagnostics(active_plugin_load_diagnostics())
        .changed
        .iter()
        .filter(|entry| entry.engine_host == engine_host)
        .cloned()
        .collect()
}

/// The active placeholder record for a live-chain path, if any. Keyed by
/// the globally unique synthetic path, so save-time derivation needs no
/// engine handle.
pub(crate) fn missing_plugin_placeholder_for_path(
    placeholder_path: &str,
) -> Option<MissingPluginPlaceholder> {
    if !placeholder_path.starts_with(MISSING_PLUGIN_PLACEHOLDER_PREFIX) {
        return None;
    }
    lock_diagnostics(active_plugin_load_diagnostics())
        .missing
        .iter()
        .find(|entry| entry.placeholder_path == placeholder_path)
        .cloned()
}

/// The active placeholder record for a saved slot identity (native track,
/// slot, stored path). Save derivation uses this after the track overlay
/// has already replaced the synthetic marker path with the stored one.
pub(crate) fn missing_plugin_placeholder_for_stored_slot(
    track_id: u32,
    slot: u32,
    stored_path: &str,
) -> Option<MissingPluginPlaceholder> {
    lock_diagnostics(active_plugin_load_diagnostics())
        .missing
        .iter()
        .find(|entry| {
            entry.track_id == track_id && entry.slot == slot && entry.stored_path == stored_path
        })
        .cloned()
}

/// Drops one committed missing record (a successful relink consumed it).
pub(crate) fn remove_active_missing_plugin_placeholder(
    engine_host: usize,
    track_id: u32,
    slot: u32,
) -> Option<MissingPluginPlaceholder> {
    let mut active = lock_diagnostics(active_plugin_load_diagnostics());
    let index = active.missing.iter().position(|entry| {
        entry.engine_host == engine_host && entry.track_id == track_id && entry.slot == slot
    })?;
    Some(active.missing.remove(index))
}

#[cfg(test)]
mod canonical_media_path_tests {
    use super::*;

    fn fixture_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-canonical-media-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("canonical media fixture dir");
        dir
    }

    #[test]
    fn relativizes_paths_under_the_project_dir_only() {
        let root = fixture_dir("relativize");
        let project_dir = root.join("proj");
        let audio_dir = project_dir.join("audio");
        std::fs::create_dir_all(&audio_dir).expect("audio fixture dir");
        let inside = audio_dir.join("take.wav");
        std::fs::write(&inside, b"inside").expect("inside fixture");
        let outside_dir = root.join("elsewhere");
        std::fs::create_dir_all(&outside_dir).expect("outside fixture dir");
        let outside = outside_dir.join("external.wav");
        std::fs::write(&outside, b"outside").expect("outside fixture");

        // Under the project dir: stored relative, with `/` separators.
        let stored = canonical_media_path(&inside.to_string_lossy(), Some(&project_dir));
        assert_eq!(stored, "audio/take.wav", "under-project media must relativize");

        // Already-relative input under the project dir stays the same
        // relative form (idempotent second save).
        let stored_again = canonical_media_path(&stored, Some(&project_dir));
        assert_eq!(stored_again, stored, "relativizing must be idempotent");

        // Outside the project dir: canonical absolute, never relative.
        let stored_outside =
            canonical_media_path(&outside.to_string_lossy(), Some(&project_dir));
        assert!(
            std::path::Path::new(&stored_outside).is_absolute(),
            "outside-project media must stay absolute: {stored_outside}"
        );
        assert_eq!(
            std::fs::canonicalize(&stored_outside).expect("outside target canonicalizes"),
            std::fs::canonicalize(&outside).expect("outside fixture canonicalizes"),
        );

        // Unreachable paths keep their literal form so a save never
        // invents a path.
        let missing = project_dir.join("audio").join("gone.wav");
        let missing_text = missing.to_string_lossy().into_owned();
        assert_eq!(
            canonical_media_path(&missing_text, Some(&project_dir)),
            missing_text,
            "missing media must keep its literal path"
        );

        // Escaping relative paths stay literal so validation refuses them.
        assert_eq!(
            canonical_media_path("../outside.wav", Some(&project_dir)),
            "../outside.wav",
            "escaping relative paths must not be laundered into absolute ones"
        );

        // Load resolution mirrors the relativized form: relative joins
        // the project dir, absolute is used as-is.
        assert_eq!(
            resolve_media_path("audio/take.wav", Some(&project_dir)),
            project_dir.join("audio").join("take.wav"),
        );
        assert_eq!(
            resolve_media_path(&outside.to_string_lossy(), Some(&project_dir)),
            outside,
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn from_layout_json_for_project_relativizes_under_project_paths() {
        let root = fixture_dir("layout-for-project");
        let project_dir = root.join("proj");
        let inside = project_dir.join("audio").join("take.wav");
        std::fs::create_dir_all(inside.parent().expect("audio parent"))
            .expect("audio fixture dir");
        std::fs::write(&inside, b"inside").expect("inside fixture");
        let layout = format!(
            r#"[{{"id":7,"name":"Keys","regions":[{{"id":3,"name":"Take","start":0,"len":2048,"path":{}}}]}}]"#,
            serde_json::Value::String(inside.to_string_lossy().into_owned())
        );
        let project_path = project_dir.join("session.hirari");

        let portable = ProjectDocument::from_layout_json_for_project(
            "Demo",
            120.0,
            48_000.0,
            &layout,
            &project_path,
        )
        .expect("layout for project must build");
        assert_eq!(
            portable.regions[0].path, "audio/take.wav",
            "project-known derivation must store relative paths"
        );

        // The project-less derivation keeps the layout's path verbatim.
        let plain =
            ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, &layout)
                .expect("plain layout must build");
        assert_eq!(plain.regions[0].path, inside.to_string_lossy().into_owned());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn without_project_dir_only_canonicalizes_reachable_paths() {
        let root = fixture_dir("no-project");
        let file = root.join("take.wav");
        std::fs::write(&file, b"data").expect("fixture");
        let stored = canonical_media_path(&file.to_string_lossy(), None);
        assert_eq!(
            std::fs::canonicalize(&stored).expect("stored path canonicalizes"),
            std::fs::canonicalize(&file).expect("fixture canonicalizes"),
            "no-project canonicalization must name the same file"
        );
        let missing = root.join("gone.wav");
        let missing_text = missing.to_string_lossy().into_owned();
        assert_eq!(canonical_media_path(&missing_text, None), missing_text);
        let _ = std::fs::remove_dir_all(&root);
    }
}
