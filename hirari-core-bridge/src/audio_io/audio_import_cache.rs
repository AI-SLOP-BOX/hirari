//! Import-time cache policy for decoded media.
//!
//! Path validation, file identity (size plus modification time), the hit/miss
//! decision and eviction are owned here, and so is the import itself: the
//! decoder dispatch, the planar build and the weak entry that follows it. The
//! decoded buffers stay native only in name - `AudioBuffer` is a view over the
//! Rust storage, so the host contributes handle lifetimes and nothing else.
//! Every entry point runs on the control thread. Nothing in this module is
//! reachable from the audio callback.
include!("audio_import_cache_parts/part_001.rs");
include!("audio_import_cache_parts/part_002.rs");
