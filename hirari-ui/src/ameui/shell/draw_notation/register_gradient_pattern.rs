

/// Registers one linear/radial gradient draw as an inline
/// Type-2 Pattern and returns its 1-based slot (batch 594:
/// shared by path fills and glyph-run brushes). `word_ix` is
/// the draw-data offset of the gradient's first word (the
/// ramp patch key); `transform` maps gradient space into the
/// scene space `to_page` expects; `rect` is the page slot
/// `(x, y_bottom, w, h)` in PDF points.
///
/// Repeat/Reflect extend: the shading axis (linear) or
/// circles (radial) are extrapolated over `rect` and the
/// stitching function repeats/mirrors the ramp per period
/// (`extended_gradient_stops`), so paint emission is
/// unchanged. Declared limits: radial extrapolation stays
/// within where the interpolated radius is non-negative
/// (coverage clamps there, as Pad does at the ramp ends);
/// period/stop caps in `extended_gradient_stops` fail
/// loudly; degenerate axis/circle pairs fall back to the
/// single-period form.
#[allow(clippy::too_many_arguments)]
fn register_gradient_pattern(
    enc: &vello::low_level::vello_encoding::Encoding,
    tag: u32,
    word_ix: usize,
    transform: [f64; 6],
    sx: f64,
    to_page: &dyn Fn([f64; 6], (f64, f64)) -> (f64, f64),
    rect: (f64, f64, f64, f64),
    patterns: &mut Vec<String>,
) -> Result<usize, String> {
    let f32word = |ix: usize| -> Result<f64, String> {
        enc.draw_data
            .get(ix)
            .map(|word| f64::from(f32::from_bits(*word)))
            .ok_or_else(|| "vector export: truncated draw data".to_owned())
    };
    let is_linear = tag == 0x114;
    let p0 = to_page(transform, (f32word(word_ix + 1)?, f32word(word_ix + 2)?));
    let p1 = to_page(transform, (f32word(word_ix + 3)?, f32word(word_ix + 4)?));
    let (r0_page, r1_page) = if is_linear {
        (0.0, 0.0)
    } else {
        (
            (f32word(word_ix + 5)? * sx).abs(),
            (f32word(word_ix + 6)? * sx).abs(),
        )
    };
    let ramp = enc
        .resources
        .patches
        .iter()
        .find_map(|patch| match patch {
            vello::low_level::vello_encoding::Patch::Ramp {
                draw_data_offset,
                stops,
                extend,
                ..
            } if *draw_data_offset == word_ix => Some((stops.clone(), *extend)),
            _ => None,
        })
        .ok_or_else(|| "vector export: gradient ramp patch not found".to_owned())?;
    let stops = ramp_stop_colors(enc, ramp.0);
    if stops.is_empty() {
        return Err("vector export: gradient ramp has no stops".to_owned());
    }
    let (rect_x, rect_y, rect_w, rect_h) = rect;
    let shading_type = if is_linear { 2 } else { 3 };
    let single_coords = if is_linear {
        format!("{:.2} {:.2} {:.2} {:.2}", p0.0, p0.1, p1.0, p1.1)
    } else {
        format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
            p0.0, p0.1, r0_page, p1.0, p1.1, r1_page
        )
    };
    match ramp.1 {
        vello::peniko::Extend::Pad => {
            patterns.push(gradient_pattern_dict(shading_type, &single_coords, &stops));
        }
        vello::peniko::Extend::Repeat | vello::peniko::Extend::Reflect => {
            let extend = ramp.1;
            if is_linear {
                let d = (p1.0 - p0.0, p1.1 - p0.1);
                let len2 = d.0 * d.0 + d.1 * d.1;
                if len2 <= 1.0e-12 {
                    let ext_stops = extended_gradient_stops(&stops, extend, 0.0, 1.0)?;
                    patterns.push(gradient_pattern_dict(2, &single_coords, &ext_stops));
                } else {
                    let corners = [
                        (rect_x, rect_y),
                        (rect_x + rect_w, rect_y),
                        (rect_x, rect_y + rect_h),
                        (rect_x + rect_w, rect_y + rect_h),
                    ];
                    let mut t_min = f64::INFINITY;
                    let mut t_max = f64::NEG_INFINITY;
                    for &(x, y) in &corners {
                        let t = ((x - p0.0) * d.0 + (y - p0.1) * d.1) / len2;
                        t_min = t_min.min(t);
                        t_max = t_max.max(t);
                    }
                    let t0 = t_min.floor() - 1.0;
                    let t1 = t_max.ceil() + 1.0;
                    let ext_stops = extended_gradient_stops(&stops, extend, t0, t1)?;
                    let a0 = (p0.0 + t0 * d.0, p0.1 + t0 * d.1);
                    let a1 = (p0.0 + t1 * d.0, p0.1 + t1 * d.1);
                    let coords = format!("{:.2} {:.2} {:.2} {:.2}", a0.0, a0.1, a1.0, a1.1);
                    patterns.push(gradient_pattern_dict(2, &coords, &ext_stops));
                }
            } else {
                let dc = (p1.0 - p0.0, p1.1 - p0.1);
                let dr = r1_page - r0_page;
                if dc.0 * dc.0 + dc.1 * dc.1 <= 1.0e-12 && dr.abs() <= 1.0e-12 {
                    let ext_stops = extended_gradient_stops(&stops, extend, 0.0, 1.0)?;
                    patterns.push(gradient_pattern_dict(3, &single_coords, &ext_stops));
                } else {
                    let mut t_min = f64::INFINITY;
                    let mut t_max = f64::NEG_INFINITY;
                    let mut seen = false;
                    let mut samples: Vec<(f64, f64)> = vec![p0, p1];
                    for i in 0..=8 {
                        for j in 0..=8 {
                            samples.push((
                                rect_x + rect_w * f64::from(i) / 8.0,
                                rect_y + rect_h * f64::from(j) / 8.0,
                            ));
                        }
                    }
                    for &(x, y) in &samples {
                        for t in radial_gradient_ts((x, y), p0, dc, r0_page, dr) {
                            seen = true;
                            t_min = t_min.min(t);
                            t_max = t_max.max(t);
                        }
                    }
                    if !seen {
                        let ext_stops = extended_gradient_stops(&stops, extend, 0.0, 1.0)?;
                        patterns.push(gradient_pattern_dict(3, &single_coords, &ext_stops));
                    } else {
                        let mut t0 = t_min.floor() - 1.0;
                        let mut t1 = t_max.ceil() + 1.0;
                        if dr > 0.0 {
                            t0 = t0.max(-r0_page / dr);
                        } else if dr < 0.0 {
                            t1 = t1.min(-r0_page / dr);
                        }
                        if !(t1 > t0) || t0 > t_min || t1 < t_max {
                            return Err("vector export: unsupported radial gradient extend range"
                                .to_owned());
                        }
                        let ext_stops = extended_gradient_stops(&stops, extend, t0, t1)?;
                        let ca = (p0.0 + t0 * dc.0, p0.1 + t0 * dc.1);
                        let cb = (p0.0 + t1 * dc.0, p0.1 + t1 * dc.1);
                        let ra = (r0_page + t0 * dr).max(0.0);
                        let rb = (r0_page + t1 * dr).max(0.0);
                        let coords = format!(
                            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                            ca.0, ca.1, ra, cb.0, cb.1, rb
                        );
                        patterns.push(gradient_pattern_dict(3, &coords, &ext_stops));
                    }
                }
            }
        }
        other => {
            return Err(format!(
                "vector export: unsupported gradient extend {other:?}"
            ));
        }
    }
    Ok(patterns.len())
}

