//! The arrange warp tool (tool 8): audio warp markers are edited directly
//! on the clip. One geometry drives the paint and the hit test, the drag
//! rewrites the marker's timeline position through the engine's
//! `set_region_warp_markers` (which normalizes, refuses locked regions and
//! records undo), and the release wraps the gesture as one undo entry the
//! same way the fade/gain drags do.
use crate::ameui::*;
use crate::ui_shared::arrange_model::ArrangeClip;

/// The drag's working marker list, plus which index the pointer owns.
pub(in crate::ameui) struct WarpDrag {
    pub track_id: u32,
    pub clip_id: i32,
    /// Single-pass timeline length in project samples, the markers'
    /// timeline domain.
    pub span_samples: u64,
    /// The trim window's length in media samples, the markers' source
    /// domain. Different from `span_samples` whenever the media's own
    /// rate or window differs from the project's.
    pub source_window: u64,
    pub drag_index: usize,
    pub markers: Vec<(u64, u64)>,
}

impl HirariAmeApp {
    /// Timeline-relative sample under a canvas x, clamped to the clip's
    /// single-pass span.
    fn warp_rel_sample(&self, clip: &ArrangeClip, x: f64) -> u64 {
        let Some(core) = self.core.as_ref() else {
            return 0;
        };
        let beat = f64::from(self.arrange_geometry.beat_for_x(x as f32));
        let absolute = core.beats_to_samples(beat.max(0.0)) as i64;
        let start = core.beats_to_samples(f64::from(clip.start_beat.max(0.0))) as i64;
        absolute
            .saturating_sub(start)
            .clamp(0, self.warp_span_samples(clip) as i64) as u64
    }

    /// The warp domain: one playback pass, not the loop total.
    fn warp_span_samples(&self, clip: &ArrangeClip) -> u64 {
        let Some(core) = self.core.as_ref() else {
            return 0;
        };
        let start = core.beats_to_samples(f64::from(clip.start_beat.max(0.0)));
        let single_pass = f64::from(clip.start_beat)
            + f64::from(clip.length_beats) / f64::from(clip.loop_count.max(1));
        let end = core.beats_to_samples(single_pass.max(f64::from(clip.start_beat)));
        end.saturating_sub(start)
    }

    /// Source sample (media domain) for a timeline offset (project
    /// samples) through the marker map. The un-warped baseline maps the
    /// pass linearly onto the source window: implicit (0,0) and
    /// (source_window, span) endpoints, piecewise linear between.
    fn warp_source_at(
        &self,
        markers: &[(u64, u64)],
        timeline: u64,
        span: u64,
        source_window: u64,
    ) -> u64 {
        if source_window == 0 || span == 0 {
            return 0;
        }
        if markers.is_empty() {
            return (u128::from(timeline) * u128::from(source_window) / u128::from(span)) as u64;
        }
        let mut sorted: Vec<(u64, u64)> = markers.to_vec();
        sorted.sort_by_key(|marker| marker.1);
        let mut points: Vec<(u64, u64)> = Vec::with_capacity(sorted.len() + 2);
        if sorted
            .first()
            .map(|(source, _)| *source != 0)
            .unwrap_or(true)
        {
            points.push((0, 0));
        }
        points.extend(sorted);
        if points
            .last()
            .map(|(source, _)| *source < source_window)
            .unwrap_or(true)
        {
            points.push((source_window, span));
        }
        for pair in points.windows(2) {
            let (source_a, timeline_a) = pair[0];
            let (source_b, timeline_b) = pair[1];
            if (timeline as i128) < (timeline_a as i128)
                || ((timeline as i128) > (timeline_b as i128)
                    && (timeline_b as i128) < (timeline as i128))
            {
                // Not in this segment unless timeline <= b; handled below.
            }
            if timeline <= timeline_b {
                if timeline_b == timeline_a {
                    return source_a;
                }
                let fraction = (timeline - timeline_a) as f64 / ((timeline_b - timeline_a) as f64);
                return (source_a as f64 + fraction * ((source_b - source_a) as f64)).round()
                    as u64;
            }
        }
        source_window
    }

    /// The trim window's length in media samples, the markers' source
    /// domain. Zero falls back to the pass length (the historical
    /// same-rate assumption).
    fn warp_source_window(&self, clip: &ArrangeClip, span: u64) -> u64 {
        if clip.source_length > 0 {
            clip.source_length
        } else {
            span
        }
    }

