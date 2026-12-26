

/// Signature glyphs for one staff, in signature order. Placement is
/// the standard engraving: each next accidental a fifth below the
/// previous (sharps) resp. a fourth above (flats), wrapped by an
/// octave to stay inside the staff, which lands on these fixed steps
/// per staff (treble steps run 2..=10, bass -10..=-2 — see
/// `NotationGeometry::y_for_steps`).
/// Mid-window key-signature reprints (batch 488; placement
/// improved batch 508; off-bar changes batch 509): timeline
/// events strictly inside `(window_start, window_end)` whose
/// glyph run fits before the next note onset after the event.
/// Bar-aligned changes reprint at the barline; mid-bar changes
/// reprint at their beat preceded by naturals cancelling the
/// previous signature (all of it — declared simplification).
/// When a notehead sits exactly on the event beat, the run
/// shifts right past that head (batch 508) instead of skipping
/// outright; runs still too crowded after the shift skip
/// (declared). Returns `(beat, new_signature, prev_signature,
/// run_start_x)` quadruples in event order. Pure so placement
/// policy is testable without a scene.
fn notation_signature_reprints(
    events: &[hirari_core_bridge::project_contracts::KeySignatureEventContract],
    note_starts: &[f64],
    window_start: f64,
    window_end: f64,
    x0: f64,
    px_per_beat: f64,
    fallback: KeySignatureContract,
) -> Vec<(f64, KeySignatureContract, KeySignatureContract, f64)> {
    if !window_start.is_finite()
        || !window_end.is_finite()
        || !px_per_beat.is_finite()
        || px_per_beat <= 0.0
    {
        return Vec::new();
    }
    let x_for_beat = |beat: f64| x0 + (beat - window_start) * px_per_beat;
    let mut sorted_starts: Vec<f64> = note_starts
        .iter()
        .copied()
        .filter(|beat| beat.is_finite())
        .collect();
    sorted_starts.sort_by(f64::total_cmp);
    let mut out: Vec<(f64, KeySignatureContract, KeySignatureContract, f64)> = Vec::new();
    for (index, event) in events.iter().enumerate() {
        let beat = event.beat;
        if !beat.is_finite() || beat <= window_start + 1.0e-6 || beat >= window_end {
            continue;
        }
        let signature = event.signature();
        // Prevailing signature just before this event: the last
        // earlier timeline event, else the fallback single key.
        let prev = events[..index]
            .iter()
            .rev()
            .find(|earlier| earlier.beat < beat - 1.0e-6)
            .map(|earlier| earlier.signature())
            .unwrap_or(fallback);
        if signature == prev {
            continue;
        }
        let new_count = notation_signature_glyphs(signature, true).len();
        let prev_count = notation_signature_glyphs(prev, true).len();
        let glyph_count = prev_count + new_count;
        if glyph_count == 0 {
            continue;
        }
        let bar_x = x_for_beat(beat);
        let next_onset_x = sorted_starts
            .iter()
            .copied()
            .find(|start| *start > beat + 1.0e-6)
            .map(|start| x_for_beat(start))
            .unwrap_or(f64::INFINITY);
        // Batch 508: a head exactly on the event beat pushes
        // the run right by the head width instead of skipping.
        let mut run_start_x = bar_x + 6.0;
        if sorted_starts
            .iter()
            .any(|start| (start - beat).abs() <= 1.0e-6)
        {
            run_start_x = run_start_x.max(bar_x + 12.0);
        }
        if run_start_x + 8.0 * glyph_count as f64 > next_onset_x {
            continue;
        }
        out.push((beat, signature, prev, run_start_x));
    }
    out
}

