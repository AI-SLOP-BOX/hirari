//! Pointer handling for the mixer canvas. Hit regions and drags use the same
//! strip dimensions as `draw_mixer`, and gestures retain engine IDs rather
//! than fragile positions in a changing track list.
include!("mixer_pointer_parts/part_006.rs");
