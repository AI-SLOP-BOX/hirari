

fn notation_layout_notes(
    notes: &[NotationRenderNote],
    bar_starts: &[f64],
    meters: &[(f64, u8, u8)],
) -> (Vec<NotationLayoutNote>, Vec<Vec<usize>>) {
    let groups = notation_beam_groups(notes, bar_starts, meters);
    let mut layout: Vec<NotationLayoutNote> = notes
        .iter()
        .map(|note| {
            // Batch 479: an explicit per-note override wins over
            // the voice/middle-line rules. Beam groups take the
            // FIRST member's override (batch 507) below; unbeamed
            // chord owners keep theirs since batch 489.
            let stem_up = note.stem_up.unwrap_or_else(|| {
                notation_voice_forces_stem_up(note.voice)
                    .unwrap_or_else(|| notation_stem_up_for_steps(note.steps))
            });
            NotationLayoutNote {
                pitch: note.pitch,
                steps: note.steps,
                accidental: note.accidental,
                accidental_parenthesized: false,
                accidental_stagger: 0.0,
                start_beat: note.start_beat,
                length_beats: note.length_beats,
                x: note.x,
                y: note.y,
                stem_up,
                stem_x: notation_stem_x(note.x, stem_up),
                stem_tip_y: if stem_up {
                    note.y - NOTATION_STEM_LENGTH
                } else {
                    note.y + NOTATION_STEM_LENGTH
                },
                beamed: false,
                tuplet_label: None,
                tuplet_bracket: None,
                lyric: note.lyric.clone(),
                chord_stem_shared: None,
                head_displaced: false,
                voice: note.voice,
                grace: note.grace,
                velocity: note.velocity,
                dynamic: None,
                articulation_mark: note.articulation_mark.clone(),
                alter: note.alter,
                key_alter: note.key_alter,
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
            }
        })
        .collect();
    for group in &groups {
        // Batches 453/507: a group is single-voice by construction;
        // voices 2..=4 force their direction over the middle-line
        // rule, and the first member's explicit override beats both.
        let stem_up = notation_beam_group_stem_up_for(notes, group);
        let (Some(&first_index), Some(&last_index)) = (group.first(), group.last()) else {
            continue;
        };
        // Batch 541: a cross-staff group with no explicit override
        // and no forced voice direction converges into the gap
        // (bass stems up, treble stems down) instead of forcing
        // one direction across both staves.
        let cross_staff =
            group.iter().any(|&i| notes[i].steps >= 2) && group.iter().any(|&i| notes[i].steps < 2);
        let converging = cross_staff
            && notes[first_index].stem_up.is_none()
            && notation_voice_forces_stem_up(notes[first_index].voice).is_none();
        let (y_first, y_last) = if converging {
            notation_cross_staff_beam_line(group, notes)
        } else {
            notation_beam_tip_line(group, notes, stem_up)
        };
        let first_x = notes[first_index].x;
        let last_x = notes[last_index].x;
        for &index in group {
            let member_stem_up = if converging {
                notes[index].steps < 2
            } else {
                stem_up
            };
            layout[index].stem_up = member_stem_up;
            layout[index].stem_x = notation_stem_x(layout[index].x, member_stem_up);
            // Tip line is defined on head x (slope from head heights);
            // evaluate at the head x, the stem inherits that tip.
            layout[index].stem_tip_y =
                notation_beam_tip_y_at(layout[index].x, first_x, y_first, y_last, last_x);
            layout[index].beamed = true;
        }
    }
    // Batch 450: shared chord stems. Every chord tone whose stem is
    // not beam-owned (unbeamed) — and every beamed chord tone except
    // the event owner — points at the owner: the tone farthest from
    // the staff middle line (its stem reaches the beam/flag tip).
    // The owner itself keeps chord_stem_shared = None and paints
    // the single stem; shared tones skip their own stem line (but
    // still paint heads/dots/accidentals/lyrics/selection).
    for (_first, members) in notation_chord_onsets(notes) {
        if members.len() < 2 {
            continue;
        }
        // Owner: farthest spelled step from the staff middle line
        // (ties: the highest tone index wins deterministically).
        let owner = members
            .iter()
            .copied()
            .max_by(|&a, &b| {
                let dist =
                    |idx: usize| (notes[idx].steps - notation_middle_step(notes[idx].steps)).abs();
                dist(a).cmp(&dist(b)).then_with(|| a.cmp(&b))
            })
            .unwrap_or(members[0]);
        if layout[owner].beamed {
            // Beamed chord: every tone takes the beam direction/tip
            // is already set above; mark non-owners shared.
            for &member in &members {
                if member != owner {
                    layout[member].chord_stem_shared = Some(owner);
                }
            }
        } else {
            // Unbeamed chord: one stem for the whole chord. Direction
            // follows the chord rule (farthest tone decides, same as
            // beams) unless the owner carries an explicit override
            // (batch 489; the owner speaks for the chord); tip is
            // one nominal stem past the farthest head.
            let steps: Vec<i32> = members.iter().map(|&idx| notes[idx].steps).collect();
            let stem_up = notes[owner]
                .stem_up
                .unwrap_or_else(|| notation_beam_group_stem_up(&steps));
            let tip_y = if stem_up {
                members
                    .iter()
                    .map(|&idx| notes[idx].y)
                    .fold(f64::INFINITY, f64::min)
                    - NOTATION_STEM_LENGTH
            } else {
                members
                    .iter()
                    .map(|&idx| notes[idx].y)
                    .fold(f64::NEG_INFINITY, f64::max)
                    + NOTATION_STEM_LENGTH
            };
            for &member in &members {
                layout[member].stem_up = stem_up;
                layout[member].stem_x = notation_stem_x(layout[member].x, stem_up);
                layout[member].stem_tip_y = tip_y;
                if member != owner {
                    layout[member].chord_stem_shared = Some(owner);
                }
            }
        }
    }
    // Batch 537: stemlets — an unbeamed note in another voice on
    // the same staff, inside a beam group's span and stemming
    // the group's way, stops its stem just short of the beam
    // instead of crossing it at full length.
    for group in &groups {
        let Some(&first) = group.first() else {
            continue;
        };
        let stem_up = layout[first].stem_up;
        let (y_first, y_last) = notation_beam_tip_line(group, notes, stem_up);
        let group_voice = notes[first].voice;
        let on_treble = notes[first].steps >= 2;
        let span_start = notes[first].start_beat;
        let last_note = &notes[*group.last().unwrap()];
        let span_end = last_note.start_beat + last_note.length_beats;
        for note in layout.iter_mut() {
            if note.beamed
                || note.grace
                || note.voice == group_voice
                || (note.steps >= 2) != on_treble
                || note.stem_up != stem_up
                || note.start_beat < span_start - 1.0e-6
                || note.start_beat > span_end + 1.0e-6
            {
                continue;
            }
            let beam_y =
                notation_beam_tip_y_at(note.x, notes[first].x, y_first, y_last, last_note.x);
            note.stem_tip_y = notation_stemlet_tip(beam_y, stem_up);
        }
    }
    // Batch 446: tuplet digits ride the layout (first member only).
    // Batch 525: the bracket span rides along on the same note.
    for (first, tuplet) in notation_tuplets(notes, bar_starts, &groups) {
        let member_notes: Vec<NotationLayoutNote> = tuplet
            .members
            .iter()
            .filter_map(|&index| layout.get(index).cloned())
            .collect();
        let bracket = notation_tuplet_bracket(&member_notes);
        if let Some(slot) = layout.get_mut(first) {
            slot.tuplet_label = Some(tuplet.label);
            slot.tuplet_bracket = bracket;
        }
    }
    // Batch 481: within-bar accidental carry (standard engraving
    // rule): once an alteration is printed on a staff step in a
    // bar, later notes needing the SAME alteration on that step
    // in the same bar paint no glyph. The prevailing map resets
    // at barlines; different alterations repaint and re-seat it.
    // Batch 487 courtesy: when the previous bar altered a step
    // away from the signature and this note is in-key again
    // (spelling painted no glyph), print a courtesy accidental
    // for its key alteration so the cancellation is explicit.
    {
        let mut sorted_bars: Vec<f64> = bar_starts
            .iter()
            .copied()
            .filter(|beat| beat.is_finite())
            .collect();
        sorted_bars.sort_by(f64::total_cmp);
        sorted_bars.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
        let mut order: Vec<usize> = (0..layout.len()).collect();
        order.sort_by(|&a, &b| {
            layout[a]
                .start_beat
                .total_cmp(&layout[b].start_beat)
                .then_with(|| layout[b].steps.cmp(&layout[a].steps))
        });
        let mut prevailing: std::collections::HashMap<i32, i8> = std::collections::HashMap::new();
        let mut previous_bar: std::collections::HashMap<i32, i8> = std::collections::HashMap::new();
        let mut current_bar: Option<f64> = None;
        for index in order {
            let start = layout[index].start_beat;
            if !start.is_finite() {
                continue;
            }
            let bar = sorted_bars
                .iter()
                .copied()
                .filter(|bar| *bar <= start + 1.0e-6)
                .next_back();
            if bar != current_bar {
                previous_bar = std::mem::take(&mut prevailing);
                current_bar = bar;
            }
            let step = layout[index].steps;
            let alter = layout[index].alter;
            if layout[index].accidental.is_some() {
                if prevailing.get(&step) == Some(&alter) {
                    layout[index].accidental = None;
                }
            } else if prevailing.get(&step).is_none()
                && previous_bar
                    .get(&step)
                    .is_some_and(|&prev| prev != layout[index].key_alter)
            {
                layout[index].accidental = Some(match alter {
                    1 => "#",
                    -1 => "b",
                    _ => "\u{266e}",
                });
                // Batch 530: courtesy glyphs parenthesize.
                layout[index].accidental_parenthesized = true;
            }
            prevailing.insert(step, alter);
        }
    }
    // Batch 536: chord accidental stagger — simultaneous
    // accidentals on nearby steps shift left in descending
    // step order (highest closest to the heads) so glyphs do
    // not overprint. Runs after the carry/courtesy pass, so
    // only accidentals that actually paint participate.
    for members in notation_chord_onsets(notes).values() {
        let mut flagged: Vec<usize> = members
            .iter()
            .copied()
            .filter(|&index| layout[index].accidental.is_some())
            .collect();
        if flagged.len() < 2 {
            continue;
        }
        flagged.sort_by(|&a, &b| layout[b].steps.cmp(&layout[a].steps));
        for (rank, index) in flagged.into_iter().enumerate() {
            layout[index].accidental_stagger = rank as f64 * 11.0;
        }
    }
    // Batch 467: dynamic markings at level changes, per staff in
    // onset order (voices share the staff's dynamic line; grace
    // notes neither mark nor move the running level).
    for on_treble in [true, false] {
        let mut order: Vec<usize> = (0..layout.len())
            .filter(|&index| (layout[index].steps >= 2) == on_treble && !layout[index].grace)
            .collect();
        order.sort_by(|&a, &b| {
            layout[a]
                .start_beat
                .total_cmp(&layout[b].start_beat)
                .then_with(|| layout[b].steps.cmp(&layout[a].steps))
        });
        let mut current: Option<&'static str> = None;
        for index in order {
            let level = notation_dynamic_for_velocity(layout[index].velocity);
            if current != Some(level) {
                layout[index].dynamic = Some(level);
                current = Some(level);
            }
        }
    }
    // Batch 598: second-displacement — within a same-onset
    // group (any stem direction: adjacent heads collide
    // regardless), a note whose neighbour sits
    // one diatonic step away displaces its head to the
    // opposite side of the stem (the lower note of each
    // adjacent pair). Applied at paint time via head_displaced.
    {
        let mut groups_map: std::collections::BTreeMap<u64, Vec<usize>> =
            std::collections::BTreeMap::new();
        for (index, note) in layout.iter().enumerate() {
            groups_map
                .entry(note.start_beat.to_bits())
                .or_default()
                .push(index);
        }
        for members in groups_map.values_mut() {
            members.sort_by_key(|&index| layout[index].steps);
            for pair in members.windows(2) {
                let (lower, upper) = (pair[0], pair[1]);
                if layout[upper].steps - layout[lower].steps == 1 {
                    layout[lower].head_displaced = true;
                }
            }
        }
    }
    (layout, groups)
}

