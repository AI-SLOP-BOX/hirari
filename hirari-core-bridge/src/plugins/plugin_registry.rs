//! Shim: the plugin compatibility registry implementation lives in
//! the `amekit-plugin-catalog` crate (AmeKit/plugin-catalog); this
//! module re-exports it so existing `crate::plugin_registry::*` call
//! sites keep working unchanged.

pub use amekit_plugin_catalog::plugin_registry::*;
