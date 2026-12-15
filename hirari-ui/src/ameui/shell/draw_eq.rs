//! EQ dock canvas: the parametric EQ drawn on a live canvas with directly
//! draggable band nodes. The painted geometry and the pointer hit test come
//! from the same functions, so the draggable surface can never drift from
//! what is drawn (the earlier SVG chart could be looked at but not touched).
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

impl HirariAmeApp {
    pub(in crate::ameui) fn draw_eq_dock(
        &mut self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        self.eq_dock_bounds = Some((bounds.x, bounds.y, bounds.width, bounds.height));
        let geometry = EqDockGeometry::local(width, height);
        let origin_x = f64::from(bounds.x);
        let origin_y = f64::from(bounds.y);
        // Paint in scene coordinates: geometry + canvas origin.
        let px = |x: f64| origin_x + x;
        let py = |y: f64| origin_y + y;
        let track_id = self
            .selected_clip
            .get()
            .map(|(track_id, _)| track_id)
            .unwrap_or_else(|| self.piano_track.get());
        let tracks = self.tracks.get();
        let live = eq_dock_parameters(self.core.as_ref(), &tracks, track_id);
        let parameters = live.map(|(_, parameters)| parameters).unwrap_or([0.0; 20]);
        let active = live.is_some();

        let grid_style = Stroke::new(0.7);
        let minor_style = Stroke::new(0.6);
        // dB rails + labels.
        for db in [-12.0_f64, -6.0, 0.0, 6.0, 12.0] {
            let y = py(geometry.y_at_gain(db as f32));
            let (color, style) = if db == 0.0 {
                (EQ_GRID_COLOR, grid_style.clone())
            } else {
                (EQ_MINOR_GRID_COLOR, minor_style.clone())
            };
            scene.stroke(
                &style,
                Affine::IDENTITY,
                color,
                None,
                &Line::new((px(geometry.left), y), (px(geometry.right), y)),
            );
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                &format!("{db:+.0}"),
                origin_x + 4.0,
                y - 5.0,
                24.0,
                11.0,
                8.0,
                EQ_LABEL_COLOR,
                None,
                CanvasTextVAlign::Top,
            );
        }
        // Frequency decade marks, the way reference analyzers label axes.
        let mut last_label_x = f64::NEG_INFINITY;
        for (frequency, label) in [
            (20.0_f32, "20"),
            (50.0, "50"),
            (100.0, "100"),
            (200.0, "200"),
            (500.0, "500"),
            (1_000.0, "1k"),
            (2_000.0, "2k"),
            (5_000.0, "5k"),
            (10_000.0, "10k"),
            (20_000.0, "20k"),
        ] {
            let x = px(geometry.x_at_freq(frequency));
            scene.stroke(
                &minor_style,
                Affine::IDENTITY,
                EQ_MINOR_GRID_COLOR,
                None,
                &Line::new((x, py(geometry.top)), (x, py(geometry.bottom))),
            );
            if x - last_label_x < 23.0 {
                continue;
            }
            last_label_x = x;
            context.draw_text_glyphs_in_rect(
                scene,
                &bounds,
                label,
                x - 10.0,
                py(geometry.labels_y - 9.0),
                20.0,
                10.0,
                8.0,
                EQ_LABEL_COLOR,
                None,
                CanvasTextVAlign::Top,
            );
        }

