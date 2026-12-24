//! Compact, vector drawn mixer for the lower arrange dock.
use super::draw_arrange::{draw_arrange_track_icon, svg_paths};
use crate::ameui::*;

fn draw_fader_scale(
    scene: &mut vello::Scene,
    x: f64,
    well_x: f64,
    scale_x: f64,
    fader_top: f64,
    fader_bottom: f64,
    fader_height: f64,
) {
    // dB ticks flanking the rail, the way a hardware console reads:
    // major at every 6 dB, minor every 3 dB, along the -18..0 dB travel.
    let tick = |db: i32| -> (f64, f64) {
        let gain = 10f64.powf(f64::from(db) / 20.0) as f32;
        let y = fader_bottom - fader_position(gain) * fader_height;
        (
            y.clamp(fader_top + 2.0, fader_bottom - 2.0),
            f64::from(db % 6 == 0),
        )
    };
    for db in [-3, -6, -9, -12, -15, -18, -24, -30, -36, -42, -48, -54] {
        let (y, major) = tick(db);
        let length = if major >= 0.5 { 5.0 } else { 3.0 };
        let color = if major >= 0.5 {
            Color::from_rgba8(150, 142, 175, 150)
        } else {
            Color::from_rgba8(130, 124, 158, 100)
        };
        let left_tick = Line::new((x + 6.0 * scale_x, y), (x + 6.0 * scale_x + length, y));
        scene.stroke(&Stroke::new(0.7), Affine::IDENTITY, color, None, &left_tick);
        let right_tick = Line::new(
            (well_x + 8.0 * scale_x, y),
            (well_x + 8.0 * scale_x + length, y),
        );
        scene.stroke(
            &Stroke::new(0.7),
            Affine::IDENTITY,
            color,
            None,
            &right_tick,
        );
    }
    // The labeled reference points make unity and the expanded fader range
    // readable across both compact and full mixer views.
    for db in [6, 0, -6, -12, -18, -36, -60] {
        let gain = 10f64.powf(f64::from(db) / 20.0) as f32;
        let y = fader_bottom - fader_position(gain) * fader_height;
        let dash = Line::new(
            (
                well_x + 8.0 * scale_x,
                y.clamp(fader_top + 2.0, fader_bottom - 2.0),
            ),
            (
                well_x + 8.0 * scale_x + 6.5,
                y.clamp(fader_top + 2.0, fader_bottom - 2.0),
            ),
        );
        scene.stroke(
            &Stroke::new(0.8),
            Affine::IDENTITY,
            Color::from_rgba8(170, 163, 196, 190),
            None,
            &dash,
        );
    }
}

fn meter_ramp(fraction: f64) -> Color {
    if fraction > 0.85 {
        Color::from_rgb8(246, 108, 122)
    } else if fraction > 0.68 {
        Color::from_rgb8(240, 172, 88)
    } else if fraction > 0.5 {
        Color::from_rgb8(199, 221, 104)
    } else {
        Color::from_rgb8(75, 219, 153)
    }
}

/// Short label + accent color for an insert slot chip, keyed by the
/// engine's plugin-type id (see `plugin_name` in the arrange model).
fn insert_chip_style(plugin_type: u32, _index: usize) -> (&'static str, Color) {
    match plugin_type {
        hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE => {
            ("EQ", Color::from_rgb8(75, 219, 153))
        }
        0 => ("LIM", Color::from_rgb8(242, 109, 125)),
        1 => ("CMP", Color::from_rgb8(245, 168, 96)),
        2 => ("GAT", Color::from_rgb8(105, 206, 222)),
        3 => ("SAT", Color::from_rgb8(228, 200, 104)),
        4 => ("TRS", Color::from_rgb8(186, 127, 237)),
        5 => ("DSR", Color::from_rgb8(240, 141, 189)),
        6 => ("DLY", Color::from_rgb8(69, 206, 222)),
        7 => ("RVB", Color::from_rgb8(199, 119, 209)),
        8 => ("DEQ", Color::from_rgb8(154, 213, 104)),
        9 => ("M/S", Color::from_rgb8(138, 143, 224)),
        10 => ("WID", Color::from_rgb8(110, 195, 245)),
        _ => ("FX", Color::from_rgb8(140, 134, 160)),
    }
}

const FADER_TAPER: [(f64, f64); 4] = [(0.0, -60.0), (0.2, -18.0), (0.85, 0.0), (1.0, 6.0)];

fn fader_position(gain: f32) -> f64 {
    let db = (20.0 * f64::from(gain.max(0.000_001)).log10()).clamp(-60.0, 6.0);
    for section in FADER_TAPER.windows(2) {
        let [(left, low), (right, high)] = [section[0], section[1]];
        if db <= high {
            return left + (right - left) * (db - low) / (high - low);
        }
    }
    1.0
}

pub(in crate::ameui) fn fader_gain(position: f64) -> f32 {
    let position = position.clamp(0.0, 1.0);
    if position == 0.0 {
        return 0.0;
    }
    for section in FADER_TAPER.windows(2) {
        let [(left, low), (right, high)] = [section[0], section[1]];
        if position <= right {
            let db = low + (high - low) * (position - left) / (right - left);
            return 10.0_f64.powf(db / 20.0) as f32;
        }
    }
    1.0
}

pub(in crate::ameui) fn mixer_fader_extent(height: f64, full: bool) -> (f64, f64) {
    let bottom = height - 82.0;
    // Full layout: 86 leaves room for the send wells (62..=71) and the
    // PRE/POST chip row below them (73..=84) above the fader travel.
    let top: f64 = if full { 86.0 } else { 62.0 };
    (top.min(bottom - 20.0), bottom)
}

/// Send-slot geometry shared by the paint here and the hit-testing in
/// `mixer_pointer`, so the drawn wells/chips and their targets cannot
/// diverge. Wells are the drag surface; chips are click-only.
pub(in crate::ameui) const MIXER_SEND_WELL_TOP: f64 = 62.0;
pub(in crate::ameui) const MIXER_SEND_WELL_BOTTOM: f64 = 71.0;
pub(in crate::ameui) const MIXER_SEND_CHIP_TOP: f64 = 73.0;
pub(in crate::ameui) const MIXER_SEND_CHIP_BOTTOM: f64 = 84.0;

/// Logical x range of a slot's PRE/POST chip, directly under its well
/// and slightly wider than it (26 units: >= 18px physical even at the
/// 0.78 desk fit floor, where a well-aligned 22-unit chip would be 17px).
pub(in crate::ameui) fn mixer_send_chip_local_x(slot: usize) -> (f64, f64) {
    match slot {
        0 => (3.0, 29.0),
        _ => (31.0, 57.0),
    }
}

/// Link (LK) chip geometry shared by the channel paint here and
/// the toggle hit-test in `mixer_pointer`, so the drawn chip and its
/// target cannot diverge. The chip sits at the right edge of the pan
/// label row (full y40 / dock y32, 13px tall): the M/S/R row is full
/// and the fader/pan gestures own everything below, so this row is
/// the only free band on the strip in both layouts. The pan label is
/// centered and at most "L 100", ending before local x=47.
pub(in crate::ameui) const MIXER_LINK_CHIP_LEFT: f64 = 47.0;
pub(in crate::ameui) const MIXER_LINK_CHIP_RIGHT: f64 = 61.0;
pub(in crate::ameui) const MIXER_LINK_CHIP_HEIGHT: f64 = 13.0;
pub(in crate::ameui) fn mixer_link_chip_top(full: bool) -> f64 {
    if full {
        41.0
    } else {
        33.0
    }
}

/// Full mixer layout (M/S/R buttons, send chips, insert chips) is
/// available either on a wide strip scale or on a tall canvas. Height
/// alone separates the two surfaces: the arrange dock's height clamp
/// keeps its canvas <= 282px, while the desk page's floor is 312px
/// (600px minimum window - 288px chrome). Gating on scale alone hid
/// those controls on the desk once the dynamic fit dropped its scale
/// below 1.15 at narrow window widths.
pub(in crate::ameui) fn mixer_full_layout(scale_x: f64, height: f64) -> bool {
    scale_x > 1.15 || height >= 300.0
}

pub(in crate::ameui) fn is_mixer_return(track: &ArrangeTrack) -> bool {
    track.kind.trim() == "Aux" || matches!(track.name.as_str(), "Room Verb" | "Delay 1/4")
}

/// Pure mixer-visibility predicate (Cubase semantics): hidden tracks
/// are excluded from the desk unless the SHOW HIDDEN override is on.
/// Applies uniformly to channel and return/aux strips — both are
/// tracks in the same mirror.
pub(in crate::ameui) fn mixer_track_visible(hidden: bool, show_hidden: bool) -> bool {
    show_hidden || !hidden
}

/// The persisted SHOW HIDDEN mirror, published for `mixer_columns`.
/// Pointer handling (`shell/mixer_pointer.rs`, not owned by this slice)
/// enumerates strips through `mixer_columns` with no access to app
/// state, so the paint publishes the cell here on every frame and both
/// the drawn desk and the pointer mapping filter identically. Defaults
/// to hidden-excluded, matching the persisted default.
static MIXER_SHOW_HIDDEN_MIRROR: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(in crate::ameui) fn mixer_show_hidden_mirror() -> bool {
    MIXER_SHOW_HIDDEN_MIRROR.load(Ordering::Relaxed)
}

pub(in crate::ameui) fn set_mixer_show_hidden_mirror(show_hidden: bool) {
    MIXER_SHOW_HIDDEN_MIRROR.store(show_hidden, Ordering::Relaxed);
}

/// Effective strip scale percent (user width % applied to the fit
/// scale, see `mixer_effective_scale_percent` in cards/mixer_strips)
/// is published per-app by `scrollable_mixer_view` into
/// `mixer_effective_scale_percent` (a plain `Cell`, set during view
/// build, read by the paint): the view knows the panel width,
/// logical widths and full/dock surface the paint cannot recover
/// from canvas bounds alone. The paint caps its stretch-to-fill
/// scale at this percent so a narrower user width is not stretched
/// back to the panel, and pointer hit-testing inherits the result
/// through `mixer_canvas_scale_x`. `0` means unset (fall back to
/// the historical stretch scale).

/// Desk columns with the visibility filter applied: channels first,
/// then returns, each in mirror order — the ordering the paint and
/// `mixer_pointer` have always shared, now over the visible subset.
pub(in crate::ameui) fn mixer_columns_filtered(
    tracks: &[ArrangeTrack],
    show_hidden: bool,
) -> Vec<(usize, &ArrangeTrack)> {
    let (mut channels, returns): (Vec<_>, Vec<_>) = tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| mixer_track_visible(track.hidden, show_hidden))
        .partition(|(_, track)| !is_mixer_return(track));
    channels.extend(returns);
    channels
}

pub(in crate::ameui) fn mixer_columns(tracks: &[ArrangeTrack]) -> Vec<(usize, &ArrangeTrack)> {
    mixer_columns_filtered(tracks, mixer_show_hidden_mirror())
}

/// Logical strip stride of one mixer column (the scale unit the paint
/// and pointer both lay out in).
pub(in crate::ameui) const MIXER_COLUMN_STRIDE: f64 = 63.0;

/// Hover sentinel stored in `mixer_hover_track` when the master strip is
/// under the idle pointer (real track ids are small and never saturate).
pub(in crate::ameui) const MIXER_HOVER_MASTER: u32 = u32::MAX;

/// Largest scroll offset (logical units) that keeps the content's far
/// edge at or beyond the viewport's far edge.
pub(in crate::ameui) fn mixer_max_scroll_offset(
    content_logical: f64,
    viewport_logical: f64,
) -> f64 {
    if !content_logical.is_finite() || !viewport_logical.is_finite() {
        return 0.0;
    }
    (content_logical - viewport_logical).max(0.0)
}

/// Scroll offset that centers the selected column: unchanged when the
/// strip is already fully visible (the FOLLOW no-op), clamped to the
/// scrollable range at both ends, and the clamped current offset when
/// nothing is selected.
pub(in crate::ameui) fn mixer_centered_offset(
    current_offset: f64,
    selected_index: Option<usize>,
    viewport_logical: f64,
    content_logical: f64,
) -> f64 {
    let max = mixer_max_scroll_offset(content_logical, viewport_logical);
    let current = if current_offset.is_finite() {
        current_offset.clamp(0.0, max)
    } else {
        0.0
    };
    let Some(index) = selected_index else {
        return current;
    };
    if !(viewport_logical > 0.0) || !(content_logical > 0.0) {
        return 0.0;
    }
    let strip_left = index as f64 * MIXER_COLUMN_STRIDE;
    let strip_right = strip_left + MIXER_COLUMN_STRIDE;
    if strip_left >= current && strip_right <= current + viewport_logical {
        return current;
    }
    let strip_center = strip_left + MIXER_COLUMN_STRIDE / 2.0;
    (strip_center - viewport_logical / 2.0).clamp(0.0, max)
}

/// Header band height (canvas px) overlaid at the top of the desk
/// canvas. The strip geometry below it is untouched — the canvas has
/// no free band, so the header overlays only the first strips'
/// readout row (y 3..20); fader/pan/M-S-R geometry and every pointer
/// band derived from it keep their existing coordinates.
pub(in crate::ameui) const MIXER_HEADER_H: f64 = 20.0;
/// Canvas-local rects (x0, y0, x1, y1) of the header controls, shared
/// by the paint and the press hit-test so they cannot diverge.
pub(in crate::ameui) const MIXER_SHOW_HIDDEN_RECT: (f64, f64, f64, f64) = (2.0, 2.0, 108.0, 18.0);
pub(in crate::ameui) const MIXER_CENTER_SELECTED_RECT: (f64, f64, f64, f64) =
    (114.0, 2.0, 254.0, 18.0);
pub(in crate::ameui) const MIXER_COUNT_RECT: (f64, f64, f64, f64) = (258.0, 2.0, 330.0, 18.0);
/// Strip-width stepper chips after the count caption: minus, current
/// percent label (display only), plus. Buttons rather than an
/// edge-drag: strip right edges are the shared boundary between
/// contiguous columns (pan rail reaches local 58, the R button 54,
/// the EQ thumbnail 56), so an edge zone would be a few physical
/// pixels at fit scales and would fight the fader/pan gesture
/// captures in `mixer_pointer`.
pub(in crate::ameui) const MIXER_STRIP_WIDTH_MINUS_RECT: (f64, f64, f64, f64) =
    (336.0, 2.0, 362.0, 18.0);
pub(in crate::ameui) const MIXER_STRIP_WIDTH_LABEL_RECT: (f64, f64, f64, f64) =
    (366.0, 2.0, 432.0, 18.0);
pub(in crate::ameui) const MIXER_STRIP_WIDTH_PLUS_RECT: (f64, f64, f64, f64) =
    (436.0, 2.0, 462.0, 18.0);
/// Right edge of the painted header band (canvas px).
pub(in crate::ameui) const MIXER_HEADER_RIGHT: f64 = 462.0;
/// Percent step of one strip-width button press.
pub(in crate::ameui) const MIXER_STRIP_WIDTH_STEP_PERCENT: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ameui) enum MixerHeaderAction {
    ToggleShowHidden,
    CenterSelected,
    StripWidthMinus,
    StripWidthPlus,
}

/// Header press hit-test in canvas-local coordinates.
pub(in crate::ameui) fn mixer_header_action(x: f64, y: f64) -> Option<MixerHeaderAction> {
    let inside =
        |rect: &(f64, f64, f64, f64)| x >= rect.0 && x <= rect.2 && y >= rect.1 && y <= rect.3;
    if inside(&MIXER_SHOW_HIDDEN_RECT) {
        Some(MixerHeaderAction::ToggleShowHidden)
    } else if inside(&MIXER_CENTER_SELECTED_RECT) {
        Some(MixerHeaderAction::CenterSelected)
    } else if inside(&MIXER_STRIP_WIDTH_MINUS_RECT) {
        Some(MixerHeaderAction::StripWidthMinus)
    } else if inside(&MIXER_STRIP_WIDTH_PLUS_RECT) {
        Some(MixerHeaderAction::StripWidthPlus)
    } else {
        None
    }
}

