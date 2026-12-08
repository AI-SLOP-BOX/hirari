//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use super::draw_piano::{
    apply_controller_stroke, begin_piano_controller_drag, controller_stroke_events,
    controller_value_at_lane_y, piano_controller_lane, piano_controller_lane_region,
    take_piano_controller_drag, velocity_at_lane_y, velocity_bar_x, velocity_note_at,
    with_piano_controller_drag, PianoControllerDrag, PianoControllerLane,
    PianoControllerStrokePoint, PIANO_VELOCITY_LANE,
};
use crate::ameui::*;

/// Inserts (or replaces) one stroke point, keeping the stroke sorted
/// by pixel column — at most one point per x-pixel column (the
/// thinning rule: a later pass through a column overwrites it).
fn push_controller_stroke_point(
    points: &mut Vec<PianoControllerStrokePoint>,
    point: PianoControllerStrokePoint,
) {
    if let Some(existing) = points
        .iter_mut()
        .find(|existing| existing.column_x == point.column_x)
    {
        *existing = point;
        return;
    }
    let at = points.partition_point(|existing| existing.column_x < point.column_x);
    points.insert(at, point);
}

/// Extends an in-flight controller stroke to a new pointer position:
/// every pixel column between the last position and this one gets a
/// point (y interpolated, like the velocity lane painting every note
/// bar it passes), then the exact endpoint overwrites its column.
fn extend_controller_drag(
    drag: &mut PianoControllerDrag,
    geometry: &PianoRollGeometry,
    canvas_height: f32,
    x: f64,
    y: f64,
) {
    let start_x = drag.last_x;
    let start_y = drag.last_y;
    let start_column = start_x.round().max(0.0) as i32;
    let end_column = x.round().max(0.0) as i32;
    if end_column != start_column {
        let direction = (end_column - start_column).signum();
        // One point per column, but a huge jump steps coarser so a
        // single Moved event cannot mint unbounded points.
        let step = (((end_column - start_column).abs() + 4095) / 4096).max(1);
        let mut column = start_column + direction * step;
        while (direction > 0 && column < end_column) || (direction < 0 && column > end_column) {
            let progress = if x == start_x {
                1.0
            } else {
                ((f64::from(column) - start_x) / (x - start_x)).clamp(0.0, 1.0)
            };
            let interp_y = start_y + (y - start_y) * progress;
            push_controller_stroke_point(
                &mut drag.points,
                PianoControllerStrokePoint {
                    column_x: column,
                    beat: f64::from(geometry.beat_at_x(column as f32)),
                    value: controller_value_at_lane_y(canvas_height, drag.lane, interp_y as f32),
                },
            );
            column += direction * step;
        }
    }
    push_controller_stroke_point(
        &mut drag.points,
        PianoControllerStrokePoint {
            column_x: end_column,
            beat: f64::from(geometry.beat_at_x(end_column as f32)),
            value: controller_value_at_lane_y(canvas_height, drag.lane, y as f32),
        },
    );
    drag.last_x = x;
    drag.last_y = y;
}

impl HirariAmeApp {
    /// Commits one finished controller stroke: merges it over the
    /// lane's existing events (touched columns overwritten, the rest
    /// preserved) and replaces the whole lane in core. The core
    /// setter is a hitpoint-style NON-undo mirror write (no engine
    /// controller store anchors an undo entry), so this must never
    /// claim undo — the status says "(not undoable)" outright.
    fn commit_controller_drag(&mut self, drag: PianoControllerDrag) {
        let Some(kind) = drag.lane.kind() else {
            return;
        };
        let point_count = drag.points.len();
        let label = drag.lane.commit_label();
        let Some(core) = self.core.clone() else {
            self.status.set(format!("{label} FAILED"));
            return;
        };
        if drag.track_id == 0 || point_count == 0 {
            self.status.set(format!("{label} FAILED"));
            return;
        }
        let existing = core.clip_controller_events_lane(drag.track_id, drag.region_id, kind);
        let stroke_events =
            controller_stroke_events(&drag.points, drag.track_id, drag.region_id, kind, |beat| {
                core.beats_to_samples(beat)
            });
        let stroke_columns: Vec<i32> = drag.points.iter().map(|point| point.column_x).collect();
        let geometry = self.piano_geometry;
        let events = apply_controller_stroke(existing, stroke_events, &stroke_columns, |event| {
            geometry
                .x_for_beat(core.samples_to_beats(event.sample) as f32)
                .round() as i32
        });
        let report_status = self.status.clone();
        if engine_checked(
            core.set_clip_controller_events(drag.track_id, drag.region_id, kind, events),
            label,
            move |msg| report_status.set(msg),
        ) {
            self.status.set(format!(
                "{label} APPLIED (not undoable): {point_count} POINTS"
            ));
        }
    }

