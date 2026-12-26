

/// Paints the flags of one unbeamed flagged note (see
/// [`notation_flag_outline`]) in the note color.
/// Paints one interior rest glyph (batch 460), fontless like the
/// rest of the notation painter: whole/half rests are filled
/// rectangles hanging from / sitting on a staff line, the quarter
/// rest is a squiggle polyline, and eighth-or-shorter rests are a
/// dot with a slashed stem (extra nubs per flag level). Dotted
/// gaps take augmentation dots right of the glyph.
fn paint_notation_rest(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    geometry: &NotationGeometry,
    rest: &NotationRest,
) {
    let s = geometry.line_w;
    let staff_top = if rest.on_treble {
        geometry.treble_top
    } else {
        geometry.bass_top
    };
    let middle_y = staff_top + 2.0 * s;
    let x = geometry.x_for_beat(rest.start_beat + rest.length_beats / 2.0);
    let note_color = themed(context.theme().text, 235);
    let stroke = Stroke::new(1.25);
    match notation_duration_class(rest.length_beats) {
        NotationDurationClass::Whole => {
            // Hangs from the second line from the top.
            let rect =
                vello::kurbo::Rect::new(x - 5.0, staff_top + s, x + 5.0, staff_top + s + 0.6 * s);
            scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &rect);
        }
        NotationDurationClass::Half => {
            // Sits on the middle line.
            let rect = vello::kurbo::Rect::new(x - 5.0, middle_y - 0.6 * s, x + 5.0, middle_y);
            scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &rect);
        }
        NotationDurationClass::Quarter => {
            // Squiggle: a short polyline zig-zag through the staff
            // middle (the fontless quarter-rest convention).
            let zigzag: [(f64, f64); 7] = [
                (-0.15, -1.15),
                (0.35, -0.8),
                (-0.25, -0.35),
                (0.3, 0.05),
                (-0.15, 0.4),
                (0.12, 0.8),
                (-0.05, 1.2),
            ];
            for pair in zigzag.windows(2) {
                let (ax, ay) = pair[0];
                let (bx, by) = pair[1];
                scene.stroke(
                    &stroke,
                    Affine::IDENTITY,
                    note_color,
                    None,
                    &Line::new(
                        (x + ax * s, middle_y + ay * s),
                        (x + bx * s, middle_y + by * s),
                    ),
                );
            }
        }
        class => {
            // Eighth-or-shorter: an elliptical dot with a slashed
            // stem; sixteenth/32nd add nubs down the stem.
            let nubs = match class {
                NotationDurationClass::Eighth => 1,
                NotationDurationClass::Sixteenth => 2,
                _ => 3,
            };
            for nub in 0..nubs {
                let cy = middle_y - 0.55 * s + nub as f64 * 0.62 * s;
                let dot = vello::kurbo::Ellipse::new(
                    (x - 0.12 * s + nub as f64 * 0.1 * s, cy),
                    vello::kurbo::Vec2::new(0.34 * s, 0.25 * s),
                    -0.4,
                );
                scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &dot);
            }
            scene.stroke(
                &stroke,
                Affine::IDENTITY,
                note_color,
                None,
                &Line::new(
                    (x + 0.18 * s, middle_y - 0.5 * s),
                    (x + 0.42 * s, middle_y + 0.95 * s),
                ),
            );
        }
    }
    // Augmentation dots (dotted rests), lifted into the space
    // above the middle line like note dots on a line.
    for dot_index in 0..notation_augmentation_dots(rest.length_beats) {
        let dot = vello::kurbo::Ellipse::new(
            (x + 9.0 + 7.0 * f64::from(dot_index), middle_y - s / 2.0),
            vello::kurbo::Vec2::new(1.8, 1.8),
            0.0,
        );
        scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &dot);
    }
}

fn paint_notation_flags(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    note: &NotationLayoutNote,
) {
    let note_color = themed(context.theme().text, 235);
    for flag_index in 0..note.flag_count() {
        let outline = notation_flag_outline(note.stem_x, note.stem_tip_y, note.stem_up, flag_index);
        let mut path = vello::kurbo::BezPath::new();
        if let Some(&first) = outline.first() {
            path.move_to(first);
            for point in &outline[1..] {
                path.line_to(*point);
            }
            path.close_path();
        }
        scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &path);
    }
}

