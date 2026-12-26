//! Six-band parametric EQ, the missing staple of the built-in catalog.
//!
//! Layout: high-pass, four fully parametric bands, low-pass. The engine keeps
//! one biquad per filter section and channel and re-derives target coefficients from the
//! published parameters at every block, so control-thread edits never touch
//! audio-thread state: they land in atomics and the next block reads them.
//! Coefficients glide toward their targets with a short one-pole ramp, which
//! keeps automation click-free without a lookahead buffer, and every parameter
//! is clamped and finite-checked at the boundary.
include!("parametric_eq/param_count.rs");
include!("parametric_eq/defaults_are_flat_and_transparent.rs");
