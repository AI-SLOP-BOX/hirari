

fn clip_controller_diagnostic_json(
    operation: &str,
    track_id: u32,
    region_id: u32,
    kind: ClipControllerKindContract,
    result: Result<usize, &'static str>,
) -> String {
    match result {
        Ok(event_count) => serde_json::json!({
            "ok": true,
            "operation": operation,
            "track_id": track_id,
            "region_id": region_id,
            "kind": serde_json::to_value(kind).unwrap_or(serde_json::Value::Null),
            "event_count": event_count,
        })
        .to_string(),
        Err(code) => serde_json::json!({
            "ok": false,
            "code": code,
            "retryable": false,
            "track_id": track_id,
            "region_id": region_id,
            "kind": serde_json::to_value(kind).unwrap_or(serde_json::Value::Null),
        })
        .to_string(),
    }
}

impl HirariCore {
    /// Whether the lane's track (and region, when bound) exists in the
    /// live layout, returning the region's locked flag. `None` when the
    /// track or region is unknown; track-scoped lanes (`region_id == 0`)
    /// are never locked.
    fn clip_controller_lane_locked(&self, tid: u32, rid: u32) -> Option<bool> {
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let track = layout
            .as_array()?
            .iter()
            .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid)))?;
        if rid == 0 {
            return Some(false);
        }
        let region = track
            .get("regions")?
            .as_array()?
            .iter()
            .find(|region| region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(rid)))?;
        Some(
            region
                .get("locked")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        )
    }

    /// One lane's events in canonical (sample) order; empty when the
    /// lane holds none or the mirror lock is poisoned.
    pub fn clip_controller_events_lane(
        &self,
        track_id: u32,
        region_id: u32,
        kind: ClipControllerKindContract,
    ) -> Vec<ClipControllerEventContractRow> {
        if track_id == 0 || !clip_controller_kind_is_valid(kind) {
            return Vec::new();
        }
        self.clip_controller_events
            .lock()
            .map(|current| {
                current
                    .iter()
                    .filter(|event| {
                        event.track_id == track_id
                            && event.region_id == region_id
                            && event.kind == kind
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn clip_controller_events_json(&self) -> String {
        self.clip_controller_events
            .lock()
            .ok()
            .and_then(|value| serde_json::to_string(&*value).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Replace the whole mirror, refusing any batch that fails
    /// contract validation, canonical ordering, or the aggregate /
    /// per-lane caps. Used by project-load finalize after id remapping,
    /// mirroring `restore_hitpoints_json`.
    pub fn restore_clip_controller_events_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<ClipControllerEventContractRow>>(snapshot)
        else {
            return false;
        };
        if candidate.len() > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS {
            return false;
        }
        candidate.sort_by_key(clip_controller_sort_key);
        let mut lane_count = 0usize;
        let mut previous_lane: Option<(u32, u32, ClipControllerKindContract)> = None;
        let mut previous_key: Option<(u32, u32, ClipControllerKindContract, u64)> = None;
        for event in &candidate {
            if event.validate().is_err() {
                return false;
            }
            let key = clip_controller_sort_key(event);
            if previous_key.is_some_and(|previous| key <= previous) {
                return false;
            }
            previous_key = Some(key);
            let lane = (event.track_id, event.region_id, event.kind);
            lane_count = if previous_lane == Some(lane) {
                lane_count + 1
            } else {
                1
            };
            if lane_count > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS_PER_LANE {
                return false;
            }
            previous_lane = Some(lane);
        }
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    pub(crate) fn purge_region_clip_controller_events(&self, tid: u32, rid: u32) -> bool {
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return false;
        };
        current.retain(|event| !(event.track_id == tid && event.region_id == rid));
        true
    }

    pub(crate) fn purge_track_clip_controller_events(&self, tid: u32) -> bool {
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return false;
        };
        current.retain(|event| event.track_id != tid);
        true
    }

    /// Clone one region's rows onto a duplicate region (same track),
    /// mirroring `clone_region_hitpoints`. Count-safe: refuses rather
    /// than exceeding the project cap. Samples are absolute timeline
    /// samples and clone verbatim, like the hitpoint source samples.
    pub(crate) fn clone_region_clip_controller_events(
        &self,
        tid: u32,
        source_rid: u32,
        target_rid: u32,
    ) -> bool {
        if tid == 0 || source_rid == 0 || target_rid == 0 || source_rid == target_rid {
            return false;
        }
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return false;
        };
        let cloned: Vec<ClipControllerEventContractRow> = current
            .iter()
            .filter(|event| event.track_id == tid && event.region_id == source_rid)
            .cloned()
            .map(|mut event| {
                event.region_id = target_rid;
                event
            })
            .collect();
        if cloned.is_empty() {
            return true;
        }
        if current.len() + cloned.len() > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS {
            return false;
        }
        current.extend(cloned);
        current.sort_by_key(clip_controller_sort_key);
        true
    }

    fn set_clip_controller_events_inner(
        &self,
        track_id: u32,
        region_id: u32,
        kind: ClipControllerKindContract,
        events: &[ClipControllerEventContractRow],
    ) -> Result<usize, &'static str> {
        if track_id == 0 || !clip_controller_kind_is_valid(kind) {
            return Err("clip_controller_rejected");
        }
        let Some(locked) = self.clip_controller_lane_locked(track_id, region_id) else {
            return Err("clip_controller_lane_not_found");
        };
        if locked {
            return Err("clip_controller_rejected");
        }
        if events.len() > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS_PER_LANE {
            return Err("clip_controller_rejected");
        }
        // Fail-closed batch validation before any mutation: every row
        // must validate and belong to exactly this lane. Duplicate
        // samples collapse last-wins, matching the mirror's natural
        // (track, region, kind, sample) key.
        let mut by_sample: std::collections::BTreeMap<u64, ClipControllerEventContractRow> =
            std::collections::BTreeMap::new();
        for event in events {
            if event.validate().is_err()
                || event.track_id != track_id
                || event.region_id != region_id
                || event.kind != kind
            {
                return Err("clip_controller_rejected");
            }
            by_sample.insert(event.sample, event.clone());
        }
        let normalized: Vec<ClipControllerEventContractRow> = by_sample.into_values().collect();
        let count = normalized.len();
        let Ok(mut current) = self.clip_controller_events.lock() else {
            return Err("clip_controller_rejected");
        };
        let others = current
            .iter()
            .filter(|event| {
                !(event.track_id == track_id
                    && event.region_id == region_id
                    && event.kind == kind)
            })
            .cloned()
            .collect::<Vec<_>>();
        if others.len() + count > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS {
            return Err("clip_controller_rejected");
        }
        let mut next = others;
        next.extend(normalized);
        next.sort_by_key(clip_controller_sort_key);
        *current = next;
        Ok(count)
    }

    /// Replace one controller lane wholesale. An empty batch clears
    /// the lane. Not recorded in the native undo history (see the
    /// module note above); the mirror revision still advances.
    pub fn set_clip_controller_events(
        &self,
        track_id: u32,
        region_id: u32,
        kind: ClipControllerKindContract,
        events: Vec<ClipControllerEventContractRow>,
    ) -> bool {
        self.set_clip_controller_events_inner(track_id, region_id, kind, &events)
            .is_ok()
    }

    pub fn set_clip_controller_events_diagnostic_json(
        &self,
        track_id: u32,
        region_id: u32,
        kind: ClipControllerKindContract,
        events: &[ClipControllerEventContractRow],
    ) -> String {
        clip_controller_diagnostic_json(
            "set_clip_controller_events",
            track_id,
            region_id,
            kind,
            self.set_clip_controller_events_inner(track_id, region_id, kind, events),
        )
    }
}
