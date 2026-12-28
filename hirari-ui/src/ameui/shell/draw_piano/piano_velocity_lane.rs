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

/// Advanced piano tool sections (transform/expression/notation/groove/
/// chord) are collapsed by default so the toolbar stays compact; the
/// MORE TOOLS toggle expands them and tests that exercise advanced
/// controls opt in explicitly.
thread_local! {
    static PIANO_ADVANCED_TOOLS_OPEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PIANO_ADVANCED_SHOW_ALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PIANO_TOOLS_SECTION: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

pub(in crate::ameui) fn piano_advanced_tools_visible() -> bool {
    PIANO_ADVANCED_TOOLS_OPEN.with(|cell| cell.get())
}

/// Interactive MORE TOOLS toggle: opens the tool panel in accordion
/// mode (one section at a time), not the flat all-sections test mode.
pub(in crate::ameui) fn toggle_piano_advanced_tools() -> bool {
    PIANO_ADVANCED_TOOLS_OPEN.with(|cell| {
        let next = !cell.get();
        cell.set(next);
        if next {
            PIANO_ADVANCED_SHOW_ALL.with(|all| all.set(false));
        }
        next
    })
}

/// Test/screenshot helper: set visibility and show every section at
/// once so tests that drive advanced controls directly find them.
pub(in crate::ameui) fn set_piano_advanced_tools(visible: bool) {
    PIANO_ADVANCED_TOOLS_OPEN.with(|cell| cell.set(visible));
    PIANO_ADVANCED_SHOW_ALL.with(|cell| cell.set(visible));
}

/// Open or close the docked tool panel in its accordion presentation
/// (used by screenshot hooks and tests of the interactive layout).
pub(in crate::ameui) fn set_piano_tools_panel_accordion(visible: bool) {
    PIANO_ADVANCED_TOOLS_OPEN.with(|cell| cell.set(visible));
    PIANO_ADVANCED_SHOW_ALL.with(|cell| cell.set(false));
}

pub(in crate::ameui) fn piano_tools_show_all_sections() -> bool {
    PIANO_ADVANCED_SHOW_ALL.with(|cell| cell.get())
}

pub(in crate::ameui) fn piano_tools_open_section() -> Option<usize> {
    let value = PIANO_TOOLS_SECTION.with(|cell| cell.get());
    usize::try_from(value).ok()
}

pub(in crate::ameui) fn toggle_piano_tools_section(section: usize) -> Option<usize> {
    PIANO_TOOLS_SECTION.with(|cell| {
        let current = usize::try_from(cell.get()).ok();
        let next = if current == Some(section) {
            None
        } else {
            Some(section)
        };
        cell.set(next.map_or(-1, |value| value as i32));
        next
    })
}

pub(in crate::ameui) fn set_piano_tools_section(section: usize) {
    PIANO_TOOLS_SECTION.with(|cell| cell.set(section as i32));
}

/// Default piano-roll window span in beats: four 4/4 bars, a usable
/// editing zoom for note-length work out of the box. The window is active
/// by default (manual start 0) so short notes are not squeezed into a
/// whole-timeline fit.
pub(in crate::ameui) const PIANO_WINDOW_BEATS: f64 = 16.0;

/// Selectable piano window spans, in beats: 1 bar through 32 bars. The
/// header zoom controls step through these and the canvas fits the span
/// clamped to the timeline length (short timelines fit entirely).
const PIANO_WINDOW_SPANS: [f64; 6] = [4.0, 8.0, 16.0, 32.0, 64.0, 128.0];

/// The nearest selectable span to `beats` (ties keep the smaller span;
/// non-finite falls back to the 16-beat default). Mirrors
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
/// 128 back to 4 (the header zoom cycler's step).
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
/// Piano defaults to follow OFF with a manual window start of 0 and a
/// 16-beat span (four 4/4 bars): an immediately usable note-editing zoom
/// rather than squeezing the whole timeline. FOLLOW ON pages the window
/// with the playhead; scrolling/zooming keeps the windowed mode active.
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
            manual_start: Some(0.0),
            window_beats: PIANO_WINDOW_BEATS,
            last_start: 0.0,
        }
    }
}

thread_local! {
    static PIANO_VIEW: std::cell::RefCell<PianoViewState> = const {
        std::cell::RefCell::new(PianoViewState {
            follow: false,
            manual_start: Some(0.0),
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
    let anchor = piano_resolved_window_start();
    PIANO_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        if !view.follow && view.manual_start.is_none() {
            view.manual_start = Some(anchor);
        }
        view.window_beats = cycle_piano_window_beats(view.window_beats);
        view.window_beats
    })
}

/// Step the piano window span one notch up (zoom in -> 4) or down
/// (zoom out -> 128), clamping at the ends instead of wrapping — the
/// keyboard +/- sibling of the header zoom cycler. Returns the new span.
pub(in crate::ameui) fn piano_view_step_zoom(zoom_in: bool) -> f64 {
    let anchor = piano_resolved_window_start();
    PIANO_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        if !view.follow && view.manual_start.is_none() {
            view.manual_start = Some(anchor);
        }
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

/// Fit the piano window to a beat range (the header FIT button):
/// picks the smallest selectable span that holds the range with 10%
/// padding, centers the range in the window and turns follow off.
/// Non-finite or empty ranges are refused (None) without touching the
/// view. Returns the new (start, span) on success.
pub(in crate::ameui) fn piano_view_fit_range(start_beat: f64, end_beat: f64) -> Option<(f64, f64)> {
    if !start_beat.is_finite() || !end_beat.is_finite() || end_beat <= start_beat {
        return None;
    }
    let low = start_beat.max(0.0);
    let width = (end_beat - low).max(0.25);
    let required = width * 1.1;
    let span = PIANO_WINDOW_SPANS
        .iter()
        .copied()
        .find(|candidate| *candidate >= required)
        .unwrap_or_else(|| *PIANO_WINDOW_SPANS.last().unwrap_or(&PIANO_WINDOW_BEATS));
    let centered = (low + width * 0.5 - span * 0.5).max(0.0);
    PIANO_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        view.follow = false;
        view.manual_start = Some(centered);
        view.window_beats = span;
    });
    Some((centered, span))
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
