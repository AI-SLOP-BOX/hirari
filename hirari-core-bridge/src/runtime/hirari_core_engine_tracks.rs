/// Reclassifies the one host `Rejected` case that is not a rejection:
/// the edit ran and applied, but the host's post-edit history snapshot
/// failed, so it returns `Rejected` without attempting a record or a
/// rollback — the track stands published in its post-edit state. That
/// case upgrades to `AppliedUnrecorded`: the edit actually applied
/// (`edit_applied`) and the probed post-edit frozen state is the
/// intended one (`post_frozen == freezing`). Every other `Rejected`
/// stays honest as-is — the edit never ran or returned false, a failed
/// history record rolled back to the pre-edit state (probe differs),
/// or no probe evidence exists. The one degenerate case — re-freezing
/// an already-frozen track whose record failed and rolled back to the
/// PREVIOUS artifact (identical cache stamp, batch 426) — also stays
/// `Rejected` via `degenerate_rollback`: the probe reads frozen, but
/// the new freeze never landed, and upgrading would keep the orphaned
/// new directory while reporting success over stale audio. Pure so
/// the classification table is testable without a fault seam that
/// fails only the post-edit snapshot.
fn classify_sync_freeze_outcome(
    host_outcome: crate::track_freeze_host::FreezeEditOutcome,
    edit_applied: bool,
    freezing: bool,
    post_frozen: Option<bool>,
    degenerate_rollback: bool,
) -> crate::track_freeze_host::FreezeEditOutcome {
    use crate::track_freeze_host::FreezeEditOutcome;
    match host_outcome {
        // `degenerate_rollback` (batch 426): a re-freeze of an
        // already-frozen track whose record failed and rolled back
        // to the PREVIOUS artifact (identical cache stamp) — the
        // probe reads frozen, but the NEW freeze never landed, so
        // AppliedUnrecorded would keep the orphaned new directory
        // and report success over stale audio. Stay Rejected.
        FreezeEditOutcome::Rejected
            if edit_applied
                && post_frozen == Some(freezing)
                && !(degenerate_rollback && freezing) =>
        {
            FreezeEditOutcome::AppliedUnrecorded
        }
        outcome => outcome,
    }
}

/// Runs one synchronous freeze edit under the same non-blocking format
/// exclusion the boolean `edit_with_freeze_history` wrapper used, but
/// returns the honest outcome: a busy format lock means the edit never
/// applied (`Rejected`), while `AppliedUnrecorded` (history record and
/// rollback both failed) must not be collapsed into a plain failure by
/// synchronous callers — the track stands in its post-edit state. The
/// host's post-edit-snapshot failure returns `AppliedUnrecorded`
/// directly since batch 391; `classify_sync_freeze_outcome` remains
/// here as defense-in-depth for any other Rejected-after-applied
/// path, probing with the evidence-preserving checked query so a
/// failed probe never masquerades as a genuine state.
fn edit_with_freeze_history_sync(
    engine: &crate::HirariUnifiedEngine,
    track_id: u32,
    freezing: bool,
    edit: impl FnOnce() -> bool,
) -> crate::track_freeze_host::FreezeEditOutcome {
    use crate::track_freeze_host::FreezeEditOutcome;
    let Some(_format) = engine.freeze_format.try_lock() else {
        return FreezeEditOutcome::Rejected;
    };
    let edit_applied = std::cell::Cell::new(false);
    // Pre-edit cache identity for the degenerate-rollback check
    // (batch 426): captured under the same format lock, before the
    // host edit runs.
    let stamp_before = unsafe {
        crate::track_freeze_host::hirari_track_freeze_cache_stamp(engine.host(), track_id)
    };
    let host_outcome = crate::track_freeze_host::edit_with_freeze_history_at_current_format(
        engine,
        track_id,
        freezing,
        || {
            let applied = edit();
            edit_applied.set(applied);
            applied
        },
    );
    // Probe the published state only where the classification turns on
    // it — host `Rejected` after the edit applied — still under the
    // format lock, so no other freeze can interleave the verdict.
    // The checked probe keeps "could not look" (None) distinct from a
    // genuine false (round-35 P3): with the collapsing bool probe the
    // classifier's no-evidence case was dead in production — an
    // unfreeze + probe failure upgraded on Some(false), a freeze +
    // probe failure stayed Rejected. Now None genuinely never upgrades.
    let post_frozen = (host_outcome == FreezeEditOutcome::Rejected && edit_applied.get())
        .then(|| unsafe {
            crate::track_freeze_host::hirari_track_is_frozen_checked(engine.host(), track_id)
        })
        .flatten();
    // Degenerate rollback: freezing an already-frozen track whose
    // cache stamp is IDENTICAL after the attempt — the record
    // failure rolled back to the previous artifact, so the new
    // freeze never landed even though the probe reads frozen.
    let degenerate_rollback = freezing
        && matches!(stamp_before, Some(Some(_)))
        && unsafe {
            crate::track_freeze_host::hirari_track_freeze_cache_stamp(engine.host(), track_id)
        } == stamp_before;
    let outcome = classify_sync_freeze_outcome(
        host_outcome,
        edit_applied.get(),
        freezing,
        post_frozen,
        degenerate_rollback,
    );
    if outcome == FreezeEditOutcome::AppliedUnrecorded {
        // The host sets this for its own `AppliedUnrecorded`; the
        // reclassified post-edit-snapshot case returns before any host
        // store, so set it here either way (idempotent) for the UI poll.
        engine
            .freeze_history_rejected
            .store(true, std::sync::atomic::Ordering::Release);
    }
    outcome
}

/// Routes a synchronous cache freeze outcome to its caller result. Only
/// `Rejected` (nothing applied) removes the artifact directory and
/// bails; `AppliedUnrecorded` is a success with a warning — the freeze
/// stands published without an undo entry and the artifact in
/// `directory` IS the freeze, so it is retained (removing it would
/// silently fail on the non-empty directory anyway) and the caller
/// never hears that a frozen track failed to freeze. The host has
/// already set `freeze_history_rejected` for the UI poll; the warning
/// log carries the same message the batch worker reports.
fn finish_freeze_with_cache(
    outcome: crate::track_freeze_host::FreezeEditOutcome,
    track_id: u32,
    directory: &std::path::Path,
) -> anyhow::Result<()> {
    use crate::track_freeze_host::FreezeEditOutcome;
    match outcome {
        FreezeEditOutcome::Recorded => Ok(()),
        FreezeEditOutcome::AppliedUnrecorded => {
            log::warn!(
                "{}",
                crate::track_freeze_host::freeze_applied_unrecorded_message(track_id, 0, 1)
            );
            Ok(())
        }
        FreezeEditOutcome::Rejected => {
            let _ = std::fs::remove_dir(directory);
            anyhow::bail!("The engine could not freeze this track");
        }
    }
}

/// Named diagnostic for a track add refused at the publication cap
/// (`MAX_ACTIVE_TRACKS`): tracks beyond the cap exist in the graph but
/// publication never reaches them, so they would never sound. Pure in
/// the live count so the refusal is unit-testable without seeding a
/// full 256-track project.
fn track_limit_diagnostic_json(live_count: usize, t_type: u32) -> Option<String> {
    if !crate::engine_track_table::track_add_would_exceed(live_count) {
        return None;
    }
    Some(
        serde_json::json!({
            "ok": false,
            "code": crate::engine_track_table::TRACK_LIMIT_CODE,
            "track_type": t_type,
            "live_tracks": live_count,
            "max_tracks": crate::engine_track_table::MAX_ACTIVE_TRACKS,
            "retryable": false,
        })
        .to_string(),
    )
}

