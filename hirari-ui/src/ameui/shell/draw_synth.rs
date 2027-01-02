//! SYNTH editor visualizer canvas: oscillator scope, filter response and
//! amplitude/filter envelope curves drawn from the live patch snapshot.
use crate::ameui::*;
use vello::kurbo::{Affine, BezPath, Line, Rect, RoundedRect, Stroke};
use vello::peniko::{Color, Fill};

fn synth_wave_sample(wave: u8, phase: f64) -> f64 {
    let p = phase - phase.floor();
    match wave {
        0 => 2.0 * p - 1.0,
        1 => {
            if p < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        2 => {
            if p < 0.25 {
                1.0
            } else {
                -1.0
            }
        }
        3 => 1.0 - 4.0 * (p - 0.5).abs(),
        4 => (p * std::f64::consts::TAU).sin(),
        _ => 0.0,
    }
}

fn synth_wave_name(wave: u8) -> &'static str {
    match wave {
        0 => "SAW",
        1 => "SQR",
        2 => "PUL",
        3 => "TRI",
        4 => "SIN",
        _ => "---",
    }
}

fn synth_wave_morph(position: f32, phase: f64) -> f64 {
    const SHAPES: [u8; 5] = [3, 4, 0, 1, 2];
    let pos = position.clamp(0.0, 1.0) * (SHAPES.len() - 1) as f32;
    let index = (pos.floor() as usize).min(SHAPES.len() - 1);
    let frac = f64::from(pos - index as f32);
    let first = synth_wave_sample(SHAPES[index], phase);
    let second = synth_wave_sample(SHAPES[(index + 1).min(SHAPES.len() - 1)], phase);
    first + (second - first) * frac
}

fn synth_panel(scene: &mut vello::Scene, x0: f64, y0: f64, x1: f64, y1: f64) {
    let panel = RoundedRect::new(x0, y0, x1, y1, 8.0);
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(14, 18, 27, 235),
        None,
        &panel,
    );
    scene.stroke(
        &Stroke::new(1.0),
        Affine::IDENTITY,
        Color::from_rgba8(52, 63, 86, 230),
        None,
        &panel,
    );
}

fn synth_grid(scene: &mut vello::Scene, x0: f64, y0: f64, x1: f64, y1: f64) {
    let stroke = Stroke::new(0.5);
    for step in 1..4 {
        let t = step as f64 / 4.0;
        let x = x0 + (x1 - x0) * t;
        let y = y0 + (y1 - y0) * t;
        scene.stroke(
            &stroke,
            Affine::IDENTITY,
            Color::from_rgba8(46, 56, 78, 110),
            None,
            &Line::new((x, y0), (x, y1)),
        );
        scene.stroke(
            &stroke,
            Affine::IDENTITY,
            Color::from_rgba8(46, 56, 78, 110),
            None,
            &Line::new((x0, y), (x1, y)),
        );
    }
}

fn synth_stroke_curve(
    scene: &mut vello::Scene,
    points: &[(f64, f64)],
    color: Color,
    width: f64,
) {
    if points.len() < 2 {
        return;
    }
    let mut path = BezPath::new();
    path.move_to(points[0]);
    for &point in &points[1..] {
        path.line_to(point);
    }
    scene.stroke(
        &Stroke::new(width * 3.0),
        Affine::IDENTITY,
        Color::from_rgba8(90, 170, 255, 28),
        None,
        &path,
    );
    scene.stroke(
        &Stroke::new(width),
        Affine::IDENTITY,
        color,
        None,
        &path,
    );
}

