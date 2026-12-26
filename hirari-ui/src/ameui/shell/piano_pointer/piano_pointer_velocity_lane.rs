(|| {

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
    
})()
