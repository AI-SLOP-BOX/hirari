

/// A render note with its stem assigned: direction (individual or beam
/// group), the stem-tip y every member of a beam group shares (flat
/// beam), and whether a beam claims this stem (suppressing its flags).
#[derive(Debug, Clone, PartialEq)]
struct NotationLayoutNote {
    pitch: u8,
    steps: i32,
    accidental: Option<&'static str>,
    /// Courtesy accidentals parenthesize (batch 530).
    accidental_parenthesized: bool,
    /// Chord-accidental stagger (batch 536): extra leftward
    /// shift in px so simultaneous accidentals on nearby steps
    /// do not overprint.
    accidental_stagger: f64,
    start_beat: f64,
    length_beats: f64,
    x: f64,
    y: f64,
    stem_up: bool,
    stem_x: f64,
    stem_tip_y: f64,
    beamed: bool,
    /// Tuplet digit to paint at this note (batch 446): `Some` only on
    /// the run's first (leftmost) member.
    tuplet_label: Option<u32>,
    /// Tuplet bracket span (batch 525): `(x0, x1, y)` on the
    /// run's first member only.
    tuplet_bracket: Option<(f64, f64, f64)>,
    /// Lyric to paint under this note (batch 449), already trimmed;
    /// `None` paints nothing.
    lyric: Option<String>,
    /// Second-displacement (batch 598): this head paints on the
    /// opposite side of the stem from its chord column.
    head_displaced: bool,
    /// Chord stem sharing (batch 450): `Some` when this note is a
    /// flagged chord tone whose stem is owned by the chord's single
    /// shared stem (the chord-tone paint skips its own stem line;
    /// the owner note paints it). `None` = owns its stem (or has
    /// none, e.g. whole notes / unbeamed singles).
    chord_stem_shared: Option<usize>,
    /// Notation voice (batch 453), 0 = voice 1.
    voice: u8,
    /// Grace (ornament) flag (batch 456).
    grace: bool,
    /// MIDI velocity (batch 467).
    velocity: u8,
    /// Dynamic marking to paint at this note (batch 467):
    /// `Some` only on the first note of each per-staff run of
    /// equal dynamic level.
    dynamic: Option<&'static str>,
    /// Expression-map articulation name (batch 482).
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

impl NotationLayoutNote {
    fn flag_count(&self) -> u8 {
        notation_flag_count(self.length_beats)
    }
}

fn notation_stem_x(x: f64, stem_up: bool) -> f64 {
    // Up-stem rides the head's right edge, down-stem the left (shipped
    // 0.7-radius offset, at the ellipse edge).
    if stem_up {
        x + NOTATION_HEAD_RADIUS * 0.7
    } else {
        x - NOTATION_HEAD_RADIUS * 0.7
    }
}

/// Beam group stem direction: the note farthest from the staff middle
/// line decides (above -> down, below -> up); a symmetric group or one
/// parked on the middle line falls back to the individual rule for its
/// first note — the standard single-voice convention, stated here
/// because the per-note rule alone cannot beam mixed-direction runs.
fn notation_beam_group_stem_up(group_steps: &[i32]) -> bool {
    let Some(&first) = group_steps.first() else {
        return true;
    };
    let middle = notation_middle_step(first);
    let above = group_steps
        .iter()
        .map(|&steps| steps - middle)
        .filter(|distance| *distance > 0)
        .max()
        .unwrap_or(0);
    let below = group_steps
        .iter()
        .map(|&steps| middle - steps)
        .filter(|distance| *distance > 0)
        .max()
        .unwrap_or(0);
    if above > below {
        false
    } else if below > above {
        true
    } else {
        notation_stem_up_for_steps(first)
    }
}

/// Beam-group stem direction with authorship precedence
/// (batch 507): the FIRST member's explicit `stem_up`
/// override wins for the whole group (it speaks for the beam,
/// mirroring the chord-owner rule of batch 489), then the
/// voice force, then the farthest-from-middle group rule.
/// Overrides on later members do not flip the group (declared).
fn notation_beam_group_stem_up_for(notes: &[NotationRenderNote], group: &[usize]) -> bool {
    let Some(&first) = group.first() else {
        return true;
    };
    if let Some(override_up) = notes[first].stem_up {
        return override_up;
    }
    if let Some(forced) = notation_voice_forces_stem_up(notes[first].voice) {
        return forced;
    }
    let group_steps: Vec<i32> = group.iter().map(|&index| notes[index].steps).collect();
    notation_beam_group_stem_up(&group_steps)
}

/// One detected tuplet (batch 446): `count` abutting equal-length
/// members on one staff whose sounding length matches a standard
/// monotonic shape (`2/3`, `4/5`, `4/6` — see
/// [`notation_tuplet_nominal`]). `label` is the printed number
/// (the count: 3, 5, or 6). Detection is by exact ratio, never by
/// count alone, and runs are maximal abutting runs per staff.
#[derive(Debug, Clone, PartialEq)]
struct NotationTuplet {
    label: u32,
    stem_up: bool,
    /// Member indexes in onset order (batch 525, for the
    /// bracket span; the first entry is the digit's note).
    members: Vec<usize>,
}

/// All `(nominal class, label)` a length could be (batch 446):
/// ambiguous lengths (1/6 beat = sextuplet sixteenths AND triplet
/// sixteenths at the next base) return several candidates; the run
/// length at detection time disambiguates. Ordered smallest base
/// first, then smallest count.
fn notation_tuplet_candidates(length_beats: f64) -> Vec<(NotationDurationClass, u32)> {
    if !length_beats.is_finite() || length_beats <= 0.0 {
        return Vec::new();
    }
    const SHAPES: [(f64, f64); 3] = [(2.0, 3.0), (4.0, 5.0), (4.0, 6.0)];
    let mut out: Vec<(NotationDurationClass, u32)> = Vec::new();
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
            let actual = base * m / n;
            if (length_beats - actual).abs() <= NOTATION_JOIN_TOLERANCE_BEATS.max(0.02 * actual) {
                let label = n as u32;
                if !out.iter().any(|&(_, existing)| existing == label) {
                    out.push((class, label));
                }
            }
        }
    }
    out
}

