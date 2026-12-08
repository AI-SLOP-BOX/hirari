//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use super::draw_piano::{
    velocity_at_lane_y, velocity_bar_x, velocity_note_at, PIANO_VELOCITY_LANE,
};
use crate::ameui::*;

impl HirariAmeApp {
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
}