fn notation_signature_glyphs(
    signature: KeySignatureContract,
    treble: bool,
) -> Vec<NotationSignatureGlyph> {
    const TREBLE_SHARP_STEPS: [i32; 7] = [10, 7, 4, 8, 5, 2, 6];
    const TREBLE_FLAT_STEPS: [i32; 7] = [6, 9, 5, 8, 4, 7, 10];
    const BASS_SHARP_STEPS: [i32; 7] = [-4, -7, -10, -6, -9, -5, -8];
    const BASS_FLAT_STEPS: [i32; 7] = [-8, -5, -2, -6, -3, -7, -4];
    let (sharp_steps, flat_steps) = if treble {
        (&TREBLE_SHARP_STEPS, &TREBLE_FLAT_STEPS)
    } else {
        (&BASS_SHARP_STEPS, &BASS_FLAT_STEPS)
    };
    if signature.fifths > 0 {
        sharp_steps[..signature.sharp_count() as usize]
            .iter()
            .map(|&steps| NotationSignatureGlyph {
                steps,
                symbol: NotationAccidental::Sharp.symbol(),
            })
            .collect()
    } else {
        flat_steps[..signature.flat_count() as usize]
            .iter()
            .map(|&steps| NotationSignatureGlyph {
                steps,
                symbol: NotationAccidental::Flat.symbol(),
            })
            .collect()
    }
}

/// How one note paints under a key signature: the staff row of its
/// spelled letter and the accidental glyph for it (`None` when the
/// pitch is diatonic to the signature, so in-key notes show no
/// accidental). Pure builder shared by the painter so tests can pin
/// the spelling without a scene.
#[derive(Debug, Clone, Copy, PartialEq)]
struct NotationNoteSpelling {
    steps: i32,
    accidental: Option<&'static str>,
    /// Full chromatic alteration of the spelled letter (batch 487).
    alter: i8,
    /// The signature's own alteration for that letter (batch 487):
    /// courtesy-accidental detection compares against it.
    key_alter: i8,
}

fn notation_note_spelling(pitch: u8, signature: KeySignatureContract) -> NotationNoteSpelling {
    let spelling = signature.spelling(pitch);
    NotationNoteSpelling {
        steps: spelling.diatonic_step,
        accidental: spelling.accidental.map(NotationAccidental::symbol),
        alter: spelling.alter,
        key_alter: signature.key_alteration(spelling.letter),
    }
}

// ---------------------------------------------------------------------------
// Notation rendering v1 layout: pure geometry over the note durations the
// model already carries (`PianoNote.length_beats`, parsed from the engine
// MIDI mirror — durations are real model data here, never derived from
// onset gaps). Everything in this section is scene-free so the geometry
// tests below can pin it without a canvas: duration classes, filled/hollow
// heads, ledger-line steps, stem direction, beam grouping + flat beam
// quads, flag outlines and tie curves. The painter further down only
// turns these layouts into vello strokes/fills.
//
// Declared v1 cuts (documented at the painter too): a beam "voice group" is same-track + same-staff + same voice (batch 453: PianoNote.voice, 0 = v1) +
// temporally consecutive eighth-or-shorter notes; chords (several
// pitches at one onset) beam as single-stem events since batch 450;
// beams slant with the head heights since batch 444 and break at
// barlines; grace notes (batch 456) paint small/slashed and never
// beam, chord or tuplet; per-voice rests paint since batch 460
// (leading/trailing bar-bounded since batch 463);
// ties join
// same-pitch notes whose end/start abut within tolerance. Beam/tie
// grouping is computed over the FULL track note list (never truncated to
// the visible window, so a run crossing a window edge keeps its true
// group direction/tips); the painter then clips beam quads to the canvas
// x-range and paints only heads/ties intersecting the window (see
// `notation_note_intersects_window`); grace notes are not
// rendered specially. Tuplets (batch 446) resolve to their nominal
// class and paint a count digit; triplet-ish lengths no longer read
// as their binary floor.
// ---------------------------------------------------------------------------

/// Painted notehead radius in px (the shipped head size, named now that
/// stems/beams/ties share it).
const NOTATION_HEAD_RADIUS: f64 = 4.5;
/// Nominal stem length in px, as shipped.
const NOTATION_STEM_LENGTH: f64 = 22.0;
/// Grace-note head scale (batch 456): ornament heads paint at
/// roughly two-thirds size (and always filled) with a slash
/// through the stem, the standard grace-note convention.
const NOTATION_GRACE_HEAD_SCALE: f64 = 0.66;
/// Cue-note head scale (batch 518): reminder heads paint at
/// roughly three-quarter size (filled/hollow still follows
/// the duration class, unlike grace).
const NOTATION_CUE_HEAD_SCALE: f64 = 0.78;