/// Persist-first SHOW HIDDEN toggle, mirroring
/// `toggle_focus_mode_persist_first` (cards/mixer_strips): the
/// preference is stored first and the mirror cell moves only when the
/// store reports success. Returns whether the mirror moved.
pub(in crate::ameui) fn toggle_mixer_show_hidden_persist_first(
    show_hidden: &State<bool>,
    status: &State<String>,
    store: impl FnOnce(bool) -> bool,
) -> bool {
    let next = !show_hidden.get();
    let report = status.clone();
    if engine_checked(store(next), "Store mixer visibility", move |msg| {
        report.set(msg)
    }) {
        show_hidden.set(next);
        true
    } else {
        false
    }
}

/// Persist-first strip-width step, mirroring
/// `toggle_mixer_show_hidden_persist_first`: the clamped next
/// percent is stored first and the cell moves only on store
/// success. Pressing past a bound stores the bound value itself
/// (idempotent), so the status line can report it. Returns
/// whether the cell moved (stored).
pub(in crate::ameui) fn adjust_mixer_strip_width_persist_first(
    cell: &State<u32>,
    status: &State<String>,
    delta_percent: i32,
    store: impl FnOnce(u32) -> bool,
) -> bool {
    let requested = i64::from(cell.get()) + i64::from(delta_percent);
    let next = crate::ui_shared::preferences::clamp_mixer_strip_width_percent(Some(
        requested.max(0) as u64,
    ));
    let report = status.clone();
    if engine_checked(store(next), "Store mixer strip width", move |msg| {
        report.set(msg)
    }) {
        cell.set(next);
        true
    } else {
        false
    }
}

fn draw_centered_text_in_rect(
    context: &CanvasContext,
    scene: &mut vello::Scene,
    bounds: &CanvasBounds,
    value: &str,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    font_size: f32,
    color: Color,
) {
    let measured = f64::from(context.measure_text(value, font_size, bounds, None).0);
    let left = x + ((width - measured).max(0.0) / 2.0);
    context.draw_text_glyphs_in_rect(
        scene,
        bounds,
        value,
        left,
        y,
        measured.min(width),
        height,
        font_size,
        color,
        None,
        CanvasTextVAlign::Center,
    );
}

fn channel_strip_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../resources/mixer/channel_strip.svg")))
        .as_slice()
}

fn channel_badge_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../resources/mixer/channel_badge.svg")))
        .as_slice()
}

fn master_badge_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../resources/mixer/master_badge.svg")))
        .as_slice()
}

fn fader_cap_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../resources/mixer/fader_cap.svg")))
        .as_slice()
}

fn pan_thumb_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../resources/mixer/pan_thumb.svg")))
        .as_slice()
}

fn pan_rail_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../resources/mixer/pan_rail.svg")))
        .as_slice()
}

fn draw_pan_rail(scene: &mut vello::Scene, x: f64, center_y: f64, scale_x: f64) {
    let fit = Affine::translate((x, center_y - 2.0)) * Affine::scale_non_uniform(scale_x, 1.0);
    let paths = pan_rail_paths();
    if let Some(body) = paths.first() {
        scene.fill(Fill::NonZero, fit, Color::from_rgb8(54, 52, 72), None, body);
        scene.stroke(
            &Stroke::new(0.45),
            fit,
            Color::from_rgba8(114, 107, 143, 110),
            None,
            body,
        );
    }
    if let Some(highlight) = paths.get(1) {
        scene.stroke(
            &Stroke::new(0.45),
            fit,
            Color::from_rgba8(207, 193, 245, 74),
            None,
            highlight,
        );
    }
    if let Some(center) = paths.get(2) {
        scene.stroke(
            &Stroke::new(0.6),
            fit,
            Color::from_rgba8(178, 168, 207, 100),
            None,
            center,
        );
    }
}

fn channel_meter_segment_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| {
            svg_paths(include_str!(
                "../../../resources/mixer/channel_meter_segments.svg"
            ))
        })
        .as_slice()
}

fn fader_rail_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../resources/mixer/fader_rail.svg")))
        .as_slice()
}

fn draw_fader_rail(scene: &mut vello::Scene, x: f64, y: f64, width: f64, height: f64) {
    let fit = Affine::translate((x, y)) * Affine::scale_non_uniform(width / 8.0, height / 120.0);
    let paths = fader_rail_paths();
    if let Some(body) = paths.first() {
        scene.fill(Fill::NonZero, fit, Color::from_rgb8(32, 32, 47), None, body);
        scene.stroke(
            &Stroke::new(0.55),
            fit,
            Color::from_rgba8(71, 68, 91, 105),
            None,
            body,
        );
    }
    if let Some(groove) = paths.get(1) {
        scene.stroke(
            &Stroke::new(0.65),
            fit,
            Color::from_rgba8(17, 17, 27, 190),
            None,
            groove,
        );
    }
    if let Some(specular) = paths.get(2) {
        scene.stroke(
            &Stroke::new(0.45),
            fit,
            Color::from_rgba8(151, 140, 181, 65),
            None,
            specular,
        );
    }
}

fn draw_pan_thumb(scene: &mut vello::Scene, center_x: f64, center_y: f64, scale_x: f64) {
    let size = 8.0;
    let fit = Affine::translate((center_x - size * scale_x / 2.0, center_y - size / 2.0))
        * Affine::scale_non_uniform(size * scale_x / 12.0, size / 12.0);
    let paths = pan_thumb_paths();
    if let Some(body) = paths.first() {
        scene.fill(
            Fill::NonZero,
            fit,
            Color::from_rgb8(210, 211, 228),
            None,
            body,
        );
        scene.stroke(
            &Stroke::new(0.85),
            fit,
            Color::from_rgb8(145, 139, 171),
            None,
            body,
        );
    }
    if let Some(highlight) = paths.get(1) {
        scene.stroke(
            &Stroke::new(0.8),
            fit,
            Color::from_rgba8(255, 255, 255, 190),
            None,
            highlight,
        );
    }
    if let Some(shade) = paths.get(2) {
        scene.stroke(
            &Stroke::new(0.65),
            fit,
            Color::from_rgba8(101, 98, 125, 160),
            None,
            shade,
        );
    }
}

fn draw_fader_cap(scene: &mut vello::Scene, x: f64, y: f64, width: f64, height: f64) {
    let fit = Affine::translate((x, y)) * Affine::scale_non_uniform(width / 14.0, height / 22.0);
    let paths = fader_cap_paths();
    // A dark metallic cap with a bright ridge reads as a physical fader
    // handle; the previous light cap disappeared against light meters.
    if let Some(body) = paths.first() {
        scene.fill(Fill::NonZero, fit, Color::from_rgb8(48, 45, 66), None, body);
        scene.stroke(
            &Stroke::new(0.85),
            fit,
            Color::from_rgb8(228, 226, 242),
            None,
            body,
        );
    }
    if let Some(glint) = paths.get(1) {
        scene.stroke(
            &Stroke::new(0.7),
            fit,
            Color::from_rgba8(255, 255, 255, 90),
            None,
            glint,
        );
    }
    if let Some(ridge) = paths.get(2) {
        scene.stroke(
            &Stroke::new(0.8),
            fit,
            Color::from_rgba8(244, 240, 255, 225),
            None,
            ridge,
        );
    }
    if let Some(lower_glint) = paths.get(3) {
        scene.stroke(
            &Stroke::new(0.55),
            fit,
            Color::from_rgba8(255, 255, 255, 46),
            None,
            lower_glint,
        );
    }
}

