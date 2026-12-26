use crate::ameui::*;
use hirari_core_bridge::project_contracts::{KeySignatureContract, NotationAccidental};

/// Default visible span of the notation canvas, in beats, and the
/// span every size/layout test below was pinned against. The window
/// start is not fixed at beat 0: [`resolve_notation_window_start`]
/// follows the playhead (bar-snapped, with hysteresis) by default so
/// later notes stay reachable. The span is selectable among
/// [`NOTATION_WINDOW_SPANS`] and the follow can be broken by a manual
/// scroll — both session-only state in the `NOTATION_VIEW` thread-local
/// below, driven by the notation header controls in `view.rs` (there
/// is no prefs persistence for the notation view this wave).
const NOTATION_WINDOW_BEATS: f64 = 64.0;

/// Pinned score-export geometry (batch 429, formerly the blocked
/// pinning test): 1280x520 logical pixels at 2x, so the exported
/// PNG is 2560x1040 with 20px per beat over the 64-beat window.
const NOTATION_EXPORT_WIDTH: u32 = 1280;
const NOTATION_EXPORT_HEIGHT: u32 = 520;
const NOTATION_EXPORT_SCALE: f32 = 2.0;
/// PDF print export (batch 540): the same painter at 3x, so the
/// embedded raster is 3840x1560. Batch 543 puts it on an A4
/// landscape page (842x595pt) fitted inside 36pt margins —
/// fixed paper for v1 (no size chooser, declared).
const NOTATION_PDF_EXPORT_SCALE: f32 = 3.0;
const NOTATION_PDF_PAGE_WIDTH_PT: u32 = 842;
const NOTATION_PDF_PAGE_HEIGHT_PT: u32 = 595;
/// All-pages PDF cap (batch 542): 32 pages of the selected span
/// (2048 beats at the 64-beat default) — declared v1 bound.
const NOTATION_PDF_MAX_PAGES: usize = 32;
/// Pathological safeguard for all-pages engraved pagination
/// (batch 569): a system stops after this many whole bars
/// even if the target beat span is unmet (e.g. a measure map
/// of near-zero-length bars); real scores never reach it.
const NOTATION_PDF_MAX_BARS_PER_SYSTEM: usize = 256;

/// Selectable notation window spans, in beats. The header zoom cycler
/// steps through these (32 -> 64 -> 128 -> 32); `px_per_beat` is always
/// derived as canvas width / span, so zooming never changes the staff
/// layout, only how much music fits across it. Independent of the
/// arrange-wide `arrange_zoom`.
const NOTATION_WINDOW_SPANS: [f64; 3] = [32.0, 64.0, 128.0];

/// Sanitizes a window span: finite positive values pass
/// through clamped to [4, 128] (batch 551: all-pages PDF
/// system windows use bar-count spans like 24 beats; the
/// header cycler still only ever selects 32/64/128, so live
/// zoom behavior is unchanged). Non-finite falls back to the
/// 64-beat default; non-positive to the smallest span.
fn sanitize_notation_window_beats(beats: f64) -> f64 {
    if !beats.is_finite() {
        return NOTATION_WINDOW_BEATS;
    }
    if beats <= 0.0 {
        return NOTATION_WINDOW_SPANS[0];
    }
    beats.clamp(4.0, 128.0)
}

/// Next selectable span after `current` (sanitized first), wrapping
/// 128 back to 32 — the header zoom cycler's step.
fn cycle_notation_window_beats(current: f64) -> f64 {
    let current = sanitize_notation_window_beats(current);
    let index = NOTATION_WINDOW_SPANS
        .iter()
        .position(|span| *span == current)
        .unwrap_or(1);
    NOTATION_WINDOW_SPANS[(index + 1) % NOTATION_WINDOW_SPANS.len()]
}

/// A window start sanitized to a finite, non-negative beat, falling
/// back to `fallback` (itself sanitized, then 0.0) when `start` is not
/// finite — a NaN scroll delta or a stale manual offset must never
/// poison the canvas origin.
fn sanitize_notation_start(start: f64, fallback: f64) -> f64 {
    if start.is_finite() {
        start.max(0.0)
    } else if fallback.is_finite() {
        fallback.max(0.0)
    } else {
        0.0
    }
}

