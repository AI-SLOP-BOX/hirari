//! MIDI track versions: named snapshots of one track's scheduled notes,
//! created/recalled/deleted/renamed per track without touching other tracks.

use crate::project_contracts::MidiNoteContract;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One saved version of a track's note list.
#[derive(Clone, Debug)]
pub struct TrackVersion {
    pub id: u32,
    pub name: String,
    pub notes: Vec<MidiNoteContract>,
}

/// Versions belonging to one track plus its active version id.
#[derive(Clone, Debug, Default)]
pub struct TrackVersionTrack {
    pub next_id: u32,
    pub active: Option<u32>,
    pub versions: Vec<TrackVersion>,
}

/// Session store of every track's versions, keyed by native track id.
#[derive(Clone, Debug, Default)]
pub struct TrackVersionState {
    pub tracks: BTreeMap<u32, TrackVersionTrack>,
}

impl TrackVersionState {
    /// Creates the implicit Version 1 baseline from the track's current
    /// notes when the track has no versions yet.
    pub fn ensure_baseline(
        &mut self,
        track_id: u32,
        current_notes: Vec<MidiNoteContract>,
    ) -> &mut TrackVersionTrack {
        self.tracks.entry(track_id).or_insert_with(|| TrackVersionTrack {
            next_id: 2,
            active: Some(1),
            versions: vec![TrackVersion {
                id: 1,
                name: "Version 1".to_owned(),
                notes: current_notes,
            }],
        })
    }
}

/// Persisted version entry (project document contract).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TrackVersionEntryDocument {
    pub id: u32,
    pub name: String,
    pub notes: Vec<MidiNoteContract>,
}

/// Persisted version table for one track (project document contract).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TrackVersionDocument {
    pub track_id: u32,
    pub next_id: u32,
    #[serde(default)]
    pub active: Option<u32>,
    #[serde(default)]
    pub versions: Vec<TrackVersionEntryDocument>,
}

impl TrackVersionDocument {
    /// Admission check for persisted version tables: non-zero ids, unique
    /// version ids, non-empty <=64-character names and an active version
    /// that exists when set.
    pub fn validate(&self) -> bool {
        self.track_id != 0
            && self.next_id > 0
            && self.versions.len() <= 128
            && self.versions.iter().all(|version| {
                version.id != 0
                    && version.id < self.next_id
                    && !version.name.trim().is_empty()
                    && version.name.len() <= 64
                    && !version.name.contains('\0')
            })
            && self.versions.iter().enumerate().all(|(index, version)| {
                self.versions[..index]
                    .iter()
                    .all(|previous| previous.id != version.id)
            })
            && self
                .active
                .map_or(true, |active| self.versions.iter().any(|v| v.id == active))
    }
}