impl HirariAmeApp {
    pub(in crate::ameui) fn draw_mixer_dock(
        &mut self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {
        let x0 = f64::from(bounds.x);
        let y0 = f64::from(bounds.y);
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        self.mixer_canvas_height = height as f32;
        let all_tracks = self.tracks.get();
        // Publish the visibility mirror before enumerating columns so
        // the paint and mixer_pointer filter identically this frame.
        let show_hidden = self.mixer_show_hidden.get();
        set_mixer_show_hidden_mirror(show_hidden);
        let columns = mixer_columns(&all_tracks);
        let (tracks, aux_tracks) = columns.split_at(
            columns
                .iter()
                .take_while(|(_, track)| !is_mixer_return(track))
                .count(),
        );
        let peaks = self.mixer_peaks.get();
        let holds = self.mixer_peak_holds.get();
        // The strip send row reads routing directly: the poll thread does
        // not run in headless capture, and a repaint-time JSON parse of a
        // handful of routes is cheaper than a stale rack.
        let strip_sends = compute_strip_sends(&self.tracks.get(), self.core.as_ref());
        // REQ-669: the whole desk's EQ thumbnails come from one batch read.
        let strip_eqs = compute_strip_eqs(&self.tracks.get(), self.core.as_ref());
        let sample_rate = self.effective_sample_rate();
        let theme = context.theme();
        let panel = Color::from_rgb8(23, 22, 34);
        let border = Color::from_rgb8(47, 44, 66);
        // Full-width desk surface behind the strips: with only a few
        // channels the Mix page used to show a narrow strip panel and a
        // large blank page to its right. Painting the desk across the
        // whole canvas makes the empty area read as mixer space.
        let desk = RoundedRect::new(x0 + 2.0, y0 + 1.0, x0 + width - 2.0, y0 + height - 2.0, 9.0);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgb8(19, 18, 30),
            None,
            &desk,
        );
        let text = theme.text;
        let secondary = theme.secondary_text;
        let columns = tracks.len() + aux_tracks.len();
        // Cap the stretch-to-fill scale at the effective percent the
        // view published (fit scale x user strip width): at 100% the
        // cap equals the historical scale, below 100% strips stop at
        // the narrower width instead of stretching back to the
        // panel, and above 100% the canvas content is already wider
        // so the cap and the stretch coincide. Pointer hit-testing
        // and CENTER SELECTED read this published scale, so they
        // follow the custom width with no mapping changes. Shared
        // helper (`mixer_paint_scale_x`) so paint and scroll_to can
        // never diverge at the 32 768 canvas cap (round-36 P3).
        let effective_percent = self.mixer_effective_scale_percent.get();
        let scale_x = crate::ameui::cards::mixer_strips::mixer_paint_scale_x(
            width,
            (columns as f64 * MIXER_COLUMN_STRIDE + 144.0) as u32,
            effective_percent,
        );
        self.mixer_canvas_scale_x = scale_x as f32;
        // CENTER SELECTED scroll (AmeUI #121): the framework
        // HorizontalScrollView owns the real pan now —
        // `scrollable_mixer_view` (cards/mixer_strips) passes
        // `mixer_scroll_offset` × scale as its `scroll_to` command,
        // and the paint shift moves this canvas's bounds with the
        // content. No canvas-internal shift remains: strips start
        // at the content origin, and pointer events arrive in the
        // same content space (local_x = window_x - bounds.x, with
        // bounds.x already shifted by the paint offset), so the
        // strip mapping in mixer_pointer needs no offset term.
        let hover_strip = self.mixer_hover_track.get();
        let mut x = x0 + 2.0;
        // The dock uses reference-sized strips. The full Mix page widens
        // those same SVG parts to occupy its available width.
        let regular = 60.0 * scale_x;
        let stride = 63.0 * scale_x;
        let full_mixer = mixer_full_layout(scale_x, height);
        // The send wells and their PRE/POST chips occupy the bands below
        // the pan rail; only the full Mix page is tall enough to give up
        // those bands (the fader top moves down to suit, see
        // `mixer_fader_extent`).
        let (top, bottom) = mixer_fader_extent(height, full_mixer);
        let fader_top = y0 + top;
        let fader_bottom = y0 + bottom;
        let fader_height = bottom - top;
        // Both badge SVGs are 57px tall. Align their origins and content rows
        // across tracks, returns, and master, below the insert chips.
        let badge_top = y0 + height - 59.0;
        let badge_icon_center = badge_top + 17.0;
        let badge_label_top = badge_top + 31.0;

        for &(index, track) in tracks {
            let is_selected = self.piano_track.get() == track.id;
            let is_hovered = hover_strip == track.id && !is_selected;
            let label = match track.name.as_str() {
                "Guitar L" => "Gtr L",
                "Guitar R" => "Gtr R",
                "Chords" => "Chord",
                "Vocals" => "Vocal",
                "Orchestra" => "Orch.",
                "Strings" => "String",
                "Percussion" => "Perc.",
                "Mix Bus" => "MixBus",
                "Atmos Bed" => "Atmos",
                "Dialogue" => "Dialog",
                "Music Bed" => "Music",
                "Print Master" => "Print",
                "Synth Lead" => "Synth",
                "Main Out" => "Main",
                other => other,
            };
            let strip_paths = channel_strip_paths();
            let strip_fit = Affine::translate((x, y0))
                * Affine::scale_non_uniform(regular / 60.0, height / 240.0);
            // A soft outer halo lifts the selected channel off the panel
            // without brightening every other strip.
            if is_hovered {
                scene.stroke(
                    &Stroke::new(2.4),
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 42),
                    None,
                    &strip_paths[0],
                );
            }
            if is_selected {
                scene.stroke(
                    &Stroke::new(3.2),
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 56),
                    None,
                    &strip_paths[0],
                );
            }
            if is_selected {
                scene.stroke(
                    &Stroke::new(1.1),
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 34),
                    None,
                    &strip_paths[0],
                );
                scene.fill(
                    Fill::NonZero,
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 14),
                    None,
                    &strip_paths[0],
                );
                scene.stroke(
                    &Stroke::new(1.0),
                    strip_fit,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 205),
                    None,
                    &strip_paths[0],
                );
            } else {
                scene.fill(
                    Fill::NonZero,
                    strip_fit,
                    Color::from_rgba8(32, 29, 47, if is_hovered { 118 } else { 92 }),
                    None,
                    &strip_paths[0],
                );
                scene.stroke(
                    &Stroke::new(0.9),
                    strip_fit,
                    Color::from_rgba8(79, 73, 101, if is_hovered { 172 } else { 112 }),
                    None,
                    &strip_paths[0],
                );
                scene.stroke(
                    &Stroke::new(0.65),
                    strip_fit,
                    Color::from_rgba8(111, 101, 140, if is_hovered { 100 } else { 64 }),
                    None,
                    &strip_paths[1],
                );
            }
            // A channel color band on the leading edge, the way consoles
            // and Cubase mark channel identity when strips are dense.
            let color_band = RoundedRect::new(x + 2.5, y0 + 6.0, x + 5.5, y0 + height - 60.0, 1.5);
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(
                    track.color[0],
                    track.color[1],
                    track.color[2],
                    if is_selected {
                        240
                    } else if is_hovered {
                        214
                    } else {
                        170
                    },
                ),
                None,
                &color_band,
            );
            // Narrow specular edges give each channel a glass inset without
            // brightening the whole strip or competing with the meters.
            for (path_index, alpha) in [
                (2, if is_hovered { 58 } else { 44 }),
                (
                    3,
                    if is_selected {
                        34
                    } else if is_hovered {
                        28
                    } else {
                        20
                    },
                ),
            ] {
                if let Some(edge) = strip_paths.get(path_index) {
                    scene.stroke(
                        &Stroke::new(0.65),
                        strip_fit,
                        Color::from_rgba8(220, 210, 255, alpha),
                        None,
                        edge,
                    );
                }
            }

            // Match the reference strip hierarchy: the name is carried by
            // the colored badge at the bottom, while the live value leads.
            let db = if track.volume <= 0.000_001 {
                "−∞ dB".to_owned()
            } else {
                format!("{:.1} dB", 20.0 * track.volume.log10())
            };
            // The live value sits in a recessed readout window so it reads as
            // an instrument display rather than loose text.
            let readout = RoundedRect::new(
                x + 4.0 * scale_x,
                y0 + 3.0,
                x + regular - 4.0 * scale_x,
                y0 + 20.0,
                5.0,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(12, 11, 20, 205),
                None,
                &readout,
            );
            scene.stroke(
                &Stroke::new(0.7),
                Affine::IDENTITY,
                Color::from_rgba8(122, 114, 152, 90),
                None,
                &readout,
            );
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &db,
                x + 2.0,
                y0 + 5.0,
                regular - 4.0,
                16.0,
                9.5,
                if track.volume <= 0.000_001 {
                    secondary
                } else {
                    text
                },
            );
            if full_mixer {
                for (control_index, (label, enabled, color)) in [
                    ("M", track.muted, Color::from_rgb8(245, 128, 145)),
                    ("S", track.solo, Color::from_rgb8(248, 206, 113)),
                    ("R", track.record_armed, Color::from_rgb8(242, 112, 125)),
                ]
                .into_iter()
                .enumerate()
                {
                    let left = x + (6.0 + control_index as f64 * 17.0) * scale_x;
                    let control =
                        RoundedRect::new(left, y0 + 22.0, left + 14.0 * scale_x, y0 + 37.0, 4.0);
                    if enabled {
                        // Enabled controls get a lit fill plus a soft halo so
                        // the state is legible on the small squares.
                        scene.stroke(
                            &Stroke::new(2.6),
                            Affine::IDENTITY,
                            Color::from_rgba8(
                                color.to_rgba8().to_u8_array()[0],
                                color.to_rgba8().to_u8_array()[1],
                                color.to_rgba8().to_u8_array()[2],
                                46,
                            ),
                            None,
                            &control,
                        );
                    }
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        if enabled {
                            Color::from_rgba8(
                                color.to_rgba8().to_u8_array()[0],
                                color.to_rgba8().to_u8_array()[1],
                                color.to_rgba8().to_u8_array()[2],
                                132,
                            )
                        } else {
                            Color::from_rgb8(30, 27, 43)
                        },
                        None,
                        &control,
                    );
                    scene.stroke(
                        &Stroke::new(0.7),
                        Affine::IDENTITY,
                        if enabled {
                            color
                        } else {
                            Color::from_rgba8(96, 90, 119, 110)
                        },
                        None,
                        &control,
                    );
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        label,
                        left,
                        y0 + 22.0,
                        14.0 * scale_x,
                        15.0,
                        9.5,
                        if enabled { text } else { secondary },
                    );
                }
            }
            let pan_label = if track.pan.abs() < 0.005 {
                "C".to_owned()
            } else if track.pan < 0.0 {
                format!("L {:02}", (track.pan.abs() * 100.0).round() as u32)
            } else {
                format!("R {:02}", (track.pan * 100.0).round() as u32)
            };
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &pan_label,
                x + 2.0,
                y0 + if full_mixer { 40.0 } else { 32.0 },
                regular - 4.0,
                14.0,
                9.2,
                secondary,
            );
            // Link chip at the pan label row's right edge: lit while
            // the track is in the link set, so a gain or pan drag on
            // any linked strip moves every linked strip by the same
            // delta.
            let link_top = y0 + mixer_link_chip_top(full_mixer);
            let link_left = x + MIXER_LINK_CHIP_LEFT * scale_x;
            let link_chip = RoundedRect::new(
                link_left,
                link_top,
                x + MIXER_LINK_CHIP_RIGHT * scale_x,
                link_top + MIXER_LINK_CHIP_HEIGHT,
                3.0,
            );
            let link_color = Color::from_rgb8(110, 195, 245);
            let is_linked = self
                .mixer_linked_tracks
                .with(|linked| linked.contains(&track.id));
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                if is_linked {
                    Color::from_rgba8(110, 195, 245, 132)
                } else {
                    Color::from_rgb8(30, 27, 43)
                },
                None,
                &link_chip,
            );
            scene.stroke(
                &Stroke::new(0.7),
                Affine::IDENTITY,
                if is_linked {
                    link_color
                } else {
                    Color::from_rgba8(96, 90, 119, 110)
                },
                None,
                &link_chip,
            );
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                "LK",
                link_left,
                link_top,
                (MIXER_LINK_CHIP_RIGHT - MIXER_LINK_CHIP_LEFT) * scale_x,
                MIXER_LINK_CHIP_HEIGHT,
                7.5,
                if is_linked { text } else { secondary },
            );
            let pan = track.pan.clamp(-1.0, 1.0) as f64;
            let pan_y = y0 + if full_mixer { 57.0 } else { 49.0 };
            let pan_start = x + 22.0 * scale_x;
            let pan_end = x + 56.0 * scale_x;
            draw_pan_rail(scene, pan_start, pan_y, scale_x);
            draw_pan_thumb(
                scene,
                pan_start + (pan + 1.0) * 0.5 * (pan_end - pan_start),
                pan_y,
                scale_x,
            );

            // Send row: one mini gain slot per aux return, the way Cubase
            // racks send level next to the fader. An idle slot shows a dim
            // well; the filled part is the live send gain, so the row reads
            // as an honest level display.
            if full_mixer {
                let summary = strip_sends
                    .iter()
                    .find(|summary| summary.track_id == track.id)
                    .copied();
                let chip_top = y0 + MIXER_SEND_WELL_TOP;
                let chip_bottom = y0 + MIXER_SEND_WELL_BOTTOM;
                for (slot, (label, tint)) in [
                    (0, ("A", Color::from_rgb8(186, 127, 237))),
                    (1, ("B", Color::from_rgb8(69, 206, 222))),
                ] {
                    if slot >= aux_tracks.len() {
                        continue;
                    }
                    let (gain, pre_fader) = summary
                        .map(|summary| summary.gains[slot])
                        .unwrap_or((0.0, false));
                    let active = gain > 0.002;
                    let chip_left = x + (4.0 + slot as f64 * 28.0) * scale_x;
                    let chip_right = chip_left + 22.0 * scale_x;
                    let letter_left = chip_left + 3.0 * scale_x;
                    let well = RoundedRect::new(chip_left, chip_top, chip_right, chip_bottom, 3.0);
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(16, 15, 25, 190),
                        None,
                        &well,
                    );
                    if active {
                        scene.stroke(
                            &Stroke::new(0.9),
                            Affine::IDENTITY,
                            Color::from_rgba8(
                                tint.to_rgba8().to_u8_array()[0],
                                tint.to_rgba8().to_u8_array()[1],
                                tint.to_rgba8().to_u8_array()[2],
                                120,
                            ),
                            None,
                            &well,
                        );
                        let fill_start = letter_left + 12.0 * scale_x;
                        let fill_end = fill_start + (chip_right - fill_start) * f64::from(gain);
                        if fill_end > fill_start {
                            let fill = RoundedRect::new(
                                fill_start,
                                chip_top + 2.0,
                                fill_end,
                                chip_bottom - 2.0,
                                1.5,
                            );
                            scene.fill(Fill::NonZero, Affine::IDENTITY, tint, None, &fill);
                        }
                    }
                    scene.stroke(
                        &Stroke::new(if active { 0.9 } else { 0.6 }),
                        Affine::IDENTITY,
                        if active {
                            tint
                        } else {
                            Color::from_rgba8(96, 90, 119, 80)
                        },
                        None,
                        &well,
                    );
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        label,
                        letter_left,
                        chip_top,
                        10.0 * scale_x,
                        9.0,
                        7.0,
                        if active {
                            text
                        } else {
                            Color::from_rgba8(103, 97, 128, 190)
                        },
                    );
                    // PRE/POST chip under the well: the tap point of this
                    // send, spelled like the sends card's cycler. PRE is
                    // lit in the slot tint; POST stays neutral. An inactive
                    // slot has no engine tap to show (a disabled send is
                    // dropped core-side), so it reads POST, dimmed.
                    let (pre_left_logical, pre_right_logical) = mixer_send_chip_local_x(slot);
                    let pre_left = x + pre_left_logical * scale_x;
                    let pre_right = x + pre_right_logical * scale_x;
                    let pre_top = y0 + MIXER_SEND_CHIP_TOP;
                    let pre_bottom = y0 + MIXER_SEND_CHIP_BOTTOM;
                    let pre_chip = RoundedRect::new(pre_left, pre_top, pre_right, pre_bottom, 3.0);
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgba8(16, 15, 25, 190),
                        None,
                        &pre_chip,
                    );
                    if pre_fader && active {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(
                                tint.to_rgba8().to_u8_array()[0],
                                tint.to_rgba8().to_u8_array()[1],
                                tint.to_rgba8().to_u8_array()[2],
                                70,
                            ),
                            None,
                            &pre_chip,
                        );
                    }
                    scene.stroke(
                        &Stroke::new(0.7),
                        Affine::IDENTITY,
                        if pre_fader {
                            tint
                        } else {
                            Color::from_rgba8(96, 90, 119, 80)
                        },
                        None,
                        &pre_chip,
                    );
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        if pre_fader { "PRE" } else { "POST" },
                        pre_left,
                        pre_top,
                        pre_right - pre_left,
                        MIXER_SEND_CHIP_BOTTOM - MIXER_SEND_CHIP_TOP,
                        6.5,
                        if pre_fader {
                            tint
                        } else if active {
                            secondary
                        } else {
                            Color::from_rgba8(103, 97, 128, 190)
                        },
                    );
                }
            }

            // A compact combined level column keeps the strip close to the
            // single bright LED meter shown in the reference mixer.
            let meter_top = fader_top + 5.0;
            let meter_bottom = fader_bottom - 2.0;
            let mx = x + 43.0 * scale_x;
            let segments = channel_meter_segment_paths();
            let meter_fit = Affine::translate((mx, meter_top))
                * Affine::scale_non_uniform(scale_x, (meter_bottom - meter_top) / 112.0);
            if let Some(well) = segments.first() {
                scene.fill(
                    Fill::NonZero,
                    meter_fit,
                    Color::from_rgb8(36, 36, 53),
                    None,
                    well,
                );
            }
            let left_peak = peaks.get(index * 2).copied().unwrap_or(0.0);
            let right_peak = peaks.get(index * 2 + 1).copied().unwrap_or(0.0);
            // Meters only ever show real engine peaks: faking idle levels
            // would tell the user signal is passing when it is not.
            let meter_level = f64::from(left_peak.max(right_peak).clamp(0.0, 1.0));
            let active_y = meter_bottom - (meter_bottom - meter_top) * meter_level;
            let lit_fraction =
                ((meter_bottom - active_y) / (meter_bottom - meter_top)).clamp(0.0, 1.0);
            let lit_segments =
                (lit_fraction * segments.len().saturating_sub(1) as f64).ceil() as usize;
            let last = segments.len().saturating_sub(1) as f64;
            for segment_index in 0..lit_segments {
                let fraction = segment_index as f64 / last;
                // LED ramp: green through lime and amber into a red top so
                // clipping territory is visible before it is reached.
                let segment_color = if fraction > 0.85 {
                    Color::from_rgb8(246, 108, 122)
                } else if fraction > 0.68 {
                    Color::from_rgb8(240, 172, 88)
                } else if fraction > 0.5 {
                    Color::from_rgb8(199, 221, 104)
                } else {
                    Color::from_rgb8(75, 219, 153)
                };
                if let Some(segment) = segments.get(segment_index + 1) {
                    scene.fill(Fill::NonZero, meter_fit, segment_color, None, segment);
                }
            }
            // The peak-hold line: the strip's held real peak, drawn as a
            // bright dash at its amplitude. It holds ~1.8s then falls.
            let hold_level = holds.get(index).copied().unwrap_or(0.0).clamp(0.0, 1.0) as f64;
            if hold_level > 0.002 {
                let hold_y = meter_bottom - (meter_bottom - meter_top) * hold_level;
                let hold_rect = RoundedRect::new(
                    mx + 0.5 * scale_x,
                    hold_y - 1.2,
                    mx + 8.5 * scale_x,
                    hold_y + 1.2,
                    1.0,
                );
                let hold_fraction = hold_level;
                let hold_color = if hold_fraction > 0.98 {
                    Color::from_rgb8(255, 96, 110)
                } else if hold_fraction > 0.68 {
                    Color::from_rgb8(250, 190, 105)
                } else {
                    Color::from_rgb8(235, 240, 250)
                };
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    hold_color,
                    None,
                    &hold_rect,
                );
            }

            // Vertical channel fader, with an actual draggable target handled
            // by canvas_pointer_event_impl.
            let well_x = x + 23.0 * scale_x;
            draw_fader_rail(
                scene,
                well_x,
                fader_top,
                8.0 * scale_x,
                fader_bottom - fader_top,
            );
            draw_fader_scale(
                scene,
                x,
                well_x,
                scale_x,
                fader_top,
                fader_bottom,
                fader_height,
            );
            let normalized = fader_position(track.volume);
            let thumb_y = fader_bottom - normalized * fader_height;
            // A colored level fill from the bottom up to the cap makes the
            // fader value readable at a glance (the rail alone is a hairline).
            if thumb_y < fader_bottom - 2.0 {
                let fill = RoundedRect::new(
                    well_x + 2.6 * scale_x,
                    thumb_y + 2.0,
                    well_x + 5.4 * scale_x,
                    fader_bottom - 1.5,
                    1.4,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(track.color[0], track.color[1], track.color[2], 220),
                    None,
                    &fill,
                );
                let fill_edge = RoundedRect::new(
                    well_x + 2.2 * scale_x,
                    thumb_y + 1.6,
                    well_x + 5.8 * scale_x,
                    fader_bottom - 1.1,
                    1.8,
                );
                scene.stroke(
                    &Stroke::new(0.6),
                    Affine::IDENTITY,
                    Color::from_rgba8(255, 255, 255, 70),
                    None,
                    &fill_edge,
                );
            }
            draw_fader_cap(
                scene,
                well_x - 3.0 * scale_x,
                thumb_y - 11.0,
                14.0 * scale_x,
                22.0,
            );

            // Insert slots replace the old decorative power glyph: a real
            // mixer shows which processors sit on the channel and which are
            // bypassed. Up to four chips above the name badge.
            let insert_top = y0 + height - 74.0;
            let insert_bottom = insert_top + 14.0;
            // The EQ thumbnail sits just above the insert chips: the strip's
            // actual parametric-EQ response, drawn from the batch snapshot.
            if let Some(eq_summary) = strip_eqs
                .iter()
                .find(|summary| summary.track_id == track.id)
            {
                if !eq_summary.bypassed {
                    draw_eq_thumbnail(
                        scene,
                        eq_summary,
                        x + 2.0 * scale_x,
                        insert_top - 24.0,
                        regular,
                        scale_x,
                        sample_rate,
                    );
                }
                // Live gain reduction beside the meter: a dynamics processor
                // pulling the level down shows as a downward fill; no
                // reduction means no bar (empty slots are not drawn).
                let gr_amplitude = eq_summary.gain_reduction;
                if gr_amplitude < 0.999 {
                    let gr_db = (-20.0 * gr_amplitude.max(1.0e-5).log10()).clamp(0.0, 12.0);
                    let gr_top = meter_top;
                    let gr_height = 34.0 * scale_x.min(1.4);
                    let gr_x = mx + 11.0 * scale_x;
                    let fill_height = gr_height * f64::from(gr_db) / 12.0;
                    if fill_height > 0.6 {
                        let bar = RoundedRect::new(
                            gr_x,
                            gr_top,
                            gr_x + 2.6 * scale_x,
                            gr_top + gr_height,
                            1.0,
                        );
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(60, 58, 80, 120),
                            None,
                            &bar,
                        );
                        let lit = RoundedRect::new(
                            gr_x,
                            gr_top,
                            gr_x + 2.6 * scale_x,
                            gr_top + fill_height,
                            1.0,
                        );
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(226, 120, 226, 235),
                            None,
                            &lit,
                        );
                    }
                }
            }
            for slot in 0..4 {
                let chip_left = x + (4.0 + slot as f64 * 13.5) * scale_x;
                let chip_right = chip_left + 11.5 * scale_x;
                let chip = RoundedRect::new(chip_left, insert_top, chip_right, insert_bottom, 3.0);
                if let Some(&plugin_type) = track.plugin_types.get(slot) {
                    let bypassed = track.plugin_bypass.get(slot).copied().unwrap_or(false);
                    let (label, tint) = insert_chip_style(plugin_type, slot);
                    let rgba = tint.to_rgba8().to_u8_array();
                    if bypassed {
                        scene.stroke(
                            &Stroke::new(0.7),
                            Affine::IDENTITY,
                            Color::from_rgba8(rgba[0], rgba[1], rgba[2], 90),
                            None,
                            &chip,
                        );
                    } else {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            Color::from_rgba8(rgba[0], rgba[1], rgba[2], 60),
                            None,
                            &chip,
                        );
                        scene.stroke(
                            &Stroke::new(0.8),
                            Affine::IDENTITY,
                            Color::from_rgba8(rgba[0], rgba[1], rgba[2], 190),
                            None,
                            &chip,
                        );
                    }
                    // Scale the label with the chip so 2-3 character
                    // codes stay inside at fit scales below 1.0.
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        label,
                        chip_left,
                        insert_top,
                        chip_right - chip_left,
                        14.0,
                        (5.6 * scale_x.clamp(0.62, 1.0)) as f32,
                        if bypassed {
                            Color::from_rgba8(rgba[0], rgba[1], rgba[2], 110)
                        } else {
                            Color::from_rgba8(240, 238, 250, 215)
                        },
                    );
                    // Empty slots stay invisible: a row of dim boxes per strip
                    // is noise; only occupied processors earn a chip.
                }
            }
            let badge_fit = Affine::translate((x + 3.0 * scale_x, badge_top))
                * Affine::scale_non_uniform(scale_x, 1.0);
            scene.fill(
                Fill::NonZero,
                badge_fit,
                Color::from_rgba8(
                    track.color[0],
                    track.color[1],
                    track.color[2],
                    if is_selected { 96 } else { 56 },
                ),
                None,
                &channel_badge_paths()[0],
            );
            scene.stroke(
                &Stroke::new(3.0),
                badge_fit,
                Color::from_rgba8(track.color[0], track.color[1], track.color[2], 16),
                None,
                &channel_badge_paths()[0],
            );
            scene.stroke(
                &Stroke::new(if is_selected { 1.9 } else { 1.5 }),
                badge_fit,
                Color::from_rgba8(track.color[0], track.color[1], track.color[2], 255),
                None,
                &channel_badge_paths()[0],
            );
            let badge_icon_size = 24.0 * scale_x.min(1.25);
            draw_arrange_track_icon(
                scene,
                &track.name,
                badge_icon_size,
                x + (regular - badge_icon_size) / 2.0,
                badge_icon_center - badge_icon_size / 2.0,
                Color::from_rgb8(track.color[0], track.color[1], track.color[2]),
            );
            let badge_text = context.elide_text(
                label,
                (regular - 10.0 * scale_x) as f32,
                12.0,
                &bounds,
                None,
            );
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &badge_text,
                x + 5.0 * scale_x,
                badge_label_top,
                regular - 10.0 * scale_x,
                20.0,
                12.0,
                text,
            );
            x += stride;
        }

        for (aux_index, &(peak_index, track)) in aux_tracks.iter().enumerate() {
            let label = match aux_index {
                0 => "A".to_owned(),
                1 => "B".to_owned(),
                _ => (aux_index + 1).to_string(),
            };
            let name = match track.name.as_str() {
                "Room Verb" => "Room",
                "Delay 1/4" => "Delay",
                name => name,
            };
            let [r, g, b] = track.color;
            let color = Color::from_rgb8(r, g, b);
            let frame = RoundedRect::new(x, y0 + 1.0, x + regular, y0 + height - 2.0, 9.0);
            scene.fill(Fill::NonZero, Affine::IDENTITY, panel, None, &frame);
            scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, border, None, &frame);
            // The live return level sits in the same recessed readout as the
            // channels; the A/B identity lives on the colored tag below.
            let aux_volume = track.volume;
            let aux_db = if aux_volume <= 0.000_001 {
                "−∞ dB".to_owned()
            } else {
                format!("{:.1} dB", 20.0 * aux_volume.max(0.000_001).log10())
            };
            let readout = RoundedRect::new(
                x + 4.0 * scale_x,
                y0 + 3.0,
                x + regular - 4.0 * scale_x,
                y0 + 20.0,
                5.0,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(12, 11, 20, 205),
                None,
                &readout,
            );
            scene.stroke(
                &Stroke::new(0.7),
                Affine::IDENTITY,
                Color::from_rgba8(122, 114, 152, 90),
                None,
                &readout,
            );
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &aux_db,
                x + 2.0,
                y0 + 5.0,
                regular - 4.0,
                16.0,
                8.5,
                text,
            );
            for channel in 0..2 {
                let meter_x = x + (43.0 + channel as f64 * 6.0) * scale_x;
                let meter_well = RoundedRect::new(
                    meter_x,
                    fader_top + 5.0,
                    meter_x + 4.0 * scale_x,
                    fader_bottom - 2.0,
                    2.0,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgb8(36, 36, 53),
                    None,
                    &meter_well,
                );
                // Return meters only light what the engine actually pushes;
                // a static decorative column would imply level passing
                // through an otherwise idle send.
                let aux_peak = f64::from(
                    peaks
                        .get(peak_index * 2 + channel)
                        .copied()
                        .unwrap_or_default()
                        .abs()
                        .clamp(0.0, 1.0),
                );
                let lit_segments = (aux_peak * 14.0).ceil() as usize;
                for segment_index in 0..lit_segments {
                    let segment_y =
                        fader_bottom - 4.0 - segment_index as f64 * (fader_height - 8.0) / 14.0;
                    let segment_color = if segment_index > 11 {
                        Color::from_rgb8(246, 108, 122)
                    } else if segment_index > 9 {
                        Color::from_rgb8(240, 172, 88)
                    } else if segment_index > 6 {
                        Color::from_rgb8(199, 221, 104)
                    } else {
                        Color::from_rgb8(75, 219, 153)
                    };
                    let segment = RoundedRect::new(
                        meter_x,
                        segment_y,
                        meter_x + 4.0 * scale_x,
                        segment_y + 2.0,
                        1.0,
                    );
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        segment_color,
                        None,
                        &segment,
                    );
                }
            }
            let well_x = x + 23.0 * scale_x;
            draw_fader_rail(
                scene,
                well_x,
                fader_top,
                8.0 * scale_x,
                fader_bottom - fader_top,
            );
            let volume = track.volume.max(0.000_001);
            let normalized = fader_position(volume);
            let thumb_y = fader_bottom - normalized * fader_height;
            // Same colored level fill as the channel returns for one fader
            // vocabulary across the whole mixer.
            if thumb_y < fader_bottom - 2.0 {
                let return_fill = RoundedRect::new(
                    well_x + 2.6 * scale_x,
                    thumb_y + 2.0,
                    well_x + 5.4 * scale_x,
                    fader_bottom - 1.5,
                    1.4,
                );
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgba8(
                        color.to_rgba8().to_u8_array()[0],
                        color.to_rgba8().to_u8_array()[1],
                        color.to_rgba8().to_u8_array()[2],
                        220,
                    ),
                    None,
                    &return_fill,
                );
            }
            draw_fader_cap(
                scene,
                well_x - 3.0 * scale_x,
                thumb_y - 11.0,
                14.0 * scale_x,
                22.0,
            );
            let aux_pan = track.pan.clamp(-1.0, 1.0) as f64;
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                if aux_pan.abs() < 0.005 { "C" } else { "L/R" },
                x + 2.0,
                y0 + if full_mixer { 40.0 } else { 34.0 },
                regular - 4.0,
                14.0,
                7.0,
                secondary,
            );
            let aux_pan_y = y0 + if full_mixer { 57.0 } else { 49.0 };
            let aux_pan_start = x + 22.0 * scale_x;
            let aux_pan_end = x + 56.0 * scale_x;
            draw_pan_rail(scene, aux_pan_start, aux_pan_y, scale_x);
            draw_pan_thumb(
                scene,
                aux_pan_start + (aux_pan + 1.0) * 0.5 * (aux_pan_end - aux_pan_start),
                aux_pan_y,
                scale_x,
            );
            let badge_fit = Affine::translate((x + 3.0 * scale_x, badge_top))
                * Affine::scale_non_uniform(scale_x, 1.0);
            let badge_outline = &channel_badge_paths()[0];
            scene.fill(
                Fill::NonZero,
                badge_fit,
                Color::from_rgba8(r, g, b, 112),
                None,
                badge_outline,
            );
            scene.stroke(&Stroke::new(1.5), badge_fit, color, None, badge_outline);
            let badge = RoundedRect::new(
                x + 20.0 * scale_x,
                badge_icon_center - 10.0,
                x + 40.0 * scale_x,
                badge_icon_center + 10.0,
                6.0,
            );
            scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &badge);
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &label,
                x + 20.0 * scale_x,
                badge_icon_center - 10.0,
                20.0 * scale_x,
                20.0,
                14.0,
                Color::from_rgb8(250, 248, 255),
            );
            let badge_text =
                context.elide_text(name, (regular - 10.0 * scale_x) as f32, 12.0, &bounds, None);
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &badge_text,
                x + 5.0 * scale_x,
                badge_label_top,
                regular - 10.0 * scale_x,
                20.0,
                12.0,
                text,
            );
            x += stride;
        }

        let master_width = 144.0 * scale_x;
        let master = RoundedRect::new(x, y0 + 1.0, x + master_width, y0 + height - 2.0, 9.0);
        if hover_strip == MIXER_HOVER_MASTER {
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(44, 40, 70, 60),
                None,
                &master,
            );
        }
        scene.fill(Fill::NonZero, Affine::IDENTITY, panel, None, &master);
        scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, border, None, &master);
        if hover_strip == MIXER_HOVER_MASTER {
            scene.stroke(
                &Stroke::new(1.2),
                Affine::IDENTITY,
                Color::from_rgba8(160, 142, 245, 160),
                None,
                &master,
            );
        }
        // Recessed readout, matching the channel strips above their meters.
        let master_readout_db = {
            let master_gain = self.master_gain.get();
            if master_gain <= 0.000_001 {
                "−∞ dB".to_owned()
            } else {
                format!("{:.1} dB", 20.0 * master_gain.log10())
            }
        };
        let master_readout =
            RoundedRect::new(x + 10.0, y0 + 3.0, x + master_width - 10.0, y0 + 20.0, 5.0);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(12, 11, 20, 205),
            None,
            &master_readout,
        );
        scene.stroke(
            &Stroke::new(0.7),
            Affine::IDENTITY,
            Color::from_rgba8(122, 114, 152, 90),
            None,
            &master_readout,
        );
        draw_centered_text_in_rect(
            context,
            scene,
            &bounds,
            &master_readout_db,
            x + 8.0,
            y0 + 5.0,
            master_width - 16.0,
            16.0,
            10.0,
            text,
        );
        for channel in 0..2 {
            let meter_x = x + (106.0 + channel as f64 * 8.0) * scale_x;
            let master_bar = RoundedRect::new(
                meter_x,
                fader_top,
                meter_x + 5.0 * scale_x,
                fader_bottom,
                2.0,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(35, 37, 54),
                None,
                &master_bar,
            );
            // The master column lights only what the true-peak meter heard,
            // exactly like the channel strips.
            let peak = if channel == 0 {
                self.true_peak_l.get()
            } else {
                self.true_peak_r.get()
            };
            let master_level = f64::from(peak.abs().clamp(0.0, 1.0));
            let lit_master_segments = (master_level * 20.0).ceil() as usize;
            for i in 0..lit_master_segments {
                let y = fader_bottom - fader_height * (i + 1) as f64 / 20.0;
                let meter_color = if i > 17 {
                    Color::from_rgb8(246, 108, 122)
                } else if i > 14 {
                    Color::from_rgb8(239, 183, 80)
                } else {
                    Color::from_rgb8(68, 215, 155)
                };
                let segment = RoundedRect::new(meter_x, y, meter_x + 5.0 * scale_x, y + 3.0, 1.0);
                scene.fill(Fill::NonZero, Affine::IDENTITY, meter_color, None, &segment);
            }
        }
        let master_x = x + 78.0 * scale_x;
        draw_fader_rail(
            scene,
            master_x,
            fader_top,
            9.0 * scale_x,
            fader_bottom - fader_top,
        );
        // The master strip is wide enough to carry the numeric dB scale a
        // console fader panel shows; channels get the dashes only.
        for value in [-60, -36, -18, -12, -6, 0, 6] {
            let gain = 10f64.powf(f64::from(value) / 20.0) as f32;
            let y = fader_bottom - fader_position(gain) * fader_height;
            let y = y.clamp(fader_top + 2.0, fader_bottom - 2.0);
            let major = value % 6 == 0;
            let dash = Line::new(
                (master_x - 8.0 * scale_x, y),
                (master_x - (if major { 2.5 } else { 4.0 }) * scale_x, y),
            );
            scene.stroke(
                &Stroke::new(0.7),
                Affine::IDENTITY,
                if major {
                    Color::from_rgba8(160, 152, 184, 165)
                } else {
                    Color::from_rgba8(140, 133, 168, 110)
                },
                None,
                &dash,
            );
            if major {
                // +6 dB sits above unity: it must read "+6", not "−6"
                // (the old format negated every value through a literal
                // minus sign, duplicating the −6 label at the top).
                let label = if value == 0 {
                    "0".to_owned()
                } else if value > 0 {
                    format!("+{value}")
                } else {
                    format!("−{}", -value)
                };
                draw_centered_text_in_rect(
                    context,
                    scene,
                    &bounds,
                    &label,
                    x + 40.0 * scale_x,
                    y - 5.5,
                    22.0,
                    11.0,
                    8.0,
                    Color::from_rgba8(158, 150, 182, 190),
                );
            }
        }
        let master_gain = self.master_gain.get().clamp(0.000_001, 2.0);
        let gain = fader_position(master_gain);
        let thumb_y = fader_bottom - gain * fader_height;
        // Accent fill under the cap keeps the master fader in the same
        // visual language as the channels.
        if thumb_y < fader_bottom - 2.0 {
            let master_fill = RoundedRect::new(
                master_x + 3.0 * scale_x,
                thumb_y + 2.0,
                master_x + 6.0 * scale_x,
                fader_bottom - 1.5,
                1.4,
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(167, 139, 250, 220),
                None,
                &master_fill,
            );
        }
        draw_fader_cap(
            scene,
            master_x - 4.0 * scale_x,
            thumb_y - 9.0,
            17.0 * scale_x,
            18.0,
        );
        for (channel, label) in [(0.0, "L"), (1.0, "R")] {
            let meter_center = x + (108.5 + channel * 8.0) * scale_x;
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                label,
                meter_center - 5.0 * scale_x,
                fader_bottom + 6.0,
                10.0 * scale_x,
                12.0,
                7.0,
                secondary,
            );
        }
        let master_badge_fit = Affine::translate((x + 5.0 * scale_x, badge_top))
            * Affine::scale_non_uniform(scale_x, 1.0);
        scene.fill(
            Fill::NonZero,
            master_badge_fit,
            Color::from_rgb8(38, 37, 55),
            None,
            &master_badge_paths()[0],
        );
        scene.stroke(
            &Stroke::new(1.0),
            master_badge_fit,
            Color::from_rgb8(87, 83, 117),
            None,
            &master_badge_paths()[0],
        );
        for (offset, knob_y) in [(0.0, -1.0), (11.0, 4.0), (22.0, -4.0)] {
            let rail_x = x + (61.0 + offset) * scale_x;
            scene.stroke(
                &Stroke::new(1.6),
                Affine::IDENTITY,
                Color::from_rgb8(193, 183, 228),
                None,
                &Line::new(
                    (rail_x, badge_icon_center - 7.0),
                    (rail_x, badge_icon_center + 7.0),
                ),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(190, 183, 220),
                None,
                &Circle::new((rail_x, badge_icon_center + knob_y), 2.8),
            );
        }
        draw_centered_text_in_rect(
            context,
            scene,
            &bounds,
            "Master",
            x + 10.0 * scale_x,
            badge_label_top,
            124.0 * scale_x,
            20.0,
            12.0,
            text,
        );

        // Mixer header overlay (SHOW HIDDEN toggle, CENTER SELECTED,
        // visible/total caption): drawn last so it reads over the
        // strips' readout row, in the canvas-local rects the press
        // hit-test in on_strip_eq_pointer shares. The master strip is
        // not a track and is never counted or filtered here.
        {
            let header_right = (x0 + MIXER_HEADER_RIGHT).min(x0 + width);
            let header_bg = RoundedRect::new(x0, y0, header_right, y0 + MIXER_HEADER_H, 0.0);
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(16, 15, 25, 238),
                None,
                &header_bg,
            );
            scene.stroke(
                &Stroke::new(0.7),
                Affine::IDENTITY,
                Color::from_rgba8(96, 90, 119, 140),
                None,
                &Line::new(
                    (x0, y0 + MIXER_HEADER_H),
                    (header_right, y0 + MIXER_HEADER_H),
                ),
            );
            let chip =
                |rect: &(f64, f64, f64, f64), label: &str, lit: bool, scene: &mut vello::Scene| {
                    let chip_rect =
                        RoundedRect::new(x0 + rect.0, y0 + rect.1, x0 + rect.2, y0 + rect.3, 4.0);
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        if lit {
                            Color::from_rgba8(109, 94, 180, 210)
                        } else {
                            Color::from_rgb8(30, 27, 43)
                        },
                        None,
                        &chip_rect,
                    );
                    scene.stroke(
                        &Stroke::new(0.8),
                        Affine::IDENTITY,
                        if lit {
                            Color::from_rgb8(167, 139, 250)
                        } else {
                            Color::from_rgba8(96, 90, 119, 170)
                        },
                        None,
                        &chip_rect,
                    );
                    draw_centered_text_in_rect(
                        context,
                        scene,
                        &bounds,
                        label,
                        x0 + rect.0,
                        y0 + rect.1,
                        rect.2 - rect.0,
                        rect.3 - rect.1,
                        9.0,
                        if lit { text } else { secondary },
                    );
                };
            chip(&MIXER_SHOW_HIDDEN_RECT, "SHOW HIDDEN", show_hidden, scene);
            chip(&MIXER_CENTER_SELECTED_RECT, "CENTER SELECTED", false, scene);
            chip(&MIXER_STRIP_WIDTH_MINUS_RECT, "−", false, scene);
            chip(&MIXER_STRIP_WIDTH_PLUS_RECT, "+", false, scene);
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &format!(
                    "WIDTH {}%",
                    crate::ui_shared::preferences::clamp_mixer_strip_width_percent(Some(
                        u64::from(self.mixer_strip_width_percent.get())
                    ))
                ),
                x0 + MIXER_STRIP_WIDTH_LABEL_RECT.0,
                y0 + MIXER_STRIP_WIDTH_LABEL_RECT.1,
                MIXER_STRIP_WIDTH_LABEL_RECT.2 - MIXER_STRIP_WIDTH_LABEL_RECT.0,
                MIXER_STRIP_WIDTH_LABEL_RECT.3 - MIXER_STRIP_WIDTH_LABEL_RECT.1,
                9.5,
                secondary,
            );
            let visible = tracks.len() + aux_tracks.len();
            let count_label = format!("{visible}/{}", all_tracks.len());
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                &count_label,
                x0 + MIXER_COUNT_RECT.0,
                y0 + MIXER_COUNT_RECT.1,
                MIXER_COUNT_RECT.2 - MIXER_COUNT_RECT.0,
                MIXER_COUNT_RECT.3 - MIXER_COUNT_RECT.1,
                9.5,
                secondary,
            );
            // Persistent hint, never a silent unhide: when the selected
            // track is filtered out of the desk, the header says so
            // until SHOW HIDDEN is turned on.
            let selected_id = self.piano_track.get();
            let selected_is_hidden = !show_hidden
                && selected_id != 0
                && all_tracks
                    .iter()
                    .any(|track| track.id == selected_id && track.hidden);
            if selected_is_hidden {
                draw_centered_text_in_rect(
                    context,
                    scene,
                    &bounds,
                    "SELECTED HIDDEN",
                    x0 + MIXER_HEADER_RIGHT + 8.0,
                    y0 + 2.0,
                    (width - MIXER_HEADER_RIGHT - 16.0).max(0.0),
                    16.0,
                    9.5,
                    Color::from_rgb8(248, 206, 113),
                );
            }
        }
    }
}

