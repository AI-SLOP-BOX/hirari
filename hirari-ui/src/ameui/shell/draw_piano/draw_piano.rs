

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
        self.piano_canvas_height = bounds.height;
        // Bar starts for the in-roll bar ruler below — resolved before
        // the geometry because the follow window's page-flip snaps to
        // a bar start (the notation hysteresis in `draw_notation.rs`).
        // The refresh cadence already publishes meter-aware measure
        // starts (numerator/denominator honoured, numbering
        // continuous); recompute from the engine's raw signature
        // events only on the first frames before that state lands,
        // falling back to the arrangement default 4/4.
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
        // Windowed follow (session view state in `PIANO_VIEW` above):
        // the resolved `(start, span)` replaces the historical
        // fit-to-entire-timeline span when follow is on or a manual
        // override is stashed, and is exactly `(0, timeline)` while
        // follow is off with no override. The geometry is fitted to
        // the span, then the shared window-start offset is set so the
        // pointer handler's hit tests (same stashed geometry) see the
        // same window the paint shows. `piano_roll_geometry` resets
        // the offset to 0 on construction, so this order matters.
        let playhead_beats = self.playhead_beats.get();
        let (window_start, window_span) =
            piano_resolve_and_remember(playhead_beats, &bar_starts, f64::from(timeline_end));
        let window_end = window_start + window_span;
        // The velocity lane owns the bottom strip; note rows fit above it so
        // the grid and the hit test share one geometry. The lane rect is
        // the single source of truth: the divider painted below, the
        // value mappings, and the pointer gate all derive from it.
        let lane_rect = piano_lane_rect(bounds.height);
        let geometry = piano_roll_geometry(
            bounds.width,
            bounds.height - lane_rect.lane_height,
            window_span as f32,
            &visible,
        );
        crate::ui_shared::arrange_model::set_piano_roll_window_start(window_start as f32);
        self.piano_geometry = geometry;
        let grid = Stroke::new(1.0);
        let x_for_beat = |beat: f32| x0 + f64::from(geometry.x_for_beat(beat));

        crate::ameui::shell::draw_studio_backdrop::paint_stage_backdrop(
            scene, x0, y0, width, height,
        );
        // Black-key rows drop slightly darker so pitch lanes read at a
        // glance even before a note is placed, the way a hardware keybed
        // groups its octaves.
        if !drum {
            let row_height = f64::from(geometry.px_per_pitch);
            for pitch in geometry.bottom_pitch..=geometry.top_pitch {
                if matches!(pitch % 12, 1 | 3 | 6 | 8 | 10) {
                    let y = y0 + f64::from(geometry.y_for_pitch(pitch));
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(6, 10, 20, 92),
                        None,
                        &Rect::new(x0, y, x0 + width, y + row_height),
                    );
                }
            }
        }
        let step = arrange_canvas_geometry(bounds.width, bounds.height, timeline_end, 1, 1.0, 0.0)
            .beat_step;
        let step = f64::from(step);
        if step > 0.0 {
            let first_index = (window_start / step).ceil().max(0.0) as u32;
            let last_index = (window_end / step).ceil().max(0.0) as u32;
            for index in first_index..=last_index {
                let x = x_for_beat((index as f64 * step) as f32);
                scene.stroke(
                    &grid,
                    Affine::IDENTITY,
                    themed(context.theme().surface_border, 45),
                    None,
                    &Line::new((x, y0), (x, y0 + height)),
                );
            }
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
                if x + note_width < x0 || x > x0 + width {
                    continue;
                }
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
        let hover_note = self.piano_hover_note.get();
        let hover_controller = self.piano_hover_controller.get();
        let mut draw_note =
            |pitch: u8, start_beat: f32, length_beats: f32, velocity: u8, hovered: bool, muted: bool| {
                let x = x_for_beat(start_beat);
                let note_width =
                    (f64::from(length_beats) * f64::from(geometry.px_per_beat)).max(2.0);
                if x + note_width < x0 || x > x0 + width {
                    return;
                }
                let y = y0 + f64::from(geometry.y_for_pitch(pitch));
                let row_height = f64::from(geometry.px_per_pitch);
                let velocity_ratio = f64::from(velocity) / 127.0;
                let mut alpha = 150.0 + velocity_ratio * 90.0;
                // The engine's own pitch-class matcher owns the theory; the
                // display never re-implements scales.
                let ghost = scale_mode.as_ref().is_some_and(|in_scale| !in_scale(pitch));
                if ghost {
                    alpha *= 0.35;
                }
                if muted {
                    alpha *= 0.35;
                }
                if hovered {
                    alpha = (alpha + 18.0).min(255.0);
                }
                let alpha = alpha.clamp(0.0, 255.0) as u8;
                let note_rect = RoundedRect::new(
                    x,
                    y + 1.0,
                    x + note_width,
                    y + row_height - 1.0,
                    (row_height * 0.22).clamp(1.5, 3.5),
                );
                let accent = if muted {
                    context.theme().secondary_text.to_rgba8().to_u8_array()
                } else {
                    context.theme().accent.to_rgba8().to_u8_array()
                };
                // Velocity lifts the glass highlight and deepens the lower
                // shade, so loud notes read brighter without changing hue.
                let lift = 0.10 + velocity_ratio * 0.20;
                let shade = 0.62 + velocity_ratio * 0.22;
                let top_color = Color::from_rgba8(
                    (f64::from(accent[0]) * (1.0 - lift) + 255.0 * lift).min(255.0) as u8,
                    (f64::from(accent[1]) * (1.0 - lift) + 255.0 * lift).min(255.0) as u8,
                    (f64::from(accent[2]) * (1.0 - lift) + 255.0 * lift).min(255.0) as u8,
                    alpha,
                );
                let bottom_color = Color::from_rgba8(
                    (f64::from(accent[0]) * shade).min(255.0) as u8,
                    (f64::from(accent[1]) * shade).min(255.0) as u8,
                    (f64::from(accent[2]) * shade).min(255.0) as u8,
                    alpha,
                );
                let note_fill = vello::peniko::Gradient::new_linear(
                    (x, y + 1.0),
                    (x, y + row_height - 1.0),
                )
                .with_stops([(0.0, top_color), (1.0, bottom_color)]);
                scene.fill(Fill::NonZero, Affine::IDENTITY, &note_fill, None, &note_rect);
                if row_height >= 7.0 && note_width >= 5.0 {
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(255, 255, 255, ((f32::from(alpha)) * 0.30) as u8),
                        None,
                        &Rect::new(x + 1.5, y + 2.0, x + note_width - 1.5, y + 2.8),
                    );
                }
                if muted {
                    scene.stroke(
                        &Stroke::new(0.8).with_dashes(0.0, [2.0, 2.0]),
                        Affine::IDENTITY,
                        themed(context.theme().secondary_text, 140),
                        None,
                        &RoundedRect::new(x, y + 1.0, x + note_width, y + row_height - 1.0, 2.0),
                    );
                }
                if hovered {
                    scene.stroke(
                        &Stroke::new(1.2),
                        Affine::IDENTITY,
                        themed(context.theme().text, 135),
                        None,
                        &RoundedRect::new(x, y + 1.0, x + note_width, y + row_height - 1.0, 2.0),
                    );
                }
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
                            false,
                            note.muted,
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
                            draw_note(
                                other_pitch,
                                other_start,
                                length_beats,
                                note.velocity,
                                false,
                                note.muted,
                            );
                        }
                        start_beat = (other_start + edit.delta_beats).max(0.0);
                        pitch = (i32::from(other_pitch) + edit.delta_pitches).clamp(0, 127) as u8;
                    }
                }
            }
            draw_note(
                pitch,
                start_beat,
                length_beats,
                note.velocity,
                hover_note == Some(global_index),
                note.muted,
            );
        }
        if let Some(edit) = &self.piano_edit {
            if matches!(edit.kind, PianoEditKind::Add) {
                let start = (edit.orig_start / step).round() * step;
                draw_note(
                    edit.orig_pitch,
                    start.max(0.0),
                    edit.delta_beats.max(step),
                    100,
                    false,
                    false,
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
            if x + note_width < x0 || x > x0 + width {
                continue;
            }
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
        for (pitch, label) in piano_pitch_labels(&geometry, drum, &self.drum_lane_names.get()) {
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
            context.draw_text_glyphs(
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
            if f64::from(beat) < window_start || f64::from(beat) >= window_end {
                continue;
            }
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
            context.draw_text_glyphs(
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
        // Controller lane strip: velocity (one bar per note start,
        // drag writes notes live and one replace-commits on release)
        // or the selected pitch-bend/CC lane below — never both.
        let lane_top = y0 + f64::from(bounds.height) - f64::from(lane_rect.lane_height);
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
        // Exactly one controller lane occupies this strip at a time
        // (no stacked lanes this wave): velocity by default, or the
        // pitch-bend / CC lane selected in the piano toolbar.
        let selected_lane = piano_controller_lane();
        if selected_lane == PianoControllerLane::NoteExpression {
            // Graphical NOTE EXPRESSION lane: the selected note's core
            // curve for the cycled parameter plus the in-flight stroke
            // preview. Release commits the points through the core.
            let canvas_height = bounds.height;
            let parameter = piano_note_expression_parameter();
            let baseline_y = y0 + f64::from(lane_y_for_note_expression(canvas_height, 0.0));
            scene.stroke(
                &Stroke::new(1.0),
                Affine::IDENTITY,
                themed(context.theme().secondary_text, 150),
                None,
                &Line::new((x0, baseline_y), (x0 + width, baseline_y)),
            );
            let mut points: Vec<(f64, f64)> = Vec::new();
            if let (Some(core), Some(note)) = (
                &self.core,
                self.selected_note.get().and_then(|index| notes.get(index)),
            ) {
                if note.track_id == track_id {
                    let start_sample = core.beats_to_samples(f64::from(note.start_beat.max(0.0)));
                    let curves: Vec<(
                        hirari_core_bridge::mpe::NoteExpressionParameter,
                        Vec<hirari_core_bridge::mpe::NoteExpressionPoint>,
                    )> = serde_json::from_str(&core.midi_note_expression_json(
                        note.track_id,
                        start_sample,
                        note.pitch,
                    ))
                    .unwrap_or_default();
                    for (curve_parameter, curve_points) in curves {
                        if curve_parameter != parameter {
                            continue;
                        }
                        for point in curve_points {
                            let beat = core
                                .samples_to_beats(start_sample.saturating_add(point.offset_samples))
                                as f32;
                            let x = x_for_beat(beat);
                            let y = y0
                                + f64::from(lane_y_for_note_expression(canvas_height, point.value));
                            points.push((x, y));
                        }
                    }
                }
            }
            if let Some(drag) = piano_note_expression_drag_snapshot() {
                if drag.track_id == track_id && drag.parameter == parameter {
                    for point in drag.points {
                        let x = x_for_beat(point.beat as f32);
                        let y =
                            y0 + f64::from(lane_y_for_note_expression(canvas_height, point.value));
                        points.push((x, y));
                    }
                }
            }
            points.sort_by(|left, right| left.0.total_cmp(&right.0));
            for pair in points.windows(2) {
                scene.stroke(
                    &Stroke::new(1.5),
                    Affine::IDENTITY,
                    themed(context.theme().accent, 220),
                    None,
                    &Line::new(pair[0], pair[1]),
                );
            }
            for &(x, y) in &points {
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().accent, 255),
                    None,
                    &Circle::new((x, y), 2.4),
                );
            }
            let lane_label = match piano_note_expression_drag_snapshot() {
                Some(_) => format!(
                    "NOTE EXPR {} - DRAG",
                    piano_note_expression_parameter_label(parameter)
                ),
                None => format!(
                    "NOTE EXPR {}",
                    piano_note_expression_parameter_label(parameter)
                ),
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
        }
    include!("draw_piano_velocity_lane.rs")
    }

}