fn notation_tuplet_label_for(length_beats: f64) -> Option<u32> {
    if !length_beats.is_finite() || length_beats <= 0.0 {
        return None;
    }
    const SHAPES: [(f64, f64); 3] = [(2.0, 3.0), (4.0, 5.0), (4.0, 6.0)];
    // Same smallest-count rule as notation_tuplet_nominal.
    let mut best: Option<(f64, f64)> = None;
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
            let actual = base * m / n;
            if (length_beats - actual).abs() <= NOTATION_JOIN_TOLERANCE_BEATS.max(0.02 * actual) {
                let better = match best {
                    None => true,
                    Some((best_base, best_n)) => n < best_n || (n == best_n && base < best_base),
                };
                if better {
                    best = Some((base, n));
                }
            }
        }
    }
    best.map(|(_, n)| n as u32)
}

/// Tuplet runs over `notes` (indices into the input slice, in
/// per-staff onset order), keyed by the run's first note index.
/// A run is `n` abutting notes of ONE tuplet length on one staff
/// (n = 3, 5, or 6 from the shape), with no barline strictly inside
/// a join. Mixed lengths (e.g. a triplet of eighths followed by a
/// triplet of sixteenths) and ordinary binary runs never label:
/// the member length must itself be a tuplet length AND the run
/// must contain at least `n` of them — a longer maximal run labels
/// its FIRST `n` members (the rest are the next event; e.g. four
/// abutting triplet-eighths label 3 on the first). `stem_up`
/// follows the run's beam group when beamed (passed in as
/// `beam_groups`), else the middle-line rule of the middle member.
/// Tuplet digit side (batches 446/507): the beam group's
/// direction when beamed (the first member's stem override
/// speaks for the digit too), else the middle-line rule of
/// the middle member.
fn tuplet_stem_up(
    first: usize,
    members: &[usize],
    notes: &[NotationRenderNote],
    beam_groups: &[Vec<usize>],
    group_of: &std::collections::HashMap<usize, usize>,
) -> bool {
    match group_of.get(&first) {
        Some(&gi) => {
            if let Some(override_up) = notes[first].stem_up {
                override_up
            } else {
                let group_steps: Vec<i32> = beam_groups[gi]
                    .iter()
                    .map(|&idx| notes[idx].steps)
                    .collect();
                notation_beam_group_stem_up(&group_steps)
            }
        }
        None => {
            let mid = members[members.len() / 2];
            notation_stem_up_for_steps(notes[mid].steps)
        }
    }
}