/// Bar start at-or-before `playhead`, from the meter-aware
/// `measure_starts` the barlines already paint from. When the supplied
/// starts end before the playhead (they only run to the timeline end),
/// the last supplied bar length (4/4 when unknown) is extrapolated, so
/// a playhead past the list still snaps to a plausible barline.
pub(in crate::ameui) fn bar_start_at_or_before(
    playhead: f64,
    measure_starts: &[MeasureStart],
) -> f64 {
    let playhead = playhead.max(0.0);
    let mut beats: Vec<f64> = measure_starts
        .iter()
        .map(|measure| f64::from(measure.beat))
        .filter(|beat| beat.is_finite() && *beat >= 0.0)
        .collect();
    beats.sort_by(f64::total_cmp);
    beats.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    if beats.is_empty() {
        // No meter map yet: fall back to the arrangement default 4/4.
        return (playhead / 4.0).floor() * 4.0;
    }
    match beats.iter().rposition(|beat| *beat <= playhead + 1.0e-6) {
        None => 0.0,
        Some(index) if index + 1 < beats.len() => beats[index],
        Some(index) => {
            let start = beats[index];
            if playhead < start {
                return start;
            }
            let bar_len = if index > 0 {
                start - beats[index - 1]
            } else {
                4.0
            };
            if !(bar_len > 0.0) || !bar_len.is_finite() {
                return start;
            }
            start + ((playhead - start) / bar_len).floor() * bar_len
        }
    }
}

/// Window start for a playhead, with hysteresis: while the playhead is
/// inside the current window the start is returned unchanged (even if
/// it is not bar-aligned any more, e.g. after a meter change), so the
/// canvas never jitters under playback. Only when the playhead leaves
/// the window — before it, or at/past its end — does the window snap to
/// the bar start at-or-before the playhead.
#[allow(dead_code)] // the 64-beat reference the window tests pin against
fn notation_window_start(
    playhead: f64,
    measure_starts: &[MeasureStart],
    current_start: f64,
) -> f64 {
    notation_window_start_span(
        playhead,
        measure_starts,
        current_start,
        NOTATION_WINDOW_BEATS,
    )
}

/// [`notation_window_start`] at a selectable span: the hysteresis
/// window is `[current_start, current_start + span)`, so a zoomed-out
/// 128-beat window keeps following without re-snapping more often, and
/// a zoomed-in 32-beat window re-snaps sooner. The span is sanitized
/// to [`NOTATION_WINDOW_SPANS`] first.
fn notation_window_start_span(
    playhead: f64,
    measure_starts: &[MeasureStart],
    current_start: f64,
    window_beats: f64,
) -> f64 {
    let span = sanitize_notation_window_beats(window_beats);
    let current_start = if current_start.is_finite() {
        current_start.max(0.0)
    } else {
        0.0
    };
    if !playhead.is_finite() {
        return current_start;
    }
    let playhead = playhead.max(0.0);
    if playhead >= current_start && playhead < current_start + span {
        return current_start;
    }
    bar_start_at_or_before(playhead, measure_starts)
}

/// The window start the paint uses, resolving the session view state
/// (see `NotationViewState`): a manual override wins whenever follow
/// is off and an override is stashed (the playhead then moves freely
/// outside the window — inspecting a distant section while playback
/// sits elsewhere is the point); otherwise the follow-playhead
/// hysteresis of [`notation_window_start_span`] runs at the selected
/// span, exactly as before this feature when follow is on at the
/// default 64 beats. `current_start` is the last painted window start
/// (the geometry stash), which is also the hysteresis base a resumed
/// follow starts from: re-engaging FOLLOW does not snap unless the
/// playhead is already outside the manual window it left behind.
fn resolve_notation_window_start(
    playhead: f64,
    measure_starts: &[MeasureStart],
    current_start: f64,
    view: NotationViewState,
) -> f64 {
    if !view.follow {
        if let Some(manual_start) = view.manual_start {
            return sanitize_notation_start(manual_start, current_start);
        }
    }
    notation_window_start_span(playhead, measure_starts, current_start, view.window_beats)
}

