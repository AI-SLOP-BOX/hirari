

/// Engraved system windows for all-pages exports (batch 551
/// whole-bar tiling; batch 569 paper-aware breaks; DP
/// whole-score optimisation replaces the batch 569/570/579
/// greedy fill): candidate breaks are unit boundaries only —
/// whole bars, plus the batch-565 128-beat continuations of a
/// single bar longer than the clamp, each continuation forced
/// to be its own system. A dynamic program then tiles every
/// unit into consecutive systems minimising, per non-final
/// system, the squared deviation of its span from
/// [`notation_pdf_system_target_beats`] for the paper (so a
/// full system fills the slot width at constant spacing). The
/// final system is weakened, not free: a short final system
/// costs nothing (the engraved last system, naturally short
/// and left-aligned), but its over-target excess is still
/// squared, so one oversized final system cannot absorb the
/// whole score for free. A segment still respects the
/// 128-beat clamp and [`NOTATION_PDF_MAX_BARS_PER_SYSTEM`].
///
/// Batch 570/579 desired breaks (from `break_beats`,
/// canonicalized here — rehearsal marks plus meter/key change
/// beats) become a soft discount instead of the former
/// half-target gate: a system starting exactly at a marked
/// bar start subtracts `(target / 2)^2` from its cost, so an
/// isolated mark wins its break roughly when the preceding
/// system would cover at least half the target — the old
/// rule as an emergent trade-off, now weighed against every
/// other system. Breaks inside a bar never apply (declared
/// v1; candidate breaks are bar/unit boundaries only), and
/// forced chunk continuations earn no discount.
///
/// Coverage runs to the first bar boundary at-or-after
/// `end_beat` (bar starts extrapolate past the measure list
/// at the last bar length), so systems tile without overlap
/// or gaps and the final system ends at the music instead of
/// being padded to the target as the greedy fill did.
/// Without a measure map this falls back to the batch-546
/// snapped span multiples. Unit generation is bounded by
/// `max_systems * NOTATION_PDF_MAX_BARS_PER_SYSTEM` units and
/// the output truncated to `max_systems`, so pages stay
/// within [`NOTATION_PDF_MAX_PAGES`] at 2 systems per page
/// even for pathological inputs. Pure so pagination is
/// pinned in tests.
fn notation_pdf_system_windows(
    end_beat: f64,
    measure_starts: &[MeasureStart],
    fallback_span: f64,
    paper: (u32, u32),
    break_beats: &[f64],
) -> Vec<(f64, f64)> {
    let fallback = sanitize_notation_window_beats(fallback_span);
    let mut bars: Vec<f64> = measure_starts
        .iter()
        .map(|measure| f64::from(measure.beat))
        .filter(|beat| beat.is_finite() && *beat >= 0.0)
        .collect();
    bars.sort_by(f64::total_cmp);
    bars.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    if bars.is_empty() {
        return notation_pdf_page_starts(end_beat, fallback_span, &[])
            .into_iter()
            .map(|start| (start, fallback))
            .collect();
    }
    let end = if end_beat.is_finite() && end_beat > 0.0 {
        end_beat
    } else {
        0.0
    };
    let last_bar_len = if bars.len() > 1 {
        let len = bars[bars.len() - 1] - bars[bars.len() - 2];
        if len > 0.0 && len.is_finite() {
            len
        } else {
            4.0
        }
    } else {
        4.0
    };
    let bar_at = |index: usize| -> f64 {
        if index < bars.len() {
            bars[index]
        } else {
            bars[bars.len() - 1] + last_bar_len * ((index - (bars.len() - 1)) as f64)
        }
    };
    let max_systems = NOTATION_PDF_MAX_PAGES * 2;
    // Batch 570/579: canonical break beats (sorted, deduped;
    // non-finite/negative dropped).
    let mut marks: Vec<f64> = break_beats
        .iter()
        .copied()
        .filter(|beat| beat.is_finite() && *beat >= 0.0)
        .collect();
    marks.sort_by(f64::total_cmp);
    marks.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    let is_marker = |beat: f64| {
        // Sorted marks: probe the insertion neighbourhood.
        let probe = marks.binary_search_by(|mark| mark.total_cmp(&beat));
        let index = probe.unwrap_or_else(|index| index);
        [index.wrapping_sub(1), index, index + 1]
            .iter()
            .filter_map(|&candidate| marks.get(candidate))
            .any(|mark| (mark - beat).abs() < 1.0e-6)
    };
    // Atomic units: whole bars, with a bar longer than the
    // 128-beat clamp cut into 128-beat continuations (batch
    // 565; chunks starting at/after `end` are dropped, as
    // before). Each tuple is (start, end, bar_index,
    // is_chunk_piece). Generation stops at the first bar
    // starting at/after `end`, so the last unit ends at the
    // first boundary at-or-after `end` (or at the last chunk
    // containing `end`), and after `max_systems *
    // NOTATION_PDF_MAX_BARS_PER_SYSTEM` units — the most
    // units the capped greedy could ever consume.
    let max_units = max_systems * NOTATION_PDF_MAX_BARS_PER_SYSTEM;
    let mut units: Vec<(f64, f64, usize, bool)> = Vec::new();
    let mut bar_index = 0usize;
    while units.len() < max_units {
        let start = bar_at(bar_index);
        if !(start < end) {
            break;
        }
        let bar_end = bar_at(bar_index + 1);
        let bar_len = bar_end - start;
        if !bar_end.is_finite() || !bar_len.is_finite() || bar_len <= 0.0 {
            break;
        }
        if bar_len > 128.0 {
            let mut chunk_start = start;
            while chunk_start < bar_end && chunk_start < end && units.len() < max_units {
                let chunk_end = (chunk_start + 128.0).min(bar_end);
                units.push((chunk_start, chunk_end, bar_index, true));
                chunk_start = chunk_end;
            }
        } else {
            units.push((start, bar_end, bar_index, false));
        }
        bar_index += 1;
    }
    if units.is_empty() {
        return vec![(0.0, fallback)];
    }
    let unit_count = units.len();
    // Boundary positions; units are contiguous by construction.
    let mut positions: Vec<f64> = Vec::with_capacity(unit_count + 1);
    positions.push(units[0].0);
    positions.extend(units.iter().map(|unit| unit.1));
    // Forced-break groups: consecutive ordinary bars share a
    // group; every chunk piece is a singleton group (a piece
    // can neither join the previous bar nor be joined by the
    // next), so no DP segment crosses a group boundary.
    let mut group_of: Vec<usize> = Vec::with_capacity(unit_count);
    let mut group = 0usize;
    for (index, unit) in units.iter().enumerate() {
        if index > 0 && (units[index - 1].3 || unit.3) {
            group += 1;
        }
        group_of.push(group);
    }
    let target = notation_pdf_system_target_beats(paper);
    // Desired-break discount, attributed to the segment that
    // starts at the marked boundary (never at the score start,
    // never across a forced chunk boundary).
    let phrase_bonus = (target * 0.5) * (target * 0.5);
    let mut bonus_at: Vec<f64> = vec![0.0; unit_count];
    for index in 1..unit_count {
        if group_of[index] == group_of[index - 1] && is_marker(positions[index]) {
            bonus_at[index] = phrase_bonus;
        }
    }
    // Shortest-path DP over unit boundaries. Predecessors are
    // scanned nearest-first and only a strictly better cost
    // (past a small epsilon) replaces the incumbent, so ties
    // keep the nearest predecessor and resolve deterministically.
    // Candidate segments shrink monotonically as the start
    // retreats, so the 128-beat, bar-count and group limits
    // each stop the inner scan. Singleton segments always
    // satisfy every limit, so the terminal is always reached.
    let mut best: Vec<f64> = vec![f64::INFINITY; unit_count + 1];
    let mut predecessor: Vec<usize> = vec![usize::MAX; unit_count + 1];
    best[0] = 0.0;
    for end_unit in 1..=unit_count {
        let mut start_unit = end_unit;
        while start_unit > 0 {
            start_unit -= 1;
            if group_of[start_unit] != group_of[end_unit - 1] {
                break;
            }
            let span = positions[end_unit] - positions[start_unit];
            if span > 128.0 {
                break;
            }
            if units[end_unit - 1].2 + 1 - units[start_unit].2 > NOTATION_PDF_MAX_BARS_PER_SYSTEM {
                break;
            }
            if !best[start_unit].is_finite() {
                continue;
            }
            let segment_cost = if end_unit == unit_count {
                let excess = (span - target).max(0.0);
                excess * excess
            } else {
                let deviation = span - target;
                deviation * deviation
            };
            let candidate = best[start_unit] + segment_cost - bonus_at[start_unit];
            if candidate < best[end_unit] - 1.0e-9 {
                best[end_unit] = candidate;
                predecessor[end_unit] = start_unit;
            }
        }
    }
    let mut systems: Vec<(f64, f64)> = Vec::new();
    let mut end_unit = unit_count;
    while end_unit > 0 {
        let start_unit = predecessor[end_unit];
        assert_ne!(
            start_unit,
            usize::MAX,
            "DP predecessor chain reaches the first unit"
        );
        let span = positions[end_unit] - positions[start_unit];
        systems.push((positions[start_unit], span.max(f64::EPSILON)));
        end_unit = start_unit;
    }
    systems.reverse();
    systems.truncate(max_systems);
    systems
}