/// Harmonic diamond head points (batch 519): rhombus around
/// the head center at the note's head scale, taller than wide
/// like the ellipse it replaces. Pure so painter and tests
/// share one definition.
fn notation_harmonic_head_points(x: f64, y: f64, scale: f64) -> [(f64, f64); 4] {
    let rx = NOTATION_HEAD_RADIUS * 0.72 * scale;
    let ry = NOTATION_HEAD_RADIUS * 1.18 * scale;
    [(x, y - ry), (x + rx, y), (x, y + ry), (x - rx, y)]
}

/// Painted head scale for a note's authorship flags
/// (batch 518): grace wins over cue when both are set
/// (declared). Pure so painter and tests share one definition.
fn notation_head_scale(grace: bool, cue: bool) -> f64 {
    if grace {
        NOTATION_GRACE_HEAD_SCALE
    } else if cue {
        NOTATION_CUE_HEAD_SCALE
    } else {
        1.0
    }
}

/// The diagonal slash through a grace note's stem (batch 456):
/// a short stroke crossing the stem a quarter of the way from
/// the tip toward the head. Pure geometry so the painter and
/// tests share one definition.
fn notation_grace_slash(stem_x: f64, head_y: f64, stem_tip_y: f64) -> ((f64, f64), (f64, f64)) {
    let center_y = stem_tip_y + (head_y - stem_tip_y) * 0.25;
    (
        (stem_x - 3.0, center_y + 3.0),
        (stem_x + 3.0, center_y - 3.0),
    )
}
/// Beam thickness in px.
const NOTATION_BEAM_THICKNESS: f64 = 4.0;
/// Secondary (sixteenth) beam offset from the primary beam, toward the
/// heads, in px.
const NOTATION_BEAM_SECONDARY_OFFSET: f64 = 7.0;
/// Tertiary (32nd) beam offset from the secondary beam, toward the
/// heads, in px: the third quad's tip sits 4px below (toward the heads
/// from) the secondary tip — flush with the secondary quad's trailing
/// edge at the shared 4px beam thickness.
const NOTATION_BEAM_TERTIARY_OFFSET: f64 = 4.0;
/// Width of a secondary/tertiary beam stub left by an isolated
/// sixteenth/32nd between longer beamed notes, in px.
const NOTATION_BEAM_STUB_WIDTH: f64 = 8.0;
/// Maximum beam slope in px per px of horizontal span (batch 444,
/// slanted beams): the slant a group's head-height span would need
/// is clamped to this ratio, then the flat-tip min-stem guarantee is
/// re-applied at each end.
const NOTATION_BEAM_MAX_SLOPE: f64 = 0.25;
/// Along-stem spacing of stacked flags (16th/32nd), in px.
const NOTATION_FLAG_SPACING: f64 = 7.0;
/// Vertical gap between a staff's bottom line and its lyric row
/// (batch 449), in px.
const NOTATION_LYRIC_GAP_BELOW_STAFF: f64 = 8.0;
/// Minimum lyric paint width in px (batch 449): even a vanishingly
/// short note still gets a readable one-word cell.
const NOTATION_LYRIC_MIN_WIDTH: f64 = 24.0;
/// Pedal-row offset below the treble staff (batch 524), in px:
/// clear of the hairpin row (+42) in the inter-staff gap.
const NOTATION_PEDAL_OFFSET_BELOW_TREBLE: f64 = 64.0;

/// Dynamic-row offset below a staff's bottom line (batch 467), in
/// px: clear of the lyric row (which starts at
/// [`NOTATION_LYRIC_GAP_BELOW_STAFF`]).
const NOTATION_DYNAMIC_OFFSET_BELOW_STAFF: f64 = 24.0;

