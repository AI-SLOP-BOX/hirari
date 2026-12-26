use crate::ameui::*;

/// Width-aware piano tool-row count: below 1315px the two-row split
/// still overflows row one at 900px (labels ellipsize to `Q…`,
/// `HUMA…`), so compact widths get three tool rows; at or above
/// 1315px the historical two-row layout is unchanged.
fn piano_tool_row_count(viewport_width: u32) -> usize {
    if viewport_width < 1315 {
        3
    } else {
        2
    }
}

/// Split `buttons` into at most `rows` sequential chunks of
/// `ceil(len / rows)` items (the last chunk may be short), preserving
/// order. Pure so the row balance can be pinned without a harness.
fn tool_row_chunks(mut buttons: Vec<View>, rows: usize) -> Vec<Vec<View>> {
    if buttons.is_empty() {
        return Vec::new();
    }
    let chunk_size = buttons.len().div_ceil(rows.max(1));
    let mut chunks = Vec::new();
    while !buttons.is_empty() {
        let take = chunk_size.min(buttons.len());
        chunks.push(buttons.drain(..take).collect());
    }
    chunks
}include!("part_004.rs");


#[cfg(test)]
mod tests {
    include!("part_005.rs");
    include!("part_006.rs");
    include!("part_007.rs");
    include!("part_008.rs");
}