/// Paints beam quads (primary + secondary + tertiary, already clipped
/// to the canvas x-range by the caller) as filled polygons; the
/// canvas curve/polygon primitives are `BezPath` line segments filled
/// exactly like the arrange canvas's diamonds/wedges.
fn paint_notation_beams(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    quads: &[NotationBeamQuad],
) {
    let note_color = themed(context.theme().text, 235);
    for quad in quads {
        let mut path = vello::kurbo::BezPath::new();
        path.move_to(quad.points[0]);
        for point in &quad.points[1..] {
            path.line_to(*point);
        }
        path.close_path();
        scene.fill(Fill::NonZero, Affine::IDENTITY, note_color, None, &path);
    }
}

/// Paints ties as stroked quadratic Beziers (`BezPath::quad_to` — the
/// kurbo curve primitive the other canvases reach via `BezPath`).
fn paint_notation_ties(scene: &mut vello::Scene, context: &CanvasContext, ties: &[NotationTie]) {
    let note_color = themed(context.theme().text, 235);
    let tie_stroke = Stroke::new(1.25);
    for tie in ties {
        let mut path = vello::kurbo::BezPath::new();
        path.move_to(tie.start);
        path.quad_to(tie.control, tie.end);
        scene.stroke(&tie_stroke, Affine::IDENTITY, note_color, None, &path);
    }
}

/// Paints a tuplet digit (batch 446) on the stem side of the run's
/// first member: just beyond the stem tip for stem-up (above),
/// below the tip for stem-down, centered on the stem x. Italic-ish
/// small numerals read as the conventional tuplet figure; the
/// digit is the member count (3/5/6).
/// Tuplet bracket span (batch 525): `(x0, x1, y)` from the
/// first member's stem to the last member's stem, 10px beyond
/// the extreme stem tip on the digit side. Pure so layout and
/// tests share one definition.
fn notation_tuplet_bracket(members: &[NotationLayoutNote]) -> Option<(f64, f64, f64)> {
    let (first, last) = (members.first()?, members.last()?);
    let y = if first.stem_up {
        members
            .iter()
            .map(|m| m.stem_tip_y)
            .fold(f64::INFINITY, f64::min)
            - 10.0
    } else {
        members
            .iter()
            .map(|m| m.stem_tip_y)
            .fold(f64::NEG_INFINITY, f64::max)
            + 10.0
    };
    Some((first.stem_x, last.stem_x, y))
}

/// Strokes one tuplet bracket (batch 525): the span line plus
/// 4px end hooks toward the heads. The digit paints after, so
/// it caps the line near the first stem.
fn paint_notation_tuplet_bracket(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    note: &NotationLayoutNote,
) {
    let Some((x0, x1, y)) = note.tuplet_bracket else {
        return;
    };
    let stroke = Stroke::new(1.0);
    let color = themed(context.theme().text, 235);
    let hook = if note.stem_up { 4.0 } else { -4.0 };
    scene.stroke(
        &stroke,
        Affine::IDENTITY,
        color,
        None,
        &Line::new((x0, y), (x1, y)),
    );
    scene.stroke(
        &stroke,
        Affine::IDENTITY,
        color,
        None,
        &Line::new((x0, y), (x0, y + hook)),
    );
    scene.stroke(
        &stroke,
        Affine::IDENTITY,
        color,
        None,
        &Line::new((x1, y), (x1, y + hook)),
    );
}

fn paint_notation_tuplet_label(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    note: &NotationLayoutNote,
) {
    let Some(label) = note.tuplet_label else {
        return;
    };
    let y = if note.stem_up {
        note.stem_tip_y - 6.0
    } else {
        note.stem_tip_y + 14.0
    };
    context.draw_text_glyphs(
        scene,
        bounds,
        &label.to_string(),
        note.stem_x - 3.0,
        y,
        11.0,
        themed(context.theme().text, 235),
        None,
    );
}