/// Dynamic level for a MIDI velocity (batch 467): the nearest
/// standard marking by midpoint thresholds between the core's
/// exact-velocity table (`DYNAMIC_VELOCITIES` in musicxml.rs:
/// pppp 8, ppp 20, pp 36, p 52, mp 68, mf 84, f 100, ff 114,
/// fff 124, ffff 127). Accent markings (sf/sfz/fp) have no
/// velocity-only signal and never paint. Pure so layout runs
/// and tests share one definition.
fn notation_dynamic_for_velocity(velocity: u8) -> &'static str {
    match velocity {
        0..=13 => "pppp",
        14..=27 => "ppp",
        28..=43 => "pp",
        44..=59 => "p",
        60..=75 => "mp",
        76..=91 => "mf",
        92..=106 => "f",
        107..=118 => "ff",
        119..=125 => "fff",
        _ => "ffff",
    }
}
/// Onset/end abutment tolerance in beats for beams and ties, also the
/// duration-class snap tolerance below. MIDI lengths arrive via a
/// samples<->beats round trip, so exact equality would miss real
/// adjacencies (and a nominal quarter can land a hair under 1.0 beat);
/// 0.01 beat is far below a 32nd (0.125) yet far above conversion noise.
const NOTATION_JOIN_TOLERANCE_BEATS: f64 = 0.01;

/// Duration class of a note length, by binary thresholds applied to the
/// snapped length (see [`notation_snapped_length_beats`]). A length
/// between classes outside the snap tolerance (a dotted value) takes
/// the *shorter* class: 0.75 is a dotted eighth (Eighth), 1.5 a dotted
/// quarter (Quarter) — the dot is painted separately (see
/// [`notation_is_dotted`]). Non-finite/non-positive lengths degrade to
/// Quarter: filled, stemmed, unflagged — a degenerate note still paints
/// as a head instead of vanishing or flagging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotationDurationClass {
    Whole,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
}

/// `length_beats` snapped to a duration-class boundary when within
/// [`NOTATION_JOIN_TOLERANCE_BEATS`] of one (the thresholds in
/// [`notation_duration_class`]): a length a hair below a threshold
/// counts as that class (snap up — the samples round trip lands a
/// nominal quarter at e.g. 0.9999927 beats at 127 BPM/48 kHz, which
/// bare `>=` would misclass as a flagged eighth), and a length a hair
/// above snaps down to the same boundary. Dotted lengths (1.5x a class
/// base) are at least 0.0625 beats from every boundary, so they never
/// snap; assessing dotted on the snapped length means a snapped
/// length reads at ratio exactly 1.0 and never also as dotted.
/// Non-finite/non-positive lengths pass through unchanged for the
/// callers' existing degrade handling.
fn notation_snapped_length_beats(length_beats: f64) -> f64 {
    if !length_beats.is_finite() || length_beats <= 0.0 {
        return length_beats;
    }
    for boundary in [4.0, 2.0, 1.0, 0.5, 0.25] {
        // Directional form of |length - boundary| <= tolerance: the
        // additions keep decimal-exact tolerance edges (0.99 vs 1.0)
        // inside, where the rounded difference lands a hair outside.
        if length_beats + NOTATION_JOIN_TOLERANCE_BEATS >= boundary
            && length_beats - NOTATION_JOIN_TOLERANCE_BEATS <= boundary
        {
            return boundary;
        }
    }
    length_beats
}

/// Class base length in beats (whole = 4 beats in 4/4 terms).
fn notation_class_base(class: NotationDurationClass) -> f64 {
    match class {
        NotationDurationClass::Whole => 4.0,
        NotationDurationClass::Half => 2.0,
        NotationDurationClass::Quarter => 1.0,
        NotationDurationClass::Eighth => 0.5,
        NotationDurationClass::Sixteenth => 0.25,
        NotationDurationClass::ThirtySecond => 0.125,
    }
}

