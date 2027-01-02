//! Ambient studio backdrop painted behind every workspace page: a deep
//! obsidian canvas with soft azure/violet light pools, a faint dot grid and
//! a vignette so translucent cards read as lifted hardware panels.
use crate::ameui::*;
use vello::kurbo::{Affine, Circle, Rect};
use vello::peniko::{Color, Fill, Gradient};

impl HirariAmeApp {
    pub(in crate::ameui) fn draw_studio_backdrop(
        &self,
        scene: &mut vello::Scene,
        bounds: CanvasBounds,
        _context: &CanvasContext,
    ) {
        let x0 = f64::from(bounds.x);
        let y0 = f64::from(bounds.y);
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        if width <= 1.0 || height <= 1.0 {
            return;
        }
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgb8(8, 10, 16),
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );
        // Azure light pool from the upper-left behind the workspace chrome.
        let azure = Gradient::new_radial(
            (x0 + width * 0.18, y0 + height * 0.04),
            (width * 0.95).max(240.0) as f32,
        )
        .with_stops([
            (0.0, Color::from_rgba8(46, 122, 255, 92)),
            (0.45, Color::from_rgba8(38, 86, 210, 36)),
            (1.0, Color::from_rgba8(8, 10, 16, 0)),
        ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &azure,
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );
        // Violet counter-light on the right edge, like monitor spill.
        let violet = Gradient::new_radial(
            (x0 + width * 0.96, y0 + height * 0.34),
            (width * 0.62).max(220.0) as f32,
        )
        .with_stops([
            (0.0, Color::from_rgba8(128, 88, 255, 64)),
            (0.5, Color::from_rgba8(92, 64, 210, 28)),
            (1.0, Color::from_rgba8(8, 10, 16, 0)),
        ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &violet,
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );
        // Cool teal floor glow near the bottom center.
        let teal = Gradient::new_radial(
            (x0 + width * 0.46, y0 + height * 1.02),
            (width * 0.58).max(200.0) as f32,
        )
        .with_stops([
            (0.0, Color::from_rgba8(18, 164, 190, 44)),
            (0.6, Color::from_rgba8(12, 96, 130, 12)),
            (1.0, Color::from_rgba8(8, 10, 16, 0)),
        ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &teal,
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );
        // Very quiet dot lattice: gives instrument surfaces a calibrated
        // studio-hardware feel without competing with content.
        let spacing = 32.0_f64;
        let dot = Color::from_rgba8(150, 180, 255, 22);
        let cols = ((width / spacing).floor() as usize).min(96);
        let rows = ((height / spacing).floor() as usize).min(64);
        for row in 0..rows {
            let y = y0 + spacing * 0.5 + row as f64 * spacing;
            for col in 0..cols {
                let x = x0 + spacing * 0.5 + col as f64 * spacing;
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    dot,
                    None,
                    &Circle::new((x, y), 0.85),
                );
            }
        }
        // Deepen the outer corners so the central workspace stays brightest.
        let vignette = Gradient::new_radial(
            (x0 + width * 0.5, y0 + height * 0.42),
            (width.max(height) * 0.78).max(320.0) as f32,
        )
        .with_stops([
            (0.0, Color::from_rgba8(0, 0, 0, 0)),
            (0.62, Color::from_rgba8(0, 0, 0, 0)),
            (1.0, Color::from_rgba8(0, 0, 0, 96)),
        ]);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &vignette,
            None,
            &Rect::new(x0, y0, x0 + width, y0 + height),
        );
    }
}

/// Paints a subtle studio gradient with ambient light pools behind a
/// workspace canvas (arrange timeline, piano roll) so large editing surfaces
/// read as calibrated instrument glass rather than flat black rectangles.
pub(in crate::ameui) fn paint_stage_backdrop(
    scene: &mut vello::Scene,
    x0: f64,
    y0: f64,
    width: f64,
    height: f64,
) {
    if width <= 1.0 || height <= 1.0 {
        return;
    }
    let base = Gradient::new_linear((x0, y0), (x0, y0 + height)).with_stops([
        (0.0, Color::from_rgba8(17, 22, 36, 255)),
        (0.5, Color::from_rgba8(10, 13, 23, 255)),
        (1.0, Color::from_rgba8(8, 10, 17, 255)),
    ]);
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        &base,
        None,
        &Rect::new(x0, y0, x0 + width, y0 + height),
    );
    let azure = Gradient::new_radial(
        (x0 + width * 0.16, y0 + height * 0.04),
        (width * 0.72).max(180.0) as f32,
    )
    .with_stops([
        (0.0, Color::from_rgba8(48, 120, 255, 40)),
        (0.55, Color::from_rgba8(40, 84, 210, 14)),
        (1.0, Color::from_rgba8(0, 0, 0, 0)),
    ]);
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        &azure,
        None,
        &Rect::new(x0, y0, x0 + width, y0 + height),
    );
    let violet = Gradient::new_radial(
        (x0 + width * 0.95, y0 + height * 0.2),
        (width * 0.55).max(160.0) as f32,
    )
    .with_stops([
        (0.0, Color::from_rgba8(118, 78, 240, 26)),
        (0.55, Color::from_rgba8(82, 58, 190, 10)),
        (1.0, Color::from_rgba8(0, 0, 0, 0)),
    ]);
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        &violet,
        None,
        &Rect::new(x0, y0, x0 + width, y0 + height),
    );
    let spacing = 28.0_f64;
    let dot = Color::from_rgba8(150, 180, 255, 12);
    let cols = ((width / spacing).floor() as usize).min(96);
    let rows = ((height / spacing).floor() as usize).min(64);
    for row in 0..rows {
        let y = y0 + spacing * 0.5 + row as f64 * spacing;
        for col in 0..cols {
            let x = x0 + spacing * 0.5 + col as f64 * spacing;
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                dot,
                None,
                &Circle::new((x, y), 0.75),
            );
        }
    }
}
