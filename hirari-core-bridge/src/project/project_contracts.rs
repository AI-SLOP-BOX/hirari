//! Persisted seams for the next generation of the project model.
//!
//! These types deliberately describe control-plane state only.  They do not
//! instantiate plugins or perform audio work, which keeps project hydration,
//! undo, offline rendering, and real-time processing independently evolvable.
include!("project_contracts/project_contract_version.rs");
include!("project_contracts/stamp_plugin_editor_open.rs");
include!("project_contracts/validate.rs");
include!("project_contracts/max_track_color.rs");
include!("project_contracts/probe_identity_lexical_alias_forms_share_one_key.rs");
