//! Canvas interaction + drawing helpers for the AmeUI shell.
use crate::ameui::*;
use crate::ui_shared::arrange_model::{
    comp_click_range, comp_crossfade_for_range, comp_drag_range, comp_range_fully_owned,
    CompSegment,
};
use hirari_core_bridge::midi_note_edit::MidiNoteUpsertResult;

/// In-flight comp-lane swipe gesture on the arrange canvas: a press on a
/// take sub-lane anchors at `anchor_beat`, moves extend `current_beat`
/// (the painter highlights the snapped range live), and release commits
/// exactly one `swipe_comp_take_region` — the same core range API and
/// checked-commit idiom as the comp card's SWIPE buttons, so the two
/// surfaces share one undo step per swipe. `segments` is the clip's comp
/// union snapshotted at press (click-to-assign boundaries + crossfade
/// source); `row_top`/`row_height` is the pressed take row's canvas band
/// at press time (a release outside it cancels).
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ameui) struct CompLaneDrag {
    pub track_id: u32,
    pub clip_id: i32,
    pub take_id: u32,
    pub take_index: usize,
    pub take_start_sample: u64,
    pub take_end_sample: u64,
    pub anchor_beat: f32,
    pub current_beat: f32,
    pub row_top: f32,
    pub row_height: f32,
    pub segments: Vec<CompSegment>,
}

/// The one live comp-lane drag. This round freezes `ameui/mod.rs`
/// (which owns the app struct), so the gesture state cannot be a field;
/// the app is driven from the single UI thread, and the slot is cleared
/// on every release/cancel, so a thread-local is equivalent here and
/// cannot leak across app instances any further than an abandoned drag.
thread_local! {
    static COMP_LANE_DRAG: std::cell::RefCell<Option<CompLaneDrag>> =
        const { std::cell::RefCell::new(None) };
}

/// In-flight marker-chip gesture on the arrange canvas: a press on a
/// section chip arms a pending drag; a sub-threshold release (`<= 4px`,
/// the ruler/comp click precedent) keeps the landed cycle-arm tap, and
/// crossing the threshold latches `crossed` so the release retimes the
/// marker instead. `edge` is 0 = move (anchored at `grab_offset`),
/// 1 = resize the start of a ranged marker, 2 = resize its explicit
/// end. `current_*` is the live snapped preview (core untouched until
/// release); a `Cancelled` phase discards the drag with no core write.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ameui) struct MarkerChipDrag {
    pub id: u32,
    pub label: String,
    pub orig_beat: f64,
    pub orig_end_beat: Option<f64>,
    /// The chip's drawn right edge at press: the explicit end when
    /// ranged, otherwise the next marker's beat (or the timeline end).
    pub orig_effective_end: f64,
    pub edge: u8,
    pub grab_offset: f64,
    pub down_x: f64,
    pub down_y: f64,
    pub crossed: bool,
    pub current_beat: f64,
    pub current_end_beat: Option<f64>,
}

/// The one live marker-chip drag; same thread-local rationale as
/// `COMP_LANE_DRAG` above (no new app field), cleared on every
/// release/cancel/Escape.
thread_local! {
    static MARKER_CHIP_DRAG: std::cell::RefCell<Option<MarkerChipDrag>> =
        const { std::cell::RefCell::new(None) };
}

/// Snapped retime target for a marker-chip drag: move shifts the start
/// (and an explicit end by the same delta, preserving length) anchored
/// at the grab offset; the resize edges move only their own end and
/// keep a positive span of at least one snap step. The live preview
/// and the release commit both go through this helper, so the beat
/// the preview names is exactly the beat the release writes.
pub(in crate::ameui) fn marker_chip_target(
    orig_beat: f64,
    orig_end_beat: Option<f64>,
    edge: u8,
    grab_offset: f64,
    cursor_beat: f32,
    step: f32,
) -> (f64, Option<f64>) {
    let step = f64::from(step.max(0.0));
    match (edge, orig_end_beat) {
        (1, Some(end)) => {
            let beat =
                f64::from(snap_beats(cursor_beat, step as f32)).clamp(0.0, (end - step).max(0.0));
            (beat, orig_end_beat)
        }
        (2, Some(_)) => {
            let end = f64::from(snap_beats(cursor_beat, step as f32)).max(orig_beat + step);
            (orig_beat, Some(end))
        }
        _ => {
            let beat =
                f64::from(snap_beats(cursor_beat - grab_offset as f32, step as f32)).max(0.0);
            let end = orig_end_beat.map(|end| beat + (end - orig_beat));
            (beat, end)
        }
    }
}

/// A comp-take row under a canvas point (hit-test result for a press).
struct CompLaneHit {
    track_id: u32,
    clip_id: i32,
    take_id: u32,
    take_index: usize,
    take_start_sample: u64,
    take_end_sample: u64,
    row_top: f32,
    row_height: f32,
}

impl HirariAmeApp {
    pub(in crate::ameui) fn comp_lane_drag(&self) -> Option<CompLaneDrag> {
        COMP_LANE_DRAG.with(|cell| cell.borrow().clone())
    }

    fn set_comp_lane_drag(&mut self, drag: CompLaneDrag) {
        COMP_LANE_DRAG.with(|cell| *cell.borrow_mut() = Some(drag));
    }

    fn clear_comp_lane_drag(&mut self) {
        COMP_LANE_DRAG.with(|cell| *cell.borrow_mut() = None);
    }

    fn take_comp_lane_drag(&mut self) -> Option<CompLaneDrag> {
        COMP_LANE_DRAG.with(|cell| cell.borrow_mut().take())
    }

    fn update_comp_lane_drag(&mut self, current_beat: f32) {
        COMP_LANE_DRAG.with(|cell| {
            if let Some(drag) = cell.borrow_mut().as_mut() {
                drag.current_beat = current_beat;
            }
        });
    }

    /// The comp-take row under a canvas point, if the clip there carries
    /// comp takes and its rows are tall enough to hit-test. Keyed purely
    /// off the attached `clip.comp_takes` (empty when no comp exists for
    /// the clip, so the gesture cannot engage without one), and off
    /// [`arrange_canvas_model`]'s row partition so paint and hit-test
    /// share one geometry.
    fn comp_lane_hit(&self, tracks: &[ArrangeTrack], x: f32, y: f32) -> Option<CompLaneHit> {
        let (track_id, clip_id) = clip_at(tracks, &self.arrange_geometry, x, y)?;
        let lane = tracks.iter().position(|track| track.id == track_id)?;
        let track = &tracks[lane];
        let clip = track.clips.iter().find(|clip| clip.id == clip_id)?;
        if clip.comp_takes.is_empty() {
            return None;
        }
        let (lane_top, lane_height) =
            self.arrange_geometry
                .clip_lane(lane, track.has_mixed_clips(), clip.midi);
        let take_index =
            self.arrange_geometry
                .comp_take_at(lane_top, lane_height, clip.comp_takes.len(), y)?;
        let take = &clip.comp_takes[take_index];
        let rows =
            self.arrange_geometry
                .comp_take_rows(lane_top, lane_height, clip.comp_takes.len());
        let (row_top, row_height) = rows[take_index];
        Some(CompLaneHit {
            track_id,
            clip_id,
            take_id: take.id,
            take_index,
            take_start_sample: take.start_sample,
            take_end_sample: take.end_sample,
            row_top,
            row_height,
        })
    }

    /// Arms a comp-lane swipe drag when the press lands on a comp row
    /// inside the grabbed take's own span (shared by the audio and
    /// MIDI Down arms — batch 422 removed the MIDI exclusion).
    /// Returns true when the drag armed (caller returns handled).
    fn try_arm_comp_lane_drag(
        &mut self,
        tracks: &[ArrangeTrack],
        event: &CanvasPointerEvent,
        track_id: u32,
        clip_id: i32,
        clip: &crate::ui_shared::arrange_model::ArrangeClip,
    ) -> bool {
        if event.modifiers.alt {
            return false;
        }
        let Some(hit) = self
            .comp_lane_hit(tracks, event.x as f32, event.y as f32)
            .filter(|hit| hit.track_id == track_id && hit.clip_id == clip_id)
        else {
            return false;
        };
        let Some(core) = self.core.clone() else {
            return false;
        };
        let press =
            core.beats_to_samples(f64::from(self.arrange_geometry.beat_for_x(event.x as f32)));
        if !(hit.take_end_sample > hit.take_start_sample
            && press >= hit.take_start_sample
            && press < hit.take_end_sample)
        {
            return false;
        }
        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
        let segments = clip
            .comp_takes
            .iter()
            .flat_map(|take| take.segments.iter().copied())
            .collect();
        self.down_mode = LaneDrag::Hold;
        self.set_comp_lane_drag(CompLaneDrag {
            track_id,
            clip_id,
            take_id: hit.take_id,
            take_index: hit.take_index,
            take_start_sample: hit.take_start_sample,
            take_end_sample: hit.take_end_sample,
            anchor_beat: beat,
            current_beat: beat,
            row_top: hit.row_top,
            row_height: hit.row_height,
            segments,
        });
        true
    }

    /// Release commit for a comp-lane drag: a drag commits its
    /// sample-accurate range, a click (within the siblings' 4px click
    /// distance) assigns from the pressed beat to the next segment
    /// boundary — the card's per-segment SWIPE semantics narrowed to the
    /// click point. Checked exactly like the card: one
    /// `swipe_comp_take_region` on success with `COMP SWIPE: TAKE #n
    /// a..b` feedback, engine-checked failure text otherwise. A release
    /// outside the pressed row, an arrange lock (re-checked here, the
    /// press already refuses loudly), or a range the take already owns
    /// commits nothing.
    pub(in crate::ameui) fn commit_comp_lane_drag(
        &mut self,
        drag: CompLaneDrag,
        event: &CanvasPointerEvent,
    ) {
        let release_y = event.y as f32;
        if !(drag.row_top..drag.row_top + drag.row_height).contains(&release_y) {
            return;
        }
        if self.arrange_locked.get() {
            self.status.set("COMP SWIPE: ARRANGE LOCKED".to_owned());
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let range = if self.click_distance(event) <= 4.0 {
            comp_click_range(
                drag.anchor_beat,
                &drag.segments,
                drag.take_start_sample,
                drag.take_end_sample,
                |beat| core.beats_to_samples(beat),
            )
        } else {
            let current = self.arrange_geometry.beat_for_x(event.x as f32);
            comp_drag_range(
                drag.anchor_beat,
                current,
                drag.take_start_sample,
                drag.take_end_sample,
                |beat| core.beats_to_samples(beat),
            )
        };
        let Some((start, end)) = range else {
            return;
        };
        if comp_range_fully_owned(&drag.segments, drag.take_id, start, end) {
            return;
        }
        let crossfade = comp_crossfade_for_range(&drag.segments, start, end);
        if engine_checked(
            core.swipe_comp_take_region(drag.take_id, start, end, crossfade),
            "Comp swipe",
            |msg| self.status.set(msg),
        ) {
            self.status.set(format!(
                "COMP SWIPE: TAKE #{} {}..{}",
                drag.take_id, start, end
            ));
            self.refresh_arrange_state(&core);
        }
    }
}

impl HirariAmeApp {
    pub(in crate::ameui) fn marker_chip_drag(&self) -> Option<MarkerChipDrag> {
        MARKER_CHIP_DRAG.with(|cell| cell.borrow().clone())
    }

    fn set_marker_chip_drag(&mut self, drag: MarkerChipDrag) {
        MARKER_CHIP_DRAG.with(|cell| *cell.borrow_mut() = Some(drag));
    }

    /// Escape-cancel entry point (view layer): dropping the pending
    /// drag cancels it, since the preview never wrote to the core.
    pub(in crate::ameui) fn clear_marker_chip_drag(&mut self) {
        MARKER_CHIP_DRAG.with(|cell| *cell.borrow_mut() = None);
    }

    fn take_marker_chip_drag(&mut self) -> Option<MarkerChipDrag> {
        MARKER_CHIP_DRAG.with(|cell| cell.borrow_mut().take())
    }