/// Nominal (written) length of a tuplet member: `n` equal members
/// squeezed into `m` nominal units sound `m/n` x the written length
/// (triplet eighths: 3 in the time of 2 eighths = 1 beat, each
/// sounding 1/3 beat). Returns `(class, nominal_length)` when the
/// length matches a standard monotonic tuplet within tolerance:
/// triplet `2/3` (3, 6, 12...), quintuplet `4/5`, sextuplet `4/6`
/// applied to a binary class base — the only shapes the painter
/// claims. Quintuplet/sextuplet detection is by exact actual/nominal
/// ratio, never by count alone.
fn notation_tuplet_nominal(length_beats: f64) -> Option<(NotationDurationClass, f64)> {
    if !length_beats.is_finite() || length_beats <= 0.0 {
        return None;
    }
    const SHAPES: [(f64, f64); 3] = [(2.0, 3.0), (4.0, 5.0), (4.0, 6.0)];
    // Collect every match and keep the SMALLEST count: 1/6 beat is
    // both sextuplet-sixteenths (0.25*4/6) and triplet-sixteenths at
    // the next base up... no — 0.25*2/3 = 1/6 exactly too, so the
    // same value matches two (base, shape) pairs; the smaller base
    // (ThirtySecond triplet 32nds would be 1/12 — not a match) leaves
    // Sixteenth sextuplet as the smallest-base match. Ties break
    // toward the smallest base, then the largest count.
    let mut best: Option<(NotationDurationClass, f64, f64)> = None;
    for class in [
        NotationDurationClass::ThirtySecond,
        NotationDurationClass::Sixteenth,
        NotationDurationClass::Eighth,
        NotationDurationClass::Quarter,
        NotationDurationClass::Half,
        NotationDurationClass::Whole,
    ] {
        let base = notation_class_base(class);
        for (m, n) in SHAPES {
            let nominal = base;
            let actual = nominal * m / n;
            if (length_beats - actual).abs() <= NOTATION_JOIN_TOLERANCE_BEATS.max(0.02 * actual) {
                let better = match best {
                    None => true,
                    Some((_, best_base, best_n)) => n < best_n || (n == best_n && base < best_base),
                };
                if better {
                    best = Some((class, nominal, n));
                }
            }
        }
    }
    best.map(|(class, nominal, _)| (class, nominal))
}

fn notation_is_tuplet_length(length_beats: f64) -> bool {
    notation_tuplet_nominal(length_beats).is_some()
}

fn notation_duration_class(length_beats: f64) -> NotationDurationClass {
    if !length_beats.is_finite() || length_beats <= 0.0 {
        return NotationDurationClass::Quarter;
    }
    let length_beats = notation_snapped_length_beats(length_beats);
    // Batch 446: tuplet lengths resolve to their NOMINAL class
    // first (triplet eighths sounding 1/3 beat paint as eighths,
    // never as the shorter binary class the threshold ladder would
    // give). Ratio-exact shapes only — ordinary lengths never match.
    if let Some((class, _)) = notation_tuplet_nominal(length_beats) {
        return class;
    }
    if length_beats >= 4.0 {
        NotationDurationClass::Whole
    } else if length_beats >= 2.0 {
        NotationDurationClass::Half
    } else if length_beats >= 1.0 {
        NotationDurationClass::Quarter
    } else if length_beats >= 0.5 {
        NotationDurationClass::Eighth
    } else if length_beats >= 0.25 {
        NotationDurationClass::Sixteenth
    } else {
        NotationDurationClass::ThirtySecond
    }
}

/// Filled heads for quarter and shorter, hollow for half and whole. (The
/// pre-v1 painter filled only `< 1` beat, which hollowed quarters; the
/// class boundary at half = 2 beats is the standard rule.)
fn notation_head_filled(length_beats: f64) -> bool {
    !matches!(
        notation_duration_class(length_beats),
        NotationDurationClass::Whole | NotationDurationClass::Half
    )
}

/// Flags on an unbeamed stem: eighth 1, sixteenth 2, 32nd 3, longer 0.
fn notation_flag_count(length_beats: f64) -> u8 {
    match notation_duration_class(length_beats) {
        NotationDurationClass::Eighth => 1,
        NotationDurationClass::Sixteenth => 2,
        NotationDurationClass::ThirtySecond => 3,
        _ => 0,
    }
}

/// Whether the length is (within conversion tolerance) 1.5x its class
/// base — a dotted note. Double-dotted (1.75x) lengths ARE dotted
/// under this test? No: this predicate stays single-dot semantics
/// (ratio ≈1.5); double dots are counted by
/// [`notation_augmentation_dots`] (batch 445). Assessed on the snapped
/// length (see [`notation_snapped_length_beats`]): a length snapped
/// to a class boundary is ratio 1.0, never dotted, and dotted lengths
/// themselves never snap.
fn notation_is_dotted(length_beats: f64) -> bool {
    notation_augmentation_dots(length_beats) == 1
}

