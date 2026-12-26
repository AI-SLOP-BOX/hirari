//! Rust owns the engine's block: the admission head, the graph walk and the
//! signal that leaves it.
//!
//! The C++ callback used to gate the block, wrap the playhead over the cycle,
//! drain the track commands, stage the timeline's MIDI into every track, render
//! the built-in preview voices, then stage each track's block, inject feedback,
//! feed the live driver input, publish the routing destination table, walk the
//! graph in process order fanning each track into its buses and the master, and
//! finally capture feedback, publish metering, render the metronome, scale and
//! limit the master, measure it, mix the Control Room cue and advance the
//! playhead -- 500 lines of realtime policy inlined in `processBlock`, plus the
//! transport atomics, the click scratch and the double-buffered telemetry
//! handoff. The engine binds its handles once into this state and calls
//! [`hirari_engine_block_begin`], [`hirari_engine_block_route`] and
//! [`hirari_engine_block_finish`] around the device buffer it is rendering.
//!
//! Tracks are Rust objects ([`crate::engine_track`]), and every read and write
//! the block makes on one is a direct call on the storage handle it asks for by
//! kind -- the runtime, the channel strip, the articulation state, the MIDI input
//! buffer and a bus's stage. The only protocol still around a store write is the
//! control-edit pair: drop the frozen render before it, bump the layout revision
//! after it. Every tap buffer the walk reads is already bound in the track's
//! [`TrackRuntime`].
include!("engine_block_host/max_tracks.rs");
include!("engine_block_host/manual_delay_at_render_start.rs");
