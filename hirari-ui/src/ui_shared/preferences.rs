//! Minimal user preference toggles shared by the AmeUI surface and any tooling. Reads/writes
//! the same `hirari-ui/project-path.json` settings file the rest of Hirari uses.
//!
//! Writes are per-key: each `store_*` helper merges only the key it owns
//! (via [`merge_key`], which re-reads the current document), so a writer
//! never rewrites keys it did not change from a stale snapshot — a
//! concurrent writer's newer values for other keys survive. The
//! preference keys are independent settings, so there is no cross-key
//! snapshot consistency to preserve: each single-key merge is atomic on
//! its own (temp file + rename + `sync_all`), and a crash can at worst
//! leave a mix of per-key generations, never a torn document.
include!("preferences/next_temp_id.rs");
include!("preferences/store_at_preserves_unrelated_keys_and_leaves_no_temporary_file.rs");
