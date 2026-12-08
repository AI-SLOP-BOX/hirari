// Per-region transient hitpoints: a control-plane mirror of
// [`crate::project_contracts::HitpointContract`] rows, keyed by region
// and ordered by (region_id, source_sample). Detection analyses the
// region's decoded source at its native file rate; the results replace
// the region's row set wholesale. Like groove templates and markers,
// the mirror is deliberately not engine-undoable: hitpoint edits are
// not recorded in the native undo history, they only dirty the
// project revision through the mirror's `RevisionedMutex`.
// (Plain comments, not `//!`: this file is included mid-module.)

pub(crate) const MAX_HITPOINTS_PER_REGION_RUNTIME: usize =
    crate::project::MAX_PROJECT_HITPOINTS_PER_REGION;

struct HitpointRegionWindow {
    start: u64,
    len: u64,
    source_offset: u64,
    /// Effective source span: `source_length` when positive, else the
    /// timeline length (the warp-marker validation precedent).
    source_length: u64,
    source_sample_rate: f64,
    locked: bool,
    loop_count: u32,
    reverse: bool,
    warp_ratio: f64,
    has_warp_markers: bool,
}

impl HitpointRegionWindow {
    fn is_interior(&self, sample: u64) -> bool {
        let Some(end) = self.source_offset.checked_add(self.source_length) else {
            return false;
        };
        sample > self.source_offset && sample < end
    }

    fn unsupported(&self) -> bool {
        self.loop_count != 1
            || self.reverse
            || (self.warp_ratio - 1.0).abs() > 1.0e-9
    }
}

fn hitpoint_diagnostic_json(
    operation: &str,
    track_id: u32,
    region_id: u32,
    result: Result<usize, &'static str>,
) -> String {
    match result {
        Ok(hitpoint_count) => serde_json::json!({
            "ok": true,
            "operation": operation,
            "track_id": track_id,
            "region_id": region_id,
            "hitpoint_count": hitpoint_count,
        })
        .to_string(),
        Err(code) => serde_json::json!({
            "ok": false,
            "code": code,
            "retryable": false,
            "track_id": track_id,
            "region_id": region_id,
        })
        .to_string(),
    }
}

