

/// One painted slur arc (batch 496): from the slur_start note to
/// the slur_end note that closed it, stem-opposite side like ties.
#[derive(Debug, Clone, PartialEq)]
struct NotationSlur {
    from: usize,
    to: usize,
    start: (f64, f64),
    control: (f64, f64),
    end: (f64, f64),
}

/// Pairs slur starts with the next slur end per (staff, voice)
/// in onset order (batch 496): a FIFO queue per line — the
/// earliest open start closes first; unclosed starts mint no arc
/// (declared). A note carrying both flags makes a one-note slur
/// over its own head. Grace notes participate like any note (a
/// grace slurring into its main is the common case).
fn notation_slurs(layout: &[NotationLayoutNote]) -> Vec<NotationSlur> {
    let mut out: Vec<NotationSlur> = Vec::new();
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
            let mut open: Vec<usize> = Vec::new();
            for index in order {
                if layout[index].slur_start {
                    open.push(index);
                }
                if layout[index].slur_end && !open.is_empty() {
                    // Earliest open start (queue head). For a
                    // same-note slur the push above just queued
                    // this very note, so the head is itself when
                    // no older start is pending.
                    let from = open.remove(0);
                    let a = &layout[from];
                    let b = &layout[index];
                    let side = if a.stem_up { 1.0 } else { -1.0 };
                    let (start, end) = if from == index {
                        ((a.x - 5.5, a.y + side * 9.0), (a.x + 5.5, a.y + side * 9.0))
                    } else {
                        ((a.x + 5.5, a.y + side * 4.0), (b.x - 5.5, b.y + side * 4.0))
                    };
                    let control = (
                        (start.0 + end.0) / 2.0,
                        (start.1 + end.1) / 2.0 + side * 7.0,
                    );
                    out.push(NotationSlur {
                        from,
                        to: index,
                        start,
                        control,
                        end,
                    });
                }
            }
        }
    }
    out
}

/// Strokes slur arcs (batch 496), clipped by the same x-range
/// hull test as ties (whole arc paints, canvas clips).
fn paint_notation_slurs(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    slurs: &[NotationSlur],
    x_min: f64,
    x_max: f64,
) {
    let note_color = themed(context.theme().text, 235);
    let stroke = Stroke::new(1.25);
    for slur in slurs {
        let lo = slur.start.0.min(slur.control.0).min(slur.end.0);
        let hi = slur.start.0.max(slur.control.0).max(slur.end.0);
        if hi <= x_min || lo >= x_max {
            continue;
        }
        let mut path = vello::kurbo::BezPath::new();
        path.move_to(slur.start);
        path.quad_to(slur.control, slur.end);
        scene.stroke(&stroke, Affine::IDENTITY, note_color, None, &path);
    }
}

/// Hairpin row center below a staff's bottom line (batch 498):
/// clear of the dynamic letters row (which starts at
/// [`NOTATION_DYNAMIC_OFFSET_BELOW_STAFF`] and paints ~11px text).
const NOTATION_HAIRPIN_OFFSET_BELOW_STAFF: f64 = 42.0;

/// Half opening of a fully open hairpin end, in px (batch 498).
const NOTATION_HAIRPIN_HALF_OPENING: f64 = 4.5;

/// One painted hairpin span (batch 498): from the start-role
/// note's head center to the end-role note's, on the staff's
/// dynamics row below the staff.
#[derive(Debug, Clone, PartialEq)]
struct NotationHairpin {
    from: usize,
    to: usize,
    crescendo: bool,
    x0: f64,
    x1: f64,
    center_y: f64,
}

/// Zero-origin geometry of one hairpin end (batch 498): pure so
/// the painter and tests share one definition. Crescendo opens
/// toward the end note; decrescendo toward the start note.
fn notation_hairpin_endpoints(
    hairpin: &NotationHairpin,
) -> ((f64, f64), (f64, f64), (f64, f64), (f64, f64)) {
    let open = NOTATION_HAIRPIN_HALF_OPENING;
    let cy = hairpin.center_y;
    if hairpin.crescendo {
        (
            (hairpin.x0, cy),
            (hairpin.x0, cy),
            (hairpin.x1, cy - open),
            (hairpin.x1, cy + open),
        )
    } else {
        (
            (hairpin.x0, cy - open),
            (hairpin.x0, cy + open),
            (hairpin.x1, cy),
            (hairpin.x1, cy),
        )
    }
}

