//! Disk-backed recording spool for long captures.
//!
//! The audio callback must only enqueue validated blocks. This writer is
//! intended for the non-realtime consumer thread: it owns file I/O, sample
//! encoding, header finalization, and atomic publication of the take.
include!("recording_stream_parts/part_001.rs");
include!("recording_stream_parts/part_002.rs");
