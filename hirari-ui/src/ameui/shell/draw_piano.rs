//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

/// Velocity controller lane height, reserved at the bottom of the roll
/// so note rows never extend into it. Piano-editor-local geometry: the
/// engine-facing shared modules stay free of editor-specific layout.
/// This is the lane's *maximum* height: below a 100px canvas the lane
/// scales to 40% of the canvas height (see [`piano_lane_rect`], the
/// single source of truth every lane consumer derives its geometry
/// from), so at and above 100px the lane is exactly this tall.
pub(in crate::ameui) const PIANO_VELOCITY_LANE: f32 = 40.0;

/// Velocity a freshly created note carries (the piano-roll insert
/// and step-sequencer defaults) and the target the velocity
/// lane's CLEAR resets to: a velocity lane holds no removable
/// points (each note owns its velocity), so clearing the lane
/// returns the track to this default.
pub(in crate::ameui) const PIANO_DEFAULT_VELOCITY: u8 = 100;

/// The controller lane's rectangle within a piano-roll canvas of a
/// given height, canvas-local (y grows downward from the canvas top).
/// `top` is the lane divider the paint draws and the pointer gate
/// tests against; the value span `[span_top, span_bottom]` sits inside
/// it, so the maximum value's cap (`span_top`) always paints strictly
/// below the divider — reachable by a press — at every canvas height
/// where a lane exists at all.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::ameui) struct PianoLaneRect {
    /// Lane strip height: `min(40, 0.4 * canvas_height)` (never negative).
    pub(in crate::ameui) lane_height: f32,
    /// Divider y: `canvas_height - lane_height`.
    pub(in crate::ameui) top: f32,
    /// Canvas bottom y (the lane's lower edge).
    pub(in crate::ameui) bottom: f32,
    /// Y of the maximum value (127 / +8191): `top` plus the lane
    /// padding (4px, shrinking on tiny lanes — see [`piano_lane_rect`]).
    pub(in crate::ameui) span_top: f32,
    /// Y of the minimum value (0 / -8192): `span_top + travel`.
    pub(in crate::ameui) span_bottom: f32,
    /// Pixel travel between the minimum and maximum values. Zero only
    /// for a collapsed (zero-height) lane.
    pub(in crate::ameui) travel: f32,
}

/// The one lane geometry every consumer shares: the paint divider and
/// note-grid fit in `draw_piano`, the velocity/CC/pitch-bend value
/// mappings and their inverses below, and the pointer Down gate and
/// drag clamps in `piano_pointer` (which ride the mapping inverses).
/// At canvas heights >= 100px this yields the historical 40px lane
/// (span `H-36 ..= H-4`, 32px of travel) unchanged.
///
/// Degenerate heights: the span padding is `min(4, lane_height / 4)`,
/// so on lanes shorter than 16px (canvas below ~40px) the padding
/// shrinks proportionally instead of eating the whole lane. Travel is
/// then `lane_height / 2` (always positive for a positive lane) and
/// the span stays inside the canvas at every height — e.g. H=8 gives
/// span 5.6..=7.2, H=10 gives 7..=9, H=12 gives 8.4..=10.8 — where a
/// fixed 4px pad with a 1px minimum travel pushed `span_top` and
/// `span_bottom` off-canvas below H≈12.5 (velocity 127 painted
/// off-canvas, every in-lane press clamped to 127, and the pitch-bend
/// centre landed below the canvas). The result is clamped so
/// `span_bottom <= bottom` holds exactly. A zero lane (canvas height
/// 0, negative, or non-finite — sanitized to 0) collapses the span to
/// a single point at the canvas bottom with zero travel; the mapping
/// inverses saturate there instead of dividing by zero (see
/// [`velocity_at_lane_y`] / [`pitch_bend_at_lane_y`]).
pub(in crate::ameui) fn piano_lane_rect(canvas_height: f32) -> PianoLaneRect {
    const PAD: f32 = 4.0;
    let canvas_height = if canvas_height.is_finite() {
        canvas_height.max(0.0)
    } else {
        0.0
    };
    let lane_height = PIANO_VELOCITY_LANE.min(canvas_height * 0.4).max(0.0);
    let top = canvas_height - lane_height;
    let pad = PAD.min(lane_height / 4.0);
    let span_top = top + pad;
    let mut travel = (lane_height - 2.0 * pad).max(0.0);
    let mut span_bottom = span_top + travel;
    if span_bottom > canvas_height {
        span_bottom = canvas_height;
        travel = (span_bottom - span_top).max(0.0);
    }
    PianoLaneRect {
        lane_height,
        top,
        bottom: canvas_height,
        span_top,
        span_bottom,
        travel,
    }
}

/// Ghost notes: other tracks' notes drawn faintly behind the edited
/// track (Cubase parity, round-13 F6). Thread-local like the lane-drag
/// and export-run precedents — the app is single-UI-threaded and no new
/// app-struct cell exists for editor-local display toggles. Default ON.
thread_local! {
    static GHOST_NOTES_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

pub(in crate::ameui) fn ghost_notes_enabled() -> bool {
    GHOST_NOTES_ENABLED.with(|cell| cell.get())
}

pub(in crate::ameui) fn toggle_ghost_notes() -> bool {
    GHOST_NOTES_ENABLED.with(|cell| {
        let next = !cell.get();
        cell.set(next);
        next
    })
}

/// Default piano-roll window span in beats when follow/manual engages
/// a window (the notation default span in `draw_notation.rs`).
pub(in crate::ameui) const PIANO_WINDOW_BEATS: f64 = 64.0;

/// Selectable piano window spans, in beats (the notation spans): the
/// header ZOOM cycler steps 32 -> 64 -> 128 -> 32. The effective span
/// is the selected span clamped to the timeline length, so a timeline
/// shorter than the span still fits entirely (window start 0).
const PIANO_WINDOW_SPANS: [f64; 3] = [32.0, 64.0, 128.0];

/// The nearest selectable span to `beats` (ties keep the smaller span;
/// non-finite falls back to the 64-beat default). Mirrors
/// `sanitize_notation_window_beats`.
fn sanitize_piano_window_beats(beats: f64) -> f64 {
    if !beats.is_finite() {
        return PIANO_WINDOW_BEATS;
    }
    let mut best = PIANO_WINDOW_SPANS[0];
    for span in &PIANO_WINDOW_SPANS[1..] {
        if (span - beats).abs() < (best - beats).abs() {
            best = *span;
        }
    }
    best
}

/// Next selectable span after `current` (sanitized first), wrapping
/// 128 back to 32 (the header zoom cycler's step).
fn cycle_piano_window_beats(current: f64) -> f64 {
    let current = sanitize_piano_window_beats(current);
    let index = PIANO_WINDOW_SPANS
        .iter()
        .position(|span| *span == current)
        .unwrap_or(1);
    PIANO_WINDOW_SPANS[(index + 1) % PIANO_WINDOW_SPANS.len()]
}

/// A window start sanitized to a finite, non-negative beat, falling
/// back to `fallback` (itself sanitized, then 0.0) when `start` is not
/// finite. Mirrors `sanitize_notation_start`.
fn sanitize_piano_start(start: f64, fallback: f64) -> f64 {
    if start.is_finite() {
        start.max(0.0)
    } else if fallback.is_finite() {
        fallback.max(0.0)
    } else {
        0.0
    }
}

/// Bar start at-or-before `playhead`, from the meter-aware
/// `measure_starts` the barlines already paint from, extrapolating the
/// last supplied bar length (4/4 when unknown) past the list. Mirrors
/// `bar_start_at_or_before` in `draw_notation.rs` (kept piano-local
/// here so the notation painter stays untouched).
fn piano_bar_start_at_or_before(playhead: f64, measure_starts: &[MeasureStart]) -> f64 {
    let playhead = playhead.max(0.0);
    let mut beats: Vec<f64> = measure_starts
        .iter()
        .map(|measure| f64::from(measure.beat))
        .filter(|beat| beat.is_finite() && *beat >= 0.0)
        .collect();
    beats.sort_by(f64::total_cmp);
    beats.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    if beats.is_empty() {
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

/// Session piano-roll window state, mirroring `NotationViewState` in
/// `draw_notation.rs` (thread-local beside the ghost-notes toggle above:
/// the header press closures in `view.rs` cannot borrow the app, so the
/// state they drive is reached through the free functions below; the
/// paint and the scene-revision query read it back on the UI thread).
/// No prefs persistence, exactly like the notation view: a relaunch
/// starts fit-to-timeline with follow off again.
///
/// One deliberate default differs from notation: notation defaults to
/// follow ON because its windowed span was always its only mode, while
/// the piano roll's only historical mode is fit-to-entire-timeline —
/// so piano defaults to follow OFF with no manual override, which
/// resolves to that same fit-all view (start 0, span = timeline)
/// byte-identically. Toggling FOLLOW on engages the windowed mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::ameui) struct PianoViewState {
    /// Follow-playhead is on: the paint resolves the window through
    /// the hysteresis even if a stale manual override is stashed.
    pub(in crate::ameui) follow: bool,
    /// Explicit window-start override set by a manual scroll (or by
    /// switching follow off, which freezes the then-current window).
    /// Cleared when follow is re-engaged.
    pub(in crate::ameui) manual_start: Option<f64>,
    /// Selected window span in beats (see [`PIANO_WINDOW_SPANS`]).
    pub(in crate::ameui) window_beats: f64,
    /// Last painted window start (the hysteresis base a resumed follow
    /// starts from, and what a follow-off toggle freezes). Updated by
    /// the paint's resolve on every frame.
    pub(in crate::ameui) last_start: f64,
}

impl Default for PianoViewState {
    fn default() -> Self {
        Self {
            follow: false,
            manual_start: None,
            window_beats: PIANO_WINDOW_BEATS,
            last_start: 0.0,
        }
    }
}

thread_local! {
    static PIANO_VIEW: std::cell::RefCell<PianoViewState> = const {
        std::cell::RefCell::new(PianoViewState {
            follow: false,
            manual_start: None,
            window_beats: PIANO_WINDOW_BEATS,
            last_start: 0.0,
        })
    };
}

/// Snapshot of the session piano view state (the header row reads it
/// to label its FOLLOW/zoom controls; the paint resolves through it
/// every frame).
pub(in crate::ameui) fn piano_view_snapshot() -> PianoViewState {
    PIANO_VIEW.with(|cell| *cell.borrow())
}

/// The window the paint shows for `view`: `(start, span)` in beats.
/// Resolution mirrors `resolve_notation_window_start`:
///
/// * follow off and a manual override stashed: the manual window wins
///   wherever the playhead sits (inspecting a distant section while
///   playback sits elsewhere is the point);
/// * follow off and no override (the initial state): fit-to-timeline,
///   start 0 with the whole timeline as the span — the historical
///   piano view, so follow-off-by-default changes nothing;
/// * follow on: hysteresis — while the playhead is inside
///   `[last_start, last_start + span)` the start is returned unchanged
///   (no jitter under playback), and only when the playhead leaves
///   the window on either side does it snap to the bar start
///   at-or-before the playhead. This is the notation page-flip (full
///   exit, not an 80% trigger and not continuous smooth scroll), and
///   it runs whether or not transport is playing, again like
///   notation: seeking while paused follows too, and a manual scroll
///   is the way to park the view away from the playhead.
///
/// The effective span is the selected span clamped to a non-empty
/// timeline, so a timeline at or under the selected span always fits
/// (start 0) and the playhead can never be paged past the end.
fn resolve_piano_window(
    playhead: f64,
    measure_starts: &[MeasureStart],
    timeline_end_beats: f64,
    view: PianoViewState,
) -> (f64, f64) {
    let timeline = if timeline_end_beats.is_finite() {
        timeline_end_beats.max(1.0)
    } else {
        1.0
    };
    if !view.follow && view.manual_start.is_none() {
        return (0.0, timeline);
    }
    let span = sanitize_piano_window_beats(view.window_beats).min(timeline);
    if span >= timeline {
        return (0.0, timeline);
    }
    if !view.follow {
        if let Some(manual_start) = view.manual_start {
            let start = sanitize_piano_start(manual_start, view.last_start);
            return (start, span);
        }
        return (0.0, timeline);
    }
    let current_start = sanitize_piano_start(view.last_start, 0.0);
    if !playhead.is_finite() {
        return (current_start, span);
    }
    let playhead = playhead.max(0.0);
    if playhead >= current_start && playhead < current_start + span {
        return (current_start, span);
    }
    (piano_bar_start_at_or_before(playhead, measure_starts), span)
}

/// Resolve the window for this paint and remember its start as the
/// hysteresis base (`last_start`) for the next frame / a follow-off
/// freeze. The paint is the only caller (and writer of `last_start`).
fn piano_resolve_and_remember(
    playhead: f64,
    measure_starts: &[MeasureStart],
    timeline_end_beats: f64,
) -> (f64, f64) {
    let view = piano_view_snapshot();
    let (start, span) = resolve_piano_window(playhead, measure_starts, timeline_end_beats, view);
    PIANO_VIEW.with(|cell| cell.borrow_mut().last_start = start);
    (start, span)
}

/// The window start currently in effect: the manual override while
/// follow is off, else the last painted window start. The header uses
/// it to disable scroll-left at beat 0.
pub(in crate::ameui) fn piano_resolved_window_start() -> f64 {
    let view = piano_view_snapshot();
    if !view.follow {
        if let Some(manual_start) = view.manual_start {
            return sanitize_piano_start(manual_start, view.last_start);
        }
    }
    sanitize_piano_start(view.last_start, 0.0)
}

/// Re-engage or break follow-playhead. Turning follow on clears the
/// manual override (the next paint hysteresis-resolves from the last
/// painted window, so a playhead still inside the manual window keeps
/// it); turning it off freezes the currently painted window as the
/// override, so the view does not jump at the moment of the toggle.
/// Mirrors `notation_view_set_follow`; returns the new state.
pub(in crate::ameui) fn piano_view_set_follow(follow: bool) -> PianoViewState {
    let frozen_start = piano_resolved_window_start();
    PIANO_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        if follow {
            view.follow = true;
            view.manual_start = None;
        } else {
            if view.follow {
                view.manual_start = Some(sanitize_piano_start(frozen_start, 0.0));
            }
            view.follow = false;
        }
        *view
    })
}

/// Toggle follow-playhead (the header FOLLOW button); returns the new
/// follow value.
pub(in crate::ameui) fn piano_view_toggle_follow() -> bool {
    let follow = !piano_view_snapshot().follow;
    piano_view_set_follow(follow).follow
}

/// Scroll the window by `delta_beats` (the header ◀ ▶ buttons pass
/// ∓16): sets an explicit manual override from the currently resolved
/// start and breaks follow — mirroring notation, a manual scroll does
/// not merely pause follow until the playhead exits; follow stays
/// broken until FOLLOW is toggled back on. The result clamps at beat
/// 0 and there is no upper clamp (scrolling past the end shows empty
/// roll until FOLLOW is re-engaged). Returns the new window start.
pub(in crate::ameui) fn piano_view_scroll_by(delta_beats: f64) -> f64 {
    let base = piano_resolved_window_start();
    let new_start = if delta_beats.is_finite() {
        sanitize_piano_start(base + delta_beats, base)
    } else {
        sanitize_piano_start(base, 0.0)
    };
    PIANO_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        view.follow = false;
        view.manual_start = Some(new_start);
    });
    new_start
}

/// Cycle the window span 32 -> 64 -> 128 -> 32 (the header zoom
/// button); follow/manual state is untouched. Returns the new span.
pub(in crate::ameui) fn piano_view_cycle_zoom() -> f64 {
    PIANO_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        view.window_beats = cycle_piano_window_beats(view.window_beats);
        view.window_beats
    })
}

/// Step the piano window span one notch up (zoom in -> 32) or down
/// (zoom out -> 128), clamping at the ends instead of wrapping — the
/// keyboard +/- sibling of the header zoom cycler. Returns the new span.
pub(in crate::ameui) fn piano_view_step_zoom(zoom_in: bool) -> f64 {
    PIANO_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        let current = sanitize_piano_window_beats(view.window_beats);
        let index = PIANO_WINDOW_SPANS
            .iter()
            .position(|span| (*span - current).abs() < 1.0e-6)
            .unwrap_or(1);
        let next_index = if zoom_in {
            index.saturating_sub(1)
        } else {
            (index + 1).min(PIANO_WINDOW_SPANS.len() - 1)
        };
        view.window_beats = PIANO_WINDOW_SPANS[next_index];
        view.window_beats
    })
}

/// The piano canvas scene revision: the base piano revision folded
/// with the resolved window start, span and follow flag (the
/// `notation_scene_revision` fold in `draw_notation.rs`). A header
/// scroll/zoom/follow press changes no engine or selection state the
/// poll snapshot diffs — and while paused the playhead does not move
/// either — so without this fold the canvas would stay stale until
/// playback next bumped the base revision. The fold is pure (reads
/// the thread-local, consumes nothing), as `canvas_scene_revision`
/// requires.
pub(in crate::ameui) fn piano_scene_revision(piano_revision: u64) -> u64 {
    let view = piano_view_snapshot();
    let start_milli = (piano_resolved_window_start() * 1000.0) as u64;
    let span_milli = (sanitize_piano_window_beats(view.window_beats) * 1000.0) as u64;
    let follow_bit = u64::from(view.follow);
    piano_revision
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(span_milli)
        .wrapping_add(start_milli.wrapping_mul(31))
        .wrapping_add(follow_bit)
}

/// Whether `note` draws as a ghost: another track's note, inside the
/// active track's fitted pitch window (the roll geometry fits the
/// edited track only, so out-of-window ghosts would paint off-grid),
/// and inside the drum lane filter when drum mode is on.
pub(in crate::ameui) fn ghost_note_visible(
    note: &PianoNote,
    active_track: u32,
    drum: bool,
    bottom_pitch: u8,
    top_pitch: u8,
) -> bool {
    note.track_id != active_track
        && !(drum && !(35..=81).contains(&note.pitch))
        && note.pitch >= bottom_pitch
        && note.pitch <= top_pitch
}

pub(in crate::ameui) fn velocity_bar_x(geometry: &PianoRollGeometry, note: &PianoNote) -> f32 {
    geometry.x_for_beat(note.start_beat)
}

/// Velocity a lane y maps to (0 at the lane bottom, 127 at the top):
/// the exact inverse of [`lane_y_for_velocity`], whose cap for value
/// `v` sits at `top + (1 - v/127) * travel`.
pub(in crate::ameui) fn velocity_at_lane_y(canvas_height: f32, y: f32) -> u8 {
    let rect = piano_lane_rect(canvas_height);
    if !(rect.travel > 0.0) {
        // Collapsed lane (zero travel): no interpolation exists, so
        // saturate to the maximum at/above the single span point and
        // the minimum below it rather than dividing by zero.
        return if y <= rect.span_top { 127 } else { 0 };
    }
    let value = ((rect.span_bottom - y) / rect.travel * 127.0).round();
    value.clamp(0.0, 127.0) as u8
}

/// Lane y for a velocity value (the bar top the paint draws).
pub(in crate::ameui) fn lane_y_for_velocity(canvas_height: f32, velocity: u8) -> f32 {
    let rect = piano_lane_rect(canvas_height);
    rect.span_top + (1.0 - f32::from(velocity) / 127.0) * rect.travel
}

/// The note whose velocity bar a point lands on (nearest start within the
/// grab radius, like a narrow controller lane column).
pub(in crate::ameui) fn velocity_note_at(
    geometry: &PianoRollGeometry,
    notes: &[PianoNote],
    x: f32,
) -> Option<usize> {
    const GRAB: f32 = 5.0;
    let mut best: Option<(usize, f32)> = None;
    for (index, note) in notes.iter().enumerate() {
        let distance = (velocity_bar_x(geometry, note) - x).abs();
        if distance > GRAB {
            continue;
        }
        let better = match best {
            Some((_, best_distance)) => distance < best_distance,
            None => true,
        };
        if better {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

/// Shortest segment a split may leave on either side of the cut, in
/// beats: the note-contract floor `notes_to_contracts` applies
/// (`length_beats.max(0.015625)`), so a split never mints a note the
/// commit would silently stretch.
pub(in crate::ameui) const PIANO_SPLIT_MIN_BEATS: f32 = 0.015625;

/// Outcome of [`split_notes_at_beat_detailed`]: the split list plus
/// the pre-split indexes that actually split (one inserted note
/// each), so the caller can tell consumed selections from carried
/// ones, plus every half the cut minted (`split_produced_notes`, two
/// per split index, in split order) so retention can keep those new
/// halves out of the locate-by-value claim pool — a retained note
/// that starts exactly at the cut with the split note's pitch,
/// velocity and articulation is otherwise indistinguishable from the
/// second half by value and can be claimed by it first.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoSplitOutcome {
    pub notes: Vec<PianoNote>,
    pub split_indexes: Vec<usize>,
    pub split_produced_notes: Vec<PianoNote>,
}

/// Splits every selected note on `track_id` that strictly spans
/// `split_beat` into two notes at the cut: the first keeps its start
/// with its length shortened to the cut, the clone starts at the cut
/// with the remainder. Both halves keep every other field (pitch,
/// velocity, lyric, curves), like the copy-drag clone in
/// `commit_piano_edit`. A note whose cut lands within
/// [`PIANO_SPLIT_MIN_BEATS`] of either edge, on another track, or
/// outside the selection is carried over unsplit. Returns `None`
/// when nothing split, so the caller can refuse without minting an
/// undo entry (the velocity-drag no-change guard precedent).
pub(in crate::ameui) fn split_notes_at_beat(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    split_beat: f32,
) -> Option<Vec<PianoNote>> {
    split_notes_at_beat_detailed(notes, track_id, selected, split_beat).map(|outcome| outcome.notes)
}

/// [`split_notes_at_beat`] plus the indexes it split. The selection
/// is global (indexes into the whole note list) and survives track
/// switches, so a selected note on another track is never split by
/// a cut aimed at `track_id` — callers report those via
/// [`selected_other_track_indexes`] instead of silently passing
/// them over.
pub(in crate::ameui) fn split_notes_at_beat_detailed(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    split_beat: f32,
) -> Option<PianoSplitOutcome> {
    if !split_beat.is_finite() || track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut split_indexes: Vec<usize> = Vec::new();
    let mut split_produced_notes: Vec<PianoNote> = Vec::new();
    let mut out: Vec<PianoNote> = Vec::with_capacity(notes.len() + selected.len());
    for (index, note) in notes.iter().enumerate() {
        let end = note.start_beat + note.length_beats;
        let spans_cut = note.start_beat.is_finite()
            && note.length_beats.is_finite()
            && split_beat >= note.start_beat + PIANO_SPLIT_MIN_BEATS
            && split_beat <= end - PIANO_SPLIT_MIN_BEATS;
        if note.track_id == track_id && selected.contains(&index) && spans_cut {
            let mut first = note.clone();
            first.length_beats = split_beat - note.start_beat;
            let mut second = note.clone();
            second.start_beat = split_beat;
            second.length_beats = end - split_beat;
            split_produced_notes.push(first.clone());
            split_produced_notes.push(second.clone());
            out.push(first);
            out.push(second);
            split_indexes.push(index);
        } else {
            out.push(note.clone());
        }
    }
    if split_indexes.is_empty() {
        None
    } else {
        Some(PianoSplitOutcome {
            notes: out,
            split_indexes,
            split_produced_notes,
        })
    }
}

/// Sorted, deduped valid selected indexes whose note is NOT on
/// `track_id`: the selections a track-scoped split on `track_id`
/// skips. Stale indexes (no such note) are not counted — they name
/// no other-track note.
pub(in crate::ameui) fn selected_other_track_indexes(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Vec<usize> {
    let mut skipped: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id != track_id)
        })
        .collect();
    skipped.sort_unstable();
    skipped.dedup();
    skipped
}

