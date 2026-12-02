impl HirariCore {
    /// Canonical physical input assignments mirrored in the project document.
    pub fn audio_input_assignments(&self) -> Vec<crate::project::TrackAudioInputAssignment> {
        self.audio_input_assignments
            .lock()
            .map(|assignments| assignments.clone())
            .unwrap_or_default()
    }

    pub fn audio_input_assignments_json(&self) -> String {
        serde_json::to_string(&self.audio_input_assignments()).unwrap_or_else(|_| "[]".to_owned())
    }

    /// Replace the complete assignment set after validating it against the
    /// current track graph. Invalid snapshots leave both state and revision
    /// untouched.
    pub fn restore_audio_input_assignments_json(&self, snapshot: &str) -> bool {
        let Ok(candidate) =
            serde_json::from_str::<Vec<crate::project::TrackAudioInputAssignment>>(snapshot)
        else {
            return false;
        };
        let _project_transaction = self
            .project_transaction
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.restore_project_audio_input_assignments(candidate)
    }

    /// Set or replace one track's physical input route. `None` device metadata
    /// is valid for offline projects and backends without stable device IDs.
    pub fn set_track_audio_input_assignment(
        &self,
        track_id: u32,
        device_uid: Option<&str>,
        device_name: Option<&str>,
        channels: &[u16],
    ) -> bool {
        let _project_transaction = self
            .project_transaction
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Ok(candidate) = self.audio_input_assignments.lock() else {
            return false;
        };
        let mut next = candidate.clone();
        drop(candidate);
        let assignment = crate::project::TrackAudioInputAssignment {
            track_id,
            device_uid: device_uid.map(str::to_owned),
            device_name: device_name.map(str::to_owned),
            channels: channels.to_vec(),
        };
        if let Some(existing) = next
            .iter_mut()
            .find(|existing| existing.track_id == track_id)
        {
            *existing = assignment;
        } else {
            next.push(assignment);
        }
        self.restore_project_audio_input_assignments(next)
    }

    /// Remove one track's explicit input selection. Returns whether an
    /// assignment was removed; a missing selection is a no-op.
    pub fn clear_track_audio_input_assignment(&self, track_id: u32) -> bool {
        let _project_transaction = self
            .project_transaction
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Ok(candidate) = self.audio_input_assignments.lock() else {
            return false;
        };
        let before = candidate.len();
        let mut next = candidate.clone();
        drop(candidate);
        next.retain(|assignment| assignment.track_id != track_id);
        next.len() != before && self.restore_project_audio_input_assignments(next)
    }

    /// Hydration/rollback entry point. The caller already holds the project
    /// transaction and supplies IDs in the current native track namespace.
    pub(crate) fn restore_project_audio_input_assignments(
        &self,
        candidate: Vec<crate::project::TrackAudioInputAssignment>,
    ) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Ok(layout) = serde_json::from_str::<serde_json::Value>(&engine.project_layout_json())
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
        if crate::project::validate_audio_input_assignments(&candidate, &track_ids).is_err() {
            return false;
        }
        let Ok(mut current) = self.audio_input_assignments.lock() else {
            return false;
        };
        if *current != candidate {
            *current = candidate;
            engine.mark_project_layout_changed();
        }
        true
    }
}