/// Paints one note's lyric (batch 449) under its staff, centered
/// on the head and elided to the note's sounding width (at least
/// [`NOTATION_LYRIC_MIN_WIDTH`]). Called after beams/ties so the
/// text caps every stem; color follows the note text at reduced
/// alpha so lyrics read as annotation, not as staff content.
/// Fermata geometry (batch 495): `(start, control, end, dot)`
/// for the arc+dot glyph opposite the stem — below the head
/// for stem-up notes, above for stem-down. Pure so the painter
/// and tests share one definition.
fn notation_fermata_geometry(
    x: f64,
    y: f64,
    stem_up: bool,
) -> ((f64, f64), (f64, f64), (f64, f64), (f64, f64)) {
    if stem_up {
        (
            (x - 5.5, y + 14.0),
            (x, y + 21.0),
            (x + 5.5, y + 14.0),
            (x, y + 16.5),
        )
    } else {
        (
            (x - 5.5, y - 14.0),
            (x, y - 21.0),
            (x + 5.5, y - 14.0),
            (x, y - 16.5),
        )
    }
}

/// Paints one fermata (batch 495): arc + filled dot opposite
/// the stem, clear of the head ellipse.
fn paint_notation_fermata(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    note: &NotationLayoutNote,
) {
    if !note.fermata {
        return;
    }
    let note_color = themed(context.theme().text, 235);
    let (start, control, end, dot) = notation_fermata_geometry(note.x, note.y, note.stem_up);
    let mut path = vello::kurbo::BezPath::new();
    path.move_to(start);
    path.quad_to(control, end);
    scene.stroke(
        &Stroke::new(1.25),
        Affine::IDENTITY,
        note_color,
        None,
        &path,
    );
    let dot_shape = vello::kurbo::Ellipse::new(dot, vello::kurbo::Vec2::new(1.8, 1.8), 0.0);
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        note_color,
        None,
        &dot_shape,
    );
}

/// Breath-mark geometry (batch 499): `(dot, tail_from,
/// tail_to)` for the comma glyph just right of the head column,
/// above the note's staff top — the conventional score position
/// (a phrase breath after this note), independent of head height
/// and stem direction. Pure so painter and tests share one
/// definition.
fn notation_breath_geometry(x: f64, staff_top: f64) -> ((f64, f64), (f64, f64), (f64, f64)) {
    let dot = (x + 10.0, staff_top - 13.0);
    (dot, (dot.0 - 0.5, dot.1 + 2.0), (dot.0 - 3.5, dot.1 + 6.0))
}

/// Paints one breath mark (batch 499): a filled comma dot with a
/// short tail stroke, above the staff at the note's column.
fn paint_notation_breath(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    geometry: &NotationGeometry,
    note: &NotationLayoutNote,
) {
    if !note.breath {
        return;
    }
    let note_color = themed(context.theme().text, 235);
    let staff_top = if note.steps >= 2 {
        geometry.treble_top
    } else {
        geometry.bass_top
    };
    let (dot, tail_from, tail_to) = notation_breath_geometry(note.x, staff_top);
    let dot_shape = vello::kurbo::Ellipse::new(dot, vello::kurbo::Vec2::new(1.9, 2.7), 0.0);
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        note_color,
        None,
        &dot_shape,
    );
    scene.stroke(
        &Stroke::new(1.25),
        Affine::IDENTITY,
        note_color,
        None,
        &Line::new(tail_from, tail_to),
    );
}

/// Ornament center (batch 511): opposite the stem like the
/// fermata, clear of the head ellipse. Pure so painter and
/// tests share one definition.
fn notation_ornament_center(x: f64, y: f64, stem_up: bool) -> (f64, f64) {
    if stem_up {
        (x, y + 17.0)
    } else {
        (x, y - 17.0)
    }
}

