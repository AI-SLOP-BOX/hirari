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
}include!("piano_selector_view.rs");


#[cfg(test)]
mod tests {
    include!("text_buttons.rs");
    include!("grace_button_marks_and_clears_selected_notes_with_undo.rs");
    include!("arpeggio_button_marks_and_clears_selected_notes_with_undo.rs");
    include!("split_button_skips_other_track_selection_and_retains_it_on_refusal.rs");
    include!("piano_selection_transform_buttons.rs");
    include!("piano_quantize_selection_buttons.rs");
    include!("piano_duplicate_selection_button.rs");
    include!("piano_selection_transform_menu_actions.rs");
    include!("piano_overlap_selection_button.rs");
    include!("piano_advanced_tools_toggle.rs");
    include!("piano_fit_button.rs");
    include!("piano_merge_thin_transform_buttons.rs");
    include!("piano_select_tools_test.rs");
    include!("piano_diatonic_transpose_button.rs");
    include!("piano_split_crop_transform_buttons.rs");
    include!("piano_mute_notes_transform_button.rs");
    include!("piano_repeat_to_cycle_button.rs");
    include!("piano_logical_presets_test.rs");
    include!("piano_event_list_and_mono_test.rs");
    include!("piano_strum_transform_buttons.rs");
    include!("piano_select_muted_test.rs");
    include!("piano_legato_mono_button.rs");
    include!("piano_grid_split_and_divide_test.rs");
    include!("piano_cc_lanes_test.rs");
    include!("piano_duplicate_bar_button.rs");
    include!("piano_quantize_lengths_and_invert_test.rs");
    include!("piano_step_input_test.rs");
}