impl HirariAmeApp {
    pub(in crate::ameui) fn draw_synth_visual(
        &self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        context: &CanvasContext,
    ) {
        let ox = f64::from(bounds.x);
        let oy = f64::from(bounds.y);
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 80.0 || height <= 80.0 {
            return;
        }
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(9, 11, 16, 255),
            None,
            &Rect::new(ox, oy, ox + width, oy + height),
        );
        let pad = 8.0;
        let top_h = ((height - pad * 3.0) * 0.55).max(60.0);
        let wave_x0 = ox + pad;
        let wave_y0 = oy + pad;
        let wave_x1 = ox + pad + (width - pad * 3.0) * 0.44;
        let wave_y1 = wave_y0 + top_h;
        let filter_x0 = wave_x1 + pad;
        let filter_x1 = ox + width - pad;
        let env_x0 = wave_x0;
        let env_y0 = wave_y1 + pad;
        let env_x1 = filter_x1;
        let env_y1 = oy + height - pad;
        synth_panel(scene, wave_x0, wave_y0, wave_x1, wave_y1);
        synth_panel(scene, filter_x0, wave_y0, filter_x1, wave_y1);
        synth_panel(scene, env_x0, env_y0, env_x1, env_y1);
        synth_grid(
            scene,
            wave_x0 + 6.0,
            wave_y0 + 18.0,
            wave_x1 - 6.0,
            wave_y1 - 8.0,
        );
        synth_grid(
            scene,
            filter_x0 + 6.0,
            wave_y0 + 18.0,
            filter_x1 - 6.0,
            wave_y1 - 8.0,
        );
        synth_grid(
            scene,
            env_x0 + 6.0,
            env_y0 + 18.0,
            env_x1 - 6.0,
            env_y1 - 8.0,
        );

        let patch = self.synth_patch.get();
        let is_fm = self.synth_engine.get() == 4;
        let is_wave = self.synth_engine.get() == 5;
        let p = |id: usize| patch.get(id).copied().unwrap_or(0.0);
        let model = if is_fm {
            "FM"
        } else if is_wave {
            "WAVETABLE"
        } else {
            "ANALOG POLY"
        };
        context.draw_text_glyphs_in_rect(
            scene,
            &bounds,
            &format!("HIRARI SYNTH · {model}"),
            wave_x0 + 8.0,
            wave_y0 + 4.0,
            200.0,
            14.0,
            10.0,
            Color::from_rgba8(150, 198, 255, 235),
            None,
            CanvasTextVAlign::Center,
        );

        // Oscillator scope panel.
        let wave_mid = (wave_y0 + wave_y1) * 0.5 + 4.0;
        let wave_amp = (top_h - 34.0).max(12.0) * 0.5;
        let wave_left = wave_x0 + 12.0;
        let wave_right = wave_x1 - 12.0;
        let steps = 220;
        let mut scope = Vec::with_capacity(steps + 1);
        for index in 0..=steps {
            let t = index as f64 / steps as f64;
            let cycles = 2.0;
            let sample = if is_fm {
                let ratio = f64::from(p(6).max(0.25));
                let index_amount = f64::from(p(7));
                let carrier = (t * cycles * std::f64::consts::TAU
                    + index_amount * (t * cycles * ratio * std::f64::consts::TAU).sin())
                .sin();
                carrier * 0.9
            } else if is_wave {
                let position = p(25).clamp(0.0, 1.0);
                let detune = 2.0_f64.powf(f64::from(p(3)) / 1200.0);
                let mix = f64::from(p(2).clamp(0.0, 1.0));
                let w1 = synth_wave_morph(position, t * cycles);
                let w2 = synth_wave_morph(1.0 - position, t * cycles * detune);
                let sub = (t * cycles * 0.5 * std::f64::consts::TAU).sin() * f64::from(p(4));
                (w1 * (1.0 - mix) + w2 * mix + sub) * 0.62
            } else {
                let detune = 2.0_f64.powf(f64::from(p(3)) / 1200.0);
                let mix = f64::from(p(2).clamp(0.0, 1.0));
                let w1 = synth_wave_sample(p(0) as u8, t * cycles);
                let w2 = synth_wave_sample(p(1) as u8, t * cycles * detune);
                let sub =
                    (t * cycles * 0.5 * std::f64::consts::TAU).sin() * f64::from(p(4));
                let noise = ((index as u64).wrapping_mul(6364136223846793005) >> 40) as f64
                    / (1u64 << 24) as f64
                    * 2.0
                    - 1.0;
                (w1 * (1.0 - mix) + w2 * mix + sub + noise * f64::from(p(5))) * 0.62
            };
            let x = wave_left + (wave_right - wave_left) * t;
            let y = (wave_mid - sample.clamp(-1.2, 1.2) * wave_amp).clamp(wave_y0 + 18.0, wave_y1 - 8.0);
            scope.push((x, y));
        }
        let scope_color = if is_fm {
            Color::from_rgb8(255, 146, 224)
        } else if is_wave {
            Color::from_rgb8(176, 150, 255)
        } else {
            Color::from_rgb8(110, 196, 255)
        };
        synth_stroke_curve(scene, &scope, scope_color, 1.8);
        let osc_label = if is_fm {
            format!(
                "FM  RATIO {:.2}  INDEX {:.2}  SPREAD {:.0}%",
                p(6),
                p(7),
                p(22) * 100.0
            )
        } else if is_wave {
            format!(
                "WAVE MORPH  POS {:.0}%  LFO {:.0}%  MIX {:.0}%  DETUNE {:+.0}c",
                p(25) * 100.0,
                p(26) * 100.0,
                p(2) * 100.0,
                p(3)
            )
        } else {
            format!(
                "OSC A {} · OSC B {} · MIX {:.0}% · DETUNE {:+.0}c · SUB {:.0}%",
                synth_wave_name(p(0) as u8),
                synth_wave_name(p(1) as u8),
                p(2) * 100.0,
                p(3),
                p(4) * 100.0
            )
        };
        context.draw_text_glyphs_in_rect(
            scene,
            &bounds,
            &osc_label,
            wave_x0 + 10.0,
            wave_y1 - 16.0,
            (wave_x1 - wave_x0 - 20.0).max(40.0),
            12.0,
            9.5,
            Color::from_rgba8(162, 175, 200, 225),
            None,
            CanvasTextVAlign::Center,
        );