impl HirariAmeApp {
    /// The master page's L/R level bars as canvas-drawn segmented meters:
    /// the old solid ProgressBar bars carried no scale and read as flat
    /// purple rectangles at any level.
    pub(in crate::ameui) fn draw_master_meter(
        &mut self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {
        let x0 = f64::from(bounds.x);
        let y0 = f64::from(bounds.y);
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let theme = context.theme();
        let text = theme.text;
        let holds = self.master_peak_holds.get();
        let channels = [(self.true_peak_l.get(), "L"), (self.true_peak_r.get(), "R")];
        let segments = 26;
        let lane_height = (height - 8.0) / 2.0;
        let label_width = 12.0;
        for (channel, (level, label)) in channels.into_iter().enumerate() {
            let lane_y = y0 + 4.0 + channel as f64 * (lane_height + 4.0);
            let bar_x = x0 + label_width + 8.0;
            let seg_w = 8.0;
            let gap = 2.0;
            let level = f64::from(level.abs().clamp(0.0, 1.0));
            let lit = (level * segments as f64).ceil() as usize;
            for seg in 0..segments {
                let sx = bar_x + seg as f64 * (seg_w + gap);
                let rect = if seg < lit {
                    RoundedRect::new(sx, lane_y, sx + seg_w, lane_y + lane_height, 2.0)
                } else {
                    RoundedRect::new(
                        sx + seg_w * 0.35,
                        lane_y + lane_height * 0.3,
                        sx + seg_w * 0.65,
                        lane_y + lane_height * 0.7,
                        1.0,
                    )
                };
                let color = if seg < lit {
                    meter_ramp(seg as f64 / (segments - 1) as f64)
                } else {
                    Color::from_rgba8(120, 116, 146, 70)
                };
                scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &rect);
            }
            // The channel's held true peak, drawn as a bright dash at its
            // amplitude over the segment lane.
            let hold_level = holds.get(channel).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            if hold_level > 0.002 {
                let hold_x = bar_x + hold_level as f64 * (segments as f64 * (seg_w + gap));
                let hold_rect = RoundedRect::new(
                    hold_x - 1.4,
                    lane_y + 1.0,
                    hold_x + 1.4,
                    lane_y + lane_height - 1.0,
                    1.0,
                );
                let hold_color = if hold_level > 0.98 {
                    Color::from_rgb8(255, 96, 110)
                } else if hold_level > 0.68 {
                    Color::from_rgb8(250, 190, 105)
                } else {
                    Color::from_rgb8(235, 240, 250)
                };
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    hold_color,
                    None,
                    &hold_rect,
                );
            }
            draw_centered_text_in_rect(
                context,
                scene,
                &bounds,
                label,
                x0 + 2.0,
                lane_y - 2.0,
                12.0,
                14.0,
                9.5,
                text,
            );
        }
    }
}

