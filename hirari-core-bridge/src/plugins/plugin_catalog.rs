//! Shim: the plugin catalog implementation lives in the
//! `amekit-plugin-catalog` crate (AmeKit/plugin-catalog); this module
//! re-exports it so existing `crate::plugin_catalog::*` call sites
//! keep working unchanged.
//!
//! The one local item is `json()`: the catalog document carries a
//! Hirari-specific `"openutau"` status field that the standalone
//! catalog crate cannot know about, so the shim supplies
//! `crate::openutau::status()` through the catalog's
//! `json_with_openutau` entry point.

pub use amekit_plugin_catalog::plugin_catalog::*;

/// The installed-plugin catalog document, with Hirari's OpenUTAU
/// status embedded (see module docs).
pub fn json() -> String {
    amekit_plugin_catalog::plugin_catalog::json_with_openutau(
        serde_json::to_value(crate::openutau::status()).unwrap_or_default(),
    )
}
