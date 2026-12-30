

/// Boundary loops of a binary mask via directed crack
/// following (filled side on the left; left-turn preference
/// at saddle vertices keeps diagonal touches separate).
/// Loops come back in pixel-corner coordinates, simplified.
fn trace_alpha_mask(mask: &[bool], w: usize, h: usize) -> Vec<Vec<(f64, f64)>> {
    use std::collections::{HashMap, HashSet};
    let filled = |x: i32, y: i32| -> bool {
        x >= 0
            && y >= 0
            && (x as usize) < w
            && (y as usize) < h
            && mask[y as usize * w + x as usize]
    };
    let mut edges: Vec<((i32, i32), (i32, i32))> = Vec::new();
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            if !filled(x, y) {
                continue;
            }
            if !filled(x, y - 1) {
                edges.push(((x + 1, y), (x, y)));
            }
            if !filled(x, y + 1) {
                edges.push(((x, y + 1), (x + 1, y + 1)));
            }
            if !filled(x - 1, y) {
                edges.push(((x, y), (x, y + 1)));
            }
            if !filled(x + 1, y) {
                edges.push(((x + 1, y + 1), (x + 1, y)));
            }
        }
    }
    let mut outgoing: HashMap<(i32, i32), Vec<((i32, i32), (i32, i32))>> = HashMap::new();
    for edge in &edges {
        outgoing.entry(edge.0).or_default().push(*edge);
    }
    // Directions: 0=E, 1=S, 2=W, 3=N (y-down screen order).
    let step: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    let dir_of = |from: (i32, i32), to: (i32, i32)| -> usize {
        match (to.0 - from.0, to.1 - from.1) {
            (1, 0) => 0,
            (0, 1) => 1,
            (-1, 0) => 2,
            _ => 3,
        }
    };
    let mut used: HashSet<((i32, i32), (i32, i32))> = HashSet::new();
    let mut loops: Vec<Vec<(f64, f64)>> = Vec::new();
    for &start_edge in &edges {
        if used.contains(&start_edge) {
            continue;
        }
        let start = start_edge.0;
        let mut pts: Vec<(i32, i32)> = vec![start];
        let mut cur = start_edge;
        loop {
            used.insert(cur);
            let v = cur.1;
            if v == start {
                break;
            }
            pts.push(v);
            let d = dir_of(cur.0, cur.1);
            let mut next: Option<((i32, i32), (i32, i32))> = None;
            // Left-turn preference (filled-on-left wall follower):
            // at saddle vertices this keeps diagonal touches as
            // separate loops instead of one figure-eight.
            for pdir in [(d + 3) % 4, d, (d + 1) % 4, (d + 2) % 4] {
                let cand = (v, (v.0 + step[pdir].0, v.1 + step[pdir].1));
                if outgoing.get(&v).is_some_and(|es| es.contains(&cand)) && !used.contains(&cand) {
                    next = Some(cand);
                    break;
                }
            }
            match next {
                Some(n) => cur = n,
                None => break,
            }
        }
        if pts.len() >= 3 {
            let simplified = simplify_closed_loop(&pts);
            loops.push(
                simplified
                    .into_iter()
                    .map(|(x, y)| (f64::from(x), f64::from(y)))
                    .collect(),
            );
        }
    }
    loops
}