/// The aux destinations behind the mixer's A/B send slots (draw order =
/// slot order). Shared by the send-row paint and the slot pointer handling
/// so the drawn slots and their hit targets can never diverge.
pub(in crate::ameui) fn aux_send_dest_ids(
    tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
) -> Vec<u32> {
    tracks
        .iter()
        .filter(|track| mixer_track_visible(track.hidden, mixer_show_hidden_mirror()))
        .filter(|track| is_mixer_return(track))
        .take(2)
        .map(|track| track.id)
        .collect::<Vec<u32>>()
}

/// Per-track send gains/taps for the A/B slots. Shared by the desk paint
/// and the PRE/POST chip toggle in `mixer_pointer`, so the label drawn
/// and the value flipped are the same read.
pub(in crate::ameui) fn compute_strip_sends(
    tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
    core: Option<&std::rc::Rc<HirariCore>>,
) -> Vec<StripSendSummary> {
    let aux_dests = aux_send_dest_ids(tracks);
    if aux_dests.is_empty() {
        return Vec::new();
    }
    let routes = core
        .and_then(|core| serde_json::from_str::<serde_json::Value>(&core.audio_routes_json()).ok())
        .and_then(|routes| routes.as_array().cloned())
        .unwrap_or_default();
    tracks
        .iter()
        .map(|track| StripSendSummary {
            track_id: track.id,
            gains: aux_dests
                .iter()
                .map(|dest_id| {
                    routes
                        .iter()
                        .find(|route| {
                            route.get("send").and_then(serde_json::Value::as_bool) == Some(true)
                                && route.get("source_id").and_then(serde_json::Value::as_u64)
                                    == Some(u64::from(track.id))
                                && route
                                    .get("destination_id")
                                    .and_then(serde_json::Value::as_u64)
                                    == Some(u64::from(*dest_id))
                        })
                        .map_or((0.0, false), |route| {
                            (
                                route
                                    .get("gain")
                                    .and_then(serde_json::Value::as_f64)
                                    .unwrap_or(0.0)
                                    .clamp(0.0, 1.0) as f32,
                                route
                                    .get("pre_fader")
                                    .and_then(serde_json::Value::as_bool)
                                    .unwrap_or(false),
                            )
                        })
                })
                .chain(std::iter::repeat((0.0, false)))
                .take(2)
                .collect::<Vec<(f32, bool)>>()
                .try_into()
                .unwrap_or_default(),
        })
        .collect()
}

/// EQ thumbnails for the whole desk in one batch read (REQ-669): the poll
/// thread does not run in headless capture, and one graph-locked snapshot
/// per repaint replaces one locked call per track/parameter.
pub(in crate::ameui) fn compute_strip_eqs(
    tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
    core: Option<&std::rc::Rc<HirariCore>>,
) -> Vec<StripEqSummary> {
    let eq_type = hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
    let Some(core) = core else {
        return Vec::new();
    };
    let snapshot = crate::ameui::cards::mixer_strips::parse_plugin_parameter_snapshot(
        &core.plugin_parameters_snapshot_json(),
    );
    tracks
        .iter()
        .filter_map(|track| {
            let eq_slot = track
                .plugin_types
                .iter()
                .position(|plugin_type| *plugin_type == eq_type)?;
            let entry = snapshot.iter().find(|entry| entry.track_id == track.id)?;
            let plugin = entry
                .plugins
                .iter()
                .find(|plugin| plugin.index as usize == eq_slot)?;
            let mut parameters = [0.0_f32; 20];
            for (id, value) in parameters.iter_mut().enumerate() {
                *value = plugin
                    .parameters
                    .get(id)
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
            }
            let gain_reduction = entry
                .plugins
                .iter()
                .map(|plugin| {
                    if plugin.gr.is_finite() && plugin.gr > 0.0 {
                        plugin.gr
                    } else {
                        1.0
                    }
                })
                .fold(1.0_f32, f32::min);
            Some(StripEqSummary {
                track_id: track.id,
                plugin_index: eq_slot as u32,
                bypassed: plugin.bypassed,
                parameters,
                gain_reduction,
            })
        })
        .collect()
}

/// Draws the strip's analytic EQ response as a mini curve. Same math as the
/// audio thread's biquads, so the thumbnail cannot disagree with the DSP.
fn draw_eq_thumbnail(
    scene: &mut vello::Scene,
    summary: &StripEqSummary,
    x: f64,
    y: f64,
    strip_width: f64,
    scale_x: f64,
    sample_rate: f64,
) {
    use hirari_core_bridge::parametric_eq as eq;
    let height = 22.0 * scale_x.min(1.4);
    let width = strip_width - 6.0 * scale_x;
    if width < 18.0 {
        return;
    }
    // ±12 dB frame rails.
    let top = y;
    let bottom = y + height;
    let rail = Color::from_rgba8(122, 116, 160, 60);
    let grid = Stroke::new(0.5);
    scene.stroke(
        &grid,
        Affine::IDENTITY,
        rail,
        None,
        &Line::new((x, top), (x + width, top)),
    );
    scene.stroke(
        &grid,
        Affine::IDENTITY,
        rail,
        None,
        &Line::new((x, bottom), (x + width, bottom)),
    );
    scene.stroke(
        &Stroke::new(0.4).with_dashes(0.0, &[2.0, 3.0]),
        Affine::IDENTITY,
        rail,
        None,
        &Line::new((x, (top + bottom) * 0.5), (x + width, (top + bottom) * 0.5)),
    );
    let mut path = vello::kurbo::BezPath::new();
    let samples = 40;
    for sample in 0..=samples {
        let t = sample as f64 / samples as f64;
        let frequency = 10f64.powf(
            eq::FREQ_MIN.log10() as f64
                + t * (eq::FREQ_MAX.log10() as f64 - eq::FREQ_MIN.log10() as f64),
        );
        let gain_db = eq::magnitude_response_db(sample_rate, &summary.parameters, frequency);
        let px = x + t * width;
        let py =
            (top + bottom) * 0.5 - (gain_db.clamp(-12.0, 12.0) as f64) / 12.0 * (height * 0.42);
        if sample == 0 {
            path.move_to((px, py));
        } else {
            path.line_to((px, py));
        }
    }
    // Band nodes: the same log-x / linear-y mapping the drag hit test
    // uses, so what you can grab is exactly what you can see.
    for band in 0..4 {
        let base = 2 + band * 4;
        let frequency =
            eq::from_normalized_parameter(base + 1, summary.parameters[base + 1]).unwrap_or(100.0);
        let gain_db =
            eq::from_normalized_parameter(base + 2, summary.parameters[base + 2]).unwrap_or(0.0);
        let t = ((f64::from(frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX)).log10()
            - f64::from(eq::FREQ_MIN).log10())
            / (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()))
        .clamp(0.0, 1.0);
        let node_x = x + t * width;
        let node_y =
            (top + bottom) * 0.5 - (gain_db.clamp(-12.0, 12.0) as f64) / 12.0 * (height * 0.42);
        let node = vello::kurbo::Circle::new((node_x, node_y), 2.3);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(234, 233, 245, 235),
            None,
            &node,
        );
    }
    let curve_color = Color::from_rgba8(150, 214, 190, 230);
    scene.stroke(
        &Stroke::new(1.1),
        Affine::IDENTITY,
        curve_color,
        None,
        &path,
    );
    // Closed fill under the curve, very faint, to read as a region not a wire.
    let mut fill_path = path.clone();
    fill_path.line_to((x + width, bottom));
    fill_path.line_to((x, bottom));
    fill_path.close_path();
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(150, 214, 190, 22),
        None,
        &fill_path,
    );
}

/// Pointer handling for the mixer strips' EQ thumbnails: the mini curve is
/// a direct-manipulation surface like the big dock. The thumbnail rect is
/// derived from the same strip constants the paint uses, the nearest node
/// wins on grab (a grab on an idle HPF/LPF puts it into circuit, exactly
/// like the dock), and double-click resets the grabbed target.
impl HirariAmeApp {
    /// Mixer header presses: SHOW HIDDEN toggles visibility
    /// persist-first (the mirror cell and the column mirror move only
    /// on store success); CENTER SELECTED requests the centering
    /// offset for the selected track's strip, reporting through the
    /// status line — including when the selection is hidden-filtered,
    /// which never silently unhides it.
    /// Strip-width stepper press: persist-first store of the clamped
    /// next percent, then report the stored width on the status line.
    fn adjust_mixer_strip_width_by(&mut self, delta_percent: i32) {
        let cell = self.mixer_strip_width_percent.clone();
        let status = self.status.clone();
        if adjust_mixer_strip_width_persist_first(&cell, &status, delta_percent, |next| {
            crate::ui_shared::preferences::store_mixer_strip_width_percent(next).is_ok()
        }) {
            self.status
                .set(format!("MIXER STRIP WIDTH {}%", cell.get()));
        }
    }

    /// Actual mixer panel width in px: the width of the framework
    /// HorizontalScrollView viewport in `scrollable_mixer_view`
    /// (cards/mixer_strips), which is what CENTER SELECTED must
    /// measure visible strips against. On the MIXER desk page that
    /// panel is the full window width (`mixer_desk_view(viewport_width)`
    /// in view.rs). On the ARRANGE screen it is the narrower dock
    /// channel column: the desk center+inspector widths come from
    /// the shared `arrange_desk_widths` helper, then the shared
    /// `mixer_dock_split` (single source with the paint in view.rs —
    /// round-36 P3 dedup). The paint's canvas bounds cannot supply
    /// this: they are the (possibly wider) canvas content frame, not
    /// the HSV viewport.
    fn mixer_panel_width(&self) -> f64 {
        if self.workspace_screen.get() == "MIXER" {
            return f64::from(self.viewport_width.get());
        }
        let (_, center_width, inspector_width) = self.arrange_desk_widths();
        let mixer_width = center_width + inspector_width + 8;
        f64::from(Self::mixer_dock_split(mixer_width).1)
    }