/// One filled beam span as a 4-point polygon. Flat beams are
/// axis-aligned rectangles; slanted beams (batch 444) use each end's
/// own tip y — the quad is (x0, y0_first), (x1, y0_last),
/// (x1, y1_last), (x0, y1_first) where y0 is the tip edge and y1 the
/// head-side edge (offset by the beam thickness toward the heads).
#[derive(Debug, Clone, Copy, PartialEq)]
struct NotationBeamQuad {
    points: [(f64, f64); 4],
}

fn notation_beam_quad(
    x0: f64,
    x1: f64,
    tip_y_first: f64,
    tip_y_last: f64,
    stem_up: bool,
) -> NotationBeamQuad {
    // The primary beam sits at the stem tips extending toward the heads;
    // a secondary beam is the same quad shifted toward the heads.
    let (off_first, off_last) = if stem_up {
        (NOTATION_BEAM_THICKNESS, NOTATION_BEAM_THICKNESS)
    } else {
        (-NOTATION_BEAM_THICKNESS, -NOTATION_BEAM_THICKNESS)
    };
    NotationBeamQuad {
        points: [
            (x0, tip_y_first),
            (x1, tip_y_last),
            (x1, tip_y_last + off_last),
            (x0, tip_y_first + off_first),
        ],
    }
}

