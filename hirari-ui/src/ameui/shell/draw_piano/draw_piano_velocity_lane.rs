(|| {

        if selected_lane == PianoControllerLane::Velocity {
            let selected = self.selected_note.get();
            for (global_index, note) in notes.iter().enumerate() {
                if note.track_id != track_id || (drum && !(35..=81).contains(&note.pitch)) {
                    continue;
                }
                if note.velocity == 0 {
                    continue;
                }
                let x = x_for_beat(note.start_beat);
                if x < x0 - 6.0 || x > x0 + width + 6.0 {
                    continue;
                }
                let top_y = f64::from(lane_y_for_velocity(
                    f64::from(bounds.height) as f32,
                    note.velocity,
                )) + y0;
                let is_selected =
                    selected == Some(global_index) || multi_notes.contains(&global_index);
                let is_hovered = hover_note == Some(global_index) && !is_selected;
                let bar_alpha = if is_selected {
                    235_u8
                } else if is_hovered {
                    215_u8
                } else {
                    150_u8
                };
                let bar_half = if is_hovered { 2.0 } else { 1.5 };
                let bar_top = themed(context.theme().accent, bar_alpha);
                let accent_rgb = context.theme().accent.to_rgba8().to_u8_array();
                let bar_bottom = Color::from_rgba8(
                    (f32::from(accent_rgb[0]) * 0.55) as u8,
                    (f32::from(accent_rgb[1]) * 0.55) as u8,
                    (f32::from(accent_rgb[2]) * 0.55) as u8,
                    (f32::from(bar_alpha) * 0.35) as u8,
                );
                let bar_gradient = vello::peniko::Gradient::new_linear(
                    (0.0, top_y),
                    (0.0, y0 + height - 2.0),
                )
                .with_stops([(0.0, bar_top), (1.0, bar_bottom)]);
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    &bar_gradient,
                    None,
                    &RoundedRect::new(x - bar_half, top_y, x + bar_half, y0 + height - 2.0, 1.0),
                );
                // A cap dot marks the exact velocity value like a fader tip.
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().accent, 255),
                    None,
                    &Circle::new(
                        (x, top_y),
                        if is_selected {
                            2.4
                        } else if is_hovered {
                            2.2
                        } else {
                            1.8
                        },
                    ),
                );
            }
            // During a velocity drag the lane label carries the live
            // paint value (the drag's current y through the lane
            // mapping, clamped like the commit), so the number under
            // the pointer reads at a glance.
            let lane_label = match self.piano_velocity_drag {
                Some((drag_y, _)) => format!(
                    "VEL {} · DRAG",
                    velocity_at_lane_y(f64::from(bounds.height) as f32, drag_y as f32).max(1)
                ),
                None => "VELOCITY".to_owned(),
            };
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &lane_label,
                x0 + 4.0,
                y0 + height - 12.0,
                104.0,
                11.0,
                8.5,
                context.theme().secondary_text,
                None,
                CanvasTextVAlign::Top,
            );
        } else if let Some(kind) = selected_lane.kind() {
            // Pitch-bend / CC lane: the track-scoped core lane (see
            // `piano_controller_lane_region`), merged with the
            // in-flight stroke preview so the drag reads live before
            // the release commit.
            let region_id = piano_controller_lane_region(&notes, track_id);
            let canvas_height = bounds.height;
            let active_drag = piano_controller_drag_snapshot().filter(|drag| {
                drag.track_id == track_id
                    && drag.region_id == region_id
                    && drag.lane == selected_lane
            });
            let mut events = self
                .core
                .as_ref()
                .map(|core| core.clip_controller_events_lane(track_id, region_id, kind))
                .unwrap_or_default();
            if let (Some(drag), Some(core)) = (&active_drag, &self.core) {
                let stroke_events =
                    controller_stroke_events(&drag.points, track_id, region_id, kind, |beat| {
                        core.beats_to_samples(beat)
                    });
                let stroke_columns: Vec<i32> =
                    drag.points.iter().map(|point| point.column_x).collect();
                events = apply_controller_stroke(events, stroke_events, &stroke_columns, |event| {
                    geometry
                        .x_for_beat(core.samples_to_beats(event.sample) as f32)
                        .round() as i32
                });
            }
            // Flat baseline across the roll width (bend center zero /
            // CC zero): an empty lane still reads as a lane.
            let baseline_y = y0
                + f64::from(controller_lane_y(
                    canvas_height,
                    selected_lane,
                    controller_lane_baseline_value(selected_lane),
                ));
            scene.stroke(
                &Stroke::new(1.0),
                Affine::IDENTITY,
                themed(context.theme().secondary_text, 150),
                None,
                &Line::new((x0, baseline_y), (x0 + width, baseline_y)),
            );
            // Event points: CC lanes use the velocity-bar idiom (bar
            // from the value down to the lane floor plus a cap dot);
            // pitch bend draws a dot per point. A step line then joins
            // the points (horizontal hold, vertical jump).
            let mut points: Vec<(f64, f64)> = Vec::new();
            let hovered_event = if active_drag.is_none() {
                hover_controller.and_then(|index| events.get(index))
            } else {
                None
            };
            if let Some(core) = &self.core {
                for (event_index, event) in events.iter().enumerate() {
                    let beat = core.samples_to_beats(event.sample) as f32;
                    let x = x_for_beat(beat);
                    if x < x0 - 6.0 || x > x0 + width + 6.0 {
                        continue;
                    }
                    let y = y0
                        + f64::from(controller_lane_y(canvas_height, selected_lane, event.value));
                    points.push((x, y));
                    let is_hovered = active_drag.is_none() && hover_controller == Some(event_index);
                    if is_hovered {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            themed(context.theme().accent, 64),
                            None,
                            &Circle::new((x, y), 7.0),
                        );
                    }
                    if selected_lane == PianoControllerLane::PitchBend {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            themed(context.theme().accent, 255),
                            None,
                            &Circle::new((x, y), if is_hovered { 3.2 } else { 2.0 }),
                        );
                    } else {
                        let half = if is_hovered { 2.0 } else { 1.5 };
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            themed(context.theme().accent, if is_hovered { 230 } else { 150 }),
                            None,
                            &RoundedRect::new(x - half, y, x + half, y0 + height - 2.0, 1.0),
                        );
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            themed(context.theme().accent, 255),
                            None,
                            &Circle::new((x, y), if is_hovered { 2.4 } else { 1.8 }),
                        );
                    }
                }
            }
            if !points.is_empty() {
                let step_line = Stroke::new(1.5);
                let mut previous = points[0];
                for current in &points[1..] {
                    // Horizontal hold at the previous value, then the
                    // vertical jump to this event's value.
                    scene.stroke(
                        &step_line,
                        Affine::IDENTITY,
                        themed(context.theme().accent, 220),
                        None,
                        &Line::new((previous.0, previous.1), (current.0, previous.1)),
                    );
                    scene.stroke(
                        &step_line,
                        Affine::IDENTITY,
                        themed(context.theme().accent, 220),
                        None,
                        &Line::new((current.0, previous.1), (current.0, current.1)),
                    );
                    previous = *current;
                }
                let last = points[points.len() - 1];
                scene.stroke(
                    &step_line,
                    Affine::IDENTITY,
                    themed(context.theme().accent, 220),
                    None,
                    &Line::new((last.0, last.1), (x0 + width, last.1)),
                );
            }
            let lane_label = if active_drag.is_some() {
                format!("{} · DRAG", selected_lane.commit_label())
            } else if let Some(event) = hovered_event {
                format!("{} · {}", selected_lane.commit_label(), event.value)
            } else {
                selected_lane.commit_label().to_owned()
            };
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &lane_label,
                x0 + 4.0,
                y0 + height - 12.0,
                176.0,
                11.0,
                8.5,
                context.theme().secondary_text,
                None,
                CanvasTextVAlign::Top,
            );
        }
        // Live Shift-marquee rectangle over the roll.
        if let Some((x1, y1, x2, y2)) = self.piano_marquee {
            let marquee = Rect::new(
                x0 + x1.min(x2),
                y0 + y1.min(y2),
                x0 + x1.max(x2),
                y0 + y1.max(y2),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().accent, 60),
                None,
                &marquee,
            );
            scene.stroke(
                &Stroke::new(1.0),
                Affine::IDENTITY,
                themed(context.theme().accent, 220),
                None,
                &marquee,
            );
        }
        if visible.is_empty() {
            let center_x = x0 + width * 0.56;
            let center_y = y0 + height * 0.54;
            let card = RoundedRect::new(
                center_x - 165.0,
                center_y - 43.0,
                center_x + 165.0,
                center_y + 43.0,
                14.0,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().surface, 220),
                None,
                &card,
            );
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                themed(context.theme().accent, 90),
                None,
                &card,
            );
            for (index, (x, y, note_width)) in [
                (-33.0, -23.0, 18.0),
                (-11.0, -14.0, 26.0),
                (19.0, -28.0, 18.0),
            ]
            .iter()
            .enumerate()
            {
                let note = RoundedRect::new(
                    center_x + x,
                    center_y + y,
                    center_x + x + note_width,
                    center_y + y + 7.0,
                    3.0,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().accent, 190 + index as u8 * 20),
                    None,
                    &note,
                );
            }
            context.draw_text_glyphs(
                scene,
                &bounds,
                "WRITE THE FIRST NOTES",
                center_x - 81.0,
                center_y + 1.0,
                12.0,
                context.theme().text,
                None,
            );
            context.draw_text_glyphs(
                scene,
                &bounds,
                "Click and drag to draw · drag a note to move it",
                center_x - 130.0,
                center_y + 22.0,
                10.0,
                context.theme().secondary_text,
                None,
            );
        }
        let playhead = self.playhead_beats.get();
        if playhead.is_finite()
            && playhead >= window_start
            && playhead <= window_end
            && (0.0..=f64::from(timeline_end)).contains(&playhead)
        {
            let x = x_for_beat(playhead as f32);
            scene.stroke(
                &Stroke::new(2.0),
                Affine::IDENTITY,
                Color::from_rgb8(48, 209, 88),
                None,
                &Line::new((x, y0), (x, y0 + height)),
            );
        }
    
})()