/// Outcome of [`assign_voice_to_selection`]: the new list plus the
/// indexes whose voice actually changed, so callers can report the
/// honest count (notes already in the target voice are not counted).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoVoiceAssignOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Assigns notation `voice` (clamped to 0..=3, batch 453) to every
/// selected note on `track_id`. The selection is global (indexes
/// into the whole note list) and survives track switches, so a
/// selected note on another track is carried over untouched —
/// callers report those via [`selected_other_track_indexes`].
/// Returns `None` when nothing would change (empty selection, no
/// selected note on this track, or every selected note already in
/// the target voice), so the caller can refuse without minting an
/// undo entry (the split no-change precedent).
pub(in crate::ameui) fn assign_voice_to_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    voice: u8,
) -> Option<PianoVoiceAssignOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let voice = voice.min(3);
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.voice != voice {
                note.voice = voice;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoVoiceAssignOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Applies a notation-voice assignment to the effective selection
/// (primary plus Shift extras) through the shared whole-list
/// `replace_notes` commit — one undo transaction for the whole
/// assign (batch 455). Shared by the piano-roll toolbar buttons
/// and the notation header buttons, which operate on the same
/// note list, track and selection. Refusals (locked arrangement,
/// no selection, nothing on this track, already in voice) report
/// through `feedback` and retain the selection untouched; a landed
/// assign relocates the selection by value in the republished
/// list (which re-sorts) and reports through `status`.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn assign_voice_to_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
    voice: u8,
) {
    let voice = voice.min(3);
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: voice assign refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = assign_voice_to_selection(&notes, track_id, &indexes, voice) else {
        let has_current_selected = indexes.iter().any(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        });
        let message = if !has_current_selected {
            format!(
                "No selected note on this track; \
                 {skipped_note} selected on other tracks skipped"
            )
        } else if skipped_note == 0 {
            format!("Selected notes already in voice {}", voice + 1)
        } else {
            format!(
                "Selected notes already in voice {}; \
                 {skipped_note} selected on other tracks skipped",
                voice + 1
            )
        };
        feedback.set(Some(message));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Voice assign FAILED".to_owned()
            } else {
                format!(
                    "Voice assign FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        status.set(if skipped_note == 0 {
            format!("VOICE {} ASSIGNED TO {changed_count} NOTES", voice + 1)
        } else {
            format!(
                "VOICE {} ASSIGNED TO {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED",
                voice + 1
            )
        });
    }
}

/// Outcome of [`set_grace_on_selection`]: the new list plus the
/// indexes whose grace flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoGraceOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the grace flag (batch 456) on every selected
/// note on `track_id`. Other-track selections are carried over
/// untouched (callers report them via
/// [`selected_other_track_indexes`]). Returns `None` when nothing
/// would change, so the caller can refuse without minting an
/// undo entry (the voice-assign precedent).
pub(in crate::ameui) fn set_grace_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    grace: bool,
) -> Option<PianoGraceOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.grace != grace {
                note.grace = grace;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoGraceOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Outcome of [`set_repeat_on_selection`]: the new list plus the
/// indexes whose repeat count actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoRepeatOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Next repeat count in the toolbar cycle (batch 471):
/// 1 -> 2 -> 3 -> 4 -> 8 -> 16 -> 1. Values outside the table
/// advance to the next table step above them (or wrap to 1).
pub(in crate::ameui) fn next_repeat_count(current: u16) -> u16 {
    const STEPS: [u16; 6] = [1, 2, 3, 4, 8, 16];
    STEPS
        .iter()
        .copied()
        .find(|step| *step > current)
        .unwrap_or(STEPS[0])
}

/// Sets the playback repeat count (batch 471; clamped 1..=16) on
/// every selected note on `track_id`. Other-track selections are
/// carried over untouched. Returns `None` when nothing would
/// change, so the caller can refuse without minting an undo
/// entry (the grace-toggle precedent).
pub(in crate::ameui) fn set_repeat_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    repeat_count: u16,
) -> Option<PianoRepeatOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let repeat_count = repeat_count.clamp(1, 16);
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.repeat_count != repeat_count {
                note.repeat_count = repeat_count;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoRepeatOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Outcome of [`set_stem_override_on_selection`]: the new list
/// plus the indexes whose override actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoStemOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Next stem override in the toolbar cycle (batch 479):
/// auto -> up -> down -> auto.
pub(in crate::ameui) fn next_stem_override(current: Option<bool>) -> Option<bool> {
    match current {
        None => Some(true),
        Some(true) => Some(false),
        Some(false) => None,
    }
}

/// Sets the stem override on every selected note on `track_id`.
/// Other-track selections pass through untouched. Returns
/// `None` when nothing would change (the grace precedent).
pub(in crate::ameui) fn set_stem_override_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    stem_up: Option<bool>,
) -> Option<PianoStemOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.stem_up != stem_up {
                note.stem_up = stem_up;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoStemOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Cycles the stem override on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 479; the grace-toggle sibling below). The
