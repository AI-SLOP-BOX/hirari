//! EQ dock canvas: the parametric EQ drawn on a live canvas with directly
//! draggable band nodes. The painted geometry and the pointer hit test come
//! from the same functions, so the draggable surface can never drift from
//! what is drawn (the earlier SVG chart could be looked at but not touched).
include!("draw_eq_parts/part_001.rs");
include!("draw_eq_parts/part_002.rs");
