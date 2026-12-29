use crate::track_versions::{TrackVersion, TrackVersionTrack};

impl HirariCore {
    fn track_version_notes_snapshot(&self, track_id: u32) -> Vec<MidiNoteContract> {
        self.scheduled_midi_notes
            .lock()
            .map(|notes| {
                notes
                    .iter()
                    .filter(|note| note.track_id == track_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn ensure_track_version_baseline(
        state: &mut crate::track_versions::TrackVersionState,
        track_id: u32,
        current: Vec<MidiNoteContract>,
    ) -> &mut TrackVersionTrack {
        state.ensure_baseline(track_id, current)
    }

    /// Lists one track's saved versions as JSON:
    /// `{ok, track_id, active, versions: [{id, name, note_count, active}]}`.
    /// The first call seeds the implicit Version 1 from the current notes.
    /// Captures every track's version table for project persistence.
    pub(crate) fn track_versions_document(
        &self,
    ) -> Vec<crate::track_versions::TrackVersionDocument> {
        let Ok(state) = self.track_versions.lock() else {
            return Vec::new();
        };
        state
            .tracks
            .iter()
            .map(|(track_id, track)| crate::track_versions::TrackVersionDocument {
                track_id: *track_id,
                next_id: track.next_id,
                active: track.active,
                versions: track
                    .versions
                    .iter()
                    .map(|version| crate::track_versions::TrackVersionEntryDocument {
                        id: version.id,
                        name: version.name.clone(),
                        notes: version.notes.clone(),
                    })
                    .collect(),
            })
            .collect()
    }

    /// Replaces the session version store from persisted document tables
    /// (native ids already remapped by the caller).
    pub(crate) fn restore_track_versions_document(
        &self,
        documents: Vec<crate::track_versions::TrackVersionDocument>,
    ) -> bool {
        let mut next = crate::track_versions::TrackVersionState::default();
        for document in documents {
            if !document.validate() || next.tracks.contains_key(&document.track_id) {
                return false;
            }
            let versions = document
                .versions
                .into_iter()
                .map(|version| TrackVersion {
                    id: version.id,
                    name: version.name,
                    notes: version.notes,
                })
                .collect();
            next.tracks.insert(
                document.track_id,
                TrackVersionTrack {
                    next_id: document.next_id,
                    active: document.active,
                    versions,
                },
            );
        }
        let Ok(mut state) = self.track_versions.lock() else {
            return false;
        };
        *state = next;
        true
    }

    pub(crate) fn clear_track_versions(&self) {
        if let Ok(mut state) = self.track_versions.lock() {
            state.tracks.clear();
        }
    }

    pub fn track_versions_json(&self, track_id: u32) -> String {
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
        let current = self.track_version_notes_snapshot(track_id);
        let Ok(mut state) = self.track_versions.lock() else {
            return "{\"ok\":false,\"code\":\"versions_unavailable\",\"retryable\":true}".to_owned();
        };
        let track = Self::ensure_track_version_baseline(&mut state, track_id, current);
        let active = track.active;
        let versions: Vec<serde_json::Value> = track
            .versions
            .iter()
            .map(|version| {
                serde_json::json!({
                    "id": version.id,
                    "name": version.name,
                    "note_count": version.notes.len(),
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

    /// Saves the track's current notes as a new version and makes it the
    /// active version. An empty name defaults to `Version N`.
    pub fn capture_track_version(&self, track_id: u32, name: &str) -> Option<u32> {
        if track_id == 0 || name.len() > 64 || name.contains('\0') {
            return None;
        }
        self.engine_opt()?;
        let current = self.track_version_notes_snapshot(track_id);
        let mut state = self.track_versions.lock().ok()?;
        let track = Self::ensure_track_version_baseline(&mut state, track_id, current.clone());
        let id = track.next_id.max(1);
        track.next_id = id.saturating_add(1);
        let trimmed = name.trim();
        let version_name = if trimmed.is_empty() {
            format!("Version {id}")
        } else {
            trimmed.to_owned()
        };
        track.versions.push(TrackVersion {
            id,
            name: version_name,
            notes: current,
        });
        track.active = Some(id);
        Some(id)
    }

    /// Replaces the track's notes with the stored version in one undo
    /// transaction. Other tracks are untouched; recalling the already
    /// matching content still marks that version active without an edit.
    pub fn recall_track_version(&self, track_id: u32, version_id: u32) -> bool {
        if track_id == 0 || version_id == 0 {
            return false;
        }
        if self.engine_opt().is_none() {
            return false;
        }
        let current = self.track_version_notes_snapshot(track_id);
        let (snapshot, same) = {
            let Ok(mut state) = self.track_versions.lock() else {
                return false;
            };
            let track = Self::ensure_track_version_baseline(&mut state, track_id, current.clone());
            let Some(version) = track.versions.iter().find(|v| v.id == version_id) else {
                return false;
            };
            (version.notes.clone(), version.notes == current)
        };
        if same {
            if let Ok(mut state) = self.track_versions.lock() {
                if let Some(track) = state.tracks.get_mut(&track_id) {
                    track.active = Some(version_id);
                }
            }
            return true;
        }
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            notes.retain(|note| note.track_id != track_id);
            notes.extend(snapshot.iter().cloned());
            true
        });
        if applied {
            if let Ok(mut state) = self.track_versions.lock() {
                if let Some(track) = state.tracks.get_mut(&track_id) {
                    track.active = Some(version_id);
                }
            }
        }
        applied
    }

    /// Deletes one version (the last remaining version is kept). Deleting
    /// the active version switches to the first remaining version and
    /// restores its notes into the track.
    pub fn delete_track_version(&self, track_id: u32, version_id: u32) -> bool {
        if track_id == 0 || version_id == 0 || self.engine_opt().is_none() {
            return false;
        }
        let current = self.track_version_notes_snapshot(track_id);
        let restore_notes = {
            let Ok(mut state) = self.track_versions.lock() else {
                return false;
            };
            let track = Self::ensure_track_version_baseline(&mut state, track_id, current.clone());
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
                track.versions.first().map(|v| v.notes.clone())
            } else {
                None
            }
        };
        if let Some(notes) = restore_notes {
            if notes != current {
                let _ = self.mutate_midi_note_contracts(true, |all| {
                    all.retain(|note| note.track_id != track_id);
                    all.extend(notes.iter().cloned());
                    true
                });
            }
        }
        true
    }

    /// Renames one saved version; blank, over-64-character and NUL names
    /// are refused.
    pub fn rename_track_version(&self, track_id: u32, version_id: u32, name: &str) -> bool {
        if track_id == 0
            || version_id == 0
            || name.len() > 64
            || name.contains('\0')
            || self.engine_opt().is_none()
        {
            return false;
        }
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let current = self.track_version_notes_snapshot(track_id);
        let Ok(mut state) = self.track_versions.lock() else {
            return false;
        };
        let track = Self::ensure_track_version_baseline(&mut state, track_id, current);
        let Some(version) = track.versions.iter_mut().find(|v| v.id == version_id) else {
            return false;
        };
        version.name = trimmed.to_owned();
        true
    }
}