/// Builds a PDF embedding RGBA8 raster pages (batch 540 wrote the
/// one-page form; batch 542 adds multi-page). Alpha is discarded
/// (the score painter fills an opaque paper background); rows use
/// PNG predictor 15 with filter 0. Pure so the writer contract is
/// testable without a GPU adapter.
fn score_pdf_bytes(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    score_pdf_bytes_multi(&[(width, height, rgba)])
}

fn score_pdf_image_object(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Write as _;

    if width == 0 || height == 0 {
        return Err("PDF dimensions must be non-zero".to_owned());
    }
    let pixels = usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .ok_or_else(|| "PDF byte size overflow".to_owned())?;
    let expected = pixels
        .checked_mul(4)
        .ok_or_else(|| "PDF byte size overflow".to_owned())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA buffer length {} does not match {width}x{height}x4 ({expected})",
            rgba.len()
        ));
    }
    let row_bytes = usize::try_from(width)
        .ok()
        .and_then(|w| w.checked_mul(3))
        .ok_or_else(|| "PDF byte size overflow".to_owned())?;
    let mut rgb = Vec::with_capacity(
        row_bytes
            .checked_add(1)
            .and_then(|row| row.checked_mul(height as usize))
            .ok_or_else(|| "PDF byte size overflow".to_owned())?,
    );
    for y in 0..height as usize {
        rgb.push(0);
        let row_start = y * width as usize * 4;
        for pixel in rgba[row_start..row_start + width as usize * 4].chunks_exact(4) {
            rgb.extend_from_slice(&pixel[..3]);
        }
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    encoder
        .write_all(&rgb)
        .map_err(|error| format!("PDF image compression failed: {error}"))?;
    let image_stream = encoder
        .finish()
        .map_err(|error| format!("PDF image compression failed: {error}"))?;
    let mut image_object = format!(
        "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} \
/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode \
/DecodeParms << /Predictor 15 /Colors 3 /BitsPerComponent 8 /Columns {width} >> \
/Length {} >>\nstream\n",
        image_stream.len()
    )
    .into_bytes();
    image_object.extend_from_slice(&image_stream);
    image_object.extend_from_slice(b"\nendstream\n");
    Ok(image_object)
}