/// One painted tempo mark: `label` is the plain rounded BPM number for
/// a STEP event, with ` RAMP` appended for a ramp event (the tempo
/// card's STEP/RAMP vocabulary). The file's text idiom is ASCII
/// (`#` accidentals, TREBLE/BASS labels) drawn with the UI font, so no
/// quarter-note glyph is used — just the number, a small tick stroke
/// at the event beat (painted in `draw_notation`), and the RAMP word.
#[derive(Debug, Clone, PartialEq)]
struct NotationTempoMark {
    beat: f64,
    ramp: bool,
    label: String,
}

fn notation_tempo_label(bpm: f64, ramp: bool) -> String {
    let number = format!("{bpm:.0}");
    if ramp {
        format!("{number} RAMP")
    } else {
        number
    }
}

/// Tempo marks inside `[window_start, window_start + 64)` (the
/// default span), parsed from the engine's flat
/// `[beat, bpm, ramp, ...]` stream with the same `chunks_exact(3)`
/// shape as the tempo card's `parse_tempo_events` (a trailing partial
/// chunk is ignored). Non-finite/non-positive events are skipped;
/// input order is preserved.
#[allow(dead_code)] // the 64-beat reference the tempo-mark tests pin against
fn notation_tempo_marks(flat: &[f64], window_start: f64) -> Vec<NotationTempoMark> {
    notation_tempo_marks_span(flat, window_start, NOTATION_WINDOW_BEATS)
}

/// [`notation_tempo_marks`] at a selectable span: the painted window
/// end is `window_start + span`, so zooming changes which tempo marks
/// are inside exactly like it changes which notes and barlines are.
fn notation_tempo_marks_span(
    flat: &[f64],
    window_start: f64,
    window_beats: f64,
) -> Vec<NotationTempoMark> {
    let window_start = if window_start.is_finite() {
        window_start.max(0.0)
    } else {
        0.0
    };
    let window_end = window_start + sanitize_notation_window_beats(window_beats);
    flat.chunks_exact(3)
        .filter_map(|chunk| {
            let (beat, bpm, ramp) = (chunk[0], chunk[1], chunk[2] != 0.0);
            if !beat.is_finite()
                || !bpm.is_finite()
                || bpm <= 0.0
                || beat < window_start
                || beat >= window_end
            {
                return None;
            }
            Some(NotationTempoMark {
                beat,
                ramp,
                label: notation_tempo_label(bpm, ramp),
            })
        })
        .collect()
}

/// One rehearsal mark (batch 497): an arrange marker's label at
/// its beat, painted above the treble staff like a score rehearsal
/// letter. Labels paint verbatim (trimmed); markers with empty
/// labels or non-finite beats are skipped, as are markers outside
/// the painted window.
#[derive(Debug, Clone, PartialEq)]
struct NotationRehearsalMark {
    beat: f64,
    label: String,
}

fn notation_rehearsal_marks(
    markers: &[ArrangeMarker],
    window_start: f64,
    window_beats: f64,
) -> Vec<NotationRehearsalMark> {
    let window_start = if window_start.is_finite() {
        window_start.max(0.0)
    } else {
        0.0
    };
    let window_end = window_start + sanitize_notation_window_beats(window_beats);
    let mut marks: Vec<NotationRehearsalMark> = markers
        .iter()
        .filter_map(|marker| {
            let label = marker.label.trim();
            if !marker.beat.is_finite()
                || marker.beat < window_start
                || marker.beat >= window_end
                || label.is_empty()
            {
                return None;
            }
            Some(NotationRehearsalMark {
                beat: marker.beat,
                label: label.to_owned(),
            })
        })
        .collect();
    marks.sort_by(|a, b| {
        a.beat
            .total_cmp(&b.beat)
            .then_with(|| a.label.cmp(&b.label))
    });
    marks
}

/// One chord symbol (batch 504): a chord-lane event's name at
/// its beat (960 PPQN ticks), painted above the treble staff.
#[derive(Debug, Clone, PartialEq)]
struct NotationChordSymbol {
    beat: f64,
    label: String,
}

