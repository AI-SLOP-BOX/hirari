//! Persisted seams for the next generation of the project model.
//!
//! These types deliberately describe control-plane state only.  They do not
//! instantiate plugins or perform audio work, which keeps project hydration,
//! undo, offline rendering, and real-time processing independently evolvable.
include!("project_contracts_parts/part_001.rs");
include!("project_contracts_parts/part_002.rs");
include!("project_contracts_parts/part_003.rs");
include!("project_contracts_parts/part_004.rs");
include!("project_contracts_parts/part_005.rs");