/// Minimal per-note view for ottava span analysis (batch 502):
/// the pure pairing core shared by the render-note painter path
/// (spelling steps) and the pointer hit-test path (diatonic
/// steps from pitch — the two can disagree only for flat-spelled
/// notes at the staff split, declared).
#[derive(Debug, Clone, Copy)]
struct NotationOttavaInput {
    steps: i32,
    start_beat: f64,
    voice: u8,
    ottava: u8,
}

/// One paired ottava span (batch 502): indexes into the input
/// list, direction, and the staff the span was paired on
/// (unshifted steps rule).
#[derive(Debug, Clone, PartialEq)]
struct NotationOttavaSpan {
    from: usize,
    to: usize,
    above: bool,
    on_treble: bool,
    /// Octave magnitude (batch 600): 1 = 8va/8vb, 2 = 15ma/15mb.
    octaves: u8,
}

/// Pairs ottava starts with the next same-direction end per
/// (staff, voice) in onset order (batch 502): a FIFO queue per
/// direction; unclosed starts and unmatched ends mint no span
/// (declared). Returns the spans plus the per-input diatonic
/// step shift: every note from span start..=end in its line's
/// onset order shifts by one octave (-7 steps for 8va, +7 for
/// 8vb); overlapping spans add (declared).
fn notation_ottava_analysis(inputs: &[NotationOttavaInput]) -> (Vec<NotationOttavaSpan>, Vec<i32>) {
    let mut spans: Vec<NotationOttavaSpan> = Vec::new();
    let mut shifts = vec![0i32; inputs.len()];
    for on_treble in [true, false] {
        for voice in 0..=3u8 {
            let mut order: Vec<usize> = (0..inputs.len())
                .filter(|&index| {
                    (inputs[index].steps >= 2) == on_treble && inputs[index].voice == voice
                })
                .collect();
            order.sort_by(|&a, &b| {
                inputs[a]
                    .start_beat
                    .total_cmp(&inputs[b].start_beat)
                    .then_with(|| inputs[b].steps.cmp(&inputs[a].steps))
            });
            let mut open_above: Vec<(usize, u8)> = Vec::new();
            let mut open_below: Vec<(usize, u8)> = Vec::new();
            for (pos, &index) in order.iter().enumerate() {
                // Batch 600: codes 5/6 = 15ma (two octaves up),
                // 7/8 = 15mb; any above end closes the oldest
                // open above span (FIFO, declared).
                let queue = match inputs[index].ottava {
                    1 => {
                        open_above.push((pos, 1));
                        continue;
                    }
                    5 => {
                        open_above.push((pos, 2));
                        continue;
                    }
                    3 => {
                        open_below.push((pos, 1));
                        continue;
                    }
                    7 => {
                        open_below.push((pos, 2));
                        continue;
                    }
                    2 | 6 => &mut open_above,
                    4 | 8 => &mut open_below,
                    _ => continue,
                };
                if queue.is_empty() {
                    continue;
                }
                let (from_pos, octaves) = queue.remove(0);
                let above = matches!(inputs[index].ottava, 2 | 6);
                spans.push(NotationOttavaSpan {
                    from: order[from_pos],
                    to: index,
                    above,
                    on_treble,
                    octaves,
                });
                let delta = i32::from(octaves) * if above { -7 } else { 7 };
                for &spanned in &order[from_pos..=pos] {
                    shifts[spanned] += delta;
                }
            }
        }
    }
    (spans, shifts)
}

