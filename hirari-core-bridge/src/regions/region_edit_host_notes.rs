//! Note edits on region note tables (F0/anchors/formants), split out of region_edit_host.rs.
include!("region_edit_host_notes/note_edit_context.rs");
include!("region_edit_host_notes/mutate_smooth.rs");
include!("region_edit_host_notes/note_smooth_formant.rs");
include!("region_edit_host_notes/note_quantize_anchors.rs");
include!("region_edit_host_notes/mutate_shift_selected_segment_formant.rs");
include!("region_edit_host_notes/mutate_move_anchor.rs");
include!("region_edit_host_notes/hirari_region_edit_note_scale_selected_pitch.rs");
include!("region_edit_host_notes/hirari_region_edit_note_quantize_selected_anchors.rs");