/// Douglas-Peucker simplification of a closed pixel loop
/// (epsilon 0.75px), keeping the traced silhouette smooth.
fn simplify_closed_loop(pts: &[(i32, i32)]) -> Vec<(i32, i32)> {
    if pts.len() <= 4 {
        return pts.to_vec();
    }
    let eps = 0.75f64;
    let mut chain: Vec<(i32, i32)> = pts.to_vec();
    chain.push(pts[0]);
    let mut keep = vec![false; chain.len()];
    keep[0] = true;
    keep[chain.len() - 1] = true;
    let mut stack: Vec<(usize, usize)> = vec![(0, chain.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (ax, ay) = (f64::from(chain[a].0), f64::from(chain[a].1));
        let (bx, by) = (f64::from(chain[b].0), f64::from(chain[b].1));
        let dx = bx - ax;
        let dy = by - ay;
        let len = (dx * dx + dy * dy).sqrt();
        let mut max_d = -1.0f64;
        let mut max_i = a;
        for i in (a + 1)..b {
            let (px, py) = (f64::from(chain[i].0), f64::from(chain[i].1));
            let d = if len < f64::EPSILON {
                ((px - ax) * (px - ax) + (py - ay) * (py - ay)).sqrt()
            } else {
                ((px - ax) * dy - (py - ay) * dx).abs() / len
            };
            if d > max_d {
                max_d = d;
                max_i = i;
            }
        }
        if max_d > eps {
            keep[max_i] = true;
            stack.push((a, max_i));
            stack.push((max_i, b));
        }
    }
    chain
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(pt, _)| *pt)
        .collect()
}

/// Multi-system raster PDF (batch 548): each page stacks up
/// to [`notation_pdf_systems_per_page`] window images in the
/// shared slot geometry. Object layout mirrors the vector
/// assembler (per page: page, content, images; info last).
fn score_pdf_bytes_systems_paper(
    pages: &[Vec<(u32, u32, &[u8])>],
    paper: (u32, u32),
) -> Result<Vec<u8>, String> {
    score_pdf_bytes_systems_paper_with_title(pages, paper, "Hirari score")
}

fn score_pdf_bytes_systems_paper_with_title(
    pages: &[Vec<(u32, u32, &[u8])>],
    paper: (u32, u32),
    title: &str,
) -> Result<Vec<u8>, String> {
    score_pdf_bytes_systems_paper_with_publication(pages, paper, title, "", "")
}

