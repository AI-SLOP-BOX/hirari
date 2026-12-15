//! Host-side ARA2 protocol contract.
//!
//! This is deliberately SDK-neutral: it gives the Core a deterministic
//! document/analysis/note-segment lifecycle that an ARA2 SDK adapter can bind
//! to later, without pretending that the proprietary SDK is present.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Ara2NoteSegment {
    pub id: String,
    pub start_sample: u64,
    pub end_sample: u64,
    pub pitch: f32,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub formant: f32,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub enum Ara2AnalysisState {
    Requested,
    Running,
    Ready,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Ara2AnalysisRequest {
    pub id: String,
    pub kind: String,
    pub start_sample: u64,
    pub end_sample: u64,
}

/// Maximum persisted ARA archive size (mirrors the mailbox bound).
pub const MAX_ARA_ARCHIVE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Ara2DocumentSnapshot {
    pub plugin_id: String,
    pub region_id: String,
    pub sample_rate: f64,
    pub channels: u32,
    pub sample_count: u64,
    pub analyses: BTreeMap<String, Ara2AnalysisState>,
    pub note_segments: Vec<Ara2NoteSegment>,
    /// Plug-in document-archive ID from the last store (empty when
    /// no archive was stored yet).
    #[serde(default)]
    pub archive_id: String,
    /// Opaque plug-in archive bytes restoring session state across
    /// worker restarts (empty when none stored yet).
    #[serde(default)]
    pub archive_bytes: Vec<u8>,
}

impl Ara2DocumentSnapshot {
    /// Admission rules for a persisted snapshot: the same bounds the
    /// live endpoint enforces, plus sorted non-overlapping segments.
    pub fn validate(&self) -> Result<(), String> {
        if self.plugin_id.trim().is_empty() || self.region_id.trim().is_empty() {
            return Err("plugin_id and region_id are required".into());
        }
        if !crate::dsp_limits::is_supported_sample_rate(self.sample_rate) {
            return Err("sample_rate must be within the supported range".into());
        }
        if self.channels == 0 || self.channels > 32 {
            return Err("channels must be between 1 and 32".into());
        }
        if self.analyses.keys().any(|id| id.trim().is_empty()) {
            return Err("analysis id must not be empty".into());
        }
        for segment in &self.note_segments {
            if segment.id.trim().is_empty()
                || segment.start_sample >= segment.end_sample
                || segment.end_sample > self.sample_count
                || !segment.pitch.is_finite()
                || !segment.gain_db.is_finite()
                || !segment.formant.is_finite()
            {
                return Err("invalid ARA2 note segment".into());
            }
        }
        if self
            .note_segments
            .windows(2)
            .any(|pair| pair[1].start_sample < pair[0].end_sample)
        {
            return Err("ARA2 note segments overlap or are unsorted".into());
        }
        if self.archive_bytes.len() > MAX_ARA_ARCHIVE_BYTES {
            return Err("ARA2 archive exceeds the persistence bound".into());
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct Ara2ProtocolEndpoint {
    document: Option<Ara2DocumentSnapshot>,
}

impl Ara2ProtocolEndpoint {
    pub fn bind_document(
        &mut self,
        plugin_id: &str,
        region_id: &str,
        sample_rate: f64,
        channels: u32,
        sample_count: u64,
    ) -> Result<(), String> {
        if plugin_id.trim().is_empty() || region_id.trim().is_empty() {
            return Err("plugin_id and region_id are required".into());
        }
        if !crate::dsp_limits::is_supported_sample_rate(sample_rate) {
            return Err("sample_rate must be within the supported range".into());
        }
        if channels == 0 || channels > 32 {
            return Err("channels must be between 1 and 32".into());
        }
        self.document = Some(Ara2DocumentSnapshot {
            plugin_id: plugin_id.to_owned(),
            region_id: region_id.to_owned(),
            sample_rate,
            channels,
            sample_count,
            analyses: BTreeMap::new(),
            note_segments: Vec::new(),
            archive_id: String::new(),
            archive_bytes: Vec::new(),
        });
        Ok(())
    }

    pub fn unbind_document(&mut self) {
        self.document = None;
    }

    /// Restores a persisted snapshot (project load/rollback), refusing
    /// documents the live endpoint would not have produced.
    pub fn restore_document(&mut self, document: Ara2DocumentSnapshot) -> Result<(), String> {
        document.validate()?;
        self.document = Some(document);
        Ok(())
    }

    pub fn request_analysis(&mut self, request: Ara2AnalysisRequest) -> Result<(), String> {
        let document = self.document.as_mut().ok_or("ARA2 document is not bound")?;
        if request.id.trim().is_empty() || request.kind.trim().is_empty() {
            return Err("analysis id and kind are required".into());
        }
        if request.start_sample >= request.end_sample || request.end_sample > document.sample_count
        {
            return Err("analysis range is outside the bound region".into());
        }
        document
            .analyses
            .insert(request.id, Ara2AnalysisState::Requested);
        Ok(())
    }

    pub fn set_analysis_state(&mut self, id: &str, state: Ara2AnalysisState) -> Result<(), String> {
        let document = self.document.as_mut().ok_or("ARA2 document is not bound")?;
        if !document.analyses.contains_key(id) {
            return Err("analysis request does not exist".into());
        }
        document.analyses.insert(id.to_owned(), state);
        Ok(())
    }

    pub fn set_note_segments(&mut self, mut segments: Vec<Ara2NoteSegment>) -> Result<(), String> {
        let document = self.document.as_mut().ok_or("ARA2 document is not bound")?;
        segments.sort_by_key(|segment| segment.start_sample);
        for segment in &segments {
            if segment.id.trim().is_empty()
                || segment.start_sample >= segment.end_sample
                || segment.end_sample > document.sample_count
                || !segment.pitch.is_finite()
                || !segment.gain_db.is_finite()
                || !segment.formant.is_finite()
            {
                return Err("invalid ARA2 note segment".into());
            }
        }
        document.note_segments = segments;
        Ok(())
    }

    pub fn snapshot(&self) -> Option<Ara2DocumentSnapshot> {
        self.document.clone()
    }

    /// Records the plug-in archive (ID + opaque bytes) so it rides
    /// along in the persisted project snapshot.
    pub fn set_archive(&mut self, id: String, bytes: Vec<u8>) -> Result<(), String> {
        let document = self.document.as_mut().ok_or("ARA2 document is not bound")?;
        if bytes.len() > MAX_ARA_ARCHIVE_BYTES {
            return Err("ARA2 archive exceeds the persistence bound".into());
        }
        document.archive_id = id;
        document.archive_bytes = bytes;
        Ok(())
    }

    pub fn read_range(&self, start_sample: u64, frames: u32) -> Result<(u64, u32), String> {
        let document = self.document.as_ref().ok_or("ARA2 document is not bound")?;
        let end = start_sample
            .checked_add(u64::from(frames))
            .ok_or("read range overflow")?;
        if start_sample >= document.sample_count || end > document.sample_count {
            return Err("read range is outside the bound region".into());
        }
        Ok((start_sample, frames))
    }
}

/// Converts harvested plug-in note segments (start, end, pitch,
/// gain_db, formant) into endpoint segments: invalid, empty, and
/// out-of-range spans drop out, gain clamps to the endpoint range,
/// a bad formant becomes neutral (1.0), and overlaps drop after the
/// earliest segment wins. Output is sorted and non-overlapping.
pub fn segments_from_harvested(
    raw: &[(u64, u64, f32, f32, f32)],
    sample_count: u64,
) -> Vec<Ara2NoteSegment> {
    let mut sorted: Vec<(u64, u64, f32, f32, f32)> = raw
        .iter()
        .copied()
        .filter(|(start, end, pitch, gain, _)| {
            *end > *start && *start < sample_count && pitch.is_finite() && gain.is_finite()
        })
        .map(|(start, end, pitch, gain, formant)| {
            (
                start,
                end.min(sample_count),
                pitch,
                gain.clamp(-60.0, 24.0),
                if formant.is_finite() && formant > 0.0 {
                    formant
                } else {
                    1.0
                },
            )
        })
        .filter(|(start, end, _, _, _)| end > start)
        .collect();
    sorted.sort_by_key(|(start, _, _, _, _)| *start);
    let mut segments = Vec::new();
    let mut next_free = 0u64;
    for (index, (start, end, pitch, gain_db, formant)) in sorted.into_iter().enumerate() {
        if start < next_free {
            continue;
        }
        segments.push(Ara2NoteSegment {
            id: format!("harvest-{index}"),
            start_sample: start,
            end_sample: end,
            pitch,
            gain_db,
            formant,
        });
        next_free = end;
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_document_analysis_and_note_lifecycle() {
        let mut endpoint = Ara2ProtocolEndpoint::default();
        endpoint
            .bind_document("melodyne", "vox-1", 48_000.0, 2, 48_000)
            .unwrap();
        endpoint
            .request_analysis(Ara2AnalysisRequest {
                id: "pitch".into(),
                kind: "pitch".into(),
                start_sample: 0,
                end_sample: 24_000,
            })
            .unwrap();
        endpoint
            .set_analysis_state("pitch", Ara2AnalysisState::Ready)
            .unwrap();
        endpoint
            .set_note_segments(vec![Ara2NoteSegment {
                id: "n1".into(),
                start_sample: 100,
                end_sample: 1_000,
                pitch: 60.0,
                gain_db: 0.0,
                formant: 1.0,
            }])
            .unwrap();
        assert_eq!(endpoint.read_range(0, 512).unwrap(), (0, 512));
        assert_eq!(
            endpoint.snapshot().unwrap().analyses["pitch"],
            Ara2AnalysisState::Ready
        );
    }

    #[test]
    fn harvested_segments_convert_with_guards() {
        let raw: [(u64, u64, f32, f32, f32); 5] = [
            (2_400, 4_800, 71.0, -100.0, 0.0), // gain clamps, formant neutralizes
            (0, 2_400, 69.0, -3.0, 1.25),      // valid
            (1_000, 2_000, 70.0, 0.0, 1.0), // overlaps the first by start order after sort? starts at 1000 < 2400 end -> dropped
            (4_800, 9_999, 72.0, 0.0, 1.0), // starts at bound -> dropped
            (4_000, 5_000, f32::NAN, 0.0, 1.0), // NaN pitch -> dropped
        ];
        let segments = segments_from_harvested(&raw, 4_800);
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].start_sample, 0);
        assert_eq!(segments[0].pitch, 69.0);
        assert_eq!(segments[0].formant, 1.25);
        assert_eq!(segments[1].start_sample, 2_400);
        assert_eq!(segments[1].gain_db, -60.0);
        assert_eq!(segments[1].formant, 1.0);
        for segment in &segments {
            assert!(segment.end_sample <= 4_800);
        }
    }

    #[test]
    fn archive_bytes_persist_and_validate() {
        let mut endpoint = Ara2ProtocolEndpoint::default();
        assert!(endpoint.set_archive("id".into(), vec![1]).is_err());
        endpoint
            .bind_document("melodyne", "vox-1", 48_000.0, 2, 48_000)
            .unwrap();
        endpoint
            .set_archive("factory.archive.id".into(), vec![1, 2, 3])
            .unwrap();
        let snapshot = endpoint.snapshot().unwrap();
        assert_eq!(snapshot.archive_id, "factory.archive.id");
        assert_eq!(snapshot.archive_bytes, vec![1, 2, 3]);
        assert!(snapshot.validate().is_ok());

        let mut oversized = snapshot.clone();
        oversized.archive_bytes = vec![0u8; MAX_ARA_ARCHIVE_BYTES + 1];
        assert!(oversized.validate().is_err());
        assert!(endpoint
            .set_archive("x".into(), oversized.archive_bytes.clone())
            .is_err());
    }

    #[test]
    fn document_rates_use_the_shared_range_like_channels() {
        let mut endpoint = Ara2ProtocolEndpoint::default();
        endpoint
            .bind_document("melodyne", "vox-1", 48_000.0, 2, 48_000)
            .unwrap();
        let bound = endpoint.snapshot().unwrap();
        for rejected in [
            0.0,
            -1.0,
            100.0,
            7_999.9,
            384_000.1,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert!(
                endpoint
                    .bind_document("melodyne", "vox-1", rejected, 2, 48_000)
                    .is_err(),
                "{rejected} must be refused at bind"
            );
            let mut document = bound.clone();
            document.sample_rate = rejected;
            assert!(
                document.validate().is_err(),
                "{rejected} must be refused at validate"
            );
            assert!(
                endpoint.restore_document(document).is_err(),
                "{rejected} must be refused at restore"
            );
        }
        // A refused bind or restore leaves the bound document untouched.
        assert_eq!(endpoint.snapshot().unwrap(), bound);
        for accepted in [8_000.0, 48_000.0, 384_000.0] {
            let mut document = bound.clone();
            document.sample_rate = accepted;
            assert!(
                document.validate().is_ok(),
                "{accepted} must stay admitted"
            );
            endpoint
                .bind_document("melodyne", "vox-1", accepted, 2, 48_000)
                .unwrap();
            assert_eq!(endpoint.snapshot().unwrap().sample_rate, accepted);
        }
    }
}