/// Number of augmentation dots for a length (batch 445): 1 for a
/// single-dotted length (ratio ≈1.5), 2 for a double-dotted length
/// (ratio ≈1.75), 0 otherwise. Same tolerance (0.03 of ratio) and
/// snapped-length assessment as [`notation_is_dotted`] historically
/// used; double-dotted wins over single when both could match (they
/// cannot overlap: 1.5 and 1.75 are 0.25 apart). The duration CLASS
/// of a double-dotted length stays its base class (e.g. 1.75 beats
/// paints as a quarter head with two dots), exactly like the
/// single-dot case.
fn notation_augmentation_dots(length_beats: f64) -> u8 {
    let length_beats = notation_snapped_length_beats(length_beats);
    // Tuplet lengths never carry dots (batch 446).
    if notation_is_tuplet_length(length_beats) {
        return 0;
    }
    let base = notation_class_base(notation_duration_class(length_beats));
    if !length_beats.is_finite() {
        return 0;
    }
    let ratio = length_beats / base;
    if (ratio - 1.75).abs() < 0.03 {
        2
    } else if (ratio - 1.5).abs() < 0.03 {
        1
    } else {
        0
    }
}

/// Stem direction by the shipped middle-line rule, preserved exactly so
/// existing scores do not flip: treble (steps >= 2) stems up below the
/// middle line (step 6, B4) and down on/above it; bass stems up on/above
/// its middle line (step -6, D3) and down below it. Notes in the gap
/// resolve through the bass side (steps 0/1 -> up), as painted before.
/// Voice stem forcing (batch 453): odd voices (1/3, stored 0/2) stem
/// UP, even voices (2/4, stored 1/3) stem DOWN — the standard
/// multi-voice convention. Voice 1 (stored 0) returns `None` so the
/// shipped middle-line rule keeps deciding single-voice scores
/// byte-identically; stored values above 3 sanitize to voice 1.
fn notation_voice_forces_stem_up(voice: u8) -> Option<bool> {
    match voice {
        0 => None,
        1 => Some(false),
        2 => Some(true),
        3 => Some(false),
        _ => None,
    }
}

fn notation_stem_up_for_steps(steps: i32) -> bool {
    if steps >= 2 {
        steps < 6
    } else {
        steps >= -6
    }
}

/// Middle-line step of the staff a spelled step rides (6 treble, -6 bass).
fn notation_middle_step(steps: i32) -> i32 {
    if steps >= 2 {
        6
    } else {
        -6
    }
}

/// Ledger-line diatonic steps for a spelled step: the even steps just
/// beyond each staff, exactly as the shipped painter looped them —
/// treble: 12, 14, ... up to the note and 0, -2, ... down to it; bass:
/// 0, 2, ... and -12, -14, ... Staff-internal steps (treble 2..=10,
/// bass -10..=-2) and the spaces just outside (treble 11, bass -11 is
/// E2's line... see tests) yield only the lines actually crossed.
fn notation_ledger_line_steps(steps: i32) -> Vec<i32> {
    let on_treble = steps >= 2;
    let mut lines = Vec::new();
    let mut line_step = if on_treble { 12 } else { 0 };
    while line_step <= steps {
        lines.push(line_step);
        line_step += 2;
    }
    let mut line_step = if on_treble { 0 } else { -12 };
    while line_step >= steps {
        lines.push(line_step);
        line_step -= 2;
    }
    lines
}

