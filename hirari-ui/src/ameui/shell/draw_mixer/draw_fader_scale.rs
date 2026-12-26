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
        .get_or_init(|| svg_paths(include_str!("../../../../resources/mixer/channel_strip.svg")))
        .as_slice()
}

fn channel_badge_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../../resources/mixer/channel_badge.svg")))
        .as_slice()
}

fn master_badge_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../../resources/mixer/master_badge.svg")))
        .as_slice()
}

fn fader_cap_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../../resources/mixer/fader_cap.svg")))
        .as_slice()
}

fn pan_thumb_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../../resources/mixer/pan_thumb.svg")))
        .as_slice()
}

fn pan_rail_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../../resources/mixer/pan_rail.svg")))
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
                "../../../../resources/mixer/channel_meter_segments.svg"
            ))
        })
        .as_slice()
}

fn fader_rail_paths() -> &'static [vello::kurbo::BezPath] {
    static PATHS: std::sync::OnceLock<Vec<vello::kurbo::BezPath>> = std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| svg_paths(include_str!("../../../../resources/mixer/fader_rail.svg")))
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
}include!("draw_mixer_dock.rs");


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
