(|| {


        if let Some((destination, clip)) = cross_track_preview {
            if let Some((lane, track)) = tracks
                .iter()
                .enumerate()
                .find(|(_, track)| track.id == destination)
            {
                let mixed = track.clips.iter().any(|item| item.midi != clip.midi);
                let (row_top, row_height) = geometry.clip_lane(lane, mixed, clip.midi);
                let [red, green, blue] = track.color;
                let top = y0 + f64::from(row_top);
                let bottom = top + f64::from(row_height);
                let row = Rect::new(x0 + header, top, x0 + width, bottom);
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(red, green, blue, 35),
                    None,
                    &row,
                );
                let start = clip.start_beat + self.move_delta_beats;
                let left = x_for_beat(start).max(x0 + header);
                let right = x_for_beat(start + clip.length_beats).min(x0 + width);
                if right > left && row_height > 6.0 {
                    let inner_height = f64::from((row_height - 4.0).clamp(2.0, 42.0));
                    let inner_top = top + (f64::from(row_height) - inner_height) / 2.0;
                    let ghost =
                        RoundedRect::new(left, inner_top, right, inner_top + inner_height, 4.0);
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(red, green, blue, 62),
                        None,
                        &ghost,
                    );
                    scene.stroke(
                        &Stroke::new(1.5),
                        Affine::IDENTITY,
                        Color::from_rgb8(red, green, blue),
                        None,
                        &ghost,
                    );
                }
            }
        }

        if tracks.iter().all(|track| track.clips.is_empty()) {
            let content_left = x0 + header;
            let center_x = content_left + (width - header) / 2.0;
            let center_y = y0 + height * 0.56;
            let card_width = (width - header - 32.0).clamp(240.0, 310.0);
            let card = RoundedRect::new(
                center_x - card_width / 2.0,
                center_y - 48.0,
                center_x + card_width / 2.0,
                center_y + 48.0,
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
            let bars = [8.0, 16.0, 11.0, 25.0, 15.0, 30.0, 13.0, 21.0, 9.0];
            for (index, bar_height) in bars.iter().enumerate() {
                let x = center_x - 32.0 + index as f64 * 8.0;
                let bar = RoundedRect::new(
                    x,
                    center_y - 27.0 - bar_height / 2.0,
                    x + 3.0,
                    center_y - 27.0 + bar_height / 2.0,
                    1.5,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().accent, 205),
                    None,
                    &bar,
                );
            }
            let card_left = center_x - card_width / 2.0;
            let text_left = card_left + 12.0;
            let text_width = card_width - 24.0;
            let title = "DROP AUDIO TO BEGIN";
            let title_width =
                f64::from(context.measure_text(title, 12.0, &bounds, None).0).min(text_width);
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                title,
                text_left + (text_width - title_width) / 2.0,
                center_y,
                title_width,
                18.0,
                12.0,
                context.theme().text,
                None,
                CanvasTextVAlign::Center,
            );
            let subtitle = "Drag a sound file onto this timeline";
            let subtitle_width =
                f64::from(context.measure_text(subtitle, 10.0, &bounds, None).0).min(text_width);
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                subtitle,
                text_left + (text_width - subtitle_width) / 2.0,
                center_y + 19.0,
                subtitle_width,
                16.0,
                10.0,
                context.theme().secondary_text,
                None,
                CanvasTextVAlign::Center,
            );
        }

        // Automation overlays: volume/pan polylines through each lane,
        // mirroring the automation values (read-only lanes until
        // AUTO mode; in AUTO mode the gesture preview replaces them).
        for (index, track) in tracks.iter().enumerate() {
            let top = y0 + f64::from(geometry.y_for_lane(index));
            let inner = (lane_height - 8.0).max(4.0);
            let preview_points =
                |lane: u32,
                 points: &[crate::ui_shared::arrange_model::AutomationPoint]|
                 -> Vec<crate::ui_shared::arrange_model::AutomationPoint> {
                    let mut points = points.to_vec();
                    if let Some(edit) = &self.auto_edit {
                        if edit.track_id == track.id && edit.lane == lane {
                            match edit.point_index {
                                Some(point_index) => {
                                    if let Some(point) = points.get_mut(point_index) {
                                        point.beat = (edit.orig_beat + edit.delta_beats).max(0.0);
                                        point.value += edit.delta_value;
                                    }
                                    // Group drag: the rest of the
                                    // selection previews by the same
                                    // delta from its own originals.
                                    for (other_index, other_beat, other_value) in &edit.others {
                                        if let Some(point) = points.get_mut(*other_index) {
                                            point.beat = (other_beat + edit.delta_beats).max(0.0);
                                            point.value = other_value + edit.delta_value;
                                        }
                                    }
                                }
                                None => {
                                    points.push(crate::ui_shared::arrange_model::AutomationPoint {
                                        curve:
                                            hirari_core_bridge::project_contracts::Curve::default(),
                                        beat: edit.orig_beat.max(0.0),
                                        value: (edit.orig_value + edit.delta_value).clamp(
                                            if lane == 0 { 0.0 } else { -1.0 },
                                            if lane == 0 { 2.0 } else { 1.0 },
                                        ),
                                    });
                                    points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
                                }
                            }
                        }
                    }
                    points
                };
            let volume_points = preview_points(0, &track.volume_automation);
            let pan_points = preview_points(1, &track.pan_automation);
            let mut draw_automation =
                |points: &[crate::ui_shared::arrange_model::AutomationPoint],
                 min_value: f32,
                 max_value: f32,
                 color: Color| {
                    let span = (max_value - min_value).max(f32::EPSILON);
                    for pair in points.windows(2) {
                        let (a, b) = (pair[0], pair[1]);
                        let y = |value: f32| {
                            top + 4.0 + inner * (1.0 - (value - min_value) / span) as f64
                        };
                        // Sample the left point's curve per segment
                        // (Step holds then jumps at the end point,
                        // Bézier eases) instead of a straight chord;
                        // the final sample lands exactly on `b`.
                        const SUBDIVISIONS: usize = 16;
                        let mut previous = (x_for_beat(a.beat), y(a.value));
                        for step in 1..=SUBDIVISIONS {
                            let amount = step as f32 / SUBDIVISIONS as f32;
                            let value = crate::ui_shared::arrange_model::automation_segment_value(
                                a.value, b.value, amount, a.curve,
                            );
                            let beat = a.beat + (b.beat - a.beat) * amount;
                            let current = (x_for_beat(beat), y(value));
                            scene.stroke(
                                &grid,
                                Affine::IDENTITY,
                                color,
                                None,
                                &Line::new(previous, current),
                            );
                            previous = current;
                        }
                    }
                };
            if !volume_points.is_empty() {
                draw_automation(
                    &volume_points,
                    0.0,
                    2.0,
                    themed(context.theme().accent, 220),
                );
            }
            if !pan_points.is_empty() {
                draw_automation(
                    &pan_points,
                    -1.0,
                    1.0,
                    Color::from_rgba8(120, 220, 240, 200),
                );
            }
            // Plugin-parameter lanes: every persisted lane draws in its own
            // accent (the AUTO lane cycler addresses them as lanes 2+).
            // Previewed points are kept for the selection outlines below.
            let mut plugin_previews: Vec<(
                usize,
                Vec<crate::ui_shared::arrange_model::AutomationPoint>,
            )> = Vec::new();
            for (lane_index, lane) in track.plugin_automation.iter().enumerate() {
                if lane.points.is_empty() {
                    continue;
                }
                let tint = match lane_index % 3 {
                    0 => Color::from_rgba8(232, 178, 110, 200),
                    1 => Color::from_rgba8(190, 160, 240, 200),
                    _ => Color::from_rgba8(150, 214, 190, 200),
                };
                let plugin_points = preview_points((lane_index + 2) as u32, &lane.points);
                draw_automation(&plugin_points, 0.0, 1.0, tint);
                plugin_previews.push((lane_index, plugin_points));
            }
            // Hover ring: the automation point under the idle pointer
            // on the active lane gets a soft halo so the hit target is
            // visible before pressing.
            let hover_auto = self.arrange_hover_auto.get();
            if hover_auto.0 == track.id && hover_auto.1 > 0 {
                let hover_index = (hover_auto.1 - 1) as usize;
                let lane = self.auto_lane.get();
                let hover_xy = match lane {
                    0 => volume_points.get(hover_index).map(|point| {
                        (
                            x_for_beat(point.beat),
                            top + 4.0 + inner * (1.0 - f64::from(point.value) / 2.0),
                        )
                    }),
                    1 => pan_points.get(hover_index).map(|point| {
                        (
                            x_for_beat(point.beat),
                            top + 4.0 + inner * (1.0 - (f64::from(point.value) + 1.0) / 2.0),
                        )
                    }),
                    _ => plugin_previews
                        .iter()
                        .find(|(lane_index, _)| (*lane_index + 2) as u32 == lane)
                        .and_then(|(_, points)| {
                            points.get(hover_index).map(|point| {
                                (
                                    x_for_beat(point.beat),
                                    top + 4.0 + inner * (1.0 - f64::from(point.value)),
                                )
                            })
                        }),
                };
                if let Some((x, y)) = hover_xy {
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        themed(context.theme().accent, 56),
                        None,
                        &Circle::new((x, y), 9.0),
                    );
                    scene.stroke(
                        &Stroke::new(1.4),
                        Affine::IDENTITY,
                        themed(context.theme().text, 190),
                        None,
                        &Circle::new((x, y), 6.0),
                    );
                }
            }
            // Multi-selection outlines: every selected point (primary
            // plus Shift-marquee extras) on the active lane gets a
            // bright ring at its previewed position, mirroring the
            // piano roll's multi-note frames. Painted after the lane
            // closures above are done with `scene`.
            if self.auto_track.get() == track.id {
                let selected =
                    effective_auto_points(self.auto_point.get(), &self.auto_points.get());
                if self.auto_lane.get() == 0 {
                    for index in &selected {
                        if let Some(point) = volume_points.get(*index) {
                            let x = x_for_beat(point.beat);
                            let y = top + 4.0 + inner * (1.0 - f64::from(point.value) / 2.0);
                            scene.stroke(
                                &Stroke::new(1.5),
                                Affine::IDENTITY,
                                themed(context.theme().text, 255),
                                None,
                                &Circle::new((x, y), 6.0),
                            );
                        }
                    }
                }
                if self.auto_lane.get() == 1 {
                    for index in &selected {
                        if let Some(point) = pan_points.get(*index) {
                            let x = x_for_beat(point.beat);
                            let y =
                                top + 4.0 + inner * (1.0 - (f64::from(point.value) + 1.0) / 2.0);
                            scene.stroke(
                                &Stroke::new(1.5),
                                Affine::IDENTITY,
                                themed(context.theme().text, 255),
                                None,
                                &Circle::new((x, y), 6.0),
                            );
                        }
                    }
                }
                for (lane_index, plugin_points) in &plugin_previews {
                    if self.auto_lane.get() == (*lane_index + 2) as u32 {
                        for index in &selected {
                            if let Some(point) = plugin_points.get(*index) {
                                let x = x_for_beat(point.beat);
                                let y = top + 4.0 + inner * (1.0 - f64::from(point.value));
                                scene.stroke(
                                    &Stroke::new(1.5),
                                    Affine::IDENTITY,
                                    themed(context.theme().text, 255),
                                    None,
                                    &Circle::new((x, y), 6.0),
                                );
                            }
                        }
                    }
                }
            }
        }

        for marker in &markers {
            let beat = match &chip_drag {
                Some(drag) if drag.crossed && drag.id == marker.id => drag.current_beat,
                _ => marker.beat,
            };
            let x = x_for_beat(beat as f32);
            let color = Color::from_rgb8(marker.color[0], marker.color[1], marker.color[2]);
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                Color::from_rgba8(
                    marker.color[0],
                    marker.color[1],
                    marker.color[2],
                    if hover_marker == marker.id { 168 } else { 90 },
                ),
                None,
                &Line::new((x, y0 + ruler), (x, y0 + height)),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                color,
                None,
                &Rect::new(x - 3.0, y0 + 4.0, x + 3.0, y0 + 12.0),
            );
        }

        // Punch locator: the independent punch points as a red range in
        // this canvas's ruler band (directly below the TimelineView
        // ruler, same beat geometry and header indent), shaded through
        // the lanes with edge lines at punch-in/out. The cycle brace
        // stays in the TimelineView above, so overlapping cycle and
        // punch ranges both render; punch is display-only here (no hit
        // testing), points are set from the transport buttons.
        if let Some((punch_start, punch_end)) = self
            .core
            .as_ref()
            .and_then(|core| super::transport_recording::punch_locator_range(core))
        {
            let punch_left = x_for_beat(punch_start as f32).max(x0 + header);
            let punch_right = x_for_beat(punch_end as f32).min(x0 + width);
            if punch_right > punch_left {
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(229, 72, 77, 84),
                    None,
                    &Rect::new(punch_left, y0, punch_right, y0 + ruler),
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(229, 72, 77, 36),
                    None,
                    &Rect::new(punch_left, y0 + ruler, punch_right, y0 + height),
                );
                scene.stroke(
                    &Stroke::new(1.2),
                    Affine::IDENTITY,
                    Color::from_rgba8(229, 72, 77, 230),
                    None,
                    &Line::new((punch_left, y0 + ruler), (punch_right, y0 + ruler)),
                );
                for edge_x in [x_for_beat(punch_start as f32), x_for_beat(punch_end as f32)] {
                    if edge_x >= x0 + header && edge_x <= x0 + width {
                        scene.stroke(
                            &Stroke::new(1.5),
                            Affine::IDENTITY,
                            Color::from_rgba8(229, 72, 77, 220),
                            None,
                            &Line::new((edge_x, y0), (edge_x, y0 + height)),
                        );
                    }
                }
                let label_width = f64::from(context.measure_text("PUNCH", 10.0, &bounds, None).0);
                if punch_right - punch_left > label_width + 8.0 {
                    context.draw_text_glyphs_in_rect(
                        scene,
                        &bounds,
                        "PUNCH",
                        punch_left + ((punch_right - punch_left - label_width) / 2.0).max(0.0),
                        y0,
                        label_width,
                        ruler,
                        10.0,
                        theme_text,
                        None,
                        CanvasTextVAlign::Center,
                    );
                }
            }
        }

        // Live Shift-marquee rectangle over the lanes.
        if let Some((x1, y1, x2, y2)) = self.arrange_marquee {
            let marquee = Rect::new(
                x0 + x1.min(x2),
                y0 + y1.min(y2),
                x0 + x1.max(x2),
                y0 + y1.max(y2),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().accent, 50),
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

        // The playhead is a bright neutral line over the colored arrangement.
        let playhead = self.playhead_beats.get();
        if (0.0..=f64::from(timeline_end)).contains(&playhead) {
            let x = x_for_beat(playhead as f32);
            if self.playing.get() {
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(245, 243, 255, 20),
                    None,
                    &Rect::new(x - 4.0, y0, x + 4.0, y0 + height),
                );
            }
            scene.stroke(
                &Stroke::new(2.0),
                Affine::IDENTITY,
                Color::from_rgb8(246, 244, 255),
                None,
                &Line::new((x, y0), (x, y0 + height)),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(246, 244, 255),
                None,
                &RoundedRect::new(x - 4.0, y0, x + 4.0, y0 + 7.0, 2.0),
            );
        }
    
})()
