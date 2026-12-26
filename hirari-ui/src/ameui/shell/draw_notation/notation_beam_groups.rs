

fn notation_beam_groups(
    notes: &[NotationRenderNote],
    bar_starts: &[f64],
    meters: &[(f64, u8, u8)],
) -> Vec<Vec<usize>> {
    let mut bars: Vec<f64> = bar_starts
        .iter()
        .copied()
        .filter(|beat| beat.is_finite())
        .collect();
    bars.sort_by(f64::total_cmp);
    bars.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);

    // Batch 450: build EVENTS first — a chord onset (see
    // `notation_chord_onsets`) is one event carrying every tone;
    // everything else is a single-note event. An event is eligible
    // when every tone is eighth-or-shorter (flag_count > 0) — mixed
    // chords with a longer tone never beam.
    let chords = notation_chord_onsets(notes);
    let in_chord: std::collections::HashSet<usize> = chords
        .values()
        .flat_map(|members| members.iter().copied())
        .collect();
    struct BeamEvent {
        members: Vec<usize>,
        start_beat: f64,
        length_beats: f64,
        eligible: bool,
    }
    let mut events: Vec<BeamEvent> = Vec::new();
    for (first, members) in &chords {
        let first_note = &notes[*first];
        let eligible = members.iter().all(|&idx| {
            notation_flag_count(notes[idx].length_beats) > 0
                && (notes[idx].length_beats - first_note.length_beats).abs()
                    <= NOTATION_JOIN_TOLERANCE_BEATS.max(0.02 * first_note.length_beats)
        });
        events.push(BeamEvent {
            members: members.clone(),
            start_beat: first_note.start_beat,
            length_beats: first_note.length_beats,
            eligible,
        });
    }
    for (index, note) in notes.iter().enumerate() {
        if in_chord.contains(&index) {
            continue;
        }
        events.push(BeamEvent {
            members: vec![index],
            start_beat: note.start_beat,
            length_beats: note.length_beats,
            // Batch 539: grace notes beam into the following
            // abutting run (the conventional grace-to-main beam);
            // an isolated grace still drops out as a singleton
            // flush. Grace chords never reach this branch: they
            // are chord events above and beam as one shared stem.
            eligible: notation_flag_count(note.length_beats) > 0,
        });
    }
    let event_on_treble = |event: &BeamEvent| notes[event.members[0]].steps >= 2;

    // Runs stay at EVENT granularity until the cross-staff merge
    // below (batch 541): a singleton run on the other staff can
    // still join its neighbour, then <2-event runs drop out.
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for on_treble in [true, false] {
        for voice in 0..=3u8 {
            let mut order: Vec<usize> = (0..events.len())
                .filter(|&ei| {
                    event_on_treble(&events[ei]) == on_treble
                        && notes[events[ei].members[0]].voice == voice
                })
                .collect();
            order.sort_by(|&a, &b| {
                events[a]
                    .start_beat
                    .total_cmp(&events[b].start_beat)
                    .then_with(|| {
                        // Within one onset the event with the highest top
                        // tone leads (stable, matches note order).
                        let top = |ei: usize| {
                            events[ei]
                                .members
                                .iter()
                                .map(|&idx| notes[idx].steps)
                                .max()
                                .unwrap_or(i32::MIN)
                        };
                        top(b).cmp(&top(a))
                    })
            });
            let mut current_events: Vec<usize> = Vec::new();
            let mut flush = |current_events: &mut Vec<usize>, runs: &mut Vec<Vec<usize>>| {
                if !current_events.is_empty() {
                    runs.push(current_events.clone());
                }
                current_events.clear();
            };
            for ei in order {
                if !events[ei].eligible {
                    flush(&mut current_events, &mut runs);
                    continue;
                }
                let event = &events[ei];
                let joins = current_events.last().is_some_and(|&prev_ei| {
                    let prev = &events[prev_ei];
                    // Barline strictly inside the join breaks the run; the
                    // sorted bar list makes that one binary search (first bar
                    // past the previous event, then checked against this one).
                    let crosses_bar = {
                        let first_past_prev =
                            bars.partition_point(|&bar| bar <= prev.start_beat + 1.0e-6);
                        bars.get(first_past_prev)
                            .is_some_and(|&bar| bar <= event.start_beat + 1.0e-6)
                    };
                    // Batch 538: subdivision boundaries (half-bar /
                    // per-beat / compound groups) break the run too.
                    let crosses_subdivision = {
                        let sub = notation_beam_subdivision(
                            meters,
                            prev.start_beat,
                            u32::from(notation_flag_count(prev.length_beats)),
                        );
                        let bar_start = bars
                            .iter()
                            .rev()
                            .find(|&&bar| bar <= prev.start_beat + 1.0e-6)
                            .copied()
                            .unwrap_or(0.0);
                        let cell = |beat: f64| ((beat - bar_start) / sub).floor();
                        cell(prev.start_beat) != cell(event.start_beat)
                    };
                    notation_abuts(prev.start_beat, prev.length_beats, event.start_beat)
                        && !crosses_bar
                        && !crosses_subdivision
                });
                if !joins {
                    flush(&mut current_events, &mut runs);
                }
                current_events.push(ei);
            }
            flush(&mut current_events, &mut runs);
        }
    }
    // Batch 541/855: cross-staff beaming. A run may merge across
    // the staff boundary when the neighbouring run abuts it
    // (same voice, opposite staff, no bar/subdivision break) and
    // neither boundary onset has a simultaneous *beamed* event on
    // the other staff: two simultaneous beamed lines keep their own
    // beams, while an unbeamed (quarter or longer) note sounding at
    // the onset is an independent line that does not block the
    // beamed line crossing between staves. A merged group shares
    // one stem direction and tip line like any single-staff group
    // (first-member rules); cross-staff chords never merge (their
    // beamed onsets trip the guard).
    let onset_keys: std::collections::HashSet<(u8, bool, i64)> = events
        .iter()
        .filter(|event| event.eligible)
        .map(|event| {
            (
                notes[event.members[0]].voice,
                event_on_treble(event),
                (event.start_beat * 1000.0).round() as i64,
            )
        })
        .collect();
    let quantize = |beat: f64| (beat * 1000.0).round() as i64;
    loop {
        let mut order: Vec<usize> = (0..runs.len()).collect();
        order.sort_by(|&a, &b| {
            let first_start = |run: &[usize]| events[run[0]].start_beat;
            first_start(&runs[a])
                .total_cmp(&first_start(&runs[b]))
                .then_with(|| a.cmp(&b))
        });
        let mut merged_any = false;
        for pair in order.windows(2) {
            let (a_pos, b_pos) = (pair[0], pair[1]);
            let (a_run, b_run) = (&runs[a_pos], &runs[b_pos]);
            let a_first = &events[a_run[0]];
            let a_last = &events[*a_run.last().unwrap()];
            let b_first = &events[b_run[0]];
            let voice = notes[a_first.members[0]].voice;
            let a_staff = event_on_treble(a_first);
            let b_staff = event_on_treble(b_first);
            if notes[b_first.members[0]].voice != voice || a_staff == b_staff {
                continue;
            }
            if !notation_abuts(a_last.start_beat, a_last.length_beats, b_first.start_beat) {
                continue;
            }
            let crosses_bar = {
                let first_past = bars.partition_point(|&bar| bar <= a_last.start_beat + 1.0e-6);
                bars.get(first_past)
                    .is_some_and(|&bar| bar <= b_first.start_beat + 1.0e-6)
            };
            let crosses_subdivision = {
                let sub = notation_beam_subdivision(
                    meters,
                    a_last.start_beat,
                    u32::from(notation_flag_count(a_last.length_beats)),
                );
                let bar_start = bars
                    .iter()
                    .rev()
                    .find(|&&bar| bar <= a_last.start_beat + 1.0e-6)
                    .copied()
                    .unwrap_or(0.0);
                let cell = |beat: f64| ((beat - bar_start) / sub).floor();
                cell(a_last.start_beat) != cell(b_first.start_beat)
            };
            if crosses_bar || crosses_subdivision {
                continue;
            }
            if onset_keys.contains(&(voice, b_staff, quantize(a_last.start_beat)))
                || onset_keys.contains(&(voice, a_staff, quantize(b_first.start_beat)))
            {
                continue;
            }
            let b_run_events = runs.remove(b_pos);
            let target = if b_pos < a_pos { a_pos - 1 } else { a_pos };
            runs[target].extend(b_run_events);
            merged_any = true;
            break;
        }
        if !merged_any {
            break;
        }
    }
    runs.into_iter()
        .filter(|run| run.len() >= 2)
        .map(|run| {
            run.into_iter()
                .flat_map(|ei| events[ei].members.iter().copied())
                .collect()
        })
        .collect()
}