fn score_pdf_vector_bytes(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
) -> Result<Vec<u8>, String> {
    score_pdf_vector_bytes_paper(
        scene,
        canvas_w,
        canvas_h,
        (NOTATION_PDF_PAGE_WIDTH_PT, NOTATION_PDF_PAGE_HEIGHT_PT),
    )
}

fn score_pdf_vector_bytes_paper(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
    paper: (u32, u32),
) -> Result<Vec<u8>, String> {
    score_pdf_vector_bytes_paper_with_title(scene, canvas_w, canvas_h, paper, "Hirari score")
}

fn score_pdf_vector_bytes_paper_with_title(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
    paper: (u32, u32),
    title: &str,
) -> Result<Vec<u8>, String> {
    score_pdf_vector_bytes_paper_with_publication(scene, canvas_w, canvas_h, paper, title, "", "")
}

fn score_pdf_vector_bytes_paper_with_publication(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
    paper: (u32, u32),
    title: &str,
    subtitle: &str,
    composer: &str,
) -> Result<Vec<u8>, String> {
    Ok(assemble_vector_pdf_pages_with_publication(
        &[vec![decode_vector_page(scene, canvas_w, canvas_h, paper)?]],
        paper,
        title,
        subtitle,
        composer,
    ))
}

fn score_pdf_vector_bytes_multi(
    scenes: &[vello::Scene],
    canvas_w: f64,
    canvas_h: f64,
) -> Result<Vec<u8>, String> {
    score_pdf_vector_bytes_multi_paper(
        scenes,
        canvas_w,
        canvas_h,
        (NOTATION_PDF_PAGE_WIDTH_PT, NOTATION_PDF_PAGE_HEIGHT_PT),
    )
}