/// Beam polygons for the laid-out groups: one primary beam per group
/// (first stem to last stem at the shared tip y), plus a secondary beam
/// level for sixteenth-and-shorter members (`flag_count >= 2`) and a
/// tertiary level for 32nd members (`flag_count >= 3`, its tip a further
/// [`NOTATION_BEAM_TERTIARY_OFFSET`] toward the heads from the secondary
/// tip) — at each level a beam across each run of >= 2 such members, or
/// an 8px stub (toward the next stem, or back toward the previous for a
/// run-final note) for an isolated one. An isolated 32nd therefore
/// leaves a secondary stub and a tertiary stub at the same x span, and
/// a pure 32nd run reads as three beams instead of sixteenths.
///
/// Batch 450: groups are EVENT runs (chords included); every tone of
/// a chord event shares the event owner's stem, so quads are built
/// over owners only — a chord contributes exactly one stem position
/// (and one flag-count representative: the owner's) per level.
fn notation_beam_quads(
    layout: &[NotationLayoutNote],
    groups: &[Vec<usize>],
) -> Vec<NotationBeamQuad> {
    fn owner_of(layout: &[NotationLayoutNote], index: usize) -> usize {
        layout[index].chord_stem_shared.unwrap_or(index)
    }
    let mut quads = Vec::new();
    for group in groups {
        // Event owners in group order (chord tones collapse to one).
        let mut owners: Vec<usize> = Vec::new();
        for &index in group {
            let owner = owner_of(layout, index);
            if !owners.contains(&owner) {
                owners.push(owner);
            }
        }
        let (Some(&first_index), Some(&last_index)) = (owners.first(), owners.last()) else {
            continue;
        };
        let first = &layout[first_index];
        let last = &layout[last_index];
        quads.push(notation_beam_quad(
            first.stem_x,
            last.stem_x,
            first.stem_tip_y,
            last.stem_tip_y,
            first.stem_up,
        ));
        // (minimum flag count, tip offset toward the heads from the
        // primary tip) per stacked level below the primary.
        let levels = [
            (2u8, NOTATION_BEAM_SECONDARY_OFFSET),
            (
                3u8,
                NOTATION_BEAM_SECONDARY_OFFSET + NOTATION_BEAM_TERTIARY_OFFSET,
            ),
        ];
        for (min_flags, offset) in levels {
            // Level tips interpolate between the (offset) primary tips
            // so stacked beams stay parallel to a slanted primary.
            let level_tip_y_first = if first.stem_up {
                first.stem_tip_y + offset
            } else {
                first.stem_tip_y - offset
            };
            let level_tip_y_last = if first.stem_up {
                last.stem_tip_y + offset
            } else {
                last.stem_tip_y - offset
            };
            let mut run_start: Option<usize> = None; // position within owners
            for (position, &owner) in owners.iter().enumerate() {
                if layout[owner].flag_count() >= min_flags {
                    if run_start.is_none() {
                        run_start = Some(position);
                    }
                } else if let Some(start_position) = run_start.take() {
                    push_beam_level_span(
                        &mut quads,
                        layout,
                        &owners,
                        start_position,
                        position - 1,
                        level_tip_y_first,
                        level_tip_y_last,
                    );
                }
            }
            if let Some(start_position) = run_start {
                push_beam_level_span(
                    &mut quads,
                    layout,
                    &owners,
                    start_position,
                    owners.len() - 1,
                    level_tip_y_first,
                    level_tip_y_last,
                );
            }
        }
    }
    quads
}

