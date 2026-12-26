(|| {
    for (index, track) in tracks.iter().enumerate() {
        let top = y0 + f64::from(geometry.y_for_lane(index));
        if selected_clip.map(|(selected_track, _)| selected_track).unwrap_or(inspector_track_id) == track.id {
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(37, 34, 52),
                None,
                &Rect::new(x0 + 3.0, top + 1.0, x0 + header, top + lane_height - 1.0),
            );
        } else if hover_track == track.id {
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(44, 40, 61),
                None,
                &Rect::new(x0 + 3.0, top + 1.0, x0 + header, top + lane_height - 1.0),
            );
        }
        scene.stroke(&grid, Affine::IDENTITY, themed(context.theme().surface_border, 255), None, &Line::new((x0, top), (x0 + width, top)));
        //Lane color strip, as in the header.
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgb8(track.color[0], track.color[1], track.color[2]),
            None,
            &Rect::new(x0, top, x0 + 5.0, top + lane_height),
        );
        //Track strips are full DAW channel headers rather than simple lane labels: color identity, index, name, M/S/arm controls and a
        //compact live level hint all sit inside the header frame.
        let number = (index + 1).to_string();
        let compact = header < 175.0;
        //Compact headers drop the lane number: at 900px the 120px header otherwise leaves ~25px for the track name (\"Dr…\"/\"C…\").
        //The lane order is visible anyway.
        if !compact {
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &number,
                x0 + 8.0,
                top,
                21.0,
                lane_height,
                9.0,
                Color::from_rgb8(
                    (f32::from(track.color[0]) * 0.75 + 62.0).min(255.0) as u8,
                    (f32::from(track.color[1]) * 0.75 + 62.0).min(255.0) as u8,
                    (f32::from(track.color[2]) * 0.75 + 62.0).min(255.0) as u8,
                ),
                None,
                CanvasTextVAlign::Center,
            );
        }
        let icon_size = if compact { 14.0_f64 } else { 18.0_f64 };
        let icon_size = icon_size.min(lane_height - 2.0).max(0.0);
        draw_arrange_track_icon(
            scene,
            &track.name,
            icon_size,
            x0 + if compact { 8.0 } else { 28.0 },
            top + (lane_height - icon_size) / 2.0,
            Color::from_rgb8(track.color[0], track.color[1], track.color[2]),
        );
        let name_left = x0 + if compact { 26.0 } else { 51.0 };
        let name_width = (x0 + geometry.track_control_rect(0).0 - 4.0 - name_left).max(0.0);
        let font_size = if compact { 11.0 } else { 12.0 };
        let name = context.elide_text(&track.name, name_width as f32, font_size, &bounds, None);
        context.draw_text_glyphs_in_rect(
            scene,
            &bounds,
            &name,
            name_left,
            top,
            name_width,
            lane_height,
            font_size,
            theme_text,
            None,
            CanvasTextVAlign::Center,
        );
        for (control, label, enabled, color) in [
            (0, "M", track.muted, Color::from_rgb8(234, 122, 153)),
            (1, "S", track.solo, Color::from_rgb8(250, 200, 112)),
            (2, "R", track.record_armed, Color::from_rgb8(242, 102, 135)),
        ] {
            let (left, offset_y, button_size) = geometry.track_control_rect(control);
            let left = x0 + left;
            let top = top + offset_y;
            let control_fit = Affine::translate((left, top)) * Affine::scale(button_size / 22.0);
            let paths = track_control_paths();
            if control == 2 {
                if let Some(outer_ring) = paths.get(1) {
                    scene.fill(Fill::NonZero, control_fit, themed(context.theme().surface_border, 150), None, outer_ring);
                }
                if let Some(inner_ring) = paths.get(2) {
                    scene.stroke(&Stroke::new(1.0), control_fit, if enabled { color } else { theme_secondary }, None, inner_ring);
                }
                if enabled {
                    if let Some(center_dot) = paths.get(3) {
                        scene.fill(Fill::NonZero, control_fit, color, None, center_dot);
                    }
                }
                continue;
            }
            if let Some(button) = paths.first() {
                scene.fill(Fill::NonZero, control_fit, if enabled { color } else { themed(context.theme().surface_border, 150) }, None, button);
                scene.stroke(&Stroke::new(0.8), control_fit, Color::from_rgba8(112, 105, 141, 150), None, button);
            }
            let label_width = f64::from(context.measure_text(label, 10.0, &bounds, None).0);
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                label,
                left + (button_size - label_width) / 2.0,
                top,
                label_width,
                button_size,
                10.0,
                if enabled { Color::from_rgb8(24, 22, 35) } else { theme_secondary },
                None,
                CanvasTextVAlign::Center,
            );
        }
        //Horizontal activity meters begin at the edge of the timeline, like the reference's short green level bars beside each lane.
        let meter_x = x0 + header + 2.0;
        let meter_y = top + lane_height - 9.0;
        let meter_well = RoundedRect::new(meter_x, meter_y, meter_x + 22.0, meter_y + 6.0, 2.0);
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgb8(37, 54, 56), None, &meter_well);
        let meter_level = f64::from(track_levels.get(&track.id).copied().unwrap_or_default());
        let meter_active = RoundedRect::new(meter_x, meter_y, meter_x + 22.0 * meter_level, meter_y + 6.0, 2.0);
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgb8(69, 220, 151), None, &meter_active);
        let mixed = track.has_mixed_clips();
        if pencil_active && track.accepts_midi_notes() {
            let (row_y, row_height) = geometry.clip_lane(index, mixed, true);
            let row_y = y0 + f64::from(row_y);
            let shape = Rect::new(x0 + header, row_y + 1.0, x0 + width, row_y + f64::from(row_height) - 1.0);
            scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(track.color[0], track.color[1], track.color[2], 24), None, &shape);
        }
        for clip in &track.clips {
            let (clip_lane_top, clip_lane_height) = geometry.clip_lane(index, mixed, clip.midi);
            let clip_height = f64::from((clip_lane_height - 4.0).clamp(2.0, 42.0));
            let selected = selected_clip == Some((track.id, clip.id))
                || selected_clips.contains(&(track.id, clip.id))
                || (selected_clip.is_none() && selected_clips.is_empty() && inspector_track_id == track.id);
            let hovered = !selected && hover_clip == (track.id, clip.id);
            //Live move preview: the dragged clip follows the pointer until release commits it (`drag-current-delta`); selected group
            //members preview the same delta on their own lanes.
            let group_preview = !clip.locked
                && !(clip.midi && clip.midi_onsets.is_none())
                && move_group.contains(&(track.id, clip.id))
                && (move_lane_offset == 0 || move_dest_lane.is_some_and(|dest| index as i32 + move_lane_offset == dest as i32));
            let drag_delta = if (self.move_clip == Some((track.id, clip.id)) && self.move_destination == Some(track.id)) || group_preview {
                self.move_delta_beats
            } else {
                0.0
            };
            let mut clip_x = x_for_beat(clip.start_beat + drag_delta);
            let mut clip_width = (f64::from(clip.length_beats) * px_per_beat).max(4.0) - 2.0;
            if self.trim_clip == Some((track.id, clip.id)) {
                match self.trim_edge {
                    TrimEdge::Left => {
                        clip_x += f64::from(self.trim_delta_beats) * px_per_beat;
                        clip_width -= f64::from(self.trim_delta_beats) * px_per_beat;
                    }
                    TrimEdge::Right => {
                        clip_width += f64::from(self.trim_delta_beats) * px_per_beat;
                    }
                }
                clip_width = clip_width.max(2.0);
            }
            let clip_y = y0 + f64::from(clip_lane_top) + (f64::from(clip_lane_height) - clip_height) / 2.0;
            let clip_paths = clip_body_paths();
            let clip_fit = Affine::translate((clip_x, clip_y)) * Affine::scale_non_uniform(clip_width / 100.0, clip_height / 30.0);
            //Copy-drag ghost: the original stays visible at its pre-drag position while the copy follows the pointer.
            if self.move_copy
                && drag_delta != 0.0
                && ((self.move_clip == Some((track.id, clip.id)) && self.move_destination == Some(track.id)) || (group_preview && move_lane_offset == 0))
            {
                let origin_x = x_for_beat(clip.start_beat);
                let ghost_rect = Rect::new(origin_x, clip_y, origin_x + clip_width, clip_y + clip_height);
                scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(track.color[0], track.color[1], track.color[2], 90), None, &ghost_rect);
                scene.stroke(&Stroke::new(1.5), Affine::IDENTITY, Color::from_rgb8(track.color[0], track.color[1], track.color[2]), None, &ghost_rect);
            }
            //Give every region a restrained colour bloom so the song reads as layered, playable material at a glance. The reference
            //keeps this depth on unselected clips too; only drawing a halo for the selected region made the rest of the arrangement
            //look like flat wireframes.
            if !selected {
                scene.draw_blurred_rounded_rect(
                    Affine::IDENTITY,
                    Rect::new(clip_x - 0.5, clip_y - 0.5, clip_x + clip_width + 0.5, clip_y + clip_height + 0.5),
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 8),
                    3.0,
                    1.5,
                );
            }
            if selected {
                scene.draw_blurred_rounded_rect(
                    Affine::IDENTITY,
                    Rect::new(clip_x - 1.0, clip_y - 1.0, clip_x + clip_width + 1.0, clip_y + clip_height + 1.0),
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 16),
                    3.0,
                    2.5,
                );
            }
            //A shared SVG body gives all clips the same rounded silhouette, top glint and lower edge. Track colour is data, while the
            //shape stays an independently editable component asset. A muted clip keeps its place in the arrangement but drops to a
            //ghost fill with an M badge — the region is still there, it is just not contributing audio.
            let body_alpha = if clip.locked {
                //Locked reads muted-plus-sealed: the clip is clearly present but nothing can happen to it.
                if selected {
                    44
                } else {
                    30
                }
            } else if clip.muted {
                if selected {
                    52
                } else {
                    38
                }
            } else if selected {
                140
            } else if hovered {
                124
            } else {
                104
            };
            if let Some(body) = clip_paths.first() {
                scene.fill(Fill::NonZero, clip_fit, Color::from_rgba8(track.color[0], track.color[1], track.color[2], body_alpha), None, body);
                scene.stroke(
                    &Stroke::new(if selected {
                        1.7
                    } else if hovered {
                        1.15
                    } else {
                        0.8
                    }),
                    clip_fit,
                    Color::from_rgba8(
                        (f32::from(track.color[0]) * 0.78 + 52.0).min(255.0) as u8,
                        (f32::from(track.color[1]) * 0.78 + 52.0).min(255.0) as u8,
                        (f32::from(track.color[2]) * 0.78 + 52.0).min(255.0) as u8,
                        if selected {
                            126
                        } else if hovered {
                            108
                        } else {
                            72
                        },
                    ),
                    None,
                    body,
                );
            }
            if let Some(highlight) = clip_paths.get(1) {
                scene.stroke(
                    &Stroke::new(0.75),
                    clip_fit,
                    Color::from_rgba8(
                        255,
                        255,
                        255,
                        if selected {
                            52
                        } else if hovered {
                            36
                        } else {
                            24
                        },
                    ),
                    None,
                    highlight,
                );
            }
            if clip.muted {
                let badge = RoundedRect::new(clip_x + 3.0, clip_y + clip_height - 13.0, clip_x + 13.0, clip_y + clip_height - 3.0, 2.5);
                scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(214, 118, 142, 210), None, &badge);
                if let Some(canvas_context) = Some(context) {
                    canvas_context.draw_text_glyphs_in_rect(
                        scene,
                        &bounds,
                        "M",
                        clip_x + 3.0,
                        clip_y + clip_height - 13.0,
                        10.0,
                        10.0,
                        8.0,
                        Color::from_rgb8(24, 22, 35),
                        None,
                        CanvasTextVAlign::Center,
                    );
                }
            }
            if clip.locked {
                let badge =
                    RoundedRect::new(clip_x + clip_width - 13.0, clip_y + clip_height - 13.0, clip_x + clip_width - 3.0, clip_y + clip_height - 3.0, 2.5);
                scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(226, 174, 88, 210), None, &badge);
                context.draw_text_glyphs_in_rect(
                    scene,
                    &bounds,
                    "L",
                    clip_x + clip_width - 13.0,
                    clip_y + clip_height - 13.0,
                    10.0,
                    10.0,
                    8.0,
                    Color::from_rgb8(30, 24, 12),
                    None,
                    CanvasTextVAlign::Center,
                );
            }
            if let Some(lower_edge) = clip_paths.get(2) {
                scene.stroke(&Stroke::new(0.8), clip_fit, Color::from_rgba8(7, 6, 14, 116), None, lower_edge);
            }
            if selected {
                let halo = RoundedRect::new(clip_x - 0.8, clip_y - 0.8, clip_x + clip_width + 0.8, clip_y + clip_height + 0.8, 3.8);
                scene.stroke(
                    &Stroke::new(2.0),
                    Affine::IDENTITY,
                    Color::from_rgba8(
                        (f32::from(track.color[0]) * 0.78 + 52.0).min(255.0) as u8,
                        (f32::from(track.color[1]) * 0.78 + 52.0).min(255.0) as u8,
                        (f32::from(track.color[2]) * 0.78 + 52.0).min(255.0) as u8,
                        50,
                    ),
                    None,
                    &halo,
                );
            }
            //Waveform peaks, as in the dock: 128 pairs windowed by trim (and flipped when reversed), drawn only when the clip is wide
            //enough to read (48px gate, as in the dock).
            if clip.midi {
                let clip_end = clip.start_beat + clip.length_beats;
                let notes = midi_notes
                    .iter()
                    .filter(|note| note.track_id == track.id && note.start_beat < clip_end && note.start_beat + note.length_beats > clip.start_beat)
                    .collect::<Vec<_>>();
                if let (Some(low), Some(high)) = (notes.iter().map(|note| note.pitch).min(), notes.iter().map(|note| note.pitch).max()) {
                    let pitch_span = f64::from(high.saturating_sub(low).max(1));
                    for note in notes {
                        let left = x_for_beat(note.start_beat + drag_delta).max(clip_x + 2.0);
                        let right = x_for_beat(note.start_beat + note.length_beats + drag_delta).min(clip_x + clip_width - 2.0);
                        if right <= left {
                            continue;
                        }
                        //Keep very short notes legible when the whole song is zoomed to fit. This affects only the overview paint; MIDI
                        //timing remains untouched.
                        let right = right.max(left + 4.0).min(clip_x + clip_width - 2.0);
                        let pitch_offset = f64::from(note.pitch.saturating_sub(low));
                        let note_height = (clip_height / 11.0).clamp(2.4, 3.8);
                        let note_y = clip_y + clip_height - 3.0 - (pitch_offset / pitch_span) * (clip_height - 7.0) - note_height;
                        let note_rect = RoundedRect::new(left, note_y, right, note_y + note_height, 1.5);
                        let note_color = Color::from_rgb8(
                            (f32::from(track.color[0]) * 0.88 + 30.0).min(255.0) as u8,
                            (f32::from(track.color[1]) * 0.78 + 24.0).min(255.0) as u8,
                            (f32::from(track.color[2]) * 0.86 + 24.0).min(255.0) as u8,
                        );
                        scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &note_rect);
                    }
                }
            }
            if !clip.midi {
                if let Some(points) = peaks.get(&(track.id, clip.id)) {
                    if points.len() >= 2 && clip_width >= 14.0 {
                        //Slip preview: the dragged clip's source window shifts inside the fixed body while the engine call waits for
                        //release, so the contents visibly slide under a stationary frame.
                        let slip_shift = if self.slip_clip == Some((track.id, clip.id)) {
                            self.slip_delta_beats / clip.length_beats.max(0.0001) * (clip.trim_end - clip.trim_start).max(0.0001)
                        } else {
                            0.0
                        };
                        let (trim_start, trim_end) =
                            ((f64::from(clip.trim_start) + f64::from(slip_shift)).max(0.0), (f64::from(clip.trim_end) + f64::from(slip_shift)).min(1.0));
                        let trim_start = trim_start as f32;
                        let trim_end = trim_end as f32;
                        let span = trim_end - trim_start;
                        let mid_y = clip_y + clip_height / 2.0;
                        let max_peak = points.chunks_exact(2).flat_map(|pair| [pair[0].abs(), pair[1].abs()]).fold(0.0_f32, f32::max);
                        let normalization = if max_peak > 0.001 {
                            //Per-clip view normalization keeps quiet sources legible. This is display-only gain; playback and engine
                            //levels are intact.
                            (0.82 / max_peak).clamp(1.0, 32.0)
                        } else {
                            1.0
                        };
                        //Keep the filled envelope inside the clip body, with enough headroom that its own colour does not drown out the
                        //timeline's lane tint.
                        let amp = clip_height * 0.40;
                        let source_bins = points.len() / 2;
                        //The same source envelope covers each repetition. Limit work by screen pixels, not by the number of source bins
                        //across all repetitions combined.
                        let visible_bins = ((clip_width - 10.0) / 1.25).clamp(1.0, 8192.0) as usize;
                        let bin_width = (clip_width - 10.0) / visible_bins as f64;
                        //Warp markers redistribute where each source moment lands on the timeline. The draw maps every visual bin
                        //through the same piecewise-linear map playback uses, so the silhouette shows the stretched material, not the
                        //unstretched file.
                        let warp_map: Option<(Vec<(f32, f32)>, f32, f32)> = if !clip.warp_markers.is_empty() {
                            let source_window = if clip.source_length > 0 { clip.source_length as f32 } else { 0.0 };
                            let pass: Option<f32> = self.core.as_ref().map(|core| {
                                let start = core.beats_to_samples(f64::from(clip.start_beat.max(0.0)));
                                let single_pass = f64::from(clip.start_beat) + f64::from(clip.length_beats) / f64::from(clip.loop_count.max(1));
                                (core.beats_to_samples(single_pass.max(f64::from(clip.start_beat))) - start) as f32
                            });
                            match (pass, source_window > 0.0) {
                                (Some(pass), true) if pass > 0.0 => {
                                    let mut sorted: Vec<(f32, f32)> = clip
                                        .warp_markers
                                        .iter()
                                        .map(|(source, timeline)| (*source as f32 / source_window, *timeline as f32 / pass))
                                        .collect();
                                    sorted.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
                                    let mut points: Vec<(f32, f32)> = Vec::with_capacity(sorted.len() + 2);
                                    if sorted.first().map(|(source, _)| *source > 0.0).unwrap_or(true) {
                                        points.push((0.0, 0.0));
                                    }
                                    points.extend(sorted);
                                    if points.last().map(|(source, _)| *source < 1.0).unwrap_or(true) {
                                        points.push((1.0, 1.0));
                                    }
                                    Some((points, span, source_window))
                                }
                                _ => None,
                            }
                        } else {
                            None
                        };
                        let warp_source_fraction = |warp_map: &Option<(Vec<(f32, f32)>, f32, f32)>, loop_fraction: f32| -> f32 {
                            match warp_map {
                                Some((points, _span, source_window)) => {
                                    let upper = points.partition_point(|(_, timeline)| *timeline <= loop_fraction);
                                    let (left, right) = if upper == 0 {
                                        (&points[0], &points[1])
                                    } else if upper >= points.len() {
                                        (&points[points.len() - 2], &points[points.len() - 1])
                                    } else {
                                        (&points[upper - 1], &points[upper])
                                    };
                                    let timeline_delta = right.1 - left.1;
                                    if timeline_delta <= 0.0 {
                                        return left.0;
                                    }
                                    let fraction = (loop_fraction - left.1) / timeline_delta;
                                    let mapped = left.0 + fraction * (right.0 - left.0);
                                    mapped.clamp(0.0, *source_window) / *source_window
                                }
                                None => loop_fraction,
                            }
                        };
                        let mut upper = Vec::with_capacity(visible_bins + 1);
                        let mut lower = Vec::with_capacity(visible_bins + 1);
                        for pair in 0..visible_bins {
                            let fraction = pair as f32 / visible_bins as f32;
                            //Region peaks describe one source pass. Map each visual loop back into that pass so a repeated clip shows
                            //repeated waveform detail.
                            let loop_position = fraction * clip.loop_count.max(1) as f32;
                            let loop_fraction = loop_position.fract();
                            let mapped = if clip.reverse {
                                1.0 - warp_source_fraction(&warp_map, loop_fraction)
                            } else {
                                warp_source_fraction(&warp_map, loop_fraction)
                            };
                            let source = ((trim_start + mapped * span) * source_bins as f32).floor().min(source_bins.saturating_sub(1) as f32) as usize;
                            if points.len() < (source + 1) * 2 {
                                continue;
                            }
                            let x = clip_x + 5.0 + pair as f64 * bin_width;
                            //Peaks draw exactly what the engine decoded: no per-track-name shaping, no synthesized swells. What the
                            //user sees must be their audio, or the view lies about the take.
                            let high = (points[source * 2] * normalization).clamp(-1.0, 1.0);
                            let low = (points[source * 2 + 1] * normalization).clamp(-1.0, 1.0);
                            upper.push((x, mid_y - f64::from(high) * amp));
                            lower.push((x, mid_y - f64::from(low) * amp));
                        }
                        let end_x = clip_x + clip_width - 5.0;
                        if let Some((_, y)) = upper.last().copied() {
                            upper.push((end_x, y));
                        }
                        if let Some((_, y)) = lower.last().copied() {
                            lower.push((end_x, y));
                        }
                        if let (Some(first), Some(last)) = (upper.first().copied(), lower.last().copied()) {
                            let mut waveform = vello::kurbo::BezPath::new();
                            waveform.move_to(first);
                            for point in upper.iter().skip(1) {
                                waveform.line_to(*point);
                            }
                            waveform.line_to(last);
                            for point in lower.iter().rev().skip(1) {
                                waveform.line_to(*point);
                            }
                            waveform.close_path();
                            let waveform_color = Color::from_rgba8(
                                (f32::from(track.color[0]) * 0.88 + 30.0).min(255.0) as u8,
                                (f32::from(track.color[1]) * 0.78 + 24.0).min(255.0) as u8,
                                (f32::from(track.color[2]) * 0.86 + 24.0).min(255.0) as u8,
                                200,
                            );
                            //Draw the decoded min/max envelope as one translucent waveform silhouette. Stacks of isolated vertical
                            //lines read like a barcode at overview zoom, unlike a DAW clip.
                            scene.fill(Fill::NonZero, Affine::IDENTITY, waveform_color, None, &waveform);
                        }
                    }
                }
            }
            //Audio-only clip surgery surfaces: fade wedges over the waveform, the draggable fade handles on the top edge and — on the
            //selected clip — the gain line. All three share the hit-test geometry in `arrange_canvas_model`, so what you can grab is
            //exactly what you can see.
            if !clip.midi && clip_width >= 48.0 {
                let audio_lane = track.kind == "Audio" || track.kind == "Vocal";
                let (fade_in, fade_out, gain) = {
                    let mut values = (clip.fade_in, clip.fade_out, clip.gain);
                    if let Some((preview_track, preview_clip, preview_in, preview_out)) = self.clip_fade_preview {
                        if preview_track == track.id && preview_clip == clip.id {
                            values.0 = preview_in;
                            values.1 = preview_out;
                        }
                    }
                    if let Some((preview_track, preview_clip, preview_gain)) = self.clip_gain_preview {
                        if preview_track == track.id && preview_clip == clip.id {
                            values.2 = preview_gain;
                        }
                    }
                    values
                };
                let fade = |fraction: f32| f64::from(fraction.clamp(0.0, 1.0)) * clip_width;
                //Dimmed wedges: the area the fade still suppresses. The wedge boundary follows the clip's fade shape: gain(t) at t
                //across the zone, boundary at 1-gain from the top (gain 0 at the edge meets the bottom). Linear reproduces the old
                //straight diagonal exactly.
                if fade_in > 0.001 {
                    let zone = fade(fade_in);
                    let mut wedge = vello::kurbo::BezPath::new();
                    wedge.move_to((clip_x, clip_y));
                    wedge.line_to((clip_x + zone, clip_y));
                    for step in (0..=FADE_WEDGE_SAMPLES).rev() {
                        let t = step as f64 / FADE_WEDGE_SAMPLES as f64;
                        let gain = f64::from(fade_curve_shape(t as f32, clip.fade_in_shape));
                        wedge.line_to((clip_x + t * zone, clip_y + (1.0 - gain) * clip_height));
                    }
                    wedge.close_path();
                    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(6, 5, 12, 118), None, &wedge);
                }
                if fade_out > 0.001 {
                    //Mirrored like the core renderer: gain across the out-zone is shape(1-t), so the boundary at 1-gain runs from the
                    //top of the zone to the bottom of the clip edge.
                    let zone = fade(fade_out);
                    let zone_x = clip_x + clip_width - zone;
                    let mut wedge = vello::kurbo::BezPath::new();
                    wedge.move_to((clip_x + clip_width, clip_y));
                    wedge.line_to((zone_x, clip_y));
                    for step in 0..=FADE_WEDGE_SAMPLES {
                        let t = step as f64 / FADE_WEDGE_SAMPLES as f64;
                        let gain = f64::from(fade_curve_shape((1.0 - t) as f32, clip.fade_out_shape));
                        wedge.line_to((zone_x + t * zone, clip_y + (1.0 - gain) * clip_height));
                    }
                    wedge.close_path();
                    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(6, 5, 12, 118), None, &wedge);
                }
                if audio_lane && selected {
                    let handle_color = Color::from_rgba8(238, 236, 250, 225);
                    let hover_handle = self.arrange_hover_handle.get();
                    for (handle_kind, handle_x) in [(1u8, clip_x + fade(fade_in)), (2u8, clip_x + clip_width - fade(fade_out))] {
                        let hovered = hover_handle == (track.id, clip.id, handle_kind);
                        let pad = if hovered { 1.5 } else { 0.0 };
                        let handle = RoundedRect::new(handle_x - 2.5 - pad, clip_y - 0.5 - pad, handle_x + 2.5 + pad, clip_y + 4.5 + pad, 1.2);
                        if hovered {
                            scene.fill(
                                Fill::NonZero,
                                Affine::IDENTITY,
                                Color::from_rgba8(150, 214, 190, 70),
                                None,
                                &RoundedRect::new(handle_x - 7.0, clip_y - 4.0, handle_x + 7.0, clip_y + 9.0, 3.0),
                            );
                        }
                        scene.fill(Fill::NonZero, Affine::IDENTITY, handle_color, None, &handle);
                    }
                    //The gain line: position maps gain 0..2 to the body, unity at the middle; the right end carries the grab handle.
                    let gain_hovered = hover_handle == (track.id, clip.id, 3);
                    let line_y = f64::from(clip_gain_line_y(clip_lane_top, clip_lane_height, gain)) + y0;
                    let dragging = matches!(self.clip_gain_preview, Some((id, cid, _)) if id == track.id && cid == clip.id);
                    scene.stroke(
                        &Stroke::new(if dragging {
                            1.4
                        } else if gain_hovered {
                            1.2
                        } else {
                            0.9
                        }),
                        Affine::IDENTITY,
                        Color::from_rgba8(255, 250, 235, if dragging || gain_hovered { 220 } else { 150 }),
                        None,
                        &Line::new((clip_x + 2.0, line_y), (clip_x + clip_width - 2.0, line_y)),
                    );
                    let pad = if gain_hovered { 1.8 } else { 0.0 };
                    let handle =
                        RoundedRect::new(clip_x + clip_width - 6.5 - pad, line_y - 2.5 - pad, clip_x + clip_width - 1.5 + pad, line_y + 2.5 + pad, 1.2);
                    if gain_hovered {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(150, 214, 190, 70),
                            None,
                            &RoundedRect::new(clip_x + clip_width - 10.0, line_y - 7.0, clip_x + clip_width + 2.0, line_y + 7.0, 3.0),
                        );
                    }
                    scene.fill(Fill::NonZero, Affine::IDENTITY, handle_color, None, &handle);
                }
            }
            //Comp take sub-lanes: one row per take inside the clip body (the same partition `comp_take_at` hit-tests, so paint and
            //gesture cannot drift). Rows always paint at the partitioned height; the drag gesture engages only when rows clear the 8px
            //floor. Each row's base is the track color darkened (alternating by row), the ranges the active comp already assigns to
            //that take are filled lightened on their own row, and a live swipe drag paints its working range steel-blue on the grabbed
            //take's row.
            if !clip.comp_takes.is_empty() {
                let rows = geometry.comp_take_rows(clip_lane_top, clip_lane_height, clip.comp_takes.len());
                let comp_drag = self.comp_lane_drag().filter(|drag| drag.track_id == track.id && drag.clip_id == clip.id);
                for (row_index, ((row_top, row_height), take)) in rows.iter().zip(clip.comp_takes.iter()).enumerate() {
                    let row_y = y0 + f64::from(*row_top);
                    let row_h = f64::from(*row_height);
                    let shade = if row_index % 2 == 0 { 0.45 } else { 0.62 };
                    let base = Rect::new(clip_x, row_y, clip_x + clip_width, row_y + (row_h - 1.0).max(1.0));
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(
                            (f32::from(track.color[0]) * shade) as u8,
                            (f32::from(track.color[1]) * shade) as u8,
                            (f32::from(track.color[2]) * shade) as u8,
                            if clip.muted { 90 } else { 165 },
                        ),
                        None,
                        &base,
                    );
                    //The take's own comp ranges, lightened on its row.
                    if let Some(core) = self.core.as_ref() {
                        for segment in &take.segments {
                            let seg_x1 = x_for_beat(core.samples_to_beats(segment.start) as f32).clamp(clip_x, clip_x + clip_width);
                            let seg_x2 = x_for_beat(core.samples_to_beats(segment.end()) as f32).clamp(clip_x, clip_x + clip_width);
                            if seg_x2 - seg_x1 < 1.0 {
                                continue;
                            }
                            let seg_rect = Rect::new(seg_x1, row_y, seg_x2, row_y + (row_h - 1.0).max(1.0));
                            scene.fill(
                                Fill::NonZero,
                                Affine::IDENTITY,
                                Color::from_rgba8(
                                    (f32::from(track.color[0]) * 0.82 + 48.0).min(255.0) as u8,
                                    (f32::from(track.color[1]) * 0.82 + 48.0).min(255.0) as u8,
                                    (f32::from(track.color[2]) * 0.82 + 48.0).min(255.0) as u8,
                                    if clip.muted { 105 } else { 205 },
                                ),
                                None,
                                &seg_rect,
                            );
                        }
                    }
                    //Live swipe range on the grabbed take's row.
                    if let Some(drag) = &comp_drag {
                        if drag.take_index == row_index {
                            let drag_x1 = x_for_beat(drag.anchor_beat.min(drag.current_beat)).clamp(clip_x, clip_x + clip_width);
                            let drag_x2 = x_for_beat(drag.anchor_beat.max(drag.current_beat)).clamp(clip_x, clip_x + clip_width);
                            if drag_x2 > drag_x1 {
                                let steel_blue = Color::from_rgba8(76, 138, 190, 215);
                                let drag_rect = Rect::new(drag_x1, row_y, drag_x2, row_y + (row_h - 1.0).max(1.0));
                                scene.fill(Fill::NonZero, Affine::IDENTITY, steel_blue, None, &drag_rect);
                                scene.stroke(&Stroke::new(1.2), Affine::IDENTITY, Color::from_rgba8(140, 190, 235, 240), None, &drag_rect);
                            }
                        }
                    }
                }
            }
            //Warp markers: diamonds pinned at each marker's timeline position (source anchors from the engine map). Shown whenever the
            //clip carries markers; the warp tool makes them grabbable targets, so the paint is always live.
            if !clip.midi && !clip.warp_markers.is_empty() {
                if let Some(core) = self.core.as_ref() {
                    let region_start = core.beats_to_samples(f64::from(clip.start_beat.max(0.0)));
                    for (source, timeline) in &clip.warp_markers {
                        let _ = source;
                        let beat = core.samples_to_beats(region_start + *timeline);
                        let x = x_for_beat(beat as f32);
                        if x < clip_x || x > clip_x + clip_width {
                            continue;
                        }
                        let y_mid = clip_y + clip_height / 2.0;
                        let half = 3.5;
                        let mut diamond = vello::kurbo::BezPath::new();
                        diamond.move_to((x, y_mid - half));
                        diamond.line_to((x + half, y_mid));
                        diamond.line_to((x, y_mid + half));
                        diamond.line_to((x - half, y_mid));
                        diamond.close_path();
                        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(255, 208, 138, 235), None, &diamond);
                        scene.stroke(&Stroke::new(0.8), Affine::IDENTITY, Color::from_rgba8(40, 38, 55, 235), None, &diamond);
                    }
                }
            }
            //Hitpoint ticks: small accent diamonds pinned at each hitpoint's timeline position along the clip's top edge (distinct from
            //the mid-height warp diamonds above). Source samples convert through the clip's source_offset and spf; a looped clip
            //repeats the set per pass. Ticks closer than 6px to the previous painted tick are skipped so dense sets stay legible at
            //overview zoom. During a hitpoint drag the working set paints instead of the mirrored set (the drag commits on release).
            if !clip.midi && (!clip.hitpoints.is_empty() || self.warp_working.is_some()) {
                let working_hitpoints: Option<Vec<u64>> = self
                    .warp_working
                    .as_ref()
                    .filter(|drag| drag.hitpoint_mode && drag.track_id == track.id && drag.clip_id == clip.id)
                    .map(|drag| drag.markers.iter().map(|(source, _)| *source).collect());
                let sources = working_hitpoints.unwrap_or_else(|| clip.hitpoints.clone());
                //Too narrow to read: a 6px diamond cannot sit legibly on a sub-diamond-wide clip.
                if !sources.is_empty() && clip_width >= 6.0 {
                    if let Some(core) = self.core.as_ref() {
                        if let Some((span, source_window, spf)) = self.hitpoint_conversion(clip) {
                            let region_start = core.beats_to_samples(f64::from(clip.start_beat.max(0.0)));
                            let tick_y = clip_y + (clip_height.min(8.0) / 2.0).max(2.0);
                            let half = 3.0;
                            let tick_color = Color::from_rgba8(77, 141, 217, 235);
                            let mut last_x = f64::NEG_INFINITY;
                            for pass in 0..clip.loop_count.max(1).min(4096) {
                                let pass_start = region_start.saturating_add(span.saturating_mul(pass as u64));
                                //Stop once this pass starts past the clip's right edge.
                                let pass_start_x = x_for_beat(core.samples_to_beats(pass_start) as f32);
                                if pass_start_x > clip_x + clip_width {
                                    break;
                                }
                                for source in &sources {
                                    let Some(rel) = hitpoint_timeline_offset(*source, clip.source_offset, source_window, spf) else {
                                        continue;
                                    };
                                    if rel >= span {
                                        continue;
                                    }
                                    let beat = core.samples_to_beats(pass_start + rel);
                                    let x = x_for_beat(beat as f32);
                                    if x < clip_x || x > clip_x + clip_width {
                                        continue;
                                    }
                                    if x - last_x < 6.0 {
                                        continue;
                                    }
                                    last_x = x;
                                    let mut diamond = vello::kurbo::BezPath::new();
                                    diamond.move_to((x, tick_y - half));
                                    diamond.line_to((x + half, tick_y));
                                    diamond.line_to((x, tick_y + half));
                                    diamond.line_to((x - half, tick_y));
                                    diamond.close_path();
                                    scene.fill(Fill::NonZero, Affine::IDENTITY, tick_color, None, &diamond);
                                    scene.stroke(&Stroke::new(0.8), Affine::IDENTITY, Color::from_rgba8(40, 38, 55, 235), None, &diamond);
                                }
                            }
                        }
                    }
                }
            }
        }
        //Overlap crossfade zones mirror the engine's auto-derive contract: two unmuted clips that share timeline time are crossfaded
        //(capped at 8192 samples, larger existing fades preserved), and the lane must show exactly that. Muted clips get no crossfade
        //and paint none.
        let mut sorted: Vec<&crate::ui_shared::arrange_model::ArrangeClip> = track.clips.iter().filter(|clip| !clip.muted).collect();
        sorted.sort_by(|a, b| a.start_beat.partial_cmp(&b.start_beat).unwrap_or(std::cmp::Ordering::Equal));
        for pair in sorted.windows(2) {
            let (prev, next) = (pair[0], pair[1]);
            let prev_end = prev.start_beat + prev.length_beats;
            if next.start_beat >= prev_end {
                continue;
            }
            let zone_start_beat = next.start_beat.max(prev.start_beat);
            let cap_beats = self.core.as_ref().map(|core| core.samples_to_beats(8192) as f32).unwrap_or(8192.0 / 48000.0 * 120.0 / 60.0);
            let zone_beats = (prev_end - next.start_beat).min(cap_beats);
            if zone_beats <= 0.0 {
                continue;
            }
            let zone_x0 = x_for_beat(zone_start_beat);
            let zone_x1 = x_for_beat(zone_start_beat + zone_beats);
            if zone_x1 - zone_x0 < 2.0 {
                continue;
            }
            let zone_clip_height = (lane_height - 4.0).clamp(2.0, 42.0);
            let zone_y0 = top + (lane_height - zone_clip_height) / 2.0;
            let zone_y1 = zone_y0 + zone_clip_height;
            let zone_fill = Rect::new(zone_x0, zone_y0, zone_x1, zone_y1);
            scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(255, 255, 255, 26), None, &zone_fill);
            let x_curve = Stroke::new(1.0);
            let mut left_to_right = vello::kurbo::BezPath::new();
            left_to_right.move_to((zone_x0, zone_y0));
            left_to_right.line_to((zone_x1, zone_y1));
            let mut right_to_left = vello::kurbo::BezPath::new();
            right_to_left.move_to((zone_x1, zone_y0));
            right_to_left.line_to((zone_x0, zone_y1));
            scene.stroke(&x_curve, Affine::IDENTITY, Color::from_rgba8(255, 255, 255, 120), None, &left_to_right);
            scene.stroke(&x_curve, Affine::IDENTITY, Color::from_rgba8(255, 255, 255, 120), None, &right_to_left);
        }
    }
    include!("draw_arrange_cross_track_preview.rs")
})()
