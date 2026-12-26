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
}include!("arrange_gesture_active.rs");
include!("arrange_pointer_down.rs");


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