fn score_pdf_vector_bytes_multi_paper(
    scenes: &[vello::Scene],
    canvas_w: f64,
    canvas_h: f64,
    paper: (u32, u32),
) -> Result<Vec<u8>, String> {
    if scenes.is_empty() {
        return Err("vector export: needs at least one page".to_owned());
    }
    let mut pages: Vec<VectorPageContent> = Vec::with_capacity(scenes.len());
    for scene in scenes {
        pages.push(decode_vector_page(scene, canvas_w, canvas_h, paper)?);
    }
    Ok(assemble_vector_pdf(&pages, paper))
}

fn decode_vector_page(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
    paper: (u32, u32),
) -> Result<VectorPageContent, String> {
    decode_vector_page_rect(
        scene,
        canvas_w,
        canvas_h,
        (
            36.0,
            36.0,
            f64::from(paper.0) - 72.0,
            f64::from(paper.1) - 72.0,
        ),
        f64::from(paper.1),
    )
}

/// Decodes one scene into a page region `(x, y_bottom, w, h)`
/// in PDF points (batch 548 system slots; the single-page
/// wrapper above passes the full margin box).
fn decode_vector_page_rect(
    scene: &vello::Scene,
    canvas_w: f64,
    canvas_h: f64,
    rect: (f64, f64, f64, f64),
    page_h: f64,
) -> Result<VectorPageContent, String> {

    use std::collections::HashMap;
    use vello::low_level::vello_encoding::Patch;

    let enc = scene.encoding();
    let paths = decode_vector_paths(scene)?;
    if canvas_w <= 0.0 || canvas_h <= 0.0 || !canvas_w.is_finite() || !canvas_h.is_finite() {
        return Err("vector export: bad canvas size".to_owned());
    }
    let (rect_x, rect_y_bottom, rect_w, rect_h) = rect;
    let sx = (rect_w / canvas_w).min(rect_h / canvas_h);
    let disp_w = canvas_w * sx;
    let disp_h = canvas_h * sx;
    let origin_x = rect_x + (rect_w - disp_w) / 2.0;
    let origin_top = (page_h - (rect_y_bottom + rect_h)) + (rect_h - disp_h) / 2.0;
    let to_page = |t: [f64; 6], p: (f64, f64)| {
        let dx = t[0] * p.0 + t[2] * p.1 + t[4];
        let dy = t[1] * p.0 + t[3] * p.1 + t[5];
        (origin_x + dx * sx, page_h - origin_top - dy * sx)
    };

    let mut content = String::new();
    // Per image slot: (rgb stream, smask stream, width, height).
    let mut images: Vec<(Vec<u8>, Option<Vec<u8>>, u32, u32)> = Vec::new();
    let mut gs_alphas: Vec<u8> = Vec::new();
    let mut patterns: Vec<String> = Vec::new();
    let mut gs_cache: HashMap<u8, usize> = HashMap::new();
    let mut word_ix = 0usize;
    let mut path_ix = 0usize;
    let draw_word = |ix: usize| -> Result<u32, String> {
        enc.draw_data
            .get(ix)
            .copied()
            .ok_or_else(|| "vector export: truncated draw data".to_owned())
    };

    // Batch 593: glyph-backed draw indices (run stream offsets
    // mark the brush draw each run inserts; those draws carry
    // no path in the unresolved stream).
    let mut glyph_draws: HashMap<usize, usize> = HashMap::new();
    for (run_index, run) in enc.resources.glyph_runs.iter().enumerate() {
        glyph_draws.insert(run.stream_offsets.draw_tags, run_index);
    }
    include!("draw_notation_vector_glyphs.rs")
}