fn score_pdf_bytes_multi(images: &[(u32, u32, &[u8])]) -> Result<Vec<u8>, String> {
    score_pdf_bytes_multi_paper(
        images,
        (NOTATION_PDF_PAGE_WIDTH_PT, NOTATION_PDF_PAGE_HEIGHT_PT),
    )
}

fn score_pdf_bytes_multi_paper(
    images: &[(u32, u32, &[u8])],
    paper: (u32, u32),
) -> Result<Vec<u8>, String> {
    score_pdf_bytes_multi_paper_with_title(images, paper, "Hirari score")
}

fn score_pdf_bytes_multi_paper_with_title(
    images: &[(u32, u32, &[u8])],
    paper: (u32, u32),
    title: &str,
) -> Result<Vec<u8>, String> {
    score_pdf_bytes_multi_paper_with_publication(images, paper, title, "", "")
}

fn score_pdf_bytes_multi_paper_with_publication(
    images: &[(u32, u32, &[u8])],
    paper: (u32, u32),
    title: &str,
    subtitle: &str,
    composer: &str,
) -> Result<Vec<u8>, String> {
    let (page_w_pt, page_h_pt) = paper;
    if images.is_empty() {
        return Err("PDF needs at least one page".to_owned());
    }
    let mut image_objects: Vec<Vec<u8>> = Vec::with_capacity(images.len());
    for &(width, height, rgba) in images {
        image_objects.push(score_pdf_image_object(width, height, rgba)?);
    }
    // Batch 543: fit the (first) page raster inside 36pt margins
    // on the A4 landscape page, centered. All pages from one
    // export share dimensions; the first page's aspect rules.
    let (first_w, first_h) = (images[0].0 as f64, images[0].1 as f64);
    let aspect = first_w / first_h.max(1.0);
    let avail_w = f64::from(page_w_pt) - 72.0;
    let avail_h = f64::from(page_h_pt) - 72.0;
    let disp_w = avail_w.min(avail_h * aspect);
    let disp_h = disp_w / aspect;
    let content_x = (f64::from(page_w_pt) - disp_w) / 2.0;
    let content_y = (f64::from(page_h_pt) - disp_h) / 2.0;
    let mut content =
        format!("q\n{disp_w:.2} 0 0 {disp_h:.2} {content_x:.2} {content_y:.2} cm\n/Im1 Do\nQ\n");
    let font_id = 3 + images.len() * 3;
    content.push_str(&score_pdf_page_decoration_ops_full(
        0,
        images.len(),
        title,
        subtitle,
        composer,
        page_w_pt,
        page_h_pt,
    ));
    let kids = (0..images.len())
        .map(|i| format!("{} 0 R", 3 + i * 3))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>\n".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>\n",
            images.len()
        )
        .into_bytes(),
    ];
    for (index, image_object) in image_objects.into_iter().enumerate() {
        let page_id = 3 + index * 3;
        let image_id = page_id + 1;
        let contents_id = page_id + 2;
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w_pt} {page_h_pt}] \
/Resources << /XObject << /Im1 {image_id} 0 R >> /Font << /F1 {font_id} 0 R >> >> /Contents {contents_id} 0 R >>\n"
            )
            .into_bytes(),
        );
        objects.push(image_object);
        objects.push(
            format!(
                "<< /Length {} >>\nstream\n{content}endstream\n",
                content.len()
            )
            .into_bytes(),
        );
    }
    objects.push(SCORE_PDF_FONT_OBJECT.to_vec());
    objects.push(score_pdf_info_dict(title, composer).into_bytes());
    let info_id = objects.len();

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

