//! Comp registry: takes with optional native-region links, plus one
//! sorted, non-overlapping segment list over absolute sample ranges.
//!
//! MIDI comp-lane blocker map (investigated, intentionally not faked):
//! a cycle-recorded MIDI pass lives on the track-scoped lane
//! (`MidiNoteContract.region_id == 0`).
//! * (1) Lane-take form — LANDED (batch 420, foundation only):
//!   `Take::lane` with exactly one `{track_id, region_id: 0}` binding
//!   inserts/audits/saves/restores like audio takes; the public
//!   `register_comp_take_with_regions` still refuses region-0 takes
//!   (only the recording commit registers lane takes, internally).
//!   Cycle commits stamp each note's `take_id` and register one lane
//!   take per (track, pass); no segments are created yet.
//! * (2) Playback note filter — LANDED (batch 421): the publish
//!   layer packs only notes audible under the current comp
//!   (`midi_note_audible_under_comp`): a lane-tagged note is muted
//!   when a lane segment covering its start selects another take
//!   on its track; with no covering lane segment every pass plays.
//!   All funnels (edits, undo/redo reconcile, load restore) repack
//!   through the same filtered pack; authoring metadata is never
//!   filtered. Audio masks remain region-based and skip lane takes.
//!   (3) The arrange-canvas lane attach for MIDI clips is the
//!   remaining follow-up (segment painting/swipe reaches the filter
//!   above; `select_comp_take` already segments a lane take).
include!("comping/legacy_comping_state.rs");
include!("comping/accepts_non_overlapping_segments_and_resolves_fade.rs");