    /// Live preview while a chip drag moves: crossing the 4px click
    /// threshold latches the drag (a release back inside the threshold
    /// still retimes, mirroring the ruler pan latch), and the snapped
    /// target is read out in the status line. The core marker table is
    /// untouched until release.
    fn update_marker_chip_drag(&mut self, event: &CanvasPointerEvent) {
        let Some(mut drag) = self.marker_chip_drag() else {
            return;
        };
        if (event.x - drag.down_x).hypot(event.y - drag.down_y) > 4.0 {
            drag.crossed = true;
        }
        if drag.crossed {
            let step = 4.0 / self.arrange_snap_division.get().max(1.0);
            let cursor = self.arrange_geometry.beat_for_x(event.x as f32);
            let (beat, end) = marker_chip_target(
                drag.orig_beat,
                drag.orig_end_beat,
                drag.edge,
                drag.grab_offset,
                cursor,
                step,
            );
            if beat != drag.current_beat || end != drag.current_end_beat {
                drag.current_beat = beat;
                drag.current_end_beat = end;
                self.status.set(match end {
                    Some(end) => format!("MARKER {} {:.2}..{:.2}", drag.label, beat, end),
                    None => format!("MARKER {} @ {:.2}", drag.label, beat),
                });
            }
        }
        self.set_marker_chip_drag(drag);
    }

    /// Release for a marker-chip press. A sub-threshold release is the
    /// landed tap: arm the cycle brace to the next marker's beat
    /// (unchanged semantics — point sections span to the next marker).
    /// A crossed drag commits exactly one `move_marker` (one marker
    /// history entry) at the same snapped target the preview showed;
    /// an arrange lock or an unchanged target commits nothing.
    pub(in crate::ameui) fn commit_marker_chip_drag(
        &mut self,
        drag: MarkerChipDrag,
        event: &CanvasPointerEvent,
    ) {
        let distance = (event.x - drag.down_x).hypot(event.y - drag.down_y);
        if !drag.crossed && distance <= 4.0 {
            let start = drag.orig_beat;
            let end = self
                .markers
                .get()
                .iter()
                .map(|marker| marker.beat)
                .filter(|next| *next > start)
                .fold(f64::INFINITY, f64::min);
            if end.is_finite() {
                if let Some(core) = &self.core {
                    let start_sample = core.beats_to_samples(start);
                    let end_sample = core.beats_to_samples(end);
                    if end_sample > start_sample
                        && core.set_cycle_range(start_sample, end_sample, true)
                    {
                        self.cycle_start_beats.set(start as f32);
                        self.cycle_end_beats.set(end as f32);
                        self.loop_enabled.set(true);
                        self.status.set(format!("SECTION {start}..{end:.1} ARMED"));
                    }
                }
            }
            return;
        }
        if self.arrange_locked.get() {
            self.status.set("MARKER: ARRANGE LOCKED".to_owned());
            return;
        }
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        let cursor = self.arrange_geometry.beat_for_x(event.x as f32);
        let (beat, end) = marker_chip_target(
            drag.orig_beat,
            drag.orig_end_beat,
            drag.edge,
            drag.grab_offset,
            cursor,
            step,
        );
        if beat == drag.orig_beat && end == drag.orig_end_beat {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        if engine_checked(core.move_marker(drag.id, beat, end), "Move marker", |msg| {
            self.status.set(msg)
        }) {
            self.status.set(match end {
                Some(end) => format!("MARKER {} {:.2}..{:.2}", drag.label, beat, end),
                None => format!("MARKER {} @ {:.2}", drag.label, beat),
            });
            self.refresh_arrange_state(&core);
        }
    }
}

impl HirariAmeApp {
    /// Applies a finished Shift-drag marquee in AUTO mode: every point
    /// of the active lane on the press track whose pixel position lies
    /// in the rect joins the selection (piano-marquee geometry: add to
    /// the existing selection, first hit becomes the primary). The rect
    /// reuses `arrange_marquee`, so its live paint, the poll snapshot's
    /// marquee dim, and Escape-cancel all come from the clip-marquee
    /// machinery unchanged; selection is scoped to the press lane's
    /// track because the selection state holds one track
    /// (`auto_track`), mirroring the piano roll's one-track scope.
    fn select_auto_points_in_marquee(&mut self, x1: f64, y1: f64, x2: f64, y2: f64) {
        let (min_x, max_x) = (x1.min(x2), x1.max(x2));
        let (min_y, max_y) = (y1.min(y2), y1.max(y2));
        if self.arrange_geometry.lane_height <= 0.0 {
            return;
        }
        let track_row = (((y1 - f64::from(self.arrange_geometry.ruler_height))
            / f64::from(self.arrange_geometry.lane_height))
        .floor()
        .max(0.0)) as usize;
        let tracks = visible_arrange_tracks(self.tracks.get());
        let Some(track) = tracks.get(track_row) else {
            return;
        };
        let lane = self.auto_lane.get();
        let empty_points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = Vec::new();
        let points: &[crate::ui_shared::arrange_model::AutomationPoint] = match lane {
            0 => &track.volume_automation,
            1 => &track.pan_automation,
            plugin_lane => track
                .plugin_automation
                .get((plugin_lane - 2) as usize)
                .map(|lane| lane.points.as_slice())
                .unwrap_or(&empty_points),
        };
        let (min_value, max_value) = match lane {
            0 => (0.0_f32, 2.0_f32),
            1 => (-1.0_f32, 1.0_f32),
            _ => (0.0_f32, 1.0_f32),
        };
        let span = max_value - min_value;
        let lane_top = self.arrange_geometry.y_for_lane(track_row);
        let inner = (self.arrange_geometry.lane_height - 8.0).max(4.0);
        let hits: Vec<usize> = points
            .iter()
            .enumerate()
            .filter_map(|(index, point)| {
                let px = f64::from(self.arrange_geometry.x_for_beat(point.beat));
                let py =
                    f64::from(lane_top + 4.0 + inner * (1.0 - (point.value - min_value) / span));
                (min_x <= px && px <= max_x && min_y <= py && py <= max_y).then_some(index)
            })
            .collect();
        if hits.is_empty() {
            // An empty marquee preserves the current selection (the
            // piano/clip marquee behaviour).
            let count = effective_auto_points(self.auto_point.get(), &self.auto_points.get()).len();
            self.status.set(format!("{count} POINTS SELECTED"));
            return;
        }
        let mut effective = if self.auto_track.get() == track.id {
            effective_auto_points(self.auto_point.get(), &self.auto_points.get())
        } else {
            Vec::new()
        };
        effective.extend(hits.iter().copied());
        effective.sort_unstable();
        effective.dedup();
        let primary = hits[0];
        self.auto_points.set(
            effective
                .iter()
                .copied()
                .filter(|index| *index != primary)
                .collect(),
        );
        self.auto_point.set(Some(primary));
        self.auto_track.set(track.id);
        self.status
            .set(format!("{} POINTS SELECTED", effective.len()));
    }
}

impl HirariAmeApp {
    /// True while any gesture-scoped arrange-canvas state is armed:
    /// ruler pan/seek (`panning`/`seeking`, including every clip-drag
    /// sub-state hung off `seeking`), the Shift marquee, automation
    /// and arranger-lane drags, the warp/hitpoint working set, and
    /// the thread-local comp-lane swipe and marker-chip drag.
    /// Instantaneous Downs (tool clicks, header toggles) arm none of
    /// these. Used to expire a stale gesture-owner claim (round-28
    /// P3-5) once the gesture it guarded is gone.
    fn arrange_gesture_active(&self) -> bool {
        self.seeking
            || self.panning
            || self.arrange_marquee.is_some()
            || self.auto_edit.is_some()
            || self.arranger_lane_drag.is_some()
            || self.marker_chip_drag().is_some()
            || self.comp_lane_drag().is_some()
            || self.warp_working.is_some()
            || self.move_clip.is_some()
            || self.trim_clip.is_some()
            || self.slip_clip.is_some()
            || self.clip_fade_drag.is_some()
            || self.clip_gain_drag.is_some()
    }