/// Applies ottava display displacement to render notes
/// (batch 502): spanned notes' steps shift by one octave and
/// their y is recomputed on the shifted staff position, before
/// layout grouping (relative chord/beam geometry is preserved;
/// groupings then follow the displayed steps — declared).
/// Returns the spans (indexes into `render_notes`, which layout
/// preserves) for the line painter.
fn apply_ottava_shifts(
    render_notes: &mut [NotationRenderNote],
    geometry: &NotationGeometry,
) -> Vec<NotationOttavaSpan> {
    let inputs: Vec<NotationOttavaInput> = render_notes
        .iter()
        .map(|note| NotationOttavaInput {
            steps: note.steps,
            start_beat: note.start_beat,
            voice: note.voice,
            ottava: note.ottava,
        })
        .collect();
    let (spans, shifts) = notation_ottava_analysis(&inputs);
    for (note, shift) in render_notes.iter_mut().zip(&shifts) {
        if *shift != 0 {
            note.steps += *shift;
            note.y = geometry.y_for_steps(note.steps);
        }
    }
    spans
}

/// Ottava line row (batch 502): 8va lines ride above their
/// staff, 8vb lines below it (conventional placement).
fn notation_ottava_line_y(above: bool, on_treble: bool, geometry: &NotationGeometry) -> f64 {
    let staff_top = if on_treble {
        geometry.treble_top
    } else {
        geometry.bass_top
    };
    let staff_bottom = staff_top + 4.0 * geometry.line_w;
    if above {
        staff_top - 16.0
    } else {
        staff_bottom + 16.0
    }
}

/// Strokes ottava spans with their `8va`/`8vb` labels
/// (batch 502), clipped by the same x-range test as hairpins.
fn paint_notation_ottava_spans(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    bounds: &CanvasBounds,
    geometry: &NotationGeometry,
    layout: &[NotationLayoutNote],
    spans: &[NotationOttavaSpan],
    x_min: f64,
    x_max: f64,
) {
    let note_color = themed(context.theme().text, 235);
    let stroke = Stroke::new(1.25);
    for span in spans {
        let (Some(a), Some(b)) = (layout.get(span.from), layout.get(span.to)) else {
            continue;
        };
        if b.x <= x_min || a.x >= x_max {
            continue;
        }
        let y = notation_ottava_line_y(span.above, span.on_treble, geometry);
        scene.stroke(
            &stroke,
            Affine::IDENTITY,
            note_color,
            None,
            &Line::new((a.x, y), (b.x, y)),
        );
        let label_y = if span.above { y - 15.0 } else { y + 6.0 };
        context.draw_text_glyphs(
            scene,
            bounds,
            match (span.above, span.octaves) {
                (true, 2) => "15ma",
                (false, 2) => "15mb",
                (true, _) => "8va",
                (false, _) => "8vb",
            },
            a.x.max(geometry.x0),
            label_y,
            9.0,
            themed(context.theme().text, 235),
            None,
        );
    }
}

/// Shift lookup for the pointer hit-tests (batch 502): the
/// ottava step shift computed for a global piano-note index,
/// or 0 when the note is unspanned.
fn ottava_shift_for(shifts: &[(usize, i32)], index: usize) -> i32 {
    shifts
        .iter()
        .find(|(i, _)| *i == index)
        .map(|(_, shift)| *shift)
        .unwrap_or(0)
}

/// Ottava shifts over the full piano-note list for one track
/// (batch 502): feeds the pointer hit-tests, which resolve
/// heads by displayed (shifted) steps. Steps here are diatonic
/// from pitch; the painter pairs on spelling steps (declared
/// in [`NotationOttavaInput`]).
fn ottava_shifts_for_piano_notes(notes: &[PianoNote], track_id: u32) -> Vec<(usize, i32)> {
    let mut inputs: Vec<NotationOttavaInput> = Vec::new();
    let mut indexes: Vec<usize> = Vec::new();
    for (index, note) in notes.iter().enumerate() {
        if note.track_id != track_id {
            continue;
        }
        indexes.push(index);
        inputs.push(NotationOttavaInput {
            steps: diatonic_steps(note.pitch),
            start_beat: f64::from(note.start_beat.max(0.0)),
            voice: note.voice.min(3),
            ottava: note.ottava,
        });
    }
    let (_, shifts) = notation_ottava_analysis(&inputs);
    indexes
        .into_iter()
        .zip(shifts)
        .filter(|(_, shift)| *shift != 0)
        .collect()
}

