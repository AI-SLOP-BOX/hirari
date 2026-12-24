//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;
use crate::ui_shared::arrange_model::hitpoint_timeline_offset;

pub(super) fn draw_arrange_track_icon(
    scene: &mut vello::Scene,
    track_name: &str,
    size: f64,
    x: f64,
    y: f64,
    color: Color,
) {
    // Authored SVG pictograms are shared by arrangement headers and mixer
    // channel badges so each instrument keeps one consistent silhouette.
    let svg = match track_name {
        "Drums" => include_str!("../../../resources/icons/tracks/drum.svg"),
        "Bass" => include_str!("../../../resources/icons/tracks/bass.svg"),
        "Guitar L" | "Guitar R" => {
            include_str!("../../../resources/icons/tracks/guitar.svg")
        }
        "Sub" => include_str!("../../../resources/icons/tracks/sub.svg"),
        "Chords" => include_str!("../../../resources/icons/tracks/keyboard.svg"),
        "Lead" => include_str!("../../../resources/icons/tracks/lead.svg"),
        "Pads" => include_str!("../../../resources/icons/tracks/layer-group.svg"),
        "Vocals" => include_str!("../../../resources/icons/tracks/microphone.svg"),
        "BGV" => include_str!("../../../resources/icons/tracks/people-group.svg"),
        _ => include_str!("../../../resources/icons/tracks/sparkles.svg"),
    };
    let Some((_, box_and_rest)) = svg.split_once("viewBox=\"") else {
        return;
    };
    let Some((view_box, _)) = box_and_rest.split_once('\"') else {
        return;
    };
    let values = view_box
        .split_ascii_whitespace()
        .filter_map(|value| value.parse::<f64>().ok())
        .collect::<Vec<_>>();
    if values.len() != 4 || values[2] <= 0.0 || values[3] <= 0.0 {
        return;
    }

    let scale = (size / values[2]).min(size / values[3]);
    let offset_x = x + (size - values[2] * scale) * 0.5;
    let offset_y = y + (size - values[3] * scale) * 0.5;
    let fit = Affine::translate((offset_x, offset_y))
        * Affine::scale(scale)
        * Affine::translate((-values[0], -values[1]));
    let root_width = svg
        .split_once('>')
        .and_then(|(tag, _)| svg_attribute(tag, "stroke-width"))
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(1.9);
    let mut remainder = svg;
    while let Some((_, rest)) = remainder.split_once("<path") {
        let Some((tag, rest)) = rest.split_once('>') else {
            break;
        };
        remainder = rest;
        let Some(data) = svg_attribute(tag, "d") else {
            continue;
        };
        let stroke_width = svg_attribute(tag, "stroke-width")
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(root_width);
        if let Ok(path) = vello::kurbo::BezPath::from_svg(data) {
            scene.stroke(
                &Stroke::new(stroke_width)
                    .with_caps(vello::kurbo::Cap::Round)
                    .with_join(vello::kurbo::Join::Round),
                fit,
                color,
                None,
                &path,
            );
        }
    }
}

fn svg_attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    tag.split_once(&key)?
        .1
        .split_once('\"')
        .map(|(value, _)| value)
}

pub(super) fn svg_paths(source: &str) -> Vec<vello::kurbo::BezPath> {
    let mut paths = Vec::new();
    let mut remainder = source;
    while let Some((_, rest)) = remainder.split_once(" d=\"") {
        let Some((data, rest)) = rest.split_once('\"') else {
            break;
        };
        remainder = rest;
        if let Ok(path) = vello::kurbo::BezPath::from_svg(data) {
            paths.push(path);
        }
    }
    paths
}

fn section_chip_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| {
            svg_paths(include_str!(
                "../../../resources/arrangement/section_chip.svg"
            ))
        })
        .as_slice()
}

fn track_control_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| {
            svg_paths(include_str!(
                "../../../resources/arrangement/track_control.svg"
            ))
        })
        .as_slice()
}

/// UI mirror of the core's `fade_curve_code`: the gain envelope of a
/// fade-in at `t` (0 at the clip edge, 1 at the end of the fade zone).
/// Unknown codes fall back to Linear, like the core's default.
fn fade_curve_shape(t: f32, shape: u8) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match shape {
        1 => t * t * (3.0 - 2.0 * t),
        2 => t * t,
        3 => (t * std::f32::consts::FRAC_PI_2).sin(),
        _ => t,
    }
}

/// Polyline segments sampling each fade wedge's curve boundary.
const FADE_WEDGE_SAMPLES: usize = 16;