/// Stemlet tip (batch 537): 6px short of the beam line on the
/// head side. Pure so layout and tests share one definition.
fn notation_stemlet_tip(beam_y: f64, stem_up: bool) -> f64 {
    if stem_up {
        beam_y + 6.0
    } else {
        beam_y - 6.0
    }
}

/// Slanted beam-tip line for one group (batch 444): tips at the
/// first/last stems follow the head-height slope, clamped to
/// [`NOTATION_BEAM_MAX_SLOPE`], then shifted so the farthest head
/// keeps the full nominal stem (the flat case is slope 0). Returns
/// the tip y at each end `(y_first, y_last)`; intermediate tips
/// interpolate. A single-member group degenerates to the flat tip.
fn notation_beam_tip_line(
    group: &[usize],
    notes: &[NotationRenderNote],
    stem_up: bool,
) -> (f64, f64) {
    let (Some(&first), Some(&last)) = (group.first(), group.last()) else {
        return (0.0, 0.0);
    };
    let first_note = &notes[first];
    let last_note = &notes[last];
    let span_x = (last_note.x - first_note.x).abs();
    let mut slope = 0.0;
    if span_x > 0.0 && (first_note.x.is_finite() && last_note.x.is_finite()) {
        slope = (last_note.y - first_note.y) / (last_note.x - first_note.x);
        slope = slope.clamp(-NOTATION_BEAM_MAX_SLOPE, NOTATION_BEAM_MAX_SLOPE);
    }
    if stem_up {
        // Farthest (highest) head: min y. Flat anchor then slant.
        let anchor = group
            .iter()
            .map(|&index| notes[index].y)
            .fold(f64::INFINITY, f64::min)
            - NOTATION_STEM_LENGTH;
        // y_first on the line anchored so that min over the group of
        // (interp_y(x_i)) == anchor... but interp depends on y_first;
        // solve: y_first such that the line through (x_first, y_first)
        // with this slope has its minimum over the group at anchor.
        // The minimum over a linear segment is at an end the slope
        // descends toward; shifting the whole line by anchor - min
        // achieves it regardless.
        let raw_first = first_note.y;
        let raw_last = raw_first + slope * (last_note.x - first_note.x);
        let min_raw = group
            .iter()
            .map(|&index| raw_first + slope * (notes[index].x - first_note.x))
            .fold(f64::INFINITY, f64::min);
        let shift = anchor - min_raw;
        (raw_first + shift, raw_last + shift)
    } else {
        let anchor = group
            .iter()
            .map(|&index| notes[index].y)
            .fold(f64::NEG_INFINITY, f64::max)
            + NOTATION_STEM_LENGTH;
        let raw_first = first_note.y;
        let raw_last = raw_first + slope * (last_note.x - first_note.x);
        let max_raw = group
            .iter()
            .map(|&index| raw_first + slope * (notes[index].x - first_note.x))
            .fold(f64::NEG_INFINITY, f64::max);
        let shift = anchor - max_raw;
        (raw_first + shift, raw_last + shift)
    }
}

