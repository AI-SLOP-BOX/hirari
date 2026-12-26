

/// Fingering digit position (batch 522): centered on the
/// head column, farther opposite the stem than the ornament
/// row (±26px vs ±17px) so both marks can coexist. Pure so
/// painter and tests share one definition.
fn notation_fingering_position(x: f64, y: f64, stem_up: bool) -> (f64, f64) {
    if stem_up {
        (x, y + 26.0)
    } else {
        (x, y - 26.0)
    }
}

/// Paints one fingering digit (batch 522) beyond the ornament
/// row, opposite the stem.
fn paint_notation_fingering(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    note: &NotationLayoutNote,
) {
    if note.fingering == 0 || note.fingering > 5 {
        return;
    }
    let (cx, cy) = notation_fingering_position(note.x, note.y, note.stem_up);
    context.draw_text_glyphs(
        scene,
        bounds,
        &note.fingering.to_string(),
        cx - 3.0,
        cy - 5.0,
        11.0,
        themed(context.theme().text, 235),
        None,
    );
}

/// Laissez-vibrer arc geometry (batch 526): `(start,
/// control, end)` for the open arc opposite the stem — below
/// the head for stem-up notes, above for stem-down (the
/// fermata side, closer and without the dot). Pure so painter
/// and tests share one definition.
fn notation_let_ring_geometry(
    x: f64,
    y: f64,
    stem_up: bool,
) -> ((f64, f64), (f64, f64), (f64, f64)) {
    if stem_up {
        ((x - 5.5, y + 11.0), (x, y + 17.0), (x + 5.5, y + 11.0))
    } else {
        ((x - 5.5, y - 11.0), (x, y - 17.0), (x + 5.5, y - 11.0))
    }
}

/// Paints one laissez-vibrer arc (batch 526).
fn paint_notation_let_ring(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    note: &NotationLayoutNote,
) {
    if !note.let_ring {
        return;
    }
    let (start, control, end) = notation_let_ring_geometry(note.x, note.y, note.stem_up);
    let mut path = vello::kurbo::BezPath::new();
    path.move_to(start);
    path.quad_to(control, end);
    scene.stroke(
        &Stroke::new(1.25),
        Affine::IDENTITY,
        themed(context.theme().text, 235),
        None,
        &path,
    );
}

/// String-number position (batch 532): centered on the head
/// column, farther opposite the stem than the fingering row
/// (±35px vs ±26px) so all three annotation rows can coexist.
/// Pure so painter and tests share one definition.
fn notation_string_position(x: f64, y: f64, stem_up: bool) -> (f64, f64) {
    if stem_up {
        (x, y + 35.0)
    } else {
        (x, y - 35.0)
    }
}

/// Paints one string number (batch 532): circled digit
/// opposite the stem beyond the fingering row.
fn paint_notation_string_number(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    note: &NotationLayoutNote,
) {
    if note.string_number == 0 || note.string_number > 6 {
        return;
    }
    let (cx, cy) = notation_string_position(note.x, note.y, note.stem_up);
    let color = themed(context.theme().text, 235);
    let circle = vello::kurbo::Ellipse::new((cx, cy), vello::kurbo::Vec2::new(6.5, 6.5), 0.0);
    scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, color, None, &circle);
    context.draw_text_glyphs(
        scene,
        bounds,
        &note.string_number.to_string(),
        cx - 3.0,
        cy - 5.0,
        10.0,
        themed(context.theme().text, 235),
        None,
    );
}

/// Paints one articulation name (batch 482) beyond the stem
/// tip, centered on the stem — clear of the tuplet digit row,
/// which sits closer to the tip.
/// Conventional articulation glyph for a standard expression
/// map entry name (batch 510): exact case-insensitive match on
/// the trimmed name. Names outside this table keep painting as
/// text (declared) — articulation names are free-form authoring.
fn notation_articulation_glyph(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "staccato" => Some("\u{2022}"),
        "staccatissimo" => Some("\u{00b7}"),
        "accent" => Some(">"),
        "marcato" => Some("^"),
        "tenuto" => Some("-"),
        // Batch 527: string bowing and hand position marks.
        "down-bow" | "downbow" => Some("\u{2293}"),
        "up-bow" | "upbow" => Some("\u{2294}"),
        "open" => Some("\u{25cb}"),
        "closed" | "stopped" => Some("+"),
        _ => None,
    }
}