impl HirariCore {
    /// Live graph size as the layout publishes it (top-level array, or
    /// a `tracks` array object). `None` when no engine/layout is
    /// available, in which case adds keep their existing failure path
    /// (the engine call returns 0) instead of a cap refusal.
    fn live_track_count(&self) -> Option<usize> {
        let layout = self.get_project_layout_json();
        let value: serde_json::Value = serde_json::from_str(&layout).ok()?;
        match &value {
            serde_json::Value::Array(tracks) => Some(tracks.len()),
            serde_json::Value::Object(object) => object
                .get("tracks")
                .and_then(serde_json::Value::as_array)
                .map(Vec::len),
            _ => None,
        }
    }

    /// Whether one more track would exceed the publication cap,
    /// checked against the live count at this bridge boundary.
    fn track_add_at_cap(&self) -> bool {
        self.live_track_count()
            .is_some_and(crate::engine_track_table::track_add_would_exceed)
    }

    /// Track type codes are part of the native bridge contract. Keep the
    /// legacy numeric entry point for ABI compatibility, but reject unknown
    /// values before they reach the engine and expose named helpers below.
    pub fn add_track(&self, t_type: u32) -> u32 {
        if t_type > 5 {
            return 0;
        }
        // Refuse at the cap instead of creating a track publication
        // can never reach (it would exist but never sound). The
        // diagnostic variant reports the named `track_limit_exceeded`
        // code; this plain path warns and returns the usual 0.
        let live_count = self.live_track_count();
        if live_count.is_some_and(crate::engine_track_table::track_add_would_exceed) {
            log::warn!(
                "track add refused at cap: {} live tracks (max {})",
                live_count.unwrap_or_default(),
                crate::engine_track_table::MAX_ACTIVE_TRACKS
            );
            return 0;
        }
        let id = self.engine_opt().map_or(0, |e| e.add_track(t_type));
        if id != 0 {
            self.publish_production_event(crate::production_events::ProductionEvent::TrackAdded {
                track_id: id,
                name: format!("Track {id}"),
            });
        }
        // Beginner-friendly default routing: newly created signal tracks are
        // sent to the first available Bus. Bus/Vocal tracks remain un-routed
        // so the operation cannot create a cycle or a self-route.
        if id != 0 && matches!(t_type, 0..=2) {
            if let Some(engine) = self.engine_opt() {
                if let Ok(layout) =
                    serde_json::from_str::<serde_json::Value>(&engine.project_layout_json())
                {
                    if let Some(bus_id) = layout
                        .get("tracks")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|tracks| {
                            tracks.iter().find(|track| {
                                track.get("type").and_then(serde_json::Value::as_str) == Some("Bus")
                            })
                        })
                        .and_then(|track| track.get("id").and_then(serde_json::Value::as_u64))
                    {
                        let _ = engine.set_route_gain(id, bus_id as u32, 1.0, true);
                    }
                }
            }
        }
        id
    }

    pub fn add_audio_track(&self) -> u32 {
        self.add_track(0)
    }

    pub fn add_midi_track(&self) -> u32 {
        self.add_track(1)
    }

    pub fn add_instrument_track(&self) -> u32 {
        self.add_track(2)
    }

    pub fn add_bus_track(&self) -> u32 {
        self.add_track(3)
    }

    /// Aux channels share the native Bus signal type, but remain a distinct
    /// named operation for UI and automation clients.
    pub fn add_aux_track(&self) -> u32 {
        let id = self.add_bus_track();
        if id != 0 {
            if let Ok(mut aux_ids) = self.aux_track_ids.lock() {
                if aux_ids.insert(id) {
                    if let Some(engine) = self.engine_opt() {
                        engine.mark_project_layout_changed();
                    }
                }
            }
            // Keep Aux creation visibly distinct in the arrange/mixer views
            // even though the native signal path uses the shared BusTrack
            // implementation.
            let _ = self.set_track_name(id, &format!("Aux {}", id));
        }
        id
    }

    pub fn add_vocal_track(&self) -> u32 {
        self.add_track(4)
    }

    /// Video tracks carry picture, not signal: they share the silent
    /// non-MIDI runtime path (no audio regions render from them) and
    /// stay un-routed like Bus/Vocal tracks.
    pub fn add_video_track(&self) -> u32 {
        self.add_track(5)
    }

    pub fn aux_track_ids_json(&self) -> String {
        let mut ids = self
            .aux_track_ids
            .lock()
            .map(|value| value.iter().copied().collect::<Vec<_>>())
            .unwrap_or_default();
        ids.sort_unstable();
        serde_json::to_string(&ids).unwrap_or_else(|_| "[]".to_owned())
    }

    pub fn restore_aux_track_ids_json(&self, snapshot: &str) -> bool {
        let Ok(ids) = serde_json::from_str::<Vec<u32>>(snapshot) else {
            return false;
        };
        if ids.contains(&0) || ids.windows(2).any(|pair| pair[0] >= pair[1]) {
            return false;
        }
        // Existence is validated against the live layout, mirroring
        // `restore_audio_input_assignments_json`: a stranded dead ID
        // must never enter the mirror.
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Ok(layout) =
            serde_json::from_str::<serde_json::Value>(&engine.project_layout_json())
        else {
            return false;
        };
        let track_ids = layout
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|track| track.get("id").and_then(serde_json::Value::as_u64))
            .filter_map(|id| u32::try_from(id).ok())
            .collect::<std::collections::HashSet<_>>();
        if ids.iter().any(|id| !track_ids.contains(id)) {
            return false;
        }
        let Ok(mut current) = self.aux_track_ids.lock() else {
            return false;
        };
        let next = ids.into_iter().collect::<HashSet<_>>();
        if *current != next {
            *current = next;
            if let Some(engine) = self.engine_opt() {
                engine.mark_project_layout_changed();
            }
        }
        true
    }

    pub fn add_vca_group(&self, group_id: u32, gain: f32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.add_vca_group(group_id, gain))
    }

    pub fn assign_track_to_vca(&self, track_id: u32, group_id: u32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.assign_track_to_vca(track_id, group_id))
    }

    pub fn set_vca_group_gain(&self, group_id: u32, gain: f32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.set_vca_group_gain(group_id, gain))
    }

    pub fn get_vca_track_gain(&self, track_id: u32) -> f32 {
        self.engine_opt()
            .map_or(1.0, |engine| engine.get_vca_track_gain(track_id))
    }

    pub fn get_vca_snapshot_json(&self) -> String {
        self.engine_opt()
            .map(|engine| engine.get_vca_snapshot_json().to_string())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn clear_vca_groups(&self) {
        if let Some(engine) = self.engine_opt() {
            engine.clear_vca_groups();
        }
    }

    /// Publishes a native immutable freeze snapshot for a track.  This is a
    /// real graph operation, not merely a project flag: the native engine
    /// renders and owns the frozen audio before returning success.
    pub fn freeze_track_diagnostic_json(&self, track_id: u32, total_samples: u64) -> String {
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({
                "ok": false,
                "code": "engine_unavailable",
                "retryable": true,
            })
            .to_string();
        };
        let sample_rate = engine.get_sample_rate().round() as u32;
        if total_samples == 0 || sample_rate == 0 {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_freeze_range",
                "retryable": false,
            })
            .to_string();
        }
        if engine.freeze_track(track_id, total_samples, sample_rate) {
            return serde_json::json!({
                "ok": true,
                "operation": "freeze_track",
                "track_id": track_id,
                "total_samples": total_samples,
                "sample_rate": sample_rate,
                "audio_generation": engine.get_audio_config_generation(),
                "frozen": true,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": false,
            "code": "freeze_track_rejected",
            "track_id": track_id,
            "retryable": true,
        })
        .to_string()
    }

    pub fn freeze_track_to_project_end_diagnostic_json(&self, track_id: u32) -> String {
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok":false,"code":"engine_unavailable","retryable":true})
                .to_string();
        };
        let sample_rate = engine.get_sample_rate().round() as u32;
        if sample_rate == 0 || !engine.freeze_track_to_project_end(track_id, sample_rate) {
            return serde_json::json!({"ok":false,"code":"freeze_track_rejected","track_id":track_id}).to_string();
        }
        serde_json::json!({"ok":true,"operation":"freeze_track","track_id":track_id,"sample_rate":sample_rate,"scope":"project_end"}).to_string()
    }

    pub fn freeze_track_to_project_end(&self, track_id: u32) -> bool {
        self.engine_opt().is_some_and(|engine| {
            let sample_rate = engine.get_sample_rate().round() as u32;
            sample_rate != 0 && engine.freeze_track_to_project_end(track_id, sample_rate)
        })
    }

    pub fn unfreeze_track(&self, track_id: u32) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        match edit_with_freeze_history_sync(engine.get_core(), track_id, false, || {
            engine.unfreeze_track(track_id)
        }) {
            // The edit stands unfrozen without an undo entry (the host
            // has set `freeze_history_rejected` for the UI poll):
            // reporting failure here would claim the track is still
            // frozen when it is not.
            crate::track_freeze_host::FreezeEditOutcome::AppliedUnrecorded => {
                log::warn!(
                    "Track {track_id} was unfrozen but its unfreeze history could not be \
                     recorded; it can be frozen individually"
                );
                true
            }
            crate::track_freeze_host::FreezeEditOutcome::Recorded => true,
            crate::track_freeze_host::FreezeEditOutcome::Rejected => false,
        }
    }

    pub fn is_track_frozen(&self, track_id: u32) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.is_track_frozen(track_id))
    }

    /// Freeze the track's entire timeline to a cache that project save can
    /// reference. Each freeze gets its own file so previous saves remain valid.
    pub fn freeze_track_with_cache(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!self.is_playing(), "Stop playback before freezing a track");
        let engine = self.engine_opt()
            .ok_or_else(|| anyhow::anyhow!("Audio engine is unavailable"))?;
        let directory = Self::create_render_in_place_directory(project_path)?;
        let path = directory.join("Freeze.wav");
        let outcome = path.to_str().map_or(
            crate::track_freeze_host::FreezeEditOutcome::Rejected,
            |path| {
                edit_with_freeze_history_sync(engine.get_core(), track_id, true, || unsafe {
                    crate::track_freeze_host::freeze_project_end_to_file(
                        engine.get_core().host(),
                        track_id,
                        engine.get_sample_rate().round() as u32,
                        crate::track_freeze_host::FREEZE_TAIL_SECONDS,
                        path,
                        false,
                        None,
                    )
                })
            },
        );
        finish_freeze_with_cache(outcome, track_id, &directory)
    }

    pub fn freeze_track_to_file_diagnostic_json(
        &self,
        track_id: u32,
        path: &str,
        total_samples: u64,
    ) -> String {
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable", "retryable": true}).to_string();
        };
        let sample_rate = engine.get_sample_rate().round() as u32;
        if path.trim().is_empty() || total_samples == 0 || sample_rate == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_freeze_request", "retryable": false}).to_string();
        }
        match edit_with_freeze_history_sync(engine.get_core(), track_id, true, || {
            engine.get_sample_rate().round() as u32 == sample_rate
                && engine.freeze_track_to_file(track_id, path, total_samples, sample_rate)
        }) {
            crate::track_freeze_host::FreezeEditOutcome::Recorded => serde_json::json!({
                "ok": true,
                "operation": "freeze_track",
                "track_id": track_id,
                "path": path,
                "total_samples": total_samples,
                "sample_rate": sample_rate,
                "audio_generation": engine.get_audio_config_generation(),
                "frozen": true,
            })
            .to_string(),
            // The freeze stands published without an undo entry (the
            // host has set `freeze_history_rejected` for the UI poll):
            // success, but flagged so callers do not assume undoable.
            crate::track_freeze_host::FreezeEditOutcome::AppliedUnrecorded => {
                log::warn!(
                    "{}",
                    crate::track_freeze_host::freeze_applied_unrecorded_message(track_id, 0, 1)
                );
                serde_json::json!({
                    "ok": true,
                    "operation": "freeze_track",
                    "track_id": track_id,
                    "path": path,
                    "total_samples": total_samples,
                    "sample_rate": sample_rate,
                    "audio_generation": engine.get_audio_config_generation(),
                    "frozen": true,
                    "freeze_history_recorded": false,
                })
                .to_string()
            }
            crate::track_freeze_host::FreezeEditOutcome::Rejected => serde_json::json!({"ok": false, "code": "freeze_track_file_rejected", "track_id": track_id, "retryable": true}).to_string(),
        }
    }

    pub fn unfreeze_track_diagnostic_json(&self, track_id: u32) -> String {
        let Some(_) = self.engine_opt() else {
            return serde_json::json!({
                "ok": false,
                "code": "engine_unavailable",
                "retryable": true,
            })
            .to_string();
        };
        if self.unfreeze_track(track_id) {
            return serde_json::json!({
                "ok": true,
                "operation": "unfreeze_track",
                "track_id": track_id,
                "frozen": false,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": false,
            "code": "track_not_found",
            "track_id": track_id,
            "retryable": false,
        })
        .to_string()
    }

    pub fn track_freeze_status_diagnostic_json(&self, track_id: u32) -> String {
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        serde_json::json!({
            "ok": true,
            "operation": "track_freeze_status",
            "track_id": track_id,
            "frozen": engine.is_track_frozen(track_id),
        })
        .to_string()
    }
    pub fn add_track_diagnostic_json(&self, t_type: u32) -> String {
        if t_type > 5 {
            return serde_json::json!({
                "ok": false,
                "code": "unsupported_track_type",
                "track_type": t_type,
                "supported_track_types": ["Audio", "Midi", "Instrument", "Bus", "Vocal", "Video"],
                "retryable": false,
            })
            .to_string();
        }
        if self.engine_none() {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "engine_unavailable",
                    "audio engine unavailable",
                )
                .retryable(true),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if let Some(live_count) = self.live_track_count() {
            if let Some(diagnostic) = track_limit_diagnostic_json(live_count, t_type) {
                return diagnostic;
            }
        }
        let track_id = self.add_track(t_type);
        if track_id != 0 {
            return format!("{{\"ok\":true,\"track_id\":{track_id}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "track_creation_failed",
                "track allocation failed",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    /// Moves a track to `to_index` (0-based engine table index) with
    /// one undo entry restoring the previous order.
    pub fn move_track(&self, id: u32, to_index: usize) -> bool {
        let _project_transaction = self
            .project_transaction
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.engine_opt()
            .is_some_and(|engine| engine.move_track(id, to_index))
    }

    pub fn remove_track(&self, id: u32) -> bool {
        // Input-assignment setters validate against this same graph while
        // holding the project transaction. Serialize removal so a route cannot
        // be published for a track that disappears between validation and commit.
        let _project_transaction = self
            .project_transaction
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Snapshot the track's region ids before removal so their
        // hitpoint mirror rows can be purged after success.
        let removed_region_ids: Vec<u32> =
            serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
                .ok()
                .and_then(|layout| {
                    layout
                        .as_array()?
                        .iter()
                        .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(id)))
                        .and_then(|track| track.get("regions"))
                        .and_then(serde_json::Value::as_array)
                        .map(|regions| {
                            regions
                                .iter()
                                .filter_map(|region| {
                                    region.get("id").and_then(serde_json::Value::as_u64)
                                })
                                .filter_map(|region_id| u32::try_from(region_id).ok())
                                .collect()
                        })
                })
                .unwrap_or_default();
        let removed = self.engine_opt().is_some_and(|e| e.remove_track(id));
        if !removed {
            return false;
        }
        for region_id in &removed_region_ids {
            let _ = self.purge_region_hitpoints(*region_id);
        }
        let _ = self.purge_track_clip_controller_events(id);
        if let Ok(mut followers) = self.chord_follow_tracks.lock() {
            followers.retain(|row| row.track_id != id);
        }
        if let Ok(mut visuals) = self.track_visuals.lock() {
            visuals.retain(|row| row.track_id != id);
        }
        if let Ok(mut modes) = self.input_monitor_modes.lock() {
            modes.retain(|row| row.track_id != id);
        }
        if let Ok(mut rows) = self.deactivated_tracks.lock() {
            rows.retain(|row| row.track_id != id);
        }
        let mut detached_cues = Vec::new();
        let mut restore_main_monitor = false;
        if let Ok(mut control_room) = self.control_room.lock() {
            for cue in &mut control_room.cues {
                if cue.bus_track_id == Some(id) {
                    detached_cues.push(cue.id);
                    cue.bus_track_id = None;
                }
            }
            if control_room
                .active_cue
                .is_some_and(|cue_id| detached_cues.contains(&cue_id))
            {
                control_room.active_cue = None;
                restore_main_monitor = true;
            }
        }
        if self.engine_opt().is_some() {
            let handle = self.control_room_handle();
            for cue_id in detached_cues {
                // Clearing the bus target needs no track-list lookup: the
                // native setter only validated non-zero targets.
                let _ = unsafe {
                    crate::control_room_runtime::hirari_control_room_set_cue_bus(handle, cue_id, 0)
                };
            }
            if restore_main_monitor {
                let _ = unsafe {
                    crate::control_room_runtime::hirari_control_room_select_cue(handle, 0)
                };
            }
        }
        if let Ok(mut aux_ids) = self.aux_track_ids.lock() {
            if aux_ids.remove(&id) {
                if let Some(engine) = self.engine_opt() {
                    engine.mark_project_layout_changed();
                }
            }
        }
        if let Ok(mut assignments) = self.audio_input_assignments.lock() {
            assignments.retain(|assignment| assignment.track_id != id);
        }
        if let Ok(mut patterns) = self.step_sequencer_patterns.lock() {
            patterns.retain(|pattern| pattern.track_id != id);
        }
        // Round-11 A4 follow-up: drop macro/MIDI-learn mappings that target
        // plugins on the removed track (helper lives with the plugin
        // wrappers; `macro:N` MIDI-learn targets are preserved there).
        self.purge_mappings_for_removed_track(id);
        if let Ok(mut stacks) = self.track_stacks.lock() {
            for stack in stacks.iter_mut() {
                stack.member_track_ids.retain(|member| *member != id);
            }
            stacks.retain(|stack| !stack.member_track_ids.is_empty());
        }
        if let Ok(mut bases) = self.track_stack_base_volumes.lock() {
            bases.remove(&id);
        }
        let _ = self.apply_track_stack_gains();
        true
    }
    pub fn remove_track_diagnostic_json(&self, id: u32) -> String {
        if self.engine_none() {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "engine_unavailable",
                    "audio engine unavailable",
                )
                .retryable(true),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if self.remove_track(id) {
            return format!("{{\"ok\":true,\"track_id\":{id}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                "track removal rejected",
            )
            .object(format!("track:{id}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    pub fn set_track_name(&self, id: u32, name: &str) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.set_track_name(id, name))
    }

    pub fn set_track_name_diagnostic_json(&self, id: u32, name: &str) -> String {
        if id == 0 || name.trim().is_empty() || name.contains('\0') || name.len() > 256 {
            let error = crate::bridge_error::BridgeError::new(
                "invalid_track_name",
                "track id or name is invalid",
            )
            .object(format!("track:{id}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if engine.set_track_name(id, name) {
            return format!("{{\"ok\":true,\"track_id\":{id}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                "track rename was rejected",
            )
            .object(format!("track:{id}"))
            .at_generation(self.project_generation())
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    // --- Track visuals (packed color + hide) ---
    //
    // A track opts into a color with `set_track_color` (packed
    // `0x00RRGGBB`; anything above `MAX_TRACK_COLOR` is refused) and into
    // being hidden with `set_track_hidden`. Both attributes are carried
    // on the document track (`ProjectTrack::color` skip-if-none,
    // `hidden` skip-if-false, so legacy files are byte-identical) via
    // the sorted mirror table below, overlaid at save and restored with
    // native-id remapping at load — the `TrackChordFollowContract`
    // precedent. The native engine owns no such fields (the layout JSON
    // carries neither, exactly like `follow_chord_track`), so this is
    // purely a control-plane mirror: hide has no engine behavior change
    // in this wave, and arrange filtering is the later UI wave.

    fn track_visual_track_exists(&self, track_id: u32) -> bool {
        if track_id == 0 {
            return false;
        }
        let Ok(layout) =
            serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return false;
        };
        layout.as_array().is_some_and(|tracks| {
            tracks.iter().any(|track| {
                track.get("id").and_then(serde_json::Value::as_u64)
                    == Some(u64::from(track_id))
            })
        })
    }

    pub fn track_visuals_json(&self) -> String {
        self.track_visuals
            .lock()
            .ok()
            .and_then(|rows| serde_json::to_string(&*rows).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Restores the visual table from document tracks at load/rollback
    /// time. Rows are canonicalized to sorted, unique, non-default rows
    /// (a row carrying neither a color nor `hidden` is dropped).
    pub fn restore_track_visuals_json(&self, snapshot: &str) -> bool {
        let Ok(mut rows) =
            serde_json::from_str::<Vec<crate::project_contracts::TrackVisualContract>>(
                snapshot,
            )
        else {
            return false;
        };
        if rows.len() > 4096 {
            return false;
        }
        let mut ids = HashSet::new();
        if rows
            .iter()
            .any(|row| row.validate().is_err() || !ids.insert(row.track_id))
        {
            return false;
        }
        rows.retain(|row| row.color.is_some() || row.hidden);
        rows.sort_by_key(|row| row.track_id);
        let Ok(mut current) = self.track_visuals.lock() else {
            return false;
        };
        *current = rows;
        true
    }

    pub fn track_color(&self, track_id: u32) -> Option<u32> {
        self.track_visuals.lock().ok().and_then(|rows| {
            rows.iter()
                .find(|row| row.track_id == track_id)
                .and_then(|row| row.color)
        })
    }

    pub fn track_hidden(&self, track_id: u32) -> bool {
        self.track_visuals.lock().is_ok_and(|rows| {
            rows.iter()
                .any(|row| row.track_id == track_id && row.hidden)
        })
    }

    fn set_track_color_checked(
        &self,
        track_id: u32,
        color: u32,
    ) -> Result<(), &'static str> {
        if track_id == 0 {
            return Err("invalid_track_id");
        }
        if color > crate::project_contracts::MAX_TRACK_COLOR {
            return Err("invalid_track_color");
        }
        if !self.track_visual_track_exists(track_id) {
            return Err("track_not_found");
        }
        let Ok(mut rows) = self.track_visuals.lock() else {
            return Err("track_visual_state_unavailable");
        };
        if let Some(row) = rows.iter_mut().find(|row| row.track_id == track_id) {
            row.color = Some(color);
        } else {
            rows.push(crate::project_contracts::TrackVisualContract {
                track_id,
                color: Some(color),
                hidden: false,
            });
            rows.sort_by_key(|row| row.track_id);
        }
        Ok(())
    }

    pub fn set_track_color(&self, track_id: u32, color: u32) -> bool {
        self.set_track_color_checked(track_id, color).is_ok()
    }

    pub fn set_track_color_diagnostic_json(&self, track_id: u32, color: u32) -> String {
        match self.set_track_color_checked(track_id, color) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "set_track_color",
                "track_id": track_id,
                "color": color,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }

    fn set_track_hidden_checked(
        &self,
        track_id: u32,
        hidden: bool,
    ) -> Result<(), &'static str> {
        if track_id == 0 {
            return Err("invalid_track_id");
        }
        if !self.track_visual_track_exists(track_id) {
            return Err("track_not_found");
        }
        let Ok(mut rows) = self.track_visuals.lock() else {
            return Err("track_visual_state_unavailable");
        };
        if hidden {
            if let Some(row) = rows.iter_mut().find(|row| row.track_id == track_id) {
                row.hidden = true;
            } else {
                rows.push(crate::project_contracts::TrackVisualContract {
                    track_id,
                    color: None,
                    hidden: true,
                });
                rows.sort_by_key(|row| row.track_id);
            }
        } else if let Some(position) =
            rows.iter().position(|row| row.track_id == track_id)
        {
            rows[position].hidden = false;
            // A row with neither attribute left is the default: drop it
            // so the table (and the saved document) stay minimal.
            if rows[position].color.is_none() {
                rows.remove(position);
            }
        }
        Ok(())
    }

    pub fn set_track_hidden(&self, track_id: u32, hidden: bool) -> bool {
        self.set_track_hidden_checked(track_id, hidden).is_ok()
    }

    pub fn set_track_hidden_diagnostic_json(&self, track_id: u32, hidden: bool) -> String {
        match self.set_track_hidden_checked(track_id, hidden) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "set_track_hidden",
                "track_id": track_id,
                "hidden": hidden,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }

    pub fn new_project(&self) {
        let _project_transaction = self
            .project_transaction
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stash = self
            .plugin_gui_state_stash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        stash.clear();
        let mut pending = self
            .plugin_gui_state_stash_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pending.clear();
        drop(stash);
        drop(pending);
        self.plugin_editor_open_stash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.plugin_editor_open_stash_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.bump_load_generation();
        if let Some(e) = self.engine_opt() {
            // Authoring locks always precede the edit gate. Keep all four
            // mirrors locked until the complete native reset is finished so no
            // writer can survive between realtime and metadata replacement.
            let mut pending = self
                .midi_note_transaction_before
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let mut notes = self.scheduled_midi_notes.lock_recover();
            let mut rates = self
                .midi_vibrato_rates
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let mut history = self
                .midi_lyric_history
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
            e.get_core().new_project_with_midi_reset_under_gate(&gate, || {
                let reset = e.reset_midi_project_state_locked(Vec::new(), &gate);
                if reset {
                    pending.take();
                    notes.clear();
                    rates.clear();
                    history.clear();
                }
                reset
            });
            e.publish_midi_expressions(Vec::new());
        } else {
            self.reset_midi_authoring_transaction();
            self.scheduled_midi_notes.lock_recover().clear();
            self.midi_vibrato_rates
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
            self.midi_lyric_history
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }
        // The native `new_project()` used to reset its own `TonalSync` member
        // to (root 0, Major). Now that the tonality lives here, this Core
        // mirror has to make the same reset or a fresh project would inherit
        // the previous project's key and scale.
        let mut tonal = self
            .tonal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *tonal = crate::tonal_sync::TonalOrchestrator::new();
        // Editor windows belong to the project that opened them, so the session
        // table resets with the rest of the project-scoped mirrors here.
        self.native_editor_sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        {
            let mut ids = self.aux_track_ids.lock_recover();
            if !ids.is_empty() {
                ids.clear();
                if let Some(engine) = self.engine_opt() {
                    engine.mark_project_layout_changed();
                }
            }
        }
        let mut events = self.midi_events.lock_recover();
        events.clear();
        self.release_unsaved_recordings();
        let mut session = self
            .recording_session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *session = None;
        // Punch locators are project-scoped like the cycle range the
        // native reset clears; a new project must not inherit them.
        self.restore_punch_points(None, None, false);
        let mut chords = self.chord_track.lock_recover();
        chords.clear();
        let mut history = self
            .chord_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        history.clear();
        let mut redo = self
            .chord_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        redo.clear();
        let mut history = self
            .marker_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        history.clear();
        let mut redo = self
            .marker_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        redo.clear();
        let mut key_history = self
            .key_event_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        key_history.clear();
        let mut key_redo = self
            .key_event_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        key_redo.clear();
        let mut repeat_history = self
            .repeat_section_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        repeat_history.clear();
        let mut repeat_redo = self
            .repeat_section_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        repeat_redo.clear();
        let mut drum_history = self
            .drum_lane_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drum_history.clear();
        let mut drum_redo = self
            .drum_lane_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drum_redo.clear();
        let mut history = self
            .comping_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        history.clear();
        let mut redo = self
            .comping_redo_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        redo.clear();
        let mut comping = self.comping.lock_recover();
        *comping = crate::comping::CompingOrchestrator::new();
        let mut vocals = self.openutau_vocals.lock_recover();
        vocals.clear();
        let mut assignments = self.audio_input_assignments.lock_recover();
        assignments.clear();
        let mut patterns = self.step_sequencer_patterns.lock_recover();
        patterns.clear();
        let mut key_events = self.key_signature_events.lock_recover();
        key_events.clear();
        let mut expression_maps = self.expression_maps.lock_recover();
        expression_maps.clear();
        let mut stacks = self.track_stacks.lock_recover();
        stacks.clear();
        let mut bases = self
            .track_stack_base_volumes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        bases.clear();
        let mut mappings = self.macro_mappings.lock_recover();
        mappings.clear();
        let mut mappings = self.midi_learn_mappings.lock_recover();
        mappings.clear();
        let mut snapshots = self
            .mix_snapshots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *snapshots = crate::snapshots::SnapshotOrchestrator::new();
        // The ARA2 endpoint and any in-flight stems queue belong to the
        // outgoing project; a stale document binding or batch must not
        // survive into the fresh one.
        self.ara2_protocol
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .unbind_document();
        *self
            .stem_batch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        let mut acquired = self
            .midi_pickup_acquired
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        acquired.clear();
        let mut control_room = self.control_room.lock_recover();
        *control_room = crate::control_room::ControlRoomState::default();
        let mut external_sync = self
            .external_sync
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *external_sync = crate::sync_transport::ExternalSyncController::default();
        {
            let mut queue = self
                .export_queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            queue.jobs.clear();
            queue.last_error = None;
        }
        self.advanced_export
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear_project_jobs();
        let mut events = self
            .plugin_parameter_events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        events.clear();
        let mut hitpoints = self.hitpoints.lock_recover();
        hitpoints.clear();
        let mut clip_controllers = self.clip_controller_events.lock_recover();
        clip_controllers.clear();
        let mut grooves = self.groove_templates.lock_recover();
        grooves.clear();
        let mut sections = self.arranger_sections.lock_recover();
        sections.clear();
        let mut followers = self.chord_follow_tracks.lock_recover();
        followers.clear();
        let mut visuals = self.track_visuals.lock_recover();
        visuals.clear();
        let mut modes = self.input_monitor_modes.lock_recover();
        modes.clear();
        let mut deactivated = self.deactivated_tracks.lock_recover();
        deactivated.clear();
        self.reset_markers();
        self.reset_repeat_sections();
        self.reset_drum_lane_names();
    }
    pub fn duplicate_track(&self, id: u32) -> u32 {
        // Duplication is a track add too: refuse at the cap rather
        // than create a copy publication can never reach.
        if self.track_add_at_cap() {
            log::warn!(
                "track duplication refused at cap: max {} live tracks",
                crate::engine_track_table::MAX_ACTIVE_TRACKS
            );
            return 0;
        }
        self.engine_opt().map_or(0, |e| e.duplicate_track(id))
    }

    pub fn duplicate_track_diagnostic_json(&self, id: u32) -> String {
        if id == 0 {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "invalid_track_id",
                    "track id must be non-zero",
                )
                .object(format!("track:{id}")),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if let Some(live_count) = self.live_track_count() {
            if crate::engine_track_table::track_add_would_exceed(live_count) {
                return serde_json::json!({
                    "ok": false,
                    "code": crate::engine_track_table::TRACK_LIMIT_CODE,
                    "source_track_id": id,
                    "live_tracks": live_count,
                    "max_tracks": crate::engine_track_table::MAX_ACTIVE_TRACKS,
                    "retryable": false,
                })
                .to_string();
            }
        }
        let new_id = engine.duplicate_track(id);
        if new_id != 0 {
            return format!("{{\"ok\":true,\"source_track_id\":{id},\"track_id\":{new_id}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "track_not_found_or_rejected",
                "track duplication was rejected",
            )
            .object(format!("track:{id}"))
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    pub fn add_region(&self, tid: u32, path: &str, start: f64) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.add_region(tid, path, start))
    }

    pub fn add_region_diagnostic_json(&self, tid: u32, path: &str, start: f64) -> String {
        if tid == 0 || path.is_empty() || path.contains('\0') || !start.is_finite() || start < 0.0 {
            let error = crate::bridge_error::BridgeError::new(
                "invalid_region_input",
                "region target, path, or start position is invalid",
            )
            .object(format!("track:{tid}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if !Path::new(path).is_file() {
            let error = crate::bridge_error::BridgeError::new(
                "region_audio_not_found",
                "region audio path is not a regular file",
            )
            .object(path)
            .retryable(true);
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if engine.add_region(tid, path, start) {
            return format!("{{\"ok\":true,\"track_id\":{tid}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "region_add_rejected",
                "native engine rejected region insertion",
            )
            .object(format!("track:{tid}"))
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
    pub fn add_region_at_beat(&self, tid: u32, path: &str, beat: f64) -> bool {
        self.add_region(tid, path, self.beats_to_samples(beat.max(0.0)) as f64)
    }
    /// Queue audio decoding off the UI thread. Returns zero when the request is invalid or rejected.
    pub fn queue_region_import_at_beat(&self, tid: u32, path: &str, beat: f64) -> u64 {
        if tid == 0 || path.is_empty() || path.contains('\0') || !beat.is_finite() || beat < 0.0 {
            return 0;
        }
        self.engine_opt().map_or(0, |engine| {
            engine.queue_region_import(tid, path, self.beats_to_samples(beat))
        })
    }
    /// Poll and commit a queued import. 0=pending, 1=committed, 2=failed/stale, 3=unknown ticket.
    pub fn complete_region_import(&self, ticket: u64) -> u8 {
        self.engine_opt()
            .map_or(3, |engine| engine.complete_region_import(ticket))
    }
    pub fn replace_region_audio(&self, tid: u32, rid: u32, path: &str) -> bool {
        self.engine_opt()
            .is_some_and(|e| e.replace_region_audio(tid, rid, path))
    }

    pub fn replace_region_audio_diagnostic_json(&self, tid: u32, rid: u32, path: &str) -> String {
        if tid == 0 || rid == 0 || path.is_empty() || path.contains('\0') {
            let error = crate::bridge_error::BridgeError::new(
                "invalid_region_input",
                "track, region, or audio path is invalid",
            )
            .object(format!("track:{tid}/region:{rid}"))
            .at_generation(self.project_generation());
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        if !Path::new(path).is_file() {
            let error = crate::bridge_error::BridgeError::new(
                "region_audio_not_found",
                "replacement audio path is not a regular file",
            )
            .object(path)
            .retryable(true);
            return serde_json::to_string(&error)
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let result = if engine.replace_region_audio(tid, rid, path) {
            return format!("{{\"ok\":true,\"track_id\":{tid},\"region_id\":{rid}}}");
        } else {
            crate::bridge_error::BridgeError::new(
                "region_replace_rejected",
                "native engine rejected audio replacement",
            )
            .object(format!("track:{tid}/region:{rid}"))
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }
}

#[cfg(test)]
mod new_project_poison_recovery_tests {
    fn poison_plain<T>(mutex: &std::sync::Mutex<T>) {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = mutex.lock().unwrap();
            panic!("poison mutex for new_project recovery test");
        }));
        assert!(result.is_err());
    }

    fn seed_stem_batch(core: &crate::HirariCore) {
        *core.stem_batch.lock().unwrap() = Some(crate::stem_export::StemBatchState::new(
            vec![
                (1, std::path::PathBuf::from("one.wav")),
                (2, std::path::PathBuf::from("two.wav")),
            ],
            0,
            0,
            false,
            false,
        ));
    }

    #[test]
    fn track_limit_diagnostic_names_the_cap_only_at_the_cap() {
        use super::track_limit_diagnostic_json;
        // Below the cap there is no refusal.
        assert!(track_limit_diagnostic_json(0, 0).is_none());
        assert!(track_limit_diagnostic_json(
            crate::engine_track_table::MAX_ACTIVE_TRACKS - 1,
            0
        )
        .is_none());
        // At (and beyond) the cap the refusal is the named diagnostic,
        // carrying the live/max counts — never a silent 0 or a track
        // that exists but publication can never reach.
        for live in [
            crate::engine_track_table::MAX_ACTIVE_TRACKS,
            crate::engine_track_table::MAX_ACTIVE_TRACKS + 1,
        ] {
            let diagnostic = track_limit_diagnostic_json(live, 1)
                .expect("at-cap add must produce the named diagnostic");
            let value: serde_json::Value =
                serde_json::from_str(&diagnostic).expect("diagnostic must be JSON");
            assert_eq!(value["ok"], false);
            assert_eq!(
                value["code"],
                crate::engine_track_table::TRACK_LIMIT_CODE
            );
            assert_eq!(value["code"], "track_limit_exceeded");
            assert_eq!(value["live_tracks"], live);
            assert_eq!(
                value["max_tracks"],
                crate::engine_track_table::MAX_ACTIVE_TRACKS
            );
        }
    }

    #[test]
    fn add_track_diagnostic_below_cap_still_creates() {
        // Seeding a full 256-track graph to hit the refusal end-to-end
        // is disproportionate; the at-cap refusal is covered by the
        // pure diagnostic test above against the same predicate and
        // code the boundary consumes. This pins the below-cap path.
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let diagnostic = core.add_track_diagnostic_json(0);
        let value: serde_json::Value =
            serde_json::from_str(&diagnostic).expect("diagnostic must be JSON");
        assert_eq!(value["ok"], true, "below-cap add must succeed: {diagnostic}");
        assert_ne!(value["track_id"].as_u64(), Some(0));
    }

    #[test]
    fn stem_batch_progress_recovers_poisoned_lock() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        seed_stem_batch(&core);
        poison_plain(&core.stem_batch);
        assert_eq!(core.stem_batch_progress(), Some((0, 2)));
    }

    #[test]
    fn new_project_clears_poisoned_mirrors_stem_batch_and_editor_sessions() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.restore_hitpoints_json(
            "[{\"region_id\":5,\"source_sample\":1200,\"strength\":2.0,\"manual\":true}]"
        ));
        seed_stem_batch(&core);
        core.native_editor_sessions
            .lock()
            .unwrap()
            .adopt(3, 4, 11);
        assert_eq!(
            core.native_editor_sessions.lock().unwrap().session(3, 4),
            11
        );

        poison_plain(&core.stem_batch);
        poison_plain(&core.native_editor_sessions);
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = core.hitpoints.lock().expect("hitpoints lock");
            panic!("poison hitpoints for new_project recovery test");
        }));
        assert!(poisoned.is_err());

        core.new_project();

        assert!(core.hitpoints.lock_recover().is_empty());
        assert!(
            core.stem_batch
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_none()
        );
        assert_eq!(core.stem_batch_progress(), None);
        assert_eq!(
            core.native_editor_sessions
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .session(3, 4),
            0
        );
    }
}

#[cfg(test)]
mod sync_freeze_outcome_tests {
    use super::finish_freeze_with_cache;
    use crate::track_freeze_host::FreezeEditOutcome;

    fn unique_parent(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let parent = std::env::temp_dir().join(format!(
            "hirari-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&parent).expect("test parent must be creatable");
        parent
    }

    fn freeze_artifacts(parent: &std::path::Path) -> Vec<std::path::PathBuf> {
        let rendered = parent.join("Rendered Audio");
        let Ok(entries) = std::fs::read_dir(&rendered) else {
            return Vec::new();
        };
        let mut artifacts = Vec::new();
        for entry in entries.flatten() {
            let artifact = entry.path().join("Freeze.wav");
            if artifact.is_file() {
                artifacts.push(artifact);
            }
        }
        artifacts.sort();
        artifacts
    }

    fn seeded_core() -> (crate::HirariCore, u32, std::path::PathBuf) {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 69, 100, 0, 4096);
        let parent = unique_parent("sync-freeze-outcome");
        (core, track, parent)
    }

    #[test]
    fn sync_freeze_classification_reclassifies_only_applied_and_standing() {
        // No in-process seam stages the host's post-edit-snapshot
        // failure with the track still standing frozen: that snapshot
        // fails only when the track session itself is gone, which any
        // probe sees too. The pure classifier is therefore pinned by
        // table; the wrapper wiring (applied tracking, probe, flag) is
        // exercised end-to-end by the rollback test below, and the
        // reclassified outcome feeds the same caller branches the
        // AppliedUnrecorded routing test pins.
        use super::classify_sync_freeze_outcome;
        use crate::track_freeze_host::FreezeEditOutcome;
        // (host, edit_applied, freezing, post_frozen, degenerate) -> expected
        let cases: [(
            FreezeEditOutcome,
            bool,
            bool,
            Option<bool>,
            bool,
            FreezeEditOutcome,
        ); 14] = [
            // Host verdicts pass through untouched whatever applied.
            (
                FreezeEditOutcome::Recorded,
                true,
                true,
                Some(true), false,
                FreezeEditOutcome::Recorded,
            ),
            (
                FreezeEditOutcome::Recorded,
                false,
                false,
                None, false,
                FreezeEditOutcome::Recorded,
            ),
            (
                FreezeEditOutcome::AppliedUnrecorded,
                true,
                true,
                Some(true), false,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
            (
                FreezeEditOutcome::AppliedUnrecorded,
                true,
                false,
                Some(false), false,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
            // Edit never ran / returned false: plain rejection, even
            // when the pre-existing state already matches the intent
            // (a failed re-freeze of a frozen track applied nothing).
            (
                FreezeEditOutcome::Rejected,
                false,
                true,
                Some(true), false,
                FreezeEditOutcome::Rejected,
            ),
            (
                FreezeEditOutcome::Rejected,
                false,
                false,
                Some(false), false,
                FreezeEditOutcome::Rejected,
            ),
            // Post-edit snapshot failed after the edit applied and the
            // intended state stands: published but unrecorded.
            (
                FreezeEditOutcome::Rejected,
                true,
                true,
                Some(true), false,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
            (
                FreezeEditOutcome::Rejected,
                true,
                false,
                Some(false), false,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
            // Record failed and rollback restored the pre-edit state:
            // the rejection is honest and stays.
            (
                FreezeEditOutcome::Rejected,
                true,
                true,
                Some(false), false,
                FreezeEditOutcome::Rejected,
            ),
            (
                FreezeEditOutcome::Rejected,
                true,
                false,
                Some(true), false,
                FreezeEditOutcome::Rejected,
            ),
            // No probe evidence: never upgrade on a guess.
            (
                FreezeEditOutcome::Rejected,
                true,
                true,
                None, false,
                FreezeEditOutcome::Rejected,
            ),
            (
                FreezeEditOutcome::Rejected,
                true,
                false,
                None, false,
                FreezeEditOutcome::Rejected,
            ),
            // Degenerate rollback (batch 426): re-freeze of an
            // already-frozen track rolled back to the previous
            // artifact (identical stamp) — probe reads frozen but
            // the new freeze never landed: stay Rejected.
            (
                FreezeEditOutcome::Rejected,
                true,
                true,
                Some(true),
                true,
                FreezeEditOutcome::Rejected,
            ),
            // Same stamp match on the unfreeze side is not the
            // degenerate shape (wrapper only computes it when
            // freezing): upgrade stands.
            (
                FreezeEditOutcome::Rejected,
                true,
                false,
                Some(false),
                true,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
        ];
        for (index, (host, applied, freezing, post_frozen, degenerate, expected)) in
            cases.into_iter().enumerate()
        {
            assert_eq!(
                classify_sync_freeze_outcome(host, applied, freezing, post_frozen, degenerate),
                expected,
                "case {index}: host={host:?} applied={applied} freezing={freezing} post={post_frozen:?}"
            );
        }
    }

    #[test]
    fn freeze_with_cache_applied_unrecorded_is_ok_and_keeps_artifact() {
        // A checked undo replay is the only in-process record-failure
        // seam (`checked_replay_active`), and replay holds the MIDI
        // edit gate that freeze publication must lock — staging a
        // freeze inside replay deadlocks on the same thread, and on
        // another thread the flag clears before the gate releases, so
        // the freeze records normally. The unfreeze mirror below
        // stages the same double failure end-to-end (unfreeze needs
        // no gate); this pins the freeze-side routing branch itself:
        // AppliedUnrecorded is Ok with the artifact retained, never
        // the old remove-dir-and-bail applied to a frozen track.
        let parent = unique_parent("freeze-outcome-routing");
        let seeded_dir = |name: &str| {
            let directory = parent.join(name);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join("Freeze.wav"), b"frozen").unwrap();
            directory
        };

        let applied = seeded_dir("applied-unrecorded");
        finish_freeze_with_cache(FreezeEditOutcome::AppliedUnrecorded, 7, &applied)
            .expect("applied-unrecorded freeze must report success, not bail");
        assert!(
            applied.join("Freeze.wav").is_file(),
            "the artifact directory IS the freeze and must be retained"
        );

        let recorded = seeded_dir("recorded");
        finish_freeze_with_cache(FreezeEditOutcome::Recorded, 7, &recorded)
            .expect("recorded freeze must succeed");
        assert!(recorded.join("Freeze.wav").is_file());

        // A rejected freeze owns an empty directory (the freeze host
        // removes its artifact file on failure), which is exactly
        // what the best-effort remove_dir can clean up.
        let rejected = parent.join("rejected");
        std::fs::create_dir_all(&rejected).unwrap();
        let error = finish_freeze_with_cache(FreezeEditOutcome::Rejected, 7, &rejected)
            .expect_err("rejected freeze must bail");
        assert_eq!(error.to_string(), "The engine could not freeze this track");
        assert!(
            !rejected.exists(),
            "only a rejected freeze removes its empty artifact directory"
        );

        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn sync_freeze_with_cache_recorded_and_rejected_paths_unchanged() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, parent) = seeded_core();
        let project = parent.join("Session.hirari").to_string_lossy().into_owned();
        let depth = core.undo_depth();

        core.freeze_track_with_cache(track, Some(&project))
            .expect("recorded sync freeze must succeed");
        assert!(core.is_track_frozen(track));
        assert!(!core.take_freeze_history_rejection());
        assert_eq!(core.undo_depth(), depth + 1, "one Freeze Track entry");
        let artifacts = freeze_artifacts(&parent);
        assert_eq!(artifacts.len(), 1, "exactly one cache artifact");
        assert!(
            std::fs::metadata(&artifacts[0]).unwrap().len() > 0,
            "the freeze artifact must be a real render"
        );

        // Rejected (unknown track surfaces before any edit applies):
        // the historical bail, and the just-created empty directory is
        // removed instead of stranding a render-* folder per failure.
        let error = core
            .freeze_track_with_cache(9_999, Some(&project))
            .expect_err("unknown track must bail");
        assert_eq!(error.to_string(), "The engine could not freeze this track");
        assert_eq!(
            freeze_artifacts(&parent).len(),
            1,
            "rejected freeze leaves no new artifact behind"
        );

        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn sync_unfreeze_applied_unrecorded_reports_success_and_sets_rejection_flag() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, parent) = seeded_core();
        let project = parent.join("Session.hirari").to_string_lossy().into_owned();
        core.freeze_track_with_cache(track, Some(&project))
            .expect("recorded sync freeze must succeed");
        assert!(core.is_track_frozen(track));
        assert!(!core.take_freeze_history_rejection(), "clear baseline flag");

        // Rollback-failure seam: with the cache file gone, restoring
        // the pre-unfreeze state fails its cache-current check.
        let artifacts = freeze_artifacts(&parent);
        assert_eq!(artifacts.len(), 1);
        std::fs::remove_file(&artifacts[0]).unwrap();

        // Record-failure seam: a checked undo replay owns
        // `checked_replay_active`, so history recording refuses while
        // the probe callback below performs the nested sync unfreeze.
        // Unfreeze publication needs no MIDI gate, so — unlike a
        // freeze — it can run inside the replay without deadlocking.
        let nested = std::sync::Arc::new(std::sync::Mutex::new(None::<bool>));
        let probe_result = std::sync::Arc::clone(&nested);
        let core_addr = &core as *const crate::HirariCore as usize;
        let depth_before_probe = core.undo_depth();
        let registered = {
            let engine = core.engine_opt().unwrap().get_core();
            let undo_state = engine.handle(crate::engine_session::H_UNDO);
            crate::undo_transaction::record_checked_action(
                undo_state,
                "Sync unfreeze outcome probe",
                move || {
                    // SAFETY: the probe runs synchronously inside
                    // `core.undo()` below, while `core` is alive and
                    // unmoved in this scope; only its address crosses.
                    let core_ref =
                        unsafe { &*(core_addr as *const crate::HirariCore) };
                    let unfrozen = core_ref.unfreeze_track(track);
                    *probe_result.lock().unwrap() = Some(unfrozen);
                    unfrozen
                },
                || true,
            )
        };
        assert!(registered, "probe entry must record outside replay");
        assert_eq!(core.undo_depth(), depth_before_probe + 1);

        core.undo();

        assert_eq!(
            *nested.lock().unwrap(),
            Some(true),
            "applied-unrecorded unfreeze must report success, not failure"
        );
        assert!(!core.is_track_frozen(track), "the track stands unfrozen");
        assert!(
            core.take_freeze_history_rejection(),
            "rejection flag surfaces the divergence to the UI poll"
        );
        assert!(!core.take_freeze_history_rejection());
        assert_eq!(
            core.undo_depth(),
            depth_before_probe,
            "the nested unfreeze recorded no undo entry"
        );

        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn sync_unfreeze_record_failure_with_successful_rollback_stays_rejected() {
        // The negative half of the post-edit classification: history
        // recording fails (checked-replay seam, as in the mirror test
        // above) but the cache file is intact, so the host rolls the
        // unfreeze back and returns a genuine `Rejected`. The sync
        // wrapper's probe must keep it rejected — the track stands
        // frozen again — and a plain retry afterwards records normally.
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, parent) = seeded_core();
        let project = parent.join("Session.hirari").to_string_lossy().into_owned();
        core.freeze_track_with_cache(track, Some(&project))
            .expect("recorded sync freeze must succeed");
        assert!(core.is_track_frozen(track));
        assert!(!core.take_freeze_history_rejection(), "clear baseline flag");

        let nested = std::sync::Arc::new(std::sync::Mutex::new(None::<bool>));
        let probe_result = std::sync::Arc::clone(&nested);
        let core_addr = &core as *const crate::HirariCore as usize;
        let depth_before_probe = core.undo_depth();
        let registered = {
            let engine = core.engine_opt().unwrap().get_core();
            let undo_state = engine.handle(crate::engine_session::H_UNDO);
            crate::undo_transaction::record_checked_action(
                undo_state,
                "Sync unfreeze rollback probe",
                move || {
                    // SAFETY: same scope discipline as the mirror test
                    // above — synchronous inside `core.undo()` below.
                    let core_ref =
                        unsafe { &*(core_addr as *const crate::HirariCore) };
                    let unfrozen = core_ref.unfreeze_track(track);
                    *probe_result.lock().unwrap() = Some(unfrozen);
                    unfrozen
                },
                || true,
            )
        };
        assert!(registered, "probe entry must record outside replay");

        core.undo();

        assert_eq!(
            *nested.lock().unwrap(),
            Some(false),
            "a rolled-back unfreeze must stay an honest rejection"
        );
        assert!(
            core.is_track_frozen(track),
            "rollback restored the pre-edit frozen state"
        );
        assert!(
            !core.take_freeze_history_rejection(),
            "no divergence flag for a cleanly rolled-back edit"
        );
        // The nested unfreeze recorded no undo entry of its own. (The
        // probe entry itself also survives: its replay action returned
        // false, so the undo machinery restores it — hence depths are
        // pinned relative to the post-undo value, not the pre-probe one.)
        let depth_after_undo = core.undo_depth();
        assert_eq!(depth_after_undo, depth_before_probe + 1);

        // Retry is sane: outside replay the same unfreeze applies and
        // records exactly one undo entry.
        assert!(core.unfreeze_track(track), "retry must unfreeze");
        assert!(!core.is_track_frozen(track));
        assert!(!core.take_freeze_history_rejection());
        assert_eq!(core.undo_depth(), depth_after_undo + 1);

        std::fs::remove_dir_all(&parent).unwrap();
    }
}