fn notation_beam_tip_y_at(x: f64, first_x: f64, y_first: f64, y_last: f64, last_x: f64) -> f64 {
    if (last_x - first_x).abs() < f64::EPSILON {
        return y_first;
    }
    y_first + (y_last - y_first) * ((x - first_x) / (last_x - first_x))
}

/// Cross-staff beam line (batch 541): the gap anchor midway
/// between the lowest treble head and the highest bass head,
/// on the usual clamped first-to-last slope. Bass members stem
/// up into it and treble members stem down into it, so neither
/// staff's stems have to cross the whole grand staff.
fn notation_cross_staff_beam_line(group: &[usize], notes: &[NotationRenderNote]) -> (f64, f64) {
    let (Some(&first), Some(&last)) = (group.first(), group.last()) else {
        return (0.0, 0.0);
    };
    let first_note = &notes[first];
    let last_note = &notes[last];
    let span_x = last_note.x - first_note.x;
    let mut slope = 0.0;
    if span_x.abs() > 0.0 && first_note.x.is_finite() && last_note.x.is_finite() {
        slope = ((last_note.y - first_note.y) / span_x)
            .clamp(-NOTATION_BEAM_MAX_SLOPE, NOTATION_BEAM_MAX_SLOPE);
    }
    let treble_lowest = group
        .iter()
        .filter(|&&index| notes[index].steps >= 2)
        .map(|&index| notes[index].y)
        .fold(f64::NEG_INFINITY, f64::max);
    let bass_highest = group
        .iter()
        .filter(|&&index| notes[index].steps < 2)
        .map(|&index| notes[index].y)
        .fold(f64::INFINITY, f64::min);
    let anchor = (treble_lowest + bass_highest) / 2.0;
    let mid_x = (first_note.x + last_note.x) / 2.0;
    let raw_mid = first_note.y + slope * (mid_x - first_note.x);
    let shift = anchor - raw_mid;
    (first_note.y + shift, first_note.y + slope * span_x + shift)
}