fn score_pdf_bytes_systems_paper_with_publication(
    pages: &[Vec<(u32, u32, &[u8])>],
    paper: (u32, u32),
    title: &str,
    subtitle: &str,
    composer: &str,
) -> Result<Vec<u8>, String> {
    if pages.is_empty() {
        return Err("PDF needs at least one page".to_owned());
    }
    let (page_w_pt, page_h_pt) = paper;
    // Compress/validate every system image up front.
    let mut page_images: Vec<Vec<Vec<u8>>> = Vec::with_capacity(pages.len());
    for page in pages {
        if page.is_empty() {
            return Err("PDF page needs at least one system".to_owned());
        }
        let mut objs = Vec::with_capacity(page.len());
        for &(w, h, rgba) in page {
            objs.push(score_pdf_image_object(w, h, rgba)?);
        }
        page_images.push(objs);
    }
    // Object ids: per page (page, content, image...), info last.
    struct PageLayout {
        page_id: usize,
        content_id: usize,
        image_ids: Vec<usize>,
    }
    let mut layouts: Vec<PageLayout> = Vec::with_capacity(pages.len());
    let mut next_id = 3usize;
    for page in pages {
        let page_id = next_id;
        next_id += 1;
        let content_id = next_id;
        next_id += 1;
        let mut image_ids = Vec::with_capacity(page.len());
        for _ in page {
            image_ids.push(next_id);
            next_id += 1;
        }
        layouts.push(PageLayout {
            page_id,
            content_id,
            image_ids,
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
            .map(|(i, id)| format!("/Im{} {id} 0 R", i + 1))
            .collect::<Vec<_>>()
            .join(" ");
        let mut content = String::new();
        for (slot, &(w, h, _)) in page.iter().enumerate() {
            let aspect = f64::from(w) / f64::from(h).max(1.0);
            let (x, y, disp_w, disp_h) = notation_pdf_system_slot(paper, aspect, slot);
            content.push_str(&format!(
                "q\n{disp_w:.2} 0 0 {disp_h:.2} {x:.2} {y:.2} cm\n/Im{} Do\nQ\n",
                slot + 1
            ));
        }
        content.push_str(&score_pdf_page_decoration_ops_full(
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
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w_pt} {page_h_pt}] \
/Resources << /XObject << {xobject_dict} >> /Font << /F1 {font_id} 0 R >> >> /Contents {} 0 R >>\n",
                layout.content_id
            )
            .into_bytes(),
        );
        objects.push(
            format!(
                "<< /Length {} >>\nstream\n{content}endstream\n",
                content.len()
            )
            .into_bytes(),
        );
        for image_object in &page_images[page_index] {
            objects.push(image_object.clone());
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
    Ok(pdf)
}

#[derive(Clone)]
struct VectorPageContent {
    content: String,
    images: Vec<(Vec<u8>, Option<Vec<u8>>, u32, u32)>,
    gs_alphas: Vec<u8>,
    /// Inline Pattern dictionaries (batch 586 gradients), one
    /// per gradient draw in emission order (slot = index + 1).
    patterns: Vec<String>,
}

/// Builds one inline Type-2 Pattern dictionary for a gradient
/// stop list (`(offset, rgb)` with offsets already clamped and
/// strictly increasing) — batch 586. Stitch FunctionType 3 of
/// per-segment Type 2 interpolations; stop alphas are dropped
/// (declared: shadings are opaque DeviceRGB here).
fn gradient_pattern_dict(shading_type: u32, coords: &str, stops: &[(f64, [f64; 3])]) -> String {
    let mut functions = String::new();
    let mut bounds = String::new();
    let mut encode = String::new();
    for pair in stops.windows(2) {
        let (c0, c1) = (pair[0].1, pair[1].1);
        functions.push_str(&format!(
            "<< /FunctionType 2 /Domain [0 1] /C0 [{:.4} {:.4} {:.4}] /C1 [{:.4} {:.4} {:.4}] /N 1 >> ",
            c0[0], c0[1], c0[2], c1[0], c1[1], c1[2]
        ));
        encode.push_str("0 1 ");
    }
    // Bounds holds only the interior breakpoints (n-1 values
    // for n segment functions).
    for stop in stops.iter().skip(1).take(stops.len().saturating_sub(2)) {
        bounds.push_str(&format!("{:.4} ", stop.0));
    }
    if stops.len() == 1 {
        let c = stops[0].1;
        functions.push_str(&format!(
            "<< /FunctionType 2 /Domain [0 1] /C0 [{:.4} {:.4} {:.4}] /C1 [{:.4} {:.4} {:.4}] /N 1 >> ",
            c[0], c[1], c[2], c[0], c[1], c[2]
        ));
        encode.push_str("0 1 ");
    }
    format!(
        "<< /Type /Pattern /PatternType 2 /Shading << /ShadingType {shading_type} \
         /ColorSpace /DeviceRGB /Coords [{coords}] \
         /Function << /FunctionType 3 /Domain [0 1] /Functions [{functions}] /Bounds [{bounds}] \
         /Encode [{encode}] >> /Extend [true true] >> >>"
    )
}

/// Resolves one ramp's stops to clamped, strictly increasing
/// `(offset, rgb)` pairs (batch 586), un-premultiplying like
/// the solid-color path.
fn ramp_stop_colors(
    enc: &vello::low_level::vello_encoding::Encoding,
    stops: std::ops::Range<usize>,
) -> Vec<(f64, [f64; 3])> {
    let mut out: Vec<(f64, [f64; 3])> = Vec::new();
    for stop in &enc.resources.color_stops[stops] {
        let rgba = stop
            .color
            .to_alpha_color::<vello::peniko::color::Srgb>()
            .premultiply()
            .to_rgba8();
        let un = |c: u8| -> f64 {
            if rgba.a == 0 {
                0.0
            } else if rgba.a == 255 {
                f64::from(c) / 255.0
            } else {
                ((u32::from(c) * 255) / u32::from(rgba.a)).min(255) as f64 / 255.0
            }
        };
        let offset = f64::from(stop.offset).clamp(0.0, 1.0);
        if out.last().is_some_and(|(prev, _)| offset <= *prev + 1.0e-6) {
            continue;
        }
        out.push((offset, [un(rgba.r), un(rgba.g), un(rgba.b)]));
    }
    out
}

/// Samples a resolved stop list at fraction `f` (batch 591,
/// for sweep wedge fills).
fn ramp_color_at(stops: &[(f64, [f64; 3])], f: f64) -> [f64; 3] {
    let f = f.clamp(0.0, 1.0);
    if stops.is_empty() {
        return [0.0, 0.0, 0.0];
    }
    if f <= stops[0].0 {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let (o0, c0) = pair[0];
        let (o1, c1) = pair[1];
        if f <= o1 {
            let t = if o1 > o0 { (f - o0) / (o1 - o0) } else { 0.0 };
            return [
                c0[0] + (c1[0] - c0[0]) * t,
                c0[1] + (c1[1] - c0[1]) * t,
                c0[2] + (c1[2] - c0[2]) * t,
            ];
        }
    }
    stops[stops.len() - 1].1
}

/// Error-function approximation (Abramowitz–Stegun 7.1.26),
/// for the blur coverage falloff (batch 592).
fn erf_approx(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0
        - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
            + 0.254829592)
            * t
            * (-x * x).exp();
    if x < 0.0 {
        -y
    } else {
        y
    }
}

/// Rounded-rectangle segments centered on the origin (batch
/// 592 blur layers): half extents `hw`/`hh`, corner `radius`.
fn rounded_rect_segs(hw: f64, hh: f64, radius: f64) -> Vec<VectorSeg> {
    let r = radius.min(hw).min(hh).max(0.0);
    vec![
        VectorSeg::Move(-hw + r, -hh),
        VectorSeg::Line(hw - r, -hh),
        VectorSeg::Quad(hw, -hh, hw, -hh + r),
        VectorSeg::Line(hw, hh - r),
        VectorSeg::Quad(hw, hh, hw - r, hh),
        VectorSeg::Line(-hw + r, hh),
        VectorSeg::Quad(-hw, hh, -hw, hh - r),
        VectorSeg::Line(-hw, -hh + r),
        VectorSeg::Quad(-hw, -hh, -hw + r, -hh),
        VectorSeg::Close,
    ]
}

/// Collects one glyph's outline segments in scaled font
/// units (batch 593): `scale` is font_size / units_per_em.
/// Missing glyphs yield an empty outline (blank), matching
/// the resolver's empty-encoding fallback.
fn glyph_outline_segs(
    font_bytes: &[u8],
    font_index: u32,
    glyph_id: u32,
    scale: f64,
) -> Result<Vec<VectorSeg>, String> {
    struct Sink {
        segs: Vec<VectorSeg>,
        scale: f64,
    }
    impl skrifa::outline::OutlinePen for Sink {
        fn move_to(&mut self, x: f32, y: f32) {
            self.segs.push(VectorSeg::Move(
                f64::from(x) * self.scale,
                f64::from(y) * self.scale,
            ));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.segs.push(VectorSeg::Line(
                f64::from(x) * self.scale,
                f64::from(y) * self.scale,
            ));
        }
        fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
            self.segs.push(VectorSeg::Quad(
                f64::from(cx) * self.scale,
                f64::from(cy) * self.scale,
                f64::from(x) * self.scale,
                f64::from(y) * self.scale,
            ));
        }
        fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
            self.segs.push(VectorSeg::Cubic(
                f64::from(cx0) * self.scale,
                f64::from(cy0) * self.scale,
                f64::from(cx1) * self.scale,
                f64::from(cy1) * self.scale,
                f64::from(x) * self.scale,
                f64::from(y) * self.scale,
            ));
        }
        fn close(&mut self) {
            self.segs.push(VectorSeg::Close);
        }
    }
    let font = skrifa::FontRef::from_index(font_bytes, font_index)
        .map_err(|_| "vector export: glyph font cannot be parsed".to_owned())?;
    use skrifa::MetadataProvider as _;
    let Some(outline) = font.outline_glyphs().get(skrifa::GlyphId::new(glyph_id)) else {
        return Ok(Vec::new());
    };
    let mut sink = Sink {
        segs: Vec::new(),
        scale,
    };
    outline.draw(
        skrifa::outline::DrawSettings::from(skrifa::instance::Size::unscaled()),
        &mut sink,
    );
    Ok(sink.segs)
}

