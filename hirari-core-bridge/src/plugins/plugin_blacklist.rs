//! Shim: the scan-cache blacklist implementation lives in the
//! `amekit-plugin-catalog` crate (AmeKit/plugin-catalog); this module
//! re-exports it so existing `crate::plugin_blacklist::*` call sites
//! (including the `hirari_plugin_scan_cache_*` C exports) keep
//! working unchanged.

pub use amekit_plugin_catalog::plugin_blacklist::*;