/// Parses chord symbols from `chord_track_json` output inside
/// the painted window (batch 504). Malformed JSON reads as an
/// empty lane; empty labels and out-of-window events are
/// skipped; multiple events at one beat all paint (declared).
fn notation_chord_symbols(
    json: &str,
    window_start: f64,
    window_beats: f64,
) -> Vec<NotationChordSymbol> {
    #[derive(serde::Deserialize)]
    struct ChordEventJson {
        tick: u64,
        #[serde(default)]
        name: String,
    }
    let window_start = if window_start.is_finite() {
        window_start.max(0.0)
    } else {
        0.0
    };
    let window_end = window_start + sanitize_notation_window_beats(window_beats);
    let Ok(events) = serde_json::from_str::<Vec<ChordEventJson>>(json) else {
        return Vec::new();
    };
    let mut symbols: Vec<NotationChordSymbol> = events
        .iter()
        .filter_map(|event| {
            let label = event.name.trim();
            let beat = event.tick as f64 / 960.0;
            if !beat.is_finite() || beat < window_start || beat >= window_end || label.is_empty() {
                return None;
            }
            Some(NotationChordSymbol {
                beat,
                label: label.to_owned(),
            })
        })
        .collect();
    symbols.sort_by(|a, b| {
        a.beat
            .total_cmp(&b.beat)
            .then_with(|| a.label.cmp(&b.label))
    });
    symbols
}

/// Sustain-pedal down spans (batch 524) from `(beat, is_down)`
/// CC64 events: down (value >= 64) opens a span, release
/// closes it; repeats while down merge, releases while up are
/// ignored. Spans are clamped to the window; a pedal already
/// down at the window start continues from the window edge,
/// and one still down at the end runs to the window end.
/// Events must be beat-sorted. Pure so the painter and tests
/// share one definition.
fn notation_pedal_spans(
    events: &[(f64, bool)],
    window_start: f64,
    window_end: f64,
) -> Vec<(f64, f64)> {
    let mut spans: Vec<(f64, f64)> = Vec::new();
    let mut down_from: Option<f64> = None;
    for &(beat, is_down) in events {
        if !beat.is_finite() || beat >= window_end {
            continue;
        }
        match (down_from, is_down) {
            (None, true) => down_from = Some(beat),
            (Some(start), false) => {
                let clipped_start = start.max(window_start);
                if beat > clipped_start {
                    spans.push((clipped_start, beat));
                }
                down_from = None;
            }
            _ => {}
        }
    }
    if let Some(start) = down_from {
        let clipped_start = start.max(window_start);
        if window_end > clipped_start {
            spans.push((clipped_start, window_end));
        }
    }
    spans
}

/// Final-barline beat (batch 534): the end of the last
/// measure (its start plus the prevailing meter length),
/// when it falls inside the window. Pure so placement policy
/// is testable without a scene.
fn notation_final_barline(
    meters: &[(f64, u8, u8)],
    measures: &[MeasureStart],
    window_start: f64,
    window_beats: f64,
) -> Option<f64> {
    let last = measures.last()?;
    let start = f64::from(last.beat);
    if !start.is_finite() {
        return None;
    }
    let (num, den) = crate::ui_shared::arrange_model::time_signature_at(meters, last.beat);
    let end = start + f64::from(num) * 4.0 / f64::from(den);
    let window_start = if window_start.is_finite() {
        window_start.max(0.0)
    } else {
        0.0
    };
    let window_end = window_start + sanitize_notation_window_beats(window_beats);
    (end > window_start + 1.0e-6 && end <= window_end).then_some(end)
}

/// Change barline beats (batch 535): beats where the meter
/// actually changes (prevailing comparison, 4/4 default) or a
/// key-signature timeline event lands — those barlines paint
/// double. Pure so placement policy is testable.
fn notation_change_barline_beats(
    meters: &[(f64, u8, u8)],
    key_events: &[hirari_core_bridge::project_contracts::KeySignatureEventContract],
) -> Vec<f64> {
    let mut beats: Vec<f64> = Vec::new();
    let mut prevailing: (u8, u8) = (4, 4);
    for &(beat, num, den) in meters {
        if beat.is_finite() && beat > 1.0e-6 && (num, den) != prevailing {
            beats.push(beat);
            prevailing = (num, den);
        }
    }
    for event in key_events {
        if event.beat.is_finite() && event.beat > 1.0e-6 {
            beats.push(event.beat);
        }
    }
    beats.sort_by(f64::total_cmp);
    beats.dedup_by(|a, b| (*a - *b).abs() <= 1.0e-6);
    beats
}

