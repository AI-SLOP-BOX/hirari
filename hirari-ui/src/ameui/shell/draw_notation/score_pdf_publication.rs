// Publication text furniture shared by the score PDF writers: the
// first page carries the project title in the top margin and every
// page carries a "Page N / M" footer, drawn with the standard PDF
// Helvetica font (no embedding required) alongside the music pages.

/// Escapes a plain-text run for a PDF literal string, replacing
/// non-ASCII characters with `?` so the standard WinAnsi Helvetica
/// font renders every byte safely.
fn score_pdf_escape_text(input: &str) -> String {
    let mut out = String::new();
    for ch in input.trim().chars().take(72) {
        let ch = if ch.is_ascii_graphic() || ch == ' ' {
            ch
        } else {
            '?'
        };
        match ch {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// PDF content-stream operators for the page title (first page only)
/// and the page-number footer (every page).
fn score_pdf_page_decoration_ops(
    page_index: usize,
    page_count: usize,
    title: &str,
    page_w: u32,
    page_h: u32,
) -> String {
    // Always reset the fill colour before the furniture text: the
    // vector page stream may end on an arbitrary brush colour.
    let mut ops = String::from("0 g\n");
    if page_index == 0 {
        let title = score_pdf_escape_text(title);
        if !title.is_empty() {
            let y = f64::from(page_h) - 22.0;
            ops.push_str(&format!(
                "BT /F1 11 Tf 36.00 {y:.2} Td ({title}) Tj ET\n"
            ));
        }
    }
    let footer = format!("Page {} / {}", page_index + 1, page_count.max(1));
    let x = (f64::from(page_w) - 36.0 - (footer.len() as f64 * 4.4)).max(36.0);
    ops.push_str(&format!(
        "BT /F1 8 Tf {x:.2} 16.00 Td ({footer}) Tj ET\n"
    ));
    ops
}

/// The shared standard-font resource object (always the last object
/// before `/Info`, so existing page/content/image ids stay stable).
const SCORE_PDF_FONT_OBJECT: &[u8] =
    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>\n";