fn clip_body_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../resources/arrangement/clip_body.svg")))
        .as_slice()
}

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

        for (index, track) in tracks.iter().enumerate() {
            let top = y0 + f64::from(geometry.y_for_lane(index));
            if selected_clip
                .map(|(selected_track, _)| selected_track)
                .unwrap_or(inspector_track_id)
                == track.id
            {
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
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                themed(context.theme().surface_border, 255),
                None,
                &Line::new((x0, top), (x0 + width, top)),
            );
            // Lane color strip, as in the header.
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(track.color[0], track.color[1], track.color[2]),
                None,
                &Rect::new(x0, top, x0 + 5.0, top + lane_height),
            );
            // Track strips are full DAW channel headers rather than simple
            // lane labels: color identity, index, name, M/S/arm controls and
            // a compact live level hint all sit inside the header frame.
            let number = (index + 1).to_string();
            let compact = header < 175.0;
            // Compact headers drop the lane number: at 900px the
            // 120px header otherwise leaves ~25px for the track name
            // (\"Dr…\"/\"C…\"). The lane order is visible anyway.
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
                let control_fit =
                    Affine::translate((left, top)) * Affine::scale(button_size / 22.0);
                let paths = track_control_paths();
                if control == 2 {
                    if let Some(outer_ring) = paths.get(1) {
                        scene.fill(
                            Fill::NonZero,
                            control_fit,
                            themed(context.theme().surface_border, 150),
                            None,
                            outer_ring,
                        );
                    }
                    if let Some(inner_ring) = paths.get(2) {
                        scene.stroke(
                            &Stroke::new(1.0),
                            control_fit,
                            if enabled { color } else { theme_secondary },
                            None,
                            inner_ring,
                        );
                    }
                    if enabled {
                        if let Some(center_dot) = paths.get(3) {
                            scene.fill(Fill::NonZero, control_fit, color, None, center_dot);
                        }
                    }
                    continue;
                }
                if let Some(button) = paths.first() {
                    scene.fill(
                        Fill::NonZero,
                        control_fit,
                        if enabled {
                            color
                        } else {
                            themed(context.theme().surface_border, 150)
                        },
                        None,
                        button,
                    );
                    scene.stroke(
                        &Stroke::new(0.8),
                        control_fit,
                        Color::from_rgba8(112, 105, 141, 150),
                        None,
                        button,
                    );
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
                    if enabled {
                        Color::from_rgb8(24, 22, 35)
                    } else {
                        theme_secondary
                    },
                    None,
                    CanvasTextVAlign::Center,
                );
            }
            // Horizontal activity meters begin at the edge of the timeline,
            // like the reference's short green level bars beside each lane.
            let meter_x = x0 + header + 2.0;
            let meter_y = top + lane_height - 9.0;
            let meter_well = RoundedRect::new(meter_x, meter_y, meter_x + 22.0, meter_y + 6.0, 2.0);
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(37, 54, 56),
                None,
                &meter_well,
            );
            let meter_level = f64::from(track_levels.get(&track.id).copied().unwrap_or_default());
            let meter_active = RoundedRect::new(
                meter_x,
                meter_y,
                meter_x + 22.0 * meter_level,
                meter_y + 6.0,
                2.0,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(69, 220, 151),
                None,
                &meter_active,
            );
            let mixed = track.has_mixed_clips();
            if pencil_active && track.accepts_midi_notes() {
                let (row_y, row_height) = geometry.clip_lane(index, mixed, true);
                let row_y = y0 + f64::from(row_y);
                let shape = Rect::new(
                    x0 + header,
                    row_y + 1.0,
                    x0 + width,
                    row_y + f64::from(row_height) - 1.0,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 24),
                    None,
                    &shape,
                );
            }
            for clip in &track.clips {
                let (clip_lane_top, clip_lane_height) = geometry.clip_lane(index, mixed, clip.midi);
                let clip_height = f64::from((clip_lane_height - 4.0).clamp(2.0, 42.0));
                let selected = selected_clip == Some((track.id, clip.id))
                    || selected_clips.contains(&(track.id, clip.id))
                    || (selected_clip.is_none()
                        && selected_clips.is_empty()
                        && inspector_track_id == track.id);
                let hovered = !selected && hover_clip == (track.id, clip.id);
                // Live move preview: the dragged clip follows the pointer
                // until release commits it (`drag-current-delta`); selected
                // group members preview the same delta on their own lanes.
                let group_preview = !clip.locked
                    && !(clip.midi && clip.midi_onsets.is_none())
                    && move_group.contains(&(track.id, clip.id))
                    && (move_lane_offset == 0
                        || move_dest_lane
                            .is_some_and(|dest| index as i32 + move_lane_offset == dest as i32));
                let drag_delta = if (self.move_clip == Some((track.id, clip.id))
                    && self.move_destination == Some(track.id))
                    || group_preview
                {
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
                let clip_y = y0
                    + f64::from(clip_lane_top)
                    + (f64::from(clip_lane_height) - clip_height) / 2.0;
                let clip_paths = clip_body_paths();
                let clip_fit = Affine::translate((clip_x, clip_y))
                    * Affine::scale_non_uniform(clip_width / 100.0, clip_height / 30.0);
                // Copy-drag ghost: the original stays visible at its
                // pre-drag position while the copy follows the pointer.
                if self.move_copy
                    && drag_delta != 0.0
                    && ((self.move_clip == Some((track.id, clip.id))
                        && self.move_destination == Some(track.id))
                        || (group_preview && move_lane_offset == 0))
                {
                    let origin_x = x_for_beat(clip.start_beat);
                    let ghost_rect = Rect::new(
                        origin_x,
                        clip_y,
                        origin_x + clip_width,
                        clip_y + clip_height,
                    );
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(track.color[0], track.color[1], track.color[2], 90),
                        None,
                        &ghost_rect,
                    );
                    scene.stroke(
                        &Stroke::new(1.5),
                        Affine::IDENTITY,
                        Color::from_rgb8(track.color[0], track.color[1], track.color[2]),
                        None,
                        &ghost_rect,
                    );
                }
                // Give every region a restrained colour bloom so the song
                // reads as layered, playable material at a glance. The
                // reference keeps this depth on unselected clips too; only
                // drawing a halo for the selected region made the rest of the
                // arrangement look like flat wireframes.
                if !selected {
                    scene.draw_blurred_rounded_rect(
                        Affine::IDENTITY,
                        Rect::new(
                            clip_x - 0.5,
                            clip_y - 0.5,
                            clip_x + clip_width + 0.5,
                            clip_y + clip_height + 0.5,
                        ),
                        Color::from_rgba8(track.color[0], track.color[1], track.color[2], 8),
                        3.0,
                        1.5,
                    );
                }
                if selected {
                    scene.draw_blurred_rounded_rect(
                        Affine::IDENTITY,
                        Rect::new(
                            clip_x - 1.0,
                            clip_y - 1.0,
                            clip_x + clip_width + 1.0,
                            clip_y + clip_height + 1.0,
                        ),
                        Color::from_rgba8(track.color[0], track.color[1], track.color[2], 16),
                        3.0,
                        2.5,
                    );
                }
                // A shared SVG body gives all clips the same rounded silhouette,
                // top glint and lower edge. Track colour is data, while the shape
                // stays an independently editable component asset.
                // A muted clip keeps its place in the arrangement but drops
                // to a ghost fill with an M badge — the region is still
                // there, it is just not contributing audio.
                let body_alpha = if clip.locked {
                    // Locked reads muted-plus-sealed: the clip is clearly
                    // present but nothing can happen to it.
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
                    scene.fill(
                        Fill::NonZero,
                        clip_fit,
                        Color::from_rgba8(
                            track.color[0],
                            track.color[1],
                            track.color[2],
                            body_alpha,
                        ),
                        None,
                        body,
                    );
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
                    let badge = RoundedRect::new(
                        clip_x + 3.0,
                        clip_y + clip_height - 13.0,
                        clip_x + 13.0,
                        clip_y + clip_height - 3.0,
                        2.5,
                    );
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(214, 118, 142, 210),
                        None,
                        &badge,
                    );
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
                    let badge = RoundedRect::new(
                        clip_x + clip_width - 13.0,
                        clip_y + clip_height - 13.0,
                        clip_x + clip_width - 3.0,
                        clip_y + clip_height - 3.0,
                        2.5,
                    );
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(226, 174, 88, 210),
                        None,
                        &badge,
                    );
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
                    scene.stroke(
                        &Stroke::new(0.8),
                        clip_fit,
                        Color::from_rgba8(7, 6, 14, 116),
                        None,
                        lower_edge,
                    );
                }
                if selected {
                    let halo = RoundedRect::new(
                        clip_x - 0.8,
                        clip_y - 0.8,
                        clip_x + clip_width + 0.8,
                        clip_y + clip_height + 0.8,
                        3.8,
                    );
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
                // Waveform peaks, as in the dock: 128 pairs windowed
                // by trim (and flipped when reversed), drawn only when the
                // clip is wide enough to read (48px gate, as in the dock).
                if clip.midi {
                    let clip_end = clip.start_beat + clip.length_beats;
                    let notes = midi_notes
                        .iter()
                        .filter(|note| {
                            note.track_id == track.id
                                && note.start_beat < clip_end
                                && note.start_beat + note.length_beats > clip.start_beat
                        })
                        .collect::<Vec<_>>();
                    if let (Some(low), Some(high)) = (
                        notes.iter().map(|note| note.pitch).min(),
                        notes.iter().map(|note| note.pitch).max(),
                    ) {
                        let pitch_span = f64::from(high.saturating_sub(low).max(1));
                        for note in notes {
                            let left = x_for_beat(note.start_beat + drag_delta).max(clip_x + 2.0);
                            let right =
                                x_for_beat(note.start_beat + note.length_beats + drag_delta)
                                    .min(clip_x + clip_width - 2.0);
                            if right <= left {
                                continue;
                            }
                            // Keep very short notes legible when the whole
                            // song is zoomed to fit. This affects only the
                            // overview paint; MIDI timing remains untouched.
                            let right = right.max(left + 4.0).min(clip_x + clip_width - 2.0);
                            let pitch_offset = f64::from(note.pitch.saturating_sub(low));
                            let note_height = (clip_height / 11.0).clamp(2.4, 3.8);
                            let note_y = clip_y + clip_height
                                - 3.0
                                - (pitch_offset / pitch_span) * (clip_height - 7.0)
                                - note_height;
                            let note_rect =
                                RoundedRect::new(left, note_y, right, note_y + note_height, 1.5);
                            let note_color = Color::from_rgb8(
                                (f32::from(track.color[0]) * 0.88 + 30.0).min(255.0) as u8,
                                (f32::from(track.color[1]) * 0.78 + 24.0).min(255.0) as u8,
                                (f32::from(track.color[2]) * 0.86 + 24.0).min(255.0) as u8,
                            );
                            scene.fill(
                                Fill::NonZero,
                                Affine::IDENTITY,
                                note_color,
                                None,
                                &note_rect,
                            );
                        }
                    }
                }
                if !clip.midi {
                    if let Some(points) = peaks.get(&(track.id, clip.id)) {
                        if points.len() >= 2 && clip_width >= 14.0 {
                            // Slip preview: the dragged clip's source window
                            // shifts inside the fixed body while the engine
                            // call waits for release, so the contents visibly
                            // slide under a stationary frame.
                            let slip_shift = if self.slip_clip == Some((track.id, clip.id)) {
                                self.slip_delta_beats / clip.length_beats.max(0.0001)
                                    * (clip.trim_end - clip.trim_start).max(0.0001)
                            } else {
                                0.0
                            };
                            let (trim_start, trim_end) = (
                                (f64::from(clip.trim_start) + f64::from(slip_shift)).max(0.0),
                                (f64::from(clip.trim_end) + f64::from(slip_shift)).min(1.0),
                            );
                            let trim_start = trim_start as f32;
                            let trim_end = trim_end as f32;
                            let span = trim_end - trim_start;
                            let mid_y = clip_y + clip_height / 2.0;
                            let max_peak = points
                                .chunks_exact(2)
                                .flat_map(|pair| [pair[0].abs(), pair[1].abs()])
                                .fold(0.0_f32, f32::max);
                            let normalization = if max_peak > 0.001 {
                                // Per-clip view normalization keeps quiet
                                // sources legible. This is display-only
                                // gain; playback and engine levels are intact.
                                (0.82 / max_peak).clamp(1.0, 32.0)
                            } else {
                                1.0
                            };
                            // Keep the filled envelope inside the clip body,
                            // with enough headroom that its own colour does
                            // not drown out the timeline's lane tint.
                            let amp = clip_height * 0.40;
                            let source_bins = points.len() / 2;
                            // The same source envelope covers each repetition.
                            // Limit work by screen pixels, not by the number of
                            // source bins across all repetitions combined.
                            let visible_bins =
                                ((clip_width - 10.0) / 1.25).clamp(1.0, 8192.0) as usize;
                            let bin_width = (clip_width - 10.0) / visible_bins as f64;
                            // Warp markers redistribute where each source
                            // moment lands on the timeline. The draw maps
                            // every visual bin through the same
                            // piecewise-linear map playback uses, so the
                            // silhouette shows the stretched material, not
                            // the unstretched file.
                            let warp_map: Option<(Vec<(f32, f32)>, f32, f32)> =
                                if !clip.warp_markers.is_empty() {
                                    let source_window = if clip.source_length > 0 {
                                        clip.source_length as f32
                                    } else {
                                        0.0
                                    };
                                    let pass: Option<f32> = self.core.as_ref().map(|core| {
                                        let start = core
                                            .beats_to_samples(f64::from(clip.start_beat.max(0.0)));
                                        let single_pass = f64::from(clip.start_beat)
                                            + f64::from(clip.length_beats)
                                                / f64::from(clip.loop_count.max(1));
                                        (core.beats_to_samples(
                                            single_pass.max(f64::from(clip.start_beat)),
                                        ) - start) as f32
                                    });
                                    match (pass, source_window > 0.0) {
                                        (Some(pass), true) if pass > 0.0 => {
                                            let mut sorted: Vec<(f32, f32)> = clip
                                                .warp_markers
                                                .iter()
                                                .map(|(source, timeline)| {
                                                    (
                                                        *source as f32 / source_window,
                                                        *timeline as f32 / pass,
                                                    )
                                                })
                                                .collect();
                                            sorted.sort_by(|a, b| {
                                                a.1.partial_cmp(&b.1)
                                                    .unwrap_or(std::cmp::Ordering::Equal)
                                            });
                                            let mut points: Vec<(f32, f32)> =
                                                Vec::with_capacity(sorted.len() + 2);
                                            if sorted
                                                .first()
                                                .map(|(source, _)| *source > 0.0)
                                                .unwrap_or(true)
                                            {
                                                points.push((0.0, 0.0));
                                            }
                                            points.extend(sorted);
                                            if points
                                                .last()
                                                .map(|(source, _)| *source < 1.0)
                                                .unwrap_or(true)
                                            {
                                                points.push((1.0, 1.0));
                                            }
                                            Some((points, span, source_window))
                                        }
                                        _ => None,
                                    }
                                } else {
                                    None
                                };
                            let warp_source_fraction =
                                |warp_map: &Option<(Vec<(f32, f32)>, f32, f32)>,
                                 loop_fraction: f32|
                                 -> f32 {
                                    match warp_map {
                                        Some((points, _span, source_window)) => {
                                            let upper = points.partition_point(|(_, timeline)| {
                                                *timeline <= loop_fraction
                                            });
                                            let (left, right) = if upper == 0 {
                                                (&points[0], &points[1])
                                            } else if upper >= points.len() {
                                                (
                                                    &points[points.len() - 2],
                                                    &points[points.len() - 1],
                                                )
                                            } else {
                                                (&points[upper - 1], &points[upper])
                                            };
                                            let timeline_delta = right.1 - left.1;
                                            if timeline_delta <= 0.0 {
                                                return left.0;
                                            }
                                            let fraction =
                                                (loop_fraction - left.1) / timeline_delta;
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
                                // Region peaks describe one source pass. Map
                                // each visual loop back into that pass so a
                                // repeated clip shows repeated waveform detail.
                                let loop_position = fraction * clip.loop_count.max(1) as f32;
                                let loop_fraction = loop_position.fract();
                                let mapped = if clip.reverse {
                                    1.0 - warp_source_fraction(&warp_map, loop_fraction)
                                } else {
                                    warp_source_fraction(&warp_map, loop_fraction)
                                };
                                let source = ((trim_start + mapped * span) * source_bins as f32)
                                    .floor()
                                    .min(source_bins.saturating_sub(1) as f32)
                                    as usize;
                                if points.len() < (source + 1) * 2 {
                                    continue;
                                }
                                let x = clip_x + 5.0 + pair as f64 * bin_width;
                                // Peaks draw exactly what the engine decoded:
                                // no per-track-name shaping, no synthesized
                                // swells. What the user sees must be their
                                // audio, or the view lies about the take.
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
                            if let (Some(first), Some(last)) =
                                (upper.first().copied(), lower.last().copied())
                            {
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
                                // Draw the decoded min/max envelope as one translucent
                                // waveform silhouette. Stacks of isolated vertical lines
                                // read like a barcode at overview zoom, unlike a DAW clip.
                                scene.fill(
                                    Fill::NonZero,
                                    Affine::IDENTITY,
                                    waveform_color,
                                    None,
                                    &waveform,
                                );
                            }
                        }
                    }
                }
                // Audio-only clip surgery surfaces: fade wedges over the
                // waveform, the draggable fade handles on the top edge and
                // — on the selected clip — the gain line. All three share
                // the hit-test geometry in `arrange_canvas_model`, so what
                // you can grab is exactly what you can see.
                if !clip.midi && clip_width >= 48.0 {
                    let audio_lane = track.kind == "Audio" || track.kind == "Vocal";
                    let (fade_in, fade_out, gain) = {
                        let mut values = (clip.fade_in, clip.fade_out, clip.gain);
                        if let Some((preview_track, preview_clip, preview_in, preview_out)) =
                            self.clip_fade_preview
                        {
                            if preview_track == track.id && preview_clip == clip.id {
                                values.0 = preview_in;
                                values.1 = preview_out;
                            }
                        }
                        if let Some((preview_track, preview_clip, preview_gain)) =
                            self.clip_gain_preview
                        {
                            if preview_track == track.id && preview_clip == clip.id {
                                values.2 = preview_gain;
                            }
                        }
                        values
                    };
                    let fade = |fraction: f32| f64::from(fraction.clamp(0.0, 1.0)) * clip_width;
                    // Dimmed wedges: the area the fade still suppresses.
                    // The wedge boundary follows the clip's fade shape:
                    // gain(t) at t across the zone, boundary at 1-gain
                    // from the top (gain 0 at the edge meets the bottom).
                    // Linear reproduces the old straight diagonal exactly.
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
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(6, 5, 12, 118),
                            None,
                            &wedge,
                        );
                    }
                    if fade_out > 0.001 {
                        // Mirrored like the core renderer: gain across the
                        // out-zone is shape(1-t), so the boundary at
                        // 1-gain runs from the top of the zone to the
                        // bottom of the clip edge.
                        let zone = fade(fade_out);
                        let zone_x = clip_x + clip_width - zone;
                        let mut wedge = vello::kurbo::BezPath::new();
                        wedge.move_to((clip_x + clip_width, clip_y));
                        wedge.line_to((zone_x, clip_y));
                        for step in 0..=FADE_WEDGE_SAMPLES {
                            let t = step as f64 / FADE_WEDGE_SAMPLES as f64;
                            let gain =
                                f64::from(fade_curve_shape((1.0 - t) as f32, clip.fade_out_shape));
                            wedge.line_to((zone_x + t * zone, clip_y + (1.0 - gain) * clip_height));
                        }
                        wedge.close_path();
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(6, 5, 12, 118),
                            None,
                            &wedge,
                        );
                    }
                    if audio_lane && selected {
                        let handle_color = Color::from_rgba8(238, 236, 250, 225);
                        let hover_handle = self.arrange_hover_handle.get();
                        for (handle_kind, handle_x) in [
                            (1u8, clip_x + fade(fade_in)),
                            (2u8, clip_x + clip_width - fade(fade_out)),
                        ] {
                            let hovered = hover_handle == (track.id, clip.id, handle_kind);
                            let pad = if hovered { 1.5 } else { 0.0 };
                            let handle = RoundedRect::new(
                                handle_x - 2.5 - pad,
                                clip_y - 0.5 - pad,
                                handle_x + 2.5 + pad,
                                clip_y + 4.5 + pad,
                                1.2,
                            );
                            if hovered {
                                scene.fill(
                                    Fill::NonZero,
                                    Affine::IDENTITY,
                                    Color::from_rgba8(150, 214, 190, 70),
                                    None,
                                    &RoundedRect::new(
                                        handle_x - 7.0,
                                        clip_y - 4.0,
                                        handle_x + 7.0,
                                        clip_y + 9.0,
                                        3.0,
                                    ),
                                );
                            }
                            scene.fill(
                                Fill::NonZero,
                                Affine::IDENTITY,
                                handle_color,
                                None,
                                &handle,
                            );
                        }
                        // The gain line: position maps gain 0..2 to the
                        // body, unity at the middle; the right end carries
                        // the grab handle.
                        let gain_hovered = hover_handle == (track.id, clip.id, 3);
                        let line_y =
                            f64::from(clip_gain_line_y(clip_lane_top, clip_lane_height, gain)) + y0;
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
                            Color::from_rgba8(
                                255,
                                250,
                                235,
                                if dragging || gain_hovered { 220 } else { 150 },
                            ),
                            None,
                            &Line::new((clip_x + 2.0, line_y), (clip_x + clip_width - 2.0, line_y)),
                        );
                        let pad = if gain_hovered { 1.8 } else { 0.0 };
                        let handle = RoundedRect::new(
                            clip_x + clip_width - 6.5 - pad,
                            line_y - 2.5 - pad,
                            clip_x + clip_width - 1.5 + pad,
                            line_y + 2.5 + pad,
                            1.2,
                        );
                        if gain_hovered {
                            scene.fill(
                                Fill::NonZero,
                                Affine::IDENTITY,
                                Color::from_rgba8(150, 214, 190, 70),
                                None,
                                &RoundedRect::new(
                                    clip_x + clip_width - 10.0,
                                    line_y - 7.0,
                                    clip_x + clip_width + 2.0,
                                    line_y + 7.0,
                                    3.0,
                                ),
                            );
                        }
                        scene.fill(Fill::NonZero, Affine::IDENTITY, handle_color, None, &handle);
                    }
                }
                // Comp take sub-lanes: one row per take inside the clip
                // body (the same partition `comp_take_at` hit-tests, so
                // paint and gesture cannot drift). Rows always paint at
                // the partitioned height; the drag gesture engages only
                // when rows clear the 8px floor. Each row's base is the
                // track color darkened (alternating by row), the ranges
                // the active comp already assigns to that take are filled
                // lightened on their own row, and a live swipe drag paints
                // its working range steel-blue on the grabbed take's row.
                if !clip.comp_takes.is_empty() {
                    let rows = geometry.comp_take_rows(
                        clip_lane_top,
                        clip_lane_height,
                        clip.comp_takes.len(),
                    );
                    let comp_drag = self
                        .comp_lane_drag()
                        .filter(|drag| drag.track_id == track.id && drag.clip_id == clip.id);
                    for (row_index, ((row_top, row_height), take)) in
                        rows.iter().zip(clip.comp_takes.iter()).enumerate()
                    {
                        let row_y = y0 + f64::from(*row_top);
                        let row_h = f64::from(*row_height);
                        let shade = if row_index % 2 == 0 { 0.45 } else { 0.62 };
                        let base = Rect::new(
                            clip_x,
                            row_y,
                            clip_x + clip_width,
                            row_y + (row_h - 1.0).max(1.0),
                        );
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
                        // The take's own comp ranges, lightened on its row.
                        if let Some(core) = self.core.as_ref() {
                            for segment in &take.segments {
                                let seg_x1 =
                                    x_for_beat(core.samples_to_beats(segment.start) as f32)
                                        .clamp(clip_x, clip_x + clip_width);
                                let seg_x2 =
                                    x_for_beat(core.samples_to_beats(segment.end()) as f32)
                                        .clamp(clip_x, clip_x + clip_width);
                                if seg_x2 - seg_x1 < 1.0 {
                                    continue;
                                }
                                let seg_rect = Rect::new(
                                    seg_x1,
                                    row_y,
                                    seg_x2,
                                    row_y + (row_h - 1.0).max(1.0),
                                );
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
                        // Live swipe range on the grabbed take's row.
                        if let Some(drag) = &comp_drag {
                            if drag.take_index == row_index {
                                let drag_x1 = x_for_beat(drag.anchor_beat.min(drag.current_beat))
                                    .clamp(clip_x, clip_x + clip_width);
                                let drag_x2 = x_for_beat(drag.anchor_beat.max(drag.current_beat))
                                    .clamp(clip_x, clip_x + clip_width);
                                if drag_x2 > drag_x1 {
                                    let steel_blue = Color::from_rgba8(76, 138, 190, 215);
                                    let drag_rect = Rect::new(
                                        drag_x1,
                                        row_y,
                                        drag_x2,
                                        row_y + (row_h - 1.0).max(1.0),
                                    );
                                    scene.fill(
                                        Fill::NonZero,
                                        Affine::IDENTITY,
                                        steel_blue,
                                        None,
                                        &drag_rect,
                                    );
                                    scene.stroke(
                                        &Stroke::new(1.2),
                                        Affine::IDENTITY,
                                        Color::from_rgba8(140, 190, 235, 240),
                                        None,
                                        &drag_rect,
                                    );
                                }
                            }
                        }
                    }
                }
                // Warp markers: diamonds pinned at each marker's timeline
                // position (source anchors from the engine map). Shown
                // whenever the clip carries markers; the warp tool makes
                // them grabbable targets, so the paint is always live.
                if !clip.midi && !clip.warp_markers.is_empty() {
                    if let Some(core) = self.core.as_ref() {
                        let region_start =
                            core.beats_to_samples(f64::from(clip.start_beat.max(0.0)));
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
                            scene.fill(
                                Fill::NonZero,
                                Affine::IDENTITY,
                                Color::from_rgba8(255, 208, 138, 235),
                                None,
                                &diamond,
                            );
                            scene.stroke(
                                &Stroke::new(0.8),
                                Affine::IDENTITY,
                                Color::from_rgba8(40, 38, 55, 235),
                                None,
                                &diamond,
                            );
                        }
                    }
                }
                // Hitpoint ticks: small accent diamonds pinned at
                // each hitpoint's timeline position along the clip's
                // top edge (distinct from the mid-height warp
                // diamonds above). Source samples convert through
                // the clip's source_offset and spf; a looped clip
                // repeats the set per pass. Ticks closer than 6px
                // to the previous painted tick are skipped so dense
                // sets stay legible at overview zoom. During a
                // hitpoint drag the working set paints instead of
                // the mirrored set (the drag commits on release).
                if !clip.midi && (!clip.hitpoints.is_empty() || self.warp_working.is_some()) {
                    let working_hitpoints: Option<Vec<u64>> = self
                        .warp_working
                        .as_ref()
                        .filter(|drag| {
                            drag.hitpoint_mode
                                && drag.track_id == track.id
                                && drag.clip_id == clip.id
                        })
                        .map(|drag| drag.markers.iter().map(|(source, _)| *source).collect());
                    let sources = working_hitpoints.unwrap_or_else(|| clip.hitpoints.clone());
                    // Too narrow to read: a 6px diamond cannot sit
                    // legibly on a sub-diamond-wide clip.
                    if !sources.is_empty() && clip_width >= 6.0 {
                        if let Some(core) = self.core.as_ref() {
                            if let Some((span, source_window, spf)) = self.hitpoint_conversion(clip)
                            {
                                let region_start =
                                    core.beats_to_samples(f64::from(clip.start_beat.max(0.0)));
                                let tick_y = clip_y + (clip_height.min(8.0) / 2.0).max(2.0);
                                let half = 3.0;
                                let tick_color = Color::from_rgba8(77, 141, 217, 235);
                                let mut last_x = f64::NEG_INFINITY;
                                for pass in 0..clip.loop_count.max(1).min(4096) {
                                    let pass_start = region_start
                                        .saturating_add(span.saturating_mul(pass as u64));
                                    // Stop once this pass starts past
                                    // the clip's right edge.
                                    let pass_start_x =
                                        x_for_beat(core.samples_to_beats(pass_start) as f32);
                                    if pass_start_x > clip_x + clip_width {
                                        break;
                                    }
                                    for source in &sources {
                                        let Some(rel) = hitpoint_timeline_offset(
                                            *source,
                                            clip.source_offset,
                                            source_window,
                                            spf,
                                        ) else {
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
                                        scene.fill(
                                            Fill::NonZero,
                                            Affine::IDENTITY,
                                            tick_color,
                                            None,
                                            &diamond,
                                        );
                                        scene.stroke(
                                            &Stroke::new(0.8),
                                            Affine::IDENTITY,
                                            Color::from_rgba8(40, 38, 55, 235),
                                            None,
                                            &diamond,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Overlap crossfade zones mirror the engine's auto-derive
            // contract: two unmuted clips that share timeline time are
            // crossfaded (capped at 8192 samples, larger existing fades
            // preserved), and the lane must show exactly that. Muted clips
            // get no crossfade and paint none.
            let mut sorted: Vec<&crate::ui_shared::arrange_model::ArrangeClip> =
                track.clips.iter().filter(|clip| !clip.muted).collect();
            sorted.sort_by(|a, b| {
                a.start_beat
                    .partial_cmp(&b.start_beat)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            for pair in sorted.windows(2) {
                let (prev, next) = (pair[0], pair[1]);
                let prev_end = prev.start_beat + prev.length_beats;
                if next.start_beat >= prev_end {
                    continue;
                }
                let zone_start_beat = next.start_beat.max(prev.start_beat);
                let cap_beats = self
                    .core
                    .as_ref()
                    .map(|core| core.samples_to_beats(8192) as f32)
                    .unwrap_or(8192.0 / 48000.0 * 120.0 / 60.0);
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
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(255, 255, 255, 26),
                    None,
                    &zone_fill,
                );
                let x_curve = Stroke::new(1.0);
                let mut left_to_right = vello::kurbo::BezPath::new();
                left_to_right.move_to((zone_x0, zone_y0));
                left_to_right.line_to((zone_x1, zone_y1));
                let mut right_to_left = vello::kurbo::BezPath::new();
                right_to_left.move_to((zone_x1, zone_y0));
                right_to_left.line_to((zone_x0, zone_y1));
                scene.stroke(
                    &x_curve,
                    Affine::IDENTITY,
                    Color::from_rgba8(255, 255, 255, 120),
                    None,
                    &left_to_right,
                );
                scene.stroke(
                    &x_curve,
                    Affine::IDENTITY,
                    Color::from_rgba8(255, 255, 255, 120),
                    None,
                    &right_to_left,
                );
            }
        }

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
    }
}

#[cfg(test)]
mod navigation_tests {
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

    /// A tracked touch pointer event (round-28 P3-5): `pointer()`
    /// above is the legacy mouse shape (`pointer_id: None`).
    fn touch_pointer(phase: CanvasPointerPhase, x: f64, y: f64, id: u64) -> CanvasPointerEvent {
        let mut event = pointer(phase, x, y);
        event.kind = ame_ui::app::CanvasPointerKind::Touch;
        event.pointer_id = Some(id);
        event
    }

    /// App + offline engine + arrange geometry for the ruler
    /// gesture tests (the setup `ruler_click_seeks_and_ruler_drag_pans`
    /// inlines).
    fn ruler_app() -> (HirariAmeApp, Rc<HirariCore>, ArrangeCanvasGeometry) {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        app.timeline_end_beats.set(128.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, tracks.len().max(1), 1.0, 0.0);
        app.arrange_geometry = geometry;
        core.set_playhead(0);
        (app, core, geometry)
    }

    #[test]
    fn overview_drag_pans_the_canvas_without_seeking_the_transport() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.timeline_end_beats.set(128.0);
        app.arrange_zoom.set(2.0);
        app.arrange_overview_width = 168.0;
        core.set_playhead(core.beats_to_samples(6.0));

        assert!(app.on_canvas_pointer_event(
            "arrange_overview",
            pointer(CanvasPointerPhase::Down, 44.0, 14.0)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), 0.0);
        assert!(app.on_canvas_pointer_event(
            "arrange_overview",
            pointer(CanvasPointerPhase::Moved, 84.0, 14.0)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), 32.0);
        assert!(app.on_canvas_pointer_event(
            "arrange_overview",
            pointer(CanvasPointerPhase::Up, 168.0, 14.0)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), 64.0);
        assert!(!app.on_canvas_pointer_event(
            "arrange_overview",
            pointer(CanvasPointerPhase::Moved, 4.0, 14.0)
        ));
        assert_eq!(core.get_playhead(), core.beats_to_samples(6.0));
    }

    #[test]
    fn ruler_click_seeks_and_ruler_drag_pans() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        app.timeline_end_beats.set(128.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, tracks.len().max(1), 1.0, 0.0);
        app.arrange_geometry = geometry;
        core.set_playhead(0);

        // A click in the ruler band (above the arranger lane, between
        // section chips) seeks to the pressed beat on release, like a
        // lane click: a sub-threshold move still seeks to the press
        // point, and the view does not pan.
        let down_x = f64::from(geometry.x_for_beat(16.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Moved, down_x + 2.0, 5.0)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), 0.0);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Up, down_x + 2.0, 5.0)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 16.0).abs() < 0.001,
            "ruler click should seek to beat 16, got {seek_beat}"
        );
        assert_eq!(app.arrange_scroll_beats.get(), 0.0);
        assert!(!app.panning, "pan state must clear on release");

        // A drag in the ruler band pans and never seeks.
        app.arrange_scroll_beats.set(0.0);
        core.set_playhead(core.beats_to_samples(8.0));
        let drag_start = f64::from(geometry.x_for_beat(48.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Down, drag_start, 5.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Moved, drag_start - 68.0, 5.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Up, drag_start - 68.0, 5.0)
        ));
        assert_eq!(core.get_playhead(), core.beats_to_samples(8.0));
        let expected_scroll = 68.0 / f64::from(geometry.px_per_beat);
        assert!(
            (f64::from(app.arrange_scroll_beats.get()) - expected_scroll).abs() < 0.001,
            "scroll {} != {expected_scroll}",
            app.arrange_scroll_beats.get()
        );

        // A cancelled press seeks nothing.
        app.arrange_scroll_beats.set(0.0);
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Cancelled, down_x, 5.0)
        ));
        assert_eq!(core.get_playhead(), core.beats_to_samples(8.0));
    }

    #[test]
    fn ruler_chip_click_still_arms_its_cycle_section() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        app.timeline_end_beats.set(128.0);
        app.markers.set(vec![
            ArrangeMarker {
                id: 1,
                label: "A".to_owned(),
                beat: 0.0,
                color: [255, 0, 0],
                end_beat: None,
            },
            ArrangeMarker {
                id: 2,
                label: "B".to_owned(),
                beat: 32.0,
                color: [0, 255, 0],
                end_beat: None,
            },
        ]);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        core.set_playhead(0);
        let x = f64::from(geometry.x_for_beat(16.0));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, 5.0)));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x, 5.0)));
        // The chip armed the section's cycle instead of seeking.
        assert_eq!(core.get_playhead(), 0);
        assert_eq!(app.cycle_start_beats.get(), 0.0);
        assert_eq!(app.cycle_end_beats.get(), 32.0);
        assert!(app.loop_enabled.get());
    }

    /// Ruler app plus a seeded ranged marker A (8..24) and point marker
    /// B (32), mirrored into the app exactly as the poll publishes it.
    fn chip_app() -> (HirariAmeApp, Rc<HirariCore>, ArrangeCanvasGeometry) {
        let (mut app, core, geometry) = ruler_app();
        // Marker history pops at native depth 0 (chord-domain
        // precedent): drain any native entries app creation
        // recorded (prefs/device apply is environment-dependent)
        // so the drag's undo deterministically takes the pop path.
        // No marker history exists yet, so these undos cannot pop
        // marker entries.
        for _ in 0..8 {
            core.undo();
        }
        assert!(core.upsert_marker_with_end_beat(10, "A", 8.0, "#ff0000", Some(24.0)));
        assert!(core.upsert_marker(11, "B", 32.0, "#00ff00"));
        app.markers.set(parse_markers(&core.markers_json()));
        (app, core, geometry)
    }

    fn seeded_core_marker(core: &HirariCore, id: u32) -> (f64, Option<f64>) {
        let marker = parse_markers(&core.markers_json())
            .into_iter()
            .find(|marker| marker.id == id)
            .expect("seeded marker must exist in the core");
        (marker.beat, marker.end_beat)
    }

    #[test]
    fn marker_chip_drag_retimes_in_one_undo_step() {
        let (mut app, core, geometry) = chip_app();
        let before = core.markers_json();
        let down_x = f64::from(geometry.x_for_beat(12.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        // The press arms a pending drag only: no core write, and the
        // cycle arm now happens on a tap release, not on Down.
        assert_eq!(app.marker_chip_drag().map(|drag| drag.id), Some(10));
        assert!(!app.loop_enabled.get());
        // A second touch cannot steal the live chip gesture.
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, down_x, 5.0, 2)
        ));
        // Grab offset is 4 beats (press 12, marker start 8); the cursor
        // at ~16.1 snaps the target start to 12.0 at the default 1/16
        // division, preserving the 16-beat range length.
        let drag_x = f64::from(geometry.x_for_beat(16.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        let preview = app.marker_chip_drag().expect("drag must stay live");
        assert!(preview.crossed, "crossed drag must latch");
        assert_eq!(
            (preview.current_beat, preview.current_end_beat),
            (12.0, Some(28.0))
        );
        assert_eq!(
            core.markers_json(),
            before,
            "the live preview must not write the core"
        );
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, drag_x, 5.0))
        );
        assert!(app.marker_chip_drag().is_none());
        assert_eq!(seeded_core_marker(&core, 10), (12.0, Some(28.0)));
        assert_eq!(seeded_core_marker(&core, 11), (32.0, None));
        assert!(
            !app.loop_enabled.get(),
            "a crossed drag retimes instead of arming the cycle"
        );
        assert_eq!(app.status.get(), "MARKER A 12.00..28.00");
        core.undo();
        assert_eq!(
            core.markers_json(),
            before,
            "one undo must restore the pre-drag marker table"
        );
        core.redo();
        assert_eq!(seeded_core_marker(&core, 10), (12.0, Some(28.0)));
    }

    #[test]
    fn marker_chip_edge_drags_resize_the_range_in_one_undo_step() {
        // Right edge: press within a few px of the explicit end (24).
        let (mut app, core, geometry) = chip_app();
        let down_x = f64::from(geometry.x_for_beat(23.9));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert_eq!(app.marker_chip_drag().map(|drag| drag.edge), Some(2));
        let drag_x = f64::from(geometry.x_for_beat(30.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, drag_x, 5.0))
        );
        assert_eq!(seeded_core_marker(&core, 10), (8.0, Some(30.0)));
        core.undo();
        assert_eq!(seeded_core_marker(&core, 10), (8.0, Some(24.0)));

        // Left edge: press within a few px of the start (8).
        let (mut app, core, geometry) = chip_app();
        app.markers.set(parse_markers(&core.markers_json()));
        let down_x = f64::from(geometry.x_for_beat(8.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert_eq!(app.marker_chip_drag().map(|drag| drag.edge), Some(1));
        let drag_x = f64::from(geometry.x_for_beat(12.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, drag_x, 5.0))
        );
        assert_eq!(seeded_core_marker(&core, 10), (12.0, Some(24.0)));
        core.undo();
        assert_eq!(seeded_core_marker(&core, 10), (8.0, Some(24.0)));
    }

    #[test]
    fn marker_chip_drag_respects_snap_division() {
        let (mut app, core, geometry) = chip_app();
        app.arrange_snap_division.set(4.0);
        let down_x = f64::from(geometry.x_for_beat(12.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        // Cursor ~19.4 with a 4-beat grab offset snaps to beat 15 at a
        // whole-beat division, shifting the range end to 31.
        let drag_x = f64::from(geometry.x_for_beat(19.4));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, drag_x, 5.0))
        );
        assert_eq!(seeded_core_marker(&core, 10), (15.0, Some(31.0)));
        core.undo();
        assert_eq!(seeded_core_marker(&core, 10), (8.0, Some(24.0)));
    }

    #[test]
    fn marker_chip_tap_still_arms_cycle_and_cancel_discards_the_drag() {
        // Sub-threshold release: the landed tap arms the cycle to the
        // next marker (32) and leaves the marker table untouched.
        let (mut app, core, geometry) = chip_app();
        let before = core.markers_json();
        let down_x = f64::from(geometry.x_for_beat(12.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Moved, down_x + 2.0, 5.0)
        ));
        assert!(
            app.marker_chip_drag().is_some_and(|drag| !drag.crossed),
            "a 2px move must stay a tap candidate"
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Up, down_x + 2.0, 5.0)
        ));
        assert_eq!(core.markers_json(), before, "a tap must not retime");
        assert_eq!(app.cycle_start_beats.get(), 8.0);
        assert_eq!(app.cycle_end_beats.get(), 32.0);
        assert!(app.loop_enabled.get());

        // A cancelled crossed drag restores everything: no core write,
        // no cycle arm, no live drag.
        let (mut app, core, geometry) = chip_app();
        let before = core.markers_json();
        let down_x = f64::from(geometry.x_for_beat(12.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        let drag_x = f64::from(geometry.x_for_beat(16.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        assert!(
            app.marker_chip_drag().is_some_and(|drag| drag.crossed),
            "the preview drag must be live before cancel"
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Cancelled, drag_x, 5.0)
        ));
        assert!(app.marker_chip_drag().is_none());
        assert_eq!(
            core.markers_json(),
            before,
            "cancel must not write the core"
        );
        assert!(!app.loop_enabled.get(), "cancel must not arm the cycle");
    }

    #[test]
    fn second_pointer_cannot_hijack_a_live_ruler_pan_and_owner_up_completes_it() {
        let (mut app, core, geometry) = ruler_app();
        core.set_playhead(core.beats_to_samples(8.0));
        let drag_start = f64::from(geometry.x_for_beat(48.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, drag_start, 5.0, 1)
        ));
        assert!(app.panning);
        assert_eq!(app.arrange_active_pointer_id, Some(Some(1)));
        // The owner crosses the click threshold: the pan latches.
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Moved, drag_start - 68.0, 5.0, 1)
        ));
        assert!(app.panning_crossed);
        let scroll_at_pan = app.arrange_scroll_beats.get();
        let down_x_at_pan = app.down_x;
        let pan_last_x_at_pan = app.pan_last_x;

        // A second touch lands mid-pan: its Down/Moved/Up must not
        // overwrite the press anchors, reset the latched crossing,
        // move the view, seek, or release the owner's gesture.
        let intruder_x = f64::from(geometry.x_for_beat(16.0));
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, intruder_x, 5.0, 2)
        ));
        assert_eq!(app.down_x, down_x_at_pan);
        assert_eq!(app.pan_last_x, pan_last_x_at_pan);
        assert!(
            app.panning_crossed,
            "intruder Down must not reset the crossing latch"
        );
        assert!(app.panning);
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Moved, intruder_x - 200.0, 5.0, 2)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), scroll_at_pan);
        assert_eq!(app.pan_last_x, pan_last_x_at_pan);
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, intruder_x, 5.0, 2)
        ));
        assert!(app.panning, "intruder Up must not release the owner's pan");
        assert_eq!(app.arrange_active_pointer_id, Some(Some(1)));
        assert_eq!(core.get_playhead(), core.beats_to_samples(8.0));

        // The owner keeps panning and releases normally: 68px + 10px
        // of travel, and no seek after a crossed pan.
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Moved, drag_start - 78.0, 5.0, 1)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, drag_start - 78.0, 5.0, 1)
        ));
        assert!(!app.panning);
        assert_eq!(app.arrange_active_pointer_id, None);
        assert_eq!(core.get_playhead(), core.beats_to_samples(8.0));
        let expected_scroll = 78.0 / f64::from(geometry.px_per_beat);
        assert!(
            (f64::from(app.arrange_scroll_beats.get()) - expected_scroll).abs() < 0.001,
            "scroll {} != {expected_scroll}",
            app.arrange_scroll_beats.get()
        );
    }

    #[test]
    fn second_pointer_up_or_cancel_cannot_seek_or_release_a_ruler_click() {
        let (mut app, core, geometry) = ruler_app();
        let down_x = f64::from(geometry.x_for_beat(16.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, down_x, 5.0, 1)
        ));
        assert!(app.panning && !app.panning_crossed);
        // The second touch presses and releases at its own point: in
        // the unguarded handler that overwrote `down_x` and its Up
        // seeked there while clearing the first pointer's pan.
        let intruder_x = f64::from(geometry.x_for_beat(48.0));
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, intruder_x, 5.0, 2)
        ));
        assert_eq!(
            app.down_x, down_x,
            "intruder Down must not overwrite the press point"
        );
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, intruder_x, 5.0, 2)
        ));
        assert!(
            app.panning,
            "intruder Up must not release the owner's click"
        );
        assert_eq!(core.get_playhead(), 0, "intruder Up must not seek");
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Cancelled, intruder_x, 5.0, 2)
        ));
        assert!(
            app.panning,
            "intruder Cancelled must not release the owner's click"
        );
        assert_eq!(app.arrange_active_pointer_id, Some(Some(1)));

        // The owner's own sub-threshold release seeks to the owner's
        // pressed beat, exactly as the single-pointer path does.
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Moved, down_x + 2.0, 5.0, 1)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, down_x + 2.0, 5.0, 1)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 16.0).abs() < 0.001,
            "owner release should seek to beat 16, got {seek_beat}"
        );
        assert!(!app.panning);
        assert_eq!(app.arrange_active_pointer_id, None);
    }

    #[test]
    fn chip_down_during_ruler_pan_does_not_arm_cycle_or_steal_the_gesture() {
        let (mut app, core, geometry) = ruler_app();
        app.markers.set(vec![
            ArrangeMarker {
                id: 1,
                label: "A".to_owned(),
                beat: 32.0,
                color: [255, 0, 0],
                end_beat: None,
            },
            ArrangeMarker {
                id: 2,
                label: "B".to_owned(),
                beat: 64.0,
                color: [0, 255, 0],
                end_beat: None,
            },
        ]);
        let cycle_before = (
            app.cycle_start_beats.get(),
            app.cycle_end_beats.get(),
            app.loop_enabled.get(),
        );
        // Owner presses before the first chip (beat 16 < 32): no chip
        // hit, so the ruler press arms the click-seek/pan gesture.
        let owner_x = f64::from(geometry.x_for_beat(16.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, owner_x, 5.0, 1)
        ));
        assert!(app.panning);
        // Second touch presses the A chip (beat 48 lies in 32..64):
        // unguarded, that Down returned through the chip arm leaving
        // the stale pan anchors live. Guarded, it is ignored whole.
        let chip_x = f64::from(geometry.x_for_beat(48.0));
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, chip_x, 5.0, 2)
        ));
        assert_eq!(
            (
                app.cycle_start_beats.get(),
                app.cycle_end_beats.get(),
                app.loop_enabled.get()
            ),
            cycle_before,
            "chip Down during a live pan must not arm its cycle section"
        );
        assert_eq!(app.down_x, owner_x);
        assert!(app.panning);
        assert_eq!(core.get_playhead(), 0);
        // Intruder release changes nothing; the owner's click release
        // then seeks to the owner's press point, cycle still unarmed.
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, chip_x, 5.0, 2)
        ));
        assert!(app.panning);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, owner_x, 5.0, 1)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 16.0).abs() < 0.001,
            "owner release should seek to beat 16, got {seek_beat}"
        );
        assert!(!app.panning);
        assert_eq!(
            (
                app.cycle_start_beats.get(),
                app.cycle_end_beats.get(),
                app.loop_enabled.get()
            ),
            cycle_before
        );
    }

    #[test]
    fn owner_cancel_releases_the_gesture_so_the_next_pointer_can_seek() {
        let (mut app, core, geometry) = ruler_app();
        let first_x = f64::from(geometry.x_for_beat(16.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, first_x, 5.0, 1)
        ));
        assert!(app.panning);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Cancelled, first_x, 5.0, 1)
        ));
        assert!(!app.panning, "owner Cancelled must release the gesture");
        assert_eq!(app.arrange_active_pointer_id, None);
        assert_eq!(core.get_playhead(), 0, "a cancelled press seeks nothing");

        // Ownership is free: a fresh pointer arms and seeks normally.
        let second_x = f64::from(geometry.x_for_beat(48.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, second_x, 5.0, 2)
        ));
        assert_eq!(app.arrange_active_pointer_id, Some(Some(2)));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, second_x, 5.0, 2)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 48.0).abs() < 0.001,
            "reclaiming pointer should seek to beat 48, got {seek_beat}"
        );
        assert!(!app.panning);
        assert_eq!(app.arrange_active_pointer_id, None);
    }

    #[test]
    fn tracked_touch_cannot_steal_a_mouse_ruler_click() {
        let (mut app, core, geometry) = ruler_app();
        let down_x = f64::from(geometry.x_for_beat(16.0));
        // Legacy mouse arm: `pointer_id: None` owns as `Some(None)`.
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert_eq!(app.arrange_active_pointer_id, Some(None));
        let intruder_x = f64::from(geometry.x_for_beat(48.0));
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, intruder_x, 5.0, 7)
        ));
        assert_eq!(app.down_x, down_x);
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, intruder_x, 5.0, 7)
        ));
        assert!(app.panning, "touch Up must not release the mouse gesture");
        assert_eq!(core.get_playhead(), 0);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Up, down_x + 1.0, 5.0)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 16.0).abs() < 0.001,
            "mouse release should seek to beat 16, got {seek_beat}"
        );
        assert!(!app.panning);
        assert_eq!(app.arrange_active_pointer_id, None);
    }

    #[test]
    fn overlapping_audio_and_midi_can_each_be_selected_on_one_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        let track_id = core.add_audio_track();
        assert!(core.set_track_name(track_id, "Audio + MIDI"));
        let audio = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track_id, audio.to_str().unwrap(), 0.0));
        let note_length = core.beats_to_samples(0.5);
        for (beat, pitch) in [(0.0, 60), (0.5, 64), (1.0, 67), (140.0, 72)] {
            core.set_midi_note(
                track_id,
                pitch,
                100,
                core.beats_to_samples(beat),
                note_length,
            );
        }
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks
            .iter()
            .position(|track| track.id == track_id)
            .unwrap();
        let track = &tracks[lane];
        let audio_clip = track.clips.iter().find(|clip| !clip.midi).unwrap();
        let midi_clip = track.clips.iter().find(|clip| clip.midi).unwrap();
        let audio_id = audio_clip.id;
        let midi_id = midi_clip.id;
        let overlap_start = audio_clip.start_beat.max(midi_clip.start_beat);
        let overlap_end = (audio_clip.start_beat + audio_clip.length_beats)
            .min(midi_clip.start_beat + midi_clip.length_beats);
        assert!(
            overlap_end > overlap_start,
            "clips should overlap: {audio_clip:?}, {midi_clip:?}"
        );
        let overlap_beat = (overlap_start + overlap_end) / 2.0;
        assert!(app.timeline_end_beats.get() >= 140.5);

        let geometry = arrange_canvas_geometry(
            1100.0,
            400.0,
            app.timeline_end_beats.get(),
            tracks.len(),
            1.0,
            0.0,
        );
        app.arrange_geometry = geometry;
        for (midi, id) in [(false, audio_id), (true, midi_id)] {
            let (top, height) = geometry.clip_lane(lane, true, midi);
            let x = f64::from(geometry.x_for_beat(overlap_beat));
            let y = f64::from(top + height / 2.0);
            assert_eq!(
                clip_at(&tracks, &geometry, x as f32, y as f32),
                Some((track_id, id))
            );
            assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, y)));
            assert_eq!(app.selected_clip.get(), Some((track_id, id)));
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x, y));
        }

        if let Some(path) = std::env::var_os("HIRARI_MIXED_SHOT") {
            app.show_genesis.set(false);
            app.arrange_zoom.set(4.0);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !app
                .clip_peaks
                .with(|peaks| peaks.contains_key(&(track_id, audio_id)))
            {
                app.poll_waveforms(&core);
                assert!(
                    std::time::Instant::now() < deadline,
                    "missing preview waveform"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            let viewport = Viewport {
                width: 1400,
                height: 760,
            };
            let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }
    }

    #[test]
    fn pencil_edits_new_and_legacy_midi_lanes_and_survives_reopening() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let audio = core.add_audio_track();
        assert!(core.set_track_name(audio, "Bass"));
        let mixed = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(mixed, media.to_str().unwrap(), 0.0));
        core.set_midi_note(mixed, 60, 100, 0, core.beats_to_samples(0.5));
        app.refresh_arrange_state(&core);
        app.untitled_project_name.set("Mesa Bloom");
        app.mark_project_clean();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        // Cycle the footer kind AUDIO -> MIDI -> INST, then add the track.
        for label in ["KIND:AUDIO", "KIND:MIDI", "Add track"] {
            let button = harness.find_button(label).unwrap();
            assert!(harness.click_button(button).unwrap(), "{label}");
        }
        let button = harness.find_button("Draw MIDI notes").unwrap();
        assert!(harness.click_button(button).unwrap());
        assert!(harness.find_button("Mesa Bloom*").is_some());
        let app = harness.app_mut();
        let instrument = app.piano_track.get();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Glass Keys"));
        app.refresh_arrange_state(&core);
        assert!(app.project_dirty());
        assert_eq!(app.arrange_tool.get(), 1);
        app.arrange_snap_division.set(16.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let lock = app.arrange_locked.clone();
        let mut draw = |track_id, midi_row, beat| {
            let lane = tracks
                .iter()
                .position(|track| track.id == track_id)
                .unwrap();
            let (top, height) = geometry.clip_lane(lane, tracks[lane].has_mixed_clips(), midi_row);
            let x = f64::from(geometry.x_for_beat(beat));
            let y = f64::from(top + height / 2.0);
            assert!(
                app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, y),)
            );
        };
        let read_notes = |core: &HirariCore| {
            parse_midi_notes(&core.midi_notes_json(), |sample| {
                core.samples_to_beats(sample)
            })
        };
        let original = read_notes(&core);
        assert_eq!(original.len(), 1);
        draw(audio, false, 2.14);
        draw(mixed, false, 2.14);
        assert_eq!(read_notes(&core), original);
        lock.set(true);
        draw(instrument, true, 2.14);
        assert_eq!(read_notes(&core), original);
        lock.set(false);
        draw(mixed, true, 2.14);
        draw(instrument, true, 2.14);
        let edited = read_notes(&core);
        assert_eq!(edited.len(), 3);
        for track_id in [mixed, instrument] {
            assert!(edited.iter().any(|note| {
                note.track_id == track_id
                    && note.pitch == 66
                    && (note.start_beat - 2.0).abs() < 0.001
                    && (note.length_beats - 0.25).abs() < 0.001
            }));
        }
        core.undo();
        assert_eq!(read_notes(&core).len(), 2);
        core.redo();
        assert_eq!(read_notes(&core), edited);

        let path =
            std::env::temp_dir().join(format!("hirari-pencil-{}.hirari", std::process::id()));
        let path_text = path.to_str().unwrap();
        app.project_path.replace(Some(path_text.to_owned()));
        app.request_project_save();
        // Batch 490: saves run on the core worker now; pump the
        // harvest until the request clears before asserting.
        for _ in 0..500 {
            if app.save_request.get().is_none() && !core.project_save_active() {
                break;
            }
            app.poll_project_save_harvest(&core);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(!app.project_dirty());
        let reopened = HirariCore::new_offline().expect("second offline engine");
        let loaded = reopened.load_project(path_text);
        std::fs::remove_file(path).unwrap();
        assert!(loaded);
        assert_eq!(read_notes(&reopened), edited);
        let reopened_tracks = HirariAmeApp::read_arrange_tracks(&reopened);
        assert!(reopened_tracks.iter().any(|track| {
            track.id == instrument && track.kind == "Instrument" && track.name == "Glass Keys"
        }));
    }

    #[test]
    fn arrange_midi_drag_and_duplicate_preserve_beats_across_tempo_changes() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert!(core.set_tempo_event(0.0, 120.0, false));
        assert!(core.set_tempo_event(8.0, 60.0, false));
        for (pitch, beat) in [(60, 1.0), (64, 1.5), (60, 20.0)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.5);
            core.set_midi_note(track, pitch, 93, start, end - start);
        }
        app.refresh_arrange_state(&core);
        app.arrange_snap_division.set(16.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_at = |phase, beat| {
            pointer(
                phase,
                f64::from(geometry.x_for_beat(beat)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            )
        };
        let notes = || {
            parse_midi_notes(&core.midi_notes_json(), |sample| {
                core.samples_to_beats(sample)
            })
        };
        let original = notes();
        for phase in [CanvasPointerPhase::Cancelled, CanvasPointerPhase::Up] {
            assert!(
                app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Down, 1.25))
            );
            assert!(
                app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Moved, 9.25))
            );
            assert_eq!(app.move_delta_beats, 8.0);
            assert_eq!(notes(), original, "drag preview must not write notes");
            assert!(app.on_canvas_pointer_event("arrange", event_at(phase, 9.25)));
        }
        let moved = notes();
        assert_eq!(moved.len(), 3);
        assert!((moved[0].start_beat - 9.0).abs() < 0.001);
        assert!((moved[1].start_beat - 9.5).abs() < 0.001);
        assert_eq!(moved[2], original[2]);
        assert!((moved[0].length_beats - 0.5).abs() < 0.001);
        assert!((moved[1].length_beats - 0.5).abs() < 0.001);
        assert_eq!(moved[0].velocity, original[0].velocity);
        assert!(app.selected_clip.get().is_some());
        let source = core.beats_to_samples(9.0)..core.beats_to_samples(10.0);
        assert_eq!(core.reposition_midi_notes(track, source, 11.0, true), None);
        assert_eq!(notes(), moved, "an onset collision rejects the whole copy");
        app.arrange_tool.set(3);
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Down, 9.25)));
        let copied = notes();
        assert_eq!(copied.len(), 5);
        assert_eq!(&copied[..2], &moved[..2]);
        assert_eq!(copied[2].pitch, 60);
        assert!((copied[2].start_beat - 10.0).abs() < 0.001);
        assert_eq!(copied[3].pitch, 64);
        assert!((copied[3].start_beat - 10.5).abs() < 0.001);
        assert_eq!(copied[4], original[2]);
        core.undo();
        assert_eq!(notes(), moved);
        core.undo();
        assert_eq!(notes(), original);
        core.redo();
        core.redo();
        assert_eq!(notes(), copied);
    }

    #[test]
    fn ctrl_drag_copies_midi_clip_and_keeps_original() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(60, 1.0), (64, 1.5)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.5);
            core.set_midi_note(track, pitch, 93, start, end - start);
        }
        app.refresh_arrange_state(&core);
        app.arrange_snap_division.set(16.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let mut event_at = |phase, beat| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.control = true;
            event
        };
        let notes = || {
            parse_midi_notes(&core.midi_notes_json(), |sample| {
                core.samples_to_beats(sample)
            })
        };
        let original = notes();
        assert_eq!(original.len(), 2);

        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Down, 1.25)));
        assert!(app.move_copy, "Ctrl held at Down must arm copy-drag");
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Moved, 9.25)));
        assert_eq!(notes(), original, "drag preview must not write notes");
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Up, 9.25)));
        assert!(!app.move_copy, "copy state must clear on release");

        let copied = notes();
        assert_eq!(copied.len(), 4, "copy-drag must duplicate the clip notes");
        assert_eq!(&copied[..2], &original[..]);
        assert_eq!(copied[2].pitch, 60);
        assert!((copied[2].start_beat - 9.0).abs() < 0.001);
        assert_eq!(copied[3].pitch, 64);
        assert!((copied[3].start_beat - 9.5).abs() < 0.001);
        assert!(app.status.get().contains("DUPLICATED"));

        core.undo();
        assert_eq!(notes(), original, "copy-drag must undo in one step");
    }

    #[test]
    fn piano_copy_commit_clones_note_and_keeps_original() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(1.0);
        let end = core.beats_to_samples(1.5);
        core.set_midi_note(track, 60, 100, start, end - start);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 1);

        app.piano_edit = Some(PianoEdit {
            kind: PianoEditKind::Move,
            note_index: Some(0),
            down_x: 0.0,
            down_y: 0.0,
            orig_pitch: 60,
            orig_start: 1.0,
            orig_length: 0.5,
            delta_beats: 2.0,
            delta_pitches: 2,
            copy: true,
            others: Vec::new(),
            voice: 0,
        });
        app.commit_piano_edit();

        let after = parse_midi_notes(&core.midi_notes_json(), |sample| {
            core.samples_to_beats(sample)
        });
        assert_eq!(after.len(), 2, "copy commit must clone the note");
        assert_eq!(after[0].pitch, 60);
        assert!((after[0].start_beat - 1.0).abs() < 0.001);
        assert_eq!(after[1].pitch, 62);
        assert!((after[1].start_beat - 3.0).abs() < 0.001);
    }

    #[test]
    fn previews_ctrl_drag_copy_ghost() {
        let Ok(output) = std::env::var("HIRARI_COPY_DRAG_SHOT") else {
            return;
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(60, 1.0), (64, 1.5)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.5);
            core.set_midi_note(track, pitch, 93, start, end - start);
        }
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.arrange_snap_division.set(16.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let mut event_at = |phase, beat| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.control = true;
            event
        };
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Down, 1.25)));
        assert!(app.move_copy);
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Moved, 9.25)));
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn cursor_reflects_locked_and_tool_gestures() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-cursor-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut bytes = Vec::new();
        let frames: u32 = 48_000;
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for i in 0..frames {
            bytes.extend(((i % 64) as i16 * 256).to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(audio, &wav.to_string_lossy(), 0.0));
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == audio).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let clip_id = tracks[lane].clips[0].id;
        // Near the clip bottom: below the gain line and fade handles,
        // so only the trim edge is hit-testable there.
        let (lane_top, lane_height) = geometry.clip_lane(lane, false, false);
        let clip_height = (lane_height - 4.0).clamp(2.0, 42.0);
        let y = f64::from(lane_top + (lane_height - clip_height) / 2.0 + clip_height - 1.0);
        let edge_x = f64::from(geometry.x_for_beat(0.0));

        // Baseline: select tool over an unlocked trim edge resizes.
        assert_eq!(
            app.canvas_cursor("arrange", edge_x, y),
            Some(ame_ui::CursorIcon::EwResize)
        );
        // Locked clip: Down only selects, so no resize promise.
        assert!(core.set_region_locked(audio, clip_id as u32, true));
        app.refresh_arrange_state(&core);
        assert_eq!(
            app.canvas_cursor("arrange", edge_x, y),
            Some(ame_ui::CursorIcon::Pointer)
        );
        assert!(core.set_region_locked(audio, clip_id as u32, false));
        app.refresh_arrange_state(&core);
        // Split tool splits on Down — still no trim promise.
        app.arrange_tool.set(2);
        assert_eq!(
            app.canvas_cursor("arrange", edge_x, y),
            Some(ame_ui::CursorIcon::Pointer)
        );
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn cursor_reflects_piano_zones() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(1.0);
        let end = core.beats_to_samples(1.5);
        core.set_midi_note(track, 60, 100, start, end - start);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let notes = app.piano_notes.get();
        assert!(!notes.is_empty());
        let geometry = piano_roll_geometry(800.0, 360.0, 32.0, &notes);
        app.piano_geometry = geometry;
        app.piano_canvas_height = 400.0;

        let note_y = f64::from(geometry.y_for_pitch(60));
        // Just inside the note's right edge: note_at is end-exclusive,
        // and the resize zone is the last 6px inside the note.
        let right_edge = f64::from(geometry.x_for_beat(1.5)) - 3.0;
        assert_eq!(
            app.canvas_cursor("piano", right_edge, note_y),
            Some(ame_ui::CursorIcon::EwResize),
            "right-edge resize zone must advertise resize"
        );
        assert_eq!(
            app.canvas_cursor(
                "piano",
                f64::from(geometry.x_for_beat(8.0)),
                f64::from(geometry.y_for_pitch(72))
            ),
            Some(ame_ui::CursorIcon::Crosshair),
            "empty grid draws on Down, so it must advertise crosshair"
        );
        assert_eq!(
            app.canvas_cursor("piano", 100.0, 395.0),
            Some(ame_ui::CursorIcon::NsResize),
            "velocity lane must advertise vertical drag"
        );

        app.arrange_locked.set(true);
        assert_eq!(
            app.canvas_cursor("piano", right_edge, note_y),
            Some(ame_ui::CursorIcon::Pointer),
            "locked notes only select on Down"
        );
        assert_eq!(app.canvas_cursor("piano", 100.0, 395.0), None);
    }

    #[test]
    fn piano_shift_marquee_and_click_toggle_then_group_move() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(60u8, 1.0f64), (64u8, 1.5f64)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.5);
            core.set_midi_note(track, pitch, 100, start, end - start);
        }
        app.piano_track.set(track);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let notes = app.piano_notes.get();
        assert_eq!(notes.len(), 2);
        let g60 = notes.iter().position(|note| note.pitch == 60).unwrap();
        let g64 = notes.iter().position(|note| note.pitch == 64).unwrap();
        let geometry = piano_roll_geometry(800.0, 360.0, 32.0, &notes);
        app.piano_geometry = geometry;
        app.piano_canvas_height = 400.0;
        let row = f64::from(geometry.px_per_pitch);
        let at = |beat: f64, pitch: u8| {
            (
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_pitch(pitch)) + row / 2.0,
            )
        };
        let shift_pointer = |phase: CanvasPointerPhase, x: f64, y: f64| {
            let mut event = pointer(phase, x, y);
            event.modifiers.shift = true;
            event
        };

        // Shift-drag marquee over the empty grid selects both notes.
        let (x1, y1) = at(8.0, 72);
        let (x2, y2) = at(0.5, 60);
        assert!(
            app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Down, x1, y1))
        );
        assert!(
            app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Moved, x2, y2))
        );
        assert!(app.piano_marquee.is_some(), "marquee must be live mid-drag");
        assert!(app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Up, x2, y2)));
        let selected = app.selected_notes.get();
        assert_eq!(selected.len(), 2, "marquee must select both notes");
        assert!(selected.contains(&g60) && selected.contains(&g64));

        // Shift-click toggles one note back out.
        let (cx, cy) = at(1.25, 60);
        assert!(
            app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Down, cx, cy))
        );
        assert!(app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Up, cx, cy)));
        let selected = app.selected_notes.get();
        assert_eq!(selected, vec![g64], "shift-click must toggle the note out");
        assert_eq!(app.selected_note.get(), Some(g64));

        // Shift-click it back in, then a plain drag on a selected note
        // moves the whole group by the same delta.
        assert!(
            app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Down, cx, cy))
        );
        assert!(app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Up, cx, cy)));
        assert_eq!(app.selected_notes.get().len(), 2);
        let (dx, dy) = (
            f64::from(geometry.x_for_beat(3.25)),
            f64::from(geometry.y_for_pitch(62)) + row / 2.0,
        );
        assert!(app.on_canvas_pointer_event("piano", pointer(CanvasPointerPhase::Down, cx, cy)));
        let others = app
            .piano_edit
            .as_ref()
            .expect("group drag must arm an edit")
            .others
            .len();
        assert_eq!(others, 1, "the other selected note must ride along");
        assert!(app.on_canvas_pointer_event("piano", pointer(CanvasPointerPhase::Moved, dx, dy)));
        assert!(app.on_canvas_pointer_event("piano", pointer(CanvasPointerPhase::Up, dx, dy)));
        let moved = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        });
        assert_eq!(moved.len(), 2);
        let by_pitch = |pitch: u8| {
            moved
                .iter()
                .find(|note| note.pitch == pitch)
                .unwrap_or_else(|| panic!("pitch {pitch} must exist after group move"))
        };
        assert!((by_pitch(62).start_beat - 3.0).abs() < 0.001);
        assert!((by_pitch(66).start_beat - 3.5).abs() < 0.001);
        assert!(
            app.selected_notes.get().is_empty() && app.selected_note.get().is_none(),
            "the commit must clear the multi-selection"
        );
    }

    #[test]
    fn arrange_shift_click_and_marquee_select_multiple_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track_a = core.add_instrument_track();
        let track_b = core.add_instrument_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        for track in [track_a, track_b] {
            let start = core.beats_to_samples(1.0);
            let end = core.beats_to_samples(1.5);
            core.set_midi_note(track, 60, 100, start, end - start);
        }
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let clip_a = tracks[lane_a].clips[0].id;
        let clip_b = tracks[lane_b].clips[0].id;
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let shift_at = |phase: CanvasPointerPhase, beat: f64, lane: usize| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = true;
            event
        };

        // Shift-click accumulates both clips (primary follows the click).
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 1.25, lane_a)));
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 1.25, lane_a))
        );
        assert_eq!(app.selected_clips.get(), vec![(track_a, clip_a)]);
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 1.25, lane_b)));
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 1.25, lane_b))
        );
        let selected = app.selected_clips.get();
        assert_eq!(selected.len(), 2, "shift-click must accumulate clips");
        assert!(selected.contains(&(track_a, clip_a)));
        assert!(selected.contains(&(track_b, clip_b)));
        assert_eq!(app.selected_clip.get(), Some((track_b, clip_b)));

        // Shift-drag marquee across both lanes keeps (and re-finds) both.
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 20.0, lane_a)));
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Moved, 0.5, lane_b)));
        assert!(
            app.arrange_marquee.is_some(),
            "marquee must be live mid-drag"
        );
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 0.5, lane_b))
        );
        assert_eq!(app.selected_clips.get().len(), 2);
        assert!(app.status.get().contains("CLIPS SELECTED"));

        // A plain press on a selected clip keeps the group (so it can be
        // group-dragged); a plain press with no drag is a no-op commit.
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(
                CanvasPointerPhase::Down,
                f64::from(geometry.x_for_beat(1.25)),
                f64::from(geometry.y_for_lane(lane_a) + geometry.lane_height / 2.0),
            )
        ));
        assert_eq!(
            app.selected_clips.get().len(),
            2,
            "pressing a selected clip must keep the multi-selection"
        );
        assert_eq!(app.selected_clip.get(), Some((track_a, clip_a)));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(
                CanvasPointerPhase::Up,
                f64::from(geometry.x_for_beat(1.25)),
                f64::from(geometry.y_for_lane(lane_a) + geometry.lane_height / 2.0),
            )
        ));
        assert_eq!(app.selected_clips.get().len(), 2);
        // Toggle A back out; a plain press on the now-single selection
        // resets the extras.
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 1.25, lane_a)));
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 1.25, lane_a))
        );
        assert_eq!(app.selected_clips.get(), vec![(track_b, clip_b)]);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(
                CanvasPointerPhase::Down,
                f64::from(geometry.x_for_beat(1.25)),
                f64::from(geometry.y_for_lane(lane_b) + geometry.lane_height / 2.0),
            )
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(
                CanvasPointerPhase::Up,
                f64::from(geometry.x_for_beat(1.25)),
                f64::from(geometry.y_for_lane(lane_b) + geometry.lane_height / 2.0),
            )
        ));
        assert!(app.selected_clips.get().is_empty());
        assert_eq!(app.selected_clip.get(), Some((track_b, clip_b)));
    }

    #[test]
    fn previews_multi_select_marquee() {
        let Ok(output) = std::env::var("HIRARI_MULTISELECT_SHOT") else {
            return;
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track_a = core.add_instrument_track();
        let track_b = core.add_instrument_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        for track in [track_a, track_b] {
            let start = core.beats_to_samples(1.0);
            let end = core.beats_to_samples(8.0);
            core.set_midi_note(track, 60, 100, start, end - start);
        }
        app.show_genesis.set(false);
        app.arrange_zoom.set(4.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let shift_at = |phase: CanvasPointerPhase, beat: f64, lane: usize| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = true;
            event
        };
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 4.5, lane_a))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 4.5, lane_a))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 4.5, lane_b))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 4.5, lane_b))
        );
        assert_eq!(app.selected_clips.get().len(), 2);
        // Leave a marquee live so the shot shows the drag rectangle too.
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 16.0, lane_a)));
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Moved, 0.5, lane_b)));
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn arrange_group_move_midi_clips_is_one_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track_a = core.add_instrument_track();
        let track_b = core.add_instrument_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let start = core.beats_to_samples(1.0);
        let end = core.beats_to_samples(1.5);
        core.set_midi_note(track_a, 60, 100, start, end - start);
        let start_b = core.beats_to_samples(3.0);
        let end_b = core.beats_to_samples(3.5);
        core.set_midi_note(track_b, 64, 100, start_b, end_b - start_b);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_at = |phase: CanvasPointerPhase, beat: f64, lane: usize, shift: bool| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = shift;
            event
        };
        // Select both clips, then drag the first one: the selection must
        // survive the press and move together.
        for lane in [lane_a, lane_b] {
            let beat = if lane == lane_a { 1.25 } else { 3.25 };
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Down, beat, lane, true)
            ));
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Up, beat, lane, true)
            ));
        }
        assert_eq!(app.selected_clips.get().len(), 2);
        let notes = || parse_midi_notes(&core.midi_notes_json(), |s| core.samples_to_beats(s));
        let original = notes();
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Down, 1.25, lane_a, false)
        ));
        assert_eq!(
            app.selected_clips.get().len(),
            2,
            "grabbing a selected clip must keep the group"
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Moved, 5.25, lane_a, false)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Up, 5.25, lane_a, false)
        ));
        let moved = notes();
        assert_eq!(moved.len(), 2);
        let a = moved.iter().find(|note| note.track_id == track_a).unwrap();
        let b = moved.iter().find(|note| note.track_id == track_b).unwrap();
        assert!(
            (a.start_beat - 5.0).abs() < 0.001,
            "track A clip must move +4 beats"
        );
        assert!(
            (b.start_beat - 7.0).abs() < 0.001,
            "track B clip must move +4 beats too"
        );
        assert!(app.status.get().contains("2 CLIPS MOVED"));
        core.undo();
        assert_eq!(notes(), original, "group move must undo in one step");
        core.redo();
        assert_eq!(notes(), moved, "group move must redo in one step");
    }

    #[test]
    fn arrange_batch_delete_and_group_move_audio_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-batch-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut bytes = Vec::new();
        let frames: u32 = 96_000;
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for i in 0..frames {
            bytes.extend(((i % 64) as i16 * 256).to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track_a, &wav.to_string_lossy(), 0.0));
        assert!(core.add_region(track_b, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_at = |phase: CanvasPointerPhase, beat: f64, lane: usize, shift: bool| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = shift;
            event
        };
        let audio_starts = |app: &HirariAmeApp| {
            let list = visible_arrange_tracks(app.tracks.get());
            let mut starts: Vec<f32> = list
                .iter()
                .flat_map(|track| track.clips.iter().filter(|clip| !clip.midi))
                .map(|clip| clip.start_beat)
                .collect();
            starts.sort_by(|a, b| a.partial_cmp(b).unwrap());
            starts
        };
        assert_eq!(audio_starts(&app).len(), 2);

        // Group-move both audio clips by dragging one of them.
        for lane in [lane_a, lane_b] {
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Down, 1.0, lane, true)
            ));
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Up, 1.0, lane, true)
            ));
        }
        assert_eq!(app.selected_clips.get().len(), 2);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Down, 1.0, lane_a, false)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Moved, 5.0, lane_a, false)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Up, 5.0, lane_a, false)
        ));
        app.refresh_arrange_state(&core);
        let starts = audio_starts(&app);
        assert_eq!(starts.len(), 2);
        assert!(
            starts.iter().all(|start| (*start - 4.0).abs() < 0.001),
            "both audio clips must move +4 beats: {starts:?}"
        );
        assert!(app.status.get().contains("2 CLIPS MOVED"));
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            audio_starts(&app).iter().all(|start| *start < 0.001),
            "one undo must restore both audio clips"
        );
        core.redo();
        app.refresh_arrange_state(&core);
        assert!(audio_starts(&app)
            .iter()
            .all(|start| (*start - 4.0).abs() < 0.001));

        // The retained selection batch-deletes in one undo transaction.
        app.workspace_screen.set("ARRANGE".to_owned());
        assert!(app.can_delete_arrange_clip());
        app.delete_arrange_clip();
        app.refresh_arrange_state(&core);
        assert!(
            audio_starts(&app).is_empty(),
            "batch delete must remove both clips"
        );
        assert!(app.status.get().contains("2 CLIPS DELETED"));
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(
            audio_starts(&app).len(),
            2,
            "one undo must restore the batch-deleted clips"
        );
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn previews_group_clip_move() {
        let Ok(output) = std::env::var("HIRARI_BATCH_MOVE_SHOT") else {
            return;
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track_a = core.add_instrument_track();
        let track_b = core.add_instrument_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        for track in [track_a, track_b] {
            let start = core.beats_to_samples(1.0);
            let end = core.beats_to_samples(8.0);
            core.set_midi_note(track, 60, 100, start, end - start);
        }
        app.show_genesis.set(false);
        app.arrange_zoom.set(4.0);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_at = |phase: CanvasPointerPhase, beat: f64, lane: usize, shift: bool| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = shift;
            event
        };
        for lane in [lane_a, lane_b] {
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Down, 4.5, lane, true)
            ));
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Up, 4.5, lane, true)
            ));
        }
        assert_eq!(app.selected_clips.get().len(), 2);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Down, 4.5, lane_a, false)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Moved, 6.5, lane_a, false)
        ));
        assert_ne!(app.move_delta_beats, 0.0, "preview must be mid-drag");
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn add_track_footer_adds_bus_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.add_track_kind.set(4);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        let track_count = app.tracks.get().len();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:BUS").is_some());
        let button = harness
            .find_button("Add track")
            .expect("add button must paint");
        // The click dispatches (the footer closure runs) and the harness
        // then errors rebuilding the retained layout with the new bus
        // strip inserted; assert the engine-side result instead.
        let _ = harness.click_button(button);
        assert!(harness.app().status.get().contains("BUS TRACK ADDED"));
        let tracks = harness.app().tracks.get();
        assert_eq!(tracks.len(), track_count + 1);
        assert!(
            tracks.iter().any(|track| track.kind == "Bus"),
            "bus track must be created"
        );
    }

    #[test]
    fn add_track_footer_adds_aux_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.add_track_kind.set(5);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        let track_count = app.tracks.get().len();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:AUX").is_some());
        let button = harness
            .find_button("Add track")
            .expect("add button must paint");
        let _ = harness.click_button(button);
        assert!(harness.app().status.get().contains("AUX TRACK ADDED"));
        let tracks = harness.app().tracks.get();
        assert_eq!(tracks.len(), track_count + 1);
        assert!(
            tracks.iter().any(|track| track.name.starts_with("Aux")),
            "aux creation must name the new track Aux <id>"
        );
    }

    #[test]
    fn add_track_footer_adds_midi_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.add_track_kind.set(1);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        let track_count = app.tracks.get().len();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:MIDI").is_some());
        let button = harness
            .find_button("Add track")
            .expect("add button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(harness.app().status.get().contains("MIDI TRACK ADDED"));
        let tracks = harness.app().tracks.get();
        assert_eq!(tracks.len(), track_count + 1);
        assert!(
            tracks.iter().any(|track| track.kind == "Midi"),
            "midi track must be created"
        );
    }

    #[test]
    fn add_track_footer_adds_video_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.add_track_kind.set(6);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        let track_count = app.tracks.get().len();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:VIDEO").is_some());
        let button = harness
            .find_button("Add track")
            .expect("add button must paint");
        let _ = harness.click_button(button);
        assert!(harness.app().status.get().contains("VIDEO TRACK ADDED"));
        let tracks = harness.app().tracks.get();
        assert_eq!(tracks.len(), track_count + 1);
        assert!(
            tracks.iter().any(|track| track.kind == "Video"),
            "video track must be created"
        );
    }

    #[test]
    fn previews_add_track_kinds() {
        let Ok(output) = std::env::var("HIRARI_ADD_TRACK_SHOT") else {
            return;
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.add_track_kind.set(4);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:BUS").is_some());
        assert!(harness.find_button("Add track").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn dragging_midi_between_lanes_changes_the_rendered_instrument() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let source = core.add_instrument_track();
        let audio = core.add_audio_track();
        let destination = core.add_instrument_track();
        let first = core.beats_to_samples(2.0) + 1;
        let duration = core.beats_to_samples(0.5) + 3;
        core.set_midi_note(source, 60, 105, first, duration);
        core.set_midi_note(source, 64, 99, first, duration);
        core.set_midi_note(destination, 60, 77, core.beats_to_samples(10.0), duration);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_on = |phase, track_id| {
            let lane = tracks
                .iter()
                .position(|track| track.id == track_id)
                .unwrap();
            pointer(
                phase,
                f64::from(geometry.x_for_beat(2.2)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            )
        };
        let original = core.midi_notes_json();
        assert!(core
            .move_midi_notes_to_track(source, audio, first..first + 1, 0.0)
            .is_none());
        let collision =
            core.samples_to_beats(core.beats_to_samples(10.0)) - core.samples_to_beats(first);
        assert!(core
            .move_midi_notes_to_track(source, destination, first..first + 1, collision)
            .is_none());
        assert_eq!(core.midi_notes_json(), original);
        for drop_track in [audio, destination] {
            assert!(
                app.on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Down, source))
            );
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_on(CanvasPointerPhase::Moved, drop_track)
            ));
            assert_eq!(
                app.move_destination,
                (drop_track == destination).then_some(destination)
            );
            assert_eq!(core.midi_notes_json(), original);
            assert!(app
                .on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Up, drop_track)));
            if drop_track == audio {
                assert_eq!(core.midi_notes_json(), original);
            }
        }
        let shifted = core.midi_notes_json();
        let notes: Vec<MidiNoteContract> = serde_json::from_str(&shifted).unwrap();
        assert_eq!(notes.len(), 3);
        assert!(notes.iter().all(|note| note.track_id == destination));
        assert!(notes[..2]
            .iter()
            .all(|note| note.start_sample == first && note.length_samples == duration));
        assert_eq!(app.selected_clip.get(), Some((destination, -1)));
        assert_eq!(app.piano_track.get(), destination);
        core.undo();
        assert_eq!(core.midi_notes_json(), original);
        core.redo();
        assert_eq!(core.midi_notes_json(), shifted);

        let path =
            std::env::temp_dir().join(format!("hirari-midi-transfer-{}.wav", std::process::id()));
        let path_str = path.to_str().unwrap();
        for (silent, muted) in [(true, destination), (false, source)] {
            core.set_mute(source, muted == source);
            core.set_mute(destination, muted == destination);
            assert!(core.bounce_project_range(
                path_str,
                2,
                core.beats_to_samples(1.0),
                core.beats_to_samples(4.0),
            ));
            assert!(core.validate_render_output(path_str, false));
            assert_eq!(core.validate_render_output(path_str, true), !silent);
            std::fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn audio_drag_keeps_region_identity_and_clip_edits_on_the_destination() {
        let mut app = create_app(&StateContext::default(), None, None);
        let core = app.core.clone().expect("offline engine");
        let source = core.add_audio_track();
        let destination = core.add_vocal_track();
        let invalid = core.add_instrument_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(source, media.to_str().unwrap(), 4.0));
        let read_clip = |track_id| {
            HirariAmeApp::read_arrange_tracks(&core)
                .into_iter()
                .find(|track| track.id == track_id)
                .unwrap()
                .clips
                .into_iter()
                .find(|clip| !clip.midi)
        };
        let id = read_clip(source).unwrap().id;
        assert!(core.set_region_trim(source, id as u32, 0.1, 0.85));
        assert!(core.set_region_fades(source, id as u32, 0.05, 0.1));
        assert!(core.set_region_gain(source, id as u32, 0.65));
        assert!(core.set_region_reverse(source, id as u32, true));
        let original = read_clip(source).unwrap();
        assert!(core.set_region_locked(source, id as u32, true));
        assert!(!core.move_audio_region_to_track(source, destination, id as u32, 0.0));
        assert!(core.set_region_locked(source, id as u32, false));
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_on = |phase, track_id| {
            let lane = tracks
                .iter()
                .position(|track| track.id == track_id)
                .unwrap();
            pointer(
                phase,
                f64::from(geometry.x_for_beat(original.start_beat + original.length_beats * 0.5)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height * 0.5),
            )
        };
        for target in [invalid, destination] {
            assert!(
                app.on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Down, source))
            );
            assert!(
                app.on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Moved, target))
            );
            assert_eq!(
                app.move_destination,
                (target == destination).then_some(destination)
            );
            assert_eq!(read_clip(source).as_ref(), Some(&original));
            assert!(
                app.on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Up, target))
            );
        }
        assert_eq!(read_clip(source), None);
        assert_eq!(read_clip(destination).as_ref(), Some(&original));
        assert_eq!(app.selected_clip.get(), Some((destination, id)));
        core.undo();
        assert_eq!(read_clip(source).as_ref(), Some(&original));
        assert_eq!(read_clip(destination), None);
        core.redo();
        assert_eq!(read_clip(destination).as_ref(), Some(&original));

        let path =
            std::env::temp_dir().join(format!("hirari-audio-transfer-{}.wav", std::process::id()));
        let path_str = path.to_str().unwrap();
        for audible in [false, true] {
            core.set_mute(destination, !audible);
            assert!(core.bounce_project_range(
                path_str,
                2,
                core.beats_to_samples(4.0),
                core.beats_to_samples(8.0)
            ));
            assert!(core.validate_render_output(path_str, false));
            assert_eq!(core.validate_render_output(path_str, true), audible);
            std::fs::remove_file(&path).unwrap();
        }
        let start = core.beats_to_samples(f64::from(original.start_beat));
        core.set_midi_note(destination, 60, 92, start, core.beats_to_samples(0.25));
        let mut linked: Vec<MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).unwrap();
        linked[0].region_id = id as u32;
        assert!(core.replace_midi_note_contracts(linked, false));
        let before_link_transfer = core.midi_notes_json();
        assert!(core.move_audio_region_to_track(destination, source, id as u32, 2.0));
        let after_link_transfer = core.midi_notes_json();
        let moved: Vec<MidiNoteContract> = serde_json::from_str(&after_link_transfer).unwrap();
        assert_eq!(moved[0].track_id, source);
        assert_eq!(moved[0].region_id, id as u32);
        assert!(
            (core.samples_to_beats(moved[0].start_sample) - core.samples_to_beats(start) - 2.0)
                .abs()
                < 0.001
        );
        core.undo();
        assert_eq!(core.midi_notes_json(), before_link_transfer);
        core.redo();
        assert_eq!(core.midi_notes_json(), after_link_transfer);
    }

    #[test]
    fn arrange_delete_targets_the_selected_midi_group_after_list_indices_change() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        let neighbor = core.add_instrument_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 3.0));
        let duration = core.beats_to_samples(0.5);
        for (track_id, pitch, beat) in [
            (track, 60, 4.0),
            (track, 64, 4.5),
            (track, 72, 8.0),
            (neighbor, 67, 4.0),
        ] {
            core.set_midi_note(track_id, pitch, 100, core.beats_to_samples(beat), duration);
        }
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let audio_id = tracks[lane]
            .clips
            .iter()
            .find(|clip| !clip.midi)
            .unwrap()
            .id;
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let (top, height) = geometry.clip_lane(lane, true, true);
        for phase in [CanvasPointerPhase::Down, CanvasPointerPhase::Up] {
            assert!(app.on_canvas_pointer_event(
                "arrange",
                pointer(
                    phase,
                    f64::from(geometry.x_for_beat(4.25)),
                    f64::from(top + height / 2.0),
                )
            ));
        }
        assert_eq!(app.selected_clip.get(), Some((track, -1)));
        // An earlier group changes the selected clip's transient index.
        core.set_midi_note(track, 48, 100, 0, duration);
        app.refresh_arrange_state(&core);
        assert_eq!(app.selected_clip.get(), Some((track, -2)));
        let original = core.midi_notes_json();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        harness.app_mut().arrange_locked.set(true);
        assert!(harness
            .press_key("Named(Delete)", Default::default())
            .unwrap());
        assert_eq!(core.midi_notes_json(), original);
        harness.app_mut().arrange_locked.set(false);
        assert!(harness
            .press_key("Named(Delete)", Default::default())
            .unwrap());
        assert_eq!(harness.app().selected_clip.get(), None);
        let remaining = parse_midi_notes(&core.midi_notes_json(), |sample| {
            core.samples_to_beats(sample)
        });
        assert_eq!(
            remaining
                .iter()
                .map(|note| (note.track_id, note.pitch))
                .collect::<Vec<_>>(),
            vec![(track, 48), (track, 72), (neighbor, 67)]
        );
        let after_delete = core.midi_notes_json();
        let undo = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(harness.press_key("z", undo).unwrap());
        assert_eq!(core.midi_notes_json(), original);
        assert!(harness
            .press_key(
                "z",
                KeyModifiers {
                    shift: true,
                    ..undo
                }
            )
            .unwrap());
        assert_eq!(core.midi_notes_json(), after_delete);
        let delete = harness.find_button("Delete selected clip").unwrap();
        let app = harness.app_mut();
        app.selected_clip.set(Some((track, audio_id)));
        app.on_event(&AmeEvent::ActionInvoked {
            target: delete,
            action_id: "arrange.delete_clip".to_owned(),
            value: None,
        });
        let tracks = HirariAmeApp::read_arrange_tracks(&core);
        assert!(tracks
            .iter()
            .find(|item| item.id == track)
            .unwrap()
            .clips
            .iter()
            .all(|clip| clip.midi));
        assert_eq!(core.midi_notes_json(), after_delete);
    }

    #[test]
    fn clip_level_drags_commit_once_and_cancel_without_editing_the_engine() {
        use crate::ui_shared::arrange_model::clip_body_rect;

        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 4.0));
        app.refresh_arrange_state(&core);
        let read_clip = || {
            HirariAmeApp::read_arrange_tracks(&core)
                .into_iter()
                .find(|lane| lane.id == track)
                .unwrap()
                .clips
                .remove(0)
        };
        let before = read_clip();
        app.selected_clip.set(Some((track, before.id)));
        let geometry = arrange_canvas_geometry(1100.0, 200.0, 128.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        let (top, lane_height) = geometry.clip_lane(0, false, false);
        let (left, top, width, height) = clip_body_rect(&geometry, top, lane_height, &before);

        for (fade, x, y, dx, dy) in [
            (
                true,
                f64::from(left + 2.0),
                f64::from(top + 2.0),
                f64::from(width * 0.25),
                0.0,
            ),
            (
                false,
                f64::from(left + width / 2.0),
                f64::from(top + height / 2.0),
                0.0,
                -10.0,
            ),
        ] {
            let original = read_clip();
            let depth = core.undo_depth();
            let drag = |app: &mut HirariAmeApp, finish| {
                assert!(
                    app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, y))
                );
                for fraction in [0.5, 1.0] {
                    assert!(app.on_canvas_pointer_event(
                        "arrange",
                        pointer(
                            CanvasPointerPhase::Moved,
                            x + dx * fraction,
                            y + dy * fraction
                        ),
                    ));
                }
                assert_eq!(read_clip(), original);
                assert_eq!(core.undo_depth(), depth);
                if fade {
                    assert!(app.clip_fade_preview.unwrap().2 > original.fade_in);
                } else {
                    assert!(app.clip_gain_preview.unwrap().2 > original.gain);
                }
                assert!(app.on_canvas_pointer_event("arrange", pointer(finish, x + dx, y + dy)));
                assert!(app.clip_fade_preview.is_none() && app.clip_gain_preview.is_none());
            };
            drag(&mut app, CanvasPointerPhase::Cancelled);
            assert_eq!(read_clip(), original);
            assert_eq!(core.undo_depth(), depth);
            drag(&mut app, CanvasPointerPhase::Up);
            let committed = read_clip();
            assert_ne!(committed, original);
            assert_eq!(core.undo_depth(), depth + 1);
            core.undo();
            assert_eq!(read_clip(), original);
            core.redo();
            assert_eq!(read_clip(), committed);
            app.refresh_arrange_state(&core);
        }
    }

    #[test]
    fn clicking_the_painted_track_control_mutes_that_track_at_both_widths() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let id = core.add_audio_track();
        assert_ne!(id, 0);
        for width in [560.0, 1_100.0] {
            core.set_mute(id, false);
            app.refresh_arrange_state(&core);
            app.arrange_geometry = arrange_canvas_geometry(width, 400.0, 128.0, 1, 1.0, 0.0);
            let (left, top, size) = app.arrange_geometry.track_control_rect(0);
            let y = f64::from(app.arrange_geometry.y_for_lane(0)) + top + size / 2.0;
            assert!(app.on_canvas_pointer_event(
                "arrange",
                pointer(CanvasPointerPhase::Down, left + size / 2.0, y)
            ));
            assert!(
                app.tracks
                    .get()
                    .iter()
                    .find(|track| track.id == id)
                    .unwrap()
                    .muted
            );
        }
    }

    #[test]
    fn fade_wedge_curve_matches_core_shape_table() {
        // Same expected values as the core's `fade_curve_table_and_codes`.
        for (shape, expected) in [
            (0u8, [0.25f32, 0.5, 0.75]),
            (1, [0.15625, 0.5, 0.84375]),
            (2, [0.0625, 0.25, 0.5625]),
            (3, [0.382_683_43, 0.707_106_77, 0.923_879_5]),
        ] {
            for (t, want) in [0.25f32, 0.5, 0.75].into_iter().zip(expected) {
                let got = fade_curve_shape(t, shape);
                assert!(
                    (got - want).abs() <= 1.0e-6,
                    "shape {shape} at {t}: got {got}, want {want}"
                );
            }
            assert_eq!(fade_curve_shape(0.0, shape), 0.0);
            assert_eq!(fade_curve_shape(1.0, shape), 1.0);
        }
        // Unknown codes render Linear, and out-of-range t clamps.
        assert_eq!(fade_curve_shape(0.25, 4), 0.25);
        assert_eq!(fade_curve_shape(-1.0, 3), 0.0);
        assert_eq!(fade_curve_shape(2.0, 3), 1.0);
        // Fade-out mirrors the curve: gain at zone progress t is shape(1-t).
        assert!((fade_curve_shape(1.0 - 0.25, 3) - 0.923_879_5).abs() <= 1.0e-6);
        assert!((fade_curve_shape(1.0 - 0.75, 2) - 0.0625).abs() <= 1.0e-6);
    }

    // --- Comp-lane drag-to-swipe (canvas path) ---------------------------
    //
    // The card's SWIPE buttons shipped the core range API; these tests
    // drive the same commit through the arrange canvas gesture
    // (press a take row, drag, release) on a two-take fixture.

    fn comp_lane_write_wav(path: &std::path::Path, frames: u32, sample: i16) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn comp_lane_fixture_dir(label: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "hirari-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        directory
    }

    fn comp_lane_region_ids(core: &HirariCore, track_id: u32) -> Vec<u32> {
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))
            .and_then(|track| track["regions"].as_array())
            .map(|regions| {
                regions
                    .iter()
                    .filter_map(|region| region["id"].as_u64().map(|id| id as u32))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn comp_lane_audio_sample(core: &HirariCore, track_id: u32, region_id: u32, frame: u64) -> f32 {
        let response = core.ara2_read_region_audio_json(track_id, region_id, frame, 1, 1);
        let value: serde_json::Value = serde_json::from_str(&response).expect("ara2 read response");
        value["samples"][0].as_f64().unwrap_or(f64::NAN) as f32
    }

    /// Seeds two 96000-sample takes (constant +0.25 / -0.25) over one
    /// track with the comp entirely on take 1, so a canvas swipe's range
    /// is observable in segments and flattened audio. Returns the track.
    fn comp_lane_seed(core: &HirariCore, directory: &std::path::Path) -> u32 {
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut region_ids = Vec::new();
        for (index, sample) in [(1u32, 8192i16), (2u32, -8192i16)] {
            let wav = directory.join(format!("comp-lane-take-{index}.wav"));
            comp_lane_write_wav(&wav, 96_000, sample);
            assert!(core.add_region(track, wav.to_str().expect("wav path"), 0.0));
            let known: std::collections::HashSet<u64> =
                region_ids.iter().map(|id| u64::from(*id)).collect();
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            let region_id = layout
                .as_array()
                .expect("layout is an array")
                .iter()
                .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
                .and_then(|entry| entry["regions"].as_array())
                .expect("track regions")
                .iter()
                .filter_map(|region| region["id"].as_u64())
                .find(|id| !known.contains(id))
                .expect("imported region must appear in layout");
            region_ids.push(region_id as u32);
        }
        assert!(core.register_comp_take_with_regions(
            1,
            "Lane Take 1",
            0,
            96_000,
            vec![hirari_core_bridge::comping::TakeRegion {
                track_id: track,
                region_id: region_ids[0],
            }],
        ));
        assert!(core.register_comp_take_with_regions(
            2,
            "Lane Take 2",
            0,
            96_000,
            vec![hirari_core_bridge::comping::TakeRegion {
                track_id: track,
                region_id: region_ids[1],
            }],
        ));
        assert!(core.set_comp_segments(&[(1, 0, 48_000, 0), (1, 48_000, 48_000, 0)]));
        // Separate the swipe's comping-history entry from the seeding
        // entries (same grouping caveat as the card test).
        assert!(core.set_track_name(track, "Comp Lane Fixture"));
        track
    }

    fn comp_lane_segments(core: &HirariCore) -> Vec<crate::ui_shared::arrange_model::CompSegment> {
        crate::ui_shared::arrange_model::parse_comping_segments(&core.comping_snapshot_json())
    }

    /// Canvas point for a beat on take row 2 of the fixture clip.
    fn comp_lane_point(app: &HirariAmeApp, track_id: u32, beat: f64) -> (f64, f64) {
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks
            .iter()
            .position(|track| track.id == track_id)
            .unwrap();
        let clip = tracks[lane]
            .clips
            .iter()
            .find(|clip| !clip.comp_takes.is_empty())
            .expect("fixture clip must carry comp takes after refresh");
        assert_eq!(clip.comp_takes.len(), 2);
        let geometry = arrange_canvas_geometry(
            1100.0,
            900.0,
            app.timeline_end_beats.get(),
            tracks.len(),
            1.0,
            0.0,
        );
        let (lane_top, lane_height) =
            geometry.clip_lane(lane, tracks[lane].has_mixed_clips(), clip.midi);
        let rows = geometry.comp_take_rows(lane_top, lane_height, clip.comp_takes.len());
        assert!(
            rows[1].1 >= 8.0,
            "fixture rows must be hit-testable: {rows:?}"
        );
        (
            f64::from(geometry.x_for_beat(beat as f32)),
            f64::from(rows[1].0 + rows[1].1 / 2.0),
        )
    }

    fn comp_lane_app() -> (
        HirariAmeApp,
        std::rc::Rc<HirariCore>,
        std::path::PathBuf,
        u32,
    ) {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let directory = comp_lane_fixture_dir("comp-lane");
        let track = comp_lane_seed(&core, &directory);
        app.refresh_arrange_state(&core);
        app.arrange_geometry = arrange_canvas_geometry(
            1100.0,
            900.0,
            app.timeline_end_beats.get(),
            visible_arrange_tracks(app.tracks.get()).len(),
            1.0,
            0.0,
        );
        (app, core, directory, track)
    }

    #[test]
    fn comp_lane_drag_swipe_commits_one_range_through_the_canvas() {
        let (mut app, core, directory, track) = comp_lane_app();
        let seed_region_ids = comp_lane_region_ids(&core, track);

        // Press take 2's row at beat 1 (sample 24000), drag to beat 3
        // (sample 72000), release: one swipe of 24000..72000 to take 2.
        let (x1, y) = comp_lane_point(&app, track, 1.0);
        let (x2, _) = comp_lane_point(&app, track, 3.0);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        let drag = app
            .comp_lane_drag()
            .expect("comp row press must arm the swipe drag");
        assert_eq!(drag.take_id, 2);
        assert_eq!(drag.take_index, 1);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        let drag = app.comp_lane_drag().expect("drag must stay live on move");
        assert!(
            (drag.current_beat - 3.0).abs() < 0.01,
            "drag beat: {}",
            drag.current_beat
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x2, y)));
        assert!(app.comp_lane_drag().is_none());
        assert_eq!(
            app.status.get().as_str(),
            "COMP SWIPE: TAKE #2 24000..72000"
        );
        use crate::ui_shared::arrange_model::CompSegment;
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 24_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 2,
                    start: 24_000,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 72_000,
                    len: 24_000,
                    crossfade_samples: 0
                },
            ],
            "only the swiped range retakes; the rest stays on take 1"
        );

        // Flattened audio follows the swipe: take 1 outside, take 2 inside.
        assert_eq!(core.flatten_comp_to_region(0, None), Some(96_000));
        let flattened_id = comp_lane_region_ids(&core, track)
            .into_iter()
            .find(|id| !seed_region_ids.contains(id))
            .expect("flattened region must be present");
        for (frame, expected) in [(0u64, 0.25f32), (30_000, -0.25), (90_000, 0.25)] {
            let sample = comp_lane_audio_sample(&core, track, flattened_id, frame);
            assert!(
                (sample - expected).abs() < 0.01,
                "frame {frame} must render {expected}, got {sample}"
            );
        }

        // One undo removes the flatten, the next restores pre-swipe segments.
        core.undo();
        assert_eq!(comp_lane_region_ids(&core, track).len(), 2);
        core.undo();
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 48_000,
                    len: 48_000,
                    crossfade_samples: 0
                },
            ]
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn midi_comp_lane_swipe_segments_and_filters_playback_through_canvas() {
        // Batch 422 step 3: lane takes attach to the synthesized MIDI
        // span clip, the canvas swipe gesture segments them exactly
        // like audio lanes, and the publish-layer filter (batch 421)
        // then schedules only the selected pass.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let note = |pitch: u8, velocity: u8, start_sample: u64, take_id: u32| {
            hirari_core_bridge::project_contracts::MidiNoteContract {
                track_id: track,
                region_id: 0,
                pitch,
                midi_channel: 0,
                articulation: 0,
                velocity,
                start_sample,
                length_samples: 24_000,
                lyric: String::new(),
                phoneme: String::new(),
                pitch_curve_cents: Vec::new(),
                vibrato_depth_cents: 0,
                vibrato_rate_millihz: 5_000,
                portamento_samples: 0,
                probability: 100,
                repeat_count: 1,
                take_id,
                voice: 0,
                grace: false,
                stem_up: None,
                fermata: false,
                volta: 0,
                slur_start: false,
                slur_end: false,
                hairpin: 0,
                breath: false,
                ottava: 0,
                ornament: 0,
                arpeggio: false,
                tremolo: 0,
                gliss_start: false,
                gliss_end: false,
                cue: false,
                harmonic: false,
                fingering: 0,
                let_ring: false,
                slash_head: false,
                string_number: 0,
                parenthesized: false,
                note_expression: Vec::new(),
            }
        };
        assert!(core.replace_midi_note_contracts(
            vec![
                note(60, 90, 0, 1),
                note(61, 91, 36_000, 1),
                note(62, 70, 24_000, 2),
                note(60, 100, 48_000, 2),
            ],
            false,
        ));
        let snapshot = serde_json::json!({
            "takes": [
                {"id": 1, "name": "MIDI Pass 1", "start_sample": 24000,
                 "end_sample": 48000, "lane": true,
                 "regions": [{"track_id": track, "region_id": 0}]},
                {"id": 2, "name": "MIDI Pass 2", "start_sample": 24000,
                 "end_sample": 72000, "lane": true,
                 "regions": [{"track_id": track, "region_id": 0}]}
            ],
            "current_comp": []
        })
        .to_string();
        assert!(core.restore_comping_snapshot_json(&snapshot));
        app.refresh_arrange_state(&core);
        app.arrange_geometry = arrange_canvas_geometry(
            1100.0,
            900.0,
            app.timeline_end_beats.get(),
            visible_arrange_tracks(app.tracks.get()).len(),
            1.0,
            0.0,
        );
        assert_eq!(
            core.midi_notes_snapshot().len() / 9,
            4,
            "no lane segments yet: every pass schedules"
        );

        // Press take 2's row at beat 1.25 (sample 30000), drag to
        // beat 2.25 (sample 54000), release: one swipe segment
        // 30000..54000 covering the pass-0 note at 36000.
        let (x1, y) = comp_lane_point(&app, track, 1.25);
        let (x2, _) = comp_lane_point(&app, track, 2.25);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(
            app.comp_lane_drag().is_some(),
            "MIDI span clip rows must arm the swipe drag"
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x2, y)));
        assert_eq!(
            app.status.get().as_str(),
            "COMP SWIPE: TAKE #2 30000..54000"
        );
        assert_eq!(
            comp_lane_segments(&core),
            vec![crate::ui_shared::arrange_model::CompSegment {
                take_id: 2,
                start: 30_000,
                len: 24_000,
                crossfade_samples: 0,
            }],
            "canvas swipe must segment the lane take in the core registry"
        );
        // The swipe republished notes: the pass-0 note inside the
        // segment (36_000) is now muted; the pass-0 note before it
        // and both pass-1 notes still schedule.
        assert_eq!(
            core.midi_notes_snapshot().len() / 9,
            3,
            "only the covered pass-0 note is filtered after the swipe"
        );
    }

    #[test]
    fn comp_lane_click_assigns_from_press_to_next_boundary() {
        let (mut app, core, directory, track) = comp_lane_app();

        // Press-release (no drag) on take 2's row at beat 2.5 (sample
        // 60000): assigns 60000..96000, from the press to the next
        // segment boundary. (Beat 3.5 would sit inside the right trim
        // edge zone, which deliberately outranks the lane gesture.)
        let (x, y) = comp_lane_point(&app, track, 2.5);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, y)));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x, y)));
        assert_eq!(
            app.status.get().as_str(),
            "COMP SWIPE: TAKE #2 60000..96000"
        );
        use crate::ui_shared::arrange_model::CompSegment;
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 48_000,
                    len: 12_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 2,
                    start: 60_000,
                    len: 36_000,
                    crossfade_samples: 0
                },
            ]
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn comp_lane_gesture_while_locked_never_commits() {
        let (mut app, core, directory, track) = comp_lane_app();
        app.arrange_locked.set(true);

        let (x1, y) = comp_lane_point(&app, track, 1.0);
        let (x2, _) = comp_lane_point(&app, track, 3.0);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert_eq!(app.status.get().as_str(), "COMP SWIPE: ARRANGE LOCKED");
        assert!(
            app.comp_lane_drag().is_none(),
            "locked press must not arm a drag"
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x2, y)));
        use crate::ui_shared::arrange_model::CompSegment;
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 48_000,
                    len: 48_000,
                    crossfade_samples: 0
                },
            ],
            "locked lane gesture must not rewrite any segment"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn comp_lane_cancelled_drag_commits_nothing() {
        let (mut app, core, directory, track) = comp_lane_app();

        let (x1, y) = comp_lane_point(&app, track, 1.0);
        let (x2, _) = comp_lane_point(&app, track, 3.0);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app.comp_lane_drag().is_some());
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Cancelled, x2, y))
        );
        assert!(app.comp_lane_drag().is_none());
        use crate::ui_shared::arrange_model::CompSegment;
        assert_eq!(
            comp_lane_segments(&core),
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 48_000,
                    crossfade_samples: 0
                },
                CompSegment {
                    take_id: 1,
                    start: 48_000,
                    len: 48_000,
                    crossfade_samples: 0
                },
            ],
            "a cancelled swipe must not rewrite any segment"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