    pub(in crate::ameui) fn on_mixer_header_action(&mut self, action: MixerHeaderAction) {
        // Keep the column mirror authoritative even if a press lands
        // before the next paint republishes it.
        set_mixer_show_hidden_mirror(self.mixer_show_hidden.get());
        match action {
            MixerHeaderAction::ToggleShowHidden => {
                let cell = self.mixer_show_hidden.clone();
                let status = self.status.clone();
                if toggle_mixer_show_hidden_persist_first(&cell, &status, |next| {
                    crate::ui_shared::preferences::store_mixer_show_hidden(next).is_ok()
                }) {
                    let on = cell.get();
                    set_mixer_show_hidden_mirror(on);
                    self.status.set(
                        if on {
                            "MIXER SHOW HIDDEN ON"
                        } else {
                            "MIXER SHOW HIDDEN OFF"
                        }
                        .to_owned(),
                    );
                }
            }
            MixerHeaderAction::CenterSelected => {
                let tracks = self.tracks.get();
                let selected_id = self.piano_track.get();
                let selected = tracks
                    .iter()
                    .find(|track| selected_id != 0 && track.id == selected_id);
                let Some(selected) = selected else {
                    self.status.set("NO TRACK SELECTED".to_owned());
                    return;
                };
                if !mixer_track_visible(selected.hidden, self.mixer_show_hidden.get()) {
                    self.status
                        .set("SELECTED TRACK IS HIDDEN — TURN ON SHOW HIDDEN".to_owned());
                    return;
                }
                let columns = mixer_columns(&tracks);
                let Some(index) = columns
                    .iter()
                    .position(|(_, track)| track.id == selected_id)
                else {
                    self.status
                        .set("SELECTED TRACK IS HIDDEN — TURN ON SHOW HIDDEN".to_owned());
                    return;
                };
                // `mixer_canvas_scale_x` is the paint-published
                // effective scale (fit x user strip width), so the
                // logical viewport/content math below — and the
                // pixel conversion in `scrollable_mixer_view` —
                // stay correct at any custom width. The viewport is
                // the HSV panel width (`mixer_panel_width`), not the
                // window width: on the arrange dock the panel is the
                // narrower channel column, so measuring against the
                // window would report strips beyond the panel as
                // already visible and clamp the max offset too tight.
                let scale_x = f64::from(self.mixer_canvas_scale_x).clamp(0.001, 2.2);
                let viewport_logical = self.mixer_panel_width().max(1.0) / scale_x;
                let content_logical = columns.len() as f64 * MIXER_COLUMN_STRIDE + 144.0;
                let current = self.mixer_scroll_offset.get();
                let centered =
                    mixer_centered_offset(current, Some(index), viewport_logical, content_logical);
                // #121 caveat: `scroll_to` is value-change keyed
                // (the framework compares against its last_command
                // and exposes no offset getter), so re-centering to
                // the offset already stored would not re-fire after
                // a manual pan moved the real offset away. Nudge by
                // ~1px (1/scale_x logical units, away from the max
                // clamp) whenever the centered target equals the
                // stored one, so every CENTER press issues a fresh
                // command; the sub-pixel drift is clamped by the
                // framework and oscillates at the right edge.
                let next = if centered == current {
                    let delta = 1.0 / scale_x;
                    let max = mixer_max_scroll_offset(content_logical, viewport_logical);
                    if centered + delta <= max {
                        centered + delta
                    } else {
                        (centered - delta).max(0.0)
                    }
                } else {
                    centered
                };
                self.mixer_scroll_offset.set(next);
                self.status.set(if next == current {
                    format!(
                        "SELECTED STRIP ALREADY VISIBLE — {}",
                        selected.name.to_uppercase()
                    )
                } else {
                    format!("CENTERED SELECTED STRIP — {}", selected.name.to_uppercase())
                });
            }
            MixerHeaderAction::StripWidthMinus => {
                self.adjust_mixer_strip_width_by(-MIXER_STRIP_WIDTH_STEP_PERCENT);
            }
            MixerHeaderAction::StripWidthPlus => {
                self.adjust_mixer_strip_width_by(MIXER_STRIP_WIDTH_STEP_PERCENT);
            }
        }
    }

    pub(in crate::ameui) fn on_strip_eq_pointer(&mut self, event: CanvasPointerEvent) -> bool {
        use crate::ameui::shell::draw_eq::EqDockDrag;
        use hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
        use hirari_core_bridge::parametric_eq as eq;
        // Mixer header presses run here: on_mixer_pointer gives this
        // handler the first look at every press, and it is the
        // surface draw_mixer owns. A press on a header control acts
        // immediately. There is no scroll-offset press guard any
        // more: CENTER SELECTED pans through the framework
        // HorizontalScrollView (#121), whose paint shift carries
        // this canvas's bounds with the content, so event.x is
        // already in content space and the first press on a strip
        // lands on the strip under the pointer (see the
        // center-then-press test in this file's tests).
        if event.phase == CanvasPointerPhase::Down {
            if let Some(action) = mixer_header_action(event.x, event.y) {
                self.on_mixer_header_action(action);
                return true;
            }
        }
        let scale_x = f64::from(self.mixer_canvas_scale_x).clamp(0.001, 2.2);
        let core = self.core.clone();
        let tracks = self.tracks.get();
        let columns = mixer_columns(&tracks);
        // Channel assignment shares the fader math: strips advance 63
        // logical px per channel from a 2px panel inset.
        let logical_x = (event.x - 2.0).max(0.0) / scale_x;
        let active_track = self.strip_eq_drag.map(|drag| drag.track_id);
        let channel = if let Some(track_id) = active_track {
            columns
                .iter()
                .position(|(_, track)| track.id == track_id)
                .unwrap_or(usize::MAX)
        } else {
            (logical_x / 63.0).floor() as usize
        };
        let Some((_, track)) = columns.get(channel) else {
            if active_track.is_some()
                && matches!(
                    event.phase,
                    CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled
                )
            {
                self.strip_eq_drag = None;
                return true;
            }
            return active_track.is_some();
        };
        // Thumbnail geometry mirrors `draw_eq_thumbnail` in canvas
        // coordinates: (strip x + 2px pad) over a 54px-wide, 22px-high
        // window that sits 24px above the insert-chip row.
        let height = 22.0 * scale_x.min(1.4);
        let thumb_x = 2.0 + channel as f64 * 63.0 * scale_x + 2.0 * scale_x;
        let width = 54.0 * scale_x;
        let thumb_top = f64::from(self.mixer_canvas_height) - 98.0;
        let inside = (thumb_top..=thumb_top + height).contains(&event.y)
            && (thumb_x..=thumb_x + width).contains(&event.x);
        let Some(eq_slot) = track
            .plugin_types
            .iter()
            .position(|plugin_type| *plugin_type == PARAMETRIC_EQ_PLUGIN_TYPE)
        else {
            if active_track.is_some()
                && matches!(
                    event.phase,
                    CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled
                )
            {
                self.strip_eq_drag = None;
                return true;
            }
            return active_track.is_some();
        };
        // Missing engine (init-failed run): a press inside this
        // strip's EQ thumbnail is an edit gesture, so report on the
        // same feedback line a core refusal uses instead of
        // dead-clicking silently. Non-press phases, presses outside
        // the thumbnail, and bypassed strips are not edits here and
        // stay quiet; the press still falls through.
        let Some(core) = core else {
            if active_track.is_some()
                && matches!(
                    event.phase,
                    CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled
                )
            {
                self.strip_eq_drag = None;
                return true;
            }
            let bypassed = track.plugin_bypass.get(eq_slot).copied().unwrap_or(false);
            if event.phase == CanvasPointerPhase::Down && inside && !bypassed {
                self.note_eq_parameter_result(false);
            }
            return active_track.is_some();
        };
        let Some(summary) = compute_strip_eqs(&tracks, Some(&core))
            .into_iter()
            .find(|summary| summary.track_id == track.id)
        else {
            if active_track.is_some()
                && matches!(
                    event.phase,
                    CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled
                )
            {
                self.strip_eq_drag = None;
                return true;
            }
            return active_track.is_some();
        };
        let parameters = summary.parameters;
        let freq_at = |x: f64| -> f32 {
            let t = (((x - thumb_x) / width.max(1.0)).clamp(0.0, 1.0)) as f32;
            (10f64.powf(
                f64::from(eq::FREQ_MIN).log10()
                    + f64::from(t)
                        * (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()),
            ) as f32) as f32
        };
        let gain_at = |y: f64| -> f32 {
            (((thumb_top + height * 0.5 - y) / (height * 0.42).max(1.0)) * 12.0) as f32
        };
        let hpf_x = node_x_hp(&parameters, thumb_x, width);
        let lpf_x = node_x_lp(&parameters, thumb_x, width);
        match event.phase {
            CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => false,
            CanvasPointerPhase::Down => {
                if !inside || summary.bypassed {
                    return false;
                }
                // Nearest node by x wins on grab (bands 0..3, then the
                // two filter handles).
                let distance = |target_x: f64| (event.x - target_x).abs();
                let mut best = eq_dock_target_x(&parameters, thumb_x, width, hpf_x, lpf_x, 0);
                for band in 1..4 {
                    let candidate =
                        eq_dock_target_x(&parameters, thumb_x, width, hpf_x, lpf_x, band);
                    if distance(candidate.0) < distance(best.0) {
                        best = candidate;
                    }
                }
                for candidate in [
                    eq_dock_target_x(&parameters, thumb_x, width, hpf_x, lpf_x, 4),
                    eq_dock_target_x(&parameters, thumb_x, width, hpf_x, lpf_x, 5),
                ] {
                    if distance(candidate.0) < distance(best.0) {
                        best = candidate;
                    }
                }
                let target = best.1;
                self.strip_eq_click = Some((target, std::time::Instant::now()));
                let (enabled_id, _) = match target {
                    EqDockTarget::HighPass if parameters[eq::ID_HPF_ENABLED] < 0.5 => {
                        (eq::ID_HPF_ENABLED, true)
                    }
                    EqDockTarget::LowPass if parameters[eq::ID_LPF_ENABLED] < 0.5 => {
                        (eq::ID_LPF_ENABLED, true)
                    }
                    _ => (usize::MAX, false),
                };
                if enabled_id != usize::MAX {
                    let ok =
                        core.set_plugin_parameter(track.id, eq_slot as u32, enabled_id as u32, 1.0);
                    self.note_eq_parameter_result(ok);
                }
                self.strip_eq_drag = Some(EqDockDrag {
                    track_id: track.id,
                    plugin_index: eq_slot as u32,
                    target,
                });
                true
            }
            CanvasPointerPhase::Moved => {
                let Some(drag) = self.strip_eq_drag else {
                    return false;
                };
                if drag.track_id != track.id {
                    return true;
                }
                let frequency = freq_at(event.x);
                match drag.target {
                    EqDockTarget::Band(band) => {
                        let base = 2 + band as usize * 4;
                        let gain = gain_at(event.y);
                        if let Some(normalized) = eq::to_normalized_parameter(base + 1, frequency) {
                            let ok = core.set_plugin_parameter(
                                drag.track_id,
                                drag.plugin_index,
                                (base + 1) as u32,
                                normalized,
                            );
                            self.note_eq_parameter_result(ok);
                        }
                        if let Some(normalized) = eq::to_normalized_parameter(base + 2, gain) {
                            let ok = core.set_plugin_parameter(
                                drag.track_id,
                                drag.plugin_index,
                                (base + 2) as u32,
                                normalized,
                            );
                            self.note_eq_parameter_result(ok);
                        }
                    }
                    EqDockTarget::HighPass => {
                        if let Some(normalized) =
                            eq::to_normalized_parameter(eq::ID_HPF_FREQ, frequency)
                        {
                            let ok = core.set_plugin_parameter(
                                drag.track_id,
                                drag.plugin_index,
                                eq::ID_HPF_FREQ as u32,
                                normalized,
                            );
                            self.note_eq_parameter_result(ok);
                        }
                    }
                    EqDockTarget::LowPass => {
                        if let Some(normalized) =
                            eq::to_normalized_parameter(eq::ID_LPF_FREQ, frequency)
                        {
                            let ok = core.set_plugin_parameter(
                                drag.track_id,
                                drag.plugin_index,
                                eq::ID_LPF_FREQ as u32,
                                normalized,
                            );
                            self.note_eq_parameter_result(ok);
                        }
                    }
                }
                true
            }
            CanvasPointerPhase::Up | CanvasPointerPhase::Cancelled => {
                let Some(drag) = self.strip_eq_drag.take() else {
                    return false;
                };
                self.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                if let Some((_, landed)) =
                    eq_dock_parameters(Some(&core), &self.tracks.get(), drag.track_id)
                {
                    let (label, frequency, gain) = match drag.target {
                        EqDockTarget::Band(band) => {
                            let base = 2 + band as usize * 4;
                            (
                                format!("BAND {}", band + 1),
                                eq::from_normalized_parameter(base + 1, landed[base + 1])
                                    .unwrap_or(0.0),
                                eq::from_normalized_parameter(base + 2, landed[base + 2])
                                    .unwrap_or(0.0),
                            )
                        }
                        EqDockTarget::HighPass => (
                            "HIGH CUT".to_owned(),
                            eq::from_normalized_parameter(eq::ID_HPF_FREQ, landed[eq::ID_HPF_FREQ])
                                .unwrap_or(0.0),
                            0.0,
                        ),
                        EqDockTarget::LowPass => (
                            "LOW CUT".to_owned(),
                            eq::from_normalized_parameter(eq::ID_LPF_FREQ, landed[eq::ID_LPF_FREQ])
                                .unwrap_or(0.0),
                            0.0,
                        ),
                    };
                    self.status.set(format!(
                        "STRIP EQ {label} {} Hz {gain:+.1} dB",
                        if frequency >= 1_000.0 {
                            format!("{:.1}k", frequency / 1_000.0)
                        } else {
                            format!("{frequency:.0}")
                        }
                    ));
                }
                true
            }
        }
    }
}

/// Nearest-candidate helper shared by the strip's grab pass.
use crate::ameui::shell::draw_eq::{eq_dock_parameters, EqDockTarget};

fn eq_dock_target_x(
    parameters: &[f32; 20],
    thumb_x: f64,
    width: f64,
    hpf_x: f64,
    lpf_x: f64,
    band: usize,
) -> (f64, EqDockTarget) {
    use hirari_core_bridge::parametric_eq as eq;
    let node = |base: usize| -> f64 {
        let frequency =
            eq::from_normalized_parameter(base + 1, parameters[base + 1]).unwrap_or(100.0);
        thumb_x
            + ((f64::from(frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX)).log10()
                - f64::from(eq::FREQ_MIN).log10())
                / (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()))
            .clamp(0.0, 1.0)
                * width
    };
    match band {
        0..=3 => (node(2 + band * 4), EqDockTarget::Band(band as u8)),
        4 => (hpf_x, EqDockTarget::HighPass),
        _ => (lpf_x, EqDockTarget::LowPass),
    }
}

fn node_x_hp(parameters: &[f32; 20], thumb_x: f64, width: f64) -> f64 {
    use hirari_core_bridge::parametric_eq as eq;
    let frequency =
        eq::from_normalized_parameter(eq::ID_HPF_FREQ, parameters[eq::ID_HPF_FREQ]).unwrap_or(40.0);
    thumb_x
        + ((f64::from(frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX)).log10()
            - f64::from(eq::FREQ_MIN).log10())
            / (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()))
        .clamp(0.0, 1.0)
            * width
}

#[cfg(test)]
mod mixer_visibility_scroll_tests {
    use super::*;

    fn track(id: u32, name: &str, kind: &str, hidden: bool) -> ArrangeTrack {
        ArrangeTrack {
            id,
            name: name.to_owned(),
            kind: kind.to_owned(),
            color: [120, 130, 140],
            clips: Vec::new(),
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: Vec::new(),
            plugin_bypass: Vec::new(),
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden,
            stack_collapsed: false,
        }
    }

    #[test]
    fn visibility_predicate_excludes_hidden_by_default_and_includes_on_override() {
        assert!(mixer_track_visible(false, false));
        assert!(!mixer_track_visible(true, false));
        assert!(mixer_track_visible(false, true));
        assert!(mixer_track_visible(true, true));
    }

    #[test]
    fn filtered_columns_drop_hidden_channels_and_returns_unless_shown() {
        let tracks = vec![
            track(1, "One", "Audio", false),
            track(2, "Two", "Audio", true),
            track(3, "Room Verb", "Aux", true),
            track(4, "Four", "Audio", false),
            track(5, "Delay 1/4", "Aux", false),
        ];
        let ids = |columns: &[(usize, &ArrangeTrack)]| {
            columns
                .iter()
                .map(|(_, track)| track.id)
                .collect::<Vec<_>>()
        };
        // Default: hidden channel and hidden return both excluded;
        // channels still precede returns in mirror order.
        assert_eq!(ids(&mixer_columns_filtered(&tracks, false)), [1, 4, 5]);
        // Override: every strip back, channels before returns.
        assert_eq!(ids(&mixer_columns_filtered(&tracks, true)), [1, 2, 4, 3, 5]);
    }