fn push_beam_level_span(
    quads: &mut Vec<NotationBeamQuad>,
    layout: &[NotationLayoutNote],
    owners: &[usize],
    start_position: usize,
    end_position: usize,
    level_tip_y_first: f64,
    level_tip_y_last: f64,
) {
    let start = &layout[owners[start_position]];
    let end = &layout[owners[end_position]];
    let (Some(&first_index), Some(&last_index)) = (owners.first(), owners.last()) else {
        return;
    };
    // Interpolate on the STEM x line (batch 444 fix): level tips are
    // the primary tips offset at each end, and primary tips live at
    // stem_x — interpolating on head x would shift every stacked
    // beam off its stem tip by slope * stem offset.
    let first_x = layout[first_index].stem_x;
    let last_x = layout[last_index].stem_x;
    let tip_at =
        |x: f64| notation_beam_tip_y_at(x, first_x, level_tip_y_first, level_tip_y_last, last_x);
    if start_position == end_position {
        // Isolated member at this level: stub toward the next stem when
        // there is one, else back toward the previous stem.
        let (x0, x1) = if end_position + 1 < owners.len() {
            (start.stem_x, start.stem_x + NOTATION_BEAM_STUB_WIDTH)
        } else {
            (start.stem_x - NOTATION_BEAM_STUB_WIDTH, start.stem_x)
        };
        quads.push(notation_beam_quad(
            x0,
            x1,
            tip_at(x0),
            tip_at(x1),
            start.stem_up,
        ));
    } else {
        quads.push(notation_beam_quad(
            start.stem_x,
            end.stem_x,
            tip_at(start.stem_x),
            tip_at(end.stem_x),
            start.stem_up,
        ));
    }
}

