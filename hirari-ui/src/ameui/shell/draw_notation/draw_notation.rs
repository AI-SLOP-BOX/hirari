

impl HirariAmeApp {

    /// Grand-staff renderer for the selected MIDI/Instrument track. Two
    /// staves with 4/4 barlines (from the engine's measure-starts list),
    /// diatonic noteheads with ledger lines and stem direction per rule,
    /// hollow heads for half+ notes, flags/beams/ties by duration class,
    /// accidentals spelled under the project key signature. Fontless
    /// glyphs only — no music font is required.
    /// Scene coordinates are absolute window pixels, offset by `bounds`.
    ///
    /// Editing (round-13 F6 score half, bounded v1): notes are the
    /// active piano track's (`piano_track`/`piano_notes`, the same list
    /// the piano roll edits) inside the current window. By default the
    /// window start follows the playhead (bar-snapped via
    /// `measure_starts`, with hysteresis — see
    /// `resolve_notation_window_start`) at the default 64-beat span,
    /// so notes past beat 64 are reachable; the header controls in
    /// `view.rs` can instead scroll it manually by 16 beats (breaking
    /// follow until FOLLOW is clicked again) and cycle the span
    /// 32/64/128 beats, session state in the `NOTATION_VIEW`
    /// thread-local beside the geometry stash. The playhead itself
    /// paints as a faint line
    /// through both staves when inside the window. Tempo events inside
    /// the window paint as small ASCII marks above the treble staff
    /// (plain BPM number, ` RAMP` appended for ramp events, with a
    /// tick at the event beat). The project key signature — derived
    /// from the persisted tonal root/scale the TEMPO card's KEY row
    /// edits (`HirariCore::key_signature`) — paints its sharp/flat
    /// glyphs after each clef label, and note rows/accidentals spell
    /// under it (in-key pitches show no accidental). Clicking a notehead selects it (the shared
    /// `selected_note`/`selected_notes` mirrors, so the piano roll's
    /// Delete/Transpose keyboard paths act on it) and dragging moves it
    /// in pitch and time; clicking empty staff space adds a note at the
    /// snapped beat/pitch. All gestures arm the piano roll's own
    /// `PianoEdit` and commit through `commit_piano_edit` on release —
    /// one undo step per gesture, locked arrange refuses. Rendering v1
    /// (this pass, geometry in the pure layout section above): filled
    /// heads for quarter-and-shorter, hollow for half/whole, ledger
    /// lines, augmentation dots for dotted lengths, stems by the
    /// middle-line rule (group direction for beamed runs), flags on
    /// unbeamed eighth-or-shorter notes, flat beams (primary +
    /// secondary + tertiary, stubs for isolated members) joining
    /// consecutive same-staff eighth-or-shorter notes of the single
    /// track voice, and quadratic ties between abutting same-pitch
    /// notes — all keyed on the model's real `length_beats`, and all
    /// grouped over the FULL track note list (window-crossing runs keep
    /// their true grouping; only the painting is clipped to the window,
    /// heads included when their sounding interval intersects it).
    /// Voices stem/beam independently since batch 453 (odd up,
    /// even down; voice field on the note contract). Chord
    /// tones beam as single-stem events since batch 450. Lyrics paint
    /// since batch 449 (trimmed authoring text under the note's
    /// staff, elided to its sounding width);
    /// Shift-drag marquee selection ships since batch 448 (adds to
    /// the existing selection, first hit primary); end-edge resize
    /// drag ships since batch 447;
    /// empty clicks always add the natural pitch of the clicked staff
    /// step. Tuplet runs (3/5/6, ratio-exact) paint their count digit
    /// since batch 446; double-dotted notes paint two dots since
    /// batch 445; beams slant since batch 444 (slope clamped to
    /// [`NOTATION_BEAM_MAX_SLOPE`], farthest head keeps the nominal
    /// stem, paint clipping interpolates the slanted edges).
    ///
    /// Score PNG export (batch 429): the AmeUI #124 gap closed
    /// upstream (`ame_ui::render_canvas_offscreen` + `save_png_rgba`
    /// are public now), so `export_score_png` renders this exact
    /// painter offscreen at the pinned geometry (1280x520 logical
    /// at 2x, the current follow-playhead window) behind the
    /// EXPORT PNG header button. The pinning test
    /// `score_png_export_renders_pinned_geometry_offscreen` below
    /// now renders for real. Batch 540 adds the matching PDF print
    /// export at 3x (raster image on an A4 landscape page — declared,
    /// not vector engraving).
    pub(in crate::ameui) fn draw_notation(
        &self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {

        NOTATION_THEME.with(|cell| *cell.borrow_mut() = Some(*context.theme()));
        let x0 = f64::from(bounds.x);
        let y0 = f64::from(bounds.y);
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let measure_starts = self.measure_starts.get();
        let current_window_start = notation_geometry_snapshot()
            .map(|geometry| geometry.window_start)
            .unwrap_or(0.0);
        // Session view state: the manual override wins while follow is
        // off; with follow on (the default) this is exactly the old
        // follow-playhead resolution at the selected span.
        let view = notation_view_snapshot();
        let window_start = resolve_notation_window_start(
            self.playhead_beats.get(),
            &measure_starts,
            current_window_start,
            view,
        );
        // Batch 597: content-aware horizontal spacing from
        // this track's notes in the window (display-only;
        // hit-testing shares the same knots via the stash).
        let track_id = self.piano_track.get();
        let spacing_notes: Vec<(f64, f64)> = self
            .piano_notes
            .get()
            .iter()
            .filter(|note| note.track_id == track_id)
            .map(|note| (f64::from(note.start_beat), f64::from(note.length_beats)))
            .collect();
        let measure_beats: Vec<f64> = measure_starts
            .iter()
            .map(|measure| f64::from(measure.beat))
            .collect();
        let geometry = NotationGeometry::new(x0, y0, width, height)
            .with_window_start(window_start)
            .with_window_beats(view.window_beats)
            .with_spacing_notes(&spacing_notes, &measure_beats);
        let window_beats = geometry.window_beats;
        store_notation_geometry(geometry.clone());
        let treble_top = geometry.treble_top;
        let bass_top = geometry.bass_top;
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().background, 255),
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );
        let staff_color = themed(context.theme().surface_border, 200);
        let staff_s = Stroke::new(1.25);
        for line in 0..5 {
            let y = treble_top + f64::from(line) * geometry.line_w;
            scene.stroke(
                &staff_s,
                Affine::IDENTITY,
                staff_color,
                None,
                &Line::new((x0, y), (x0 + width, y)),
            );
        }
        for line in 0..5 {
            let y = bass_top + f64::from(line) * geometry.line_w;
            scene.stroke(
                &staff_s,
                Affine::IDENTITY,
                staff_color,
                None,
                &Line::new((x0, y), (x0 + width, y)),
            );
        }
        let bar_color = themed(context.theme().text, 130);
        let bar_s = Stroke::new(1.0);
        // Batch 535: meter/key change beats paint double bars.
        let change_bars = {
            let meter_events = self.core.as_ref().map_or_else(Vec::new, |core| {
                crate::ui_shared::arrange_model::valid_time_signatures(
                    &core.get_time_signature_events(),
                )
            });
            notation_change_barline_beats(&meter_events, &self.key_signature_events.get())
        };
        for measure in &measure_starts {
            let beat = f64::from(measure.beat);
            if beat <= window_start || beat >= window_start + window_beats {
                continue;
            }
            let x = geometry.x_for_beat(beat);
            scene.stroke(
                &bar_s,
                Affine::IDENTITY,
                bar_color,
                None,
                &Line::new((x, treble_top), (x, geometry.treble_bottom())),
            );
            if change_bars
                .iter()
                .any(|change| (change - beat).abs() <= 1.0e-6)
            {
                scene.stroke(
                    &bar_s,
                    Affine::IDENTITY,
                    bar_color,
                    None,
                    &Line::new((x + 4.0, treble_top), (x + 4.0, geometry.treble_bottom())),
                );
            }
        }
        // Batch 534: final barline (thin-thick) at the project
        // end when the window reaches it.
        {
            let meter_events = self.core.as_ref().map_or_else(Vec::new, |core| {
                crate::ui_shared::arrange_model::valid_time_signatures(
                    &core.get_time_signature_events(),
                )
            });
            if let Some(end_beat) =
                notation_final_barline(&meter_events, &measure_starts, window_start, window_beats)
            {
                let x = geometry.x_for_beat(end_beat);
                let thick = Stroke::new(2.5);
                for (dx, stroke) in [(0.0, &bar_s), (3.5, &thick)] {
                    scene.stroke(
                        stroke,
                        Affine::IDENTITY,
                        bar_color,
                        None,
                        &Line::new((x + dx, treble_top), (x + dx, geometry.treble_bottom())),
                    );
                    scene.stroke(
                        stroke,
                        Affine::IDENTITY,
                        bar_color,
                        None,
                        &Line::new(
                            (x + dx, bass_top),
                            (x + dx, bass_top + 4.0 * geometry.line_w),
                        ),
                    );
                }
            }
        }
        // Batch 566: repeat barlines at the active cycle
        // endpoints (forward at the start, backward at the
        // end) on both staves, like the final barline.
        // Batch 572: authored repeat sections paint too,
        // deduplicated against the cycle endpoints.
        {
            let cycle_start = f64::from(self.cycle_start_beats.get());
            let cycle_end = f64::from(self.cycle_end_beats.get());
            let authored: Vec<(f64, f64)> = self
                .repeat_sections
                .get()
                .iter()
                .map(|section| (section.start_beat, section.end_beat))
                .collect();
            for (beat, is_start) in notation_repeat_barline_spans(
                cycle_start,
                cycle_end,
                &authored,
                window_start,
                window_start + window_beats,
            ) {
                let x = geometry.x_for_beat(beat);
                for staff_top in [treble_top, bass_top] {
                    let staff_bottom = staff_top + 4.0 * geometry.line_w;
                    if is_start {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            bar_color,
                            None,
                            &Rect::new(x, staff_top, x + 2.5, staff_bottom),
                        );
                        scene.stroke(
                            &bar_s,
                            Affine::IDENTITY,
                            bar_color,
                            None,
                            &Line::new((x + 4.5, staff_top), (x + 4.5, staff_bottom)),
                        );
                    } else {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            bar_color,
                            None,
                            &Rect::new(x - 2.5, staff_top, x, staff_bottom),
                        );
                        scene.stroke(
                            &bar_s,
                            Affine::IDENTITY,
                            bar_color,
                            None,
                            &Line::new((x - 4.5, staff_top), (x - 4.5, staff_bottom)),
                        );
                    }
                    let dot_x = if is_start { x + 7.5 } else { x - 7.5 };
                    for dot_dy in [1.5, 2.5] {
                        let dot_y = staff_top + dot_dy * geometry.line_w;
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            bar_color,
                            None,
                            &vello::kurbo::Ellipse::new(
                                (dot_x, dot_y),
                                vello::kurbo::Vec2::new(1.6, 1.6),
                                0.0,
                            ),
                        );
                    }
                }
            }
        }
        // Batch 529: measure numbers above the staff at each
        // barline in the window (canvas clips on short canvases,
        // declared — the row sits above the chord-symbol row).
        for (beat, number) in notation_measure_numbers(&measure_starts, window_start, window_beats)
        {
            context.draw_text_glyphs(
                scene,
                &bounds,
                &number.to_string(),
                geometry.x_for_beat(beat) + 3.0,
                treble_top - 70.0,
                9.0,
                context.theme().secondary_text,
                None,
            );
        }
        // Playhead through both staves (under the notes), when inside
        // the followed window — the window math above keeps it inside
        // while the playhead is sane.
        let playhead = self.playhead_beats.get();
        if playhead.is_finite() {
            let playhead = playhead.max(0.0);
            if playhead >= window_start && playhead < window_start + window_beats {
                let x = geometry.x_for_beat(playhead);
                scene.stroke(
                    &bar_s,
                    Affine::IDENTITY,
                    themed(context.theme().text, 170),
                    None,
                    &Line::new((x, treble_top), (x, bass_top + 4.0 * geometry.line_w)),
                );
            }
        }
        context.draw_text_glyphs(
            scene,
            &bounds,
            "TREBLE",
            x0 + 3.0,
            treble_top - 11.0,
            10.0,
            context.theme().secondary_text,
            None,
        );
        context.draw_text_glyphs(
            scene,
            &bounds,
            "BASS",
            x0 + 3.0,
            bass_top - 11.0,
            10.0,
            context.theme().secondary_text,
            None,
        );
        // Key signature glyphs after each clef label, derived from the
        // tonal root/scale the TEMPO card's KEY row edits (empty for
        // C major / A minor).
        let key_signature = self
            .core
            .as_ref()
            .map_or_else(KeySignatureContract::default, |core| core.key_signature());
        // Batch 478: the timeline resolves spelling per onset;
        // staff-start glyphs show the signature at the window
        // start (mid-window changes respell notes but do not
        // reprint the signature — declared v1 cut).
        let key_events = self.key_signature_events.get();
        // Batch 482: expression-map names for articulation marks.
        let articulation_entries = self
            .core
            .as_ref()
            .map_or_else(Vec::new, |core| core.midi_expression_map_entries(track_id));
        let glyph_signature = hirari_core_bridge::project_contracts::key_signature_at(
            &key_events,
            window_start,
            key_signature,
        );
        for treble in [true, false] {
            for (index, glyph) in notation_signature_glyphs(glyph_signature, treble)
                .iter()
                .enumerate()
            {
                context.draw_text_glyphs(
                    scene,
                    &bounds,
                    glyph.symbol,
                    x0 + 40.0 + index as f64 * 8.0,
                    geometry.y_for_steps(glyph.steps) - 4.0,
                    11.0,
                    context.theme().text,
                    None,
                );
            }
        }
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        let selected_primary = self.selected_note.get();
        let selected_extras = self.selected_notes.get();
        let hover_note = self.notation_hover_note.get();
        let notes = self.piano_notes.get();
        // Collect first, paint after layout: beams and ties need the
        // laid-out neighbours (shared stem tips, abutting onsets), so
        // the per-note paint becomes a second phase over the layout.
        // Copy-drag ghosts still paint inline during collection, under
        // the laid-out note they shadow, exactly as before.
        //
        // Collection is over the FULL track note list, not the window:
        // beam/tie grouping must see runs crossing the window edges or
        // they would regroup (and re-stem) to the truncated in-window
        // subset. Only painting is window-filtered below (heads whose
        // sounding interval intersects the window, beam quads clipped
        // to the canvas x-range, ties intersecting it).
        let window_end = geometry.window_end();
        let mut render_notes: Vec<NotationRenderNote> = Vec::new();
        let mut render_selected: Vec<bool> = Vec::new();
        let mut render_hovered: Vec<bool> = Vec::new();
        for (global_index, note) in notes.iter().enumerate() {
            if note.track_id != track_id {
                continue;
            }
            // Same live preview arithmetic as the piano roll's paint
            // and `commit_piano_edit`: a Move drag paints the note at
            // orig+delta until release commits it (copy-drag ghosts
            // the original underneath).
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
                    if edit.copy
                        && matches!(edit.kind, PianoEditKind::Move)
                        && notation_note_intersects_window(
                            f64::from(edit.orig_start.max(0.0)),
                            f64::from(length_beats),
                            window_start,
                            window_end,
                        )
                    {
                        paint_notation_note(
                            scene,
                            context,
                            &bounds,
                            &geometry,
                            hirari_core_bridge::project_contracts::key_signature_at(
                                &key_events,
                                f64::from(edit.orig_start.max(0.0)),
                                key_signature,
                            ),
                            edit.orig_pitch,
                            f64::from(edit.orig_start.max(0.0)),
                            f64::from(length_beats),
                            false,
                            false,
                        );
                    }
                } else if let Some((_, other_pitch, other_start)) = edit
                    .others
                    .iter()
                    .find(|(index, _, _)| *index == global_index)
                    .copied()
                {
                    if matches!(edit.kind, PianoEditKind::Move) {
                        if edit.copy
                            && notation_note_intersects_window(
                                f64::from(other_start.max(0.0)),
                                f64::from(length_beats),
                                window_start,
                                window_end,
                            )
                        {
                            paint_notation_note(
                                scene,
                                context,
                                &bounds,
                                &geometry,
                                hirari_core_bridge::project_contracts::key_signature_at(
                                    &key_events,
                                    f64::from(other_start.max(0.0)),
                                    key_signature,
                                ),
                                other_pitch,
                                f64::from(other_start.max(0.0)),
                                f64::from(length_beats),
                                false,
                                false,
                            );
                        }
                        start_beat = (other_start + edit.delta_beats).max(0.0);
                        pitch = (i32::from(other_pitch) + edit.delta_pitches).clamp(0, 127) as u8;
                    }
                }
            }
            let selected =
                selected_primary == Some(global_index) || selected_extras.contains(&global_index);
            let start = f64::from(start_beat.max(0.0));
            let spelling = notation_note_spelling(
                pitch,
                hirari_core_bridge::project_contracts::key_signature_at(
                    &key_events,
                    start,
                    key_signature,
                ),
            );
            render_notes.push(NotationRenderNote {
                pitch,
                steps: spelling.steps,
                accidental: spelling.accidental,
                start_beat: start,
                length_beats: f64::from(length_beats),
                x: geometry.x_for_beat(start),
                y: geometry.y_for_steps(spelling.steps),
                lyric: notation_lyric_for_paint(&note.lyric),
                voice: note.voice.min(3),
                grace: note.grace,
                velocity: note.velocity,
                stem_up: note.stem_up,
                articulation_mark: notation_articulation_mark(
                    &articulation_entries,
                    note.articulation,
                ),
                alter: spelling.alter,
                key_alter: spelling.key_alter,
                fermata: note.fermata,
                volta: note.volta,
                slur_start: note.slur_start,
                slur_end: note.slur_end,
                hairpin: note.hairpin,
                breath: note.breath,
                ottava: note.ottava,
                ornament: note.ornament,
                arpeggio: note.arpeggio,
                tremolo: note.tremolo,
                gliss_start: note.gliss_start,
                gliss_end: note.gliss_end,
                cue: note.cue,
                harmonic: note.harmonic,
                fingering: note.fingering,
                let_ring: note.let_ring,
                slash_head: note.slash_head,
                string_number: note.string_number,
                parenthesized: note.parenthesized,
            });
            render_selected.push(selected);
            render_hovered.push(hover_note == Some(global_index));
        }
        // Layout (stem direction, flat beam tips, group membership) is
        // pure geometry; durations are the model's own `length_beats`
        // (edit-preview adjusted above exactly as the shipped paint),
        // never inferred from onset gaps. Barlines break beam groups.
        let bar_starts: Vec<f64> = measure_starts
            .iter()
            .map(|measure| f64::from(measure.beat))
            .collect();
        // Batch 502: ottava displacement before layout grouping
        // (spans computed on unshifted steps; indexes carry over
        // to layout notes, which preserve render order).
        let ottava_spans = apply_ottava_shifts(&mut render_notes, &geometry);
        // Batch 538: beam subdivision needs the meter timeline.
        let meter_events = self.core.as_ref().map_or_else(Vec::new, |core| {
            crate::ui_shared::arrange_model::valid_time_signatures(
                &core.get_time_signature_events(),
            )
        });
        let (layout_notes, beam_groups) =
            notation_layout_notes(&render_notes, &bar_starts, &meter_events);
        // Paint-side window filter over the full-list layout: a head
        // paints when its sounding interval intersects the window (a
        // note sounding in from before the left edge paints its head
        // offscreen-left, clipped by the canvas — see
        // `notation_note_intersects_window`).
        let in_window: Vec<bool> = layout_notes
            .iter()
            .map(|note| {
                notation_note_intersects_window(
                    note.start_beat,
                    note.length_beats,
                    window_start,
                    window_end,
                )
            })
            .collect();
        // Batch 488: mid-window key-signature reprints at bars
        // where the timeline changes (collision-safe placement
        // via notation_signature_reprints; under the noteheads).
        {
            let note_starts: Vec<f64> = render_notes.iter().map(|note| note.start_beat).collect();
            let reprints = notation_signature_reprints(
                &key_events,
                &note_starts,
                window_start,
                window_end,
                geometry.x0,
                geometry.px_per_beat,
                key_signature,
            );
            for (_beat, signature, prev, run_start_x) in reprints.iter().copied() {
                for treble in [true, false] {
                    // Batch 509: naturals cancelling the previous
                    // signature first, then the new glyphs.
                    let mut index = 0usize;
                    for glyph in notation_signature_glyphs(prev, treble) {
                        context.draw_text_glyphs(
                            scene,
                            &bounds,
                            NotationAccidental::Natural.symbol(),
                            run_start_x + index as f64 * 8.0,
                            geometry.y_for_steps(glyph.steps) - 4.0,
                            11.0,
                            context.theme().text,
                            None,
                        );
                        index += 1;
                    }
                    for glyph in notation_signature_glyphs(signature, treble) {
                        context.draw_text_glyphs(
                            scene,
                            &bounds,
                            glyph.symbol,
                            run_start_x + index as f64 * 8.0,
                            geometry.y_for_steps(glyph.steps) - 4.0,
                            11.0,
                            context.theme().text,
                            None,
                        );
                        index += 1;
                    }
                }
            }
            // Batch 528: time-signature glyphs — the prevailing
            // meter after the initial key glyphs, plus every
            // mid-window change after any key-reprint run at the
            // same beat. Numerator over denominator per staff.
            {
                let meter_events = self.core.as_ref().map_or_else(Vec::new, |core| {
                    crate::ui_shared::arrange_model::valid_time_signatures(
                        &core.get_time_signature_events(),
                    )
                });
                let initial_key_glyphs =
                    notation_signature_glyphs(glyph_signature, true).len() as f64;
                for (beat, numerator, denominator, initial) in
                    notation_time_signatures(&meter_events, window_start, window_beats)
                {
                    let mut x = geometry.x_for_beat(beat) + 6.0;
                    if initial {
                        x = x0 + 40.0 + initial_key_glyphs * 8.0 + 6.0;
                    } else if let Some((_, new_sig, prev_sig, run_start_x)) = reprints
                        .iter()
                        .find(|(reprint_beat, _, _, _)| (reprint_beat - beat).abs() <= 1.0e-6)
                    {
                        let run_glyphs = notation_signature_glyphs(*prev_sig, true).len()
                            + notation_signature_glyphs(*new_sig, true).len();
                        x = x.max(run_start_x + run_glyphs as f64 * 8.0 + 4.0);
                    }
                    for staff_top in [treble_top, bass_top] {
                        context.draw_text_glyphs(
                            scene,
                            &bounds,
                            &numerator.to_string(),
                            x,
                            staff_top + 1.0,
                            11.0,
                            context.theme().text,
                            None,
                        );
                        context.draw_text_glyphs(
                            scene,
                            &bounds,
                            &denominator.to_string(),
                            x,
                            staff_top + 13.0,
                            11.0,
                            context.theme().text,
                            None,
                        );
                    }
                }
            }
        }
        // Interior rests (batch 460) under the noteheads: gaps in
        // each (staff, voice) line's own timeline. Batch 485:
        // meter segments feed the compound-aware beat alignment.
        let rest_meters = self.core.as_ref().map_or_else(Vec::new, |core| {
            crate::ui_shared::arrange_model::valid_time_signatures(
                &core.get_time_signature_events(),
            )
        });
        for rest in notation_rests(&render_notes, &bar_starts, &rest_meters) {
            if notation_note_intersects_window(
                rest.start_beat,
                rest.length_beats,
                window_start,
                window_end,
            ) {
                paint_notation_rest(scene, context, &geometry, &rest);
            }
        }
        for (((note, &selected), &hovered), &visible) in layout_notes
            .iter()
            .zip(&render_selected)
            .zip(&render_hovered)
            .zip(&in_window)
        {
            if visible {
                paint_notation_note_model(
                    scene, context, &bounds, &geometry, note, selected, hovered,
                );
            }
        }
        // Flags for unbeamed eighth-or-shorter notes, then beams capping
        // the group stem tips, then ties between abutting same-pitch
        // notes — in that order so later strokes cap earlier stem ends.
        // Beams are clipped flush to the canvas x-range (a group
        // crossing an edge keeps its full-list tips); ties intersecting
        // the range paint whole and clip at the canvas.
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && !note.beamed {
                paint_notation_flags(scene, context, note);
            }
        }
        let canvas_x_max = geometry.x0 + geometry.width;
    include!("draw_notation_volta_brackets.rs")
    }

    /// Notation gestures, mirroring `on_piano_pointer` arm for arm but
    /// resolved through [`NotationGeometry`]: press a notehead to select
    /// and drag-move it (pitch follows staff steps, snapped time like
    /// the roll), press empty staff space to add a note (the roll's
    /// default: velocity 100, length one snap step, extended by dragging
    /// right), Shift-click toggles the shared multi-selection. Release
    /// commits through the roll's own `commit_piano_edit` — one undo
    /// step, selection cleared by that committer like the roll — except
    /// a no-delta press, which keeps the click's selection so Delete can
    /// act on it. The arrange lock allows selection only and refuses
    /// moves/adds with status feedback, as on the roll.
    /// Renders the current notation window offscreen at the pinned
    /// logical geometry and the requested scale. Theme comes from
    /// the last live paint's stash (default before first paint).
    fn render_score_image(&self, scale: f32) -> Result<ame_ui::RgbaImage, String> {
        self.render_score_image_at(NOTATION_EXPORT_WIDTH, scale)
    }
}
