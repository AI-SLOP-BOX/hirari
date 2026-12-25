//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use super::draw_piano::{
    apply_controller_stroke, begin_piano_controller_drag, begin_piano_note_expression_drag,
    controller_lane_y, controller_stroke_events, controller_value_at_lane_y,
    lane_y_for_note_expression, note_expression_at_lane_y, piano_controller_lane,
    piano_controller_lane_region, piano_lane_rect, piano_note_expression_parameter,
    set_piano_controller_lane, take_piano_controller_drag, take_piano_note_expression_drag,
    velocity_at_lane_y, velocity_bar_x, velocity_note_at, with_piano_controller_drag,
    with_piano_note_expression_drag, PianoControllerDrag, PianoControllerLane,
    PianoControllerStrokePoint, PianoNoteExpressionDrag, PianoNoteExpressionStrokePoint,
};
use crate::ameui::*;

/// Sorted `(track, pitch, start-beat bits, velocity)` keys for an
/// order-insensitive velocity comparison between two note lists,
/// with velocity clamped the way `notes_to_contracts` clamps it on
/// commit — the velocity-drag release uses it to skip the replace
/// (and its undo entry) when a drag changed nothing.
fn velocity_keys(notes: &[PianoNote]) -> Vec<(u32, u8, u32, u8)> {
    let mut keys: Vec<(u32, u8, u32, u8)> = notes
        .iter()
        .map(|note| {
            (
                note.track_id,
                note.pitch,
                note.start_beat.to_bits(),
                note.velocity.clamp(1, 127),
            )
        })
        .collect();
    keys.sort_unstable();
    keys
}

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
        let lane_rect = piano_lane_rect(self.piano_canvas_height);
        let lane_top = f64::from(self.piano_canvas_height) - f64::from(lane_rect.lane_height);
        let in_lane = event.y > lane_top
            && self.piano_canvas_height > 0.0
            && event.y <= f64::from(self.piano_canvas_height);
        // Hover highlight for the note under an idle pointer (or its
        // velocity bar in the controller lane); cleared on Leave and
        // while any edit/velocity/controller stroke is active.
        let mut hover_changed = false;
        if matches!(
            event.phase,
            CanvasPointerPhase::Enter | CanvasPointerPhase::Moved | CanvasPointerPhase::Leave
        ) && event.button.is_none()
            && self.piano_edit.is_none()
            && self.piano_marquee.is_none()
            && self.piano_velocity_drag.is_none()
            && with_piano_note_expression_drag(|_| ()).is_none()
            && with_piano_controller_drag(|_| ()).is_none()
        {
            let lane = piano_controller_lane();
            let mut next_controller = None;
            let next = if event.phase == CanvasPointerPhase::Leave {
                None
            } else if in_lane {
                if lane == PianoControllerLane::Velocity {
                    const GRAB: f32 = 5.0;
                    let notes = self.piano_notes.get();
                    notes
                        .iter()
                        .enumerate()
                        .filter(|(_, note)| {
                            note.track_id == track_id && !(drum && !(35..=81).contains(&note.pitch))
                        })
                        .filter_map(|(index, note)| {
                            let distance =
                                (geometry.x_for_beat(note.start_beat) - event.x as f32).abs();
                            (distance <= GRAB).then_some((index, distance))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(index, _)| index)
                } else {
                    if let Some(kind) = lane.kind() {
                        if let Some(core) = &self.core {
                            let notes = self.piano_notes.get();
                            let region_id = piano_controller_lane_region(&notes, track_id);
                            let events =
                                core.clip_controller_events_lane(track_id, region_id, kind);
                            next_controller = events
                                .iter()
                                .enumerate()
                                .filter_map(|(index, controller_event)| {
                                    let beat =
                                        core.samples_to_beats(controller_event.sample) as f32;
                                    let x = f64::from(geometry.x_for_beat(beat));
                                    let y = f64::from(controller_lane_y(
                                        self.piano_canvas_height,
                                        lane,
                                        controller_event.value,
                                    ));
                                    let dx = (x - event.x).abs();
                                    let dy = (y - event.y).abs();
                                    (dx <= 6.0 && dy <= 7.0).then_some((index, dx + dy))
                                })
                                .min_by(|a, b| a.1.total_cmp(&b.1))
                                .map(|(index, _)| index);
                        }
                    }
                    None
                }
            } else {
                let notes = self.piano_notes.get();
                let pitch = geometry.pitch_at_y(event.y as f32);
                let beat = geometry.beat_at_x(event.x as f32);
                notes
                    .iter()
                    .enumerate()
                    .find(|(_, note)| {
                        note.track_id == track_id
                            && !(drum && !(35..=81).contains(&note.pitch))
                            && note.pitch == pitch
                            && beat >= note.start_beat
                            && beat < note.start_beat + note.length_beats
                    })
                    .map(|(index, _)| index)
            };
            if next != self.piano_hover_note.get() {
                self.piano_hover_note.set(next);
                hover_changed = true;
            }
            if next_controller != self.piano_hover_controller.get() {
                self.piano_hover_controller.set(next_controller);
                hover_changed = true;
            }
        }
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
        // The Down gate derives from the same lane rect as the paint
        // divider and the value mappings (drag clamps ride the mapping
        // inverses), so the maximum value's cap — `span_top`, strictly
        // below this divider at every canvas height — stays reachable
        // by a press even when the lane is scaled under 100px.
        match event.phase {
            CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => hover_changed,
            CanvasPointerPhase::Down => {
                self.piano_hover_note.set(None);
                self.piano_hover_controller.set(None);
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
                    if lane == PianoControllerLane::NoteExpression {
                        let notes = self.piano_notes.get();
                        let Some(note) =
                            self.selected_note.get().and_then(|index| notes.get(index))
                        else {
                            return false;
                        };
                        if note.track_id != track_id {
                            return false;
                        }
                        let Some(core) = &self.core else {
                            return false;
                        };
                        let start_sample =
                            core.beats_to_samples(f64::from(note.start_beat.max(0.0)));
                        if event.button == Some(ame_ui::event::PointerButton::Secondary) {
                            // Right-click erases the nearest point within
                            // 6px in x and 8px in y (one undo step).
                            let parameter = piano_note_expression_parameter();
                            let existing_tag = match parameter {
                                hirari_core_bridge::mpe::NoteExpressionParameter::Pitch => {
                                    "pitch".to_owned()
                                }
                                hirari_core_bridge::mpe::NoteExpressionParameter::Pressure => {
                                    "pressure".to_owned()
                                }
                                hirari_core_bridge::mpe::NoteExpressionParameter::Timbre => {
                                    "timbre".to_owned()
                                }
                                hirari_core_bridge::mpe::NoteExpressionParameter::Controller(
                                    controller,
                                ) => format!("controller:{controller}"),
                            };
                            let existing: serde_json::Value = serde_json::from_str(
                                &core.midi_note_expression_json(track_id, start_sample, note.pitch),
                            )
                            .unwrap_or(serde_json::Value::Null);
                            let mut nearest: Option<(f64, u64)> = None;
                            for curve in existing.as_array().into_iter().flatten() {
                                if curve["parameter"].as_str() != Some(existing_tag.as_str()) {
                                    continue;
                                }
                                for point in curve["points"].as_array().into_iter().flatten() {
                                    let Some(offset_samples) = point["offset_samples"].as_u64()
                                    else {
                                        continue;
                                    };
                                    let Some(value) = point["value"].as_f64() else {
                                        continue;
                                    };
                                    let beat = core.samples_to_beats(
                                        start_sample.saturating_add(offset_samples),
                                    ) as f32;
                                    let x = f64::from(geometry.x_for_beat(beat));
                                    let y = f64::from(lane_y_for_note_expression(
                                        canvas_height,
                                        value as f32,
                                    ));
                                    let (dx, dy) = (x - event.x, y - event.y);
                                    if dx.abs() <= 6.0 && dy.abs() <= 8.0 {
                                        let distance = dx * dx + dy * dy;
                                        if nearest.is_none_or(|(best, _)| distance < best) {
                                            nearest = Some((distance, offset_samples));
                                        }
                                    }
                                }
                            }
                            if let Some((_, offset_samples)) = nearest {
                                if core.remove_midi_note_expression_point(
                                    track_id,
                                    start_sample,
                                    note.pitch,
                                    parameter,
                                    offset_samples,
                                ) {
                                    republish_notes_from_engine(core, &self.piano_notes);
                                    self.status.set("NOTE EXPRESSION POINT REMOVED".to_owned());
                                } else {
                                    self.status
                                        .set("NOTE EXPRESSION POINT REMOVE FAILED".to_owned());
                                }
                            } else {
                                self.status
                                    .set("NOTE EXPRESSION POINT NOT FOUND".to_owned());
                            }
                            return true;
                        }
                        let end_sample = core.beats_to_samples(f64::from(
                            note.start_beat.max(0.0) + note.length_beats.max(0.015625),
                        ));
                        let column_x = event.x.round().max(0.0) as i32;
                        begin_piano_note_expression_drag(PianoNoteExpressionDrag {
                            track_id,
                            start_sample,
                            pitch: note.pitch,
                            length_samples: end_sample.saturating_sub(start_sample).max(1),
                            parameter: piano_note_expression_parameter(),
                            line: event.modifiers.shift,
                            last_x: event.x,
                            points: vec![PianoNoteExpressionStrokePoint {
                                column_x,
                                beat: f64::from(geometry.beat_at_x(column_x as f32)),
                                value: note_expression_at_lane_y(canvas_height, event.y as f32),
                            }],
                        });
                        return true;
                    }
                    if lane != PianoControllerLane::Velocity {
                        if track_id == 0 {
                            return false;
                        }
                        let notes = self.piano_notes.get();
                        let region_id = piano_controller_lane_region(&notes, track_id);
                        if event.button == Some(ame_ui::event::PointerButton::Secondary) {
                            // Right-click erases the nearest lane point
                            // within 6px in x and 8px in y.
                            let Some(kind) = lane.kind() else {
                                return true;
                            };
                            let Some(core) = &self.core else {
                                self.status.set("CONTROLLER POINT REMOVE FAILED".to_owned());
                                return true;
                            };
                            let events =
                                core.clip_controller_events_lane(track_id, region_id, kind);
                            let mut nearest: Option<(f64, usize)> = None;
                            for (index, existing) in events.iter().enumerate() {
                                let beat = core.samples_to_beats(existing.sample) as f32;
                                let x = f64::from(geometry.x_for_beat(beat));
                                let y = f64::from(controller_lane_y(
                                    canvas_height,
                                    lane,
                                    existing.value,
                                ));
                                let (dx, dy) = (x - event.x, y - event.y);
                                if dx.abs() <= 6.0 && dy.abs() <= 8.0 {
                                    let distance = dx * dx + dy * dy;
                                    if nearest.is_none_or(|(best, _)| distance < best) {
                                        nearest = Some((distance, index));
                                    }
                                }
                            }
                            if let Some((_, index)) = nearest {
                                let mut remaining = events;
                                remaining.remove(index);
                                if core.set_clip_controller_events(
                                    track_id, region_id, kind, remaining,
                                ) {
                                    self.status.set("CONTROLLER LANE POINT REMOVED".to_owned());
                                } else {
                                    self.status.set("CONTROLLER POINT REMOVE FAILED".to_owned());
                                }
                            } else {
                                self.status
                                    .set("CONTROLLER LANE POINT NOT FOUND".to_owned());
                            }
                            return true;
                        }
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
                    if event.button == Some(ame_ui::event::PointerButton::Secondary) {
                        // Right-click resets the nearest note's velocity to
                        // the default as one undo entry (no entry when it
                        // already is the default).
                        if notes[global_index].velocity == 100 {
                            self.status.set("VELOCITY 100".to_owned());
                            return true;
                        }
                        let mut notes = notes.clone();
                        notes[global_index].velocity = 100;
                        self.replace_notes(notes);
                        self.status.set("VELOCITY RESET TO 100".to_owned());
                        return true;
                    }
                    // Note velocities live in 1..=127 (the VEL-
                    // button clamp and the commit clamp): the lane
                    // floor maps to raw 0, clamped here so the live
                    // preview is exactly what release commits.
                    let velocity = velocity_at_lane_y(canvas_height, event.y as f32).max(1);
                    let mut notes = notes.clone();
                    notes[global_index].velocity = velocity;
                    self.piano_notes.set(notes);
                    self.selected_note.set(Some(global_index));
                    self.selected_notes.set(Vec::new());
                    self.piano_velocity_drag = Some((event.y, event.x));
                    self.status.set(format!("VELOCITY {velocity}"));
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
                            voice: 0,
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
                            voice: 0,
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
                if let Some((drag_y, last_x)) = &mut self.piano_velocity_drag {
                    let canvas_height = self.piano_canvas_height;
                    let velocity = velocity_at_lane_y(canvas_height, event.y as f32).max(1);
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
                    *drag_y = event.y;
                    *last_x = event.x;
                    self.status.set(format!("VELOCITY {velocity}"));
                    return true;
                }
                if with_piano_note_expression_drag(|drag| {
                    let value = note_expression_at_lane_y(self.piano_canvas_height, event.y as f32);
                    let column_x = event.x.round().max(0.0) as i32;
                    let beat = f64::from(geometry.beat_at_x(column_x as f32));
                    let point = PianoNoteExpressionStrokePoint {
                        column_x,
                        beat,
                        value,
                    };
                    if drag.line {
                        // Shift draws a straight line: only the press
                        // point and the current pointer point.
                        drag.points.truncate(1);
                        if drag.points[0].column_x != column_x {
                            drag.points.push(point);
                        }
                    } else if drag.points.last().is_some_and(|last| {
                        last.column_x == column_x && drag.last_x.round() as i32 == column_x
                    }) {
                        if let Some(last) = drag.points.last_mut() {
                            last.beat = beat;
                            last.value = value;
                        }
                    } else if drag.last_x.round() as i32 != column_x {
                        drag.points.push(point);
                    }
                    drag.last_x = event.x;
                    self.status.set(format!("NOTE EXPRESSION {value:.2}"));
                })
                .is_some()
                {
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
                    return hover_changed;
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
                if let Some(drag) = take_piano_note_expression_drag() {
                    let Some(core) = self.core.clone() else {
                        self.status.set("NOTE EXPRESSION FAILED".to_owned());
                        return true;
                    };
                    // The stroke paints only the columns it crosses:
                    // existing points outside that span stay, points inside
                    // it are replaced (the same merge idiom the CC lanes
                    // use), and the stroke points come out in offset order.
                    let painted: Vec<i32> = drag.points.iter().map(|p| p.column_x).collect();
                    let span = painted
                        .iter()
                        .copied()
                        .min()
                        .zip(painted.iter().copied().max());
                    let existing_tag = match drag.parameter {
                        hirari_core_bridge::mpe::NoteExpressionParameter::Pitch => {
                            "pitch".to_owned()
                        }
                        hirari_core_bridge::mpe::NoteExpressionParameter::Pressure => {
                            "pressure".to_owned()
                        }
                        hirari_core_bridge::mpe::NoteExpressionParameter::Timbre => {
                            "timbre".to_owned()
                        }
                        hirari_core_bridge::mpe::NoteExpressionParameter::Controller(
                            controller,
                        ) => {
                            format!("controller:{controller}")
                        }
                    };
                    let existing: serde_json::Value =
                        serde_json::from_str(&core.midi_note_expression_json(
                            drag.track_id,
                            drag.start_sample,
                            drag.pitch,
                        ))
                        .unwrap_or(serde_json::Value::Null);
                    let mut merged: Vec<(u64, f32)> = Vec::new();
                    for curve in existing.as_array().into_iter().flatten() {
                        if curve["parameter"].as_str() != Some(existing_tag.as_str()) {
                            continue;
                        }
                        for point in curve["points"].as_array().into_iter().flatten() {
                            let Some(offset_samples) = point["offset_samples"].as_u64() else {
                                continue;
                            };
                            let Some(value) = point["value"].as_f64() else {
                                continue;
                            };
                            let sample = drag.start_sample.saturating_add(offset_samples);
                            let column = geometry
                                .x_for_beat(core.samples_to_beats(sample) as f32)
                                .round() as i32;
                            let inside =
                                span.is_some_and(|(start, end)| column >= start && column <= end);
                            if !inside && offset_samples <= drag.length_samples {
                                merged.push((offset_samples, value as f32));
                            }
                        }
                    }
                    for point in &drag.points {
                        let sample = core.beats_to_samples(point.beat.max(0.0));
                        let offset = sample.saturating_sub(drag.start_sample);
                        if offset <= drag.length_samples {
                            merged.push((offset, point.value.clamp(-1.0, 1.0)));
                        }
                    }
                    merged.sort_by_key(|(offset, _)| *offset);
                    let mut points: Vec<hirari_core_bridge::mpe::NoteExpressionPoint> = Vec::new();
                    for (offset, value) in merged {
                        match points.last_mut() {
                            Some(last) if last.offset_samples == offset => {
                                last.value = value;
                            }
                            _ => points.push(hirari_core_bridge::mpe::NoteExpressionPoint {
                                offset_samples: offset,
                                value,
                            }),
                        }
                    }
                    if points.is_empty() {
                        self.status.set("NOTE EXPRESSION FAILED".to_owned());
                        return true;
                    }
                    if core.set_midi_note_expression(
                        drag.track_id,
                        drag.start_sample,
                        drag.pitch,
                        drag.parameter,
                        points.clone(),
                    ) {
                        republish_notes_from_engine(&core, &self.piano_notes);
                        self.status
                            .set(format!("NOTE EXPRESSION {} POINTS", points.len()));
                    } else {
                        self.status.set("NOTE EXPRESSION FAILED".to_owned());
                    }
                    return true;
                }
                if let Some(drag) = take_piano_controller_drag() {
                    self.commit_controller_drag(drag);
                    return true;
                }
                if let Some((_, _)) = self.piano_velocity_drag.take() {
                    let notes = self.piano_notes.get();
                    // A press that never changed a velocity (or a
                    // drag back to the starting values) must not
                    // mint an empty undo entry: skip the replace
                    // when the mirror already matches the engine's
                    // canonical velocities.
                    let unchanged = self.core.as_ref().is_some_and(|core| {
                        let engine = parse_midi_notes(&core.midi_notes_json(), |samples| {
                            core.samples_to_beats(samples)
                        });
                        velocity_keys(&engine) == velocity_keys(&notes)
                    });
                    if !unchanged {
                        // Missing engine (init-failed run): the mirror
                        // preview above already moved, but there is no
                        // engine to commit it to, and `replace_notes`
                        // would swallow the release silently. Report on
                        // the same feedback line a core-present refusal
                        // uses (and the controller-lane commit in this
                        // file reports a missing core the same way). The
                        // engine comparison above cannot run without a
                        // core, so a release reports whenever a drag was
                        // armed, a no-change click included.
                        if self.core.is_none() {
                            self.set_transport_feedback("MIDI edit FAILED".to_owned());
                        } else {
                            self.replace_notes(notes);
                        }
                    }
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
                let _ = take_piano_note_expression_drag();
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
    fn piano_hover_tracks_note_under_idle_pointer() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 60, 100, 0, core.beats_to_samples(1.0));
        app.piano_track.set(track);
        let geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_geometry = geometry;
        app.piano_canvas_height = 200.0;
        app.refresh_arrange_state(&core);
        assert!(
            !app.piano_notes.get().is_empty(),
            "seeded MIDI note must mirror into the piano roll"
        );
        let hover_event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let y = f64::from(geometry.y_for_pitch(60)) + 5.0;
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Moved, 5.0, y)));
        assert_eq!(
            app.piano_hover_note.get(),
            Some(0),
            "Moved over a note must record its index"
        );
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Leave, 0.0, 0.0)));
        assert_eq!(app.piano_hover_note.get(), None);
    }

    #[test]
    fn piano_hover_tracks_velocity_bar_in_controller_lane() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 60, 100, 0, core.beats_to_samples(2.0));
        app.piano_track.set(track);
        let geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_geometry = geometry;
        app.piano_canvas_height = 200.0;
        set_piano_controller_lane(PianoControllerLane::Velocity);
        app.refresh_arrange_state(&core);
        let bar_x = app
            .piano_notes
            .get()
            .first()
            .map(|note| f64::from(geometry.x_for_beat(note.start_beat)))
            .expect("seeded note mirrors into the piano roll");
        let hover_event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let lane_y = 195.0;
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Moved, bar_x + 2.0, lane_y)));
        assert_eq!(app.piano_hover_note.get(), Some(0));
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Moved, bar_x + 40.0, lane_y)));
        assert_eq!(app.piano_hover_note.get(), None);
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Moved, bar_x, lane_y)));
        assert_eq!(app.piano_hover_note.get(), Some(0));
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Leave, 0.0, 0.0)));
        assert_eq!(app.piano_hover_note.get(), None);
    }

    #[test]
    fn piano_hover_tracks_controller_lane_event_point() {
        use crate::ameui::shell::draw_piano::{controller_lane_y, set_piano_controller_lane};
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_canvas_height = 200.0;
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::PitchBend);
        let bend = |beat: f64, value: i32| ClipControllerEventContract {
            track_id: track,
            region_id: 0,
            kind: ClipControllerKind::PitchBend,
            sample: core.beats_to_samples(beat),
            value,
        };
        assert!(core.set_clip_controller_events(
            track,
            0,
            ClipControllerKind::PitchBend,
            vec![bend(0.0, 0), bend(5.0, 8_191)],
        ));
        let event_x = f64::from(app.piano_geometry.x_for_beat(5.0));
        let event_y = f64::from(controller_lane_y(
            200.0,
            PianoControllerLane::PitchBend,
            8_191,
        ));
        let hover = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        assert!(app.on_piano_pointer(hover(CanvasPointerPhase::Moved, event_x, event_y)));
        assert_eq!(app.piano_hover_controller.get(), Some(1));
        assert_eq!(app.piano_hover_note.get(), None);
        assert!(app.on_piano_pointer(hover(CanvasPointerPhase::Moved, event_x - 40.0, event_y)));
        assert_eq!(app.piano_hover_controller.get(), None);
        assert!(app.on_piano_pointer(hover(CanvasPointerPhase::Moved, event_x, event_y)));
        assert_eq!(app.piano_hover_controller.get(), Some(1));
        assert!(app.on_piano_pointer(hover(CanvasPointerPhase::Leave, 0.0, 0.0)));
        assert_eq!(app.piano_hover_controller.get(), None);
        set_piano_controller_lane(lane_before);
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

    /// App on the piano roll with three notes (beats 1/2/3, velocities
    /// 90/80/70) at 10px per beat on a 200px canvas (velocity lane
    /// span y=164..=196), mirroring the controller-lane test setup.
    fn velocity_test_app() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        for (pitch, velocity, beat) in [(60u8, 90u8, 1.0), (64, 80, 2.0), (67, 70, 3.0)] {
            let start = core.beats_to_samples(beat);
            core.set_midi_note(track, pitch, velocity, start, core.beats_to_samples(0.5));
        }
        // Leak the context so the app's states outlive this helper
        // (the `app_with_notes` precedent in the keyboard tests).
        std::mem::forget(context);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_canvas_height = 200.0;
        (app, core, track)
    }

    fn engine_velocities(core: &HirariCore) -> Vec<u8> {
        parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .iter()
        .map(|note| note.velocity)
        .collect()
    }

    fn mirror_velocities(app: &HirariAmeApp) -> Vec<u8> {
        app.piano_notes
            .get()
            .iter()
            .map(|note| note.velocity)
            .collect()
    }

    #[test]
    fn velocity_lane_drag_paints_live_and_commits_as_one_undo_step() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);

        // Press the beat-1 bar at y=188 (velocity 32): the mirror
        // previews live, the engine stays untouched, and the status
        // names the live value.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert_eq!(mirror_velocities(&app), vec![32, 80, 70]);
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);
        assert_eq!(app.status.get(), "VELOCITY 32");
        assert_eq!(app.selected_note.get(), Some(0));

        // Dragging across to the lane top (y=164, velocity 127)
        // paints every bar the segment passes, the starting bar
        // included (the classic key-editor paint); a vertical-only
        // move then rides the last bar down to velocity 64 at y=180.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 30.0, 164.0)));
        assert_eq!(mirror_velocities(&app), vec![127, 127, 127]);
        assert_eq!(app.status.get(), "VELOCITY 127");
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 30.0, 180.0)));
        assert_eq!(mirror_velocities(&app), vec![127, 127, 64]);
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);

        // Release commits the whole paint as one note-list replace:
        // a single undo restores every velocity, redo replays them.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 30.0, 180.0)));
        assert!(app.piano_velocity_drag.is_none());
        assert_eq!(engine_velocities(&core), vec![127, 127, 64]);
        core.undo();
        assert_eq!(
            engine_velocities(&core),
            vec![90, 80, 70],
            "one undo must revert the whole velocity paint"
        );
        core.redo();
        assert_eq!(engine_velocities(&core), vec![127, 127, 64]);

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_drag_to_lane_bottom_clamps_to_one() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);

        // The lane floor maps to raw 0; note velocities live in
        // 1..=127 (the VEL- button clamp), so the live preview and
        // the commit both read 1 instead of the bar vanishing at 0.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 10.0, 196.0)));
        assert_eq!(mirror_velocities(&app)[0], 1);
        assert_eq!(app.status.get(), "VELOCITY 1");
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, 196.0)));
        assert_eq!(engine_velocities(&core), vec![1, 80, 70]);

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_click_without_change_mints_no_undo_entry() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        let top_before = core.undo_top_name();

        // Press the beat-1 bar exactly at its current velocity (90)
        // and release without moving: nothing changed, so no undo
        // entry may be minted for the click.
        let y = f64::from(crate::ameui::shell::draw_piano::lane_y_for_velocity(
            200.0, 90,
        ));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, y)));
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, y)));
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);
        assert_eq!(
            core.undo_top_name(),
            top_before,
            "a no-change velocity click must not push an undo entry"
        );

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_top_is_reachable_on_press_at_small_canvas_height() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        // 60px canvas: the lane scales to 24px (divider y=36, span
        // y=40..=56). Before the unification the mapping still used the
        // 40px lane, so velocity 127 painted at y=24 — above the
        // divider, in the note grid — and no press inside the painted
        // lane could reach it.
        app.piano_canvas_height = 60.0;
        let rect = piano_lane_rect(60.0);
        assert_eq!((rect.top, rect.span_top, rect.travel), (36.0, 40.0, 16.0));

        // Press the beat-1 bar exactly at the lane cap painted for
        // velocity 127: the Down gate (`y > lane_top`) passes and the
        // live preview plus status read 127.
        let cap_y = f64::from(rect.span_top);
        assert!(cap_y > f64::from(rect.top), "the cap clears the Down gate");
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, cap_y,)));
        assert_eq!(mirror_velocities(&app), vec![127, 80, 70]);
        assert_eq!(app.status.get(), "VELOCITY 127");
        assert!(app.piano_velocity_drag.is_some());

        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, cap_y)));
        assert_eq!(engine_velocities(&core), vec![127, 80, 70]);

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_cancel_discards_preview_and_lock_blocks_the_lane() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);

        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 20.0, 164.0)));
        assert_eq!(mirror_velocities(&app), vec![127, 127, 70]);
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Cancelled, 20.0, 164.0)));
        assert!(app.piano_velocity_drag.is_none());
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);

        // The arrange lock holds the lane too: press selects nothing
        // and arms no drag.
        app.arrange_locked.set(true);
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert!(app.piano_velocity_drag.is_none());
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_release_without_core_reports_instead_of_silently_swallowing() {
        let (mut app, _core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        // Engine-init-failed run mode: the roll still paints and the
        // lane still previews in the mirror, so the release commit
        // must report on the feedback line a core-present refusal
        // uses instead of silently swallowing the edit (the
        // controller-lane commit reports a missing core the same way).
        app.core = None;
        app.transport_feedback.set(None);

        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert_eq!(mirror_velocities(&app), vec![32, 80, 70]);
        assert_eq!(
            app.transport_feedback.get(),
            None,
            "the press is a preview only; the report belongs to the release"
        );

        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, 188.0)));
        assert!(app.piano_velocity_drag.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("MIDI edit FAILED")
        );

        // A click exactly at the pressed bar's current velocity also
        // reports: without a core there is no engine list to prove
        // the release a no-change, unlike the core-present skip.
        app.transport_feedback.set(None);
        let y = f64::from(crate::ameui::shell::draw_piano::lane_y_for_velocity(
            200.0, 32,
        ));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, y)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, y)));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("MIDI edit FAILED")
        );

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn previews_velocity_lane_drag() {
        let Ok(output) = std::env::var("HIRARI_VELOCITY_SHOT") else {
            return;
        };
        let (mut app, _core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        app.workspace_screen.set("MIDI".to_owned());
        app.screen_fade_from.set("MIDI".to_owned());
        app.screen_fade.set(1.0);

        // Mid-drag at velocity 127 across the first two bars: the
        // lane label and status carry the live value while the
        // painted bars preview in the mirror.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 20.0, 164.0)));
        assert_eq!(app.status.get(), "VELOCITY 127");
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        harness.app_mut().screen_fade.set(1.0);
        let _ = harness.advance_time_by(std::time::Duration::from_millis(220));
        let _ = harness.refresh();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn note_expression_lane_drag_commits_on_release_and_cancel_discards() {
        use crate::ameui::shell::draw_piano::{
            lane_y_for_note_expression, piano_note_expression_drag_snapshot,
            set_piano_controller_lane, set_piano_note_expression_parameter,
        };
        use hirari_core_bridge::mpe::NoteExpressionParameter;
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(8.0) - start;
        core.set_midi_note(track, 60, 100, start, length);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        app.selected_note.set(Some(0));
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_canvas_height = 200.0;
        set_piano_controller_lane(PianoControllerLane::NoteExpression);
        set_piano_note_expression_parameter(NoteExpressionParameter::Timbre);

        let center = f64::from(lane_y_for_note_expression(200.0, 0.0));
        let top = f64::from(lane_y_for_note_expression(200.0, 1.0));
        let bottom = f64::from(lane_y_for_note_expression(200.0, -1.0));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 0.0, center)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 20.0, top)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 40.0, bottom)));
        assert_eq!(
            core.midi_note_expression_json(track, start, 60),
            "[]",
            "the stroke is preview-only until release commits it"
        );
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 40.0, bottom)));

        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        assert_eq!(curves[0]["parameter"], serde_json::json!("timbre"));
        let points = curves[0]["points"].as_array().expect("points");
        assert_eq!(points.len(), 3);
        assert_eq!(points[0]["offset_samples"], 0);
        assert_eq!(points[0]["value"].as_f64(), Some(0.0));
        assert_eq!(points[1]["offset_samples"], core.beats_to_samples(2.0));
        let up = points[1]["value"].as_f64().expect("value");
        assert!((up - 1.0).abs() < 1.0e-5, "drawn at the lane top: {up}");
        assert_eq!(points[2]["offset_samples"], core.beats_to_samples(4.0));
        let down = points[2]["value"].as_f64().expect("value");
        assert!(
            (down + 1.0).abs() < 1.0e-5,
            "drawn at the lane bottom: {down}"
        );
        assert_eq!(app.status.get(), "NOTE EXPRESSION 3 POINTS");
        assert!(
            !app.piano_notes.get()[0].note_expression.is_empty(),
            "the committed curve must mirror back into the UI note"
        );

        // A second stroke only repaints the columns it crosses: points
        // outside its span keep their committed values.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, top)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 30.0, center)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 30.0, center)));
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        let merged: Vec<(u64, f64)> = curves[0]["points"]
            .as_array()
            .expect("points")
            .iter()
            .map(|point| {
                (
                    point["offset_samples"].as_u64().expect("offset"),
                    point["value"].as_f64().expect("value"),
                )
            })
            .collect();
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0], (0, 0.0));
        assert_eq!(merged[1].0, core.beats_to_samples(1.0));
        assert!((merged[1].1 - 1.0).abs() < 1.0e-5);
        assert_eq!(merged[2].0, core.beats_to_samples(3.0));
        assert!(merged[2].1.abs() < 1.0e-5);
        assert_eq!(merged[3].0, core.beats_to_samples(4.0));
        assert!((merged[3].1 + 1.0).abs() < 1.0e-5);
        assert_eq!(app.status.get(), "NOTE EXPRESSION 4 POINTS");

        // Right-click near a point erases it; a right-click with no point
        // nearby reports and leaves the curve alone.
        let mut erase = pointer(CanvasPointerPhase::Down, 30.0, center);
        erase.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(erase));
        assert_eq!(app.status.get(), "NOTE EXPRESSION POINT REMOVED");
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        let remaining: Vec<u64> = curves[0]["points"]
            .as_array()
            .expect("points")
            .iter()
            .map(|point| point["offset_samples"].as_u64().expect("offset"))
            .collect();
        assert_eq!(
            remaining,
            vec![0, core.beats_to_samples(1.0), core.beats_to_samples(4.0)]
        );
        let mut erase = pointer(CanvasPointerPhase::Down, 60.0, top);
        erase.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(erase));
        assert_eq!(app.status.get(), "NOTE EXPRESSION POINT NOT FOUND");
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        assert_eq!(curves[0]["points"].as_array().expect("points").len(), 3);

        // A cancelled stroke leaves the committed curve untouched.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 0.0, center)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 10.0, top)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Cancelled, 10.0, top)));
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        assert_eq!(curves[0]["points"].as_array().expect("points").len(), 3);
        assert!(piano_note_expression_drag_snapshot().is_none());

        // Shift-drag draws a straight line between the press and the
        // pointer: intermediate moves add no points, and the painted span
        // replaces the committed points inside it (columns 0 and 10 stay).
        let mut line_down = pointer(CanvasPointerPhase::Down, 20.0, top);
        line_down.modifiers.shift = true;
        assert!(app.on_piano_pointer(line_down));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 35.0, center)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 50.0, bottom)));
        let preview = piano_note_expression_drag_snapshot().expect("line drag must be active");
        assert_eq!(
            preview
                .points
                .iter()
                .map(|point| (point.column_x, point.value))
                .collect::<Vec<_>>(),
            vec![(20, 1.0), (50, -1.0)],
            "the line keeps only the press point and the pointer point"
        );
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 50.0, bottom)));
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        let line: Vec<(u64, f64)> = curves[0]["points"]
            .as_array()
            .expect("points")
            .iter()
            .map(|point| {
                (
                    point["offset_samples"].as_u64().expect("offset"),
                    point["value"].as_f64().expect("value"),
                )
            })
            .collect();
        assert_eq!(line.len(), 4);
        assert_eq!(line[0], (0, 0.0));
        assert_eq!(line[1], (core.beats_to_samples(1.0), 1.0));
        assert_eq!(line[2].0, core.beats_to_samples(2.0));
        assert!((line[2].1 - 1.0).abs() < 1.0e-5);
        assert_eq!(line[3].0, core.beats_to_samples(5.0));
        assert!((line[3].1 + 1.0).abs() < 1.0e-5);
        assert_eq!(app.status.get(), "NOTE EXPRESSION 4 POINTS");

        set_piano_controller_lane(PianoControllerLane::Velocity);
        set_piano_note_expression_parameter(NoteExpressionParameter::Timbre);
    }

    #[test]
    fn controller_lane_right_click_removes_the_nearest_point() {
        use crate::ameui::shell::draw_piano::{controller_lane_y, set_piano_controller_lane};
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_canvas_height = 200.0;
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::PitchBend);
        let bend = |beat: f64, value: i32| ClipControllerEventContract {
            track_id: track,
            region_id: 0,
            kind: ClipControllerKind::PitchBend,
            sample: core.beats_to_samples(beat),
            value,
        };
        assert!(core.set_clip_controller_events(
            track,
            0,
            ClipControllerKind::PitchBend,
            vec![bend(0.0, 0), bend(5.0, 8_191), bend(10.0, -8_192)],
        ));
        let top_y = f64::from(controller_lane_y(
            200.0,
            PianoControllerLane::PitchBend,
            8_191,
        ));
        let mut erase = pointer(CanvasPointerPhase::Down, 50.0, top_y);
        erase.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(erase));
        assert_eq!(app.status.get(), "CONTROLLER LANE POINT REMOVED");
        let remaining: Vec<(u64, i32)> = core
            .clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
            .into_iter()
            .map(|event| (event.sample, event.value))
            .collect();
        assert_eq!(
            remaining,
            vec![
                (core.beats_to_samples(0.0), 0),
                (core.beats_to_samples(10.0), -8_192)
            ]
        );
        let mut miss = pointer(CanvasPointerPhase::Down, 25.0, top_y);
        miss.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(miss));
        assert_eq!(app.status.get(), "CONTROLLER LANE POINT NOT FOUND");
        assert_eq!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                .len(),
            2
        );
        // A normal press still starts a stroke drag.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 60.0, top_y)));
        assert!(crate::ameui::shell::draw_piano::piano_controller_drag_snapshot().is_some());
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Cancelled, 60.0, top_y)));
        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_right_click_resets_the_nearest_note_to_default() {
        let (mut app, core, track) = velocity_test_app();
        let x = f64::from(velocity_bar_x(
            &app.piano_geometry,
            &app.piano_notes.get()[0],
        ));
        let mut reset = pointer(CanvasPointerPhase::Down, x, 180.0);
        reset.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(reset));
        assert_eq!(engine_velocities(&core), vec![100, 80, 70]);
        assert_eq!(mirror_velocities(&app), vec![100, 80, 70]);
        assert_eq!(app.status.get(), "VELOCITY RESET TO 100");
        assert!(app.piano_velocity_drag.is_none(), "no drag is armed");

        // One undo step restores the previous velocity.
        core.undo();
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);
        app.refresh_arrange_state(&core);
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);

        // Resetting the already-default velocity reports without an edit.
        core.set_midi_note(
            track,
            60,
            100,
            core.beats_to_samples(1.0),
            core.beats_to_samples(0.5),
        );
        app.refresh_arrange_state(&core);
        let mut already = pointer(CanvasPointerPhase::Down, x, 180.0);
        already.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(already));
        assert_eq!(app.status.get(), "VELOCITY 100");
    }
}