impl HirariCore {
    fn hitpoint_region_window(&self, tid: u32, rid: u32) -> Option<HitpointRegionWindow> {
        if tid == 0 || rid == 0 {
            return None;
        }
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let region = layout
            .as_array()?
            .iter()
            .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(tid as u64))?
            .get("regions")?
            .as_array()?
            .iter()
            .find(|region| region.get("id").and_then(serde_json::Value::as_u64) == Some(rid as u64))?
            .clone();
        let len = region
            .get("len")
            .or_else(|| region.get("length"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let source_length = region
            .get("source_length")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        Some(HitpointRegionWindow {
            start: region.get("start").and_then(serde_json::Value::as_u64).unwrap_or(0),
            len,
            source_offset: region
                .get("source_offset")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
            source_length: if source_length > 0 { source_length } else { len },
            source_sample_rate: region
                .get("source_sample_rate")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0),
            locked: region
                .get("locked")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            loop_count: region
                .get("loop_count")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(1)
                .min(u64::from(u32::MAX)) as u32,
            reverse: region
                .get("reverse")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            warp_ratio: region
                .get("warp_ratio")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0),
            has_warp_markers: region
                .get("warp_markers")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|markers| !markers.is_empty()),
        })
    }

    pub fn region_hitpoints(
        &self,
        tid: u32,
        rid: u32,
    ) -> Vec<crate::project_contracts::HitpointContract> {
        if tid == 0 || rid == 0 {
            return Vec::new();
        }
        self.hitpoints
            .lock()
            .map(|current| {
                current
                    .iter()
                    .filter(|hitpoint| hitpoint.region_id == rid)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Region-relative timeline offsets for the stored hitpoints, for
    /// the hitpoint quantize feed. `None` when the region refuses
    /// (missing, looped/reversed/warped, existing warp markers — the
    /// quantize would clobber manual warps — or no interior points).
    pub(crate) fn hitpoint_timeline_offsets(&self, tid: u32, rid: u32) -> Option<Vec<u64>> {
        let window = self.hitpoint_region_window(tid, rid)?;
        if window.unsupported() || window.has_warp_markers {
            return None;
        }
        let timeline_rate = self.get_sample_rate();
        if !(timeline_rate > 0.0) || !(window.source_sample_rate > 0.0) {
            return None;
        }
        let spf = window.source_sample_rate / timeline_rate;
        if !spf.is_finite() || spf <= 0.0 {
            return None;
        }
        let mut offsets: Vec<u64> = self
            .region_hitpoints(tid, rid)
            .iter()
            .map(|hitpoint| {
                (hitpoint.source_sample.saturating_sub(window.source_offset) as f64 / spf)
                    .round() as u64
            })
            .filter(|&offset| offset > 0 && offset < window.len)
            .collect();
        offsets.dedup();
        if offsets.is_empty() {
            None
        } else {
            Some(offsets)
        }
    }

    pub fn hitpoints_json(&self) -> String {
        self.hitpoints
            .lock()
            .ok()
            .and_then(|value| serde_json::to_string(&*value).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn restore_hitpoints_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<crate::project_contracts::HitpointContract>>(snapshot)
        else {
            return false;
        };
        if candidate.len() > crate::project::MAX_PROJECT_HITPOINTS {
            return false;
        }
        candidate.sort_by_key(|hitpoint| (hitpoint.region_id, hitpoint.source_sample));
        let mut per_region = 0usize;
        let mut previous: Option<(u32, u64)> = None;
        for hitpoint in &candidate {
            if hitpoint.region_id == 0 || !hitpoint.strength.is_finite() {
                return false;
            }
            let key = (hitpoint.region_id, hitpoint.source_sample);
            if previous.is_some_and(|prev| key <= prev) {
                return false;
            }
            per_region = if previous.is_some_and(|prev| prev.0 == hitpoint.region_id) {
                per_region + 1
            } else {
                1
            };
            if per_region > MAX_HITPOINTS_PER_REGION_RUNTIME {
                return false;
            }
            previous = Some(key);
        }
        let Ok(mut current) = self.hitpoints.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    pub(crate) fn purge_region_hitpoints(&self, rid: u32) -> bool {
        let Ok(mut current) = self.hitpoints.lock() else {
            return false;
        };
        current.retain(|hitpoint| hitpoint.region_id != rid);
        true
    }

    /// Clone `source_rid`'s rows onto `target_rid` (region duplication).
    /// Count-safe: refuses rather than exceeding the project cap.
    pub(crate) fn clone_region_hitpoints(&self, source_rid: u32, target_rid: u32) -> bool {
        if source_rid == 0 || target_rid == 0 || source_rid == target_rid {
            return false;
        }
        let Ok(mut current) = self.hitpoints.lock() else {
            return false;
        };
        let cloned: Vec<crate::project_contracts::HitpointContract> = current
            .iter()
            .filter(|hitpoint| hitpoint.region_id == source_rid)
            .cloned()
            .map(|mut hitpoint| {
                hitpoint.region_id = target_rid;
                hitpoint
            })
            .collect();
        if cloned.is_empty() {
            return true;
        }
        if current.len() + cloned.len() > crate::project::MAX_PROJECT_HITPOINTS {
            return false;
        }
        current.extend(cloned);
        current.sort_by_key(|hitpoint| (hitpoint.region_id, hitpoint.source_sample));
        true
    }

    fn set_region_hitpoints_inner(
        &self,
        tid: u32,
        rid: u32,
        hitpoints: &[crate::project_contracts::HitpointContract],
    ) -> Result<usize, &'static str> {
        if tid == 0 || rid == 0 {
            return Err("hitpoint_rejected");
        }
        let Some(window) = self.hitpoint_region_window(tid, rid) else {
            return Err("hitpoints_not_found");
        };
        if window.locked {
            return Err("hitpoint_rejected");
        }
        let mut normalized: Vec<crate::project_contracts::HitpointContract> = Vec::new();
        for hitpoint in hitpoints {
            if hitpoint.region_id != 0 && hitpoint.region_id != rid {
                return Err("hitpoint_rejected");
            }
            if !hitpoint.strength.is_finite() {
                return Err("hitpoint_rejected");
            }
            normalized.push(crate::project_contracts::HitpointContract {
                region_id: rid,
                ..hitpoint.clone()
            });
        }
        normalized.sort_by_key(|hitpoint| hitpoint.source_sample);
        normalized.dedup_by_key(|hitpoint| hitpoint.source_sample);
        normalized.truncate(MAX_HITPOINTS_PER_REGION_RUNTIME);
        if normalized
            .iter()
            .any(|hitpoint| !window.is_interior(hitpoint.source_sample))
        {
            return Err("hitpoint_rejected");
        }
        let count = normalized.len();
        let Ok(mut current) = self.hitpoints.lock() else {
            return Err("hitpoint_rejected");
        };
        let others = current
            .iter()
            .filter(|hitpoint| hitpoint.region_id != rid)
            .cloned()
            .collect::<Vec<_>>();
        if others.len() + count > crate::project::MAX_PROJECT_HITPOINTS {
            return Err("hitpoint_rejected");
        }
        let mut next = others;
        next.extend(normalized);
        next.sort_by_key(|hitpoint| (hitpoint.region_id, hitpoint.source_sample));
        *current = next;
        Ok(count)
    }

    pub fn set_region_hitpoints(
        &self,
        tid: u32,
        rid: u32,
        hitpoints: Vec<crate::project_contracts::HitpointContract>,
    ) -> bool {
        self.set_region_hitpoints_inner(tid, rid, &hitpoints).is_ok()
    }

    pub fn set_region_hitpoints_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        hitpoints: &[crate::project_contracts::HitpointContract],
    ) -> String {
        hitpoint_diagnostic_json(
            "set_region_hitpoints",
            tid,
            rid,
            self.set_region_hitpoints_inner(tid, rid, hitpoints),
        )
    }

    fn add_region_hitpoint_inner(
        &self,
        tid: u32,
        rid: u32,
        hitpoint: &crate::project_contracts::HitpointContract,
    ) -> Result<usize, &'static str> {
        if tid == 0 || rid == 0 || (hitpoint.region_id != 0 && hitpoint.region_id != rid) {
            return Err("hitpoint_rejected");
        }
        if !hitpoint.strength.is_finite() {
            return Err("hitpoint_rejected");
        }
        let Some(window) = self.hitpoint_region_window(tid, rid) else {
            return Err("hitpoints_not_found");
        };
        if window.locked || !window.is_interior(hitpoint.source_sample) {
            return Err("hitpoint_rejected");
        }
        let Ok(mut current) = self.hitpoints.lock() else {
            return Err("hitpoint_rejected");
        };
        let region_count = current
            .iter()
            .filter(|item| item.region_id == rid)
            .count();
        if current
            .iter()
            .any(|item| item.region_id == rid && item.source_sample == hitpoint.source_sample)
        {
            // Adding an existing sample is an idempotent no-op.
            return Ok(region_count);
        }
        if region_count >= MAX_HITPOINTS_PER_REGION_RUNTIME
            || current.len() >= crate::project::MAX_PROJECT_HITPOINTS
        {
            return Err("hitpoint_rejected");
        }
        current.push(crate::project_contracts::HitpointContract {
            region_id: rid,
            ..hitpoint.clone()
        });
        current.sort_by_key(|item| (item.region_id, item.source_sample));
        Ok(region_count + 1)
    }

    pub fn add_region_hitpoint(
        &self,
        tid: u32,
        rid: u32,
        hitpoint: crate::project_contracts::HitpointContract,
    ) -> bool {
        self.add_region_hitpoint_inner(tid, rid, &hitpoint).is_ok()
    }

    pub fn add_region_hitpoint_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        hitpoint: &crate::project_contracts::HitpointContract,
    ) -> String {
        hitpoint_diagnostic_json(
            "add_region_hitpoint",
            tid,
            rid,
            self.add_region_hitpoint_inner(tid, rid, hitpoint),
        )
    }

    fn remove_region_hitpoint_inner(
        &self,
        tid: u32,
        rid: u32,
        source_sample: u64,
    ) -> Result<usize, &'static str> {
        if tid == 0 || rid == 0 {
            return Err("hitpoint_rejected");
        }
        let Some(window) = self.hitpoint_region_window(tid, rid) else {
            return Err("hitpoints_not_found");
        };
        if window.locked {
            return Err("hitpoint_rejected");
        }
        let Ok(mut current) = self.hitpoints.lock() else {
            return Err("hitpoint_rejected");
        };
        let Some(index) = current.iter().position(|item| {
            item.region_id == rid && item.source_sample == source_sample
        }) else {
            return Err("hitpoints_not_found");
        };
        current.remove(index);
        Ok(current
            .iter()
            .filter(|item| item.region_id == rid)
            .count())
    }

    pub fn remove_region_hitpoint(&self, tid: u32, rid: u32, source_sample: u64) -> bool {
        self.remove_region_hitpoint_inner(tid, rid, source_sample)
            .is_ok()
    }

    pub fn remove_region_hitpoint_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        source_sample: u64,
    ) -> String {
        hitpoint_diagnostic_json(
            "remove_region_hitpoint",
            tid,
            rid,
            self.remove_region_hitpoint_inner(tid, rid, source_sample),
        )
    }

    fn move_region_hitpoint_inner(
        &self,
        tid: u32,
        rid: u32,
        old_source_sample: u64,
        new_source_sample: u64,
    ) -> Result<usize, &'static str> {
        if tid == 0 || rid == 0 {
            return Err("hitpoint_rejected");
        }
        let Some(window) = self.hitpoint_region_window(tid, rid) else {
            return Err("hitpoints_not_found");
        };
        if window.locked || !window.is_interior(new_source_sample) {
            return Err("hitpoint_rejected");
        }
        let Ok(mut current) = self.hitpoints.lock() else {
            return Err("hitpoint_rejected");
        };
        let Some(index) = current.iter().position(|item| {
            item.region_id == rid && item.source_sample == old_source_sample
        }) else {
            return Err("hitpoints_not_found");
        };
        let region_count = current
            .iter()
            .filter(|item| item.region_id == rid)
            .count();
        if new_source_sample == old_source_sample {
            return Ok(region_count);
        }
        if current
            .iter()
            .any(|item| item.region_id == rid && item.source_sample == new_source_sample)
        {
            return Err("hitpoint_rejected");
        }
        current[index].source_sample = new_source_sample;
        current.sort_by_key(|item| (item.region_id, item.source_sample));
        Ok(region_count)
    }

    pub fn move_region_hitpoint(
        &self,
        tid: u32,
        rid: u32,
        old_source_sample: u64,
        new_source_sample: u64,
    ) -> bool {
        self.move_region_hitpoint_inner(tid, rid, old_source_sample, new_source_sample)
            .is_ok()
    }

    pub fn move_region_hitpoint_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        old_source_sample: u64,
        new_source_sample: u64,
    ) -> String {
        hitpoint_diagnostic_json(
            "move_region_hitpoint",
            tid,
            rid,
            self.move_region_hitpoint_inner(tid, rid, old_source_sample, new_source_sample),
        )
    }

    fn clear_region_hitpoints_inner(
        &self,
        tid: u32,
        rid: u32,
    ) -> Result<usize, &'static str> {
        if tid == 0 || rid == 0 {
            return Err("hitpoint_rejected");
        }
        let Some(window) = self.hitpoint_region_window(tid, rid) else {
            return Err("hitpoints_not_found");
        };
        if window.locked {
            return Err("hitpoint_rejected");
        }
        let Ok(mut current) = self.hitpoints.lock() else {
            return Err("hitpoint_rejected");
        };
        current.retain(|hitpoint| hitpoint.region_id != rid);
        Ok(0)
    }

    pub fn clear_region_hitpoints(&self, tid: u32, rid: u32) -> bool {
        self.clear_region_hitpoints_inner(tid, rid).is_ok()
    }

    pub fn clear_region_hitpoints_diagnostic_json(&self, tid: u32, rid: u32) -> String {
        hitpoint_diagnostic_json(
            "clear_region_hitpoints",
            tid,
            rid,
            self.clear_region_hitpoints_inner(tid, rid),
        )
    }

    fn detect_region_hitpoints_inner(
        &self,
        tid: u32,
        rid: u32,
        threshold: f32,
        min_distance_samples: usize,
    ) -> Result<usize, &'static str> {
        if tid == 0 || rid == 0 || !threshold.is_finite() {
            return Err("hitpoint_rejected");
        }
        let Some(window) = self.hitpoint_region_window(tid, rid) else {
            return Err("hitpoints_not_found");
        };
        if window.locked || window.unsupported() {
            return Err("hitpoint_rejected");
        }
        let Some(engine) = self.engine_opt() else {
            return Err("hitpoint_rejected");
        };
        let host = crate::audio_engine_delegate_ext::host(engine);
        let Some((source, file_rate)) =
            crate::region_audio::region_source_mono_samples(host, tid, rid)
        else {
            return Err("hitpoint_rejected");
        };
        let start = usize::try_from(window.source_offset).unwrap_or(usize::MAX);
        if start >= source.len() {
            return Err("hitpoint_rejected");
        }
        let span = usize::try_from(window.source_length).unwrap_or(usize::MAX);
        let end = source.len().min(start.saturating_add(span));
        if end <= start {
            return Err("hitpoint_rejected");
        }
        let rate = if file_rate.is_finite() && file_rate > 0.0 {
            file_rate
        } else {
            self.get_sample_rate()
        };
        let mut orchestrator = crate::transient::TransientOrchestrator::new(rate);
        let detected = orchestrator.analyze_transients(&source[start..end], threshold);
        let mut hitpoints: Vec<crate::project_contracts::HitpointContract> = Vec::new();
        let mut last_kept: Option<usize> = None;
        for transient in detected {
            // The detector's lockout window anchors at the window start;
            // a hit on the very first window sample carries no onset
            // context and would also fall outside the strict interior.
            if transient.sample_index == 0 {
                continue;
            }
            if !transient.strength.is_finite() {
                continue;
            }
            let index = transient.sample_index as usize;
            if min_distance_samples > 0
                && last_kept.is_some_and(|last| index < last + min_distance_samples)
            {
                continue;
            }
            last_kept = Some(index);
            hitpoints.push(crate::project_contracts::HitpointContract {
                region_id: rid,
                source_sample: window.source_offset + transient.sample_index,
                strength: transient.strength.clamp(0.0, 1_000.0),
                manual: false,
            });
            if hitpoints.len() >= MAX_HITPOINTS_PER_REGION_RUNTIME {
                break;
            }
        }
        let count = hitpoints.len();
        let Ok(mut current) = self.hitpoints.lock() else {
            return Err("hitpoint_rejected");
        };
        let others = current
            .iter()
            .filter(|hitpoint| hitpoint.region_id != rid)
            .count();
        if others + count > crate::project::MAX_PROJECT_HITPOINTS {
            return Err("hitpoint_rejected");
        }
        current.retain(|hitpoint| hitpoint.region_id != rid);
        current.extend(hitpoints);
        current.sort_by_key(|hitpoint| (hitpoint.region_id, hitpoint.source_sample));
        Ok(count)
    }

    /// Detects transient hitpoints in a region's decoded source at the
    /// file's native rate and replaces the region's hitpoint set in the
    /// mirror. Returns the detected count, or `None` when the region
    /// refuses (looped, reversed, warped, locked, missing, or
    /// undecodable). The mirror update is not engine-undoable, matching
    /// the marker/groove precedent.
    pub fn detect_region_hitpoints(
        &self,
        tid: u32,
        rid: u32,
        threshold: f32,
        min_distance_samples: usize,
    ) -> Option<usize> {
        self.detect_region_hitpoints_inner(tid, rid, threshold, min_distance_samples)
            .ok()
    }

    pub fn detect_region_hitpoints_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        threshold: f32,
        min_distance_samples: usize,
    ) -> String {
        hitpoint_diagnostic_json(
            "detect_region_hitpoints",
            tid,
            rid,
            self.detect_region_hitpoints_inner(tid, rid, threshold, min_distance_samples),
        )
    }
}
