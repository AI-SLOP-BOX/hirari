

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