/// One beam quad clipped to the canvas x-range `[x_min, x_max]`, or
/// `None` when the quad lies entirely outside it (touching an edge with
/// zero width counts as outside). Grouping/layout always runs over the
/// full note list; this is the paint-side half of window-edge
/// correctness, so a beam entering or leaving the window is cut flush
/// at the canvas edge instead of being regrouped to the in-window
/// stems. Slanted beams (batch 444) interpolate each edge's y at the
/// clip boundaries; flat beams pass through with unchanged ys.
fn notation_clip_beam_quad_to_x_range(
    quad: &NotationBeamQuad,
    x_min: f64,
    x_max: f64,
) -> Option<NotationBeamQuad> {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &(x, _) in &quad.points {
        lo = lo.min(x);
        hi = hi.max(x);
    }
    let clipped_lo = lo.max(x_min);
    let clipped_hi = hi.min(x_max);
    if !(clipped_hi > clipped_lo) {
        return None;
    }
    // Untouched when fully inside (byte-identical flat path).
    if clipped_lo == lo && clipped_hi == hi {
        return Some(*quad);
    }
    let y_at = |x: f64, y_a: f64, y_b: f64| -> f64 {
        if (hi - lo).abs() < f64::EPSILON {
            y_a
        } else {
            y_a + (y_b - y_a) * ((x - lo) / (hi - lo))
        }
    };
    let top_lo = y_at(clipped_lo, quad.points[0].1, quad.points[1].1);
    let top_hi = y_at(clipped_hi, quad.points[0].1, quad.points[1].1);
    let bot_lo = y_at(clipped_lo, quad.points[3].1, quad.points[2].1);
    let bot_hi = y_at(clipped_hi, quad.points[3].1, quad.points[2].1);
    Some(NotationBeamQuad {
        points: [
            (clipped_lo, top_lo),
            (clipped_hi, top_hi),
            (clipped_hi, bot_hi),
            (clipped_lo, bot_lo),
        ],
    })
}