fn paint_notation_articulation(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    note: &NotationLayoutNote,
) {
    let Some(mark) = &note.articulation_mark else {
        return;
    };
    if mark.is_empty() {
        return;
    }
    let y = if note.stem_up {
        note.stem_tip_y - 16.0
    } else {
        note.stem_tip_y + 6.0
    };
    // Batch 510: standard articulations paint as glyphs at a
    // larger size; free-form names keep the batch-482 text paint.
    let (text, size): (&str, f32) = match notation_articulation_glyph(mark) {
        Some(glyph) => (glyph, 16.0),
        None => (mark.as_str(), 10.0),
    };
    context.draw_text_glyphs_in_rect(
        scene,
        bounds,
        text,
        // Clamp to the canvas left edge (the dynamics-row
        // precedent) so beat-0 marks are not clipped offscreen.
        (note.stem_x - 32.0).max(f64::from(bounds.x)),
        y,
        64.0,
        f64::from(size),
        size,
        themed(context.theme().text, 220),
        None,
        ame_ui::app::CanvasTextVAlign::Top,
    );
}

/// Paints one dynamic marking (batch 467) under its staff,
/// centered on the notehead, on its own row below the lyric row.
fn paint_notation_dynamic(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    geometry: &NotationGeometry,
    note: &NotationLayoutNote,
) {
    let Some(marking) = note.dynamic else {
        return;
    };
    let staff_bottom = if note.steps >= 2 {
        geometry.treble_bottom()
    } else {
        geometry.bass_top + 4.0 * geometry.line_w
    };
    let y = staff_bottom + NOTATION_DYNAMIC_OFFSET_BELOW_STAFF;
    // Clamp to the canvas left edge so a beat-0 marking is not
    // half-clipped offscreen.
    let x = (note.x - 20.0).max(geometry.x0);
    context.draw_text_glyphs_in_rect(
        scene,
        bounds,
        marking,
        x,
        y,
        40.0,
        11.0,
        11.0,
        themed(context.theme().text, 235),
        None,
        ame_ui::app::CanvasTextVAlign::Top,
    );
}

fn paint_notation_lyric(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    geometry: &NotationGeometry,
    note: &NotationLayoutNote,
) {
    let Some(lyric) = &note.lyric else {
        return;
    };
    if lyric.is_empty() {
        return;
    }
    let width = ((note.length_beats * geometry.px_per_beat).max(NOTATION_LYRIC_MIN_WIDTH)).max(1.0);
    let y = note.y + notation_lyric_offset_y(geometry, note.steps);
    context.draw_text_glyphs_in_rect(
        scene,
        bounds,
        lyric,
        note.x - width / 2.0,
        y,
        width,
        11.0,
        10.0,
        themed(context.theme().text, 190),
        None,
        ame_ui::app::CanvasTextVAlign::Top,
    );
}