/// Turn/mordent stroke points relative to the ornament center
/// (batch 511): `(points, stroke_x)` — turn (2) is a sine S,
/// inverted turn (3) its mirror; mordent (4) is a zigzag with
/// a vertical stroke, inverted mordent (5) the bare zigzag.
/// Shake (6) is a short dense wiggle distinct from the trill
/// continuation line (batch 523): sine peaks alternating
/// ±3px every 1.5px across the ±6px width (~4 cycles over
/// 12px; declared v1 glyph for rapid alternation).
/// Schleifer (7) is a single rising diagonal (declared v1
/// glyph for a slide up to the next tone). Trill (1) paints
/// text instead (see painter).
fn notation_ornament_points(
    ornament: u8,
    cx: f64,
    cy: f64,
) -> (Vec<(f64, f64)>, Option<((f64, f64), (f64, f64))>) {
    match ornament {
        2 => (
            vec![
                (cx - 6.0, cy),
                (cx - 3.0, cy - 4.0),
                (cx, cy),
                (cx + 3.0, cy + 4.0),
                (cx + 6.0, cy),
            ],
            None,
        ),
        3 => (
            vec![
                (cx - 6.0, cy),
                (cx - 3.0, cy + 4.0),
                (cx, cy),
                (cx + 3.0, cy - 4.0),
                (cx + 6.0, cy),
            ],
            None,
        ),
        4 => (
            vec![
                (cx - 6.0, cy + 1.0),
                (cx - 3.0, cy - 3.0),
                (cx, cy + 2.0),
                (cx + 3.0, cy - 3.0),
                (cx + 6.0, cy + 1.0),
            ],
            Some(((cx, cy - 4.0), (cx, cy + 3.0))),
        ),
        5 => (
            vec![
                (cx - 6.0, cy + 1.0),
                (cx - 3.0, cy - 3.0),
                (cx, cy + 2.0),
                (cx + 3.0, cy - 3.0),
                (cx + 6.0, cy + 1.0),
            ],
            None,
        ),
        6 => (
            vec![
                (cx - 6.0, cy - 3.0),
                (cx - 4.5, cy + 3.0),
                (cx - 3.0, cy - 3.0),
                (cx - 1.5, cy + 3.0),
                (cx, cy - 3.0),
                (cx + 1.5, cy + 3.0),
                (cx + 3.0, cy - 3.0),
                (cx + 4.5, cy + 3.0),
                (cx + 6.0, cy - 3.0),
            ],
            None,
        ),
        7 => (vec![(cx - 6.0, cy + 4.0), (cx + 6.0, cy - 4.0)], None),
        _ => (Vec::new(), None),
    }
}

/// Paints one ornament mark (batch 511): trill as text, the
/// turn/mordent family plus shake (6) and schleifer (7) as
/// strokes, opposite the stem.
fn paint_notation_ornament(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    note: &NotationLayoutNote,
) {
    if note.ornament == 0 || note.ornament > 7 {
        return;
    }
    let note_color = themed(context.theme().text, 235);
    let (cx, cy) = notation_ornament_center(note.x, note.y, note.stem_up);
    if note.ornament == 1 {
        context.draw_text_glyphs(
            scene,
            bounds,
            "tr",
            cx - 6.0,
            cy - 5.0,
            11.0,
            themed(context.theme().text, 235),
            None,
        );
        return;
    }
    let (points, stroke) = notation_ornament_points(note.ornament, cx, cy);
    if points.len() >= 2 {
        let mut path = vello::kurbo::BezPath::new();
        path.move_to(points[0]);
        for point in &points[1..] {
            path.line_to(*point);
        }
        scene.stroke(
            &Stroke::new(1.25),
            Affine::IDENTITY,
            note_color,
            None,
            &path,
        );
    }
    if let Some((from, to)) = stroke {
        scene.stroke(
            &Stroke::new(1.25),
            Affine::IDENTITY,
            note_color,
            None,
            &Line::new(from, to),
        );
    }
}

/// One arpeggio span (batch 514): the wavy line's x and head
/// extent for one flagged chord group.
#[derive(Debug, Clone, PartialEq)]
struct NotationArpeggioSpan {
    x: f64,
    top: f64,
    bottom: f64,
}