fn notation_clip_beam_quads_to_x_range(
    quads: &[NotationBeamQuad],
    x_min: f64,
    x_max: f64,
) -> Vec<NotationBeamQuad> {
    quads
        .iter()
        .filter_map(|quad| notation_clip_beam_quad_to_x_range(quad, x_min, x_max))
        .collect()
}

/// Point on the quadratic Bezier `p0 -> p1 -> p2` at `t` in [0, 1].
fn notation_quad_point(p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    (
        u * u * p0.0 + 2.0 * u * t * p1.0 + t * t * p2.0,
        u * u * p0.1 + 2.0 * u * t * p1.1 + t * t * p2.1,
    )
}

/// Filled-flag outline for flag `flag_index` (0 = the flag at the stem
/// tip) as sampled polygon points: an outer quadratic from the stem tip
/// bulging right and toward the head, then an inner quadratic back to
/// the stem — a tapered flag. Up-stem flags hang below the tip on the
/// stem's right; down-stem flags mirror vertically. Stacked flags step
/// along the stem by [`NOTATION_FLAG_SPACING`].
fn notation_flag_outline(
    stem_x: f64,
    tip_y: f64,
    stem_up: bool,
    flag_index: u8,
) -> Vec<(f64, f64)> {
    let toward_head = if stem_up { 1.0 } else { -1.0 };
    let base_y = tip_y + toward_head * f64::from(flag_index) * NOTATION_FLAG_SPACING;
    let tip = (stem_x, base_y);
    let outer_control = (stem_x + 9.0, base_y + toward_head * 6.0);
    let outer_end = (stem_x + 7.5, base_y + toward_head * 17.0);
    let inner_control = (stem_x + 5.0, base_y + toward_head * 11.0);
    let stem_point = (stem_x, base_y + toward_head * 6.0);
    let mut points = Vec::with_capacity(9);
    for step in 0..=4 {
        points.push(notation_quad_point(
            tip,
            outer_control,
            outer_end,
            f64::from(step) / 4.0,
        ));
    }
    for step in 1..=4 {
        points.push(notation_quad_point(
            outer_end,
            inner_control,
            stem_point,
            f64::from(step) / 4.0,
        ));
    }
    points
}

/// One tie curve as a quadratic Bezier (start, control, end) between the
/// right edge of the first head and the left edge of the next, bowed to
/// the side opposite the stems by 9px at the control (endpoints offset
/// 4px toward the bow so the curve clears both heads).
#[derive(Debug, Clone, Copy, PartialEq)]
struct NotationTie {
    from: usize,
    to: usize,
    start: (f64, f64),
    control: (f64, f64),
    end: (f64, f64),
}