    #[test]
    fn mixer_columns_reads_the_published_show_hidden_mirror() {
        let tracks = vec![
            track(1, "One", "Audio", false),
            track(2, "Two", "Audio", true),
        ];
        let previous = mixer_show_hidden_mirror();
        set_mixer_show_hidden_mirror(false);
        assert_eq!(mixer_columns(&tracks).len(), 1);
        set_mixer_show_hidden_mirror(true);
        assert_eq!(mixer_columns(&tracks).len(), 2);
        set_mixer_show_hidden_mirror(previous);
    }

    #[test]
    fn centering_offset_centers_clamps_and_noops_when_visible() {
        // Content 10 columns + master = 774 logical; viewport 315.
        let (content, viewport) = (774.0, 315.0);
        // Already visible at offset 0: strip 2 spans 126..189 inside
        // 0..315 — unchanged.
        assert_eq!(mixer_centered_offset(0.0, Some(2), viewport, content), 0.0);
        // Strip 0 at a scrolled offset: not visible, centers then
        // clamps to 0 (31.5 - 157.5 < 0).
        assert_eq!(
            mixer_centered_offset(200.0, Some(0), viewport, content),
            0.0
        );
        // Middle strip centers exactly: strip 5 center 346.5 - 157.5.
        assert_eq!(
            mixer_centered_offset(0.0, Some(5), viewport, content),
            189.0
        );
        // Last strip centers at 598.5 - 157.5 = 441 (below the max
        // offset 774 - 315 = 459, so no clamping needed).
        assert_eq!(
            mixer_centered_offset(0.0, Some(9), viewport, content),
            441.0
        );
        // With a wide viewport the last strip is already fully
        // visible at offset 0 (567..630 inside 0..700): no-op.
        assert_eq!(mixer_centered_offset(0.0, Some(9), 700.0, content), 0.0);
        // Without master padding after the columns, centering the
        // last strip overshoots the max offset (630 - 315 = 315) and
        // clamps to it.
        assert_eq!(mixer_centered_offset(0.0, Some(9), viewport, 630.0), 315.0);
        // No selection keeps the (clamped) current offset.
        assert_eq!(mixer_centered_offset(120.0, None, viewport, content), 120.0);
        assert_eq!(
            mixer_centered_offset(9999.0, None, viewport, content),
            459.0
        );
        // Content that fits the viewport never scrolls.
        assert_eq!(mixer_centered_offset(50.0, Some(1), 900.0, 774.0), 0.0);
        // Degenerate geometry.
        assert_eq!(mixer_centered_offset(10.0, Some(0), 0.0, 774.0), 0.0);
        assert_eq!(mixer_max_scroll_offset(774.0, 315.0), 459.0);
        assert_eq!(mixer_max_scroll_offset(100.0, 315.0), 0.0);
    }

    #[test]
    fn header_hit_test_matches_the_painted_rects() {
        assert_eq!(
            mixer_header_action(55.0, 10.0),
            Some(MixerHeaderAction::ToggleShowHidden)
        );
        assert_eq!(
            mixer_header_action(180.0, 10.0),
            Some(MixerHeaderAction::CenterSelected)
        );
        // Count caption and strip area are not header actions.
        assert_eq!(mixer_header_action(290.0, 10.0), None);
        assert_eq!(mixer_header_action(55.0, 30.0), None);
        assert_eq!(mixer_header_action(55.0, 100.0), None);
        // Strip-width stepper chips; the percent label between them
        // is display-only.
        assert_eq!(
            mixer_header_action(349.0, 10.0),
            Some(MixerHeaderAction::StripWidthMinus)
        );
        assert_eq!(
            mixer_header_action(449.0, 10.0),
            Some(MixerHeaderAction::StripWidthPlus)
        );
        assert_eq!(mixer_header_action(399.0, 10.0), None);
    }

    #[test]
    fn show_hidden_toggle_persists_before_mirroring() {
        let context = StateContext::default();
        let cell: State<bool> = context.state(false);
        let status: State<String> = context.state("keep".to_owned());

        // Refused store: mirror stays, failure is reported.
        let attempted = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = attempted.clone();
        let cell_seen = cell.clone();
        assert!(!toggle_mixer_show_hidden_persist_first(
            &cell,
            &status,
            move |next| {
                assert!(!cell_seen.get(), "mirror must not move before the store");
                seen.set(Some(next));
                false
            }
        ));
        assert_eq!(attempted.get(), Some(true));
        assert!(!cell.get());
        assert_eq!(status.get(), "Store mixer visibility FAILED");

        // Accepted store: mirror moves only after success.
        let cell_seen = cell.clone();
        assert!(toggle_mixer_show_hidden_persist_first(
            &cell,
            &status,
            move |next| {
                assert!(next);
                assert!(!cell_seen.get(), "mirror must not move before the store");
                true
            }
        ));
        assert!(cell.get());
    }

    #[test]
    fn strip_width_step_persists_before_mirroring_and_clamps() {
        let context = StateContext::default();
        let cell: State<u32> = context.state(100);
        let status: State<String> = context.state("keep".to_owned());

        // Refused store: mirror stays at 100, failure is reported.
        let attempted = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = attempted.clone();
        let cell_seen = cell.clone();
        assert!(!adjust_mixer_strip_width_persist_first(
            &cell,
            &status,
            MIXER_STRIP_WIDTH_STEP_PERCENT,
            move |next| {
                assert_eq!(
                    cell_seen.get(),
                    100,
                    "mirror must not move before the store"
                );
                seen.set(Some(next));
                false
            }
        ));
        assert_eq!(attempted.get(), Some(110));
        assert_eq!(cell.get(), 100);
        assert_eq!(status.get(), "Store mixer strip width FAILED");

        // Accepted store: mirror moves to the stepped value.
        assert!(adjust_mixer_strip_width_persist_first(
            &cell,
            &status,
            MIXER_STRIP_WIDTH_STEP_PERCENT,
            |next| {
                assert_eq!(next, 110);
                true
            }
        ));
        assert_eq!(cell.get(), 110);

        // Steps clamp into 60..=180 instead of overshooting.
        cell.set(175);
        assert!(adjust_mixer_strip_width_persist_first(
            &cell,
            &status,
            MIXER_STRIP_WIDTH_STEP_PERCENT,
            |next| {
                assert_eq!(next, 180);
                true
            }
        ));
        assert_eq!(cell.get(), 180);
        cell.set(65);
        assert!(adjust_mixer_strip_width_persist_first(
            &cell,
            &status,
            -MIXER_STRIP_WIDTH_STEP_PERCENT,
            |next| {
                assert_eq!(next, 60);
                true
            }
        ));
        assert_eq!(cell.get(), 60);
    }

