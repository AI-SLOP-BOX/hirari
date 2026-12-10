//! Shim: the plugin cache-path resolution lives in the
//! `amekit-plugin-catalog` crate (AmeKit/plugin-catalog); this module
//! re-exports it so existing `crate::plugin_cache_path::*` call sites
//! keep working unchanged.

pub use amekit_plugin_catalog::plugin_cache_path::*;