/// Pairs hairpin starts with the next same-direction end per
/// (staff, voice) in onset order (batch 498): a FIFO queue per
/// direction — the earliest open start closes first; unclosed
/// starts and unmatched ends mint no span (declared). An end at
/// the same x as its start (a chord tone) is consumed but paints
/// nothing (zero-width spans are skipped, like ties). Grace
/// notes participate like any note (like slurs).
fn notation_hairpins(
    layout: &[NotationLayoutNote],
    geometry: &NotationGeometry,
) -> Vec<NotationHairpin> {
    let mut out: Vec<NotationHairpin> = Vec::new();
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
            let staff_bottom = if on_treble {
                geometry.treble_bottom()
            } else {
                geometry.bass_top + 4.0 * geometry.line_w
            };
            let center_y = staff_bottom + NOTATION_HAIRPIN_OFFSET_BELOW_STAFF;
            let mut open_cresc: Vec<usize> = Vec::new();
            let mut open_decresc: Vec<usize> = Vec::new();
            for index in order {
                let queue = match layout[index].hairpin {
                    1 => {
                        open_cresc.push(index);
                        continue;
                    }
                    3 => {
                        open_decresc.push(index);
                        continue;
                    }
                    2 => &mut open_cresc,
                    4 => &mut open_decresc,
                    _ => continue,
                };
                if queue.is_empty() {
                    continue;
                }
                let from = queue.remove(0);
                let a = &layout[from];
                let b = &layout[index];
                if b.x <= a.x {
                    continue;
                }
                out.push(NotationHairpin {
                    from,
                    to: index,
                    crescendo: layout[index].hairpin == 2,
                    x0: a.x,
                    x1: b.x,
                    center_y,
                });
            }
        }
    }
    out
}

/// Strokes hairpin spans (batch 498): two straight lines per
/// span, clipped by the same x-range hull test as slurs (whole
/// span paints, canvas clips).
fn paint_notation_hairpins(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    hairpins: &[NotationHairpin],
    x_min: f64,
    x_max: f64,
) {
    let note_color = themed(context.theme().text, 235);
    let stroke = Stroke::new(1.25);
    for hairpin in hairpins {
        if hairpin.x1 <= x_min || hairpin.x0 >= x_max {
            continue;
        }
        let (start_top, start_bottom, end_top, end_bottom) = notation_hairpin_endpoints(hairpin);
        scene.stroke(
            &stroke,
            Affine::IDENTITY,
            note_color,
            None,
            &Line::new(start_top, end_top),
        );
        scene.stroke(
            &stroke,
            Affine::IDENTITY,
            note_color,
            None,
            &Line::new(start_bottom, end_bottom),
        );
    }
}

/// One painted glissando line (batch 517): straight from the
/// start note's head to the end note's head.
#[derive(Debug, Clone, PartialEq)]
struct NotationGlissando {
    from: usize,
    to: usize,
    start: (f64, f64),
    end: (f64, f64),
}

/// Pairs glissando starts with the next gliss end per
/// (staff, voice) in onset order (batch 517): a FIFO queue per
/// line like slurs; unclosed starts and unmatched ends mint no
/// line (declared). A same-note start+end pair is consumed but
/// paints nothing (a glissando needs two heads — declared).
/// Grace notes participate like any note.
fn notation_glissandos(layout: &[NotationLayoutNote]) -> Vec<NotationGlissando> {
    let mut out: Vec<NotationGlissando> = Vec::new();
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
            let mut open: Vec<usize> = Vec::new();
            for index in order {
                if layout[index].gliss_start {
                    open.push(index);
                }
                if layout[index].gliss_end && !open.is_empty() {
                    let from = open.remove(0);
                    if from == index {
                        continue;
                    }
                    let a = &layout[from];
                    let b = &layout[index];
                    if b.x <= a.x {
                        continue;
                    }
                    out.push(NotationGlissando {
                        from,
                        to: index,
                        start: (a.x + 5.5, a.y),
                        end: (b.x - 5.5, b.y),
                    });
                }
            }
        }
    }
    out
}