    pub(in crate::ameui) fn canvas_pointer_event_impl(
        &mut self,
        canvas_id: &str,
        event: CanvasPointerEvent,
    ) -> bool {
        if canvas_id == "arrange_overview" {
            return self.on_arrange_overview_pointer(event);
        }
        if canvas_id == "eq_dock" {
            return self.on_eq_dock_pointer(event);
        }
        if canvas_id == "tempo_graph" {
            return self.on_tempo_graph_pointer(event);
        }
        if canvas_id == "mixer_dock" {
            self.on_mixer_pointer(event)
        } else {
            if canvas_id == "piano" {
                // The piano handler never inspects the button, so a
                // secondary press would otherwise add/move notes. Reject
                // it here (the framework then queries the canvas
                // context menu, which is empty for the piano roll).
                if event.button == Some(ame_ui::event::PointerButton::Secondary) {
                    return false;
                }
                return self.on_piano_pointer(event);
            }
            if canvas_id == "notation" {
                // Score editing (round-13 F6, bounded v1) rides the
                // piano roll's own gesture state and committer (see
                // `on_notation_pointer` in draw_notation.rs; no new
                // gesture-state type lives here). Secondary presses
                // never engage it, like the piano roll above.
                if event.button == Some(ame_ui::event::PointerButton::Secondary) {
                    return false;
                }
                return self.on_notation_pointer(event);
            }
            if canvas_id != "arrange" {
                return false;
            }
            // Right-clicks are not arrange gestures: no tool branch
            // below handles Secondary (the overview guard likewise
            // accepts only None|Primary), so reject here at the
            // arrange entry instead of letting a secondary press
            // fall into the warp/hitpoint or seek arms.
            if event.button == Some(ame_ui::event::PointerButton::Secondary) {
                return false;
            }
            // Hover highlight: track header / clip under the idle pointer,
            // cleared on Leave. Return true only when the hover changed so
            // the window repaints without stealing active drag gestures.
            let mut hover_changed = false;
            if matches!(
                event.phase,
                CanvasPointerPhase::Enter | CanvasPointerPhase::Moved | CanvasPointerPhase::Leave
            ) && !self.seeking
                && self.arrange_active_pointer_id.is_none()
                && event.button.is_none()
            {
                let (next_track, next_clip, next_marker, next_auto, next_handle, next_section) =
                    if event.phase == CanvasPointerPhase::Leave {
                        (
                            0u32,
                            (0u32, 0i32),
                            0u32,
                            (0u32, 0u32),
                            (0u32, 0i32, 0u8),
                            0u32,
                        )
                    } else {
                        let geometry = self.arrange_geometry;
                        let marker_hover = if (event.y as f32) < geometry.ruler_height - 14.0
                            && (event.x as f32) >= geometry.header_width
                        {
                            let beat = geometry.beat_for_x(event.x as f32);
                            let mut chip_markers = self.markers.get();
                            chip_markers.sort_by(|a, b| {
                                a.beat
                                    .partial_cmp(&b.beat)
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            });
                            let timeline_end = f64::from(self.timeline_end_beats.get());
                            chip_markers
                                .iter()
                                .enumerate()
                                .find_map(|(index, marker)| {
                                    if marker.beat < 0.0 {
                                        return None;
                                    }
                                    let end = marker.end_beat.unwrap_or_else(|| {
                                        chip_markers
                                            .get(index + 1)
                                            .map(|next| next.beat)
                                            .unwrap_or(timeline_end)
                                    });
                                    (f64::from(beat) >= marker.beat && f64::from(beat) < end)
                                        .then_some(marker.id)
                                })
                                .unwrap_or(0)
                        } else {
                            0
                        };
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let auto_hover = if self.auto_mode.get()
                            && geometry.lane_height > 0.0
                            && (event.y as f32) >= geometry.ruler_height
                            && (event.x as f32) >= geometry.header_width
                        {
                            let lane_index = ((event.y as f32 - geometry.ruler_height)
                                / geometry.lane_height)
                                as usize;
                            tracks.get(lane_index).map_or((0u32, 0u32), |track| {
                                let lane = self.auto_lane.get();
                                let empty = Vec::new();
                                let points = match lane {
                                    0 => &track.volume_automation,
                                    1 => &track.pan_automation,
                                    lane_index => track
                                        .plugin_automation
                                        .get((lane_index - 2) as usize)
                                        .map(|lane| &lane.points)
                                        .unwrap_or(&empty),
                                };
                                let lane_top = geometry.ruler_height
                                    + lane_index as f32 * geometry.lane_height;
                                let inner = (geometry.lane_height - 8.0).max(4.0);
                                let (min_value, max_value) = match lane {
                                    0 => (0.0_f32, 2.0_f32),
                                    1 => (-1.0_f32, 1.0_f32),
                                    _ => (0.0_f32, 1.0_f32),
                                };
                                let span = (max_value - min_value).max(f32::EPSILON);
                                points
                                    .iter()
                                    .enumerate()
                                    .find(|(_, point)| {
                                        let x = f64::from(geometry.x_for_beat(point.beat));
                                        let y = f64::from(
                                            lane_top
                                                + 4.0
                                                + inner * (1.0 - (point.value - min_value) / span),
                                        );
                                        (x - event.x).abs() <= 7.0 && (y - event.y).abs() <= 6.0
                                    })
                                    .map(|(index, _)| (track.id, index as u32 + 1))
                                    .unwrap_or((0u32, 0u32))
                            })
                        } else {
                            (0u32, 0u32)
                        };
                        let section_hover = if (event.y as f32) >= geometry.ruler_height - 6.0
                            && (event.y as f32) < geometry.ruler_height
                            && (event.x as f32) >= geometry.header_width
                        {
                            let beat = geometry.beat_for_x(event.x as f32);
                            self.arranger_sections
                                .get()
                                .into_iter()
                                .find(|section| {
                                    f64::from(beat) >= f64::from(section.start_beat)
                                        && f64::from(beat) < f64::from(section.end_beat)
                                })
                                .map(|section| section.id)
                                .unwrap_or(0)
                        } else {
                            0
                        };
                        let lane = if geometry.lane_height > 0.0
                            && (event.y as f32) >= geometry.ruler_height
                        {
                            Some(
                                ((event.y as f32 - geometry.ruler_height) / geometry.lane_height)
                                    .floor() as usize,
                            )
                        } else {
                            None
                        };
                        if (event.y as f32) >= geometry.ruler_height
                            && (event.x as f32) < geometry.header_width
                        {
                            (
                                lane.and_then(|index| tracks.get(index))
                                    .map(|track| track.id)
                                    .unwrap_or(0),
                                (0u32, 0i32),
                                marker_hover,
                                auto_hover,
                                (0u32, 0i32, 0u8),
                                section_hover,
                            )
                        } else if let Some((track_id, clip_id)) =
                            clip_at(&tracks, &geometry, event.x as f32, event.y as f32)
                        {
                            let handle = if !self.auto_mode.get() && !self.arrange_locked.get() {
                                let selected_primary = self.selected_clip.get();
                                let selected_extra = self.selected_clips.get();
                                let track = tracks.iter().find(|track| track.id == track_id);
                                let clip = track.and_then(|track| {
                                    track.clips.iter().find(|clip| clip.id == clip_id)
                                });
                                let selected = selected_primary == Some((track_id, clip_id))
                                    || selected_extra.contains(&(track_id, clip_id))
                                    || (selected_primary.is_none()
                                        && selected_extra.is_empty()
                                        && self.auto_track.get() == track_id);
                                match (track, clip) {
                                    (Some(track), Some(clip))
                                        if selected
                                            && matches!(track.kind.as_str(), "Audio" | "Vocal") =>
                                    {
                                        let lane_index = ((event.y as f32 - geometry.ruler_height)
                                            / geometry.lane_height)
                                            .floor()
                                            .max(0.0)
                                            as usize;
                                        let (lane_top, lane_height) = geometry.clip_lane(
                                            lane_index,
                                            track.has_mixed_clips(),
                                            clip.midi,
                                        );
                                        if let Some(edge) = clip_fade_handle_at(
                                            &geometry,
                                            lane_top,
                                            lane_height,
                                            clip,
                                            event.x as f32,
                                            event.y as f32,
                                        ) {
                                            (
                                                track_id,
                                                clip_id,
                                                match edge {
                                                    ClipFadeEdge::In => 1u8,
                                                    ClipFadeEdge::Out => 2u8,
                                                },
                                            )
                                        } else if clip_gain_handle_at(
                                            &geometry,
                                            lane_top,
                                            lane_height,
                                            clip,
                                            event.x as f32,
                                            event.y as f32,
                                        ) {
                                            (track_id, clip_id, 3u8)
                                        } else {
                                            (0u32, 0i32, 0u8)
                                        }
                                    }
                                    _ => (0u32, 0i32, 0u8),
                                }
                            } else {
                                (0u32, 0i32, 0u8)
                            };
                            (
                                0u32,
                                (track_id, clip_id),
                                0u32,
                                (0u32, 0u32),
                                handle,
                                section_hover,
                            )
                        } else {
                            (
                                0u32,
                                (0u32, 0i32),
                                marker_hover,
                                auto_hover,
                                (0u32, 0i32, 0u8),
                                section_hover,
                            )
                        }
                    };
                if next_track != self.arrange_hover_track.get() {
                    self.arrange_hover_track.set(next_track);
                    hover_changed = true;
                }
                if next_clip != self.arrange_hover_clip.get() {
                    self.arrange_hover_clip.set(next_clip);
                    hover_changed = true;
                }
                if next_marker != self.arrange_hover_marker.get() {
                    self.arrange_hover_marker.set(next_marker);
                    hover_changed = true;
                }
                if next_auto != self.arrange_hover_auto.get() {
                    self.arrange_hover_auto.set(next_auto);
                    hover_changed = true;
                }
                if next_handle != self.arrange_hover_handle.get() {
                    self.arrange_hover_handle.set(next_handle);
                    hover_changed = true;
                }
                if next_section != self.arrange_hover_section.get() {
                    self.arrange_hover_section.set(next_section);
                    hover_changed = true;
                }
            }
            if matches!(
                event.phase,
                CanvasPointerPhase::Enter | CanvasPointerPhase::Leave
            ) {
                return hover_changed;
            }
            // Gesture ownership (round-28 P3-5): the first Down claims
            // the gesture for its `pointer_id`; while that claim stands
            // and a gesture is still armed, events from any other
            // tracked pointer are ignored wholesale — a second touch
            // Down must not overwrite `down_x`/`pan_last_x` or reset
            // `panning_crossed`, its Up must not seek/release the
            // owner's pan, and its chip Down must not arm a cycle
            // under a live pan. `pointer_id: None` (mouse) always
            // passes as the legacy single-pointer owner. A claim whose
            // gesture is no longer armed (instantaneous tool click,
            // shift-click toggle, Escape-cancel in the view layer)
            // expires here so it can never wedge a later pointer.
            if self.arrange_active_pointer_id.is_some() && !self.arrange_gesture_active() {
                self.arrange_active_pointer_id = None;
            }
            if let Some(active) = self.arrange_active_pointer_id {
                if matches!(event.pointer_id, Some(id) if active != Some(id)) {
                    return false;
                }
            }
            match event.phase {
                CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => hover_changed,
                CanvasPointerPhase::Down => {
                    self.arrange_active_pointer_id = Some(event.pointer_id);
                    self.arrange_hover_clip.set((0, 0));
                    self.arrange_hover_track.set(0);
                    self.arrange_hover_marker.set(0);
                    self.arrange_hover_auto.set((0, 0));
                    self.arrange_hover_handle.set((0, 0, 0));
                    self.arrange_hover_section.set(0);
                    let tool = self.arrange_tool.get();
                    if tool == 8
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        // Warp tool: clips with warp markers edit
                        // those; clips without any fall back to
                        // hitpoint editing inside `warp_down`.
                        if self.warp_down(event.x, event.y) {
                            return true;
                        }
                    }
                    if tool == 2
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        if let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        ) {
                            if clip_id > 0 {
                                if let Some(core) = self.core.clone() {
                                    let beat =
                                        f64::from(self.arrange_geometry.beat_for_x(event.x as f32));
                                    if core.split_region(track_id, clip_id as u32, beat) {
                                        self.selected_clip.set(Some((track_id, clip_id)));
                                        self.status.set(format!("CLIP SPLIT AT {beat:.2} BEATS"));
                                        self.refresh_arrange_state(&core);
                                    }
                                }
                            }
                        }
                        return true;
                    }
                    if tool == 1
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let lane_index = ((event.y as f32 - self.arrange_geometry.ruler_height)
                            / self.arrange_geometry.lane_height.max(1.0))
                        .floor() as usize;
                        let Some(track) = tracks.get(lane_index) else {
                            return true;
                        };
                        let Some(pitch) = self.arrange_geometry.midi_pencil_pitch(
                            lane_index,
                            track,
                            event.y as f32,
                        ) else {
                            self.status.set(
                                if track.accepts_midi_notes() {
                                    "DRAW ON THE MIDI ROW"
                                } else {
                                    "CHOOSE A MIDI OR INSTRUMENT TRACK"
                                }
                                .to_owned(),
                            );
                            return true;
                        };
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        let snap = 4.0 / self.arrange_snap_division.get().max(1.0);
                        let raw_beat = self.arrange_geometry.beat_for_x(event.x as f32).max(0.0);
                        let beat = (raw_beat / snap).floor() * snap;
                        let note_length = f64::from(snap.max(0.0625));
                        let start = core.beats_to_samples(f64::from(beat));
                        let end = core.beats_to_samples(f64::from(beat) + note_length);
                        let result = core.set_midi_note_checked(
                            track.id,
                            pitch,
                            96,
                            start,
                            end.saturating_sub(start),
                        );
                        match result {
                            MidiNoteUpsertResult::Accepted => {
                                self.status
                                    .set(format!("MIDI NOTE ADDED · {pitch} · {beat:.2}"));
                            }
                            MidiNoteUpsertResult::Unchanged => {
                                self.status
                                    .set(format!("MIDI NOTE UNCHANGED · {pitch} · {beat:.2}"));
                            }
                            MidiNoteUpsertResult::Rejected => {
                                self.status
                                    .set(format!("MIDI NOTE REJECTED · {pitch} · {beat:.2}"));
                                return true;
                            }
                        }
                        self.piano_track.set(track.id);
                        self.selected_clip.set(None);
                        self.refresh_arrange_state(&core);
                        return true;
                    }
                    // Mute tool: click a clip to flip its region mute (the
                    // click-solo of arrangement editing; one undo entry per
                    // toggle like the inspector).
                    if tool == 6
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        )
                        .filter(|(_, clip_id)| *clip_id > 0) else {
                            return true;
                        };
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let muted = tracks
                            .iter()
                            .find(|track| track.id == track_id)
                            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                            .map(|clip| clip.muted)
                            .unwrap_or(false);
                        core.begin_undo_transaction(if muted {
                            "Unmute Clips"
                        } else {
                            "Mute Clips"
                        });
                        let applied = core.set_region_muted(track_id, clip_id as u32, !muted);
                        if applied {
                            let ended =
                                end_undo_checked(&core, "Clip mute", |msg| self.status.set(msg));
                            self.refresh_arrange_state(&core);
                            if ended {
                                self.selected_clip.set(Some((track_id, clip_id)));
                                self.status.set(if muted {
                                    "CLIP UNMUTED".to_owned()
                                } else {
                                    "CLIP MUTED".to_owned()
                                });
                            }
                        } else {
                            self.status.set("CLIP MUTE REJECTED".to_owned());
                            abort_undo_checked(&core, "Clip mute", |_| {
                                let current = self.status.get();
                                self.status.set(format!("{current} · UNDO ABORT FAILED"));
                            });
                        }
                        return true;
                    }
                    // Lock tool: click a clip to flip its region lock. The
                    // engine itself refuses every edit on a locked clip
                    // (move, trim, delete, scalar edits already checked; the
                    // move/delete hosts were closed this round), so the seal
                    // is enforced where the audio lives, not just in this UI.
                    if tool == 7
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        )
                        .filter(|(_, clip_id)| *clip_id > 0) else {
                            return true;
                        };
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        let locked = tracks
                            .iter()
                            .find(|track| track.id == track_id)
                            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                            .map(|clip| clip.locked)
                            .unwrap_or(false);
                        let applied = core.set_region_locked(track_id, clip_id as u32, !locked);
                        if applied {
                            self.selected_clip.set(Some((track_id, clip_id)));
                            self.status.set(if locked {
                                "CLIP UNLOCKED".to_owned()
                            } else {
                                "CLIP LOCKED".to_owned()
                            });
                            self.refresh_arrange_state(&core);
                        } else {
                            self.status.set("CLIP LOCK REJECTED".to_owned());
                        }
                        return true;
                    }
                    if matches!(tool, 3 | 4)
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        )
                        .filter(|(_, clip_id)| tool == 3 || *clip_id > 0) else {
                            return true;
                        };
                        let Some(core) = self.core.clone() else {
                            return true;
                        };
                        if tool == 3 {
                            let beat = f64::from(
                                self.arrange_geometry.beat_for_x(event.x as f32).max(0.0),
                            );
                            if clip_id < 0 {
                                self.duplicate_midi_clip(&core, &tracks, track_id, clip_id);
                                return true;
                            }
                            let duplicate_id =
                                core.duplicate_region(track_id, clip_id as u32, beat);
                            if duplicate_id != 0 {
                                self.selected_clip
                                    .set(Some((track_id, duplicate_id as i32)));
                                self.status.set(format!("CLIP DUPLICATED AT {beat:.2}"));
                                self.refresh_arrange_state(&core);
                            }
                            return true;
                        }
                        let source = self.sync_link_source.get();
                        if source.is_none() {
                            self.sync_link_source.set(Some((track_id, clip_id as u32)));
                            self.status.set("SELECT A SECOND CLIP TO LINK".to_owned());
                            return true;
                        }
                        let (source_track, source_region) = source.unwrap_or_default();
                        self.sync_link_source.set(None);
                        if (source_track, source_region) == (track_id, clip_id as u32) {
                            self.status.set("LINK CANCELLED".to_owned());
                            return true;
                        }
                        let existing_group = tracks
                            .iter()
                            .find(|track| track.id == source_track)
                            .and_then(|track| {
                                track
                                    .clips
                                    .iter()
                                    .find(|clip| clip.id == source_region as i32)
                            })
                            .map(|clip| clip.sync_group)
                            .unwrap_or(0);
                        let group = if existing_group == 0 {
                            tracks
                                .iter()
                                .flat_map(|track| track.clips.iter())
                                .map(|clip| clip.sync_group)
                                .max()
                                .unwrap_or(0)
                                .saturating_add(1)
                                .max(1)
                        } else {
                            existing_group
                        };
                        if core.set_region_sync_group(source_track, source_region, group)
                            && core.set_region_sync_group(track_id, clip_id as u32, group)
                        {
                            self.status.set("CLIPS LINKED".to_owned());
                            self.refresh_arrange_state(&core);
                        } else {
                            self.status.set("CLIP LINK FAILED".to_owned());
                        }
                        return true;
                    }
                    // Double-click splits the clip under the cursor at the
                    // click beat (the landed click_count makes the second
                    // press reliable instead of arming a move/seek).
                    if event.click_count >= 2
                        && (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        if let Some((track_id, clip_id)) = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        ) {
                            if clip_id < 0 {
                                self.selected_midi_onsets.set(
                                    tracks
                                        .iter()
                                        .find(|track| track.id == track_id)
                                        .and_then(|track| {
                                            track.clips.iter().find(|clip| clip.id == clip_id)
                                        })
                                        .and_then(|clip| clip.midi_onsets),
                                );
                                self.selected_clip.set(Some((track_id, clip_id)));
                                self.piano_track.set(track_id);
                                return true;
                            }
                            if let Some(core) = self.core.clone() {
                                let beat =
                                    f64::from(self.arrange_geometry.beat_for_x(event.x as f32));
                                if core.split_region(track_id, clip_id as u32, beat) {
                                    self.selected_clip.set(Some((track_id, clip_id)));
                                    self.status.set(format!("CLIP SPLIT AT {beat:.2} BEATS"));
                                    self.refresh_arrange_state(&core);
                                }
                            }
                            return true;
                        }
                    }
                    // The header controls are drawn directly into the timeline
                    // canvas, so route their hit targets to the same engine
                    // actions as the mixer channel strip.
                    if (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) < self.arrange_geometry.header_width
                        && self.arrange_geometry.lane_height > 0.0
                    {
                        let lane = ((event.y as f32 - self.arrange_geometry.ruler_height)
                            / self.arrange_geometry.lane_height)
                            .floor() as usize;
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        if let Some(track) = tracks.get(lane) {
                            let lane_y = f64::from(self.arrange_geometry.y_for_lane(lane));
                            let control = (0..3).find(|&index| {
                                let (left, top, size) =
                                    self.arrange_geometry.track_control_rect(index);
                                (left..left + size).contains(&event.x)
                                    && (lane_y + top..lane_y + top + size).contains(&event.y)
                            });
                            if let Some(core) = self.core.clone() {
                                match control {
                                    Some(0) => core.set_mute(track.id, !track.muted),
                                    Some(1) => core.set_solo(track.id, !track.solo),
                                    Some(2) => {
                                        let _ = core.set_track_armed(track.id, !track.record_armed);
                                    }
                                    _ => {
                                        self.piano_track.set(track.id);
                                        self.selected_clip.set(None);
                                        return true;
                                    }
                                }
                                self.refresh_arrange_state(&core);
                            }
                            return true;
                        }
                    }
                    // The arranger lane lives in the ruler band's bottom
                    // half (18..ruler). Press on a segment to move/resize
                    // it, press on empty lane to draw a new one, double
                    // press to delete. Commits are atomic upserts through
                    // the engine (overlaps refuse with a status line).
                    let lane_top = self.arrange_geometry.ruler_height - 14.0;
                    if (event.y as f32) >= lane_top
                        && (event.y as f32) < self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                    {
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        let edge_beats =
                            3.0 / f64::from(self.arrange_geometry.px_per_beat.max(1.0));
                        let sections = self.arranger_sections.get();
                        if event.click_count >= 2 {
                            if let Some(hit) = sections.iter().find(|section| {
                                f64::from(beat) >= f64::from(section.start_beat)
                                    && f64::from(beat) < f64::from(section.end_beat)
                            }) {
                                if let Some(core) = &self.core {
                                    if core.delete_arranger_section(hit.id) {
                                        self.status.set(format!("SECTION {} DELETED", hit.name));
                                        self.refresh_arrange_state(core);
                                    }
                                }
                            }
                            return true;
                        }
                        let hit = sections.iter().find(|section| {
                            f64::from(beat) >= f64::from(section.start_beat)
                                && f64::from(beat) < f64::from(section.end_beat)
                        });
                        if let Some(section) = hit {
                            let edge = if f64::from(beat) - f64::from(section.start_beat)
                                <= edge_beats
                            {
                                1u8
                            } else if f64::from(section.end_beat) - f64::from(beat) <= edge_beats {
                                2u8
                            } else {
                                0u8
                            };
                            self.arranger_lane_drag = Some(ArrangerLaneDrag {
                                id: section.id,
                                name: section.name.clone(),
                                edge,
                                start_beat: section.start_beat,
                                end_beat: section.end_beat,
                                grab_offset: (beat - section.start_beat) as f32,
                            });
                            return true;
                        }
                        // Empty lane: start drawing a new segment.
                        self.arranger_lane_drag = Some(ArrangerLaneDrag {
                            id: 0,
                            name: String::new(),
                            edge: 2,
                            start_beat: beat,
                            end_beat: beat,
                            grab_offset: 0.0,
                        });
                        return true;
                    }
                    if (event.y as f32) < self.arrange_geometry.ruler_height {
                        // The section chips sit in the ruler band. A tap
                        // on one keeps the landed behavior (the release
                        // arms the cycle brace to that section so the SEC
                        // tools and loop transport act on it); crossing
                        // the 4px click threshold turns the press into a
                        // chip drag that retimes (interior) or resizes
                        // (explicit edges of a ranged marker) on release.
                        // A press between chips still pans (slice 4). The
                        // hit spans mirror the drawn chips: an explicit
                        // end when ranged, otherwise to the next marker.
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        let mut chip_markers = self.markers.get();
                        chip_markers.sort_by(|a, b| {
                            a.beat
                                .partial_cmp(&b.beat)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        });
                        let timeline_end = f64::from(self.timeline_end_beats.get());
                        let chip_hit =
                            chip_markers.iter().enumerate().find_map(|(index, marker)| {
                                if marker.beat < 0.0 {
                                    return None;
                                }
                                let end = marker.end_beat.unwrap_or_else(|| {
                                    chip_markers
                                        .get(index + 1)
                                        .map(|next| next.beat)
                                        .unwrap_or(timeline_end)
                                });
                                (f64::from(beat) >= marker.beat && f64::from(beat) < end)
                                    .then(|| (marker.clone(), end))
                            });
                        if let Some((marker, effective_end)) = chip_hit {
                            let edge_beats =
                                3.0 / f64::from(self.arrange_geometry.px_per_beat.max(1.0));
                            let press = f64::from(beat);
                            let edge =
                                if marker.end_beat.is_some() && press - marker.beat <= edge_beats {
                                    1u8
                                } else if marker.end_beat.is_some()
                                    && effective_end - press <= edge_beats
                                {
                                    2u8
                                } else {
                                    0u8
                                };
                            self.set_marker_chip_drag(MarkerChipDrag {
                                id: marker.id,
                                label: marker.label.clone(),
                                orig_beat: marker.beat,
                                orig_end_beat: marker.end_beat,
                                orig_effective_end: effective_end,
                                edge,
                                grab_offset: press - marker.beat,
                                down_x: event.x,
                                down_y: event.y,
                                crossed: false,
                                current_beat: marker.beat,
                                current_end_beat: marker.end_beat,
                            });
                            return true;
                        }
                        // Ruler click seeks; ruler drag pans (slice 4).
                        // The cycle brace is edited on the TimelineView
                        // ruler. Record the press point so the release
                        // can tell a click (seek to the pressed beat,
                        // the lane-Seek precedent) from a pan drag; the
                        // pan itself is deferred until the click
                        // threshold is crossed (see the Moved arm).
                        self.panning = true;
                        self.panning_crossed = false;
                        self.pan_last_x = event.x;
                        self.down_x = event.x;
                        self.down_y = event.y;
                        true
                    } else if (event.y as f32) >= self.arrange_geometry.ruler_height
                        && (event.x as f32) >= self.arrange_geometry.header_width
                        && self.auto_mode.get()
                    {
                        // Automation mode: press near a point to move it,
                        // elsewhere on the lane to add one (parity).
                        if event.modifiers.shift {
                            // Shift-drag marquees automation points
                            // (selection only, so it works under the
                            // arrange lock like the piano marquee). The
                            // shared arrange marquee slot drives the
                            // live rect paint and the poll repaint dim;
                            // the release routes here by `auto_mode`.
                            self.arrange_marquee = Some((event.x, event.y, event.x, event.y));
                            return true;
                        }
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        let lane_index = ((event.y as f32 - self.arrange_geometry.ruler_height)
                            / self.arrange_geometry.lane_height)
                            as usize;
                        let lane = self.auto_lane.get();
                        let mut found: Option<AutoEdit> = None;
                        if let Some(track) = tracks.get(lane_index) {
                            // Lanes 2+ are the track's persisted
                            // plugin-parameter lanes, edited in a 0..1
                            // normalized window like the mixer page.
                            let empty_points: Vec<
                                crate::ui_shared::arrange_model::AutomationPoint,
                            > = Vec::new();
                            let points: &[crate::ui_shared::arrange_model::AutomationPoint] =
                                match lane {
                                    0 => &track.volume_automation,
                                    1 => &track.pan_automation,
                                    lane_index => track
                                        .plugin_automation
                                        .get((lane_index - 2) as usize)
                                        .map(|lane| lane.points.as_slice())
                                        .unwrap_or(&empty_points),
                                };
                            let local_y = event.y as f32;
                            let lane_top = self.arrange_geometry.ruler_height
                                + lane_index as f32 * self.arrange_geometry.lane_height;
                            let inner = (self.arrange_geometry.lane_height - 8.0).max(4.0);
                            let (min_value, max_value) = match lane {
                                0 => (0.0_f32, 2.0_f32),
                                1 => (-1.0_f32, 1.0_f32),
                                _ => (0.0_f32, 1.0_f32),
                            };
                            let span = max_value - min_value;
                            let nearest = points.iter().enumerate().min_by(|(_, a), (_, b)| {
                                let da = ((a.beat
                                    - self.arrange_geometry.beat_for_x(event.x as f32))
                                    * self.arrange_geometry.px_per_beat)
                                    .abs();
                                let db = ((b.beat
                                    - self.arrange_geometry.beat_for_x(event.x as f32))
                                    * self.arrange_geometry.px_per_beat)
                                    .abs();
                                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                            });
                            if let Some((point_index, point)) = nearest {
                                let py = lane_top
                                    + 4.0
                                    + inner * (1.0 - (point.value - min_value) / span);
                                if (py - local_y).abs() <= 6.0 {
                                    // A press on a point inside a
                                    // multi-selection drags the whole
                                    // group; any other plain press resets
                                    // to single-point (piano precedent).
                                    let effective = if self.auto_track.get() == track.id {
                                        effective_auto_points(
                                            self.auto_point.get(),
                                            &self.auto_points.get(),
                                        )
                                    } else {
                                        Vec::new()
                                    };
                                    let group_drag =
                                        effective.len() > 1 && effective.contains(&point_index);
                                    let others = if group_drag {
                                        effective
                                            .iter()
                                            .copied()
                                            .filter(|index| *index != point_index)
                                            .filter_map(|index| {
                                                points
                                                    .get(index)
                                                    .map(|other| (index, other.beat, other.value))
                                            })
                                            .collect()
                                    } else {
                                        Vec::new()
                                    };
                                    if group_drag {
                                        self.auto_points.set(
                                            effective
                                                .iter()
                                                .copied()
                                                .filter(|index| *index != point_index)
                                                .collect(),
                                        );
                                    } else {
                                        self.auto_points.set(Vec::new());
                                    }
                                    found = Some(AutoEdit {
                                        track_id: track.id,
                                        lane,
                                        point_index: Some(point_index),
                                        down_x: event.x,
                                        down_y: event.y,
                                        orig_beat: point.beat,
                                        orig_value: point.value,
                                        delta_beats: 0.0,
                                        delta_value: 0.0,
                                        others,
                                    });
                                    self.auto_point.set(Some(point_index));
                                    self.auto_track.set(track.id);
                                }
                            }
                            if found.is_none() {
                                let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                                let value =
                                    min_value + span * (1.0 - ((local_y - lane_top - 4.0) / inner));
                                self.auto_track.set(track.id);
                                found = Some(AutoEdit {
                                    track_id: track.id,
                                    lane,
                                    point_index: None,
                                    down_x: event.x,
                                    down_y: event.y,
                                    orig_beat: beat,
                                    orig_value: value.clamp(min_value, max_value),
                                    delta_beats: 0.0,
                                    delta_value: 0.0,
                                    others: Vec::new(),
                                });
                            }
                        }
                        if let Some(edit) = found {
                            self.auto_edit = Some(edit);
                            return true;
                        }
                        return false;
                    } else {
                        // Provisional until the click threshold is crossed:
                        // a clip press selects immediately (parity) and
                        // arms a move; empty space arms a seek.
                        self.seeking = true;
                        self.down_x = event.x;
                        self.down_y = event.y;
                        let tracks = visible_arrange_tracks(self.tracks.get());
                        self.down_clip = clip_at(
                            &tracks,
                            &self.arrange_geometry,
                            event.x as f32,
                            event.y as f32,
                        );
                        match self.down_clip {
                            Some((track_id, clip_id)) => {
                                let previous_selection = self.selected_clip.get();
                                let handles_visible = previous_selection
                                    == Some((track_id, clip_id))
                                    || (previous_selection.is_none()
                                        && self.piano_track.get() == track_id);
                                let track = tracks.iter().find(|track| track.id == track_id);
                                let clip = track.and_then(|track| {
                                    track.clips.iter().find(|clip| clip.id == clip_id)
                                });
                                if event.modifiers.shift {
                                    // Shift-click toggles this clip in the
                                    // multi-selection; no drag is armed.
                                    let key = (track_id, clip_id);
                                    let mut effective = self.selected_clips.get();
                                    if let Some(primary) = self.selected_clip.get() {
                                        if !effective.contains(&primary) {
                                            effective.push(primary);
                                        }
                                    }
                                    let toggled_on = if effective.contains(&key) {
                                        effective.retain(|candidate| *candidate != key);
                                        false
                                    } else {
                                        effective.push(key);
                                        true
                                    };
                                    let mut ordered: Vec<(u32, i32)> = Vec::new();
                                    for candidate_track in &tracks {
                                        for candidate_clip in &candidate_track.clips {
                                            let candidate = (candidate_track.id, candidate_clip.id);
                                            if effective.contains(&candidate) {
                                                ordered.push(candidate);
                                            }
                                        }
                                    }
                                    let primary = if toggled_on {
                                        Some(key)
                                    } else {
                                        ordered.first().copied()
                                    };
                                    let count = ordered.len();
                                    self.selected_clips.set(ordered);
                                    self.selected_clip.set(primary);
                                    let primary_clip = primary.and_then(|(pt, pc)| {
                                        tracks.iter().find(|track| track.id == pt).and_then(
                                            |track| track.clips.iter().find(|clip| clip.id == pc),
                                        )
                                    });
                                    self.selected_midi_onsets
                                        .set(primary_clip.and_then(|clip| clip.midi_onsets));
                                    if primary_clip.is_some_and(|clip| clip.midi) {
                                        if let Some((pt, _)) = primary {
                                            self.piano_track.set(pt);
                                        }
                                    }
                                    self.status.set(format!("{count} CLIPS SELECTED"));
                                    // Release must not run the empty-space
                                    // Seek arm, which clears the selection.
                                    self.seeking = false;
                                    return true;
                                }
                                // A plain press resets any multi-selection,
                                // unless it grabbed a clip inside one: then
                                // the full effective selection is kept (so
                                // the grabbed clip becoming primary does not
                                // drop the previous primary) and the drag
                                // group-moves it.
                                let grabbed_key = (track_id, clip_id);
                                let mut effective_selection = self.selected_clips.get();
                                if let Some(primary) = previous_selection {
                                    if !effective_selection.contains(&primary) {
                                        effective_selection.push(primary);
                                    }
                                }
                                if effective_selection.contains(&grabbed_key)
                                    && effective_selection.len() > 1
                                {
                                    self.selected_clips.set(effective_selection);
                                } else {
                                    self.selected_clips.set(Vec::new());
                                }
                                self.selected_clip.set(Some(grabbed_key));
                                self.selected_midi_onsets
                                    .set(clip.and_then(|clip| clip.midi_onsets));
                                // A locked press on a comp row says so
                                // (the `Hold` arm below still owns the
                                // locked arrangement, so no drag arms).
                                if self.arrange_locked.get()
                                    && self
                                        .comp_lane_hit(&tracks, event.x as f32, event.y as f32)
                                        .is_some()
                                {
                                    self.status.set("COMP SWIPE: ARRANGE LOCKED".to_owned());
                                }
                                match clip {
                                    Some(_) if self.arrange_locked.get() => {
                                        self.down_mode = LaneDrag::Hold
                                    }
                                    Some(clip) if clip.locked => self.down_mode = LaneDrag::Hold,
                                    Some(clip) if clip.midi => {
                                        self.piano_track.set(track_id);
                                        // Comp-lane swipe outranks the span move
                                        // (batch 422): a press on a lane-take row
                                        // segments that take instead of moving
                                        // the span clip, exactly like audio clips.
                                        if self.try_arm_comp_lane_drag(
                                            &tracks, &event, track_id, clip_id, clip,
                                        ) {
                                            return true;
                                        }
                                        self.down_mode = LaneDrag::Hold;
                                        if let Some(onsets) = clip.midi_onsets {
                                            self.down_mode = LaneDrag::Move;
                                            self.move_clip = Some((track_id, clip_id));
                                            self.move_copy = event.modifiers.control
                                                || event.modifiers.super_key;
                                            self.move_start_beat = clip.start_beat;
                                            self.move_delta_beats = 0.0;
                                            self.move_midi_onsets = Some(onsets);
                                            self.move_destination = Some(track_id);
                                        }
                                    }
                                    Some(clip) => {
                                        // Fade/gain handles stay Audio/Vocal-
                                        // only; edge zones trim on those lanes
                                        // plus Video (the generic region trim
                                        // committer is kind-agnostic); the body
                                        // moves.
                                        let audio_lane = track.is_some_and(|track| {
                                            matches!(track.kind.as_str(), "Audio" | "Vocal")
                                        });
                                        let trim_lane = track.is_some_and(|track| {
                                            matches!(
                                                track.kind.as_str(),
                                                "Audio" | "Vocal" | "Video"
                                            )
                                        });
                                        let lane = if self.arrange_geometry.lane_height > 0.0 {
                                            (((event.y as f32
                                                - self.arrange_geometry.ruler_height)
                                                / self.arrange_geometry.lane_height)
                                                .floor()
                                                .max(0.0))
                                                as usize
                                        } else {
                                            0
                                        };
                                        let (lane_top, lane_height) =
                                            self.arrange_geometry.clip_lane(
                                                lane,
                                                track.is_some_and(ArrangeTrack::has_mixed_clips),
                                                clip.midi,
                                            );
                                        // Fade handles sit on the clip's top edge
                                        // and are the first, most precise targets
                                        // (they overlap the trim corners).
                                        if audio_lane
                                            && handles_visible
                                            && !self.arrange_locked.get()
                                        {
                                            if let Some(edge) = clip_fade_handle_at(
                                                &self.arrange_geometry,
                                                lane_top,
                                                lane_height,
                                                clip,
                                                event.x as f32,
                                                event.y as f32,
                                            ) {
                                                self.down_mode = LaneDrag::FadeDrag;
                                                self.clip_fade_drag = Some((
                                                    track_id,
                                                    clip_id,
                                                    edge,
                                                    (clip.fade_in, clip.fade_out),
                                                    event.x,
                                                    (clip.length_beats
                                                        * self.arrange_geometry.px_per_beat)
                                                        .max(4.0)
                                                        - 2.0,
                                                ));
                                                return true;
                                            }
                                            if clip_gain_handle_at(
                                                &self.arrange_geometry,
                                                lane_top,
                                                lane_height,
                                                clip,
                                                event.x as f32,
                                                event.y as f32,
                                            ) {
                                                self.down_mode = LaneDrag::GainDrag;
                                                self.clip_gain_drag = Some((
                                                    track_id,
                                                    clip_id,
                                                    clip.gain,
                                                    event.y,
                                                    (lane_height - 4.0).clamp(2.0, 42.0),
                                                ));
                                                return true;
                                            }
                                        }
                                        let edge = trim_lane.then(|| {
                                            trim_edge_at(
                                                &self.arrange_geometry,
                                                clip,
                                                event.x as f32,
                                            )
                                        });
                                        let edge = edge.flatten();
                                        match edge {
                                            Some(TrimEdge::Left) => {
                                                self.down_mode = LaneDrag::TrimLeft;
                                                self.trim_clip = Some((track_id, clip_id));
                                                self.trim_edge = TrimEdge::Left;
                                                self.trim_delta_beats = 0.0;
                                            }
                                            Some(TrimEdge::Right) => {
                                                self.down_mode = LaneDrag::TrimRight;
                                                self.trim_clip = Some((track_id, clip_id));
                                                self.trim_edge = TrimEdge::Right;
                                                self.trim_delta_beats = 0.0;
                                            }
                                            None => {
                                                // Comp-lane swipe (Cubase lane
                                                // gesture): a body press on a
                                                // take sub-row arms a swipe drag
                                                // instead of a move/slip. It is
                                                // checked only here — after the
                                                // fade/gain handles above and in
                                                // the no-trim-edge branch — so it
                                                // never steals a trim, a fade or
                                                // a gain grab; Alt keeps its slip
                                                // meaning. The press must land
                                                // inside the take's own span (the
                                                // core refuses ranges outside
                                                // it), and a locked clip never
                                                // reaches this arm (Hold above).
                                                if self.try_arm_comp_lane_drag(
                                                    &tracks, &event, track_id, clip_id, clip,
                                                ) {
                                                    return true;
                                                }
                                                // Alt holds the body: slip the inside
                                                // source media while the layout stays
                                                // fixed (Cubase convention). Only 1:1
                                                // (unwarped) regions may slip; warped
                                                // ones fall through to move.
                                                if event.modifiers.alt
                                                    && (f64::from(clip.warp_ratio) - 1.0).abs()
                                                        < 1.0e-9
                                                {
                                                    self.down_mode = LaneDrag::Slip;
                                                    self.slip_clip = Some((track_id, clip_id));
                                                    self.slip_down_x = event.x;
                                                    self.slip_delta_beats = 0.0;
                                                } else {
                                                    self.down_mode = LaneDrag::Move;
                                                    self.move_clip = Some((track_id, clip_id));
                                                    self.move_copy = event.modifiers.control
                                                        || event.modifiers.super_key;
                                                    self.move_start_beat = clip.start_beat;
                                                    self.move_delta_beats = 0.0;
                                                    self.move_destination = Some(track_id);
                                                    self.move_audio_across_tracks =
                                                        clip.sync_group == 0;
                                                }
                                            }
                                        }
                                    }
                                    None => self.down_mode = LaneDrag::Seek,
                                }
                            }
                            None => {
                                if event.modifiers.shift {
                                    // Shift-drag on empty lanes marquees
                                    // clips instead of seeking.
                                    self.arrange_marquee =
                                        Some((event.x, event.y, event.x, event.y));
                                    self.down_mode = LaneDrag::Hold;
                                } else {
                                    self.down_mode = LaneDrag::Seek;
                                }
                            }
                        }
                        true
                    }
                }
                CanvasPointerPhase::Moved => {
                    if self.auto_edit.is_some() {
                        let readout = {
                            let Some(edit) = self.auto_edit.as_mut() else {
                                return true;
                            };
                            let px_per_beat = self.arrange_geometry.px_per_beat;
                            let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                            let raw_beats = if px_per_beat > 0.0 {
                                ((event.x - edit.down_x) / f64::from(px_per_beat)) as f32
                            } else {
                                0.0
                            };
                            edit.delta_beats = (raw_beats / step).round() * step;
                            // Value delta from vertical travel, sign follows the
                            // drawn mapping (up raises the value). Both lanes
                            // span 2 value units, so the scale is uniform.
                            let inner = (self.arrange_geometry.lane_height - 8.0).max(4.0);
                            if inner > 0.0 {
                                edit.delta_value = ((edit.down_y - event.y) as f32 / inner) * 2.0;
                            }
                            Self::auto_edit_readout(edit)
                        };
                        // Live readout of the grabbed point, updated on
                        // every Moved (single or group), not only on
                        // release — the tempo graph's status idiom.
                        self.status.set(readout);
                        return true;
                    }
                    if self.arranger_lane_drag.is_some() {
                        // The live segment follows the pointer on the snap
                        // grid: move keeps the length, the edges resize.
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                        let snapped = (f64::from(beat) / f64::from(step)).round() * f64::from(step);
                        if let Some(drag) = self.arranger_lane_drag.as_mut() {
                            match drag.edge {
                                1 => {
                                    drag.start_beat = (snapped as f32).min(drag.end_beat - step);
                                }
                                2 => {
                                    drag.end_beat = (snapped as f32).max(drag.start_beat + step);
                                }
                                _ => {
                                    let length = drag.end_beat - drag.start_beat;
                                    let anchor = (snapped - f64::from(drag.grab_offset)) as f32;
                                    drag.start_beat = anchor.max(0.0);
                                    drag.end_beat = drag.start_beat + length;
                                }
                            }
                        }
                        return true;
                    }
                    if let Some(marquee) = &mut self.arrange_marquee {
                        marquee.2 = event.x;
                        marquee.3 = event.y;
                        return true;
                    }
                    if self.comp_lane_drag().is_some() {
                        // Escape cancels through the sibling path in the
                        // view layer, which clears `seeking` (the comp drag
                        // rides `LaneDrag::Hold` under it); a cleared flag
                        // discards the gesture here with no core write.
                        if !self.seeking {
                            self.clear_comp_lane_drag();
                            return true;
                        }
                        let beat = self.arrange_geometry.beat_for_x(event.x as f32);
                        self.update_comp_lane_drag(beat);
                        return true;
                    }
                    if self.marker_chip_drag().is_some() {
                        self.update_marker_chip_drag(&event);
                        return true;
                    }
                    if self.panning {
                        // A ruler press still within the click threshold
                        // has not panned yet: it may release as a seek
                        // (see the Up arm). The crossing move pans the
                        // FULL travel from the press point (no lag from
                        // sub-threshold moves) and latches `panning_crossed`
                        // so a drag back inside the threshold can never
                        // release as a seek (round-25 P2-3/D6).
                        let px_per_beat = self.arrange_geometry.px_per_beat;
                        if px_per_beat > 0.0 && self.click_distance(&event) > 4.0 {
                            let from_x = if self.panning_crossed {
                                self.pan_last_x
                            } else {
                                self.down_x
                            };
                            self.panning_crossed = true;
                            let delta_beats = ((event.x - from_x) / f64::from(px_per_beat)) as f32;
                            self.arrange_scroll_beats
                                .set((self.arrange_scroll_beats.get() - delta_beats).max(0.0));
                        }
                        self.pan_last_x = event.x;
                        true
                    } else if self.warp_working.is_some() {
                        // Same drag slot, two modes: warp markers
                        // (clip carries any) vs hitpoints (warp-tool
                        // fallback, see `warp_down` precedence).
                        if self
                            .warp_working
                            .as_ref()
                            .is_some_and(|drag| drag.hitpoint_mode)
                        {
                            self.hitpoint_move(event.x);
                        } else {
                            self.warp_move(event.x);
                        }
                        true
                    } else if self.seeking {
                        match self.down_mode {
                            LaneDrag::Hold => true,
                            LaneDrag::TrimLeft | LaneDrag::TrimRight => {
                                if self.click_distance(&event) <= 4.0 {
                                    true
                                } else {
                                    let px_per_beat = self.arrange_geometry.px_per_beat;
                                    if px_per_beat > 0.0 {
                                        let raw = ((event.x - self.down_x) / f64::from(px_per_beat))
                                            as f32;
                                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                                        let snapped = (raw / step).round() * step;
                                        // Clamp the preview delta through the
                                        // same fraction math the commit uses.
                                        self.trim_delta_beats = self.clamped_trim_delta(snapped);
                                        self.status.set(format!(
                                            "TRIM {} · {:+.2} BEATS",
                                            match self.trim_edge {
                                                TrimEdge::Left => "LEFT",
                                                TrimEdge::Right => "RIGHT",
                                            },
                                            self.trim_delta_beats
                                        ));
                                    }
                                    true
                                }
                            }
                            LaneDrag::Move => {
                                self.update_clip_move_preview(&event);
                                true
                            }
                            LaneDrag::Slip => {
                                if self.click_distance(&event) <= 4.0 {
                                    true
                                } else {
                                    let px_per_beat = self.arrange_geometry.px_per_beat;
                                    if px_per_beat > 0.0 {
                                        let raw = ((event.x - self.slip_down_x)
                                            / f64::from(px_per_beat))
                                            as f32;
                                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                                        let snapped = (raw / step).round() * step;
                                        // Clamp the slip to the media bounds the
                                        // engine enforces: the trim window must
                                        // stay inside the base media.
                                        self.slip_delta_beats = self.clamped_slip_delta(snapped);
                                        self.status.set(format!(
                                            "SLIP {:+.2} BEATS",
                                            self.slip_delta_beats
                                        ));
                                    }
                                    true
                                }
                            }
                            LaneDrag::FadeDrag | LaneDrag::GainDrag => {
                                self.update_clip_level_preview(&event);
                                true
                            }
                            LaneDrag::Seek => {
                                if self.click_distance(&event) <= 4.0 {
                                    // Still a click candidate; seek on release.
                                    true
                                } else {
                                    self.seek_arrange(event.x)
                                }
                            }
                        }
                    } else {
                        hover_changed
                    }
                }
                CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled => {
                    // Owner release (round-28 P3-5): clear the claim
                    // before dispatch so the early returns below
                    // (marquee / auto-edit) cannot leak it. Intruder
                    // releases never reach here (gated above).
                    self.arrange_active_pointer_id = None;
                    // Comp-lane swipe commit: exactly one core swipe on a
                    // live release; a Cancelled press (or an Escape that
                    // cleared `seeking`) discards with no core write. The
                    // shared cleanup below still runs (the drag rides
                    // `LaneDrag::Hold`, so its match arm stays a no-op).
                    if let Some(drag) = self.take_comp_lane_drag() {
                        if event.phase == CanvasPointerPhase::Up && self.seeking {
                            self.commit_comp_lane_drag(drag, &event);
                        }
                    }
                    // Marker-chip release: a tap arms the cycle section,
                    // a crossed drag retimes in one marker-history step.
                    // A Cancelled press discards the preview-only drag
                    // with no core write and no cycle arm.
                    if let Some(drag) = self.take_marker_chip_drag() {
                        if event.phase == CanvasPointerPhase::Up {
                            self.commit_marker_chip_drag(drag, &event);
                        }
                        return true;
                    }
                    if event.phase == CanvasPointerPhase::Up && self.panning {
                        // Ruler click (the press never crossed the pan
                        // threshold): seek to the pressed beat like a
                        // lane click, without disturbing the clip
                        // selection (the TimelineView scrub precedent).
                        // A press in the header indent pans only — it
                        // has no beat. Seek is transport state, not an
                        // undoable edit, exactly like `seek_arrange`'s
                        // lane callers.
                        if !self.panning_crossed
                            && self.click_distance(&event) <= 4.0
                            && self.down_x >= f64::from(self.arrange_geometry.header_width)
                        {
                            self.seek_arrange(self.down_x);
                        }
                    }
                    if let Some((x1, y1, x2, y2)) = self.arrange_marquee.take() {
                        if event.phase == CanvasPointerPhase::Up {
                            if self.auto_mode.get() {
                                // A Shift-marquee started in AUTO mode
                                // selects automation points, never clips.
                                self.select_auto_points_in_marquee(x1, y1, x2, y2);
                                self.seeking = false;
                                self.down_clip = None;
                                return true;
                            }
                            let (min_x, max_x) = (x1.min(x2), x1.max(x2));
                            let (min_y, max_y) = (y1.min(y2), y1.max(y2));
                            let tracks = visible_arrange_tracks(self.tracks.get());
                            let mut hits: Vec<(u32, i32)> = Vec::new();
                            for (lane, track) in tracks.iter().enumerate() {
                                let mixed = track.has_mixed_clips();
                                for clip in &track.clips {
                                    let (lane_top, lane_height) =
                                        self.arrange_geometry.clip_lane(lane, mixed, clip.midi);
                                    let clip_x1 = f64::from(
                                        self.arrange_geometry.x_for_beat(clip.start_beat),
                                    );
                                    let clip_x2 = f64::from(
                                        self.arrange_geometry
                                            .x_for_beat(clip.start_beat + clip.length_beats),
                                    );
                                    let clip_y1 = f64::from(lane_top);
                                    let clip_y2 = clip_y1 + f64::from(lane_height);
                                    if clip_x1 < max_x
                                        && clip_x2 > min_x
                                        && clip_y1 < max_y
                                        && clip_y2 > min_y
                                    {
                                        hits.push((track.id, clip.id));
                                    }
                                }
                            }
                            // Shift marquees add to the existing selection.
                            let mut effective = self.selected_clips.get();
                            if let Some(primary) = self.selected_clip.get() {
                                if !effective.contains(&primary) {
                                    effective.push(primary);
                                }
                            }
                            effective.extend(hits.iter().copied());
                            let mut ordered: Vec<(u32, i32)> = Vec::new();
                            for track in &tracks {
                                for clip in &track.clips {
                                    let candidate = (track.id, clip.id);
                                    if effective.contains(&candidate)
                                        && !ordered.contains(&candidate)
                                    {
                                        ordered.push(candidate);
                                    }
                                }
                            }
                            if let Some((first_track, first_clip)) = hits.first().copied() {
                                self.selected_clip.set(Some((first_track, first_clip)));
                                let first = tracks
                                    .iter()
                                    .find(|track| track.id == first_track)
                                    .and_then(|track| {
                                        track.clips.iter().find(|clip| clip.id == first_clip)
                                    });
                                self.selected_midi_onsets
                                    .set(first.and_then(|clip| clip.midi_onsets));
                                if first.is_some_and(|clip| clip.midi) {
                                    self.piano_track.set(first_track);
                                }
                            }
                            let count = ordered.len();
                            self.selected_clips.set(ordered);
                            self.status.set(format!("{count} CLIPS SELECTED"));
                        }
                        self.seeking = false;
                        self.down_clip = None;
                        return true;
                    }
                    if self.auto_edit.is_some() {
                        if event.phase == CanvasPointerPhase::Up {
                            self.commit_auto_edit();
                        } else {
                            self.auto_edit = None;
                        }
                        return true;
                    }
                    if event.phase == CanvasPointerPhase::Up {
                        self.update_clip_level_preview(&event);
                        match self.down_mode {
                            LaneDrag::Move if self.seeking => {
                                self.update_clip_move_preview(&event);
                                self.commit_clip_move();
                            }
                            LaneDrag::Move => {}
                            LaneDrag::TrimLeft | LaneDrag::TrimRight => self.commit_clip_trim(),
                            LaneDrag::Slip => self.commit_clip_slip(),
                            LaneDrag::FadeDrag => self.commit_clip_fades(),
                            LaneDrag::GainDrag => self.commit_clip_gain(),
                            LaneDrag::Hold => {}
                            LaneDrag::Seek => {
                                if self.seeking && self.click_distance(&event) <= 4.0 {
                                    // Click on empty lane space seeks on release.
                                    self.selected_clip.set(None);
                                    self.selected_clips.set(Vec::new());
                                    self.seek_arrange(self.down_x);
                                }
                            }
                        }
                    }
                    self.clear_clip_level_preview();
                    if self
                        .warp_working
                        .as_ref()
                        .is_some_and(|drag| drag.hitpoint_mode)
                    {
                        // Hitpoint drags commit once on release
                        // (bulk set); a cancelled press discards
                        // the working set with no core write.
                        if event.phase == CanvasPointerPhase::Up {
                            self.hitpoint_up();
                        } else {
                            self.hitpoint_cancel();
                        }
                    } else if self.warp_working.take().is_some() {
                        self.warp_up();
                    }
                    if let Some(drag) = self.arranger_lane_drag.take() {
                        self.commit_arranger_lane_drag(drag);
                    }
                    self.seeking = false;
                    self.panning = false;
                    self.down_clip = None;
                    if self.move_clip.is_some() {
                        self.dirty_layout
                            .set(self.dirty_layout.get().wrapping_add(1));
                    }
                    self.move_clip = None;
                    self.move_copy = false;
                    self.move_midi_onsets = None;
                    self.move_destination = None;
                    self.move_audio_across_tracks = false;
                    self.move_delta_beats = 0.0;
                    self.trim_clip = None;
                    self.trim_delta_beats = 0.0;
                    self.slip_clip = None;
                    self.slip_delta_beats = 0.0;
                    true
                }
            }
        }
    }

    /// Uploads `pixels` into the caller's one persistent texture and
    /// registers it by borrow (#105): the texture is created once at
    /// the given size, rewritten in place each frame, then either
    /// `update_texture`d into the existing registered image or
    /// `try_register_texture`d on first use. On error both the texture
    /// and any registered handle stay in the caller's slots, so the
    /// caller keeps its source frame for the next draw instead of
    /// reallocating (and, for video, the poll will not re-stash a
    /// frame whose revision it already advanced past).
    ///
    /// Both failure arms are queued upstream for
    /// `App::on_canvas_draw_error`: `update_texture` always pushed
    /// into `draw_errors`, and `try_register_texture` now does too
    /// via `record_error` (AmeUI #125, landed upstream — the local
    /// `report_error` here was the batch-431 removal of that
    /// workaround; re-reporting would double-queue). A success
    /// clears only this canvas's entry in `last_error` (round-11
    /// B1) so a later recurrence on this canvas surfaces again.
    /// Returns whether the registered image now holds `pixels`.
    fn upload_persistent_canvas_texture(
        context: &mut CanvasContext<'_>,
        persistent: &mut Option<wgpu::Texture>,
        image_slot: &mut Option<CanvasTexture>,
        last_error: &mut HashMap<String, String>,
        canvas_id: &str,
        width: u32,
        height: u32,
        label: &str,
        pixels: &[u8],
    ) -> bool {
        // A size change (video) retires both the persistent texture
        // and its registration: `update_texture` validates against the
        // registered image size and would refuse the new dimensions.
        if persistent
            .as_ref()
            .is_some_and(|texture| texture.width() != width || texture.height() != height)
        {
            if let Some(old_image) = image_slot.take() {
                context.unregister_texture(old_image);
            }
            *persistent = None;
        }
        let texture = persistent.get_or_insert_with(|| {
            context.create_render_target(width, height, Some(label), wgpu::TextureUsages::COPY_DST)
        });
        context.queue().write_texture(
            texture.as_image_copy(),
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        if image_slot.is_some() {
            let handle = image_slot.as_mut().expect("image slot checked above");
            match context.update_texture(handle, texture) {
                Ok(()) => {
                    super::view::clear_canvas_draw_error(last_error, canvas_id);
                    true
                }
                // Upstream already queued this error for
                // `on_canvas_draw_error` (B2-verified `draw_errors`
                // push in `update_texture`, so no `report_error` here
                // — that would double-queue); the handle and the
                // persistent texture remain intact for a retry.
                Err(_) => false,
            }
        } else {
            match context.try_register_texture(texture) {
                Ok(handle) => {
                    *image_slot = Some(handle);
                    super::view::clear_canvas_draw_error(last_error, canvas_id);
                    true
                }
                // Upstream queues this error too (#125:
                // `try_register_texture` routes through
                // `record_error`), so no `report_error` here.
                Err(_) => false,
            }
        }
    }

    pub(in crate::ameui) fn draw_canvas_impl(
        &mut self,
        canvas_id: &str,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &mut CanvasContext<'_>,
        _viewport: Viewport,
        _tree: &ViewTree,
    ) {
        if canvas_id == "mixer_dock" {
            self.draw_mixer_dock(scene, bounds, context);
            return;
        }
        if canvas_id == "eq_dock" {
            self.draw_eq_dock(scene, bounds, context);
            return;
        }
        if canvas_id == "tempo_graph" {
            self.draw_tempo_graph(scene, bounds, context);
            return;
        }
        if canvas_id == "master_meter" {
            self.draw_master_meter(scene, bounds, context);
            return;
        }
        if canvas_id == "arrange_overview" {
            self.draw_arrange_overview(scene, bounds);
            return;
        }
        if canvas_id == "arrange" {
            self.draw_arrange(scene, bounds, context);
            return;
        }
        if canvas_id == "notation" {
            self.draw_notation(scene, bounds, context);
            return;
        }
        if canvas_id == "piano" {
            self.draw_piano(scene, bounds, context);
            return;
        }
        if canvas_id == "video" {
            let Some((width, height)) = self.video_size else {
                return;
            };
            let Some(frame) = self.video_frame.as_ref() else {
                return;
            };
            if !Self::upload_persistent_canvas_texture(
                context,
                &mut self.video_texture,
                &mut self.video_image,
                &mut self.canvas_draw_errors,
                "video",
                width,
                height,
                "hirari-video",
                frame,
            ) {
                // Keep `video_frame` for the next draw: `poll_video`
                // already advanced `video_revision` past this frame,
                // so the poll will not re-stash it — dropping it here
                // would lose the frame until the next revision.
                return;
            }
            // Only a successful upload consumes the frame.
            self.video_frame = None;
            if let Some(image) = &self.video_image {
                context.draw_texture(scene, image, bounds);
            }
            return;
        }
        if canvas_id == "spectrum" {
            // The plot store keeps the snapshot, so a failed upload is
            // retried from the same pixels on the next draw.
            let frame = self.plots.snapshot();
            let pixels = plot_raster::spectrum_rgba(&frame);
            let width = plot_raster::WIDTH;
            let height = 96u32;
            if !Self::upload_persistent_canvas_texture(
                context,
                &mut self.spectrum_texture,
                &mut self.spectrum_image,
                &mut self.canvas_draw_errors,
                "spectrum",
                width,
                height,
                "hirari-spectrum",
                &pixels,
            ) {
                return;
            }
            if let Some(image) = &self.spectrum_image {
                context.draw_texture(scene, image, bounds);
            }
            return;
        }
        if canvas_id != "waveform" {
            return;
        }
        let mut frame = self.plots.snapshot();
        if let Some(peaks) = self
            .selected_clip
            .get()
            .and_then(|key| self.clip_peaks.get().get(&key).cloned())
        {
            let clip_peaks: Vec<[f32; 2]> = peaks
                .chunks_exact(2)
                .filter_map(|pair| {
                    let high = pair[0];
                    let low = pair[1];
                    (high.is_finite() && low.is_finite())
                        .then_some([low.clamp(-1.0, 1.0), high.clamp(-1.0, 1.0)])
                })
                .collect();
            if !clip_peaks.is_empty() {
                frame.waveform_min_max = clip_peaks;
            }
        }
        let pixels = plot_raster::waveform_rgba(&frame);
        let width = plot_raster::WIDTH;
        let height = plot_raster::HEIGHT;

        // One persistent texture, rewritten in place each frame (#105);
        // the plot store keeps the snapshot, so a failed upload retries
        // from the same pixels on the next draw.
        if !Self::upload_persistent_canvas_texture(
            context,
            &mut self.waveform_texture,
            &mut self.waveform_image,
            &mut self.canvas_draw_errors,
            "waveform",
            width,
            height,
            "hirari-waveform",
            &pixels,
        ) {
            return;
        }

        if let Some(image) = &self.waveform_image {
            context.draw_texture(scene, image, bounds);
        }
    }
}