// ---- Vector PDF (batch 544): decode the vello Encoding ----
//
// The notation painter emits solid-color fills/strokes plus
// glyph runs for plain labels (CanvasContext::draw_text_glyphs
// goes through Scene::draw_glyphs) and rasterized-text image
// strips (draw_text_in_rect); the image strips' alpha
// silhouettes are traced into outline paths instead of
// embedding them.
// The Encoding streams pair up as: paths
// in path-tag order (TRANSFORM/STYLE markers consume the next
// transform/style entry; move points carry no tag; stroke
// subpaths end with a cap-marker segment on the END bit), and
// draw objects in draw-tag order consuming one path each
// (BEGIN_CLIP consumes the clip shape, END_CLIP its dummy).
// Linear and radial gradients decode to PDF shadings
// (batch 586; Repeat/Reflect extend via axis/circle
// extrapolation over the page rect plus a periodic
// stitching function, declared limits at
// register_gradient_pattern); sweep gradients decode as
// angular wedge slices (batch 591; Repeat/Reflect
// remainders cycle/mirror the ramp); blur rects
// and image-brush glyph runs decode via clip + image
// XObject (batch 595, fill style only); solid and gradient
// glyph runs decode via skrifa outlines (batches 593/594).
// blur rects approximate the Gaussian falloff with layered
// rounded rects (batch 592).