/// Strokes glissando lines (batch 517), clipped by the same
/// x-range hull test as slurs.
fn paint_notation_glissandos(
    scene: &mut vello::Scene,
    context: &CanvasContext,
    glissandos: &[NotationGlissando],
    x_min: f64,
    x_max: f64,
) {
    let note_color = themed(context.theme().text, 235);
    let stroke = Stroke::new(1.25);
    for gliss in glissandos {
        let lo = gliss.start.0.min(gliss.end.0);
        let hi = gliss.start.0.max(gliss.end.0);
        if hi <= x_min || lo >= x_max {
            continue;
        }
        scene.stroke(
            &stroke,
            Affine::IDENTITY,
            note_color,
            None,
            &Line::new(gliss.start, gliss.end),
        );
    }
}

/// Whether a note paints in the window `[window_start, window_end)`.
/// Declared semantics (round-19 window-edge correctness): a note with a
/// positive finite length paints when its half-open sounding interval
/// `[start, start + length)` intersects the window — so a note sounding
/// into the window from before its left edge still paints, its head
/// positioned offscreen-left by the window geometry
/// (`NotationGeometry::x_for_beat`); the painter already emits off-canvas
/// geometry for notes at the left edge (ledger lines/accidentals a few
/// px past `x0`) and vello/AmeUI clip it to the canvas, so an offscreen
/// head is the same safe class. A note ending exactly at the window
/// start, or starting exactly at its end, does not intersect. Degenerate
/// lengths (non-finite/non-positive) keep the legacy start-in-window
/// test, so a zero/NaN-length note inside the window still paints head
/// exactly as before this wave. Grouping (beams/ties) never uses this
/// predicate — it runs over the full list; this only gates painting (and
/// the pointer handler's visible set, so a sounding-into-window note hit
/// by its body span inside the window stays selectable).
fn notation_note_intersects_window(
    start_beat: f64,
    length_beats: f64,
    window_start: f64,
    window_end: f64,
) -> bool {
    if length_beats.is_finite() && length_beats > 0.0 {
        start_beat < window_end && start_beat + length_beats > window_start
    } else {
        start_beat >= window_start && start_beat < window_end
    }
}

/// Whether a tie curve's x-span (its Bezier hull: start/control/end)
/// intersects the canvas x-range `[x_min, x_max]`. Ties are grouped over
/// the full note list; the painter strokes only intersecting ties —
/// whole — and relies on the same canvas clipping as offscreen heads
/// for the portion outside (a tie entering the window from a head just
/// offscreen-left paints its in-window arc).
fn notation_tie_intersects_x_range(tie: &NotationTie, x_min: f64, x_max: f64) -> bool {
    let lo = tie.start.0.min(tie.control.0).min(tie.end.0);
    let hi = tie.start.0.max(tie.control.0).max(tie.end.0);
    hi > x_min && lo < x_max
}

fn notation_ties_in_x_range(ties: &[NotationTie], x_min: f64, x_max: f64) -> Vec<NotationTie> {
    ties.iter()
        .copied()
        .filter(|tie| notation_tie_intersects_x_range(tie, x_min, x_max))
        .collect()
}