impl HirariAmeApp {
    /// Commits the arranger-lane gesture: a create names the segment with
    /// the next free letter, a move/resize re-upserts the same id. The
    /// engine upsert is atomic, so an overlap with a different section
    /// refuses with a status line and the gesture simply ends.
    pub(in crate::ameui) fn commit_arranger_lane_drag(&mut self, drag: ArrangerLaneDrag) {
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        let length = drag.end_beat - drag.start_beat;
        if length < step * 0.5 {
            return;
        }
        let Some(core) = &self.core else {
            return;
        };
        let (id, name) = if drag.id != 0 {
            (drag.id, drag.name.clone())
        } else {
            let used: Vec<char> = self
                .arranger_sections
                .get()
                .iter()
                .filter_map(|section| section.name.chars().next())
                .collect();
            let mut letter = b'A';
            while used.contains(&(letter as char)) && letter <= b'Z' {
                letter += 1;
            }
            let name = if letter <= b'Z' {
                (letter as char).to_string()
            } else {
                format!("S{}", drag.start_beat as u32)
            };
            let next_id = self
                .arranger_sections
                .get()
                .iter()
                .map(|section| section.id)
                .max()
                .unwrap_or(0)
                + 1;
            (next_id, name)
        };
        let start_sample = core.beats_to_samples(f64::from(drag.start_beat.max(0.0)));
        let end_sample = core.beats_to_samples(f64::from(drag.end_beat));
        if end_sample > start_sample
            && core.upsert_arranger_section(id, &name, start_sample, end_sample)
        {
            self.status.set(format!(
                "SECTION {name} {:.1}..{:.1}",
                drag.start_beat, drag.end_beat
            ));
        } else {
            self.status
                .set("SECTION REFUSED (overlap / locked lane)".to_owned());
        }
        self.refresh_arrange_state(core);
    }
}