fn assemble_vector_pdf(pages: &[VectorPageContent], paper: (u32, u32)) -> Vec<u8> {
    assemble_vector_pdf_pages(
        &pages
            .iter()
            .map(|page| vec![page.clone()])
            .collect::<Vec<_>>(),
        paper,
    )
}

/// Multi-system assembly (batch 548): each page stacks several
/// decoded systems; per-system content is concatenated with
/// image/ExtGState names rebased onto the page namespace.
fn assemble_vector_pdf_pages(pages: &[Vec<VectorPageContent>], paper: (u32, u32)) -> Vec<u8> {
    assemble_vector_pdf_pages_with_title(pages, paper, "Hirari score")
}

fn assemble_vector_pdf_pages_with_title(
    pages: &[Vec<VectorPageContent>],
    paper: (u32, u32),
    title: &str,
) -> Vec<u8> {
    assemble_vector_pdf_pages_with_publication(pages, paper, title, "", "")
}

fn assemble_vector_pdf_pages_with_publication(
    pages: &[Vec<VectorPageContent>],
    paper: (u32, u32),
    title: &str,
    subtitle: &str,
    composer: &str,
) -> Vec<u8> {
    let (page_w_pt, page_h_pt) = paper;
    // Object layout: 1 catalog, 2 pages, then per page (page,
    // content, image (+smask) objects, ExtGState), info last.
    struct PageLayout {
        page_id: usize,
        content_id: usize,
        image_ids: Vec<(usize, Option<usize>)>,
        gs_ids: Vec<usize>,
    }
    let mut layouts: Vec<PageLayout> = Vec::with_capacity(pages.len());
    let mut next_id = 3usize;
    for page in pages {
        let page_id = next_id;
        next_id += 1;
        let content_id = next_id;
        next_id += 1;
        let mut image_ids: Vec<(usize, Option<usize>)> = Vec::new();
        for system in page {
            for (_, smask, _, _) in &system.images {
                let id = next_id;
                next_id += 1;
                let smask_id = if smask.is_some() {
                    let s = next_id;
                    next_id += 1;
                    Some(s)
                } else {
                    None
                };
                image_ids.push((id, smask_id));
            }
        }
        let mut gs_ids: Vec<usize> = Vec::new();
        for system in page {
            for _ in &system.gs_alphas {
                gs_ids.push(next_id);
                next_id += 1;
            }
        }
        layouts.push(PageLayout {
            page_id,
            content_id,
            image_ids,
            gs_ids,
        });
    }
    let font_id = next_id;
    let info_id = next_id + 1;
    let kids = layouts
        .iter()
        .map(|layout| format!("{} 0 R", layout.page_id))
        .collect::<Vec<_>>()
        .join(" ");

    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>\n".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>\n", pages.len()).into_bytes(),
    ];
    for (page_index, (page, layout)) in pages.iter().zip(&layouts).enumerate() {
        let xobject_dict = layout
            .image_ids
            .iter()
            .enumerate()
            .map(|(i, (id, _))| format!("/Im{} {id} 0 R", i + 1))
            .collect::<Vec<_>>()
            .join(" ");
        let mut resources = String::from("<< ");
        if !xobject_dict.is_empty() {
            resources.push_str(&format!("/XObject << {xobject_dict} >> "));
        }
        if !layout.gs_ids.is_empty() {
            let gs_dict = layout
                .gs_ids
                .iter()
                .enumerate()
                .map(|(i, id)| format!("/GS{} {id} 0 R", i + 1))
                .collect::<Vec<_>>()
                .join(" ");
            resources.push_str(&format!("/ExtGState << {gs_dict} >> "));
        }
        // Batch 586: inline gradient patterns, numbered across
        // the page's systems in order (content rebasing below).
        {
            let mut pattern_dict = String::new();
            let mut pattern_slot = 0usize;
            for system in page {
                for pattern in &system.patterns {
                    pattern_slot += 1;
                    pattern_dict.push_str(&format!("/GP{pattern_slot} {pattern} "));
                }
            }
            if pattern_slot > 0 {
                resources.push_str(&format!("/Pattern << {pattern_dict}>> "));
            }
        }
        resources.push_str(&format!("/Font << /F1 {font_id} 0 R >> "));
        resources.push_str(">>");
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w_pt} {page_h_pt}] \
/Resources {resources} /Contents {} 0 R >>\n",
                layout.content_id
            )
            .into_bytes(),
        );
        // Concatenate this page's systems, rebasing their
        // /Im, /GS and /GP names onto the page namespace
        // (descending slot order so replacements cannot cascade).
        let mut merged_content = String::new();
        {
            let mut image_base = 0usize;
            let mut gs_base = 0usize;
            let mut pattern_base = 0usize;
            for system in page {
                let mut sys_content = system.content.clone();
                for slot in (0..system.images.len()).rev() {
                    sys_content = sys_content.replace(
                        &format!("/Im{} ", slot + 1),
                        &format!("/Im{} ", image_base + slot + 1),
                    );
                }
                for gi in (0..system.gs_alphas.len()).rev() {
                    sys_content = sys_content.replace(
                        &format!("/GS{} ", gi + 1),
                        &format!("/GS{} ", gs_base + gi + 1),
                    );
                }
                for gi in (0..system.patterns.len()).rev() {
                    sys_content = sys_content.replace(
                        &format!("/GP{} ", gi + 1),
                        &format!("/GP{} ", pattern_base + gi + 1),
                    );
                }
                merged_content.push_str(&sys_content);
                image_base += system.images.len();
                gs_base += system.gs_alphas.len();
                pattern_base += system.patterns.len();
            }
        }
        merged_content.push_str(&score_pdf_page_decoration_ops_full(
            page_index,
            pages.len(),
            title,
            subtitle,
            composer,
            page_w_pt,
            page_h_pt,
        ));
        objects.push(
            format!(
                "<< /Length {} >>\nstream\n{}endstream\n",
                merged_content.len(),
                merged_content
            )
            .into_bytes(),
        );
        let mut slot = 0usize;
        for system in page {
            for (rgb, smask, w, h) in system.images.iter() {
                let (_, smask_id) = layout.image_ids[slot];
                let mut dict = format!(
                    "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} \
/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode "
                );
                if let Some(sid) = smask_id {
                    dict.push_str(&format!("/SMask {sid} 0 R "));
                }
                dict.push_str(&format!("/Length {} >>\nstream\n", rgb.len()));
                let mut obj = dict.into_bytes();
                obj.extend_from_slice(rgb);
                obj.extend_from_slice(b"\nendstream\n");
                objects.push(obj);
                if let (Some(smask_stream), Some(_sid)) = (smask, smask_id) {
                    let mut sobj = format!(
                        "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} \
/ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode \
/Length {} >>\nstream\n",
                        smask_stream.len()
                    )
                    .into_bytes();
                    sobj.extend_from_slice(smask_stream);
                    sobj.extend_from_slice(b"\nendstream\n");
                    objects.push(sobj);
                }
                slot += 1;
            }
        }
        for system in page {
            for alpha in &system.gs_alphas {
                let a = f64::from(*alpha) / 255.0;
                objects
                    .push(format!("<< /Type /ExtGState /CA {a:.4} /ca {a:.4} >>\n").into_bytes());
            }
        }
    }
    objects.push(SCORE_PDF_FONT_OBJECT.to_vec());
    objects.push(score_pdf_info_dict(title, composer).into_bytes());
    debug_assert_eq!(objects.len(), info_id);

    let mut pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        pdf.extend_from_slice(object);
        if !object.ends_with(b"\n") {
            pdf.push(b'\n');
        }
        pdf.extend_from_slice(b"endobj\n");
    }
    let xref_pos = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info {info_id} 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    pdf
}include!("draw_notation.rs");
include!("render_score_image_at.rs");
include!("score_publication_export.rs");
include!("score_parts_export.rs");


#[cfg(test)]
mod tests {
    include!("test_geometry.rs");
    include!("empty_click_adds_snapped_note_and_drag_sets_length.rs");
    include!("score_pdf_all_pages_slices_windows_and_counts_pages.rs");
    include!("vector_gradient_repeat_reflect_extend_decodes.rs");
    include!("score_pdf_vector_all_export_renders_every_window.rs");
    include!("score_pdf_layout_settings_test.rs");
    include!("tempo_marks_follow_the_zoom_span.rs");
    include!("breath_geometry_sits_above_staff_top_and_layout_carries_flag.rs");
    include!("final_barline_ends_last_measure_inside_window.rs");
    include!("lyric_rides_layout_and_export_png.rs");
}
