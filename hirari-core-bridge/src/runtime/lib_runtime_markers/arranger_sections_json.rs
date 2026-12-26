include!("step_sequencer_patterns_json.rs");
include!("upsert_repeat_section.rs");
include!("set_track_stack_collapsed.rs");


impl HirariCore {
    pub fn arranger_sections_json(&self) -> String {
        self.arranger_sections
            .lock()
            .ok()
            .and_then(|sections| serde_json::to_string(&*sections).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn restore_arranger_sections_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<crate::project_contracts::ArrangerSectionContract>>(snapshot)
        else {
            return false;
        };
        if candidate.len() > 256 {
            return false;
        }
        let mut ids = std::collections::HashSet::with_capacity(candidate.len());
        for section in &candidate {
            if section.validate().is_err() || !ids.insert(section.id) {
                return false;
            }
        }
        // Segments tile the timeline: two segments may not overlap.
        let mut sorted = candidate.clone();
        sorted.sort_by_key(|section| (section.start_sample, section.end_sample));
        for pair in sorted.windows(2) {
            if pair[1].start_sample < pair[0].end_sample {
                return false;
            }
        }
        // Canonical order is timeline order, matching
        // `upsert_arranger_section`; store the sorted table (the overlap
        // check above already produced it) instead of the file's order.
        candidate.sort_by_key(|section| (section.start_sample, section.end_sample));
        let Ok(mut current) = self.arranger_sections.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    /// Inserts or updates one arranger section. The section replaces any
    /// previous definition with the same id; it refuses when the new range
    /// would overlap a different section (segments tile the timeline, so
    /// the caller nudges instead of stacking).
    pub fn upsert_arranger_section(
        &self,
        id: u32,
        name: &str,
        start_sample: u64,
        end_sample: u64,
    ) -> bool {
        if id == 0 || end_sample <= start_sample {
            return false;
        }
        let section = crate::project_contracts::ArrangerSectionContract {
            id,
            name: name.to_owned(),
            start_sample,
            end_sample,
        };
        if section.validate().is_err() {
            return false;
        }
        let Ok(mut current) = self.arranger_sections.lock() else {
            return false;
        };
        // The upsert is atomic: either the new definition is fully
        // installed or the stored set is untouched. Overlap is checked
        // against every other id; the same id replaces in place.
        if current.iter().any(|existing| {
            existing.id != id
                && existing.start_sample < end_sample
                && start_sample < existing.end_sample
        }) || (current.len() == 256 && !current.iter().any(|existing| existing.id == id))
        {
            return false;
        }
        current.retain(|existing| existing.id != id);
        current.push(section);
        current.sort_by_key(|section| (section.start_sample, section.end_sample));
        true
    }

    pub fn delete_arranger_section(&self, id: u32) -> bool {
        let Ok(mut current) = self.arranger_sections.lock() else {
            return false;
        };
        let before = current.len();
        current.retain(|section| section.id != id);
        if current.len() == before {
            return false;
        }
        true
    }
}

impl HirariCore {
    pub fn grooves_json(&self) -> String {
        self.groove_templates
            .lock()
            .ok()
            .and_then(|value| serde_json::to_string(&*value).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

    pub fn groove_template(&self, id: u32) -> Option<crate::project_contracts::GrooveMapContract> {
        self.groove_templates
            .lock()
            .ok()?
            .iter()
            .find(|groove| groove.id == id)
            .cloned()
    }

    pub fn restore_grooves_json(&self, snapshot: &str) -> bool {
        let Ok(mut candidate) =
            serde_json::from_str::<Vec<crate::project_contracts::GrooveMapContract>>(snapshot)
        else {
            return false;
        };
        if candidate.len() > 4096 {
            return false;
        }
        let mut ids = HashSet::with_capacity(candidate.len());
        let mut total_points = 0usize;
        for groove in &candidate {
            if groove.validate().is_err() || !ids.insert(groove.id) {
                return false;
            }
            total_points += groove.points.len();
            if total_points > 1_000_000 {
                return false;
            }
        }
        candidate.sort_by_key(|groove| groove.id);
        let Ok(mut current) = self.groove_templates.lock() else {
            return false;
        };
        *current = candidate;
        true
    }

    pub fn upsert_groove(&self, groove: crate::project_contracts::GrooveMapContract) -> bool {
        if groove.validate().is_err() {
            return false;
        }
        let id = groove.id;
        let Ok(mut current) = self.groove_templates.lock() else {
            return false;
        };
        // Mirror the aggregate cap `restore_grooves_json` (and document
        // admission) applies: one template may validate with up to 1M
        // points, but the whole table must stay within 1M points or a
        // saved document would fail to reload. A same-id replace frees
        // the old template's points before counting the new one.
        let others_points = current
            .iter()
            .filter(|item| item.id != id)
            .map(|item| item.points.len())
            .sum::<usize>();
        if others_points.saturating_add(groove.points.len()) > 1_000_000 {
            return false;
        }
        if let Some(existing) = current.iter_mut().find(|item| item.id == id) {
            *existing = groove;
        } else if current.len() >= 4096 {
            return false;
        } else {
            current.push(groove);
            current.sort_by_key(|item| item.id);
        }
        true
    }

    pub fn upsert_groove_json(&self, snapshot: &str) -> bool {
        let Ok(groove) =
            serde_json::from_str::<crate::project_contracts::GrooveMapContract>(snapshot)
        else {
            return false;
        };
        self.upsert_groove(groove)
    }

    pub fn upsert_groove_diagnostic_json(
        &self,
        groove: &crate::project_contracts::GrooveMapContract,
    ) -> String {
        if !self.upsert_groove(groove.clone()) {
            return serde_json::json!({
                "ok": false,
                "code": "groove_rejected",
                "retryable": false,
                "groove_id": groove.id,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "upsert_groove",
            "groove_id": groove.id,
            "name": groove.name,
            "point_count": groove.points.len(),
            "length_ticks": groove.length_ticks,
        })
        .to_string()
    }

    pub fn delete_groove(&self, id: u32) -> bool {
        let Ok(mut current) = self.groove_templates.lock() else {
            return false;
        };
        let before = current.len();
        current.retain(|groove| groove.id != id);
        current.len() != before
    }

    pub fn delete_groove_diagnostic_json(&self, id: u32) -> String {
        if !self.delete_groove(id) {
            return serde_json::json!({
                "ok": false,
                "code": "groove_not_found",
                "retryable": false,
                "groove_id": id,
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "delete_groove",
            "groove_id": id,
        })
        .to_string()
    }
}
