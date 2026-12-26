//! Standard MIDI File (SMF) import/export for the canonical scheduled-note
//! model. File operations stay on the control plane; audio callbacks never
//! touch the filesystem or allocate MIDI event buffers.
include!("midi_file_parts/part_001.rs");
include!("midi_file_parts/part_002.rs");
