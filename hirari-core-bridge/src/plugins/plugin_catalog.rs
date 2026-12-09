//! Installed third-party instruments exposed through Hirari's plugin rack.
//!
//! The catalog is deliberately control-plane only: discovery and alias
//! resolution happen off the audio thread, while instantiation is delegated
//! to the existing sandbox host.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    pub format: String,
    pub path: String,
    pub installed: bool,
    pub sandboxed: bool,
    pub capability: String,
    /// Content identity used to invalidate stale project/plugin caches.
    pub binary_hash: String,
    pub binary_bytes: u64,
    pub modified_unix_seconds: u64,
    /// Persisted by binary hash, so replacing/upgrading a plugin naturally
    /// creates a new admission identity instead of inheriting old quarantine.
    pub quarantined: bool,
    /// Stable browser metadata used by CLI/UI filtering.
    pub tags: Vec<String>,
    pub favorite: bool,
    /// Descriptor-reported vendor (CLAP descriptor / VST3 class
    /// info). Additive: old catalog JSON without the field parses
    /// with the empty default, and the filesystem-only catalog scan
    /// leaves it empty — only a probe-consumer
    /// (`apply_probe_metadata`) fills it, so empty honestly means
    /// "not reported", never a guessed vendor.
    #[serde(default)]
    pub vendor: String,
    /// Descriptor-reported version; same empty-means-unreported
    /// semantics as `vendor`.
    #[serde(default)]
    pub version: String,
    /// Architecture the plug-in was probed under (host arch string
    /// from the worker probe); empty when never probed.
    #[serde(default)]
    pub architecture: String,
    /// Bitness the plug-in was probed under (32/64); 0 = not probed.
    #[serde(default)]
    pub bitness: u8,
}

/// Host-facing contract for the two common third-party synths.  This is kept
/// separate from `InstalledPlugin` so discovery remains format-agnostic while
/// the instrument lane can still expose a stable MIDI/state interface.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InstrumentProfile {
    pub id: String,
    pub aliases: Vec<String>,
    pub formats: Vec<String>,
    pub midi_input: bool,
    pub midi_channels: u8,
    pub parameter_automation: bool,
    pub state_save_restore: bool,
    pub sidechain_input: bool,
    /// This is a capability template, not proof that a binary is installed
    /// or that the current host successfully opened it.
    pub verification_status: String,
}

/// Returns the complete identity for state/UI caches. A plugin upgrade or a
/// schema bump must produce a different key even when the host has not yet
/// rescanned the binary contents.
pub fn plugin_cache_identity(
    plugin_id: &str,
    plugin_version: &str,
    binary_hash: &str,
    state_schema_version: u32,
    gui_state_schema_version: u32,
) -> Option<String> {
    if plugin_id.trim().is_empty()
        || plugin_version.trim().is_empty()
        || binary_hash.len() != 64
        || !binary_hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        || state_schema_version == 0
        || gui_state_schema_version == 0
        || plugin_id.contains('\0')
        || plugin_version.contains('\0')
    {
        return None;
    }
    Some(format!(
        "{plugin_id}@{plugin_version}#bin-{binary_hash}:state-{state_schema_version}:gui-{gui_state_schema_version}"
    ))
}

pub fn instrument_profiles() -> Vec<InstrumentProfile> {
    vec![
        InstrumentProfile {
            id: "vital".into(),
            aliases: vec!["Vital".into(), "Vital Synth".into()],
            formats: vec!["clap".into(), "vst3".into(), "au".into()],
            midi_input: true,
            midi_channels: 16,
            parameter_automation: true,
            state_save_restore: true,
            sidechain_input: true,
            verification_status: "template_unverified".into(),
        },
        InstrumentProfile {
            id: "surge_xt".into(),
            aliases: vec!["Surge XT".into(), "Surge".into()],
            formats: vec!["clap".into(), "vst3".into(), "au".into()],
            midi_input: true,
            midi_channels: 16,
            parameter_automation: true,
            state_save_restore: true,
            sidechain_input: true,
            verification_status: "template_unverified".into(),
        },
    ]
}

pub fn recommended_plugins() -> serde_json::Value {
    serde_json::json!([
        {"id":"hirari.internal.compressor","use":"vocal","reason":"smooth level control"},
        {"id":"hirari.internal.deesser","use":"vocal","reason":"reduce sibilance"},
        {"id":"hirari.internal.reverb","use":"space","reason":"add room or plate-like ambience"},
        {"id":"hirari.internal.delay","use":"space","reason":"tempo-synced echoes"},
        {"id":"hirari.internal.limiter","use":"master","reason":"protect the output from clipping"}
    ])
}

#[cfg(test)]
mod cache_identity_tests {
    use super::plugin_cache_identity;

    #[test]
    fn plugin_version_and_schema_changes_invalidate_identity() {
        let hash = "a".repeat(64);
        let v1 = plugin_cache_identity("vital", "1.5.5", &hash, 1, 1).unwrap();
        let v2 = plugin_cache_identity("vital", "1.5.6", &hash, 1, 1).unwrap();
        let gui = plugin_cache_identity("vital", "1.5.5", &hash, 1, 2).unwrap();
        assert_ne!(v1, v2);
        assert_ne!(v1, gui);
        assert!(plugin_cache_identity("vital", "1", "bad", 1, 1).is_none());
    }
}

