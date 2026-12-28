//! Chord Pads card (MIDI page): eight diatonic chord pads for the
//! current project key that insert the chord's notes at the playhead on
//! the selected MIDI track (one undo entry per press).
include!("chord_pads_card/chord_spec.rs");
include!("chord_pads_card/chord_pads_card_inserts_diatonic_chords_and_follows_the_key.rs");
include!("chord_pads_card/scale_suggestions_test.rs");
