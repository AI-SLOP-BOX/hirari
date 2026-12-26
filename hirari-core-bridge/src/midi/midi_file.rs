//! Standard MIDI File (SMF) import/export for the canonical scheduled-note
//! model. File operations stay on the control plane; audio callbacks never
//! touch the filesystem or allocate MIDI event buffers.
include!("midi_file/smf_reader.rs");
include!("midi_file/write_standard_midi_with_maps_and_controllers.rs");
