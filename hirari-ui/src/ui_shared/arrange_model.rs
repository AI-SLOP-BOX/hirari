//! Backend-neutral arrangement model and timeline geometry.
//!
//! The arranger needs the same facts regardless of windowing backend: which
//! tracks and clips exist, where the ruler's measure lines fall, how long the
//! timeline runs, and how MIDI note runs collapse into visible clips. These
//! Routines are backend-neutral: kept stable so the AmeUI canvas and any
//! tooling consume the same arrangement geometry from one source. Nothing
//! here depends on a UI backend or on a
//! live engine; the engine is reached only through the `samples_to_beats`
//! closure passed to [`parse_arrange_tracks`], which keeps the parsers testable.
include!("arrange_model/measure_start.rs");
include!("arrange_model/eased_amount.rs");
include!("arrange_model/try_parse_repeat_sections.rs");