        // Live analyzer spectrum, only when it actually measured something.
        let spectrum = self.plots.snapshot().spectrum;
        let has_spectrum = spectrum.len() >= 2 && spectrum.iter().any(|value| *value > 0.02);
        if has_spectrum {
            let samples = 128;
            let mut path = vello::kurbo::BezPath::new();
            path.move_to((px(geometry.left), py(geometry.bottom)));
            for sample in 0..=samples {
                let t = sample as f64 / samples as f64;
                let position = t * (spectrum.len() - 1) as f64;
                let low = (position.floor() as usize).min(spectrum.len() - 1);
                let high = (low + 1).min(spectrum.len() - 1);
                let value = (f64::from(spectrum[low])
                    + f64::from(spectrum[high] - spectrum[low]) * position.fract())
                    as f32;
                let spectrum_db = -12.0 + value.clamp(0.0, 1.0).powf(0.72) * 9.0;
                path.line_to((
                    px(geometry.left + t * (geometry.right - geometry.left)),
                    py(geometry.y_at_gain(spectrum_db)),
                ));
            }
            path.line_to((px(geometry.right), py(geometry.bottom)));
            path.close_path();
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(120, 140, 220, 46),
                None,
                &path,
            );
        }

        if active {
            // The exact analytic response — the same math the audio thread's
            // biquads run — so the curve can never disagree with the DSP.
            let mut path = vello::kurbo::BezPath::new();
            let samples = 96;
            for sample in 0..=samples {
                let t = sample as f64 / samples as f64;
                let frequency = 10f64.powf(
                    f64::from(eq::FREQ_MIN.log10())
                        + t * (f64::from(eq::FREQ_MAX.log10()) - f64::from(eq::FREQ_MIN.log10())),
                );
                let gain_db = eq::magnitude_response_db(
                    f64::from(self.effective_sample_rate()),
                    &parameters,
                    frequency,
                );
                if sample == 0 {
                    path.move_to((px(geometry.left), py(geometry.y_at_gain(gain_db))));
                } else {
                    path.line_to((
                        px(geometry.left + t * (geometry.right - geometry.left)),
                        py(geometry.y_at_gain(gain_db)),
                    ));
                }
            }
            let mut fill = path.clone();
            fill.line_to((px(geometry.right), py(geometry.bottom)));
            fill.line_to((px(geometry.left), py(geometry.bottom)));
            fill.close_path();
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(150, 214, 190, 26),
                None,
                &fill,
            );
            scene.stroke(
                &Stroke::new(2.2),
                Affine::IDENTITY,
                EQ_CURVE_COLOR,
                None,
                &path,
            );
        }

        // Band nodes: the draggable handles. The grabbed one gets a halo.
        let nodes = geometry.band_nodes(&parameters);
        for (band, &(node_x, node_y)) in nodes.iter().enumerate() {
            let (red, green, blue) = EQ_BAND_COLORS[band];
            let grabbed = matches!(
                self.eq_dock_drag,
                Some(EqDockDrag { target: EqDockTarget::Band(grabbed), .. }) if grabbed as usize == band
            );
            let (halo_radius, halo_alpha, dot_radius) = if grabbed {
                (13.0, 0.32, 4.8)
            } else {
                (9.0, 0.17, 4.2)
            };
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(red, green, blue, (halo_alpha * 255.0) as u8),
                None,
                &Circle::new((px(node_x), py(node_y)), halo_radius),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(red, green, blue, 255),
                None,
                &Circle::new((px(node_x), py(node_y)), dot_radius),
            );
            scene.stroke(
                &Stroke::new(1.6),
                Affine::IDENTITY,
                Color::from_rgba8(24, 22, 38, 255),
                None,
                &Circle::new((px(node_x), py(node_y)), dot_radius),
            );
        }

        // HPF/LPF handles: cutoff is draggable; grabbing an inactive filter
        // switches it into circuit, and its rail shows the slope position.
        let hpf_enabled = parameters[eq::ID_HPF_ENABLED] >= 0.5;
        let lpf_enabled = parameters[eq::ID_LPF_ENABLED] >= 0.5;
        let hpf_frequency =
            eq::from_normalized_parameter(eq::ID_HPF_FREQ, parameters[eq::ID_HPF_FREQ])
                .unwrap_or(80.0);
        let lpf_frequency =
            eq::from_normalized_parameter(eq::ID_LPF_FREQ, parameters[eq::ID_LPF_FREQ])
                .unwrap_or(18_000.0);
        for (target, frequency, (red, green, blue), enabled) in [
            (
                EqDockTarget::HighPass,
                hpf_frequency,
                (209_u8, 122_u8, 240_u8),
                hpf_enabled,
            ),
            (
                EqDockTarget::LowPass,
                lpf_frequency,
                (244_u8, 195_u8, 107_u8),
                lpf_enabled,
            ),
        ] {
            let (node_x, node_y) = geometry.filter_node(frequency, enabled);
            let grabbed = matches!(
                self.eq_dock_drag,
                Some(EqDockDrag { target: grabbed_target, .. }) if grabbed_target == target
            );
            let (halo_radius, dot_radius) = if grabbed { (12.0, 4.8) } else { (9.0, 4.2) };
            let alpha = if enabled { 235_u8 } else { 95_u8 };
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(red, green, blue, 70),
                None,
                &Circle::new((px(node_x), py(node_y)), halo_radius),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(red, green, blue, alpha),
                None,
                &Circle::new((px(node_x), py(node_y)), dot_radius),
            );
            scene.stroke(
                &Stroke::new(1.6),
                Affine::IDENTITY,
                Color::from_rgba8(red, green, blue, alpha.min(160)),
                None,
                &Circle::new((px(node_x), py(node_y)), dot_radius),
            );
            if enabled {
                scene.stroke(
                    &Stroke::new(1.2),
                    Affine::IDENTITY,
                    Color::from_rgba8(red, green, blue, 70),
                    None,
                    &Line::new(
                        (px(node_x), py(geometry.top)),
                        (px(node_x), py(geometry.bottom)),
                    ),
                );
            }
        }
    }

    /// EQ dock wheel: scrolling over a band node (or the whole chart with
    /// a node nearby) adjusts that band's Q — bandwidth on the wheel, the
    /// way console EQs and Cubase's Type-I EQ do it. Over a filter handle
    /// the wheel nudges the cutoff instead.
    pub(in crate::ameui) fn on_eq_dock_scroll(&mut self, event: CanvasScrollEvent) -> bool {
        let track_id = self
            .selected_clip
            .get()
            .map(|(track_id, _)| track_id)
            .unwrap_or_else(|| self.piano_track.get());
        let tracks = self.tracks.get();
        let Some((plugin_index, parameters)) =
            eq_dock_parameters(self.core.as_ref(), &tracks, track_id)
        else {
            return false;
        };
        let Some((_, _, width, height)) = self.eq_dock_bounds else {
            return false;
        };
        let geometry = EqDockGeometry::local(f64::from(width), f64::from(height));
        let target = eq_dock_node_at(&geometry, &parameters, event.x, event.y)
            // No handle under the cursor: the wheel still means Q for the
            // nearest band, so the gesture never dies mid-mix.
            .unwrap_or_else(|| {
                let nodes = geometry.band_nodes(&parameters);
                let nearest = nodes
                    .iter()
                    .enumerate()
                    .min_by(
                        |(band, (node_x, node_y)), (other_band, (other_x, other_y))| {
                            let distance = (event.x - node_x).hypot(event.y - node_y)
                                - (event.x - other_x).hypot(event.y - other_y);
                            distance
                                .partial_cmp(&0.0)
                                .unwrap_or(std::cmp::Ordering::Equal)
                                .then_with(|| band.cmp(other_band))
                        },
                    )
                    .map(|(band, _)| band as u8)
                    .unwrap_or(0);
                EqDockTarget::Band(nearest)
            });
        let Some(core) = self.core.as_ref() else {
            return false;
        };
        // Negative delta scrolls up: sharper Q on wheel-up feels natural.
        match target {
            EqDockTarget::Band(band) => {
                let q_id = 2 + band as usize * 4 + 3;
                let current = eq::from_normalized_parameter(q_id, parameters[q_id]).unwrap_or(1.0);
                let factor = (1.0 - event.delta_y / 220.0).clamp(0.5, 2.0) as f32;
                let q = (current * factor).clamp(eq::Q_MIN, eq::Q_MAX);
                if let Some(normalized) = eq::to_normalized_parameter(q_id, q) {
                    let ok =
                        core.set_plugin_parameter(track_id, plugin_index, q_id as u32, normalized);
                    self.note_eq_parameter_result(ok);
                    if ok {
                        self.status.set(format!("EQ BAND {} Q {q:.2}", band + 1));
                    }
                }
                true
            }
            EqDockTarget::HighPass | EqDockTarget::LowPass => {
                let (freq_id, max) = if target == EqDockTarget::HighPass {
                    (eq::ID_HPF_FREQ, eq::HPF_FREQ_MAX)
                } else {
                    (eq::ID_LPF_FREQ, eq::FREQ_MAX)
                };
                let current =
                    eq::from_normalized_parameter(freq_id, parameters[freq_id]).unwrap_or(0.0);
                let factor = (1.0 - event.delta_y / 220.0).clamp(0.5, 2.0) as f32;
                let frequency = (current * factor).clamp(eq::FREQ_MIN, max);
                if let Some(normalized) = eq::to_normalized_parameter(freq_id, frequency) {
                    let ok = core.set_plugin_parameter(
                        track_id,
                        plugin_index,
                        freq_id as u32,
                        normalized,
                    );
                    self.note_eq_parameter_result(ok);
                }
                true
            }
        }
    }

    /// Continuous EQ gestures set parameters per event; surface a
    /// refusal once (deduped against the current feedback line)
    /// instead of spamming status on every Moved/scroll event.
    pub(in crate::ameui) fn note_eq_parameter_result(&self, ok: bool) {
        if !ok {
            let msg = "Plugin parameter FAILED";
            if self.transport_feedback.get().as_deref() != Some(msg) {
                self.set_transport_feedback(msg.to_owned());
            }
        }
    }

    /// Double-click reset: a band returns to its default frequency, unity
    /// gain and default Q; an HPF/LPF handle drops out of circuit.
    pub(in crate::ameui) fn reset_eq_dock_target(
        &mut self,
        track_id: u32,
        plugin_index: u32,
        target: EqDockTarget,
    ) {
        let Some(core) = self.core.as_ref() else {
            return;
        };
        let set =
            |core: &HirariCore, id: usize, raw: f32| match eq::to_normalized_parameter(id, raw) {
                Some(normalized) => {
                    core.set_plugin_parameter(track_id, plugin_index, id as u32, normalized)
                }
                None => true,
            };
        match target {
            EqDockTarget::Band(band) => {
                let base = 2 + band as usize * 4;
                let ok = set(core, base + 1, eq::default_parameter(base + 1))
                    && set(core, base + 2, 0.0)
                    && set(core, base + 3, eq::default_parameter(base + 3));
                self.note_eq_parameter_result(ok);
                if ok {
                    self.status.set(format!("EQ BAND {} RESET", band + 1));
                }
            }
            EqDockTarget::HighPass => {
                let ok = set(core, eq::ID_HPF_ENABLED, 0.0);
                self.note_eq_parameter_result(ok);
                if ok {
                    self.status.set("EQ HIGH CUT OFF".to_owned());
                }
            }
            EqDockTarget::LowPass => {
                let ok = set(core, eq::ID_LPF_ENABLED, 0.0);
                self.note_eq_parameter_result(ok);
                if ok {
                    self.status.set("EQ LOW CUT OFF".to_owned());
                }
            }
        }
        self.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
    }

    /// EQ dock gestures: grab a band node and drag it (x = frequency,
    /// y = gain); grab an HPF/LPF handle and drag its cutoff, which also
    /// switches an inactive filter into circuit.
    pub(in crate::ameui) fn on_eq_dock_pointer(&mut self, event: CanvasPointerEvent) -> bool {
        // Missing engine (init-failed run): the dock still paints its
        // nodes from the default parameters, so a press on a painted
        // node is an edit gesture — report it like a core parameter
        // refusal instead of dead-clicking silently. Other phases and
        // presses off a node stay quiet, and the flow below (and its
        // return values) is unchanged.
        if self.core.is_none() && event.phase == CanvasPointerPhase::Down {
            if let Some((_, _, width, height)) = self.eq_dock_bounds {
                let geometry = EqDockGeometry::local(f64::from(width), f64::from(height));
                if eq_dock_node_at(&geometry, &[0.0_f32; 20], event.x, event.y).is_some() {
                    self.note_eq_parameter_result(false);
                }
            }
        }
        let track_id = self
            .selected_clip
            .get()
            .map(|(track_id, _)| track_id)
            .unwrap_or_else(|| self.piano_track.get());
        let tracks = self.tracks.get();
        let Some((plugin_index, parameters)) =
            eq_dock_parameters(self.core.as_ref(), &tracks, track_id)
        else {
            return false;
        };
        // The drag surface is the last painted frame; if the canvas has not
        // painted yet there is nothing to hit-test.
        let Some((_, _, width, height)) = self.eq_dock_bounds else {
            return false;
        };
        let geometry = EqDockGeometry::local(f64::from(width), f64::from(height));
        let local_x = event.x;
        let local_y = event.y;
        match event.phase {
            CanvasPointerPhase::Enter | CanvasPointerPhase::Leave => false,
            CanvasPointerPhase::Down => {
                let Some(target) = eq_dock_node_at(&geometry, &parameters, local_x, local_y) else {
                    return false;
                };
                // Double-click resets: a band returns to its defaults, an
                // inactive-again filter drops out of circuit. Console EQs
                // and Cubase both use this, and it is the only way to undo
                // the grab-enables-a-filter gesture.
                if let Some((last_target, last_instant)) = self.eq_dock_click {
                    if last_target == target && last_instant.elapsed().as_millis() < 400 {
                        self.eq_dock_click = None;
                        self.reset_eq_dock_target(track_id, plugin_index, target);
                        return true;
                    }
                }
                self.eq_dock_click = Some((target, std::time::Instant::now()));
                // Grabbing an inactive HPF/LPF handle puts it into circuit.
                if let Some(core) = self.core.as_ref() {
                    let (enabled_id, _enabled) = match target {
                        EqDockTarget::HighPass if parameters[eq::ID_HPF_ENABLED] < 0.5 => {
                            (eq::ID_HPF_ENABLED, true)
                        }
                        EqDockTarget::LowPass if parameters[eq::ID_LPF_ENABLED] < 0.5 => {
                            (eq::ID_LPF_ENABLED, true)
                        }
                        _ => (usize::MAX, false),
                    };
                    if enabled_id != usize::MAX {
                        let ok = core.set_plugin_parameter(
                            track_id,
                            plugin_index,
                            enabled_id as u32,
                            1.0,
                        );
                        self.note_eq_parameter_result(ok);
                    }
                }
                self.eq_dock_drag = Some(EqDockDrag {
                    track_id,
                    plugin_index,
                    target,
                });
                true
            }
            CanvasPointerPhase::Moved => {
                let Some(drag) = self.eq_dock_drag else {
                    return false;
                };
                let Some(core) = self.core.as_ref() else {
                    return false;
                };
                // Band nodes track the pointer: x sets frequency, y sets
                // gain. Filters track frequency only.
                let frequency = geometry.freq_at_x(local_x);
                match drag.target {
                    EqDockTarget::Band(band) => {
                        let base = 2 + band as usize * 4;
                        let gain = geometry.gain_at_y(local_y);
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
                let Some(drag) = self.eq_dock_drag.take() else {
                    return false;
                };
                // The drag never invented values: it wrote engine parameters,
                // so a release just refreshes the layout mirror and reports
                // where the handle landed.
                if let Some(core) = self.core.as_ref() {
                    self.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                    if let Some((_, parameters)) =
                        eq_dock_parameters(Some(core), &self.tracks.get(), drag.track_id)
                    {
                        let (label, frequency, gain) = match drag.target {
                            EqDockTarget::Band(band) => {
                                let base = 2 + band as usize * 4;
                                (
                                    format!("BAND {}", band + 1),
                                    eq::from_normalized_parameter(base + 1, parameters[base + 1])
                                        .unwrap_or(0.0),
                                    eq::from_normalized_parameter(base + 2, parameters[base + 2])
                                        .unwrap_or(0.0),
                                )
                            }
                            EqDockTarget::HighPass => (
                                "HIGH CUT".to_owned(),
                                eq::from_normalized_parameter(
                                    eq::ID_HPF_FREQ,
                                    parameters[eq::ID_HPF_FREQ],
                                )
                                .unwrap_or(0.0),
                                0.0,
                            ),
                            EqDockTarget::LowPass => (
                                "LOW CUT".to_owned(),
                                eq::from_normalized_parameter(
                                    eq::ID_LPF_FREQ,
                                    parameters[eq::ID_LPF_FREQ],
                                )
                                .unwrap_or(0.0),
                                0.0,
                            ),
                        };
                        self.status.set(format!(
                            "EQ {label} {} Hz {gain:+.1} dB",
                            if frequency >= 1_000.0 {
                                format!("{:.1}k", frequency / 1_000.0)
                            } else {
                                format!("{frequency:.0}")
                            }
                        ));
                    }
                }
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn eq_dock_press_without_core_reports_instead_of_dead_clicking() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        // Engine-init-failed run mode: the dock canvas still receives
        // presses and paints its nodes from the default parameters, so
        // a press on a painted node must report on the same feedback
        // line a core parameter refusal uses.
        app.core = None;
        app.eq_dock_bounds = Some((0.0, 0.0, 320.0, 180.0));
        let geometry = EqDockGeometry::local(320.0, 180.0);
        let (node_x, node_y) = geometry.band_nodes(&[0.0_f32; 20])[0];
        assert_eq!(
            eq_dock_node_at(&geometry, &[0.0_f32; 20], node_x, node_y),
            Some(EqDockTarget::Band(0)),
            "band 0's painted center must be the hit target"
        );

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
                !app.on_eq_dock_pointer(pointer(phase, node_x, node_y)),
                "a {label} phase without a core must not be handled"
            );
            assert_eq!(
                app.transport_feedback.get(),
                None,
                "a {label} phase must stay quiet"
            );
            assert!(app.eq_dock_drag.is_none());
        }

        // A press off every painted node is not an EQ edit either.
        app.transport_feedback.set(None);
        assert!(!app.on_eq_dock_pointer(pointer(CanvasPointerPhase::Down, 4.0, 4.0)));
        assert_eq!(app.transport_feedback.get(), None);

        // A press on a painted node reports like a refusal and starts
        // no drag.
        assert!(!app.on_eq_dock_pointer(pointer(CanvasPointerPhase::Down, node_x, node_y)));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Plugin parameter FAILED")
        );
        assert!(
            app.eq_dock_drag.is_none(),
            "a press without a core must not start a drag"
        );
    }
}