/// Groups flagged layout notes into arpeggio spans (batch 514):
/// same (staff, voice) onset groups (grace excluded, like chord
/// onsets) where ANY member carries the mark; the span covers
/// every member head. A lone flagged note paints a minimal
/// span padded to ±6px around its head (declared).
fn notation_arpeggio_spans(layout: &[NotationLayoutNote]) -> Vec<NotationArpeggioSpan> {
    let mut out: Vec<NotationArpeggioSpan> = Vec::new();
    for on_treble in [true, false] {
        for voice in 0..=3u8 {
            let mut order: Vec<usize> = (0..layout.len())
                .filter(|&index| {
                    (layout[index].steps >= 2) == on_treble
                        && layout[index].voice == voice
                        && !layout[index].grace
                })
                .collect();
            order.sort_by(|&a, &b| {
                layout[a]
                    .start_beat
                    .total_cmp(&layout[b].start_beat)
                    .then_with(|| layout[b].steps.cmp(&layout[a].steps))
            });
            let mut i = 0;
            while i < order.len() {
                let first = order[i];
                if !layout[first].start_beat.is_finite() {
                    i += 1;
                    continue;
                }
                let mut members = vec![first];
                let mut j = i + 1;
                while j < order.len() {
                    let cur = order[j];
                    if !layout[cur].start_beat.is_finite()
                        || (layout[cur].start_beat - layout[first].start_beat).abs() > 1.0e-6
                    {
                        break;
                    }
                    members.push(cur);
                    j += 1;
                }
                if members.iter().any(|&m| layout[m].arpeggio) {
                    let x = members
                        .iter()
                        .map(|&m| layout[m].x)
                        .fold(f64::INFINITY, f64::min)
                        - 11.0;
                    let mut top = members
                        .iter()
                        .map(|&m| layout[m].y)
                        .fold(f64::INFINITY, f64::min);
                    let mut bottom = members
                        .iter()
                        .map(|&m| layout[m].y)
                        .fold(f64::NEG_INFINITY, f64::max);
                    if bottom - top < 12.0 {
                        let mid = (top + bottom) / 2.0;
                        top = mid - 6.0;
                        bottom = mid + 6.0;
                    }
                    out.push(NotationArpeggioSpan { x, top, bottom });
                }
                i = j;
            }
        }
    }
    out
}

/// Wavy-line points for one arpeggio span (batch 514): x
/// alternates ±3px every 4px of descent (pure so painter and
/// tests share one definition).
fn notation_arpeggio_points(span: &NotationArpeggioSpan) -> Vec<(f64, f64)> {
    let mut points = Vec::new();
    let mut y = span.top;
    let mut flip = false;
    while y < span.bottom {
        points.push((span.x + if flip { 3.0 } else { -3.0 }, y));
        flip = !flip;
        y += 4.0;
    }
    points.push((span.x, span.bottom));
    points
}

/// Strokes arpeggio spans (batch 514) after the heads so the
/// wiggle caps them.
fn paint_notation_arpeggios(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    spans: &[NotationArpeggioSpan],
) {
    let note_color = themed(context.theme().text, 235);
    let stroke = Stroke::new(1.25);
    for span in spans {
        let points = notation_arpeggio_points(span);
        if points.len() < 2 {
            continue;
        }
        let mut path = vello::kurbo::BezPath::new();
        path.move_to(points[0]);
        for point in &points[1..] {
            path.line_to(*point);
        }
        scene.stroke(&stroke, Affine::IDENTITY, note_color, None, &path);
    }
}

/// Tremolo slash segments across a stem (batch 516): `count`
/// diagonal strokes centered on the stem midpoint between
/// head and tip, spaced 5px apart along the stem. Pure so
/// painter and tests share one definition.
fn notation_tremolo_slashes(
    stem_x: f64,
    head_y: f64,
    stem_tip_y: f64,
    count: u8,
) -> Vec<((f64, f64), (f64, f64))> {
    let mid = (head_y + stem_tip_y) / 2.0;
    let n = i32::from(count.min(3));
    (0..n)
        .map(|i| {
            let offset =
                (i32::from(i) - (n - 1) / 2) as f64 * 5.0 - if n % 2 == 0 { 2.5 } else { 0.0 };
            let y = mid + offset;
            ((stem_x - 4.0, y + 3.0), (stem_x + 4.0, y - 3.0))
        })
        .collect()
}

