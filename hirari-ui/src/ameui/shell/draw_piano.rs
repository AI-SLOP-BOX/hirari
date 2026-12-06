//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

/// Velocity controller lane height, reserved at the bottom of the roll
/// so note rows never extend into it. Piano-editor-local geometry: the
/// engine-facing shared modules stay free of editor-specific layout.
pub(in crate::ameui) const PIANO_VELOCITY_LANE: f32 = 40.0;

pub(in crate::ameui) fn velocity_bar_x(geometry: &PianoRollGeometry, note: &PianoNote) -> f32 {
    geometry.x_for_beat(note.start_beat)
}

/// Velocity a lane y maps to (0 at the lane bottom, 127 at the top).
pub(in crate::ameui) fn velocity_at_lane_y(canvas_height: f32, y: f32) -> u8 {
    const PAD: f32 = 4.0;
    let top = canvas_height - PIANO_VELOCITY_LANE + PAD;
    let travel = (PIANO_VELOCITY_LANE - 2.0 * PAD).max(1.0);
    let value = ((top - y) / travel * 127.0).round();
    value.clamp(0.0, 127.0) as u8
}

/// Lane y for a velocity value (the bar top the paint draws).
pub(in crate::ameui) fn lane_y_for_velocity(canvas_height: f32, velocity: u8) -> f32 {
    const PAD: f32 = 4.0;
    let top = canvas_height - PIANO_VELOCITY_LANE + PAD;
    let travel = (PIANO_VELOCITY_LANE - 2.0 * PAD).max(1.0);
    top + (1.0 - f32::from(velocity) / 127.0) * travel
}

