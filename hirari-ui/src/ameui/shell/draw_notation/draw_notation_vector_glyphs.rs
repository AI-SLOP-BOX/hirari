(|| {


    for (draw_index, tag) in enc.draw_tags.iter().enumerate() {
        if let Some(&run_index) = glyph_draws.get(&draw_index) {
            let run = &enc.resources.glyph_runs[run_index];
            // Batch 594: solid and linear/radial gradient
            // brushes paint glyph runs; other brush tags fail.
            let mut gradient_slot: Option<usize> = None;
            let mut solid: Option<(u32, u32, u32, u8)> = None;
            // Batch 595: image-brush paint (slot, cm matrix).
            let mut image_paint: Option<(usize, String)> = None;
            match tag.0 {
                0x44 => {
                    let word = draw_word(word_ix)?;
                    word_ix += 1;
                    solid = Some((
                        word & 0xFF,
                        (word >> 8) & 0xFF,
                        (word >> 16) & 0xFF,
                        ((word >> 24) & 0xFF) as u8,
                    ));
                }
                0x114 | 0x29C => {
                    let run_t = [
                        f64::from(run.transform.matrix[0]),
                        f64::from(run.transform.matrix[1]),
                        f64::from(run.transform.matrix[2]),
                        f64::from(run.transform.matrix[3]),
                        f64::from(run.transform.translation[0]),
                        f64::from(run.transform.translation[1]),
                    ];
                    let brush_t = run
                        .brush_transform
                        .map(|t| {
                            [
                                f64::from(t.matrix[0]),
                                f64::from(t.matrix[1]),
                                f64::from(t.matrix[2]),
                                f64::from(t.matrix[3]),
                                f64::from(t.translation[0]),
                                f64::from(t.translation[1]),
                            ]
                        })
                        .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                    let paint_transform = compose_transform(run_t, brush_t);
                    gradient_slot = Some(register_gradient_pattern(
                        enc,
                        tag.0,
                        word_ix,
                        paint_transform,
                        sx,
                        &to_page,
                        rect,
                        &mut patterns,
                    )?);
                    word_ix += if tag.0 == 0x114 { 5 } else { 7 };
                }
                0x28C => {
                    // Batch 595: image brush — register the
                    // image XObject and clip-paint glyphs with
                    // it (fill style only; Pad extend only).
                    let offset = word_ix;
                    let sample_alpha = draw_word(word_ix + 2)?;
                    word_ix += 3;
                    let x_extend = (sample_alpha >> 10) & 3;
                    let y_extend = (sample_alpha >> 8) & 3;
                    if x_extend != 0 || y_extend != 0 {
                        return Err(format!(
                            "vector export: glyph image extend modes {x_extend}/{y_extend} are unsupported"
                        ));
                    }
                    let image = enc
                        .resources
                        .patches
                        .iter()
                        .find_map(|patch| match patch {
                            Patch::Image {
                                draw_data_offset,
                                image,
                            } if *draw_data_offset == offset => Some(image.clone()),
                            _ => None,
                        })
                        .ok_or_else(|| "vector export: image patch not found".to_owned())?;
                    if image.format != vello::peniko::ImageFormat::Rgba8 {
                        return Err(format!(
                            "vector export: unsupported glyph image format {:?}",
                            image.format
                        ));
                    }
                    let (img_w, img_h) = (image.width as usize, image.height as usize);
                    let pixels = image.data.as_ref();
                    if pixels.len() < img_w * img_h * 4 {
                        return Err("vector export: glyph image data is truncated".to_owned());
                    }
                    let mut rgb = Vec::with_capacity(img_w * img_h * 3);
                    let mut alpha_plane = Vec::with_capacity(img_w * img_h);
                    let mut any_alpha = false;
                    for px in pixels[..img_w * img_h * 4].chunks_exact(4) {
                        rgb.extend_from_slice(&px[..3]);
                        alpha_plane.push(px[3]);
                        any_alpha |= px[3] < 255;
                    }
                    let smask = (image.alpha_type == vello::peniko::ImageAlphaType::Alpha
                        && any_alpha)
                        .then_some(alpha_plane);
                    // Vector assembly emits these streams under
                    // /FlateDecode, so compress here (the raster
                    // path compresses in its own writer).
                    let compress = |raw: Vec<u8>| -> Result<Vec<u8>, String> {
                        use std::io::Write as _;
                        let mut encoder = flate2::write::ZlibEncoder::new(
                            Vec::new(),
                            flate2::Compression::best(),
                        );
                        encoder
                            .write_all(&raw)
                            .and_then(|_| encoder.finish())
                            .map_err(|error| {
                                format!("vector export: image compression failed: {error}")
                            })
                    };
                    let rgb = compress(rgb)?;
                    let smask = smask.map(compress).transpose()?;
                    images.push((rgb, smask, image.width, image.height));
                    let slot = images.len();
                    let run_t = [
                        f64::from(run.transform.matrix[0]),
                        f64::from(run.transform.matrix[1]),
                        f64::from(run.transform.matrix[2]),
                        f64::from(run.transform.matrix[3]),
                        f64::from(run.transform.translation[0]),
                        f64::from(run.transform.translation[1]),
                    ];
                    let brush_t = run
                        .brush_transform
                        .map(|t| {
                            [
                                f64::from(t.matrix[0]),
                                f64::from(t.matrix[1]),
                                f64::from(t.matrix[2]),
                                f64::from(t.matrix[3]),
                                f64::from(t.translation[0]),
                                f64::from(t.translation[1]),
                            ]
                        })
                        .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                    let paint_transform = compose_transform(run_t, brush_t);
                    // PDF paints image row 0 at the unit square's
                    // top edge, so anchor the matrix at the brush
                    // bottom-left corner (verified via poppler).
                    let origin = to_page(paint_transform, (0.0, image.height as f64));
                    let x_corner =
                        to_page(paint_transform, (image.width as f64, image.height as f64));
                    let y_corner = to_page(paint_transform, (0.0, 0.0));
                    let cm = format!(
                        "{:.4} {:.4} {:.4} {:.4} {:.4} {:.4}",
                        x_corner.0 - origin.0,
                        x_corner.1 - origin.1,
                        y_corner.0 - origin.0,
                        y_corner.1 - origin.1,
                        origin.0,
                        origin.1
                    );
                    image_paint = Some((slot, cm));
                }
                other => {
                    return Err(format!(
                        "vector export: glyph runs with non-solid brushes are unsupported (tag {other:#x})"
                    ));
                }
            }
            let (r, g, b, a) = solid.unwrap_or((0, 0, 0, 255));
            let un = |c: u32| -> f64 {
                if a == 0 {
                    0.0
                } else if a == 255 {
                    c as f64 / 255.0
                } else {
                    ((c * 255) / u32::from(a)).min(255) as f64 / 255.0
                }
            };
            if solid.is_some() && a < 255 {
                let slot = *gs_cache.entry(a).or_insert_with(|| {
                    gs_alphas.push(a);
                    gs_alphas.len() - 1
                });
                content.push_str(&format!("/GS{} gs\n", slot + 1));
            }
            // Resolve-style transform/scale split (hinted
            // uniform-scale runs fold the scale into font_size).
            let mut run_transform = [
                f64::from(run.transform.matrix[0]),
                f64::from(run.transform.matrix[1]),
                f64::from(run.transform.matrix[2]),
                f64::from(run.transform.matrix[3]),
                f64::from(run.transform.translation[0]),
                f64::from(run.transform.translation[1]),
            ];
            let mut scale = 1.0f64;
            let mut font_size = f64::from(run.font_size);
            if run.hint
                && run.transform.matrix[0] == run.transform.matrix[3]
                && run.transform.matrix[1] == 0.0
                && run.transform.matrix[2] == 0.0
            {
                scale = f64::from(run.transform.matrix[0]);
                font_size *= scale;
                run_transform = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
            }
            let upem = {
                use skrifa::MetadataProvider as _;
                skrifa::FontRef::from_index(run.font.data.as_ref(), run.font.index)
                    .map(|font| {
                        f64::from(
                            font.metrics(
                                skrifa::instance::Size::unscaled(),
                                skrifa::instance::LocationRef::default(),
                            )
                            .units_per_em,
                        )
                    })
                    .unwrap_or(1000.0)
            };
            let outline_scale = font_size / upem;
            let glyph_transform = run.glyph_transform.map(|t| {
                [
                    f64::from(t.matrix[0]),
                    f64::from(t.matrix[1]),
                    f64::from(t.matrix[2]),
                    f64::from(t.matrix[3]),
                    f64::from(t.translation[0]),
                    f64::from(t.translation[1]),
                ]
            });
            let (stroke_style, even_odd) = match &run.style {
                vello::peniko::Style::Fill(fill) => (None, *fill == vello::peniko::Fill::EvenOdd),
                vello::peniko::Style::Stroke(stroke) => (Some(stroke.clone()), false),
            };
            if image_paint.is_some() && stroke_style.is_some() {
                return Err(
                    "vector export: image-brush glyph runs with stroke style are unsupported"
                        .to_owned(),
                );
            }
            if let Some(stroke_style) = &stroke_style {
                if let Some(slot) = gradient_slot {
                    content.push_str(&format!("/Pattern CS\n/GP{slot} SCN\n"));
                } else {
                    content.push_str(&format!("{:.4} {:.4} {:.4} RG\n", un(r), un(g), un(b)));
                }
                content.push_str(&format!(
                    "{:.2} w\n",
                    stroke_style.width * outline_scale * sx
                ));
            } else if let Some(slot) = gradient_slot {
                content.push_str(&format!("/Pattern cs\n/GP{slot} scn\n"));
            } else {
                content.push_str(&format!("{:.4} {:.4} {:.4} rg\n", un(r), un(g), un(b)));
            }
            for glyph in &enc.resources.glyphs[run.glyphs.clone()] {
                let segs = glyph_outline_segs(
                    run.font.data.as_ref(),
                    run.font.index,
                    glyph.id,
                    outline_scale,
                )?;
                if segs.is_empty() {
                    continue;
                }
                let flip = [
                    1.0,
                    0.0,
                    0.0,
                    -1.0,
                    f64::from(glyph.x) * scale,
                    f64::from(glyph.y) * scale,
                ];
                let mut transform = compose_transform(run_transform, flip);
                if let Some(gt) = glyph_transform {
                    transform = compose_transform(transform, gt);
                }
                // Batch 595: image brush clips each glyph and
                // paints the registered image through it.
                if image_paint.is_some() {
                    content.push_str("q\n");
                }
                emit_vector_path(&mut content, &segs, transform, &to_page);
                if let Some((slot, cm)) = &image_paint {
                    content.push_str("W n\n");
                    content.push_str(&format!("{cm} cm\n/Im{slot} Do\nQ\n"));
                } else {
                    content.push_str(if stroke_style.is_some() {
                        "S\n"
                    } else if even_odd {
                        "f*\n"
                    } else {
                        "f\n"
                    });
                }
            }
            continue;
        }
        match tag.0 {
            0x44 => {
                // COLOR fill/stroke.
                let word = draw_word(word_ix)?;
                word_ix += 1;
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let flags = path.style_flags;
                let stroke = flags & 0x8000_0000 != 0;
                let even_odd = flags & 0x4000_0000 != 0;
                let (r, g, b, a) = (
                    (word & 0xFF) as u32,
                    ((word >> 8) & 0xFF) as u32,
                    ((word >> 16) & 0xFF) as u32,
                    ((word >> 24) & 0xFF) as u8,
                );
                let un = |c: u32| -> f64 {
                    if a == 0 {
                        0.0
                    } else if a == 255 {
                        c as f64 / 255.0
                    } else {
                        ((c * 255) / u32::from(a)).min(255) as f64 / 255.0
                    }
                };
                if a < 255 {
                    let slot = *gs_cache.entry(a).or_insert_with(|| {
                        gs_alphas.push(a);
                        gs_alphas.len() - 1
                    });
                    content.push_str(&format!("/GS{} gs\n", slot + 1));
                }
                if stroke {
                    content.push_str(&format!("{:.4} {:.4} {:.4} RG\n", un(r), un(g), un(b)));
                    content.push_str(&format!("{:.2} w\n", path.line_width * sx));
                    let cap = match flags & 0x0C00_0000 {
                        0x0800_0000 => 1,
                        0x0400_0000 => 2,
                        _ => 0,
                    };
                    content.push_str(&format!("{cap} J\n"));
                    let join_bits = flags & 0x3000_0000;
                    let join = match join_bits {
                        0x1000_0000 => 0,
                        0x2000_0000 => 1,
                        _ => 2,
                    };
                    content.push_str(&format!("{join} j\n"));
                    if join_bits == 0x1000_0000 {
                        let miter = f16_bits_to_f64((flags & 0xFFFF) as u16);
                        content.push_str(&format!("{miter:.2} M\n"));
                    }
                } else {
                    content.push_str(&format!("{:.4} {:.4} {:.4} rg\n", un(r), un(g), un(b)));
                }
                emit_vector_path(&mut content, &path.segs, path.transform, &to_page);
                content.push_str(if stroke {
                    "S\n"
                } else if even_odd {
                    "f*\n"
                } else {
                    "f\n"
                });
            }
            0x28C => {
                // IMAGE fill over its rect path.
                let offset = word_ix;
                let width_height = draw_word(word_ix + 1)?;
                let _ = width_height;
                let sample_alpha = (draw_word(word_ix + 2)? & 0xFF) as u8;
                word_ix += 3;
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let (_patch_index, image) = enc
                    .resources
                    .patches
                    .iter()
                    .enumerate()
                    .find_map(|(i, patch)| match patch {
                        Patch::Image {
                            draw_data_offset,
                            image,
                        } if *draw_data_offset == offset => Some((i, image)),
                        _ => None,
                    })
                    .ok_or_else(|| "vector export: image patch not found".to_owned())?;
                // Image patches become traced outline paths
                // (even-odd fill) instead of raster images.
                let (color, loops) = trace_image_alpha(image, sample_alpha)?;
                if !loops.is_empty() {
                    content.push_str(&format!(
                        "{:.4} {:.4} {:.4} rg\n",
                        color.0, color.1, color.2
                    ));
                    for lp in &loops {
                        for (i, &(px, py)) in lp.iter().enumerate() {
                            let p = to_page(path.transform, (px, py));
                            content.push_str(&format!(
                                "{:.2} {:.2} {}\n",
                                p.0,
                                p.1,
                                if i == 0 { "m" } else { "l" }
                            ));
                        }
                        content.push_str("h\n");
                    }
                    content.push_str("f*\n");
                }
            }
            0x49 => {
                // BEGIN_CLIP: consumes the clip shape path.
                let blend = draw_word(word_ix)?;
                let alpha_bits = draw_word(word_ix + 1)?;
                word_ix += 2;
                if blend != 0x8003 {
                    return Err(format!(
                        "vector export: unsupported clip blend mode {blend:#x}"
                    ));
                }
                if f32::from_bits(alpha_bits) != 1.0 {
                    return Err("vector export: translucent clip is unsupported".to_owned());
                }
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                content.push_str("q\n");
                emit_vector_path(&mut content, &path.segs, path.transform, &to_page);
                content.push_str(if path.style_flags & 0x4000_0000 != 0 {
                    "W* n\n"
                } else {
                    "W n\n"
                });
            }
            0x21 => {
                // END_CLIP: consumes its dummy empty path.
                let _ = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                content.push_str("Q\n");
            }
            0x114 | 0x29C => {
                // Batch 586: linear/radial gradient fill/stroke
                // via an inline Type-2 Pattern (Repeat/Reflect
                // via extended stitching; see
                // register_gradient_pattern).
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let flags = path.style_flags;
                let stroke = flags & 0x8000_0000 != 0;
                let even_odd = flags & 0x4000_0000 != 0;
                let slot = register_gradient_pattern(
                    enc,
                    tag.0,
                    word_ix,
                    path.transform,
                    sx,
                    &to_page,
                    rect,
                    &mut patterns,
                )?;
                word_ix += if tag.0 == 0x114 { 5 } else { 7 };
                if stroke {
                    content.push_str(&format!("/Pattern CS\n/GP{slot} SCN\n"));
                    content.push_str(&format!("{:.2} w\n", path.line_width * sx));
                    let cap = match flags & 0x0C00_0000 {
                        0x0800_0000 => 1,
                        0x0400_0000 => 2,
                        _ => 0,
                    };
                    content.push_str(&format!("{cap} J\n"));
                    let join_bits = flags & 0x3000_0000;
                    let join = match join_bits {
                        0x1000_0000 => 0,
                        0x2000_0000 => 1,
                        _ => 2,
                    };
                    content.push_str(&format!("{join} j\n"));
                    if join_bits == 0x1000_0000 {
                        let miter = f16_bits_to_f64((flags & 0xFFFF) as u16);
                        content.push_str(&format!("{miter:.2} M\n"));
                    }
                } else {
                    content.push_str(&format!("/Pattern cs\n/GP{slot} scn\n"));
                }
                emit_vector_path(&mut content, &path.segs, path.transform, &to_page);
                content.push_str(if stroke {
                    "S\n"
                } else if even_odd {
                    "f*\n"
                } else {
                    "f\n"
                });
            }
            0x254 => {
                // Batch 591: sweep gradients have no native PDF
                // shading; approximate with angular wedge slices
                // (solid mid-angle colors). Repeat/Reflect
                // remainders cycle/mirror the ramp (below).
                let offset = word_ix;
                let f32word = |ix: usize| -> Result<f64, String> {
                    Ok(f64::from(f32::from_bits(draw_word(ix)?)))
                };
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let flags = path.style_flags;
                let stroke = flags & 0x8000_0000 != 0;
                let even_odd = flags & 0x4000_0000 != 0;
                let center = (f32word(word_ix + 1)?, f32word(word_ix + 2)?);
                let t0 = f32word(word_ix + 3)?;
                let t1 = f32word(word_ix + 4)?;
                word_ix += 5;
                let ramp = enc
                    .resources
                    .patches
                    .iter()
                    .find_map(|patch| match patch {
                        Patch::Ramp {
                            draw_data_offset,
                            stops,
                            extend,
                            ..
                        } if *draw_data_offset == offset => Some((stops.clone(), *extend)),
                        _ => None,
                    })
                    .ok_or_else(|| "vector export: gradient ramp patch not found".to_owned())?;
                let extend = ramp.1;
                if !matches!(
                    extend,
                    vello::peniko::Extend::Pad
                        | vello::peniko::Extend::Repeat
                        | vello::peniko::Extend::Reflect
                ) {
                    return Err(format!(
                        "vector export: unsupported gradient extend {:?}",
                        extend
                    ));
                }
                let stops = ramp_stop_colors(enc, ramp.0);
                if stops.is_empty() {
                    return Err("vector export: gradient ramp has no stops".to_owned());
                }
                let span = t1 - t0;
                if span.is_finite() && span != 0.0 {
                    // Coverage radius from the path's own points.
                    let mut radius = 1.0f64;
                    let mut visit = |x: f64, y: f64, radius: &mut f64| {
                        let d = ((x - center.0).powi(2) + (y - center.1).powi(2)).sqrt();
                        if d > *radius {
                            *radius = d;
                        }
                    };
                    for seg in &path.segs {
                        match *seg {
                            VectorSeg::Move(x, y) | VectorSeg::Line(x, y) => {
                                visit(x, y, &mut radius)
                            }
                            VectorSeg::Quad(x1, y1, x2, y2) => {
                                visit(x1, y1, &mut radius);
                                visit(x2, y2, &mut radius);
                            }
                            VectorSeg::Cubic(x1, y1, x2, y2, x3, y3) => {
                                visit(x1, y1, &mut radius);
                                visit(x2, y2, &mut radius);
                                visit(x3, y3, &mut radius);
                            }
                            VectorSeg::Close => {}
                        }
                    }
                    let radius = radius * 1.05 + 1.0;
                    let wedges = ((span.abs() * 72.0).ceil() as i32).clamp(8, 360) as usize;
                    let sector = |content: &mut String, a0: f64, a1: f64| {
                        let mut segs = vec![VectorSeg::Move(center.0, center.1)];
                        for step in 0..=2 {
                            let angle =
                                (a0 + (a1 - a0) * (step as f64 / 2.0)) * std::f64::consts::TAU;
                            segs.push(VectorSeg::Line(
                                center.0 + radius * angle.cos(),
                                center.1 + radius * angle.sin(),
                            ));
                        }
                        segs.push(VectorSeg::Close);
                        emit_vector_path(content, &segs, path.transform, &to_page);
                    };
                    let mut paint_wedge =
                        |content: &mut String, a0: f64, a1: f64, color: [f64; 3]| {
                            content.push_str("q\n");
                            sector(content, a0, a1);
                            content.push_str("W n\n");
                            if stroke {
                                content.push_str(&format!(
                                    "{:.4} {:.4} {:.4} RG\n",
                                    color[0], color[1], color[2]
                                ));
                                content.push_str(&format!("{:.2} w\n", path.line_width * sx));
                                let cap = match flags & 0x0C00_0000 {
                                    0x0800_0000 => 1,
                                    0x0400_0000 => 2,
                                    _ => 0,
                                };
                                content.push_str(&format!("{cap} J\n"));
                                let join_bits = flags & 0x3000_0000;
                                let join = match join_bits {
                                    0x1000_0000 => 0,
                                    0x2000_0000 => 1,
                                    _ => 2,
                                };
                                content.push_str(&format!("{join} j\n"));
                                if join_bits == 0x1000_0000 {
                                    let miter = f16_bits_to_f64((flags & 0xFFFF) as u16);
                                    content.push_str(&format!("{miter:.2} M\n"));
                                }
                            } else {
                                content.push_str(&format!(
                                    "{:.4} {:.4} {:.4} rg\n",
                                    color[0], color[1], color[2]
                                ));
                            }
                            emit_vector_path(content, &path.segs, path.transform, &to_page);
                            content.push_str(if stroke {
                                "S\n"
                            } else if even_odd {
                                "f*\n"
                            } else {
                                "f\n"
                            });
                            content.push_str("Q\n");
                        };
                    for index in 0..wedges {
                        let f0 = index as f64 / wedges as f64;
                        let f1 = (index + 1) as f64 / wedges as f64;
                        let mid = (f0 + f1) / 2.0;
                        paint_wedge(
                            &mut content,
                            t0 + span * f0,
                            t0 + span * f1,
                            ramp_color_at(&stops, mid),
                        );
                    }
                    // Remainder past the sweep end (the rest of
                    // the one-turn window from `t0`): Pad takes
                    // the end color; Repeat/Reflect subdivide it
                    // at the main wedges' angular step, sampling
                    // `u = (angle - t0) / span` at each mid-angle
                    // through `fract(u)` / the triangle-wave
                    // mirror `1 - |1 - 2 * fract(u / 2)|`. Spans
                    // of a full turn or more leave no remainder
                    // (the wedge loop above covers the turn).
                    if span.abs() < 1.0 {
                        let remainder_end = if span > 0.0 { t0 + 1.0 } else { t0 - 1.0 };
                        match extend {
                            vello::peniko::Extend::Pad => {
                                paint_wedge(
                                    &mut content,
                                    t1,
                                    remainder_end,
                                    ramp_color_at(&stops, 1.0),
                                );
                            }
                            vello::peniko::Extend::Repeat | vello::peniko::Extend::Reflect => {
                                let step = span.abs() / wedges as f64;
                                let remainder_wedges =
                                    (((remainder_end - t1).abs() / step).ceil() as i32)
                                        .clamp(1, 360) as usize;
                                for index in 0..remainder_wedges {
                                    let f0 = index as f64 / remainder_wedges as f64;
                                    let f1 = (index + 1) as f64 / remainder_wedges as f64;
                                    let a0 = t1 + (remainder_end - t1) * f0;
                                    let a1 = t1 + (remainder_end - t1) * f1;
                                    let u = ((a0 + a1) / 2.0 - t0) / span;
                                    let mapped = if extend == vello::peniko::Extend::Repeat {
                                        u.fract()
                                    } else {
                                        1.0 - (1.0 - 2.0 * (u / 2.0).fract()).abs()
                                    };
                                    paint_wedge(
                                        &mut content,
                                        a0,
                                        a1,
                                        ramp_color_at(&stops, mapped),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            0x2D4 => {
                // Batch 592: blurred rounded rect approximated
                // by concentric rounded-rect layers whose
                // alphas stack to the Gaussian coverage falloff
                // (0.4-sigma steps out to 3 sigma, then solid).
                let color_word = draw_word(word_ix)?;
                let f32word = |ix: usize| -> Result<f64, String> {
                    Ok(f64::from(f32::from_bits(draw_word(ix)?)))
                };
                let width = f32word(word_ix + 1)?;
                let height = f32word(word_ix + 2)?;
                let radius = f32word(word_ix + 3)?;
                let std_dev = f32word(word_ix + 4)?;
                word_ix += 5;
                let path = paths
                    .get(path_ix)
                    .ok_or_else(|| "vector export: path/draw mismatch".to_owned())?;
                path_ix += 1;
                let (r, g, b, a) = (
                    (color_word & 0xFF) as u32,
                    ((color_word >> 8) & 0xFF) as u32,
                    ((color_word >> 16) & 0xFF) as u32,
                    ((color_word >> 24) & 0xFF) as u8,
                );
                let un = |c: u32| -> f64 {
                    if a == 0 {
                        0.0
                    } else if a == 255 {
                        c as f64 / 255.0
                    } else {
                        ((c * 255) / u32::from(a)).min(255) as f64 / 255.0
                    }
                };
                let mut layers: Vec<(f64, f64)> = Vec::new();
                if std_dev > 0.0 && std_dev.is_finite() {
                    let step = std_dev * 0.4;
                    let rings = ((3.0 * std_dev) / step).ceil() as usize;
                    let mut alphas = vec![0.0f64; rings];
                    // Suffix products from the outside in:
                    // P_i = 1 - A(e_i), a_i = 1 - P_i / P_{i+1}.
                    let mut suffix = 1.0f64;
                    for index in (1..=rings).rev() {
                        let e = index as f64 * step;
                        let target =
                            0.5 * (1.0 - erf_approx(e / (std_dev * std::f64::consts::SQRT_2)));
                        let p_i = 1.0 - target;
                        alphas[index - 1] = (1.0 - p_i / suffix).clamp(0.0, 1.0);
                        suffix = p_i;
                    }
                    for index in (1..=rings).rev() {
                        layers.push((index as f64 * step, alphas[index - 1]));
                    }
                }
                layers.push((0.0, 1.0));
                content.push_str("q\n");
                for (expansion, layer_alpha) in layers {
                    let total_alpha = (f64::from(a) * layer_alpha).round().clamp(0.0, 255.0) as u8;
                    if total_alpha == 0 {
                        continue;
                    }
                    if total_alpha < 255 {
                        let slot = *gs_cache.entry(total_alpha).or_insert_with(|| {
                            gs_alphas.push(total_alpha);
                            gs_alphas.len() - 1
                        });
                        content.push_str(&format!("/GS{} gs\n", slot + 1));
                    }
                    content.push_str(&format!("{:.4} {:.4} {:.4} rg\n", un(r), un(g), un(b)));
                    let segs = rounded_rect_segs(
                        width / 2.0 + expansion,
                        height / 2.0 + expansion,
                        radius + expansion,
                    );
                    emit_vector_path(&mut content, &segs, path.transform, &to_page);
                    content.push_str("f\n");
                }
                content.push_str("Q\n");
            }
            other => {
                return Err(format!("vector export: unknown draw tag {other:#x}"));
            }
        }
    }
    include!("draw_notation_vector_page_decode.rs")

})()