        // Filter response panel.
        context.draw_text_glyphs_in_rect(
            scene,
            &bounds,
            "FILTER · 2-POLE LOW-PASS",
            filter_x0 + 8.0,
            wave_y0 + 4.0,
            200.0,
            14.0,
            10.0,
            Color::from_rgba8(140, 230, 190, 235),
            None,
            CanvasTextVAlign::Center,
        );
        let cutoff = f64::from(p(15).clamp(30.0, 18_000.0)).max(20.0);
        let resonance = f64::from(p(16).clamp(0.0, 0.92));
        let q = 0.707 + resonance * 9.0;
        let response_left = filter_x0 + 12.0;
        let response_right = filter_x1 - 12.0;
        let response_top = wave_y0 + 22.0;
        let response_bottom = wave_y1 - 22.0;
        let mut curve = Vec::with_capacity(180);
        for index in 0..=180 {
            let t = index as f64 / 180.0;
            let freq = 20.0 * 1000.0_f64.powf(t);
            let r = freq / cutoff;
            let magnitude = 1.0
                / ((1.0 - r * r).powi(2) + (r / q).powi(2)).sqrt();
            let db = 20.0 * magnitude.max(1.0e-4).log10();
            let norm = ((db + 36.0) / 54.0).clamp(0.0, 1.0);
            let x = response_left + (response_right - response_left) * t;
            let y = response_bottom - norm * (response_bottom - response_top);
            curve.push((x, y));
        }
        synth_stroke_curve(scene, &curve, Color::from_rgb8(112, 234, 182), 1.8);
        let cutoff_t = ((cutoff / 20.0).log(1000.0)).clamp(0.0, 1.0);
        let marker_x = response_left + (response_right - response_left) * cutoff_t;
        scene.stroke(
            &Stroke::new(0.8),
            Affine::IDENTITY,
            Color::from_rgba8(255, 214, 120, 130),
            None,
            &Line::new((marker_x, response_top), (marker_x, response_bottom)),
        );
        let cutoff_label = if cutoff >= 1000.0 {
            format!("{:.2} kHz", cutoff / 1000.0)
        } else {
            format!("{:.0} Hz", cutoff)
        };
        context.draw_text_glyphs_in_rect(
            scene,
            &bounds,
            &format!(
                "CUTOFF {cutoff_label}  RES {:.0}%  ENV +{:.1} OCT  KEY {:.0}%",
                resonance * 100.0,
                p(17),
                p(18) * 100.0
            ),
            filter_x0 + 10.0,
            wave_y1 - 16.0,
            (filter_x1 - filter_x0 - 20.0).max(40.0),
            12.0,
            9.5,
            Color::from_rgba8(162, 190, 180, 225),
            None,
            CanvasTextVAlign::Center,
        );