/// Strokes tremolo slashes (batch 516) on stem-owning notes
/// only (shared chord tones paint no second stem — declared).
fn paint_notation_tremolos(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    layout: &[NotationLayoutNote],
) {
    let note_color = themed(context.theme().text, 235);
    let stroke = Stroke::new(1.25);
    for note in layout {
        if note.tremolo == 0 || note.tremolo > 3 || note.chord_stem_shared.is_some() {
            continue;
        }
        for (from, to) in
            notation_tremolo_slashes(note.stem_x, note.y, note.stem_tip_y, note.tremolo)
        {
            scene.stroke(
                &stroke,
                Affine::IDENTITY,
                note_color,
                None,
                &Line::new(from, to),
            );
        }
    }
}

/// One trill continuation span (batch 523): from the trill
/// note to the next onset in its line.
#[derive(Debug, Clone, PartialEq)]
struct NotationTrillLine {
    from: usize,
    to: usize,
    y: f64,
}

/// Pairs each trill-marked note with the next onset in its
/// (staff, voice) line (batch 523): the continuation line runs
/// from the trill head to that next head at the ornament row.
/// A trill with no following onset paints its mark only
/// (declared). Grace notes participate like any note.
fn notation_trill_lines(layout: &[NotationLayoutNote]) -> Vec<NotationTrillLine> {
    let mut out: Vec<NotationTrillLine> = Vec::new();
    for on_treble in [true, false] {
        for voice in 0..=3u8 {
            let mut order: Vec<usize> = (0..layout.len())
                .filter(|&index| {
                    (layout[index].steps >= 2) == on_treble && layout[index].voice == voice
                })
                .collect();
            order.sort_by(|&a, &b| {
                layout[a]
                    .start_beat
                    .total_cmp(&layout[b].start_beat)
                    .then_with(|| layout[b].steps.cmp(&layout[a].steps))
            });
            for (pos, &index) in order.iter().enumerate() {
                if layout[index].ornament != 1 {
                    continue;
                }
                let Some(&next) = order.get(pos + 1) else {
                    continue;
                };
                let a = &layout[index];
                let y = notation_ornament_center(a.x, a.y, a.stem_up).1;
                out.push(NotationTrillLine {
                    from: index,
                    to: next,
                    y,
                });
            }
        }
    }
    out
}

/// Wavy points for one trill continuation (batch 523): from
/// just right of the trill glyph to the next head's left
/// edge, alternating ±2px every 6px. Pure so painter and
/// tests share one definition.
fn notation_trill_line_points(x0: f64, x1: f64, y: f64) -> Vec<(f64, f64)> {
    let mut points = Vec::new();
    let mut x = x0;
    let mut flip = false;
    while x < x1 {
        points.push((x, y + if flip { 2.0 } else { -2.0 }));
        flip = !flip;
        x += 6.0;
    }
    points.push((x1, y));
    points
}

/// Strokes trill continuation lines (batch 523) after the
/// ornament marks so the wiggle caps the glyph row.
fn paint_notation_trill_lines(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    layout: &[NotationLayoutNote],
    lines: &[NotationTrillLine],
) {
    let note_color = themed(context.theme().text, 235);
    let stroke = Stroke::new(1.25);
    for line in lines {
        let (Some(a), Some(b)) = (layout.get(line.from), layout.get(line.to)) else {
            continue;
        };
        let points = notation_trill_line_points(a.x + 9.0, b.x - 5.5, line.y);
        if points.len() < 2 {
            continue;
        }
        let mut path = vello::kurbo::BezPath::new();
        path.move_to(points[0]);
        for point in &points[1..] {
            path.line_to(*point);
        }
        scene.stroke(&stroke, Affine::IDENTITY, note_color, None, &path);
    }
}
