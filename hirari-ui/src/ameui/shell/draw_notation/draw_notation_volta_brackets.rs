(|| {

        // Batch 566: volta brackets above the treble staff
        // (shared row for both staves' endings, declared v1).
        {
            let cycle_end = f64::from(self.cycle_end_beats.get());
            let y = treble_top - 47.0;
            for (start_beat, end_beat, ending) in
                notation_volta_brackets(&layout_notes, &measure_starts, cycle_end)
            {
                if end_beat <= window_start || start_beat >= window_start + window_beats {
                    continue;
                }
                let x0 = geometry.x_for_beat(start_beat);
                let x1 = geometry.x_for_beat(end_beat);
                scene.stroke(
                    &bar_s,
                    Affine::IDENTITY,
                    bar_color,
                    None,
                    &Line::new((x0, y), (x1, y)),
                );
                scene.stroke(
                    &bar_s,
                    Affine::IDENTITY,
                    bar_color,
                    None,
                    &Line::new((x1, y), (x1, y + 7.0)),
                );
                context.draw_text_glyphs(
                    scene,
                    &bounds,
                    &ending.to_string(),
                    x0 + 2.0,
                    y - 11.0,
                    11.0,
                    themed(context.theme().text, 235),
                    None,
                );
            }
        }
        paint_notation_beams(
            scene,
            context,
            &notation_clip_beam_quads_to_x_range(
                &notation_beam_quads(&layout_notes, &beam_groups),
                geometry.x0,
                canvas_x_max,
            ),
        );
        paint_notation_ties(
            scene,
            context,
            &notation_ties_in_x_range(&notation_ties(&layout_notes), geometry.x0, canvas_x_max),
        );
        // Batch 496: slur arcs after ties (same x-range clipping).
        paint_notation_slurs(
            scene,
            context,
            &notation_slurs(&layout_notes),
            geometry.x0,
            canvas_x_max,
        );
        // Batch 517: glissando lines after slurs (same clipping).
        paint_notation_glissandos(
            scene,
            context,
            &notation_glissandos(&layout_notes),
            geometry.x0,
            canvas_x_max,
        );
        // Batch 525: tuplet brackets under the digits (same
        // in-window filter: anchored at the first member).
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.tuplet_bracket.is_some() {
                paint_notation_tuplet_bracket(scene, context, note);
            }
        }
        // Batch 446: tuplet digits after beams/ties so they cap the
        // stem tips instead of hiding under later strokes. Only runs
        // whose label note is in-window paint (the digit is anchored
        // at the first member's stem).
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.tuplet_label.is_some() {
                paint_notation_tuplet_label(scene, context, &bounds, note);
            }
        }
        // Add-drag preview: the in-flight note the commit will push,
        // snapped and lengthened exactly like `commit_piano_edit`.
        if let Some(edit) = &self.piano_edit {
            if matches!(edit.kind, PianoEditKind::Add) {
                let start = (edit.orig_start / step).round() * step;
                paint_notation_note(
                    scene,
                    context,
                    &bounds,
                    &geometry,
                    hirari_core_bridge::project_contracts::key_signature_at(
                        &key_events,
                        f64::from(start.max(0.0)),
                        key_signature,
                    ),
                    edit.orig_pitch,
                    f64::from(start.max(0.0)),
                    f64::from(edit.delta_beats.max(step)),
                    false,
                    false,
                );
            }
        }
        // Batch 449: lyrics after beams/ties/marquee so the text
        // caps stems instead of hiding under later strokes. Only
        // in-window notes paint (same filter as heads/flags).
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.lyric.is_some() {
                paint_notation_lyric(scene, context, &bounds, &geometry, note);
            }
        }
        // Batch 467: dynamic markings on their own row below the
        // lyric row (same in-window filter).
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.dynamic.is_some() {
                paint_notation_dynamic(scene, context, &bounds, &geometry, note);
            }
        }
        // Batch 498: hairpin spans on the row below the dynamic
        // letters (same x-range clipping as slurs; spans are
        // grouped over the full list so a span entering the
        // window from an offscreen start still paints its arc).
        paint_notation_hairpins(
            scene,
            context,
            &notation_hairpins(&layout_notes, &geometry),
            geometry.x0,
            geometry.x0 + geometry.width,
        );
        // Batch 502: ottava lines + labels over their spans.
        paint_notation_ottava_spans(
            scene,
            context,
            &bounds,
            &geometry,
            &layout_notes,
            &ottava_spans,
            geometry.x0,
            geometry.x0 + geometry.width,
        );
        // Batch 482: articulation names beyond the stem tips.
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.articulation_mark.is_some() {
                paint_notation_articulation(scene, context, &bounds, note);
            }
        }
        // Batch 495: fermatas opposite the stem.
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.fermata {
                paint_notation_fermata(scene, context, note);
            }
        }
        // Batch 499: breath marks above the staff top.
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.breath {
                paint_notation_breath(scene, context, &geometry, note);
            }
        }
        // Batch 526: laissez-vibrer arcs opposite the stem.
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.let_ring {
                paint_notation_let_ring(scene, context, note);
            }
        }
        // Batch 511: ornament marks opposite the stem.
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.ornament != 0 {
                paint_notation_ornament(scene, context, &bounds, note);
            }
        }
        // Batch 523: trill continuation lines after the marks.
        paint_notation_trill_lines(
            scene,
            context,
            &layout_notes,
            &notation_trill_lines(&layout_notes),
        );
        // Batch 514: arpeggio wiggle lines (grouped over the
        // full list like ties; the canvas clips offscreen spans).
        paint_notation_arpeggios(scene, context, &notation_arpeggio_spans(&layout_notes));
        // Batch 516: tremolo slashes across stem midpoints.
        paint_notation_tremolos(scene, context, &layout_notes);
        // Batch 522: fingering digits beyond the ornament row.
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.fingering != 0 {
                paint_notation_fingering(scene, context, &bounds, note);
            }
        }
        // Batch 532: string numbers beyond the fingering row.
        for (note, &visible) in layout_notes.iter().zip(&in_window) {
            if visible && note.string_number != 0 {
                paint_notation_string_number(scene, context, &bounds, note);
            }
        }
        // Batch 448: live Shift-marquee rectangle over the staves
        // (same accent fill/stroke idiom as the piano roll).
        if let Some((x1, y1, x2, y2)) = self.notation_marquee {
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
        // Tempo marks above the treble staff, after the notes so stems
        // cannot paint over the labels: plain BPM number text (with
        // ` RAMP` for ramp events) and a short tick at the event beat,
        // in the staff labels' secondary-text idiom.
        let tempo_flat = self
            .core
            .as_ref()
            .map(|core| core.get_tempo_events())
            .unwrap_or_default();
        let tempo_tick_color = themed(context.theme().text, 180);
        for mark in notation_tempo_marks_span(&tempo_flat, window_start, window_beats) {
            let x = geometry.x_for_beat(mark.beat);
            scene.stroke(
                &bar_s,
                Affine::IDENTITY,
                tempo_tick_color,
                None,
                &Line::new((x, treble_top - 18.0), (x, treble_top - 6.0)),
            );
            context.draw_text_glyphs(
                scene,
                &bounds,
                &mark.label,
                x,
                treble_top - 24.0,
                10.0,
                context.theme().secondary_text,
                None,
            );
        }
        // Batch 497: arrange markers as rehearsal marks — the
        // full-strength label row above the tempo row (tempo
        // labels use the dimmer secondary color), with a tick
        // reaching from the label toward the staff top.
        let rehearsal_color = themed(context.theme().text, 235);
        for mark in notation_rehearsal_marks(&self.markers.get(), window_start, window_beats) {
            let x = geometry.x_for_beat(mark.beat);
            scene.stroke(
                &bar_s,
                Affine::IDENTITY,
                rehearsal_color,
                None,
                &Line::new((x, treble_top - 32.0), (x, treble_top - 20.0)),
            );
            context.draw_text_glyphs(
                scene,
                &bounds,
                &mark.label,
                x,
                treble_top - 36.0,
                10.0,
                themed(context.theme().text, 235),
                None,
            );
        }
        // Batch 504: chord-lane symbols on their own row above
        // the rehearsal row (canvas clips on short canvases,
        // declared — the parser reads the lane live like tempo
        // events above).
        let chord_json = self
            .core
            .as_ref()
            .map(|core| core.chord_track_json())
            .unwrap_or_default();
        for symbol in notation_chord_symbols(&chord_json, window_start, window_beats) {
            let x = geometry.x_for_beat(symbol.beat);
            scene.stroke(
                &bar_s,
                Affine::IDENTITY,
                rehearsal_color,
                None,
                &Line::new((x, treble_top - 48.0), (x, treble_top - 40.0)),
            );
            context.draw_text_glyphs(
                scene,
                &bounds,
                &symbol.label,
                x,
                treble_top - 58.0,
                10.0,
                themed(context.theme().text, 235),
                None,
            );
        }
        // Batch 524: sustain-pedal line from the track's CC64
        // clip-controller lanes (all regions of this track),
        // on its row below the treble staff.
        if let Some(core) = self.core.as_ref() {
            let mut region_ids: Vec<u32> = notes
                .iter()
                .filter(|note| note.track_id == track_id)
                .map(|note| note.region_id)
                .collect();
            region_ids.sort_unstable();
            region_ids.dedup();
            let mut pedal_events: Vec<(f64, bool)> = Vec::new();
            for region_id in region_ids {
                for row in core.clip_controller_events_lane(
                    track_id,
                    region_id,
                    hirari_core_bridge::project_contracts::ClipControllerKind::Cc { number: 64 },
                ) {
                    pedal_events.push((core.samples_to_beats(row.sample), row.value >= 64));
                }
            }
            pedal_events.sort_by(|a, b| a.0.total_cmp(&b.0));
            let pedal_y = treble_top + 4.0 * geometry.line_w + NOTATION_PEDAL_OFFSET_BELOW_TREBLE;
            for (start, end) in notation_pedal_spans(&pedal_events, window_start, window_end) {
                let x0 = geometry.x_for_beat(start);
                let x1 = geometry.x_for_beat(end);
                scene.stroke(
                    &bar_s,
                    Affine::IDENTITY,
                    rehearsal_color,
                    None,
                    &Line::new((x0, pedal_y), (x1, pedal_y)),
                );
                context.draw_text_glyphs(
                    scene,
                    &bounds,
                    "Ped.",
                    x0,
                    pedal_y - 12.0,
                    10.0,
                    themed(context.theme().text, 235),
                    None,
                );
                context.draw_text_glyphs(
                    scene,
                    &bounds,
                    "*",
                    x1 - 4.0,
                    pedal_y - 12.0,
                    10.0,
                    themed(context.theme().text, 235),
                    None,
                );
            }
        }
    
})()
