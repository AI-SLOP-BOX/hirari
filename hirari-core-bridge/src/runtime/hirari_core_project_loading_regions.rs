//! Region restore, sidechains/feedback/audio routes and freeze caches,
//! split out of hirari_core_project_loading.rs.
use super::*;

impl HirariCore {
    pub(super) fn restore_project_elements(
        &self,
        document: &ProjectDocument,
        engine: &crate::AudioEngine,
        sample_rate: u32,
        resolved_region_paths: &[String],
        native_track_ids: &std::collections::HashMap<u32, u32>,
        project_parent: &std::path::Path,
        rollback_error: &dyn Fn(anyhow::Error) -> anyhow::Error,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &super::LoadProgress,
    ) -> anyhow::Result<std::collections::HashMap<u32, u32>> {
        // Region IDs are allocated by the native engine. Since the project was
        // reset immediately above, the first imported region is deterministic;
        // use the native layout after each import to obtain its actual ID.
        let mut used_native_region_ids = std::collections::HashSet::new();
        let mut native_region_ids = std::collections::HashMap::with_capacity(document.regions.len());
        // Import every region first, then read the layout ONCE. The old loop
        // re-serialized and re-parsed the entire native layout after every
        // single import to learn the new region's id — an O(N²) JSON round
        // trip that dominated large-project loads (61% of a 24-track,
        // 1536-region offline render's wall time was serde_json in here).
        // Matching runs below against one post-import snapshot; the used-id
        // dedup keeps duplicate (path, start, length) imports deterministic,
        // exactly as the per-import diff did.
        let mut import_order: Vec<(usize, u32)> = Vec::with_capacity(document.regions.len());
        for (index, (region, region_path)) in document
            .regions
            .iter()
            .zip(resolved_region_paths.iter())
            .enumerate()
        {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(rollback_error(anyhow::anyhow!("project load cancelled")));
            }
            progress.bump();
            if native_region_ids.contains_key(&region.id) {
                return Err(rollback_error(anyhow::anyhow!(
                    "project contains duplicate region id {}",
                    region.id
                )));
            }
            let native_track_id = *native_track_ids
                .get(&region.track_id)
                .ok_or_else(|| anyhow::anyhow!("region references an unknown track"))
                .map_err(rollback_error)?;
            // Import at the desired clip start first. The decoder reports the
            // actual source rate through the native layout, which also lets
            // legacy project files without this metadata hydrate correctly.
            // Video regions carry no decoded audio: re-insert them with
            // their stored geometry instead of failing the load on a
            // non-audio media file.
            let is_video_track = document
                .tracks
                .iter()
                .find(|track| track.id == region.track_id)
                .is_some_and(|track| track.track_type == "Video");
            let imported = if is_video_track {
                let source_rate = if region.source_sample_rate > 0 {
                    f64::from(region.source_sample_rate)
                } else {
                    f64::from(sample_rate)
                };
                let source_length = if region.source_length > 0 {
                    region.source_length
                } else {
                    region.length
                };
                crate::region_jobs::add_video_region(
                    crate::audio_engine_delegate_ext::host(engine),
                    native_track_id,
                    region_path.as_bytes(),
                    region.start,
                    source_rate,
                    region.length,
                    source_length,
                )
                .is_some()
            } else {
                engine.add_region(native_track_id, region_path, region.start as f64)
            };
            if !imported {
                return Err(rollback_error(anyhow::anyhow!(
                    "native engine failed to import region {}",
                    region.id
                )));
            }
            import_order.push((index, native_track_id));
        }
        let layout = engine.project_layout_json();
        let native_regions: Vec<NativeLayoutTrack> = serde_json::from_str(&layout)
            .context("native engine returned malformed project layout")
            .map_err(rollback_error)?;
        for (index, native_track_id) in import_order {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(rollback_error(anyhow::anyhow!("project load cancelled")));
            }
            progress.bump();
            let region = &document.regions[index];
            let region_path = resolved_region_paths[index].as_str();
            let native_region = native_regions
                .iter()
                .filter(|track| track.id == native_track_id)
                .flat_map(|track| track.regions.iter())
                .find(|candidate| {
                    candidate.path == region_path
                        && candidate.start == region.start
                        && (region.base_length > 0 || candidate.len == region.length)
                        && !used_native_region_ids.contains(&candidate.id)
                })
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "native engine did not preserve region position for {}",
                        region.id
                    )
                })
                .map_err(rollback_error)?;
            used_native_region_ids.insert(native_region.id);
            native_region_ids.insert(region.id, native_region.id);
            let source_rate = if native_region.source_sample_rate == 0 {
                if region.source_sample_rate == 0 {
                    sample_rate as f64
                } else {
                    f64::from(region.source_sample_rate)
                }
            } else {
                f64::from(native_region.source_sample_rate)
            };
            // The stored origin is authoritative when the document
            // carries one: deriving it from the source trim absorbs
            // slip edits (which move source_offset but not start or
            // base_start) into the untrimmed origin. Legacy documents
            // without the field fall back to the derivation.
            let base_start = if let Some(stored_base_start) = region.base_start {
                stored_base_start
            } else {
                let source_trim = region
                    .source_offset
                    .saturating_sub(region.base_source_offset);
                let source_per_timeline = region.warp_ratio * source_rate / sample_rate as f64;
                let timeline_trim = (source_trim as f64 / source_per_timeline).ceil();
                if !timeline_trim.is_finite() || timeline_trim < 0.0 ||
                    timeline_trim > region.start as f64 {
                    return Err(rollback_error(anyhow::anyhow!(
                        "region {} trim exceeds its timeline position", region.id
                    )));
                }
                region.start - timeline_trim as u64
            };
            if !engine.move_region(native_track_id, native_region.id, base_start as f64) {
                return Err(rollback_error(anyhow::anyhow!(
                    "native engine failed to restore region origin {}", region.id
                )));
            }
            let source_length = if region.source_length > 0 {
                region.source_length
            } else {
                let inferred = (region.length as f64 * source_rate / sample_rate as f64).round();
                if !inferred.is_finite() || inferred < 1.0 || inferred > u64::MAX as f64 {
                    return Err(rollback_error(anyhow::anyhow!(
                        "region {} source duration is out of range", region.id
                    )));
                }
                inferred as u64
            };
            let trim_base_length = if region.base_length > 0 {
                region.base_length
            } else {
                native_region.source_length
            };
            let trim_base_source_offset = if region.base_length > 0 {
                region.base_source_offset
            } else {
                0
            };
            let warp_markers = document
                .warp_markers
                .iter()
                .filter(|marker| marker.region_id == region.id)
                .collect::<Vec<_>>();
            let warp_sources = warp_markers
                .iter()
                .map(|marker| marker.source_sample.saturating_sub(region.source_offset))
                .collect::<Vec<_>>();
            let warp_timeline = warp_markers
                .iter()
                .map(|marker| marker.timeline_sample.saturating_sub(region.start))
                .collect::<Vec<_>>();
            let warp_transients = warp_markers
                .iter()
                .map(|marker| u8::from(marker.transient))
                .collect::<Vec<_>>();
            let trim_ok = if trim_base_length > 0 {
                let source_start = region.source_offset.saturating_sub(trim_base_source_offset);
                let start_norm = source_start as f64 / trim_base_length as f64;
                let end_norm = source_start.saturating_add(source_length) as f64
                    / trim_base_length as f64;
                engine.set_region_trim(
                    native_track_id,
                    native_region.id,
                    start_norm as f32,
                    end_norm as f32,
                )
            } else {
                true
            };
            // The document stores fades as absolute samples, but the native
            // setter takes timeline-normalized fractions (matching how it
            // derives them from its own state: fadeInSamples / len).
            // Passing raw samples rejected every region whose default
            // 64-sample fades exceeded the 0..1 range, so no
            // natively-created project could be reloaded at all.
            let fade_base = region.length.max(1) as f64;
            let fade_in = (region.fade_in_samples as f64 / fade_base).clamp(0.0, 1.0) as f32;
            let fade_out =
                (region.fade_out_samples as f64 / fade_base).clamp(0.0, 1.0) as f32;
            // Each envelope setter is checked separately so a failure names
            // the step instead of the whole region: a single combined
            // boolean hid which of the eleven calls rejected the restore.
            macro_rules! restore_step {
                ($label:literal, $call:expr) => {
                    if !$call {
                        return Err(rollback_error(anyhow::anyhow!(
                            "native engine failed to restore region envelope {} at {}",
                            region.id,
                            $label
                        )));
                    }
                };
            }
            restore_step!(
                "gain",
                engine.set_region_gain(native_track_id, native_region.id, region.clip_gain)
            );
            restore_step!(
                "muted",
                engine.set_region_muted(native_track_id, native_region.id, region.muted)
            );
            if !trim_ok {
                return Err(rollback_error(anyhow::anyhow!(
                    "native engine failed to restore region envelope {} at trim",
                    region.id
                )));
            }
            restore_step!(
                "reverse",
                engine.set_region_reverse(native_track_id, native_region.id, region.reverse)
            );
            restore_step!(
                "warp_ratio",
                engine.set_region_warp_ratio(
                    native_track_id,
                    native_region.id,
                    region.warp_ratio
                )
            );
            // Fades must land after trim and warp: the setter derives the
            // sample counts from the current single-pass length, and the
            // document's fractions only round-trip against the final
            // geometry. Restoring them earlier made every warped clip's
            // fades scale by the warp factor across a save/load cycle.
            restore_step!(
                "fades",
                engine.set_region_fades(native_track_id, native_region.id, fade_in, fade_out)
            );
            restore_step!(
                "fade_shapes",
                engine.set_region_fade_shapes(
                    native_track_id,
                    native_region.id,
                    region.fade_in_shape,
                    region.fade_out_shape
                )
            );
            restore_step!(
                "pitch_preserve_warp",
                engine.set_region_pitch_preserve_warp(
                    native_track_id,
                    native_region.id,
                    region.pitch_preserve_warp
                )
            );
            restore_step!(
                "pitch_semitones",
                engine.set_region_pitch_semitones(
                    native_track_id,
                    native_region.id,
                    region.pitch_semitones
                )
            );
            restore_step!(
                "loop_count",
                engine.set_region_loop_count(
                    native_track_id,
                    native_region.id,
                    region.loop_count
                )
            );
            restore_step!(
                "sync_group",
                engine.set_region_sync_group(
                    native_track_id,
                    native_region.id,
                    region.sync_group
                )
            );
            restore_step!(
                "warp_markers",
                engine.set_region_warp_markers(
                    native_track_id,
                    native_region.id,
                    &warp_sources,
                    &warp_timeline,
                    &warp_transients
                )
            );
            // The processing history is the record of the destructive steps
            // already applied to this region's audio. The native path
            // (`native_project_hydrate_regions`) restored it; this one did
            // not, so every save after a reload wrote the table back empty and
            // silently erased the user's step list.
            if !region.processing_history.is_empty() {
                let steps = region
                    .processing_history
                    .iter()
                    .map(|step| {
                        (
                            step.id,
                            step.operation.as_str(),
                            step.parameter,
                            step.enabled,
                        )
                    })
                    .collect::<Vec<_>>();
                restore_step!(
                    "processing_history",
                    engine.set_region_processing_history(
                        native_track_id,
                        native_region.id,
                        &steps
                    )
                );
            }
            // Clip gain/fade envelopes live in the region's clip-edit store.
            // The project document had no field for them, so every save
            // dropped the user's range edits. Upsert them before the lock
            // goes on: a locked region refuses edits.
            for edit in &region.range_edits {
                restore_step!(
                    "range_edits",
                    engine.set_region_range_edit(
                        native_track_id,
                        native_region.id,
                        edit.start,
                        edit.end,
                        edit.gain,
                        edit.fade_in,
                        edit.fade_out,
                    )
                );
            }
            // VariAudio pitch/formant curves live in the region's note store.
            // The native load path restored them; the JSON path did not, so a
            // project with hand-tuned pitch lost every curve on the next save.
            if !region.audio_note_segments.is_empty() {
                let segments = region
                    .audio_note_segments
                    .iter()
                    .map(|segment| crate::ffi::NativeNoteSegment {
                        startSeconds: segment.start_seconds,
                        endSeconds: segment.end_seconds,
                        detectedPitchCents: segment.detected_pitch_cents,
                        pitchOffsetCents: segment.pitch_offset_cents,
                        formantOffsetCents: segment.formant_offset_cents,
                        anchors: segment
                            .anchors
                            .iter()
                            .map(|anchor| crate::ffi::NativeNoteAnchor {
                                positionSeconds: anchor.position_seconds,
                                pitchCents: anchor.pitch_cents,
                                formantCents: anchor.formant_cents,
                            })
                            .collect(),
                    })
                    .collect::<Vec<_>>();
                restore_step!(
                    "audio_note_segments",
                    engine.set_region_audio_note_segments(
                        native_track_id,
                        native_region.id,
                        &segments
                    )
                );
            }
            // The lock goes last: a locked region refuses the geometry edits
            // above, so restoring it first would make every other step fail.
            restore_step!(
                "locked",
                engine.set_region_locked(native_track_id, native_region.id, region.locked)
            );
        }

        // Sidechain routes are logical project data; their runtime buffers
        // must be recreated only after every referenced track and plugin has
        // been hydrated. A failure rolls the whole hydration back instead of
        // leaving a project with a visually connected but silent edge.
        for route in &document.sidechain_routes {
            let native_source_id = *native_track_ids
                .get(&route.source_id)
                .ok_or_else(|| anyhow::anyhow!("sidechain source references an unknown track"))
                .map_err(rollback_error)?;
            let native_destination_id = *native_track_ids
                .get(&route.destination_id)
                .ok_or_else(|| anyhow::anyhow!("sidechain destination references an unknown track"))
                .map_err(rollback_error)?;
            if !engine.set_sidechain_link(
                native_source_id,
                native_destination_id,
                route.plugin_index,
                route.tap_point,
                true,
            ) {
                return Err(rollback_error(anyhow::anyhow!(
                    "native engine rejected persisted sidechain route"
                )));
            }
        }

        for route in &document.feedback_routes {
            let native_source_id = *native_track_ids
                .get(&route.source_id)
                .ok_or_else(|| anyhow::anyhow!("feedback source references an unknown track"))
                .map_err(rollback_error)?;
            let native_destination_id = *native_track_ids
                .get(&route.destination_id)
                .ok_or_else(|| anyhow::anyhow!("feedback destination references an unknown track"))
                .map_err(rollback_error)?;
            if !engine.set_feedback_route(native_source_id, native_destination_id, route.gain, true)
            {
                return Err(rollback_error(anyhow::anyhow!(
                    "native engine rejected persisted feedback route"
                )));
            }
        }

        // Multi-output aux bindings are live-session registry state
        // keyed by this engine's block state, not kernel routes. The
        // outgoing project's bindings must not leak into the
        // candidate (the same engine survives the load and track ids
        // are recycled), so snapshot them for the rollback path and
        // clear the slate before the route loop re-registers the
        // candidate's bus-indexed rows. A failure from here on rolls
        // the native project back through `rollback_error`; handing
        // the outgoing bindings back alongside keeps the restored
        // project routed exactly as it was. (Failures after this
        // function returns — finalize — restore the native project
        // without this registry handoff; see the batch note.)
        let aux_engine_key = engine.engine_block_state();
        let outgoing_aux_bindings = if aux_engine_key != 0 {
            crate::project_contracts::aux_output_bindings_for_engine(aux_engine_key)
        } else {
            Vec::new()
        };
        if aux_engine_key != 0 {
            crate::project_contracts::clear_aux_output_bindings_for_engine(aux_engine_key);
        }
        let restore_outgoing_aux_bindings = |error: anyhow::Error| -> anyhow::Error {
            let error = rollback_error(error);
            if aux_engine_key != 0 {
                crate::project_contracts::clear_aux_output_bindings_for_engine(aux_engine_key);
                for binding in &outgoing_aux_bindings {
                    crate::project_contracts::register_aux_output_binding(*binding);
                }
            }
            error
        };
        for route in &document.audio_routes {
            let native_source_id = match native_track_ids.get(&route.source_id) {
                Some(native_source_id) => *native_source_id,
                None => {
                    return Err(restore_outgoing_aux_bindings(anyhow::anyhow!(
                        "audio route source references an unknown track"
                    )))
                }
            };
            let native_destination_id = match native_track_ids.get(&route.destination_id) {
                Some(native_destination_id) => *native_destination_id,
                None => {
                    return Err(restore_outgoing_aux_bindings(anyhow::anyhow!(
                        "audio route destination references an unknown track"
                    )))
                }
            };
            // Bus-indexed rows are multi-output aux bindings, not
            // kernel edges: applying one through the gain/send tables
            // would sum the source's main pair into the aux track.
            // Re-register the live binding under this engine's block
            // state with the remapped native ids, and preallocate the
            // staged planes the graph tap copies from (the ENABLE
            // OUTPUTS pair of calls). Document validation has already
            // bounded the bus index, the slot, and the gain; the
            // registry re-checks them and a refusal fails the load.
            if route.source_bus_index > 0 {
                let binding = crate::project_contracts::AuxOutputBinding {
                    engine_key: aux_engine_key,
                    source_track_id: native_source_id,
                    plugin_index: route.source_plugin_index,
                    source_bus_index: route.source_bus_index,
                    destination_track_id: native_destination_id,
                    gain: route.gain,
                };
                if !crate::project_contracts::register_aux_output_binding(binding) {
                    return Err(restore_outgoing_aux_bindings(anyhow::anyhow!(
                        "native engine rejected persisted aux bus route"
                    )));
                }
                crate::plugin_sandbox_host::chain::preallocate_staged_aux_planes(
                    native_source_id,
                    route.source_plugin_index,
                );
                continue;
            }
            let accepted = if route.send {
                engine.set_send_route(native_source_id, native_destination_id, route.gain,
                                      route.pre_fader, true)
            } else {
                engine.set_route_gain(native_source_id, native_destination_id, route.gain, true)
            };
            if !accepted {
                return Err(restore_outgoing_aux_bindings(anyhow::anyhow!(
                    "native engine rejected persisted audio route or send"
                )));
            }
        }

        // Freeze caches are immutable render artifacts on disk, but the
        // native graph owns the runtime buffer. Rebuild that buffer only
        // after the complete track/plugin/region graph has been hydrated;
        // otherwise a partial project could become audible as a frozen track.
        for artifact in &document.freeze_artifacts {
            let native_track_id = match native_track_ids.get(&artifact.track_id) {
                Some(native_track_id) => *native_track_id,
                None => {
                    return Err(restore_outgoing_aux_bindings(anyhow::anyhow!(
                        "freeze artifact references an unknown track"
                    )))
                }
            };
            let cache_path = std::path::Path::new(&artifact.path);
            let resolved_cache_path = if cache_path.is_absolute() {
                cache_path.to_path_buf()
            } else {
                project_parent.join(cache_path)
            };
            if !engine.restore_track_freeze_from_file(
                native_track_id,
                resolved_cache_path.to_string_lossy().as_ref(),
                artifact.total_samples,
                sample_rate,
            ) {
                return Err(restore_outgoing_aux_bindings(anyhow::anyhow!(
                    "native engine failed to restore freeze artifact for track {}",
                    artifact.track_id
                )));
            }
        }
        // Mixer snapshots are part of the session: restore them with every
        // persisted id remapped into the fresh native graph (parameter keys
        // are track_id*4+slot, plugin states carry track ids, the routing
        // JSON names source/destination ids). A route referencing an unknown
        // track is dropped from the snapshot content, not a load error: a
        // snapshot must survive a track's removal.
        if !document.mix_snapshots.is_empty() {
            let remap_key = |key: u32| -> Option<u32> {
                let (track_id, slot) = (key / 4, key % 4);
                let native = *native_track_ids.get(&track_id)?;
                Some(native * 4 + slot)
            };
            let mut restored = crate::snapshots::SnapshotOrchestrator::new();
            restored.snapshots = document
                .mix_snapshots
                .iter()
                .map(|snapshot| {
                    let parameter_states = snapshot
                        .parameter_states
                        .iter()
                        .filter_map(|(key, value)| {
                            remap_key(*key).map(|key| (key, *value))
                        })
                        .collect();
                    let plugin_states = snapshot
                        .plugin_states
                        .iter()
                        .filter_map(|plugin| {
                            let track_id = *native_track_ids.get(&plugin.track_id)?;
                            Some(crate::snapshots::PluginSnapshotState {
                                track_id,
                                plugin_index: plugin.plugin_index,
                                parameters: plugin.parameters.clone(),
                                bypassed: plugin.bypassed,
                            })
                        })
                        .collect();
                    let routing_state = serde_json::from_str::<serde_json::Value>(
                        &snapshot.routing_state,
                    )
                    .ok()
                    .and_then(|routes| routes.as_array().cloned())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|route| {
                        let source = route
                            .get("source_id")
                            .and_then(serde_json::Value::as_u64)
                            .and_then(|id| native_track_ids.get(&(id as u32)).copied())?;
                        let destination = route
                            .get("destination_id")
                            .and_then(serde_json::Value::as_u64)
                            .and_then(|id| native_track_ids.get(&(id as u32)).copied())?;
                        let mut remapped = route.clone();
                        if let Some(object) = remapped.as_object_mut() {
                            object
                                .insert("source_id".into(), serde_json::Value::from(source));
                            object.insert(
                                "destination_id".into(),
                                serde_json::Value::from(destination),
                            );
                        }
                        Some(remapped)
                    })
                    .collect::<Vec<serde_json::Value>>();
                    crate::snapshots::MixSnapshot {
                        name: snapshot.name.clone(),
                        parameter_states,
                        plugin_states,
                        routing_state: serde_json::to_string(&routing_state)
                            .unwrap_or_else(|_| "[]".to_owned()),
                    }
                })
                .collect();
            if let Ok(mut snapshots) = self.mix_snapshots.lock() {
                *snapshots = restored;
            }
        }
        Ok(native_region_ids)
    }
}