    /// Press on an audio clip under the warp tool: grab the nearest marker
    /// (within 7px) or create one at the press point, then start the drag.
    pub(in crate::ameui) fn warp_down(&mut self, x: f64, y: f64) -> bool {
        let Some(core) = self.core.clone() else {
            return false;
        };
        let tracks = visible_arrange_tracks(self.tracks.get());
        let Some((track_id, clip_id)) =
            clip_at(&tracks, &self.arrange_geometry, x as f32, y as f32)
        else {
            return false;
        };
        if clip_id <= 0 {
            return false;
        }
        let Some(clip) = tracks
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
            .cloned()
        else {
            return false;
        };
        if clip.midi || clip.locked || (f64::from(clip.warp_ratio) - 1.0).abs() > 1.0e-9 {
            return false;
        }
        let span = self.warp_span_samples(&clip);
        if span == 0 {
            return false;
        }
        let source_window = self.warp_source_window(&clip, span);
        if source_window == 0 {
            return false;
        }
        let markers = clip.warp_markers.clone();
        let beat_for_sample = |sample: u64| -> f64 {
            let start = core.beats_to_samples(f64::from(clip.start_beat.max(0.0)));
            core.samples_to_beats(start + sample)
        };
        let x_of = |sample: u64| -> f64 {
            f64::from(
                self.arrange_geometry
                    .x_for_beat(beat_for_sample(sample) as f32),
            )
        };
        // Grab an existing marker within 7px, otherwise create one here.
        let pressed = self.warp_rel_sample(&clip, x);
        let nearest = markers
            .iter()
            .enumerate()
            .min_by_key(|(_, (_, timeline))| x_of(*timeline) as u64)
            .filter(|(_, (_, timeline))| (x_of(*timeline) - x).abs() <= 7.0)
            .map(|(index, _)| index);
        let (mut markers, drag_index) = match nearest {
            Some(index) => {
                let mut markers = markers.clone();
                markers[index].1 = pressed;
                (markers, index)
            }
            None => {
                // A new marker is anchored at the source position the map
                // says lives under this timeline point.
                let mut markers = markers.clone();
                let source = self.warp_source_at(&markers, pressed, span, source_window);
                markers.push((source, pressed));
                markers.sort_by_key(|marker| marker.1);
                // Two markers may not share a source; nudge the new
                // timeline right until the source is distinct (bounded by
                // the span, so a dense clip simply refuses).
                let mut attempts = 0;
                while attempts < 64 {
                    let sources: Vec<u64> = markers.iter().map(|(source, _)| *source).collect();
                    let mut sorted_sources = sources.clone();
                    sorted_sources.sort_unstable();
                    sorted_sources.dedup();
                    if sorted_sources.len() == sources.len() {
                        break;
                    }
                    let index = markers
                        .iter()
                        .position(|(_, timeline)| *timeline == pressed)
                        .unwrap_or(0);
                    let next_timeline = markers
                        .get(index + 1)
                        .map(|(_, timeline)| *timeline)
                        .unwrap_or(span);
                    if next_timeline <= markers[index].1 || markers[index].1 >= span {
                        return false;
                    }
                    markers[index].1 = (markers[index].1 + 1).min(next_timeline - 1);
                    attempts += 1;
                }
                let index = markers
                    .iter()
                    .position(|(_, timeline)| *timeline == pressed)
                    .unwrap_or(markers.len().saturating_sub(1));
                (markers, index)
            }
        };
        // Normalize the working list before the first engine write: both
        // domains strictly increase, everything inside the span.
        markers.sort_by_key(|marker| marker.1);
        let valid = markers
            .iter()
            .map(|&(source, timeline)| {
                (
                    source.min(source_window.saturating_sub(1)).max(1),
                    timeline.min(span.saturating_sub(1)).max(1),
                )
            })
            .collect::<Vec<_>>();
        let mut deduped: Vec<(u64, u64)> = Vec::new();
        for marker in valid {
            if deduped
                .last()
                .map(|(source, timeline)| *source >= marker.0 || *timeline >= marker.1)
                .unwrap_or(false)
            {
                continue;
            }
            deduped.push(marker);
        }
        if deduped.is_empty() {
            return false;
        }
        let drag_index = drag_index.min(deduped.len() - 1);
        let (sources, timelines): (Vec<u64>, Vec<u64>) = deduped.iter().copied().unzip();
        let flags = vec![0u8; deduped.len()];
        if !core.set_region_warp_markers(track_id, clip_id as u32, &sources, &timelines, &flags) {
            return false;
        }
        self.selected_clip.set(Some((track_id, clip_id)));
        self.warp_working = Some(WarpDrag {
            track_id,
            clip_id,
            span_samples: span,
            source_window,
            drag_index,
            markers: deduped.clone(),
        });
        true
    }

