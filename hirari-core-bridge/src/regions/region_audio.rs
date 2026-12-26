//! Region source-audio access and the waveform peak cache.
//!
//! The native engine owns decoding and region storage; this module owns the
//! validation, the interleaving policy, and the peak cache. Nothing here runs
//! on the audio callback: cache probes only touch the Rust registry, and cache
//! builds run on detached control-plane threads.
include!("region_audio_parts/part_001.rs");
include!("region_audio_parts/part_002.rs");
