//! The arrange warp tool (tool 8): audio warp markers are edited directly
//! on the clip. One geometry drives the paint and the hit test, the drag
//! rewrites the marker's timeline position through the engine's
//! `set_region_warp_markers` (which normalizes, refuses locked regions and
//! records undo), and the release wraps the gesture as one undo entry the
//! same way the fade/gain drags do.
use crate::ameui::*;
use crate::ui_shared::arrange_model::{
    clamp_hitpoint_source, hitpoint_source_sample, hitpoint_spf, hitpoint_timeline_offset,
    ArrangeClip,
};
use hirari_core_bridge::project_contracts::HitpointContract;

/// The drag's working marker list, plus which index the pointer owns.
///
/// One state shape serves both warp-tool modes because the modes are
/// mutually exclusive per clip (see `warp_down`): warp markers when
/// the clip carries any, transient hitpoints otherwise. The
/// hitpoint fields are inert in warp mode.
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
    /// True when this drag edits hitpoints (warp-tool fallback on a
    /// clip with no warp markers) instead of warp markers.
    pub hitpoint_mode: bool,
    /// Working hitpoint contracts aligned with `markers` by index
    /// (hitpoint mode only), so untouched points keep their
    /// strength/manual flags through the bulk commit.
    pub hitpoint_contracts: Vec<HitpointContract>,
    /// Trim-window source start (hitpoint mode).
    pub hitpoint_source_offset: u64,
    /// Source frames per timeline frame (hitpoint mode).
    pub hitpoint_spf: f64,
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
        // Precedence (warp-tool fallback, no new tool slot): a clip
        // WITH warp markers keeps the warp-marker drag below; a
        // clip WITHOUT any warp markers edits transient hitpoints
        // instead — hitpoints are the transient markers, so the
        // warp tool is their natural home when no manual warps
        // exist to disambiguate. Locked clips refuse with feedback
        // in both modes (`hitpoint_down`, and the warp branch below).
        if !clip.midi && clip.warp_markers.is_empty() {
            return self.hitpoint_down(&clip, track_id, clip_id, x);
        }
        if clip.midi || (f64::from(clip.warp_ratio) - 1.0).abs() > 1.0e-9 {
            return false;
        }
        if clip.locked || self.arrange_locked.get() {
            self.set_transport_feedback("WARP MARKERS: CLIP LOCKED".to_owned());
            return true;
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
            hitpoint_mode: false,
            hitpoint_contracts: Vec::new(),
            hitpoint_source_offset: 0,
            hitpoint_spf: 1.0,
        });
        true
    }

    /// Hitpoint conversion inputs for a clip: (single-pass timeline
    /// samples, effective source window, source frames per timeline
    /// frame).
    /// `spf` prefers the clip's native source rate over the project
    /// rate, then the source-length/span ratio, then 1.0 (the
    /// same-rate assumption the warp map falls back to).
    pub(in crate::ameui) fn hitpoint_conversion(
        &self,
        clip: &ArrangeClip,
    ) -> Option<(u64, u64, f64)> {
        let core = self.core.as_ref()?;
        let span = self.warp_span_samples(clip);
        if span == 0 {
            return None;
        }
        let spf =
            hitpoint_spf(clip.source_sample_rate, core.get_sample_rate()).unwrap_or_else(|| {
                if clip.source_length > 0 {
                    clip.source_length as f64 / span as f64
                } else {
                    1.0
                }
            });
        if !spf.is_finite() || spf <= 0.0 {
            return None;
        }
        let source_window = if clip.source_length > 0 {
            clip.source_length
        } else {
            (span as f64 * spf).round() as u64
        };
        if source_window < 2 {
            return None;
        }
        Some((span, source_window, spf))
    }

    /// Press on a no-warp-markers audio clip under the warp tool:
    /// grab the nearest hitpoint (within 7px, like warp markers) or
    /// add one at the press point, then start the drag. Nothing is
    /// written to the core here — the working set lives in
    /// `warp_working` and release commits it once (see
    /// `hitpoint_up`), unlike the warp drag's live writes.
    pub(in crate::ameui) fn hitpoint_down(
        &mut self,
        clip: &ArrangeClip,
        track_id: u32,
        clip_id: i32,
        x: f64,
    ) -> bool {
        if clip.locked || self.arrange_locked.get() {
            self.set_transport_feedback("HITPOINTS: CLIP LOCKED".to_owned());
            return true;
        }
        // Mirror the core window's unsupported shapes: a looped,
        // reversed, or rate-warped clip has no single-pass
        // timeline↔source map to place hitpoints on.
        if clip.reverse || clip.loop_count != 1 || (f64::from(clip.warp_ratio) - 1.0).abs() > 1.0e-9
        {
            return false;
        }
        let Some((span, source_window, spf)) = self.hitpoint_conversion(clip) else {
            return false;
        };
        let Some(core) = self.core.as_ref() else {
            return false;
        };
        // Working set: interior mirror rows only (a stale row
        // outside the trim window would make the bulk commit
        // refuse wholesale), sorted by source sample.
        let mut paired: Vec<(HitpointContract, u64)> = Vec::new();
        for contract in core.region_hitpoints(track_id, clip_id as u32) {
            if let Some(rel) = hitpoint_timeline_offset(
                contract.source_sample,
                clip.source_offset,
                source_window,
                spf,
            ) {
                if rel > 0 && rel < span {
                    paired.push((contract, rel));
                }
            }
        }
        paired.sort_by_key(|(contract, _)| contract.source_sample);
        let (mut contracts, timelines): (Vec<HitpointContract>, Vec<u64>) =
            paired.into_iter().unzip();
        let mut markers: Vec<(u64, u64)> = contracts
            .iter()
            .zip(timelines.iter())
            .map(|(c, rel)| (c.source_sample, *rel))
            .collect();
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
        let pressed = self.warp_rel_sample(clip, x);
        // Grab an existing hitpoint within 7px, otherwise add here.
        let nearest = markers
            .iter()
            .enumerate()
            .min_by_key(|(_, (_, timeline))| ((x_of(*timeline) - x).abs() * 1000.0) as u64)
            .filter(|(_, (_, timeline))| (x_of(*timeline) - x).abs() <= 7.0)
            .map(|(index, _)| index);
        let drag_index = match nearest {
            Some(index) => {
                let desired =
                    hitpoint_source_sample(pressed, clip.source_offset, spf).unwrap_or(u64::MAX);
                let previous = index
                    .checked_sub(1)
                    .and_then(|i| contracts.get(i))
                    .map(|c| c.source_sample);
                let next = contracts.get(index + 1).map(|c| c.source_sample);
                let Some(source) = clamp_hitpoint_source(
                    desired,
                    clip.source_offset,
                    source_window,
                    previous,
                    next,
                ) else {
                    return false;
                };
                if let Some(rel) =
                    hitpoint_timeline_offset(source, clip.source_offset, source_window, spf)
                {
                    contracts[index].source_sample = source;
                    contracts[index].manual = true;
                    markers[index] = (source, rel);
                }
                index
            }
            None => {
                let Some(desired) = hitpoint_source_sample(pressed, clip.source_offset, spf) else {
                    return false;
                };
                let insert = contracts.partition_point(|c| c.source_sample < desired);
                let previous = insert
                    .checked_sub(1)
                    .and_then(|i| contracts.get(i))
                    .map(|c| c.source_sample);
                let next = contracts.get(insert).map(|c| c.source_sample);
                let Some(source) = clamp_hitpoint_source(
                    desired,
                    clip.source_offset,
                    source_window,
                    previous,
                    next,
                ) else {
                    return false;
                };
                if contracts.iter().any(|c| c.source_sample == source) {
                    return false;
                }
                let Some(rel) =
                    hitpoint_timeline_offset(source, clip.source_offset, source_window, spf)
                else {
                    return false;
                };
                contracts.insert(
                    insert,
                    HitpointContract {
                        region_id: clip_id as u32,
                        source_sample: source,
                        strength: 1.0,
                        manual: true,
                    },
                );
                markers.insert(insert, (source, rel));
                insert
            }
        };
        self.selected_clip.set(Some((track_id, clip_id)));
        self.warp_working = Some(WarpDrag {
            track_id,
            clip_id,
            span_samples: span,
            source_window,
            drag_index,
            markers,
            hitpoint_mode: true,
            hitpoint_contracts: contracts,
            hitpoint_source_offset: clip.source_offset,
            hitpoint_spf: spf,
        });
        true
    }

    /// Drag: the owned hitpoint follows the pointer, clamped
    /// strictly between its neighbours and inside the trim
    /// interior. Sample-accurate like the warp drag (no grid
    /// snap: a transient's value is its audio position, and the
    /// warp commit likewise writes the pointer's exact sample).
    /// Local only — release commits once.
    pub(in crate::ameui) fn hitpoint_move(&mut self, x: f64) {
        let Some(meta) = self.warp_working.as_ref().map(|drag| {
            (
                drag.track_id,
                drag.clip_id,
                drag.drag_index,
                drag.hitpoint_mode,
            )
        }) else {
            return;
        };
        let (track_id, clip_id, drag_index, hitpoint_mode) = meta;
        if !hitpoint_mode {
            return;
        }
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
        let Some(desired) =
            hitpoint_source_sample(pressed, drag.hitpoint_source_offset, drag.hitpoint_spf)
        else {
            return;
        };
        if drag.hitpoint_contracts.len() <= drag_index || drag.markers.len() <= drag_index {
            return;
        }
        let previous = drag_index
            .checked_sub(1)
            .and_then(|i| drag.hitpoint_contracts.get(i))
            .map(|c| c.source_sample);
        let next = drag
            .hitpoint_contracts
            .get(drag_index + 1)
            .map(|c| c.source_sample);
        let Some(source) = clamp_hitpoint_source(
            desired,
            drag.hitpoint_source_offset,
            drag.source_window,
            previous,
            next,
        ) else {
            return;
        };
        if source == drag.markers[drag_index].0 {
            return;
        }
        drag.markers[drag_index].0 = source;
        if let Some(rel) = hitpoint_timeline_offset(
            source,
            drag.hitpoint_source_offset,
            drag.source_window,
            drag.hitpoint_spf,
        ) {
            drag.markers[drag_index].1 = rel;
        }
        drag.hitpoint_contracts[drag_index].source_sample = source;
        drag.hitpoint_contracts[drag_index].manual = true;
    }

    /// Release: commit the whole working set with one bulk
    /// `set_region_hitpoints` call, then republish. Deliberately
    /// no undo transaction: the hitpoint mirror is not
    /// engine-undoable by design (see `hirari_core_hitpoints`),
    /// matching detect/clear in the audio-edit card — the bulk
    /// set is the atomic commit.
    pub(in crate::ameui) fn hitpoint_up(&mut self) {
        let Some(core) = self.core.clone() else {
            return;
        };
        let Some(drag) = self.warp_working.take() else {
            return;
        };
        if !drag.hitpoint_mode {
            self.warp_working = Some(drag);
            return;
        }
        let mut contracts = drag.hitpoint_contracts.clone();
        contracts.sort_by_key(|c| c.source_sample);
        contracts.dedup_by_key(|c| c.source_sample);
        for contract in &mut contracts {
            contract.region_id = drag.clip_id as u32;
        }
        let count = contracts.len();
        let accepted = core.set_region_hitpoints(drag.track_id, drag.clip_id as u32, contracts);
        self.refresh_arrange_state(&core);
        self.status.set(if accepted {
            format!("HITPOINTS {count} ON CLIP {}", drag.clip_id)
        } else {
            "HITPOINTS FAILED".to_owned()
        });
    }

    /// Cancelled press: discard the hitpoint working set without a
    /// core write (the mirror still holds the pre-drag set).
    pub(in crate::ameui) fn hitpoint_cancel(&mut self) {
        if self
            .warp_working
            .as_ref()
            .is_some_and(|drag| drag.hitpoint_mode)
        {
            self.warp_working = None;
        }
    }

    /// True when a canvas x is within the 7px grab radius of one
    /// of the clip's hitpoint ticks (cursor affordance; the paint
    /// and the press use the same conversion).
    pub(in crate::ameui) fn hitpoint_tick_at(&self, clip: &ArrangeClip, x: f64) -> bool {
        if clip.midi || !clip.warp_markers.is_empty() || clip.hitpoints.is_empty() {
            return false;
        }
        let Some((_, source_window, spf)) = self.hitpoint_conversion(clip) else {
            return false;
        };
        let Some(core) = self.core.as_ref() else {
            return false;
        };
        let region_start = core.beats_to_samples(f64::from(clip.start_beat.max(0.0)));
        clip.hitpoints.iter().any(|source| {
            hitpoint_timeline_offset(*source, clip.source_offset, source_window, spf).is_some_and(
                |rel| {
                    let beat = core.samples_to_beats(region_start + rel);
                    let tick_x = f64::from(self.arrange_geometry.x_for_beat(beat as f32));
                    (tick_x - x).abs() <= 7.0
                },
            )
        })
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
            hitpoint_mode: false,
            hitpoint_contracts: Vec::new(),
            hitpoint_source_offset: 0,
            hitpoint_spf: 1.0,
        });
        app.warp_up();
        assert_eq!(app.status.get(), "WARP MARKERS FAILED");
        assert!(app.warp_working.is_none());
    }

    #[test]
    fn hitpoint_up_with_bogus_clip_reports_failure() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.warp_working = Some(WarpDrag {
            track_id: 999_999,
            clip_id: 999_999,
            span_samples: 48_000,
            source_window: 48_000,
            drag_index: 0,
            markers: vec![(100, 100)],
            hitpoint_mode: true,
            hitpoint_contracts: vec![HitpointContract {
                region_id: 999_999,
                source_sample: 100,
                strength: 1.0,
                manual: true,
            }],
            hitpoint_source_offset: 0,
            hitpoint_spf: 1.0,
        });
        app.hitpoint_up();
        assert_eq!(app.status.get(), "HITPOINTS FAILED");
        assert!(app.warp_working.is_none());
    }

    #[test]
    fn hitpoint_cancel_discards_working_set_without_commit() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.warp_working = Some(WarpDrag {
            track_id: 1,
            clip_id: 1,
            span_samples: 48_000,
            source_window: 48_000,
            drag_index: 0,
            markers: vec![(100, 100)],
            hitpoint_mode: true,
            hitpoint_contracts: Vec::new(),
            hitpoint_source_offset: 0,
            hitpoint_spf: 1.0,
        });
        app.hitpoint_cancel();
        assert!(app.warp_working.is_none());
        assert_ne!(app.status.get(), "HITPOINTS FAILED");
    }

    fn pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
        CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: Some(ame_ui::event::PointerButton::Primary),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        }
    }

    /// App with one audio clip under the warp tool, plus canvas
    /// points at the clip's quarter and half positions.
    fn hitpoint_app() -> (
        HirariAmeApp,
        std::rc::Rc<HirariCore>,
        u32,
        i32,
        f64,
        f64,
        f64,
    ) {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let audio = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, audio.to_str().unwrap(), 0.0));
        app.refresh_arrange_state(&core);
        app.arrange_tool.set(8);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let clip = tracks[lane].clips.iter().find(|clip| !clip.midi).unwrap();
        let clip_id = clip.id;
        assert!(clip_id > 0, "fixture clip must be a real region");
        let (quarter, half) = (
            clip.start_beat + clip.length_beats * 0.25,
            clip.start_beat + clip.length_beats * 0.5,
        );
        let geometry = arrange_canvas_geometry(
            1100.0,
            400.0,
            app.timeline_end_beats.get(),
            tracks.len(),
            1.0,
            0.0,
        );
        app.arrange_geometry = geometry;
        let (lane_top, lane_height) =
            geometry.clip_lane(lane, tracks[lane].has_mixed_clips(), false);
        let y = f64::from(lane_top + lane_height / 2.0);
        let x_quarter = f64::from(geometry.x_for_beat(quarter));
        let x_half = f64::from(geometry.x_for_beat(half));
        (app, core, track, clip_id, x_quarter, y, x_half)
    }

    /// `hitpoint_app` plus one warp marker at sample 100, so presses
    /// take the warp-marker branch of `warp_down` instead of the
    /// hitpoint fallback.
    fn warp_marker_app() -> (
        HirariAmeApp,
        std::rc::Rc<HirariCore>,
        u32,
        i32,
        f64,
        f64,
        f64,
    ) {
        let (mut app, core, track, clip_id, x_quarter, y, x_half) = hitpoint_app();
        assert!(core.set_region_warp_markers(track, clip_id as u32, &[100], &[100], &[0]));
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let clip = tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .find(|clip| clip.id == clip_id)
            .expect("clip survives refresh");
        assert_eq!(clip.warp_markers, vec![(100, 100)]);
        (app, core, track, clip_id, x_quarter, y, x_half)
    }

    #[test]
    fn warp_tool_hitpoint_gesture_commits_once_on_release() {
        let (mut app, core, track, clip_id, x1, y, x2) = hitpoint_app();
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app
            .warp_working
            .as_ref()
            .is_some_and(|drag| drag.hitpoint_mode));
        assert!(
            core.region_hitpoints(track, clip_id as u32).is_empty(),
            "press alone must not write the core mirror"
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        assert!(
            core.region_hitpoints(track, clip_id as u32).is_empty(),
            "drag preview stays local until release"
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x2, y)));
        let hits = core.region_hitpoints(track, clip_id as u32);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].manual, "a user-placed hitpoint is manual");
        assert_eq!(app.status.get(), format!("HITPOINTS 1 ON CLIP {clip_id}"));
        // The refreshed mirror now carries the tick for the paint.
        let tracks = visible_arrange_tracks(app.tracks.get());
        let clip = tracks
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| item.clips.iter().find(|clip| clip.id == clip_id))
            .expect("clip survives refresh");
        assert_eq!(clip.hitpoints, vec![hits[0].source_sample]);

        // Opt-in visual proof: render the arrange with the seeded
        // tick at 1600px (HIRARI_HITPOINT_SHOT=<png path>).
        if let Some(path) = std::env::var_os("HIRARI_HITPOINT_SHOT") {
            let viewport = ame_ui::app::Viewport {
                width: 1600,
                height: 900,
            };
            let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }
    }

    #[test]
    fn warp_tool_hitpoint_press_on_locked_clip_refuses_with_feedback() {
        let (mut app, core, track, clip_id, x1, y, _) = hitpoint_app();
        assert!(core.set_region_locked(track, clip_id as u32, true));
        app.refresh_arrange_state(&core);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app.warp_working.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("HITPOINTS: CLIP LOCKED")
        );
        assert!(core.region_hitpoints(track, clip_id as u32).is_empty());
    }

    #[test]
    fn warp_tool_warp_marker_press_when_arrange_locked_refuses_with_feedback() {
        let (mut app, core, _track, clip_id, x1, y, _) = warp_marker_app();
        app.arrange_locked.set(true);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app.warp_working.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("WARP MARKERS: CLIP LOCKED")
        );
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let clip = tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .find(|clip| clip.id == clip_id)
            .expect("clip survives refresh");
        assert_eq!(
            clip.warp_markers,
            vec![(100, 100)],
            "a locked press must not rewrite warp markers"
        );
    }

    #[test]
    fn warp_tool_warp_marker_press_on_locked_clip_refuses_with_feedback() {
        let (mut app, core, track, clip_id, x1, y, _) = warp_marker_app();
        assert!(core.set_region_locked(track, clip_id as u32, true));
        app.refresh_arrange_state(&core);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app.warp_working.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("WARP MARKERS: CLIP LOCKED")
        );
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let clip = tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .find(|clip| clip.id == clip_id)
            .expect("clip survives refresh");
        assert_eq!(
            clip.warp_markers,
            vec![(100, 100)],
            "a locked press must not rewrite warp markers"
        );
    }

    #[test]
    fn secondary_press_never_starts_a_hitpoint_drag() {
        let (mut app, core, track, clip_id, x1, y, _) = hitpoint_app();
        let mut event = pointer(CanvasPointerPhase::Down, x1, y);
        event.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(!app.on_canvas_pointer_event("arrange", event));
        assert!(app.warp_working.is_none());
        assert!(core.region_hitpoints(track, clip_id as u32).is_empty());
    }
}