fn notation_tuplets(
    notes: &[NotationRenderNote],
    bar_starts: &[f64],
    beam_groups: &[Vec<usize>],
) -> std::collections::HashMap<usize, NotationTuplet> {
    let mut bars: Vec<f64> = bar_starts
        .iter()
        .copied()
        .filter(|beat| beat.is_finite())
        .collect();
    bars.sort_by(f64::total_cmp);
    bars.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    let barline_inside = |start: f64, end: f64| -> bool {
        bars.iter()
            .any(|&bar| bar > start + 1.0e-6 && bar < end - 1.0e-6)
    };
    /// Beam-group membership by first index (groups are onset-ordered).
    let group_of: std::collections::HashMap<usize, usize> = beam_groups
        .iter()
        .enumerate()
        .flat_map(|(gi, group)| group.iter().map(move |&idx| (idx, gi)))
        .collect();
    let mut out: std::collections::HashMap<usize, NotationTuplet> =
        std::collections::HashMap::new();
    for on_treble in [true, false] {
        for voice in 0..=3u8 {
            let mut order: Vec<usize> = (0..notes.len())
                .filter(|&index| {
                    (notes[index].steps >= 2) == on_treble
                        && notes[index].voice == voice
                        && !notes[index].grace
                })
                .collect();
            order.sort_by(|&a, &b| {
                notes[a]
                    .start_beat
                    .total_cmp(&notes[b].start_beat)
                    .then_with(|| notes[b].steps.cmp(&notes[a].steps))
            });
            let mut i = 0;
            while i < order.len() {
                let first = order[i];
                let candidates = notation_tuplet_candidates(notes[first].length_beats);
                if candidates.is_empty() {
                    i += 1;
                    continue;
                }
                let member_len = notes[first].length_beats;
                // Maximal abutting equal-length run from here.
                let mut run: Vec<usize> = vec![first];
                let mut j = i + 1;
                while j < order.len() {
                    let prev = order[j - 1];
                    let cur = order[j];
                    let gap_ok = notation_abuts(
                        notes[prev].start_beat,
                        notes[prev].length_beats,
                        notes[cur].start_beat,
                    );
                    let same_len = (notes[cur].length_beats - member_len).abs()
                        <= NOTATION_JOIN_TOLERANCE_BEATS.max(0.02 * member_len);
                    if !gap_ok || !same_len {
                        break;
                    }
                    if barline_inside(
                        notes[prev].start_beat,
                        notes[cur].start_beat + notes[cur].length_beats,
                    ) {
                        break;
                    }
                    run.push(cur);
                    j += 1;
                }
                // Ambiguous lengths (several candidates): the run length
                // picks the count — prefer the smallest candidate label
                // the run can satisfy (3 before 6 for a 3-run of 1/6-beat
                // notes; 6 only when the run actually holds six).
                let label = candidates
                    .iter()
                    .map(|&(_, label)| label)
                    .filter(|&label| run.len() >= label as usize)
                    .min();
                if let Some(label) = label {
                    // Label the first `label` members; advance past them
                    // only (a longer run's tail is the next event).
                    let members: Vec<usize> = run.iter().take(label as usize).copied().collect();
                    let stem_up = tuplet_stem_up(first, &members, notes, beam_groups, &group_of);
                    out.insert(
                        first,
                        NotationTuplet {
                            label,
                            stem_up,
                            members,
                        },
                    );
                    i += label as usize;
                } else {
                    i += 1;
                }
            }
        }
        let _ = barline_inside;
    }
    // Batch 601: mixed-length tuplets (e.g. a triplet quarter +
    // eighth). A run qualifies when every member's duration,
    // scaled by n/m, is a binary (plain or dotted) base, the
    // scaled total is itself a binary total, and at least one
    // member's actual length is non-binary (otherwise plain
    // binary figures would false-positive). The longest valid
    // prefix of the maximal scaled-binary chain wins.
    let is_binary_total = |value: f64| -> bool {
        [
            0.125, 0.1875, 0.25, 0.375, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0,
        ]
        .iter()
        .any(|&base| (value - base).abs() <= NOTATION_JOIN_TOLERANCE_BEATS.max(0.02 * base))
    };
    // Members already grouped by the equal-length pass are not
    // re-labeled by the mixed pass.
    let mut covered: std::collections::HashSet<usize> = out
        .values()
        .flat_map(|tuplet| tuplet.members.iter().copied())
        .collect();
    for on_treble in [true, false] {
        for voice in 0..=3u8 {
            let mut order: Vec<usize> = (0..notes.len())
                .filter(|&index| {
                    (notes[index].steps >= 2) == on_treble
                        && notes[index].voice == voice
                        && !notes[index].grace
                })
                .collect();
            order.sort_by(|&a, &b| {
                notes[a]
                    .start_beat
                    .total_cmp(&notes[b].start_beat)
                    .then_with(|| notes[b].steps.cmp(&notes[a].steps))
            });
            let mut i = 0usize;
            while i < order.len() {
                let first = order[i];
                if out.contains_key(&first) || covered.contains(&first) {
                    i += 1;
                    continue;
                }
                let mut found: Option<(u32, Vec<usize>)> = None;
                'shapes: for (m, n) in [(2.0f64, 3.0f64), (4.0, 5.0), (4.0, 6.0)] {
                    let mut members: Vec<usize> = Vec::new();
                    let mut scaled_total = 0.0f64;
                    let mut any_nonbinary = false;
                    let mut j = i;
                    while j < order.len() {
                        let idx = order[j];
                        if covered.contains(&idx) {
                            break;
                        }
                        let len = notes[idx].length_beats;
                        if !len.is_finite() || len <= 0.0 {
                            break;
                        }
                        let scaled = len * n / m;
                        if !is_binary_total(scaled) {
                            break;
                        }
                        if j > i {
                            let prev = order[j - 1];
                            if !notation_abuts(
                                notes[prev].start_beat,
                                notes[prev].length_beats,
                                notes[idx].start_beat,
                            ) {
                                break;
                            }
                            if barline_inside(notes[prev].start_beat, notes[idx].start_beat + len) {
                                break;
                            }
                        }
                        members.push(idx);
                        scaled_total += scaled;
                        if !is_binary_total(len) {
                            any_nonbinary = true;
                        }
                        j += 1;
                    }
                    // Largest binary-total prefix of the chain.
                    let mut acc = 0.0f64;
                    let mut best: Option<usize> = None;
                    let mut best_nonbinary = false;
                    let mut seen_nonbinary = false;
                    for (pos, &idx) in members.iter().enumerate() {
                        let len = notes[idx].length_beats;
                        acc += len * n / m;
                        if !is_binary_total(len) {
                            seen_nonbinary = true;
                        }
                        // Completeness guard: the scaled total must
                        // exceed one quarter (a lone pair of
                        // triplet eighths totalling a quarter is
                        // an incomplete group — never labels).
                        if pos + 1 >= 2
                            && seen_nonbinary
                            && acc > 1.0 + 1.0e-6
                            && is_binary_total(acc)
                        {
                            best = Some(pos + 1);
                            best_nonbinary = true;
                        }
                    }
                    let _ = any_nonbinary;
                    if best.is_some() && best_nonbinary {
                        found = Some((n as u32, members[..best.unwrap()].to_vec()));
                        break 'shapes;
                    }
                }
                match found {
                    Some((label, members)) => {
                        let stem_up =
                            tuplet_stem_up(first, &members, notes, beam_groups, &group_of);
                        covered.extend(members.iter().copied());
                        i += members.len();
                        out.insert(
                            first,
                            NotationTuplet {
                                label,
                                stem_up,
                                members,
                            },
                        );
                    }
                    None => {
                        i += 1;
                    }
                }
            }
        }
    }
    out
}

