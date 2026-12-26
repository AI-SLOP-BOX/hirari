

impl HirariCore {


    pub fn quantize_region_sync_group_with_hitpoints_diagnostic_json(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_index: u8,
        swing: f32,
    ) -> String {
        if tid == 0
            || rid == 0
            || !strength.is_finite()
            || !(0.0..=1.0).contains(&strength)
            || !swing.is_finite()
            || !(-1.0..=1.0).contains(&swing)
            || grid_index > 12
        {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_hitpoint_quantize",
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string();
        }
        if self.hitpoint_timeline_offsets(tid, rid).is_none() {
            return serde_json::json!({
                "ok": false,
                "code": "hitpoints_required",
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string();
        }
        if !self.quantize_region_sync_group_with_hitpoints(tid, rid, strength, grid_index, swing) {
            return serde_json::json!({
                "ok": false,
                "code": "hitpoint_quantize_rejected",
                "retryable": false,
                "track_id": tid,
                "region_id": rid,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "quantize_region_sync_group_hitpoints",
            "track_id": tid,
            "region_id": rid,
            "grid_index": grid_index,
        })
        .to_string()
    }

    pub fn region_quantize_status(&self, tid: u32, rid: u32) -> u8 {
        self.engine_opt()
            .map_or(0, |engine| engine.region_quantize_status(tid, rid))
    }

    pub fn finalize_region_quantize(&self, tid: u32, rid: u32) -> bool {
        tid != 0
            && rid != 0
            && self
                .engine_opt()
                .is_some_and(|engine| engine.finalize_region_quantize(tid, rid))
    }

    /// Analyze one or more selected takes against a reference take and queue
    /// non-destructive source-to-timeline warps. All regions must have the same
    /// unwarped sample span; final application is a separate UI-thread step.
    pub fn align_regions_to_reference(
        &self,
        reference_track: u32,
        reference_region: u32,
        targets: &[(u32, u32)],
    ) -> bool {
        if reference_track == 0 || reference_region == 0 || targets.is_empty() || targets.len() > 32
        {
            return false;
        }
        let mut target_tids = Vec::with_capacity(targets.len());
        let mut target_rids = Vec::with_capacity(targets.len());
        for &(track, region) in targets {
            if track == 0 || region == 0 || (track == reference_track && region == reference_region)
            {
                return false;
            }
            target_tids.push(track);
            target_rids.push(region);
        }
        let mut sorted = targets.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        if sorted.len() != targets.len() {
            return false;
        }
        self.engine_opt().is_some_and(|engine| {
            engine.align_regions_to_reference(
                reference_track,
                reference_region,
                &target_tids,
                &target_rids,
            )
        })
    }

    pub fn region_alignment_status(&self, reference_track: u32, reference_region: u32) -> u8 {
        if reference_track == 0 || reference_region == 0 {
            return 0;
        }
        self.engine_opt().map_or(0, |engine| {
            engine.region_alignment_status(reference_track, reference_region)
        })
    }

    pub fn finalize_region_alignment(&self, reference_track: u32, reference_region: u32) -> bool {
        reference_track != 0
            && reference_region != 0
            && self.engine_opt().is_some_and(|engine| {
                engine.finalize_region_alignment(reference_track, reference_region)
            })
    }

}
