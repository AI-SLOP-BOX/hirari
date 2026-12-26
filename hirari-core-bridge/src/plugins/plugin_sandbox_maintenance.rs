//! Plugin sandbox maintenance and query policy.
//!
//! The track keeps its sandboxed processors because the audio callback drives
//! them. This module owns the control-side pass around them: walking the track
//! list, remembering the previous health of each sandbox, deciding which
//! failure/recovery/quarantine edges are worth an engine event, and asking the
//! engine to restart what can be restarted. It also answers the query surface
//! the engine used to forward by hand — slot paths, slot plugin state, the
//! stored-state and last-add failures, and the isolated block-render test
//! boundary — by walking the graph through the layout host operations and
//! reading each track's plug-in chain storage directly, so the engine only
//! supplies the tracks lock and the event ring its callback owns.
//!
//! Every entry point runs on the control thread. The observed-state map is
//! keyed by engine address, and the engine forgets its entry when it is
//! destroyed so a later engine that reuses the address starts clean.
include!("plugin_sandbox_maintenance/hirari_plugin_sandbox_status.rs");
include!("plugin_sandbox_maintenance/reports_failure_quarantine_and_dropped_midi_edges.rs");
