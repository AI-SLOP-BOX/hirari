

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
    /// Score-PDF systems-per-page override: 0 = paper default
    /// (2 landscape / 3 portrait), 2/3/4 = fixed slots per page.
    pub(in crate::ameui) pdf_systems_per_page: u8,
    /// Whether the final system is justified to the slot width too
    /// (engraved publications often stretch the last line).
    pub(in crate::ameui) pdf_justify_last: bool,
}

impl Default for NotationViewState {
    fn default() -> Self {
        Self {
            follow: true,
            manual_start: None,
            window_beats: NOTATION_WINDOW_BEATS,
            pdf_paper: 0,
            pdf_systems_per_page: 0,
            pdf_justify_last: false,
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
            pdf_systems_per_page: 0,
            pdf_justify_last: false,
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

/// Session override for [`notation_pdf_systems_per_page`], active
/// while an all-pages export runs (the guard restores it on drop so
/// a failed export never leaks the layout into later renders/tests).
thread_local! {
    static NOTATION_PDF_SYSTEMS_OVERRIDE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// RAII scope applying `setting` (0=paper default, 2/3/4 forced) to
/// the pagination helpers for the duration of one export.
pub(in crate::ameui) struct NotationPdfSystemsGuard {
    previous: usize,
}

impl NotationPdfSystemsGuard {
    pub(in crate::ameui) fn enter(setting: u8) -> Self {
        let forced = if (2..=4).contains(&setting) {
            usize::from(setting)
        } else {
            0
        };
        let previous = NOTATION_PDF_SYSTEMS_OVERRIDE.with(|cell| cell.replace(forced));
        Self { previous }
    }
}

impl Drop for NotationPdfSystemsGuard {
    fn drop(&mut self) {
        NOTATION_PDF_SYSTEMS_OVERRIDE.with(|cell| cell.set(self.previous));
    }
}

pub(in crate::ameui) fn notation_pdf_systems_set_override(forced: usize) {
    NOTATION_PDF_SYSTEMS_OVERRIDE.with(|cell| {
        cell.set(if (0..=4).contains(&forced) { forced } else { 0 })
    });
}

pub(in crate::ameui) fn notation_pdf_systems_label(setting: u8) -> String {
    match setting {
        2 => "2/PG".to_owned(),
        3 => "3/PG".to_owned(),
        4 => "4/PG".to_owned(),
        _ => "AUTO".to_owned(),
    }
}

pub(in crate::ameui) fn notation_view_cycle_pdf_systems() -> u8 {
    const OPTIONS: [u8; 4] = [0, 2, 3, 4];
    NOTATION_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        let pos = OPTIONS
            .iter()
            .position(|option| *option == view.pdf_systems_per_page)
            .unwrap_or(0);
        view.pdf_systems_per_page = OPTIONS[(pos + 1) % OPTIONS.len()];
        view.pdf_systems_per_page
    })
}

pub(in crate::ameui) fn notation_view_toggle_pdf_justify_last() -> bool {
    NOTATION_VIEW.with(|cell| {
        let mut view = cell.borrow_mut();
        view.pdf_justify_last = !view.pdf_justify_last;
        view.pdf_justify_last
    })
}

/// Systems stacked per page in all-pages exports (batch 548):
/// 2 on landscape paper, 3 on portrait, or the active session/export
/// override (2/3/4) when one is set. Pure so the raster and vector
/// writers share the pagination geometry.
fn notation_pdf_systems_per_page(paper: (u32, u32)) -> usize {
    let forced = NOTATION_PDF_SYSTEMS_OVERRIDE.with(|cell| cell.get());
    if (2..=4).contains(&forced) {
        return forced;
    }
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
