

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
    include!("piano_pointer_velocity_lane.rs")
    }

}
