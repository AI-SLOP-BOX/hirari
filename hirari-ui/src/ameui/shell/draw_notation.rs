//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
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

/// Painted geometry of one notation canvas, shared by the painter and
/// the pointer hit-test so the two cannot drift. Scene coordinates are
/// absolute window pixels (offset by the canvas `bounds` origin);
/// pointer events are canvas-local, so the `*_at_local_*` inverses take
/// local coordinates and add the origin back.
#[derive(Debug, Clone, PartialEq)]
struct NotationGeometry {
    x0: f64,
    y0: f64,
    px_per_beat: f64,
    /// Absolute beat at the canvas left edge. The paint recomputes it
    /// each frame (see [`resolve_notation_window_start`]: the manual
    /// override while follow is off, else the follow-playhead
    /// hysteresis) and stashes the whole geometry for the pointer
    /// handler, so painting and hit-testing share exactly one window
    /// offset.
    window_start: f64,
    /// Canvas width in px, kept so [`Self::with_window_beats`] can
    /// re-derive `px_per_beat` for a zoom without the painter having
    /// to thread the bounds through again.
    width: f64,
    /// Visible span in beats (one of [`NOTATION_WINDOW_SPANS`]),
    /// selected by the header zoom cycler. The painter's notes/barline/
    /// playhead filters and the pointer handler's visible set all end
    /// at [`Self::window_end`], never a fixed 64.
    window_beats: f64,
    line_w: f64,
    treble_top: f64,
    bass_top: f64,
    /// Content-aware horizontal spacing knots (batch 597):
    /// `(beat, px offset from window left)` pairs covering the
    /// window, built from note onsets/durations (Gould-style
    /// sqrt weights). `None` keeps the linear mapping.
    spacing: Option<std::sync::Arc<Vec<(f64, f64)>>>,
}

impl NotationGeometry {
    fn new(x0: f64, y0: f64, width: f64, height: f64) -> Self {
        let line_w = 6.0;
        let treble_bottom = y0 + height * 0.40;
        let bass_bottom = y0 + height * 0.90;
        Self {
            x0,
            y0,
            px_per_beat: width / NOTATION_WINDOW_BEATS,
            window_start: 0.0,
            width,
            window_beats: NOTATION_WINDOW_BEATS,
            line_w,
            treble_top: treble_bottom - 4.0 * line_w,
            bass_top: bass_bottom - 4.0 * line_w,
            spacing: None,
        }
    }

    /// This geometry zoomed to `window_beats` (sanitized to a
    /// selectable span): `px_per_beat` is re-derived as canvas width /
    /// span, so at 640px the spans 32/64/128 paint at exactly
    /// 20/10/5 px per beat and every window-relative helper
    /// (`x_for_beat`, `beat_at_local_x`, the hit test's head width)
    /// follows without further changes.
    fn with_window_beats(mut self, window_beats: f64) -> Self {
        self.window_beats = sanitize_notation_window_beats(window_beats);
        if self.width > 0.0 {
            self.px_per_beat = self.width / self.window_beats;
        }
        self
    }

    /// Absolute beat at the canvas right edge (exclusive, like note
    /// and barline visibility): the end every window filter uses.
    fn window_end(&self) -> f64 {
        self.window_start + self.window_beats
    }

    /// This geometry shifted so `window_start` (sanitized to a finite,
    /// non-negative beat) lands on the canvas left edge.
    fn with_window_start(mut self, window_start: f64) -> Self {
        self.window_start = if window_start.is_finite() {
            window_start.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Attaches content-aware spacing (batch 597) built from
    /// `(start_beat, length_beats)` notes plus measure-start
    /// beats. No notes in the window keeps linear spacing.
    fn with_spacing_notes(mut self, notes: &[(f64, f64)], measure_beats: &[f64]) -> Self {
        if let Some(knots) = notation_spacing_knots(
            notes,
            measure_beats,
            self.window_start,
            self.window_beats,
            self.width,
        ) {
            self.spacing = Some(std::sync::Arc::new(knots));
        }
        self
    }

    fn treble_bottom(&self) -> f64 {
        self.treble_top + 4.0 * self.line_w
    }

    /// Absolute y of a diatonic step, exactly as painted: steps >= 2
    /// ride the treble staff (step 2 = bottom line, step 10 = top line),
    /// steps below ride the bass staff (step -2 = top line, step -10 =
    /// bottom line), each step `line_w / 2` below the previous.
    fn y_for_steps(&self, steps: i32) -> f64 {
        if steps >= 2 {
            self.treble_top + (10.0 - steps as f64) * (self.line_w / 2.0)
        } else {
            self.bass_top + (-2.0 - steps as f64) * (self.line_w / 2.0)
        }
    }

    fn y_for_pitch(&self, pitch: u8) -> f64 {
        self.y_for_steps(diatonic_steps(pitch))
    }

    fn x_for_beat(&self, beat: f64) -> f64 {
        if let Some(knots) = &self.spacing {
            return self.x0 + spacing_offset_at(knots, beat);
        }
        self.x0 + (beat - self.window_start) * self.px_per_beat
    }

    /// Beat at a canvas-local x (inverse of [`Self::x_for_beat`]),
    /// clamped at the window's left edge (the windowed form of the old
    /// beat-0 clamp).
    fn beat_at_local_x(&self, x: f64) -> f32 {
        if let Some(knots) = &self.spacing {
            if x.is_finite() {
                let beat = spacing_beat_at(knots, x);
                return beat.max(self.window_start.max(0.0)) as f32;
            }
            return self.window_start.max(0.0) as f32;
        }
        if self.px_per_beat > 0.0 && x.is_finite() {
            (self.window_start + x / self.px_per_beat).max(self.window_start.max(0.0)) as f32
        } else {
            self.window_start.max(0.0) as f32
        }
    }

    /// Diatonic step at a canvas-local y (inverse of
    /// [`Self::y_for_steps`]). The staff split is the midpoint between
    /// the treble bottom line and the bass top line, so the gap between
    /// the staves resolves to the nearest staff's edge steps (D4/E4) and
    /// drags crossing the gap change pitch monotonically. The result
    /// clamps to the steps of MIDI 0..=127.
    fn steps_at_local_y(&self, y: f64) -> i32 {
        if !y.is_finite() {
            return 0;
        }
        let y_abs = self.y0 + y;
        let half_step = self.line_w / 2.0;
        let steps = if y_abs <= (self.treble_bottom() + self.bass_top) / 2.0 {
            (10.0 - (y_abs - self.treble_top) / half_step).round()
        } else {
            (-2.0 - (y_abs - self.bass_top) / half_step).round()
        };
        (steps as i32).clamp(-35, 39)
    }

    /// Pitch a click on an empty staff position adds: the natural pitch
    /// of the clicked step. Clicking a staff line/space cannot spell an
    /// accidental (accidentals are display-only glyphs here, spelled
    /// under the key signature at paint time), so black keys are added
    /// by dragging an existing note or in the piano roll, not from
    /// empty notation clicks — that is the shipped v1 scope.
    fn pitch_at_local_y(&self, y: f64) -> u8 {
        natural_pitch_for_steps(self.steps_at_local_y(y))
    }
}

/// The geometry of the last notation paint. The pointer handler runs
/// without the canvas bounds, so the paint stashes them here (the
/// thread-local precedents are the comp-lane drag in `canvas_impl` and
/// the ghost-notes toggle in `draw_piano`). A press before the first
/// paint falls back to a 640x260 canvas at the origin.
thread_local! {
    static NOTATION_GEOMETRY: std::cell::RefCell<Option<NotationGeometry>> =
        const { std::cell::RefCell::new(None) };
    /// Theme of the last notation paint, for offscreen score export
    /// (the export closure cannot borrow the live canvas context).
    static NOTATION_THEME: std::cell::RefCell<Option<ame_ui::theme::Theme>> =
        const { std::cell::RefCell::new(None) };
}

fn notation_last_theme() -> ame_ui::theme::Theme {
    NOTATION_THEME
        .with(|cell| *cell.borrow())
        .unwrap_or_default()
}

fn store_notation_geometry(geometry: NotationGeometry) {
    NOTATION_GEOMETRY.with(|cell| *cell.borrow_mut() = Some(geometry));
}

fn notation_geometry_snapshot() -> Option<NotationGeometry> {
    NOTATION_GEOMETRY.with(|cell| cell.borrow().clone())
}

/// Session-only notation view state: whether the window follows the
/// playhead, the manual window-start override a scroll stashes, and
/// the selected window span. The default (`follow: true`, no override,
/// 64 beats) is byte-identical to the pre-scroll/zoom behavior — the
/// window follows the playhead with the original hysteresis at the
/// original span. Lives in a thread-local beside
/// [`NOTATION_GEOMETRY`] following the same stash pattern (the
/// header buttons in `view.rs` run in press closures that cannot
/// borrow the app, so the state they drive has to be reachable
/// without it; the paint and the scene-revision query read it back
/// on the UI thread). No prefs persistence this wave: a relaunch
/// starts following at 64 beats again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::ameui) struct NotationViewState {
    /// Follow-playhead is on: the paint resolves the window through
    /// the hysteresis even if a stale manual override is stashed.
    pub(in crate::ameui) follow: bool,
    /// Explicit window-start override set by a manual scroll (or by
    /// switching follow off, which freezes the then-current window).
    /// Cleared when follow is re-engaged.
    pub(in crate::ameui) manual_start: Option<f64>,
    /// Selected window span in beats (see [`NOTATION_WINDOW_SPANS`]).
    pub(in crate::ameui) window_beats: f64,
    /// Score-PDF paper selection (batch 547): 0=A4 landscape,
    /// 1=A4 portrait, 2=Letter landscape (see
    /// [`notation_pdf_paper`]). Session-only like the span.
    pub(in crate::ameui) pdf_paper: u8,
}

impl Default for NotationViewState {
    fn default() -> Self {
        Self {
            follow: true,
            manual_start: None,
            window_beats: NOTATION_WINDOW_BEATS,
            pdf_paper: 0,
        }
    }
}

thread_local! {
    static NOTATION_VIEW: std::cell::RefCell<NotationViewState> = const {
        std::cell::RefCell::new(NotationViewState {
            follow: true,
            manual_start: None,
            window_beats: NOTATION_WINDOW_BEATS,
            pdf_paper: 0,
        })
    };
}

/// Snapshot of the session notation view state (the header row reads
/// it to label its FOLLOW/zoom controls; the paint resolves through
/// it every frame).
pub(in crate::ameui) fn notation_view_snapshot() -> NotationViewState {
    NOTATION_VIEW.with(|cell| *cell.borrow())
}

/// Score-PDF paper sizes in points (batch 547): 0 = A4
/// landscape (the batch-543 default), 1 = A4 portrait,
/// 2 = Letter landscape. Unknown indexes fall back to A4
/// landscape. Pure so writers and tests share one table.
pub(in crate::ameui) fn notation_pdf_paper(index: u8) -> (u32, u32) {
    match index {
        1 => (595, 842),
        2 => (792, 612),
        _ => (NOTATION_PDF_PAGE_WIDTH_PT, NOTATION_PDF_PAGE_HEIGHT_PT),
    }
}

/// Short header label for [`notation_pdf_paper`]'s selection.
pub(in crate::ameui) fn notation_pdf_paper_label(index: u8) -> &'static str {
    match index {
        1 => "A4-P",
        2 => "LET-L",
        _ => "A4-L",
    }
}

/// Cycle the score-PDF paper selection (header cycler);
/// returns the new index. Session-only, like the span.
pub(in crate::ameui) fn notation_view_cycle_pdf_paper() -> u8 {
    NOTATION_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        view.pdf_paper = (view.pdf_paper + 1) % 3;
        view.pdf_paper
    })
}

/// Systems stacked per page in all-pages exports (batch 548):
/// 2 on landscape paper, 3 on portrait. Pure so the raster
/// and vector writers share the pagination geometry.
fn notation_pdf_systems_per_page(paper: (u32, u32)) -> usize {
    if paper.1 > paper.0 {
        3
    } else {
        2
    }
}

/// One system slot on a page as `(x, y_bottom, w, h)` in PDF
/// points (origin bottom-left): the page's 36pt-margin content
/// box split into [`notation_pdf_systems_per_page`] slots with
/// 12pt gaps; each slot aspect-fits the given image aspect
/// (width-capped, left-aligned at the margin). Slot 0 is the TOP
/// system. Pure so both writers and tests share the layout.
fn notation_pdf_system_slot(paper: (u32, u32), aspect: f64, index: usize) -> (f64, f64, f64, f64) {
    let (page_w, page_h) = (f64::from(paper.0), f64::from(paper.1));
    let avail_w = page_w - 72.0;
    let avail_h = page_h - 72.0;
    let gap = 12.0;
    let n = notation_pdf_systems_per_page(paper) as f64;
    let mut disp_h = (avail_h - (n - 1.0) * gap) / n;
    let mut disp_w = disp_h * aspect;
    if disp_w > avail_w {
        disp_w = avail_w;
        disp_h = disp_w / aspect;
    }
    // Batch 552: systems left-align at the margin (engraved
    // convention) instead of centering — with per-system
    // natural widths narrower systems end short at the right.
    let x = 36.0;
    let y_bottom = page_h - 36.0 - (index as f64) * (disp_h + gap) - disp_h;
    (x, y_bottom, disp_w, disp_h)
}

/// Logical px-per-beat for all-pages systems (batch 552):
/// the 1280px/64-beat export reference, held constant across
/// systems by sizing each system canvas proportionally to
/// its span. Pure so writers and tests share the rule.
const NOTATION_PDF_PX_PER_BEAT: f64 = 20.0;

fn notation_pdf_system_canvas_width(span_beats: f64) -> u32 {
    if !span_beats.is_finite() || span_beats <= 0.0 {
        return NOTATION_EXPORT_WIDTH;
    }
    let w = (span_beats * NOTATION_PDF_PX_PER_BEAT).round();
    w.clamp(200.0, 4096.0) as u32
}

/// Target system span, in beats, for all-pages exports
/// (batch 569 engraved pagination): the span whose natural
/// canvas ([`NOTATION_PDF_PX_PER_BEAT`] per beat at the fixed
/// export height) aspect-fills one page slot of `paper`, so a
/// full system reaches the right margin at constant note
/// spacing instead of ending short. Pure; clamped to the
/// 128-beat system clamp.
fn notation_pdf_system_target_beats(paper: (u32, u32)) -> f64 {
    (notation_pdf_system_target_canvas_width(paper) / NOTATION_PDF_PX_PER_BEAT).clamp(16.0, 128.0)
}

/// Canvas width whose aspect exactly fills one page slot of
/// `paper` (batch 570): slot aspect at the fixed export
/// height. Pure.
fn notation_pdf_system_target_canvas_width(paper: (u32, u32)) -> f64 {
    let (page_w, page_h) = (f64::from(paper.0), f64::from(paper.1));
    let avail_w = (page_w - 72.0).max(1.0);
    let avail_h = (page_h - 72.0).max(1.0);
    let n = notation_pdf_systems_per_page(paper) as f64;
    let slot_h = ((avail_h - (n - 1.0) * 12.0) / n).max(1.0);
    (avail_w / slot_h) * f64::from(NOTATION_EXPORT_HEIGHT)
}

/// System canvas width with engraved justification (batch
/// 570): a justified (non-final) system is rendered at the
/// slot-filling target width so its right edge meets the
/// margin, with the stretch bounded to 0.8x..=1.5x of the
/// natural width (declared safeguard against absurd spacing
/// on very short/long systems). The final system keeps its
/// natural width, left-aligned like an engraved last system.
/// Pure so both writers and tests share the rule.
fn notation_pdf_system_canvas_width_justified(
    span_beats: f64,
    paper: (u32, u32),
    justified: bool,
) -> u32 {
    let natural = notation_pdf_system_canvas_width(span_beats);
    if !justified || !span_beats.is_finite() || span_beats <= 0.0 {
        return natural;
    }
    let natural_f = f64::from(natural);
    let target = notation_pdf_system_target_canvas_width(paper);
    let mut width = target.clamp(natural_f * 0.8, natural_f * 1.5);
    // Snap integral spans so the 3x raster scale lands on an
    // integer px-per-beat (width*3 divisible by the span):
    // fractional spacing phases defeat Flate compression in
    // the raster writer (measured 3.2x file growth). Widths
    // stay within half a step of the slot target.
    if (span_beats - span_beats.round()).abs() < 1.0e-9 && span_beats >= 1.0 {
        let span_i = span_beats.round() as u32;
        let step = f64::from(if span_i % 3 == 0 { span_i / 3 } else { span_i });
        if step >= 1.0 {
            width = (width / step).round() * step;
            width = width.clamp(natural_f * 0.8, natural_f * 1.5);
        }
    }
    width.round().clamp(200.0, 4096.0) as u32
}

/// The window start currently in effect: the manual override while
/// follow is off, else the last painted window start from the
/// geometry stash (0.0 before the first paint). The header uses it
/// to disable scroll-left at beat 0.
pub(in crate::ameui) fn notation_resolved_window_start() -> f64 {
    let view = notation_view_snapshot();
    if !view.follow {
        if let Some(manual_start) = view.manual_start {
            return sanitize_notation_start(manual_start, 0.0);
        }
    }
    notation_geometry_snapshot().map_or(0.0, |geometry| geometry.window_start)
}

/// Re-engage or break follow-playhead. Turning follow on clears the
/// manual override (the next paint hysteresis-resolves from the last
/// painted window, so a playhead still inside the manual window
/// keeps it); turning it off freezes the currently painted window as
/// the override, so the view does not jump at the moment of the
/// toggle. Returns the new state.
pub(in crate::ameui) fn notation_view_set_follow(follow: bool) -> NotationViewState {
    let frozen_start = notation_resolved_window_start();
    NOTATION_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        if follow {
            view.follow = true;
            view.manual_start = None;
        } else {
            if view.follow {
                view.manual_start = Some(sanitize_notation_start(frozen_start, 0.0));
            }
            view.follow = false;
        }
        *view
    })
}

/// Toggle follow-playhead (the header FOLLOW button); returns the new
/// follow value.
pub(in crate::ameui) fn notation_view_toggle_follow() -> bool {
    let follow = !notation_view_snapshot().follow;
    notation_view_set_follow(follow).follow
}

/// Scroll the window by `delta_beats` (the header ◀ ▶ buttons pass
/// ∓16): sets an explicit manual override from the currently
/// resolved start and breaks follow, so the playhead can sit
/// elsewhere while a distant section is inspected. The result clamps
/// at beat 0 and there is no upper clamp (scrolling past the end
/// shows empty staff until FOLLOW is re-engaged). Returns the new
/// window start.
pub(in crate::ameui) fn notation_view_scroll_by(delta_beats: f64) -> f64 {
    let base = notation_resolved_window_start();
    let new_start = if delta_beats.is_finite() {
        sanitize_notation_start(base + delta_beats, base)
    } else {
        sanitize_notation_start(base, 0.0)
    };
    NOTATION_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        view.follow = false;
        view.manual_start = Some(new_start);
    });
    new_start
}

/// Cycle the window span 32 -> 64 -> 128 -> 32 (the header zoom
/// button); follow/manual state is untouched, so zooming a manual
/// window keeps its left edge and a followed window keeps its
/// hysteresis base at the new span. Returns the new span.
pub(in crate::ameui) fn notation_view_cycle_zoom() -> f64 {
    NOTATION_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        view.window_beats = cycle_notation_window_beats(view.window_beats);
        view.window_beats
    })
}

/// Step the notation window span one notch up (zoom in -> 32) or down
/// (zoom out -> 128) with end clamping (the wheel sibling of the
/// header zoom cycler). Returns the new span.
pub(in crate::ameui) fn notation_view_step_zoom(zoom_in: bool) -> f64 {
    NOTATION_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        let current = sanitize_notation_window_beats(view.window_beats);
        let index = NOTATION_WINDOW_SPANS
            .iter()
            .position(|span| (*span - current).abs() < 1.0e-6)
            .unwrap_or(1);
        let next_index = if zoom_in {
            index.saturating_sub(1)
        } else {
            (index + 1).min(NOTATION_WINDOW_SPANS.len() - 1)
        };
        view.window_beats = NOTATION_WINDOW_SPANS[next_index];
        view.window_beats
    })
}

/// Wheel scroll for the notation canvas: `delta_px` is the logical
/// pixel wheel delta (positive follows the platform); returns the new
/// status line when the window moved. Uses the painted geometry's
/// px-per-beat, falling back to the default 640px/64-beat geometry if
/// no frame has been painted yet.
pub(in crate::ameui) fn notation_view_scroll_wheel(delta_px: f64) -> Option<String> {
    let geometry = notation_geometry_snapshot()
        .unwrap_or_else(|| NotationGeometry::new(0.0, 0.0, 640.0, 260.0));
    if geometry.px_per_beat <= 0.0 || !delta_px.is_finite() || delta_px == 0.0 {
        return None;
    }
    let start = notation_view_scroll_by(-delta_px / geometry.px_per_beat);
    Some(format!("SCORE WINDOW FROM {start:.0} BEATS"))
}

/// The notation canvas scene revision: the piano revision folded with
/// the resolved window start, span and follow flag. The notation
/// canvas shares the piano revision token, but a scroll/zoom press
/// changes no engine or selection state the poll snapshot diffs — and
/// while paused the playhead does not move either — so without this
/// fold a header scroll would relabel the header yet leave the
/// canvas stale until playback next bumped the piano revision. The
/// fold is pure (reads both thread-locals, consumes nothing), as
/// `canvas_scene_revision` requires.
pub(in crate::ameui) fn notation_scene_revision(piano_revision: u64) -> u64 {
    let view = notation_view_snapshot();
    let start_milli = (notation_resolved_window_start() * 1000.0) as u64;
    let span_milli = (sanitize_notation_window_beats(view.window_beats) * 1000.0) as u64;
    let follow_bit = u64::from(view.follow);
    piano_revision
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(span_milli)
        .wrapping_add(start_milli.wrapping_mul(31))
        .wrapping_add(follow_bit)
}

/// Global `piano_notes` index of the painted note under a canvas-local
/// point, if any. `visible` carries `(global_index, note)` pairs for the
/// active track inside the geometry's window span starting at
/// `window_start` (the notes the paint shows).
///
/// A note hits when the click resolves to its spelled diatonic step
/// under the signature active at the note's onset (the pitch-row
/// mapping exactly as painted, so
/// C# hits on C's row and Eb on E's row) and
/// either lands within half a beat of its painted head — the head is
/// drawn at the note start only, minimum 6px like the piano roll's other
/// tolerances — or inside its `[start, start + length)` span, the same
/// body test as the piano roll's `note_at`. Note a press exactly on
/// the end beat therefore misses an otherwise isolated note (a gap
/// belongs to the next event in piano-roll ordering); callers that
/// give the end edge its own gesture (the notation resize handle,
/// batch 447) must check that handle before this generic hit test.
/// The nearest head wins when rows/notes overlap.
fn notation_note_at(
    geometry: &NotationGeometry,
    key_events: &[hirari_core_bridge::project_contracts::KeySignatureEventContract],
    fallback_key: KeySignatureContract,
    visible: &[(usize, PianoNote)],
    x: f64,
    y: f64,
    ottava_shifts: &[(usize, i32)],
) -> Option<usize> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let click_step = geometry.steps_at_local_y(y);
    let beat = geometry.beat_at_local_x(x);
    let click_x = geometry.x0 + x;
    let head_half_width = (geometry.px_per_beat * 0.5).max(6.0);
    let mut best: Option<(f64, usize)> = None;
    for (index, note) in visible {
        let signature = hirari_core_bridge::project_contracts::key_signature_at(
            key_events,
            f64::from(note.start_beat.max(0.0)),
            fallback_key,
        );
        // Batch 502: spanned heads paint one octave displaced;
        // the hit row follows the displayed steps.
        let displayed_steps = notation_note_spelling(note.pitch, signature).steps
            + ottava_shift_for(ottava_shifts, *index);
        if displayed_steps != click_step {
            continue;
        }
        let head_x = geometry.x_for_beat(f64::from(note.start_beat.max(0.0)));
        let dx = (click_x - head_x).abs();
        let in_head = dx <= head_half_width;
        let in_body = note.length_beats > 0.0
            && beat >= note.start_beat
            && beat < note.start_beat + note.length_beats;
        if (in_head || in_body) && best.is_none_or(|(best_dx, _)| dx < best_dx) {
            best = Some((dx, *index));
        }
    }
    best.map(|(_, index)| index)
}

/// Resize handle test (batch 447): the press lands within
/// `handle_px` of the note's end beat (`start + length`) on the
/// note's own staff row. Pure so the pointer handler and tests
/// share one definition. The head itself is never a resize handle.
fn notation_resize_hit(
    geometry: &NotationGeometry,
    key_events: &[hirari_core_bridge::project_contracts::KeySignatureEventContract],
    fallback_key: KeySignatureContract,
    note: &PianoNote,
    shift: i32,
    x: f64,
    y: f64,
    handle_px: f64,
) -> bool {
    if !x.is_finite() || !y.is_finite() || note.length_beats <= 0.0 {
        return false;
    }
    // Same row the head paints on (spelled steps, key-aware).
    let signature = hirari_core_bridge::project_contracts::key_signature_at(
        key_events,
        f64::from(note.start_beat.max(0.0)),
        fallback_key,
    );
    if geometry.steps_at_local_y(y) != notation_note_spelling(note.pitch, signature).steps + shift {
        return false;
    }
    let start = f64::from(note.start_beat.max(0.0));
    let end_x = geometry.x_for_beat(start + f64::from(note.length_beats));
    let click_x = geometry.x0 + x;
    (click_x - end_x).abs() <= handle_px.max(0.0)
}

/// Indices (into `visible`) whose painted head/body intersects the
/// marquee rect (batch 448), in `visible` order. Pure so the pointer
/// handler and tests share one definition.
///
/// A note is hit when its sounding span `[start, start+length)` in
/// canvas x overlaps the rect's x span AND its spelled row
/// (`notation_note_spelling(...).steps`, key-aware — the same row
/// `notation_note_at` resolves) falls within the rect's step span
/// between the two corner rows. Non-finite corners/lengths never
/// hit; a zero-length note still hits on its head point when the
/// point lies inside the rect. Track filtering is the caller's
/// `visible` set (already track-scoped), exactly like
/// `notation_note_at`.
fn notation_notes_in_marquee(
    geometry: &NotationGeometry,
    key_events: &[hirari_core_bridge::project_contracts::KeySignatureEventContract],
    fallback_key: KeySignatureContract,
    visible: &[(usize, PianoNote)],
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    ottava_shifts: &[(usize, i32)],
) -> Vec<usize> {
    if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
        return Vec::new();
    }
    let (min_x, max_x) = (x1.min(x2), x1.max(x2));
    let step_i = geometry.steps_at_local_y(y1);
    let step_j = geometry.steps_at_local_y(y2);
    let (min_step, max_step) = (step_i.min(step_j), step_i.max(step_j));
    let rect_left_beat = f64::from(geometry.beat_at_local_x(min_x));
    let rect_right_beat = f64::from(geometry.beat_at_local_x(max_x));
    visible
        .iter()
        .filter_map(|(index, note)| {
            let signature = hirari_core_bridge::project_contracts::key_signature_at(
                key_events,
                f64::from(note.start_beat.max(0.0)),
                fallback_key,
            );
            let steps = notation_note_spelling(note.pitch, signature).steps
                + ottava_shift_for(ottava_shifts, *index);
            if steps < min_step || steps > max_step {
                return None;
            }
            let start = f64::from(note.start_beat.max(0.0));
            let end = start + f64::from(note.length_beats.max(0.0));
            let overlaps_x = if note.length_beats > 0.0 {
                start < rect_right_beat && end > rect_left_beat
            } else {
                // Zero/negative length: the head point itself.
                start >= rect_left_beat && start <= rect_right_beat
            };
            overlaps_x.then_some(*index)
        })
        .collect()
}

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

/// Engraved system windows for all-pages exports (batch 551
/// whole-bar tiling; batch 569 paper-aware breaks; DP
/// whole-score optimisation replaces the batch 569/570/579
/// greedy fill): candidate breaks are unit boundaries only —
/// whole bars, plus the batch-565 128-beat continuations of a
/// single bar longer than the clamp, each continuation forced
/// to be its own system. A dynamic program then tiles every
/// unit into consecutive systems minimising, per non-final
/// system, the squared deviation of its span from
/// [`notation_pdf_system_target_beats`] for the paper (so a
/// full system fills the slot width at constant spacing). The
/// final system is weakened, not free: a short final system
/// costs nothing (the engraved last system, naturally short
/// and left-aligned), but its over-target excess is still
/// squared, so one oversized final system cannot absorb the
/// whole score for free. A segment still respects the
/// 128-beat clamp and [`NOTATION_PDF_MAX_BARS_PER_SYSTEM`].
///
/// Batch 570/579 desired breaks (from `break_beats`,
/// canonicalized here — rehearsal marks plus meter/key change
/// beats) become a soft discount instead of the former
/// half-target gate: a system starting exactly at a marked
/// bar start subtracts `(target / 2)^2` from its cost, so an
/// isolated mark wins its break roughly when the preceding
/// system would cover at least half the target — the old
/// rule as an emergent trade-off, now weighed against every
/// other system. Breaks inside a bar never apply (declared
/// v1; candidate breaks are bar/unit boundaries only), and
/// forced chunk continuations earn no discount.
///
/// Coverage runs to the first bar boundary at-or-after
/// `end_beat` (bar starts extrapolate past the measure list
/// at the last bar length), so systems tile without overlap
/// or gaps and the final system ends at the music instead of
/// being padded to the target as the greedy fill did.
/// Without a measure map this falls back to the batch-546
/// snapped span multiples. Unit generation is bounded by
/// `max_systems * NOTATION_PDF_MAX_BARS_PER_SYSTEM` units and
/// the output truncated to `max_systems`, so pages stay
/// within [`NOTATION_PDF_MAX_PAGES`] at 2 systems per page
/// even for pathological inputs. Pure so pagination is
/// pinned in tests.
fn notation_pdf_system_windows(
    end_beat: f64,
    measure_starts: &[MeasureStart],
    fallback_span: f64,
    paper: (u32, u32),
    break_beats: &[f64],
) -> Vec<(f64, f64)> {
    let fallback = sanitize_notation_window_beats(fallback_span);
    let mut bars: Vec<f64> = measure_starts
        .iter()
        .map(|measure| f64::from(measure.beat))
        .filter(|beat| beat.is_finite() && *beat >= 0.0)
        .collect();
    bars.sort_by(f64::total_cmp);
    bars.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    if bars.is_empty() {
        return notation_pdf_page_starts(end_beat, fallback_span, &[])
            .into_iter()
            .map(|start| (start, fallback))
            .collect();
    }
    let end = if end_beat.is_finite() && end_beat > 0.0 {
        end_beat
    } else {
        0.0
    };
    let last_bar_len = if bars.len() > 1 {
        let len = bars[bars.len() - 1] - bars[bars.len() - 2];
        if len > 0.0 && len.is_finite() {
            len
        } else {
            4.0
        }
    } else {
        4.0
    };
    let bar_at = |index: usize| -> f64 {
        if index < bars.len() {
            bars[index]
        } else {
            bars[bars.len() - 1] + last_bar_len * ((index - (bars.len() - 1)) as f64)
        }
    };
    let max_systems = NOTATION_PDF_MAX_PAGES * 2;
    // Batch 570/579: canonical break beats (sorted, deduped;
    // non-finite/negative dropped).
    let mut marks: Vec<f64> = break_beats
        .iter()
        .copied()
        .filter(|beat| beat.is_finite() && *beat >= 0.0)
        .collect();
    marks.sort_by(f64::total_cmp);
    marks.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    let is_marker = |beat: f64| {
        // Sorted marks: probe the insertion neighbourhood.
        let probe = marks.binary_search_by(|mark| mark.total_cmp(&beat));
        let index = probe.unwrap_or_else(|index| index);
        [index.wrapping_sub(1), index, index + 1]
            .iter()
            .filter_map(|&candidate| marks.get(candidate))
            .any(|mark| (mark - beat).abs() < 1.0e-6)
    };
    // Atomic units: whole bars, with a bar longer than the
    // 128-beat clamp cut into 128-beat continuations (batch
    // 565; chunks starting at/after `end` are dropped, as
    // before). Each tuple is (start, end, bar_index,
    // is_chunk_piece). Generation stops at the first bar
    // starting at/after `end`, so the last unit ends at the
    // first boundary at-or-after `end` (or at the last chunk
    // containing `end`), and after `max_systems *
    // NOTATION_PDF_MAX_BARS_PER_SYSTEM` units — the most
    // units the capped greedy could ever consume.
    let max_units = max_systems * NOTATION_PDF_MAX_BARS_PER_SYSTEM;
    let mut units: Vec<(f64, f64, usize, bool)> = Vec::new();
    let mut bar_index = 0usize;
    while units.len() < max_units {
        let start = bar_at(bar_index);
        if !(start < end) {
            break;
        }
        let bar_end = bar_at(bar_index + 1);
        let bar_len = bar_end - start;
        if !bar_end.is_finite() || !bar_len.is_finite() || bar_len <= 0.0 {
            break;
        }
        if bar_len > 128.0 {
            let mut chunk_start = start;
            while chunk_start < bar_end && chunk_start < end && units.len() < max_units {
                let chunk_end = (chunk_start + 128.0).min(bar_end);
                units.push((chunk_start, chunk_end, bar_index, true));
                chunk_start = chunk_end;
            }
        } else {
            units.push((start, bar_end, bar_index, false));
        }
        bar_index += 1;
    }
    if units.is_empty() {
        return vec![(0.0, fallback)];
    }
    let unit_count = units.len();
    // Boundary positions; units are contiguous by construction.
    let mut positions: Vec<f64> = Vec::with_capacity(unit_count + 1);
    positions.push(units[0].0);
    positions.extend(units.iter().map(|unit| unit.1));
    // Forced-break groups: consecutive ordinary bars share a
    // group; every chunk piece is a singleton group (a piece
    // can neither join the previous bar nor be joined by the
    // next), so no DP segment crosses a group boundary.
    let mut group_of: Vec<usize> = Vec::with_capacity(unit_count);
    let mut group = 0usize;
    for (index, unit) in units.iter().enumerate() {
        if index > 0 && (units[index - 1].3 || unit.3) {
            group += 1;
        }
        group_of.push(group);
    }
    let target = notation_pdf_system_target_beats(paper);
    // Desired-break discount, attributed to the segment that
    // starts at the marked boundary (never at the score start,
    // never across a forced chunk boundary).
    let phrase_bonus = (target * 0.5) * (target * 0.5);
    let mut bonus_at: Vec<f64> = vec![0.0; unit_count];
    for index in 1..unit_count {
        if group_of[index] == group_of[index - 1] && is_marker(positions[index]) {
            bonus_at[index] = phrase_bonus;
        }
    }
    // Shortest-path DP over unit boundaries. Predecessors are
    // scanned nearest-first and only a strictly better cost
    // (past a small epsilon) replaces the incumbent, so ties
    // keep the nearest predecessor and resolve deterministically.
    // Candidate segments shrink monotonically as the start
    // retreats, so the 128-beat, bar-count and group limits
    // each stop the inner scan. Singleton segments always
    // satisfy every limit, so the terminal is always reached.
    let mut best: Vec<f64> = vec![f64::INFINITY; unit_count + 1];
    let mut predecessor: Vec<usize> = vec![usize::MAX; unit_count + 1];
    best[0] = 0.0;
    for end_unit in 1..=unit_count {
        let mut start_unit = end_unit;
        while start_unit > 0 {
            start_unit -= 1;
            if group_of[start_unit] != group_of[end_unit - 1] {
                break;
            }
            let span = positions[end_unit] - positions[start_unit];
            if span > 128.0 {
                break;
            }
            if units[end_unit - 1].2 + 1 - units[start_unit].2 > NOTATION_PDF_MAX_BARS_PER_SYSTEM {
                break;
            }
            if !best[start_unit].is_finite() {
                continue;
            }
            let segment_cost = if end_unit == unit_count {
                let excess = (span - target).max(0.0);
                excess * excess
            } else {
                let deviation = span - target;
                deviation * deviation
            };
            let candidate = best[start_unit] + segment_cost - bonus_at[start_unit];
            if candidate < best[end_unit] - 1.0e-9 {
                best[end_unit] = candidate;
                predecessor[end_unit] = start_unit;
            }
        }
    }
    let mut systems: Vec<(f64, f64)> = Vec::new();
    let mut end_unit = unit_count;
    while end_unit > 0 {
        let start_unit = predecessor[end_unit];
        assert_ne!(
            start_unit,
            usize::MAX,
            "DP predecessor chain reaches the first unit"
        );
        let span = positions[end_unit] - positions[start_unit];
        systems.push((positions[start_unit], span.max(f64::EPSILON)));
        end_unit = start_unit;
    }
    systems.reverse();
    systems.truncate(max_systems);
    systems
}

/// Builds a PDF embedding RGBA8 raster pages (batch 540 wrote the
/// one-page form; batch 542 adds multi-page). Alpha is discarded
/// (the score painter fills an opaque paper background); rows use
/// PNG predictor 15 with filter 0. Pure so the writer contract is
/// testable without a GPU adapter.
fn score_pdf_bytes(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    score_pdf_bytes_multi(&[(width, height, rgba)])
}

fn score_pdf_image_object(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Write as _;

    if width == 0 || height == 0 {
        return Err("PDF dimensions must be non-zero".to_owned());
    }
    let pixels = usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .ok_or_else(|| "PDF byte size overflow".to_owned())?;
    let expected = pixels
        .checked_mul(4)
        .ok_or_else(|| "PDF byte size overflow".to_owned())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA buffer length {} does not match {width}x{height}x4 ({expected})",
            rgba.len()
        ));
    }
    let row_bytes = usize::try_from(width)
        .ok()
        .and_then(|w| w.checked_mul(3))
        .ok_or_else(|| "PDF byte size overflow".to_owned())?;
    let mut rgb = Vec::with_capacity(
        row_bytes
            .checked_add(1)
            .and_then(|row| row.checked_mul(height as usize))
            .ok_or_else(|| "PDF byte size overflow".to_owned())?,
    );
    for y in 0..height as usize {
        rgb.push(0);
        let row_start = y * width as usize * 4;
        for pixel in rgba[row_start..row_start + width as usize * 4].chunks_exact(4) {
            rgb.extend_from_slice(&pixel[..3]);
        }
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    encoder
        .write_all(&rgb)
        .map_err(|error| format!("PDF image compression failed: {error}"))?;
    let image_stream = encoder
        .finish()
        .map_err(|error| format!("PDF image compression failed: {error}"))?;
    let mut image_object = format!(
        "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} \
/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode \
/DecodeParms << /Predictor 15 /Colors 3 /BitsPerComponent 8 /Columns {width} >> \
/Length {} >>\nstream\n",
        image_stream.len()
    )
    .into_bytes();
    image_object.extend_from_slice(&image_stream);
    image_object.extend_from_slice(b"\nendstream\n");
    Ok(image_object)
}

fn score_pdf_bytes_multi(images: &[(u32, u32, &[u8])]) -> Result<Vec<u8>, String> {
    score_pdf_bytes_multi_paper(
        images,
        (NOTATION_PDF_PAGE_WIDTH_PT, NOTATION_PDF_PAGE_HEIGHT_PT),
    )
}

fn score_pdf_bytes_multi_paper(
    images: &[(u32, u32, &[u8])],
    paper: (u32, u32),
) -> Result<Vec<u8>, String> {
    let (page_w_pt, page_h_pt) = paper;
    if images.is_empty() {
        return Err("PDF needs at least one page".to_owned());
    }
    let mut image_objects: Vec<Vec<u8>> = Vec::with_capacity(images.len());
    for &(width, height, rgba) in images {
        image_objects.push(score_pdf_image_object(width, height, rgba)?);
    }
    // Batch 543: fit the (first) page raster inside 36pt margins
    // on the A4 landscape page, centered. All pages from one
    // export share dimensions; the first page's aspect rules.
    let (first_w, first_h) = (images[0].0 as f64, images[0].1 as f64);
    let aspect = first_w / first_h.max(1.0);
    let avail_w = f64::from(page_w_pt) - 72.0;
    let avail_h = f64::from(page_h_pt) - 72.0;
    let disp_w = avail_w.min(avail_h * aspect);
    let disp_h = disp_w / aspect;
    let content_x = (f64::from(page_w_pt) - disp_w) / 2.0;
    let content_y = (f64::from(page_h_pt) - disp_h) / 2.0;
    let content =
        format!("q\n{disp_w:.2} 0 0 {disp_h:.2} {content_x:.2} {content_y:.2} cm\n/Im1 Do\nQ\n");
    let kids = (0..images.len())
        .map(|i| format!("{} 0 R", 3 + i * 3))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>\n".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>\n",
            images.len()
        )
        .into_bytes(),
    ];
    for (index, image_object) in image_objects.into_iter().enumerate() {
        let page_id = 3 + index * 3;
        let image_id = page_id + 1;
        let contents_id = page_id + 2;
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w_pt} {page_h_pt}] \
/Resources << /XObject << /Im1 {image_id} 0 R >> >> /Contents {contents_id} 0 R >>\n"
            )
            .into_bytes(),
        );
        objects.push(image_object);
        objects.push(
            format!(
                "<< /Length {} >>\nstream\n{content}endstream\n",
                content.len()
            )
            .into_bytes(),
        );
    }
    objects.push(b"<< /Producer (Hirari) /Title (Hirari score) >>\n".to_vec());
    let info_id = objects.len();

    let mut pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        pdf.extend_from_slice(object);
        if !object.ends_with(b"\n") {
            pdf.push(b'\n');
        }
        pdf.extend_from_slice(b"endobj\n");
    }
    let xref_pos = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info {info_id} 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    Ok(pdf)
}

// ---- Vector PDF (batch 544): decode the vello Encoding ----
//
// The notation painter emits solid-color fills/strokes plus
// glyph runs for plain labels (CanvasContext::draw_text_glyphs
// goes through Scene::draw_glyphs) and rasterized-text image
// strips (draw_text_in_rect); the image strips' alpha
// silhouettes are traced into outline paths instead of
// embedding them.
// The Encoding streams pair up as: paths
// in path-tag order (TRANSFORM/STYLE markers consume the next
// transform/style entry; move points carry no tag; stroke
// subpaths end with a cap-marker segment on the END bit), and
// draw objects in draw-tag order consuming one path each
// (BEGIN_CLIP consumes the clip shape, END_CLIP its dummy).
// Linear and radial gradients decode to PDF shadings
// (batch 586; Repeat/Reflect extend via axis/circle
// extrapolation over the page rect plus a periodic
// stitching function, declared limits at
// register_gradient_pattern); sweep gradients decode as
// angular wedge slices (batch 591; Repeat/Reflect
// remainders cycle/mirror the ramp); blur rects
// and image-brush glyph runs decode via clip + image
// XObject (batch 595, fill style only); solid and gradient
// glyph runs decode via skrifa outlines (batches 593/594).
// blur rects approximate the Gaussian falloff with layered
// rounded rects (batch 592).

#[derive(Debug, Clone, PartialEq)]
enum VectorSeg {
    Move(f64, f64),
    Line(f64, f64),
    Quad(f64, f64, f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

#[derive(Debug, Clone, PartialEq)]
struct VectorPath {
    segs: Vec<VectorSeg>,
    transform: [f64; 6],
    style_flags: u32,
    line_width: f64,
}

fn vector_next_point(data: &[u32], ix: &mut usize, f32flag: bool) -> Result<(f64, f64), String> {
    if f32flag {
        if *ix + 1 >= data.len() {
            return Err("vector export: truncated path data".to_owned());
        }
        let p = (
            f64::from(f32::from_bits(data[*ix])),
            f64::from(f32::from_bits(data[*ix + 1])),
        );
        *ix += 2;
        Ok(p)
    } else {
        let word = *data
            .get(*ix)
            .ok_or_else(|| "vector export: truncated path data".to_owned())?;
        *ix += 1;
        Ok((
            f64::from(word as u16 as i16),
            f64::from((word >> 16) as u16 as i16),
        ))
    }
}

fn decode_vector_paths(scene: &vello::Scene) -> Result<Vec<VectorPath>, String> {
    let enc = scene.encoding();
    // Batch 593: glyph runs are decoded in decode_vector_page_rect
    // from the run resources (scene.encoding() paths carry no
    // glyph paths in the unresolved stream).
    let mut paths: Vec<VectorPath> = Vec::new();
    let mut segs: Vec<VectorSeg> = Vec::new();
    let mut cur_t = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut cur_flags = 0u32;
    let mut cur_width = 0.0f64;
    let mut trans_ix = 0usize;
    let mut style_ix = 0usize;
    let mut data_ix = 0usize;
    let mut pending_move = true;
    for tag in &enc.path_tags {
        match tag.0 {
            0x20 => {
                let t = enc
                    .transforms
                    .get(trans_ix)
                    .ok_or_else(|| "vector export: transform stream underflow".to_owned())?;
                cur_t = [
                    f64::from(t.matrix[0]),
                    f64::from(t.matrix[1]),
                    f64::from(t.matrix[2]),
                    f64::from(t.matrix[3]),
                    f64::from(t.translation[0]),
                    f64::from(t.translation[1]),
                ];
                trans_ix += 1;
            }
            0x40 => {
                let s = enc
                    .styles
                    .get(style_ix)
                    .ok_or_else(|| "vector export: style stream underflow".to_owned())?;
                cur_flags = s.flags_and_miter_limit;
                cur_width = f64::from(s.line_width);
                style_ix += 1;
            }
            0x10 => {
                paths.push(VectorPath {
                    segs: std::mem::take(&mut segs),
                    transform: cur_t,
                    style_flags: cur_flags,
                    line_width: cur_width,
                });
                pending_move = true;
            }
            v => {
                let seg_type = v & 0x3;
                let is_end = v & 0x4 != 0;
                let is_f32 = v & 0x8 != 0;
                let npts = match seg_type {
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => return Err(format!("vector export: bad path tag {v:#x}")),
                };
                let stroke = cur_flags & 0x8000_0000 != 0;
                let is_marker = stroke && is_end;
                let move_pt = if pending_move {
                    Some(vector_next_point(&enc.path_data, &mut data_ix, true)?)
                } else {
                    None
                };
                let mut pts: Vec<(f64, f64)> = Vec::with_capacity(npts);
                for _ in 0..npts {
                    pts.push(vector_next_point(&enc.path_data, &mut data_ix, is_f32)?);
                }
                if !is_marker {
                    if let Some((x, y)) = move_pt {
                        segs.push(VectorSeg::Move(x, y));
                    }
                    match seg_type {
                        1 => segs.push(VectorSeg::Line(pts[0].0, pts[0].1)),
                        2 => segs.push(VectorSeg::Quad(pts[0].0, pts[0].1, pts[1].0, pts[1].1)),
                        _ => segs.push(VectorSeg::Cubic(
                            pts[0].0, pts[0].1, pts[1].0, pts[1].1, pts[2].0, pts[2].1,
                        )),
                    }
                    if is_end && !stroke {
                        segs.push(VectorSeg::Close);
                    }
                }
                pending_move = is_end;
            }
        }
    }
    Ok(paths)
}

fn emit_vector_path(
    out: &mut String,
    segs: &[VectorSeg],
    transform: [f64; 6],
    to_page: &dyn Fn([f64; 6], (f64, f64)) -> (f64, f64),
) {
    let mut cur = (0.0, 0.0);
    for seg in segs {
        match *seg {
            VectorSeg::Move(x, y) => {
                let p = to_page(transform, (x, y));
                out.push_str(&format!("{:.2} {:.2} m\n", p.0, p.1));
                cur = p;
            }
            VectorSeg::Line(x, y) => {
                let p = to_page(transform, (x, y));
                out.push_str(&format!("{:.2} {:.2} l\n", p.0, p.1));
                cur = p;
            }
            VectorSeg::Quad(cx, cy, x, y) => {
                let c = to_page(transform, (cx, cy));
                let p = to_page(transform, (x, y));
                let c1 = (
                    cur.0 + 2.0 / 3.0 * (c.0 - cur.0),
                    cur.1 + 2.0 / 3.0 * (c.1 - cur.1),
                );
                let c2 = (p.0 + 2.0 / 3.0 * (c.0 - p.0), p.1 + 2.0 / 3.0 * (c.1 - p.1));
                out.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
                    c1.0, c1.1, c2.0, c2.1, p.0, p.1
                ));
                cur = p;
            }
            VectorSeg::Cubic(x1, y1, x2, y2, x, y) => {
                let a = to_page(transform, (x1, y1));
                let b = to_page(transform, (x2, y2));
                let p = to_page(transform, (x, y));
                out.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
                    a.0, a.1, b.0, b.1, p.0, p.1
                ));
                cur = p;
            }
            VectorSeg::Close => out.push_str("h\n"),
        }
    }
}

fn f16_bits_to_f64(bits: u16) -> f64 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1f) as i32;
    let frac = f64::from(bits & 0x3ff);
    if exp == 0 {
        sign * (frac / 1024.0) * (2.0f64).powi(-14)
    } else if exp == 31 {
        10.0
    } else {
        sign * (1.0 + frac / 1024.0) * (2.0f64).powi(exp - 15)
    }
}

/// Traces the alpha silhouette of one vello image patch:
/// returns the dominant color and the boundary loops in
/// image pixel coordinates, Douglas-Peucker simplified.
/// Rasterized image patches (e.g. text from
/// draw_text_in_rect) become outline paths;
/// monochrome-dominant patches trace best (declared).
/// Plain labels use glyph runs instead (draw_text_glyphs).
fn trace_image_alpha(
    image: &vello::peniko::ImageData,
    sample_alpha: u8,
) -> Result<((f64, f64, f64), Vec<Vec<(f64, f64)>>), String> {
    use vello::peniko::{ImageAlphaType, ImageFormat};
    let w = image.width as usize;
    let h = image.height as usize;
    if w == 0 || h == 0 {
        return Err("vector export: zero-size image patch".to_owned());
    }
    let raw: &[u8] = image.data.as_ref();
    let expected = w
        .checked_mul(h)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "vector export: image size overflow".to_owned())?;
    if raw.len() < expected {
        return Err("vector export: truncated image patch".to_owned());
    }
    let premultiplied = image.alpha_type == ImageAlphaType::AlphaPremultiplied;
    let bgra = image.format == ImageFormat::Bgra8;
    let mut mask = vec![false; w * h];
    let mut best: Option<(u8, u8, u8, u8)> = None;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let (mut r, mut g, mut b) = if bgra {
                (raw[i + 2], raw[i + 1], raw[i])
            } else {
                (raw[i], raw[i + 1], raw[i + 2])
            };
            let a0 = raw[i + 3];
            if premultiplied && a0 > 0 && a0 < 255 {
                let un = |c: u8| ((u32::from(c) * 255) / u32::from(a0)).min(255) as u8;
                r = un(r);
                g = un(g);
                b = un(b);
            }
            let a1 = ((u32::from(a0) * u32::from(sample_alpha) + 127) / 255) as u8;
            mask[y * w + x] = a1 >= 128;
            if best.is_none_or(|(ba, _, _, _)| a1 > ba) {
                best = Some((a1, r, g, b));
            }
        }
    }
    let (_, br, bg, bb) = best.unwrap_or((0, 0, 0, 0));
    let color = (
        f64::from(br) / 255.0,
        f64::from(bg) / 255.0,
        f64::from(bb) / 255.0,
    );
    Ok((color, trace_alpha_mask(&mask, w, h)))
}

/// Boundary loops of a binary mask via directed crack
/// following (filled side on the left; left-turn preference
/// at saddle vertices keeps diagonal touches separate).
/// Loops come back in pixel-corner coordinates, simplified.
fn trace_alpha_mask(mask: &[bool], w: usize, h: usize) -> Vec<Vec<(f64, f64)>> {
    use std::collections::{HashMap, HashSet};
    let filled = |x: i32, y: i32| -> bool {
        x >= 0
            && y >= 0
            && (x as usize) < w
            && (y as usize) < h
            && mask[y as usize * w + x as usize]
    };
    let mut edges: Vec<((i32, i32), (i32, i32))> = Vec::new();
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            if !filled(x, y) {
                continue;
            }
            if !filled(x, y - 1) {
                edges.push(((x + 1, y), (x, y)));
            }
            if !filled(x, y + 1) {
                edges.push(((x, y + 1), (x + 1, y + 1)));
            }
            if !filled(x - 1, y) {
                edges.push(((x, y), (x, y + 1)));
            }
            if !filled(x + 1, y) {
                edges.push(((x + 1, y + 1), (x + 1, y)));
            }
        }
    }
    let mut outgoing: HashMap<(i32, i32), Vec<((i32, i32), (i32, i32))>> = HashMap::new();
    for edge in &edges {
        outgoing.entry(edge.0).or_default().push(*edge);
    }
    // Directions: 0=E, 1=S, 2=W, 3=N (y-down screen order).
    let step: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    let dir_of = |from: (i32, i32), to: (i32, i32)| -> usize {
        match (to.0 - from.0, to.1 - from.1) {
            (1, 0) => 0,
            (0, 1) => 1,
            (-1, 0) => 2,
            _ => 3,
        }
    };
    let mut used: HashSet<((i32, i32), (i32, i32))> = HashSet::new();
    let mut loops: Vec<Vec<(f64, f64)>> = Vec::new();
    for &start_edge in &edges {
        if used.contains(&start_edge) {
            continue;
        }
        let start = start_edge.0;
        let mut pts: Vec<(i32, i32)> = vec![start];
        let mut cur = start_edge;
        loop {
            used.insert(cur);
            let v = cur.1;
            if v == start {
                break;
            }
            pts.push(v);
            let d = dir_of(cur.0, cur.1);
            let mut next: Option<((i32, i32), (i32, i32))> = None;
            // Left-turn preference (filled-on-left wall follower):
            // at saddle vertices this keeps diagonal touches as
            // separate loops instead of one figure-eight.
            for pdir in [(d + 3) % 4, d, (d + 1) % 4, (d + 2) % 4] {
                let cand = (v, (v.0 + step[pdir].0, v.1 + step[pdir].1));
                if outgoing.get(&v).is_some_and(|es| es.contains(&cand)) && !used.contains(&cand) {
                    next = Some(cand);
                    break;
                }
            }
            match next {
                Some(n) => cur = n,
                None => break,
            }
        }
        if pts.len() >= 3 {
            let simplified = simplify_closed_loop(&pts);
            loops.push(
                simplified
                    .into_iter()
                    .map(|(x, y)| (f64::from(x), f64::from(y)))
                    .collect(),
            );
        }
    }
    loops
}

/// Douglas-Peucker simplification of a closed pixel loop
/// (epsilon 0.75px), keeping the traced silhouette smooth.
fn simplify_closed_loop(pts: &[(i32, i32)]) -> Vec<(i32, i32)> {
    if pts.len() <= 4 {
        return pts.to_vec();
    }
    let eps = 0.75f64;
    let mut chain: Vec<(i32, i32)> = pts.to_vec();
    chain.push(pts[0]);
    let mut keep = vec![false; chain.len()];
    keep[0] = true;
    keep[chain.len() - 1] = true;
    let mut stack: Vec<(usize, usize)> = vec![(0, chain.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (ax, ay) = (f64::from(chain[a].0), f64::from(chain[a].1));
        let (bx, by) = (f64::from(chain[b].0), f64::from(chain[b].1));
        let dx = bx - ax;
        let dy = by - ay;
        let len = (dx * dx + dy * dy).sqrt();
        let mut max_d = -1.0f64;
        let mut max_i = a;
        for i in (a + 1)..b {
            let (px, py) = (f64::from(chain[i].0), f64::from(chain[i].1));
            let d = if len < f64::EPSILON {
                ((px - ax) * (px - ax) + (py - ay) * (py - ay)).sqrt()
            } else {
                ((px - ax) * dy - (py - ay) * dx).abs() / len
            };
            if d > max_d {
                max_d = d;
                max_i = i;
            }
        }
        if max_d > eps {
            keep[max_i] = true;
            stack.push((a, max_i));
            stack.push((max_i, b));
        }
    }
    chain
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(pt, _)| *pt)
        .collect()
}

/// Multi-system raster PDF (batch 548): each page stacks up
/// to [`notation_pdf_systems_per_page`] window images in the
/// shared slot geometry. Object layout mirrors the vector
/// assembler (per page: page, content, images; info last).
fn score_pdf_bytes_systems_paper(
    pages: &[Vec<(u32, u32, &[u8])>],
    paper: (u32, u32),
) -> Result<Vec<u8>, String> {
    if pages.is_empty() {
        return Err("PDF needs at least one page".to_owned());
    }
    let (page_w_pt, page_h_pt) = paper;
    // Compress/validate every system image up front.
    let mut page_images: Vec<Vec<Vec<u8>>> = Vec::with_capacity(pages.len());
    for page in pages {
        if page.is_empty() {
            return Err("PDF page needs at least one system".to_owned());
        }
        let mut objs = Vec::with_capacity(page.len());
        for &(w, h, rgba) in page {
            objs.push(score_pdf_image_object(w, h, rgba)?);
        }
        page_images.push(objs);
    }
    // Object ids: per page (page, content, image...), info last.
    struct PageLayout {
        page_id: usize,
        content_id: usize,
        image_ids: Vec<usize>,
    }
    let mut layouts: Vec<PageLayout> = Vec::with_capacity(pages.len());
    let mut next_id = 3usize;
    for page in pages {
        let page_id = next_id;
        next_id += 1;
        let content_id = next_id;
        next_id += 1;
        let mut image_ids = Vec::with_capacity(page.len());
        for _ in page {
            image_ids.push(next_id);
            next_id += 1;
        }
        layouts.push(PageLayout {
            page_id,
            content_id,
            image_ids,
        });
    }
    let info_id = next_id;
    let kids = layouts
        .iter()
        .map(|layout| format!("{} 0 R", layout.page_id))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>\n".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>\n", pages.len()).into_bytes(),
    ];
    for (page_index, (page, layout)) in pages.iter().zip(&layouts).enumerate() {
        let xobject_dict = layout
            .image_ids
            .iter()
            .enumerate()
            .map(|(i, id)| format!("/Im{} {id} 0 R", i + 1))
            .collect::<Vec<_>>()
            .join(" ");
        let mut content = String::new();
        for (slot, &(w, h, _)) in page.iter().enumerate() {
            let aspect = f64::from(w) / f64::from(h).max(1.0);
            let (x, y, disp_w, disp_h) = notation_pdf_system_slot(paper, aspect, slot);
            content.push_str(&format!(
                "q\n{disp_w:.2} 0 0 {disp_h:.2} {x:.2} {y:.2} cm\n/Im{} Do\nQ\n",
                slot + 1
            ));
        }
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w_pt} {page_h_pt}] \
/Resources << /XObject << {xobject_dict} >> >> /Contents {} 0 R >>\n",
                layout.content_id
            )
            .into_bytes(),
        );
        objects.push(
            format!(
                "<< /Length {} >>\nstream\n{content}endstream\n",
                content.len()
            )
            .into_bytes(),
        );
        for image_object in &page_images[page_index] {
            objects.push(image_object.clone());
        }
    }
    objects.push(b"<< /Producer (Hirari) /Title (Hirari score) >>\n".to_vec());
    debug_assert_eq!(objects.len(), info_id);

    let mut pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        pdf.extend_from_slice(object);
        if !object.ends_with(b"\n") {
            pdf.push(b'\n');
        }
        pdf.extend_from_slice(b"endobj\n");
    }
    let xref_pos = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info {info_id} 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    Ok(pdf)
}

#[derive(Clone)]
struct VectorPageContent {
    content: String,
    images: Vec<(Vec<u8>, Option<Vec<u8>>, u32, u32)>,
    gs_alphas: Vec<u8>,
    /// Inline Pattern dictionaries (batch 586 gradients), one
    /// per gradient draw in emission order (slot = index + 1).
    patterns: Vec<String>,
}

/// Builds one inline Type-2 Pattern dictionary for a gradient
/// stop list (`(offset, rgb)` with offsets already clamped and
/// strictly increasing) — batch 586. Stitch FunctionType 3 of
/// per-segment Type 2 interpolations; stop alphas are dropped
/// (declared: shadings are opaque DeviceRGB here).
fn gradient_pattern_dict(shading_type: u32, coords: &str, stops: &[(f64, [f64; 3])]) -> String {
    let mut functions = String::new();
    let mut bounds = String::new();
    let mut encode = String::new();
    for pair in stops.windows(2) {
        let (c0, c1) = (pair[0].1, pair[1].1);
        functions.push_str(&format!(
            "<< /FunctionType 2 /Domain [0 1] /C0 [{:.4} {:.4} {:.4}] /C1 [{:.4} {:.4} {:.4}] /N 1 >> ",
            c0[0], c0[1], c0[2], c1[0], c1[1], c1[2]
        ));
        encode.push_str("0 1 ");
    }
    // Bounds holds only the interior breakpoints (n-1 values
    // for n segment functions).
    for stop in stops.iter().skip(1).take(stops.len().saturating_sub(2)) {
        bounds.push_str(&format!("{:.4} ", stop.0));
    }
    if stops.len() == 1 {
        let c = stops[0].1;
        functions.push_str(&format!(
            "<< /FunctionType 2 /Domain [0 1] /C0 [{:.4} {:.4} {:.4}] /C1 [{:.4} {:.4} {:.4}] /N 1 >> ",
            c[0], c[1], c[2], c[0], c[1], c[2]
        ));
        encode.push_str("0 1 ");
    }
    format!(
        "<< /Type /Pattern /PatternType 2 /Shading << /ShadingType {shading_type} \
         /ColorSpace /DeviceRGB /Coords [{coords}] \
         /Function << /FunctionType 3 /Domain [0 1] /Functions [{functions}] /Bounds [{bounds}] \
         /Encode [{encode}] >> /Extend [true true] >> >>"
    )
}

/// Resolves one ramp's stops to clamped, strictly increasing
/// `(offset, rgb)` pairs (batch 586), un-premultiplying like
/// the solid-color path.
fn ramp_stop_colors(
    enc: &vello::low_level::vello_encoding::Encoding,
    stops: std::ops::Range<usize>,
) -> Vec<(f64, [f64; 3])> {
    let mut out: Vec<(f64, [f64; 3])> = Vec::new();
    for stop in &enc.resources.color_stops[stops] {
        let rgba = stop
            .color
            .to_alpha_color::<vello::peniko::color::Srgb>()
            .premultiply()
            .to_rgba8();
        let un = |c: u8| -> f64 {
            if rgba.a == 0 {
                0.0
            } else if rgba.a == 255 {
                f64::from(c) / 255.0
            } else {
                ((u32::from(c) * 255) / u32::from(rgba.a)).min(255) as f64 / 255.0
            }
        };
        let offset = f64::from(stop.offset).clamp(0.0, 1.0);
        if out.last().is_some_and(|(prev, _)| offset <= *prev + 1.0e-6) {
            continue;
        }
        out.push((offset, [un(rgba.r), un(rgba.g), un(rgba.b)]));
    }
    out
}

/// Samples a resolved stop list at fraction `f` (batch 591,
/// for sweep wedge fills).
fn ramp_color_at(stops: &[(f64, [f64; 3])], f: f64) -> [f64; 3] {
    let f = f.clamp(0.0, 1.0);
    if stops.is_empty() {
        return [0.0, 0.0, 0.0];
    }
    if f <= stops[0].0 {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let (o0, c0) = pair[0];
        let (o1, c1) = pair[1];
        if f <= o1 {
            let t = if o1 > o0 { (f - o0) / (o1 - o0) } else { 0.0 };
            return [
                c0[0] + (c1[0] - c0[0]) * t,
                c0[1] + (c1[1] - c0[1]) * t,
                c0[2] + (c1[2] - c0[2]) * t,
            ];
        }
    }
    stops[stops.len() - 1].1
}

/// Error-function approximation (Abramowitz–Stegun 7.1.26),
/// for the blur coverage falloff (batch 592).
fn erf_approx(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0
        - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
            + 0.254829592)
            * t
            * (-x * x).exp();
    if x < 0.0 {
        -y
    } else {
        y
    }
}

/// Rounded-rectangle segments centered on the origin (batch
/// 592 blur layers): half extents `hw`/`hh`, corner `radius`.
fn rounded_rect_segs(hw: f64, hh: f64, radius: f64) -> Vec<VectorSeg> {
    let r = radius.min(hw).min(hh).max(0.0);
    vec![
        VectorSeg::Move(-hw + r, -hh),
        VectorSeg::Line(hw - r, -hh),
        VectorSeg::Quad(hw, -hh, hw, -hh + r),
        VectorSeg::Line(hw, hh - r),
        VectorSeg::Quad(hw, hh, hw - r, hh),
        VectorSeg::Line(-hw + r, hh),
        VectorSeg::Quad(-hw, hh, -hw, hh - r),
        VectorSeg::Line(-hw, -hh + r),
        VectorSeg::Quad(-hw, -hh, -hw + r, -hh),
        VectorSeg::Close,
    ]
}

/// Collects one glyph's outline segments in scaled font
/// units (batch 593): `scale` is font_size / units_per_em.
/// Missing glyphs yield an empty outline (blank), matching
/// the resolver's empty-encoding fallback.
fn glyph_outline_segs(
    font_bytes: &[u8],
    font_index: u32,
    glyph_id: u32,
    scale: f64,
) -> Result<Vec<VectorSeg>, String> {
    struct Sink {
        segs: Vec<VectorSeg>,
        scale: f64,
    }
    impl skrifa::outline::OutlinePen for Sink {
        fn move_to(&mut self, x: f32, y: f32) {
            self.segs.push(VectorSeg::Move(
                f64::from(x) * self.scale,
                f64::from(y) * self.scale,
            ));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.segs.push(VectorSeg::Line(
                f64::from(x) * self.scale,
                f64::from(y) * self.scale,
            ));
        }
        fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
            self.segs.push(VectorSeg::Quad(
                f64::from(cx) * self.scale,
                f64::from(cy) * self.scale,
                f64::from(x) * self.scale,
                f64::from(y) * self.scale,
            ));
        }
        fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
            self.segs.push(VectorSeg::Cubic(
                f64::from(cx0) * self.scale,
                f64::from(cy0) * self.scale,
                f64::from(cx1) * self.scale,
                f64::from(cy1) * self.scale,
                f64::from(x) * self.scale,
                f64::from(y) * self.scale,
            ));
        }
        fn close(&mut self) {
            self.segs.push(VectorSeg::Close);
        }
    }
    let font = skrifa::FontRef::from_index(font_bytes, font_index)
        .map_err(|_| "vector export: glyph font cannot be parsed".to_owned())?;
    use skrifa::MetadataProvider as _;
    let Some(outline) = font.outline_glyphs().get(skrifa::GlyphId::new(glyph_id)) else {
        return Ok(Vec::new());
    };
    let mut sink = Sink {
        segs: Vec::new(),
        scale,
    };
    outline.draw(
        skrifa::outline::DrawSettings::from(skrifa::instance::Size::unscaled()),
        &mut sink,
    );
    Ok(sink.segs)
}

/// Composes two kurbo-order `[a b c d e f]` transforms
/// (apply `rhs` first, then `lhs`) — batch 593.
fn compose_transform(lhs: [f64; 6], rhs: [f64; 6]) -> [f64; 6] {
    [
        lhs[0] * rhs[0] + lhs[2] * rhs[1],
        lhs[1] * rhs[0] + lhs[3] * rhs[1],
        lhs[0] * rhs[2] + lhs[2] * rhs[3],
        lhs[1] * rhs[2] + lhs[3] * rhs[3],
        lhs[0] * rhs[4] + lhs[2] * rhs[5] + lhs[4],
        lhs[1] * rhs[4] + lhs[3] * rhs[5] + lhs[5],
    ]
}

/// Maps an unclamped gradient parameter through a
/// Repeat/Reflect extend to a ramp fraction in `[0, 1]`
/// (Repeat wraps, Reflect mirrors), for the
/// extended-axis stitching in `extended_gradient_stops`.
fn gradient_extend_fraction(extend: vello::peniko::Extend, t: f64) -> f64 {
    match extend {
        vello::peniko::Extend::Repeat => t - t.floor(),
        vello::peniko::Extend::Reflect => {
            let u = t.rem_euclid(2.0);
            if u <= 1.0 {
                u
            } else {
                2.0 - u
            }
        }
        _ => t.clamp(0.0, 1.0),
    }
}

/// Left-limit fraction at `t`: Repeat jumps at integers,
/// so a range ending exactly on a boundary must close at
/// the ramp's end color; Reflect is continuous and
/// shares the plain map.
fn gradient_extend_fraction_before(extend: vello::peniko::Extend, t: f64) -> f64 {
    match extend {
        vello::peniko::Extend::Repeat => {
            let f = t - t.floor();
            if f == 0.0 {
                1.0
            } else {
                f
            }
        }
        _ => gradient_extend_fraction(extend, t),
    }
}

/// Builds the stop list (offsets normalized to `u` over
/// `[t0, t1]`) for a Repeat/Reflect ramp painted by a
/// shading whose axis/circles are extrapolated over
/// `t ∈ [t0, t1]`: the ramp repeats (or mirrors) once
/// per integer period, so one shading with an extended
/// axis/circles and a stitching function spanning the
/// whole range reproduces the periodic ramp with no
/// clip bands at paint time (fill, stroke, and glyph
/// brushes all share the registration). Repeat's
/// period-boundary jumps become `MIN_GAP`-wide blend
/// segments. Declared limits: spans needing more than
/// 1024 periods or 4096 stitching stops fail loudly
/// instead of emitting an unbounded function.
fn extended_gradient_stops(
    stops: &[(f64, [f64; 3])],
    extend: vello::peniko::Extend,
    t0: f64,
    t1: f64,
) -> Result<Vec<(f64, [f64; 3])>, String> {
    const MAX_PERIODS: f64 = 1024.0;
    const MAX_STOPS: usize = 4096;
    const MIN_GAP: f64 = 3.0e-4;
    if stops.is_empty() {
        return Err("vector export: gradient ramp has no stops".to_owned());
    }
    if !t0.is_finite() || !t1.is_finite() || t1 <= t0 {
        return Err("vector export: bad gradient extend range".to_owned());
    }
    // One normalized period (ramp clamped inside the
    // period, matching fraction clamping in the ramp).
    let mut period: Vec<(f64, [f64; 3])> = Vec::with_capacity(stops.len() + 2);
    if stops[0].0 > 0.0 {
        period.push((0.0, stops[0].1));
    }
    period.extend_from_slice(stops);
    if stops[stops.len() - 1].0 < 1.0 {
        period.push((1.0, stops[stops.len() - 1].1));
    }
    let span = t1 - t0;
    if span > MAX_PERIODS || (span.ceil() as usize + 2) * period.len() > MAX_STOPS {
        return Err("vector export: gradient repeat/reflect extent is too large".to_owned());
    }
    let mut raw: Vec<(f64, [f64; 3])> = vec![
        (
            t0,
            ramp_color_at(stops, gradient_extend_fraction(extend, t0)),
        ),
        (
            t1,
            ramp_color_at(stops, gradient_extend_fraction_before(extend, t1)),
        ),
    ];
    let k_min = t0.floor() as i64 - 1;
    let k_max = t1.ceil() as i64 + 1;
    for k in k_min..=k_max {
        let mirrored = extend == vello::peniko::Extend::Reflect && k.rem_euclid(2) == 1;
        for &(s, _) in &period {
            let tb = if mirrored {
                k as f64 + 1.0 - s
            } else {
                k as f64 + s
            };
            if tb > t0 && tb < t1 {
                // The breakpoint sits at ramp fraction `s`
                // in its period (mirrored or not), so its
                // color is the ramp color at `s` — at period
                // boundaries this keeps both sided colors,
                // which the pass below turns into the jump.
                let color = ramp_color_at(stops, s);
                raw.push((tb, color));
            }
        }
    }
    raw.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let colors_close = |a: [f64; 3], b: [f64; 3]| {
        (a[0] - b[0]).abs() < 1.0e-3 && (a[1] - b[1]).abs() < 1.0e-3 && (a[2] - b[2]).abs() < 1.0e-3
    };
    let mut out: Vec<(f64, [f64; 3])> = Vec::with_capacity(raw.len());
    for (t, color) in raw {
        let u = ((t - t0) / span).clamp(0.0, 1.0);
        match out.last().copied() {
            None => out.push((u, color)),
            Some((last_u, last_color)) => {
                if u <= last_u + MIN_GAP {
                    if colors_close(color, last_color) {
                        continue;
                    }
                    if last_u + MIN_GAP >= 1.0 {
                        if let Some(last) = out.last_mut() {
                            last.0 = 1.0;
                            last.1 = color;
                        }
                        continue;
                    }
                    out.push((last_u + MIN_GAP, color));
                } else {
                    out.push((u, color));
                }
            }
        }
    }
    if let Some(last) = out.last_mut() {
        if last.0 < 1.0 {
            last.0 = 1.0;
        }
    }
    if out.len() < 2 {
        return Err("vector export: gradient repeat/reflect extent is too large".to_owned());
    }
    Ok(out)
}

/// Gradient parameters `t` solving
/// `|p - (c0 + t·dc)| = r0 + t·dr` (both roots; only
/// roots whose interpolated radius is non-negative are
/// kept), for radial Repeat/Reflect span sizing.
fn radial_gradient_ts(p: (f64, f64), c0: (f64, f64), dc: (f64, f64), r0: f64, dr: f64) -> Vec<f64> {
    let dx = p.0 - c0.0;
    let dy = p.1 - c0.1;
    let a = dc.0 * dc.0 + dc.1 * dc.1 - dr * dr;
    let b = -2.0 * (dx * dc.0 + dy * dc.1) - 2.0 * r0 * dr;
    let c = dx * dx + dy * dy - r0 * r0;
    let mut roots = Vec::new();
    let keep = |t: f64, roots: &mut Vec<f64>| {
        if t.is_finite() && r0 + t * dr >= -1.0e-9 {
            roots.push(t);
        }
    };
    if a.abs() <= 1.0e-12 {
        if b.abs() > 1.0e-12 {
            keep(-c / b, &mut roots);
        }
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc >= 0.0 {
            let sq = disc.sqrt();
            keep((-b + sq) / (2.0 * a), &mut roots);
            keep((-b - sq) / (2.0 * a), &mut roots);
        }
    }
    roots
}

/// Registers one linear/radial gradient draw as an inline
/// Type-2 Pattern and returns its 1-based slot (batch 594:
/// shared by path fills and glyph-run brushes). `word_ix` is
/// the draw-data offset of the gradient's first word (the
/// ramp patch key); `transform` maps gradient space into the
/// scene space `to_page` expects; `rect` is the page slot
/// `(x, y_bottom, w, h)` in PDF points.
///
/// Repeat/Reflect extend: the shading axis (linear) or
/// circles (radial) are extrapolated over `rect` and the
/// stitching function repeats/mirrors the ramp per period
/// (`extended_gradient_stops`), so paint emission is
/// unchanged. Declared limits: radial extrapolation stays
/// within where the interpolated radius is non-negative
/// (coverage clamps there, as Pad does at the ramp ends);
/// period/stop caps in `extended_gradient_stops` fail
/// loudly; degenerate axis/circle pairs fall back to the
/// single-period form.
#[allow(clippy::too_many_arguments)]
fn register_gradient_pattern(
    enc: &vello::low_level::vello_encoding::Encoding,
    tag: u32,
    word_ix: usize,
    transform: [f64; 6],
    sx: f64,
    to_page: &dyn Fn([f64; 6], (f64, f64)) -> (f64, f64),
    rect: (f64, f64, f64, f64),
    patterns: &mut Vec<String>,
) -> Result<usize, String> {
    let f32word = |ix: usize| -> Result<f64, String> {
        enc.draw_data
            .get(ix)
            .map(|word| f64::from(f32::from_bits(*word)))
            .ok_or_else(|| "vector export: truncated draw data".to_owned())
    };
    let is_linear = tag == 0x114;
    let p0 = to_page(transform, (f32word(word_ix + 1)?, f32word(word_ix + 2)?));
    let p1 = to_page(transform, (f32word(word_ix + 3)?, f32word(word_ix + 4)?));
    let (r0_page, r1_page) = if is_linear {
        (0.0, 0.0)
    } else {
        (
            (f32word(word_ix + 5)? * sx).abs(),
            (f32word(word_ix + 6)? * sx).abs(),
        )
    };
    let ramp = enc
        .resources
        .patches
        .iter()
        .find_map(|patch| match patch {
            vello::low_level::vello_encoding::Patch::Ramp {
                draw_data_offset,
                stops,
                extend,
                ..
            } if *draw_data_offset == word_ix => Some((stops.clone(), *extend)),
            _ => None,
        })
        .ok_or_else(|| "vector export: gradient ramp patch not found".to_owned())?;
    let stops = ramp_stop_colors(enc, ramp.0);
    if stops.is_empty() {
        return Err("vector export: gradient ramp has no stops".to_owned());
    }
    let (rect_x, rect_y, rect_w, rect_h) = rect;
    let shading_type = if is_linear { 2 } else { 3 };
    let single_coords = if is_linear {
        format!("{:.2} {:.2} {:.2} {:.2}", p0.0, p0.1, p1.0, p1.1)
    } else {
        format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
            p0.0, p0.1, r0_page, p1.0, p1.1, r1_page
        )
    };
    match ramp.1 {
        vello::peniko::Extend::Pad => {
            patterns.push(gradient_pattern_dict(shading_type, &single_coords, &stops));
        }
        vello::peniko::Extend::Repeat | vello::peniko::Extend::Reflect => {
            let extend = ramp.1;
            if is_linear {
                let d = (p1.0 - p0.0, p1.1 - p0.1);
                let len2 = d.0 * d.0 + d.1 * d.1;
                if len2 <= 1.0e-12 {
                    let ext_stops = extended_gradient_stops(&stops, extend, 0.0, 1.0)?;
                    patterns.push(gradient_pattern_dict(2, &single_coords, &ext_stops));
                } else {
                    let corners = [
                        (rect_x, rect_y),
                        (rect_x + rect_w, rect_y),
                        (rect_x, rect_y + rect_h),
                        (rect_x + rect_w, rect_y + rect_h),
                    ];
                    let mut t_min = f64::INFINITY;
                    let mut t_max = f64::NEG_INFINITY;
                    for &(x, y) in &corners {
                        let t = ((x - p0.0) * d.0 + (y - p0.1) * d.1) / len2;
                        t_min = t_min.min(t);
                        t_max = t_max.max(t);
                    }
                    let t0 = t_min.floor() - 1.0;
                    let t1 = t_max.ceil() + 1.0;
                    let ext_stops = extended_gradient_stops(&stops, extend, t0, t1)?;
                    let a0 = (p0.0 + t0 * d.0, p0.1 + t0 * d.1);
                    let a1 = (p0.0 + t1 * d.0, p0.1 + t1 * d.1);
                    let coords = format!("{:.2} {:.2} {:.2} {:.2}", a0.0, a0.1, a1.0, a1.1);
                    patterns.push(gradient_pattern_dict(2, &coords, &ext_stops));
                }
            } else {
                let dc = (p1.0 - p0.0, p1.1 - p0.1);
                let dr = r1_page - r0_page;
                if dc.0 * dc.0 + dc.1 * dc.1 <= 1.0e-12 && dr.abs() <= 1.0e-12 {
                    let ext_stops = extended_gradient_stops(&stops, extend, 0.0, 1.0)?;
                    patterns.push(gradient_pattern_dict(3, &single_coords, &ext_stops));
                } else {
                    let mut t_min = f64::INFINITY;
                    let mut t_max = f64::NEG_INFINITY;
                    let mut seen = false;
                    let mut samples: Vec<(f64, f64)> = vec![p0, p1];
                    for i in 0..=8 {
                        for j in 0..=8 {
                            samples.push((
                                rect_x + rect_w * f64::from(i) / 8.0,
                                rect_y + rect_h * f64::from(j) / 8.0,
                            ));
                        }
                    }
                    for &(x, y) in &samples {
                        for t in radial_gradient_ts((x, y), p0, dc, r0_page, dr) {
                            seen = true;
                            t_min = t_min.min(t);
                            t_max = t_max.max(t);
                        }
                    }
                    if !seen {
                        let ext_stops = extended_gradient_stops(&stops, extend, 0.0, 1.0)?;
                        patterns.push(gradient_pattern_dict(3, &single_coords, &ext_stops));
                    } else {
                        let mut t0 = t_min.floor() - 1.0;
                        let mut t1 = t_max.ceil() + 1.0;
                        if dr > 0.0 {
                            t0 = t0.max(-r0_page / dr);
                        } else if dr < 0.0 {
                            t1 = t1.min(-r0_page / dr);
                        }
                        if !(t1 > t0) || t0 > t_min || t1 < t_max {
                            return Err("vector export: unsupported radial gradient extend range"
                                .to_owned());
                        }
                        let ext_stops = extended_gradient_stops(&stops, extend, t0, t1)?;
                        let ca = (p0.0 + t0 * dc.0, p0.1 + t0 * dc.1);
                        let cb = (p0.0 + t1 * dc.0, p0.1 + t1 * dc.1);
                        let ra = (r0_page + t0 * dr).max(0.0);
                        let rb = (r0_page + t1 * dr).max(0.0);
                        let coords = format!(
                            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                            ca.0, ca.1, ra, cb.0, cb.1, rb
                        );
                        patterns.push(gradient_pattern_dict(3, &coords, &ext_stops));
                    }
                }
            }
        }
        other => {
            return Err(format!(
                "vector export: unsupported gradient extend {other:?}"
            ));
        }
    }
    Ok(patterns.len())
}

fn score_pdf_vector_bytes(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
) -> Result<Vec<u8>, String> {
    score_pdf_vector_bytes_paper(
        scene,
        canvas_w,
        canvas_h,
        (NOTATION_PDF_PAGE_WIDTH_PT, NOTATION_PDF_PAGE_HEIGHT_PT),
    )
}

fn score_pdf_vector_bytes_paper(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
    paper: (u32, u32),
) -> Result<Vec<u8>, String> {
    Ok(assemble_vector_pdf(
        &[decode_vector_page(scene, canvas_w, canvas_h, paper)?],
        paper,
    ))
}

fn score_pdf_vector_bytes_multi(
    scenes: &[vello::Scene],
    canvas_w: f64,
    canvas_h: f64,
) -> Result<Vec<u8>, String> {
    score_pdf_vector_bytes_multi_paper(
        scenes,
        canvas_w,
        canvas_h,
        (NOTATION_PDF_PAGE_WIDTH_PT, NOTATION_PDF_PAGE_HEIGHT_PT),
    )
}

fn score_pdf_vector_bytes_multi_paper(
    scenes: &[vello::Scene],
    canvas_w: f64,
    canvas_h: f64,
    paper: (u32, u32),
) -> Result<Vec<u8>, String> {
    if scenes.is_empty() {
        return Err("vector export: needs at least one page".to_owned());
    }
    let mut pages: Vec<VectorPageContent> = Vec::with_capacity(scenes.len());
    for scene in scenes {
        pages.push(decode_vector_page(scene, canvas_w, canvas_h, paper)?);
    }
    Ok(assemble_vector_pdf(&pages, paper))
}

fn decode_vector_page(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
    paper: (u32, u32),
) -> Result<VectorPageContent, String> {
    decode_vector_page_rect(
        scene,
        canvas_w,
        canvas_h,
        (
            36.0,
            36.0,
            f64::from(paper.0) - 72.0,
            f64::from(paper.1) - 72.0,
        ),
        f64::from(paper.1),
    )
}

/// Decodes one scene into a page region `(x, y_bottom, w, h)`
/// in PDF points (batch 548 system slots; the single-page
/// wrapper above passes the full margin box).
fn decode_vector_page_rect(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
    rect: (f64, f64, f64, f64),
    page_h: f64,
) -> Result<VectorPageContent, String> {
    use std::collections::HashMap;
    use vello::low_level::vello_encoding::Patch;

    let enc = scene.encoding();
    let paths = decode_vector_paths(scene)?;
    if canvas_w <= 0.0 || canvas_h <= 0.0 || !canvas_w.is_finite() || !canvas_h.is_finite() {
        return Err("vector export: bad canvas size".to_owned());
    }
    let (rect_x, rect_y_bottom, rect_w, rect_h) = rect;
    let sx = (rect_w / canvas_w).min(rect_h / canvas_h);
    let disp_w = canvas_w * sx;
    let disp_h = canvas_h * sx;
    let origin_x = rect_x + (rect_w - disp_w) / 2.0;
    let origin_top = (page_h - (rect_y_bottom + rect_h)) + (rect_h - disp_h) / 2.0;
    let to_page = |t: [f64; 6], p: (f64, f64)| {
        let dx = t[0] * p.0 + t[2] * p.1 + t[4];
        let dy = t[1] * p.0 + t[3] * p.1 + t[5];
        (origin_x + dx * sx, page_h - origin_top - dy * sx)
    };

    let mut content = String::new();
    // Per image slot: (rgb stream, smask stream, width, height).
    let mut images: Vec<(Vec<u8>, Option<Vec<u8>>, u32, u32)> = Vec::new();
    let mut gs_alphas: Vec<u8> = Vec::new();
    let mut patterns: Vec<String> = Vec::new();
    let mut gs_cache: HashMap<u8, usize> = HashMap::new();
    let mut word_ix = 0usize;
    let mut path_ix = 0usize;
    let draw_word = |ix: usize| -> Result<u32, String> {
        enc.draw_data
            .get(ix)
            .copied()
            .ok_or_else(|| "vector export: truncated draw data".to_owned())
    };

    // Batch 593: glyph-backed draw indices (run stream offsets
    // mark the brush draw each run inserts; those draws carry
    // no path in the unresolved stream).
    let mut glyph_draws: HashMap<usize, usize> = HashMap::new();
    for (run_index, run) in enc.resources.glyph_runs.iter().enumerate() {
        glyph_draws.insert(run.stream_offsets.draw_tags, run_index);
    }

    for (draw_index, tag) in enc.draw_tags.iter().enumerate() {
        if let Some(&run_index) = glyph_draws.get(&draw_index) {
            let run = &enc.resources.glyph_runs[run_index];
            // Batch 594: solid and linear/radial gradient
            // brushes paint glyph runs; other brush tags fail.
            let mut gradient_slot: Option<usize> = None;
            let mut solid: Option<(u32, u32, u32, u8)> = None;
            // Batch 595: image-brush paint (slot, cm matrix).
            let mut image_paint: Option<(usize, String)> = None;
            match tag.0 {
                0x44 => {
                    let word = draw_word(word_ix)?;
                    word_ix += 1;
                    solid = Some((
                        word & 0xFF,
                        (word >> 8) & 0xFF,
                        (word >> 16) & 0xFF,
                        ((word >> 24) & 0xFF) as u8,
                    ));
                }
                0x114 | 0x29C => {
                    let run_t = [
                        f64::from(run.transform.matrix[0]),
                        f64::from(run.transform.matrix[1]),
                        f64::from(run.transform.matrix[2]),
                        f64::from(run.transform.matrix[3]),
                        f64::from(run.transform.translation[0]),
                        f64::from(run.transform.translation[1]),
                    ];
                    let brush_t = run
                        .brush_transform
                        .map(|t| {
                            [
                                f64::from(t.matrix[0]),
                                f64::from(t.matrix[1]),
                                f64::from(t.matrix[2]),
                                f64::from(t.matrix[3]),
                                f64::from(t.translation[0]),
                                f64::from(t.translation[1]),
                            ]
                        })
                        .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                    let paint_transform = compose_transform(run_t, brush_t);
                    gradient_slot = Some(register_gradient_pattern(
                        enc,
                        tag.0,
                        word_ix,
                        paint_transform,
                        sx,
                        &to_page,
                        rect,
                        &mut patterns,
                    )?);
                    word_ix += if tag.0 == 0x114 { 5 } else { 7 };
                }
                0x28C => {
                    // Batch 595: image brush — register the
                    // image XObject and clip-paint glyphs with
                    // it (fill style only; Pad extend only).
                    let offset = word_ix;
                    let sample_alpha = draw_word(word_ix + 2)?;
                    word_ix += 3;
                    let x_extend = (sample_alpha >> 10) & 3;
                    let y_extend = (sample_alpha >> 8) & 3;
                    if x_extend != 0 || y_extend != 0 {
                        return Err(format!(
                            "vector export: glyph image extend modes {x_extend}/{y_extend} are unsupported"
                        ));
                    }
                    let image = enc
                        .resources
                        .patches
                        .iter()
                        .find_map(|patch| match patch {
                            Patch::Image {
                                draw_data_offset,
                                image,
                            } if *draw_data_offset == offset => Some(image.clone()),
                            _ => None,
                        })
                        .ok_or_else(|| "vector export: image patch not found".to_owned())?;
                    if image.format != vello::peniko::ImageFormat::Rgba8 {
                        return Err(format!(
                            "vector export: unsupported glyph image format {:?}",
                            image.format
                        ));
                    }
                    let (img_w, img_h) = (image.width as usize, image.height as usize);
                    let pixels = image.data.as_ref();
                    if pixels.len() < img_w * img_h * 4 {
                        return Err("vector export: glyph image data is truncated".to_owned());
                    }
                    let mut rgb = Vec::with_capacity(img_w * img_h * 3);
                    let mut alpha_plane = Vec::with_capacity(img_w * img_h);
                    let mut any_alpha = false;
                    for px in pixels[..img_w * img_h * 4].chunks_exact(4) {
                        rgb.extend_from_slice(&px[..3]);
                        alpha_plane.push(px[3]);
                        any_alpha |= px[3] < 255;
                    }
                    let smask = (image.alpha_type == vello::peniko::ImageAlphaType::Alpha
                        && any_alpha)
                        .then_some(alpha_plane);
                    // Vector assembly emits these streams under
                    // /FlateDecode, so compress here (the raster
                    // path compresses in its own writer).
                    let compress = |raw: Vec<u8>| -> Result<Vec<u8>, String> {
                        use std::io::Write as _;
                        let mut encoder = flate2::write::ZlibEncoder::new(
                            Vec::new(),
                            flate2::Compression::best(),
                        );
                        encoder
                            .write_all(&raw)
                            .and_then(|_| encoder.finish())
                            .map_err(|error| {
                                format!("vector export: image compression failed: {error}")
                            })
                    };
                    let rgb = compress(rgb)?;
                    let smask = smask.map(compress).transpose()?;
                    images.push((rgb, smask, image.width, image.height));
                    let slot = images.len();
                    let run_t = [
                        f64::from(run.transform.matrix[0]),
                        f64::from(run.transform.matrix[1]),
                        f64::from(run.transform.matrix[2]),
                        f64::from(run.transform.matrix[3]),
                        f64::from(run.transform.translation[0]),
                        f64::from(run.transform.translation[1]),
                    ];
                    let brush_t = run
                        .brush_transform
                        .map(|t| {
                            [
                                f64::from(t.matrix[0]),
                                f64::from(t.matrix[1]),
                                f64::from(t.matrix[2]),
                                f64::from(t.matrix[3]),
                                f64::from(t.translation[0]),
                                f64::from(t.translation[1]),
                            ]
                        })
                        .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                    let paint_transform = compose_transform(run_t, brush_t);
                    // PDF paints image row 0 at the unit square's
                    // top edge, so anchor the matrix at the brush
                    // bottom-left corner (verified via poppler).
                    let origin = to_page(paint_transform, (0.0, image.height as f64));
                    let x_corner =
                        to_page(paint_transform, (image.width as f64, image.height as f64));
                    let y_corner = to_page(paint_transform, (0.0, 0.0));
                    let cm = format!(
                        "{:.4} {:.4} {:.4} {:.4} {:.4} {:.4}",
                        x_corner.0 - origin.0,
                        x_corner.1 - origin.1,
                        y_corner.0 - origin.0,
                        y_corner.1 - origin.1,
                        origin.0,
                        origin.1
                    );
                    image_paint = Some((slot, cm));
                }
                other => {
                    return Err(format!(
                        "vector export: glyph runs with non-solid brushes are unsupported (tag {other:#x})"
                    ));
                }
            }
            let (r, g, b, a) = solid.unwrap_or((0, 0, 0, 255));
            let un = |c: u32| -> f64 {
                if a == 0 {
                    0.0
                } else if a == 255 {
                    c as f64 / 255.0
                } else {
                    ((c * 255) / u32::from(a)).min(255) as f64 / 255.0
                }
            };
            if solid.is_some() && a < 255 {
                let slot = *gs_cache.entry(a).or_insert_with(|| {
                    gs_alphas.push(a);
                    gs_alphas.len() - 1
                });
                content.push_str(&format!("/GS{} gs\n", slot + 1));
            }
            // Resolve-style transform/scale split (hinted
            // uniform-scale runs fold the scale into font_size).
            let mut run_transform = [
                f64::from(run.transform.matrix[0]),
                f64::from(run.transform.matrix[1]),
                f64::from(run.transform.matrix[2]),
                f64::from(run.transform.matrix[3]),
                f64::from(run.transform.translation[0]),
                f64::from(run.transform.translation[1]),
            ];
            let mut scale = 1.0f64;
            let mut font_size = f64::from(run.font_size);
            if run.hint
                && run.transform.matrix[0] == run.transform.matrix[3]
                && run.transform.matrix[1] == 0.0
                && run.transform.matrix[2] == 0.0
            {
                scale = f64::from(run.transform.matrix[0]);
                font_size *= scale;
                run_transform = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
            }
            let upem = {
                use skrifa::MetadataProvider as _;
                skrifa::FontRef::from_index(run.font.data.as_ref(), run.font.index)
                    .map(|font| {
                        f64::from(
                            font.metrics(
                                skrifa::instance::Size::unscaled(),
                                skrifa::instance::LocationRef::default(),
                            )
                            .units_per_em,
                        )
                    })
                    .unwrap_or(1000.0)
            };
            let outline_scale = font_size / upem;
            let glyph_transform = run.glyph_transform.map(|t| {
                [
                    f64::from(t.matrix[0]),
                    f64::from(t.matrix[1]),
                    f64::from(t.matrix[2]),
                    f64::from(t.matrix[3]),
                    f64::from(t.translation[0]),
                    f64::from(t.translation[1]),
                ]
            });
            let (stroke_style, even_odd) = match &run.style {
                vello::peniko::Style::Fill(fill) => (None, *fill == vello::peniko::Fill::EvenOdd),
                vello::peniko::Style::Stroke(stroke) => (Some(stroke.clone()), false),
            };
            if image_paint.is_some() && stroke_style.is_some() {
                return Err(
                    "vector export: image-brush glyph runs with stroke style are unsupported"
                        .to_owned(),
                );
            }
            if let Some(stroke_style) = &stroke_style {
                if let Some(slot) = gradient_slot {
                    content.push_str(&format!("/Pattern CS\n/GP{slot} SCN\n"));
                } else {
                    content.push_str(&format!("{:.4} {:.4} {:.4} RG\n", un(r), un(g), un(b)));
                }
                content.push_str(&format!(
                    "{:.2} w\n",
                    stroke_style.width * outline_scale * sx
                ));
            } else if let Some(slot) = gradient_slot {
                content.push_str(&format!("/Pattern cs\n/GP{slot} scn\n"));
            } else {
                content.push_str(&format!("{:.4} {:.4} {:.4} rg\n", un(r), un(g), un(b)));
            }
            for glyph in &enc.resources.glyphs[run.glyphs.clone()] {
                let segs = glyph_outline_segs(
                    run.font.data.as_ref(),
                    run.font.index,
                    glyph.id,
                    outline_scale,
                )?;
                if segs.is_empty() {
                    continue;
                }
                let flip = [
                    1.0,
                    0.0,
                    0.0,
                    -1.0,
                    f64::from(glyph.x) * scale,
                    f64::from(glyph.y) * scale,
                ];
                let mut transform = compose_transform(run_transform, flip);
                if let Some(gt) = glyph_transform {
                    transform = compose_transform(transform, gt);
                }
                // Batch 595: image brush clips each glyph and
                // paints the registered image through it.
                if image_paint.is_some() {
                    content.push_str("q\n");
                }
                emit_vector_path(&mut content, &segs, transform, &to_page);
                if let Some((slot, cm)) = &image_paint {
                    content.push_str("W n\n");
                    content.push_str(&format!("{cm} cm\n/Im{slot} Do\nQ\n"));
                } else {
                    content.push_str(if stroke_style.is_some() {
                        "S\n"
                    } else if even_odd {
                        "f*\n"
                    } else {
                        "f\n"
                    });
                }
            }
            continue;
        }
        match tag.0 {
            0x44 => {
                // COLOR fill/stroke.
                let word = draw_word(word_ix)?;
                word_ix += 1;
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let flags = path.style_flags;
                let stroke = flags & 0x8000_0000 != 0;
                let even_odd = flags & 0x4000_0000 != 0;
                let (r, g, b, a) = (
                    (word & 0xFF) as u32,
                    ((word >> 8) & 0xFF) as u32,
                    ((word >> 16) & 0xFF) as u32,
                    ((word >> 24) & 0xFF) as u8,
                );
                let un = |c: u32| -> f64 {
                    if a == 0 {
                        0.0
                    } else if a == 255 {
                        c as f64 / 255.0
                    } else {
                        ((c * 255) / u32::from(a)).min(255) as f64 / 255.0
                    }
                };
                if a < 255 {
                    let slot = *gs_cache.entry(a).or_insert_with(|| {
                        gs_alphas.push(a);
                        gs_alphas.len() - 1
                    });
                    content.push_str(&format!("/GS{} gs\n", slot + 1));
                }
                if stroke {
                    content.push_str(&format!("{:.4} {:.4} {:.4} RG\n", un(r), un(g), un(b)));
                    content.push_str(&format!("{:.2} w\n", path.line_width * sx));
                    let cap = match flags & 0x0C00_0000 {
                        0x0800_0000 => 1,
                        0x0400_0000 => 2,
                        _ => 0,
                    };
                    content.push_str(&format!("{cap} J\n"));
                    let join_bits = flags & 0x3000_0000;
                    let join = match join_bits {
                        0x1000_0000 => 0,
                        0x2000_0000 => 1,
                        _ => 2,
                    };
                    content.push_str(&format!("{join} j\n"));
                    if join_bits == 0x1000_0000 {
                        let miter = f16_bits_to_f64((flags & 0xFFFF) as u16);
                        content.push_str(&format!("{miter:.2} M\n"));
                    }
                } else {
                    content.push_str(&format!("{:.4} {:.4} {:.4} rg\n", un(r), un(g), un(b)));
                }
                emit_vector_path(&mut content, &path.segs, path.transform, &to_page);
                content.push_str(if stroke {
                    "S\n"
                } else if even_odd {
                    "f*\n"
                } else {
                    "f\n"
                });
            }
            0x28C => {
                // IMAGE fill over its rect path.
                let offset = word_ix;
                let width_height = draw_word(word_ix + 1)?;
                let _ = width_height;
                let sample_alpha = (draw_word(word_ix + 2)? & 0xFF) as u8;
                word_ix += 3;
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let (_patch_index, image) = enc
                    .resources
                    .patches
                    .iter()
                    .enumerate()
                    .find_map(|(i, patch)| match patch {
                        Patch::Image {
                            draw_data_offset,
                            image,
                        } if *draw_data_offset == offset => Some((i, image)),
                        _ => None,
                    })
                    .ok_or_else(|| "vector export: image patch not found".to_owned())?;
                // Image patches become traced outline paths
                // (even-odd fill) instead of raster images.
                let (color, loops) = trace_image_alpha(image, sample_alpha)?;
                if !loops.is_empty() {
                    content.push_str(&format!(
                        "{:.4} {:.4} {:.4} rg\n",
                        color.0, color.1, color.2
                    ));
                    for lp in &loops {
                        for (i, &(px, py)) in lp.iter().enumerate() {
                            let p = to_page(path.transform, (px, py));
                            content.push_str(&format!(
                                "{:.2} {:.2} {}\n",
                                p.0,
                                p.1,
                                if i == 0 { "m" } else { "l" }
                            ));
                        }
                        content.push_str("h\n");
                    }
                    content.push_str("f*\n");
                }
            }
            0x49 => {
                // BEGIN_CLIP: consumes the clip shape path.
                let blend = draw_word(word_ix)?;
                let alpha_bits = draw_word(word_ix + 1)?;
                word_ix += 2;
                if blend != 0x8003 {
                    return Err(format!(
                        "vector export: unsupported clip blend mode {blend:#x}"
                    ));
                }
                if f32::from_bits(alpha_bits) != 1.0 {
                    return Err("vector export: translucent clip is unsupported".to_owned());
                }
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                content.push_str("q\n");
                emit_vector_path(&mut content, &path.segs, path.transform, &to_page);
                content.push_str(if path.style_flags & 0x4000_0000 != 0 {
                    "W* n\n"
                } else {
                    "W n\n"
                });
            }
            0x21 => {
                // END_CLIP: consumes its dummy empty path.
                let _ = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                content.push_str("Q\n");
            }
            0x114 | 0x29C => {
                // Batch 586: linear/radial gradient fill/stroke
                // via an inline Type-2 Pattern (Repeat/Reflect
                // via extended stitching; see
                // register_gradient_pattern).
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let flags = path.style_flags;
                let stroke = flags & 0x8000_0000 != 0;
                let even_odd = flags & 0x4000_0000 != 0;
                let slot = register_gradient_pattern(
                    enc,
                    tag.0,
                    word_ix,
                    path.transform,
                    sx,
                    &to_page,
                    rect,
                    &mut patterns,
                )?;
                word_ix += if tag.0 == 0x114 { 5 } else { 7 };
                if stroke {
                    content.push_str(&format!("/Pattern CS\n/GP{slot} SCN\n"));
                    content.push_str(&format!("{:.2} w\n", path.line_width * sx));
                    let cap = match flags & 0x0C00_0000 {
                        0x0800_0000 => 1,
                        0x0400_0000 => 2,
                        _ => 0,
                    };
                    content.push_str(&format!("{cap} J\n"));
                    let join_bits = flags & 0x3000_0000;
                    let join = match join_bits {
                        0x1000_0000 => 0,
                        0x2000_0000 => 1,
                        _ => 2,
                    };
                    content.push_str(&format!("{join} j\n"));
                    if join_bits == 0x1000_0000 {
                        let miter = f16_bits_to_f64((flags & 0xFFFF) as u16);
                        content.push_str(&format!("{miter:.2} M\n"));
                    }
                } else {
                    content.push_str(&format!("/Pattern cs\n/GP{slot} scn\n"));
                }
                emit_vector_path(&mut content, &path.segs, path.transform, &to_page);
                content.push_str(if stroke {
                    "S\n"
                } else if even_odd {
                    "f*\n"
                } else {
                    "f\n"
                });
            }
            0x254 => {
                // Batch 591: sweep gradients have no native PDF
                // shading; approximate with angular wedge slices
                // (solid mid-angle colors). Repeat/Reflect
                // remainders cycle/mirror the ramp (below).
                let offset = word_ix;
                let f32word = |ix: usize| -> Result<f64, String> {
                    Ok(f64::from(f32::from_bits(draw_word(ix)?)))
                };
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let flags = path.style_flags;
                let stroke = flags & 0x8000_0000 != 0;
                let even_odd = flags & 0x4000_0000 != 0;
                let center = (f32word(word_ix + 1)?, f32word(word_ix + 2)?);
                let t0 = f32word(word_ix + 3)?;
                let t1 = f32word(word_ix + 4)?;
                word_ix += 5;
                let ramp = enc
                    .resources
                    .patches
                    .iter()
                    .find_map(|patch| match patch {
                        Patch::Ramp {
                            draw_data_offset,
                            stops,
                            extend,
                            ..
                        } if *draw_data_offset == offset => Some((stops.clone(), *extend)),
                        _ => None,
                    })
                    .ok_or_else(|| "vector export: gradient ramp patch not found".to_owned())?;
                let extend = ramp.1;
                if !matches!(
                    extend,
                    vello::peniko::Extend::Pad
                        | vello::peniko::Extend::Repeat
                        | vello::peniko::Extend::Reflect
                ) {
                    return Err(format!(
                        "vector export: unsupported gradient extend {:?}",
                        extend
                    ));
                }
                let stops = ramp_stop_colors(enc, ramp.0);
                if stops.is_empty() {
                    return Err("vector export: gradient ramp has no stops".to_owned());
                }
                let span = t1 - t0;
                if span.is_finite() && span != 0.0 {
                    // Coverage radius from the path's own points.
                    let mut radius = 1.0f64;
                    let mut visit = |x: f64, y: f64, radius: &mut f64| {
                        let d = ((x - center.0).powi(2) + (y - center.1).powi(2)).sqrt();
                        if d > *radius {
                            *radius = d;
                        }
                    };
                    for seg in &path.segs {
                        match *seg {
                            VectorSeg::Move(x, y) | VectorSeg::Line(x, y) => {
                                visit(x, y, &mut radius)
                            }
                            VectorSeg::Quad(x1, y1, x2, y2) => {
                                visit(x1, y1, &mut radius);
                                visit(x2, y2, &mut radius);
                            }
                            VectorSeg::Cubic(x1, y1, x2, y2, x3, y3) => {
                                visit(x1, y1, &mut radius);
                                visit(x2, y2, &mut radius);
                                visit(x3, y3, &mut radius);
                            }
                            VectorSeg::Close => {}
                        }
                    }
                    let radius = radius * 1.05 + 1.0;
                    let wedges = ((span.abs() * 72.0).ceil() as i32).clamp(8, 360) as usize;
                    let sector = |content: &mut String, a0: f64, a1: f64| {
                        let mut segs = vec![VectorSeg::Move(center.0, center.1)];
                        for step in 0..=2 {
                            let angle =
                                (a0 + (a1 - a0) * (step as f64 / 2.0)) * std::f64::consts::TAU;
                            segs.push(VectorSeg::Line(
                                center.0 + radius * angle.cos(),
                                center.1 + radius * angle.sin(),
                            ));
                        }
                        segs.push(VectorSeg::Close);
                        emit_vector_path(content, &segs, path.transform, &to_page);
                    };
                    let mut paint_wedge =
                        |content: &mut String, a0: f64, a1: f64, color: [f64; 3]| {
                            content.push_str("q\n");
                            sector(content, a0, a1);
                            content.push_str("W n\n");
                            if stroke {
                                content.push_str(&format!(
                                    "{:.4} {:.4} {:.4} RG\n",
                                    color[0], color[1], color[2]
                                ));
                                content.push_str(&format!("{:.2} w\n", path.line_width * sx));
                                let cap = match flags & 0x0C00_0000 {
                                    0x0800_0000 => 1,
                                    0x0400_0000 => 2,
                                    _ => 0,
                                };
                                content.push_str(&format!("{cap} J\n"));
                                let join_bits = flags & 0x3000_0000;
                                let join = match join_bits {
                                    0x1000_0000 => 0,
                                    0x2000_0000 => 1,
                                    _ => 2,
                                };
                                content.push_str(&format!("{join} j\n"));
                                if join_bits == 0x1000_0000 {
                                    let miter = f16_bits_to_f64((flags & 0xFFFF) as u16);
                                    content.push_str(&format!("{miter:.2} M\n"));
                                }
                            } else {
                                content.push_str(&format!(
                                    "{:.4} {:.4} {:.4} rg\n",
                                    color[0], color[1], color[2]
                                ));
                            }
                            emit_vector_path(content, &path.segs, path.transform, &to_page);
                            content.push_str(if stroke {
                                "S\n"
                            } else if even_odd {
                                "f*\n"
                            } else {
                                "f\n"
                            });
                            content.push_str("Q\n");
                        };
                    for index in 0..wedges {
                        let f0 = index as f64 / wedges as f64;
                        let f1 = (index + 1) as f64 / wedges as f64;
                        let mid = (f0 + f1) / 2.0;
                        paint_wedge(
                            &mut content,
                            t0 + span * f0,
                            t0 + span * f1,
                            ramp_color_at(&stops, mid),
                        );
                    }
                    // Remainder past the sweep end (the rest of
                    // the one-turn window from `t0`): Pad takes
                    // the end color; Repeat/Reflect subdivide it
                    // at the main wedges' angular step, sampling
                    // `u = (angle - t0) / span` at each mid-angle
                    // through `fract(u)` / the triangle-wave
                    // mirror `1 - |1 - 2 * fract(u / 2)|`. Spans
                    // of a full turn or more leave no remainder
                    // (the wedge loop above covers the turn).
                    if span.abs() < 1.0 {
                        let remainder_end = if span > 0.0 { t0 + 1.0 } else { t0 - 1.0 };
                        match extend {
                            vello::peniko::Extend::Pad => {
                                paint_wedge(
                                    &mut content,
                                    t1,
                                    remainder_end,
                                    ramp_color_at(&stops, 1.0),
                                );
                            }
                            vello::peniko::Extend::Repeat | vello::peniko::Extend::Reflect => {
                                let step = span.abs() / wedges as f64;
                                let remainder_wedges =
                                    (((remainder_end - t1).abs() / step).ceil() as i32)
                                        .clamp(1, 360) as usize;
                                for index in 0..remainder_wedges {
                                    let f0 = index as f64 / remainder_wedges as f64;
                                    let f1 = (index + 1) as f64 / remainder_wedges as f64;
                                    let a0 = t1 + (remainder_end - t1) * f0;
                                    let a1 = t1 + (remainder_end - t1) * f1;
                                    let u = ((a0 + a1) / 2.0 - t0) / span;
                                    let mapped = if extend == vello::peniko::Extend::Repeat {
                                        u.fract()
                                    } else {
                                        1.0 - (1.0 - 2.0 * (u / 2.0).fract()).abs()
                                    };
                                    paint_wedge(
                                        &mut content,
                                        a0,
                                        a1,
                                        ramp_color_at(&stops, mapped),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            0x2D4 => {
                // Batch 592: blurred rounded rect approximated
                // by concentric rounded-rect layers whose
                // alphas stack to the Gaussian coverage falloff
                // (0.4-sigma steps out to 3 sigma, then solid).
                let color_word = draw_word(word_ix)?;
                let f32word = |ix: usize| -> Result<f64, String> {
                    Ok(f64::from(f32::from_bits(draw_word(ix)?)))
                };
                let width = f32word(word_ix + 1)?;
                let height = f32word(word_ix + 2)?;
                let radius = f32word(word_ix + 3)?;
                let std_dev = f32word(word_ix + 4)?;
                word_ix += 5;
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let (r, g, b, a) = (
                    (color_word & 0xFF) as u32,
                    ((color_word >> 8) & 0xFF) as u32,
                    ((color_word >> 16) & 0xFF) as u32,
                    ((color_word >> 24) & 0xFF) as u8,
                );
                let un = |c: u32| -> f64 {
                    if a == 0 {
                        0.0
                    } else if a == 255 {
                        c as f64 / 255.0
                    } else {
                        ((c * 255) / u32::from(a)).min(255) as f64 / 255.0
                    }
                };
                let mut layers: Vec<(f64, f64)> = Vec::new();
                if std_dev > 0.0 && std_dev.is_finite() {
                    let step = std_dev * 0.4;
                    let rings = ((3.0 * std_dev) / step).ceil() as usize;
                    let mut alphas = vec![0.0f64; rings];
                    // Suffix products from the outside in:
                    // P_i = 1 - A(e_i), a_i = 1 - P_i / P_{i+1}.
                    let mut suffix = 1.0f64;
                    for index in (1..=rings).rev() {
                        let e = index as f64 * step;
                        let target =
                            0.5 * (1.0 - erf_approx(e / (std_dev * std::f64::consts::SQRT_2)));
                        let p_i = 1.0 - target;
                        alphas[index - 1] = (1.0 - p_i / suffix).clamp(0.0, 1.0);
                        suffix = p_i;
                    }
                    for index in (1..=rings).rev() {
                        layers.push((index as f64 * step, alphas[index - 1]));
                    }
                }
                layers.push((0.0, 1.0));
                content.push_str("q\n");
                for (expansion, layer_alpha) in layers {
                    let total_alpha = (f64::from(a) * layer_alpha).round().clamp(0.0, 255.0) as u8;
                    if total_alpha == 0 {
                        continue;
                    }
                    if total_alpha < 255 {
                        let slot = *gs_cache.entry(total_alpha).or_insert_with(|| {
                            gs_alphas.push(total_alpha);
                            gs_alphas.len() - 1
                        });
                        content.push_str(&format!("/GS{} gs\n", slot + 1));
                    }
                    content.push_str(&format!("{:.4} {:.4} {:.4} rg\n", un(r), un(g), un(b)));
                    let segs = rounded_rect_segs(
                        width / 2.0 + expansion,
                        height / 2.0 + expansion,
                        radius + expansion,
                    );
                    emit_vector_path(&mut content, &segs, path.transform, &to_page);
                    content.push_str("f\n");
                }
                content.push_str("Q\n");
            }
            other => {
                return Err(format!("vector export: unknown draw tag {other:#x}"));
            }
        }
    }
    if path_ix != paths.len() {
        return Err("vector export: path/draw count mismatch".to_owned());
    }

    Ok(VectorPageContent {
        content,
        images,
        gs_alphas,
        patterns,
    })
}

fn assemble_vector_pdf(pages: &[VectorPageContent], paper: (u32, u32)) -> Vec<u8> {
    assemble_vector_pdf_pages(
        &pages
            .iter()
            .map(|page| vec![page.clone()])
            .collect::<Vec<_>>(),
        paper,
    )
}

/// Multi-system assembly (batch 548): each page stacks several
/// decoded systems; per-system content is concatenated with
/// image/ExtGState names rebased onto the page namespace.
fn assemble_vector_pdf_pages(pages: &[Vec<VectorPageContent>], paper: (u32, u32)) -> Vec<u8> {
    let (page_w_pt, page_h_pt) = paper;
    // Object layout: 1 catalog, 2 pages, then per page (page,
    // content, image (+smask) objects, ExtGState), info last.
    struct PageLayout {
        page_id: usize,
        content_id: usize,
        image_ids: Vec<(usize, Option<usize>)>,
        gs_ids: Vec<usize>,
    }
    let mut layouts: Vec<PageLayout> = Vec::with_capacity(pages.len());
    let mut next_id = 3usize;
    for page in pages {
        let page_id = next_id;
        next_id += 1;
        let content_id = next_id;
        next_id += 1;
        let mut image_ids: Vec<(usize, Option<usize>)> = Vec::new();
        for system in page {
            for (_, smask, _, _) in &system.images {
                let id = next_id;
                next_id += 1;
                let smask_id = if smask.is_some() {
                    let s = next_id;
                    next_id += 1;
                    Some(s)
                } else {
                    None
                };
                image_ids.push((id, smask_id));
            }
        }
        let mut gs_ids: Vec<usize> = Vec::new();
        for system in page {
            for _ in &system.gs_alphas {
                gs_ids.push(next_id);
                next_id += 1;
            }
        }
        layouts.push(PageLayout {
            page_id,
            content_id,
            image_ids,
            gs_ids,
        });
    }
    let info_id = next_id;
    let kids = layouts
        .iter()
        .map(|layout| format!("{} 0 R", layout.page_id))
        .collect::<Vec<_>>()
        .join(" ");

    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>\n".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>\n", pages.len()).into_bytes(),
    ];
    for (page, layout) in pages.iter().zip(&layouts) {
        let xobject_dict = layout
            .image_ids
            .iter()
            .enumerate()
            .map(|(i, (id, _))| format!("/Im{} {id} 0 R", i + 1))
            .collect::<Vec<_>>()
            .join(" ");
        let mut resources = String::from("<< ");
        if !xobject_dict.is_empty() {
            resources.push_str(&format!("/XObject << {xobject_dict} >> "));
        }
        if !layout.gs_ids.is_empty() {
            let gs_dict = layout
                .gs_ids
                .iter()
                .enumerate()
                .map(|(i, id)| format!("/GS{} {id} 0 R", i + 1))
                .collect::<Vec<_>>()
                .join(" ");
            resources.push_str(&format!("/ExtGState << {gs_dict} >> "));
        }
        // Batch 586: inline gradient patterns, numbered across
        // the page's systems in order (content rebasing below).
        {
            let mut pattern_dict = String::new();
            let mut pattern_slot = 0usize;
            for system in page {
                for pattern in &system.patterns {
                    pattern_slot += 1;
                    pattern_dict.push_str(&format!("/GP{pattern_slot} {pattern} "));
                }
            }
            if pattern_slot > 0 {
                resources.push_str(&format!("/Pattern << {pattern_dict}>> "));
            }
        }
        resources.push_str(">>");
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w_pt} {page_h_pt}] \
/Resources {resources} /Contents {} 0 R >>\n",
                layout.content_id
            )
            .into_bytes(),
        );
        // Concatenate this page's systems, rebasing their
        // /Im, /GS and /GP names onto the page namespace
        // (descending slot order so replacements cannot cascade).
        let mut merged_content = String::new();
        {
            let mut image_base = 0usize;
            let mut gs_base = 0usize;
            let mut pattern_base = 0usize;
            for system in page {
                let mut sys_content = system.content.clone();
                for slot in (0..system.images.len()).rev() {
                    sys_content = sys_content.replace(
                        &format!("/Im{} ", slot + 1),
                        &format!("/Im{} ", image_base + slot + 1),
                    );
                }
                for gi in (0..system.gs_alphas.len()).rev() {
                    sys_content = sys_content.replace(
                        &format!("/GS{} ", gi + 1),
                        &format!("/GS{} ", gs_base + gi + 1),
                    );
                }
                for gi in (0..system.patterns.len()).rev() {
                    sys_content = sys_content.replace(
                        &format!("/GP{} ", gi + 1),
                        &format!("/GP{} ", pattern_base + gi + 1),
                    );
                }
                merged_content.push_str(&sys_content);
                image_base += system.images.len();
                gs_base += system.gs_alphas.len();
                pattern_base += system.patterns.len();
            }
        }
        objects.push(
            format!(
                "<< /Length {} >>\nstream\n{}endstream\n",
                merged_content.len(),
                merged_content
            )
            .into_bytes(),
        );
        let mut slot = 0usize;
        for system in page {
            for (rgb, smask, w, h) in system.images.iter() {
                let (_, smask_id) = layout.image_ids[slot];
                let mut dict = format!(
                    "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} \
/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode "
                );
                if let Some(sid) = smask_id {
                    dict.push_str(&format!("/SMask {sid} 0 R "));
                }
                dict.push_str(&format!("/Length {} >>\nstream\n", rgb.len()));
                let mut obj = dict.into_bytes();
                obj.extend_from_slice(rgb);
                obj.extend_from_slice(b"\nendstream\n");
                objects.push(obj);
                if let (Some(smask_stream), Some(_sid)) = (smask, smask_id) {
                    let mut sobj = format!(
                        "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} \
/ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode \
/Length {} >>\nstream\n",
                        smask_stream.len()
                    )
                    .into_bytes();
                    sobj.extend_from_slice(smask_stream);
                    sobj.extend_from_slice(b"\nendstream\n");
                    objects.push(sobj);
                }
                slot += 1;
            }
        }
        for system in page {
            for alpha in &system.gs_alphas {
                let a = f64::from(*alpha) / 255.0;
                objects
                    .push(format!("<< /Type /ExtGState /CA {a:.4} /ca {a:.4} >>\n").into_bytes());
            }
        }
    }
    objects.push(b"<< /Producer (Hirari) /Title (Hirari score vector) >>\n".to_vec());
    debug_assert_eq!(objects.len(), info_id);

    let mut pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        pdf.extend_from_slice(object);
        if !object.ends_with(b"\n") {
            pdf.push(b'\n');
        }
        pdf.extend_from_slice(b"endobj\n");
    }
    let xref_pos = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info {info_id} 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    pdf
}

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

    fn render_score_image_at(&self, width: u32, scale: f32) -> Result<ame_ui::RgbaImage, String> {
        let theme = notation_last_theme();
        ame_ui::render_canvas_offscreen(
            width,
            NOTATION_EXPORT_HEIGHT,
            scale,
            theme.background,
            &theme,
            &[],
            |scene, bounds, context| {
                self.draw_notation(scene, bounds, context);
            },
        )
    }

    /// Exports the current notation window as a PNG (batch 429,
    /// AmeUI #124): the same follow-playhead window `draw_notation`
    /// paints, rendered offscreen at 1280x520 logical at 2x (see the
    /// export test) through `ame_ui::render_canvas_offscreen`, then
    /// written with `save_png_rgba`.
    pub(in crate::ameui) fn export_score_png(&self, path: &std::path::Path) -> Result<(), String> {
        let image = self.render_score_image(NOTATION_EXPORT_SCALE)?;
        ame_ui::save_png_rgba(image.width(), image.height(), image.as_raw(), path)
    }

    /// Exports the current notation window as a print-ready PDF
    /// (batch 540): the same offscreen painter at 3x, embedded as a
    /// FlateDecode RGB image on an A4 landscape page. This is a raster
    /// print export of the current window, not vector engraving
    /// (declared).
    pub(in crate::ameui) fn export_score_pdf(&self, path: &std::path::Path) -> Result<(), String> {
        let image = self.render_score_image(NOTATION_PDF_EXPORT_SCALE)?;
        let paper = notation_pdf_paper(notation_view_snapshot().pdf_paper);
        let bytes =
            score_pdf_bytes_multi_paper(&[(image.width(), image.height(), image.as_raw())], paper)?;
        std::fs::write(path, bytes).map_err(|error| format!("PDF write failed: {error}"))
    }

    /// System break beats for all-pages exports (batch 570/579):
    /// labelled rehearsal marks plus meter/key change beats
    /// (the same beats the painter doubles bars at), merged as
    /// the desired-break set for [`notation_pdf_system_windows`]' DP.
    fn notation_pdf_break_beats(&self) -> Vec<f64> {
        let mut beats: Vec<f64> = self
            .markers
            .get()
            .iter()
            .filter(|marker| !marker.label.trim().is_empty())
            .map(|marker| marker.beat)
            .collect();
        let meter_events = self.core.as_ref().map_or_else(Vec::new, |core| {
            crate::ui_shared::arrange_model::valid_time_signatures(
                &core.get_time_signature_events(),
            )
        });
        beats.extend(notation_change_barline_beats(
            &meter_events,
            &self.key_signature_events.get(),
        ));
        beats
    }

    /// Exports the whole score as a multi-page PDF (batch 542):
    /// successive windows at the selected span (32/64/128 beats,
    /// capped at [`NOTATION_PDF_MAX_PAGES`] pages) starting at
    /// beat 0, one raster page each. Pages slice at span
    /// boundaries (notes sounding across a boundary follow the
    /// window paint's intersection rule — declared v1). The
    /// session view state is restored afterwards.
    pub(in crate::ameui) fn export_score_pdf_all(
        &self,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let view = notation_view_snapshot();
        let span = sanitize_notation_window_beats(view.window_beats);
        let track_id = self.piano_track.get();
        let end_beat = self
            .piano_notes
            .get()
            .iter()
            .filter(|note| note.track_id == track_id)
            .map(|note| f64::from(note.start_beat) + f64::from(note.length_beats))
            .fold(0.0f64, |a, b| a.max(b));
        let measure_starts = self.measure_starts.get();
        let paper = notation_pdf_paper(view.pdf_paper);
        // Batch 570/579: rehearsal marks and meter/key changes
        // are desired system breaks (DP discount).
        let break_beats = self.notation_pdf_break_beats();
        let systems =
            notation_pdf_system_windows(end_beat, &measure_starts, span, paper, &break_beats);
        let saved = notation_view_snapshot();
        let mut images: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(systems.len());
        for (system_index, (start, sys_span)) in systems.iter().enumerate() {
            NOTATION_VIEW.with(|cell| {
                let mut view = cell.borrow_mut();
                view.follow = false;
                view.manual_start = Some(*start);
                view.window_beats = *sys_span;
            });
            // Batch 570: non-final systems justify to the slot
            // width; the final system keeps its natural width.
            let justified = system_index + 1 < systems.len();
            let image = self.render_score_image_at(
                notation_pdf_system_canvas_width_justified(*sys_span, paper, justified),
                NOTATION_PDF_EXPORT_SCALE,
            )?;
            images.push((image.width(), image.height(), image.as_raw().to_vec()));
        }
        NOTATION_VIEW.with(|cell| *cell.borrow_mut() = saved);
        let refs: Vec<(u32, u32, &[u8])> = images
            .iter()
            .map(|(w, h, raw)| (*w, *h, raw.as_slice()))
            .collect();
        // Batch 548: stack systems per page (2 landscape / 3
        // portrait) instead of one window per page.
        let per_page = notation_pdf_systems_per_page(paper);
        let pages: Vec<Vec<(u32, u32, &[u8])>> =
            refs.chunks(per_page).map(|chunk| chunk.to_vec()).collect();
        let bytes = score_pdf_bytes_systems_paper(&pages, paper)?;
        std::fs::write(path, bytes).map_err(|error| format!("PDF write failed: {error}"))
    }

    /// Captures the notation scene itself (batch 544) instead of
    /// rasterizing it: same offscreen setup as
    /// `ame_ui::render_canvas_offscreen` (device/engine/context
    /// via public APIs), painted at logical size with a 3x text
    /// scale factor, so the vector decoder sees logical coords.
    fn capture_score_scene(&self) -> Result<vello::Scene, String> {
        self.capture_score_scene_at(NOTATION_EXPORT_WIDTH)
    }

    fn capture_score_scene_at(&self, width: u32) -> Result<vello::Scene, String> {
        let theme = notation_last_theme();
        let mut context = vello::util::RenderContext::new();
        let device_id = pollster::block_on(context.device(None))
            .ok_or_else(|| "no wgpu adapter found for offscreen canvas render".to_owned())?;
        let device = &context.devices[device_id].device;
        let queue = &context.devices[device_id].queue;
        let mut engine =
            ame_ui::core::engine::Engine::new(device).map_err(|error| error.to_string())?;
        let mut canvas_ctx =
            ame_ui::app::CanvasContext::new(device, queue, &mut engine, &theme, &[]);
        let bounds = ame_ui::app::CanvasBounds {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: NOTATION_EXPORT_HEIGHT as f32,
            clip_x: 0.0,
            clip_y: 0.0,
            clip_width: width as f32,
            clip_height: NOTATION_EXPORT_HEIGHT as f32,
            scale_factor: NOTATION_PDF_EXPORT_SCALE,
        };
        let mut scene = vello::Scene::new();
        self.draw_notation(&mut scene, bounds, &mut canvas_ctx);
        Ok(scene)
    }

    /// Exports the current notation window as a vector PDF
    /// (batch 544): the captured scene's paths become PDF path
    /// operators; plain-label glyph runs become font outlines,
    /// and rasterized image patches are traced to outlines.
    /// Unsupported brushes
    /// linear/radial gradients decode to shadings (batch 586), sweep gradients to wedge slices (batch 591), blur rects to layered rounded rects (batch 592), and solid-brush glyph runs to font outlines (batch 593).
    pub(in crate::ameui) fn export_score_pdf_vector(
        &self,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let scene = self.capture_score_scene()?;
        let bytes = score_pdf_vector_bytes_paper(
            &scene,
            f64::from(NOTATION_EXPORT_WIDTH),
            f64::from(NOTATION_EXPORT_HEIGHT),
            notation_pdf_paper(notation_view_snapshot().pdf_paper),
        )?;
        std::fs::write(path, bytes).map_err(|error| format!("PDF write failed: {error}"))
    }

    /// Exports the whole score as a multi-page vector PDF
    /// (batch 545): the batch-542 page slicing applied to scene
    /// captures (32-page cap, span boundaries — declared, like
    /// the raster all-pages export).
    pub(in crate::ameui) fn export_score_pdf_vector_all(
        &self,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let view = notation_view_snapshot();
        let span = sanitize_notation_window_beats(view.window_beats);
        let track_id = self.piano_track.get();
        let end_beat = self
            .piano_notes
            .get()
            .iter()
            .filter(|note| note.track_id == track_id)
            .map(|note| f64::from(note.start_beat) + f64::from(note.length_beats))
            .fold(0.0f64, |a, b| a.max(b));
        let measure_starts = self.measure_starts.get();
        let paper = notation_pdf_paper(view.pdf_paper);
        // Batch 570/579: rehearsal marks and meter/key changes
        // are desired system breaks (DP discount).
        let break_beats = self.notation_pdf_break_beats();
        let systems =
            notation_pdf_system_windows(end_beat, &measure_starts, span, paper, &break_beats);
        let saved = notation_view_snapshot();
        let collected: Result<Vec<vello::Scene>, String> = systems
            .iter()
            .enumerate()
            .map(|(system_index, (start, sys_span))| {
                NOTATION_VIEW.with(|cell| {
                    let mut view = cell.borrow_mut();
                    view.follow = false;
                    view.manual_start = Some(*start);
                    view.window_beats = *sys_span;
                });
                // Batch 570: non-final systems justify to the
                // slot width; the final keeps its natural width.
                let justified = system_index + 1 < systems.len();
                self.capture_score_scene_at(notation_pdf_system_canvas_width_justified(
                    *sys_span, paper, justified,
                ))
            })
            .collect();
        NOTATION_VIEW.with(|cell| *cell.borrow_mut() = saved);
        let scenes = collected?;
        // Batch 548: decode each system into its page slot
        // (2 per landscape page / 3 per portrait) and assemble
        // multi-system pages.
        let per_page = notation_pdf_systems_per_page(paper);
        let mut pages: Vec<Vec<VectorPageContent>> = Vec::new();
        for (i, scene) in scenes.iter().enumerate() {
            let slot_in_page = i % per_page;
            if slot_in_page == 0 {
                pages.push(Vec::new());
            }
            // Batch 552 natural widths; batch 570 justifies
            // non-final systems to the slot width (same width
            // the capture above used).
            let justified = i + 1 < systems.len();
            let canvas_w = f64::from(notation_pdf_system_canvas_width_justified(
                systems[i].1,
                paper,
                justified,
            ));
            let aspect = canvas_w / f64::from(NOTATION_EXPORT_HEIGHT);
            let rect = notation_pdf_system_slot(paper, aspect, slot_in_page);
            pages
                .last_mut()
                .expect("page just pushed")
                .push(decode_vector_page_rect(
                    scene,
                    canvas_w,
                    f64::from(NOTATION_EXPORT_HEIGHT),
                    rect,
                    f64::from(paper.1),
                )?);
        }
        let bytes = assemble_vector_pdf_pages(&pages, paper);
        std::fs::write(path, bytes).map_err(|error| format!("PDF write failed: {error}"))
    }

    /// Key signature for marquee resolution (batch 448): same
    /// core read the Down arm uses, factored out for the Up arm.
    fn notation_key_signature(&self) -> KeySignatureContract {
        self.core
            .as_ref()
            .map_or_else(KeySignatureContract::default, |core| core.key_signature())
    }

    pub(in crate::ameui) fn on_notation_pointer(&mut self, event: CanvasPointerEvent) -> bool {
        let track_id = self.piano_track.get();
        let geometry = notation_geometry_snapshot()
            .unwrap_or_else(|| NotationGeometry::new(0.0, 0.0, 640.0, 260.0));
        // Edits and previews must redraw: bump the dirty generation and
        // the piano scene revision in lockstep, exactly like
        // `on_piano_pointer` (the notation canvas subscribes to the
        // same revision).
        self.dirty_piano
            .set((track_id, self.dirty_piano.get().1.wrapping_add(1)));
        self.piano_scene_revision
            .set(self.piano_scene_revision.get().wrapping_add(1));
        // Hover highlight for the notehead under an idle pointer; cleared
        // on Leave and presses, skipped while an edit/marquee owns the drag.
        let mut hover_changed = false;
        if matches!(
            event.phase,
            CanvasPointerPhase::Enter | CanvasPointerPhase::Moved | CanvasPointerPhase::Leave
        ) && event.button.is_none()
            && self.piano_edit.is_none()
            && self.piano_marquee.is_none()
        {
            let next = if event.phase == CanvasPointerPhase::Leave {
                None
            } else {
                let notes = self.piano_notes.get();
                let visible: Vec<(usize, PianoNote)> = notes
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| {
                        let beat = f64::from(note.start_beat.max(0.0));
                        note.track_id == track_id
                            && notation_note_intersects_window(
                                beat,
                                f64::from(note.length_beats),
                                geometry.window_start,
                                geometry.window_end(),
                            )
                    })
                    .map(|(index, note)| (index, note.clone()))
                    .collect();
                let key_signature = self
                    .core
                    .as_ref()
                    .map_or_else(KeySignatureContract::default, |core| core.key_signature());
                let key_events = self.key_signature_events.get();
                let ottava_shifts = ottava_shifts_for_piano_notes(&notes, track_id);
                notation_note_at(
                    &geometry,
                    &key_events,
                    key_signature,
                    &visible,
                    event.x,
                    event.y,
                    &ottava_shifts,
                )
            };
            if next != self.notation_hover_note.get() {
                self.notation_hover_note.set(next);
                hover_changed = true;
            }
        }
        match event.phase {
            CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => hover_changed,
            CanvasPointerPhase::Down => {
                self.notation_hover_note.set(None);
                let notes = self.piano_notes.get();
                let visible: Vec<(usize, PianoNote)> = notes
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| {
                        // Same interval-intersection semantics as the
                        // paint: a note sounding into the window from
                        // before its left edge is hit by its body span
                        // inside the window (see
                        // `notation_note_intersects_window`).
                        let beat = f64::from(note.start_beat.max(0.0));
                        note.track_id == track_id
                            && notation_note_intersects_window(
                                beat,
                                f64::from(note.length_beats),
                                geometry.window_start,
                                geometry.window_end(),
                            )
                    })
                    .map(|(index, note)| (index, note.clone()))
                    .collect();
                let key_signature = self
                    .core
                    .as_ref()
                    .map_or_else(KeySignatureContract::default, |core| core.key_signature());
                let key_events = self.key_signature_events.get();
                // Batch 502: ottava-displaced heads hit-test on
                // their displayed rows.
                let ottava_shifts = ottava_shifts_for_piano_notes(&notes, track_id);
                // Batch 447: a press on a note's end edge must arm
                // Resize even when it lands at/after the exclusive
                // end beat (where `notation_note_at`'s half-open body
                // test misses and the press would otherwise Add a new
                // note). The handle check itself (row + 8px window)
                // is shared; copy/group contexts still fall through
                // to the generic arms below.
                let resize_press = if event.modifiers.shift
                    || event.modifiers.control
                    || event.modifiers.super_key
                {
                    None
                } else {
                    visible
                        .iter()
                        .find(|(index, candidate)| {
                            notation_resize_hit(
                                &geometry,
                                &key_events,
                                key_signature,
                                candidate,
                                ottava_shift_for(&ottava_shifts, *index),
                                event.x,
                                event.y,
                                8.0,
                            )
                        })
                        .map(|(index, _)| *index)
                };
                match notation_note_at(
                    &geometry,
                    &key_events,
                    key_signature,
                    &visible,
                    event.x,
                    event.y,
                    &ottava_shifts,
                ) {
                    Some(global_index) => {
                        let Some(note) = notes.get(global_index).cloned() else {
                            return false;
                        };
                        // Effective multi-selection: primary + Shift extras.
                        let mut effective = self.selected_notes.get();
                        if let Some(primary) = self.selected_note.get() {
                            if !effective.contains(&primary) {
                                effective.push(primary);
                            }
                        }
                        effective.sort_unstable();
                        if event.modifiers.shift {
                            // Shift-click toggles this note in the
                            // selection and never arms a drag edit.
                            if effective.contains(&global_index) {
                                effective.retain(|index| *index != global_index);
                            } else {
                                effective.push(global_index);
                            }
                            effective.sort_unstable();
                            effective.dedup();
                            let primary = if effective.contains(&global_index) {
                                Some(global_index)
                            } else {
                                effective.first().copied()
                            };
                            self.selected_notes.set(effective);
                            self.selected_note.set(primary);
                            return true;
                        }
                        // A press on a note inside a multi-selection
                        // drags the whole group; any other press resets
                        // to single.
                        let group_drag = effective.len() > 1 && effective.contains(&global_index);
                        if !group_drag {
                            self.selected_notes.set(Vec::new());
                        }
                        self.selected_note.set(Some(global_index));
                        if self.arrange_locked.get() {
                            self.status.set("NOTATION: ARRANGE LOCKED".to_owned());
                            return true;
                        }
                        let copy_drag = event.modifiers.control || event.modifiers.super_key;
                        // Batch 447: a press on the note's end edge
                        // (within the handle window, same row) arms a
                        // Resize instead of a Move — single-note edits
                        // only, and never under copy-drag. The head
                        // itself stays a Move handle. (A press a hair
                        // past the end can still resolve here: the
                        // generic body test is half-open, so the
                        // handle window is checked on the hit note —
                        // and also for the exclusive-end miss in the
                        // `None` arm below via `resize_press`.)
                        let resize_hit = !group_drag
                            && !copy_drag
                            && notation_resize_hit(
                                &geometry,
                                &key_events,
                                key_signature,
                                &note,
                                ottava_shift_for(&ottava_shifts, global_index),
                                event.x,
                                event.y,
                                8.0,
                            );
                        if resize_hit {
                            self.piano_edit = Some(PianoEdit {
                                kind: PianoEditKind::Resize,
                                note_index: Some(global_index),
                                down_x: event.x,
                                down_y: event.y,
                                orig_pitch: note.pitch,
                                orig_start: note.start_beat,
                                orig_length: note.length_beats,
                                delta_beats: 0.0,
                                delta_pitches: 0,
                                copy: false,
                                others: Vec::new(),
                                voice: 0,
                            });
                            return true;
                        }
                        let others = if group_drag {
                            effective
                                .iter()
                                .filter(|index| **index != global_index)
                                .filter_map(|index| {
                                    notes
                                        .get(*index)
                                        .map(|other| (*index, other.pitch, other.start_beat))
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        // A press anywhere else on the head/body arms
                        // a Move; only the end-edge handle (checked
                        // above) arms a Resize.
                        self.piano_edit = Some(PianoEdit {
                            kind: PianoEditKind::Move,
                            note_index: Some(global_index),
                            down_x: event.x,
                            down_y: event.y,
                            orig_pitch: note.pitch,
                            orig_start: note.start_beat,
                            orig_length: note.length_beats,
                            delta_beats: 0.0,
                            delta_pitches: 0,
                            copy: copy_drag,
                            others,
                            voice: 0,
                        });
                        true
                    }
                    None => {
                        // Batch 447: exclusive-end resize press (see
                        // `resize_press` above) — arm Resize on that
                        // note instead of adding a new one. Locked
                        // arrange still only selects.
                        if let Some(global_index) = resize_press {
                            let Some(note) = notes.get(global_index).cloned() else {
                                return false;
                            };
                            self.selected_notes.set(Vec::new());
                            self.selected_note.set(Some(global_index));
                            if self.arrange_locked.get() {
                                self.status.set("NOTATION: ARRANGE LOCKED".to_owned());
                                return true;
                            }
                            self.piano_edit = Some(PianoEdit {
                                kind: PianoEditKind::Resize,
                                note_index: Some(global_index),
                                down_x: event.x,
                                down_y: event.y,
                                orig_pitch: note.pitch,
                                orig_start: note.start_beat,
                                orig_length: note.length_beats,
                                delta_beats: 0.0,
                                delta_pitches: 0,
                                copy: false,
                                others: Vec::new(),
                                voice: 0,
                            });
                            return true;
                        }
                        if event.modifiers.shift {
                            // Batch 448: Shift-drag on empty staff
                            // space marquees notes (selection-only, so
                            // it also works under the arrange lock);
                            // it must not accidentally add a note.
                            self.notation_marquee = Some((event.x, event.y, event.x, event.y));
                            return true;
                        }
                        if self.arrange_locked.get() {
                            self.status.set("NOTATION: ARRANGE LOCKED".to_owned());
                            return true;
                        }
                        if track_id == 0 {
                            self.status.set("NOTATION: NO TRACK SELECTED".to_owned());
                            return true;
                        }
                        self.selected_notes.set(Vec::new());
                        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                        let beat = geometry.beat_at_local_x(event.x).min(
                            (geometry.window_start as f32 + geometry.window_beats as f32 - step)
                                .max(geometry.window_start as f32),
                        );
                        self.piano_edit = Some(PianoEdit {
                            kind: PianoEditKind::Add,
                            note_index: None,
                            down_x: event.x,
                            down_y: event.y,
                            orig_pitch: geometry.pitch_at_local_y(event.y),
                            orig_start: beat,
                            orig_length: 0.0,
                            delta_beats: 0.0,
                            delta_pitches: 0,
                            copy: false,
                            others: Vec::new(),
                            // Batch 459: score adds take the input
                            // voice selector's current voice.
                            voice: self.notation_input_voice.get().min(3),
                        });
                        true
                    }
                }
            }
            CanvasPointerPhase::Moved => {
                // Batch 448: a live marquee owns the drag (no edit is
                // armed alongside it).
                if let Some(marquee) = &mut self.notation_marquee {
                    marquee.2 = event.x;
                    marquee.3 = event.y;
                    return true;
                }
                let Some(edit) = self.piano_edit.as_mut() else {
                    return hover_changed;
                };
                let step = 4.0 / self.arrange_snap_division.get().max(1.0);
                let raw_beats = if geometry.px_per_beat > 0.0 {
                    ((event.x - edit.down_x) / geometry.px_per_beat) as f32
                } else {
                    0.0
                };
                edit.delta_beats = (raw_beats / step).round() * step;
                // Pitch delta through the staff-step mapping, not
                // pixels-per-semitone: the natural pitch of the current
                // row minus the natural pitch of the press row, added
                // to the note's own chromatic pitch at commit. A white
                // key source therefore lands on the destination row's
                // natural; a sharp source keeps its sharp offset.
                let down_pitch = i32::from(geometry.pitch_at_local_y(edit.down_y));
                edit.delta_pitches = i32::from(geometry.pitch_at_local_y(event.y)) - down_pitch;
                true
            }
            CanvasPointerPhase::Up => {
                // Batch 448: finish a Shift-drag marquee (selection
                // only — no edit, no undo). Hits ADD to the existing
                // selection (Shift semantics, piano-roll parity); the
                // first hit becomes primary. An empty rect preserves
                // the selection (the piano/arrange marquee behaviour).
                if let Some((x1, y1, x2, y2)) = self.notation_marquee.take() {
                    // Rebuild the same window-filtered visible set the
                    // Down arm hit-tested (track + window scope), so a
                    // note scrolled out of the window mid-drag cannot
                    // be selected by a stale rect.
                    let notes_now = self.piano_notes.get();
                    let visible_now: Vec<(usize, PianoNote)> = notes_now
                        .iter()
                        .enumerate()
                        .filter(|(_, note)| {
                            let beat = f64::from(note.start_beat.max(0.0));
                            note.track_id == track_id
                                && notation_note_intersects_window(
                                    beat,
                                    f64::from(note.length_beats),
                                    geometry.window_start,
                                    geometry.window_end(),
                                )
                        })
                        .map(|(index, note)| (index, note.clone()))
                        .collect();
                    let marquee_key_events = self.key_signature_events.get();
                    let marquee_shifts = ottava_shifts_for_piano_notes(&notes_now, track_id);
                    let hits = notation_notes_in_marquee(
                        &geometry,
                        &marquee_key_events,
                        self.notation_key_signature(),
                        &visible_now,
                        x1,
                        y1,
                        x2,
                        y2,
                        &marquee_shifts,
                    );
                    let mut effective = self.selected_notes.get();
                    if let Some(primary) = self.selected_note.get() {
                        if !effective.contains(&primary) {
                            effective.push(primary);
                        }
                    }
                    effective.extend(hits.iter().copied());
                    effective.sort_unstable();
                    effective.dedup();
                    if let Some(first) = hits.first() {
                        self.selected_note.set(Some(*first));
                    }
                    self.selected_notes.set(effective.clone());
                    self.status
                        .set(format!("{} NOTES SELECTED", effective.len()));
                    return true;
                }
                // A no-delta press is a click-select: discard the armed
                // edit without committing (a commit would clear the
                // selection the click just made), so the shared
                // selection mirrors survive for Delete. Real drags and
                // adds (and copy clicks) commit through the piano
                // roll's committer as one undo step.
                let click_select = self.piano_edit.as_ref().is_some_and(|edit| {
                    matches!(edit.kind, PianoEditKind::Move | PianoEditKind::Resize)
                        && !edit.copy
                        && edit.delta_beats == 0.0
                        && edit.delta_pitches == 0
                });
                if click_select {
                    self.piano_edit = None;
                } else if self.piano_edit.is_some() {
                    self.commit_piano_edit();
                }
                true
            }
            CanvasPointerPhase::Cancelled => {
                self.piano_edit = None;
                self.notation_marquee = None;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_geometry() -> NotationGeometry {
        // 640px over the 64-beat window = 10px per beat, at the origin.
        NotationGeometry::new(0.0, 0.0, 640.0, 260.0)
    }

    #[test]
    fn spacing_knots_give_dense_spans_more_room_and_round_trip() {
        // Batch 597: spans whose shortest note is a sixteenth
        // get relatively more width per beat than whole-note
        // spans (sqrt weights), and the geometry inverse
        // round-trips through the knots.
        let notes = [(0.0f64, 1.0f64), (1.0, 0.25), (2.0, 0.25), (3.0, 1.0)];
        let knots =
            notation_spacing_knots(&notes, &[], 0.0, 4.0, 300.0).expect("spacing knots must build");
        assert_eq!(knots.len(), 5, "edges plus one knot per onset: {knots:?}");
        assert_eq!(knots[0], (0.0, 0.0));
        assert_eq!(knots[4], (4.0, 300.0));
        // weights 1, .5, .5, 1 (total 3): knots at 0/100/150/200/300
        assert!(
            (knots[1].1 - 100.0).abs() < 1.0e-9,
            "whole-note span: {knots:?}"
        );
        assert!((knots[2].1 - 150.0).abs() < 1.0e-9, "dense span: {knots:?}");
        assert!((knots[3].1 - 200.0).abs() < 1.0e-9, "dense span: {knots:?}");
        for beat in [0.0, 0.5, 1.0, 1.5, 2.25, 3.0, 3.9, 4.0] {
            let offset = spacing_offset_at(&knots, beat);
            let back = spacing_beat_at(&knots, offset);
            assert!(
                (back - beat).abs() < 1.0e-9,
                "round trip {beat} -> {offset} -> {back}"
            );
        }
        // No notes in window: linear fallback (None).
        assert!(notation_spacing_knots(&[(100.0, 1.0)], &[], 0.0, 4.0, 300.0).is_none());

        // Geometry integration: spaced x positions differ from
        // linear, and the inverse maps back through the stash.
        let spaced = test_geometry()
            .with_window_beats(4.0)
            .with_spacing_notes(&notes, &[]);
        assert_eq!(spaced.x_for_beat(0.0), 0.0);
        assert_eq!(spaced.x_for_beat(4.0), 640.0);
        assert!(
            spaced.x_for_beat(1.0) > 160.0,
            "whole-note span is wider than linear"
        );
        assert!((f64::from(spaced.beat_at_local_x(spaced.x_for_beat(1.5))) - 1.5).abs() < 1.0e-6);
    }

    #[test]
    fn second_adjacent_chord_tones_displace_the_lower_head() {
        // Batch 598: within a same-onset, same-stem group, the
        // lower note of each adjacent-steps pair displaces.
        let chord = [
            render_test_note(60, 0.0, 1.0),
            render_test_note(62, 0.0, 1.0),
            render_test_note(64, 0.0, 1.0),
            render_test_note(67, 0.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&chord, &[0.0, 4.0], &[]);
        let displaced: Vec<bool> = layout.iter().map(|note| note.head_displaced).collect();
        assert_eq!(
            displaced,
            vec![true, true, false, false],
            "C and D displace (each is the lower of a seconds pair); E and G do not: {displaced:?}"
        );
        // A lone note and a thirds-only chord displace nothing.
        let thirds = [
            render_test_note(60, 0.0, 1.0),
            render_test_note(64, 0.0, 1.0),
            render_test_note(67, 4.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&thirds, &[0.0, 4.0], &[]);
        assert!(layout.iter().all(|note| !note.head_displaced));
    }

    fn test_note(pitch: u8, start_beat: f32, length_beats: f32) -> PianoNote {
        PianoNote {
            track_id: 1,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_beat,
            length_beats,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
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
            note_expression: Vec::new(),
        }
    }

    #[test]
    fn pitch_rows_round_trip_at_staff_positions() {
        // Non-zero origin proves the local/absolute conversion.
        let geometry = NotationGeometry::new(100.0, 50.0, 640.0, 260.0);
        // Every natural pitch in both staves (bass G2..B3, the C4/D4
        // ledger space above it, treble E4..F5) round-trips through its
        // painted row back to itself.
        for pitch in [
            43u8, 45, 47, 48, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71, 72, 74, 76, 77,
        ] {
            let local_y = geometry.y_for_pitch(pitch) - geometry.y0;
            assert_eq!(
                geometry.pitch_at_local_y(local_y),
                pitch,
                "natural pitch {pitch} must round-trip through its staff row"
            );
        }
        // The painted rows the round-trip stands on (treble_top = 50 +
        // 260*0.4 - 24 = 130): E4 bottom line, F5 top line, A3 bass top
        // line, G2 bass bottom line.
        assert_eq!(geometry.y_for_pitch(64), 130.0 + 24.0);
        assert_eq!(geometry.y_for_pitch(77), 130.0);
        assert_eq!(geometry.y_for_pitch(57), 50.0 + 260.0 * 0.9 - 24.0);
        assert_eq!(geometry.y_for_pitch(43), 50.0 + 260.0 * 0.9);
    }

    #[test]
    fn black_keys_share_the_natural_row_below() {
        let geometry = test_geometry();
        // Stored pitch is chromatic, the row is diatonic: C#4 paints on
        // C4's row (the `#` glyph is the only difference), and an empty
        // click on that row therefore adds the natural C4.
        assert_eq!(geometry.y_for_pitch(61), geometry.y_for_pitch(60));
        assert_eq!(geometry.y_for_pitch(63), geometry.y_for_pitch(62));
        assert_eq!(
            geometry.pitch_at_local_y(geometry.y_for_pitch(61) - geometry.y0),
            60
        );
        for pitch in [60u8, 72, 48] {
            assert_eq!(natural_pitch_for_steps(diatonic_steps(pitch)), pitch);
        }
    }

    #[test]
    fn beat_and_pitch_inverses_clamp_at_the_window_edges() {
        let geometry = test_geometry();
        for beat in [0.0f64, 1.5, 32.0, 63.0] {
            let local_x = geometry.x_for_beat(beat) - geometry.x0;
            assert!(
                (f64::from(geometry.beat_at_local_x(local_x)) - beat).abs() < 1.0e-9,
                "beat {beat} must round-trip"
            );
        }
        assert_eq!(geometry.pitch_at_local_y(-1000.0), 127);
        assert_eq!(geometry.pitch_at_local_y(1000.0), 0);
    }

    #[test]
    fn hit_test_finds_heads_and_bodies_but_not_neighboring_rows() {
        let geometry = test_geometry();
        let visible = vec![(7usize, test_note(64, 4.0, 1.0))];
        let head = (
            geometry.x_for_beat(4.0) - geometry.x0,
            geometry.y_for_pitch(64) - geometry.y0,
        );
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0,
                head.1,
                &[]
            ),
            Some(7)
        );
        // Just left of the head still grabs it (painted-head tolerance).
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0 - 5.0,
                head.1,
                &[]
            ),
            Some(7)
        );
        // Inside the body's span on the same row.
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0 + 5.0,
                head.1,
                &[]
            ),
            Some(7)
        );
        // The next staff step up at the same beat is empty staff space
        // (a chord tone can be added there), not this note.
        let f_row = geometry.y_for_pitch(65) - geometry.y0;
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0,
                f_row,
                &[]
            ),
            None
        );
        // Same row, well past the note and its head: empty.
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                head.0 + 100.0,
                head.1,
                &[]
            ),
            None
        );
    }

    fn pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
        CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: Some(ame_ui::event::PointerButton::Primary),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        }
    }

    /// App on the MIDI screen with one instrument track holding a single
    /// E4 (pitch 64) quarter note at beat 4, and the notation geometry
    /// stashed as a 640x260 paint at the origin would leave it.
    fn app_with_one_note() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(4.0);
        let end = core.beats_to_samples(5.0);
        core.set_midi_note(track, 64, 100, start, end - start);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 1);
        // Leak the context so the app's states outlive this helper (the
        // keyboard-shortcut tests' precedent).
        std::mem::forget(context);
        store_notation_geometry(test_geometry());
        (app, core, track)
    }

    fn head_at(geometry: &NotationGeometry, pitch: u8, beat: f64) -> (f64, f64) {
        (
            geometry.x_for_beat(beat) - geometry.x0,
            geometry.y_for_pitch(pitch) - geometry.y0,
        )
    }

    /// Like [`app_with_one_note`] but with two notes the marquee
    /// tests share: E4 at beat 4 and G4 at beat 6 (both quarters).
    fn app_with_two_notes() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(64u8, 4.0f64), (67u8, 6.0f64)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 1.0);
            core.set_midi_note(track, pitch, 100, start, end - start);
        }
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 2);
        std::mem::forget(context);
        store_notation_geometry(test_geometry());
        (app, core, track)
    }

    fn core_notes(core: &HirariCore, track: u32) -> Vec<PianoNote> {
        parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .filter(|note| note.track_id == track)
        .collect()
    }

    #[test]
    fn click_selects_note_and_delete_key_removes_it() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);

        // A secondary press never engages the notation gestures.
        let mut secondary = pointer(CanvasPointerPhase::Down, hx, hy);
        secondary.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(!app.on_canvas_pointer_event("notation", secondary));
        assert!(app.piano_edit.is_none());

        // Plain click: press selects, release keeps the selection (no
        // commit on a no-delta press) and leaves the core untouched.
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, hx, hy)));
        assert_eq!(
            app.selected_note.get(),
            app.piano_notes
                .get()
                .iter()
                .position(|note| note.pitch == 64)
        );
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, hx, hy)));
        assert!(app.piano_edit.is_none());
        let selected = app.selected_note.get();
        assert!(selected.is_some(), "click must leave the note selected");
        assert_eq!(core_notes(&core, track).len(), 1, "a click commits nothing");

        // The MIDI screen's Delete shortcut (the piano roll's keyboard
        // path, shared via the selection mirrors) removes it.
        assert!(<HirariAmeApp as ame_ui::app::App>::on_shortcut(
            &mut app,
            "Named(Delete)",
            KeyModifiers::default()
        ));
        assert!(
            core_notes(&core, track).is_empty(),
            "Delete must remove the notation-selected note from the core"
        );
        assert_eq!(app.selected_note.get(), None);
        assert!(app.status.get().contains("DELETED"));
    }

    #[test]
    fn notation_hover_highlights_notehead_under_idle_pointer() {
        let (mut app, _core, _track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        let hover = |phase: CanvasPointerPhase, x: f64, y: f64| {
            let mut event = pointer(phase, x, y);
            event.button = None;
            event
        };
        assert!(app.on_canvas_pointer_event("notation", hover(CanvasPointerPhase::Moved, hx, hy)));
        assert_eq!(app.notation_hover_note.get(), Some(0));
        assert!(app
            .on_canvas_pointer_event("notation", hover(CanvasPointerPhase::Moved, hx, hy + 60.0)));
        assert_eq!(app.notation_hover_note.get(), None);
        assert!(app.on_canvas_pointer_event("notation", hover(CanvasPointerPhase::Moved, hx, hy)));
        assert_eq!(app.notation_hover_note.get(), Some(0));
        assert!(app.on_canvas_pointer_event("notation", hover(CanvasPointerPhase::Leave, 0.0, 0.0)));
        assert_eq!(app.notation_hover_note.get(), None);
    }

    #[test]
    fn resize_hit_only_at_end_edge_on_note_row() {
        // Batch 447: the resize handle is the note's end edge on its
        // own row — head presses and other rows never resize.
        let geometry = test_geometry();
        let key = KeySignatureContract::default();
        let note = PianoNote {
            track_id: 1,
            region_id: 0,
            pitch: 64,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_beat: 4.0,
            length_beats: 1.0,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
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
            note_expression: Vec::new(),
        };
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        let end_x = geometry.x_for_beat(5.0) - geometry.x0;
        assert!(notation_resize_hit(
            &geometry,
            &[],
            key,
            &note,
            0,
            end_x,
            hy,
            8.0
        ));
        assert!(notation_resize_hit(
            &geometry,
            &[],
            key,
            &note,
            0,
            end_x + 5.0,
            hy,
            8.0
        ));
        assert!(
            !notation_resize_hit(&geometry, &[], key, &note, 0, hx, hy, 8.0),
            "head is a Move handle"
        );
        assert!(
            !notation_resize_hit(&geometry, &[], key, &note, 0, end_x + 30.0, hy, 8.0),
            "far past the end"
        );
        let other_row_y = geometry.y_for_pitch(65) - geometry.y0;
        assert!(
            !notation_resize_hit(&geometry, &[], key, &note, 0, end_x, other_row_y, 8.0),
            "wrong row"
        );
    }

    #[test]
    fn end_edge_drag_resizes_note_in_one_undo_step() {
        // Batch 447: press on the end edge + horizontal drag changes
        // length_beats only (start/pitch untouched), one undo entry.
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        let end_x = geometry.x_for_beat(5.0) - geometry.x0;
        let depth_before = core.undo_depth();
        assert!(
            app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, end_x, hy))
        );
        assert!(
            matches!(
                app.piano_edit.as_ref().map(|e| &e.kind),
                Some(PianoEditKind::Resize)
            ),
            "end-edge press must arm Resize"
        );
        // Drag right by 2 beats (snap division 16th = 0.25 beat).
        let drag_x = end_x + 2.0 * geometry.px_per_beat;
        assert!(
            app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Moved, drag_x, hy))
        );
        assert!(
            app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, drag_x, hy))
        );
        let notes = core_notes(&core, track);
        assert_eq!(notes.len(), 1);
        assert!(
            (f64::from(notes[0].start_beat) - 4.0).abs() < 1.0e-6,
            "resize must not move the start: {}",
            notes[0].start_beat
        );
        assert_eq!(notes[0].pitch, 64, "resize must not change pitch");
        assert!(
            (f64::from(notes[0].length_beats) - 3.0).abs() < 1.0e-6,
            "length must grow 1->3 beats, got {}",
            notes[0].length_beats
        );
        assert_eq!(core.undo_depth(), depth_before + 1, "exactly one undo step");
        core.undo();
        let restored = core_notes(&core, track);
        assert!(
            (f64::from(restored[0].length_beats) - 1.0).abs() < 1.0e-6,
            "undo must restore the length, got {}",
            restored[0].length_beats
        );
        let _ = hx;
    }

    #[test]
    fn end_edge_press_past_exclusive_end_wins_over_add() {
        // Batch 447: the end beat itself is outside the half-open body
        // span, so this press misses `notation_note_at` — it must
        // still arm Resize (not Add a new note at the end beat).
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (_, hy) = head_at(&geometry, 64, 4.0);
        let end_x = geometry.x_for_beat(5.0) - geometry.x0;
        assert!(
            app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, end_x, hy))
        );
        assert!(
            matches!(
                app.piano_edit.as_ref().map(|e| &e.kind),
                Some(PianoEditKind::Resize)
            ),
            "exclusive-end press must arm Resize, not Add"
        );
        // A no-delta release is a click-select: no commit, no new note.
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, end_x, hy)));
        assert!(app.piano_edit.is_none());
        assert_eq!(
            core_notes(&core, track).len(),
            1,
            "no note may be added at the end beat"
        );
    }

    #[test]
    fn marquee_hit_uses_spelled_rows_and_body_spans() {
        // Batch 448 pure-function pin: row = spelled step (key-aware),
        // x = sounding span overlap; reversed corners normalize.
        let geometry = test_geometry();
        let key = KeySignatureContract::default();
        let visible = vec![
            (3usize, test_note(64, 4.0, 1.0)),
            (5usize, test_note(67, 6.0, 1.0)),
            (9usize, test_note(60, 4.0, 1.0)),
        ];
        let (x64, y64) = head_at(&geometry, 64, 4.0);
        let (x67, y67) = head_at(&geometry, 67, 6.0);
        let (x60, y60) = head_at(&geometry, 60, 4.0);
        // Rect over E4+G4 only (rows 64..67 in pitch space, x 3..8 beats).
        let (x_lo, _) = head_at(&geometry, 64, 3.0);
        let (x_hi, _) = head_at(&geometry, 64, 8.0);
        let hits = notation_notes_in_marquee(
            &geometry,
            &[],
            key,
            &visible,
            x_lo,
            y67 - 2.0,
            x_hi,
            y64 + 2.0,
            &[],
        );
        assert_eq!(hits, vec![3, 5], "E4+G4 inside, C4 below the rect");
        // Reversed corners give the same set.
        let hits_rev =
            notation_notes_in_marquee(&geometry, &[], key, &visible, x_hi, y64, x_lo, y67, &[]);
        assert_eq!(hits_rev, vec![3, 5]);
        // A rect on C4's row only.
        let hits_c = notation_notes_in_marquee(
            &geometry,
            &[],
            key,
            &visible,
            x_lo,
            y60 - 1.0,
            x_hi,
            y60 + 1.0,
            &[],
        );
        assert_eq!(hits_c, vec![9]);
        // Non-finite corners never hit.
        assert!(notation_notes_in_marquee(
            &geometry,
            &[],
            key,
            &visible,
            f64::NAN,
            y64,
            x_hi,
            y67,
            &[]
        )
        .is_empty());
        let _ = (x64, x67, x60);
    }

    #[test]
    fn shift_marquee_selects_notes_and_preserves_existing() {
        // Batch 448 end-to-end: Shift-drag over empty staff space
        // selects both notes (adds to prior selection), a plain
        // Shift-click toggle still works, and no note is added.
        let (mut app, core, track) = app_with_two_notes();
        let geometry = test_geometry();
        let shift_pointer = |phase: CanvasPointerPhase, x: f64, y: f64| {
            let mut event = pointer(phase, x, y);
            event.modifiers.shift = true;
            event
        };
        let notes = app.piano_notes.get();
        let g64 = notes.iter().position(|n| n.pitch == 64).unwrap();
        let g67 = notes.iter().position(|n| n.pitch == 67).unwrap();
        let (x_lo, _) = head_at(&geometry, 64, 3.0);
        let (x_hi, y64) = head_at(&geometry, 64, 8.0);
        let (_, y67) = head_at(&geometry, 67, 6.0);
        // Pre-select nothing; marquee from above-right to below-left
        // (reversed corners) over both notes.
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Down, x_hi, y67 - 4.0)
        ));
        assert!(
            app.notation_marquee.is_some(),
            "marquee must be live mid-drag"
        );
        assert!(app.piano_edit.is_none(), "marquee must not arm an edit");
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Moved, x_lo, y64 + 4.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Up, x_lo, y64 + 4.0)
        ));
        assert!(app.notation_marquee.is_none());
        let selected = app.selected_notes.get();
        assert!(
            selected.contains(&g64) && selected.contains(&g67),
            "both notes selected: {selected:?}"
        );
        assert_eq!(app.selected_note.get(), Some(g64), "first hit is primary");
        assert_eq!(core_notes(&core, track).len(), 2, "marquee adds no note");
        // Shift-click on G4 toggles it back out.
        let (gx, gy) = head_at(&geometry, 67, 6.0);
        assert!(app
            .on_canvas_pointer_event("notation", shift_pointer(CanvasPointerPhase::Down, gx, gy)));
        assert!(
            app.on_canvas_pointer_event("notation", shift_pointer(CanvasPointerPhase::Up, gx, gy))
        );
        assert_eq!(app.selected_notes.get(), vec![g64]);
        // Empty marquee preserves the selection.
        let (ex, ey) = head_at(&geometry, 64, 20.0);
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Down, ex, ey - 30.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Moved, ex + 10.0, ey - 10.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "notation",
            shift_pointer(CanvasPointerPhase::Up, ex + 10.0, ey - 10.0)
        ));
        assert_eq!(
            app.selected_notes.get(),
            vec![g64],
            "empty marquee preserves selection"
        );
    }

    #[test]
    fn drag_moves_pitch_and_time_in_one_undo_step() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        let (tx, ty) = head_at(&geometry, 65, 6.0);

        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, hx, hy)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Moved, tx, ty)));
        let before = core_notes(&core, track);
        assert_eq!(before.len(), 1);
        assert_eq!(
            before[0].pitch, 64,
            "the drag previews; the core moves on release only"
        );
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, tx, ty)));

        let after = core_notes(&core, track);
        assert_eq!(after.len(), 1);
        assert_eq!(
            after[0].pitch, 65,
            "dragging E4 up one staff step lands on F4"
        );
        assert!((after[0].start_beat - 6.0).abs() < 0.001);
        assert!(
            (after[0].length_beats - 1.0).abs() < 0.001,
            "a move keeps the length"
        );

        core.undo();
        let undone = core_notes(&core, track);
        assert_eq!(undone.len(), 1);
        assert_eq!(undone[0].pitch, 64, "one undo restores the pre-drag note");
        assert!((undone[0].start_beat - 4.0).abs() < 0.001);
    }

    #[test]
    fn empty_click_adds_snapped_note_and_drag_sets_length() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();

        // Click at beat 8.1 on the G4 row: the commit snaps the start
        // to the division (16th -> 8.0) and the click's default length
        // is one snap step (0.25), the piano roll's Add default.
        let (ax, ay) = head_at(&geometry, 67, 8.1);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));
        let notes = core_notes(&core, track);
        assert_eq!(
            notes.len(),
            2,
            "the added note must reach the core: {notes:?}"
        );
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("G4 added");
        assert!(
            (added.start_beat - 8.0).abs() < 0.001,
            "start snaps to the division"
        );
        assert!(
            (added.length_beats - 0.25).abs() < 0.001,
            "click length is one snap step"
        );
        assert_eq!(added.velocity, 100);
        core.undo();
        assert_eq!(
            core_notes(&core, track).len(),
            1,
            "the add is one undo step"
        );
        // Resync the mirrored note list the undo bypassed, so the next
        // press hit-tests against the undone state.
        app.refresh_arrange_state(&core);

        // Press-and-drag right extends the added note's length.
        let (bx, by) = head_at(&geometry, 67, 8.0);
        let (cx, _cy) = head_at(&geometry, 67, 9.0);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, bx, by)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Moved, cx, by)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, cx, by)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("G4 drag-added");
        assert!((added.start_beat - 8.0).abs() < 0.001);
        assert!(
            (added.length_beats - 1.0).abs() < 0.001,
            "dragging right sets the length"
        );
    }

    #[test]
    fn notation_input_voice_stamps_added_notes() {
        let (mut app, core, track) = app_with_one_note();
        let geometry = test_geometry();

        // With the input selector on V3, a score click-add lands in
        // voice 3 (stored 2).
        app.notation_input_voice.set(2);
        let (ax, ay) = head_at(&geometry, 67, 8.1);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("G4 added");
        assert_eq!(added.voice, 2, "score adds take the input voice: {added:?}");

        // Back on V1 the next add is a plain voice-1 note.
        app.notation_input_voice.set(0);
        let (bx, by) = head_at(&geometry, 69, 9.1);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, bx, by)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, bx, by)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 69)
            .expect("A4 added");
        assert_eq!(added.voice, 0, "V1 adds stay voice 1: {added:?}");
    }

    #[test]
    fn locked_arrange_refuses_move_and_add_but_allows_selection() {
        let (mut app, core, track) = app_with_one_note();
        app.arrange_locked.set(true);
        let geometry = test_geometry();
        let (hx, hy) = head_at(&geometry, 64, 4.0);

        // Pressing the note selects it but arms no edit.
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, hx, hy)));
        assert!(
            app.selected_note.get().is_some(),
            "locked press still selects"
        );
        assert!(app.piano_edit.is_none(), "locked press arms no move");
        assert!(app.status.get().contains("LOCKED"));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, hx, hy)));

        // Pressing empty space adds nothing.
        let (ax, ay) = head_at(&geometry, 67, 8.0);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.piano_edit.is_none(), "locked empty press arms no add");
        assert!(app.status.get().contains("LOCKED"));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));

        let notes = core_notes(&core, track);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].pitch, 64);
        assert!((notes[0].start_beat - 4.0).abs() < 0.001);
    }

    fn measure_starts_at(beats: &[f64]) -> Vec<MeasureStart> {
        beats
            .iter()
            .enumerate()
            .map(|(index, beat)| MeasureStart {
                beat: *beat as f32,
                number: index as i32 + 1,
            })
            .collect()
    }

    fn four_four_starts(end: f64) -> Vec<MeasureStart> {
        let beats: Vec<f64> = (0..)
            .map(|bar| bar as f64 * 4.0)
            .take_while(|beat| *beat <= end)
            .collect();
        measure_starts_at(&beats)
    }

    #[test]
    fn notation_window_keeps_current_start_while_playhead_inside() {
        let starts = four_four_starts(128.0);
        // Inside the window: unchanged, including the left edge and a
        // non-bar-aligned start (hysteresis — no jitter/re-snap).
        assert_eq!(notation_window_start(10.0, &starts, 0.0), 0.0);
        assert_eq!(notation_window_start(63.9, &starts, 0.0), 0.0);
        assert_eq!(notation_window_start(64.0, &starts, 64.0), 64.0);
        assert_eq!(notation_window_start(127.9, &starts, 64.0), 64.0);
        assert_eq!(notation_window_start(10.0, &starts, 6.0), 6.0);
        // A non-finite playhead keeps the (sanitized) current start.
        assert_eq!(notation_window_start(f64::NAN, &starts, 64.0), 64.0);
    }

    #[test]
    fn notation_window_snaps_to_playhead_bar_when_outside() {
        let starts = four_four_starts(128.0);
        // Before the window: snap back to the bar at-or-before it.
        assert_eq!(notation_window_start(10.0, &starts, 64.0), 8.0);
        assert_eq!(notation_window_start(0.0, &starts, 64.0), 0.0);
        // Past the end (the end itself is outside): snap forward to
        // the playhead's bar.
        assert_eq!(notation_window_start(64.0, &starts, 0.0), 64.0);
        assert_eq!(notation_window_start(70.0, &starts, 0.0), 68.0);
        assert_eq!(notation_window_start(128.0, &starts, 64.0), 128.0);
    }

    #[test]
    fn notation_window_follows_meter_changes_and_falls_back() {
        // 4/4 to beat 8, then 3/4 bars (8, 11, 14, ...).
        let mut beats: Vec<f64> = vec![0.0, 4.0, 8.0];
        let mut beat = 11.0;
        while beat <= 80.0 {
            beats.push(beat);
            beat += 3.0;
        }
        let meter_starts = measure_starts_at(&beats);
        // Past the end of a beat-0 window: the 3/4 bar at-or-before 70
        // is 68, not a 4/4-aligned 68-by-coincidence — 69 also lands in
        // it, and 71 is the next bar.
        assert_eq!(notation_window_start(70.0, &meter_starts, 0.0), 68.0);
        assert_eq!(notation_window_start(69.0, &meter_starts, 0.0), 68.0);
        assert_eq!(notation_window_start(71.0, &meter_starts, 0.0), 71.0);
        // Hysteresis across the meter change: still inside [8, 72).
        assert_eq!(notation_window_start(70.0, &meter_starts, 8.0), 8.0);

        // Playhead beyond the supplied starts: the last bar length is
        // extrapolated (4/4 here: last start 16, so 70 -> 68).
        let short_starts = four_four_starts(16.0);
        assert_eq!(notation_window_start(70.0, &short_starts, 0.0), 68.0);
        // No meter map at all: the 4/4 fallback snaps the same way.
        assert_eq!(notation_window_start(70.0, &[], 0.0), 68.0);
        assert_eq!(notation_window_start(10.0, &[], 64.0), 8.0);
        // The -1 no-playhead sentinel snaps back to beat 0.
        assert_eq!(notation_window_start(-1.0, &meter_starts, 64.0), 0.0);
    }

    #[test]
    fn tempo_marks_filter_to_the_window_and_label_ramps() {
        // [beat, bpm, ramp] triples; the trailing partial chunk is
        // ignored like the tempo card's parse.
        let flat = vec![
            0.0, 120.0, 0.0, //
            4.0, 128.0, 1.0, //
            63.0, 90.0, 0.0, //
            64.0, 80.0, 0.0, //
            200.0, 60.0, 0.0, //
            32.0,
        ];
        let marks = notation_tempo_marks(&flat, 0.0);
        assert_eq!(
            marks
                .iter()
                .map(|mark| (mark.beat, mark.label.as_str(), mark.ramp))
                .collect::<Vec<_>>(),
            vec![
                (0.0, "120", false),
                (4.0, "128 RAMP", true),
                (63.0, "90", false),
            ],
            "step events are the plain BPM number, ramps add RAMP"
        );
        // In the next window the beat-0/4 events drop out and the
        // beat-64 event (the left edge) is in.
        let marks = notation_tempo_marks(&flat, 64.0);
        assert_eq!(
            marks
                .iter()
                .map(|mark| (mark.beat, mark.label.as_str()))
                .collect::<Vec<_>>(),
            vec![(64.0, "80")]
        );
        // The window end is exclusive, like notes and barlines.
        let flat = vec![127.0, 100.0, 1.0, 128.0, 110.0, 0.0];
        let marks = notation_tempo_marks(&flat, 64.0);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].label, "100 RAMP");
    }

    #[test]
    fn tempo_marks_skip_non_finite_and_non_positive_events() {
        let flat = vec![
            0.0,
            f64::NAN,
            0.0,
            4.0,
            -5.0,
            0.0,
            f64::INFINITY,
            120.0,
            0.0,
            8.0,
            120.0,
            0.0,
        ];
        let marks = notation_tempo_marks(&flat, 0.0);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].beat, 8.0);
        assert!(notation_tempo_marks(&[], 0.0).is_empty());
        assert!(notation_tempo_marks(&[0.0, 120.0], 0.0).is_empty());
    }

    #[test]
    fn window_offset_hit_test_and_beat_inverse_follow_the_window() {
        // 640px / 64 beats = 10px per beat; the window starts at 64,
        // so absolute beat 68 paints 40px from the left edge.
        let geometry = test_geometry().with_window_start(64.0);
        assert_eq!(geometry.x_for_beat(64.0), geometry.x0);
        assert_eq!(geometry.beat_at_local_x(0.0), 64.0);
        assert_eq!(geometry.beat_at_local_x(40.0), 68.0);

        let visible = vec![(7usize, test_note(64, 68.0, 1.0))];
        let (hx, hy) = head_at(&geometry, 64, 68.0);
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                hx,
                hy,
                &[]
            ),
            Some(7)
        );
        // A click at the window's left edge is beat 64, not beat 0:
        // the beat-68 note does not hit there.
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                0.0,
                hy,
                &[]
            ),
            None
        );
    }

    #[test]
    fn window_offset_empty_click_adds_at_the_windowed_beat() {
        let (mut app, core, track) = app_with_one_note();
        // The last paint followed the playhead to beat 64; the handler
        // resolves clicks through that same stashed window.
        let geometry = test_geometry().with_window_start(64.0);
        store_notation_geometry(geometry.clone());

        let (ax, ay) = head_at(&geometry, 67, 68.0);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("windowed click must add the G4");
        assert!(
            (added.start_beat - 68.0).abs() < 0.001,
            "the add lands at the windowed beat, not beat 4: {added:?}"
        );
    }

    #[test]
    fn score_pdf_writer_embeds_predictor_rgb_image_with_valid_xref() {
        use std::io::Read as _;

        // Batch 540: the writer embeds RGB rows (alpha dropped)
        // behind predictor 15, with a byte-exact xref table.
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, // red, green, blue
            0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 40, // black, white, custom
        ];
        let pdf = score_pdf_bytes(3, 2, &rgba).expect("PDF bytes");
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.windows(5).any(|window| window == b"%%EOF"));
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(
            contains(b"/MediaBox [0 0 842 595]"),
            "pinned A4 landscape page"
        );
        assert!(contains(b"/Subtype /Image"), "image XObject present");
        // Batch 543 placement: 3x2 raster fitted to the 770pt
        // content width, centered on the A4 landscape page.
        assert!(
            contains(b"770.00 0 0 513.33 36.00 40.83 cm"),
            "A4 fit placement pinned"
        );

        // Xref offsets point at each object header.
        let xref_label = pdf
            .windows(9)
            .rposition(|window| window == b"startxref")
            .expect("startxref") as usize
            + 9;
        let after_label = &pdf[xref_label..];
        let digit_start = after_label
            .iter()
            .position(|byte| byte.is_ascii_digit())
            .expect("xref offset digits");
        let number_end = after_label[digit_start..]
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .expect("xref offset end")
            + digit_start;
        let xref_pos: usize = std::str::from_utf8(&after_label[digit_start..number_end])
            .unwrap()
            .parse()
            .unwrap();
        let mut lines = pdf[xref_pos..].split(|byte| *byte == b'\n');
        assert_eq!(lines.next(), Some(b"xref".as_slice()));
        assert_eq!(lines.next(), Some(b"0 7".as_slice()));
        assert!(lines.next().expect("free entry").ends_with(b"f "));
        for object in 1..=6usize {
            let line = lines.next().expect("xref entry");
            let offset: usize = std::str::from_utf8(&line[..10])
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let header = format!("{object} 0 obj\n");
            assert!(
                pdf[offset..].starts_with(header.as_bytes()),
                "xref entry {object} must point at its object header"
            );
        }

        // The first stream is the image (object 4 precedes the
        // contents object); inflate and pin predictor rows.
        let length_pos = pdf
            .windows(8)
            .position(|window| window == b"/Length ")
            .expect("image length") as usize
            + 8;
        let length_end = pdf[length_pos..]
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .expect("image length digits");
        let stream_len: usize = std::str::from_utf8(&pdf[length_pos..length_pos + length_end])
            .unwrap()
            .parse()
            .unwrap();
        let stream_pos = pdf
            .windows(7)
            .position(|window| window == b"stream\n")
            .expect("image stream") as usize
            + 7;
        let mut decoded = Vec::new();
        flate2::read::ZlibDecoder::new(&pdf[stream_pos..stream_pos + stream_len])
            .read_to_end(&mut decoded)
            .expect("image stream inflates");
        assert_eq!(
            decoded,
            vec![
                0, 255, 0, 0, 0, 255, 0, 0, 0, 255, // filter 0 + row 0 RGB
                0, 0, 0, 0, 255, 255, 255, 10, 20, 30, // filter 0 + row 1 RGB
            ]
        );
        assert!(score_pdf_bytes(0, 1, &[]).is_err(), "zero width rejected");
        assert!(
            score_pdf_bytes(2, 1, &[0; 4]).is_err(),
            "short RGBA buffer rejected"
        );
    }

    #[test]
    fn score_png_export_renders_pinned_geometry_offscreen() {
        // Batch 429: the AmeUI #124 gap closed upstream, so the export
        // renders for real at the pinned geometry (1280x520 logical
        // at 2x = 2560x1040 px, 20px per beat over the 64-beat
        // window) — staff paper exports even for an empty score.
        // Skips only when the box has no wgpu adapter at all.
        let geometry = NotationGeometry::new(0.0, 0.0, 1280.0, 520.0).with_window_start(64.0);
        assert_eq!(NOTATION_WINDOW_BEATS, 64.0);
        assert_eq!(geometry.px_per_beat, 20.0);
        assert_eq!(geometry.x_for_beat(64.0), geometry.x0);
        assert_eq!(geometry.beat_at_local_x(1280.0), 128.0);
        assert!(geometry.treble_bottom() > geometry.treble_top);
        assert!(geometry.bass_top + 4.0 * geometry.line_w > geometry.bass_top);

        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-png-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score.png");
        match app.export_score_png(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PNG exists");
                assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
                let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
                let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
                assert_eq!(
                    (width, height),
                    (NOTATION_EXPORT_WIDTH * 2, NOTATION_EXPORT_HEIGHT * 2),
                    "exported PNG must carry the pinned 2x geometry"
                );
                assert!(
                    bytes.len() > 5_000,
                    "staff paper must compress to a real raster, got {} bytes",
                    bytes.len()
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PNG export skipped: {error}");
            }
            Err(error) => panic!("score PNG export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_export_renders_pinned_page_offscreen() {
        // Batch 540: the PDF path renders the same painter at 3x
        // (3840x1560) onto the pinned A4 landscape page. Skips only
        // when the box has no wgpu adapter at all.
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score.pdf");
        match app.export_score_pdf(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PDF exists");
                assert!(bytes.starts_with(b"%PDF-1.4\n"), "PDF signature");
                assert!(bytes.windows(5).any(|window| window == b"%%EOF"));
                let contains =
                    |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
                assert!(contains(b"/MediaBox [0 0 842 595]"), "pinned page");
                assert!(contains(b"/Width 3840"), "3x image width");
                assert!(contains(b"/Height 1560"), "3x image height");
                assert!(
                    bytes.len() > 10_000,
                    "staff paper must compress to a real raster, got {} bytes",
                    bytes.len()
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PDF export skipped: {error}");
            }
            Err(error) => panic!("score PDF export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_all_pages_slices_windows_and_counts_pages() {
        // Batch 542: page starts are span multiples strictly
        // below the end (capped), and the multi writer emits one
        // Page object per image with a matching /Count.
        assert_eq!(notation_pdf_page_starts(0.0, 64.0, &[]), vec![0.0]);
        assert_eq!(notation_pdf_page_starts(64.0, 64.0, &[]), vec![0.0]);
        assert_eq!(notation_pdf_page_starts(65.0, 64.0, &[]), vec![0.0, 64.0]);
        assert_eq!(
            notation_pdf_page_starts(130.0, 64.0, &[]),
            vec![0.0, 64.0, 128.0]
        );
        assert_eq!(
            notation_pdf_page_starts(100_000.0, 64.0, &[]).len(),
            NOTATION_PDF_MAX_PAGES
        );
        assert_eq!(
            notation_pdf_page_starts(65.0, f64::NAN, &[]),
            vec![0.0, 64.0]
        );

        // Batch 546: with a measure map each start snaps back to
        // the bar at-or-before the nominal offset (3/4 here:
        // 64 -> 63, then 127 -> 126), never starting mid-bar.
        let measures_3_4: Vec<MeasureStart> = (0..60)
            .map(|i| MeasureStart {
                beat: (i * 3) as f32,
                number: i + 1,
            })
            .collect();
        assert_eq!(
            notation_pdf_page_starts(130.0, 64.0, &measures_3_4),
            vec![0.0, 63.0, 126.0]
        );
        // 4/4-aligned nominal offsets stay put.
        let measures_4_4: Vec<MeasureStart> = (0..40)
            .map(|i| MeasureStart {
                beat: (i * 4) as f32,
                number: i + 1,
            })
            .collect();
        assert_eq!(
            notation_pdf_page_starts(130.0, 64.0, &measures_4_4),
            vec![0.0, 64.0, 128.0]
        );
        // A bar longer than the span cannot stall paging: the
        // nominal offset stands in for that step.
        let long_bar = vec![
            MeasureStart {
                beat: 0.0,
                number: 1,
            },
            MeasureStart {
                beat: 100.0,
                number: 2,
            },
        ];
        assert_eq!(
            notation_pdf_page_starts(200.0, 32.0, &long_bar)[..5],
            [0.0, 32.0, 64.0, 96.0, 100.0]
        );

        // Batch 551: engraved system windows tile whole bars
        // with no overlap or gaps. Batch 569: breaks fill the
        // paper slot at constant spacing — A4 landscape targets
        // ~78.4 beats (20 bars of 4/4 = 80), portrait ~54.7
        // (14 bars of 4/4 = 56); the final system stays short.
        // DP optimisation: squared-deviation costs pick the
        // boundary nearest the target (3/4: 78 beats, not the
        // greedy overshoot to 81) and the final system ends at
        // the first bar boundary at-or-after the end beat
        // instead of being padded out to the target.
        let a4l = notation_pdf_paper(0);
        let a4p = notation_pdf_paper(1);
        let target_l = notation_pdf_system_target_beats(a4l);
        assert!((76.0..=80.0).contains(&target_l), "A4L target {target_l}");
        let target_p = notation_pdf_system_target_beats(a4p);
        assert!((53.0..=57.0).contains(&target_p), "A4P target {target_p}");
        let windows_3_4 = notation_pdf_system_windows(100.0, &measures_3_4, 64.0, a4l, &[]);
        assert_eq!(
            windows_3_4,
            vec![(0.0, 78.0), (78.0, 24.0)],
            "3/4 DP picks the 78-beat boundary nearest target: {windows_3_4:?}"
        );
        let windows_4_4 = notation_pdf_system_windows(130.0, &measures_4_4, 64.0, a4l, &[]);
        assert_eq!(windows_4_4, vec![(0.0, 80.0), (80.0, 52.0)]);
        let windows_4_4p = notation_pdf_system_windows(130.0, &measures_4_4, 64.0, a4p, &[]);
        assert_eq!(
            windows_4_4p,
            vec![(0.0, 56.0), (56.0, 56.0), (112.0, 20.0)],
            "portrait takes fewer bars per system: {windows_4_4p:?}"
        );
        // A bar longer than the 128 clamp takes a 1-bar system.
        assert_eq!(
            notation_pdf_system_windows(200.0, &long_bar, 64.0, a4l, &[])[0],
            (0.0, 100.0)
        );

        // Batch 565: a 200-beat bar windows into 128-beat
        // continuations instead of losing its tail past the
        // clamp; chunks starting at/after the end are dropped.
        let huge_bar = vec![
            MeasureStart {
                beat: 0.0,
                number: 1,
            },
            MeasureStart {
                beat: 200.0,
                number: 2,
            },
        ];
        assert_eq!(
            notation_pdf_system_windows(250.0, &huge_bar, 64.0, a4l, &[]),
            vec![(0.0, 128.0), (128.0, 72.0), (200.0, 128.0)]
        );

        // DP vs greedy (synthetic mixed meters): bars repeat
        // 8+8+4+6 = 26 beats, so bar boundaries hit exact
        // multiples of 78 every third repeat (78 vs the ~78.36
        // A4L target). The greedy fill-to-target took the
        // first boundary at-or-after the target (86, 86, 82,
        // 84); the DP keeps every non-final system at the
        // uniform 78 beats.
        let mut mixed_starts: Vec<MeasureStart> = Vec::new();
        let mut mixed_beat = 0.0f64;
        for bar in 0usize..52 {
            mixed_starts.push(MeasureStart {
                beat: mixed_beat as f32,
                number: (bar + 1) as i32,
            });
            mixed_beat += [8.0, 8.0, 4.0, 6.0][bar % 4];
        }
        mixed_starts.push(MeasureStart {
            beat: mixed_beat as f32,
            number: 53,
        });
        let mixed = notation_pdf_system_windows(mixed_beat, &mixed_starts, 64.0, a4l, &[]);
        assert_eq!(
            mixed,
            vec![
                (0.0, 78.0),
                (78.0, 78.0),
                (156.0, 78.0),
                (234.0, 78.0),
                (312.0, 26.0)
            ],
            "DP uniform 78-beat systems: {mixed:?}"
        );
        // Invariant: continuous tiling (no overlap or gaps),
        // coverage reaching the end beat.
        assert_eq!(mixed[0].0, 0.0);
        for pair in mixed.windows(2) {
            assert_eq!(pair[1].0, pair[0].0 + pair[0].1, "systems tile: {mixed:?}");
        }
        let (mixed_last_start, mixed_last_span) = *mixed.last().unwrap();
        assert!(mixed_last_start + mixed_last_span >= mixed_beat);

        // Batch 570 phrase breaks as a DP discount: marks every
        // 32 beats still break systems at 64-beat spans on A4L
        // (the (target/2)^2 discount outweighs the deviation),
        // while without marks the same span tiles at the 80s.
        // The final system now ends at the end beat (200)
        // instead of padding to the target.
        let phrase_marks = [32.0, 64.0, 96.0, 128.0, 160.0, 192.0];
        let phrased = notation_pdf_system_windows(200.0, &measures_4_4, 64.0, a4l, &phrase_marks);
        assert_eq!(
            phrased,
            vec![(0.0, 64.0), (64.0, 64.0), (128.0, 64.0), (192.0, 8.0)],
            "phrase breaks precede each later mark: {phrased:?}"
        );
        let unphrased = notation_pdf_system_windows(200.0, &measures_4_4, 64.0, a4l, &[]);
        assert_eq!(unphrased, vec![(0.0, 80.0), (80.0, 80.0), (160.0, 40.0)]);
        // A mark inside a bar never breaks (declared v1); a
        // mark at beat 0 is the first system start anyway.
        let mid_bar = notation_pdf_system_windows(130.0, &measures_4_4, 64.0, a4l, &[0.0, 66.0]);
        assert_eq!(
            mid_bar,
            vec![(0.0, 80.0), (80.0, 52.0)],
            "mid-bar mark: {mid_bar:?}"
        );
        // Batch 579: meter/key change beats join the same break
        // set (composed through the painter's change helper):
        // the discount breaks the system at the beat-64 meter
        // change; the beat-32 key change's discount cannot
        // outweigh its deviation, so it is passed through.
        let meters = [(0.0, 4u8, 4u8), (64.0, 3, 4)];
        let key_events = [
            hirari_core_bridge::project_contracts::KeySignatureEventContract {
                beat: 32.0,
                fifths: 1,
                minor: false,
            },
        ];
        let change_beats = notation_change_barline_beats(&meters, &key_events);
        assert_eq!(change_beats, vec![32.0, 64.0]);
        let changed = notation_pdf_system_windows(200.0, &measures_4_4, 64.0, a4l, &change_beats);
        assert_eq!(
            changed,
            vec![(0.0, 64.0), (64.0, 80.0), (144.0, 56.0)],
            "meter change at 64 starts a new system: {changed:?}"
        );

        // Batch 570 justification: non-final systems render at
        // the slot-filling width, bounded to 0.8x..=1.5x of
        // natural; the final system keeps its natural width.
        assert_eq!(
            notation_pdf_system_canvas_width_justified(80.0, a4l, true),
            1600,
            "snaps to the 80px grid (natural)"
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(80.0, a4l, false),
            1600
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(64.0, a4l, true),
            1536,
            "snaps to the 64px grid near the 1567 target"
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(4.0, a4l, true),
            300,
            "short systems cap the stretch at 1.5x natural (200)"
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(128.0, a4l, true),
            2048,
            "long systems floor the compression at 0.8x natural (2560)"
        );
        assert_eq!(
            notation_pdf_system_canvas_width_justified(56.0, a4p, true),
            1120,
            "snaps to the 56px grid (natural)"
        );

        let red = vec![255u8, 0, 0, 255];
        let blue = vec![0u8, 0, 255, 255];
        let pdf = score_pdf_bytes_multi(&[(1, 1, &red), (1, 1, &blue)]).expect("2-page PDF");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/Count 2"), "two pages counted");
        assert!(
            contains(b"/Kids [3 0 R 6 0 R]"),
            "page kids pinned: {pdf:?}"
        );
        assert!(
            score_pdf_bytes_multi(&[]).is_err(),
            "empty page list rejected"
        );

        // Batch 547: paper table + portrait fit placement.
        assert_eq!(notation_pdf_paper(0), (842, 595));
        assert_eq!(notation_pdf_paper(1), (595, 842));
        assert_eq!(notation_pdf_paper(2), (792, 612));
        assert_eq!(notation_pdf_paper(99), (842, 595));
        assert_eq!(notation_pdf_paper_label(1), "A4-P");
        let rgba_3x2: Vec<u8> = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, //
            0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 255,
        ];
        let portrait = score_pdf_bytes_multi_paper(&[(3, 2, &rgba_3x2)], notation_pdf_paper(1))
            .expect("portrait PDF");
        let pcontains = |needle: &[u8]| portrait.windows(needle.len()).any(|w| w == needle);
        assert!(pcontains(b"/MediaBox [0 0 595 842]"), "A4 portrait box");
        assert!(
            pcontains(b"523.00 0 0 348.67 36.00 246.67 cm"),
            "portrait fit placement pinned"
        );
    }

    #[test]
    fn score_pdf_all_export_renders_every_window() {
        // Batch 542 + 548: a note in the third window makes the
        // multi-system all-pages export produce 2 pages
        // (2 systems per landscape page). Skips only when the
        // box has no wgpu adapter at all.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-all-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score-all.pdf");
        let Some(core) = app.core.clone() else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let track = core.add_midi_track();
        // Batch 569/DP: A4L systems span 80 beats, so a beat-330
        // note lands in the fifth system (3 pages at 2/page).
        let s = core.beats_to_samples(330.0);
        core.set_midi_note(track, 64, 90, s, core.beats_to_samples(331.0) - s);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        match app.export_score_pdf_all(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PDF exists");
                assert!(bytes.starts_with(b"%PDF-1.4\n"), "PDF signature");
                let contains =
                    |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
                assert!(contains(b"/Count 3"), "note at beat 330 needs page 3");
                assert!(
                    contains(b"/Width 4800"),
                    "3x of the 1600px justified system width snapped to the span grid (batch 570)"
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PDF all export skipped: {error}");
            }
            Err(error) => panic!("score PDF all export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_vector_decodes_paths_strokes_and_images() {
        // Batch 544: a hand-built scene (red fill rect, blue
        // stroke line, one RGBA image strip) decodes into PDF
        // operators with a valid xref.
        let mut scene = vello::Scene::new();
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(255, 0, 0, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        scene.stroke(
            &Stroke::new(2.0),
            Affine::IDENTITY,
            Color::from_rgba8(0, 0, 255, 255),
            None,
            &Line::new((0.0, 0.0), (30.0, 40.0)),
        );
        let image = vello::peniko::ImageData {
            data: vello::peniko::Blob::new(std::sync::Arc::new(
                vec![255u8, 255, 255, 255, 255, 255, 255, 128].into_boxed_slice(),
            )),
            format: vello::peniko::ImageFormat::Rgba8,
            alpha_type: vello::peniko::ImageAlphaType::Alpha,
            width: 2,
            height: 1,
        };
        scene.draw_image(
            &vello::peniko::ImageBrush::new(image),
            Affine::translate((50.0, 60.0)),
        );
        let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("vector PDF");
        assert!(pdf.starts_with(b"%PDF-1.4\n"), "PDF signature");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/MediaBox [0 0 842 595]"), "A4 landscape");
        assert!(contains(b"1.0000 0.0000 0.0000 rg"), "red fill: {pdf:?}");
        assert!(contains(b"0.0000 0.0000 1.0000 RG"), "blue stroke");
        assert!(contains(b"1.20 w"), "stroke width scaled by fit");
        // Batch 550: the strip is traced to outline paths — no
        // image XObject or SMask in the vector output.
        assert!(!contains(b"/Im1 Do"), "no raster image operator");
        assert!(!contains(b"/SMask"), "no SMask after tracing");
        assert!(contains(b"1.0000 1.0000 1.0000 rg"), "traced strip color");
        assert!(contains(b"f*"), "traced outline fills even-odd");
        assert!(contains(b"\nf\n"), "fill operator paints");
        assert!(contains(b"\nS\n"), "stroke operator paints");

        // Xref offsets point at each object header.
        let xref_label = pdf
            .windows(9)
            .rposition(|window| window == b"startxref")
            .expect("startxref") as usize
            + 9;
        let after_label = &pdf[xref_label..];
        let digit_start = after_label
            .iter()
            .position(|byte| byte.is_ascii_digit())
            .expect("xref offset digits");
        let number_end = after_label[digit_start..]
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .expect("xref offset end")
            + digit_start;
        let xref_pos: usize = std::str::from_utf8(&after_label[digit_start..number_end])
            .unwrap()
            .parse()
            .unwrap();
        let mut lines = pdf[xref_pos..].split(|byte| *byte == b'\n');
        assert_eq!(lines.next(), Some(b"xref".as_slice()));
        let count_line = lines.next().expect("xref count");
        let count: usize = std::str::from_utf8(count_line)
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(lines.next().expect("free entry").ends_with(b"f "), true);
        for object in 1..count {
            let line = lines.next().expect("xref entry");
            let offset: usize = std::str::from_utf8(&line[..10])
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let header = format!("{object} 0 obj\n");
            assert!(
                pdf[offset..].starts_with(header.as_bytes()),
                "xref entry {object} must point at its object header"
            );
        }
    }

    #[test]
    fn vector_gradient_fills_decode_to_shadings() {
        // Batch 586: linear + radial gradient brushes decode
        // to inline Type-2 Patterns; sweep gradients still fail
        // loudly (declared).
        let mut scene = vello::Scene::new();
        let linear = vello::peniko::Gradient::new_linear((0.0, 0.0), (100.0, 0.0)).with_stops([
            (0.0, Color::from_rgba8(255, 0, 0, 255)),
            (1.0, Color::from_rgba8(0, 0, 255, 255)),
        ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &linear,
            None,
            &Rect::new(0.0, 0.0, 100.0, 20.0),
        );
        let radial = vello::peniko::Gradient::new_radial((50.0, 50.0), 40.0).with_stops([
            (0.0, Color::from_rgba8(0, 255, 0, 255)),
            (1.0, Color::from_rgba8(0, 0, 0, 255)),
        ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &radial,
            None,
            &Rect::new(0.0, 30.0, 100.0, 100.0),
        );
        let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("gradient PDF");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/PatternType 2"), "pattern shading: {pdf:?}");
        assert!(contains(b"/ShadingType 2"), "linear shading");
        assert!(contains(b"/ShadingType 3"), "radial shading");
        assert!(contains(b"/GP1 scn"), "first gradient paints");
        assert!(contains(b"/GP2 scn"), "second gradient paints");
        assert!(contains(b"/C0 [1.0000 0.0000 0.0000]"), "red stop");
        assert!(contains(b"/C1 [0.0000 0.0000 1.0000]"), "blue stop");

        // Batch 591: sweep gradients decode as wedge slices
        // (solid mid-angle colors); Repeat/Reflect remainders
        // cycle/mirror the ramp (asserted below).
        let mut sweep_scene = vello::Scene::new();
        let sweep =
            vello::peniko::Gradient::new_sweep((50.0, 50.0), 0.0, 6.283_185_5).with_stops([
                (0.0, Color::from_rgba8(255, 0, 0, 255)),
                (1.0, Color::from_rgba8(0, 0, 255, 255)),
            ]);
        sweep_scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &sweep,
            None,
            &Rect::new(0.0, 0.0, 100.0, 100.0),
        );
        let sweep_pdf = score_pdf_vector_bytes(&sweep_scene, 1280.0, 520.0)
            .expect("sweep gradients decode as wedges");
        let sweep_contains = |needle: &[u8]| {
            sweep_pdf
                .windows(needle.len())
                .any(|window| window == needle)
        };
        assert!(sweep_contains(b" rg\n"), "wedge fills paint");
        let sweep_text = String::from_utf8_lossy(&sweep_pdf);
        let wedge_colors: Vec<[f64; 3]> = sweep_text
            .lines()
            .filter_map(|line| {
                let numbers = line.strip_suffix(" rg")?;
                let parts: Vec<f64> = numbers
                    .split_whitespace()
                    .filter_map(|part| part.parse().ok())
                    .collect();
                (parts.len() == 3).then_some([parts[0], parts[1], parts[2]])
            })
            .collect();
        assert!(
            wedge_colors
                .first()
                .is_some_and(|c| c[0] > 0.98 && c[2] < 0.02),
            "first wedge samples near the red stop: {wedge_colors:?}"
        );
        assert!(
            wedge_colors
                .last()
                .is_some_and(|c| c[2] > 0.98 && c[0] < 0.02),
            "last wedge samples near the blue stop: {wedge_colors:?}"
        );
        assert!(
            sweep_pdf.windows(3).filter(|w| *w == b"rg\n").count() >= 8,
            "many wedges: {}",
            sweep_pdf.windows(3).filter(|w| *w == b"rg\n").count()
        );

        // Repeat/Reflect sweeps decode too: with a half-turn
        // span (π radians) the remainder is the other half of
        // the turn, painted at the main wedges' angular step
        // (36 main + 36 remainder wedges). Repeat restarts the
        // ramp past the sweep end; Reflect mirrors it back.
        let parse_wedge_colors = |pdf: &[u8]| -> Vec<[f64; 3]> {
            let text = String::from_utf8_lossy(pdf);
            text.lines()
                .filter_map(|line| {
                    let numbers = line.strip_suffix(" rg")?;
                    let parts: Vec<f64> = numbers
                        .split_whitespace()
                        .filter_map(|part| part.parse().ok())
                        .collect();
                    (parts.len() == 3).then_some([parts[0], parts[1], parts[2]])
                })
                .collect()
        };
        for extend in [
            vello::peniko::Extend::Repeat,
            vello::peniko::Extend::Reflect,
        ] {
            let mut grad = vello::peniko::Gradient::new_sweep((50.0, 50.0), 0.0, 3.1415927)
                .with_stops([
                    (0.0, Color::from_rgba8(255, 0, 0, 255)),
                    (1.0, Color::from_rgba8(0, 0, 255, 255)),
                ]);
            grad.extend = extend;
            let mut scene = vello::Scene::new();
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                &grad,
                None,
                &Rect::new(0.0, 0.0, 100.0, 100.0),
            );
            let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0)
                .expect("repeat/reflect sweeps decode as wedges");
            let colors = parse_wedge_colors(&pdf);
            assert_eq!(
                colors.len(),
                72,
                "{extend:?} sweep paints 36 main + 36 remainder wedges: {}",
                colors.len()
            );
            // Last main wedge samples near the blue stop.
            assert!(
                colors[35][2] > 0.98 && colors[35][0] < 0.02,
                "{extend:?} last main wedge near blue: {:?}",
                colors[35]
            );
            // Mid-remainder wedge samples mid-ramp in both modes.
            assert!(
                colors[53][0] > 0.44
                    && colors[53][0] < 0.56
                    && colors[53][2] > 0.44
                    && colors[53][2] < 0.56,
                "{extend:?} remainder mid samples mid-ramp: {:?}",
                colors[53]
            );
            if extend == vello::peniko::Extend::Repeat {
                // Remainder restarts near red and runs to blue.
                assert!(
                    colors[36][0] > 0.98 && colors[36][2] < 0.02,
                    "repeat remainder restarts near red: {:?}",
                    colors[36]
                );
                assert!(
                    colors[53][0] > colors[53][2],
                    "repeat remainder mid runs red->blue: {:?}",
                    colors[53]
                );
                assert!(
                    colors[71][2] > 0.98 && colors[71][0] < 0.02,
                    "repeat remainder ends near blue: {:?}",
                    colors[71]
                );
            } else {
                // Remainder continues from blue and mirrors
                // back to red.
                assert!(
                    colors[36][2] > 0.98 && colors[36][0] < 0.02,
                    "reflect remainder continues from blue: {:?}",
                    colors[36]
                );
                assert!(
                    colors[53][2] > colors[53][0],
                    "reflect remainder mid runs blue->red: {:?}",
                    colors[53]
                );
                assert!(
                    colors[71][0] > 0.98 && colors[71][2] < 0.02,
                    "reflect remainder ends near red: {:?}",
                    colors[71]
                );
            }
        }
    }

    #[test]
    fn vector_gradient_repeat_reflect_extend_decodes() {
        // Repeat/Reflect linear/radial gradients decode to
        // single shadings whose axis/circles are
        // extrapolated over the page rect and whose
        // stitching function repeats/mirrors the ramp per
        // period (paint emission itself is unchanged).
        fn subfunction_colors(pdf: &[u8]) -> Vec<([f64; 3], [f64; 3])> {
            let text = String::from_utf8_lossy(pdf);
            let mut out: Vec<([f64; 3], [f64; 3])> = Vec::new();
            let mut rest: &str = &text;
            while let Some(i) = rest.find("/C0 [") {
                let after = &rest[i + "/C0 [".len()..];
                let Some(end) = after.find(']') else { break };
                let c0: Vec<f64> = after[..end]
                    .split_whitespace()
                    .filter_map(|part| part.parse().ok())
                    .collect();
                let after2 = &after[end..];
                let Some(j) = after2.find("/C1 [") else { break };
                let after3 = &after2[j + "/C1 [".len()..];
                rest = after3;
                let Some(end3) = after3.find(']') else { break };
                let c1: Vec<f64> = after3[..end3]
                    .split_whitespace()
                    .filter_map(|part| part.parse().ok())
                    .collect();
                if c0.len() == 3 && c1.len() == 3 {
                    out.push(([c0[0], c0[1], c0[2]], [c1[0], c1[1], c1[2]]));
                }
            }
            out
        }
        fn shading_coords(pdf: &[u8], shading_type: &str) -> Vec<Vec<f64>> {
            let text = String::from_utf8_lossy(pdf);
            let needle = format!("/ShadingType {shading_type}");
            let mut out: Vec<Vec<f64>> = Vec::new();
            let mut rest: &str = &text;
            while let Some(i) = rest.find(&needle) {
                let after = &rest[i + needle.len()..];
                let Some(j) = after.find("/Coords [") else {
                    break;
                };
                let after2 = &after[j + "/Coords [".len()..];
                let Some(end) = after2.find(']') else { break };
                out.push(
                    after2[..end]
                        .split_whitespace()
                        .filter_map(|part| part.parse().ok())
                        .collect(),
                );
                rest = &after2[end..];
            }
            out
        }
        fn bounds_widths(pdf: &[u8]) -> Vec<f64> {
            let text = String::from_utf8_lossy(pdf);
            let Some(i) = text.find("/Bounds [") else {
                return Vec::new();
            };
            let after = &text[i + "/Bounds [".len()..];
            let Some(end) = after.find(']') else {
                return Vec::new();
            };
            let bounds: Vec<f64> = after[..end]
                .split_whitespace()
                .filter_map(|part| part.parse().ok())
                .collect();
            let mut widths = Vec::new();
            let mut prev = 0.0;
            for bound in bounds {
                widths.push(bound - prev);
                prev = bound;
            }
            widths.push(1.0 - prev);
            widths
        }
        let near = |c: [f64; 3], want: [f64; 3]| {
            (c[0] - want[0]).abs() < 0.02
                && (c[1] - want[1]).abs() < 0.02
                && (c[2] - want[2]).abs() < 0.02
        };
        let (red, blue, green) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
        let fwd = |pair: &([f64; 3], [f64; 3])| near(pair.0, red) && near(pair.1, blue);
        let rev = |pair: &([f64; 3], [f64; 3])| near(pair.0, blue) && near(pair.1, red);

        for extend in [
            vello::peniko::Extend::Repeat,
            vello::peniko::Extend::Reflect,
        ] {
            let mut gradient = vello::peniko::Gradient::new_linear((0.0, 0.0), (100.0, 0.0))
                .with_stops([
                    (0.0, Color::from_rgba8(255, 0, 0, 255)),
                    (1.0, Color::from_rgba8(0, 0, 255, 255)),
                ]);
            gradient.extend = extend;
            let mut scene = vello::Scene::new();
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                &gradient,
                None,
                &Rect::new(0.0, 0.0, 200.0, 20.0),
            );
            let pdf =
                score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("repeat/reflect linear PDF");
            let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
            assert!(contains(b"/ShadingType 2"), "{extend:?} linear shading");
            assert!(contains(b"/GP1 scn"), "{extend:?} paint emission unchanged");
            let pairs = subfunction_colors(&pdf);
            assert!(
                pairs.len() >= 6,
                "{extend:?} many period segments: {}",
                pairs.len()
            );
            let coords = shading_coords(&pdf, "2");
            assert_eq!(coords.len(), 1, "{extend:?} one linear shading");
            assert_eq!(coords[0].len(), 4, "{extend:?} axial coords");
            let axis_len = ((coords[0][2] - coords[0][0]).powi(2)
                + (coords[0][3] - coords[0][1]).powi(2))
            .sqrt();
            assert!(
                axis_len > 240.0,
                "{extend:?} axis extrapolated over the page: {axis_len}"
            );
            let widths = bounds_widths(&pdf);
            let min_width = widths.iter().copied().fold(f64::INFINITY, f64::min);
            if extend == vello::peniko::Extend::Repeat {
                // Integer-aligned periods: red->blue, a narrow
                // blue->red jump segment, red->blue again.
                assert!(
                    fwd(&pairs[0]),
                    "repeat first period red->blue: {:?}",
                    pairs[0]
                );
                assert!(
                    rev(&pairs[1]),
                    "repeat jump segment blue->red: {:?}",
                    pairs[1]
                );
                assert!(fwd(&pairs[2]), "repeat restarts red->blue: {:?}", pairs[2]);
                assert!(
                    min_width < 0.01,
                    "repeat jump segments are narrow: {min_width}"
                );
            } else {
                // Mirrored periods alternate direction (the
                // first direction depends on the extrapolated
                // range's parity) with no jump segments.
                assert!(
                    fwd(&pairs[0]) || rev(&pairs[0]),
                    "reflect first segment runs the ramp: {:?}",
                    pairs[0]
                );
                assert!(
                    fwd(&pairs[1]) != fwd(&pairs[0]),
                    "reflect mirrors the next period: {:?} then {:?}",
                    pairs[0],
                    pairs[1]
                );
                assert_eq!(
                    fwd(&pairs[2]),
                    fwd(&pairs[0]),
                    "reflect mirrors back: {:?}",
                    pairs[2]
                );
                assert!(
                    min_width > 0.01,
                    "reflect has no jump segments: {min_width}"
                );
            }
        }

        // Multi-stop Repeat: each period runs red->green->
        // blue, and the restart jump segment follows.
        let mut gradient = vello::peniko::Gradient::new_linear((0.0, 0.0), (100.0, 0.0))
            .with_stops([
                (0.0, Color::from_rgba8(255, 0, 0, 255)),
                (0.5, Color::from_rgba8(0, 255, 0, 255)),
                (1.0, Color::from_rgba8(0, 0, 255, 255)),
            ]);
        gradient.extend = vello::peniko::Extend::Repeat;
        let mut scene = vello::Scene::new();
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &gradient,
            None,
            &Rect::new(0.0, 0.0, 200.0, 20.0),
        );
        let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("multi-stop repeat PDF");
        let pairs = subfunction_colors(&pdf);
        assert!(pairs.len() >= 9, "multi-stop periods: {}", pairs.len());
        assert!(
            near(pairs[0].0, red) && near(pairs[0].1, green),
            "period runs red->green: {:?}",
            pairs[0]
        );
        assert!(
            near(pairs[1].0, green) && near(pairs[1].1, blue),
            "period runs green->blue: {:?}",
            pairs[1]
        );
        assert!(rev(&pairs[2]), "restart jump blue->red: {:?}", pairs[2]);
        assert!(
            near(pairs[3].0, red) && near(pairs[3].1, green),
            "next period restarts red->green: {:?}",
            pairs[3]
        );

        // Radial Repeat/Reflect: extrapolated end circle and
        // a stitching function with both ramp directions.
        for extend in [
            vello::peniko::Extend::Repeat,
            vello::peniko::Extend::Reflect,
        ] {
            let mut gradient =
                vello::peniko::Gradient::new_radial((50.0, 50.0), 40.0).with_stops([
                    (0.0, Color::from_rgba8(255, 0, 0, 255)),
                    (1.0, Color::from_rgba8(0, 0, 255, 255)),
                ]);
            gradient.extend = extend;
            let mut scene = vello::Scene::new();
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                &gradient,
                None,
                &Rect::new(0.0, 0.0, 100.0, 100.0),
            );
            let pdf =
                score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("repeat/reflect radial PDF");
            let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
            assert!(contains(b"/ShadingType 3"), "{extend:?} radial shading");
            assert!(contains(b"/GP1 scn"), "{extend:?} paint emission unchanged");
            let pairs = subfunction_colors(&pdf);
            assert!(
                pairs.iter().any(|pair| fwd(pair)) && pairs.iter().any(|pair| rev(pair)),
                "{extend:?} radial stitching runs both directions: {} segments",
                pairs.len()
            );
            let coords = shading_coords(&pdf, "3");
            assert_eq!(coords.len(), 1, "{extend:?} one radial shading");
            assert_eq!(coords[0].len(), 6, "{extend:?} radial coords");
            assert!(
                coords[0][5] > 120.0 && coords[0][5] > coords[0][2],
                "{extend:?} end circle extrapolated: {:?}",
                coords[0]
            );
            let widths = bounds_widths(&pdf);
            let min_width = widths.iter().copied().fold(f64::INFINITY, f64::min);
            if extend == vello::peniko::Extend::Repeat {
                assert!(
                    min_width < 0.01,
                    "repeat jump segments are narrow: {min_width}"
                );
            } else {
                assert!(
                    min_width > 0.01,
                    "reflect has no jump segments: {min_width}"
                );
            }
        }

        // Stroke paints share the same registration.
        let mut gradient = vello::peniko::Gradient::new_linear((0.0, 0.0), (100.0, 0.0))
            .with_stops([
                (0.0, Color::from_rgba8(255, 0, 0, 255)),
                (1.0, Color::from_rgba8(0, 0, 255, 255)),
            ]);
        gradient.extend = vello::peniko::Extend::Repeat;
        let mut scene = vello::Scene::new();
        scene.stroke(
            &Stroke::new(2.0),
            Affine::IDENTITY,
            &gradient,
            None,
            &Rect::new(0.0, 0.0, 100.0, 20.0),
        );
        let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("repeat stroke PDF");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/ShadingType 2"), "stroke linear shading");
        assert!(contains(b"/GP1 SCN"), "stroke paints with the pattern");
        assert!(
            subfunction_colors(&pdf).len() >= 6,
            "stroke stitching repeats the ramp"
        );
    }

    #[test]
    fn vector_blur_rect_decodes_to_layered_rounded_rects() {
        // Batch 592: a blurred rounded rect decodes to a
        // q...Q block of concentric rounded-rect layers with
        // fading alpha (the Gaussian falloff approximation).
        let mut scene = vello::Scene::new();
        scene.draw_blurred_rounded_rect(
            Affine::IDENTITY,
            Rect::new(10.0, 10.0, 110.0, 60.0),
            Color::from_rgba8(255, 0, 0, 255),
            8.0,
            6.0,
        );
        let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("blur PDF");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"1.0000 0.0000 0.0000 rg"), "blur color: {pdf:?}");
        let fills = pdf.windows(2).filter(|w| *w == b"f\n").count();
        assert!(fills >= 6, "layered falloff fills: {fills}");
        assert!(contains(b"/GS1 gs"), "outer layers carry reduced alpha");
        assert!(contains(b"q\n"), "blur block saved state");
    }

    #[test]
    fn vector_glyph_runs_decode_to_outlines() {
        // Batch 593: a solid-brush glyph run decodes to real
        // outline paths (skrifa) instead of failing the export.
        // Uses a system font when one is present (skipped
        // silently on font-less hosts).
        let font_bytes = [
            "/usr/share/fonts/aajohan-comfortaa-fonts/Comfortaa-Regular.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ]
        .iter()
        .find_map(|path| std::fs::read(path).ok());
        let Some(font_bytes) = font_bytes else {
            return;
        };
        use skrifa::MetadataProvider as _;
        let font = skrifa::FontRef::from_index(&font_bytes, 0).expect("test font parses");
        let glyph_a = font.charmap().map('A').expect("'A' must map");
        let glyph_v = font.charmap().map('V').expect("'V' must map");
        let font_data = vello::peniko::FontData::new(
            vello::peniko::Blob::new(std::sync::Arc::new(font_bytes.clone())),
            0,
        );
        let mut scene = vello::Scene::new();
        scene
            .draw_glyphs(&font_data)
            .transform(Affine::translate((10.0, 60.0)))
            .font_size(48.0)
            .brush(Color::from_rgba8(200, 0, 0, 255))
            .draw(
                vello::peniko::Fill::NonZero,
                [
                    vello::low_level::vello_encoding::Glyph {
                        id: glyph_a.to_u32(),
                        x: 0.0,
                        y: 0.0,
                    },
                    vello::low_level::vello_encoding::Glyph {
                        id: glyph_v.to_u32(),
                        x: 40.0,
                        y: 0.0,
                    },
                ]
                .into_iter(),
            );
        let pdf = score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("glyph PDF decodes");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(
            contains(b"0.7843 0.0000 0.0000 rg"),
            "glyph brush color: {pdf:?}"
        );
        assert!(contains(b"\nf\n"), "glyph outlines fill");
        let fills = pdf.windows(2).filter(|w| *w == b"f\n").count();
        assert!(fills >= 2, "both glyphs painted: {fills}");

        // Batch 594: a gradient brush paints glyph outlines via
        // the same inline Pattern registration as path fills.
        let font_data = vello::peniko::FontData::new(
            vello::peniko::Blob::new(std::sync::Arc::new(font_bytes.clone())),
            0,
        );
        let gradient = vello::peniko::Gradient::new_linear((0.0, 0.0), (100.0, 0.0)).with_stops([
            (0.0, Color::from_rgba8(255, 0, 0, 255)),
            (1.0, Color::from_rgba8(0, 0, 255, 255)),
        ]);
        let mut gradient_scene = vello::Scene::new();
        gradient_scene
            .draw_glyphs(&font_data)
            .transform(Affine::translate((10.0, 60.0)))
            .font_size(48.0)
            .brush(&gradient)
            .draw(
                vello::peniko::Fill::NonZero,
                [vello::low_level::vello_encoding::Glyph {
                    id: glyph_a.to_u32(),
                    x: 0.0,
                    y: 0.0,
                }]
                .into_iter(),
            );
        let gradient_pdf =
            score_pdf_vector_bytes(&gradient_scene, 1280.0, 520.0).expect("gradient glyph PDF");
        let gcontains = |needle: &[u8]| {
            gradient_pdf
                .windows(needle.len())
                .any(|window| window == needle)
        };
        assert!(
            gcontains(b"/PatternType 2"),
            "glyph gradient pattern: {gradient_pdf:?}"
        );
        assert!(
            gcontains(b"/GP1 scn"),
            "glyph outlines paint with the pattern"
        );
        assert!(gcontains(b"\nf\n"), "glyph outline fills");

        // Batch 595: an image brush paints glyph outlines via
        // clip + image XObject (fill style only).
        let font_data = vello::peniko::FontData::new(
            vello::peniko::Blob::new(std::sync::Arc::new(font_bytes)),
            0,
        );
        let quadrant_image = vello::peniko::ImageData {
            data: vello::peniko::Blob::new(std::sync::Arc::new(vec![
                255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 128, 255, 255, 0, 255,
            ])),
            format: vello::peniko::ImageFormat::Rgba8,
            alpha_type: vello::peniko::ImageAlphaType::Alpha,
            width: 2,
            height: 2,
        };
        let mut image_scene = vello::Scene::new();
        image_scene
            .draw_glyphs(&font_data)
            .transform(Affine::translate((10.0, 60.0)))
            .font_size(48.0)
            .brush(&vello::peniko::ImageBrush::new(quadrant_image))
            .draw(
                vello::peniko::Fill::NonZero,
                [vello::low_level::vello_encoding::Glyph {
                    id: glyph_a.to_u32(),
                    x: 0.0,
                    y: 0.0,
                }]
                .into_iter(),
            );
        let image_pdf =
            score_pdf_vector_bytes(&image_scene, 1280.0, 520.0).expect("image glyph PDF");
        let icontains = |needle: &[u8]| {
            image_pdf
                .windows(needle.len())
                .any(|window| window == needle)
        };
        assert!(
            icontains(b"/Im1 Do"),
            "glyphs paint through the image: {image_pdf:?}"
        );
        assert!(icontains(b"W n"), "glyph outline clips the image");
        assert!(icontains(b" cm\n"), "image matrix emitted");
    }

    #[test]
    fn vector_glyph_gradient_repeat_reflect_extend_decodes() {
        // A glyph run brushed with a Repeat/Reflect linear
        // gradient decodes to glyph outlines painted through
        // a single extrapolated-axis shading whose stitching
        // function repeats/mirrors the ramp per period, the
        // same registration path fills use. Uses a system
        // font when one is present (skipped silently on
        // font-less hosts, like the glyph-run tests above).
        fn subfunction_colors(pdf: &[u8]) -> Vec<([f64; 3], [f64; 3])> {
            let text = String::from_utf8_lossy(pdf);
            let mut out: Vec<([f64; 3], [f64; 3])> = Vec::new();
            let mut rest: &str = &text;
            while let Some(i) = rest.find("/C0 [") {
                let after = &rest[i + "/C0 [".len()..];
                let Some(end) = after.find(']') else { break };
                let c0: Vec<f64> = after[..end]
                    .split_whitespace()
                    .filter_map(|part| part.parse().ok())
                    .collect();
                let after2 = &after[end..];
                let Some(j) = after2.find("/C1 [") else { break };
                let after3 = &after2[j + "/C1 [".len()..];
                rest = after3;
                let Some(end3) = after3.find(']') else { break };
                let c1: Vec<f64> = after3[..end3]
                    .split_whitespace()
                    .filter_map(|part| part.parse().ok())
                    .collect();
                if c0.len() == 3 && c1.len() == 3 {
                    out.push(([c0[0], c0[1], c0[2]], [c1[0], c1[1], c1[2]]));
                }
            }
            out
        }
        fn shading_coords(pdf: &[u8], shading_type: &str) -> Vec<Vec<f64>> {
            let text = String::from_utf8_lossy(pdf);
            let needle = format!("/ShadingType {shading_type}");
            let mut out: Vec<Vec<f64>> = Vec::new();
            let mut rest: &str = &text;
            while let Some(i) = rest.find(&needle) {
                let after = &rest[i + needle.len()..];
                let Some(j) = after.find("/Coords [") else {
                    break;
                };
                let after2 = &after[j + "/Coords [".len()..];
                let Some(end) = after2.find(']') else { break };
                out.push(
                    after2[..end]
                        .split_whitespace()
                        .filter_map(|part| part.parse().ok())
                        .collect(),
                );
                rest = &after2[end..];
            }
            out
        }
        fn bounds_widths(pdf: &[u8]) -> Vec<f64> {
            let text = String::from_utf8_lossy(pdf);
            let Some(i) = text.find("/Bounds [") else {
                return Vec::new();
            };
            let after = &text[i + "/Bounds [".len()..];
            let Some(end) = after.find(']') else {
                return Vec::new();
            };
            let bounds: Vec<f64> = after[..end]
                .split_whitespace()
                .filter_map(|part| part.parse().ok())
                .collect();
            let mut widths = Vec::new();
            let mut prev = 0.0;
            for bound in bounds {
                widths.push(bound - prev);
                prev = bound;
            }
            widths.push(1.0 - prev);
            widths
        }
        let near = |c: [f64; 3], want: [f64; 3]| {
            (c[0] - want[0]).abs() < 0.02
                && (c[1] - want[1]).abs() < 0.02
                && (c[2] - want[2]).abs() < 0.02
        };
        let (red, blue) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let fwd = |pair: &([f64; 3], [f64; 3])| near(pair.0, red) && near(pair.1, blue);
        let rev = |pair: &([f64; 3], [f64; 3])| near(pair.0, blue) && near(pair.1, red);

        let font_bytes = [
            "/usr/share/fonts/aajohan-comfortaa-fonts/Comfortaa-Regular.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ]
        .iter()
        .find_map(|path| std::fs::read(path).ok());
        let Some(font_bytes) = font_bytes else {
            return;
        };
        use skrifa::MetadataProvider as _;
        let font = skrifa::FontRef::from_index(&font_bytes, 0).expect("test font parses");
        let glyph_a = font.charmap().map('A').expect("'A' must map");

        for extend in [
            vello::peniko::Extend::Repeat,
            vello::peniko::Extend::Reflect,
        ] {
            let font_data = vello::peniko::FontData::new(
                vello::peniko::Blob::new(std::sync::Arc::new(font_bytes.clone())),
                0,
            );
            let mut gradient = vello::peniko::Gradient::new_linear((0.0, 0.0), (100.0, 0.0))
                .with_stops([
                    (0.0, Color::from_rgba8(255, 0, 0, 255)),
                    (1.0, Color::from_rgba8(0, 0, 255, 255)),
                ]);
            gradient.extend = extend;
            let mut scene = vello::Scene::new();
            scene
                .draw_glyphs(&font_data)
                .transform(Affine::translate((10.0, 60.0)))
                .font_size(48.0)
                .brush(&gradient)
                .draw(
                    vello::peniko::Fill::NonZero,
                    [vello::low_level::vello_encoding::Glyph {
                        id: glyph_a.to_u32(),
                        x: 0.0,
                        y: 0.0,
                    }]
                    .into_iter(),
                );
            let pdf =
                score_pdf_vector_bytes(&scene, 1280.0, 520.0).expect("glyph gradient PDF decodes");
            let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
            assert!(
                contains(b"/PatternType 2"),
                "{extend:?} glyph gradient pattern: {pdf:?}"
            );
            assert!(
                contains(b"/ShadingType 2"),
                "{extend:?} glyph linear shading"
            );
            assert!(
                contains(b"/GP1 scn"),
                "{extend:?} glyph outlines paint with the pattern"
            );
            assert!(contains(b"\nf\n"), "{extend:?} glyph outline fills");
            let pairs = subfunction_colors(&pdf);
            assert!(
                pairs.len() >= 6,
                "{extend:?} many period segments: {}",
                pairs.len()
            );
            let coords = shading_coords(&pdf, "2");
            assert_eq!(coords.len(), 1, "{extend:?} one linear shading");
            assert_eq!(coords[0].len(), 4, "{extend:?} axial coords");
            let axis_len = ((coords[0][2] - coords[0][0]).powi(2)
                + (coords[0][3] - coords[0][1]).powi(2))
            .sqrt();
            assert!(
                axis_len > 240.0,
                "{extend:?} axis extrapolated over the page: {axis_len}"
            );
            let widths = bounds_widths(&pdf);
            let min_width = widths.iter().copied().fold(f64::INFINITY, f64::min);
            if extend == vello::peniko::Extend::Repeat {
                // Integer-aligned periods: red->blue, a narrow
                // blue->red jump segment, red->blue again.
                assert!(
                    fwd(&pairs[0]),
                    "repeat first period red->blue: {:?}",
                    pairs[0]
                );
                assert!(
                    rev(&pairs[1]),
                    "repeat jump segment blue->red: {:?}",
                    pairs[1]
                );
                assert!(fwd(&pairs[2]), "repeat restarts red->blue: {:?}", pairs[2]);
                assert!(
                    min_width < 0.01,
                    "repeat jump segments are narrow: {min_width}"
                );
            } else {
                // Mirrored periods alternate direction (the
                // first direction depends on the extrapolated
                // range's parity) with no jump segments.
                assert!(
                    fwd(&pairs[0]) || rev(&pairs[0]),
                    "reflect first segment runs the ramp: {:?}",
                    pairs[0]
                );
                assert!(
                    fwd(&pairs[1]) != fwd(&pairs[0]),
                    "reflect mirrors the next period: {:?} then {:?}",
                    pairs[0],
                    pairs[1]
                );
                assert_eq!(
                    fwd(&pairs[2]),
                    fwd(&pairs[0]),
                    "reflect mirrors back: {:?}",
                    pairs[2]
                );
                assert!(
                    min_width > 0.01,
                    "reflect has no jump segments: {min_width}"
                );
            }
        }
    }

    #[test]
    fn score_pdf_vector_export_renders_offscreen() {
        // The capture path renders for real (skips only
        // without a wgpu adapter): staff geometry is vector
        // operators and plain text labels are glyph runs.
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-vec-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score-vector.pdf");
        match app.export_score_pdf_vector(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PDF exists");
                assert!(bytes.starts_with(b"%PDF-1.4\n"), "PDF signature");
                let contains =
                    |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
                assert!(contains(b"/MediaBox [0 0 842 595]"), "A4 landscape");
                assert!(contains(b" rg\n"), "vector fills present");
                assert!(
                    !contains(b"/Subtype /Image"),
                    "text traced to outlines, no image XObjects"
                );
                assert!(
                    !contains(b"/Width 3840"),
                    "no full-page raster in vector export"
                );
                assert!(
                    bytes.len() > 2_000,
                    "real geometry + text strips, got {} bytes",
                    bytes.len()
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PDF vector export skipped: {error}");
            }
            Err(error) => panic!("score PDF vector export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_vector_multi_pages_count_and_kids() {
        // Batch 545: two decoded scenes assemble into a 2-page
        // PDF whose Kids/page objects and xref stay consistent.
        let mut first = vello::Scene::new();
        first.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(255, 0, 0, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        let mut second = vello::Scene::new();
        second.stroke(
            &Stroke::new(2.0),
            Affine::IDENTITY,
            Color::from_rgba8(0, 0, 255, 255),
            None,
            &Line::new((0.0, 0.0), (30.0, 40.0)),
        );
        let pdf = score_pdf_vector_bytes_multi(&[first, second], 1280.0, 520.0)
            .expect("2-page vector PDF");
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/Count 2"), "two vector pages");
        // Page 1: page(3) content(4); page 2 starts at 5.
        assert!(contains(b"/Kids [3 0 R 5 0 R]"), "kids pinned");
        assert!(contains(b"1.0000 0.0000 0.0000 rg"), "page 1 fill");
        assert!(contains(b"0.0000 0.0000 1.0000 RG"), "page 2 stroke");
        assert!(
            score_pdf_vector_bytes_multi(&[], 1280.0, 520.0).is_err(),
            "empty scene list rejected"
        );
    }

    #[test]
    fn score_pdf_vector_all_export_renders_every_window() {
        // Batch 545: a note past the first window makes the
        // vector all-pages export produce a 2-page PDF.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-vecall-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score-vector-all.pdf");
        let Some(core) = app.core.clone() else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let track = core.add_midi_track();
        // Batch 569/DP: beat 330 lands in the fifth system
        // (four 80-beat systems, then the short final).
        let s = core.beats_to_samples(330.0);
        core.set_midi_note(track, 64, 90, s, core.beats_to_samples(331.0) - s);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        match app.export_score_pdf_vector_all(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PDF exists");
                let contains =
                    |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
                assert!(contains(b"/Count 3"), "note at beat 330 needs page 3");
                assert!(contains(b" rg\n"), "vector fills present");
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PDF vector all export skipped: {error}");
            }
            Err(error) => panic!("score PDF vector all export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_paper_selection_reaches_both_writers() {
        // Batch 547: the selected paper reaches the raster and
        // vector writers (Letter landscape / A4 portrait boxes).
        let rgba = vec![255u8, 0, 0, 255];
        let raster = score_pdf_bytes_multi_paper(&[(1, 1, &rgba)], notation_pdf_paper(2))
            .expect("letter raster PDF");
        assert!(
            raster.windows(23).any(|w| w == b"/MediaBox [0 0 792 612]"),
            "letter landscape box"
        );
        let mut scene = vello::Scene::new();
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(255, 0, 0, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        let vector = score_pdf_vector_bytes_paper(&scene, 1280.0, 520.0, notation_pdf_paper(1))
            .expect("portrait vector PDF");
        assert!(
            vector.windows(23).any(|w| w == b"/MediaBox [0 0 595 842]"),
            "vector portrait box"
        );
    }

    #[test]
    fn score_pdf_export_honours_selected_paper() {
        // Batch 547: with A4 portrait selected in the view
        // state, the raster export lands on the portrait box.
        // Skips only without a wgpu adapter; restores the view.
        let saved = notation_view_snapshot();
        NOTATION_VIEW.with(|cell| cell.borrow_mut().pdf_paper = 1);
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-paper-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("score-portrait.pdf");
        match app.export_score_pdf(&path) {
            Ok(()) => {
                let bytes = std::fs::read(&path).expect("exported PDF exists");
                assert!(
                    bytes.windows(23).any(|w| w == b"/MediaBox [0 0 595 842]"),
                    "portrait MediaBox"
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("score PDF paper export skipped: {error}");
            }
            Err(error) => panic!("score PDF paper export failed: {error}"),
        }
        NOTATION_VIEW.with(|cell| *cell.borrow_mut() = saved);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn score_pdf_vector_systems_stack_on_one_page() {
        // Batch 548: two decoded systems assemble onto ONE page
        // (Count 1) with both colors present; slot geometry
        // splits the landscape content box in two.
        let aspect = 1280.0 / 520.0;
        let (x0, y0, w0, h0) = notation_pdf_system_slot((842, 595), aspect, 0);
        let (x1, y1, w1, h1) = notation_pdf_system_slot((842, 595), aspect, 1);
        assert!((h0 - 255.5).abs() < 1.0e-9 && (w0 - 255.5 * aspect).abs() < 1.0e-9);
        assert!((x0 - x1).abs() < 1.0e-9 && (w0 - w1).abs() < 1.0e-9);
        // Batch 552: slots left-align at the 36pt margin, and
        // system canvases size proportionally to their span
        // (constant 20 logical px per beat, clamped [200, 4096]).
        assert_eq!(x0, 36.0);
        assert_eq!(notation_pdf_system_canvas_width(32.0), 640);
        assert_eq!(notation_pdf_system_canvas_width(24.0), 480);
        assert_eq!(notation_pdf_system_canvas_width(128.0), 2560);
        assert_eq!(notation_pdf_system_canvas_width(4.0), 200);
        assert_eq!(
            notation_pdf_system_canvas_width(f64::NAN),
            NOTATION_EXPORT_WIDTH
        );
        assert!(y0 > y1 + h0 - 1.0e-9, "slot 1 sits below slot 0 with a gap");
        assert_eq!(notation_pdf_systems_per_page((842, 595)), 2);
        assert_eq!(notation_pdf_systems_per_page((595, 842)), 3);
        assert_eq!(notation_pdf_systems_per_page((792, 612)), 2);

        let rect = |slot: usize| notation_pdf_system_slot((842, 595), aspect, slot);
        let mut top = vello::Scene::new();
        top.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(255, 0, 0, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        let mut bottom = vello::Scene::new();
        bottom.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(0, 0, 255, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        let page_top =
            decode_vector_page_rect(&top, 1280.0, 520.0, rect(0), 595.0).expect("decode top");
        let page_bottom =
            decode_vector_page_rect(&bottom, 1280.0, 520.0, rect(1), 595.0).expect("decode bottom");
        let pdf = assemble_vector_pdf_pages(&[vec![page_top, page_bottom]], (842, 595));
        let contains = |needle: &[u8]| pdf.windows(needle.len()).any(|window| window == needle);
        assert!(contains(b"/Count 1"), "both systems on one page");
        assert!(contains(b"/Kids [3 0 R]"), "single kid pinned");
        assert!(contains(b"1.0000 0.0000 0.0000 rg"), "top system fill");
        assert!(contains(b"0.0000 0.0000 1.0000 rg"), "bottom system fill");
    }

    #[test]
    #[ignore = "large-project PDF soak: run explicitly with --ignored"]
    fn score_pdf_large_project_soak() {
        // Batch 549: a 64-track project whose edited track
        // spans 500+ beats exports both all-pages PDFs
        // (raster + vector) inside the 32-page cap, with the
        // expected system/page arithmetic. Structural asserts
        // only (no wall-clock); sizes printed for the record.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let Some(core) = app.core.clone() else {
            return;
        };
        let mut edited = 0u32;
        for track_index in 0..64u32 {
            let track = core.add_midi_track();
            assert_ne!(track, 0);
            if track_index == 0 {
                edited = track;
            }
        }
        for beat in 0..500 {
            let start = core.beats_to_samples(f64::from(beat));
            core.set_midi_note(
                edited,
                60 + (beat % 8) as u8,
                90,
                start,
                core.beats_to_samples(f64::from(beat) + 0.9) - start,
            );
        }
        app.piano_track.set(edited);
        app.refresh_arrange_state(&core);
        let dir = std::env::temp_dir().join(format!(
            "hirari-score-pdf-soak-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // 500 beats in 4/4 (batch 569 paper-filled breaks, DP
        // tiling): six 80-beat systems then the short final at
        // 480 = 7 systems -> 4 pages at 2 per landscape page.
        for (label, raster) in [("raster", true), ("vector", false)] {
            let path = dir.join(format!("soak-{label}.pdf"));
            let result = if raster {
                app.export_score_pdf_all(&path)
            } else {
                app.export_score_pdf_vector_all(&path)
            };
            match result {
                Ok(()) => {
                    let bytes = std::fs::read(&path).expect("soak PDF exists");
                    assert!(
                        bytes.windows(8).any(|w| w == b"/Count 4"),
                        "{label} soak must paginate to 4 pages"
                    );
                    eprintln!(
                        "pdf-soak {label}: {} bytes, 7 systems, 4 pages",
                        bytes.len()
                    );
                }
                Err(error) if error.contains("no wgpu adapter") => {
                    eprintln!("pdf soak {label} skipped: {error}");
                }
                Err(error) => panic!("pdf soak {label} failed: {error}"),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn alpha_mask_tracing_finds_holes_and_separates_diagonals() {
        // Batch 550: a 5x5 ring traces outer + hole loops;
        // diagonally-touching pixels stay separate loops.
        let mut ring = vec![false; 25];
        for y in 0..5 {
            for x in 0..5 {
                ring[y * 5 + x] = x == 0 || x == 4 || y == 0 || y == 4;
            }
        }
        let loops = trace_alpha_mask(&ring, 5, 5);
        assert_eq!(loops.len(), 2, "outer + hole: {loops:?}");
        let areas: Vec<i32> = loops
            .iter()
            .map(|lp| {
                lp.iter()
                    .zip(lp.iter().cycle().skip(1))
                    .map(|((x0, y0), (x1, y1))| (x0 * y1 - x1 * y0) as i32)
                    .sum::<i32>()
                    / 2
            })
            .collect();
        assert!(
            areas.iter().any(|a| a.abs() == 25) && areas.iter().any(|a| a.abs() == 9),
            "loop areas 25 (outer) and 9 (hole): {areas:?}"
        );

        let mut diagonal = vec![false; 4];
        diagonal[0] = true;
        diagonal[3] = true;
        let loops = trace_alpha_mask(&diagonal, 2, 2);
        assert_eq!(loops.len(), 2, "diagonal touches stay separate: {loops:?}");
    }

    #[test]
    fn signature_glyphs_count_and_steps_follow_the_fifths() {
        use hirari_core_bridge::project_contracts::KeySignatureMode;
        // Every signature: glyph count equals |fifths| on both staves,
        // symbols follow the key direction, and every glyph sits
        // inside its staff's step range.
        for fifths in -7..=7i8 {
            let signature = KeySignatureContract::from_fifths(fifths, KeySignatureMode::Major)
                .expect("fifths in range");
            for treble in [true, false] {
                let glyphs = notation_signature_glyphs(signature, treble);
                assert_eq!(
                    glyphs.len(),
                    fifths.unsigned_abs() as usize,
                    "fifths {fifths} treble {treble}"
                );
                let expected_symbol = if fifths >= 0 { "#" } else { "b" };
                for glyph in &glyphs {
                    assert_eq!(glyph.symbol, expected_symbol, "fifths {fifths}");
                    if treble {
                        assert!(
                            (2..=10).contains(&glyph.steps),
                            "treble glyph step {} for fifths {fifths}",
                            glyph.steps
                        );
                    } else {
                        assert!(
                            (-10..=-2).contains(&glyph.steps),
                            "bass glyph step {} for fifths {fifths}",
                            glyph.steps
                        );
                    }
                }
            }
        }
        // Spot placements: Eb major flats and D major sharps.
        let eb = KeySignatureContract::from_fifths(-3, KeySignatureMode::Major).unwrap();
        assert_eq!(
            notation_signature_glyphs(eb, true)
                .iter()
                .map(|glyph| glyph.steps)
                .collect::<Vec<_>>(),
            vec![6, 9, 5]
        );
        assert_eq!(
            notation_signature_glyphs(eb, false)
                .iter()
                .map(|glyph| glyph.steps)
                .collect::<Vec<_>>(),
            vec![-8, -5, -2]
        );
        let d = KeySignatureContract::from_fifths(2, KeySignatureMode::Major).unwrap();
        assert_eq!(
            notation_signature_glyphs(d, true)
                .iter()
                .map(|glyph| glyph.steps)
                .collect::<Vec<_>>(),
            vec![10, 7]
        );
        assert!(notation_signature_glyphs(KeySignatureContract::default(), true).is_empty());
    }

    #[test]
    fn key_timeline_resolves_spelling_per_onset_in_hit_test() {
        // Batch 478: the same pitch 63 spells D# (D row) under the
        // C-major fallback before the event, Eb (E row) after it;
        // hit testing follows the per-onset spelling exactly as
        // painted.
        let geometry = test_geometry();
        let visible = vec![
            (0usize, test_note(63, 4.0, 1.0)),
            (1, test_note(63, 0.0, 1.0)),
        ];
        let events = [
            hirari_core_bridge::project_contracts::KeySignatureEventContract {
                beat: 4.0,
                fifths: -3,
                minor: false,
            },
        ];
        let fallback = KeySignatureContract::default();
        let (ex, ey) = head_at(&geometry, 64, 4.0);
        assert_eq!(
            notation_note_at(&geometry, &events, fallback, &visible, ex, ey, &[]),
            Some(0),
            "beat-4 note hits on the E row under the Eb event"
        );
        let (dx, dy) = head_at(&geometry, 62, 0.0);
        assert_eq!(
            notation_note_at(&geometry, &events, fallback, &visible, dx, dy, &[]),
            Some(1),
            "beat-0 note still hits on the D row under the fallback"
        );
        let (dx4, dy4) = head_at(&geometry, 62, 4.0);
        assert_eq!(
            notation_note_at(&geometry, &events, fallback, &visible, dx4, dy4, &[]),
            None,
            "the beat-4 note no longer lives on the D row"
        );
    }

    #[test]
    fn signature_reprints_skip_crowded_and_reprint_offbar() {
        // Batches 488/508/509 placement policy: events inside the
        // window reprint (bar-aligned or mid-bar with prev-sig
        // naturals) only when their glyph run fits before the
        // next note onset; crowded and window-start events never
        // reprint. A head exactly on the event beat shifts the
        // run right (508).
        let ev = |beat: f64, fifths: i8| {
            hirari_core_bridge::project_contracts::KeySignatureEventContract {
                beat,
                fifths,
                minor: false,
            }
        };
        let sig = |fifths: i8| {
            KeySignatureContract::from_fifths(
                fifths,
                hirari_core_bridge::project_contracts::KeySignatureMode::Major,
            )
            .unwrap()
        };
        let events = vec![ev(0.0, 1), ev(4.0, -3), ev(5.0, 2), ev(8.0, -3)];
        let note_starts = [4.5f64, 12.0];
        let reprints = notation_signature_reprints(
            &events,
            &note_starts,
            0.0,
            64.0,
            100.0,
            20.0,
            KeySignatureContract::default(),
        );
        // Beat 4 crowds out (1 natural + 3 flats = 32px run from
        // 186 > next onset 190). Off-bar beat 5 reprints with
        // the Eb-major naturals first (206 + 40px <= 340).
        assert_eq!(
            reprints,
            vec![(5.0, sig(2), sig(-3), 206.0), (8.0, sig(-3), sig(2), 266.0)],
            "crowded bar change skips, off-bar change reprints: {reprints:?}"
        );
        // Batch 508: a head exactly on the event beat shifts the
        // run past it (bar 4 x=180 -> run at 192) instead of
        // skipping; a following eighth still crowds it out.
        let shifted = notation_signature_reprints(
            &events,
            &[4.0, 12.0],
            0.0,
            64.0,
            100.0,
            20.0,
            KeySignatureContract::default(),
        );
        assert_eq!(
            shifted
                .iter()
                .map(|(beat, _, _, x)| (*beat, *x))
                .collect::<Vec<_>>(),
            vec![(4.0, 192.0), (5.0, 206.0), (8.0, 266.0)],
            "event-head run shifts right: {shifted:?}"
        );
        let crowded = notation_signature_reprints(
            &events,
            &[4.0, 4.5, 12.0],
            0.0,
            64.0,
            100.0,
            20.0,
            KeySignatureContract::default(),
        );
        assert_eq!(
            crowded
                .iter()
                .map(|(beat, _, _, _)| *beat)
                .collect::<Vec<_>>(),
            vec![5.0, 8.0],
            "shifted run that still collides skips: {crowded:?}"
        );
        // Degenerate guards.
        assert!(notation_signature_reprints(
            &events,
            &note_starts,
            0.0,
            64.0,
            100.0,
            0.0,
            KeySignatureContract::default()
        )
        .is_empty());
        assert!(notation_signature_reprints(
            &[],
            &note_starts,
            0.0,
            64.0,
            100.0,
            20.0,
            KeySignatureContract::default()
        )
        .is_empty());
    }

    #[test]
    fn flat_key_notes_spell_on_their_flat_letter_row() {
        use hirari_core_bridge::project_contracts::KeySignatureMode;
        let eb = KeySignatureContract::from_fifths(-3, KeySignatureMode::Major).unwrap();

        // Eb4 (63) is diatonic in Eb major: E row, no accidental —
        // under the old black-key rule it painted on the D row with `#`.
        let spelled = notation_note_spelling(63, eb);
        assert_eq!(spelled.steps, diatonic_steps(64));
        assert_eq!(spelled.accidental, None);
        // Db4 (61) is a flat on the D row; Gb4 (66) a flat on G.
        let db = notation_note_spelling(61, eb);
        assert_eq!(db.steps, diatonic_steps(62));
        assert_eq!(db.accidental, Some("b"));
        let gb = notation_note_spelling(66, eb);
        assert_eq!(gb.steps, diatonic_steps(67));
        assert_eq!(gb.accidental, Some("b"));
        // E natural (64) cancels the signature's Eb on the E row.
        let e_natural = notation_note_spelling(64, eb);
        assert_eq!(e_natural.steps, diatonic_steps(64));
        assert_eq!(
            e_natural.accidental,
            Some(NotationAccidental::Natural.symbol())
        );

        // The hit test follows the spelled row: an Eb4 note is hit on
        // the E row and missed on the D row it used to share with D#.
        let geometry = test_geometry();
        let visible = vec![(3usize, test_note(63, 4.0, 1.0))];
        let (hx, hy) = head_at(&geometry, 64, 4.0);
        assert_eq!(
            notation_note_at(&geometry, &[], eb, &visible, hx, hy, &[]),
            Some(3)
        );
        let (dx, dy) = head_at(&geometry, 62, 4.0);
        assert_eq!(
            notation_note_at(&geometry, &[], eb, &visible, dx, dy, &[]),
            None
        );

        // Sharp-key contrast (G major): F# is in key on the F row with
        // no glyph; F natural cancels with a natural sign.
        let g = KeySignatureContract::from_fifths(1, KeySignatureMode::Major).unwrap();
        let f_sharp = notation_note_spelling(66, g);
        assert_eq!(f_sharp.steps, diatonic_steps(65));
        assert_eq!(f_sharp.accidental, None);
        assert_eq!(
            notation_note_spelling(65, g).accidental,
            Some(NotationAccidental::Natural.symbol())
        );
        // C major keeps the shipped sharp spelling.
        let c_sharp = notation_note_spelling(61, KeySignatureContract::default());
        assert_eq!(c_sharp.steps, diatonic_steps(60));
        assert_eq!(c_sharp.accidental, Some("#"));
    }

    /// Reset the session view thread-local (and, via callers, the
    /// geometry stash) so a scroll/zoom test cannot leak manual state
    /// into a later test reusing this pool thread.
    fn reset_notation_view() {
        NOTATION_VIEW.with(|cell| *cell.borrow_mut() = NotationViewState::default());
    }

    #[test]
    fn notation_view_default_is_the_old_follow_behavior() {
        reset_notation_view();
        let view = NotationViewState::default();
        assert!(view.follow);
        assert_eq!(view.manual_start, None);
        assert_eq!(view.window_beats, NOTATION_WINDOW_BEATS);
        // Default resolution is byte-identical to the pre-feature
        // follow math at 64 beats, inside and outside the window.
        let starts = four_four_starts(128.0);
        for (playhead, current) in [
            (10.0, 0.0),
            (63.9, 0.0),
            (64.0, 0.0),
            (70.0, 0.0),
            (10.0, 64.0),
        ] {
            assert_eq!(
                resolve_notation_window_start(playhead, &starts, current, view),
                notation_window_start(playhead, &starts, current),
                "default follow must not change outcomes at playhead {playhead} from {current}"
            );
        }
        reset_notation_view();
    }

    #[test]
    fn manual_override_wins_over_follow_and_follow_reengages() {
        let starts = four_four_starts(256.0);
        // Pure resolution: manual wins wherever the playhead sits, and
        // a stashed override is ignored while follow is on.
        let manual = NotationViewState {
            follow: false,
            manual_start: Some(128.0),
            window_beats: 64.0,
            pdf_paper: 0,
        };
        assert_eq!(
            resolve_notation_window_start(10.0, &starts, 0.0, manual),
            128.0
        );
        assert_eq!(
            resolve_notation_window_start(200.0, &starts, 0.0, manual),
            128.0
        );
        assert_eq!(
            resolve_notation_window_start(f64::NAN, &starts, 0.0, manual),
            128.0
        );
        let following = NotationViewState {
            follow: true,
            ..manual
        };
        assert_eq!(
            resolve_notation_window_start(10.0, &starts, 128.0, following),
            8.0,
            "follow ignores the stale override and snaps to the playhead bar"
        );
        // Sanitizers: a non-finite override falls back to the current
        // start instead of poisoning the canvas origin.
        let bogus = NotationViewState {
            manual_start: Some(f64::NAN),
            ..manual
        };
        assert_eq!(
            resolve_notation_window_start(10.0, &starts, 64.0, bogus),
            64.0
        );

        // Thread-local ops: scroll from a followed window breaks
        // follow at the scrolled start; FOLLOW resumes following and
        // clears the override.
        reset_notation_view();
        store_notation_geometry(test_geometry().with_window_start(64.0));
        assert_eq!(notation_view_scroll_by(16.0), 80.0);
        let view = notation_view_snapshot();
        assert!(!view.follow, "a manual scroll breaks follow");
        assert_eq!(view.manual_start, Some(80.0));
        assert_eq!(notation_resolved_window_start(), 80.0);
        assert!(notation_view_toggle_follow(), "FOLLOW re-engages");
        let view = notation_view_snapshot();
        assert!(view.follow);
        assert_eq!(view.manual_start, None, "follow clears the override");
        assert!(!notation_view_toggle_follow(), "toggling off breaks follow");
        assert_eq!(
            notation_view_snapshot().manual_start,
            Some(64.0),
            "breaking follow freezes the last painted window (geometry stash)"
        );
        reset_notation_view();
        store_notation_geometry(test_geometry());
    }

    #[test]
    fn scroll_clamps_at_zero_and_tolerates_non_finite_deltas() {
        reset_notation_view();
        store_notation_geometry(test_geometry().with_window_start(8.0));
        assert_eq!(
            notation_view_scroll_by(-16.0),
            0.0,
            "scroll clamps at beat 0"
        );
        assert_eq!(
            notation_view_scroll_by(f64::NAN),
            0.0,
            "a non-finite delta keeps the current start"
        );
        assert_eq!(notation_view_scroll_by(16.0), 16.0);
        reset_notation_view();
        store_notation_geometry(test_geometry());
    }

    #[test]
    fn zoom_spans_sanitize_and_cycle() {
        for span in NOTATION_WINDOW_SPANS {
            assert_eq!(sanitize_notation_window_beats(span), span);
        }
        assert_eq!(sanitize_notation_window_beats(f64::NAN), 64.0);
        assert_eq!(sanitize_notation_window_beats(0.0), 32.0);
        assert_eq!(sanitize_notation_window_beats(999.0), 128.0);
        // Batch 551: off-menu positive spans pass through
        // (PDF system windows); the cycler pins above are
        // unaffected because it only ever yields 32/64/128.
        assert_eq!(sanitize_notation_window_beats(48.0), 48.0);
        assert_eq!(sanitize_notation_window_beats(96.0), 96.0);
        assert_eq!(sanitize_notation_window_beats(24.0), 24.0);
        assert_eq!(sanitize_notation_window_beats(1.0), 4.0);
        assert_eq!(cycle_notation_window_beats(32.0), 64.0);
        assert_eq!(cycle_notation_window_beats(64.0), 128.0);
        assert_eq!(
            cycle_notation_window_beats(128.0),
            32.0,
            "zoom wraps to the closest span"
        );
        assert_eq!(cycle_notation_window_beats(f64::NAN), 128.0);

        // The thread-local cycler only ever lands on a selectable span
        // and leaves follow/manual alone.
        reset_notation_view();
        assert_eq!(notation_view_cycle_zoom(), 128.0);
        assert_eq!(notation_view_cycle_zoom(), 32.0);
        let view = notation_view_snapshot();
        assert!(view.follow);
        assert_eq!(view.manual_start, None);
        reset_notation_view();
    }

    #[test]
    fn zoom_and_manual_offset_drive_geometry_hit_test_and_add() {
        // Manual window [80, 112) at the closest span: 640px / 32 =
        // 20px per beat, so beat 84 paints 80px from the left edge —
        // and hit-tests / adds there, not at its beat-0 position.
        let geometry = test_geometry()
            .with_window_start(80.0)
            .with_window_beats(32.0);
        assert_eq!(geometry.window_beats, 32.0);
        assert_eq!(geometry.window_end(), 112.0);
        assert_eq!(geometry.px_per_beat, 20.0);
        assert_eq!(geometry.x_for_beat(80.0), geometry.x0);
        assert_eq!(geometry.beat_at_local_x(80.0), 84.0);

        let visible = vec![(7usize, test_note(64, 84.0, 1.0))];
        let (hx, hy) = head_at(&geometry, 64, 84.0);
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                hx,
                hy,
                &[]
            ),
            Some(7),
            "the head hits at its zoomed, manually offset position"
        );
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                0.0,
                hy,
                &[]
            ),
            None,
            "the window left edge is beat 80, not the note's beat 84"
        );

        // Widest span: 640px / 128 = 5px per beat; the inverse still
        // round-trips at the manual start.
        let wide = test_geometry()
            .with_window_start(80.0)
            .with_window_beats(128.0);
        assert_eq!(wide.px_per_beat, 5.0);
        assert_eq!(wide.beat_at_local_x(640.0), 208.0);

        // End to end through the pointer handler: with the zoomed
        // manual geometry stashed (what the header buttons leave
        // behind), an empty click adds at the windowed beat.
        let (mut app, core, track) = app_with_one_note();
        store_notation_geometry(geometry.clone());
        let (ax, ay) = head_at(&geometry, 67, 84.0);
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Down, ax, ay)));
        assert!(app.on_canvas_pointer_event("notation", pointer(CanvasPointerPhase::Up, ax, ay)));
        let notes = core_notes(&core, track);
        let added = notes
            .iter()
            .find(|note| note.pitch == 67)
            .expect("zoomed manual-window click must add the G4");
        assert!(
            (added.start_beat - 84.0).abs() < 0.001,
            "the add lands at the zoomed manual beat, not beat 4: {added:?}"
        );
        store_notation_geometry(test_geometry());
    }

    #[test]
    fn tempo_marks_follow_the_zoom_span() {
        let flat = vec![
            80.0, 120.0, 0.0, 111.0, 90.0, 0.0, 112.0, 80.0, 0.0, 207.0, 60.0, 0.0,
        ];
        let marks = notation_tempo_marks_span(&flat, 80.0, 32.0);
        assert_eq!(
            marks.iter().map(|mark| mark.beat).collect::<Vec<_>>(),
            vec![80.0, 111.0],
            "the 32-beat window ends at 112 (exclusive)"
        );
        let marks = notation_tempo_marks_span(&flat, 80.0, 128.0);
        assert_eq!(
            marks.iter().map(|mark| mark.beat).collect::<Vec<_>>(),
            vec![80.0, 111.0, 112.0, 207.0],
            "the 128-beat window reaches beat 208"
        );
    }

    #[test]
    fn rehearsal_marks_filter_window_sort_and_trim() {
        // Batch 497: arrange markers become score rehearsal marks
        // inside the painted window only.
        let marker = |id: u32, label: &str, beat: f64| ArrangeMarker {
            id,
            label: label.to_owned(),
            beat,
            color: [100, 100, 150],
            end_beat: None,
        };
        let markers = vec![
            marker(3, "  Chorus  ", 16.0),
            marker(1, "Intro", 0.0),
            marker(2, "Verse", 8.0),
            marker(4, "   ", 4.0),
            marker(5, "Far", 40.0),
            marker(6, "Nowhere", f64::NAN),
            marker(7, "Bridge", 16.0),
        ];
        let marks = notation_rehearsal_marks(&markers, 0.0, 32.0);
        assert_eq!(
            marks
                .iter()
                .map(|mark| (mark.beat, mark.label.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (0.0, "Intro"),
                (8.0, "Verse"),
                (16.0, "Bridge"),
                (16.0, "Chorus"),
            ],
            "window-filtered, trimmed, beat+label sorted: {marks:?}"
        );
        // The zoom span widens the painted window like tempo marks.
        let wide = notation_rehearsal_marks(&markers, 0.0, 128.0);
        assert_eq!(wide.len(), 5);
        assert_eq!(wide.last().unwrap().label, "Far");
        // A later window drops everything before it.
        assert!(notation_rehearsal_marks(&markers, 64.0, 64.0).is_empty());
        assert!(notation_rehearsal_marks(&[], 0.0, 64.0).is_empty());
    }

    #[test]
    fn notation_scene_revision_folds_the_view_state() {
        reset_notation_view();
        store_notation_geometry(test_geometry().with_window_start(64.0));
        let followed = notation_scene_revision(7);
        // Same piano revision, zoomed: the revision must move so a
        // paused canvas repaints.
        assert_eq!(notation_view_cycle_zoom(), 128.0);
        assert_ne!(notation_scene_revision(7), followed);
        // Manual scroll on top: moves again; re-engaging follow with
        // the same span/painted start returns to a followed token
        // distinct from the manual one only via the geometry start.
        notation_view_scroll_by(16.0);
        let manual = notation_scene_revision(7);
        assert_ne!(manual, followed);
        notation_view_toggle_follow();
        reset_notation_view();
        store_notation_geometry(test_geometry());
    }

    fn render_test_note(pitch: u8, start_beat: f64, length_beats: f64) -> NotationRenderNote {
        let geometry = test_geometry();
        let spelling = notation_note_spelling(pitch, KeySignatureContract::default());
        NotationRenderNote {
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
            velocity: 90,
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
        }
    }

    #[test]
    fn grace_notes_stand_alone_from_beams_chords_and_tuplets() {
        // Batch 539: a grace eighth at beat 0 beams into the
        // following abutting main run (but never chords with a
        // plain note sharing its onset — that mate stands alone
        // because the grace does not abut it).
        let mut grace = render_test_note(64, 0.0, 0.5);
        grace.grace = true;
        let chord_mate = render_test_note(65, 0.0, 0.5);
        let main1 = render_test_note(64, 0.5, 0.5);
        let main2 = render_test_note(67, 1.0, 0.5);
        let notes = vec![grace, chord_mate, main1, main2];
        let (layout, groups) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        assert!(layout[0].grace);
        assert!(
            layout[0].beamed,
            "grace beams into the following run (batch 539): {groups:?}"
        );
        assert!(
            groups.iter().any(|group| group == &vec![0, 2, 3]),
            "grace + abutting mains beam together: {groups:?}"
        );
        assert!(
            groups.iter().all(|group| !group.contains(&1)),
            "the same-onset plain mate does not chord/beam with the grace: {groups:?}"
        );
        assert_eq!(
            layout[0].chord_stem_shared, None,
            "grace keeps its own stem (never a chord tone)"
        );
        // An isolated grace (no abutting eligible follower)
        // still stands alone with its flagged stem.
        let mut lone_grace = render_test_note(62, 0.0, 0.5);
        lone_grace.grace = true;
        let quarter = render_test_note(64, 1.0, 1.0);
        let (layout, groups) = notation_layout_notes(&[lone_grace, quarter], &[0.0, 4.0], &[]);
        assert!(
            !layout[0].beamed && groups.is_empty(),
            "isolated grace stands alone"
        );
        // Slash geometry: crosses the stem a quarter from the tip.
        let (from, to) = notation_grace_slash(100.0, 50.0, 28.0);
        assert_eq!(from, (97.0, 36.5));
        assert_eq!(to, (103.0, 30.5));
    }

    #[test]
    fn grace_chords_share_one_owner_stem_into_the_main_run() {
        // Same-onset grace tones form their own chord (never with
        // a plain tone): the tone farthest from the middle line
        // owns the shared stem, exactly like a plain chord, and
        // the grace chord beams as one event into the abutting
        // mains. The grace+plain mix pin stays in
        // `grace_notes_stand_alone_from_beams_chords_and_tuplets`.
        let mut grace_low = render_test_note(64, 0.0, 0.5); // E4, step 2
        grace_low.grace = true;
        let mut grace_high = render_test_note(67, 0.0, 0.5); // G4, step 4
        grace_high.grace = true;
        let notes = vec![
            grace_low,
            grace_high,
            render_test_note(69, 0.5, 0.5), // A4 main
            render_test_note(71, 1.0, 0.5), // B4 main
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        // Chord tones ride in onset order (steps descending: G4
        // before E4), matching plain-chord ordering.
        assert_eq!(
            groups,
            vec![vec![1, 0, 2, 3]],
            "grace chord beams as one event: {groups:?}"
        );
        assert!(layout.iter().all(|note| note.beamed));
        // Owner: E4 (step 2, dist 4 from the treble middle step 6)
        // vs G4 (step 4, dist 2) -> E4 owns; the painter draws the
        // stem+slash only for the owner (shared tones skip both).
        assert_eq!(
            layout[0].chord_stem_shared, None,
            "E4 grace owns the chord stem"
        );
        assert_eq!(
            layout[1].chord_stem_shared,
            Some(0),
            "G4 grace shares E4's stem"
        );
        assert_eq!(
            layout[2].chord_stem_shared, None,
            "main tones keep their own stems"
        );
        assert_eq!(layout[3].chord_stem_shared, None);
        assert_eq!(layout[1].stem_x, layout[0].stem_x);
        assert_eq!(layout[1].stem_tip_y, layout[0].stem_tip_y);

        // Unbeamed grace chord: still one shared stem, no beam.
        let mut lone_low = render_test_note(64, 0.0, 0.5);
        lone_low.grace = true;
        let mut lone_high = render_test_note(67, 0.0, 0.5);
        lone_high.grace = true;
        let (pair_layout, pair_groups) =
            notation_layout_notes(&[lone_low, lone_high], &[0.0, 4.0], &[]);
        assert!(
            pair_groups.is_empty(),
            "unbeamed grace chord: {pair_groups:?}"
        );
        assert_eq!(
            pair_layout[0].chord_stem_shared, None,
            "E4 grace owns the unbeamed stem"
        );
        assert_eq!(
            pair_layout[1].chord_stem_shared,
            Some(0),
            "G4 grace shares it"
        );
        assert!(!pair_layout[0].beamed && !pair_layout[1].beamed);
    }

    #[test]
    fn interior_rests_fill_per_voice_gaps_only() {
        // Treble voice 1: notes at [0,1) and [2,3) with a grace
        // note occupying [1.25,1.5) between them. A voice-2 note
        // inside the gap does not fill the voice-1 rests (and its
        // own line has no gap); a bass note at beat 1 never fills a
        // treble rest either.
        let mut grace = render_test_note(69, 1.25, 0.25);
        grace.grace = true;
        let mut voice2 = render_test_note(65, 1.0, 1.0);
        voice2.voice = 1;
        let notes = vec![
            render_test_note(64, 0.0, 1.0),
            grace,
            render_test_note(67, 2.0, 1.0),
            voice2,
            render_test_note(48, 1.0, 1.0),
        ];
        let rests = notation_rests(&notes, &[0.0, 4.0], &[(0.0, 4, 4)]);
        let spans: Vec<(f64, f64, bool)> = rests
            .iter()
            .map(|rest| (rest.start_beat, rest.length_beats, rest.on_treble))
            .collect();
        // Batch 463: every line runs barline-to-barline. Voice 2
        // (treble) and the bass line each lead with (0,1) and trail
        // with (2,2); voice 1 treble rests around the grace span
        // and trails (3,1). Sorted by (start, treble first).
        assert_eq!(
            spans,
            vec![
                (0.0, 1.0, true),
                (0.0, 1.0, false),
                (1.0, 0.25, true),
                (1.5, 0.5, true),
                (2.0, 2.0, true),
                (2.0, 2.0, false),
                (3.0, 1.0, true),
            ],
            "per-line leading/interior/trailing rests: {rests:?}"
        );
        // Classes/dots ride the shared duration machinery.
        assert_eq!(
            notation_duration_class(0.25),
            NotationDurationClass::Sixteenth
        );
        assert_eq!(notation_duration_class(0.5), NotationDurationClass::Eighth);
        // A chord + abutting run filling its bar mints only the
        // leading rest before the bar's first onset; ending
        // exactly on the barline mints no trailing rest.
        let filled = vec![
            render_test_note(64, 2.0, 1.0),
            render_test_note(67, 2.0, 1.0),
            render_test_note(69, 3.0, 1.0),
        ];
        let filled_rests = notation_rests(&filled, &[0.0, 4.0], &[(0.0, 4, 4)]);
        assert_eq!(
            filled_rests
                .iter()
                .map(|rest| (rest.start_beat, rest.length_beats))
                .collect::<Vec<_>>(),
            vec![(0.0, 2.0)],
            "only the leading half rest: {filled_rests:?}"
        );
    }

    #[test]
    fn rests_split_at_barlines_and_decompose_greedily() {
        // Gap (1,7) across the barline at 4: [1,4) is a dotted
        // half (3.0 in one piece), [4,7) likewise — no glyph
        // crosses the barline.
        let notes = vec![
            render_test_note(64, 0.0, 1.0),
            render_test_note(67, 7.0, 1.0),
        ];
        let rests = notation_rests(&notes, &[0.0, 4.0, 8.0], &[(0.0, 4, 4)]);
        let spans: Vec<(f64, f64)> = rests
            .iter()
            .map(|rest| (rest.start_beat, rest.length_beats))
            .collect();
        assert_eq!(
            spans,
            vec![(1.0, 3.0), (4.0, 3.0)],
            "barline split: {rests:?}"
        );

        // Odd in-bar gap 2.5 decomposes 2.0 + 0.5; a 5-beat gap in
        // one long bar decomposes 4.0 + 1.0.
        let notes = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 3.0, 1.0),
            render_test_note(69, 9.0, 1.0),
        ];
        let rests = notation_rests(&notes, &[0.0, 16.0], &[(0.0, 4, 4)]);
        let spans: Vec<(f64, f64)> = rests
            .iter()
            .map(|rest| (rest.start_beat, rest.length_beats))
            .collect();
        assert_eq!(
            spans,
            vec![(0.5, 0.5), (1.0, 2.0), (4.0, 4.0), (8.0, 1.0), (10.0, 4.0), (14.0, 2.0)],
            "greedy decomposition (off-beat span caps at the beat) + trailing close at bar 16: {rests:?}"
        );
        // Batch 468 alignment, directly: off-beat pieces stop at
        // the next integer beat; on-beat dotted values keep the
        // plain greedy pick.
        assert_eq!(
            notation_rest_span_pieces(1.5, 1.0, 0.0, 1.0),
            vec![(1.5, 0.5), (2.0, 0.5)]
        );
        assert_eq!(
            notation_rest_span_pieces(0.5, 2.5, 0.0, 1.0),
            vec![(0.5, 0.5), (1.0, 2.0)]
        );
        assert_eq!(
            notation_rest_span_pieces(0.0, 3.0, 0.0, 1.0),
            vec![(0.0, 3.0)]
        );
        // Batch 485 compound meter: in 6/8 the beat is 1.5 beats,
        // so an off-beat span caps at the DOTTED boundary (1.5),
        // not the integer beat (1.0): [0.5,3.0) reads quarter +
        // dotted quarter aligned to the compound grid.
        assert_eq!(
            notation_rest_span_pieces(0.5, 2.5, 0.0, 1.5),
            vec![(0.5, 1.0), (1.5, 1.5)]
        );
        let notes68 = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 3.0, 1.0),
        ];
        let rests68 = notation_rests(&notes68, &[0.0, 3.0], &[(0.0, 6, 8)]);
        assert_eq!(
            rests68
                .iter()
                .map(|rest| (rest.start_beat, rest.length_beats))
                .collect::<Vec<_>>(),
            vec![(0.5, 1.0), (1.5, 1.5)],
            "6/8 alignment splits at dotted beats: {rests68:?}"
        );
        // The pieces sum back to the gaps and paint at the
        // expected classes (3.0 = dotted half, 4.0 = whole).
        assert_eq!(notation_duration_class(3.0), NotationDurationClass::Half);
        assert_eq!(notation_augmentation_dots(3.0), 1);
        assert_eq!(notation_duration_class(4.0), NotationDurationClass::Whole);
    }

    #[test]
    fn dynamic_levels_and_layout_runs_follow_velocity_changes() {
        // Midpoint thresholds between the core's exact-velocity
        // dynamic table (musicxml.rs).
        for (velocity, expected) in [
            (1u8, "pppp"),
            (13, "pppp"),
            (14, "ppp"),
            (36, "pp"),
            (52, "p"),
            (68, "mp"),
            (84, "mf"),
            (90, "mf"),
            (100, "f"),
            (114, "ff"),
            (124, "fff"),
            (127, "ffff"),
        ] {
            assert_eq!(
                notation_dynamic_for_velocity(velocity),
                expected,
                "velocity {velocity}"
            );
        }

        // Layout marks only level changes per staff; grace notes
        // neither mark nor move the running level.
        let mut at = |pitch: u8, start: f64, velocity: u8| {
            let mut note = render_test_note(pitch, start, 0.5);
            note.velocity = velocity;
            note
        };
        let mut grace = at(69, 2.0, 120);
        grace.grace = true;
        let notes = vec![
            at(64, 0.0, 90),  // mf: marks
            at(67, 0.5, 85),  // mf: same level, silent
            grace,            // grace ff: skipped entirely
            at(71, 2.5, 100), // f: marks (grace did not move the level)
            at(72, 3.0, 102), // f: silent
            at(48, 0.0, 50),  // bass p: marks on its own staff line
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        let dynamics: Vec<Option<&str>> = layout.iter().map(|note| note.dynamic).collect();
        assert_eq!(
            dynamics,
            vec![Some("mf"), None, None, Some("f"), None, Some("p")],
            "one marking per per-staff level run: {dynamics:?}"
        );
    }

    #[test]
    fn grace_notes_never_tie_in_either_direction() {
        // Grace (0) abuts a same-pitch main (1): no tie grace->main.
        // Plain pair (2,3) abutting same pitch: ties as before.
        // Main (3) abuts grace (4) same pitch: no tie main->grace.
        let mut grace_in = render_test_note(64, 0.0, 0.5);
        grace_in.grace = true;
        let mut grace_out = render_test_note(67, 3.0, 0.5);
        grace_out.grace = true;
        let notes = vec![
            grace_in,
            render_test_note(64, 0.5, 1.0),
            render_test_note(67, 1.5, 1.0),
            render_test_note(67, 2.5, 0.5),
            grace_out,
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        let ties = notation_ties(&layout);
        assert_eq!(
            ties.iter()
                .map(|tie| (tie.from, tie.to))
                .collect::<Vec<_>>(),
            vec![(2, 3)],
            "only the plain abutting pair ties: {ties:?}"
        );
    }

    #[test]
    fn stem_override_wins_unbeamed_chord_owner_and_beam_first_member() {
        // High treble note: middle-line rule stems DOWN; an
        // explicit override flips it UP. Voice 2 forces down by
        // rule; the override still wins for a single note.
        let mut high = render_test_note(79, 0.0, 1.0);
        let (layout, _) = notation_layout_notes(std::slice::from_ref(&high), &[0.0, 4.0], &[]);
        assert!(!layout[0].stem_up, "baseline: high note stems down");
        high.stem_up = Some(true);
        let (layout, _) = notation_layout_notes(std::slice::from_ref(&high), &[0.0, 4.0], &[]);
        assert!(layout[0].stem_up, "override flips the unbeamed stem up");

        let mut voice2 = render_test_note(79, 0.0, 1.0);
        voice2.voice = 1;
        voice2.stem_up = Some(true);
        let (layout, _) = notation_layout_notes(std::slice::from_ref(&voice2), &[0.0, 4.0], &[]);
        assert!(layout[0].stem_up, "override beats the voice-2 force-down");

        // Batch 507: a beamed pair takes the FIRST member's
        // override for the whole beam (group rule would stem
        // both down here); stems stay unified either way.
        let mut first = render_test_note(79, 0.0, 0.5);
        first.stem_up = Some(true);
        let second = render_test_note(77, 0.5, 0.5);
        let (layout, groups) =
            notation_layout_notes(&[first.clone(), second.clone()], &[0.0, 4.0], &[]);
        assert_eq!(groups, vec![vec![0, 1]]);
        assert!(
            layout[0].stem_up && layout[1].stem_up,
            "first-member override flips the whole beam up: {:?}",
            layout.iter().map(|n| n.stem_up).collect::<Vec<_>>()
        );
        // An override on a LATER member does not flip the beam.
        let first = render_test_note(79, 0.0, 0.5);
        let mut second = render_test_note(77, 0.5, 0.5);
        second.stem_up = Some(true);
        let (layout, _) = notation_layout_notes(&[first, second], &[0.0, 4.0], &[]);
        assert!(
            !layout[0].stem_up && !layout[1].stem_up,
            "later-member override leaves the group rule in charge"
        );
        // The first-member override also beats the voice force
        // inside a beam (voice 2 would force down).
        let mut vfirst = render_test_note(79, 0.0, 0.5);
        vfirst.voice = 1;
        vfirst.stem_up = Some(true);
        let mut vsecond = render_test_note(77, 0.5, 0.5);
        vsecond.voice = 1;
        let (layout, _) = notation_layout_notes(&[vfirst, vsecond], &[0.0, 4.0], &[]);
        assert!(
            layout[0].stem_up && layout[1].stem_up,
            "first-member override beats the voice-2 force in a beam"
        );

        // Batch 489: an unbeamed chord's OWNER override flips the
        // whole chord stem (the owner speaks for the chord).
        let mut low = render_test_note(72, 0.0, 1.0);
        let mut top = render_test_note(79, 0.0, 1.0);
        let (layout, _) = notation_layout_notes(&[low.clone(), top.clone()], &[0.0, 4.0], &[]);
        assert!(
            !layout[1].stem_up,
            "baseline: farthest tone above the middle stems the chord down"
        );
        top.stem_up = Some(true);
        let (layout, _) = notation_layout_notes(&[low, top], &[0.0, 4.0], &[]);
        assert!(
            layout[1].stem_up && layout[0].stem_up,
            "owner override flips the chord up"
        );
        assert_eq!(layout[0].chord_stem_shared, Some(1));
        assert_eq!(layout[1].chord_stem_shared, None);
    }

    #[test]
    fn accidentals_carry_within_the_bar_only() {
        // F#4 (66) under C major spells with `#` on the F row:
        // the first prints, the repeat in the same bar is
        // suppressed, the next bar prints again. A natural on the
        // same row re-seats the prevailing alteration.
        let mut natural = render_test_note(65, 3.0, 1.0);
        natural.accidental = Some("\u{266e}");
        let notes = vec![
            render_test_note(66, 0.0, 1.0),
            render_test_note(66, 1.0, 1.0),
            natural,
            render_test_note(66, 4.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0, 8.0], &[]);
        let accidentals: Vec<Option<&str>> = layout.iter().map(|note| note.accidental).collect();
        assert_eq!(
            accidentals,
            vec![Some("#"), None, Some("\u{266e}"), Some("#")],
            "carry within the bar, reprint after the barline: {accidentals:?}"
        );
    }

    #[test]
    fn articulation_glyph_table_matches_standard_names_only() {
        // Batch 510: standard names map (trimmed, case-folded);
        // free-form names stay text.
        assert_eq!(notation_articulation_glyph("staccato"), Some("\u{2022}"));
        assert_eq!(
            notation_articulation_glyph("Staccatissimo"),
            Some("\u{00b7}")
        );
        assert_eq!(notation_articulation_glyph(" accent "), Some(">"));
        assert_eq!(notation_articulation_glyph("MARCATO"), Some("^"));
        assert_eq!(notation_articulation_glyph("Tenuto"), Some("-"));
        assert_eq!(notation_articulation_glyph("legato"), None);
        assert_eq!(notation_articulation_glyph("portato"), None);
        assert_eq!(notation_articulation_glyph(""), None);
        assert_eq!(notation_articulation_glyph("staccato-ish"), None);
        // Batch 527: bowing/hand glyphs.
        assert_eq!(notation_articulation_glyph("Down-Bow"), Some("\u{2293}"));
        assert_eq!(notation_articulation_glyph("downbow"), Some("\u{2293}"));
        assert_eq!(notation_articulation_glyph("up-bow"), Some("\u{2294}"));
        assert_eq!(notation_articulation_glyph("OPEN"), Some("\u{25cb}"));
        assert_eq!(notation_articulation_glyph("closed"), Some("+"));
        assert_eq!(notation_articulation_glyph("stopped"), Some("+"));
    }

    #[test]
    fn articulation_mark_resolves_names_and_carries_to_layout() {
        // Batch 482 resolution: id 0 and unknown ids never mark;
        // blank names never mark; found names trim and carry.
        let entry =
            |id: u8, name: &str| hirari_core_bridge::project_contracts::ExpressionMapEntry {
                articulation_id: id,
                name: name.to_owned(),
                keyswitch_pitch: None,
                channel: 0,
                group: 0,
                outputs: Vec::new(),
                off_outputs: Vec::new(),
                transition_off_outputs: Vec::new(),
            };
        let entries = vec![entry(1, " legato "), entry(2, "  "), entry(3, "staccato")];
        assert_eq!(notation_articulation_mark(&entries, 0), None);
        assert_eq!(notation_articulation_mark(&entries, 9), None);
        assert_eq!(notation_articulation_mark(&entries, 2), None);
        assert_eq!(
            notation_articulation_mark(&entries, 1).as_deref(),
            Some("legato")
        );

        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.articulation_mark = notation_articulation_mark(&entries, 3);
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].articulation_mark.as_deref(), Some("staccato"));
        assert_eq!(layout[1].articulation_mark, None);
    }

    #[test]
    fn courtesy_accidental_prints_when_key_alteration_returns() {
        // Batch 487: F# in bar 0 (printed, then carried), F
        // natural back in key in bar 1 prints a courtesy natural;
        // its repeat later in bar 1 does not.
        let notes = vec![
            render_test_note(66, 0.0, 1.0),
            render_test_note(66, 1.0, 1.0),
            render_test_note(65, 4.0, 1.0),
            render_test_note(65, 5.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0, 8.0], &[]);
        let accidentals: Vec<Option<&str>> = layout.iter().map(|note| note.accidental).collect();
        assert_eq!(
            accidentals,
            vec![Some("#"), None, Some("\u{266e}"), None],
            "courtesy natural only on the first in-key return: {accidentals:?}"
        );
        // Batch 530: only the courtesy glyph parenthesizes.
        let parenthesized: Vec<bool> = layout
            .iter()
            .map(|note| note.accidental_parenthesized)
            .collect();
        assert_eq!(parenthesized, vec![false, false, true, false]);
        // No previous-bar alteration -> no courtesy glyph.
        let plain = vec![render_test_note(65, 4.0, 1.0)];
        let (layout, _) = notation_layout_notes(&plain, &[0.0, 4.0, 8.0], &[]);
        assert_eq!(layout[0].accidental, None);
    }

    #[test]
    fn fermata_geometry_sits_opposite_the_stem() {
        // Batch 495: stem-up notes carry the fermata below the
        // head (arc bulging down, dot inside); stem-down above.
        let (start, control, end, dot) = notation_fermata_geometry(100.0, 50.0, true);
        assert_eq!(start, (94.5, 64.0));
        assert_eq!(control, (100.0, 71.0));
        assert_eq!(end, (105.5, 64.0));
        assert_eq!(dot, (100.0, 66.5));
        let (start, control, end, dot) = notation_fermata_geometry(100.0, 50.0, false);
        assert_eq!(start, (94.5, 36.0));
        assert_eq!(control, (100.0, 29.0));
        assert_eq!(end, (105.5, 36.0));
        assert_eq!(dot, (100.0, 33.5));
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.fermata = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].fermata && !layout[1].fermata);
    }

    #[test]
    fn slurs_pair_fifo_per_line_and_drop_unclosed() {
        // Pair (0->2) over three notes; note 3 is a one-note slur;
        // note 4 opens a slur nobody closes (dropped).
        let mut start = render_test_note(64, 0.0, 1.0);
        start.slur_start = true;
        let middle = render_test_note(67, 1.0, 1.0);
        let mut end = render_test_note(69, 2.0, 1.0);
        end.slur_end = true;
        let mut single = render_test_note(72, 3.0, 1.0);
        single.slur_start = true;
        single.slur_end = true;
        let mut dangling = render_test_note(74, 4.0, 1.0);
        dangling.slur_start = true;
        let notes = vec![start, middle, end, single, dangling];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        let slurs = notation_slurs(&layout);
        assert_eq!(
            slurs
                .iter()
                .map(|slur| (slur.from, slur.to))
                .collect::<Vec<_>>(),
            vec![(0, 2), (3, 3)],
            "FIFO pairing per line, unclosed dropped: {slurs:?}"
        );
        // Span arcs bow away from the stem side of the start note.
        let span = &slurs[0];
        assert!(span.control.1 > span.start.1 || span.control.1 < span.start.1);
        assert!(span.end.0 > span.start.0);
    }

    #[test]
    fn hairpins_pair_fifo_per_direction_and_drop_unmatched() {
        // Crescendo 0->2, decrescendo 3->4; note 5 opens a
        // crescendo nobody closes; note 6's end matches nothing.
        let mut cresc_start = render_test_note(64, 0.0, 1.0);
        cresc_start.hairpin = 1;
        let middle = render_test_note(67, 1.0, 1.0);
        let mut cresc_end = render_test_note(69, 2.0, 1.0);
        cresc_end.hairpin = 2;
        let mut decresc_start = render_test_note(71, 3.0, 1.0);
        decresc_start.hairpin = 3;
        let mut decresc_end = render_test_note(72, 4.0, 1.0);
        decresc_end.hairpin = 4;
        let mut dangling = render_test_note(74, 5.0, 1.0);
        dangling.hairpin = 1;
        let mut unmatched = render_test_note(76, 6.0, 1.0);
        unmatched.hairpin = 4;
        let notes = vec![
            cresc_start,
            middle,
            cresc_end,
            decresc_start,
            decresc_end,
            dangling,
            unmatched,
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        let geometry = test_geometry();
        let hairpins = notation_hairpins(&layout, &geometry);
        assert_eq!(
            hairpins
                .iter()
                .map(|hp| (hp.from, hp.to, hp.crescendo))
                .collect::<Vec<_>>(),
            vec![(0, 2, true), (3, 4, false)],
            "FIFO pairing per direction, unmatched dropped: {hairpins:?}"
        );
        // Geometry: crescendo opens to the right, decrescendo to
        // the left; both sit on the treble dynamics row.
        let cresc = notation_hairpin_endpoints(&hairpins[0]);
        assert_eq!(cresc.0, cresc.1, "cresc start is a point");
        assert!(cresc.2 .1 < hairpins[0].center_y && cresc.3 .1 > hairpins[0].center_y);
        assert_eq!(cresc.2 .0, hairpins[0].x1);
        let decresc = notation_hairpin_endpoints(&hairpins[1]);
        assert_eq!(decresc.2, decresc.3, "decresc end is a point");
        assert!(decresc.0 .1 < hairpins[1].center_y && decresc.1 .1 > hairpins[1].center_y);
        assert_eq!(decresc.0 .0, hairpins[1].x0);
        assert_eq!(
            hairpins[0].center_y,
            geometry.treble_bottom() + NOTATION_HAIRPIN_OFFSET_BELOW_STAFF
        );
        assert!(hairpins[0].x1 > hairpins[0].x0);
    }

    #[test]
    fn breath_geometry_sits_above_staff_top_and_layout_carries_flag() {
        // Batch 499: the comma dot sits right of the head column,
        // above the staff top, tail sweeping down-left.
        let (dot, tail_from, tail_to) = notation_breath_geometry(100.0, 50.0);
        assert_eq!(dot, (110.0, 37.0));
        assert_eq!(tail_from, (109.5, 39.0));
        assert_eq!(tail_to, (106.5, 43.0));
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.breath = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].breath && !layout[1].breath);
    }

    #[test]
    fn ottava_analysis_pairs_spans_and_shifts_whole_line() {
        // Batch 502: an 8va span shifts every note in its line
        // between start and end (onset order) by -7 steps; an
        // 8vb span in the bass shifts +7; unmatched ends and
        // unclosed starts mint nothing.
        let input = |steps: i32, beat: f64, ottava: u8| NotationOttavaInput {
            steps,
            start_beat: beat,
            voice: 0,
            ottava,
        };
        let inputs = vec![
            input(10, 0.0, 1),
            input(12, 1.0, 0),
            input(14, 2.0, 0),
            input(16, 3.0, 2),
            input(12, 4.0, 0),
            input(-4, 0.0, 3),
            input(-2, 1.0, 4),
            input(-6, 2.0, 2),
            input(8, 5.0, 1),
        ];
        let (spans, shifts) = notation_ottava_analysis(&inputs);
        assert_eq!(
            spans
                .iter()
                .map(|s| (s.from, s.to, s.above, s.on_treble))
                .collect::<Vec<_>>(),
            vec![(0, 3, true, true), (5, 6, false, false)],
            "FIFO pairing per staff/direction: {spans:?}"
        );
        assert_eq!(shifts, vec![-7, -7, -7, -7, 0, 7, 7, 0, 0]);
        // Line rows: 8va above its staff, 8vb below it.
        let geometry = test_geometry();
        assert_eq!(
            notation_ottava_line_y(true, true, &geometry),
            geometry.treble_top - 16.0
        );
        assert_eq!(
            notation_ottava_line_y(false, false, &geometry),
            geometry.bass_top + 4.0 * geometry.line_w + 16.0
        );
    }

    #[test]
    fn ottava_15ma_shifts_two_octaves_with_octaves_tagged() {
        // Batch 600: codes 5/6 (15ma) shift -14 steps and tag
        // the span with octaves=2 for the label.
        let input = |steps: i32, start_beat: f64, ottava: u8| NotationOttavaInput {
            steps,
            start_beat,
            voice: 0,
            ottava,
        };
        let inputs = vec![
            input(16, 0.0, 5),
            input(18, 1.0, 0),
            input(20, 2.0, 6),
            input(18, 3.0, 0),
        ];
        let (spans, shifts) = notation_ottava_analysis(&inputs);
        assert_eq!(shifts, vec![-14, -14, -14, 0]);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].octaves, 2);
        assert!(spans[0].above);
    }

    #[test]
    fn ottava_shifts_displace_heads_and_hit_test_follows_displayed_row() {
        let geometry = test_geometry();
        let mut notes: Vec<NotationRenderNote> = [76u8, 79, 81, 84]
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| render_test_note(pitch, i as f64, 1.0))
            .collect();
        notes[0].ottava = 1;
        notes[3].ottava = 2;
        let sounding_steps: Vec<i32> = notes.iter().map(|n| n.steps).collect();
        let spans = apply_ottava_shifts(&mut notes, &geometry);
        assert_eq!(spans.len(), 1);
        assert_eq!((spans[0].from, spans[0].to, spans[0].above), (0, 3, true));
        for (note, sounding) in notes.iter().zip(&sounding_steps) {
            assert_eq!(note.steps, sounding - 7, "8va heads sit an octave lower");
            assert_eq!(note.y, geometry.y_for_steps(note.steps));
        }
        // Layout keeps the displaced steps.
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        assert_eq!(layout[0].steps, sounding_steps[0] - 7);

        // Hit-test resolves the displaced head only with shifts.
        let visible = vec![(3usize, test_note(76, 4.0, 1.0))];
        let displayed = notation_note_spelling(76, KeySignatureContract::default()).steps - 7;
        let (hx, hy) = (
            geometry.x_for_beat(4.0) - geometry.x0,
            geometry.y_for_steps(displayed) - geometry.y0,
        );
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                hx,
                hy,
                &[(3, -7)]
            ),
            Some(3)
        );
        assert_eq!(
            notation_note_at(
                &geometry,
                &[],
                KeySignatureContract::default(),
                &visible,
                hx,
                hy,
                &[]
            ),
            None,
            "without the shift the displayed row is empty staff space"
        );
    }

    #[test]
    fn chord_symbols_parse_window_sort_and_trim() {
        // Batch 504: ticks are 960 PPQN; symbols inside the
        // painted window paint at their beat, sorted.
        let json = r#"[
            {"tick":7680,"root":67,"intervals":[0,4,10],"name":"G7"},
            {"tick":0,"root":60,"intervals":[0,4,7],"name":" C "},
            {"tick":3840,"root":69,"intervals":[0,3,7],"name":"Am"},
            {"tick":3840,"root":65,"intervals":[0,4,7],"name":""},
            {"tick":61440,"root":62,"intervals":[0,3,7],"name":"Dm"}
        ]"#;
        let symbols = notation_chord_symbols(json, 0.0, 32.0);
        assert_eq!(
            symbols
                .iter()
                .map(|s| (s.beat, s.label.as_str()))
                .collect::<Vec<_>>(),
            vec![(0.0, "C"), (4.0, "Am"), (8.0, "G7")],
            "windowed (32 beats), trimmed, beat-sorted: {symbols:?}"
        );
        // The zoom span widens the window like the other marks.
        let wide = notation_chord_symbols(json, 0.0, 128.0);
        assert_eq!(wide.len(), 4);
        assert_eq!(wide.last().unwrap().label, "Dm");
        // A later window drops earlier symbols (Dm at beat 64
        // is inside [64,128) but outside [80,144)).
        assert_eq!(notation_chord_symbols(json, 64.0, 64.0).len(), 1);
        assert!(notation_chord_symbols(json, 80.0, 64.0).is_empty());
        // Malformed JSON reads as an empty lane.
        assert!(notation_chord_symbols("not json", 0.0, 64.0).is_empty());
        assert!(notation_chord_symbols("[]", 0.0, 64.0).is_empty());
    }

    #[test]
    fn ornament_geometry_sits_opposite_stem_and_shapes_differ() {
        // Batch 511: center opposite the stem; turn mirrors,
        // mordent adds its stroke, inverted mordent omits it.
        assert_eq!(notation_ornament_center(100.0, 50.0, true), (100.0, 67.0));
        assert_eq!(notation_ornament_center(100.0, 50.0, false), (100.0, 33.0));
        let (turn, turn_stroke) = notation_ornament_points(2, 100.0, 50.0);
        assert_eq!(turn_stroke, None);
        assert_eq!(turn[1], (97.0, 46.0));
        assert_eq!(turn[3], (103.0, 54.0));
        let (inv_turn, _) = notation_ornament_points(3, 100.0, 50.0);
        assert_eq!(inv_turn[1], (97.0, 54.0), "inverted turn mirrors");
        let (mordent, stroke) = notation_ornament_points(4, 100.0, 50.0);
        assert_eq!(stroke, Some(((100.0, 46.0), (100.0, 53.0))));
        let (inv_mordent, inv_stroke) = notation_ornament_points(5, 100.0, 50.0);
        assert_eq!(inv_mordent, mordent);
        assert_eq!(inv_stroke, None);
        // Shake (6) / schleifer (7): both paint (no stroke), and
        // their shapes differ from each other.
        let (shake, shake_stroke) = notation_ornament_points(6, 100.0, 50.0);
        let (schleifer, schleifer_stroke) = notation_ornament_points(7, 100.0, 50.0);
        assert!(!shake.is_empty(), "shake paints points");
        assert!(!schleifer.is_empty(), "schleifer paints points");
        assert_ne!(shake, schleifer, "shake and schleifer differ");
        assert_eq!(shake_stroke, None);
        assert_eq!(schleifer_stroke, None);
        assert_eq!(schleifer, vec![(94.0, 54.0), (106.0, 46.0)]);
        // Shake spans cx±6 at ±3px amplitude in 1.5px x steps.
        assert_eq!(shake.first().unwrap().0, 94.0);
        assert_eq!(shake.last().unwrap().0, 106.0);
        assert!(shake.iter().all(|&(_, y)| (y - 50.0).abs() == 3.0));
        assert!(shake
            .windows(2)
            .all(|pair| (pair[1].0 - pair[0].0 - 1.5).abs() < 1.0e-9));
        // Shake oscillates far more than the turn family: sign
        // changes of the y offset from the center (zero offsets
        // skipped, as the turn S passes through the center).
        let sign_changes = |points: &[(f64, f64)]| -> usize {
            let mut prev: Option<i32> = None;
            let mut changes = 0usize;
            for &(_, y) in points {
                let dy = y - 50.0;
                if dy == 0.0 {
                    continue;
                }
                let sign = if dy > 0.0 { 1 } else { -1 };
                if let Some(prev_sign) = prev {
                    if sign != prev_sign {
                        changes += 1;
                    }
                }
                prev = Some(sign);
            }
            changes
        };
        assert!(
            sign_changes(&shake) > sign_changes(&turn),
            "shake oscillates more than turn"
        );
        assert!(
            sign_changes(&shake) > sign_changes(&inv_turn),
            "shake beats inverted turn"
        );
        assert_eq!(notation_ornament_points(1, 100.0, 50.0), (Vec::new(), None));
        assert_eq!(notation_ornament_points(9, 100.0, 50.0), (Vec::new(), None));
        // Layout carries the mark through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.ornament = 4;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].ornament, 4);
        assert_eq!(layout[1].ornament, 0);
    }

    #[test]
    fn arpeggio_spans_group_flagged_chords_and_wiggle_alternates() {
        // Batch 514: any flagged member marks the whole onset
        // group; a lone flagged note pads to a minimal span.
        let mut low = render_test_note(64, 0.0, 1.0);
        let mut mid = render_test_note(67, 0.0, 1.0);
        mid.arpeggio = true;
        let high = render_test_note(71, 0.0, 1.0);
        let mut lone = render_test_note(64, 2.0, 1.0);
        lone.arpeggio = true;
        let plain = render_test_note(64, 4.0, 1.0);
        let (layout, _) = notation_layout_notes(&[low, mid, high, lone, plain], &[0.0, 8.0], &[]);
        let spans = notation_arpeggio_spans(&layout);
        assert_eq!(spans.len(), 2, "flagged chord + lone note: {spans:?}");
        let chord = &spans[0];
        assert_eq!(chord.x, layout[0].x - 11.0);
        assert_eq!(chord.top, layout[2].y, "top head is the highest tone");
        assert_eq!(chord.bottom, layout[0].y);
        let lone_span = &spans[1];
        assert_eq!(
            lone_span.bottom - lone_span.top,
            12.0,
            "lone note pads to a minimal span"
        );
        assert_eq!((lone_span.top + lone_span.bottom) / 2.0, layout[3].y);
        // Wiggle points alternate sides every 4px, end centred.
        let points = notation_arpeggio_points(chord);
        assert!(points.len() >= 3);
        assert_eq!(points[0].0, chord.x - 3.0);
        assert_eq!(points[1].0, chord.x + 3.0);
        assert_eq!(points[0].1, chord.top);
        assert_eq!(points.last().unwrap(), &(chord.x, chord.bottom));
    }

    #[test]
    fn tremolo_slashes_center_on_stem_midpoint() {
        // Batch 516: counts center symmetrically on the stem
        // midpoint; over-range counts clamp to three.
        let one = notation_tremolo_slashes(100.0, 50.0, 20.0, 1);
        assert_eq!(one, vec![((96.0, 38.0), (104.0, 32.0))]);
        let two = notation_tremolo_slashes(100.0, 50.0, 20.0, 2);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].0 .1, 35.5);
        assert_eq!(two[1].0 .1, 40.5);
        let three = notation_tremolo_slashes(100.0, 50.0, 20.0, 3);
        assert_eq!(three.len(), 3);
        assert_eq!(three[0].0 .1, 33.0);
        assert_eq!(three[2].0 .1, 43.0);
        assert_eq!(notation_tremolo_slashes(100.0, 50.0, 20.0, 9).len(), 3);
        assert!(notation_tremolo_slashes(100.0, 50.0, 20.0, 0).is_empty());
        // Layout carries the count through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.tremolo = 2;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].tremolo, 2);
        assert_eq!(layout[1].tremolo, 0);
    }

    #[test]
    fn glissandos_pair_fifo_and_drop_same_note_and_unmatched() {
        // Pair (0->2); note 3 carries both flags (consumed, no
        // line); note 4 opens a glissando nobody closes.
        let mut start = render_test_note(64, 0.0, 1.0);
        start.gliss_start = true;
        let middle = render_test_note(67, 1.0, 1.0);
        let mut end = render_test_note(71, 2.0, 1.0);
        end.gliss_end = true;
        let mut single = render_test_note(72, 3.0, 1.0);
        single.gliss_start = true;
        single.gliss_end = true;
        let mut dangling = render_test_note(74, 4.0, 1.0);
        dangling.gliss_start = true;
        let notes = vec![start, middle, end, single, dangling];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        let gliss = notation_glissandos(&layout);
        assert_eq!(
            gliss.iter().map(|g| (g.from, g.to)).collect::<Vec<_>>(),
            vec![(0, 2)],
            "FIFO pairing, same-note consumed, unclosed dropped: {gliss:?}"
        );
        // Straight head-to-head line following the pitch rise.
        assert_eq!(gliss[0].start, (layout[0].x + 5.5, layout[0].y));
        assert_eq!(gliss[0].end, (layout[2].x - 5.5, layout[2].y));
        assert!(gliss[0].end.0 > gliss[0].start.0);
        assert!(
            gliss[0].end.1 < gliss[0].start.1,
            "line rises with the pitch"
        );
    }

    #[test]
    fn cue_head_scale_shrinks_heads_and_grace_wins() {
        // Batch 518: cue heads scale to 0.78, grace to 0.66
        // and wins when both marks are set (declared).
        assert_eq!(notation_head_scale(false, false), 1.0);
        assert_eq!(notation_head_scale(true, false), NOTATION_GRACE_HEAD_SCALE);
        assert_eq!(notation_head_scale(false, true), NOTATION_CUE_HEAD_SCALE);
        assert_eq!(notation_head_scale(true, true), NOTATION_GRACE_HEAD_SCALE);
        assert!(
            NOTATION_CUE_HEAD_SCALE < 1.0 && NOTATION_CUE_HEAD_SCALE > NOTATION_GRACE_HEAD_SCALE
        );
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.cue = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].cue && !layout[1].cue);
    }

    #[test]
    fn harmonic_head_points_form_scaled_rhombus_and_layout_carries_flag() {
        // Batch 519: diamond points at the head scale, taller
        // than wide like the ellipse; cue scale shrinks it too.
        let points = notation_harmonic_head_points(100.0, 50.0, 1.0);
        assert_eq!(points[0], (100.0, 50.0 - NOTATION_HEAD_RADIUS * 1.18));
        assert_eq!(points[1], (100.0 + NOTATION_HEAD_RADIUS * 0.72, 50.0));
        assert_eq!(points[2], (100.0, 50.0 + NOTATION_HEAD_RADIUS * 1.18));
        assert_eq!(points[3], (100.0 - NOTATION_HEAD_RADIUS * 0.72, 50.0));
        let cued = notation_harmonic_head_points(100.0, 50.0, NOTATION_CUE_HEAD_SCALE);
        assert!(
            cued[0].1 > points[0].1,
            "cue scale shrinks the diamond vertically"
        );
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.harmonic = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].harmonic && !layout[1].harmonic);
    }

    #[test]
    fn fingering_position_sits_beyond_ornament_row_and_layout_carries_digit() {
        // Batch 522: digits sit farther opposite the stem than
        // ornaments (±26 vs ±17) so both marks coexist.
        assert_eq!(
            notation_fingering_position(100.0, 50.0, true),
            (100.0, 76.0)
        );
        assert_eq!(
            notation_fingering_position(100.0, 50.0, false),
            (100.0, 24.0)
        );
        assert_eq!(notation_ornament_center(100.0, 50.0, true), (100.0, 67.0));
        // Layout carries the digit through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.fingering = 3;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].fingering, 3);
        assert_eq!(layout[1].fingering, 0);
    }

    #[test]
    fn trill_lines_pair_with_next_onset_and_wiggle_between_heads() {
        // Batch 523: a trill continues to the next onset in its
        // line; a trailing trill paints its mark only.
        let mut trill = render_test_note(64, 0.0, 1.0);
        trill.ornament = 1;
        let next = render_test_note(67, 1.0, 1.0);
        let mut trailing = render_test_note(69, 2.0, 1.0);
        trailing.ornament = 1;
        let other_voice = {
            let mut n = render_test_note(71, 3.0, 1.0);
            n.voice = 1;
            n
        };
        let (layout, _) =
            notation_layout_notes(&[trill, next, trailing, other_voice], &[0.0, 8.0], &[]);
        let lines = notation_trill_lines(&layout);
        assert_eq!(
            lines.iter().map(|l| (l.from, l.to)).collect::<Vec<_>>(),
            vec![(0, 1)],
            "only the followed trill continues: {lines:?}"
        );
        // Row follows the trill note's ornament center.
        assert_eq!(
            lines[0].y,
            notation_ornament_center(layout[0].x, layout[0].y, layout[0].stem_up).1
        );
        // Wiggle alternates ±2px and lands on the next head edge.
        let points = notation_trill_line_points(10.0, 40.0, 50.0);
        assert_eq!(points[0], (10.0, 48.0));
        assert_eq!(points[1], (16.0, 52.0));
        assert_eq!(points.last().unwrap(), &(40.0, 50.0));
        assert!(notation_trill_line_points(40.0, 40.0, 50.0).len() >= 1);
    }

    #[test]
    fn pedal_spans_pair_down_releases_and_clamp_to_window() {
        // Batch 524 state machine: down opens, release closes,
        // repeats merge, stray releases ignored, window clamps.
        let events = [
            (0.0, true),
            (2.0, true),
            (4.0, false),
            (6.0, false),
            (8.0, true),
            (10.0, false),
            (12.0, true),
        ];
        assert_eq!(
            notation_pedal_spans(&events, 0.0, 16.0),
            vec![(0.0, 4.0), (8.0, 10.0), (12.0, 16.0)]
        );
        // Down before the window continues from its edge; a
        // release after the window end runs to the edge.
        assert_eq!(
            notation_pedal_spans(&events, 2.0, 9.0),
            vec![(2.0, 4.0), (8.0, 9.0)]
        );
        assert!(notation_pedal_spans(&[], 0.0, 16.0).is_empty());
        assert!(notation_pedal_spans(&[(1.0, false)], 0.0, 16.0).is_empty());
        assert!(notation_pedal_spans(&[(20.0, true)], 0.0, 16.0).is_empty());
    }

    #[test]
    fn tuplet_bracket_spans_members_on_digit_side() {
        // Batch 525: the bracket rides the first member, spans
        // first-to-last stem x, and sits 10px beyond the tips
        // on the digit side (below for stem-down groups).
        let notes: Vec<NotationRenderNote> = [79u8, 77, 76]
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| render_test_note(pitch, i as f64 / 3.0, 1.0 / 3.0))
            .collect();
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        assert_eq!(layout[0].tuplet_label, Some(3));
        let (x0, x1, y) = layout[0]
            .tuplet_bracket
            .expect("bracket rides first member");
        assert_eq!(x0, layout[0].stem_x);
        assert_eq!(x1, layout[2].stem_x);
        assert!(!layout[0].stem_up, "high triplet stems down");
        assert_eq!(
            y,
            layout
                .iter()
                .map(|n| n.stem_tip_y)
                .fold(f64::NEG_INFINITY, f64::max)
                + 10.0
        );
        assert!(layout[1].tuplet_bracket.is_none() && layout[2].tuplet_bracket.is_none());

        // Stem-up triplet: bracket above the tips.
        let notes: Vec<NotationRenderNote> = [64u8, 65, 67]
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| render_test_note(pitch, i as f64 / 3.0, 1.0 / 3.0))
            .collect();
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        let (_, _, y) = layout[0].tuplet_bracket.expect("stem-up bracket");
        assert!(layout[0].stem_up, "low triplet stems up");
        assert_eq!(
            y,
            layout
                .iter()
                .map(|n| n.stem_tip_y)
                .fold(f64::INFINITY, f64::min)
                - 10.0
        );
    }

    #[test]
    fn let_ring_geometry_sits_opposite_stem_and_layout_carries_flag() {
        // Batch 526: arc opposite the stem, closer than the
        // fermata (±11/±17 vs ±14/±21) and without its dot.
        let (start, control, end) = notation_let_ring_geometry(100.0, 50.0, true);
        assert_eq!(start, (94.5, 61.0));
        assert_eq!(control, (100.0, 67.0));
        assert_eq!(end, (105.5, 61.0));
        let (start, control, end) = notation_let_ring_geometry(100.0, 50.0, false);
        assert_eq!(start, (94.5, 39.0));
        assert_eq!(control, (100.0, 33.0));
        assert_eq!(end, (105.5, 39.0));
        // Layout carries the flag through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.let_ring = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].let_ring && !layout[1].let_ring);
    }

    #[test]
    fn time_signatures_resolve_prevailing_and_window_changes() {
        // Batch 528: prevailing meter at window start (default
        // 4/4 before any event), changes inside the window,
        // consecutive duplicates collapsed.
        let meters: Vec<(f64, u8, u8)> = vec![
            (0.0, 3, 4),
            (4.0, 3, 4),
            (8.0, 6, 8),
            (16.0, 2, 2),
            (40.0, 5, 4),
        ];
        assert_eq!(
            notation_time_signatures(&meters, 0.0, 64.0),
            vec![
                (0.0, 3, 4, true),
                (8.0, 6, 8, false),
                (16.0, 2, 2, false),
                (40.0, 5, 4, false),
            ]
        );
        // Window starting mid-meter: prevailing carries in.
        assert_eq!(
            notation_time_signatures(&meters, 6.0, 64.0),
            vec![
                (6.0, 3, 4, true),
                (8.0, 6, 8, false),
                (16.0, 2, 2, false),
                (40.0, 5, 4, false),
            ]
        );
        // No events: the 4/4 default paints at the window start.
        assert_eq!(
            notation_time_signatures(&[], 4.0, 64.0),
            vec![(4.0, 4, 4, true)]
        );
        // Changes at/after the (sanitized) window end are out:
        // span 32 ends at 32, so the beat-40 change is excluded.
        assert_eq!(
            notation_time_signatures(&meters, 0.0, 32.0),
            vec![(0.0, 3, 4, true), (8.0, 6, 8, false), (16.0, 2, 2, false),]
        );
    }

    #[test]
    fn measure_numbers_filter_to_window_and_keep_project_numbers() {
        // Batch 529: numbers are the project's own measure
        // numbers, painting from the window-start bar inside.
        let measures: Vec<MeasureStart> = [0.0f32, 4.0, 8.0, 12.0, 1024.0]
            .into_iter()
            .enumerate()
            .map(|(i, beat)| MeasureStart {
                beat,
                number: i as i32 + 1,
            })
            .collect();
        assert_eq!(
            notation_measure_numbers(&measures, 0.0, 64.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3), (12.0, 4)]
        );
        assert_eq!(
            notation_measure_numbers(&measures, 4.0, 32.0),
            vec![(4.0, 2), (8.0, 3), (12.0, 4)]
        );
        assert!(notation_measure_numbers(&measures, 32.0, 32.0).is_empty());
        assert!(notation_measure_numbers(&[], 0.0, 64.0).is_empty());
    }

    #[test]
    fn slash_head_flag_carries_through_layout() {
        // Batch 531: the flag rides render -> layout untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.slash_head = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].slash_head && !layout[1].slash_head);
    }

    #[test]
    fn string_position_sits_beyond_fingering_row_and_layout_carries_digit() {
        // Batch 532: strings sit at ±35px, beyond fingering
        // (±26) and ornament (±17) rows on the same stem side.
        assert_eq!(notation_string_position(100.0, 50.0, true), (100.0, 85.0));
        assert_eq!(notation_string_position(100.0, 50.0, false), (100.0, 15.0));
        assert_eq!(
            notation_fingering_position(100.0, 50.0, true),
            (100.0, 76.0)
        );
        // Layout carries the digit through untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.string_number = 4;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert_eq!(layout[0].string_number, 4);
        assert_eq!(layout[1].string_number, 0);
    }

    #[test]
    fn parenthesized_flag_carries_through_layout() {
        // Batch 533: the flag rides render -> layout untouched.
        let mut marked = render_test_note(64, 0.0, 1.0);
        marked.parenthesized = true;
        let plain = render_test_note(64, 1.0, 1.0);
        let (layout, _) = notation_layout_notes(&[marked, plain], &[0.0, 4.0], &[]);
        assert!(layout[0].parenthesized && !layout[1].parenthesized);
    }

    #[test]
    fn repeat_barlines_follow_the_active_cycle_window() {
        // Batch 566: both endpoints inside the window paint;
        // inactive/inverted ranges and out-of-window ends do not.
        assert_eq!(
            notation_repeat_barlines(4.0, 12.0, 0.0, 64.0),
            vec![4.0, 12.0]
        );
        assert_eq!(
            notation_repeat_barlines(4.0, 12.0, 8.0, 64.0),
            vec![12.0],
            "start scrolled out"
        );
        assert_eq!(
            notation_repeat_barlines(4.0, 12.0, 0.0, 12.0),
            vec![4.0],
            "end at window edge excluded"
        );
        assert!(
            notation_repeat_barlines(0.0, 0.0, 0.0, 64.0).is_empty(),
            "inactive"
        );
        assert!(
            notation_repeat_barlines(12.0, 4.0, 0.0, 64.0).is_empty(),
            "inverted"
        );
        assert!(
            notation_repeat_barlines(f64::NAN, 12.0, 0.0, 64.0).is_empty(),
            "NaN"
        );
        assert_eq!(
            notation_repeat_barlines(0.0, 8.0, 0.0, 64.0),
            vec![0.0, 8.0],
            "start at beat 0 paints"
        );
        // Batch 572: authored sections join the cycle spans,
        // deduplicated by (beat, direction); inverted rows drop.
        assert_eq!(
            notation_repeat_barline_spans(
                4.0,
                12.0,
                &[(4.0, 12.0), (20.0, 28.0), (30.0, 30.0)],
                0.0,
                64.0
            ),
            vec![(4.0, true), (12.0, false), (20.0, true), (28.0, false)],
            "cycle twin dedupes, authored section paints"
        );
        assert_eq!(
            notation_repeat_barline_spans(0.0, 0.0, &[(8.0, 16.0)], 0.0, 64.0),
            vec![(8.0, true), (16.0, false)],
            "authored-only paints with an inactive cycle"
        );
        assert!(
            notation_repeat_barline_spans(0.0, 0.0, &[(8.0, 16.0)], 16.0, 64.0)
                .iter()
                .all(|(beat, _)| *beat >= 16.0),
            "window filter applies to authored spans too"
        );
    }

    #[test]
    fn volta_brackets_span_to_next_ending_or_measure_end() {
        // Batch 566: bracket spans end at the next volta start,
        // the cycle end, or the start note's measure end —
        // whichever comes first; chord tones dedupe.
        let measure = |beat: f32, number: i32| MeasureStart { beat, number };
        let measures = vec![
            measure(0.0, 1),
            measure(4.0, 2),
            measure(8.0, 3),
            measure(12.0, 4),
        ];
        let mut first = render_test_note(64, 4.0, 4.0);
        first.volta = 1;
        let mut chord_mate = render_test_note(67, 4.0, 4.0);
        chord_mate.volta = 1;
        let mut second = render_test_note(64, 8.0, 4.0);
        second.volta = 2;
        let plain = render_test_note(60, 0.0, 4.0);
        let (layout, _) = notation_layout_notes(
            &[plain, first, chord_mate, second],
            &[0.0, 4.0, 8.0, 12.0],
            &[],
        );
        assert_eq!(
            notation_volta_brackets(&layout, &measures, 0.0),
            vec![(4.0, 8.0, 1), (8.0, 12.0, 2)]
        );
        assert_eq!(
            notation_volta_brackets(&layout, &measures, 10.0),
            vec![(4.0, 8.0, 1), (8.0, 10.0, 2)],
            "cycle end caps the span"
        );
    }

    #[test]
    fn final_barline_ends_last_measure_inside_window() {
        // Batch 534: end = last measure start + prevailing
        // meter length; outside the window it does not paint.
        let measure = |beat: f32, number: i32| MeasureStart { beat, number };
        let measures = vec![measure(0.0, 1), measure(4.0, 2), measure(8.0, 3)];
        assert_eq!(
            notation_final_barline(&[(0.0, 4, 4)], &measures, 0.0, 64.0),
            Some(12.0)
        );
        assert_eq!(
            notation_final_barline(&[(0.0, 4, 4), (8.0, 3, 4)], &measures, 0.0, 64.0),
            Some(11.0),
            "prevailing meter at the last measure decides the length"
        );
        assert_eq!(
            notation_final_barline(&[], &measures, 0.0, 64.0),
            Some(12.0),
            "4/4 default"
        );
        assert_eq!(
            notation_final_barline(&[(0.0, 4, 4)], &measures, 16.0, 32.0),
            None
        );
        assert_eq!(notation_final_barline(&[(0.0, 4, 4)], &[], 0.0, 64.0), None);
    }

    #[test]
    fn change_barline_beats_collect_meter_and_key_changes() {
        // Batch 535: real meter changes + key events, deduped;
        // an initial 4/4 event and repeat meters do not count.
        let meters: Vec<(f64, u8, u8)> = vec![(0.0, 4, 4), (8.0, 3, 4), (12.0, 3, 4), (16.0, 6, 8)];
        let key = |beat: f64| hirari_core_bridge::project_contracts::KeySignatureEventContract {
            beat,
            fifths: 1,
            minor: false,
        };
        let beats = notation_change_barline_beats(&meters, &[key(8.0), key(20.0), key(0.0)]);
        assert_eq!(beats, vec![8.0, 16.0, 20.0]);
        assert!(notation_change_barline_beats(&[], &[]).is_empty());
        assert!(notation_change_barline_beats(&[(0.0, 4, 4)], &[]).is_empty());
    }

    #[test]
    fn chord_accidentals_stagger_highest_closest() {
        // Batch 536: simultaneous accidentals on adjacent steps
        // stagger left in descending-step order; singles stay.
        let notes = vec![
            render_test_note(66, 0.0, 1.0),
            render_test_note(68, 0.0, 1.0),
            render_test_note(67, 2.0, 1.0),
        ];
        let (layout, _) = notation_layout_notes(&notes, &[0.0, 4.0], &[]);
        assert_eq!(layout[0].accidental, Some("#"), "F# paints");
        assert_eq!(layout[1].accidental, Some("#"), "G# paints");
        assert_eq!(layout[0].accidental_stagger, 11.0, "lower step shifts left");
        assert_eq!(layout[1].accidental_stagger, 0.0, "highest stays closest");
        assert_eq!(
            layout[2].accidental_stagger, 0.0,
            "single accidental unstaggered"
        );
    }

    #[test]
    fn stemlets_shorten_other_voice_stems_inside_beam_span() {
        // Batch 537: a voice-2 quarter inside a stem-down beamed
        // group stops just short of the beam; an opposite-
        // direction voice note keeps its full stem.
        assert_eq!(notation_stemlet_tip(100.0, true), 106.0);
        assert_eq!(notation_stemlet_tip(100.0, false), 94.0);
        let mut notes: Vec<NotationRenderNote> = [76u8, 74, 72, 71]
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| render_test_note(pitch, i as f64 * 0.5, 0.5))
            .collect();
        let mut secondary = render_test_note(72, 1.0, 1.0);
        secondary.voice = 1;
        notes.push(secondary);
        let mut outside = render_test_note(72, 4.0, 1.0);
        outside.voice = 1;
        notes.push(outside);
        let (layout, groups) = notation_layout_notes(&notes, &[0.0, 8.0], &[]);
        assert_eq!(groups.len(), 1, "one beam group: {groups:?}");
        let beam_y = notation_beam_tip_y_at(
            layout[4].x,
            layout[0].x,
            layout[0].stem_tip_y,
            layout[3].stem_tip_y,
            layout[3].x,
        );
        assert!(!layout[0].stem_up, "high group stems down");
        assert_eq!(
            layout[4].stem_tip_y,
            beam_y - 6.0,
            "voice-2 stem stops short of the beam"
        );
        assert_eq!(
            layout[5].stem_tip_y,
            layout[5].y + NOTATION_STEM_LENGTH,
            "outside the span the full stem remains"
        );
    }

    #[test]
    fn beam_groups_merge_across_staves_for_a_single_line() {
        // Batch 541: an ascending eighth line crossing middle C
        // inside one subdivision cell beams as ONE group across
        // both staves (bass run + treble singleton merge), with a
        // shared stem direction/tip for every member.
        let crossing: Vec<NotationRenderNote> = [(60u8, 0.0), (62, 0.5), (64, 1.0), (65, 1.5)]
            .into_iter()
            .map(|(pitch, start)| render_test_note(pitch, start, 0.5))
            .collect();
        let (layout, groups) = notation_layout_notes(&crossing, &[0.0, 4.0], &[]);
        assert_eq!(
            groups,
            vec![vec![0, 1, 2, 3]],
            "one cross-staff group: {groups:?}"
        );
        assert!(layout.iter().all(|note| note.beamed), "every member beamed");
        // Converging stems (batch 541): bass members stem up and
        // treble members stem down into the shared gap beam, so
        // tips sit between the boundary heads instead of beyond
        // the outer staves.
        assert!(
            layout[0].stem_up && layout[1].stem_up && !layout[2].stem_up && !layout[3].stem_up,
            "bass up / treble down: {:?}",
            layout.iter().map(|note| note.stem_up).collect::<Vec<_>>()
        );
        assert!(
            layout[1].stem_tip_y < layout[1].y && layout[2].stem_tip_y > layout[2].y,
            "tips converge between the staves"
        );
        assert!(
            layout[0].steps < 2 && layout[3].steps >= 2,
            "the group really spans the staff boundary"
        );

        // Batch 855: a quarter (unbeamable) sounding AT the bass
        // run's last onset is an independent line that no longer
        // blocks the beamed eighth line from crossing the staff
        // boundary; the quarter itself stays outside the group.
        let mut two_lines: Vec<NotationRenderNote> = [(60u8, 0.0), (59, 0.5)]
            .into_iter()
            .map(|(pitch, start)| render_test_note(pitch, start, 0.5))
            .collect();
        two_lines.push(render_test_note(72, 0.5, 1.0));
        two_lines.push(render_test_note(65, 1.0, 0.5));
        two_lines.push(render_test_note(67, 1.5, 0.5));
        let (_, groups) = notation_layout_notes(&two_lines, &[0.0, 4.0], &[]);
        assert_eq!(
            groups,
            vec![vec![0, 1, 3, 4]],
            "the beamed line merges across staves despite a simultaneous quarter: {groups:?}"
        );

        // Subdivision guard: the same crossing at the half-bar
        // boundary still breaks (batch 538 wins over the merge).
        let at_half_bar: Vec<NotationRenderNote> = [(60u8, 1.0), (59, 1.5), (64, 2.0), (65, 2.5)]
            .into_iter()
            .map(|(pitch, start)| render_test_note(pitch, start, 0.5))
            .collect();
        let (_, groups) = notation_layout_notes(&at_half_bar, &[0.0, 4.0], &[]);
        assert_eq!(
            groups,
            vec![vec![2, 3], vec![0, 1]],
            "half-bar break keeps the two staff runs apart: {groups:?}"
        );
    }

    #[test]
    fn beam_groups_break_at_meter_subdivisions() {
        // Batch 538: eighth runs split at the half bar in 4/4,
        // sixteenth runs per beat, compound meters by three.
        assert_eq!(notation_beam_subdivision(&[], 0.0, 1), 2.0);
        assert_eq!(notation_beam_subdivision(&[], 0.0, 2), 1.0);
        assert_eq!(notation_beam_subdivision(&[(0.0, 6, 8)], 0.0, 1), 1.5);
        assert_eq!(notation_beam_subdivision(&[(0.0, 3, 4)], 0.0, 1), 1.0);
        assert_eq!(notation_beam_subdivision(&[(0.0, 3, 4)], 0.0, 2), 1.0);

        let eighths: Vec<NotationRenderNote> = (0..8)
            .map(|i| render_test_note(64, i as f64 * 0.5, 0.5))
            .collect();
        let (_, groups) = notation_layout_notes(&eighths, &[0.0, 4.0], &[]);
        assert_eq!(groups, vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]);

        let sixteenths: Vec<NotationRenderNote> = (0..8)
            .map(|i| render_test_note(64, i as f64 * 0.25, 0.25))
            .collect();
        let (_, groups) = notation_layout_notes(&sixteenths, &[0.0, 4.0], &[]);
        assert_eq!(groups, vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]);

        // Compound 6/8: two groups of three eighths per bar.
        let compound: Vec<NotationRenderNote> = (0..6)
            .map(|i| render_test_note(64, i as f64 * 0.5, 0.5))
            .collect();
        let (_, groups) = notation_layout_notes(&compound, &[0.0, 3.0], &[(0.0, 6, 8)]);
        assert_eq!(groups, vec![vec![0, 1, 2], vec![3, 4, 5]]);
    }

    #[test]
    fn stem_direction_table_follows_the_middle_line_rule() {
        // Treble staff (steps >= 2): up below the middle line (step 6),
        // down on/above it — including ledger pitches far above.
        for steps in [2, 3, 4, 5] {
            assert!(notation_stem_up_for_steps(steps), "treble step {steps} up");
        }
        for steps in [6, 7, 8, 9, 10, 12, 39] {
            assert!(
                !notation_stem_up_for_steps(steps),
                "treble step {steps} down"
            );
        }
        // Bass staff and the inter-staff gap: up on/above the bass
        // middle line (step -6, the shipped asymmetry), down below it.
        for steps in [1, 0, -1, -2, -5, -6] {
            assert!(notation_stem_up_for_steps(steps), "bass step {steps} up");
        }
        for steps in [-7, -8, -10, -12, -35] {
            assert!(!notation_stem_up_for_steps(steps), "bass step {steps} down");
        }
        // The middle lines themselves, pinned as shipped: treble B4
        // (step 6) down, bass D3 (step -6) up.
        assert!(!notation_stem_up_for_steps(6));
        assert!(notation_stem_up_for_steps(-6));
    }

    #[test]
    fn ledger_line_steps_cover_extreme_pitches_and_staff_interiors() {
        // MIDI 0 (C-1, step -35): every even line from just below the
        // bass staff out to the note — 12 lines, -12 through -34.
        let low = notation_ledger_line_steps(
            notation_note_spelling(0, KeySignatureContract::default()).steps,
        );
        assert_eq!(low.len(), 12);
        assert_eq!(low.first(), Some(&-12));
        assert_eq!(low.last(), Some(&-34));
        assert!(low.iter().all(|step| step % 2 == 0 && *step <= -12));
        // MIDI 127 (G9, step 39): 12 through 38 above the treble staff.
        let high = notation_ledger_line_steps(
            notation_note_spelling(127, KeySignatureContract::default()).steps,
        );
        assert_eq!(high.len(), 14);
        assert_eq!(high.first(), Some(&12));
        assert_eq!(high.last(), Some(&38));
        assert!(high.iter().all(|step| step % 2 == 0 && *step >= 12));

        let lines_for = |pitch: u8| {
            notation_ledger_line_steps(
                notation_note_spelling(pitch, KeySignatureContract::default()).steps,
            )
        };
        // Staff interiors need none (E4 bottom line, A3 bass top line,
        // G2 bass bottom line, D3 bass middle line).
        for pitch in [64u8, 77, 57, 43, 50] {
            assert!(lines_for(pitch).is_empty(), "pitch {pitch} inside a staff");
        }
        // Middle C (60) and the space-notes just past it own its line;
        // A5 (81) sits on the first treble ledger line, B5 (83) past it.
        assert_eq!(lines_for(60), vec![0]);
        assert_eq!(lines_for(62), vec![0]);
        // B3 sits in the space below the middle-C ledger line: no line
        // is drawn for a note that only hangs beneath it.
        assert_eq!(lines_for(59), Vec::<i32>::new());
        assert_eq!(lines_for(81), vec![12]);
        assert_eq!(lines_for(83), vec![12]);
        // E2 (40) is the first line below the bass staff.
        assert_eq!(lines_for(40), vec![-12]);
        assert_eq!(lines_for(41), Vec::<i32>::new());
    }

    #[test]
    fn duration_classes_drive_fill_flags_and_dots() {
        // (length, class, filled, flags, dotted, augmentation dots)
        let table: [(f64, NotationDurationClass, bool, u8, bool, u8); 15] = [
            (4.0, NotationDurationClass::Whole, false, 0, false, 0),
            (3.0, NotationDurationClass::Half, false, 0, true, 1),
            (2.0, NotationDurationClass::Half, false, 0, false, 0),
            // Batch 445: double-dotted (1.75x) paints two dots; the
            // class stays its base class, is_dotted stays single-dot.
            (3.5, NotationDurationClass::Half, false, 0, false, 2),
            (1.75, NotationDurationClass::Quarter, true, 0, false, 2),
            (1.5, NotationDurationClass::Quarter, true, 0, true, 1),
            (1.0, NotationDurationClass::Quarter, true, 0, false, 0),
            (0.875, NotationDurationClass::Eighth, true, 1, false, 2),
            (0.75, NotationDurationClass::Eighth, true, 1, true, 1),
            (0.5, NotationDurationClass::Eighth, true, 1, false, 0),
            (0.375, NotationDurationClass::Sixteenth, true, 2, true, 1),
            (0.25, NotationDurationClass::Sixteenth, true, 2, false, 0),
            (
                0.125,
                NotationDurationClass::ThirtySecond,
                true,
                3,
                false,
                0,
            ),
            (0.0, NotationDurationClass::Quarter, true, 0, false, 0),
            (f64::NAN, NotationDurationClass::Quarter, true, 0, false, 0),
        ];
        for (length, class, filled, flags, dotted, dots) in table {
            assert_eq!(notation_duration_class(length), class, "length {length}");
            assert_eq!(notation_head_filled(length), filled, "length {length}");
            assert_eq!(notation_flag_count(length), flags, "length {length}");
            assert_eq!(notation_is_dotted(length), dotted, "length {length}");
            assert_eq!(notation_augmentation_dots(length), dots, "length {length}");
        }
        assert_eq!(
            notation_duration_class(f64::NAN),
            NotationDurationClass::Quarter,
            "non-finite lengths degrade to a filled, stemmed quarter"
        );
    }

    #[test]
    fn duration_snap_within_join_tolerance_classes_as_the_boundary() {
        // The snap itself, both sides: within tolerance above a
        // boundary snaps down to it, a dotted length is untouched.
        assert_eq!(notation_snapped_length_beats(0.999_992_7), 1.0);
        assert_eq!(notation_snapped_length_beats(1.005), 1.0);
        assert_eq!(notation_snapped_length_beats(1.5), 1.5);
        assert_eq!(notation_snapped_length_beats(0.989), 0.989);

        // (length, class, filled, flags, dotted)
        let table: [(f64, NotationDurationClass, bool, u8, bool); 24] = [
            // Within tolerance below a threshold: counts as that class
            // (the audit case first: 22677 samples at 127 BPM/48 kHz).
            (0.999_992_7, NotationDurationClass::Quarter, true, 0, false),
            (1.999_985_4, NotationDurationClass::Half, false, 0, false),
            (3.999_999, NotationDurationClass::Whole, false, 0, false),
            (0.499_999, NotationDurationClass::Eighth, true, 1, false),
            (0.249_999, NotationDurationClass::Sixteenth, true, 2, false),
            (0.99, NotationDurationClass::Quarter, true, 0, false),
            // Within tolerance above a threshold: stays that class,
            // snapped to the boundary, so never also dotted.
            (4.005, NotationDurationClass::Whole, false, 0, false),
            (2.005, NotationDurationClass::Half, false, 0, false),
            (1.005, NotationDurationClass::Quarter, true, 0, false),
            (0.505, NotationDurationClass::Eighth, true, 1, false),
            (0.255, NotationDurationClass::Sixteenth, true, 2, false),
            // Just outside tolerance below: unchanged (shorter class).
            (3.989, NotationDurationClass::Half, false, 0, false),
            (1.989, NotationDurationClass::Quarter, true, 0, false),
            (0.989, NotationDurationClass::Eighth, true, 1, false),
            (0.489, NotationDurationClass::Sixteenth, true, 2, false),
            (0.239, NotationDurationClass::ThirtySecond, true, 3, false),
            // Just outside tolerance above: unchanged class, not dotted.
            (2.011, NotationDurationClass::Half, false, 0, false),
            (1.011, NotationDurationClass::Quarter, true, 0, false),
            // Dotted lengths (1.5x base, incl. sloppy/near ones) are far
            // from every boundary: still dotted, never snapped up.
            (6.0, NotationDurationClass::Whole, false, 0, true),
            (1.5, NotationDurationClass::Quarter, true, 0, true),
            (0.75, NotationDurationClass::Eighth, true, 1, true),
            (0.375, NotationDurationClass::Sixteenth, true, 2, true),
            (0.1875, NotationDurationClass::ThirtySecond, true, 3, true),
            (1.499_99, NotationDurationClass::Quarter, true, 0, true),
        ];
        for (length, class, filled, flags, dotted) in table {
            assert_eq!(notation_duration_class(length), class, "length {length}");
            assert_eq!(notation_head_filled(length), filled, "length {length}");
            assert_eq!(notation_flag_count(length), flags, "length {length}");
            assert_eq!(notation_is_dotted(length), dotted, "length {length}");
        }
        // Degenerate lengths keep the shipped degrade through the snap.
        assert!(notation_head_filled(f64::NAN));
        assert_eq!(notation_flag_count(f64::NAN), 0);
        assert!(!notation_is_dotted(f64::NAN));
    }

    #[test]
    fn beam_groups_join_consecutive_same_staff_notes_and_break_cleanly() {
        let notes = vec![
            render_test_note(64, 0.0, 0.5),   // 0 E4 eighth
            render_test_note(65, 0.5, 0.5),   // 1 F4 eighth
            render_test_note(67, 1.0, 0.5),   // 2 G4 eighth -> group [0,1,2]
            render_test_note(69, 2.0, 1.0),   // 3 A4 quarter breaks the run
            render_test_note(71, 3.5, 0.5),   // 4 B4 eighth, barline at 4 breaks
            render_test_note(72, 4.0, 0.25),  // 5 C5 sixteenth after the bar
            render_test_note(74, 4.25, 0.25), // 6 D5 sixteenth -> group [5,6]
            render_test_note(76, 5.0, 0.5),   // 7 E5 eighth after a gap: alone
            render_test_note(72, 8.0, 0.5),   // 8 C5 chord tone (same onset)
            render_test_note(76, 8.0, 0.5),   // 9 E5 chord tone: both flagged
            render_test_note(77, 8.5, 0.5),   // 10 F5 eighth after the chord: alone
            render_test_note(40, 0.0, 0.5),   // 11 E2 bass eighth: own staff
        ];
        let groups = notation_beam_groups(&notes, &[0.0, 4.0, 8.0], &[]);
        assert_eq!(
            groups,
            vec![vec![0, 1, 2], vec![5, 6], vec![9, 8, 10]],
            "batch 450: the beat-8 chord beams with its neighbor as \
             one event (tones 9+8 in onset/steps-desc order + F5); \
             the bass eighth stays on its own staff and does not \
             break the treble run"
        );
        // Fractional onset slop from the samples round trip still joins.
        let sloppy = vec![
            render_test_note(64, 0.0, 0.499_999),
            render_test_note(65, 2.0, 0.5),
        ];
        assert!(
            notation_beam_groups(&sloppy, &[], &[]).is_empty(),
            "a real gap (1.5 beats) must not beam"
        );
        let abutting_sloppy = vec![
            render_test_note(64, 0.0, 0.499_999),
            render_test_note(65, 0.5, 0.5),
        ];
        assert_eq!(
            notation_beam_groups(&abutting_sloppy, &[], &[]),
            vec![vec![0, 1]],
            "sub-tolerance abutment joins"
        );
    }

    #[test]
    fn voices_force_stem_direction_and_never_mix() {
        // Batch 453: forced table + single-voice byte-identical rule.
        assert_eq!(notation_voice_forces_stem_up(0), None);
        assert_eq!(notation_voice_forces_stem_up(1), Some(false));
        assert_eq!(notation_voice_forces_stem_up(2), Some(true));
        assert_eq!(notation_voice_forces_stem_up(3), Some(false));
        assert_eq!(notation_voice_forces_stem_up(9), None);

        // Two voices on one staff, interleaved onsets: voice 1 stems
        // by the middle-line rule (E4 below -> up), voice 2 always
        // down, voice 3 always up — and no beam group mixes voices.
        let mut v = |pitch: u8, beat: f64, voice: u8| {
            let mut n = render_test_note(pitch, beat, 0.5);
            n.voice = voice;
            n
        };
        let notes = vec![
            v(64, 0.0, 0), // E4 v1
            v(67, 0.0, 1), // G4 v2 (same onset, different voice)
            v(65, 0.5, 0), // F4 v1
            v(69, 0.5, 1), // A4 v2
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        assert_eq!(groups.len(), 2, "one beam group per voice: {groups:?}");
        assert!(groups.iter().all(|g| {
            let voices: std::collections::HashSet<u8> = g.iter().map(|&i| notes[i].voice).collect();
            voices.len() == 1
        }));
        // Voice 1: middle-line rule (E4/F4 below B4 -> up).
        assert!(layout[0].stem_up && layout[2].stem_up);
        // Voice 2: forced down regardless of pitch.
        assert!(!layout[1].stem_up && !layout[3].stem_up);
        // Different voices at one onset do NOT chord-share a stem.
        assert_eq!(layout[0].chord_stem_shared, None);
        assert_eq!(layout[1].chord_stem_shared, None);
        // Voice 3 forces up even high on the staff.
        let high = vec![v(84, 0.0, 2)];
        let (high_layout, _) = notation_layout_notes(&high, &[], &[]);
        assert!(high_layout[0].stem_up, "voice 3 (stored 2) stems up");
        // Voice 4 forces down even low on the staff.
        let low = vec![v(52, 0.0, 3)];
        let (low_layout, _) = notation_layout_notes(&low, &[], &[]);
        assert!(!low_layout[0].stem_up, "voice 4 (stored 3) stems down");
    }

    #[test]
    fn chord_beaming_shares_one_stem_per_event() {
        // Batch 450: chord tones beam as events sharing one stem.
        // E4+G4 chord (beat 0) + A4 (beat 0.5) + B4 (beat 1.0), all
        // eighths: one group, one stem per event, flags only on the
        // unbeamed remainder (none here).
        let notes = vec![
            render_test_note(64, 0.0, 0.5), // 0 E4 chord tone
            render_test_note(67, 0.0, 0.5), // 1 G4 chord tone
            render_test_note(69, 0.5, 0.5), // 2 A4
            render_test_note(71, 1.0, 0.5), // 3 B4
        ];
        let groups = notation_beam_groups(&notes, &[], &[]);
        // Chord tones ride in onset order (steps descending within
        // the onset: G4 before E4), matching the shipped ordering.
        assert_eq!(groups, vec![vec![1, 0, 2, 3]]);
        let (layout, _) = notation_layout_notes(&notes, &[], &[]);
        assert!(layout.iter().all(|n| n.beamed));
        // Exactly one stem owner per event: the chord owner is the
        // tone farthest from the treble middle line (step 6 = B4):
        // E4 (step 2, dist 4) vs G4 (step 4, dist 2) -> E4 owns.
        assert_eq!(layout[0].chord_stem_shared, None, "E4 owns the chord stem");
        assert_eq!(layout[1].chord_stem_shared, Some(0), "G4 shares E4's stem");
        assert_eq!(layout[2].chord_stem_shared, None);
        assert_eq!(layout[3].chord_stem_shared, None);
        // Shared stem geometry: one stem_x/tip for the whole event.
        assert_eq!(layout[1].stem_x, layout[0].stem_x);
        assert_eq!(layout[1].stem_tip_y, layout[0].stem_tip_y);
        // Beam quads: primary spans owner stems only — the chord
        // contributes ONE x position, not two.
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 1, "eighth run: primary only");
        assert_eq!(quads[0].points[0].0, layout[0].stem_x);
        assert_eq!(quads[0].points[1].0, layout[3].stem_x);

        // Mixed-length chord never beams: E4 eighth + G4 quarter at
        // the same onset stays flagged (two stems, both flagged).
        let mixed = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.0, 1.0),
            render_test_note(69, 1.0, 0.5),
        ];
        assert!(notation_beam_groups(&mixed, &[], &[]).is_empty());
        let (mixed_layout, _) = notation_layout_notes(&mixed, &[], &[]);
        // Unbeamed mixed chord still shares one stem (owner E4 by
        // distance), G4 flagged with no stem line of its own.
        assert_eq!(mixed_layout[1].chord_stem_shared, Some(0));

        // Unbeamed equal-length chord: one stem, flagged on owner.
        let pair = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.0, 0.5),
        ];
        let (pair_layout, pair_groups) = notation_layout_notes(&pair, &[], &[]);
        assert!(pair_groups.is_empty());
        assert_eq!(pair_layout[1].chord_stem_shared, Some(0));
        assert!(!pair_layout[0].beamed && !pair_layout[1].beamed);
    }

    #[test]
    fn tuplet_lengths_resolve_to_nominal_class_and_label_counts() {
        // Batch 446: triplet eighths (1/3 beat each) read as Eighth
        // class with label 3 and NO augmentation dots; quintuplet
        // eighths (0.4 beat) label 5; binary lengths never label.
        assert_eq!(
            notation_duration_class(1.0 / 3.0),
            NotationDurationClass::Eighth
        );
        assert_eq!(notation_tuplet_label_for(1.0 / 3.0), Some(3));
        assert_eq!(notation_augmentation_dots(1.0 / 3.0), 0);
        assert!(!notation_is_tuplet_length(0.5));
        assert_eq!(notation_tuplet_label_for(0.4), Some(5));
        assert_eq!(notation_duration_class(0.4), NotationDurationClass::Eighth);
        // Sextuplet sixteenths: 4/6 of 0.25 = 1/6 beat. The length is
        // ambiguous (also triplet sixteenths at the next base), so
        // candidates carry both counts and the RUN resolves it (see
        // the detection test); the length-only helper picks the
        // smallest count (3), matching notation_tuplet_nominal.
        assert_eq!(
            notation_tuplet_candidates(1.0 / 6.0),
            vec![
                (NotationDurationClass::Sixteenth, 3),
                (NotationDurationClass::Sixteenth, 6),
            ]
        );
        assert_eq!(notation_tuplet_label_for(1.0 / 6.0), Some(3));
        assert_eq!(
            notation_duration_class(1.0 / 6.0),
            NotationDurationClass::Sixteenth
        );
        // Triplet quarters (2/3 beat) label 3 as Quarter class.
        assert_eq!(notation_tuplet_label_for(2.0 / 3.0), Some(3));
        assert_eq!(
            notation_duration_class(2.0 / 3.0),
            NotationDurationClass::Quarter
        );
        // Ordinary dotted/binary lengths are not tuplets.
        assert_eq!(notation_tuplet_label_for(1.5), None);
        assert_eq!(notation_tuplet_label_for(0.75), None);
        assert_eq!(notation_tuplet_label_for(1.0), None);
    }

    #[test]
    fn tuplet_detection_requires_exact_abutting_equal_runs() {
        // Triplet eighths abutting: exactly one label on the first.
        let triplet = vec![
            render_test_note(64, 0.0, 1.0 / 3.0),
            render_test_note(65, 1.0 / 3.0, 1.0 / 3.0),
            render_test_note(67, 2.0 / 3.0, 1.0 / 3.0),
        ];
        let found = notation_tuplets(&triplet, &[], &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[&0].label, 3);
        // Batch 601: mixed-length triplet (quarter + eighth in
        // the time of a dotted quarter) labels 3 on the first.
        let mixed = vec![
            render_test_note(64, 0.0, 2.0 / 3.0),
            render_test_note(65, 2.0 / 3.0, 1.0 / 3.0),
        ];
        let found_mixed = notation_tuplets(&mixed, &[], &[]);
        assert_eq!(found_mixed.len(), 1, "mixed triplet: {found_mixed:?}");
        assert_eq!(found_mixed[&0].label, 3);
        assert_eq!(found_mixed[&0].members, vec![0, 1]);
        // Plain binary figures never label.
        let binary = vec![
            render_test_note(64, 0.0, 0.75),
            render_test_note(65, 0.75, 0.25),
            render_test_note(67, 1.0, 0.5),
            render_test_note(69, 1.5, 0.5),
        ];
        assert!(
            notation_tuplets(&binary, &[], &[]).is_empty(),
            "dotted-eighth + sixteenth + eighths stay binary"
        );
        // Two triplet eighths only: no label (run too short).
        let short = vec![
            render_test_note(64, 0.0, 1.0 / 3.0),
            render_test_note(65, 1.0 / 3.0, 1.0 / 3.0),
        ];
        assert!(notation_tuplets(&short, &[], &[]).is_empty());
        // Four triplet-length eighths: the first THREE form the
        // tuplet (a run longer than the count labels its head
        // group — the 4th note is simply the next event).
        let four = vec![
            render_test_note(64, 0.0, 1.0 / 3.0),
            render_test_note(65, 1.0 / 3.0, 1.0 / 3.0),
            render_test_note(67, 2.0 / 3.0, 1.0 / 3.0),
            render_test_note(69, 1.0, 1.0 / 3.0),
        ];
        let found_four = notation_tuplets(&four, &[], &[]);
        assert_eq!(found_four.len(), 1);
        assert_eq!(found_four[&0].label, 3);
        // A gap breaks the run.
        let gapped = vec![
            render_test_note(64, 0.0, 1.0 / 3.0),
            render_test_note(65, 0.5, 1.0 / 3.0),
            render_test_note(67, 2.0 / 3.0, 1.0 / 3.0),
        ];
        assert!(notation_tuplets(&gapped, &[], &[]).is_empty());
        // Barline inside the run breaks it.
        let barred = vec![
            render_test_note(64, 3.5, 1.0 / 3.0),
            render_test_note(65, 3.5 + 1.0 / 3.0, 1.0 / 3.0),
            render_test_note(67, 3.5 + 2.0 / 3.0, 1.0 / 3.0),
        ];
        assert!(
            notation_tuplets(&barred, &[4.0], &[]).is_empty(),
            "barline inside a tuplet run must not label"
        );
        // Quintuplet: five 0.4-beat eighths abutting.
        let quint = (0..5)
            .map(|i| render_test_note(64 + i as u8, f64::from(i) * 0.4, 0.4))
            .collect::<Vec<_>>();
        let found = notation_tuplets(&quint, &[], &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[&0].label, 5);
        // Ambiguous 1/6-beat members: a 3-run labels 3, a 6-run
        // labels 3 on the first three (smallest satisfiable count —
        // six in a row reads as two triplets, never one sextuplet,
        // under this painter's rule).
        let amb3 = (0..3)
            .map(|i| render_test_note(64 + i as u8, f64::from(i) / 6.0, 1.0 / 6.0))
            .collect::<Vec<_>>();
        let found = notation_tuplets(&amb3, &[], &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[&0].label, 3);
        let amb6 = (0..6)
            .map(|i| render_test_note(64 + i as u8, f64::from(i) / 6.0, 1.0 / 6.0))
            .collect::<Vec<_>>();
        let found6 = notation_tuplets(&amb6, &[], &[]);
        assert_eq!(
            found6[&0].label, 3,
            "six in a row still labels the first triplet"
        );

        // Layout carries the digit on the first member only.
        let (layout, _) = notation_layout_notes(&triplet, &[], &[]);
        assert_eq!(layout[0].tuplet_label, Some(3));
        assert_eq!(layout[1].tuplet_label, None);
        assert_eq!(layout[2].tuplet_label, None);
    }

    #[test]
    fn lyric_paint_normalization_and_row_offsets() {
        // Batch 449: printable-lyric normalization + staff-row offsets.
        assert_eq!(notation_lyric_for_paint("la"), Some("la".to_owned()));
        assert_eq!(
            notation_lyric_for_paint("  hello world  "),
            Some("hello world".to_owned())
        );
        assert_eq!(notation_lyric_for_paint(""), None);
        assert_eq!(notation_lyric_for_paint("   \n\t  "), None);
        assert_eq!(notation_lyric_for_paint("bad\0lyric"), None);
        assert_eq!(notation_lyric_for_paint("line\nbreak"), None);
        // Interior spaces survive.
        assert_eq!(notation_lyric_for_paint("a b"), Some("a b".to_owned()));

        let geometry = test_geometry();
        // Treble: lyric row is a fixed gap below the treble bottom
        // line, independent of which treble step the note sits on.
        let treble_row = geometry.y_for_steps(6) + notation_lyric_offset_y(&geometry, 6);
        assert_eq!(
            treble_row,
            geometry.treble_bottom() + NOTATION_LYRIC_GAP_BELOW_STAFF
        );
        for steps in [2, 6, 10, 14] {
            let y = geometry.y_for_steps(steps) + notation_lyric_offset_y(&geometry, steps);
            assert_eq!(y, treble_row, "treble step {steps} shares the lyric row");
        }
        // Bass: fixed gap below the bass staff.
        let bass_row = geometry.y_for_steps(-6) + notation_lyric_offset_y(&geometry, -6);
        assert_eq!(
            bass_row,
            geometry.bass_top + 4.0 * geometry.line_w + NOTATION_LYRIC_GAP_BELOW_STAFF
        );
        for steps in [-10, -6, -2] {
            let y = geometry.y_for_steps(steps) + notation_lyric_offset_y(&geometry, steps);
            assert_eq!(y, bass_row, "bass step {steps} shares the lyric row");
        }
    }

    #[test]
    fn lyric_rides_layout_and_export_png() {
        // Batch 449: lyric text flows Render -> Layout unchanged,
        // and a note carrying one exports a real raster (the empty
        // staff-paper byte floor alone cannot prove the glyphs drew;
        // compare against the same note without a lyric).
        let mut with_lyric = render_test_note(64, 4.0, 1.0);
        with_lyric.lyric = Some("hello".to_owned());
        let plain = render_test_note(64, 4.0, 1.0);
        let (layout, _) = notation_layout_notes(&[with_lyric, plain], &[], &[]);
        assert_eq!(layout[0].lyric.as_deref(), Some("hello"));
        assert_eq!(layout[1].lyric, None);

        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (lyric, beat) in [("hello", 4.0f64), ("", 6.0f64)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 1.0);
            core.set_midi_note(track, 64, 100, start, end - start);
            if !lyric.is_empty() {
                assert!(
                    core.set_midi_note_lyric(track, 64, 100, start, end - start, lyric),
                    "lyric must land on the authoring contract"
                );
            }
        }
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        // The exported score must differ from the same score with no
        // lyrics (proves the glyphs actually drew, not just bytes).
        let dir = std::env::temp_dir().join(format!(
            "hirari-lyric-png-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let with_path = dir.join("with.png");
        match app.export_score_png(&with_path) {
            Ok(()) => {
                let with_bytes = std::fs::read(&with_path).unwrap();
                assert!(with_bytes.len() > 5_000, "score raster must be substantive");
                let s4 = core.beats_to_samples(4.0);
                let e4 = core.beats_to_samples(5.0);
                assert!(core.set_midi_note_lyric(track, 64, 100, s4, e4 - s4, ""));
                app.refresh_arrange_state(&core);
                let without_path = dir.join("without.png");
                app.export_score_png(&without_path).unwrap();
                let without_bytes = std::fs::read(&without_path).unwrap();
                assert_ne!(
                    with_bytes, without_bytes,
                    "lyric glyphs must change the exported raster"
                );
            }
            Err(error) if error.contains("no wgpu adapter") => {
                eprintln!("lyric PNG proof skipped: {error}");
            }
            Err(error) => panic!("score PNG export failed: {error}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn beam_layout_slants_tips_and_emits_secondary_quads() {
        // Up-stem sixteenths E4-G4-B4 ascending: tips follow the
        // head-height slope (batch 444) — the farthest (last, highest)
        // head keeps the full nominal stem, earlier tips ride the
        // slanted line. E4 is the first note here, so tip[0] is
        // REcomputed: the anchor is the minimum tip over the group.
        let notes = vec![
            render_test_note(64, 0.0, 0.25),
            render_test_note(67, 0.25, 0.25),
            render_test_note(71, 0.5, 0.25),
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        assert!(layout.iter().all(|note| note.beamed && note.stem_up));
        let tip = layout[0].stem_tip_y;
        // Ascending heads -> tips descend toward the heads' end:
        // last tip strictly above (smaller y than) first tip.
        assert!(
            layout[2].stem_tip_y < tip,
            "ascending run must slant: first {} last {}",
            tip,
            layout[2].stem_tip_y
        );
        assert!(
            layout.iter().all(|note| note.stem_x > note.x),
            "up-stems ride the head's right edge"
        );
        // Farthest head (minimum tip y for up-stems; here the last
        // note) sits exactly one nominal stem from its head.
        let min_tip = layout
            .iter()
            .map(|n| n.stem_tip_y)
            .fold(f64::INFINITY, f64::min);
        let farthest_head_y = notes
            .iter()
            .map(|note| note.y)
            .fold(f64::INFINITY, f64::min);
        assert_eq!(min_tip, farthest_head_y - NOTATION_STEM_LENGTH);
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 2, "primary + one secondary across the run");
        assert_eq!(quads[0].points[0], (layout[0].stem_x, tip));
        // Slanted (batch 444): the far edge follows the LAST tip, not
        // the first — each end keeps thickness toward the heads.
        assert_eq!(
            quads[0].points[2].1,
            layout[2].stem_tip_y + NOTATION_BEAM_THICKNESS
        );
        assert_eq!(quads[1].points[0].1, tip + NOTATION_BEAM_SECONDARY_OFFSET);
        assert_eq!(
            quads[1].points[1].1,
            layout[2].stem_tip_y + NOTATION_BEAM_SECONDARY_OFFSET,
            "secondary runs parallel to the slanted primary"
        );

        // Down-stem group above the middle line: tips below the heads.
        let high = vec![
            render_test_note(72, 0.0, 0.25),
            render_test_note(76, 0.25, 0.25),
            render_test_note(79, 0.5, 0.25),
        ];
        let (layout, groups) = notation_layout_notes(&high, &[], &[]);
        assert!(layout.iter().all(|note| note.beamed && !note.stem_up));
        assert!(layout.iter().all(|note| note.stem_x < note.x));
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 2);
        assert_eq!(
            quads[0].points[0].1, layout[0].stem_tip_y,
            "down-stem primary tip edge sits at the (slanted) first tip"
        );

        // Mixed eighth-sixteenth-eighth: the isolated sixteenth leaves
        // a secondary stub toward the next stem.
        let mixed = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.5, 0.25),
            render_test_note(69, 0.75, 0.5),
        ];
        let (layout, groups) = notation_layout_notes(&mixed, &[], &[]);
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 2, "primary + stub");
        let stub = quads[1];
        assert_eq!(stub.points[0].0, layout[1].stem_x);
        assert!(
            (stub.points[1].0 - stub.points[0].0 - NOTATION_BEAM_STUB_WIDTH).abs() < 1.0e-9,
            "stub reaches toward the next stem"
        );
    }

    #[test]
    fn ties_join_only_abutting_same_pitch_notes() {
        let notes = vec![
            render_test_note(60, 0.0, 2.0),  // 0 C4 half
            render_test_note(60, 2.0, 2.0),  // 1 C4 half: ties from 0
            render_test_note(62, 4.0, 1.0),  // 2 D4 quarter
            render_test_note(64, 5.0, 1.0),  // 3 E4: abuts 2, different pitch
            render_test_note(67, 6.0, 1.0),  // 4 G4 quarter
            render_test_note(67, 8.0, 1.0),  // 5 G4 after a gap: no tie
            render_test_note(69, 9.0, 2.0),  // 6 A4 half
            render_test_note(69, 10.0, 1.0), // 7 A4 inside 6's span: overlap
            render_test_note(72, 12.0, 1.0), // 8 C5 quarter (down-stem)
            render_test_note(72, 13.0, 1.0), // 9 C5: ties from 8
        ];
        let (layout, _) = notation_layout_notes(&notes, &[], &[]);
        let ties = notation_ties(&layout);
        assert_eq!(
            ties.iter()
                .map(|tie| (tie.from, tie.to))
                .collect::<Vec<_>>(),
            vec![(0, 1), (8, 9)]
        );
        // Stem-up C4 ties bow below the heads; down-stem C5 above.
        assert!(ties[0].control.1 > layout[0].y, "up-stem tie bows down");
        assert!(ties[1].control.1 < layout[8].y, "down-stem tie bows up");
        assert!(ties[0].end.0 > ties[0].start.0);
        assert_eq!(ties[0].start.0, layout[0].x + NOTATION_HEAD_RADIUS + 1.0);
        assert_eq!(ties[0].end.0, layout[1].x - NOTATION_HEAD_RADIUS - 1.0);
    }

    #[test]
    fn beam_slope_clamps_and_clip_interpolates_edges() {
        // Batch 444: a steep ascending run clamps its beam slope to
        // NOTATION_BEAM_MAX_SLOPE (tips still anchor the farthest
        // head at one nominal stem), and paint clipping a slanted
        // quad interpolates y at the clip edges.
        let steep = vec![
            render_test_note(64, 0.0, 0.25),
            render_test_note(76, 0.25, 0.25),
            render_test_note(88, 0.5, 0.25),
        ];
        let (layout, groups) = notation_layout_notes(&steep, &[], &[]);
        assert_eq!(groups.len(), 1);
        let rise = layout[2].stem_tip_y - layout[0].stem_tip_y;
        let run = layout[2].stem_x - layout[0].stem_x;
        assert!(run > 0.0);
        assert!(
            (rise / run).abs() <= NOTATION_BEAM_MAX_SLOPE + 1.0e-9,
            "beam slope {} must clamp to {}",
            rise / run,
            NOTATION_BEAM_MAX_SLOPE
        );
        // The farthest head keeps the nominal stem. This run stems
        // DOWN (measured ups=[false,false,false]: the notes sit above
        // the middle line), so the anchor is the MAXIMUM tip ==
        // lowest head + stem length.
        let max_tip = layout
            .iter()
            .map(|n| n.stem_tip_y)
            .fold(f64::NEG_INFINITY, f64::max);
        let lowest_head_y = steep.iter().map(|n| n.y).fold(f64::NEG_INFINITY, f64::max);
        assert_eq!(max_tip, lowest_head_y + NOTATION_STEM_LENGTH);
        // Clip a slanted primary mid-span: edges interpolate.
        let quads = notation_beam_quads(&layout, &groups);
        let quad = quads[0];
        let mid_x = (quad.points[0].0 + quad.points[1].0) / 2.0;
        let clipped = notation_clip_beam_quad_to_x_range(&quad, mid_x, quad.points[1].0 + 10.0)
            .expect("clip keeps right half");
        let expected_top = (quad.points[0].1 + quad.points[1].1) / 2.0;
        assert!(
            (clipped.points[0].1 - expected_top).abs() < 1.0e-9,
            "clip top edge must interpolate: got {} want {}",
            clipped.points[0].1,
            expected_top
        );
        assert_eq!(clipped.points[1], quad.points[1]);
    }

    #[test]
    fn tertiary_beams_complete_32nd_runs_and_stub_isolated_32nds() {
        // A pure 32nd run of four reads as three beams: primary at the
        // tips, secondary a further offset toward the heads, tertiary a
        // further NOTATION_BEAM_TERTIARY_OFFSET (4px) below secondary.
        let notes = vec![
            render_test_note(64, 0.0, 0.125),
            render_test_note(67, 0.125, 0.125),
            render_test_note(69, 0.25, 0.125),
            render_test_note(71, 0.375, 0.125),
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        assert_eq!(groups, vec![vec![0, 1, 2, 3]]);
        assert!(layout.iter().all(|note| note.beamed && note.stem_up));
        let tip = layout[0].stem_tip_y;
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(
            quads.len(),
            3,
            "32nd run of 4 -> primary+secondary+tertiary"
        );
        assert_eq!(quads[0].points[0], (layout[0].stem_x, tip));
        assert_eq!(quads[0].points[1].0, layout[3].stem_x);
        assert_eq!(
            quads[0].points[1].1, layout[3].stem_tip_y,
            "slanted primary reaches the last tip at the far end"
        );
        assert_eq!(
            quads[1].points[0].1,
            tip + NOTATION_BEAM_SECONDARY_OFFSET,
            "secondary sits toward the heads from the primary"
        );
        assert_eq!(quads[1].points[0].0, layout[0].stem_x);
        assert_eq!(quads[1].points[1].0, layout[3].stem_x);
        assert_eq!(
            quads[2].points[0].1,
            tip + NOTATION_BEAM_SECONDARY_OFFSET + NOTATION_BEAM_TERTIARY_OFFSET,
            "tertiary sits 4px below (toward the heads from) secondary"
        );
        // Tertiary far edge: last tip + tertiary offset + thickness
        // (points[2] is the head-side corner at the FAR end).
        assert_eq!(
            quads[2].points[2].1,
            layout[3].stem_tip_y
                + NOTATION_BEAM_SECONDARY_OFFSET
                + NOTATION_BEAM_TERTIARY_OFFSET
                + NOTATION_BEAM_THICKNESS
        );

        // Down-stem runs mirror the tertiary offset upward.
        let high = vec![
            render_test_note(72, 0.0, 0.125),
            render_test_note(74, 0.125, 0.125),
            render_test_note(76, 0.25, 0.125),
            render_test_note(77, 0.375, 0.125),
        ];
        let (layout, groups) = notation_layout_notes(&high, &[], &[]);
        assert!(layout.iter().all(|note| note.beamed && !note.stem_up));
        let tip = layout[0].stem_tip_y;
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 3);
        // Down-stem far edge: last tip - tertiary offsets - thickness.
        assert_eq!(
            quads[2].points[2].1,
            layout[3].stem_tip_y
                - NOTATION_BEAM_SECONDARY_OFFSET
                - NOTATION_BEAM_TERTIARY_OFFSET
                - NOTATION_BEAM_THICKNESS,
            "down-stem tertiary mirrors toward the heads"
        );

        // Mixed 16ths then 32nds: secondary spans all four, tertiary
        // spans only the 32nd sub-run.
        let mixed_len = vec![
            render_test_note(64, 0.0, 0.25),
            render_test_note(65, 0.25, 0.25),
            render_test_note(67, 0.5, 0.125),
            render_test_note(69, 0.625, 0.125),
        ];
        let (layout, groups) = notation_layout_notes(&mixed_len, &[], &[]);
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(
            quads.len(),
            3,
            "primary + secondary(full) + tertiary(32nds)"
        );
        assert_eq!(quads[1].points[1].0, layout[3].stem_x);
        assert_eq!(quads[2].points[0].0, layout[2].stem_x);
        assert_eq!(quads[2].points[1].0, layout[3].stem_x);

        // Isolated 32nd between eighths: secondary stub and tertiary
        // stub at the same x span, toward the next stem.
        let isolated = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.5, 0.125),
            render_test_note(69, 0.625, 0.5),
        ];
        let (layout, groups) = notation_layout_notes(&isolated, &[], &[]);
        let tip = layout[0].stem_tip_y;
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 3, "primary + secondary stub + tertiary stub");
        for (level, quad) in quads[1..].iter().enumerate() {
            assert_eq!(quad.points[0].0, layout[1].stem_x, "stub level {level}");
            assert!(
                (quad.points[1].0 - quad.points[0].0 - NOTATION_BEAM_STUB_WIDTH).abs() < 1.0e-9,
                "stub level {level} reaches toward the next stem"
            );
        }
        // Slanted (batch 444): the stub's left edge interpolates the
        // level line at the STEM x, not the flat tip+offset.
        let first_stem_x = layout[groups[0][0]].stem_x;
        let last_stem_x = layout[*groups[0].last().unwrap()].stem_x;
        let stub_y = |offset: f64| {
            notation_beam_tip_y_at(
                layout[1].stem_x,
                first_stem_x,
                layout[0].stem_tip_y + offset,
                layout[2].stem_tip_y + offset,
                last_stem_x,
            )
        };
        assert_eq!(quads[1].points[0].1, stub_y(NOTATION_BEAM_SECONDARY_OFFSET));
        assert_eq!(
            quads[2].points[0].1,
            stub_y(NOTATION_BEAM_SECONDARY_OFFSET + NOTATION_BEAM_TERTIARY_OFFSET)
        );

        // Run-final isolated 32nd: both stubs reach back toward the
        // previous stem.
        let run_final = vec![
            render_test_note(64, 0.0, 0.5),
            render_test_note(67, 0.5, 0.5),
            render_test_note(69, 1.0, 0.125),
        ];
        let (layout, groups) = notation_layout_notes(&run_final, &[], &[]);
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(quads.len(), 3);
        assert_eq!(quads[1].points[1].0, layout[2].stem_x);
        assert_eq!(quads[2].points[1].0, layout[2].stem_x);
        assert_eq!(
            quads[2].points[0].0,
            layout[2].stem_x - NOTATION_BEAM_STUB_WIDTH
        );
    }

    #[test]
    fn window_crossing_grouping_uses_the_full_list_and_clips_paint_only() {
        // Window [2, 4) at 10px/beat on a 640px canvas at the origin:
        // beat 2 -> x 0, beat 4 -> x 20. A treble eighth run crosses
        // both edges; its pre-window low notes decide the group
        // direction/tips, so a truncated in-window layout would stem it
        // down while the full-list layout stems it up.
        let geometry = test_geometry().with_window_start(2.0);
        let at = |pitch: u8, start_beat: f64, length_beats: f64| {
            let spelling = notation_note_spelling(pitch, KeySignatureContract::default());
            NotationRenderNote {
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
                velocity: 90,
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
            }
        };
        let notes = vec![
            at(64, 0.0, 0.5), // 0 E4 pre-window
            at(64, 0.5, 0.5), // 1 E4 pre-window
            at(67, 1.0, 0.5), // 2 G4 pre-window
            at(67, 1.5, 0.5), // 3 G4 pre-window (ends exactly at 2)
            at(72, 2.0, 0.5), // 4 C5 in-window
            at(74, 2.5, 0.5), // 5 D5 in-window
            at(76, 3.0, 0.5), // 6 E5 in-window
            at(77, 3.5, 0.5), // 7 F5 in-window (ends exactly at 4)
            at(64, 4.0, 0.5), // 8 E4 at the right edge: subdivision singleton (batch 538)
            at(48, 0.0, 0.5), // 9 C3: tie pair entirely left of the window
            at(48, 0.5, 0.5), // 10 C3
            at(60, 1.5, 0.5), // 11 C4: ties into the window
            at(60, 2.0, 1.0), // 12 C4 in-window
            at(60, 3.0, 1.0), // 13 C4 in-window
        ];
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        // Batch 538: the run subdivides at the half-bar boundary
        // (beat 2) even though it crosses both window edges.
        assert!(
            groups.contains(&vec![0, 1, 2, 3]) && groups.contains(&vec![4, 5, 6, 7]),
            "the crossing run groups per subdivision over the full list: {groups:?}"
        );
        assert!(
            layout[0].beamed && layout[7].beamed && !layout[8].beamed,
            "pre-window members group; the right-edge singleton does not"
        );
        assert!(
            layout[0..=3].iter().all(|note| note.beamed && note.stem_up),
            "low pre-window cell stems up"
        );
        assert!(
            layout[4..=7]
                .iter()
                .all(|note| note.beamed && !note.stem_up),
            "high in-window cell stems down on its own"
        );
        assert!(
            layout[0].x < geometry.x0,
            "pre-window heads sit offscreen-left by the window geometry"
        );

        // The truncated in-window subset stems its cell the same
        // way (batch 538 subdivision aligns the two contexts).
        let (truncated, _) = notation_layout_notes(&notes[4..=8], &[], &[]);
        assert!(
            truncated[..4].iter().all(|note| !note.stem_up),
            "in-window cell stems down either way"
        );
        assert_eq!(layout[4].stem_tip_y, truncated[0].stem_tip_y);

        // Paint clipping: each subdivision cell's primary beam,
        // cut flush to the window's canvas x-range on both edges.
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(
            quads.len(),
            3,
            "two treble subdivision cells + bass pair: primary only each"
        );
        let tip = layout[0].stem_tip_y;
        assert_eq!(quads[0].points[0], (layout[0].stem_x, tip));
        assert!(quads[0].points[0].0 < geometry.x0);
        assert_eq!(quads[1].points[0], (layout[4].stem_x, layout[4].stem_tip_y));
        let clipped = notation_clip_beam_quads_to_x_range(
            &quads,
            geometry.x_for_beat(2.0),
            geometry.x_for_beat(4.0),
        );
        assert_eq!(clipped.len(), 1);
        // The cell quad starts left of the clip edge, so its
        // first point is the edge-clamped interpolation.
        assert_eq!(clipped[0].points[0].0, geometry.x_for_beat(2.0));
        assert_eq!(clipped[0].points[1].0, layout[7].stem_x);
        assert_eq!(
            clipped[0].points[2].1,
            layout[7].stem_tip_y - NOTATION_BEAM_THICKNESS
        );
        assert!(
            notation_clip_beam_quads_to_x_range(&quads, 1_000.0, 1_100.0).is_empty(),
            "a beam entirely outside the range clips away"
        );

        // Ties: computed over the full list, painted when the curve
        // intersects the window x-range.
        let ties = notation_ties(&layout);
        assert!(
            ties.iter().any(|tie| (tie.from, tie.to) == (9, 10)),
            "the left-edge tie pair exists in the full-list computation"
        );
        let visible_ties =
            notation_ties_in_x_range(&ties, geometry.x_for_beat(2.0), geometry.x_for_beat(4.0));
        assert_eq!(
            visible_ties
                .iter()
                .map(|tie| (tie.from, tie.to))
                .collect::<Vec<_>>(),
            vec![(11, 12), (12, 13)],
            "only ties intersecting the window paint"
        );

        // Declared head semantics: half-open interval intersection,
        // degenerate lengths keep the legacy start-in-window test.
        let (ws, we) = (2.0, 4.0);
        assert!(
            notation_note_intersects_window(1.5, 1.0, ws, we),
            "sounds into window"
        );
        assert!(
            !notation_note_intersects_window(1.0, 0.5, ws, we),
            "ends before"
        );
        assert!(
            !notation_note_intersects_window(1.5, 0.5, ws, we),
            "ends exactly at start"
        );
        assert!(
            notation_note_intersects_window(2.0, 0.5, ws, we),
            "starts at left edge"
        );
        assert!(
            notation_note_intersects_window(3.5, 0.5, ws, we),
            "starts inside"
        );
        assert!(
            !notation_note_intersects_window(4.0, 0.5, ws, we),
            "starts at right edge"
        );
        assert!(
            notation_note_intersects_window(2.0, 0.0, ws, we),
            "zero length, inside"
        );
        assert!(
            !notation_note_intersects_window(1.5, 0.0, ws, we),
            "zero length, before"
        );
        assert!(
            !notation_note_intersects_window(4.0, 0.0, ws, we),
            "zero length, at end"
        );
        assert!(
            notation_note_intersects_window(2.5, f64::NAN, ws, we),
            "NaN length keeps the legacy start-in-window paint"
        );
    }

    #[test]
    fn dense_12k_layout_and_ties_complete_with_expected_structure() {
        // Perf-structure pin (no wall-clock assertion — the test runner's
        // timeout is the bound, and the bucket indexes make this
        // O(N log N) instead of the old O(N^2) scans): 12,000 abutting
        // 32nds in same-pitch pairs. Batch 538 subdivides per beat:
        // 1500 groups of 8 (three beam levels each), one tie per pair.
        let mut notes = Vec::with_capacity(12_000);
        for index in 0..12_000u32 {
            let pitch = [64u8, 65, 67, 69][((index / 2) % 4) as usize];
            notes.push(render_test_note(pitch, f64::from(index) * 0.125, 0.125));
        }
        let (layout, groups) = notation_layout_notes(&notes, &[], &[]);
        assert_eq!(layout.len(), 12_000);
        assert_eq!(groups.len(), 1_500, "one group per beat (8 32nds)");
        assert_eq!(groups[0].len(), 8);
        assert!(layout.iter().all(|note| note.beamed));
        let quads = notation_beam_quads(&layout, &groups);
        assert_eq!(
            quads.len(),
            4_500,
            "primary + secondary + tertiary per subdivided group"
        );
        let ties = notation_ties(&layout);
        assert_eq!(ties.len(), 6_000, "one tie per same-pitch pair");
        assert_eq!((ties[0].from, ties[0].to), (0, 1));
        assert_eq!((ties[5_999].from, ties[5_999].to), (11_998, 11_999));
    }

    #[test]
    fn flag_outlines_mirror_by_stem_direction_and_stack_along_stem() {
        let up = notation_flag_outline(100.0, 200.0, true, 0);
        assert_eq!(up.len(), 9);
        assert_eq!(up[0], (100.0, 200.0), "flag anchors at the stem tip");
        assert_eq!(*up.last().expect("outline"), (100.0, 206.0));
        assert!(
            up.iter().all(|&(_, y)| y >= 200.0),
            "up flag hangs below tip"
        );
        assert!(
            up.iter().map(|&(x, _)| x).fold(f64::MIN, f64::max) > 106.0,
            "flag bulges right of the stem"
        );

        let down = notation_flag_outline(100.0, 200.0, false, 0);
        assert_eq!(down[0], (100.0, 200.0));
        assert_eq!(*down.last().expect("outline"), (100.0, 194.0));
        assert!(
            down.iter().all(|&(_, y)| y <= 200.0),
            "down flag rises above tip"
        );

        let second = notation_flag_outline(100.0, 200.0, true, 1);
        assert_eq!(second[0], (100.0, 200.0 + NOTATION_FLAG_SPACING));
        let second_down = notation_flag_outline(100.0, 200.0, false, 1);
        assert_eq!(second_down[0], (100.0, 200.0 - NOTATION_FLAG_SPACING));
    }
}