#[cfg(test)]
mod auto_group_gesture_tests {
    use super::*;
    use hirari_core_bridge::project_contracts::Curve;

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

    fn shift_pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
        let mut event = pointer(phase, x, y);
        event.modifiers.shift = true;
        event
    }

    /// Snap/target math shared by the chip preview and its release
    /// commit (the chord-retime precedent): move preserves an explicit
    /// range's length, edges resize only their own end with a minimum
    /// one-step span, and an edge grab on a point marker falls back to
    /// a move of the point itself.
    #[test]
    fn marker_chip_target_snaps_moves_and_resizes() {
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 0, 4.0, 16.1, 0.25),
            (12.0, Some(28.0)),
            "move shifts the range by the snapped delta"
        );
        assert_eq!(
            marker_chip_target(8.0, None, 0, 1.0, 11.1, 0.25),
            (10.0, None),
        );
        assert_eq!(
            marker_chip_target(8.0, None, 0, 4.0, 1.0, 0.25),
            (0.0, None),
            "move clamps at beat zero"
        );
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 1, 0.0, 10.1, 0.25),
            (10.0, Some(24.0)),
            "start resize keeps the end"
        );
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 1, 0.0, 30.0, 0.25),
            (23.75, Some(24.0)),
            "start resize keeps at least one snap step of span"
        );
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 2, 0.0, 30.1, 0.25),
            (8.0, Some(30.0)),
            "end resize keeps the start"
        );
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 2, 0.0, 2.0, 0.25),
            (8.0, Some(8.25)),
            "end resize keeps at least one snap step of span"
        );
        assert_eq!(
            marker_chip_target(8.0, None, 2, 0.0, 12.0, 0.25),
            (12.0, None),
            "an edge grab on a point marker moves the point"
        );
    }

    /// An app in AUTO mode (volume lane) over one audio track carrying
    /// four volume points with distinct Shortcut curves:
    /// beat/value/curve = 0/0.75/0.5, 2/1.0/-0.25, 4/1.25/0.25, 6/0.5/0.
    fn app_with_auto_points() -> (
        HirariAmeApp,
        Rc<HirariCore>,
        u32,
        usize,
        ArrangeCanvasGeometry,
    ) {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [
            (0.0, 0.75, 0.5),
            (2.0, 1.0, -0.25),
            (4.0, 1.25, 0.25),
            (6.0, 0.5, 0.0),
        ] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.auto_mode.set(true);
        app.auto_lane.set(0);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        (app, core, track, lane, geometry)
    }

    fn volume_points(
        core: &Rc<HirariCore>,
        track: u32,
    ) -> Vec<crate::ui_shared::arrange_model::AutomationPoint> {
        HirariAmeApp::read_arrange_tracks(core)
            .iter()
            .find(|item| item.id == track)
            .unwrap()
            .volume_automation
            .clone()
    }

    fn point_at(
        points: &[crate::ui_shared::arrange_model::AutomationPoint],
        beat: f32,
    ) -> crate::ui_shared::arrange_model::AutomationPoint {
        points
            .iter()
            .find(|point| (point.beat - beat).abs() < 0.01)
            .unwrap_or_else(|| panic!("a point at beat {beat} must exist: {points:?}"))
            .clone()
    }

    /// Canvas-local pixel for a volume-lane point (the press code's
    /// mapping: 4px inset, value 0..2 across the inner band).
    fn point_xy(
        geometry: &ArrangeCanvasGeometry,
        lane: usize,
        beat: f32,
        value: f32,
    ) -> (f64, f64) {
        let inner = (geometry.lane_height - 8.0).max(4.0);
        (
            f64::from(geometry.x_for_beat(beat)),
            f64::from(geometry.y_for_lane(lane) + 4.0 + inner * (1.0 - value / 2.0)),
        )
    }

    fn inner_height(geometry: &ArrangeCanvasGeometry) -> f64 {
        f64::from((geometry.lane_height - 8.0).max(4.0))
    }

    #[test]
    fn auto_shift_marquee_selects_group_and_group_drag_moves_all_preserving_curves() {
        let (mut app, core, track, lane, geometry) = app_with_auto_points();
        let before = volume_points(&core, track);
        assert_eq!(before.len(), 4);
        assert_eq!(point_at(&before, 0.0).curve, Curve::Shortcut(0.5));

        // Shift-drag a marquee rect over the first two points only:
        // from just past beat 2 (bottom of the lane) back to beat 0.
        let lane_top = f64::from(geometry.y_for_lane(lane));
        let down_x = f64::from(geometry.x_for_beat(3.0));
        let down_y = lane_top + f64::from(geometry.lane_height) - 1.0;
        let up_x = f64::from(geometry.x_for_beat(0.0)) - 2.0;
        let up_y = lane_top + 1.0;
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            shift_pointer(CanvasPointerPhase::Down, down_x, down_y)
        ));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            shift_pointer(CanvasPointerPhase::Moved, up_x, up_y)
        ));
        assert!(
            app.arrange_marquee.is_some(),
            "marquee must be live mid-drag"
        );
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            shift_pointer(CanvasPointerPhase::Up, up_x, up_y)
        ));
        assert_eq!(app.auto_point.get(), Some(0), "first hit is the primary");
        assert_eq!(
            app.auto_points.get(),
            vec![1],
            "marquee must select both points"
        );
        assert_eq!(app.auto_track.get(), track);

        // A plain press on the primary drags the whole group.
        let (px, py) = point_xy(&geometry, lane, 0.0, 0.75);
        assert!(app.canvas_pointer_event_impl("arrange", pointer(CanvasPointerPhase::Down, px, py)));
        let others = &app.auto_edit.as_ref().expect("group drag must arm").others;
        assert_eq!(others.len(), 1, "the other selected point must ride along");
        assert_eq!(others[0].0, 1);

        // Drag +1 beat and +0.25 value (up by inner/8 over a 2-unit span).
        let inner = inner_height(&geometry);
        let target_x = f64::from(geometry.x_for_beat(1.0));
        let target_y = py - inner * 0.125;
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            pointer(CanvasPointerPhase::Moved, target_x, target_y)
        ));
        // Live readout mid-drag, before release: value @ beat.
        assert_eq!(app.status.get(), "AUTO 1.00 @ 1.00 BEATS");
        assert_eq!(
            volume_points(&core, track).len(),
            4,
            "the drag must not commit before release"
        );

        assert!(app.canvas_pointer_event_impl(
            "arrange",
            pointer(CanvasPointerPhase::Up, target_x, target_y)
        ));
        let after = volume_points(&core, track);
        assert_eq!(after.len(), 4);
        let moved_a = point_at(&after, 1.0);
        assert!((moved_a.value - 1.0).abs() < 0.001);
        assert_eq!(
            moved_a.curve,
            Curve::Shortcut(0.5),
            "curve must survive the group move"
        );
        let moved_b = point_at(&after, 3.0);
        assert!((moved_b.value - 1.25).abs() < 0.001);
        assert_eq!(moved_b.curve, Curve::Shortcut(-0.25));
        // Untouched points keep beat, value and curve.
        let untouched = point_at(&after, 4.0);
        assert!((untouched.value - 1.25).abs() < 0.001);
        assert_eq!(untouched.curve, Curve::Shortcut(0.25));
        assert!((point_at(&after, 6.0).value - 0.5).abs() < 0.001);
        // One commit clears the selection (single-point parity).
        assert_eq!(app.auto_point.get(), None);
        assert!(app.auto_points.get().is_empty());

        // The group move is ONE undo transaction.
        core.undo();
        let restored = volume_points(&core, track);
        assert_eq!(restored.len(), 4);
        assert!((point_at(&restored, 0.0).value - 0.75).abs() < 0.001);
        assert!((point_at(&restored, 2.0).value - 1.0).abs() < 0.001);
    }

    #[test]
    fn auto_single_point_drag_and_create_behave_as_before() {
        let (mut app, core, track, lane, geometry) = app_with_auto_points();

        // Plain press on the third point: single-point drag, no group.
        let (px, py) = point_xy(&geometry, lane, 4.0, 1.25);
        assert!(app.canvas_pointer_event_impl("arrange", pointer(CanvasPointerPhase::Down, px, py)));
        let edit = app.auto_edit.as_ref().expect("drag must arm");
        assert_eq!(edit.point_index, Some(2));
        assert!(edit.others.is_empty());
        assert_eq!(app.auto_point.get(), Some(2));
        assert!(app.auto_points.get().is_empty());

        // Drag +1 beat and -0.25 value (down by inner/8).
        let inner = inner_height(&geometry);
        let target_x = f64::from(geometry.x_for_beat(5.0));
        let target_y = py + inner * 0.125;
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            pointer(CanvasPointerPhase::Moved, target_x, target_y)
        ));
        assert_eq!(app.status.get(), "AUTO 1.00 @ 5.00 BEATS");
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            pointer(CanvasPointerPhase::Up, target_x, target_y)
        ));
        let after = volume_points(&core, track);
        assert_eq!(after.len(), 4);
        let moved = point_at(&after, 5.0);
        assert!((moved.value - 1.0).abs() < 0.001);
        assert_eq!(moved.curve, Curve::Shortcut(0.25));
        for (beat, value) in [(0.0, 0.75), (2.0, 1.0), (6.0, 0.5)] {
            assert!(
                (point_at(&after, beat).value - value).abs() < 0.001,
                "only the grabbed point may move (beat {beat})"
            );
        }

        // Plain press on empty lane space still creates a point there.
        let (cx, cy) = point_xy(&geometry, lane, 8.0, 1.0);
        assert!(app.canvas_pointer_event_impl("arrange", pointer(CanvasPointerPhase::Down, cx, cy)));
        assert_eq!(
            app.auto_edit.as_ref().expect("create must arm").point_index,
            None
        );
        assert!(app.canvas_pointer_event_impl("arrange", pointer(CanvasPointerPhase::Up, cx, cy)));
        let created = volume_points(&core, track);
        assert_eq!(created.len(), 5);
        assert!((point_at(&created, 8.0).value - 1.0).abs() < 0.001);
    }

    #[test]
    fn auto_del_pt_deletes_the_group_in_one_undo() {
        let (app, core, track, _lane, _geometry) = app_with_auto_points();
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert!(HirariAmeApp::delete_selected_auto_points(
            &core,
            &app.tracks,
            &app.auto_point,
            &app.auto_points,
            &app.auto_track,
            &app.auto_lane,
            &app.transport_feedback,
        ));
        let after = volume_points(&core, track);
        assert_eq!(after.len(), 2, "both selected points must be deleted");
        assert!((point_at(&after, 4.0).value - 1.25).abs() < 0.001);
        assert_eq!(point_at(&after, 4.0).curve, Curve::Shortcut(0.25));
        assert_eq!(app.auto_point.get(), None);
        assert!(app.auto_points.get().is_empty());

        // Both deletions undo in a single step.
        core.undo();
        let restored = volume_points(&core, track);
        assert_eq!(restored.len(), 4);
        assert!((point_at(&restored, 0.0).value - 0.75).abs() < 0.001);
        assert!((point_at(&restored, 2.0).value - 1.0).abs() < 0.001);
    }

    #[test]
    fn auto_clear_lane_button_clears_active_lane_in_one_undo() {
        let (app, core, track, _lane, _geometry) = app_with_auto_points();
        app.workspace_screen.set("ARRANGE".to_owned());
        app.show_genesis.set(false);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.refresh_arrange_state(&core);
        // Re-arm a selection after the refresh (the view-test precedent);
        // clearing needs none, but the stale indexes must not survive it.
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert_eq!(volume_points(&core, track).len(), 4);

        // Real handler: click the toolbar CLEAR button in AUTO mode.
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        let clear = harness
            .find_button("CLEAR")
            .expect("clear-lane button must paint in AUTO mode");
        assert!(harness.click_button(clear).unwrap());
        assert!(
            volume_points(&core, track).is_empty(),
            "CLEAR must empty the active volume lane"
        );
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Automation lane cleared")
        );
        assert_eq!(harness.app().auto_point.get(), None);
        assert!(harness.app().auto_points.get().is_empty());

        // The whole lane restores in a single undo step.
        core.undo();
        let restored = volume_points(&core, track);
        assert_eq!(restored.len(), 4, "one undo must restore the cleared lane");
        assert!((point_at(&restored, 0.0).value - 0.75).abs() < 0.001);
        assert_eq!(point_at(&restored, 0.0).curve, Curve::Shortcut(0.5));
    }

    #[test]
    fn auto_clear_lane_refuses_locked_and_empty_without_undo_entry() {
        let (app, core, track, _lane, _geometry) = app_with_auto_points();
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));

        // Locked: honest refusal — feedback, lane intact, selection kept.
        app.arrange_locked.set(true);
        assert!(!HirariAmeApp::clear_active_auto_lane(
            &core,
            &app.tracks,
            &app.auto_point,
            &app.auto_points,
            &app.auto_track,
            &app.auto_lane,
            &app.arrange_locked,
            &app.transport_feedback,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(volume_points(&core, track).len(), 4);
        assert_eq!(
            app.auto_point.get(),
            Some(0),
            "a lock refusal must retain the selection"
        );

        // Unlocked: the clear lands (no selection needed for it).
        app.arrange_locked.set(false);
        app.auto_point.set(None);
        assert!(HirariAmeApp::clear_active_auto_lane(
            &core,
            &app.tracks,
            &app.auto_point,
            &app.auto_points,
            &app.auto_track,
            &app.auto_lane,
            &app.arrange_locked,
            &app.transport_feedback,
        ));
        assert!(volume_points(&core, track).is_empty());

        // Already empty: refuses before any transaction, so the next
        // undo still belongs to the real clear above.
        assert!(!HirariAmeApp::clear_active_auto_lane(
            &core,
            &app.tracks,
            &app.auto_point,
            &app.auto_points,
            &app.auto_track,
            &app.auto_lane,
            &app.arrange_locked,
            &app.transport_feedback,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Automation lane is already empty")
        );
        core.undo();
        assert_eq!(
            volume_points(&core, track).len(),
            4,
            "one undo must restore the cleared lane (the empty refusal minted none)"
        );
    }
}