/// Paints one laid-out note's ledger lines, head (filled/hollow by
/// duration class, augmentation dot for dotted lengths), stem to its
/// assigned tip, spelled accidental (none for in-key pitches) and the
/// selection frame. Flags/beams/ties paint separately afterwards so
/// they cap the stem tips instead of hiding under later heads.
#[allow(clippy::too_many_arguments)]
fn paint_notation_note_model(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    geometry: &NotationGeometry,
    note: &NotationLayoutNote,
    selected: bool,
    hovered: bool,
) {
    let line_w = geometry.line_w;
    // Batch 598: displaced heads shift to the opposite side of
    // the stem (left when stems rise, right when they fall) by
    // one head width; the stem itself keeps the chord column.
    let head_scale = notation_head_scale(note.grace, note.cue);
    let x = note.x
        + if note.head_displaced {
            let direction = if note.stem_up { -1.0 } else { 1.0 };
            direction * NOTATION_HEAD_RADIUS * 1.44 * head_scale
        } else {
            0.0
        };
    let y = note.y;
    let steps = note.steps;
    let on_treble = steps >= 2;
    let staff_color = themed(context.theme().surface_border, 200);
    // Ledger lines on the even diatonic steps beyond the note's staff
    // (pure step list from `notation_ledger_line_steps`; the y uses the
    // note's own staff branch, as the shipped loop did).
    let ledger = Stroke::new(1.25);
    for line_step in notation_ledger_line_steps(steps) {
        let line_y = if on_treble {
            geometry.treble_top + (10.0 - line_step as f64) * (line_w / 2.0)
        } else {
            geometry.bass_top + (-2.0 - line_step as f64) * (line_w / 2.0)
        };
        scene.stroke(
            &ledger,
            Affine::IDENTITY,
            staff_color,
            None,
            &Line::new((x - 6.0, line_y), (x + 6.0, line_y)),
        );
    }
    // Notehead: filled for quarter-and-shorter, hollow for half/whole;
    // whole notes drop the stem entirely.
    let whole = matches!(
        notation_duration_class(note.length_beats),
        NotationDurationClass::Whole
    );
    // Grace notes (batch 456) always paint a small filled head,
    // whatever their authored length class.
    let filled = note.grace || notation_head_filled(note.length_beats);
    let note_color = themed(context.theme().text, 235);
    let staff_background = themed(context.theme().background, 255);
    let note_stroke = Stroke::new(1.0);
    let head_scale = notation_head_scale(note.grace, note.cue);
    // Batch 531: slash heads paint one diagonal stroke (the
    // rhythmic-notation head); batch 519 harmonic diamonds
    // win when both marks are set (declared).
    if note.slash_head && !note.harmonic {
        let hw = NOTATION_HEAD_RADIUS * 0.72 * head_scale;
        let hh = NOTATION_HEAD_RADIUS * head_scale * 0.7;
        scene.stroke(
            &Stroke::new(1.6),
            Affine::IDENTITY,
            note_color,
            None,
            &Line::new((x - hw, y + hh), (x + hw, y - hh)),
        );
    } else if note.harmonic {
        let points = notation_harmonic_head_points(x, y, head_scale);
        let mut diamond = vello::kurbo::BezPath::new();
        diamond.move_to(points[0]);
        for point in &points[1..] {
            diamond.line_to(*point);
        }
        diamond.close_path();
        if filled {
            scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &diamond);
        } else {
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                staff_background,
                None,
                &diamond,
            );
            scene.stroke(&note_stroke, Affine::IDENTITY, note_color, None, &diamond);
        }
    } else {
        let ellipse = vello::kurbo::Ellipse::new(
            (x, y),
            vello::kurbo::Vec2::new(
                NOTATION_HEAD_RADIUS * 0.72 * head_scale,
                NOTATION_HEAD_RADIUS * head_scale,
            ),
            0.0,
        );
        if filled {
            scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &ellipse);
        } else {
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                staff_background,
                None,
                &ellipse,
            );
            scene.stroke(&note_stroke, Affine::IDENTITY, note_color, None, &ellipse);
        }
    }
    // Batch 533: parentheses around parenthesized heads.
    if note.parenthesized {
        context.draw_text_glyphs(
            scene,
            bounds,
            "(",
            x - 11.0,
            y - 8.0,
            15.0,
            note_color,
            None,
        );
        context.draw_text_glyphs(scene, bounds, ")", x + 7.0, y - 8.0, 15.0, note_color, None);
    }
    // Batch 450: a shared chord tone paints no stem line of its own
    // (the owner's single stem covers the chord); whole notes have
    // no stem at all.
    if !whole && note.chord_stem_shared.is_none() {
        scene.stroke(
            &note_stroke,
            Affine::IDENTITY,
            note_color,
            None,
            &Line::new((note.stem_x, y), (note.stem_x, note.stem_tip_y)),
        );
        // Grace slash through the stem (batch 456).
        if note.grace {
            let (from, to) = notation_grace_slash(note.stem_x, y, note.stem_tip_y);
            scene.stroke(
                &note_stroke,
                Affine::IDENTITY,
                note_color,
                None,
                &Line::new(from, to),
            );
        }
    }
    // Augmentation dots for dotted/double-dotted lengths (batch 445),
    // right of the head; on a line note (even steps on both staves)
    // they lift into the space above. A second dot sits 7px further
    // right at the same height.
    for dot_index in 0..notation_augmentation_dots(note.length_beats) {
        let dot_y = if steps % 2 == 0 { y - line_w / 2.0 } else { y };
        let dot = vello::kurbo::Ellipse::new(
            (x + 9.0 + 7.0 * f64::from(dot_index), dot_y),
            vello::kurbo::Vec2::new(1.8, 1.8),
            0.0,
        );
        scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &dot);
    }
    // Accidental spelled under the key signature (`#`/`b`/natural, or
    // nothing for an in-key pitch). Display-only: the stored pitch was
    // already chromatic before paint.
    if let Some(symbol) = note.accidental {
        // Batch 530: courtesy accidentals parenthesize (wider
        // text shifts left to keep the glyph clear of the head).
        let (text, dx) = if note.accidental_parenthesized {
            (format!("({symbol})"), 16.0)
        } else {
            (symbol.to_owned(), 12.0)
        };
        context.draw_text_glyphs(
            scene,
            bounds,
            &text,
            x - dx - note.accidental_stagger,
            y - 4.0,
            11.0,
            context.theme().text,
            None,
        );
    }
    if selected {
        scene.stroke(
            &Stroke::new(1.5),
            Affine::IDENTITY,
            themed(context.theme().text, 255),
            None,
            &RoundedRect::new(x - 7.0, y - 6.0, x + 7.0, y + 6.0, 3.0),
        );
    } else if hovered {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().accent, 48),
            None,
            &RoundedRect::new(x - 8.0, y - 7.0, x + 8.0, y + 7.0, 4.0),
        );
        scene.stroke(
            &Stroke::new(1.2),
            Affine::IDENTITY,
            themed(context.theme().accent, 190),
            None,
            &RoundedRect::new(x - 7.0, y - 6.0, x + 7.0, y + 6.0, 3.0),
        );
    }
}

