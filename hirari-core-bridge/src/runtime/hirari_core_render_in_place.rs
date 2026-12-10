//! Prepare the rendered asset off-thread and publish a new track atomically.
use super::HirariCore;
use crate::engine_edit_ext::TrackEditExt;
use crate::region_jobs::{recording_track_identity, PreparedRegionAudio};
use std::path::{Path, PathBuf};

pub struct PreparedRenderedTrack {
    path: PathBuf,
    audio: PreparedRegionAudio,
}

impl PreparedRenderedTrack {
    pub fn decode(path: PathBuf) -> anyhow::Result<Self> {
        let audio = path
            .to_str()
            .and_then(PreparedRegionAudio::decode)
            .ok_or_else(|| anyhow::anyhow!("The bounced audio could not be decoded"))?;
        Ok(Self { path, audio })
    }
}

/// One region's timeline span `(start, end)` in samples, loops included
/// (a loop count of zero is one pass, matching the arrangement parser and
/// the bounce plan). Empty regions and overflowing spans yield `None`.
fn region_timeline_span(start: u64, len: u64, loop_count: u64) -> Option<(u64, u64)> {
    if len == 0 {
        return None;
    }
    let end = start.saturating_add(len.saturating_mul(loop_count.max(1)));
    (end > start).then_some((start, end))
}

/// The envelope covering every span: earliest start to latest end.
/// Empty/degenerate spans are ignored; no usable span yields `None`
/// (the caller then falls back to the whole arrangement).
fn extent_of_spans(spans: impl IntoIterator<Item = (u64, u64)>) -> Option<std::ops::Range<u64>> {
    let mut start = u64::MAX;
    let mut end = 0u64;
    let mut seen = false;
    for (span_start, span_end) in spans {
        if span_end <= span_start {
            continue;
        }
        seen = true;
        start = start.min(span_start);
        end = end.max(span_end);
    }
    seen.then_some(start..end)
}