/// Repeat-barline beats (batch 566): the active cycle range's
/// endpoints inside `[window_start, window_end)` paint repeat
/// glyphs (forward repeat at the start, backward repeat at
/// the end). Inactive or inverted ranges paint nothing. Pure
/// so placement policy is testable.
fn notation_repeat_barlines(
    cycle_start: f64,
    cycle_end: f64,
    window_start: f64,
    window_end: f64,
) -> Vec<f64> {
    if !(cycle_end > cycle_start) || !cycle_start.is_finite() || !cycle_end.is_finite() {
        return Vec::new();
    }
    [cycle_start, cycle_end]
        .into_iter()
        .filter(|beat| *beat >= window_start && *beat < window_end)
        .collect()
}

/// Repeat barlines to paint (batch 572): `(beat, is_start)`
/// spans from the derived cycle range plus every authored
/// repeat section, deduplicated by (beat, direction) within
/// 1e-6 and window-filtered. A beat that is both an end and a
/// start keeps both entries (painted forward then backward —
/// declared v1). Pure so span policy is testable.
fn notation_repeat_barline_spans(
    cycle_start: f64,
    cycle_end: f64,
    authored: &[(f64, f64)],
    window_start: f64,
    window_end: f64,
) -> Vec<(f64, bool)> {
    let mut spans: Vec<(f64, bool)> = Vec::new();
    let mut push = |beat: f64, is_start: bool, spans: &mut Vec<(f64, bool)>| {
        if beat.is_finite() && beat >= window_start && beat < window_end {
            if !spans.iter().any(|(existing, existing_start)| {
                *existing_start == is_start && (existing - beat).abs() <= 1.0e-6
            }) {
                spans.push((beat, is_start));
            }
        }
    };
    if cycle_end > cycle_start {
        push(cycle_start, true, &mut spans);
        push(cycle_end, false, &mut spans);
    }
    for &(start, end) in authored {
        if end > start {
            push(start, true, &mut spans);
            push(end, false, &mut spans);
        }
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    spans
}

/// Volta brackets to paint (batch 566): one span per volta
/// start, per (staff, voice), ending at the earliest of the
/// next volta start, the cycle end, or the end of the start
/// note's own measure. Returns `(start_beat, end_beat,
/// ending)` with ending 1/2. Pure so span policy is testable.
fn notation_volta_brackets(
    layout: &[NotationLayoutNote],
    measures: &[MeasureStart],
    cycle_end: f64,
) -> Vec<(f64, f64, u8)> {
    let measure_end_after = |beat: f64| -> f64 {
        let mut beats: Vec<f64> = measures
            .iter()
            .map(|measure| f64::from(measure.beat))
            .filter(|b| b.is_finite())
            .collect();
        beats.sort_by(f64::total_cmp);
        beats.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
        if let Some(&next) = beats.iter().find(|&&b| b > beat + 1.0e-6) {
            return next;
        }
        let bar_len = if beats.len() > 1 {
            let last = beats[beats.len() - 1] - beats[beats.len() - 2];
            if last > 0.0 && last.is_finite() {
                last
            } else {
                4.0
            }
        } else {
            4.0
        };
        beat + bar_len
    };
    // Dedupe chord tones sharing (staff, voice, start).
    let mut starts: Vec<(bool, u8, f64, u8)> = layout
        .iter()
        .filter(|note| note.volta > 0)
        .map(|note| (note.steps >= 2, note.voice, note.start_beat, note.volta))
        .collect();
    starts.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)));
    starts.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1 && (a.2 - b.2).abs() <= 1.0e-6);
    let mut out: Vec<(f64, f64, u8)> = Vec::new();
    for (i, (on_treble, voice, start, ending)) in starts.iter().enumerate() {
        let mut end = measure_end_after(*start);
        if let Some(next) = starts
            .iter()
            .skip(i + 1)
            .find(|candidate| candidate.0 == *on_treble && candidate.1 == *voice)
        {
            end = end.min(next.2);
        }
        if cycle_end > *start {
            end = end.min(cycle_end);
        }
        if end > *start {
            out.push((*start, end, *ending));
        }
    }
    out
}