/// Content-aware spacing knots (batch 597): `(beat, px offset
/// from the window's left edge)` covering `[window_start,
/// window_start + window_beats]`. Columns sit at note onsets
/// and measure starts (plus both window edges); each span's
/// width weight is `sqrt(shortest note duration starting in
/// the span)` (empty spans use `sqrt(span)`), normalized to
/// the canvas width — Gould-style spacing where dense spans
/// get relatively more room per beat than sparse ones.
/// Returns `None` (linear fallback) when no note starts inside
/// the window or the geometry is degenerate.
fn notation_spacing_knots(
    notes: &[(f64, f64)],
    measure_beats: &[f64],
    window_start: f64,
    window_beats: f64,
    width: f64,
) -> Option<Vec<(f64, f64)>> {
    if !window_start.is_finite()
        || !window_beats.is_finite()
        || window_beats <= 0.0
        || !width.is_finite()
        || width <= 0.0
    {
        return None;
    }
    let window_end = window_start + window_beats;
    let mut beats: Vec<f64> = vec![window_start, window_end];
    let mut any_onset = false;
    for &(start, length) in notes {
        if !start.is_finite() || !length.is_finite() || length <= 0.0 {
            continue;
        }
        if start >= window_start && start < window_end {
            any_onset = true;
            beats.push(start);
        }
    }
    if !any_onset {
        return None;
    }
    for &beat in measure_beats {
        if beat.is_finite() && beat > window_start && beat < window_end {
            beats.push(beat);
        }
    }
    beats.sort_by(f64::total_cmp);
    beats.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    let mut weights: Vec<f64> = Vec::with_capacity(beats.len() - 1);
    for pair in beats.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        let shortest = notes
            .iter()
            .filter(|&&(start, length)| {
                start.is_finite() && length.is_finite() && length > 0.0 && start >= lo && start < hi
            })
            .map(|&(_, length)| length)
            .fold(f64::INFINITY, f64::min);
        let basis = if shortest.is_finite() {
            shortest
        } else {
            hi - lo
        };
        weights.push(basis.max(1.0 / 960.0).sqrt());
    }
    let total: f64 = weights.iter().sum();
    if total <= 0.0 || !total.is_finite() {
        return None;
    }
    let mut knots: Vec<(f64, f64)> = Vec::with_capacity(beats.len());
    let mut offset = 0.0f64;
    knots.push((beats[0], 0.0));
    for (index, weight) in weights.iter().enumerate() {
        offset += width * weight / total;
        knots.push((beats[index + 1], offset));
    }
    Some(knots)
}

/// Px offset for `beat` on a spacing-knot ladder (piecewise
/// linear; end slopes extrapolate outside the covered range).
fn spacing_offset_at(knots: &[(f64, f64)], beat: f64) -> f64 {
    if knots.len() < 2 {
        return 0.0;
    }
    if beat <= knots[0].0 {
        let (b0, x0) = knots[0];
        let (b1, x1) = knots[1];
        let slope = if b1 > b0 { (x1 - x0) / (b1 - b0) } else { 0.0 };
        return x0 + (beat - b0) * slope;
    }
    for pair in knots.windows(2) {
        let ((b0, x0), (b1, x1)) = (pair[0], pair[1]);
        if beat <= b1 {
            if b1 <= b0 {
                return x1;
            }
            return x0 + (x1 - x0) * ((beat - b0) / (b1 - b0));
        }
    }
    let (b_last, x_last) = knots[knots.len() - 1];
    let (b_prev, x_prev) = knots[knots.len() - 2];
    let slope = if b_last > b_prev {
        (x_last - x_prev) / (b_last - b_prev)
    } else {
        0.0
    };
    x_last + (beat - b_last) * slope
}

/// Inverse of [`spacing_offset_at`]: beat at a px offset.
fn spacing_beat_at(knots: &[(f64, f64)], offset: f64) -> f64 {
    if knots.len() < 2 {
        return knots.first().map_or(0.0, |(beat, _)| *beat);
    }
    if offset <= knots[0].1 {
        let (b0, x0) = knots[0];
        let (b1, x1) = knots[1];
        let slope = if x1 > x0 { (b1 - b0) / (x1 - x0) } else { 0.0 };
        return b0 + (offset - x0) * slope;
    }
    for pair in knots.windows(2) {
        let ((b0, x0), (b1, x1)) = (pair[0], pair[1]);
        if offset <= x1 {
            if x1 <= x0 {
                return b1;
            }
            return b0 + (b1 - b0) * ((offset - x0) / (x1 - x0));
        }
    }
    let (b_last, x_last) = knots[knots.len() - 1];
    let (b_prev, x_prev) = knots[knots.len() - 2];
    let slope = if x_last > x_prev {
        (b_last - b_prev) / (x_last - x_prev)
    } else {
        0.0
    };
    b_last + (offset - x_last) * slope
}
