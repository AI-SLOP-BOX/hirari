//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

/// Velocity controller lane height, reserved at the bottom of the roll
/// so note rows never extend into it. Piano-editor-local geometry: the
/// engine-facing shared modules stay free of editor-specific layout.
pub(in crate::ameui) const PIANO_VELOCITY_LANE: f32 = 40.0;

/// Ghost notes: other tracks' notes drawn faintly behind the edited
/// track (Cubase parity, round-13 F6). Thread-local like the lane-drag
/// and export-run precedents — the app is single-UI-threaded and no new
/// app-struct cell exists for editor-local display toggles. Default ON.
thread_local! {
    static GHOST_NOTES_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

pub(in crate::ameui) fn ghost_notes_enabled() -> bool {
    GHOST_NOTES_ENABLED.with(|cell| cell.get())
}

pub(in crate::ameui) fn toggle_ghost_notes() -> bool {
    GHOST_NOTES_ENABLED.with(|cell| {
        let next = !cell.get();
        cell.set(next);
        next
    })
}

/// Whether `note` draws as a ghost: another track's note, inside the
/// active track's fitted pitch window (the roll geometry fits the
/// edited track only, so out-of-window ghosts would paint off-grid),
/// and inside the drum lane filter when drum mode is on.
pub(in crate::ameui) fn ghost_note_visible(
    note: &PianoNote,
    active_track: u32,
    drum: bool,
    bottom_pitch: u8,
    top_pitch: u8,
) -> bool {
    note.track_id != active_track
        && !(drum && !(35..=81).contains(&note.pitch))
        && note.pitch >= bottom_pitch
        && note.pitch <= top_pitch
}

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

/// Font size for the pitch-row and bar-number overlay labels.
pub(in crate::ameui) const PIANO_LABEL_FONT_SIZE: f32 = 9.0;
/// Height of the dark backing pill behind an overlay label. The width is
/// measured from the actual text (`measure_text`) plus padding; the height
/// is capped at the spacing to the next label so a pill never reaches the
/// following labelled row.
pub(in crate::ameui) const PIANO_LABEL_BACKING_HEIGHT: f64 = 12.0;
/// Minimum horizontal spacing between drawn bar numbers. Below this the
/// numbers (plus their backing pills) would merge into each other, so the
/// helper keeps every Nth bar instead; the bar gridlines still draw for
/// every bar.
pub(in crate::ameui) const PIANO_BAR_LABEL_MIN_SPACING_PX: f32 = 16.0;

/// Bar numbers to draw inside the roll for a window of `timeline_end_beats`,
/// thinned so successive numbers stay at least
/// [`PIANO_BAR_LABEL_MIN_SPACING_PX`] apart at `px_per_beat`. Bars come from
/// `arrangement_measure_starts`, so meter changes already honour the active
/// numerator/denominator (via `time_signature_at` semantics upstream) and
/// numbering continues across them. Degenerate scales keep only the first
/// bar instead of painting an unreadable row of numbers.
pub(in crate::ameui) fn piano_bar_labels(
    bars: &[MeasureStart],
    timeline_end_beats: f32,
    px_per_beat: f32,
) -> Vec<(f32, i32)> {
    let end = if timeline_end_beats.is_finite() {
        timeline_end_beats.max(0.0)
    } else {
        0.0
    };
    let mut labels = Vec::new();
    let mut last_beat: Option<f32> = None;
    for bar in bars {
        if !bar.beat.is_finite() || bar.beat < 0.0 || bar.beat >= end || bar.number <= 0 {
            continue;
        }
        if let Some(previous) = last_beat {
            if bar.beat <= previous {
                continue;
            }
            let spacing_px = (bar.beat - previous) * px_per_beat.max(0.0);
            if spacing_px < PIANO_BAR_LABEL_MIN_SPACING_PX {
                continue;
            }
        }
        labels.push((bar.beat, bar.number));
        last_beat = Some(bar.beat);
    }
    labels
}

/// Pitch distance between successive row labels. MIDI labels only the C
/// rows (12 semitones apart) in every mode. Drum mode labels every row
/// while rows are at least 12px tall, and only every 4th row below that:
/// at ~7.5px rows a 9px label per row overlaps its neighbours into mush,
/// while every 4th row spaces the labels ~30px apart.
pub(in crate::ameui) fn piano_pitch_label_spacing_pitches(
    geometry: &PianoRollGeometry,
    drum: bool,
) -> u32 {
    if drum && geometry.px_per_pitch < 12.0 {
        4
    } else if drum {
        1
    } else {
        12
    }
}

/// `(pitch, label)` for every labelled row in the visible pitch window.
/// MIDI mode labels every C (`pitch % 12 == 0`, octave included) in the
/// window; drum mode follows
/// [`piano_pitch_label_spacing_pitches`], anchoring the every-4th-row
/// thinning at the bottom row of the window so labels stay evenly spaced
/// for the whole window.
pub(in crate::ameui) fn piano_pitch_labels(
    geometry: &PianoRollGeometry,
    drum: bool,
) -> Vec<(u8, String)> {
    let spacing = piano_pitch_label_spacing_pitches(geometry, drum);
    let mut labels = Vec::new();
    for pitch in geometry.bottom_pitch..=geometry.top_pitch {
        if drum {
            let row_index = u32::from(pitch - geometry.bottom_pitch);
            if row_index % spacing == 0 {
                labels.push((
                    pitch,
                    hirari_core_bridge::piano_roll_editor::drum_lane_label(pitch).to_owned(),
                ));
            }
        } else if pitch % 12 == 0 {
            labels.push((pitch, midi_pitch_label(pitch)));
        }
    }
    labels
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
        // Geometry fit: the edited track only, unless ghost notes are on —
        // then every track's notes join the fit so ghosts never clip
        // outside the window (the roll reframes on toggle, Cubase-style;
        // toggling ghosts off restores the tight active-track fit).
        let visible: Vec<PianoNote> = notes
            .iter()
            .filter(|note| {
                (ghost_notes_enabled() || note.track_id == track_id)
                    && !(drum && !(35..=81).contains(&note.pitch))
            })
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
        // Bar starts for the in-roll bar ruler below. The refresh cadence
        // already publishes meter-aware measure starts (numerator/
        // denominator honoured, numbering continuous); recompute from the
        // engine's raw signature events only on the first frames before
        // that state lands, falling back to the arrangement default 4/4.
        let bar_starts: Vec<MeasureStart> = {
            let stored = self.measure_starts.get();
            if stored.is_empty() {
                let events = self
                    .core
                    .as_ref()
                    .map(|core| core.get_time_signature_events())
                    .unwrap_or_default();
                arrangement_measure_starts(&events, timeline_end)
            } else {
                stored
            }
        };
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
        // Bar lines sit above the faint per-beat grid (alpha 45) so the
        // measure structure reads without zooming; the numbers themselves
        // are overlay text drawn after the notes at the end of the roll fit.
        for bar in &bar_starts {
            if !bar.beat.is_finite() || bar.beat < 0.0 || bar.beat > timeline_end {
                continue;
            }
            let x = x_for_beat(bar.beat);
            if x < x0 || x > x0 + width {
                continue;
            }
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                themed(context.theme().surface_border, 150),
                None,
                &Line::new((x, y0), (x, y0 + height)),
            );
        }
        // Horizontal pitch gridlines only here: the C lines read stronger
        // than the rest. The row labels themselves are drawn after the
        // notes (see the overlay pass below) so a note starting at beat 0
        // can no longer paint over them.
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
        }
        // Ghost notes first (under everything): other tracks faint at a
        // plain low alpha — no dotted edge (that marks out-of-scale here)
        // and no edit previews. Pitch window follows the active track's
        // fitted geometry, so ghosts never paint off-grid.
        if ghost_notes_enabled() {
            for note in &notes {
                if !ghost_note_visible(
                    note,
                    track_id,
                    drum,
                    geometry.bottom_pitch,
                    geometry.top_pitch,
                ) {
                    continue;
                }
                let x = x_for_beat(note.start_beat);
                let note_width =
                    (f64::from(note.length_beats) * f64::from(geometry.px_per_beat)).max(2.0);
                let y = y0 + f64::from(geometry.y_for_pitch(note.pitch));
                let row_height = f64::from(geometry.px_per_pitch);
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().secondary_text, 64),
                    None,
                    &RoundedRect::new(x, y + 1.0, x + note_width, y + row_height - 1.0, 2.0),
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
        // Overlay labels, drawn after the notes and grid so they stay
        // legible over a beat-0 note: pitch row names at the left edge and
        // bar numbers along the top, each on a subtle dark surface pill
        // sized from the measured text. The pill height is capped at the
        // spacing to the next pitch label so short drum rows never let one
        // label's backing swallow the next labelled row.
        let label_spacing_px = f64::from(piano_pitch_label_spacing_pitches(&geometry, drum))
            * f64::from(geometry.px_per_pitch);
        let label_backing_height = PIANO_LABEL_BACKING_HEIGHT.min(label_spacing_px).max(1.0);
        let mut pitch_label_rects: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (pitch, label) in piano_pitch_labels(&geometry, drum) {
            let y = y0 + f64::from(geometry.y_for_pitch(pitch));
            let (text_width, _) =
                context.measure_text(&label, PIANO_LABEL_FONT_SIZE, &bounds, None);
            let backing_x = x0 + 1.0;
            let backing_right = (backing_x + f64::from(text_width) + 6.0).min(x0 + width);
            if backing_right <= backing_x {
                continue;
            }
            let backing_bottom = y + label_backing_height;
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().surface, 230),
                None,
                &RoundedRect::new(backing_x, y, backing_right, backing_bottom, 3.0),
            );
            pitch_label_rects.push((backing_x, y, backing_right, backing_bottom));
            context.draw_text(
                scene,
                &bounds,
                &label,
                x0 + 2.0,
                y + 1.0,
                PIANO_LABEL_FONT_SIZE,
                context.theme().text,
                None,
            );
        }
        // Bar numbers along the top of the roll. A number that would land
        // on a pitch-label pill at the top-left corner (the top row is a
        // labelled C, or a drum lane name) is skipped rather than covering
        // either label; the bar gridline still marks the boundary.
        let mut last_bar_right: Option<f64> = None;
        for (beat, number) in piano_bar_labels(&bar_starts, timeline_end, geometry.px_per_beat) {
            let text = number.to_string();
            let x = x_for_beat(beat) + 2.0;
            let (text_width, _) = context.measure_text(&text, PIANO_LABEL_FONT_SIZE, &bounds, None);
            let backing_x = x - 1.0;
            let backing_y = y0 + 1.0;
            let backing_right = (backing_x + f64::from(text_width) + 6.0).min(x0 + width);
            let backing_bottom = backing_y + PIANO_LABEL_BACKING_HEIGHT;
            if backing_right <= backing_x {
                continue;
            }
            let overlaps_pitch = pitch_label_rects.iter().any(|&(x1, y1, x2, y2)| {
                backing_x < x2 && backing_right > x1 && backing_y < y2 && backing_bottom > y1
            });
            if overlaps_pitch || last_bar_right.is_some_and(|right| backing_x < right) {
                continue;
            }
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().surface, 210),
                None,
                &RoundedRect::new(backing_x, backing_y, backing_right, backing_bottom, 3.0),
            );
            last_bar_right = Some(backing_right);
            context.draw_text(
                scene,
                &bounds,
                &text,
                x,
                y0 + 2.0,
                PIANO_LABEL_FONT_SIZE,
                context.theme().secondary_text,
                None,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn piano_note(track_id: u32, pitch: u8) -> PianoNote {
        PianoNote {
            track_id,
            region_id: 1,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 90,
            start_beat: 0.0,
            length_beats: 1.0,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 0,
            portamento_samples: 0,
            probability: 0,
            repeat_count: 0,
        }
    }

    #[test]
    fn ghost_visibility_follows_track_window_and_drum_filter() {
        // Other track inside the fitted window: ghost.
        assert!(ghost_note_visible(&piano_note(2, 60), 4, false, 48, 72));
        // Active track's own notes are never ghosts.
        assert!(!ghost_note_visible(&piano_note(4, 60), 4, false, 48, 72));
        // Outside the fitted pitch window: not painted (would be off-grid).
        assert!(!ghost_note_visible(&piano_note(2, 47), 4, false, 48, 72));
        assert!(!ghost_note_visible(&piano_note(2, 73), 4, false, 48, 72));
        // Drum mode keeps the 35..=81 lane filter for ghosts too.
        assert!(ghost_note_visible(&piano_note(2, 36), 4, true, 35, 81));
        assert!(!ghost_note_visible(&piano_note(2, 90), 4, true, 35, 81));
    }

    #[test]
    fn ghost_toggle_flips_and_restores() {
        let before = ghost_notes_enabled();
        let toggled = toggle_ghost_notes();
        assert_eq!(toggled, !before);
        assert_eq!(ghost_notes_enabled(), toggled);
        // Restore so parallel tests on this thread see the default.
        assert_eq!(toggle_ghost_notes(), before);
    }

    fn geometry(top_pitch: u8, bottom_pitch: u8, px_per_pitch: f32) -> PianoRollGeometry {
        PianoRollGeometry {
            px_per_beat: 5.0,
            px_per_pitch,
            top_pitch,
            bottom_pitch,
        }
    }

    #[test]
    fn midi_pitch_labels_cover_every_c_in_the_window() {
        // Every C row in the window is labelled with its octave, and no
        // other pitch is.
        let labels = piano_pitch_labels(&geometry(72, 48, 15.0), false);
        assert_eq!(
            labels,
            vec![
                (48, "C3".to_owned()),
                (60, "C4".to_owned()),
                (72, "C5".to_owned()),
            ]
        );
        // A window with no C row labels nothing.
        assert!(piano_pitch_labels(&geometry(70, 62, 15.0), false).is_empty());
        assert_eq!(
            piano_pitch_label_spacing_pitches(&geometry(72, 48, 15.0), false),
            12
        );
    }

    #[test]
    fn drum_pitch_labels_thin_to_every_fourth_row_when_rows_are_short() {
        // Tall rows (>= 12px) label every drum lane.
        let tall = geometry(38, 36, 15.0);
        assert_eq!(piano_pitch_label_spacing_pitches(&tall, true), 1);
        assert_eq!(
            piano_pitch_labels(&tall, true),
            vec![
                (36, "Bass Drum 1".to_owned()),
                (37, "Side Stick".to_owned()),
                (38, "Acoustic Snare".to_owned()),
            ]
        );
        // Short rows label only every 4th row from the window bottom, so
        // 9px labels at 7.5px rows cannot overlap.
        let short = geometry(45, 36, 7.5);
        assert_eq!(piano_pitch_label_spacing_pitches(&short, true), 4);
        assert_eq!(
            piano_pitch_labels(&short, true),
            vec![
                (36, "Bass Drum 1".to_owned()),
                (40, "Electric Snare".to_owned()),
                (44, "Pedal Hi-Hat".to_owned()),
            ]
        );
    }

    #[test]
    fn bar_labels_follow_signature_and_window() {
        // 4/4 through beat 16: bars at 0, 4, 8, 12 numbered from 1; a bar
        // starting exactly at the window end is past the timeline.
        let bars = arrangement_measure_starts(&[], 16.0);
        assert_eq!(
            piano_bar_labels(&bars, 16.0, 10.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3), (12.0, 4)]
        );
        assert_eq!(
            piano_bar_labels(&bars, 12.0, 10.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3)]
        );
        // A meter change to 3/4 at beat 8 moves the later bar lines and
        // numbering continues across the change.
        let bars = arrangement_measure_starts(&[0.0, 4.0, 4.0, 8.0, 3.0, 4.0], 16.0);
        assert_eq!(
            piano_bar_labels(&bars, 16.0, 10.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3), (11.0, 4), (14.0, 5)]
        );
    }

    #[test]
    fn bar_labels_thin_when_bars_would_touch() {
        let bars = arrangement_measure_starts(&[], 16.0);
        // 2px/beat puts 4-beat bars 8px apart (< the 16px minimum), so
        // every second bar is kept: 8 beats of spacing is exactly 16px.
        assert_eq!(piano_bar_labels(&bars, 16.0, 2.0), vec![(0.0, 1), (8.0, 3)]);
        // A degenerate scale keeps only the first bar.
        assert_eq!(piano_bar_labels(&bars, 16.0, 0.0), vec![(0.0, 1)]);
    }
}