/// Measure numbers to paint (batch 529): every measure start
/// inside `[window_start, window_end)` with its project
/// number. Pure so placement policy is testable.
fn notation_measure_numbers(
    measures: &[MeasureStart],
    window_start: f64,
    window_beats: f64,
) -> Vec<(f64, i32)> {
    let window_start = if window_start.is_finite() {
        window_start.max(0.0)
    } else {
        0.0
    };
    let window_end = window_start + sanitize_notation_window_beats(window_beats);
    measures
        .iter()
        .filter_map(|measure| {
            let beat = f64::from(measure.beat);
            (beat.is_finite()
                && beat >= window_start - 1.0e-6
                && beat < window_end
                && measure.number > 0)
                .then_some((beat, measure.number))
        })
        .collect()
}

/// Time-signature glyphs to paint (batch 528): the prevailing
/// meter at the window start (marked initial) plus every
/// meter change strictly inside the window. Meters are
/// `(beat, numerator, denominator)` triples from
/// `valid_time_signatures`; the prevailing meter defaults to
/// 4/4 before the first event (the `time_signature_at`
/// convention). Pure so placement policy is testable.
fn notation_time_signatures(
    meters: &[(f64, u8, u8)],
    window_start: f64,
    window_beats: f64,
) -> Vec<(f64, u8, u8, bool)> {
    let window_start = if window_start.is_finite() {
        window_start.max(0.0)
    } else {
        0.0
    };
    let window_end = window_start + sanitize_notation_window_beats(window_beats);
    let mut prevailing: (u8, u8) = (4, 4);
    for &(beat, num, den) in meters {
        if beat.is_finite() && beat <= window_start + 1.0e-6 {
            prevailing = (num, den);
        }
    }
    let mut out: Vec<(f64, u8, u8, bool)> = vec![(window_start, prevailing.0, prevailing.1, true)];
    for &(beat, num, den) in meters {
        if !beat.is_finite() || beat <= window_start + 1.0e-6 || beat >= window_end {
            continue;
        }
        if (num, den) != prevailing {
            out.push((beat, num, den, false));
            prevailing = (num, den);
        }
    }
    out
}

/// Diatonic step of a chromatic pitch, with C4 == 0 and 7 steps per
/// octave. Black keys share the step of the white key below them
/// (`DIATONIC` repeats each natural's step for its sharp), so the
/// painted row of e.g. C#4 is exactly C4's row plus the `#` glyph.
const DIATONIC: [i32; 12] = [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6];

fn diatonic_steps(pitch: u8) -> i32 {
    ((pitch / 12) as i32 - 5) * 7 + DIATONIC[(pitch % 12) as usize]
}

/// The natural (white-key) pitch on a diatonic step: step 0 -> C4 (60),
/// inverse of [`diatonic_steps`] restricted to natural pitches. Steps
/// clamp to the range whose naturals span MIDI 0..=127 (steps -35..=39),
/// so a click far above/below the staves clamps like the piano roll's
/// pitch window instead of wrapping.
fn natural_pitch_for_steps(steps: i32) -> u8 {
    const NATURAL_OFFSETS: [i32; 7] = [0, 2, 4, 5, 7, 9, 11]; // C D E F G A B
    let steps = steps.clamp(-35, 39);
    let octave = steps.div_euclid(7);
    let index = steps.rem_euclid(7) as usize;
    (60 + octave * 12 + NATURAL_OFFSETS[index]) as u8
}

/// One key-signature glyph as painted after the clef label: the
/// diatonic staff step its accidental sits on and the ASCII symbol
/// (`#` sharp, `b` flat, following this file's text idiom).
#[derive(Debug, Clone, Copy, PartialEq)]
struct NotationSignatureGlyph {
    steps: i32,
    symbol: &'static str,
}