/// Paints one ungrouped notation note (head, stem by the individual
/// rule, flags when eighth-or-shorter) at the given pitch and start.
/// Used for the transient single-note paints — the copy-drag ghost and
/// the add-drag preview — which have no neighbours to beam or tie to.
#[allow(clippy::too_many_arguments)]
fn paint_notation_note(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    geometry: &NotationGeometry,
    key_signature: KeySignatureContract,
    pitch: u8,
    start_beat: f64,
    length_beats: f64,
    selected: bool,
    hovered: bool,
) {
    let spelling = notation_note_spelling(pitch, key_signature);
    let render = NotationRenderNote {
        pitch,
        steps: spelling.steps,
        accidental: spelling.accidental,
        start_beat,
        length_beats,
        x: geometry.x_for_beat(start_beat),
        y: geometry.y_for_steps(spelling.steps),
        lyric: None,
        voice: 0,
        grace: false,
        velocity: 100,
        stem_up: None,
        articulation_mark: None,
        alter: spelling.alter,
        key_alter: spelling.key_alter,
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
    };
    let (layout, _) = notation_layout_notes(std::slice::from_ref(&render), &[], &[]);
    let note = &layout[0];
    paint_notation_note_model(scene, context, bounds, geometry, note, selected, hovered);
    if !note.beamed {
        paint_notation_flags(scene, context, note);
    }
}

/// Page starts for the all-pages PDF (batch 542; bar-aligned
/// in batch 546): beat 0, then each next start one span later
/// snapped BACK to the bar at-or-before that nominal offset
/// (so a page never starts mid-bar; the overlap repeats at
/// most one bar of music — declared). Without a measure map
/// the plain span multiples stand. Progress is guaranteed
/// even for bars longer than the span. Capped at
/// [`NOTATION_PDF_MAX_PAGES`]. Pure so paging is pinned.
fn notation_pdf_page_starts(
    end_beat: f64,
    span_beats: f64,
    measure_starts: &[MeasureStart],
) -> Vec<f64> {
    let span = sanitize_notation_window_beats(span_beats);
    let mut starts = vec![0.0];
    while starts.len() < NOTATION_PDF_MAX_PAGES {
        let last = *starts.last().unwrap();
        let nominal = last + span;
        if !(nominal.is_finite() && end_beat.is_finite() && nominal < end_beat) {
            break;
        }
        let snapped = if measure_starts.is_empty() {
            nominal
        } else {
            bar_start_at_or_before(nominal, measure_starts)
        };
        starts.push(if snapped > last { snapped } else { nominal });
    }
    starts
}