    /// Piano-roll gestures: press a note to move it (right edge resizes),
    /// press empty space to add one, drag to preview, release to commit.
    /// The arrange edit lock holds edits here too (selection only).
    pub(in crate::ameui) fn on_piano_pointer(&mut self, event: CanvasPointerEvent) -> bool {
        let track_id = self.piano_track.get();
        let geometry = self.piano_geometry;
        let drum = self.drum_mode.get();
        // Edits and previews must redraw: bump the dirty generation
        // and, in the same lockstep (round 9 A3-1), the piano scene
        // revision itself, so move/velocity/marquee previews repaint
        // immediately instead of waiting for the next poll snapshot.
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        // The velocity controller lane owns the bottom strip of the roll:
        // pressing there rides the velocity of the bar under the pointer,
        // dragging paints that value across the notes it passes (the
        // classic key-editor controller lane). Values land in the mirrored
        // list live and commit as one replace on release.
        let lane_top = f64::from(self.piano_canvas_height)
            - f64::from(PIANO_VELOCITY_LANE).min(f64::from(self.piano_canvas_height) * 0.4);
        let in_lane = event.y > lane_top
            && self.piano_canvas_height > 0.0
            && event.y <= f64::from(self.piano_canvas_height);
        match event.phase {
            CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => false,
            CanvasPointerPhase::Down => {
                if in_lane {
                    let canvas_height = self.piano_canvas_height;
                    if self.arrange_locked.get() {
                        return true;
                    }
                    // Pitch-bend/CC lane selected: press-and-drag draws
                    // a stroke (previewed live, committed whole-lane on
                    // release — see `commit_controller_drag`). No note
                    // hit test: the lane draws anywhere in the strip.
                    let lane = piano_controller_lane();
                    if lane != PianoControllerLane::Velocity {
                        if track_id == 0 {
                            return false;
                        }
                        let notes = self.piano_notes.get();
                        let region_id = piano_controller_lane_region(&notes, track_id);
                        let column_x = event.x.round().max(0.0) as i32;
                        begin_piano_controller_drag(PianoControllerDrag::new(
                            track_id,
                            region_id,
                            lane,
                            event.x,
                            event.y,
                            PianoControllerStrokePoint {
                                column_x,
                                beat: f64::from(geometry.beat_at_x(column_x as f32)),
                                value: controller_value_at_lane_y(
                                    canvas_height,
                                    lane,
                                    event.y as f32,
                                ),
                            },
                        ));
                        return true;
                    }
                    let notes = self.piano_notes.get();
                    let visible: Vec<PianoNote> = notes
                        .iter()
                        .filter(|note| {
                            note.track_id == track_id && !(drum && !(35..=81).contains(&note.pitch))
                        })
                        .cloned()
                        .collect();
                    let Some(index) = velocity_note_at(&geometry, &visible, event.x as f32) else {
                        return false;
                    };
                    let Some(global_index) = notes.iter().position(|note| {
                        note.track_id == track_id
                            && note.start_beat == visible[index].start_beat
                            && note.pitch == visible[index].pitch
                    }) else {
                        return false;
                    };
                    let velocity = velocity_at_lane_y(canvas_height, event.y as f32);
                    let mut notes = notes.clone();
                    notes[global_index].velocity = velocity;
                    self.piano_notes.set(notes);
                    self.selected_note.set(Some(global_index));
                    self.selected_notes.set(Vec::new());
                    self.piano_velocity_drag = Some((event.y, event.x));
                    return true;
                }
                let notes = self.piano_notes.get();
                let drum = self.drum_mode.get();
                let visible: Vec<(usize, PianoNote)> = notes
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| {
                        note.track_id == track_id && !(drum && !(35..=81).contains(&note.pitch))
                    })
                    .map(|(index, note)| (index, note.clone()))
                    .collect();
                let visible_notes: Vec<PianoNote> =
                    visible.iter().map(|(_, note)| note.clone()).collect();
                let hit = note_at(&visible_notes, &geometry, event.x as f32, event.y as f32);
                match hit {
                    Some(visible_index) => {
                        let (global_index, note) = visible[visible_index].clone();
                        // Effective multi-selection: primary + Shift extras.
                        let mut effective = self.selected_notes.get();
                        if let Some(primary) = self.selected_note.get() {
                            if !effective.contains(&primary) {
                                effective.push(primary);
                            }
                        }
                        effective.sort_unstable();
                        if event.modifiers.shift {
                            // Shift-click toggles this note in the selection
                            // and never arms a drag edit.
                            if effective.contains(&global_index) {
                                effective.retain(|index| *index != global_index);
                            } else {
                                effective.push(global_index);
                            }
                            effective.sort_unstable();
                            effective.dedup();
                            let primary = if effective.contains(&global_index) {
                                Some(global_index)
                            } else {
                                effective.first().copied()
                            };
                            self.selected_notes.set(effective);
                            self.selected_note.set(primary);
                            return true;
                        }
                        // A press on a note inside a multi-selection drags
                        // the whole group; any other press resets to single.
                        let group_drag = effective.len() > 1 && effective.contains(&global_index);
                        if !group_drag {
                            self.selected_notes.set(Vec::new());
                        }
                        self.selected_note.set(Some(global_index));
                        if self.arrange_locked.get() {
                            return true;
                        }
                        let right_edge = geometry.x_for_beat(note.start_beat + note.length_beats);
                        let kind = if (event.x as f32 - right_edge).abs() <= 6.0 {
                            PianoEditKind::Resize
                        } else {
                            PianoEditKind::Move
                        };
                        let copy_drag = matches!(kind, PianoEditKind::Move)
                            && (event.modifiers.control || event.modifiers.super_key);
                        let others = if matches!(kind, PianoEditKind::Move) && group_drag {
                            effective
                                .iter()
                                .filter(|index| **index != global_index)
                                .filter_map(|index| {
                                    notes
                                        .get(*index)
                                        .map(|other| (*index, other.pitch, other.start_beat))
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        self.piano_edit = Some(PianoEdit {
                            kind,
                            note_index: Some(global_index),
                            down_x: event.x,
                            down_y: event.y,
                            orig_pitch: note.pitch,
                            orig_start: note.start_beat,
                            orig_length: note.length_beats,
                            delta_beats: 0.0,
                            delta_pitches: 0,
                            copy: copy_drag,
                            others,
                        });
                        true
                    }
                    None => {
                        if event.modifiers.shift {
                            // Shift-drag on the empty grid marquees notes
                            // instead of drawing one; selection-only, so it
                            // also works under the arrange lock.
                            self.piano_marquee = Some((event.x, event.y, event.x, event.y));
                            return true;
                        }
                        if self.arrange_locked.get() {
                            return false;
                        }
                        self.selected_notes.set(Vec::new());
                        self.piano_edit = Some(PianoEdit {
                            kind: PianoEditKind::Add,
                            note_index: None,
                            down_x: event.x,
                            down_y: event.y,
                            orig_pitch: geometry.pitch_at_y(event.y as f32),
                            orig_start: geometry.beat_at_x(event.x as f32),
                            orig_length: 0.0,
                            delta_beats: 0.0,
                            delta_pitches: 0,
                            copy: false,
                            others: Vec::new(),
                        });
                        true
                    }
                }
            }
            CanvasPointerPhase::Moved => {
                if let Some(marquee) = &mut self.piano_marquee {
                    marquee.2 = event.x;
                    marquee.3 = event.y;
                    return true;
                }
                if let Some((_, last_x)) = &mut self.piano_velocity_drag {
                    let canvas_height = self.piano_canvas_height;
                    let velocity = velocity_at_lane_y(canvas_height, event.y as f32);
                    let mut notes = self.piano_notes.get();
                    let (start_x, end_x) = (event.x.min(*last_x), event.x.max(*last_x));
                    for note in notes.iter_mut().filter(|note| {
                        note.track_id == track_id
                            && !(drum && !(35..=81).contains(&note.pitch))
                            && {
                                let bar_x = f64::from(velocity_bar_x(&geometry, note));
                                (start_x - 1.0..=end_x + 1.0).contains(&bar_x)
                            }
                    }) {
                        note.velocity = velocity;
                    }
                    self.piano_notes.set(notes);
                    *last_x = event.x;
                    return true;
                }
                if with_piano_controller_drag(|drag| {
                    extend_controller_drag(
                        drag,
                        &geometry,
                        self.piano_canvas_height,
                        event.x,
                        event.y,
                    );
                })
                .is_some()
                {
                    return true;
                }
                let Some(edit) = self.piano_edit.as_mut() else {
                    return false;
                };
                let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                let raw_beats = if geometry.px_per_beat > 0.0 {
                    ((event.x - edit.down_x) / f64::from(geometry.px_per_beat)) as f32
                } else {
                    0.0
                };
                edit.delta_beats = (raw_beats / step).round() * step;
                if geometry.px_per_pitch > 0.0 {
                    edit.delta_pitches =
                        ((edit.down_y - event.y) / f64::from(geometry.px_per_pitch)).round() as i32;
                }
                true
            }
            CanvasPointerPhase::Up => {
                if let Some(drag) = take_piano_controller_drag() {
                    self.commit_controller_drag(drag);
                    return true;
                }
                if let Some((_, _)) = self.piano_velocity_drag.take() {
                    let notes = self.piano_notes.get();
                    self.replace_notes(notes);
                    return true;
                }
                if let Some((x1, y1, x2, y2)) = self.piano_marquee.take() {
                    let (min_x, max_x) = (x1.min(x2), x1.max(x2));
                    let (min_y, max_y) = (y1.min(y2), y1.max(y2));
                    let notes = self.piano_notes.get();
                    let hits: Vec<usize> = notes
                        .iter()
                        .enumerate()
                        .filter(|(_, note)| {
                            note.track_id == track_id && !(drum && !(35..=81).contains(&note.pitch))
                        })
                        .filter_map(|(index, note)| {
                            let note_x1 = f64::from(geometry.x_for_beat(note.start_beat));
                            let note_x2 =
                                f64::from(geometry.x_for_beat(note.start_beat + note.length_beats));
                            let note_y1 = f64::from(geometry.y_for_pitch(note.pitch));
                            let note_y2 = note_y1 + f64::from(geometry.px_per_pitch);
                            (note_x1 < max_x
                                && note_x2 > min_x
                                && note_y1 < max_y
                                && note_y2 > min_y)
                                .then_some(index)
                        })
                        .collect();
                    // Shift marquees add to the existing selection.
                    let mut effective = self.selected_notes.get();
                    if let Some(primary) = self.selected_note.get() {
                        if !effective.contains(&primary) {
                            effective.push(primary);
                        }
                    }
                    effective.extend(hits.iter().copied());
                    effective.sort_unstable();
                    effective.dedup();
                    if let Some(first) = hits.first() {
                        self.selected_note.set(Some(*first));
                    }
                    self.selected_notes.set(effective.clone());
                    self.status
                        .set(format!("{} NOTES SELECTED", effective.len()));
                    return true;
                }
                if self.piano_edit.is_some() {
                    self.commit_piano_edit();
                }
                true
            }
            CanvasPointerPhase::Cancelled => {
                // A cancelled stroke discards its preview; nothing was
                // committed yet, so the core lane stays untouched.
                let _ = take_piano_controller_drag();
                if self.piano_velocity_drag.take().is_some() {
                    if let Some(core) = self.core.clone() {
                        republish_notes_from_engine(&core, &self.piano_notes);
                    }
                }
                self.piano_edit = None;
                self.piano_marquee = None;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn moved_pointer_bumps_piano_scene_revision_without_a_poll() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let revision_before = app.piano_scene_revision.get();
        let counter_before = app.dirty_piano.get().1;

        // A bare Moved (no edit in flight) still runs the entry
        // lockstep bump: counter and scene revision move together,
        // with no poll in between.
        let _handled = app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 10.0, 20.0));

        assert_eq!(
            app.dirty_piano.get().1,
            counter_before.wrapping_add(1),
            "the dirty counter must bump"
        );
        assert_eq!(
            app.piano_scene_revision.get(),
            revision_before.wrapping_add(1),
            "the piano scene revision must bump in lockstep"
        );
    }

    #[test]
    fn controller_lane_drag_commits_on_release_and_cancel_discards() {
        use hirari_core_bridge::project_contracts::ClipControllerKind;
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        // 10px per beat; the 200px canvas puts the lane at y>160 with
        // its span at y=164..=196 (bend center 180).
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_canvas_height = 200.0;
        let lane_before = piano_controller_lane();
        crate::ameui::shell::draw_piano::set_piano_controller_lane(PianoControllerLane::PitchBend);

        // Stroke: center (beat 0) -> lane top (beat 5) -> lane bottom
        // (beat 10). Nothing reaches the core lane until release.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 0.0, 180.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 50.0, 164.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 100.0, 196.0)));
        assert!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                .is_empty(),
            "the stroke is preview-only until release commits it"
        );
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 100.0, 196.0)));

        let events = core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend);
        assert!(!events.is_empty(), "release must commit the stroke points");
        assert!(
            core.clip_controller_events_json().contains("pitch_bend"),
            "the committed lane must serialize into the core lane JSON"
        );
        let at_beat = |beat: f64| {
            events
                .iter()
                .find(|event| (core.samples_to_beats(event.sample) - beat).abs() < 0.01)
        };
        assert_eq!(
            at_beat(0.0).map(|event| event.value),
            Some(0),
            "beat 0 was drawn at bend center"
        );
        assert_eq!(
            at_beat(5.0).map(|event| event.value),
            Some(8191),
            "beat 5 was drawn at the lane top"
        );
        assert_eq!(
            at_beat(10.0).map(|event| event.value),
            Some(-8192),
            "beat 10 was drawn at the lane bottom"
        );
        // Honest feedback: kind + point count, explicitly not undoable.
        let status = app.status.get();
        assert!(
            status.starts_with("PITCHBEND APPLIED (not undoable):"),
            "commit feedback must name the lane and disclaim undo: {status:?}"
        );
        assert!(
            crate::ameui::shell::draw_piano::piano_controller_drag_snapshot().is_none(),
            "the drag state must clear on release"
        );

        // A second stroke that is cancelled must not touch the lane.
        let committed = events.len();
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 0.0, 180.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 20.0, 164.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Cancelled, 20.0, 164.0)));
        assert_eq!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                .len(),
            committed,
            "a cancelled stroke must discard its preview uncommitted"
        );
        assert!(crate::ameui::shell::draw_piano::piano_controller_drag_snapshot().is_none());

        crate::ameui::shell::draw_piano::set_piano_controller_lane(lane_before);
    }
}