/// The note whose velocity bar a point lands on (nearest start within the
/// grab radius, like a narrow controller lane column).
pub(in crate::ameui) fn velocity_note_at(
    geometry: &PianoRollGeometry,
    notes: &[PianoNote],
    x: f32,
) -> Option<usize> {
    const GRAB: f32 = 5.0;
    let mut best: Option<(usize, f32)> = None;
    for (index, note) in notes.iter().enumerate() {
        let distance = (velocity_bar_x(geometry, note) - x).abs();
        if distance > GRAB {
            continue;
        }
        let better = match best {
            Some((_, best_distance)) => distance < best_distance,
            None => true,
        };
        if better {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

impl HirariAmeApp {
    pub(in crate::ameui) fn draw_piano(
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
        let track_id = self.piano_track.get();
        let notes = self.piano_notes.get();
        let drum = self.drum_mode.get();
        let visible: Vec<PianoNote> = notes
            .iter()
            .filter(|note| note.track_id == track_id && !(drum && !(35..=81).contains(&note.pitch)))
            .cloned()
            .collect();
        let timeline_end = self.timeline_end_beats.get();
        let lane = PIANO_VELOCITY_LANE;
        self.piano_canvas_height = bounds.height;
        // The velocity lane owns the bottom strip; note rows fit above it so
        // the grid and the hit test share one geometry.
        let lane_height = (lane as f64).min(f64::from(bounds.height) * 0.4);
        let geometry = piano_roll_geometry(
            bounds.width,
            bounds.height - lane_height as f32,
            timeline_end,
            &visible,
        );
        self.piano_geometry = geometry;
        let grid = Stroke::new(1.0);
        let x_for_beat = |beat: f32| x0 + f64::from(geometry.x_for_beat(beat));

        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().background, 255),
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );
        let step = arrange_canvas_geometry(bounds.width, bounds.height, timeline_end, 1, 1.0, 0.0)
            .beat_step;
        let steps = (f64::from(timeline_end) / f64::from(step)).ceil() as u32;
        for index in 0..=steps {
            let x = x_for_beat(index as f32 * step);
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                themed(context.theme().surface_border, 45),
                None,
                &Line::new((x, y0), (x, y0 + height)),
            );
        }
        for pitch in geometry.bottom_pitch..=geometry.top_pitch {
            let y = y0 + f64::from(geometry.y_for_pitch(pitch));
            let stronger = pitch % 12 == 0;
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                themed(
                    context.theme().surface_border,
                    if stronger { 90 } else { 35 },
                ),
                None,
                &Line::new((x0, y), (x0 + width, y)),
            );
            if drum {
                context.draw_text(
                    scene,
                    &bounds,
                    hirari_core_bridge::piano_roll_editor::drum_lane_label(pitch),
                    x0 + 2.0,
                    y + 1.0,
                    9.0,
                    context.theme().secondary_text,
                    None,
                );
            } else if stronger {
                let label = midi_pitch_label(pitch);
                context.draw_text(
                    scene,
                    &bounds,
                    &label,
                    x0 + 2.0,
                    y + 1.0,
                    9.0,
                    context.theme().secondary_text,
                    None,
                );
            }
        }
        // Notes are drawn from the full list so the edit preview can
        // find its note by global index; the preview (move/resize/add)
        // replaces the committed geometry until release.
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        // Scale-aware ghosting: the project key ("Am" in the transport)
        // dims outside-scale notes, so wrong notes read at a glance.
        let scale_mode = self.core.as_ref().map(|core| {
            let mut probe = |pitch: u8| core.is_note_in_tonal_scale(i32::from(pitch));
            probe
        });
        let mut draw_note = |pitch: u8, start_beat: f32, length_beats: f32, velocity: u8| {
            let x = x_for_beat(start_beat);
            let note_width = (f64::from(length_beats) * f64::from(geometry.px_per_beat)).max(2.0);
            let y = y0 + f64::from(geometry.y_for_pitch(pitch));
            let row_height = f64::from(geometry.px_per_pitch);
            let mut alpha = 90.0 + f64::from(velocity) * 80.0 / 127.0;
            // The engine's own pitch-class matcher owns the theory; the
            // display never re-implements scales.
            let ghost = scale_mode.as_ref().is_some_and(|in_scale| !in_scale(pitch));
            if ghost {
                alpha *= 0.35;
            }
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().accent, alpha as u8),
                None,
                &RoundedRect::new(x, y + 1.0, x + note_width, y + row_height - 1.0, 2.0),
            );
            if ghost {
                // A dotted edge marks WHY the note is ghosted: not in scale.
                scene.stroke(
                    &Stroke::new(0.8).with_dashes(0.0, [2.0, 2.0]),
                    Affine::IDENTITY,
                    themed(context.theme().secondary_text, 120),
                    None,
                    &RoundedRect::new(x, y + 1.0, x + note_width, y + row_height - 1.0, 2.0),
                );
            }
        };
        for (global_index, note) in notes.iter().enumerate() {
            if note.track_id != track_id || (drum && !(35..=81).contains(&note.pitch)) {
                continue;
            }
            let mut pitch = note.pitch;
            let mut start_beat = note.start_beat;
            let mut length_beats = note.length_beats;
            if let Some(edit) = &self.piano_edit {
                if edit.note_index == Some(global_index) {
                    match edit.kind {
                        PianoEditKind::Move => {
                            start_beat = (edit.orig_start + edit.delta_beats).max(0.0);
                            pitch = (i32::from(edit.orig_pitch) + edit.delta_pitches).clamp(0, 127)
                                as u8;
                        }
                        PianoEditKind::Resize => {
                            length_beats = (edit.orig_length + edit.delta_beats).max(step);
                        }
                        PianoEditKind::Add => {}
                    }
                    if edit.copy && matches!(edit.kind, PianoEditKind::Move) {
                        draw_note(
                            edit.orig_pitch,
                            edit.orig_start,
                            length_beats,
                            note.velocity,
                        );
                    }
                } else if let Some((_, other_pitch, other_start)) = edit
                    .others
                    .iter()
                    .find(|(index, _, _)| *index == global_index)
                    .copied()
                {
                    // Group drag: the rest of the selection previews from
                    // its own originals, ghosting the source on copy-drag.
                    if matches!(edit.kind, PianoEditKind::Move) {
                        if edit.copy {
                            draw_note(other_pitch, other_start, length_beats, note.velocity);
                        }
                        start_beat = (other_start + edit.delta_beats).max(0.0);
                        pitch = (i32::from(other_pitch) + edit.delta_pitches).clamp(0, 127) as u8;
                    }
                }
            }
            draw_note(pitch, start_beat, length_beats, note.velocity);
        }
        if let Some(edit) = &self.piano_edit {
            if matches!(edit.kind, PianoEditKind::Add) {
                let start = (edit.orig_start / step).round() * step;
                draw_note(
                    edit.orig_pitch,
                    start.max(0.0),
                    edit.delta_beats.max(step),
                    100,
                );
            }
        }
        // Multi-selection outlines: every selected note (primary plus
        // Shift extras) gets a bright frame so the group reads at a glance.
        let multi_notes = self.selected_notes.get();
        let primary_note = self.selected_note.get();
        for (global_index, note) in notes.iter().enumerate() {
            if note.track_id != track_id || (drum && !(35..=81).contains(&note.pitch)) {
                continue;
            }
            if primary_note != Some(global_index) && !multi_notes.contains(&global_index) {
                continue;
            }
            let x = x_for_beat(note.start_beat);
            let note_width =
                (f64::from(note.length_beats) * f64::from(geometry.px_per_beat)).max(2.0);
            let y = y0 + f64::from(geometry.y_for_pitch(note.pitch));
            let row_height = f64::from(geometry.px_per_pitch);
            scene.stroke(
                &Stroke::new(1.5),
                Affine::IDENTITY,
                themed(context.theme().text, 255),
                None,
                &RoundedRect::new(x - 1.0, y, x + note_width + 1.0, y + row_height, 2.0),
            );
        }
        // Velocity controller lane: one bar per note start, height maps
        // velocity. Dragging in the lane writes the notes live (the classic
        // key-editor controller lane) and one replace-commits on release.
        let lane_top = y0 + f64::from(bounds.height) - lane_height;
        // Lane surface + divider.
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().surface, 190),
            None,
            &Rect::new(x0, lane_top, x0 + width, y0 + height),
        );
        scene.stroke(
            &Stroke::new(1.0),
            Affine::IDENTITY,
            themed(context.theme().surface_border, 90),
            None,
            &Line::new((x0, lane_top), (x0 + width, lane_top)),
        );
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
            let is_selected = selected == Some(global_index) || multi_notes.contains(&global_index);
            let bar_alpha = if is_selected { 235_u8 } else { 150_u8 };
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().accent, bar_alpha),
                None,
                &RoundedRect::new(x - 1.5, top_y, x + 1.5, y0 + height - 2.0, 1.0),
            );
            // A cap dot marks the exact velocity value like a fader tip.
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().accent, 255),
                None,
                &Circle::new((x, top_y), if is_selected { 2.4 } else { 1.8 }),
            );
        }
        context.draw_text_in_rect(
            scene,
            &bounds,
            if self.piano_velocity_drag.is_some() {
                "VEL · DRAG"
            } else {
                "VELOCITY"
            },
            x0 + 4.0,
            y0 + height - 12.0,
            64.0,
            11.0,
            8.5,
            context.theme().secondary_text,
            None,
            CanvasTextVAlign::Top,
        );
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
            context.draw_text(
                scene,
                &bounds,
                "WRITE THE FIRST NOTES",
                center_x - 81.0,
                center_y + 1.0,
                12.0,
                context.theme().text,
                None,
            );
            context.draw_text(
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
        if (0.0..=f64::from(timeline_end)).contains(&playhead) {
            let x = x_for_beat(playhead as f32);
            scene.stroke(
                &Stroke::new(2.0),
                Affine::IDENTITY,
                Color::from_rgb8(48, 209, 88),
                None,
                &Line::new((x, y0), (x, y0 + height)),
            );
        }
    }
}