/// Assign every note its stem: unbeamed notes keep the individual
/// middle-line rule at nominal length; beamed notes take the group
/// direction and a beam-tip line (batch 444 slanted: tips follow the
/// head-height slope clamped to [`NOTATION_BEAM_MAX_SLOPE`], the
/// farthest head keeping the full nominal stem).
/// One interior gap rest (batch 460): a span of silence between
/// two sounded notes of the same (staff, voice) line. The glyph
/// class comes from [`notation_duration_class`] (dotted gaps take
/// augmentation dots like notes); gaps longer than a whole note
/// paint as whole rests (the full-measure-rest convention).
#[derive(Debug, Clone, PartialEq)]
struct NotationRest {
    start_beat: f64,
    length_beats: f64,
    on_treble: bool,
}

/// Greedy binary decomposition of one bar-contained rest span
/// (batch 461): largest standard value (whole, dotted half, half,
/// dotted quarter, quarter, dotted eighth, eighth, dotted 16th,
/// 16th, 32nd) that fits the remainder, repeated. A remainder
/// within tolerance of the picked value emits as one rest of the
/// exact remaining length (the class snap in
/// [`notation_duration_class`] paints it at that class).
///
/// Batch 468 alignment rule: a piece starting off the beat grid
/// may not cross the next beat boundary — the pick is capped at
/// the room left to that boundary (when the room is itself a
/// usable value) so rests show the beat structure instead of
/// straddling it from an offbeat. Pieces starting on the beat
/// keep the plain greedy pick (dotted values on the beat are
/// standard). Batch 485: the grid is the meter's beat unit
/// relative to `bar_start` (1.5 beats in compound meters like
/// 6/8, else 4/denominator), not absolute integer beats.
fn notation_rest_span_pieces(
    start_beat: f64,
    length_beats: f64,
    bar_start: f64,
    beat_len: f64,
) -> Vec<(f64, f64)> {
    const VALUES: [f64; 10] = [4.0, 3.0, 2.0, 1.5, 1.0, 0.75, 0.5, 0.375, 0.25, 0.125];
    let beat_len = if beat_len.is_finite() && beat_len > 0.0 {
        beat_len
    } else {
        1.0
    };
    let mut pieces: Vec<(f64, f64)> = Vec::new();
    let mut cursor = start_beat;
    let mut remaining = length_beats;
    while remaining > NOTATION_JOIN_TOLERANCE_BEATS {
        let mut value = VALUES
            .iter()
            .copied()
            .find(|value| *value <= remaining + NOTATION_JOIN_TOLERANCE_BEATS)
            .unwrap_or(0.125);
        let rel = cursor - bar_start;
        let units = rel / beat_len;
        let on_beat = (rel - units.round() * beat_len).abs() <= NOTATION_JOIN_TOLERANCE_BEATS;
        if !on_beat {
            let room = (units.floor() + 1.0) * beat_len - rel;
            if room > NOTATION_JOIN_TOLERANCE_BEATS && value > room + NOTATION_JOIN_TOLERANCE_BEATS
            {
                if let Some(fit) = VALUES
                    .iter()
                    .copied()
                    .find(|candidate| *candidate <= room + NOTATION_JOIN_TOLERANCE_BEATS)
                {
                    value = fit;
                }
            }
        }
        let take = value.min(remaining);
        pieces.push((cursor, take));
        cursor += take;
        remaining -= take;
    }
    if pieces.is_empty() {
        pieces.push((start_beat, length_beats));
    }
    pieces
}

