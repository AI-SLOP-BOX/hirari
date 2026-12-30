//! Audio track versions: named snapshots of one audio track's regions
//! (geometry, non-destructive edits, processing history, warp markers and
//! hitpoints), recalled per track without touching other tracks.

use crate::project::ProjectRegion;
use crate::project_contracts::WarpMarkerContract;
use crate::project_contracts::HitpointContract;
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