impl HirariCore {
    /// The source track's timeline envelope in samples: from its first
    /// region (or MIDI note) start to its last region (or note) end,
    /// loops included, read from the same layout snapshot the stem
    /// render plans from. `None` when the track has no regions and no
    /// notes (or no engine/layout) — a bus fed only by sends, for
    /// example — so the caller keeps the historical whole-arrangement
    /// render from the origin. Exact samples, never beat round-trips,
    /// so tempo changes cannot drift the placement.
    pub fn render_in_place_source_window(
        &self,
        track_id: u32,
    ) -> Option<std::ops::Range<u64>> {
        if track_id == 0 {
            return None;
        }
        let mut spans = Vec::new();
        if let Some(engine) = self.engine_opt() {
            if let Ok(layout) =
                serde_json::from_str::<serde_json::Value>(&engine.project_layout_json())
            {
                if let Some(track) = layout.as_array().and_then(|tracks| {
                    tracks.iter().find(|track| {
                        track
                            .get("id")
                            .and_then(serde_json::Value::as_u64)
                            == Some(u64::from(track_id))
                    })
                }) {
                    if let Some(regions) =
                        track.get("regions").and_then(serde_json::Value::as_array)
                    {
                        for region in regions {
                            let (Some(start), Some(len)) = (
                                region.get("start").and_then(serde_json::Value::as_u64),
                                region.get("len").and_then(serde_json::Value::as_u64),
                            ) else {
                                continue;
                            };
                            let loop_count = region
                                .get("loop_count")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(1);
                            if let Some(span) = region_timeline_span(start, len, loop_count) {
                                spans.push(span);
                            }
                        }
                    }
                }
            }
        }
        let notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes,
            Err(poisoned) => poisoned.into_inner(),
        };
        for note in notes.iter().filter(|note| note.track_id == track_id) {
            if note.length_samples > 0 {
                spans.push((
                    note.start_sample,
                    note.start_sample.saturating_add(note.length_samples),
                ));
            }
        }
        extent_of_spans(spans)
    }

    /// Allocate a unique asset directory before queueing the render.
    pub fn create_render_in_place_directory(project_path: Option<&str>) -> anyhow::Result<PathBuf> {
        let root = match project_path {
            Some(path) => {
                crate::support_parent_dir::parent_or_dot(Path::new(path)).join("Rendered Audio")
            }
            None => crate::recording_stream::recording_storage_root()?.join("Rendered Audio"),
        };
        std::fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
        let directory = root.join(format!(
            "render-{}-{}",
            std::process::id(),
            stamp.as_nanos()
        ));
        std::fs::create_dir(&directory)?;
        Ok(directory)
    }

    /// Attach already decoded audio on the engine's control thread.
    ///
    /// `start_sample` is the timeline position the rendered file's first
    /// sample lands on — the start of the window the stem render covered
    /// (the cycle start for a cycle render, the source track's first
    /// region/note for a full render, 0 only for the whole-arrangement
    /// fallback whose playhead starts at the origin). The clip's length
    /// is the decoded file length, so a caller that renders exactly its
    /// placement window gets a clip matching that window. Everything —
    /// the new track, its name and the region — commits inside the one
    /// "Render in Place" undo transaction, and the source track is
    /// never touched.
    pub fn import_rendered_track(
        &self,
        rendered: PreparedRenderedTrack,
        name: &str,
        start_sample: u64,
    ) -> anyhow::Result<(u32, u32)> {
        let _project = self
            .project_transaction
            .lock()
            .map_err(|_| anyhow::anyhow!("Project is busy"))?;
        let engine = self
            .engine_opt()
            .ok_or_else(|| anyhow::anyhow!("Audio engine is unavailable"))?;
        if engine.is_undo_transaction_active() {
            anyhow::bail!("Finish the current edit before adding the render");
        }
        self.begin_undo_transaction("Render in Place");
        if !engine.is_undo_transaction_active() {
            anyhow::bail!("Could not start the render edit");
        }
        let imported = (|| {
            let track = self.add_audio_track();
            if track == 0 || !self.set_track_name(track, name) {
                return None;
            }
            let host = engine.get_core().host();
            let identity = recording_track_identity(host, track);
            let region = rendered.audio.commit(
                host,
                track,
                identity,
                rendered.path.to_str()?,
                start_sample,
            )?;
            Some((track, region))
        })();
        if let Some(placed) = imported {
            if self.end_undo_transaction() {
                return Ok(placed);
            }
        }
        let _ = self.abort_undo_transaction();
        anyhow::bail!("The rendered track could not be inserted")
    }
}

#[cfg(test)]
mod tests {
    use super::{extent_of_spans, region_timeline_span};

    #[test]
    fn region_spans_include_loops_and_reject_empty_regions() {
        assert_eq!(region_timeline_span(1_000, 500, 1), Some((1_000, 1_500)));
        assert_eq!(region_timeline_span(1_000, 500, 0), Some((1_000, 1_500)));
        assert_eq!(region_timeline_span(1_000, 500, 3), Some((1_000, 2_500)));
        assert_eq!(region_timeline_span(1_000, 0, 1), None);
        // Saturating arithmetic must not wrap into a past-the-start span.
        assert_eq!(
            region_timeline_span(u64::MAX - 10, 100, 2),
            Some((u64::MAX - 10, u64::MAX))
        );
    }

    #[test]
    fn extent_is_first_start_to_last_end() {
        assert_eq!(extent_of_spans([]), None);
        assert_eq!(extent_of_spans([(5, 5), (9, 3)]), None);
        assert_eq!(extent_of_spans([(48_000, 96_000)]), Some(48_000..96_000));
        // Out-of-order spans (a later clip listed first, a MIDI note
        // beginning before every region) still envelope correctly.
        assert_eq!(
            extent_of_spans([(96_000, 144_000), (24_000, 30_000), (48_000, 72_000)]),
            Some(24_000..144_000)
        );
    }
}
