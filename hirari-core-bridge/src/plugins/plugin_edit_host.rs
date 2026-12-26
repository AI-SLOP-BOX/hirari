//! Plugin-chain edit policy: bypass, reordering, parameters, presets and the
//! add/remove lifecycle.
//!
//! The chain, the frozen render and the layout revision are Rust state the track
//! already owns, so this module reaches them through the shared track session
//! (`track_session.rs`) instead of one host callback per field. The session takes
//! the engine's tracks lock and resolves the track; this module decides whether
//! an edit is admitted, applies it to the chain, keeps the drop-the-freeze and
//! bump-the-layout protocol, and records exactly one undo entry built from the
//! pre/post values.
//!
//! Two steps really are engine code: re-publishing the track snapshot after the
//! chain changed, which is the engine's own graph resync entry point, and the
//! undo history, which is a slot of the session bag the host resolves to.
//! A replayed entry runs after the session that recorded it is gone, so it opens
//! its own session; the history resyncs the graph, which needs the tracks lock.
//!
//! Every entry point runs on the control thread.
include!("plugin_edit_host/sync_structural_changes_fn.rs");
include!("plugin_edit_host/hirari_plugin_edit_add_sandboxed_silent.rs");
