//! Audio track versions: named snapshots of one audio track's regions
//! (geometry, non-destructive edits, processing history, warp markers and
//! hitpoints), recalled per track without touching other tracks.

use crate::project::ProjectRegion;
use crate::project_contracts::WarpMarkerContract;
use crate::project_contracts::HitpointContract;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct AudioTrackVersion {
    pub id: u32,
    pub name: String,
    pub regions: Vec<ProjectRegion>,
    pub warp_markers: Vec<WarpMarkerContract>,
    pub hitpoints: Vec<HitpointContract>,
}

#[derive(Clone, Debug, Default)]
pub struct AudioTrackVersionTrack {
    pub next_id: u32,
    pub active: Option<u32>,
    pub versions: Vec<AudioTrackVersion>,
}

#[derive(Clone, Debug, Default)]
pub struct AudioTrackVersionState {
    pub tracks: BTreeMap<u32, AudioTrackVersionTrack>,
}

impl AudioTrackVersionTrack {
    pub fn ensure_baseline(
        &mut self,
        current: AudioTrackVersionSnapshot,
    ) -> &mut AudioTrackVersionTrack {
        if self.versions.is_empty() {
            self.next_id = 2;
            self.active = Some(1);
            self.versions.push(AudioTrackVersion {
                id: 1,
                name: "Version 1".to_owned(),
                regions: current.regions,
                warp_markers: current.warp_markers,
                hitpoints: current.hitpoints,
            });
        }
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct AudioTrackVersionSnapshot {
    pub regions: Vec<ProjectRegion>,
    pub warp_markers: Vec<WarpMarkerContract>,
    pub hitpoints: Vec<HitpointContract>,
}

impl AudioTrackVersionSnapshot {
    pub fn same_content(&self, other: &Self) -> bool {
        self.regions == other.regions
            && self.warp_markers == other.warp_markers
            && self.hitpoints == other.hitpoints
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AudioTrackVersionEntryDocument {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub regions: Vec<ProjectRegion>,
    #[serde(default)]
    pub warp_markers: Vec<WarpMarkerContract>,
    #[serde(default)]
    pub hitpoints: Vec<HitpointContract>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AudioTrackVersionDocument {
    pub track_id: u32,
    pub next_id: u32,
    #[serde(default)]
    pub active: Option<u32>,
    #[serde(default)]
    pub versions: Vec<AudioTrackVersionEntryDocument>,
}

impl AudioTrackVersionDocument {
    pub fn validate(&self) -> bool {
        if self.track_id == 0
            || self.versions.is_empty()
            || self.versions.len() > 64
            || self.next_id == 0
        {
            return false;
        }
        if self
            .active
            .is_some_and(|active| !self.versions.iter().any(|version| version.id == active))
        {
            return false;
        }
        let mut version_ids = std::collections::HashSet::new();
        for version in &self.versions {
            if version.id == 0
                || !version_ids.insert(version.id)
                || version.name.trim().is_empty()
                || version.name.chars().count() > 64
                || version.name.contains('\0')
            {
                return false;
            }
            let mut region_ids = std::collections::HashSet::new();
            for region in &version.regions {
                if region.id == 0
                    || !region_ids.insert(region.id)
                    || region.path.is_empty()
                    || region.path.contains('\0')
                    || region.track_id != self.track_id
                    || !region.warp_ratio.is_finite()
                    || !region.clip_gain.is_finite()
                    || !region.pitch_semitones.is_finite()
                {
                    return false;
                }
            }
            if version
                .warp_markers
                .iter()
                .any(|marker| !region_ids.contains(&marker.region_id))
            {
                return false;
            }
            if version
                .hitpoints
                .iter()
                .any(|hitpoint| !region_ids.contains(&hitpoint.region_id))
            {
                return false;
            }
        }
        true
    }
}
