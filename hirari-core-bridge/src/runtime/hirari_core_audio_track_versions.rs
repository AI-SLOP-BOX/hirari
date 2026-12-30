use crate::audio_track_versions::{
    AudioTrackVersion, AudioTrackVersionSnapshot, AudioTrackVersionTrack,
};
use crate::project::ProjectRegion;

impl HirariCore {
    fn audio_track_version_layout(&self) -> Option<serde_json::Value> {
        serde_json::from_str(&self.get_project_layout_json()).ok()
    }

    fn audio_track_is_versionable(&self, track_id: u32) -> bool {
        let Some(layout) = self.audio_track_version_layout() else {
            return false;
        };
        layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64)
                        == Some(u64::from(track_id))
                })
            })
            .and_then(|track| track.get("type").or_else(|| track.get("track_type")))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|kind| matches!(kind, "Audio" | "Vocal"))
    }

    fn audio_track_version_snapshot(&self, track_id: u32) -> Option<AudioTrackVersionSnapshot> {
        let engine = self.engine_opt()?;
        if !self.audio_track_is_versionable(track_id) {
            return None;
        }
        let layout = engine.project_layout_json();
        let document = crate::project::ProjectDocument::from_layout_json(
            "audio-track-version",
            120.0,
            engine.get_sample_rate(),
            &layout,
        )
        .ok()?;
        if !document.tracks.iter().any(|track| {
            track.id == track_id && matches!(track.track_type.as_str(), "Audio" | "Vocal")
        }) {
            return None;
        }
        let region_ids: std::collections::HashSet<u32> = document
            .regions
            .iter()
            .filter(|region| region.track_id == track_id)
            .map(|region| region.id)
            .collect();
        let regions: Vec<ProjectRegion> = document
            .regions
            .into_iter()
            .filter(|region| region.track_id == track_id)
            .collect();
        let warp_markers = document
            .warp_markers
            .into_iter()
            .filter(|marker| region_ids.contains(&marker.region_id))
            .collect();
        let hitpoints = self
            .hitpoints
            .lock()
            .ok()?
            .iter()
            .filter(|hitpoint| region_ids.contains(&hitpoint.region_id))
            .cloned()
            .collect();
        Some(AudioTrackVersionSnapshot {
            regions,
            warp_markers,
            hitpoints,
        })
    }

    fn ensure_audio_track_version_baseline(
        state: &mut crate::audio_track_versions::AudioTrackVersionState,
        track_id: u32,
        current: AudioTrackVersionSnapshot,
    ) -> &mut AudioTrackVersionTrack {
        state
            .tracks
            .entry(track_id)
            .or_default()
            .ensure_baseline(current)
    }

    pub(crate) fn clear_audio_track_versions(&self) {
        if let Ok(mut state) = self.audio_track_versions.lock() {
            state.tracks.clear();
        }
    }

    pub(crate) fn audio_track_versions_document(
        &self,
    ) -> Vec<crate::audio_track_versions::AudioTrackVersionDocument> {
        let Ok(state) = self.audio_track_versions.lock() else {
            return Vec::new();
        };
        state
            .tracks
            .iter()
            .map(|(track_id, track)| crate::audio_track_versions::AudioTrackVersionDocument {
                track_id: *track_id,
                next_id: track.next_id.max(1),
                active: track.active,
                versions: track
                    .versions
                    .iter()
                    .map(
                        |version| crate::audio_track_versions::AudioTrackVersionEntryDocument {
                            id: version.id,
                            name: version.name.clone(),
                            regions: version.regions.clone(),
                            warp_markers: version.warp_markers.clone(),
                            hitpoints: version.hitpoints.clone(),
                        },
                    )
                    .collect(),
            })
            .collect()
    }

    pub(crate) fn restore_audio_track_versions_document(
        &self,
        documents: Vec<crate::audio_track_versions::AudioTrackVersionDocument>,
    ) -> bool {
        let mut next = crate::audio_track_versions::AudioTrackVersionState::default();
        for document in documents {
            if !document.validate() || next.tracks.contains_key(&document.track_id) {
                return false;
            }
            let versions = document
                .versions
                .into_iter()
                .map(|version| AudioTrackVersion {
                    id: version.id,
                    name: version.name,
                    regions: version.regions,
                    warp_markers: version.warp_markers,
                    hitpoints: version.hitpoints,
                })
                .collect();
            next.tracks.insert(
                document.track_id,
                AudioTrackVersionTrack {
                    next_id: document.next_id.max(1),
                    active: document.active,
                    versions,
                },
            );
        }
        let Ok(mut state) = self.audio_track_versions.lock() else {
            return false;
        };
        *state = next;
        true
    }

    pub fn audio_track_versions_json(&self, track_id: u32) -> String {
        if track_id == 0 {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_track_id",
                "retryable": false,
            })
            .to_string();
        }
        if self.engine_opt().is_none() {
            return "{\"ok\":false,\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        let Some(current) = self.audio_track_version_snapshot(track_id) else {
            return "{\"ok\":false,\"code\":\"not_an_audio_track\",\"retryable\":false}".to_owned();
        };
        let Ok(mut state) = self.audio_track_versions.lock() else {
            return "{\"ok\":false,\"code\":\"versions_unavailable\",\"retryable\":true}".to_owned();
        };
        let track = Self::ensure_audio_track_version_baseline(&mut state, track_id, current);
        let active = track.active;
        let versions: Vec<serde_json::Value> = track
            .versions
            .iter()
            .map(|version| {
                serde_json::json!({
                    "id": version.id,
                    "name": version.name,
                    "region_count": version.regions.len(),
                    "active": active == Some(version.id),
                })
            })
            .collect();
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "active": active,
            "versions": versions,
        })
        .to_string()
    }

    pub fn capture_audio_track_version(&self, track_id: u32, name: &str) -> Option<u32> {
        if track_id == 0 || name.len() > 64 || name.contains('\0') {
            return None;
        }
        self.engine_opt()?;
        let current = self.audio_track_version_snapshot(track_id)?;
        let mut state = self.audio_track_versions.lock().ok()?;
        let track = Self::ensure_audio_track_version_baseline(&mut state, track_id, current.clone());
        if track.versions.len() >= 64 {
            return None;
        }
        let id = track.next_id.max(1);
        track.next_id = id.saturating_add(1);
        let trimmed = name.trim();
        let version_name = if trimmed.is_empty() {
            format!("Version {id}")
        } else {
            trimmed.to_owned()
        };
        track.versions.push(AudioTrackVersion {
            id,
            name: version_name,
            regions: current.regions,
            warp_markers: current.warp_markers,
            hitpoints: current.hitpoints,
        });
        track.active = Some(id);
        Some(id)
    }

    pub fn rename_audio_track_version(&self, track_id: u32, version_id: u32, name: &str) -> bool {
        let trimmed = name.trim();
        if track_id == 0
            || version_id == 0
            || trimmed.is_empty()
            || trimmed.chars().count() > 64
            || name.contains('\0')
        {
            return false;
        }
        let Ok(mut state) = self.audio_track_versions.lock() else {
            return false;
        };
        let Some(track) = state.tracks.get_mut(&track_id) else {
            return false;
        };
        let Some(version) = track.versions.iter_mut().find(|v| v.id == version_id) else {
            return false;
        };
        version.name = trimmed.to_owned();
        true
    }

    pub fn recall_audio_track_version(&self, track_id: u32, version_id: u32) -> bool {
        if track_id == 0 || version_id == 0 {
            return false;
        }
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Some(current) = self.audio_track_version_snapshot(track_id) else {
            return false;
        };
        let snapshot = {
            let Ok(mut state) = self.audio_track_versions.lock() else {
                return false;
            };
            let track =
                Self::ensure_audio_track_version_baseline(&mut state, track_id, current.clone());
            let Some(version) = track.versions.iter().find(|v| v.id == version_id) else {
                return false;
            };
            AudioTrackVersionSnapshot {
                regions: version.regions.clone(),
                warp_markers: version.warp_markers.clone(),
                hitpoints: version.hitpoints.clone(),
            }
        };
        if snapshot.same_content(&current) {
            if let Ok(mut state) = self.audio_track_versions.lock() {
                if let Some(track) = state.tracks.get_mut(&track_id) {
                    track.active = Some(version_id);
                }
            }
            return true;
        }
        let _project = match self.project_transaction.lock() {
            Ok(project) => project,
            Err(_) => return false,
        };
        if engine.is_undo_transaction_active() {
            return false;
        }
        self.begin_undo_transaction("Recall Audio Track Version");
        if !engine.is_undo_transaction_active() {
            return false;
        }
        let current_ids: Vec<u32> = self
            .audio_track_version_layout()
            .and_then(|layout| {
                layout.as_array().and_then(|tracks| {
                    tracks
                        .iter()
                        .find(|track| {
                            track.get("id").and_then(serde_json::Value::as_u64)
                                == Some(u64::from(track_id))
                        })
                        .and_then(|track| track.get("regions"))
                        .and_then(serde_json::Value::as_array)
                        .map(|regions| {
                            regions
                                .iter()
                                .filter_map(|region| {
                                    region
                                        .get("id")
                                        .and_then(serde_json::Value::as_u64)
                                        .and_then(|id| u32::try_from(id).ok())
                                })
                                .collect()
                        })
                })
            })
            .unwrap_or_default();
        for rid in current_ids {
            if !self.remove_region(track_id, rid) {
                let _ = self.abort_undo_transaction();
                return false;
            }
        }
        if !self.restore_audio_track_version_snapshot(track_id, &snapshot) {
            let _ = self.abort_undo_transaction();
            return false;
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return false;
        }
        if let Ok(mut state) = self.audio_track_versions.lock() {
            if let Some(track) = state.tracks.get_mut(&track_id) {
                track.active = Some(version_id);
            }
        }
        true
    }

    fn restore_audio_track_version_snapshot(
        &self,
        track_id: u32,
        snapshot: &AudioTrackVersionSnapshot,
    ) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let sample_rate = engine.get_sample_rate();
        if !sample_rate.is_finite() || !(8_000.0..=384_000.0).contains(&sample_rate) {
            return false;
        }
        for region in &snapshot.regions {
            if region.path.is_empty() || !std::path::Path::new(&region.path).is_file() {
                return false;
            }
            if !engine.add_region(track_id, &region.path, region.start as f64) {
                return false;
            }
        }
        let Some(layout) = self.audio_track_version_layout() else {
            return false;
        };
        let Some(native_regions) = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64)
                        == Some(u64::from(track_id))
                })
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        let mut used = std::collections::HashSet::new();
        for region in &snapshot.regions {
            let Some(native) = native_regions.iter().find(|candidate| {
                candidate.get("path").and_then(serde_json::Value::as_str)
                    == Some(region.path.as_str())
                    && candidate.get("start").and_then(serde_json::Value::as_u64)
                        == Some(region.start)
                    && candidate
                        .get("id")
                        .and_then(serde_json::Value::as_u64)
                        .is_some_and(|id| !used.contains(&(id as u32)))
            }) else {
                return false;
            };
            let Some(native_id) = native
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
            else {
                return false;
            };
            used.insert(native_id);
            let native_source_length = native
                .get("source_length")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let native_source_rate = native
                .get("source_sample_rate")
                .and_then(serde_json::Value::as_f64)
                .filter(|rate| *rate > 0.0)
                .unwrap_or_else(|| {
                    if region.source_sample_rate > 0 {
                        f64::from(region.source_sample_rate)
                    } else {
                        sample_rate
                    }
                });
            let base_start = match region.base_start {
                Some(stored) => stored,
                None => {
                    let source_trim = region
                        .source_offset
                        .saturating_sub(region.base_source_offset);
                    let source_per_timeline =
                        region.warp_ratio * native_source_rate / sample_rate;
                    let timeline_trim = (source_trim as f64 / source_per_timeline).ceil();
                    if !timeline_trim.is_finite()
                        || timeline_trim < 0.0
                        || timeline_trim > region.start as f64
                    {
                        return false;
                    }
                    region.start - timeline_trim as u64
                }
            };
            if !engine.move_region(track_id, native_id, base_start as f64) {
                return false;
            }
            let source_length = if region.source_length > 0 {
                region.source_length
            } else {
                let inferred =
                    (region.length as f64 * native_source_rate / sample_rate).round();
                if !inferred.is_finite() || inferred < 1.0 || inferred > u64::MAX as f64 {
                    return false;
                }
                inferred as u64
            };
            let trim_base_length = if region.base_length > 0 {
                region.base_length
            } else {
                native_source_length
            };
            let trim_base_source_offset = if region.base_length > 0 {
                region.base_source_offset
            } else {
                0
            };
            let warp_markers: Vec<&crate::project_contracts::WarpMarkerContract> = snapshot
                .warp_markers
                .iter()
                .filter(|marker| marker.region_id == region.id)
                .collect();
            let warp_sources: Vec<u64> = warp_markers
                .iter()
                .map(|marker| marker.source_sample.saturating_sub(region.source_offset))
                .collect();
            let warp_timeline: Vec<u64> = warp_markers
                .iter()
                .map(|marker| marker.timeline_sample.saturating_sub(region.start))
                .collect();
            let warp_transients: Vec<u8> = warp_markers
                .iter()
                .map(|marker| u8::from(marker.transient))
                .collect();
            if trim_base_length > 0 {
                let source_start = region
                    .source_offset
                    .saturating_sub(trim_base_source_offset);
                let start_norm = source_start as f64 / trim_base_length as f64;
                let end_norm =
                    source_start.saturating_add(source_length) as f64 / trim_base_length as f64;
                if !engine.set_region_trim(
                    track_id,
                    native_id,
                    start_norm as f32,
                    end_norm as f32,
                ) {
                    return false;
                }
            }
            let fade_base = region.length.max(1) as f64;
            let fade_in = (region.fade_in_samples as f64 / fade_base).clamp(0.0, 1.0) as f32;
            let fade_out = (region.fade_out_samples as f64 / fade_base).clamp(0.0, 1.0) as f32;
            let mut step = |ok: bool| -> bool { ok };
            if !step(engine.set_region_gain(track_id, native_id, region.clip_gain))
                || !step(engine.set_region_muted(track_id, native_id, region.muted))
                || !step(engine.set_region_reverse(track_id, native_id, region.reverse))
                || !step(engine.set_region_warp_ratio(
                    track_id,
                    native_id,
                    region.warp_ratio,
                ))
                || !step(engine.set_region_fades(track_id, native_id, fade_in, fade_out))
                || !step(engine.set_region_fade_shapes(
                    track_id,
                    native_id,
                    region.fade_in_shape,
                    region.fade_out_shape,
                ))
                || !step(engine.set_region_pitch_preserve_warp(
                    track_id,
                    native_id,
                    region.pitch_preserve_warp,
                ))
                || !step(engine.set_region_pitch_semitones(
                    track_id,
                    native_id,
                    region.pitch_semitones,
                ))
                || !step(engine.set_region_loop_count(
                    track_id,
                    native_id,
                    region.loop_count,
                ))
                || !step(engine.set_region_sync_group(
                    track_id,
                    native_id,
                    region.sync_group,
                ))
                || !step(engine.set_region_warp_markers(
                    track_id,
                    native_id,
                    &warp_sources,
                    &warp_timeline,
                    &warp_transients,
                ))
            {
                return false;
            }
            if !region.processing_history.is_empty() {
                let steps: Vec<(u32, &str, f32, bool)> = region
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
                    .collect();
                if !engine.set_region_processing_history(track_id, native_id, &steps) {
                    return false;
                }
            }
            for edit in &region.range_edits {
                if !engine.set_region_range_edit(
                    track_id,
                    native_id,
                    edit.start,
                    edit.end,
                    edit.gain,
                    edit.fade_in,
                    edit.fade_out,
                ) {
                    return false;
                }
            }
            if !region.audio_note_segments.is_empty() {
                let segments: Vec<crate::ffi::NativeNoteSegment> = region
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
                    .collect();
                if !engine.set_region_audio_note_segments(track_id, native_id, &segments) {
                    return false;
                }
            }
            let rows: Vec<crate::project_contracts::HitpointContract> = snapshot
                .hitpoints
                .iter()
                .filter(|hitpoint| hitpoint.region_id == region.id)
                .cloned()
                .collect();
            if !rows.is_empty() && !self.set_region_hitpoints(track_id, native_id, rows) {
                return false;
            }
            if !region.name.trim().is_empty() {
                let _ = engine.set_region_name(track_id, native_id, region.name.as_str());
            }
            if !engine.set_region_locked(track_id, native_id, region.locked) {
                return false;
            }
        }
        true
    }

    pub fn delete_audio_track_version(&self, track_id: u32, version_id: u32) -> bool {
        if track_id == 0 || version_id == 0 || self.engine_opt().is_none() {
            return false;
        }
        let Some(current) = self.audio_track_version_snapshot(track_id) else {
            return false;
        };
        let restore = {
            let Ok(mut state) = self.audio_track_versions.lock() else {
                return false;
            };
            let track =
                Self::ensure_audio_track_version_baseline(&mut state, track_id, current.clone());
            if track.versions.len() <= 1 {
                return false;
            }
            let Some(index) = track.versions.iter().position(|v| v.id == version_id) else {
                return false;
            };
            let was_active = track.active == Some(version_id);
            track.versions.remove(index);
            if was_active {
                track.active = track.versions.first().map(|v| v.id);
                track.versions.first().map(|v| {
                    (
                        v.id,
                        AudioTrackVersionSnapshot {
                            regions: v.regions.clone(),
                            warp_markers: v.warp_markers.clone(),
                            hitpoints: v.hitpoints.clone(),
                        },
                    )
                })
            } else {
                None
            }
        };
        if let Some((next_id, snapshot)) = restore {
            if !snapshot.same_content(&current) {
                if !self.recall_audio_track_version(track_id, next_id) {
                    return false;
                }
            }
        }
        true
    }
}
