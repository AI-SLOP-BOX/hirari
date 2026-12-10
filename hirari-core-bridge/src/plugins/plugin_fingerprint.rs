//! Shim: the plugin content-fingerprint implementation lives in the
//! `amekit-plugin-catalog` crate (AmeKit/plugin-catalog); this module
//! re-exports it so existing `crate::plugin_fingerprint::*` call
//! sites keep working unchanged.

pub use amekit_plugin_catalog::plugin_fingerprint::*;