/// Interior rests per (staff, voice) line (batch 460): sweeping
/// each line in onset order, a rest spans from the latest note
/// end so far to the next note onset when the gap exceeds
/// [`NOTATION_JOIN_TOLERANCE_BEATS`]. Chords/overlaps extend the
/// cursor to the furthest end (tones never mint rests); grace
/// notes occupy their authored span in the sweep (they paint,
/// so no rest paints under them); since batch 463 each line's
/// timeline runs from its first note's barline to its last
/// note's bar end (leading/trailing rests, barline endings
/// excluded). Non-finite
/// spans are skipped like everywhere else in the layout. Since
/// batch 461 each gap is split at barlines and decomposed into
/// standard values (see [`notation_rest_span_pieces`]) so no
/// glyph crosses a barline and long gaps read as sequences.
fn notation_rests(
    notes: &[NotationRenderNote],
    bar_starts: &[f64],
    meters: &[(f64, u8, u8)],
) -> Vec<NotationRest> {
    let mut bars: Vec<f64> = bar_starts
        .iter()
        .copied()
        .filter(|beat| beat.is_finite())
        .collect();
    bars.sort_by(f64::total_cmp);
    bars.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    // Batch 485: beat length under the meter active at a
    // position (compound meters beat in dotted units; anything
    // before the first segment, or no segments at all, is 4/4).
    let beat_len_at = |pos: f64| -> f64 {
        let (_, numerator, denominator) = meters
            .iter()
            .rev()
            .find(|(beat, _, _)| *beat <= pos + 1.0e-6)
            .copied()
            .unwrap_or((0.0, 4, 4));
        if denominator == 8 && numerator % 3 == 0 && numerator >= 6 {
            1.5
        } else {
            4.0 / f64::from(denominator.max(1))
        }
    };
    let bar_start_at = |pos: f64| -> f64 {
        bars.iter()
            .copied()
            .filter(|bar| *bar <= pos + 1.0e-6)
            .next_back()
            .unwrap_or(pos)
    };
    let mut out: Vec<NotationRest> = Vec::new();
    for on_treble in [true, false] {
        for voice in 0..=3u8 {
            let mut order: Vec<usize> = (0..notes.len())
                .filter(|&index| {
                    (notes[index].steps >= 2) == on_treble && notes[index].voice == voice
                })
                .collect();
            order.sort_by(|&a, &b| {
                notes[a]
                    .start_beat
                    .total_cmp(&notes[b].start_beat)
                    .then_with(|| notes[b].steps.cmp(&notes[a].steps))
            });
            // Leading rest (batch 463): the line's timeline starts
            // at its first note's barline, so a voice entering
            // mid-bar rests from the bar start. Trailing rest
            // (below) closes the line at its last note's bar end.
            let mut cursor: Option<f64> = order
                .iter()
                .map(|&index| notes[index].start_beat)
                .filter(|start| start.is_finite())
                .fold(None::<f64>, |acc: Option<f64>, start| {
                    Some(acc.map_or(start, |current: f64| current.min(start)))
                })
                .and_then(|first_start| {
                    bars.iter()
                        .copied()
                        .filter(|bar| *bar <= first_start + 1.0e-6)
                        .next_back()
                });
            for &index in &order {
                let note = &notes[index];
                if !note.start_beat.is_finite() || !note.length_beats.is_finite() {
                    continue;
                }
                let end = note.start_beat + note.length_beats;
                if let Some(cursor_end) = cursor {
                    if note.start_beat > cursor_end + NOTATION_JOIN_TOLERANCE_BEATS {
                        // Split at barlines strictly inside the
                        // gap, then decompose each bar-contained
                        // segment (batch 461).
                        let gap_end = note.start_beat;
                        let mut cuts: Vec<f64> = bars
                            .iter()
                            .copied()
                            .filter(|bar| *bar > cursor_end + 1.0e-6 && *bar < gap_end - 1.0e-6)
                            .collect();
                        cuts.push(gap_end);
                        let mut seg_start = cursor_end;
                        for seg_end in cuts {
                            let seg_bar = bar_start_at(seg_start);
                            for (piece_start, piece_len) in notation_rest_span_pieces(
                                seg_start,
                                seg_end - seg_start,
                                seg_bar,
                                beat_len_at(seg_start),
                            ) {
                                out.push(NotationRest {
                                    start_beat: piece_start,
                                    length_beats: piece_len,
                                    on_treble,
                                });
                            }
                            seg_start = seg_end;
                        }
                    }
                }
                cursor = Some(match cursor {
                    Some(current) => current.max(end),
                    None => end,
                });
            }
            // Trailing rest (batch 463): close the line at the end
            // of the bar its last note ends in — unless the note
            // ends (within tolerance) on a barline, which closes
            // the line with no rest, or past the last known
            // barline, which mints nothing.
            if let Some(cursor_end) = cursor {
                let on_barline = bars
                    .iter()
                    .any(|bar| (*bar - cursor_end).abs() <= NOTATION_JOIN_TOLERANCE_BEATS);
                if !on_barline {
                    if let Some(bar_end) = bars.iter().copied().find(|bar| *bar > cursor_end) {
                        let trail_bar = bar_start_at(cursor_end);
                        for (piece_start, piece_len) in notation_rest_span_pieces(
                            cursor_end,
                            bar_end - cursor_end,
                            trail_bar,
                            beat_len_at(cursor_end),
                        ) {
                            out.push(NotationRest {
                                start_beat: piece_start,
                                length_beats: piece_len,
                                on_treble,
                            });
                        }
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| {
        a.start_beat
            .total_cmp(&b.start_beat)
            .then_with(|| b.on_treble.cmp(&a.on_treble))
    });
    out
}