/// Composes two kurbo-order `[a b c d e f]` transforms
/// (apply `rhs` first, then `lhs`) — batch 593.
fn compose_transform(lhs: [f64; 6], rhs: [f64; 6]) -> [f64; 6] {
    [
        lhs[0] * rhs[0] + lhs[2] * rhs[1],
        lhs[1] * rhs[0] + lhs[3] * rhs[1],
        lhs[0] * rhs[2] + lhs[2] * rhs[3],
        lhs[1] * rhs[2] + lhs[3] * rhs[3],
        lhs[0] * rhs[4] + lhs[2] * rhs[5] + lhs[4],
        lhs[1] * rhs[4] + lhs[3] * rhs[5] + lhs[5],
    ]
}

/// Maps an unclamped gradient parameter through a
/// Repeat/Reflect extend to a ramp fraction in `[0, 1]`
/// (Repeat wraps, Reflect mirrors), for the
/// extended-axis stitching in `extended_gradient_stops`.
fn gradient_extend_fraction(extend: vello::peniko::Extend, t: f64) -> f64 {
    match extend {
        vello::peniko::Extend::Repeat => t - t.floor(),
        vello::peniko::Extend::Reflect => {
            let u = t.rem_euclid(2.0);
            if u <= 1.0 {
                u
            } else {
                2.0 - u
            }
        }
        _ => t.clamp(0.0, 1.0),
    }
}