/// One note as the painter sees it before layout: spelled pitch row,
/// onset/length from the model, and canvas position from the geometry.
#[derive(Debug, Clone, PartialEq)]
struct NotationRenderNote {
    pitch: u8,
    steps: i32,
    accidental: Option<&'static str>,
    start_beat: f64,
    length_beats: f64,
    x: f64,
    y: f64,
    /// Authoring lyric, trimmed for paint (batch 449); `None` when
    /// the note carries no printable lyric. Owned because lyrics
    /// are text, unlike the copied scalar fields above.
    lyric: Option<String>,
    /// Notation voice (batch 453), 0 = voice 1.
    voice: u8,
    /// Grace (ornament) flag (batch 456): paints small/slashed
    /// and never beams, chords or tuplets.
    grace: bool,
    /// MIDI velocity (batch 467): drives the dynamic marking
    /// run detection in layout.
    velocity: u8,
    /// Per-note stem override (batch 479): `None` follows the
    /// voice/middle-line rules.
    stem_up: Option<bool>,
    /// Expression-map articulation name (batch 482): `Some` only
    /// when the note's articulation id resolves in the track's
    /// expression map.
    articulation_mark: Option<String>,
    /// Chromatic alteration of the spelled letter (batch 487).
    alter: i8,
    /// Signature alteration for that letter (batch 487).
    key_alter: i8,
    /// Fermata (hold) mark (batch 495).
    fermata: bool,
    /// Volta ending role (batch 566): 0 none, 1 first, 2 second.
    volta: u8,
    /// Slur phrase start/end (batch 496).
    slur_start: bool,
    slur_end: bool,
    /// Hairpin span role (batch 498): 0 none, 1/2 crescendo
    /// start/end, 3/4 decrescendo start/end.
    hairpin: u8,
    /// Breath mark (batch 499).
    breath: bool,
    /// Ottava span role (batch 502): 0 none, 1/2 = 8va
    /// start/end, 3/4 = 8vb start/end.
    ottava: u8,
    /// Ornament mark (batch 511): 0 none, 1 trill, 2 turn,
    /// 3 inverted turn, 4 mordent, 5 inverted mordent.
    ornament: u8,
    /// Arpeggio mark (batch 514).
    arpeggio: bool,
    /// Tremolo slash count (batch 516): 0 none, 1..=3 slashes.
    tremolo: u8,
    /// Glissando span start/end (batch 517).
    gliss_start: bool,
    gliss_end: bool,
    /// Cue note (batch 518): smaller head.
    cue: bool,
    /// Harmonic diamond head (batch 519).
    harmonic: bool,
    /// Fingering digit (batch 522): 0 none, 1..=5 the finger.
    fingering: u8,
    /// Laissez-vibrer mark (batch 526).
    let_ring: bool,
    /// Slash notehead (batch 531).
    slash_head: bool,
    /// String number (batch 532): 0 none, 1..=6 circled digit.
    string_number: u8,
    /// Parenthesized note (batch 533).
    parenthesized: bool,
}

/// Articulation name for one note (batch 482): the trimmed
/// expression-map entry name for `articulation_id`, or `None`
/// for id 0 / unknown ids / blank names. Pure so the painter
/// and tests share one definition.
fn notation_articulation_mark(
    entries: &[hirari_core_bridge::project_contracts::ExpressionMapEntry],
    articulation_id: u8,
) -> Option<String> {
    if articulation_id == 0 {
        return None;
    }
    entries
        .iter()
        .find(|entry| entry.articulation_id == articulation_id)
        .map(|entry| entry.name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

/// Printable lyric for paint (batch 449): trims authoring
/// whitespace and newlines at the edges, keeps interior text
/// as-is (the canvas elides to the note width at paint time), and
/// rejects control characters the text metrics cannot show.
/// Pure so the painter and tests share one definition.
fn notation_lyric_for_paint(lyric: &str) -> Option<String> {
    let trimmed = lyric.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Lyric baseline offset below a notehead (batch 449), in px from
/// the head center y: far enough under the staff the note rides
/// on that ledger lines and stems never cross the text. Treble
/// lyrics sit below the treble staff; bass lyrics below the bass
/// staff. Pure geometry helper for the painter and tests.
fn notation_lyric_offset_y(geometry: &NotationGeometry, steps: i32) -> f64 {
    if steps >= 2 {
        geometry.treble_bottom() + NOTATION_LYRIC_GAP_BELOW_STAFF - geometry.y_for_steps(steps)
    } else {
        geometry.bass_top + 4.0 * geometry.line_w + NOTATION_LYRIC_GAP_BELOW_STAFF
            - geometry.y_for_steps(steps)
    }
}