/// Consecutive-note abutment within [`NOTATION_JOIN_TOLERANCE_BEATS`]:
/// `next` starts where `prev` ends. Overlapping/same-onset pairs (chord
/// tones, unisons) are not abutments.
fn notation_abuts(prev_start: f64, prev_length: f64, next_start: f64) -> bool {
    prev_length.is_finite()
        && prev_length > 0.0
        && next_start.is_finite()
        && (next_start - (prev_start + prev_length)).abs() <= NOTATION_JOIN_TOLERANCE_BEATS
}

/// Quantized beat bucket of an onset/end, bucket width
/// [`NOTATION_JOIN_TOLERANCE_BEATS`]: two beats within tolerance of each
/// other always land in the same or adjacent buckets, so a ±1-bucket
/// neighborhood holds every tolerance mate. Non-finite beats share
/// bucket 0 — the exact tolerance checks at every call site reject
/// their pairs (a NaN difference is never `<= tolerance`, an infinite
/// difference exceeds it), so the shared bucket can only add candidates
/// those checks then filter out.
fn notation_onset_bucket(beat: f64) -> i64 {
    if beat.is_finite() {
        (beat / NOTATION_JOIN_TOLERANCE_BEATS).floor() as i64
    } else {
        0
    }
}

/// Chord onsets (batch 450): groups of >= 2 same-staff, same-VOICE
/// notes sharing an onset within [`NOTATION_JOIN_TOLERANCE_BEATS`],
/// keyed by the group's first index (input order), members in input
/// order. Voice separation (batch 453): tones from different voices
/// at one onset are independent lines, never one chord stem.
/// Grace tones chord only among themselves: the grace pass below
/// runs the same grouping over grace notes alone, so a grace and
/// a plain tone at one onset never join one chord (the batch 539
/// pin), while same-onset graces form one chord whose non-owner
/// tones share the owner's stem — and its slash, since the
/// painter draws stem+slash only when `chord_stem_shared` is
/// `None`.
/// Pure detection shared by the beam grouper and the layout's
/// shared-stem assignment. Non-finite onsets never chord.
fn notation_chord_onsets(
    notes: &[NotationRenderNote],
) -> std::collections::HashMap<usize, Vec<usize>> {
    let mut out: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for grace in [false, true] {
        for on_treble in [true, false] {
            for voice in 0..=3u8 {
                let mut order: Vec<usize> = (0..notes.len())
                    .filter(|&index| {
                        (notes[index].steps >= 2) == on_treble
                            && notes[index].voice == voice
                            && notes[index].grace == grace
                    })
                    .collect();
                order.sort_by(|&a, &b| {
                    notes[a]
                        .start_beat
                        .total_cmp(&notes[b].start_beat)
                        .then_with(|| notes[b].steps.cmp(&notes[a].steps))
                });
                let mut i = 0;
                while i < order.len() {
                    let first = order[i];
                    if !notes[first].start_beat.is_finite() {
                        i += 1;
                        continue;
                    }
                    let mut members = vec![first];
                    let mut j = i + 1;
                    while j < order.len() {
                        let cur = order[j];
                        if !notes[cur].start_beat.is_finite() {
                            break;
                        }
                        if (notes[cur].start_beat - notes[first].start_beat).abs()
                            > NOTATION_JOIN_TOLERANCE_BEATS
                        {
                            break;
                        }
                        members.push(cur);
                        j += 1;
                    }
                    if members.len() >= 2 {
                        out.insert(first, members);
                        i = j;
                    } else {
                        i += 1;
                    }
                }
            }
        }
    }
    out
}