/// cycle advances from the first on-track selected note's
/// current override. Same refusal, other-track reporting and
/// selection-relocation semantics as the grace toggle.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn cycle_stem_override_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: stem cycle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let primary_override = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .find(|note| note.track_id == track_id)
        .map(|note| note.stem_up);
    let Some(primary_override) = primary_override else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let target = next_stem_override(primary_override);
    let Some(outcome) = set_stem_override_on_selection(&notes, track_id, &indexes, target) else {
        feedback.set(Some("Stem override already set".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Stem cycle FAILED".to_owned()
            } else {
                format!(
                    "Stem cycle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = match target {
            Some(true) => "STEM UP ON",
            Some(false) => "STEM DOWN ON",
            None => "STEM AUTO ON",
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Toggles the grace flag on the effective selection through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (batch 456; the voice-assign sibling above). The
/// target is `true` unless every selected note on this track is
/// already grace, in which case it clears. Same refusal,
/// other-track reporting and selection-relocation semantics as
/// the voice assign.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_grace_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: grace toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_grace = !on_track.iter().all(|note| note.grace);
    let Some(outcome) = set_grace_on_selection(&notes, track_id, &indexes, target_grace) else {
        // Unreachable by construction (the target differs for at
        // least one on-track note); refuse honestly anyway.
        feedback.set(Some("Grace toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Grace toggle FAILED".to_owned()
            } else {
                format!(
                    "Grace toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_grace {
            "GRACE MARKED ON"
        } else {
            "GRACE CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_fermata_on_selection`]: the new list plus
/// the indexes whose fermata flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoFermataOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the fermata flag (batch 495) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the grace precedent).
pub(in crate::ameui) fn set_fermata_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    fermata: bool,
) -> Option<PianoFermataOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.fermata != fermata {
                note.fermata = fermata;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoFermataOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the fermata flag on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 495; the grace-toggle sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_fermata_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: fermata toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_fermata = !on_track.iter().all(|note| note.fermata);
    let Some(outcome) = set_fermata_on_selection(&notes, track_id, &indexes, target_fermata) else {
        feedback.set(Some("Fermata toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Fermata toggle FAILED".to_owned()
            } else {
                format!(
                    "Fermata toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_fermata {
            "FERMATA MARKED ON"
        } else {
            "FERMATA CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_volta_on_selection`]: the new list plus
/// the indexes whose volta role actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoVoltaOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the volta ending role (batch 566) on
/// every selected note on `track_id`. Other-track selections
/// pass through untouched. Returns `None` when nothing would
/// change (the fermata precedent).
pub(in crate::ameui) fn set_volta_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    volta: u8,
) -> Option<PianoVoltaOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.volta != volta {
                note.volta = volta;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoVoltaOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles one volta ending (1 = first, 2 = second) on the
/// effective selection through the shared whole-list
/// `replace_notes` commit — one undo transaction (batch 566;
/// the fermata-toggle sibling). The target is `ending`
/// unless every selected note on this track already carries
/// it, in which case it clears to 0.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_volta_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
    ending: u8,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: volta toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_volta = if on_track.iter().all(|note| note.volta == ending) {
        0
    } else {
        ending
    };
    let Some(outcome) = set_volta_on_selection(&notes, track_id, &indexes, target_volta) else {
        feedback.set(Some("Volta toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Volta toggle FAILED".to_owned()
            } else {
                format!(
                    "Volta toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = match (target_volta, ending) {
            (0, 1) => "1ST ENDING CLEARED FROM",
            (0, _) => "2ND ENDING CLEARED FROM",
            (_, 1) => "1ST ENDING MARKED ON",
            _ => "2ND ENDING MARKED ON",
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`toggle_slur_on_selection`]: the new list plus
/// the indexes whose slur flags actually changed. `marked`
/// reports the pair's new state regardless of which edge
/// actually changed (the first edge may already carry its flag).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoSlurOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub marked: bool,
}

/// Toggles a slur pair over the selection (batch 496): the
/// first on-track selected note (onset order) gains slur_start
/// and the last gains slur_end (a single selected note carries
/// both); if that pair is already set, both flags clear.
/// Other-track selections pass through untouched. Returns
/// `None` when no selected note sits on `track_id`.
pub(in crate::ameui) fn toggle_slur_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoSlurOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    let first = *on_track.first()?;
    let last = *on_track.last()?;
    let already = notes[first].slur_start && notes[last].slur_end;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    let target_start = !already;
    let mut changed_first = false;
    {
        let note = &mut out[first];
        if note.slur_start != target_start {
            note.slur_start = target_start;
            changed_first = true;
        }
    }
    if changed_first {
        changed_indexes.push(first);
    }
    let mut changed_last = false;
    {
        let note = &mut out[last];
        if note.slur_end != target_start {
            note.slur_end = target_start;
            changed_last = true;
        }
    }
    if changed_last && last != first {
        changed_indexes.push(last);
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoSlurOutcome {
            notes: out,
            changed_indexes,
            marked: target_start,
        })
    }
}

/// Toggles a slur pair over the effective selection through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (batch 496; the fermata sibling above).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_slur_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: slur toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = toggle_slur_on_selection(&notes, track_id, &indexes) else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let marked = outcome.marked;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Slur toggle FAILED".to_owned()
            } else {
                format!(
                    "Slur toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if marked {
            "SLUR MARKED ON"
        } else {
            "SLUR CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`toggle_hairpin_on_selection`]: the new list plus
/// the indexes whose hairpin role actually changed. `marked`
/// reports the spans new state regardless of which edge changed
/// (batch 498; the slur sibling).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoHairpinOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub marked: bool,
}

/// Toggles a hairpin span over the selection (batch 498): the
/// first on-track selected note (onset order) gains the start
/// role and the last gains the end role for `crescendo`;
/// if that pair is already set, both roles clear to none.
/// Other-track selections pass through untouched. Returns
/// `None` when fewer than two selected notes sit on `track_id`
/// (a hairpin spans at least two notes — declared).
pub(in crate::ameui) fn toggle_hairpin_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    crescendo: bool,
) -> Option<PianoHairpinOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    if on_track.len() < 2 {
        return None;
    }
    let first = on_track[0];
    let last = on_track[on_track.len() - 1];
    let (start_code, end_code) = if crescendo { (1u8, 2u8) } else { (3u8, 4u8) };
    let already = notes[first].hairpin == start_code && notes[last].hairpin == end_code;
    let (target_start, target_end) = if already {
        (0u8, 0u8)
    } else {
        (start_code, end_code)
    };
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    if out[first].hairpin != target_start {
        out[first].hairpin = target_start;
        changed_indexes.push(first);
    }
    if out[last].hairpin != target_end {
        out[last].hairpin = target_end;
        changed_indexes.push(last);
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoHairpinOutcome {
            notes: out,
            changed_indexes,
            marked: !already,
        })
    }
}

/// Toggles a crescendo/decrescendo hairpin over the effective
/// selection through the shared whole-list `replace_notes`
/// commit — one undo transaction (batch 498; the slur sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_hairpin_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
    crescendo: bool,
) {
    let title = if crescendo {
        "Crescendo"
    } else {
        "Decrescendo"
    };
    if arrange_locked.get() {
        feedback.set(Some(format!(
            "Arrange locked: {title} hairpin toggle refused"
        )));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track_count = indexes
        .iter()
        .filter(|index| {
            notes
                .get(**index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .count();
    let Some(outcome) = toggle_hairpin_on_selection(&notes, track_id, &indexes, crescendo) else {
        feedback.set(Some(if on_track_count == 0 {
            format!(
                "No selected note on this track; \
                 {skipped_note} selected on other tracks skipped"
            )
        } else if skipped_note == 0 {
            "Hairpin needs at least two selected notes on this track".to_owned()
        } else {
            format!(
                "Hairpin needs at least two selected notes on this track; \
                 {skipped_note} selected on other tracks skipped"
            )
        }));
        return;
    };
    let marked = outcome.marked;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                format!("{title} hairpin toggle FAILED")
            } else {
                format!(
                    "{title} hairpin toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if marked {
            format!("{title} MARKED ON")
        } else {
            format!("{title} CLEARED FROM")
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_breath_on_selection`]: the new list plus
/// the indexes whose breath flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoBreathOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the breath flag (batch 499) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the fermata precedent).
pub(in crate::ameui) fn set_breath_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    breath: bool,
) -> Option<PianoBreathOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.breath != breath {
                note.breath = breath;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoBreathOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the breath flag on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 499; the fermata sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_breath_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: breath toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_breath = !on_track.iter().all(|note| note.breath);
    let Some(outcome) = set_breath_on_selection(&notes, track_id, &indexes, target_breath) else {
        feedback.set(Some("Breath toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Breath toggle FAILED".to_owned()
            } else {
                format!(
                    "Breath toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_breath {
            "BREATH MARKED ON"
        } else {
            "BREATH CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`clear_velocity_on_track`]: the new list plus
/// the indexes whose velocity actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoVelocityClearOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Resets every note on `track_id` to [`PIANO_DEFAULT_VELOCITY`]
/// — the velocity lane's clear: a velocity lane carries no
/// removable points (each note owns its velocity), so clearing
/// returns the whole track to the creation default. Other
/// tracks pass through untouched. Returns `None` when no note
/// on the track differs from the default (the fermata
/// precedent: a no-change edit mints no undo entry).
pub(in crate::ameui) fn clear_velocity_on_track(
    notes: &[PianoNote],
    track_id: u32,
) -> Option<PianoVelocityClearOutcome> {
    if track_id == 0 {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for (index, note) in out.iter_mut().enumerate() {
        if note.track_id == track_id && note.velocity != PIANO_DEFAULT_VELOCITY {
            note.velocity = PIANO_DEFAULT_VELOCITY;
            changed_indexes.push(index);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoVelocityClearOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Clears the velocity lane on the piano track through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (the breath sibling): every note on the track
/// returns to [`PIANO_DEFAULT_VELOCITY`], and the effective
/// selection is retained across the republish. Unlike the
/// controller-lane CLEAR (a non-undo core mirror swap), this
/// edits note data, so it is undoable and the status says so.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn clear_velocity_lane(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: velocity clear refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = clear_velocity_on_track(&notes, track_id) else {
        feedback.set(Some("Velocity lane already at default".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Velocity clear FAILED".to_owned()
            } else {
                format!(
                    "Velocity clear FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        status.set(if skipped_note == 0 {
            format!("VELOCITY CLEARED: {changed_count} NOTES RESET TO {PIANO_DEFAULT_VELOCITY}")
        } else {
            format!(
                "VELOCITY CLEARED: {changed_count} NOTES RESET TO {PIANO_DEFAULT_VELOCITY}; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`toggle_ottava_on_selection`]: the new list plus
/// the indexes whose ottava role actually changed. `marked`
/// reports the span's new state regardless of which edge
/// changed (batch 502; the hairpin sibling).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoOttavaOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub marked: bool,
}

/// Toggles an ottava span over the selection (batch 502): the
/// first on-track selected note (onset order) gains the start
/// role and the last gains the end role for `above` (8va) or
/// below (8vb); if that pair is already set, both roles clear
/// to none. Other-track selections pass through untouched.
/// Returns `None` when fewer than two selected notes sit on
/// `track_id` (an ottava spans at least two notes — declared).
pub(in crate::ameui) fn toggle_ottava_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    above: bool,
) -> Option<PianoOttavaOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    if on_track.len() < 2 {
        return None;
    }
    let first = on_track[0];
    let last = on_track[on_track.len() - 1];
    let (start_code, end_code) = if above { (1u8, 2u8) } else { (3u8, 4u8) };
    let already = notes[first].ottava == start_code && notes[last].ottava == end_code;
    let (target_start, target_end) = if already {
        (0u8, 0u8)
    } else {
        (start_code, end_code)
    };
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    if out[first].ottava != target_start {
        out[first].ottava = target_start;
        changed_indexes.push(first);
    }
    if out[last].ottava != target_end {
        out[last].ottava = target_end;
        changed_indexes.push(last);
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoOttavaOutcome {
            notes: out,
            changed_indexes,
            marked: !already,
        })
    }
}

/// Toggles an 8va/8vb ottava span over the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 502; the hairpin sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_ottava_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
    above: bool,
) {
    let title = if above { "8va" } else { "8vb" };
    if arrange_locked.get() {
        feedback.set(Some(format!(
            "Arrange locked: {title} ottava toggle refused"
        )));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track_count = indexes
        .iter()
        .filter(|index| {
            notes
                .get(**index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .count();
    let Some(outcome) = toggle_ottava_on_selection(&notes, track_id, &indexes, above) else {
        feedback.set(Some(if on_track_count == 0 {
            format!(
                "No selected note on this track; \
                 {skipped_note} selected on other tracks skipped"
            )
        } else if skipped_note == 0 {
            "Ottava needs at least two selected notes on this track".to_owned()
        } else {
            format!(
                "Ottava needs at least two selected notes on this track; \
                 {skipped_note} selected on other tracks skipped"
            )
        }));
        return;
    };
    let marked = outcome.marked;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                format!("{title} ottava toggle FAILED")
            } else {
                format!(
                    "{title} ottava toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if marked {
            format!("{} MARKED ON", title.to_uppercase())
        } else {
            format!("{} CLEARED FROM", title.to_uppercase())
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`cycle_ornament_on_selection`]: the new list,
/// the changed indexes, and the ornament every changed note
/// now carries.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoOrnamentOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub target: u8,
}

/// Feedback display name for an ornament code (0 none and any
/// out-of-range code resolve to "" — the cleared path words its
/// status separately).
pub(in crate::ameui) fn ornament_display_name(code: u8) -> &'static str {
    match code {
        1 => "TRILL",
        2 => "TURN",
        3 => "INVERTED TURN",
        4 => "MORDENT",
        5 => "INVERTED MORDENT",
        6 => "SHAKE",
        7 => "SCHLEIFER",
        _ => "",
    }
}

/// Cycles the ornament (batch 511, extended to codes 6 shake /
/// 7 schleifer) over the on-track selection: the target is one
/// past the first on-track selected note's current ornament in
/// onset order (0 none -> 1 trill -> 2 turn -> 3 inverted turn
/// -> 4 mordent -> 5 inverted mordent -> 6 shake -> 7 schleifer
/// -> back to none), applied to every selected note on the
/// track. Other-track selections pass through untouched.
/// Returns `None` when no selected note sits on `track_id`.
/// Until the notation painter grows glyphs for codes 6/7 (its
/// ornament cap is still `> 5` in `draw_notation.rs`), shake /
/// schleifer notes paint unmarked there; cycling and feedback
/// already apply them.
pub(in crate::ameui) fn cycle_ornament_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoOrnamentOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    let first = *on_track.first()?;
    let target = (notes[first].ornament % 8 + 1) % 8;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for index in on_track {
        if out[index].ornament != target {
            out[index].ornament = target;
            changed_indexes.push(index);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoOrnamentOutcome {
            notes: out,
            changed_indexes,
            target,
        })
    }
}

/// Cycles the ornament on the effective selection through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (batch 511).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn cycle_ornament_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: ornament cycle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = cycle_ornament_on_selection(&notes, track_id, &indexes) else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let target = outcome.target;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Ornament cycle FAILED".to_owned()
            } else {
                format!(
                    "Ornament cycle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let name = ornament_display_name(target);
        status.set(if target == 0 {
            if skipped_note == 0 {
                format!("ORNAMENT CLEARED FROM {changed_count} NOTES")
            } else {
                format!(
                    "ORNAMENT CLEARED FROM {changed_count} NOTES; \
                     {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                )
            }
        } else if skipped_note == 0 {
            format!("ORNAMENT {name} ON {changed_count} NOTES")
        } else {
            format!(
                "ORNAMENT {name} ON {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_arpeggio_on_selection`]: the new list plus
/// the indexes whose arpeggio flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoArpeggioOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the arpeggio flag (batch 514) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the fermata precedent).
pub(in crate::ameui) fn set_arpeggio_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    arpeggio: bool,
) -> Option<PianoArpeggioOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.arpeggio != arpeggio {
                note.arpeggio = arpeggio;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoArpeggioOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the arpeggio flag on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 514; the fermata sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_arpeggio_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: arpeggio toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_arpeggio = !on_track.iter().all(|note| note.arpeggio);
    let Some(outcome) = set_arpeggio_on_selection(&notes, track_id, &indexes, target_arpeggio)
    else {
        feedback.set(Some("Arpeggio toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Arpeggio toggle FAILED".to_owned()
            } else {
                format!(
                    "Arpeggio toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_arpeggio {
            "ARPEGGIO MARKED ON"
        } else {
            "ARPEGGIO CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`cycle_tremolo_on_selection`]: the new list,
/// the changed indexes, and the slash count now applied.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoTremoloOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub target: u8,
}

/// Cycles the tremolo slash count (batch 516) over the
/// on-track selection: the target is one past the first
/// on-track selected note's current count in onset order
/// (0 none -> 1 -> 2 -> 3 -> back to none), applied to every
/// selected note on the track. Other-track selections pass
/// through untouched. Returns `None` when no selected note
/// sits on `track_id`.
pub(in crate::ameui) fn cycle_tremolo_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoTremoloOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    let first = *on_track.first()?;
    let target = (notes[first].tremolo % 4 + 1) % 4;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for index in on_track {
        if out[index].tremolo != target {
            out[index].tremolo = target;
            changed_indexes.push(index);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoTremoloOutcome {
            notes: out,
            changed_indexes,
            target,
        })
    }
}

/// Cycles the tremolo slash count on the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 516; the ornament sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn cycle_tremolo_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: tremolo cycle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = cycle_tremolo_on_selection(&notes, track_id, &indexes) else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let target = outcome.target;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Tremolo cycle FAILED".to_owned()
            } else {
                format!(
                    "Tremolo cycle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        status.set(if target == 0 {
            if skipped_note == 0 {
                format!("TREMOLO CLEARED FROM {changed_count} NOTES")
            } else {
                format!(
                    "TREMOLO CLEARED FROM {changed_count} NOTES; \
                     {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                )
            }
        } else if skipped_note == 0 {
            format!("TREMOLO {target} SLASH ON {changed_count} NOTES")
        } else {
            format!(
                "TREMOLO {target} SLASH ON {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`toggle_gliss_on_selection`]: the new list plus
/// the indexes whose gliss flags actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoGlissOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub marked: bool,
}

/// Toggles a glissando pair over the selection (batch 517):
/// the first on-track selected note (onset order) gains
/// gliss_start and the last gains gliss_end (a single selected
/// note carries both); if that pair is already set, both flags
/// clear. Other-track selections pass through untouched.
/// Returns `None` when no selected note sits on `track_id`.
pub(in crate::ameui) fn toggle_gliss_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoGlissOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    let first = *on_track.first()?;
    let last = *on_track.last()?;
    let already = notes[first].gliss_start && notes[last].gliss_end;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    let target_start = !already;
    if out[first].gliss_start != target_start {
        out[first].gliss_start = target_start;
        changed_indexes.push(first);
    }
    if out[last].gliss_end != target_start {
        out[last].gliss_end = target_start;
        if last != first {
            changed_indexes.push(last);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoGlissOutcome {
            notes: out,
            changed_indexes,
            marked: target_start,
        })
    }
}

/// Toggles a glissando pair over the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 517; the slur sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_gliss_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: glissando toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = toggle_gliss_on_selection(&notes, track_id, &indexes) else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let marked = outcome.marked;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Glissando toggle FAILED".to_owned()
            } else {
                format!(
                    "Glissando toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if marked {
            "GLISSANDO MARKED ON"
        } else {
            "GLISSANDO CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_cue_on_selection`]: the new list plus the
/// indexes whose cue flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoCueOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the cue flag (batch 518) on every selected
/// note on `track_id`. Other-track selections pass through
/// untouched. Returns `None` when nothing would change (the
/// fermata precedent).
pub(in crate::ameui) fn set_cue_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    cue: bool,
) -> Option<PianoCueOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.cue != cue {
                note.cue = cue;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoCueOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the cue flag on the effective selection through the
/// shared whole-list `replace_notes` commit — one undo
/// transaction (batch 518; the fermata sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_cue_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: cue toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_cue = !on_track.iter().all(|note| note.cue);
    let Some(outcome) = set_cue_on_selection(&notes, track_id, &indexes, target_cue) else {
        feedback.set(Some("Cue toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Cue toggle FAILED".to_owned()
            } else {
                format!(
                    "Cue toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_cue {
            "CUE MARKED ON"
        } else {
            "CUE CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_harmonic_on_selection`]: the new list plus
/// the indexes whose harmonic flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoHarmonicOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the harmonic flag (batch 519) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the fermata precedent).
pub(in crate::ameui) fn set_harmonic_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    harmonic: bool,
) -> Option<PianoHarmonicOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.harmonic != harmonic {
                note.harmonic = harmonic;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoHarmonicOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the harmonic flag on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 519; the fermata sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_harmonic_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: harmonic toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_harmonic = !on_track.iter().all(|note| note.harmonic);
    let Some(outcome) = set_harmonic_on_selection(&notes, track_id, &indexes, target_harmonic)
    else {
        feedback.set(Some("Harmonic toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Harmonic toggle FAILED".to_owned()
            } else {
                format!(
                    "Harmonic toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_harmonic {
            "HARMONIC MARKED ON"
        } else {
            "HARMONIC CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`cycle_fingering_on_selection`]: the new list,
/// the changed indexes, and the digit now applied.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoFingeringOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub target: u8,
}

/// Cycles the fingering digit (batch 522) over the on-track
/// selection: the target is one past the first on-track
/// selected note's current digit in onset order (0 none ->
/// 1..=5 -> back to none), applied to every selected note on
/// the track. Other-track selections pass through untouched.
/// Returns `None` when no selected note sits on `track_id`.
pub(in crate::ameui) fn cycle_fingering_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoFingeringOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    let first = *on_track.first()?;
    let target = (notes[first].fingering % 6 + 1) % 6;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for index in on_track {
        if out[index].fingering != target {
            out[index].fingering = target;
            changed_indexes.push(index);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoFingeringOutcome {
            notes: out,
            changed_indexes,
            target,
        })
    }
}

/// Cycles the fingering digit on the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 522; the ornament sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn cycle_fingering_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: fingering cycle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = cycle_fingering_on_selection(&notes, track_id, &indexes) else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let target = outcome.target;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Fingering cycle FAILED".to_owned()
            } else {
                format!(
                    "Fingering cycle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        status.set(if target == 0 {
            if skipped_note == 0 {
                format!("FINGERING CLEARED FROM {changed_count} NOTES")
            } else {
                format!(
                    "FINGERING CLEARED FROM {changed_count} NOTES; \
                     {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                )
            }
        } else if skipped_note == 0 {
            format!("FINGERING {target} ON {changed_count} NOTES")
        } else {
            format!(
                "FINGERING {target} ON {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_let_ring_on_selection`]: the new list plus
/// the indexes whose let-ring flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoLetRingOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the let-ring flag (batch 526) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the fermata precedent).
pub(in crate::ameui) fn set_let_ring_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    let_ring: bool,
) -> Option<PianoLetRingOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.let_ring != let_ring {
                note.let_ring = let_ring;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoLetRingOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the let-ring flag on the effective selection through
/// the shared whole-list `replace_notes` commit — one undo
/// transaction (batch 526; the fermata sibling). The target
/// is `true` unless every selected note on this track already
/// carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_let_ring_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: let-ring toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_let_ring = !on_track.iter().all(|note| note.let_ring);
    let Some(outcome) = set_let_ring_on_selection(&notes, track_id, &indexes, target_let_ring)
    else {
        feedback.set(Some("Let-ring toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Let-ring toggle FAILED".to_owned()
            } else {
                format!(
                    "Let-ring toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_let_ring {
            "LET-RING MARKED ON"
        } else {
            "LET-RING CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_slash_head_on_selection`]: the new list
/// plus the indexes whose slash-head flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoSlashHeadOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the slash-head flag (batch 531) on every
/// selected note on `track_id`. Other-track selections pass
/// through untouched. Returns `None` when nothing would change
/// (the fermata precedent).
pub(in crate::ameui) fn set_slash_head_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    slash_head: bool,
) -> Option<PianoSlashHeadOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.slash_head != slash_head {
                note.slash_head = slash_head;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoSlashHeadOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the slash-head flag on the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 531; the fermata sibling). The
/// target is `true` unless every selected note on this track
/// already carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_slash_head_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some("Arrange locked: slash-head toggle refused".to_owned()));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_slash = !on_track.iter().all(|note| note.slash_head);
    let Some(outcome) = set_slash_head_on_selection(&notes, track_id, &indexes, target_slash)
    else {
        feedback.set(Some("Slash-head toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Slash-head toggle FAILED".to_owned()
            } else {
                format!(
                    "Slash-head toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_slash {
            "SLASH HEAD MARKED ON"
        } else {
            "SLASH HEAD CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`cycle_string_number_on_selection`]: the new
/// list, the changed indexes, and the string now applied.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoStringNumberOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
    pub target: u8,
}

/// Cycles the string number (batch 532) over the on-track
/// selection: the target is one past the first on-track
/// selected note's current number in onset order (0 none ->
/// 1..=6 -> back to none), applied to every selected note on
/// the track. Other-track selections pass through untouched.
/// Returns `None` when no selected note sits on `track_id`.
pub(in crate::ameui) fn cycle_string_number_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
) -> Option<PianoStringNumberOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut on_track: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|index| {
            notes
                .get(*index)
                .is_some_and(|note| note.track_id == track_id)
        })
        .collect();
    on_track.sort_by(|&a, &b| {
        notes[a]
            .start_beat
            .total_cmp(&notes[b].start_beat)
            .then_with(|| notes[b].pitch.cmp(&notes[a].pitch))
    });
    on_track.dedup();
    let first = *on_track.first()?;
    let target = (notes[first].string_number % 7 + 1) % 7;
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for index in on_track {
        if out[index].string_number != target {
            out[index].string_number = target;
            changed_indexes.push(index);
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoStringNumberOutcome {
            notes: out,
            changed_indexes,
            target,
        })
    }
}

/// Cycles the string number on the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 532; the fingering sibling).
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn cycle_string_number_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some(
            "Arrange locked: string-number cycle refused".to_owned(),
        ));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let Some(outcome) = cycle_string_number_on_selection(&notes, track_id, &indexes) else {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    };
    let target = outcome.target;
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "String-number cycle FAILED".to_owned()
            } else {
                format!(
                    "String-number cycle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        status.set(if target == 0 {
            if skipped_note == 0 {
                format!("STRING NUMBER CLEARED FROM {changed_count} NOTES")
            } else {
                format!(
                    "STRING NUMBER CLEARED FROM {changed_count} NOTES; \
                     {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
                )
            }
        } else if skipped_note == 0 {
            format!("STRING {target} ON {changed_count} NOTES")
        } else {
            format!(
                "STRING {target} ON {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// Outcome of [`set_parenthesized_on_selection`]: the new list
/// plus the indexes whose parenthesized flag actually changed.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoParenthesizedOutcome {
    pub notes: Vec<PianoNote>,
    pub changed_indexes: Vec<usize>,
}

/// Sets (or clears) the parenthesized flag (batch 533) on
/// every selected note on `track_id`. Other-track selections
/// pass through untouched. Returns `None` when nothing would
/// change (the fermata precedent).
pub(in crate::ameui) fn set_parenthesized_on_selection(
    notes: &[PianoNote],
    track_id: u32,
    selected: &[usize],
    parenthesized: bool,
) -> Option<PianoParenthesizedOutcome> {
    if track_id == 0 || selected.is_empty() {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed_indexes: Vec<usize> = Vec::new();
    for &index in selected {
        if let Some(note) = out.get_mut(index) {
            if note.track_id == track_id && note.parenthesized != parenthesized {
                note.parenthesized = parenthesized;
                changed_indexes.push(index);
            }
        }
    }
    if changed_indexes.is_empty() {
        None
    } else {
        Some(PianoParenthesizedOutcome {
            notes: out,
            changed_indexes,
        })
    }
}

/// Toggles the parenthesized flag on the effective selection
/// through the shared whole-list `replace_notes` commit — one
/// undo transaction (batch 533; the fermata sibling). The
/// target is `true` unless every selected note on this track
/// already carries the mark, in which case it clears.
#[allow(clippy::too_many_arguments)]
pub(in crate::ameui) fn toggle_parenthesized_on_selected_notes(
    core: &HirariCore,
    notes_state: &State<Vec<PianoNote>>,
    selected_note: &State<Option<usize>>,
    selected_notes: &State<Vec<usize>>,
    piano_track: &State<u32>,
    arrange_locked: &State<bool>,
    feedback: &State<Option<String>>,
    status: &State<String>,
) {
    if arrange_locked.get() {
        feedback.set(Some(
            "Arrange locked: parenthesized toggle refused".to_owned(),
        ));
        return;
    }
    let track_id = piano_track.get();
    if track_id == 0 {
        return;
    }
    let mut indexes = selected_notes.get();
    if let Some(primary) = selected_note.get() {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        feedback.set(Some("No note selected".to_owned()));
        return;
    }
    let notes = notes_state.get();
    let skipped_note = selected_other_track_indexes(&notes, track_id, &indexes).len();
    let on_track: Vec<&PianoNote> = indexes
        .iter()
        .filter_map(|index| notes.get(*index))
        .filter(|note| note.track_id == track_id)
        .collect();
    if on_track.is_empty() {
        feedback.set(Some(format!(
            "No selected note on this track; \
             {skipped_note} selected on other tracks skipped"
        )));
        return;
    }
    let target_parenthesized = !on_track.iter().all(|note| note.parenthesized);
    let Some(outcome) =
        set_parenthesized_on_selection(&notes, track_id, &indexes, target_parenthesized)
    else {
        feedback.set(Some("Parenthesized toggle FAILED".to_owned()));
        return;
    };
    let changed_count = outcome.changed_indexes.len();
    let primary_before = selected_note.get();
    let retained_indexes: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| *index < notes.len())
        .collect();
    let retained_expected: Vec<PianoNote> = retained_indexes
        .iter()
        .map(|index| outcome.notes[*index].clone())
        .collect();
    let feedback_before = feedback.get();
    let applied = replace_notes(core, notes_state, outcome.notes, Some(feedback));
    let undo_commit_failed = !applied
        && feedback.get() != feedback_before
        && feedback
            .get()
            .is_some_and(|msg| msg.contains("applied but undo commit FAILED"));
    if !applied && !undo_commit_failed {
        if feedback.get() == feedback_before {
            feedback.set(Some(if skipped_note == 0 {
                "Parenthesized toggle FAILED".to_owned()
            } else {
                format!(
                    "Parenthesized toggle FAILED; \
                     {skipped_note} selected on other tracks skipped"
                )
            }));
        }
        return;
    }
    let republished = notes_state.get();
    let located = locate_notes_by_value(&republished, &retained_expected);
    let new_primary = primary_before.and_then(|primary| {
        retained_indexes
            .iter()
            .position(|index| *index == primary)
            .and_then(|position| located[position])
    });
    let retained_new: Vec<usize> = located
        .into_iter()
        .flatten()
        .filter(|index| Some(*index) != new_primary)
        .collect();
    selected_note.set(new_primary);
    selected_notes.set(retained_new);
    if applied {
        let verb = if target_parenthesized {
            "PARENTHESIZED MARKED ON"
        } else {
            "PARENTHESIZED CLEARED FROM"
        };
        status.set(if skipped_note == 0 {
            format!("{verb} {changed_count} NOTES")
        } else {
            format!(
                "{verb} {changed_count} NOTES; \
                 {skipped_note} SELECTED ON OTHER TRACKS SKIPPED"
            )
        });
    }
}

/// The locator identity shared by [`locate_notes_by_value`] and the
/// split-produced reservation below: track, pitch, velocity and
/// articulation exactly, start and length within the 0.01-beat
/// tolerance the engine round-trip quantizes to.
fn note_matches_by_value(candidate: &PianoNote, expected: &PianoNote) -> bool {
    candidate.track_id == expected.track_id
        && candidate.pitch == expected.pitch
        && candidate.velocity == expected.velocity
        && candidate.articulation == expected.articulation
        && (candidate.start_beat - expected.start_beat).abs() < 0.01
        && (candidate.length_beats - expected.length_beats).abs() < 0.01
}

/// Stricter reservation identity for a split-produced half: the
/// locator identity plus every other field equal (lyric, region,
/// curves, … all carried into the half by the split), with only
/// start/length allowed their 0.01-beat round-trip tolerance. Used
/// first when reserving produced halves so a retained twin that
/// merely shares the locator identity (a different lyric, say) is
/// not the occurrence reserved while the real half stays claimable.
fn produced_note_matches(candidate: &PianoNote, produced: &PianoNote) -> bool {
    if !note_matches_by_value(candidate, produced) {
        return false;
    }
    let mut exact = produced.clone();
    exact.start_beat = candidate.start_beat;
    exact.length_beats = candidate.length_beats;
    *candidate == exact
}

/// Locates each `expected` note in `republished` by value, claiming
/// matches so duplicates stay distinct (the paste/duplicate
/// relocation precedent in view.rs): the republish sorts by
/// track/start/pitch, so pre-edit indexes do not carry over, but an
/// unsplit note's identity does. One result per expected note, in
/// order; `None` when no unclaimed match remains.
pub(in crate::ameui) fn locate_notes_by_value(
    republished: &[PianoNote],
    expected: &[PianoNote],
) -> Vec<Option<usize>> {
    locate_notes_by_value_excluding_split_produced(republished, expected, &[])
}

/// [`locate_notes_by_value`] for split retention, additionally
/// reserving one republished occurrence per note in
/// `split_produced` (the halves [`split_notes_at_beat_detailed`]
/// minted, threaded through
/// [`PianoSplitOutcome::split_produced_notes`]) so a produced half
/// can never be claimed in place of a retained note. Without this a
/// retained note starting exactly at the cut with the split note's
/// pitch/velocity/articulation — and the second half's length —
/// matches the half by value and, appearing earlier in scan order,
/// steals the claim, landing the retained selection on the half.
///
/// Reservation is a multiset exclusion, not a blanket ban on the
/// halves' identity: exactly one occurrence per produced half is
/// reserved, so a retained note value-identical to a half still
/// claims the *other* identical occurrence. Reservation prefers an
/// exact produced match ([`produced_note_matches`]) and falls back
/// to the locator identity ([`note_matches_by_value`]) for halves
/// whose other fields the round-trip altered. Identical-duplicate
/// claiming semantics are otherwise unchanged from
/// [`locate_notes_by_value`].
pub(in crate::ameui) fn locate_notes_by_value_excluding_split_produced(
    republished: &[PianoNote],
    expected: &[PianoNote],
    split_produced: &[PianoNote],
) -> Vec<Option<usize>> {
    let mut claimed = vec![false; republished.len()];
    let mut reserved = vec![false; republished.len()];
    let mut produced_reserved = vec![false; split_produced.len()];
    for exact_pass in [true, false] {
        for (produced_index, produced) in split_produced.iter().enumerate() {
            if produced_reserved[produced_index] {
                continue;
            }
            let hit = republished.iter().enumerate().find(|(index, note)| {
                !reserved[*index]
                    && if exact_pass {
                        produced_note_matches(note, produced)
                    } else {
                        note_matches_by_value(note, produced)
                    }
            });
            if let Some((index, _)) = hit {
                reserved[index] = true;
                produced_reserved[produced_index] = true;
            }
        }
    }
    expected
        .iter()
        .map(|expected| {
            let hit = republished.iter().enumerate().find(|(index, note)| {
                !claimed[*index] && !reserved[*index] && note_matches_by_value(note, expected)
            });
            hit.map(|(index, _)| {
                claimed[index] = true;
                index
            })
        })
        .collect()
}

/// Which controller lane occupies the strip below the roll
/// (round-13 F5 UI). Exactly ONE lane is visible at a time in this
/// wave — there are no stacked lanes: the strip (sized by
/// [`PIANO_VELOCITY_LANE`]) becomes the selected lane, with velocity
/// remaining the default (today's lane).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ameui) enum PianoControllerLane {
    Velocity,
    PitchBend,
    Mod,
    Expression,
    /// The selected note's own expression curve for the cycled parameter
    /// (a graphical Note Expression editor lane, not a clip controller
    /// lane: dragging writes the note's expression points through the core).
    NoteExpression,
}

impl PianoControllerLane {
    pub(in crate::ameui) const ALL: [Self; 5] = [
        Self::Velocity,
        Self::PitchBend,
        Self::Mod,
        Self::Expression,
        Self::NoteExpression,
    ];

    pub(in crate::ameui) fn label(self) -> &'static str {
        match self {
            Self::Velocity => "VELOCITY",
            Self::PitchBend => "PITCHBEND",
            Self::Mod => "MOD",
            Self::Expression => "EXPRESSION",
            Self::NoteExpression => "NOTE EXPR",
        }
    }

    /// Name used in commit feedback; CC lanes name their controller.
    pub(in crate::ameui) fn commit_label(self) -> &'static str {
        match self {
            Self::Velocity => "VELOCITY",
            Self::PitchBend => "PITCHBEND",
            Self::Mod => "MOD CC1",
            Self::Expression => "EXPRESSION CC11",
            Self::NoteExpression => "NOTE EXPRESSION",
        }
    }

    pub(in crate::ameui) fn kind(
        self,
    ) -> Option<hirari_core_bridge::project_contracts::ClipControllerKind> {
        use hirari_core_bridge::project_contracts::ClipControllerKind;
        match self {
            Self::Velocity | Self::NoteExpression => None,
            Self::PitchBend => Some(ClipControllerKind::PitchBend),
            Self::Mod => Some(ClipControllerKind::Cc { number: 1 }),
            Self::Expression => Some(ClipControllerKind::Cc { number: 11 }),
        }
    }

    pub(in crate::ameui) fn next(self) -> Self {
        let index = Self::ALL.iter().position(|lane| *lane == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub(in crate::ameui) fn selector_action(self) -> &'static str {
        match self {
            Self::Velocity => "piano.controller_lane.velocity",
            Self::PitchBend => "piano.controller_lane.pitchbend",
            Self::Mod => "piano.controller_lane.mod_cc1",
            Self::Expression => "piano.controller_lane.expression_cc11",
            Self::NoteExpression => "piano.controller_lane.note_expression",
        }
    }
}

// Selected controller lane. Thread-local like the ghost-notes toggle
// above (editor-local display choice, single UI thread); switching it
// repaints via the feedback-set idiom at the selector site. Default
// VELOCITY, i.e. today's lane.
thread_local! {
    static PIANO_CONTROLLER_LANE: std::cell::Cell<PianoControllerLane> =
        const { std::cell::Cell::new(PianoControllerLane::Velocity) };
    /// In-flight controller-lane stroke (preview only until release).
    static PIANO_CONTROLLER_DRAG: std::cell::RefCell<Option<PianoControllerDrag>> =
        const { std::cell::RefCell::new(None) };
}

pub(in crate::ameui) fn piano_controller_lane() -> PianoControllerLane {
    PIANO_CONTROLLER_LANE.with(|cell| cell.get())
}

pub(in crate::ameui) fn set_piano_controller_lane(
    lane: PianoControllerLane,
) -> PianoControllerLane {
    PIANO_CONTROLLER_LANE.with(|cell| cell.set(lane));
    lane
}

/// One drawn point of a controller-lane stroke. `column_x` is the
/// canvas-local pixel column it was drawn at: thinning keeps at most
/// one point per column, and the commit merge drops pre-existing
/// events in a touched column (see `apply_controller_stroke`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::ameui) struct PianoControllerStrokePoint {
    pub(in crate::ameui) column_x: i32,
    pub(in crate::ameui) beat: f64,
    pub(in crate::ameui) value: i32,
}

/// In-flight click-drag in a controller lane (pitch bend / CC), held
/// until release commits it as one whole-lane core replace. The
/// velocity lane keeps its own live-note drag; this state serves the
/// non-velocity lanes only.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoControllerDrag {
    pub(in crate::ameui) track_id: u32,
    pub(in crate::ameui) region_id: u32,
    pub(in crate::ameui) lane: PianoControllerLane,
    pub(in crate::ameui) last_x: f64,
    pub(in crate::ameui) last_y: f64,
    pub(in crate::ameui) points: Vec<PianoControllerStrokePoint>,
}

impl PianoControllerDrag {
    pub(in crate::ameui) fn new(
        track_id: u32,
        region_id: u32,
        lane: PianoControllerLane,
        x: f64,
        y: f64,
        point: PianoControllerStrokePoint,
    ) -> Self {
        Self {
            track_id,
            region_id,
            lane,
            last_x: x,
            last_y: y,
            points: vec![point],
        }
    }
}

pub(in crate::ameui) fn piano_controller_drag_snapshot() -> Option<PianoControllerDrag> {
    PIANO_CONTROLLER_DRAG.with(|cell| cell.borrow().clone())
}

pub(in crate::ameui) fn begin_piano_controller_drag(drag: PianoControllerDrag) {
    PIANO_CONTROLLER_DRAG.with(|cell| *cell.borrow_mut() = Some(drag));
}

pub(in crate::ameui) fn take_piano_controller_drag() -> Option<PianoControllerDrag> {
    PIANO_CONTROLLER_DRAG.with(|cell| cell.borrow_mut().take())
}

pub(in crate::ameui) fn with_piano_controller_drag<R>(
    f: impl FnOnce(&mut PianoControllerDrag) -> R,
) -> Option<R> {
    PIANO_CONTROLLER_DRAG.with(|cell| cell.borrow_mut().as_mut().map(f))
}

/// The expression parameter the NOTE EXPRESSION lane edits (a UI display
/// choice; the EXPR PARAM button cycles it; default Timbre).
thread_local! {
    static PIANO_NOTE_EXPRESSION_PARAMETER: std::cell::Cell<
        hirari_core_bridge::mpe::NoteExpressionParameter,
    > = const { std::cell::Cell::new(hirari_core_bridge::mpe::NoteExpressionParameter::Timbre) };
    /// In-flight NOTE EXPRESSION lane stroke: previewed live and committed
    /// as one core expression-curve replace on release.
    static PIANO_NOTE_EXPRESSION_DRAG: std::cell::RefCell<Option<PianoNoteExpressionDrag>> =
        const { std::cell::RefCell::new(None) };
}

pub(in crate::ameui) fn piano_note_expression_parameter(
) -> hirari_core_bridge::mpe::NoteExpressionParameter {
    PIANO_NOTE_EXPRESSION_PARAMETER.with(|cell| cell.get())
}

pub(in crate::ameui) fn set_piano_note_expression_parameter(
    parameter: hirari_core_bridge::mpe::NoteExpressionParameter,
) {
    PIANO_NOTE_EXPRESSION_PARAMETER.with(|cell| cell.set(parameter));
}

pub(in crate::ameui) fn piano_note_expression_parameter_label(
    parameter: hirari_core_bridge::mpe::NoteExpressionParameter,
) -> String {
    use hirari_core_bridge::mpe::NoteExpressionParameter;
    match parameter {
        NoteExpressionParameter::Pitch => "PITCH".to_owned(),
        NoteExpressionParameter::Pressure => "PRESSURE".to_owned(),
        NoteExpressionParameter::Timbre => "TIMBRE".to_owned(),
        NoteExpressionParameter::Controller(controller) => format!("CC{controller}"),
    }
}

/// Cycles the NOTE EXPRESSION lane parameter: Pitch -> Pressure ->
/// Timbre -> Controller(74) -> Pitch.
pub(in crate::ameui) fn cycle_piano_note_expression_parameter(
) -> hirari_core_bridge::mpe::NoteExpressionParameter {
    use hirari_core_bridge::mpe::NoteExpressionParameter;
    let next = match piano_note_expression_parameter() {
        NoteExpressionParameter::Pitch => NoteExpressionParameter::Pressure,
        NoteExpressionParameter::Pressure => NoteExpressionParameter::Timbre,
        NoteExpressionParameter::Timbre => NoteExpressionParameter::Controller(74),
        NoteExpressionParameter::Controller(_) => NoteExpressionParameter::Pitch,
    };
    set_piano_note_expression_parameter(next);
    next
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::ameui) struct PianoNoteExpressionStrokePoint {
    pub(in crate::ameui) column_x: i32,
    pub(in crate::ameui) beat: f64,
    pub(in crate::ameui) value: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::ameui) struct PianoNoteExpressionDrag {
    pub(in crate::ameui) track_id: u32,
    pub(in crate::ameui) start_sample: u64,
    pub(in crate::ameui) pitch: u8,
    pub(in crate::ameui) length_samples: u64,
    pub(in crate::ameui) parameter: hirari_core_bridge::mpe::NoteExpressionParameter,
    /// Shift-drag draws a straight line from the press point to the
    /// pointer instead of a freehand stroke.
    pub(in crate::ameui) line: bool,
    pub(in crate::ameui) last_x: f64,
    pub(in crate::ameui) points: Vec<PianoNoteExpressionStrokePoint>,
}

pub(in crate::ameui) fn piano_note_expression_drag_snapshot() -> Option<PianoNoteExpressionDrag> {
    PIANO_NOTE_EXPRESSION_DRAG.with(|cell| cell.borrow().clone())
}

pub(in crate::ameui) fn begin_piano_note_expression_drag(drag: PianoNoteExpressionDrag) {
    PIANO_NOTE_EXPRESSION_DRAG.with(|cell| *cell.borrow_mut() = Some(drag));
}

pub(in crate::ameui) fn take_piano_note_expression_drag() -> Option<PianoNoteExpressionDrag> {
    PIANO_NOTE_EXPRESSION_DRAG.with(|cell| cell.borrow_mut().take())
}

pub(in crate::ameui) fn with_piano_note_expression_drag<R>(
    f: impl FnOnce(&mut PianoNoteExpressionDrag) -> R,
) -> Option<R> {
    PIANO_NOTE_EXPRESSION_DRAG.with(|cell| cell.borrow_mut().as_mut().map(f))
}

/// Lane y for a normalized note-expression value (-1 at the bottom, +1 at
/// the top).
pub(in crate::ameui) fn lane_y_for_note_expression(canvas_height: f32, value: f32) -> f32 {
    let rect = piano_lane_rect(canvas_height);
    let normalized = value.clamp(-1.0, 1.0) * 0.5 + 0.5;
    rect.span_top + (1.0 - normalized) * rect.travel
}

/// Normalized note-expression value at a lane y (inverse of
/// `lane_y_for_note_expression`), clamped to -1..=1.
pub(in crate::ameui) fn note_expression_at_lane_y(canvas_height: f32, y: f32) -> f32 {
    let rect = piano_lane_rect(canvas_height);
    if !(rect.travel > 0.0) {
        return if y <= rect.span_top { 1.0 } else { -1.0 };
    }
    let normalized = (1.0 - (y - rect.span_top) / rect.travel).clamp(0.0, 1.0);
    (normalized * 2.0 - 1.0).clamp(-1.0, 1.0)
}

/// Region scope for the controller lane painted under the roll.
///
/// Scoping decision (round-13 F5 UI): the roll itself is
/// track-scoped, not clip-scoped — `draw_piano` and the pointer
/// filters only ever match `track_id`, so notes from several
/// `region_id`s (and legacy track-scoped notes with `region_id == 0`)
/// coexist in one roll and are edited across regions. The lane
/// follows the notes: it is the track lane, `region_id == 0`.
/// Clip-bound lanes (`region_id > 0`) exist in core for a future
/// clip-scoped roll; this roll does not narrow to one clip, so it
/// must not paint or overwrite a single clip's lane either.
pub(in crate::ameui) fn piano_controller_lane_region(notes: &[PianoNote], track_id: u32) -> u32 {
    let _ = (notes, track_id);
    0
}

/// Lane y for a CC value (0 at the lane bottom, 127 at the top) — the
/// velocity-bar mapping, so a CC lane and the velocity lane share one
/// geometry.
pub(in crate::ameui) fn lane_y_for_cc(canvas_height: f32, value: i32) -> f32 {
    let rect = piano_lane_rect(canvas_height);
    rect.span_top + (1.0 - value.clamp(0, 127) as f32 / 127.0) * rect.travel
}

/// CC value a lane y maps to (the velocity inverse).
pub(in crate::ameui) fn cc_at_lane_y(canvas_height: f32, y: f32) -> i32 {
    i32::from(velocity_at_lane_y(canvas_height, y))
}

/// Lane y for a signed pitch-bend value: center-zero, `-8192` at the
/// lane bottom, `+8191` a hair below the top (one LSB short of the
/// exact top, keeping 0 at the exact center).
pub(in crate::ameui) fn lane_y_for_pitch_bend(canvas_height: f32, value: i32) -> f32 {
    let rect = piano_lane_rect(canvas_height);
    let normalized = value.clamp(-8192, 8191) as f32 / 8192.0 * 0.5 + 0.5;
    rect.span_top + (1.0 - normalized) * rect.travel
}

/// Pitch-bend value a lane y maps to (inverse of
/// `lane_y_for_pitch_bend`).
pub(in crate::ameui) fn pitch_bend_at_lane_y(canvas_height: f32, y: f32) -> i32 {
    let rect = piano_lane_rect(canvas_height);
    if !(rect.travel > 0.0) {
        // Collapsed lane (zero travel): saturate like
        // `velocity_at_lane_y` — +8191 at/above the span point,
        // -8192 below it; centre zero is unreachable with no travel.
        return if y <= rect.span_top { 8191 } else { -8192 };
    }
    let normalized = (1.0 - (y - rect.span_top) / rect.travel).clamp(0.0, 1.0);
    ((normalized * 2.0 - 1.0) * 8192.0)
        .round()
        .clamp(-8192.0, 8191.0) as i32
}

/// Lane y for `value` on `lane` (velocity values ride the CC mapping).
pub(in crate::ameui) fn controller_lane_y(
    canvas_height: f32,
    lane: PianoControllerLane,
    value: i32,
) -> f32 {
    match lane {
        PianoControllerLane::PitchBend => lane_y_for_pitch_bend(canvas_height, value),
        PianoControllerLane::Velocity
        | PianoControllerLane::Mod
        | PianoControllerLane::Expression
        | PianoControllerLane::NoteExpression => lane_y_for_cc(canvas_height, value),
    }
}

/// Lane value at a pointer y on `lane`.
pub(in crate::ameui) fn controller_value_at_lane_y(
    canvas_height: f32,
    lane: PianoControllerLane,
    y: f32,
) -> i32 {
    match lane {
        PianoControllerLane::PitchBend => pitch_bend_at_lane_y(canvas_height, y),
        PianoControllerLane::Velocity
        | PianoControllerLane::Mod
        | PianoControllerLane::Expression
        | PianoControllerLane::NoteExpression => cc_at_lane_y(canvas_height, y),
    }
}

/// Value the flat baseline paints at for `lane`: pitch-bend center
/// zero, CC/velocity zero. An empty lane draws this baseline across
/// the roll width so the lane still reads as present.
pub(in crate::ameui) fn controller_lane_baseline_value(_lane: PianoControllerLane) -> i32 {
    0
}

/// Converts stroke points (beat domain) to lane contracts (sample
/// domain) through `beats_to_samples`.
pub(in crate::ameui) fn controller_stroke_events(
    points: &[PianoControllerStrokePoint],
    track_id: u32,
    region_id: u32,
    kind: hirari_core_bridge::project_contracts::ClipControllerKind,
    beats_to_samples: impl Fn(f64) -> u64,
) -> Vec<hirari_core_bridge::project_contracts::ClipControllerEventContract> {
    points
        .iter()
        .map(
            |point| hirari_core_bridge::project_contracts::ClipControllerEventContract {
                track_id,
                region_id,
                kind,
                sample: beats_to_samples(point.beat.max(0.0)),
                value: point.value,
            },
        )
        .collect()
}

/// Merges a drawn stroke into the lane's existing events for the
/// whole-lane replace: existing events whose pixel column was
/// touched by the stroke are overwritten (dropped), untouched
/// events survive, and stroke events win on an exact sample too.
/// Sorted by sample, at most one event per sample.
pub(in crate::ameui) fn apply_controller_stroke(
    existing: Vec<hirari_core_bridge::project_contracts::ClipControllerEventContract>,
    stroke_events: Vec<hirari_core_bridge::project_contracts::ClipControllerEventContract>,
    stroke_columns: &[i32],
    column_for_existing: impl Fn(
        &hirari_core_bridge::project_contracts::ClipControllerEventContract,
    ) -> i32,
) -> Vec<hirari_core_bridge::project_contracts::ClipControllerEventContract> {
    let mut by_sample = std::collections::BTreeMap::<
        u64,
        hirari_core_bridge::project_contracts::ClipControllerEventContract,
    >::new();
    for event in existing {
        if !stroke_columns.contains(&column_for_existing(&event)) {
            by_sample.insert(event.sample, event);
        }
    }
    for event in stroke_events {
        by_sample.insert(event.sample, event);
    }
    by_sample.into_values().collect()
}

/// Font size for the pitch-row and bar-number overlay labels.
pub(in crate::ameui) const PIANO_LABEL_FONT_SIZE: f32 = 9.0;
/// Height of the dark backing pill behind an overlay label. The width is
/// measured from the actual text (`measure_text`) plus padding; the height
/// is capped at the spacing to the next label so a pill never reaches the
/// following labelled row.
pub(in crate::ameui) const PIANO_LABEL_BACKING_HEIGHT: f64 = 12.0;
/// Minimum horizontal spacing between drawn bar numbers. Below this the
/// numbers (plus their backing pills) would merge into each other, so the
/// helper keeps every Nth bar instead; the bar gridlines still draw for
/// every bar.
pub(in crate::ameui) const PIANO_BAR_LABEL_MIN_SPACING_PX: f32 = 16.0;

/// Bar numbers to draw inside the roll for a window of `timeline_end_beats`,
/// thinned so successive numbers stay at least
/// [`PIANO_BAR_LABEL_MIN_SPACING_PX`] apart at `px_per_beat`. Bars come from
/// `arrangement_measure_starts`, so meter changes already honour the active
/// numerator/denominator (via `time_signature_at` semantics upstream) and
/// numbering continues across them. Degenerate scales keep only the first
/// bar instead of painting an unreadable row of numbers.
pub(in crate::ameui) fn piano_bar_labels(
    bars: &[MeasureStart],
    timeline_end_beats: f32,
    px_per_beat: f32,
) -> Vec<(f32, i32)> {
    let end = if timeline_end_beats.is_finite() {
        timeline_end_beats.max(0.0)
    } else {
        0.0
    };
    let mut labels = Vec::new();
    let mut last_beat: Option<f32> = None;
    for bar in bars {
        if !bar.beat.is_finite() || bar.beat < 0.0 || bar.beat >= end || bar.number <= 0 {
            continue;
        }
        if let Some(previous) = last_beat {
            if bar.beat <= previous {
                continue;
            }
            let spacing_px = (bar.beat - previous) * px_per_beat.max(0.0);
            if spacing_px < PIANO_BAR_LABEL_MIN_SPACING_PX {
                continue;
            }
        }
        labels.push((bar.beat, bar.number));
        last_beat = Some(bar.beat);
    }
    labels
}

/// Pitch distance between successive row labels. MIDI labels only the C
/// rows (12 semitones apart) in every mode. Drum mode labels every row
/// while rows are at least 12px tall, and only every 4th row below that:
/// at ~7.5px rows a 9px label per row overlaps its neighbours into mush,
/// while every 4th row spaces the labels ~30px apart.
pub(in crate::ameui) fn piano_pitch_label_spacing_pitches(
    geometry: &PianoRollGeometry,
    drum: bool,
) -> u32 {
    if drum && geometry.px_per_pitch < 12.0 {
        4
    } else if drum {
        1
    } else {
        12
    }
}

/// `(pitch, label)` for every labelled row in the visible pitch window.
/// MIDI mode labels every C (`pitch % 12 == 0`, octave included) in the
/// window; drum mode follows
/// [`piano_pitch_label_spacing_pitches`], anchoring the every-4th-row
/// thinning at the bottom row of the window so labels stay evenly spaced
/// for the whole window.
pub(in crate::ameui) fn piano_pitch_labels(
    geometry: &PianoRollGeometry,
    drum: bool,
    drum_lane_names: &[crate::ui_shared::arrange_model::ArrangeDrumLaneName],
) -> Vec<(u8, String)> {
    let spacing = piano_pitch_label_spacing_pitches(geometry, drum);
    let mut labels = Vec::new();
    for pitch in geometry.bottom_pitch..=geometry.top_pitch {
        if drum {
            let row_index = u32::from(pitch - geometry.bottom_pitch);
            if row_index % spacing == 0 {
                // Batch 602: custom overrides win over the GM table.
                let label = drum_lane_names
                    .iter()
                    .find(|lane| lane.pitch == pitch)
                    .map(|lane| lane.name.clone())
                    .unwrap_or_else(|| {
                        hirari_core_bridge::piano_roll_editor::drum_lane_label(pitch).to_owned()
                    });
                labels.push((pitch, label));
            }
        } else if pitch % 12 == 0 {
            labels.push((pitch, midi_pitch_label(pitch)));
        }
    }
    labels
}

impl HirariAmeApp {
    pub(in crate::ameui) fn draw_piano(
        &mut self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {
        let x0 = f64::from(bounds.x);
        let y0 = f64::from(bounds.y);
        let _ = y0;
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let track_id = self.piano_track.get();
        let notes = self.piano_notes.get();
        let drum = self.drum_mode.get();
        // Geometry fit: the edited track only, unless ghost notes are on —
        // then every track's notes join the fit so ghosts never clip
        // outside the window (the roll reframes on toggle, Cubase-style;
        // toggling ghosts off restores the tight active-track fit).
        let visible: Vec<PianoNote> = notes
            .iter()
            .filter(|note| {
                (ghost_notes_enabled() || note.track_id == track_id)
                    && !(drum && !(35..=81).contains(&note.pitch))
            })
            .cloned()
            .collect();
        let timeline_end = self.timeline_end_beats.get();
        self.piano_canvas_height = bounds.height;
        // Bar starts for the in-roll bar ruler below — resolved before
        // the geometry because the follow window's page-flip snaps to
        // a bar start (the notation hysteresis in `draw_notation.rs`).
        // The refresh cadence already publishes meter-aware measure
        // starts (numerator/denominator honoured, numbering
        // continuous); recompute from the engine's raw signature
        // events only on the first frames before that state lands,
        // falling back to the arrangement default 4/4.
        let bar_starts: Vec<MeasureStart> = {
            let stored = self.measure_starts.get();
            if stored.is_empty() {
                let events = self
                    .core
                    .as_ref()
                    .map(|core| core.get_time_signature_events())
                    .unwrap_or_default();
                arrangement_measure_starts(&events, timeline_end)
            } else {
                stored
            }
        };
        // Windowed follow (session view state in `PIANO_VIEW` above):
        // the resolved `(start, span)` replaces the historical
        // fit-to-entire-timeline span when follow is on or a manual
        // override is stashed, and is exactly `(0, timeline)` while
        // follow is off with no override. The geometry is fitted to
        // the span, then the shared window-start offset is set so the
        // pointer handler's hit tests (same stashed geometry) see the
        // same window the paint shows. `piano_roll_geometry` resets
        // the offset to 0 on construction, so this order matters.
        let playhead_beats = self.playhead_beats.get();
        let (window_start, window_span) =
            piano_resolve_and_remember(playhead_beats, &bar_starts, f64::from(timeline_end));
        let window_end = window_start + window_span;
        // The velocity lane owns the bottom strip; note rows fit above it so
        // the grid and the hit test share one geometry. The lane rect is
        // the single source of truth: the divider painted below, the
        // value mappings, and the pointer gate all derive from it.
        let lane_rect = piano_lane_rect(bounds.height);
        let geometry = piano_roll_geometry(
            bounds.width,
            bounds.height - lane_rect.lane_height,
            window_span as f32,
            &visible,
        );
        crate::ui_shared::arrange_model::set_piano_roll_window_start(window_start as f32);
        self.piano_geometry = geometry;
        let grid = Stroke::new(1.0);
        let x_for_beat = |beat: f32| x0 + f64::from(geometry.x_for_beat(beat));

        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().background, 255),
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );
        let step = arrange_canvas_geometry(bounds.width, bounds.height, timeline_end, 1, 1.0, 0.0)
            .beat_step;
        let step = f64::from(step);
        if step > 0.0 {
            let first_index = (window_start / step).ceil().max(0.0) as u32;
            let last_index = (window_end / step).ceil().max(0.0) as u32;
            for index in first_index..=last_index {
                let x = x_for_beat((index as f64 * step) as f32);
                scene.stroke(
                    &grid,
                    Affine::IDENTITY,
                    themed(context.theme().surface_border, 45),
                    None,
                    &Line::new((x, y0), (x, y0 + height)),
                );
            }
        }
        // Bar lines sit above the faint per-beat grid (alpha 45) so the
        // measure structure reads without zooming; the numbers themselves
        // are overlay text drawn after the notes at the end of the roll fit.
        for bar in &bar_starts {
            if !bar.beat.is_finite() || bar.beat < 0.0 || bar.beat > timeline_end {
                continue;
            }
            let x = x_for_beat(bar.beat);
            if x < x0 || x > x0 + width {
                continue;
            }
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                themed(context.theme().surface_border, 150),
                None,
                &Line::new((x, y0), (x, y0 + height)),
            );
        }
        // Horizontal pitch gridlines only here: the C lines read stronger
        // than the rest. The row labels themselves are drawn after the
        // notes (see the overlay pass below) so a note starting at beat 0
        // can no longer paint over them.
        for pitch in geometry.bottom_pitch..=geometry.top_pitch {
            let y = y0 + f64::from(geometry.y_for_pitch(pitch));
            let stronger = pitch % 12 == 0;
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                themed(
                    context.theme().surface_border,
                    if stronger { 90 } else { 35 },
                ),
                None,
                &Line::new((x0, y), (x0 + width, y)),
            );
        }
        // Ghost notes first (under everything): other tracks faint at a
        // plain low alpha — no dotted edge (that marks out-of-scale here)
        // and no edit previews. Pitch window follows the active track's
        // fitted geometry, so ghosts never paint off-grid.
        if ghost_notes_enabled() {
            for note in &notes {
                if !ghost_note_visible(
                    note,
                    track_id,
                    drum,
                    geometry.bottom_pitch,
                    geometry.top_pitch,
                ) {
                    continue;
                }
                let x = x_for_beat(note.start_beat);
                let note_width =
                    (f64::from(note.length_beats) * f64::from(geometry.px_per_beat)).max(2.0);
                if x + note_width < x0 || x > x0 + width {
                    continue;
                }
                let y = y0 + f64::from(geometry.y_for_pitch(note.pitch));
                let row_height = f64::from(geometry.px_per_pitch);
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().secondary_text, 64),
                    None,
                    &RoundedRect::new(x, y + 1.0, x + note_width, y + row_height - 1.0, 2.0),
                );
            }
        }
        // Notes are drawn from the full list so the edit preview can
        // find its note by global index; the preview (move/resize/add)
        // replaces the committed geometry until release.
        let step = 4.0 / self.arrange_snap_division.get().max(1.0);
        // Scale-aware ghosting: the project key ("Am" in the transport)
        // dims outside-scale notes, so wrong notes read at a glance.
        let scale_mode = self.core.as_ref().map(|core| {
            let mut probe = |pitch: u8| core.is_note_in_tonal_scale(i32::from(pitch));
            probe
        });
        let hover_note = self.piano_hover_note.get();
        let hover_controller = self.piano_hover_controller.get();
        let mut draw_note =
            |pitch: u8, start_beat: f32, length_beats: f32, velocity: u8, hovered: bool| {
                let x = x_for_beat(start_beat);
                let note_width =
                    (f64::from(length_beats) * f64::from(geometry.px_per_beat)).max(2.0);
                if x + note_width < x0 || x > x0 + width {
                    return;
                }
                let y = y0 + f64::from(geometry.y_for_pitch(pitch));
                let row_height = f64::from(geometry.px_per_pitch);
                let mut alpha = 90.0 + f64::from(velocity) * 80.0 / 127.0;
                // The engine's own pitch-class matcher owns the theory; the
                // display never re-implements scales.
                let ghost = scale_mode.as_ref().is_some_and(|in_scale| !in_scale(pitch));
                if ghost {
                    alpha *= 0.35;
                }
                if hovered {
                    alpha = (alpha + 18.0).min(255.0);
                }
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().accent, alpha as u8),
                    None,
                    &RoundedRect::new(x, y + 1.0, x + note_width, y + row_height - 1.0, 2.0),
                );
                if hovered {
                    scene.stroke(
                        &Stroke::new(1.2),
                        Affine::IDENTITY,
                        themed(context.theme().text, 135),
                        None,
                        &RoundedRect::new(x, y + 1.0, x + note_width, y + row_height - 1.0, 2.0),
                    );
                }
                if ghost {
                    // A dotted edge marks WHY the note is ghosted: not in scale.
                    scene.stroke(
                        &Stroke::new(0.8).with_dashes(0.0, [2.0, 2.0]),
                        Affine::IDENTITY,
                        themed(context.theme().secondary_text, 120),
                        None,
                        &RoundedRect::new(x, y + 1.0, x + note_width, y + row_height - 1.0, 2.0),
                    );
                }
            };
        for (global_index, note) in notes.iter().enumerate() {
            if note.track_id != track_id || (drum && !(35..=81).contains(&note.pitch)) {
                continue;
            }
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
                    if edit.copy && matches!(edit.kind, PianoEditKind::Move) {
                        draw_note(
                            edit.orig_pitch,
                            edit.orig_start,
                            length_beats,
                            note.velocity,
                            false,
                        );
                    }
                } else if let Some((_, other_pitch, other_start)) = edit
                    .others
                    .iter()
                    .find(|(index, _, _)| *index == global_index)
                    .copied()
                {
                    // Group drag: the rest of the selection previews from
                    // its own originals, ghosting the source on copy-drag.
                    if matches!(edit.kind, PianoEditKind::Move) {
                        if edit.copy {
                            draw_note(other_pitch, other_start, length_beats, note.velocity, false);
                        }
                        start_beat = (other_start + edit.delta_beats).max(0.0);
                        pitch = (i32::from(other_pitch) + edit.delta_pitches).clamp(0, 127) as u8;
                    }
                }
            }
            draw_note(
                pitch,
                start_beat,
                length_beats,
                note.velocity,
                hover_note == Some(global_index),
            );
        }
        if let Some(edit) = &self.piano_edit {
            if matches!(edit.kind, PianoEditKind::Add) {
                let start = (edit.orig_start / step).round() * step;
                draw_note(
                    edit.orig_pitch,
                    start.max(0.0),
                    edit.delta_beats.max(step),
                    100,
                    false,
                );
            }
        }
        // Multi-selection outlines: every selected note (primary plus
        // Shift extras) gets a bright frame so the group reads at a glance.
        let multi_notes = self.selected_notes.get();
        let primary_note = self.selected_note.get();
        for (global_index, note) in notes.iter().enumerate() {
            if note.track_id != track_id || (drum && !(35..=81).contains(&note.pitch)) {
                continue;
            }
            if primary_note != Some(global_index) && !multi_notes.contains(&global_index) {
                continue;
            }
            let x = x_for_beat(note.start_beat);
            let note_width =
                (f64::from(note.length_beats) * f64::from(geometry.px_per_beat)).max(2.0);
            if x + note_width < x0 || x > x0 + width {
                continue;
            }
            let y = y0 + f64::from(geometry.y_for_pitch(note.pitch));
            let row_height = f64::from(geometry.px_per_pitch);
            scene.stroke(
                &Stroke::new(1.5),
                Affine::IDENTITY,
                themed(context.theme().text, 255),
                None,
                &RoundedRect::new(x - 1.0, y, x + note_width + 1.0, y + row_height, 2.0),
            );
        }
        // Overlay labels, drawn after the notes and grid so they stay
        // legible over a beat-0 note: pitch row names at the left edge and
        // bar numbers along the top, each on a subtle dark surface pill
        // sized from the measured text. The pill height is capped at the
        // spacing to the next pitch label so short drum rows never let one
        // label's backing swallow the next labelled row.
        let label_spacing_px = f64::from(piano_pitch_label_spacing_pitches(&geometry, drum))
            * f64::from(geometry.px_per_pitch);
        let label_backing_height = PIANO_LABEL_BACKING_HEIGHT.min(label_spacing_px).max(1.0);
        let mut pitch_label_rects: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (pitch, label) in piano_pitch_labels(&geometry, drum, &self.drum_lane_names.get()) {
            let y = y0 + f64::from(geometry.y_for_pitch(pitch));
            let (text_width, _) =
                context.measure_text(&label, PIANO_LABEL_FONT_SIZE, &bounds, None);
            let backing_x = x0 + 1.0;
            let backing_right = (backing_x + f64::from(text_width) + 6.0).min(x0 + width);
            if backing_right <= backing_x {
                continue;
            }
            let backing_bottom = y + label_backing_height;
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().surface, 230),
                None,
                &RoundedRect::new(backing_x, y, backing_right, backing_bottom, 3.0),
            );
            pitch_label_rects.push((backing_x, y, backing_right, backing_bottom));
            context.draw_text_glyphs(
                scene,
                &bounds,
                &label,
                x0 + 2.0,
                y + 1.0,
                PIANO_LABEL_FONT_SIZE,
                context.theme().text,
                None,
            );
        }
        // Bar numbers along the top of the roll. A number that would land
        // on a pitch-label pill at the top-left corner (the top row is a
        // labelled C, or a drum lane name) is skipped rather than covering
        // either label; the bar gridline still marks the boundary.
        let mut last_bar_right: Option<f64> = None;
        for (beat, number) in piano_bar_labels(&bar_starts, timeline_end, geometry.px_per_beat) {
            if f64::from(beat) < window_start || f64::from(beat) >= window_end {
                continue;
            }
            let text = number.to_string();
            let x = x_for_beat(beat) + 2.0;
            let (text_width, _) = context.measure_text(&text, PIANO_LABEL_FONT_SIZE, &bounds, None);
            let backing_x = x - 1.0;
            let backing_y = y0 + 1.0;
            let backing_right = (backing_x + f64::from(text_width) + 6.0).min(x0 + width);
            let backing_bottom = backing_y + PIANO_LABEL_BACKING_HEIGHT;
            if backing_right <= backing_x {
                continue;
            }
            let overlaps_pitch = pitch_label_rects.iter().any(|&(x1, y1, x2, y2)| {
                backing_x < x2 && backing_right > x1 && backing_y < y2 && backing_bottom > y1
            });
            if overlaps_pitch || last_bar_right.is_some_and(|right| backing_x < right) {
                continue;
            }
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().surface, 210),
                None,
                &RoundedRect::new(backing_x, backing_y, backing_right, backing_bottom, 3.0),
            );
            last_bar_right = Some(backing_right);
            context.draw_text_glyphs(
                scene,
                &bounds,
                &text,
                x,
                y0 + 2.0,
                PIANO_LABEL_FONT_SIZE,
                context.theme().secondary_text,
                None,
            );
        }
        // Controller lane strip: velocity (one bar per note start,
        // drag writes notes live and one replace-commits on release)
        // or the selected pitch-bend/CC lane below — never both.
        let lane_top = y0 + f64::from(bounds.height) - f64::from(lane_rect.lane_height);
        // Lane surface + divider.
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            themed(context.theme().surface, 190),
            None,
            &Rect::new(x0, lane_top, x0 + width, y0 + height),
        );
        scene.stroke(
            &Stroke::new(1.0),
            Affine::IDENTITY,
            themed(context.theme().surface_border, 90),
            None,
            &Line::new((x0, lane_top), (x0 + width, lane_top)),
        );
        // Exactly one controller lane occupies this strip at a time
        // (no stacked lanes this wave): velocity by default, or the
        // pitch-bend / CC lane selected in the piano toolbar.
        let selected_lane = piano_controller_lane();
        if selected_lane == PianoControllerLane::NoteExpression {
            // Graphical NOTE EXPRESSION lane: the selected note's core
            // curve for the cycled parameter plus the in-flight stroke
            // preview. Release commits the points through the core.
            let canvas_height = bounds.height;
            let parameter = piano_note_expression_parameter();
            let baseline_y = y0 + f64::from(lane_y_for_note_expression(canvas_height, 0.0));
            scene.stroke(
                &Stroke::new(1.0),
                Affine::IDENTITY,
                themed(context.theme().secondary_text, 150),
                None,
                &Line::new((x0, baseline_y), (x0 + width, baseline_y)),
            );
            let mut points: Vec<(f64, f64)> = Vec::new();
            if let (Some(core), Some(note)) = (
                &self.core,
                self.selected_note.get().and_then(|index| notes.get(index)),
            ) {
                if note.track_id == track_id {
                    let start_sample = core.beats_to_samples(f64::from(note.start_beat.max(0.0)));
                    let curves: Vec<(
                        hirari_core_bridge::mpe::NoteExpressionParameter,
                        Vec<hirari_core_bridge::mpe::NoteExpressionPoint>,
                    )> = serde_json::from_str(&core.midi_note_expression_json(
                        note.track_id,
                        start_sample,
                        note.pitch,
                    ))
                    .unwrap_or_default();
                    for (curve_parameter, curve_points) in curves {
                        if curve_parameter != parameter {
                            continue;
                        }
                        for point in curve_points {
                            let beat = core
                                .samples_to_beats(start_sample.saturating_add(point.offset_samples))
                                as f32;
                            let x = x_for_beat(beat);
                            let y = y0
                                + f64::from(lane_y_for_note_expression(canvas_height, point.value));
                            points.push((x, y));
                        }
                    }
                }
            }
            if let Some(drag) = piano_note_expression_drag_snapshot() {
                if drag.track_id == track_id && drag.parameter == parameter {
                    for point in drag.points {
                        let x = x_for_beat(point.beat as f32);
                        let y =
                            y0 + f64::from(lane_y_for_note_expression(canvas_height, point.value));
                        points.push((x, y));
                    }
                }
            }
            points.sort_by(|left, right| left.0.total_cmp(&right.0));
            for pair in points.windows(2) {
                scene.stroke(
                    &Stroke::new(1.5),
                    Affine::IDENTITY,
                    themed(context.theme().accent, 220),
                    None,
                    &Line::new(pair[0], pair[1]),
                );
            }
            for &(x, y) in &points {
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().accent, 255),
                    None,
                    &Circle::new((x, y), 2.4),
                );
            }
            let lane_label = match piano_note_expression_drag_snapshot() {
                Some(_) => format!(
                    "NOTE EXPR {} - DRAG",
                    piano_note_expression_parameter_label(parameter)
                ),
                None => format!(
                    "NOTE EXPR {}",
                    piano_note_expression_parameter_label(parameter)
                ),
            };
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &lane_label,
                x0 + 4.0,
                y0 + height - 12.0,
                104.0,
                11.0,
                8.5,
                context.theme().secondary_text,
                None,
                CanvasTextVAlign::Top,
            );
        }
        if selected_lane == PianoControllerLane::Velocity {
            let selected = self.selected_note.get();
            for (global_index, note) in notes.iter().enumerate() {
                if note.track_id != track_id || (drum && !(35..=81).contains(&note.pitch)) {
                    continue;
                }
                if note.velocity == 0 {
                    continue;
                }
                let x = x_for_beat(note.start_beat);
                if x < x0 - 6.0 || x > x0 + width + 6.0 {
                    continue;
                }
                let top_y = f64::from(lane_y_for_velocity(
                    f64::from(bounds.height) as f32,
                    note.velocity,
                )) + y0;
                let is_selected =
                    selected == Some(global_index) || multi_notes.contains(&global_index);
                let is_hovered = hover_note == Some(global_index) && !is_selected;
                let bar_alpha = if is_selected {
                    235_u8
                } else if is_hovered {
                    215_u8
                } else {
                    150_u8
                };
                let bar_half = if is_hovered { 2.0 } else { 1.5 };
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().accent, bar_alpha),
                    None,
                    &RoundedRect::new(x - bar_half, top_y, x + bar_half, y0 + height - 2.0, 1.0),
                );
                // A cap dot marks the exact velocity value like a fader tip.
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().accent, 255),
                    None,
                    &Circle::new(
                        (x, top_y),
                        if is_selected {
                            2.4
                        } else if is_hovered {
                            2.2
                        } else {
                            1.8
                        },
                    ),
                );
            }
            // During a velocity drag the lane label carries the live
            // paint value (the drag's current y through the lane
            // mapping, clamped like the commit), so the number under
            // the pointer reads at a glance.
            let lane_label = match self.piano_velocity_drag {
                Some((drag_y, _)) => format!(
                    "VEL {} · DRAG",
                    velocity_at_lane_y(f64::from(bounds.height) as f32, drag_y as f32).max(1)
                ),
                None => "VELOCITY".to_owned(),
            };
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &lane_label,
                x0 + 4.0,
                y0 + height - 12.0,
                104.0,
                11.0,
                8.5,
                context.theme().secondary_text,
                None,
                CanvasTextVAlign::Top,
            );
        } else if let Some(kind) = selected_lane.kind() {
            // Pitch-bend / CC lane: the track-scoped core lane (see
            // `piano_controller_lane_region`), merged with the
            // in-flight stroke preview so the drag reads live before
            // the release commit.
            let region_id = piano_controller_lane_region(&notes, track_id);
            let canvas_height = bounds.height;
            let active_drag = piano_controller_drag_snapshot().filter(|drag| {
                drag.track_id == track_id
                    && drag.region_id == region_id
                    && drag.lane == selected_lane
            });
            let mut events = self
                .core
                .as_ref()
                .map(|core| core.clip_controller_events_lane(track_id, region_id, kind))
                .unwrap_or_default();
            if let (Some(drag), Some(core)) = (&active_drag, &self.core) {
                let stroke_events =
                    controller_stroke_events(&drag.points, track_id, region_id, kind, |beat| {
                        core.beats_to_samples(beat)
                    });
                let stroke_columns: Vec<i32> =
                    drag.points.iter().map(|point| point.column_x).collect();
                events = apply_controller_stroke(events, stroke_events, &stroke_columns, |event| {
                    geometry
                        .x_for_beat(core.samples_to_beats(event.sample) as f32)
                        .round() as i32
                });
            }
            // Flat baseline across the roll width (bend center zero /
            // CC zero): an empty lane still reads as a lane.
            let baseline_y = y0
                + f64::from(controller_lane_y(
                    canvas_height,
                    selected_lane,
                    controller_lane_baseline_value(selected_lane),
                ));
            scene.stroke(
                &Stroke::new(1.0),
                Affine::IDENTITY,
                themed(context.theme().secondary_text, 150),
                None,
                &Line::new((x0, baseline_y), (x0 + width, baseline_y)),
            );
            // Event points: CC lanes use the velocity-bar idiom (bar
            // from the value down to the lane floor plus a cap dot);
            // pitch bend draws a dot per point. A step line then joins
            // the points (horizontal hold, vertical jump).
            let mut points: Vec<(f64, f64)> = Vec::new();
            let hovered_event = if active_drag.is_none() {
                hover_controller.and_then(|index| events.get(index))
            } else {
                None
            };
            if let Some(core) = &self.core {
                for (event_index, event) in events.iter().enumerate() {
                    let beat = core.samples_to_beats(event.sample) as f32;
                    let x = x_for_beat(beat);
                    if x < x0 - 6.0 || x > x0 + width + 6.0 {
                        continue;
                    }
                    let y = y0
                        + f64::from(controller_lane_y(canvas_height, selected_lane, event.value));
                    points.push((x, y));
                    let is_hovered = active_drag.is_none() && hover_controller == Some(event_index);
                    if is_hovered {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            themed(context.theme().accent, 64),
                            None,
                            &Circle::new((x, y), 7.0),
                        );
                    }
                    if selected_lane == PianoControllerLane::PitchBend {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            themed(context.theme().accent, 255),
                            None,
                            &Circle::new((x, y), if is_hovered { 3.2 } else { 2.0 }),
                        );
                    } else {
                        let half = if is_hovered { 2.0 } else { 1.5 };
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            themed(context.theme().accent, if is_hovered { 230 } else { 150 }),
                            None,
                            &RoundedRect::new(x - half, y, x + half, y0 + height - 2.0, 1.0),
                        );
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            themed(context.theme().accent, 255),
                            None,
                            &Circle::new((x, y), if is_hovered { 2.4 } else { 1.8 }),
                        );
                    }
                }
            }
            if !points.is_empty() {
                let step_line = Stroke::new(1.5);
                let mut previous = points[0];
                for current in &points[1..] {
                    // Horizontal hold at the previous value, then the
                    // vertical jump to this event's value.
                    scene.stroke(
                        &step_line,
                        Affine::IDENTITY,
                        themed(context.theme().accent, 220),
                        None,
                        &Line::new((previous.0, previous.1), (current.0, previous.1)),
                    );
                    scene.stroke(
                        &step_line,
                        Affine::IDENTITY,
                        themed(context.theme().accent, 220),
                        None,
                        &Line::new((current.0, previous.1), (current.0, current.1)),
                    );
                    previous = *current;
                }
                let last = points[points.len() - 1];
                scene.stroke(
                    &step_line,
                    Affine::IDENTITY,
                    themed(context.theme().accent, 220),
                    None,
                    &Line::new((last.0, last.1), (x0 + width, last.1)),
                );
            }
            let lane_label = if active_drag.is_some() {
                format!("{} · DRAG", selected_lane.commit_label())
            } else if let Some(event) = hovered_event {
                format!("{} · {}", selected_lane.commit_label(), event.value)
            } else {
                selected_lane.commit_label().to_owned()
            };
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &lane_label,
                x0 + 4.0,
                y0 + height - 12.0,
                176.0,
                11.0,
                8.5,
                context.theme().secondary_text,
                None,
                CanvasTextVAlign::Top,
            );
        }
        // Live Shift-marquee rectangle over the roll.
        if let Some((x1, y1, x2, y2)) = self.piano_marquee {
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
        if visible.is_empty() {
            let center_x = x0 + width * 0.56;
            let center_y = y0 + height * 0.54;
            let card = RoundedRect::new(
                center_x - 165.0,
                center_y - 43.0,
                center_x + 165.0,
                center_y + 43.0,
                14.0,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                themed(context.theme().surface, 220),
                None,
                &card,
            );
            scene.stroke(
                &grid,
                Affine::IDENTITY,
                themed(context.theme().accent, 90),
                None,
                &card,
            );
            for (index, (x, y, note_width)) in [
                (-33.0, -23.0, 18.0),
                (-11.0, -14.0, 26.0),
                (19.0, -28.0, 18.0),
            ]
            .iter()
            .enumerate()
            {
                let note = RoundedRect::new(
                    center_x + x,
                    center_y + y,
                    center_x + x + note_width,
                    center_y + y + 7.0,
                    3.0,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    themed(context.theme().accent, 190 + index as u8 * 20),
                    None,
                    &note,
                );
            }
            context.draw_text_glyphs(
                scene,
                &bounds,
                "WRITE THE FIRST NOTES",
                center_x - 81.0,
                center_y + 1.0,
                12.0,
                context.theme().text,
                None,
            );
            context.draw_text_glyphs(
                scene,
                &bounds,
                "Click and drag to draw · drag a note to move it",
                center_x - 130.0,
                center_y + 22.0,
                10.0,
                context.theme().secondary_text,
                None,
            );
        }
        let playhead = self.playhead_beats.get();
        if playhead.is_finite()
            && playhead >= window_start
            && playhead <= window_end
            && (0.0..=f64::from(timeline_end)).contains(&playhead)
        {
            let x = x_for_beat(playhead as f32);
            scene.stroke(
                &Stroke::new(2.0),
                Affine::IDENTITY,
                Color::from_rgb8(48, 209, 88),
                None,
                &Line::new((x, y0), (x, y0 + height)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piano_note(track_id: u32, pitch: u8) -> PianoNote {
        PianoNote {
            track_id,
            region_id: 1,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 90,
            start_beat: 0.0,
            length_beats: 1.0,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 0,
            portamento_samples: 0,
            probability: 0,
            repeat_count: 0,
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
    fn ghost_visibility_follows_track_window_and_drum_filter() {
        // Other track inside the fitted window: ghost.
        assert!(ghost_note_visible(&piano_note(2, 60), 4, false, 48, 72));
        // Active track's own notes are never ghosts.
        assert!(!ghost_note_visible(&piano_note(4, 60), 4, false, 48, 72));
        // Outside the fitted pitch window: not painted (would be off-grid).
        assert!(!ghost_note_visible(&piano_note(2, 47), 4, false, 48, 72));
        assert!(!ghost_note_visible(&piano_note(2, 73), 4, false, 48, 72));
        // Drum mode keeps the 35..=81 lane filter for ghosts too.
        assert!(ghost_note_visible(&piano_note(2, 36), 4, true, 35, 81));
        assert!(!ghost_note_visible(&piano_note(2, 90), 4, true, 35, 81));
    }

    #[test]
    fn ghost_toggle_flips_and_restores() {
        let before = ghost_notes_enabled();
        let toggled = toggle_ghost_notes();
        assert_eq!(toggled, !before);
        assert_eq!(ghost_notes_enabled(), toggled);
        // Restore so parallel tests on this thread see the default.
        assert_eq!(toggle_ghost_notes(), before);
    }

    fn geometry(top_pitch: u8, bottom_pitch: u8, px_per_pitch: f32) -> PianoRollGeometry {
        PianoRollGeometry {
            px_per_beat: 5.0,
            px_per_pitch,
            top_pitch,
            bottom_pitch,
        }
    }

    #[test]
    fn midi_pitch_labels_cover_every_c_in_the_window() {
        // Every C row in the window is labelled with its octave, and no
        // other pitch is.
        let labels = piano_pitch_labels(&geometry(72, 48, 15.0), false, &[]);
        assert_eq!(
            labels,
            vec![
                (48, "C3".to_owned()),
                (60, "C4".to_owned()),
                (72, "C5".to_owned()),
            ]
        );
        // A window with no C row labels nothing.
        assert!(piano_pitch_labels(&geometry(70, 62, 15.0), false, &[]).is_empty());
        assert_eq!(
            piano_pitch_label_spacing_pitches(&geometry(72, 48, 15.0), false),
            12
        );
    }

    #[test]
    fn drum_pitch_labels_thin_to_every_fourth_row_when_rows_are_short() {
        // Tall rows (>= 12px) label every drum lane.
        let tall = geometry(38, 36, 15.0);
        assert_eq!(piano_pitch_label_spacing_pitches(&tall, true), 1);
        assert_eq!(
            piano_pitch_labels(&tall, true, &[]),
            vec![
                (36, "Bass Drum 1".to_owned()),
                (37, "Side Stick".to_owned()),
                (38, "Acoustic Snare".to_owned()),
            ]
        );
        // Short rows label only every 4th row from the window bottom, so
        // 9px labels at 7.5px rows cannot overlap.
        let short = geometry(45, 36, 7.5);
        assert_eq!(piano_pitch_label_spacing_pitches(&short, true), 4);
        assert_eq!(
            piano_pitch_labels(&short, true, &[]),
            vec![
                (36, "Bass Drum 1".to_owned()),
                (40, "Electric Snare".to_owned()),
                (44, "Pedal Hi-Hat".to_owned()),
            ]
        );
    }

    #[test]
    fn bar_labels_follow_signature_and_window() {
        // 4/4 through beat 16: bars at 0, 4, 8, 12 numbered from 1; a bar
        // starting exactly at the window end is past the timeline.
        let bars = arrangement_measure_starts(&[], 16.0);
        assert_eq!(
            piano_bar_labels(&bars, 16.0, 10.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3), (12.0, 4)]
        );
        assert_eq!(
            piano_bar_labels(&bars, 12.0, 10.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3)]
        );
        // A meter change to 3/4 at beat 8 moves the later bar lines and
        // numbering continues across the change.
        let bars = arrangement_measure_starts(&[0.0, 4.0, 4.0, 8.0, 3.0, 4.0], 16.0);
        assert_eq!(
            piano_bar_labels(&bars, 16.0, 10.0),
            vec![(0.0, 1), (4.0, 2), (8.0, 3), (11.0, 4), (14.0, 5)]
        );
    }

    #[test]
    fn bar_labels_thin_when_bars_would_touch() {
        let bars = arrangement_measure_starts(&[], 16.0);
        // 2px/beat puts 4-beat bars 8px apart (< the 16px minimum), so
        // every second bar is kept: 8 beats of spacing is exactly 16px.
        assert_eq!(piano_bar_labels(&bars, 16.0, 2.0), vec![(0.0, 1), (8.0, 3)]);
        // A degenerate scale keeps only the first bar.
        assert_eq!(piano_bar_labels(&bars, 16.0, 0.0), vec![(0.0, 1)]);
    }

    #[test]
    fn pitch_bend_lane_mapping_is_center_zero_and_round_trips() {
        // Canvas 200px: lane top span is y=164 (200 - 40 + 4 pad) with
        // 32px of travel, so center zero sits at y=180.
        assert_eq!(lane_y_for_pitch_bend(200.0, 0), 180.0);
        assert_eq!(pitch_bend_at_lane_y(200.0, 180.0), 0);
        assert_eq!(pitch_bend_at_lane_y(200.0, 164.0), 8191);
        assert_eq!(pitch_bend_at_lane_y(200.0, 196.0), -8192);
        for value in [-8192, -4096, -1, 0, 1, 4096, 8191] {
            let y = lane_y_for_pitch_bend(200.0, value);
            assert_eq!(
                pitch_bend_at_lane_y(200.0, y),
                value,
                "bend {value} must round-trip through y={y}"
            );
        }
        // Out-of-range values clamp to the bend extremes.
        assert_eq!(
            lane_y_for_pitch_bend(200.0, 99_999),
            lane_y_for_pitch_bend(200.0, 8191)
        );
        assert_eq!(pitch_bend_at_lane_y(200.0, -50.0), 8191);
        assert_eq!(pitch_bend_at_lane_y(200.0, 500.0), -8192);
    }

    #[test]
    fn cc_lane_mapping_matches_velocity_lane_mapping() {
        for value in [0u8, 1, 64, 126, 127] {
            assert_eq!(
                lane_y_for_cc(200.0, i32::from(value)),
                lane_y_for_velocity(200.0, value),
                "CC {value} must share the velocity geometry"
            );
            // The inverse must round-trip: a bar painted at `value`
            // reads back as `value` at its cap y (the pitch-bend
            // mapping above pins the same property), for both the
            // velocity and the CC readers.
            let y = lane_y_for_velocity(200.0, value);
            assert_eq!(
                velocity_at_lane_y(200.0, y),
                value,
                "velocity {value} must round-trip through y={y}"
            );
            assert_eq!(cc_at_lane_y(200.0, y), i32::from(value));
        }
        // Lane endpoints and out-of-range clamps.
        assert_eq!(velocity_at_lane_y(200.0, 164.0), 127);
        assert_eq!(velocity_at_lane_y(200.0, 196.0), 0);
        assert_eq!(velocity_at_lane_y(200.0, -50.0), 127);
        assert_eq!(velocity_at_lane_y(200.0, 500.0), 0);
        for y in [164.0f32, 180.0, 196.0, 170.5] {
            assert_eq!(
                cc_at_lane_y(200.0, y),
                i32::from(velocity_at_lane_y(200.0, y))
            );
            assert_eq!(
                controller_value_at_lane_y(200.0, PianoControllerLane::Mod, y),
                cc_at_lane_y(200.0, y)
            );
            assert_eq!(
                controller_value_at_lane_y(200.0, PianoControllerLane::PitchBend, y),
                pitch_bend_at_lane_y(200.0, y)
            );
        }
        // Baselines: bend center, CC zero at the lane floor.
        assert_eq!(
            controller_lane_y(200.0, PianoControllerLane::PitchBend, 0),
            180.0
        );
        assert_eq!(controller_lane_y(200.0, PianoControllerLane::Mod, 0), 196.0);
        assert_eq!(
            controller_lane_baseline_value(PianoControllerLane::PitchBend),
            0
        );
        assert_eq!(
            controller_lane_baseline_value(PianoControllerLane::Expression),
            0
        );
    }

    #[test]
    fn lane_rect_scales_below_100px_and_preserves_full_lane_at_or_above_it() {
        // (canvas height, lane height, divider top, span top, travel,
        // span bottom). At and above 100px the lane is the historical
        // 40px strip (span H-36 ..= H-4, 32px of travel); below it the
        // lane scales to 40% of the canvas so the span stays inside the
        // painted strip instead of reaching above the divider.
        let table = [
            (60.0f32, 24.0f32, 36.0f32, 40.0f32, 16.0f32, 56.0f32),
            (80.0, 32.0, 48.0, 52.0, 24.0, 76.0),
            (100.0, 40.0, 60.0, 64.0, 32.0, 96.0),
            (200.0, 40.0, 160.0, 164.0, 32.0, 196.0),
        ];
        for (height, lane_height, top, span_top, travel, span_bottom) in table {
            let rect = piano_lane_rect(height);
            assert_eq!(
                rect,
                PianoLaneRect {
                    lane_height,
                    top,
                    bottom: height,
                    span_top,
                    span_bottom,
                    travel,
                },
                "lane rect at canvas height {height}"
            );
            // The span stays inside the lane strip, and the maximum
            // value's cap sits strictly below the divider: a press at
            // the cap passes the Down gate (`y > lane_top`) at every
            // height, so velocity 127 stays reachable on press.
            assert!(rect.span_top > rect.top, "cap below divider at H={height}");
            assert!(
                rect.span_bottom <= rect.bottom,
                "span inside canvas at H={height}"
            );
            assert_eq!(lane_y_for_velocity(height, 127), rect.span_top);
            assert_eq!(velocity_at_lane_y(height, rect.span_top), 127);
            // Full inverse round-trip, endpoints included, for the
            // velocity/CC mapping (Mod and Expression share it).
            for value in 0u8..=127 {
                let y = lane_y_for_velocity(height, value);
                assert!(
                    y >= rect.top,
                    "velocity {value} paints above divider at H={height}"
                );
                assert_eq!(
                    velocity_at_lane_y(height, y),
                    value,
                    "velocity {value} must round-trip at H={height}"
                );
                assert_eq!(cc_at_lane_y(height, y), i32::from(value));
                assert_eq!(
                    controller_value_at_lane_y(height, PianoControllerLane::Mod, y),
                    i32::from(value)
                );
                assert_eq!(
                    controller_value_at_lane_y(height, PianoControllerLane::Expression, y),
                    i32::from(value)
                );
            }
            assert_eq!(lane_y_for_velocity(height, 0), rect.span_bottom);
            // Pitch bend keeps its center-zero value mapping on the same
            // rect: extremes paint at the span ends (the +8191 cap a
            // hair below `span_top`), center zero at the exact middle,
            // and every sampled value round-trips.
            assert_eq!(lane_y_for_pitch_bend(height, -8192), rect.span_bottom);
            assert_eq!(
                lane_y_for_pitch_bend(height, 0),
                rect.span_top + rect.travel / 2.0
            );
            let bend_top = lane_y_for_pitch_bend(height, 8191);
            assert!(
                bend_top > rect.top && bend_top <= rect.span_top + 1.0,
                "bend max must paint inside the lane at H={height}: y={bend_top}"
            );
            for value in [-8192, -4096, -1, 0, 1, 4096, 8191] {
                let y = lane_y_for_pitch_bend(height, value);
                assert_eq!(
                    pitch_bend_at_lane_y(height, y),
                    value,
                    "bend {value} must round-trip at H={height}"
                );
                assert_eq!(
                    controller_value_at_lane_y(height, PianoControllerLane::PitchBend, y),
                    value
                );
            }
        }
    }

    #[test]
    fn lane_rect_degenerate_heights_keep_span_inside_canvas_and_reachable() {
        // Below H≈12.5 a fixed 4px pad with a 1px minimum travel
        // pushed span_top (H<10) and span_bottom (H<12.5) off-canvas.
        // The shrinking pad keeps the whole span inside, strictly
        // below the divider, at H=8/10/12.
        let table = [
            (8.0f32, 5.6f32, 7.2f32),
            (10.0, 7.0, 9.0),
            (12.0, 8.4, 10.8),
        ];
        for (height, span_top, span_bottom) in table {
            let rect = piano_lane_rect(height);
            assert_eq!(rect.bottom, height, "canvas bottom at H={height}");
            assert!(
                (rect.lane_height - height * 0.4).abs() < 1e-4,
                "lane still scales to 40% at H={height}: {rect:?}"
            );
            assert!(
                (rect.span_top - span_top).abs() < 1e-4,
                "span_top at H={height}: {rect:?}"
            );
            assert!(
                (rect.span_bottom - span_bottom).abs() < 1e-4,
                "span_bottom at H={height}: {rect:?}"
            );
            assert!(rect.span_top > rect.top, "cap below divider at H={height}");
            assert!(
                rect.span_bottom <= rect.bottom,
                "span inside canvas at H={height}"
            );
            assert!(rect.travel > 0.0, "positive travel at H={height}");
            // Symmetric shrinking padding at both ends of the lane.
            assert!(
                ((rect.bottom - rect.span_bottom) - (rect.span_top - rect.top)).abs() < 1e-4,
                "symmetric pad at H={height}: {rect:?}"
            );
            // Velocity 127 paints on-canvas at span_top and a press
            // there (past the `y > lane_top` Down gate) reads 127.
            assert_eq!(lane_y_for_velocity(height, 127), rect.span_top);
            assert_eq!(velocity_at_lane_y(height, rect.span_top), 127);
            assert_eq!(lane_y_for_velocity(height, 0), rect.span_bottom);
            assert_eq!(velocity_at_lane_y(height, rect.span_bottom), 0);
            for value in 0u8..=127 {
                let y = lane_y_for_velocity(height, value);
                assert!(
                    y > rect.top && y <= rect.bottom,
                    "velocity {value} paints inside canvas at H={height}: y={y}"
                );
                assert_eq!(
                    velocity_at_lane_y(height, y),
                    value,
                    "velocity {value} must round-trip at H={height}"
                );
            }
            // Pitch-bend centre zero paints mid-span, on-canvas.
            let centre = lane_y_for_pitch_bend(height, 0);
            assert!(
                (centre - (rect.span_top + rect.travel / 2.0)).abs() < 1e-4,
                "bend centre at H={height}: y={centre}"
            );
            assert!(
                centre > rect.top && centre < rect.bottom,
                "bend centre inside canvas at H={height}: y={centre}"
            );
            for value in [-8192, -4096, -1, 0, 1, 4096, 8191] {
                let y = lane_y_for_pitch_bend(height, value);
                assert_eq!(
                    pitch_bend_at_lane_y(height, y),
                    value,
                    "bend {value} must round-trip at H={height}"
                );
            }
        }
        // Collapsed lane: zero travel, span a point at the canvas
        // bottom, and the inverses saturate instead of dividing by
        // zero. Negative and non-finite heights collapse the same way.
        let collapsed = piano_lane_rect(0.0);
        assert_eq!(
            collapsed,
            PianoLaneRect {
                lane_height: 0.0,
                top: 0.0,
                bottom: 0.0,
                span_top: 0.0,
                span_bottom: 0.0,
                travel: 0.0,
            }
        );
        assert_eq!(piano_lane_rect(-5.0), collapsed);
        assert_eq!(piano_lane_rect(f32::NAN), collapsed);
        assert_eq!(lane_y_for_velocity(0.0, 127), 0.0);
        assert_eq!(lane_y_for_velocity(0.0, 0), 0.0);
        assert_eq!(velocity_at_lane_y(0.0, 0.0), 127);
        assert_eq!(velocity_at_lane_y(0.0, 1.0), 0);
        assert_eq!(pitch_bend_at_lane_y(0.0, 0.0), 8191);
        assert_eq!(pitch_bend_at_lane_y(0.0, 1.0), -8192);
    }

    #[test]
    fn controller_lane_kinds_and_selector_cycle_cover_all_lanes() {
        use hirari_core_bridge::project_contracts::ClipControllerKind;
        assert_eq!(PianoControllerLane::Velocity.kind(), None);
        assert_eq!(
            PianoControllerLane::PitchBend.kind(),
            Some(ClipControllerKind::PitchBend)
        );
        assert_eq!(
            PianoControllerLane::Mod.kind(),
            Some(ClipControllerKind::Cc { number: 1 })
        );
        assert_eq!(
            PianoControllerLane::Expression.kind(),
            Some(ClipControllerKind::Cc { number: 11 })
        );
        assert_eq!(PianoControllerLane::Velocity.label(), "VELOCITY");
        assert_eq!(PianoControllerLane::PitchBend.label(), "PITCHBEND");
        assert_eq!(PianoControllerLane::Mod.label(), "MOD");
        assert_eq!(PianoControllerLane::Expression.label(), "EXPRESSION");
        assert_eq!(PianoControllerLane::NoteExpression.kind(), None);
        assert_eq!(PianoControllerLane::NoteExpression.label(), "NOTE EXPR");
        assert_eq!(
            PianoControllerLane::NoteExpression.commit_label(),
            "NOTE EXPRESSION"
        );
        assert_eq!(
            PianoControllerLane::NoteExpression.selector_action(),
            "piano.controller_lane.note_expression"
        );
        assert_eq!(PianoControllerLane::Mod.commit_label(), "MOD CC1");
        assert_eq!(
            PianoControllerLane::Expression.commit_label(),
            "EXPRESSION CC11"
        );
        // The cycle walks every lane once and wraps to velocity.
        let mut lane = PianoControllerLane::Velocity;
        for expected in [
            PianoControllerLane::PitchBend,
            PianoControllerLane::Mod,
            PianoControllerLane::Expression,
            PianoControllerLane::NoteExpression,
            PianoControllerLane::Velocity,
        ] {
            lane = lane.next();
            assert_eq!(lane, expected);
        }
    }

    #[test]
    fn note_expression_lane_mapping_and_parameter_cycle() {
        use hirari_core_bridge::mpe::NoteExpressionParameter;
        let rect = piano_lane_rect(200.0);
        assert_eq!(lane_y_for_note_expression(200.0, 1.0), rect.span_top);
        assert_eq!(lane_y_for_note_expression(200.0, -1.0), rect.span_bottom);
        assert!((note_expression_at_lane_y(200.0, rect.span_top) - 1.0).abs() < 1.0e-6);
        assert!((note_expression_at_lane_y(200.0, rect.span_bottom) + 1.0).abs() < 1.0e-6);
        let quarter = lane_y_for_note_expression(200.0, 0.25);
        assert!((note_expression_at_lane_y(200.0, quarter) - 0.25).abs() < 1.0e-5);
        assert_eq!(note_expression_at_lane_y(0.0, 0.0), 1.0);
        assert_eq!(note_expression_at_lane_y(0.0, 1.0), -1.0);
        assert_eq!(
            piano_note_expression_parameter_label(NoteExpressionParameter::Pitch),
            "PITCH"
        );
        assert_eq!(
            piano_note_expression_parameter_label(NoteExpressionParameter::Pressure),
            "PRESSURE"
        );
        assert_eq!(
            piano_note_expression_parameter_label(NoteExpressionParameter::Timbre),
            "TIMBRE"
        );
        assert_eq!(
            piano_note_expression_parameter_label(NoteExpressionParameter::Controller(74)),
            "CC74"
        );
        let before = piano_note_expression_parameter();
        set_piano_note_expression_parameter(NoteExpressionParameter::Pitch);
        assert_eq!(
            cycle_piano_note_expression_parameter(),
            NoteExpressionParameter::Pressure
        );
        assert_eq!(
            cycle_piano_note_expression_parameter(),
            NoteExpressionParameter::Timbre
        );
        assert_eq!(
            cycle_piano_note_expression_parameter(),
            NoteExpressionParameter::Controller(74)
        );
        assert_eq!(
            cycle_piano_note_expression_parameter(),
            NoteExpressionParameter::Pitch
        );
        assert!(piano_note_expression_drag_snapshot().is_none());
        set_piano_note_expression_parameter(before);
    }

    #[test]
    fn controller_lane_selection_set_and_cycle_restore() {
        let before = piano_controller_lane();
        assert_eq!(
            set_piano_controller_lane(PianoControllerLane::PitchBend),
            PianoControllerLane::PitchBend
        );
        assert_eq!(piano_controller_lane(), PianoControllerLane::PitchBend);
        assert_eq!(
            set_piano_controller_lane(piano_controller_lane().next()),
            PianoControllerLane::Mod,
            "cycling advances to the next lane"
        );
        assert_eq!(piano_controller_lane(), PianoControllerLane::Mod);
        set_piano_controller_lane(before);
        assert_eq!(piano_controller_lane(), before);
    }

    #[test]
    fn controller_lane_region_is_track_scoped_like_the_roll_notes() {
        // One clip-looking region, several regions, legacy zero: the
        // roll edits the track across all of them, so the lane is
        // always the track lane (region 0).
        let mut single = piano_note(4, 60);
        single.region_id = 9;
        assert_eq!(piano_controller_lane_region(&[single], 4), 0);
        let mut other = piano_note(4, 62);
        other.region_id = 12;
        let mut scoped = piano_note(4, 64);
        scoped.region_id = 9;
        assert_eq!(piano_controller_lane_region(&[scoped, other], 4), 0);
        assert_eq!(piano_controller_lane_region(&[piano_note(4, 60)], 4), 0);
        assert_eq!(piano_controller_lane_region(&[], 4), 0);
        // Other tracks' notes do not change the scoping either.
        let mut foreign = piano_note(7, 60);
        foreign.region_id = 9;
        assert_eq!(piano_controller_lane_region(&[foreign], 4), 0);
    }

    #[test]
    fn apply_controller_stroke_overwrites_touched_columns_only() {
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        let event = |sample: u64, value: i32| ClipControllerEventContract {
            track_id: 1,
            region_id: 0,
            kind: ClipControllerKind::Cc { number: 1 },
            sample,
            value,
        };
        // Existing points at columns 0, 1, 2 (sample/1000). The stroke
        // touches columns 1 and 3: column 1 is overwritten, 0 and 2
        // survive, 3 is added.
        let merged = apply_controller_stroke(
            vec![event(0, 10), event(1_000, 20), event(2_000, 30)],
            vec![event(1_000, 99), event(3_000, 40)],
            &[1, 3],
            |existing| (existing.sample / 1_000) as i32,
        );
        assert_eq!(
            merged
                .iter()
                .map(|event| (event.sample, event.value))
                .collect::<Vec<_>>(),
            vec![(0, 10), (1_000, 99), (2_000, 30), (3_000, 40)]
        );
        // An empty stroke leaves the lane untouched (sorted deduped).
        let untouched = apply_controller_stroke(
            vec![event(2_000, 30), event(0, 10), event(0, 11)],
            Vec::new(),
            &[],
            |_| 999,
        );
        assert_eq!(
            untouched
                .iter()
                .map(|event| (event.sample, event.value))
                .collect::<Vec<_>>(),
            vec![(0, 11), (2_000, 30)]
        );
    }

    #[test]
    fn assign_voice_to_selection_sets_only_selected_on_track() {
        // Index 0: selected on track, voice 1. Index 1: selected but
        // on another track. Index 2: on track, unselected. Index 3:
        // selected on track but already in the target voice.
        let mut first = piano_note(1, 60);
        first.voice = 0;
        let mut foreign = piano_note(2, 64);
        foreign.voice = 0;
        let mut unselected = piano_note(1, 67);
        unselected.voice = 0;
        let mut already = piano_note(1, 69);
        already.voice = 2;
        let notes = vec![first, foreign, unselected, already];

        let outcome = assign_voice_to_selection(&notes, 1, &[0, 1, 3], 2)
            .expect("one selected note changes voice");
        assert_eq!(outcome.changed_indexes, vec![0]);
        assert_eq!(outcome.notes[0].voice, 2);
        // Foreign-track, unselected and already-target notes pass
        // through untouched (every other field carried over).
        assert_eq!(outcome.notes[1], notes[1]);
        assert_eq!(outcome.notes[2], notes[2]);
        assert_eq!(outcome.notes[3], notes[3]);

        // Voice clamps to the 0..=3 contract range.
        let clamped = assign_voice_to_selection(&notes, 1, &[0], 9).expect("clamp assigns");
        assert_eq!(clamped.notes[0].voice, 3);
        // Nothing to change refuses: already-target selection,
        // foreign-only selection, empty selection, track 0, stale
        // index — so the caller mints no undo entry.
        assert_eq!(assign_voice_to_selection(&notes, 1, &[3], 2), None);
        assert_eq!(assign_voice_to_selection(&notes, 1, &[1], 1), None);
        assert_eq!(assign_voice_to_selection(&notes, 1, &[], 1), None);
        assert_eq!(assign_voice_to_selection(&notes, 0, &[0], 1), None);
        assert_eq!(assign_voice_to_selection(&notes, 1, &[9], 1), None);
        // Back to voice 1 (stored 0) round-trips through the setter.
        let back = assign_voice_to_selection(&notes, 1, &[3], 0).expect("voice 1 assign");
        assert_eq!(back.notes[3].voice, 0);
        assert_eq!(back.changed_indexes, vec![3]);
    }

    #[test]
    fn set_grace_on_selection_sets_only_selected_on_track() {
        // Index 0: selected on track, plain. Index 1: selected but
        // on another track. Index 2: on track, unselected. Index 3:
        // selected on track, already grace.
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.grace = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_grace_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the flag");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].grace);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared =
            set_grace_on_selection(&notes, 1, &[0, 3], false).expect("the grace note clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].grace);

        // Nothing to change refuses: already-target selection,
        // foreign-only selection, empty selection, track 0, stale
        // index — so the caller mints no undo entry.
        assert_eq!(set_grace_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_grace_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_grace_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_grace_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_grace_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn set_repeat_on_selection_and_cycle_table() {
        assert_eq!(next_repeat_count(1), 2);
        assert_eq!(next_repeat_count(2), 3);
        assert_eq!(next_repeat_count(3), 4);
        assert_eq!(next_repeat_count(4), 8);
        assert_eq!(next_repeat_count(8), 16);
        assert_eq!(next_repeat_count(16), 1);
        assert_eq!(next_repeat_count(0), 1);
        assert_eq!(next_repeat_count(5), 8);

        // Index 0: selected on track, repeat 1. Index 1: selected
        // but on another track. Index 2: on track, unselected.
        // Index 3: selected on track, already at the target.
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.repeat_count = 4;
        let notes = vec![first, foreign, unselected, already];

        let outcome = set_repeat_on_selection(&notes, 1, &[0, 1, 3], 4)
            .expect("one selected note changes repeat");
        assert_eq!(outcome.changed_indexes, vec![0]);
        assert_eq!(outcome.notes[0].repeat_count, 4);
        assert_eq!(outcome.notes[1], notes[1]);
        assert_eq!(outcome.notes[2], notes[2]);
        assert_eq!(outcome.notes[3], notes[3]);

        // Clamps to the 1..=16 UI range; refusals mint nothing.
        let clamped = set_repeat_on_selection(&notes, 1, &[0], 99).expect("clamp assigns");
        assert_eq!(clamped.notes[0].repeat_count, 16);
        assert_eq!(set_repeat_on_selection(&notes, 1, &[3], 4), None);
        assert_eq!(set_repeat_on_selection(&notes, 1, &[1], 2), None);
        assert_eq!(set_repeat_on_selection(&notes, 1, &[], 2), None);
        assert_eq!(set_repeat_on_selection(&notes, 0, &[0], 2), None);
        assert_eq!(set_repeat_on_selection(&notes, 1, &[9], 2), None);
    }

    #[test]
    fn set_stem_override_and_cycle_table() {
        assert_eq!(next_stem_override(None), Some(true));
        assert_eq!(next_stem_override(Some(true)), Some(false));
        assert_eq!(next_stem_override(Some(false)), None);

        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.stem_up = Some(true);
        let notes = vec![first, foreign, unselected, already];

        let outcome = set_stem_override_on_selection(&notes, 1, &[0, 1, 3], Some(true))
            .expect("one selected note gains the override");
        assert_eq!(outcome.changed_indexes, vec![0]);
        assert_eq!(outcome.notes[0].stem_up, Some(true));
        assert_eq!(outcome.notes[1], notes[1]);
        assert_eq!(outcome.notes[2], notes[2]);
        assert_eq!(outcome.notes[3], notes[3]);

        let cleared = set_stem_override_on_selection(&notes, 1, &[3], None)
            .expect("the override clears to auto");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert_eq!(cleared.notes[3].stem_up, None);

        assert_eq!(
            set_stem_override_on_selection(&notes, 1, &[3], Some(true)),
            None
        );
        assert_eq!(
            set_stem_override_on_selection(&notes, 1, &[1], Some(true)),
            None
        );
        assert_eq!(
            set_stem_override_on_selection(&notes, 1, &[], Some(true)),
            None
        );
        assert_eq!(
            set_stem_override_on_selection(&notes, 0, &[0], Some(true)),
            None
        );
        assert_eq!(
            set_stem_override_on_selection(&notes, 1, &[9], Some(true)),
            None
        );
    }

    #[test]
    fn set_fermata_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.fermata = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_fermata_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].fermata);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_fermata_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].fermata);

        assert_eq!(set_fermata_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_fermata_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_fermata_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_fermata_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_fermata_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn toggle_slur_pairs_selection_edges_and_clears() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        // Mark: first on-track selected (onset order) starts, the
        // last ends; the foreign selection is untouched.
        let marked = toggle_slur_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("pair sets");
        assert_eq!(marked.changed_indexes, vec![0, 2]);
        assert!(marked.marked);
        assert!(marked.notes[0].slur_start && !marked.notes[0].slur_end);
        assert!(!marked.notes[1].slur_start && !marked.notes[1].slur_end);
        assert!(!marked.notes[2].slur_start && marked.notes[2].slur_end);
        assert_eq!(marked.notes[3], notes[3]);

        // Retoggle over the same notes clears both flags.
        let cleared = toggle_slur_on_selection(&marked.notes, 1, &[0, 1, 2]).expect("pair clears");
        assert_eq!(cleared.changed_indexes, vec![0, 2]);
        assert!(!cleared.marked);
        assert!(!cleared.notes[0].slur_start && !cleared.notes[2].slur_end);

        // Edge already carrying its flag: only the other edge
        // changes, and `marked` still reports the new pair state.
        let mut half = notes.clone();
        half[0].slur_start = true;
        let completed = toggle_slur_on_selection(&half, 1, &[0, 1, 2]).expect("pair completes");
        assert_eq!(completed.changed_indexes, vec![2]);
        assert!(completed.marked);

        // Single note carries both flags (one-note slur).
        let single = toggle_slur_on_selection(&notes, 1, &[1]).expect("single marks");
        assert_eq!(single.changed_indexes, vec![1]);
        assert!(single.notes[1].slur_start && single.notes[1].slur_end);

        assert_eq!(toggle_slur_on_selection(&notes, 1, &[3]), None);
        assert_eq!(toggle_slur_on_selection(&notes, 1, &[]), None);
        assert_eq!(toggle_slur_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn toggle_hairpin_marks_clears_and_needs_two_notes() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        // Crescendo: first on-track selected starts (1), last
        // ends (2); foreign selection untouched.
        let marked =
            toggle_hairpin_on_selection(&notes, 1, &[0, 1, 2, 3], true).expect("cresc pair sets");
        assert_eq!(marked.changed_indexes, vec![0, 2]);
        assert!(marked.marked);
        assert_eq!(marked.notes[0].hairpin, 1);
        assert_eq!(marked.notes[1].hairpin, 0);
        assert_eq!(marked.notes[2].hairpin, 2);
        assert_eq!(marked.notes[3], notes[3]);

        // Retoggle clears both roles.
        let cleared = toggle_hairpin_on_selection(&marked.notes, 1, &[0, 1, 2], true)
            .expect("cresc pair clears");
        assert_eq!(cleared.changed_indexes, vec![0, 2]);
        assert!(!cleared.marked);
        assert_eq!(cleared.notes[0].hairpin, 0);
        assert_eq!(cleared.notes[2].hairpin, 0);

        // Decrescendo overwrites a crescendo pair's roles.
        let decresc = toggle_hairpin_on_selection(&marked.notes, 1, &[0, 2], false)
            .expect("decresc pair sets");
        assert!(decresc.marked);
        assert_eq!(decresc.notes[0].hairpin, 3);
        assert_eq!(decresc.notes[2].hairpin, 4);

        // Edge already carrying its role: only the other changes.
        let mut half = notes.clone();
        half[0].hairpin = 1;
        let completed =
            toggle_hairpin_on_selection(&half, 1, &[0, 2], true).expect("cresc pair completes");
        assert_eq!(completed.changed_indexes, vec![2]);
        assert!(completed.marked);

        // Fewer than two on-track notes cannot span a hairpin.
        assert_eq!(toggle_hairpin_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(toggle_hairpin_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(toggle_hairpin_on_selection(&notes, 1, &[], true), None);
        assert_eq!(toggle_hairpin_on_selection(&notes, 0, &[0, 2], true), None);
    }

    #[test]
    fn set_breath_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.breath = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_breath_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].breath);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_breath_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].breath);

        assert_eq!(set_breath_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_breath_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_breath_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_breath_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_breath_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn clear_velocity_on_track_resets_only_that_track_to_the_default() {
        let mut first = piano_note(1, 60);
        first.velocity = 64;
        let mut already = piano_note(1, 64);
        already.velocity = PIANO_DEFAULT_VELOCITY;
        let mut foreign = piano_note(2, 67);
        foreign.velocity = 32;
        let notes = vec![first, already, foreign];

        let cleared = clear_velocity_on_track(&notes, 1).expect("one note resets");
        assert_eq!(cleared.changed_indexes, vec![0]);
        assert_eq!(cleared.notes[0].velocity, PIANO_DEFAULT_VELOCITY);
        assert_eq!(cleared.notes[1], notes[1]);
        assert_eq!(cleared.notes[2], notes[2]);

        // Already-default track, unknown track, and the zero
        // track change nothing (no empty undo entry downstream).
        assert_eq!(clear_velocity_on_track(&cleared.notes, 1), None);
        assert_eq!(clear_velocity_on_track(&notes, 9), None);
        assert_eq!(clear_velocity_on_track(&notes, 0), None);
        assert_eq!(clear_velocity_on_track(&[], 1), None);
    }

    #[test]
    fn toggle_ottava_marks_clears_and_needs_two_notes() {
        let first = piano_note(1, 72);
        let mut middle = piano_note(1, 76);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 79);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 81);
        let notes = vec![first, middle, last, foreign];

        let marked =
            toggle_ottava_on_selection(&notes, 1, &[0, 1, 2, 3], true).expect("8va pair sets");
        assert_eq!(marked.changed_indexes, vec![0, 2]);
        assert!(marked.marked);
        assert_eq!(marked.notes[0].ottava, 1);
        assert_eq!(marked.notes[1].ottava, 0);
        assert_eq!(marked.notes[2].ottava, 2);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = toggle_ottava_on_selection(&marked.notes, 1, &[0, 1, 2], true)
            .expect("8va pair clears");
        assert_eq!(cleared.changed_indexes, vec![0, 2]);
        assert!(!cleared.marked);
        assert_eq!(cleared.notes[0].ottava, 0);
        assert_eq!(cleared.notes[2].ottava, 0);

        let below =
            toggle_ottava_on_selection(&marked.notes, 1, &[0, 2], false).expect("8vb pair sets");
        assert!(below.marked);
        assert_eq!(below.notes[0].ottava, 3);
        assert_eq!(below.notes[2].ottava, 4);

        assert_eq!(toggle_ottava_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(toggle_ottava_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(toggle_ottava_on_selection(&notes, 1, &[], true), None);
        assert_eq!(toggle_ottava_on_selection(&notes, 0, &[0, 2], true), None);
    }

    #[test]
    fn cycle_ornament_walks_the_mark_table_from_first_note() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        // None -> trill on every on-track selected note.
        let trill =
            cycle_ornament_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("cycle sets trill");
        assert_eq!(trill.target, 1);
        assert_eq!(trill.changed_indexes, vec![0, 1, 2]);
        assert_eq!(trill.notes[0].ornament, 1);
        assert_eq!(trill.notes[3], notes[3]);

        // Trill -> turn (first note already at target stays out
        // of changed_indexes only when it already matches).
        let turn =
            cycle_ornament_on_selection(&trill.notes, 1, &[0, 1, 2]).expect("cycle sets turn");
        assert_eq!(turn.target, 2);
        assert_eq!(turn.changed_indexes, vec![0, 1, 2]);

        // Mixed selection: the FIRST note's value drives the
        // cycle; notes already at target are untouched.
        // 5 (inverted mordent) -> 6 (shake) — no longer wraps.
        let mut mixed = notes.clone();
        mixed[0].ornament = 5;
        mixed[1].ornament = 6;
        mixed[2].ornament = 3;
        let shake =
            cycle_ornament_on_selection(&mixed, 1, &[0, 1, 2]).expect("cycle advances to shake");
        assert_eq!(shake.target, 6);
        assert_eq!(shake.changed_indexes, vec![0, 2]);
        assert_eq!(shake.notes[0].ornament, 6);
        assert_eq!(shake.notes[1].ornament, 6);
        assert_eq!(shake.notes[2].ornament, 6);
        assert_eq!(shake.notes[3], mixed[3]);

        // 6 (shake) -> 7 (schleifer).
        let schleifer = cycle_ornament_on_selection(&shake.notes, 1, &[0, 1, 2])
            .expect("cycle advances to schleifer");
        assert_eq!(schleifer.target, 7);
        assert_eq!(schleifer.changed_indexes, vec![0, 1, 2]);
        assert_eq!(schleifer.notes[0].ornament, 7);
        assert_eq!(schleifer.notes[1].ornament, 7);
        assert_eq!(schleifer.notes[2].ornament, 7);

        // 7 (schleifer) -> 0 (none): the new wrap point.
        let cleared = cycle_ornament_on_selection(&schleifer.notes, 1, &[0, 1, 2])
            .expect("cycle wraps to none");
        assert_eq!(cleared.target, 0);
        assert_eq!(cleared.changed_indexes, vec![0, 1, 2]);
        assert_eq!(cleared.notes[0].ornament, 0);
        assert_eq!(cleared.notes[1].ornament, 0);
        assert_eq!(cleared.notes[2].ornament, 0);
        assert_eq!(cleared.notes[3], mixed[3]);

        // Name resolution for the full 0..=7 table (codes 6/7
        // included; none / out-of-range resolve to "").
        assert_eq!(ornament_display_name(0), "");
        assert_eq!(ornament_display_name(1), "TRILL");
        assert_eq!(ornament_display_name(2), "TURN");
        assert_eq!(ornament_display_name(3), "INVERTED TURN");
        assert_eq!(ornament_display_name(4), "MORDENT");
        assert_eq!(ornament_display_name(5), "INVERTED MORDENT");
        assert_eq!(ornament_display_name(6), "SHAKE");
        assert_eq!(ornament_display_name(7), "SCHLEIFER");
        assert_eq!(ornament_display_name(8), "");

        assert_eq!(cycle_ornament_on_selection(&notes, 1, &[3]), None);
        assert_eq!(cycle_ornament_on_selection(&notes, 1, &[]), None);
        assert_eq!(cycle_ornament_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn set_arpeggio_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.arpeggio = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_arpeggio_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].arpeggio);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_arpeggio_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].arpeggio);

        assert_eq!(set_arpeggio_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_arpeggio_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_arpeggio_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_arpeggio_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_arpeggio_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn cycle_tremolo_walks_slash_counts_from_first_note() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        let one =
            cycle_tremolo_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("cycle sets one slash");
        assert_eq!(one.target, 1);
        assert_eq!(one.changed_indexes, vec![0, 1, 2]);
        assert_eq!(one.notes[3], notes[3]);

        let two =
            cycle_tremolo_on_selection(&one.notes, 1, &[0, 1, 2]).expect("cycle sets two slashes");
        assert_eq!(two.target, 2);
        assert_eq!(two.changed_indexes, vec![0, 1, 2]);

        // Mixed: first note at 3 wraps the whole selection to 0;
        // a note already at target stays out of changed_indexes.
        let mut mixed = notes.clone();
        mixed[0].tremolo = 3;
        mixed[1].tremolo = 0;
        mixed[2].tremolo = 2;
        let cleared =
            cycle_tremolo_on_selection(&mixed, 1, &[0, 1, 2]).expect("cycle wraps to none");
        assert_eq!(cleared.target, 0);
        assert_eq!(cleared.changed_indexes, vec![0, 2]);

        assert_eq!(cycle_tremolo_on_selection(&notes, 1, &[3]), None);
        assert_eq!(cycle_tremolo_on_selection(&notes, 1, &[]), None);
        assert_eq!(cycle_tremolo_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn toggle_gliss_pairs_selection_edges_and_clears() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        let marked = toggle_gliss_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("pair sets");
        assert_eq!(marked.changed_indexes, vec![0, 2]);
        assert!(marked.marked);
        assert!(marked.notes[0].gliss_start && !marked.notes[0].gliss_end);
        assert!(!marked.notes[2].gliss_start && marked.notes[2].gliss_end);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = toggle_gliss_on_selection(&marked.notes, 1, &[0, 1, 2]).expect("pair clears");
        assert_eq!(cleared.changed_indexes, vec![0, 2]);
        assert!(!cleared.marked);
        assert!(!cleared.notes[0].gliss_start && !cleared.notes[2].gliss_end);

        let single = toggle_gliss_on_selection(&notes, 1, &[1]).expect("single marks");
        assert_eq!(single.changed_indexes, vec![1]);
        assert!(single.notes[1].gliss_start && single.notes[1].gliss_end);

        assert_eq!(toggle_gliss_on_selection(&notes, 1, &[3]), None);
        assert_eq!(toggle_gliss_on_selection(&notes, 1, &[]), None);
        assert_eq!(toggle_gliss_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn set_cue_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.cue = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_cue_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].cue);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_cue_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].cue);

        assert_eq!(set_cue_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_cue_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_cue_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_cue_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_cue_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn set_harmonic_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.harmonic = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_harmonic_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].harmonic);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_harmonic_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].harmonic);

        assert_eq!(set_harmonic_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_harmonic_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_harmonic_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_harmonic_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_harmonic_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn cycle_fingering_walks_digits_from_first_note() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        let one =
            cycle_fingering_on_selection(&notes, 1, &[0, 1, 2, 3]).expect("cycle sets digit one");
        assert_eq!(one.target, 1);
        assert_eq!(one.changed_indexes, vec![0, 1, 2]);
        assert_eq!(one.notes[1].fingering, 1);
        assert_eq!(one.notes[3], notes[3]);

        // Mixed: first note at 5 wraps the selection to none;
        // a note already at target is untouched.
        let mut mixed = notes.clone();
        mixed[0].fingering = 5;
        mixed[1].fingering = 0;
        mixed[2].fingering = 3;
        let cleared =
            cycle_fingering_on_selection(&mixed, 1, &[0, 1, 2]).expect("cycle wraps to none");
        assert_eq!(cleared.target, 0);
        assert_eq!(cleared.changed_indexes, vec![0, 2]);

        assert_eq!(cycle_fingering_on_selection(&notes, 1, &[3]), None);
        assert_eq!(cycle_fingering_on_selection(&notes, 1, &[]), None);
        assert_eq!(cycle_fingering_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn set_let_ring_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.let_ring = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_let_ring_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].let_ring);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_let_ring_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].let_ring);

        assert_eq!(set_let_ring_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_let_ring_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_let_ring_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_let_ring_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_let_ring_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn set_slash_head_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.slash_head = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_slash_head_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].slash_head);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared = set_slash_head_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].slash_head);

        assert_eq!(set_slash_head_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_slash_head_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_slash_head_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_slash_head_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_slash_head_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn cycle_string_number_walks_digits_from_first_note() {
        let first = piano_note(1, 60);
        let mut middle = piano_note(1, 64);
        middle.start_beat = 1.0;
        let mut last = piano_note(1, 67);
        last.start_beat = 2.0;
        let foreign = piano_note(2, 69);
        let notes = vec![first, middle, last, foreign];

        let one = cycle_string_number_on_selection(&notes, 1, &[0, 1, 2, 3])
            .expect("cycle sets string one");
        assert_eq!(one.target, 1);
        assert_eq!(one.changed_indexes, vec![0, 1, 2]);
        assert_eq!(one.notes[2].string_number, 1);
        assert_eq!(one.notes[3], notes[3]);

        // First note at 6 wraps the selection to none; a note
        // already at target stays out of changed_indexes.
        let mut mixed = notes.clone();
        mixed[0].string_number = 6;
        mixed[1].string_number = 0;
        mixed[2].string_number = 3;
        let cleared =
            cycle_string_number_on_selection(&mixed, 1, &[0, 1, 2]).expect("cycle wraps to none");
        assert_eq!(cleared.target, 0);
        assert_eq!(cleared.changed_indexes, vec![0, 2]);

        assert_eq!(cycle_string_number_on_selection(&notes, 1, &[3]), None);
        assert_eq!(cycle_string_number_on_selection(&notes, 1, &[]), None);
        assert_eq!(cycle_string_number_on_selection(&notes, 0, &[0]), None);
    }

    #[test]
    fn set_parenthesized_on_selection_sets_only_selected_on_track() {
        let first = piano_note(1, 60);
        let foreign = piano_note(2, 64);
        let unselected = piano_note(1, 67);
        let mut already = piano_note(1, 69);
        already.parenthesized = true;
        let notes = vec![first, foreign, unselected, already];

        let marked = set_parenthesized_on_selection(&notes, 1, &[0, 1, 3], true)
            .expect("one selected note gains the mark");
        assert_eq!(marked.changed_indexes, vec![0]);
        assert!(marked.notes[0].parenthesized);
        assert_eq!(marked.notes[1], notes[1]);
        assert_eq!(marked.notes[2], notes[2]);
        assert_eq!(marked.notes[3], notes[3]);

        let cleared =
            set_parenthesized_on_selection(&notes, 1, &[3], false).expect("the mark clears");
        assert_eq!(cleared.changed_indexes, vec![3]);
        assert!(!cleared.notes[3].parenthesized);

        assert_eq!(set_parenthesized_on_selection(&notes, 1, &[3], true), None);
        assert_eq!(set_parenthesized_on_selection(&notes, 1, &[1], true), None);
        assert_eq!(set_parenthesized_on_selection(&notes, 1, &[], true), None);
        assert_eq!(set_parenthesized_on_selection(&notes, 0, &[0], true), None);
        assert_eq!(set_parenthesized_on_selection(&notes, 1, &[9], true), None);
    }

    #[test]
    fn split_notes_at_beat_halves_selected_spanning_notes_only() {
        // Index 0: selected, spans the cut. Index 1: selected but on
        // another track. Index 2: on track, spans the cut, unselected.
        let mut first = piano_note(1, 60);
        first.start_beat = 0.0;
        first.length_beats = 2.0;
        first.velocity = 77;
        first.lyric = "la".to_owned();
        let mut foreign = piano_note(2, 64);
        foreign.start_beat = 0.0;
        foreign.length_beats = 2.0;
        let mut unselected = piano_note(1, 67);
        unselected.start_beat = 0.0;
        unselected.length_beats = 2.0;
        let notes = vec![first, foreign, unselected];

        let split = split_notes_at_beat(&notes, 1, &[0, 1], 1.0)
            .expect("the selected spanning note must split");
        assert_eq!(split.len(), 4);
        // First half keeps the start; second half starts at the cut.
        assert_eq!(
            (split[0].start_beat, split[0].length_beats),
            (0.0, 1.0),
            "first half: {split:?}"
        );
        assert_eq!((split[1].start_beat, split[1].length_beats), (1.0, 1.0));
        // Both halves inherit pitch/velocity/lyric like a copy clone.
        for half in &split[..2] {
            assert_eq!((half.track_id, half.pitch, half.velocity), (1, 60, 77));
            assert_eq!(half.lyric, "la");
        }
        // Foreign-track and unselected notes pass through unsplit.
        assert_eq!(split[2], notes[1]);
        assert_eq!(split[3], notes[2]);
    }

    #[test]
    fn split_notes_at_beat_refuses_cuts_outside_or_too_close_to_an_edge() {
        let mut note = piano_note(1, 60);
        note.start_beat = 1.0;
        note.length_beats = 2.0;
        let notes = vec![note.clone()];
        // Before, at the start, at the end, and after the note: no cut.
        for beat in [0.5, 1.0, 3.0, 3.5] {
            assert_eq!(
                split_notes_at_beat(&notes, 1, &[0], beat),
                None,
                "beat {beat} must not split"
            );
        }
        // Within the contract floor of either edge: no cut (the remnant
        // would be stretched by `notes_to_contracts` on commit).
        assert_eq!(
            split_notes_at_beat(&notes, 1, &[0], 1.0 + PIANO_SPLIT_MIN_BEATS / 2.0),
            None
        );
        assert_eq!(
            split_notes_at_beat(&notes, 1, &[0], 3.0 - PIANO_SPLIT_MIN_BEATS / 2.0),
            None
        );
        // Exactly at the floor from an edge still cuts.
        let at_left_floor =
            split_notes_at_beat(&notes, 1, &[0], 1.0 + PIANO_SPLIT_MIN_BEATS).expect("floor cut");
        assert_eq!(at_left_floor.len(), 2);
        // Degenerate guards: empty selection, track 0, non-finite cut,
        // and a stale selected index that matches nothing.
        assert_eq!(split_notes_at_beat(&notes, 1, &[], 2.0), None);
        assert_eq!(split_notes_at_beat(&notes, 0, &[0], 2.0), None);
        assert_eq!(split_notes_at_beat(&notes, 1, &[0], f32::NAN), None);
        assert_eq!(split_notes_at_beat(&notes, 1, &[9], 2.0), None);
        // A multi-selection cut splits every spanning note at once.
        let mut chord_top = piano_note(1, 64);
        chord_top.start_beat = 1.0;
        chord_top.length_beats = 2.0;
        let chord = vec![note, chord_top];
        let split = split_notes_at_beat(&chord, 1, &[0, 1], 2.0).expect("both halves split");
        assert_eq!(split.len(), 4);
        assert_eq!(
            split
                .iter()
                .map(|note| (note.pitch, note.start_beat, note.length_beats))
                .collect::<Vec<_>>(),
            vec![
                (60, 1.0, 1.0),
                (60, 2.0, 1.0),
                (64, 1.0, 1.0),
                (64, 2.0, 1.0)
            ]
        );
    }

    #[test]
    fn split_detailed_reports_split_indexes_and_other_track_skips() {
        // Index 0: selected on track 1, spans. Index 1: selected on
        // track 2 (skipped). Index 2: on track 1, spans, unselected.
        // Index 3: selected on track 3 (also skipped).
        let span = |track_id, pitch| {
            let mut note = piano_note(track_id, pitch);
            note.start_beat = 0.0;
            note.length_beats = 2.0;
            note
        };
        let notes = vec![span(1, 60), span(2, 64), span(1, 67), span(3, 69)];
        // Stale index 99 and the duplicate 1 name no extra skips.
        let selected = [3usize, 0, 1, 99, 1];
        assert_eq!(
            selected_other_track_indexes(&notes, 1, &selected),
            vec![1, 3]
        );
        assert!(selected_other_track_indexes(&notes, 1, &[0, 2]).is_empty());
        assert!(selected_other_track_indexes(&notes, 1, &[99]).is_empty());

        let outcome = split_notes_at_beat_detailed(&notes, 1, &selected, 1.0)
            .expect("the on-track spanning note must split");
        assert_eq!(outcome.split_indexes, vec![0]);
        assert_eq!(outcome.notes.len(), notes.len() + 1);
        // Skipped and unselected notes pass through untouched.
        assert_eq!(outcome.notes[2], notes[1]);
        assert_eq!(outcome.notes[3], notes[2]);
        assert_eq!(outcome.notes[4], notes[3]);
        // Both minted halves are reported for retention exclusion.
        assert_eq!(
            outcome.split_produced_notes,
            vec![outcome.notes[0].clone(), outcome.notes[1].clone()]
        );
        // The plain helper is the detailed result without indexes.
        assert_eq!(
            split_notes_at_beat(&notes, 1, &selected, 1.0).expect("plain split"),
            outcome.notes
        );
        // Only other-track selections: detailed refuses like plain.
        assert_eq!(split_notes_at_beat_detailed(&notes, 1, &[1, 3], 1.0), None);
    }

    #[test]
    fn locate_notes_by_value_finds_retained_notes_in_republished_order() {
        // Republished order is track/start/pitch sorted: the split
        // second half (track 1, beat 1) lands after the retained
        // on-track note at beat 0.5, so pre-split indexes shift.
        let mut retained_track1 = piano_note(1, 62);
        retained_track1.start_beat = 0.5;
        retained_track1.length_beats = 2.0;
        let first_half = piano_note(1, 60);
        let mut second_half = piano_note(1, 60);
        second_half.start_beat = 1.0;
        let mut foreign = piano_note(2, 64);
        foreign.start_beat = 0.0;
        foreign.length_beats = 2.0;
        let republished = vec![
            first_half,
            retained_track1.clone(),
            second_half,
            foreign.clone(),
            foreign.clone(),
        ];
        // Retained notes are found at their new positions, inside
        // the 0.01 beat tolerance the engine round-trip quantizes to.
        let mut retained_again = retained_track1.clone();
        retained_again.start_beat = 0.505;
        assert_eq!(
            locate_notes_by_value(&republished, &[foreign.clone(), retained_track1.clone()]),
            vec![Some(3), Some(1)]
        );
        assert_eq!(
            locate_notes_by_value(&republished, &[retained_again]),
            vec![Some(1)]
        );
        // Duplicate expected notes claim distinct matches; claims do
        // not leak across calls.
        assert_eq!(
            locate_notes_by_value(&republished, &[foreign.clone(), foreign.clone()]),
            vec![Some(3), Some(4)]
        );
        assert_eq!(
            locate_notes_by_value(&republished, &[piano_note(1, 60), piano_note(1, 60)]),
            vec![Some(0), None]
        );
        assert_eq!(
            locate_notes_by_value(&republished, &[piano_note(9, 60)]),
            vec![None]
        );
        assert!(locate_notes_by_value(&republished, &[]).is_empty());
    }

    #[test]
    fn locate_after_split_never_claims_a_produced_half_for_a_retained_twin() {
        // The split source spans the beat-1 cut. A retained note
        // starts exactly at the cut with the source's pitch/velocity
        // and the second half's length; another retained note
        // coincides with the first half. Both match a half by the
        // locator identity (only the lyric differs), so plain
        // scan-order locating lands on whichever half comes first.
        let mut split_source = piano_note(1, 60);
        split_source.start_beat = 0.0;
        split_source.length_beats = 2.0;
        split_source.velocity = 77;
        split_source.lyric = "split".to_owned();
        let mut retained_at_cut = piano_note(1, 60);
        retained_at_cut.start_beat = 1.0;
        retained_at_cut.length_beats = 1.0;
        retained_at_cut.velocity = 77;
        retained_at_cut.lyric = "retained".to_owned();
        let mut retained_at_start = piano_note(1, 60);
        retained_at_start.start_beat = 0.0;
        retained_at_start.length_beats = 1.0;
        retained_at_start.velocity = 77;
        retained_at_start.lyric = "first retained".to_owned();
        let notes = vec![
            split_source,
            retained_at_cut.clone(),
            retained_at_start.clone(),
        ];

        let outcome =
            split_notes_at_beat_detailed(&notes, 1, &[0, 1, 2], 1.0).expect("source splits");
        assert_eq!(outcome.split_indexes, vec![0]);
        let first_half = outcome.split_produced_notes[0].clone();
        let second_half = outcome.split_produced_notes[1].clone();
        assert_eq!((first_half.start_beat, first_half.length_beats), (0.0, 1.0));
        assert_eq!(
            (second_half.start_beat, second_half.length_beats),
            (1.0, 1.0)
        );

        // Adversarial republished order: each produced half scans
        // before the retained twin it impersonates.
        let republished = vec![
            second_half.clone(),
            retained_at_cut.clone(),
            first_half.clone(),
            retained_at_start.clone(),
        ];
        let retained = [retained_at_cut.clone(), retained_at_start.clone()];
        // The bug being fixed: plain locating claims both halves.
        assert_eq!(
            locate_notes_by_value(&republished, &retained),
            vec![Some(0), Some(2)]
        );
        // With the produced halves reserved, each retained note
        // claims its own occurrence.
        assert_eq!(
            locate_notes_by_value_excluding_split_produced(
                &republished,
                &retained,
                &outcome.split_produced_notes,
            ),
            vec![Some(1), Some(3)]
        );

        // Reservation is a per-half count, not a blanket ban on the
        // identity: a retained note value-identical in *every* field
        // to a half still claims the other identical occurrence.
        let identical = vec![second_half.clone(), second_half.clone()];
        assert_eq!(
            locate_notes_by_value_excluding_split_produced(
                &identical,
                &[second_half.clone()],
                &[second_half],
            ),
            vec![Some(1)]
        );
    }

    /// Reset the session piano view thread-local (and the shared
    /// geometry window offset) so a follow test cannot leak manual
    /// state into a later test reusing this pool thread.
    fn reset_piano_view() {
        PIANO_VIEW.with(|cell| *cell.borrow_mut() = PianoViewState::default());
        crate::ui_shared::arrange_model::set_piano_roll_window_start(0.0);
    }

    fn piano_four_four_starts(end: f64) -> Vec<MeasureStart> {
        (0..)
            .map(|bar| MeasureStart {
                beat: (bar as f64 * 4.0) as f32,
                number: bar + 1,
            })
            .take_while(|measure| f64::from(measure.beat) <= end)
            .collect()
    }

    fn piano_pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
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

    #[test]
    fn piano_view_default_is_fit_all_and_static() {
        reset_piano_view();
        let view = PianoViewState::default();
        assert!(
            !view.follow,
            "piano defaults to the historical fit-all view"
        );
        assert_eq!(view.manual_start, None);
        assert_eq!(view.window_beats, PIANO_WINDOW_BEATS);
        // Toggle off = static: with no override the whole timeline is
        // the window whatever the playhead does, including past the
        // selected span or back at the start.
        let starts = piano_four_four_starts(256.0);
        for playhead in [0.0, 10.0, 63.9, 64.0, 70.0, 200.0, 255.9] {
            assert_eq!(
                resolve_piano_window(playhead, &starts, 256.0, view),
                (0.0, 256.0),
                "fit-all must not page at playhead {playhead}"
            );
        }
        reset_piano_view();
    }

    #[test]
    fn piano_follow_hysteresis_pages_only_when_playhead_exits() {
        let starts = piano_four_four_starts(256.0);
        let following = |last_start: f64| PianoViewState {
            follow: true,
            manual_start: None,
            window_beats: 64.0,
            last_start,
        };
        // Inside [start, start + span): unchanged, edges included —
        // no jitter or re-snap under playback.
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, following(0.0)),
            (0.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(63.9, &starts, 256.0, following(0.0)),
            (0.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(64.0, &starts, 256.0, following(64.0)),
            (64.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(127.9, &starts, 256.0, following(64.0)),
            (64.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, following(6.0)),
            (6.0, 64.0)
        );
        // Exiting right at the span end pages to the playhead's bar.
        assert_eq!(
            resolve_piano_window(64.0, &starts, 256.0, following(0.0)),
            (64.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(70.0, &starts, 256.0, following(0.0)),
            (68.0, 64.0)
        );
        // Seeking back before the window snaps back the same way.
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, following(64.0)),
            (8.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(0.0, &starts, 256.0, following(64.0)),
            (0.0, 64.0)
        );
        // A non-finite playhead keeps the current window.
        assert_eq!(
            resolve_piano_window(f64::NAN, &starts, 256.0, following(64.0)),
            (64.0, 64.0)
        );
        // Past the last supplied bar the snap extrapolates by bar length.
        assert_eq!(
            resolve_piano_window(300.0, &starts, 1024.0, following(0.0)),
            (300.0, 64.0)
        );
    }

    #[test]
    fn piano_follow_short_timeline_always_fits() {
        let starts = piano_four_four_starts(64.0);
        // Timeline at/under the selected span: effective span is the
        // timeline itself, start 0, even at the exact end beat.
        let following = PianoViewState {
            follow: true,
            manual_start: None,
            window_beats: 64.0,
            last_start: 0.0,
        };
        for playhead in [0.0, 16.0, 31.9, 32.0] {
            assert_eq!(
                resolve_piano_window(playhead, &starts, 32.0, following),
                (0.0, 32.0),
                "short timeline must fit at playhead {playhead}"
            );
        }
    }

    #[test]
    fn piano_manual_override_wins_and_follow_reengages() {
        let starts = piano_four_four_starts(256.0);
        // Pure resolution: manual wins wherever the playhead sits, a
        // stashed override is ignored while follow is on, and a
        // non-finite override falls back to the last painted start.
        let manual = PianoViewState {
            follow: false,
            manual_start: Some(128.0),
            window_beats: 64.0,
            last_start: 0.0,
        };
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, manual),
            (128.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(200.0, &starts, 256.0, manual),
            (128.0, 64.0)
        );
        assert_eq!(
            resolve_piano_window(f64::NAN, &starts, 256.0, manual),
            (128.0, 64.0)
        );
        let following = PianoViewState {
            follow: true,
            last_start: 128.0,
            ..manual
        };
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, following),
            (8.0, 64.0),
            "follow ignores the stale override and snaps to the playhead bar"
        );
        let bogus = PianoViewState {
            manual_start: Some(f64::NAN),
            ..manual
        };
        assert_eq!(
            resolve_piano_window(10.0, &starts, 256.0, bogus),
            (0.0, 64.0)
        );

        // Thread-local ops (exactly what the header closures call): a
        // manual scroll breaks follow at the scrolled start, FOLLOW
        // re-engages and clears the override, and breaking follow
        // freezes the last painted window.
        reset_piano_view();
        PIANO_VIEW.with(|cell| cell.borrow_mut().last_start = 64.0);
        assert_eq!(piano_view_scroll_by(16.0), 80.0);
        let view = piano_view_snapshot();
        assert!(!view.follow, "a manual scroll breaks follow");
        assert_eq!(view.manual_start, Some(80.0));
        assert_eq!(piano_resolved_window_start(), 80.0);
        assert!(piano_view_toggle_follow(), "FOLLOW re-engages");
        let view = piano_view_snapshot();
        assert!(view.follow);
        assert_eq!(view.manual_start, None, "follow clears the override");
        assert!(!piano_view_toggle_follow(), "toggling off breaks follow");
        assert_eq!(
            piano_view_snapshot().manual_start,
            Some(64.0),
            "breaking follow freezes the last painted window"
        );
        reset_piano_view();
    }

    #[test]
    fn piano_scroll_clamps_at_zero_and_tolerates_non_finite_deltas() {
        reset_piano_view();
        PIANO_VIEW.with(|cell| cell.borrow_mut().last_start = 8.0);
        assert_eq!(piano_view_scroll_by(-16.0), 0.0, "scroll clamps at beat 0");
        assert_eq!(
            piano_view_scroll_by(f64::NAN),
            0.0,
            "a non-finite delta keeps the current start"
        );
        assert_eq!(piano_view_scroll_by(16.0), 16.0);
        reset_piano_view();
    }

    #[test]
    fn piano_zoom_spans_sanitize_and_cycle() {
        for span in PIANO_WINDOW_SPANS {
            assert_eq!(sanitize_piano_window_beats(span), span);
        }
        assert_eq!(sanitize_piano_window_beats(f64::NAN), 64.0);
        assert_eq!(sanitize_piano_window_beats(0.0), 32.0);
        assert_eq!(sanitize_piano_window_beats(999.0), 128.0);
        assert_eq!(
            sanitize_piano_window_beats(48.0),
            32.0,
            "ties keep the smaller span"
        );
        assert_eq!(cycle_piano_window_beats(32.0), 64.0);
        assert_eq!(cycle_piano_window_beats(64.0), 128.0);
        assert_eq!(
            cycle_piano_window_beats(128.0),
            32.0,
            "zoom wraps to the closest span"
        );
        assert_eq!(cycle_piano_window_beats(f64::NAN), 128.0);

        // The thread-local cycler only lands on selectable spans and
        // leaves follow/manual alone.
        reset_piano_view();
        assert_eq!(piano_view_cycle_zoom(), 128.0);
        assert_eq!(piano_view_cycle_zoom(), 32.0);
        let view = piano_view_snapshot();
        assert!(!view.follow);
        assert_eq!(view.manual_start, None);
        reset_piano_view();
    }

    #[test]
    fn piano_window_offset_drives_geometry_and_pointer_add() {
        reset_piano_view();
        // 640px over a 32-beat window = 20px/beat. Construction resets
        // the shared window offset to the historical fit mapping.
        let notes = piano_notes_at(&[(67u8, 84.0)]);
        let geometry = piano_roll_geometry(640.0, 160.0, 32.0, &notes);
        assert_eq!(geometry.px_per_beat, 20.0);
        assert_eq!(geometry.x_for_beat(84.0), 1680.0);
        // Window [80, 112): beat 84 paints 80px in and hits back at 84.
        crate::ui_shared::arrange_model::set_piano_roll_window_start(80.0);
        assert_eq!(geometry.x_for_beat(80.0), 0.0);
        assert_eq!(geometry.x_for_beat(84.0), 80.0);
        assert_eq!(geometry.beat_at_x(80.0), 84.0);
        assert_eq!(geometry.beat_at_x(160.0), 88.0);
        // A fresh construction resets the offset again.
        let refit = piano_roll_geometry(640.0, 160.0, 32.0, &notes);
        assert_eq!(refit.x_for_beat(84.0), 1680.0);

        // End to end through the real pointer handler: with the
        // manual window stashed exactly as the paint leaves it, an
        // empty click at the windowed position for beat 88 adds there,
        // not at the fit-to-timeline beat.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start84 = core.beats_to_samples(84.0);
        core.set_midi_note(track, 67, 100, start84, core.beats_to_samples(1.0));
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 1);
        std::mem::forget(context);

        let geometry = piano_roll_geometry(640.0, 160.0, 32.0, &app.piano_notes.get());
        crate::ui_shared::arrange_model::set_piano_roll_window_start(80.0);
        app.piano_geometry = geometry;
        app.piano_canvas_height = 200.0;
        let click_x = f64::from(geometry.x_for_beat(88.0));
        let click_y = f64::from(geometry.y_for_pitch(67)) + 2.0;
        assert!(app.on_piano_pointer(piano_pointer(CanvasPointerPhase::Down, click_x, click_y)));
        assert!(app.on_piano_pointer(piano_pointer(CanvasPointerPhase::Up, click_x, click_y)));
        let added = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .filter(|note| note.track_id == track && note.pitch == 67)
        .find(|note| (note.start_beat - 88.0).abs() < 0.001)
        .expect("windowed click must add the note at beat 88");
        assert!(
            (added.start_beat - 88.0).abs() < 0.001,
            "added note: {added:?}"
        );
        reset_piano_view();
    }

    fn piano_notes_at(specs: &[(u8, f32)]) -> Vec<PianoNote> {
        specs
            .iter()
            .map(|&(pitch, start_beat)| {
                let mut note = piano_note(1, pitch);
                note.start_beat = start_beat;
                note
            })
            .collect()
    }

    #[test]
    fn piano_scene_revision_folds_the_view_state() {
        reset_piano_view();
        PIANO_VIEW.with(|cell| cell.borrow_mut().last_start = 64.0);
        let followed = piano_scene_revision(7);
        // Same base revision, zoomed: the revision must move so a
        // paused canvas repaints.
        assert_eq!(piano_view_cycle_zoom(), 128.0);
        assert_ne!(piano_scene_revision(7), followed);
        // Manual scroll on top: moves again.
        piano_view_scroll_by(16.0);
        let manual = piano_scene_revision(7);
        assert_ne!(manual, followed);
        // Re-engaging follow moves it once more (follow bit).
        piano_view_toggle_follow();
        assert_ne!(piano_scene_revision(7), manual);
        reset_piano_view();
    }
}