#[derive(Debug, Clone, PartialEq)]
enum VectorSeg {
    Move(f64, f64),
    Line(f64, f64),
    Quad(f64, f64, f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

#[derive(Debug, Clone, PartialEq)]
struct VectorPath {
    segs: Vec<VectorSeg>,
    transform: [f64; 6],
    style_flags: u32,
    line_width: f64,
}

fn vector_next_point(data: &[u32], ix: &mut usize, f32flag: bool) -> Result<(f64, f64), String> {
    if f32flag {
        if *ix + 1 >= data.len() {
            return Err("vector export: truncated path data".to_owned());
        }
        let p = (
            f64::from(f32::from_bits(data[*ix])),
            f64::from(f32::from_bits(data[*ix + 1])),
        );
        *ix += 2;
        Ok(p)
    } else {
        let word = *data
            .get(*ix)
            .ok_or_else(|| "vector export: truncated path data".to_owned())?;
        *ix += 1;
        Ok((
            f64::from(word as u16 as i16),
            f64::from((word >> 16) as u16 as i16),
        ))
    }
}

fn decode_vector_paths(scene: &vello::Scene) -> Result<Vec<VectorPath>, String> {
    let enc = scene.encoding();
    // Batch 593: glyph runs are decoded in decode_vector_page_rect
    // from the run resources (scene.encoding() paths carry no
    // glyph paths in the unresolved stream).
    let mut paths: Vec<VectorPath> = Vec::new();
    let mut segs: Vec<VectorSeg> = Vec::new();
    let mut cur_t = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut cur_flags = 0u32;
    let mut cur_width = 0.0f64;
    let mut trans_ix = 0usize;
    let mut style_ix = 0usize;
    let mut data_ix = 0usize;
    let mut pending_move = true;
    for tag in &enc.path_tags {
        match tag.0 {
            0x20 => {
                let t = enc
                    .transforms
                    .get(trans_ix)
                    .ok_or_else(|| "vector export: transform stream underflow".to_owned())?;
                cur_t = [
                    f64::from(t.matrix[0]),
                    f64::from(t.matrix[1]),
                    f64::from(t.matrix[2]),
                    f64::from(t.matrix[3]),
                    f64::from(t.translation[0]),
                    f64::from(t.translation[1]),
                ];
                trans_ix += 1;
            }
            0x40 => {
                let s = enc
                    .styles
                    .get(style_ix)
                    .ok_or_else(|| "vector export: style stream underflow".to_owned())?;
                cur_flags = s.flags_and_miter_limit;
                cur_width = f64::from(s.line_width);
                style_ix += 1;
            }
            0x10 => {
                paths.push(VectorPath {
                    segs: std::mem::take(&mut segs),
                    transform: cur_t,
                    style_flags: cur_flags,
                    line_width: cur_width,
                });
                pending_move = true;
            }
            v => {
                let seg_type = v & 0x3;
                let is_end = v & 0x4 != 0;
                let is_f32 = v & 0x8 != 0;
                let npts = match seg_type {
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => return Err(format!("vector export: bad path tag {v:#x}")),
                };
                let stroke = cur_flags & 0x8000_0000 != 0;
                let is_marker = stroke && is_end;
                let move_pt = if pending_move {
                    Some(vector_next_point(&enc.path_data, &mut data_ix, true)?)
                } else {
                    None
                };
                let mut pts: Vec<(f64, f64)> = Vec::with_capacity(npts);
                for _ in 0..npts {
                    pts.push(vector_next_point(&enc.path_data, &mut data_ix, is_f32)?);
                }
                if !is_marker {
                    if let Some((x, y)) = move_pt {
                        segs.push(VectorSeg::Move(x, y));
                    }
                    match seg_type {
                        1 => segs.push(VectorSeg::Line(pts[0].0, pts[0].1)),
                        2 => segs.push(VectorSeg::Quad(pts[0].0, pts[0].1, pts[1].0, pts[1].1)),
                        _ => segs.push(VectorSeg::Cubic(
                            pts[0].0, pts[0].1, pts[1].0, pts[1].1, pts[2].0, pts[2].1,
                        )),
                    }
                    if is_end && !stroke {
                        segs.push(VectorSeg::Close);
                    }
                }
                pending_move = is_end;
            }
        }
    }
    Ok(paths)
}

fn emit_vector_path(
    out: &mut String,
    segs: &[VectorSeg],
    transform: [f64; 6],
    to_page: &dyn Fn([f64; 6], (f64, f64)) -> (f64, f64),
) {
    let mut cur = (0.0, 0.0);
    for seg in segs {
        match *seg {
            VectorSeg::Move(x, y) => {
                let p = to_page(transform, (x, y));
                out.push_str(&format!("{:.2} {:.2} m\n", p.0, p.1));
                cur = p;
            }
            VectorSeg::Line(x, y) => {
                let p = to_page(transform, (x, y));
                out.push_str(&format!("{:.2} {:.2} l\n", p.0, p.1));
                cur = p;
            }
            VectorSeg::Quad(cx, cy, x, y) => {
                let c = to_page(transform, (cx, cy));
                let p = to_page(transform, (x, y));
                let c1 = (
                    cur.0 + 2.0 / 3.0 * (c.0 - cur.0),
                    cur.1 + 2.0 / 3.0 * (c.1 - cur.1),
                );
                let c2 = (p.0 + 2.0 / 3.0 * (c.0 - p.0), p.1 + 2.0 / 3.0 * (c.1 - p.1));
                out.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
                    c1.0, c1.1, c2.0, c2.1, p.0, p.1
                ));
                cur = p;
            }
            VectorSeg::Cubic(x1, y1, x2, y2, x, y) => {
                let a = to_page(transform, (x1, y1));
                let b = to_page(transform, (x2, y2));
                let p = to_page(transform, (x, y));
                out.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
                    a.0, a.1, b.0, b.1, p.0, p.1
                ));
                cur = p;
            }
            VectorSeg::Close => out.push_str("h\n"),
        }
    }
}