        // Envelope panel: amp ADSR on the left, filter ADSR on the right.
        let env_mid = (env_x0 + env_x1) * 0.5;
        let amp_rect = (env_x0 + 8.0, env_y0 + 22.0, env_mid - 8.0, env_y1 - 10.0);
        let filter_rect = (env_mid + 8.0, env_y0 + 22.0, env_x1 - 8.0, env_y1 - 10.0);
        let draw_adsr = |scene: &mut vello::Scene,
                         rect: (f64, f64, f64, f64),
                         attack: f64,
                         decay: f64,
                         sustain: f64,
                         release: f64,
                         color: Color| {
            let (x0, y0, x1, y1) = rect;
            let (w, h) = ((x1 - x0).max(20.0), (y1 - y0).max(12.0));
            let total = (attack + decay + release + 0.35).max(0.01);
            let aw = (attack / total).max(0.04) * w;
            let dw = (decay / total).max(0.04) * w;
            let rw = (release / total).max(0.06) * w;
            let sw = (w - aw - dw - rw).max(0.0);
            let sustain_y = y1 - sustain.clamp(0.0, 1.0) * h;
            let points = [
                (x0, y1),
                (x0 + aw, y0),
                (x0 + aw + dw, sustain_y),
                (x0 + aw + dw + sw, sustain_y),
                (x0 + aw + dw + sw + rw, y1),
            ];
            let mut path = BezPath::new();
            path.move_to(points[0]);
            for &point in &points[1..] {
                path.line_to(point);
            }
            scene.stroke(
                &Stroke::new(4.5),
                Affine::IDENTITY,
                Color::from_rgba8(255, 190, 90, 30),
                None,
                &path,
            );
            scene.stroke(
                &Stroke::new(1.8),
                Affine::IDENTITY,
                color,
                None,
                &path,
            );
            for point in points {
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    color,
                    None,
                    &vello::kurbo::Circle::new(point, 2.2),
                );
            }
        };
        context.draw_text_glyphs_in_rect(
            scene,
            &bounds,
            &format!(
                "AMP ENV  A {:.3}s  D {:.2}s  S {:.2}  R {:.2}s",
                p(8),
                p(9),
                p(10),
                p(11)
            ),
            env_x0 + 10.0,
            env_y0 + 4.0,
            (env_mid - env_x0 - 12.0).max(40.0),
            14.0,
            10.0,
            Color::from_rgba8(255, 196, 120, 235),
            None,
            CanvasTextVAlign::Center,
        );
        context.draw_text_glyphs_in_rect(
            scene,
            &bounds,
            &format!(
                "FILTER ENV  A {:.3}s  D {:.2}s  S {:.2}  R {:.2}s",
                p(12),
                p(13),
                p(14),
                p(11)
            ),
            env_mid + 10.0,
            env_y0 + 4.0,
            (env_x1 - env_mid - 12.0).max(40.0),
            14.0,
            10.0,
            Color::from_rgba8(140, 220, 255, 235),
            None,
            CanvasTextVAlign::Center,
        );
        draw_adsr(
            scene,
            amp_rect,
            f64::from(p(8)),
            f64::from(p(9)),
            f64::from(p(10)),
            f64::from(p(11)),
            Color::from_rgb8(255, 190, 105),
        );
        draw_adsr(
            scene,
            filter_rect,
            f64::from(p(12)),
            f64::from(p(13)),
            f64::from(p(14)),
            f64::from(p(11)),
            Color::from_rgb8(130, 208, 255),
        );
    }
}