    #[test]
    fn desk_excludes_hidden_tracks_until_show_hidden_toggled_on() {
        use ame_ui::view::{ViewKind, ViewNode};

        fn canvas_id(node: &ViewNode) -> Option<ame_ui::view::ViewId> {
            if matches!(&node.kind, ViewKind::Canvas { canvas_id } if canvas_id == "mixer_dock") {
                return Some(node.id);
            }
            node.children.iter().find_map(canvas_id)
        }

        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        for index in 0..18 {
            let track_id = core.add_audio_track();
            assert_ne!(track_id, 0);
            if index < 3 {
                assert!(core.set_track_hidden(track_id, true));
            }
        }
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        // Explicit starting state regardless of any persisted prefs.
        app.mixer_show_hidden.set(false);
        app.mixer_strip_width_percent.set(100);
        set_mixer_show_hidden_mirror(false);
        app.refresh_arrange_state(&core);
        let mirrored_hidden = app
            .tracks
            .with(|tracks| tracks.iter().filter(|track| track.hidden).count());
        assert_eq!(mirrored_hidden, 3, "hidden flags must reach the UI mirror");

        let viewport = ame_ui::app::Viewport {
            width: 900,
            height: 600,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let id = canvas_id(&harness.tree().root).expect("the full mixer is visible");
        let [_x, _y, width, _height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
        let _ = harness.capture_snapshot().unwrap();

        // 18 tracks, 3 hidden: the desk fits the 15 visible columns.
        let expected_filtered = ((width - 4.0) / (15.0 * 63.0 + 144.0)).clamp(0.001, 2.2);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - expected_filtered).abs() < 0.02,
            "scale {scale} must fit the 15 visible columns (~{expected_filtered})"
        );
        assert_eq!(
            harness
                .app()
                .tracks
                .with(|tracks| mixer_columns(tracks).len()),
            15
        );

        // SHOW HIDDEN press re-includes them. Driven through the real
        // header handler (the tap-tempo/F7 precedent): the canvas
        // coordinate click resolves against retained layout that the
        // reflow itself invalidates (AmeUI #118), which made this test
        // flake in full-suite runs (15 vs 18 columns).
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::ToggleShowHidden);
        assert!(harness.app().mixer_show_hidden.get());
        let _ = harness.capture_snapshot().unwrap();
        let expected_all = ((width - 4.0) / (18.0 * 63.0 + 144.0)).clamp(0.001, 2.2);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - expected_all).abs() < 0.02,
            "scale {scale} must fit all 18 columns (~{expected_all}) after SHOW HIDDEN"
        );
        // Column count via the filtered enumeration keyed on the cell
        // itself, not the thread-local mirror: the harness render may
        // paint on a different thread than the test's, so the mirror
        // read here is not deterministic (the scale assert above
        // already proves the paint enumerated all 18 columns).
        assert_eq!(
            harness.app().tracks.with(|tracks| mixer_columns_filtered(
                tracks,
                harness.app().mixer_show_hidden.get()
            )
            .len()),
            18
        );

        // Restore the persisted default + mirror for later tests.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::ToggleShowHidden);
        assert!(!harness.app().mixer_show_hidden.get());
        set_mixer_show_hidden_mirror(false);
    }

    /// Overflow desk at the 78% floor (30 tracks, 1024px window) with
    /// `selected` chosen, painted once so the canvas scale is live.
    fn overflow_desk(selected: usize) -> (ame_ui::testing::UiTestHarness<HirariAmeApp>, Vec<u32>) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for _ in 0..30 {
            let track_id = core.add_audio_track();
            assert_ne!(track_id, 0);
            ids.push(track_id);
        }
        app.show_genesis.set(false);
        app.show_native_mixer_controls.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.mixer_show_hidden.set(false);
        app.mixer_strip_width_percent.set(100);
        set_mixer_show_hidden_mirror(false);
        app.refresh_arrange_state(&core);
        app.piano_track.set(ids[selected]);
        app.mixer_scroll_offset.set(0.0);
        let viewport = ame_ui::app::Viewport {
            width: 1024,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let _ = harness.capture_snapshot().unwrap();
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - 0.78).abs() < 0.02,
            "overflow desk must sit on the 78% floor, scale {scale}"
        );
        (harness, ids)
    }

    fn mixer_canvas_node_id(
        harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
    ) -> ame_ui::view::ViewId {
        use ame_ui::view::{ViewKind, ViewNode};
        fn canvas_id(node: &ViewNode) -> Option<ame_ui::view::ViewId> {
            if matches!(&node.kind, ViewKind::Canvas { canvas_id } if canvas_id == "mixer_dock") {
                return Some(node.id);
            }
            node.children.iter().find_map(canvas_id)
        }
        canvas_id(&harness.tree().root).expect("the full mixer is visible")
    }

    /// The framework motion offset of the one scrollable horizontal
    /// region on the MIXER page (the mixer desk HSV).
    fn framework_mixer_offset(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> f64 {
        let scrollable: Vec<f32> = harness
            .renderer()
            .horizontal_scroll_offsets()
            .into_iter()
            .filter(|(_, _, max_offset)| *max_offset > 100.0)
            .map(|(_, offset, _)| offset)
            .collect();
        assert_eq!(scrollable.len(), 1, "one scrollable HSV on the desk");
        f64::from(scrollable[0])
    }

    #[test]
    fn center_selected_then_press_edits_the_centered_strip() {
        // R2 empirical pointer-space verdict: CENTER SELECTED now
        // pans via the framework HSV `scroll_to` (#121), whose paint
        // shift carries the canvas bounds with the content, so a
        // press delivered in canvas-local (content) coordinates
        // must land on the centered strip — not on the column a
        // viewport-space interpretation would hit (index 20 minus
        // the ~636-logical-unit offset ≈ column 9-10), and not be
        // swallowed by the retired first-press guard.
        let (mut harness, ids) = overflow_desk(20);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        let viewport_logical = f64::from(harness.app().viewport_width.get()) / scale;
        let content_logical = 30.0 * MIXER_COLUMN_STRIDE + 144.0;
        let expected = mixer_centered_offset(0.0, Some(20), viewport_logical, content_logical);
        assert!(
            expected > 100.0,
            "centering strip 20 must scroll, got {expected}"
        );

        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        assert_eq!(harness.app().mixer_scroll_offset.get(), expected);
        assert!(
            harness
                .app()
                .status
                .get()
                .starts_with("CENTERED SELECTED STRIP"),
            "status: {}",
            harness.app().status.get()
        );
        let _ = harness.capture_snapshot().unwrap();
        let framework_offset = framework_mixer_offset(&harness);
        assert!(
            (framework_offset - expected * scale).abs() < 3.0,
            "framework offset {framework_offset} must match requested {}px",
            expected * scale
        );

        // Press the centered strip's fader (local x 28, near-top y)
        // in content coordinates, exactly as the framework delivers
        // it after the paint shift.
        let fader_x = 2.0 + (20.0 * MIXER_COLUMN_STRIDE + 28.0) * scale;
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                fader_x,
                80.0,
                Default::default(),
            )
            .unwrap());
        let volume = |index: usize| {
            harness
                .app()
                .tracks
                .with(|tracks| tracks.iter().find(|t| t.id == ids[index]).map(|t| t.volume))
        };
        assert!(
            volume(20).unwrap() > 1.7,
            "centered strip 20 must be edited, got {:?}",
            volume(20)
        );
        assert_eq!(volume(0), Some(1.0), "first strip must not be edited");
        assert_eq!(
            volume(10),
            Some(1.0),
            "viewport-space column must not be edited"
        );
        assert_eq!(
            harness.app().mixer_scroll_offset.get(),
            expected,
            "the press must not reset the scroll offset (guard retired)"
        );
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                fader_x,
                80.0,
                Default::default(),
            )
            .unwrap());
    }

    #[test]
    fn strip_width_plus_changes_layout_hits_and_center_lands_at_custom_width() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("mixer-width");
        // Real-handler width press (canvas dispatch -> header ->
        // persist-first store) on the 30-track overflow desk: at
        // the default 100% the desk sits on the 78% fit floor; one
        // WIDTH + press (110%) must widen the effective scale to
        // ~86%, move the fader hit rects with it, and CENTER
        // SELECTED must still land strip 20 under the framework
        // offset converted at the *custom* scale. Captured values
        // are asserted after restoring the persisted width to 100%.
        let (mut harness, ids) = overflow_desk(20);
        let _ = harness.capture_snapshot().unwrap();
        let scale_before = f64::from(harness.app().mixer_canvas_scale_x);

        let plus_x = (MIXER_STRIP_WIDTH_PLUS_RECT.0 + MIXER_STRIP_WIDTH_PLUS_RECT.2) / 2.0;
        let plus_y = (MIXER_STRIP_WIDTH_PLUS_RECT.1 + MIXER_STRIP_WIDTH_PLUS_RECT.3) / 2.0;
        let plus_handled = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                plus_x,
                plus_y,
                Default::default(),
            )
            .unwrap();
        let width_after_plus = harness.app().mixer_strip_width_percent.get();
        let status_after_plus = harness.app().status.get();
        let _ = harness.capture_snapshot().unwrap();
        let scale_after = f64::from(harness.app().mixer_canvas_scale_x);

        // Discriminating hit: strip 2's fader at the custom scale.
        // Mapped back at the old 78% scale this x is local 44 of
        // strip 2 — outside the 17..=39 fader hit band — so only
        // the custom-width mapping can edit strip 2 here.
        let fader2_x = 2.0 + (2.0 * MIXER_COLUMN_STRIDE + 28.0) * scale_after;
        let fader2_handled = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                fader2_x,
                80.0,
                Default::default(),
            )
            .unwrap();
        let volume = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>, index: usize| {
            harness
                .app()
                .tracks
                .with(|tracks| tracks.iter().find(|t| t.id == ids[index]).map(|t| t.volume))
        };
        let vol2 = volume(&harness, 2);
        let vol1 = volume(&harness, 1);
        let fader2_up = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                fader2_x,
                80.0,
                Default::default(),
            )
            .unwrap();

        // CENTER SELECTED at the custom width.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        let scroll_offset = harness.app().mixer_scroll_offset.get();
        let status_centered = harness.app().status.get();
        let viewport_logical = f64::from(harness.app().viewport_width.get()) / scale_after;
        let content_logical = 30.0 * MIXER_COLUMN_STRIDE + 144.0;
        let expected = mixer_centered_offset(0.0, Some(20), viewport_logical, content_logical);
        let _ = harness.capture_snapshot().unwrap();
        let framework_offset = framework_mixer_offset(&harness);
        let fader20_x = 2.0 + (20.0 * MIXER_COLUMN_STRIDE + 28.0) * scale_after;
        let centered_handled = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                fader20_x,
                80.0,
                Default::default(),
            )
            .unwrap();
        let vol20 = volume(&harness, 20);
        let vol10 = volume(&harness, 10);
        let centered_up = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                fader20_x,
                80.0,
                Default::default(),
            )
            .unwrap();

        // Restore the persisted default before asserting.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::StripWidthMinus);
        let width_restored = harness.app().mixer_strip_width_percent.get();
        let _ = harness.capture_snapshot().unwrap();
        let scale_restored = f64::from(harness.app().mixer_canvas_scale_x);

        assert!(plus_handled, "WIDTH + press must be handled by the header");
        assert_eq!(width_after_plus, 110);
        assert_eq!(status_after_plus, "MIXER STRIP WIDTH 110%");
        assert!(
            (scale_before - 0.78).abs() < 0.02,
            "default width must keep the 78% fit floor, scale {scale_before}"
        );
        assert!(
            (scale_after - 0.86).abs() < 0.02,
            "110% width must scale the floor to ~86%, scale {scale_after}"
        );
        assert!(fader2_handled && fader2_up);
        assert!(
            vol2.unwrap() > 1.7,
            "strip 2 fader at custom width: {vol2:?}"
        );
        assert_eq!(vol1, Some(1.0), "strip 1 must not be edited");
        assert!(
            (scroll_offset - expected).abs() < 0.01,
            "centered offset {scroll_offset} must match {expected}"
        );
        assert!(
            status_centered.starts_with("CENTERED SELECTED STRIP"),
            "status: {status_centered}"
        );
        assert!(
            (framework_offset - expected * scale_after).abs() < 3.0,
            "framework offset {framework_offset} must match {}px at custom scale",
            expected * scale_after
        );
        assert!(centered_handled && centered_up);
        assert!(
            vol20.unwrap() > 1.7,
            "centered strip 20 must be edited: {vol20:?}"
        );
        assert_eq!(
            vol10,
            Some(1.0),
            "viewport-space strip 10 must not be edited"
        );
        assert_eq!(width_restored, 100);
        assert!(
            (scale_restored - 0.78).abs() < 0.02,
            "restored width must return to the 78% floor, scale {scale_restored}"
        );
    }

    /// Env-gated PNG: MIXER page at a custom 140% strip width, for
    /// visual confirmation of the WIDTH stepper and wider strips.
    #[test]
    fn strip_width_mixer_shot() {
        let Ok(output) = std::env::var("HIRARI_MIXER_WIDTH_SHOT") else {
            return;
        };
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let mut first = 0;
        for _ in 0..6 {
            let track_id = core.add_audio_track();
            assert_ne!(track_id, 0);
            if first == 0 {
                first = track_id;
            }
        }
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.mixer_strip_width_percent.set(140);
        app.piano_track.set(first);
        app.refresh_arrange_state(&core);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 900,
            },
        )
        .unwrap();
        let _ = harness.capture_snapshot().unwrap();
        assert_eq!(harness.app().mixer_strip_width_percent.get(), 140);
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn repeated_center_after_manual_pan_reapplies_the_centered_offset() {
        // #121 has no offset getter: a manual pan moves the
        // framework offset but not `mixer_scroll_offset`, so the
        // next CENTER press computes the same target as before.
        // The ~1px nudge must still issue a fresh command and pull
        // the framework back to the centered position.
        let (mut harness, ids) = overflow_desk(20);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        let centered = harness.app().mixer_scroll_offset.get();
        assert!(centered > 100.0, "centering strip 20 must scroll");
        let _ = harness.capture_snapshot().unwrap();
        let framework_centered = framework_mixer_offset(&harness);
        assert!(
            (framework_centered - centered * scale).abs() < 3.0,
            "framework offset {framework_centered} must match {}px",
            centered * scale
        );

        // Manual pan back toward the first strip.
        let id = mixer_canvas_node_id(&harness);
        let [x, y, _width, height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
        assert!(harness
            .scroll_at(x + 12.0, y + height / 2.0, 2000.0, 0.0, false)
            .unwrap());
        let _ = harness.capture_snapshot().unwrap();
        let framework_panned = framework_mixer_offset(&harness);
        assert!(
            framework_panned < framework_centered - 100.0,
            "manual pan must move the framework offset (centered {framework_centered}, panned {framework_panned})"
        );
        assert_eq!(
            harness.app().mixer_scroll_offset.get(),
            centered,
            "no getter: the stored offset still holds the centered target"
        );

        // Re-center: same logical target, nudged ~1px so the
        // value-change-keyed command re-fires.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        let nudged = harness.app().mixer_scroll_offset.get();
        assert!(
            (nudged - centered - 1.0 / scale).abs() < 0.01,
            "repeat center must nudge ~1px (centered {centered}, nudged {nudged}, scale {scale})"
        );
        assert!(
            harness
                .app()
                .status
                .get()
                .starts_with("CENTERED SELECTED STRIP"),
            "status: {}",
            harness.app().status.get()
        );
        let _ = harness.capture_snapshot().unwrap();
        let framework_restored = framework_mixer_offset(&harness);
        assert!(
            (framework_restored - nudged * scale).abs() < 3.0,
            "framework offset {framework_restored} must return to {}px after re-center",
            nudged * scale
        );
        let _ = ids;
    }

    #[test]
    fn mixer_panel_width_is_dock_channel_on_arrange_and_viewport_on_desk() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        // 1600px window: browser 224 + inspector 228 + gaps leave a
        // 1132px center; mixer dock 1368, EQ dock 348, channel 1000.
        app.viewport_width.set(1600);
        app.workspace_screen.set("ARRANGE".to_owned());
        assert_eq!(app.mixer_panel_width(), 1000.0);
        // Desk page: panel is the full viewport width.
        app.workspace_screen.set("MIXER".to_owned());
        assert_eq!(app.mixer_panel_width(), 1600.0);
        app.viewport_width.set(900);
        assert_eq!(app.mixer_panel_width(), 900.0);
        // 900px dock: browser 132 + inspector 174, center 578, mixer
        // dock 760, EQ dock 193, channel 547.
        app.workspace_screen.set("ARRANGE".to_owned());
        assert_eq!(app.mixer_panel_width(), 547.0);
    }

    /// Overflow mixer on the ARRANGE screen (30 tracks, 1600x900):
    /// the dock channel panel is 1000px and the desk sits on the 58%
    /// dock fit floor, painted once so the canvas scale is live.
    fn overflow_dock(selected: usize) -> (ame_ui::testing::UiTestHarness<HirariAmeApp>, Vec<u32>) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for _ in 0..30 {
            let track_id = core.add_audio_track();
            assert_ne!(track_id, 0);
            ids.push(track_id);
        }
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.mixer_show_hidden.set(false);
        app.mixer_strip_width_percent.set(100);
        set_mixer_show_hidden_mirror(false);
        app.refresh_arrange_state(&core);
        app.piano_track.set(ids[selected]);
        app.mixer_scroll_offset.set(0.0);
        let viewport = ame_ui::app::Viewport {
            width: 1600,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let _ = harness.capture_snapshot().unwrap();
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - 0.58).abs() < 0.02,
            "overflow dock must sit on the 58% floor, scale {scale}"
        );
        (harness, ids)
    }

    /// Framework motion offset of the mixer dock HSV, identified by
    /// its max offset (canvas content width minus the 1000px panel).
    fn framework_dock_offset(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> f64 {
        let id = mixer_canvas_node_id(harness);
        let [_x, _y, width, _height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
        let expected_max = width - 1000.0;
        let offsets = harness.renderer().horizontal_scroll_offsets();
        let maxes: Vec<f32> = offsets
            .iter()
            .map(|(_, _, max_offset)| *max_offset)
            .collect();
        let scrollable: Vec<f32> = offsets
            .iter()
            .filter(|(_, _, max_offset)| (*max_offset as f64 - expected_max).abs() < 2.0)
            .map(|(_, offset, _)| *offset)
            .collect();
        assert_eq!(
            scrollable.len(),
            1,
            "one mixer dock HSV with max ~{expected_max}, got maxes {maxes:?}"
        );
        f64::from(scrollable[0])
    }

    #[test]
    fn center_selected_on_dock_uses_panel_width_not_window_width() {
        // Round-34 P3-6 (first half): on the arrange dock the HSV
        // viewport is the 1000px channel panel, not the 1600px
        // window. Strip 28 spans logical 1764..1827 — beyond the
        // panel edge (1000/0.58 ~= 1724) but inside the window-width
        // window (1600/0.58 ~= 2759, wider than the whole 2034
        // content), so the old window-width math reported it
        // already visible. CENTER must now actually scroll, and a
        // press on the centered strip must edit strip 28.
        let (mut harness, ids) = overflow_dock(2);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert_eq!(harness.app().mixer_panel_width(), 1000.0);
        let panel_logical = 1000.0 / scale;
        let content_logical = 30.0 * MIXER_COLUMN_STRIDE + 144.0;
        let strip28_right = 29.0 * MIXER_COLUMN_STRIDE;
        assert!(
            strip28_right > panel_logical && strip28_right < 1600.0 / scale,
            "strip 28 must sit beyond the panel but inside the window window \
             (right {strip28_right}, panel {panel_logical}, window {})",
            1600.0 / scale
        );

        // Already-visible strip 2 still takes the nudge branch so
        // the value-change-keyed scroll command re-applies.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        let nudged = harness.app().mixer_scroll_offset.get();
        assert!(
            (nudged - 1.0 / scale).abs() < 0.01,
            "already-visible strip must nudge ~1px, got {nudged} (scale {scale})"
        );

        // Strip 28 (beyond the panel): CENTER must scroll for real.
        harness.app_mut().piano_track.set(ids[28]);
        harness.app_mut().mixer_scroll_offset.set(0.0);
        let expected = mixer_centered_offset(0.0, Some(28), panel_logical, content_logical);
        assert!(
            expected > 100.0,
            "centering strip 28 must scroll, got {expected}"
        );
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        assert_eq!(harness.app().mixer_scroll_offset.get(), expected);
        assert!(
            harness
                .app()
                .status
                .get()
                .starts_with("CENTERED SELECTED STRIP"),
            "status: {}",
            harness.app().status.get()
        );
        let _ = harness.capture_snapshot().unwrap();
        let framework_offset = framework_dock_offset(&harness);
        assert!(
            (framework_offset - expected * scale).abs() < 3.0,
            "framework offset {framework_offset} must match requested {}px",
            expected * scale
        );

        // Press the centered strip's fader near the rail top in
        // content coordinates: y 60 is below the dock pan-rail band
        // (49±8, checked first) but inside the fader hit band
        // (travel top 62, hit from top-12), so the gain clamps to max.
        let fader_x = 2.0 + (28.0 * MIXER_COLUMN_STRIDE + 28.0) * scale;
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                fader_x,
                60.0,
                Default::default(),
            )
            .unwrap());
        let volume = |index: usize| {
            harness
                .app()
                .tracks
                .with(|tracks| tracks.iter().find(|t| t.id == ids[index]).map(|t| t.volume))
        };
        assert!(
            volume(28).unwrap() > 1.7,
            "centered strip 28 must be edited, got {:?}",
            volume(28)
        );
        assert_eq!(volume(0), Some(1.0), "first strip must not be edited");
        assert_eq!(
            volume(2),
            Some(1.0),
            "already-visible strip 2 must not be edited"
        );
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                fader_x,
                60.0,
                Default::default(),
            )
            .unwrap());
    }

    fn strip_eq_pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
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
    fn strip_eq_press_without_core_reports_instead_of_dead_clicking() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = StateContext::default();
                let mut app = create_app(&context, None, None);
                // Engine-init-failed run mode: the mixer surface still
                // receives presses, so a missing core must report on
                // the same feedback line a core refusal uses instead
                // of dead-clicking silently. The mirrored strip below
                // carries the parametric EQ slot, unbypassed.
                app.core = None;
                app.mixer_canvas_height = 400.0;
                app.mixer_canvas_scale_x = 1.0;
                let mut strip = track(1, "One", "Audio", false);
                strip.plugin_types =
                    vec![hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE];
                strip.plugin_bypass = vec![false];
                app.tracks.set(vec![strip]);
                // Thumbnail for channel 0 at scale 1 (see
                // on_strip_eq_pointer): x 4..=58, y 302..=324.
                let (inside_x, inside_y) = (20.0, 310.0);

                // Non-press phases are not edits: they stay quiet.
                for (phase, label) in [
                    (CanvasPointerPhase::Enter, "enter"),
                    (CanvasPointerPhase::Leave, "leave"),
                    (CanvasPointerPhase::Moved, "moved"),
                    (CanvasPointerPhase::Up, "up"),
                    (CanvasPointerPhase::Cancelled, "cancelled"),
                ] {
                    app.transport_feedback.set(None);
                    assert!(
                        !app.on_strip_eq_pointer(strip_eq_pointer(phase, inside_x, inside_y)),
                        "a {label} phase without a core must not be handled"
                    );
                    assert_eq!(
                        app.transport_feedback.get(),
                        None,
                        "a {label} phase must stay quiet"
                    );
                    assert!(app.strip_eq_drag.is_none());
                }

                // A press outside the thumbnail is not an EQ edit.
                app.transport_feedback.set(None);
                assert!(!app.on_strip_eq_pointer(strip_eq_pointer(
                    CanvasPointerPhase::Down,
                    inside_x,
                    100.0
                )));
                assert_eq!(app.transport_feedback.get(), None);

                // A press on the thumbnail reports like a refusal and
                // starts no drag.
                assert!(!app.on_strip_eq_pointer(strip_eq_pointer(
                    CanvasPointerPhase::Down,
                    inside_x,
                    inside_y
                )));
                assert_eq!(
                    app.transport_feedback.get().as_deref(),
                    Some("Plugin parameter FAILED")
                );
                assert!(
                    app.strip_eq_drag.is_none(),
                    "a press without a core must not start a drag"
                );

                // A bypassed EQ strip is not an edit target either:
                // the press stays quiet, matching the core-present
                // bypassed return.
                let mut bypassed = app.tracks.get();
                bypassed[0].plugin_bypass[0] = true;
                app.tracks.set(bypassed);
                app.transport_feedback.set(None);
                assert!(!app.on_strip_eq_pointer(strip_eq_pointer(
                    CanvasPointerPhase::Down,
                    inside_x,
                    inside_y
                )));
                assert_eq!(app.transport_feedback.get(), None);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}

fn node_x_lp(parameters: &[f32; 20], thumb_x: f64, width: f64) -> f64 {
    use hirari_core_bridge::parametric_eq as eq;
    let frequency = eq::from_normalized_parameter(eq::ID_LPF_FREQ, parameters[eq::ID_LPF_FREQ])
        .unwrap_or(12_000.0);
    thumb_x
        + ((f64::from(frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX)).log10()
            - f64::from(eq::FREQ_MIN).log10())
            / (f64::from(eq::FREQ_MAX).log10() - f64::from(eq::FREQ_MIN).log10()))
        .clamp(0.0, 1.0)
            * width
}