fn f16_bits_to_f64(bits: u16) -> f64 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1f) as i32;
    let frac = f64::from(bits & 0x3ff);
    if exp == 0 {
        sign * (frac / 1024.0) * (2.0f64).powi(-14)
    } else if exp == 31 {
        10.0
    } else {
        sign * (1.0 + frac / 1024.0) * (2.0f64).powi(exp - 15)
    }
}

/// Traces the alpha silhouette of one vello image patch:
/// returns the dominant color and the boundary loops in
/// image pixel coordinates, Douglas-Peucker simplified.
/// Rasterized image patches (e.g. text from
/// draw_text_in_rect) become outline paths;
/// monochrome-dominant patches trace best (declared).
/// Plain labels use glyph runs instead (draw_text_glyphs).
fn trace_image_alpha(
    image: &vello::peniko::ImageData,
    sample_alpha: u8,
) -> Result<((f64, f64, f64), Vec<Vec<(f64, f64)>>), String> {
    use vello::peniko::{ImageAlphaType, ImageFormat};
    let w = image.width as usize;
    let h = image.height as usize;
    if w == 0 || h == 0 {
        return Err("vector export: zero-size image patch".to_owned());
    }
    let raw: &[u8] = image.data.as_ref();
    let expected = w
        .checked_mul(h)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "vector export: image size overflow".to_owned())?;
    if raw.len() < expected {
        return Err("vector export: truncated image patch".to_owned());
    }
    let premultiplied = image.alpha_type == ImageAlphaType::AlphaPremultiplied;
    let bgra = image.format == ImageFormat::Bgra8;
    let mut mask = vec![false; w * h];
    let mut best: Option<(u8, u8, u8, u8)> = None;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let (mut r, mut g, mut b) = if bgra {
                (raw[i + 2], raw[i + 1], raw[i])
            } else {
                (raw[i], raw[i + 1], raw[i + 2])
            };
            let a0 = raw[i + 3];
            if premultiplied && a0 > 0 && a0 < 255 {
                let un = |c: u8| ((u32::from(c) * 255) / u32::from(a0)).min(255) as u8;
                r = un(r);
                g = un(g);
                b = un(b);
            }
            let a1 = ((u32::from(a0) * u32::from(sample_alpha) + 127) / 255) as u8;
            mask[y * w + x] = a1 >= 128;
            if best.is_none_or(|(ba, _, _, _)| a1 > ba) {
                best = Some((a1, r, g, b));
            }
        }
    }
    let (_, br, bg, bb) = best.unwrap_or((0, 0, 0, 0));
    let color = (
        f64::from(br) / 255.0,
        f64::from(bg) / 255.0,
        f64::from(bb) / 255.0,
    );
    Ok((color, trace_alpha_mask(&mask, w, h)))
}