    /// Drag: the owned marker follows the pointer's timeline position.
    pub(in crate::ameui) fn warp_move(&mut self, x: f64) {
        let Some(core) = self.core.as_ref() else {
            return;
        };
        let Some(drag_meta) = self.warp_working.as_ref().map(|drag| {
            (
                drag.track_id,
                drag.clip_id,
                drag.drag_index,
                drag.span_samples,
            )
        }) else {
            return;
        };
        let (track_id, clip_id, drag_index, _span) = drag_meta;
        let clip = self
            .tracks
            .get()
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
            .cloned();
        let Some(clip) = clip else {
            return;
        };
        let pressed = self.warp_rel_sample(&clip, x);
        let drag = self.warp_working.as_mut().expect("drag checked above");
        let previous = drag.markers[drag_index].1;
        if pressed == previous {
            return;
        }
        // Keep both domains strictly increasing: a move that would cross a
        // neighbour clamps against it.
        let min_timeline = drag
            .markers
            .get(drag_index.wrapping_sub(1))
            .map(|(_, timeline)| timeline + 1)
            .unwrap_or(1);
        let max_timeline = drag
            .markers
            .get(drag_index + 1)
            .map(|(_, timeline)| timeline - 1)
            .unwrap_or(drag.span_samples.saturating_sub(1));
        let next = pressed.clamp(min_timeline, max_timeline);
        if next == previous {
            return;
        }
        let mut markers = drag.markers.clone();
        markers[drag_index].1 = next;
        // Re-derive the dragged marker's source so the map stays a
        // function: the timeline moved, the source follows the old map
        // (marker sources pin the material; only this one re-anchors).
        // Source stays: a marker is a source anchor that lives at some
        // timeline position, so only its timeline moves.
        markers.sort_by_key(|marker| marker.1);
        let strictly_increasing = markers
            .windows(2)
            .all(|pair| pair[0].0 < pair[1].0 && pair[0].1 < pair[1].1);
        if !strictly_increasing {
            return;
        }
        let (sources, timelines): (Vec<u64>, Vec<u64>) = markers.iter().copied().unzip();
        let flags = vec![0u8; markers.len()];
        if !core.set_region_warp_markers(
            drag.track_id,
            drag.clip_id as u32,
            &sources,
            &timelines,
            &flags,
        ) {
            return;
        }
        drag.markers = markers;
    }

    /// Release: one undo entry for the whole gesture, then republish.
    pub(in crate::ameui) fn warp_up(&mut self) {
        let Some(core) = self.core.clone() else {
            return;
        };
        let Some(drag) = self.warp_working.take() else {
            return;
        };
        let count = drag.markers.len();
        core.begin_undo_transaction("Set Region Warp Markers");
        let (sources, timelines): (Vec<u64>, Vec<u64>) = drag.markers.iter().copied().unzip();
        let flags = vec![0u8; drag.markers.len()];
        let accepted = core.set_region_warp_markers(
            drag.track_id,
            drag.clip_id as u32,
            &sources,
            &timelines,
            &flags,
        );
        let success = if accepted {
            end_undo_checked(&core, "Warp markers", |msg| self.status.set(msg))
        } else {
            let _ = abort_undo_checked(&core, "Warp markers", |msg| self.status.set(msg));
            false
        };
        self.refresh_arrange_state(&core);
        self.status.set(if success {
            format!("WARP MARKERS {count} ON CLIP {}", drag.clip_id)
        } else {
            "WARP MARKERS FAILED".to_owned()
        });
    }
}

#[cfg(test)]
mod warp_up_tests {
    use super::*;

    #[test]
    fn warp_up_with_bogus_clip_reports_failure() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.warp_working = Some(WarpDrag {
            track_id: 999_999,
            clip_id: 999_999,
            span_samples: 48_000,
            source_window: 48_000,
            drag_index: 0,
            markers: vec![(100, 100)],
        });
        app.warp_up();
        assert_eq!(app.status.get(), "WARP MARKERS FAILED");
        assert!(app.warp_working.is_none());
    }
}
