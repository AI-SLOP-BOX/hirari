

impl HirariAmeApp {

    fn overview_window(&self) -> (f32, f32, f32) {
        let duration = self.timeline_end_beats.get().max(1.0);
        let visible = (duration / self.arrange_zoom.get().max(1.0)).min(duration);
        let start = self
            .arrange_scroll_beats
            .get()
            .clamp(0.0, duration - visible);
        (duration, start, visible)
    }

    pub(in crate::ameui) fn draw_arrange_overview(
        &mut self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
    ) {
        self.arrange_overview_width = bounds.width;
        let (duration, start, visible) = self.overview_window();
        let tracks = visible_arrange_tracks(self.tracks.get());
        let x = f64::from(bounds.x);
        let y = f64::from(bounds.y);
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        let x_for_beat =
            |beat: f32| x + 4.0 + f64::from((beat / duration).clamp(0.0, 1.0)) * (width - 8.0);
        let background = RoundedRect::new(x + 0.5, y + 0.5, x + width - 0.5, y + height - 0.5, 5.0);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgb8(19, 18, 31),
            None,
            &background,
        );
        scene.stroke(
            &Stroke::new(1.0),
            Affine::IDENTITY,
            Color::from_rgb8(55, 49, 77),
            None,
            &background,
        );
        let row = (height - 8.0) / tracks.len().max(1) as f64;
        let end_x = x_for_beat(duration);
        for (index, track) in tracks.iter().enumerate() {
            let top = y + 4.0 + index as f64 * row;
            let [r, g, b] = track.color;
            for clip in &track.clips {
                let left = x_for_beat(clip.start_beat);
                let right = x_for_beat(clip.start_beat + clip.length_beats)
                    .max(left + 0.7)
                    .min(end_x);
                if left < right {
                    let band = Rect::new(left, top, right, top + row * 0.78);
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(r, g, b, if clip.muted { 85 } else { 210 }),
                        None,
                        &band,
                    );
                }
            }
        }
        let window = RoundedRect::new(
            x_for_beat(start),
            y + 2.5,
            x_for_beat(start + visible),
            y + height - 2.5,
            2.0,
        );
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(204, 191, 249, 12),
            None,
            &window,
        );
        scene.stroke(
            &Stroke::new(1.0),
            Affine::IDENTITY,
            Color::from_rgba8(204, 191, 249, 160),
            None,
            &window,
        );
        let playhead = x_for_beat(self.playhead_beats.get() as f32);
        scene.stroke(
            &Stroke::new(1.0),
            Affine::IDENTITY,
            Color::from_rgb8(235, 232, 247),
            None,
            &Line::new((playhead, y + 3.0), (playhead, y + height - 3.0)),
        );
    }

    pub(in crate::ameui) fn on_arrange_overview_pointer(
        &mut self,
        event: CanvasPointerEvent,
    ) -> bool {
        let width = self.arrange_overview_width - 8.0;
        if width <= 0.0 {
            return false;
        }
        let (duration, start, visible) = self.overview_window();
        let beat = (((event.x as f32 - 4.0) / width).clamp(0.0, 1.0)) * duration;
        match event.phase {
            CanvasPointerPhase::Down
                if event.button.is_none()
                    || event.button == Some(ame_ui::event::PointerButton::Primary) =>
            {
                self.arrange_overview_grab = Some(if (start..=start + visible).contains(&beat) {
                    beat - start
                } else {
                    visible * 0.5
                });
            }
            CanvasPointerPhase::Cancelled => return self.arrange_overview_grab.take().is_some(),
            CanvasPointerPhase::Moved | CanvasPointerPhase::Up => {}
            _ => return false,
        }
        let Some(grab) = self.arrange_overview_grab else {
            return false;
        };
        self.arrange_scroll_beats
            .set((beat - grab).clamp(0.0, duration - visible));
        if event.phase == CanvasPointerPhase::Up {
            self.arrange_overview_grab = None;
        }
        true
    }

    /// Draws the arrangement (ruler, lanes, clips, markers, playhead) as
    /// vector shapes, honoring the current zoom/scroll window, clip
    /// selection, and live drag previews (move/trim/slip). Text is
    /// painted inside the canvas: section and segment labels, lane
    /// numbers and names, M/S/arm controls, and clip badges.
    /// Scene coordinates are absolute window pixels, offset by `bounds`.
    pub(in crate::ameui) fn draw_arrange(
        &mut self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {

        let x0 = f64::from(bounds.x);
        let y0 = f64::from(bounds.y);
        let _ = y0;
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        self.arrange_bounds = (bounds.x, bounds.y, bounds.width, bounds.height);
        let tracks = self.tracks.get();
        let peak_pairs = self.mixer_peaks.get();
        let track_levels: HashMap<_, _> = tracks
            .iter()
            .zip(peak_pairs.chunks_exact(2))
            .map(|(track, pair)| (track.id, pair[0].abs().max(pair[1].abs()).min(1.0)))
            .collect();
        let tracks = visible_arrange_tracks(tracks);
        let pencil_active = self.arrange_tool.get() == 1 && !self.arrange_locked.get();
        let cross_track_preview = self.move_clip.and_then(|(source, id)| {
            let destination = self.move_destination.filter(|track| *track != source)?;
            let clip = tracks
                .iter()
                .find(|track| track.id == source)?
                .clips
                .iter()
                .find(|clip| clip.id == id)?;
            Some((destination, clip))
        });
        let selected_clip = self.selected_clip.get();
        let selected_clips = self.selected_clips.get();
        let hover_clip = self.arrange_hover_clip.get();
        let hover_track = self.arrange_hover_track.get();
        // Group-drag preview: selection members ride the grabbed clip's
        // delta (lane-shifted when the drop lane differs).
        let move_group: Vec<(u32, i32)> = if self.move_clip.is_some() {
            let mut group = selected_clips.clone();
            if let Some(primary) = selected_clip {
                if !group.contains(&primary) {
                    group.push(primary);
                }
            }
            group
        } else {
            Vec::new()
        };
        let move_dest_lane = self
            .move_destination
            .and_then(|id| tracks.iter().position(|track| track.id == id));
        let move_src_lane = self
            .move_clip
            .and_then(|(id, _)| tracks.iter().position(|track| track.id == id));
        let move_lane_offset: i32 = match (move_dest_lane, move_src_lane) {
            (Some(dest), Some(src)) => dest as i32 - src as i32,
            _ => 0,
        };
        let inspector_track_id = self.piano_track.get();
        let peaks = self.clip_peaks.get();
        let midi_notes = self.piano_notes.get();
        let markers = self.markers.get();
        let measure_starts = self.measure_starts.get();
        let timeline_end = self.timeline_end_beats.get();
        // TimelineView owns the measure ruler. This 28px canvas band holds
        // the named arrangement sections that sit immediately above tracks.
        let mut geometry = arrange_canvas_geometry(
            bounds.width,
            bounds.height,
            timeline_end,
            tracks.len(),
            self.arrange_zoom.get(),
            self.arrange_scroll_beats.get(),
        );
        if !tracks.is_empty() {
            geometry.ruler_height = 32.0_f32.min(bounds.height);
            geometry.lane_height =
                (bounds.height - geometry.ruler_height).max(0.0) / tracks.len() as f32;
        }
        self.arrange_geometry = geometry;
        let measured_width = bounds.width.round() as u32;
        let measured_header = geometry.header_width.round() as u32;
        if self.arrange_canvas_width.get() != measured_width {
            self.arrange_canvas_width.set(measured_width);
        }
        if self.arrange_header_width.get() != measured_header {
            self.arrange_header_width.set(measured_header);
        }
        let ruler = f64::from(geometry.ruler_height);
        let lane_height = f64::from(geometry.lane_height);
        let px_per_beat = f64::from(geometry.px_per_beat);
        let x_for_beat = |beat: f32| x0 + f64::from(geometry.x_for_beat(beat));
        let grid = Stroke::new(1.0);

        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().background, 255),
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );

        // Full track header column for names, M/S/arm and stereo metering.
        let header = f64::from(geometry.header_width);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().surface, 255),
            None,
            &Rect::new(x0, y0, x0 + header, y0 + height),
        );
        scene.stroke(
            &grid,
            Affine::IDENTITY,
            themed(context.theme().surface_border, 255),
            None,
            &Line::new((x0 + header, y0), (x0 + header, y0 + height)),
        );
        let theme_text = context.theme().text;
        let theme_secondary = context.theme().secondary_text;

        let chip_drag = self.marker_chip_drag();
        let hover_marker = self.arrange_hover_marker.get();
        let mut sections = markers.clone();
        sections.sort_by(|a, b| {
            a.beat
                .partial_cmp(&b.beat)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for (index, section) in sections.iter().enumerate() {
            let mut start = section.beat.max(0.0) as f32;
            let mut preview_end = section.end_beat;
            // A live chip drag paints its snapped preview span; a point
            // marker's drawn end (the next marker) shifts by the same
            // delta so the chip keeps its length while dragging.
            if let Some(drag) = &chip_drag {
                if drag.crossed && drag.id == section.id {
                    start = drag.current_beat.max(0.0) as f32;
                    preview_end = Some(drag.current_end_beat.unwrap_or_else(|| {
                        drag.current_beat + (drag.orig_effective_end - drag.orig_beat)
                    }));
                }
            }
            let end = preview_end
                .map(|end_beat| end_beat as f32)
                .unwrap_or_else(|| {
                    sections
                        .get(index + 1)
                        .map(|next| next.beat as f32)
                        .unwrap_or(timeline_end)
                })
                .min(timeline_end);
            let left = x_for_beat(start).max(x0 + header);
            let right = x_for_beat(end).min(x0 + width);
            if right <= left {
                continue;
            }
            let chip_x = left + 1.0;
            let chip_y = y0 + 2.0;
            let chip_width = right - left - 2.0;
            // The band's top half holds the chips; its bottom half is the
            // arranger lane (persisted named segments).
            let chip_height = 16.0_f64;
            let chip_paths = section_chip_paths();
            let chip_fit = Affine::translate((chip_x, chip_y))
                * Affine::scale_non_uniform(chip_width / 100.0, chip_height / 30.0);
            let hovered = hover_marker == section.id;
            if let Some(body) = chip_paths.first() {
                scene.fill(
                    Fill::NonZero,
                    chip_fit,
                    Color::from_rgba8(
                        section.color[0],
                        section.color[1],
                        section.color[2],
                        if hovered { 214 } else { 172 },
                    ),
                    None,
                    body,
                );
            }
            if let Some(highlight) = chip_paths.get(1) {
                scene.stroke(
                    &Stroke::new(if hovered { 1.2 } else { 0.8 }),
                    chip_fit,
                    Color::from_rgba8(255, 255, 255, if hovered { 96 } else { 44 }),
                    None,
                    highlight,
                );
            }
            if let Some(edge) = chip_paths.get(2) {
                scene.stroke(
                    &Stroke::new(0.8),
                    chip_fit,
                    Color::from_rgba8(
                        (f32::from(section.color[0]) * 0.72 + 74.0).min(255.0) as u8,
                        (f32::from(section.color[1]) * 0.72 + 74.0).min(255.0) as u8,
                        (f32::from(section.color[2]) * 0.72 + 74.0).min(255.0) as u8,
                        120,
                    ),
                    None,
                    edge,
                );
            }
            let section_width = (right - left - 10.0).max(0.0);
            let section_label =
                context.elide_text(&section.label, section_width as f32, 11.0, &bounds, None);
            let section_text_width =
                f64::from(context.measure_text(&section_label, 11.0, &bounds, None).0);
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &section_label,
                left + ((right - left - section_text_width) / 2.0).max(0.0),
                y0 + 2.0,
                section_text_width,
                chip_height,
                11.0,
                theme_text,
                None,
                CanvasTextVAlign::Center,
            );
        }

        // The arranger lane: persisted named segments tile the band's
        // bottom half. A live gesture draws its working range dashed.
        let arranger_top = y0 + 18.0;
        let arranger_bottom = y0 + ruler;
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().background, 255),
            None,
            &Rect::new(x0 + header, arranger_top, x0 + width, arranger_bottom),
        );
        scene.stroke(
            &grid,
            Affine::IDENTITY,
            themed(context.theme().surface_border, 120),
            None,
            &Line::new((x0 + header, arranger_top), (x0 + width, arranger_top)),
        );
        let hover_section = self.arrange_hover_section.get();
        for section in self.arranger_sections.get().iter() {
            let hovered = hover_section == section.id;
            let left = x_for_beat(section.start_beat).max(x0 + header);
            let right = x_for_beat(section.end_beat).min(x0 + width);
            if right - left < 2.0 {
                continue;
            }
            let block = Rect::new(
                left + 1.0,
                arranger_top + 1.0,
                right - 1.0,
                arranger_bottom - 1.0,
            );
            let hue = (section.id * 47) % 360;
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(
                    (110 + (hue * 7) % 100) as u8,
                    (110 + (hue * 11) % 90) as u8,
                    (150 + (hue * 13) % 80) as u8,
                    if hovered { 208 } else { 150 },
                ),
                None,
                &block,
            );
            scene.stroke(
                &Stroke::new(if hovered { 1.2 } else { 0.8 }),
                Affine::IDENTITY,
                if hovered {
                    themed(context.theme().text, 220)
                } else {
                    themed(context.theme().surface_border, 180)
                },
                None,
                &block,
            );
            let label_width = (right - left - 8.0).max(0.0);
            let label = context.elide_text(&section.name, label_width as f32, 10.0, &bounds, None);
            let text_width = f64::from(context.measure_text(&label, 10.0, &bounds, None).0);
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &label,
                left + ((right - left - text_width) / 2.0).max(0.0),
                arranger_top + 1.0,
                text_width,
                arranger_bottom - arranger_top - 2.0,
                10.0,
                theme_text,
                None,
                CanvasTextVAlign::Center,
            );
        }
        if let Some(drag) = self.arranger_lane_drag.as_ref() {
            let left = x_for_beat(drag.start_beat.max(0.0)).max(x0 + header);
            let right = x_for_beat(drag.end_beat).min(x0 + width);
            if right > left {
                let preview = Rect::new(left, arranger_top + 1.0, right, arranger_bottom - 1.0);
                scene.stroke(
                    &Stroke::new(1.2),
                    Affine::IDENTITY,
                    Color::from_rgba8(255, 208, 138, 255),
                    None,
                    &preview,
                );
            }
        }
        // Keep the bar and beat grid independently toggleable from the toolbar.
        if self.arrange_grid_visible.get() {
            let steps = (f64::from(timeline_end) / f64::from(geometry.beat_step)).ceil() as u32;
            for step in 0..=steps {
                let x = x_for_beat(step as f32 * geometry.beat_step);
                scene.stroke(
                    &grid,
                    Affine::IDENTITY,
                    themed(context.theme().surface_border, 22),
                    None,
                    &Line::new((x, y0 + ruler), (x, y0 + height)),
                );
            }
            for measure in &measure_starts {
                let x = x_for_beat(measure.beat);
                scene.stroke(
                    &grid,
                    Affine::IDENTITY,
                    themed(context.theme().surface_border, 76),
                    None,
                    &Line::new((x, y0), (x, y0 + height)),
                );
            }
        }
    include!("draw_arrange_track_lanes.rs")
    }

}