include!("plugin_catalog_scan.rs");

include!("plugin_catalog_collections.rs");

fn valid_collection_token(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= 256
        && !value.contains('\0')
        && !value.contains('/')
        && !value.contains('\\')
}

fn valid_collection_name(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 128 && !value.contains('\0')
}

fn valid_folder(folder: &[String]) -> bool {
    folder.len() <= 16
        && folder
            .iter()
            .all(|part| valid_collection_name(part) && part != "." && part != "..")
}

pub fn json() -> String {
    let capabilities = worker_capabilities();
    let favorites = favorite_set()
        .lock()
        .map(|set| set.clone())
        .unwrap_or_default();
    let mut plugins = vec![
        InstalledPlugin {
            id: "hirari.internal.limiter".into(),
            name: "Hirari Limiter".into(),
            format: "internal".into(),
            path: "Hirari/Limiter".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime dynamics".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["dynamics".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
        InstalledPlugin {
            id: "hirari.internal.compressor".into(),
            name: "Hirari Compressor".into(),
            format: "internal".into(),
            path: "Hirari/Compressor".into(),
            installed: true,
            sandboxed: false,
            capability: "native realtime dynamics · assistant-ready".into(),
            binary_hash: "builtin".into(),
            binary_bytes: 0,
            modified_unix_seconds: 0,
            quarantined: false,
            tags: vec!["dynamics".into(), "internal".into()],
            favorite: false,
            vendor: "Hirari".into(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        },
    ];
    plugins.extend(scan());
    for plugin in &mut plugins {
        plugin.favorite = favorites.contains(&plugin.id);
    }
    serde_json::json!({
        "ok": true,
        "plugins": plugins,
        "instrument_profiles": instrument_profiles(),
        "recommended": recommended_plugins(),
        "worker_capabilities": capabilities,
        "openutau": crate::openutau::status(),
    })
    .to_string()
}

#[cfg(test)]
mod catalog_metadata_tests {
    use super::InstalledPlugin;

    /// A catalog document written before vendor/version/architecture/
    /// bitness existed must still parse, with the new fields at their
    /// empty/0 defaults, and favorites matching by id/path must be
    /// unaffected by the additive fields.
    #[test]
    fn old_catalog_json_without_metadata_fields_still_parses() {
        let old_json = "{\"id\":\"vital.clap.abc\",\"name\":\"Vital\",\"format\":\"clap\",\
            \"path\":\"/plugins/Vital.clap\",\"installed\":true,\"sandboxed\":true,\
            \"capability\":\"sandbox-ready\",\"binary_hash\":\"deadbeef\",\"binary_bytes\":42,\
            \"modified_unix_seconds\":7,\"quarantined\":false,\"tags\":[\"clap\"],\
            \"favorite\":true}";
        let parsed: InstalledPlugin =
            serde_json::from_str(old_json).expect("old catalog JSON must parse");
        assert_eq!(parsed.id, "vital.clap.abc");
        assert_eq!(parsed.path, "/plugins/Vital.clap");
        assert!(parsed.favorite);
        assert_eq!(parsed.vendor, "");
        assert_eq!(parsed.version, "");
        assert_eq!(parsed.architecture, "");
        assert_eq!(parsed.bitness, 0);
        // Favorites are matched by catalog id (path keying rides on
        // the same record): the parsed record round-trips with its
        // identity fields intact and the new fields present-but-empty.
        let encoded = serde_json::to_string(&parsed).expect("re-encode");
        assert!(encoded.contains("\"vendor\":\"\""), "{encoded}");
        assert!(encoded.contains("\"bitness\":0"), "{encoded}");
        let reparsed: InstalledPlugin =
            serde_json::from_str(&encoded).expect("new catalog JSON must parse");
        assert_eq!(reparsed, parsed);
    }

    #[test]
    fn catalog_json_with_probe_metadata_keeps_the_reported_values() {
        let json = "{\"id\":\"vital.clap.abc\",\"name\":\"Vital\",\"format\":\"clap\",\
            \"path\":\"/plugins/Vital.clap\",\"installed\":true,\"sandboxed\":true,\
            \"capability\":\"sandbox-ready\",\"binary_hash\":\"deadbeef\",\"binary_bytes\":42,\
            \"modified_unix_seconds\":7,\"quarantined\":false,\"tags\":[\"clap\"],\
            \"favorite\":false,\"vendor\":\"Matt Tytel\",\"version\":\"1.5.5\",\
            \"architecture\":\"x86_64\",\"bitness\":64}";
        let parsed: InstalledPlugin = serde_json::from_str(json).expect("new catalog JSON parses");
        assert_eq!(parsed.vendor, "Matt Tytel");
        assert_eq!(parsed.version, "1.5.5");
        assert_eq!(parsed.architecture, "x86_64");
        assert_eq!(parsed.bitness, 64);
    }
}

include!("plugin_catalog_tests.rs");