/// Ties between abutting same-pitch notes: for each laid-out note, the
/// earliest later note with the same pitch *and* spelled step whose
/// onset abuts this note's end (within [`NOTATION_JOIN_TOLERANCE_BEATS`])
/// ties to it. Same-pitch overlaps (a second onset inside the first
/// note's span) and gaps do not tie. At extreme zoom-out the head-to-head
/// span compresses below a head width and the bow shrinks to a short
/// arc between the heads — still drawn, never backwards (the next head
/// must sit right of this one).
fn notation_ties(layout: &[NotationLayoutNote]) -> Vec<NotationTie> {
    // Beat-bucket index by (pitch, spelled step, quantized onset bucket),
    // each bucket sorted by (onset, layout index) — was an O(N^2) scan of
    // every note per candidate. A tie target's onset lies within
    // tolerance of this note's end, so only the end's own and adjacent
    // buckets can hold it; binary search finds that range, and the first
    // exact match in a bucket (in its sorted order) is that bucket's
    // earliest candidate. Comparing the per-bucket winners by
    // (onset, index) reproduces the old scan's "earliest onset, then
    // earliest layout position" choice exactly.
    let mut onset_buckets: std::collections::HashMap<(u8, i32, i64), Vec<usize>> =
        std::collections::HashMap::new();
    for (index, note) in layout.iter().enumerate() {
        onset_buckets
            .entry((
                note.pitch,
                note.steps,
                notation_onset_bucket(note.start_beat),
            ))
            .or_default()
            .push(index);
    }
    for bucket in onset_buckets.values_mut() {
        bucket.sort_by(|&a, &b| {
            layout[a]
                .start_beat
                .total_cmp(&layout[b].start_beat)
                .then_with(|| a.cmp(&b))
        });
    }

    let mut ties = Vec::new();
    for (from, a) in layout.iter().enumerate() {
        // Batch 469: grace notes never tie in either direction —
        // an ornament slashes into its main note without a tie,
        // and a main note never ties into a following grace.
        if a.grace
            || !a.length_beats.is_finite()
            || a.length_beats <= 0.0
            || !a.start_beat.is_finite()
        {
            continue;
        }
        let end_beat = a.start_beat + a.length_beats;
        if !end_beat.is_finite() {
            continue;
        }
        let end_bucket = notation_onset_bucket(end_beat);
        let widened = NOTATION_JOIN_TOLERANCE_BEATS * 0.001;
        let low = end_beat - NOTATION_JOIN_TOLERANCE_BEATS - widened;
        let high = end_beat + NOTATION_JOIN_TOLERANCE_BEATS + widened;
        let mut best: Option<usize> = None;
        for delta in [-1, 0, 1] {
            let Some(key_bucket) = end_bucket.checked_add(delta) else {
                continue;
            };
            let Some(candidates) = onset_buckets.get(&(a.pitch, a.steps, key_bucket)) else {
                continue;
            };
            let lo = candidates.partition_point(|&other| layout[other].start_beat < low);
            let hi = candidates.partition_point(|&other| layout[other].start_beat <= high);
            // First exact candidate in this bucket is its winner.
            let bucket_best = candidates[lo..hi].iter().copied().find(|&to| {
                to != from
                    && !layout[to].grace
                    && layout[to].start_beat > a.start_beat
                    && notation_abuts(a.start_beat, a.length_beats, layout[to].start_beat)
            });
            if let Some(to) = bucket_best {
                let wins = best.is_none_or(|best_index| {
                    (layout[to].start_beat, to) < (layout[best_index].start_beat, best_index)
                });
                if wins {
                    best = Some(to);
                }
            }
        }
        let Some(to) = best else { continue };
        let b = &layout[to];
        let side = if a.stem_up { 1.0 } else { -1.0 };
        let start = (a.x + NOTATION_HEAD_RADIUS + 1.0, a.y + side * 4.0);
        let end = (b.x - NOTATION_HEAD_RADIUS - 1.0, b.y + side * 4.0);
        if b.x <= a.x {
            continue;
        }
        ties.push(NotationTie {
            from,
            to,
            start,
            control: ((start.0 + end.0) / 2.0, a.y + side * 9.0),
            end,
        });
    }
    ties
}
