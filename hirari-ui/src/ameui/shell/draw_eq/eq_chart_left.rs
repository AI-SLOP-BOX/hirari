use super::draw_mixer::compute_strip_eqs;
use crate::ameui::*;
use hirari_core_bridge::parametric_eq as eq;

/// Chart frame inside the canvas, matching the SVG chart's margins.
const EQ_CHART_LEFT: f64 = 32.0;
const EQ_CHART_TOP: f64 = 4.0;
/// The chart displays a ±12 dB window around unity.
const EQ_CHART_DB: f64 = 12.0;

const EQ_BAND_COLORS: [(u8, u8, u8); 4] = [
    (201, 112, 215),
    (120, 185, 250),
    (102, 211, 225),
    (240, 185, 86),
];
const EQ_CURVE_COLOR: Color = Color::from_rgba8(150, 214, 190, 235);
const EQ_GRID_COLOR: Color = Color::from_rgba8(57, 54, 77, 255);
const EQ_MINOR_GRID_COLOR: Color = Color::from_rgba8(48, 45, 66, 255);
const EQ_LABEL_COLOR: Color = Color::from_rgba8(170, 167, 192, 255);
const NODE_HIT_RADIUS: f64 = 13.0;

/// A draggable handle on the chart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum EqDockTarget {
    /// One of the four parametric bands (index 0..3).
    Band(u8),
    HighPass,
    LowPass,
}

/// Active node-drag state. The engine parameters stay the source of truth;
/// the drag only remembers which handle was grabbed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EqDockDrag {
    pub track_id: u32,
    pub plugin_index: u32,
    pub target: EqDockTarget,
}

pub(in crate::ameui) struct EqDockGeometry {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    labels_y: f64,
}

impl EqDockGeometry {
    /// Geometry in canvas-local coordinates; painting adds the bounds
    /// origin, pointer events are already local.
    pub(in crate::ameui) fn local(width: f64, height: f64) -> Self {
        Self {
            left: EQ_CHART_LEFT,
            top: EQ_CHART_TOP,
            right: (width - 4.0).max(EQ_CHART_LEFT + 40.0),
            bottom: (height - 27.0).max(EQ_CHART_TOP + 20.0),
            labels_y: height - 4.0,
        }
    }

    /// Frequency (Hz) at a canvas x, log-spaced like the axis labels.
    pub(in crate::ameui) fn freq_at_x(&self, x: f64) -> f32 {
        let t = ((x - self.left) / (self.right - self.left).max(1.0)).clamp(0.0, 1.0) as f32;
        10f32.powf(eq::FREQ_MIN.log10() + t * (eq::FREQ_MAX.log10() - eq::FREQ_MIN.log10()))
    }

    pub(in crate::ameui) fn x_at_freq(&self, frequency: f32) -> f64 {
        let t = ((frequency.clamp(eq::FREQ_MIN, eq::FREQ_MAX).log10() - eq::FREQ_MIN.log10())
            / (eq::FREQ_MAX.log10() - eq::FREQ_MIN.log10()))
        .clamp(0.0, 1.0) as f64;
        self.left + t * (self.right - self.left)
    }

    /// Gain (dB) at a canvas y, linear across the ±12 dB window.
    pub(in crate::ameui) fn gain_at_y(&self, y: f64) -> f32 {
        let t = ((y - self.top) / (self.bottom - self.top).max(1.0)).clamp(0.0, 1.0);
        (1.0 - t as f32) * 2.0 * EQ_CHART_DB as f32 - EQ_CHART_DB as f32
    }

    pub(in crate::ameui) fn y_at_gain(&self, gain_db: f32) -> f64 {
        let t = ((EQ_CHART_DB - gain_db.clamp(-EQ_CHART_DB as f32, EQ_CHART_DB as f32) as f64)
            / (2.0 * EQ_CHART_DB))
            .clamp(0.0, 1.0);
        self.top + t * (self.bottom - self.top)
    }

    /// Band node centers in canvas-local coordinates.
    pub(in crate::ameui) fn band_nodes(&self, parameters: &[f32; 20]) -> [(f64, f64); 4] {
        let mut nodes = [(0.0, 0.0); 4];
        for band in 0..4 {
            let base = 2 + band * 4;
            let frequency =
                eq::from_normalized_parameter(base + 1, parameters[base + 1]).unwrap_or(100.0);
            let gain = eq::from_normalized_parameter(base + 2, parameters[base + 2]).unwrap_or(0.0);
            nodes[band] = (self.x_at_freq(frequency), self.y_at_gain(gain));
        }
        nodes
    }

    fn filter_node(&self, frequency: f32, enabled: bool) -> (f64, f64) {
        (
            self.x_at_freq(frequency),
            self.y_at_gain(if enabled { -3.0 } else { 0.0 }),
        )
    }
}

/// The live parametric values for one track's EQ, from the REQ-669 batch
/// read (the strips share it, so a drag repaints every surface at once).
pub(in crate::ameui) fn eq_dock_parameters(
    core: Option<&Rc<HirariCore>>,
    tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
    track_id: u32,
) -> Option<(u32, [f32; 20])> {
    let summary = compute_strip_eqs(tracks, core)
        .into_iter()
        .find(|entry| entry.track_id == track_id && !entry.bypassed)?;
    Some((summary.plugin_index, summary.parameters))
}

pub(in crate::ameui) fn eq_dock_node_at(
    geometry: &EqDockGeometry,
    parameters: &[f32; 20],
    x: f64,
    y: f64,
) -> Option<EqDockTarget> {
    for band in 0..4 {
        let (node_x, node_y) = geometry.band_nodes(parameters)[band];
        if (x - node_x).hypot(y - node_y) <= NODE_HIT_RADIUS {
            return Some(EqDockTarget::Band(band as u8));
        }
    }
    let hpf_frequency =
        eq::from_normalized_parameter(eq::ID_HPF_FREQ, parameters[eq::ID_HPF_FREQ]).unwrap_or(80.0);
    let lpf_frequency = eq::from_normalized_parameter(eq::ID_LPF_FREQ, parameters[eq::ID_LPF_FREQ])
        .unwrap_or(18_000.0);
    let hpf_enabled = parameters[eq::ID_HPF_ENABLED] >= 0.5;
    let lpf_enabled = parameters[eq::ID_LPF_ENABLED] >= 0.5;
    let (x_hpf, y_hpf) = geometry.filter_node(hpf_frequency, hpf_enabled);
    if (x - x_hpf).hypot(y - y_hpf) <= NODE_HIT_RADIUS {
        return Some(EqDockTarget::HighPass);
    }
    let (x_lpf, y_lpf) = geometry.filter_node(lpf_frequency, lpf_enabled);
    if (x - x_lpf).hypot(y - y_lpf) <= NODE_HIT_RADIUS {
        return Some(EqDockTarget::LowPass);
    }
    None
}