/// Left-limit fraction at `t`: Repeat jumps at integers,
/// so a range ending exactly on a boundary must close at
/// the ramp's end color; Reflect is continuous and
/// shares the plain map.
fn gradient_extend_fraction_before(extend: vello::peniko::Extend, t: f64) -> f64 {
    match extend {
        vello::peniko::Extend::Repeat => {
            let f = t - t.floor();
            if f == 0.0 {
                1.0
            } else {
                f
            }
        }
        _ => gradient_extend_fraction(extend, t),
    }
}

/// Builds the stop list (offsets normalized to `u` over
/// `[t0, t1]`) for a Repeat/Reflect ramp painted by a
/// shading whose axis/circles are extrapolated over
/// `t ∈ [t0, t1]`: the ramp repeats (or mirrors) once
/// per integer period, so one shading with an extended
/// axis/circles and a stitching function spanning the
/// whole range reproduces the periodic ramp with no
/// clip bands at paint time (fill, stroke, and glyph
/// brushes all share the registration). Repeat's
/// period-boundary jumps become `MIN_GAP`-wide blend
/// segments. Declared limits: spans needing more than
/// 1024 periods or 4096 stitching stops fail loudly
/// instead of emitting an unbounded function.
fn extended_gradient_stops(
    stops: &[(f64, [f64; 3])],
    extend: vello::peniko::Extend,
    t0: f64,
    t1: f64,
) -> Result<Vec<(f64, [f64; 3])>, String> {
    const MAX_PERIODS: f64 = 1024.0;
    const MAX_STOPS: usize = 4096;
    const MIN_GAP: f64 = 3.0e-4;
    if stops.is_empty() {
        return Err("vector export: gradient ramp has no stops".to_owned());
    }
    if !t0.is_finite() || !t1.is_finite() || t1 <= t0 {
        return Err("vector export: bad gradient extend range".to_owned());
    }
    // One normalized period (ramp clamped inside the
    // period, matching fraction clamping in the ramp).
    let mut period: Vec<(f64, [f64; 3])> = Vec::with_capacity(stops.len() + 2);
    if stops[0].0 > 0.0 {
        period.push((0.0, stops[0].1));
    }
    period.extend_from_slice(stops);
    if stops[stops.len() - 1].0 < 1.0 {
        period.push((1.0, stops[stops.len() - 1].1));
    }
    let span = t1 - t0;
    if span > MAX_PERIODS || (span.ceil() as usize + 2) * period.len() > MAX_STOPS {
        return Err("vector export: gradient repeat/reflect extent is too large".to_owned());
    }
    let mut raw: Vec<(f64, [f64; 3])> = vec![
        (
            t0,
            ramp_color_at(stops, gradient_extend_fraction(extend, t0)),
        ),
        (
            t1,
            ramp_color_at(stops, gradient_extend_fraction_before(extend, t1)),
        ),
    ];
    let k_min = t0.floor() as i64 - 1;
    let k_max = t1.ceil() as i64 + 1;
    for k in k_min..=k_max {
        let mirrored = extend == vello::peniko::Extend::Reflect && k.rem_euclid(2) == 1;
        for &(s, _) in &period {
            let tb = if mirrored {
                k as f64 + 1.0 - s
            } else {
                k as f64 + s
            };
            if tb > t0 && tb < t1 {
                // The breakpoint sits at ramp fraction `s`
                // in its period (mirrored or not), so its
                // color is the ramp color at `s` — at period
                // boundaries this keeps both sided colors,
                // which the pass below turns into the jump.
                let color = ramp_color_at(stops, s);
                raw.push((tb, color));
            }
        }
    }
    raw.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let colors_close = |a: [f64; 3], b: [f64; 3]| {
        (a[0] - b[0]).abs() < 1.0e-3 && (a[1] - b[1]).abs() < 1.0e-3 && (a[2] - b[2]).abs() < 1.0e-3
    };
    let mut out: Vec<(f64, [f64; 3])> = Vec::with_capacity(raw.len());
    for (t, color) in raw {
        let u = ((t - t0) / span).clamp(0.0, 1.0);
        match out.last().copied() {
            None => out.push((u, color)),
            Some((last_u, last_color)) => {
                if u <= last_u + MIN_GAP {
                    if colors_close(color, last_color) {
                        continue;
                    }
                    if last_u + MIN_GAP >= 1.0 {
                        if let Some(last) = out.last_mut() {
                            last.0 = 1.0;
                            last.1 = color;
                        }
                        continue;
                    }
                    out.push((last_u + MIN_GAP, color));
                } else {
                    out.push((u, color));
                }
            }
        }
    }
    if let Some(last) = out.last_mut() {
        if last.0 < 1.0 {
            last.0 = 1.0;
        }
    }
    if out.len() < 2 {
        return Err("vector export: gradient repeat/reflect extent is too large".to_owned());
    }
    Ok(out)
}