/// Beam groups over `notes` (indices into the input slice, in per-staff
/// onset order). A group is a run of >= 2 EVENTS that are all
/// eighth-or-shorter (`flag_count > 0`), on one staff, each abutting the
/// previous, with no barline (`bar_starts`, sorted/deduped here) strictly
/// inside the join. Runs are built per staff, so a bass note sounding
/// between treble eighths cannot break the treble run. Since batch 450
/// an event may be a CHORD (>= 2 same-onset same-staff notes, see
/// [`notation_chord_onsets`]): the group then carries every tone of
/// every event, sharing one stem per event (the farthest tone from
/// the middle line owns it), so chords beam like single notes.
/// Mixed-length chords never beam (every tone must share the event
/// length, eighth-or-shorter, to join).
/// Beam subdivision length in beats (batch 538): the beat
/// grid beam groups may not cross. Compound meters
/// (6/8, 9/8, 12/8) group by three denominator units;
/// sixteenth-and-shorter runs group per beat; eighth runs
/// group per half bar in even meters and per beat otherwise
/// (declared simplification of the Gould rules). Pure so
/// grouping and tests share one definition.
fn notation_beam_subdivision(meters: &[(f64, u8, u8)], beat: f64, flag_count: u32) -> f64 {
    let (num, den) = meters
        .iter()
        .rev()
        .find(|(event_beat, _, _)| *event_beat <= beat + 1.0e-6)
        .map(|&(_, num, den)| (num, den))
        .unwrap_or((4, 4));
    if den >= 8 && num > 3 && num % 3 == 0 {
        return 12.0 / f64::from(den);
    }
    if flag_count >= 2 {
        return 1.0;
    }
    let bar_len = f64::from(num) * 4.0 / f64::from(den);
    if num % 2 == 0 {
        (bar_len / 2.0).max(1.0)
    } else {
        1.0
    }
}