/// Gradient parameters `t` solving
/// `|p - (c0 + t·dc)| = r0 + t·dr` (both roots; only
/// roots whose interpolated radius is non-negative are
/// kept), for radial Repeat/Reflect span sizing.
fn radial_gradient_ts(p: (f64, f64), c0: (f64, f64), dc: (f64, f64), r0: f64, dr: f64) -> Vec<f64> {
    let dx = p.0 - c0.0;
    let dy = p.1 - c0.1;
    let a = dc.0 * dc.0 + dc.1 * dc.1 - dr * dr;
    let b = -2.0 * (dx * dc.0 + dy * dc.1) - 2.0 * r0 * dr;
    let c = dx * dx + dy * dy - r0 * r0;
    let mut roots = Vec::new();
    let keep = |t: f64, roots: &mut Vec<f64>| {
        if t.is_finite() && r0 + t * dr >= -1.0e-9 {
            roots.push(t);
        }
    };
    if a.abs() <= 1.0e-12 {
        if b.abs() > 1.0e-12 {
            keep(-c / b, &mut roots);
        }
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc >= 0.0 {
            let sq = disc.sqrt();
            keep((-b + sq) / (2.0 * a), &mut roots);
            keep((-b - sq) / (2.0 * a), &mut roots);
        }
    }
    roots
}
