//! Persisted seams for the next generation of the project model.
//!
//! These types deliberately describe control-plane state only.  They do not
//! instantiate plugins or perform audio work, which keeps project hydration,
//! undo, offline rendering, and real-time processing independently evolvable.

use crate::mpe::{NoteExpressionParameter, NoteExpressionPoint};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const PROJECT_CONTRACT_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PluginFormat {
    Clap,
    Vst3,
    AudioUnit,
    BuiltIn,
}

/// One declarative unit inside a built-in device. This is the branch of the
/// project document an AI editor may touch; everything else in the document
/// (opaque third-party plugins especially) is off limits by contract.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BuiltinUnit {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub parameters: std::collections::BTreeMap<String, f64>,
}

/// One edge between two unit ports. Ports are named `"{unit_id}:{port}"` in
/// the unit's namespace; the edge references exactly one outgoing port.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BuiltinLink {
    pub from: String,
    pub to: String,
}

/// The declarative graph of a built-in device. External plug-ins never carry
/// this branch; their state stays an opaque, checksummed base64 blob.
/// `deny_unknown_fields` makes the AI edit boundary strict: unknown keys in
/// this branch fail at load instead of being silently dropped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BuiltinDataflow {
    pub units: Vec<BuiltinUnit>,
    pub links: Vec<BuiltinLink>,
}

/// One probe-reported plug-in audio output bus. Field-for-field the
/// `--params` probe manifest entry; `layout` is the probe's layout
/// guess string (`stereo`/`mono`/`custom`/`unknown`) and `bus_type`
/// its bus-type name (`main`/`aux`/`unknown`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginOutputBusContract {
    pub index: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub channels: u32,
    #[serde(default)]
    pub layout: String,
    #[serde(default)]
    pub speaker_arrangement: u64,
    #[serde(default)]
    pub bus_type: String,
    #[serde(default)]
    pub flags: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginInstanceContract {
    pub instance_id: String,
    #[serde(default)]
    pub track_id: u32,
    #[serde(default)]
    pub slot_index: u32,
    pub format: PluginFormat,
    pub bundle_path: String,
    pub plugin_id: String,
    #[serde(default)]
    pub bus_layout: Vec<String>,
    /// Probe-reported audio output buses for this plug-in binary
    /// (the `--params` probe manifest: index/name/channels/layout/
    /// speaker arrangement/bus type/flags), captured at insert or
    /// first display and carried through save/load so the strip can
    /// show the bus list offline. Empty means unknown — non-VST3
    /// formats and failed probes report no buses, never a guess.
    /// Advisory metadata only: no audio routing consumes it yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_buses: Vec<PluginOutputBusContract>,
    /// Component identifiers for multi-component formats.
    #[serde(default)]
    pub component_ids: Vec<String>,
    #[serde(default)]
    pub input_channels: u16,
    #[serde(default)]
    pub output_channels: u16,
    #[serde(default)]
    pub sidechain_channels: u16,
    #[serde(default)]
    pub parameter_ids: Vec<String>,
    #[serde(default)]
    pub parameter_values: Vec<f32>,
    #[serde(default)]
    pub latency_samples: u32,
    #[serde(default)]
    pub state_blob: Vec<u8>,
    #[serde(default)]
    pub gui_state: Vec<u8>,
    /// Whether this instance's native editor was attached (open)
    /// when the project was saved. The host owns no editor window:
    /// the plug-in's child view attaches under the main window when
    /// the host publishes its native parent handle, so this flag is
    /// the only per-instance open/closed state a save can carry.
    /// `false` (never attached, or unknown) is omitted from JSON,
    /// so legacy documents resave byte-identically; on load the
    /// shell re-publishes the parent handle for flagged sandbox
    /// slots, re-attaching their editors without a manual step.
    #[serde(default, skip_serializing_if = "is_false")]
    pub editor_open: bool,
    #[serde(default)]
    pub bypassed: bool,
    #[serde(default)]
    pub offline: bool,
    #[serde(default)]
    pub quarantined: bool,
    /// Fingerprint captured at admission time.  Empty is allowed for legacy
    /// projects and means the instance must be re-admitted before trusting a
    /// cached state blob.
    #[serde(default)]
    pub binary_hash: String,
    #[serde(default)]
    pub capability: String,
    /// Descriptor-reported plug-in vendor (the `--params` probe's
    /// `vendor` field, e.g. the CLAP descriptor's vendor or the VST3
    /// class-info manufacturer), captured at probe/insert time and
    /// carried through save/load so the portable cross-OS relink can
    /// discriminate same-name+format builds from different vendors.
    /// `None` means unreported (legacy projects, never-probed or
    /// missing-at-save binaries) and is omitted from JSON, so legacy
    /// documents resave byte-identically; the relink matcher treats
    /// `None` exactly like today's name+format-only identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    #[serde(default)]
    pub plugin_version: String,
    #[serde(default)]
    pub architecture: String,
    #[serde(default)]
    pub state_schema_version: u32,
    #[serde(default)]
    pub state_generation: u64,
    /// Declarative units and links for built-in devices. Absent for
    /// third-party plug-ins; external plug-in state is opaque and untouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<BuiltinDataflow>,
}

/// Process-wide output-bus manifest cache keyed by bundle path
/// string. The manifest is a property of the plug-in binary (the
/// probe answers per binary, not per instance), so one entry serves
/// every instance of that binary on every track. Entries are
/// populated by the probe consumer at insert/first display and by
/// project load (from the stored instance manifests), and consumed
/// by hydration-from-engine so a save re-emits the manifest the
/// document already carried instead of dropping it to unknown.
fn output_bus_manifest_registry(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, Vec<PluginOutputBusContract>>> {
    static REGISTRY: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, Vec<PluginOutputBusContract>>>,
    > = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Records (or, for an empty manifest, clears) the known output-bus
/// manifest for `path`. Empty paths are ignored: an unknown binary
/// location must never alias another plug-in's manifest.
pub(crate) fn register_plugin_output_buses(path: &str, buses: Vec<PluginOutputBusContract>) {
    if path.trim().is_empty() {
        return;
    }
    let mut registry = output_bus_manifest_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if buses.is_empty() {
        registry.remove(path);
    } else {
        registry.insert(path.to_owned(), buses);
    }
}

/// The registered output-bus manifest for `path`, or empty when the
/// binary was never probed (or its probe reported no buses).
pub(crate) fn plugin_output_buses_for_path(path: &str) -> Vec<PluginOutputBusContract> {
    output_bus_manifest_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(path)
        .cloned()
        .unwrap_or_default()
}

/// Probe-reported descriptor identity of one plug-in binary: vendor
/// (when the probe reported one) and version (empty when unreported).
/// `vendor` is fed to the portable relink matcher, which compares it
/// only when both sides report one; `version` is persisted for
/// diagnostics/future use and is deliberately not compared by the
/// matcher (a different-OS build of the same version still differs
/// in hash/arch, so requiring version equality would defeat the
/// portable fallback — see `lib_runtime_sandbox.rs`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PluginProbeIdentity {
    pub vendor: Option<String>,
    pub version: String,
    /// Content hash of the binary this identity was probed/seeded
    /// from, when the registration site had one (probe paths compute
    /// it via the catalog's `binary_hash_for_path`, load seeding
    /// threads the stored instance hash). `None` is a legacy /
    /// hash-less entry: it carries no binding and stamps any
    /// candidate (see `plugin_probe_identity_for_path_and_hash`).
    pub binary_hash: Option<String>,
}

/// Cleans one probe-reported identity string, or `None` when it must
/// be treated as unreported: blank, over the 256-byte contract cap,
/// carrying any control character, or the registry's `unknown`
/// sentinel. An invalid vendor is dropped rather than truncated or
/// sanitized into a guess — a wrong vendor could refuse the right
/// plug-in, an absent one only loses discrimination.
pub(crate) fn clean_plugin_probe_identity_text(value: &str) -> Option<String> {
    let text = value.trim();
    (!text.is_empty()
        && text.len() <= 256
        && !text.chars().any(|character| character.is_control())
        && !text.eq_ignore_ascii_case("unknown"))
    .then(|| text.to_owned())
}

/// Cleans one candidate binary hash for registry binding, or `None`
/// when it must be treated as absent: blank, over the 256-byte cap,
/// or carrying any control character. Present hashes are trimmed and
/// lowercased (catalog hashes are lowercase hex, so case is not
/// identity). The hash *format* is deliberately not validated here —
/// equality is exact after this cleaning, mirroring the stored-hash
/// comparisons elsewhere.
fn clean_plugin_probe_binary_hash(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| {
            !text.is_empty()
                && text.len() <= 256
                && !text.chars().any(|character| character.is_control())
        })
        .map(str::to_ascii_lowercase)
}

/// Renders a resolved path as a registry key, with no trailing
/// separator (the root itself keeps its separator).
fn probe_registry_key_string(path: std::path::PathBuf) -> String {
    let text = path.to_string_lossy().into_owned();
    let stripped = text.trim_end_matches(std::path::MAIN_SEPARATOR);
    if stripped.is_empty() {
        std::path::MAIN_SEPARATOR.to_string()
    } else {
        stripped.to_owned()
    }
}

/// Canonical registry key for one bundle path, applied identically
/// at registration and at lookup so alias spellings of one binary
/// share one entry: a leading bare `~` expands from `$HOME`/
/// `%USERPROFILE%` (bare `~user` forms are not expanded); an
/// existing path is `fs::canonicalize`d (resolving symlinks, `.`/
/// `..`, and platform aliases such as macOS `/tmp` vs
/// `/private/tmp`); a non-existent path canonicalizes its nearest
/// existing ancestor and appends the remainder with lexical
/// `.`/`..` resolution. Only when no ancestor canonicalizes does
/// the key fall back to a purely lexical absolute form (relative
/// paths joined onto the current directory, components normalized
/// lexically, trailing separators stripped). Blank paths key to
/// the empty string, which registration never inserts.
fn normalized_plugin_probe_registry_key(path: &str) -> String {
    use std::path::Component;
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let expanded: std::borrow::Cow<'_, str> =
        if trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\") {
            std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .ok()
                .filter(|home| !home.trim().is_empty())
                .map(|home| {
                    format!(
                        "{}{}",
                        home.trim_end_matches(['/', '\\']),
                        &trimmed[1..]
                    )
                })
                .map_or(std::borrow::Cow::Borrowed(trimmed), std::borrow::Cow::Owned)
        } else {
            std::borrow::Cow::Borrowed(trimmed)
        };
    let expanded_path = std::path::Path::new(expanded.as_ref());
    if let Ok(canonical) = std::fs::canonicalize(expanded_path) {
        return probe_registry_key_string(canonical);
    }
    for ancestor in expanded_path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let Ok(canonical) = std::fs::canonicalize(ancestor) else {
            continue;
        };
        let Ok(remainder) = expanded_path.strip_prefix(ancestor) else {
            continue;
        };
        let mut resolved = canonical;
        for component in remainder.components() {
            match component {
                Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::Normal(part) => resolved.push(part),
            }
        }
        return probe_registry_key_string(resolved);
    }
    let absolute = if expanded_path.is_absolute() {
        expanded_path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(expanded_path))
            .unwrap_or_else(|_| expanded_path.to_path_buf())
    };
    let mut resolved = std::path::PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(part) => resolved.push(part),
        }
    }
    if resolved.as_os_str().is_empty() {
        return expanded.into_owned();
    }
    probe_registry_key_string(resolved)
}

/// Process-wide probe-identity cache keyed by canonical bundle
/// path (see [`normalized_plugin_probe_registry_key`]), mirroring
/// [`output_bus_manifest_registry`]: descriptor identity is a
/// property of the plug-in binary, so one entry serves every
/// instance of that binary. Entries are populated by the probe
/// consumer at insert/first display and by project load (from the
/// stored instance identities), and consumed by the save-time stamp
/// (`stamp_plugin_probe_identities`) so a save re-emits the identity
/// the document already carried instead of dropping it to unknown.
/// An entry may also bind the probed binary's content hash; the
/// stamp then refuses the entry for a candidate whose hash is
/// present and differs, so a binary replaced at the same path (or a
/// foreign instance imported at that path) cannot inherit the
/// earlier binary's vendor.
fn plugin_probe_identity_registry(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, PluginProbeIdentity>> {
    static REGISTRY: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, PluginProbeIdentity>>,
    > = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Merges one probe report into the registered identity for `path`
/// (blank paths are ignored: an unknown binary location must never
/// alias another plug-in's identity). Fields the report does not
/// carry leave the registered value untouched — mirroring
/// `apply_probe_metadata`, a probe that omits vendor (AU) must not
/// erase a vendor an earlier probe or the loaded document reported.
/// This legacy form registers no hash binding; hash-aware callers
/// use [`register_plugin_probe_identity_with_hash`].
pub(crate) fn register_plugin_probe_identity(
    path: &str,
    vendor: Option<&str>,
    version: &str,
) {
    register_plugin_probe_identity_with_hash(path, vendor, version, None);
}

/// Hash-binding form of [`register_plugin_probe_identity`]: merges
/// one probe/seed report plus the reporting binary's content hash
/// (`binary_hash`, cleaned by [`clean_plugin_probe_binary_hash`];
/// `None` leaves any registered binding untouched, the legacy
/// behavior). A present hash that differs from the registered one
/// means the binary at this path was replaced (or a foreign
/// instance was seeded at it): the previously registered
/// vendor/version described the old binary, so they are cleared
/// before this report's fields merge — even when this report
/// carries no identity fields of its own, leaving a hash-only entry
/// that stamps nothing. A report with no vendor, no version, and no
/// hash is a no-op, as before.
pub(crate) fn register_plugin_probe_identity_with_hash(
    path: &str,
    vendor: Option<&str>,
    version: &str,
    binary_hash: Option<&str>,
) {
    if path.trim().is_empty() {
        return;
    }
    let vendor = vendor.and_then(clean_plugin_probe_identity_text);
    let version = clean_plugin_probe_identity_text(version).unwrap_or_default();
    let binary_hash = clean_plugin_probe_binary_hash(binary_hash);
    if vendor.is_none() && version.is_empty() && binary_hash.is_none() {
        return;
    }
    let key = normalized_plugin_probe_registry_key(path);
    let mut registry = plugin_probe_identity_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = registry.entry(key).or_default();
    if let Some(new_hash) = &binary_hash {
        if entry
            .binary_hash
            .as_deref()
            .is_some_and(|existing| existing != new_hash)
        {
            entry.vendor = None;
            entry.version.clear();
        }
        entry.binary_hash = Some(new_hash.clone());
    }
    if vendor.is_some() {
        entry.vendor = vendor;
    }
    if !version.is_empty() {
        entry.version = version;
    }
}

/// Drops the registered probe identity for `path` (under the same
/// canonical key registration and lookup use). Exists for tests
/// and teardown symmetry; production registration only merges.
pub(crate) fn clear_plugin_probe_identity(path: &str) {
    plugin_probe_identity_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&normalized_plugin_probe_registry_key(path));
}

/// The registered probe identity for `path`, or `None` when the
/// binary was never probed (or no probe reported identity fields).
/// Hash-blind: it returns the entry even when the entry carries a
/// hash binding; the save-time stamp uses the hash-aware form.
pub(crate) fn plugin_probe_identity_for_path(path: &str) -> Option<PluginProbeIdentity> {
    plugin_probe_identity_for_path_and_hash(path, None)
}

/// The registered probe identity for `path` as seen by a candidate
/// carrying `binary_hash` (the instance's stored/computed hash).
/// When both the entry and the candidate carry a (cleaned) hash and
/// they differ, the entry describes a different binary than the
/// candidate — a replaced binary, or a foreign instance at the same
/// path — and the lookup is a miss. A hash-less entry (legacy) and
/// a hash-less candidate both still hit: neither side can be
/// discriminated, which is exactly the pre-binding behavior.
pub(crate) fn plugin_probe_identity_for_path_and_hash(
    path: &str,
    binary_hash: Option<&str>,
) -> Option<PluginProbeIdentity> {
    let entry = plugin_probe_identity_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&normalized_plugin_probe_registry_key(path))
        .cloned()?;
    let candidate_hash = clean_plugin_probe_binary_hash(binary_hash);
    if let (Some(registered), Some(candidate)) = (entry.binary_hash.as_deref(), candidate_hash.as_deref()) {
        if registered != candidate {
            return None;
        }
    }
    Some(entry)
}

/// Stamps probe-reported vendor/version onto freshly derived plugin
/// instances at save time. Hydration rebuilds `plugin_instances`
/// from live tracks, so without this the identity captured at
/// probe/insert (or carried from the loaded document) would drop
/// to unknown on the first save. Precedence per instance matches
/// the stored-identity rule hydration already applies to hash/id:
/// a missing-plugin placeholder record for the slot is
/// authoritative (it is the stored identity re-emitted verbatim),
/// then the path-keyed probe registry, then whatever the instance
/// already carries (a seeded/loaded document). Candidates are
/// cleaned with [`clean_plugin_probe_identity_text`]; an absent
/// candidate never overwrites a present value with an unknown.
/// The registry tier is hash-bound: an entry whose registered
/// binary hash differs from the instance's present `binary_hash`
/// is a miss (the binary at that path changed, or this instance is
/// a foreign import at the same path), while the placeholder tier
/// above it stays authoritative regardless of hash — precedence
/// itself is unchanged.
pub(crate) fn stamp_plugin_probe_identities(
    plugins: &mut [PluginInstanceContract],
    placeholders: &[crate::project::MissingPluginPlaceholder],
) {
    for plugin in plugins.iter_mut() {
        let placeholder = placeholders.iter().find(|entry| {
            entry.track_id == plugin.track_id
                && entry.slot == plugin.slot_index
                && entry.stored_path == plugin.bundle_path
        });
        let mut vendor = placeholder
            .and_then(|entry| entry.vendor.as_deref())
            .and_then(clean_plugin_probe_identity_text);
        let mut version = placeholder
            .and_then(|entry| clean_plugin_probe_identity_text(&entry.plugin_version))
            .unwrap_or_default();
        if vendor.is_none() || version.is_empty() {
            if let Some(identity) = plugin_probe_identity_for_path_and_hash(
                &plugin.bundle_path,
                Some(plugin.binary_hash.as_str()),
            ) {
                if vendor.is_none() {
                    vendor = identity.vendor;
                }
                if version.is_empty() {
                    version = identity.version;
                }
            }
        }
        if let Some(vendor) = vendor {
            plugin.vendor = Some(vendor);
        }
        if !version.is_empty() {
            plugin.plugin_version = version;
        }
    }
}

/// Identity of the plug-in instance an editor-open stash entry
/// was seeded for. The stash is keyed by `(track_id, slot_index)`
/// like the GUI-state stash, so without recording *which* plug-in
/// the open intent belongs to, removing/replacing/moving the
/// plug-in in that slot stamped `editor_open:true` onto whatever
/// instance now occupies it — an unrelated plug-in (including a
/// built-in, whose flag the load seed then drops: pure churn)
/// auto-opened on reload. Captured from the loaded instance at
/// seed/commit time and from the derived instance for
/// live-attached union entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PluginEditorOpenIdentity {
    pub plugin_id: String,
    pub binary_hash: String,
}

impl PluginEditorOpenIdentity {
    pub(crate) fn from_instance(instance: &PluginInstanceContract) -> Self {
        Self {
            plugin_id: instance.plugin_id.clone(),
            binary_hash: instance.binary_hash.clone(),
        }
    }

    /// Whether the plug-in currently identified by
    /// `(plugin_id, binary_hash)` is the one this entry was seeded
    /// for.
    ///
    /// Both hashes present: equality decides — a byte-identical
    /// binary is the same plug-in even if renamed/moved (portable
    /// relink), and differing hashes never match, even on a
    /// plugin-id match.
    ///
    /// Exactly one hash empty: never a match. `plugin_id` cannot
    /// rescue the comparison: hydration derives it from the bundle
    /// path's file stem, so a same-stem replacement binary carries
    /// the very same id. The audited trigger (round-34 P3-4) was a
    /// legacy document whose seeded hash is empty (pre-hash-field
    /// documents, or a missing-plugin placeholder with no stored
    /// hash) stamping open intent onto a different binary now
    /// occupying the same-stem slot, hashed at scan time; the
    /// mirror case (seeded hash present, current hash empty
    /// because the binary could not be hashed) had the same hole.
    /// Declared trade-off: fail closed. A legitimate legacy intent
    /// is lost once on the first save after upgrade (the entry is
    /// pruned and stamps closed; reopening the editor live-unions
    /// the current identity, which later saves preserve) rather
    /// than risk auto-opening a replacement on reload. Without a
    /// seeded hash, same-stem same-binary and same-stem
    /// replacement are indistinguishable, so no id-based rule can
    /// keep both.
    ///
    /// Both hashes empty: match on a non-empty equal plugin id.
    /// This is the missing-binary placeholder case (nothing is
    /// hashed on either side), where the stored identity is all
    /// there is and the intent must survive to re-emit verbatim.
    pub(crate) fn matches_plugin_identity(&self, plugin_id: &str, binary_hash: &str) -> bool {
        if !self.binary_hash.is_empty() && !binary_hash.is_empty() {
            return self.binary_hash == binary_hash;
        }
        self.binary_hash.is_empty()
            && binary_hash.is_empty()
            && !self.plugin_id.is_empty()
            && self.plugin_id == plugin_id
    }

    /// Whether `instance` is the seeded plug-in. Built-in
    /// instances never match: they have no attachable editor, so
    /// stamping one would only churn (dropped by the load seed).
    pub(crate) fn matches_instance(&self, instance: &PluginInstanceContract) -> bool {
        instance.format != PluginFormat::BuiltIn
            && self.matches_plugin_identity(&instance.plugin_id, &instance.binary_hash)
    }

    /// Lightweight read-time check for the slots accessor, which
    /// identifies the live plug-in at a sandbox slot by path only:
    /// a missing-plugin placeholder path resolves to its stored
    /// identity (the full hash rule applies — the placeholder
    /// re-emits the stored hash), while any other path contributes
    /// only its file stem (the same derivation hydration uses for
    /// `plugin_id`) and no hash at all. The stamp rule therefore
    /// cannot run on the live-path branch (a one-sided empty
    /// candidate hash is exactly what "unknown at read time"
    /// means, and rejecting it would unpublish every hashed seed);
    /// stem equality is the read-time discriminator, stopping a
    /// replaced plug-in under a different stem from being
    /// attach-published in the first place. The authoritative
    /// hash check runs at stamp time (`matches_instance`), which
    /// prunes same-stem replacements whose hash differs — or
    /// whose seeded hash is empty — closed.
    pub(crate) fn matches_path(&self, path: &str) -> bool {
        if let Some(entry) = crate::project::missing_plugin_placeholder_for_path(path) {
            return self.matches_plugin_identity(&entry.plugin_id, &entry.binary_hash);
        }
        let stem = std::path::Path::new(path)
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        !self.plugin_id.is_empty() && self.plugin_id == stem
    }
}

/// The `(track_id, slot_index)` slots whose stored instance flags
/// its editor open, collected at load for the transactional
/// editor-open stash (mirroring the GUI-state stash): only
/// non-built-in instances can have an attachable editor, so a
/// `editor_open` flag on a built-in instance is dropped here
/// rather than re-attached or re-emitted.
pub(crate) fn plugin_editor_open_slots(
    plugins: &[PluginInstanceContract],
) -> std::collections::HashSet<(u32, u32)> {
    plugins
        .iter()
        .filter(|plugin| plugin.editor_open && plugin.format != PluginFormat::BuiltIn)
        .map(|plugin| (plugin.track_id, plugin.slot_index))
        .collect()
}

/// The seed-time identity map for `plugins`: slot → identity of
/// the flagged plug-in instance, with the same built-in/drop
/// rule as [`plugin_editor_open_slots`].
pub(crate) fn plugin_editor_open_identities(
    plugins: &[PluginInstanceContract],
) -> std::collections::HashMap<(u32, u32), PluginEditorOpenIdentity> {
    plugins
        .iter()
        .filter(|plugin| plugin.editor_open && plugin.format != PluginFormat::BuiltIn)
        .map(|plugin| {
            (
                (plugin.track_id, plugin.slot_index),
                PluginEditorOpenIdentity::from_instance(plugin),
            )
        })
        .collect()
}

/// Unions live-attached slots into the editor-open stash,
/// recording the *current* instance identity for slots that have
/// no entry yet (a plug-in whose editor the user opened this
/// session). A slot that already carries a seeded identity is
/// left untouched — overwriting it with whatever instance now
/// occupies the slot (e.g. an editor attach-published for a
/// replacement plug-in) would resurrect intent the stamp-time
/// identity check is about to prune; the seeded identity matches
/// only if it is still the same plug-in.
pub(crate) fn union_live_editor_open(
    open: &mut std::collections::HashMap<(u32, u32), PluginEditorOpenIdentity>,
    plugins: &[PluginInstanceContract],
    attached: &[(u32, u32)],
) {
    for &(track_id, slot_index) in attached {
        if open.contains_key(&(track_id, slot_index)) {
            continue;
        }
        if let Some(instance) = plugins
            .iter()
            .find(|plugin| plugin.track_id == track_id && plugin.slot_index == slot_index)
        {
            if instance.format != PluginFormat::BuiltIn {
                open.insert(
                    (track_id, slot_index),
                    PluginEditorOpenIdentity::from_instance(instance),
                );
            }
        }
    }
}

/// Stamps the (load-stashed ∪ live-attached) editor-open set onto
/// freshly derived instances at save time. Hydration rebuilds
/// `plugin_instances` from live tracks with `editor_open: false`,
/// so without this the attached state would drop on every save
/// and a reload would come back with every editor closed. A slot
/// absent from the set is stamped closed, which re-emits the
/// legacy omission (no `editor_open` key).
///
/// An entry stamps only when the instance now at its slot still
/// matches the seeded identity (see
/// [`PluginEditorOpenIdentity::matches_instance`]); entries whose
/// slot is gone or whose plug-in was replaced/moved are pruned
/// from `open` in place, so the active stash the caller writes
/// back carries no stale intent. Declared move semantics: open
/// intent does not travel with a moved plug-in (the entry stays
/// at the seeded slot) — at its new slot the plug-in is closed
/// unless the live-attached union added it this save.
/// Merges a stamp's prune decisions into the LIVE editor-open stash
/// (round-33 P3-2): `stamp_base` is the stash clone the stamp was
/// computed against, `stamped` is that clone after
/// `stamp_plugin_editor_open` pruned it. A live entry is dropped
/// only when the stamp pruned that exact identity (same identity in
/// the base, absent from the stamped clone); entries closed during
/// the compute window are already absent (never resurrected),
/// entries added or replaced during the window keep their current
/// identity for the next save to evaluate, and union additions that
/// survived the stamp join the live stash without overwriting a
/// concurrent live entry. Pure so the merge table is testable
/// without a concurrent-close fault seam.
pub(crate) fn apply_editor_open_stamp_writeback(
    live: &mut std::collections::HashMap<(u32, u32), PluginEditorOpenIdentity>,
    stamp_base: &std::collections::HashMap<(u32, u32), PluginEditorOpenIdentity>,
    stamped: &std::collections::HashMap<(u32, u32), PluginEditorOpenIdentity>,
) {
    live.retain(|key, identity| {
        let pruned_by_stamp = stamp_base.get(key) == Some(identity)
            && !stamped.contains_key(key);
        !pruned_by_stamp
    });
    for (key, identity) in stamped {
        if !stamp_base.contains_key(key) {
            live.entry(*key).or_insert_with(|| identity.clone());
        }
    }
}

pub(crate) fn stamp_plugin_editor_open(
    plugins: &mut [PluginInstanceContract],
    open: &mut std::collections::HashMap<(u32, u32), PluginEditorOpenIdentity>,
) {
    let mut matched = std::collections::HashSet::new();
    for plugin in plugins.iter_mut() {
        let key = (plugin.track_id, plugin.slot_index);
        plugin.editor_open = open
            .get(&key)
            .is_some_and(|identity| identity.matches_instance(plugin));
        if plugin.editor_open {
            matched.insert(key);
        }
    }
    open.retain(|key, _| matched.contains(key));
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MidiLearnMappingContract {
    pub mapping_id: String,
    pub device_id: String,
    pub channel: u8,
    pub controller: u16,
    pub target_instance_id: String,
    pub target_parameter_id: String,
    #[serde(default = "zero")]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    #[serde(default)]
    pub curve: f32,
    #[serde(default)]
    pub pickup: bool,
    #[serde(default)]
    pub macro_group: Option<String>,
}

/// A scheduled note is part of the project document, not transient engine
/// state. Keeping the primitive representation here lets every host surface
/// (GUI, CLI, history and reload) use the same validation rules.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MidiNoteContract {
    pub track_id: u32,
    /// Owning arrangement region. Zero keeps compatibility with legacy
    /// track-scoped MIDI notes that predate region ownership.
    #[serde(default)]
    pub region_id: u32,
    pub pitch: u8,
    /// Original MIDI channel (zero-based). The audio scheduler currently
    /// plays notes through their owning track, while MIDI import/export keeps
    /// this source channel for lossless file round trips.
    #[serde(default)]
    pub midi_channel: u8,
    /// Expression-map articulation identity carried into the realtime MIDI
    /// stream. Zero is the instrument's default articulation.
    #[serde(default)]
    pub articulation: u8,
    pub velocity: u8,
    pub start_sample: u64,
    pub length_samples: u64,
    /// Optional vocal lyric preserved by OpenUtau import. Ordinary MIDI
    /// notes keep this empty while sharing the same canonical timeline model.
    #[serde(default)]
    pub lyric: String,
    /// Optional per-note vocal articulation shared by OpenUtau and native
    /// vocal editors. Pitch offsets are stored in cents at normalized points.
    #[serde(default)]
    pub phoneme: String,
    #[serde(default)]
    pub pitch_curve_cents: Vec<i16>,
    #[serde(default)]
    pub vibrato_depth_cents: u16,
    /// Per-note vibrato rate in millihertz. Kept in the project contract so
    /// the piano-roll value survives native project save/reload without a UI
    /// sidecar being treated as authoritative.
    #[serde(default = "default_midi_vibrato_rate_millihz")]
    pub vibrato_rate_millihz: u16,
    #[serde(default)]
    pub portamento_samples: u32,
    #[serde(default = "default_note_probability")]
    pub probability: u8,
    #[serde(default = "default_note_repeat_count")]
    pub repeat_count: u16,
    /// Comp-lane take that captured this note during cycle recording
    /// (batch 420 foundation). Zero = untagged (legacy notes,
    /// single-pass recordings, or a since-removed take); playback
    /// ignores it until the comp note filter lands.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub take_id: u32,
    /// Notation voice (batch 453): 0 = voice 1 (the single-voice
    /// default every legacy note paints/blocks as); 1..=3 = voices
    /// 2..=4, which stem/beam independently in the score (odd voices
    /// stem up, even voices stem down). Playback ignores it — it is
    /// pure notation authorship, like `lyric`. Serialized only when
    /// nonzero, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub voice: u8,
    /// Grace (ornament) flag (batch 456): the note paints as a
    /// small slashed head in notation and never beams/chords/
    /// tuplets. Playback ignores it — it is pure notation
    /// authorship, like `voice`. Serialized only when true, so
    /// legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub grace: bool,
    /// Per-note stem-direction override (batch 479): `Some(true)`
    /// forces stem up, `Some(false)` forces stem down, `None`
    /// follows the voice/middle-line rules. Notation authorship
    /// only (playback ignores it); in a beamed group the FIRST
    /// member's override speaks for the whole beam (batch 507).
    /// Serialized only when set, so legacy documents stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stem_up: Option<bool>,
    /// Fermata (hold) mark (batch 495): notation authorship only
    /// (playback ignores it, like `voice`). Serialized only when
    /// true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fermata: bool,
    /// Volta (first/second ending) role (batch 566): 0 = none,
    /// 1 = first ending starts here, 2 = second ending starts
    /// here. Notation authorship only (playback ignores it);
    /// serialized only when nonzero, so legacy documents stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub volta: u8,
    /// Slur phrase start (batch 496): notation authorship only.
    /// Pairs with the next slur_end in the same staff/voice.
    #[serde(default, skip_serializing_if = "is_false")]
    pub slur_start: bool,
    /// Slur phrase end (batch 496).
    #[serde(default, skip_serializing_if = "is_false")]
    pub slur_end: bool,
    /// Hairpin (crescendo/decrescendo) span role (batch 498):
    /// 0 = none, 1 = crescendo start, 2 = crescendo end,
    /// 3 = decrescendo start, 4 = decrescendo end. A start pairs
    /// with the next same-direction end in the same staff/voice.
    /// Notation authorship only (playback ignores it, like
    /// `voice`); serialized only when nonzero, so legacy
    /// documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub hairpin: u8,
    /// Breath mark (batch 499): notation authorship only
    /// (playback ignores it, like `voice`). Serialized only when
    /// true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub breath: bool,
    /// Ottava span role (batch 502): 0 = none, 1 = 8va start,
    /// 2 = 8va end, 3 = 8vb start, 4 = 8vb end. Spanned notes
    /// DISPLAY an octave displaced (8va heads sit 7 diatonic
    /// steps lower; playback ignores it — it is pure notation
    /// authorship, like `voice`). Serialized only when nonzero,
    /// so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub ottava: u8,
    /// Ornament mark (batch 511): 0 = none, 1 = trill,
    /// 2 = turn, 3 = inverted turn, 4 = mordent (with stroke),
    /// 5 = inverted mordent, 6 = shake, 7 = schleifer.
    /// Notation authorship only
    /// (playback ignores it, like `voice`). Serialized only
    /// when nonzero, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub ornament: u8,
    /// Arpeggio mark (batch 514): the note's chord paints a
    /// wavy arpeggiation line. Notation authorship only
    /// (playback ignores it, like `voice`). Serialized only
    /// when true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub arpeggio: bool,
    /// Tremolo slash count (batch 516): 0 = none, 1..=3 =
    /// one/two/three diagonal slashes across the stem.
    /// Notation authorship only (playback ignores it, like
    /// `voice`). Serialized only when nonzero, so legacy
    /// documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub tremolo: u8,
    /// Glissando span start (batch 517): notation authorship
    /// only. Pairs with the next gliss_end in the same
    /// staff/voice. Serialized only when true, so legacy
    /// documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gliss_start: bool,
    /// Glissando span end (batch 517).
    #[serde(default, skip_serializing_if = "is_false")]
    pub gliss_end: bool,
    /// Cue note (batch 518): the note paints with a smaller
    /// head, like a cue-sized reminder. Notation authorship
    /// only (playback ignores it, like `voice`). Serialized
    /// only when true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cue: bool,
    /// Harmonic notehead (batch 519): the head paints as a
    /// diamond. Notation authorship only (playback ignores
    /// it, like `voice`). Serialized only when true, so
    /// legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub harmonic: bool,
    /// Fingering digit (batch 522): 0 = none, 1..=5 = the
    /// suggested finger, painted above the head. Notation
    /// authorship only (playback ignores it, like `voice`).
    /// Serialized only when nonzero, so legacy documents stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub fingering: u8,
    /// Laissez-vibrer (let-ring) mark (batch 526): an open arc
    /// opposite the stem. Notation authorship only (playback
    /// ignores it, like `voice`). Serialized only when true,
    /// so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub let_ring: bool,
    /// Slash notehead (batch 531): the head paints as a
    /// diagonal slash (rhythmic notation). Notation authorship
    /// only (playback ignores it, like `voice`). Serialized
    /// only when true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub slash_head: bool,
    /// String number (batch 532): 0 = none, 1..=6 = circled
    /// string digit. Notation authorship only (playback
    /// ignores it, like `voice`). Serialized only when
    /// nonzero, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub string_number: u8,
    /// Parenthesized note (batch 533): parentheses paint
    /// around the head (optional/editorial note). Notation
    /// authorship only (playback ignores it, like `voice`).
    /// Serialized only when true, so legacy documents stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub parenthesized: bool,
    /// Per-note expression curves (Note Expression / MPE editing): each
    /// entry pairs one parameter (Pitch, Pressure, Timbre or a MIDI
    /// controller 0..=127) with its points, ordered by `offset_samples`
    /// from the note start inside the note with normalized -1..=1 values.
    /// Playback ignores them in v1 (declared): this is project authorship
    /// that undo, save and reload preserve. Serialized only when set, so
    /// legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub note_expression: Vec<(NoteExpressionParameter, Vec<NoteExpressionPoint>)>,
}

/// MIDI messages emitted for an articulation at note-on or note-off.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExpressionMapOutput {
    KeySwitch {
        note: u8,
        velocity: u8,
        /// Zero means a latched switch (legacy behavior); positive values are
        /// released after this many 960-PPQN ticks.
        #[serde(default)]
        length_ticks: u32,
    },
    ProgramChange {
        bank_msb: Option<u8>,
        bank_lsb: Option<u8>,
        program: u8,
    },
    ControlChange {
        controller: u8,
        value: u8,
    },
    ChannelPressure {
        value: u8,
    },
    PitchBend {
        value: i16,
    },
}

impl ExpressionMapOutput {
    pub fn validate(&self) -> bool {
        match self {
            Self::KeySwitch {
                note,
                velocity,
                length_ticks,
            } => *note < 128 && (1..=127).contains(velocity) && *length_ticks <= 96_000,
            Self::ProgramChange {
                bank_msb,
                bank_lsb,
                program,
            } => {
                bank_msb.is_none_or(|value| value < 128)
                    && bank_lsb.is_none_or(|value| value < 128)
                    && *program < 128
            }
            Self::ControlChange { controller, value } => *controller < 128 && *value < 128,
            Self::ChannelPressure { value } => *value < 128,
            Self::PitchBend { value } => (-8192..=8191).contains(value),
        }
    }
}

/// A track-local MIDI articulation mapping. Messages are emitted on its
/// configured zero-based channel when notes carrying this ID start or end.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpressionMapEntry {
    pub articulation_id: u8,
    #[serde(default)]
    pub name: String,
    /// Read only when migrating early projects written by the first keyswitch editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyswitch_pitch: Option<u8>,
    #[serde(default)]
    pub channel: u8,
    /// Exclusive ExpressionMapPro direction group (0 keeps legacy ART-ID behavior).
    #[serde(default)]
    pub group: u8,
    #[serde(default)]
    pub outputs: Vec<ExpressionMapOutput>,
    /// MIDI messages sent when a note carrying this articulation ends.
    #[serde(default)]
    pub off_outputs: Vec<ExpressionMapOutput>,
    /// Messages sent when the active exclusive-group articulation changes.
    #[serde(default)]
    pub transition_off_outputs: Vec<ExpressionMapOutput>,
}

fn default_note_probability() -> u8 {
    100
}
fn default_note_repeat_count() -> u16 {
    1
}
fn note_expression_parameter_valid(parameter: NoteExpressionParameter) -> bool {
    match parameter {
        NoteExpressionParameter::Pitch
        | NoteExpressionParameter::Pressure
        | NoteExpressionParameter::Timbre => true,
        NoteExpressionParameter::Controller(controller) => controller < 128,
    }
}

fn default_midi_vibrato_rate_millihz() -> u16 {
    5_000
}

/// Persisted logical sidechain edge. Runtime audio buffers are intentionally
/// not serialized; hydration recreates the owned buffer publication from the
/// source and destination track identities.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidechainRouteContract {
    pub source_id: u32,
    pub destination_id: u32,
    pub plugin_index: u32,
    #[serde(default = "default_sidechain_tap_point")]
    pub tap_point: u32,
}

fn default_sidechain_tap_point() -> u32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeedbackRouteContract {
    pub source_id: u32,
    pub destination_id: u32,
    pub gain: f32,
}

/// An acyclic audio edge. Primary routes feed the track's output chain; sends
/// add a parallel tap to a bus. Both carry stable IDs and gain through JSON,
/// history, project hydration, and the compiled processing order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AudioRouteContract {
    pub source_id: u32,
    pub destination_id: u32,
    pub gain: f32,
    /// Parallel auxiliary send rather than the track's primary output route.
    #[serde(default)]
    pub send: bool,
    /// Selects the source tap before its fader; only meaningful for sends.
    #[serde(default)]
    pub pre_fader: bool,
    /// Source plug-in output-bus index for multi-output aux bindings
    /// (round-16 P1-1 remainder): `0` is the plug-in's main bus — the
    /// legacy route, omitted from JSON so pre-existing documents stay
    /// byte-identical. `1..=MAX_AUX_ROUTE_BUS_INDEX` selects an extra
    /// stereo bus of the sandbox plug-in in chain slot order on the
    /// source track (protocol v15 plane `index - 1`), routed to the
    /// destination aux track instead of the source's main pair. The
    /// routing kernel's gain/send tables carry only the main pair, so
    /// a bus-indexed edge must never be hydrated through them: save
    /// merges the live binding registry into the kernel snapshot as
    /// these rows, and hydration re-registers the registry from them
    /// (see the registry note below).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub source_bus_index: u32,
    /// Chain index of the sandbox plug-in slot on the source track
    /// whose output bus `source_bus_index` taps. Only meaningful for
    /// bus-indexed (`source_bus_index > 0`) routes, which is also the
    /// only shape save emits (ENABLE OUTPUTS binds sandbox slots
    /// only); `0` is both the default for legacy/main routes and a
    /// legitimate first-slot binding, so it is omitted from JSON
    /// exactly like the bus index. The slot identity must persist:
    /// the registry key and the staged-plane registry are both
    /// (track, chain index), and a source track may carry several
    /// sandbox slots whose buses cannot be told apart by track alone.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub source_plugin_index: u32,
}

/// Largest representable [`AudioRouteContract::source_bus_index`]:
/// mirrors the protocol's `MAX_AUX_OUTPUT_BUSES` (v15 aux planes for
/// plug-in buses 1..=4) without coupling the contract module to the
/// mailbox layout.
pub const MAX_AUX_ROUTE_BUS_INDEX: u32 = 4;

impl AudioRouteContract {
    /// Fail-closed checks for the bus-index fields: the bus index
    /// must stay within the staged aux planes, and a plug-in slot
    /// index without a bus index is unrepresentable (the kernel
    /// snapshot never emits it, so it would silently vanish on the
    /// next save). Document validation calls this per route; the
    /// registry and the graph tap re-check the same bounds at their
    /// own boundaries.
    pub fn validate(&self) -> Result<()> {
        if self.source_bus_index > MAX_AUX_ROUTE_BUS_INDEX {
            bail!(
                "audio route source bus index {} exceeds the staged aux plane count",
                self.source_bus_index
            );
        }
        if self.source_bus_index == 0 && self.source_plugin_index != 0 {
            bail!(
                "audio route source plug-in index {} requires a bus-indexed route",
                self.source_plugin_index
            );
        }
        Ok(())
    }
}

/// One live multi-output aux binding: plug-in bus `source_bus_index`
/// (1..=4) of sandbox slot `plugin_index` on `source_track_id` feeds
/// `destination_track_id` (an aux/bus track created by ENABLE
/// OUTPUTS) at `gain`. Keyed by the owning engine block state's
/// address (`engine_key`, the `EngineBlockState` pointer the graph
/// walk runs on) so bindings for one engine can never be read by
/// another engine's walk. The registry is the live-session
/// authority; the persisted form is [`AudioRouteContract`] with
/// `source_bus_index`/`source_plugin_index` set — save merges these
/// bindings into the document routes and hydration re-registers
/// them under the loading engine's block state (see the field doc).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuxOutputBinding {
    pub engine_key: usize,
    pub source_track_id: u32,
    pub plugin_index: u32,
    pub source_bus_index: u32,
    pub destination_track_id: u32,
    pub gain: f32,
}

fn aux_output_binding_registry()
-> &'static std::sync::Mutex<std::collections::HashMap<usize, Vec<AuxOutputBinding>>> {
    static REGISTRY: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<usize, Vec<AuxOutputBinding>>>,
    > = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Total live binding count mirrored atomically, so the audio-thread
/// graph walk can skip the registry lock entirely on the (overwhelming)
/// unbound path — the `live_midi_pending` precedent in the block host.
fn aux_output_binding_count_state() -> &'static std::sync::atomic::AtomicU32 {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    &COUNT
}

/// Number of live aux bindings across all engines (fast-path gate for
/// the graph walk and the solo-eligibility augmentation).
pub(crate) fn aux_output_binding_count() -> u32 {
    aux_output_binding_count_state().load(std::sync::atomic::Ordering::Acquire)
}

fn refresh_aux_output_binding_count(
    registry: &std::collections::HashMap<usize, Vec<AuxOutputBinding>>,
) {
    let total: usize = registry.values().map(Vec::len).sum();
    aux_output_binding_count_state()
        .store(total.min(u32::MAX as usize) as u32, std::sync::atomic::Ordering::Release);
}

/// Records one aux binding (or replaces the destination/gain of the
/// binding for the same engine/source/plugin/bus — the ENABLE
/// OUTPUTS idempotency rule). Returns false for an unrepresentable
/// binding: zero engine/track ids, a self-edge, a bus index outside
/// `1..=MAX_AUX_ROUTE_BUS_INDEX`, or a non-finite/out-of-range gain
/// (the same `0 < gain <= 2` window persisted routes use).
pub(crate) fn register_aux_output_binding(binding: AuxOutputBinding) -> bool {
    if binding.engine_key == 0
        || binding.source_track_id == 0
        || binding.destination_track_id == 0
        || binding.source_track_id == binding.destination_track_id
        || !(1..=MAX_AUX_ROUTE_BUS_INDEX).contains(&binding.source_bus_index)
        || !binding.gain.is_finite()
        || binding.gain <= 0.0
        || binding.gain > 2.0
    {
        return false;
    }
    let mut registry = aux_output_binding_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let engine_bindings = registry.entry(binding.engine_key).or_default();
    if let Some(existing) = engine_bindings.iter_mut().find(|existing| {
        existing.source_track_id == binding.source_track_id
            && existing.plugin_index == binding.plugin_index
            && existing.source_bus_index == binding.source_bus_index
    }) {
        *existing = binding;
    } else {
        engine_bindings.push(binding);
    }
    refresh_aux_output_binding_count(&registry);
    true
}

/// Snapshot of one engine's live aux bindings (empty for an unknown
/// engine). The graph walk takes this once per block.
pub(crate) fn aux_output_bindings_for_engine(engine_key: usize) -> Vec<AuxOutputBinding> {
    aux_output_binding_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&engine_key)
        .cloned()
        .unwrap_or_default()
}

/// Drops every binding registered under `engine_key`. Exists for
/// tests and engine teardown symmetry; production ENABLE only adds.
pub(crate) fn clear_aux_output_bindings_for_engine(engine_key: usize) {
    let mut registry = aux_output_binding_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    registry.remove(&engine_key);
    refresh_aux_output_binding_count(&registry);
}

impl MidiNoteContract {
    pub fn validate(&self) -> Result<()> {
        if self.pitch > 127
            || self.midi_channel >= 16
            || self.velocity == 0
            || self.velocity > 127
            || self.length_samples == 0
        {
            bail!("invalid MIDI note fields");
        }
        if self.start_sample.checked_add(self.length_samples).is_none() {
            bail!("MIDI note range overflows sample position");
        }
        if self.phoneme.len() > 128 || self.phoneme.contains('\0') {
            bail!("MIDI note phoneme is invalid");
        }
        if self.lyric.len() > 1_024 || self.lyric.contains('\0') {
            bail!("MIDI note lyric is invalid");
        }
        if self.pitch_curve_cents.len() > 256 {
            bail!("MIDI note pitch curve is too large");
        }
        if !(500..=20_000).contains(&self.vibrato_rate_millihz) {
            bail!("MIDI note vibrato rate is outside the supported range");
        }
        if u64::from(self.portamento_samples) > self.length_samples {
            bail!("MIDI note portamento exceeds note length");
        }
        if self.probability > 100 || self.repeat_count == 0 {
            bail!("MIDI note probability/repeat attributes are invalid");
        }
        if self.voice > 3 {
            bail!("MIDI note voice is outside the supported range (0..=3)");
        }
        if self.hairpin > 4 {
            bail!("MIDI note hairpin role is outside the supported range (0..=4)");
        }
        if self.ottava > 8 {
            bail!("MIDI note ottava role is outside the supported range (0..=8)");
        }
        if self.ornament > 7 {
            bail!("MIDI note ornament is outside the supported range (0..=7)");
        }
        if self.tremolo > 3 {
            bail!("MIDI note tremolo count is outside the supported range (0..=3)");
        }
        if self.fingering > 5 {
            bail!("MIDI note fingering is outside the supported range (0..=5)");
        }
        if self.string_number > 6 {
            bail!("MIDI note string number is outside the supported range (0..=6)");
        }
        if self.volta > 2 {
            bail!("MIDI note volta role is outside the supported range (0..=2)");
        }
        if self.note_expression.len() > 256 {
            bail!("MIDI note expression carries too many curves");
        }
        for (index, (parameter, points)) in self.note_expression.iter().enumerate() {
            if !note_expression_parameter_valid(*parameter) {
                bail!("MIDI note expression parameter is invalid");
            }
            if self.note_expression[..index]
                .iter()
                .any(|(earlier, _)| earlier == parameter)
            {
                bail!("MIDI note expression repeats a parameter");
            }
            if points.is_empty()
                || points.len() > 1_000_000
                || points.iter().any(|point| {
                    !point.value.is_finite()
                        || !(-1.0..=1.0).contains(&point.value)
                        || point.offset_samples > self.length_samples
                })
                || !points
                    .windows(2)
                    .all(|pair| pair[0].offset_samples < pair[1].offset_samples)
            {
                bail!("MIDI note expression points are invalid");
            }
        }
        Ok(())
    }
}

/// One control point of a caller-supplied ease curve in the unit square.
/// `t` runs 0 (segment start) to 1 (segment end); `y` is the eased amount.
/// `x` values inside the unit interval keep the cubic Bézier invertible on
/// `x`, which is what the evaluator needs to map normalized time to value.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// The interpolation shapes an authored curve can carry. Serializes tagged
/// with `kind`; the legacy sigmoid lives in [`Curve::Shortcut`] and keeps the
/// original bare-number encoding.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Shape {
    /// A straight line from left to right value.
    Linear,
    /// Holds the left value; jumps to the right value at `amount == 1`.
    Step,
    /// Cubic Bézier ease between the segment endpoints with the two given
    /// control points (endpoints are implicitly (0, 0) and (1, 1)).
    Bezier { p: [Point; 2] },
}

/// The interpolation of one automation curve segment. Legacy projects store
/// a bare `curve` number; new shapes serialize as `{"kind": "..."}` objects,
/// so older projects round-trip byte-identically and each entity carries a
/// single, unambiguous representation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Curve {
    /// Legacy sigmoid weight in `-1.0..=1.0`; `0.0` is a straight line.
    Shortcut(f32),
    /// Explicit shapes added by the curve unification.
    Shaped(Shape),
}

impl Default for Curve {
    fn default() -> Self {
        Self::Shortcut(0.0)
    }
}

impl Curve {
    /// True when the shape is finite and within its valid parameter range.
    pub fn is_valid(self) -> bool {
        match self {
            Curve::Shortcut(weight) => weight.is_finite() && (-1.0..=1.0).contains(&weight),
            Curve::Shaped(Shape::Linear) | Curve::Shaped(Shape::Step) => true,
            Curve::Shaped(Shape::Bezier { p }) => {
                let [first, second] = p;
                [first, second].into_iter().all(|point| {
                    point.x.is_finite()
                        && point.y.is_finite()
                        && (0.0..=1.0).contains(&point.x)
                        && (0.0..=1.0).contains(&point.y)
                }) && first.x <= second.x
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutomationPointContract {
    pub time: f64,
    pub value: f32,
    #[serde(default)]
    pub curve: Curve,
}

/// Canonicalizes a contract lane to the exact form the native lane
/// stores after load (see `pack_lane_triples`): Shortcut segments
/// pass through, Linear becomes shortcut weight 0, and Step/Bezier
/// segments bake to linear sub-points. Applying this when a
/// document is loaded (and when built from the engine layout) makes
/// save -> load -> save byte-stable for shaped lanes: the first
/// save after a load already carries the baked form the engine
/// will snapshot back.
pub fn canonicalize_automation_lane(points: &mut Vec<AutomationPointContract>) {
    if points.is_empty() {
        return;
    }
    let triples: Vec<(f64, f64, Curve)> = points
        .iter()
        .map(|point| (point.time, f64::from(point.value), point.curve.clone()))
        .collect();
    let packed = crate::automation::curve_eval::pack_lane_triples(&triples);
    *points = packed
        .chunks_exact(3)
        .map(|chunk| AutomationPointContract {
            time: chunk[0],
            value: chunk[1] as f32,
            curve: Curve::Shortcut(chunk[2] as f32),
        })
        .collect();
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TempoEventContract {
    pub beat: f64,
    pub bpm: f64,
    #[serde(default)]
    pub ramp: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimeSignatureEventContract {
    pub beat: f64,
    pub numerator: u8,
    pub denominator: u8,
}

impl TimeSignatureEventContract {
    pub fn validate(&self) -> Result<()> {
        if !self.beat.is_finite()
            || self.beat < 0.0
            || !(1..=32).contains(&self.numerator)
            || !matches!(self.denominator, 1 | 2 | 4 | 8 | 16 | 32)
        {
            bail!("invalid time signature event");
        }
        Ok(())
    }
}

impl TempoEventContract {
    pub fn validate(&self) -> Result<()> {
        if !self.beat.is_finite()
            || self.beat < 0.0
            || !self.bpm.is_finite()
            || !(20.0..=300.0).contains(&self.bpm)
        {
            bail!("invalid tempo event");
        }
        Ok(())
    }
}

/// A single accidental as painted on the notation staff. Display-only:
/// stored pitches stay chromatic MIDI numbers; this is the spelling the
/// pitch receives under a key signature.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum NotationAccidental {
    Sharp,
    Flat,
    Natural,
}

impl NotationAccidental {
    /// ASCII glyph following the notation file's text idiom: `#` for a
    /// sharp, `b` for a flat, and the natural sign for a cancellation.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Sharp => "#",
            Self::Flat => "b",
            Self::Natural => "\u{266e}",
        }
    }
}

/// Spelling of one chromatic pitch under a key signature: the staff
/// letter it sits on, that letter's alteration from its natural pitch
/// (`-1`, `0`, or `1` — never a double, for fifths in `-7..=7`), the
/// accidental glyph to paint (`None` when the pitch is diatonic to the
/// signature), and the diatonic staff step on the same scale
/// `draw_notation` uses (C4 == 0, seven steps per octave), so a flat
/// spelled pitch paints on its own letter's row, not the row below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PitchSpelling {
    pub letter: char,
    /// Index into C D E F G A B (0 == C).
    pub letter_index: u8,
    pub alter: i8,
    pub accidental: Option<NotationAccidental>,
    pub diatonic_step: i32,
}

/// Major/minor family of a key signature. For a modal project scale the
/// signature is still named by its relative major/minor pair, so this
/// is the signature's family, not necessarily the tonal scale's mode.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum KeySignatureMode {
    Major,
    Minor,
}

impl KeySignatureMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Major => "major",
            Self::Minor => "minor",
        }
    }

    pub fn is_minor(self) -> bool {
        matches!(self, Self::Minor)
    }
}

/// The project key signature: a count of fifths plus a major/minor
/// family. Positive `fifths` is that many sharps, negative that many
/// flats (`-7..=7` covers every standard signature, Cb major through
/// C# major and their natural minors).
///
/// This is a *derived* value, not a second stored key: the project
/// document already persists the single source of truth
/// (`metadata.key_root` + `metadata.scale_type`, validated in
/// `project_validation.rs` and overlaid/restored with the tonal state),
/// so the signature is computed from it by
/// [`KeySignatureContract::from_tonal_scale`] and legacy documents stay
/// byte-identical. Because the stored root is a pitch class, enharmonic
/// signature spellings that share that class collapse to the canonical
/// one the existing KEY root names use (C#, Eb, F#, Ab, Bb): setting Db
/// major (`-5`) reads back as C# major (`7`). The pure fifths table
/// itself covers all fifteen signatures without loss.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct KeySignatureContract {
    pub fifths: i8,
    pub mode: KeySignatureMode,
}

impl Default for KeySignatureContract {
    fn default() -> Self {
        Self::from_fifths(0, KeySignatureMode::Major)
            .expect("zero fifths is a valid signature")
    }
}

/// Staff letters in diatonic order; index 0 is C.
const KEY_LETTERS: [char; 7] = ['C', 'D', 'E', 'F', 'G', 'A', 'B'];
/// Natural pitch class of each staff letter, same order as [`KEY_LETTERS`].
const KEY_NATURAL_PCS: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
/// Sharps in signature order (F#, C#, G#, D#, A#, E#, B#) as letter
/// indices, and flats in signature order (Bb, Eb, Ab, Db, Gb, Cb, Fb).
const KEY_SHARP_ORDER: [usize; 7] = [3, 0, 4, 1, 5, 2, 6];
const KEY_FLAT_ORDER: [usize; 7] = [6, 2, 5, 1, 4, 0, 3];
/// Canonical spelling of each root pitch class, matching the KEY root
/// cycler names (`C, C#, D, Eb, E, F, F#, G, Ab, A, Bb, B`) so a derived
/// signature never disagrees with the transport KEY readout.
const KEY_ROOT_SPELLINGS: [(char, i8); 12] = [
    ('C', 0),
    ('C', 1),
    ('D', 0),
    ('E', -1),
    ('E', 0),
    ('F', 0),
    ('F', 1),
    ('G', 0),
    ('A', -1),
    ('A', 0),
    ('B', -1),
    ('B', 0),
];

fn key_alter_diff(pc: i32, natural_pc: i32) -> i8 {
    match (pc - natural_pc).rem_euclid(12) {
        0 => 0,
        1 => 1,
        11 => -1,
        // Unreachable for the fifths/tonic combinations this module
        // constructs (every one lands within a semitone of a natural
        // letter); the tests assert the full table.
        _ => 0,
    }
}

fn key_tonic_spelling(fifths: i8, mode: KeySignatureMode) -> (char, i8) {
    let fifths = i32::from(fifths);
    let major_letter = (4 * fifths).rem_euclid(7) as usize;
    let major_pc = (7 * fifths).rem_euclid(12);
    match mode {
        KeySignatureMode::Major => (
            KEY_LETTERS[major_letter],
            key_alter_diff(major_pc, KEY_NATURAL_PCS[major_letter]),
        ),
        KeySignatureMode::Minor => {
            let minor_letter = (major_letter + 5) % 7;
            let minor_pc = (major_pc + 9).rem_euclid(12);
            (
                KEY_LETTERS[minor_letter],
                key_alter_diff(minor_pc, KEY_NATURAL_PCS[minor_letter]),
            )
        }
    }
}

impl KeySignatureContract {
    pub fn from_fifths(fifths: i8, mode: KeySignatureMode) -> Option<Self> {
        (-7..=7).contains(&fifths).then_some(Self { fifths, mode })
    }

    pub fn validate(&self) -> Result<()> {
        if !(-7..=7).contains(&self.fifths) {
            bail!("invalid key signature");
        }
        Ok(())
    }

    pub fn sharp_count(&self) -> u8 {
        self.fifths.max(0) as u8
    }

    pub fn flat_count(&self) -> u8 {
        (-i32::from(self.fifths)).max(0) as u8
    }

    /// Pitch class of the signature's tonic: the major tonic of the
    /// fifths count, or its relative minor tonic for a minor signature.
    pub fn tonic_pitch_class(&self) -> u8 {
        let major = (7 * i32::from(self.fifths)).rem_euclid(12);
        let tonic = match self.mode {
            KeySignatureMode::Major => major,
            KeySignatureMode::Minor => (major + 9).rem_euclid(12),
        };
        tonic as u8
    }

    /// `(letter, alter)` of the signature tonic, e.g. `('E', -1)` for
    /// Eb major / C minor's relative major is `('E', -1)` too — the
    /// mode selects which tonic of the pair is returned.
    pub fn tonic_spelling(&self) -> (char, i8) {
        key_tonic_spelling(self.fifths, self.mode)
    }

    /// Display name such as `"Eb major"` or `"C# minor"`.
    pub fn tonic_name(&self) -> String {
        let (letter, alter) = self.tonic_spelling();
        let suffix = match alter {
            -1 => "b",
            1 => "#",
            _ => "",
        };
        format!("{letter}{suffix} {}", self.mode.as_str())
    }

    /// The signature's altered letters in signature order, as
    /// `(letter, alter)` pairs — sharps first-to-last for positive
    /// fifths, flats for negative, empty for C major / A minor.
    pub fn signature_alterations(&self) -> Vec<(char, i8)> {
        if self.fifths > 0 {
            KEY_SHARP_ORDER[..self.fifths as usize]
                .iter()
                .map(|&index| (KEY_LETTERS[index], 1))
                .collect()
        } else if self.fifths < 0 {
            KEY_FLAT_ORDER[..(-i32::from(self.fifths)) as usize]
                .iter()
                .map(|&index| (KEY_LETTERS[index], -1))
                .collect()
        } else {
            Vec::new()
        }
    }

    fn key_alteration_index(&self, letter_index: usize) -> i8 {
        if self.fifths > 0 && KEY_SHARP_ORDER[..self.fifths as usize].contains(&letter_index) {
            1
        } else if self.fifths < 0
            && KEY_FLAT_ORDER[..(-i32::from(self.fifths)) as usize].contains(&letter_index)
        {
            -1
        } else {
            0
        }
    }

    /// This signature's alteration for a staff letter (`'C'`..='B'`);
    /// unknown letters are unaltered.
    pub fn key_alteration(&self, letter: char) -> i8 {
        KEY_LETTERS
            .iter()
            .position(|&candidate| candidate == letter)
            .map_or(0, |index| self.key_alteration_index(index))
    }

    fn from_tonic_spelling(tonic: (char, i8), mode: KeySignatureMode) -> Option<Self> {
        (-7..=7).find_map(|fifths| {
            (key_tonic_spelling(fifths, mode) == tonic)
                .then_some(Self { fifths, mode })
        })
    }

    /// Signature for a tonic pitch class under the canonical root
    /// spellings (see [`KEY_ROOT_SPELLINGS`]).
    pub fn from_tonic_pitch_class(tonic_pc: u8, mode: KeySignatureMode) -> Option<Self> {
        let tonic = *KEY_ROOT_SPELLINGS.get(usize::from(tonic_pc))?;
        Self::from_tonic_spelling(tonic, mode)
    }

    /// Derives the signature from the persisted tonal state
    /// (`key_root` pitch class + `set_tonal_scale` scale index
    /// `0..=10`, plus the declared-but-unreachable 11). Modal scales
    /// project onto the signature of their relative major/minor pair:
    /// Dorian on the major a step below, Lydian a fourth below,
    /// Mixolydian a fifth below, Phrygian/Locrian likewise, and the
    /// harmonic/melodic minor signatures are the natural-minor ones
    /// (their raised degrees paint as accidentals).
    pub fn from_tonal_scale(root_pc: i32, scale_type: u32) -> Option<Self> {
        // (letter steps down to the relative-major tonic, semitones to
        // add to the root to reach it, signature family)
        let (letter_offset, semitone_delta, mode) = match scale_type {
            0 | 10 => (0usize, 0i32, KeySignatureMode::Major),
            1 | 2 | 3 | 8 | 11 => (5, 3, KeySignatureMode::Minor),
            4 => (1, 10, KeySignatureMode::Minor),
            5 => (2, 8, KeySignatureMode::Minor),
            6 => (3, 7, KeySignatureMode::Major),
            7 => (4, 5, KeySignatureMode::Major),
            9 => (6, 1, KeySignatureMode::Minor),
            _ => return None,
        };
        let root_pc = root_pc.rem_euclid(12);
        let (root_letter, _) = KEY_ROOT_SPELLINGS[root_pc as usize];
        let root_letter_index = KEY_LETTERS
            .iter()
            .position(|&letter| letter == root_letter)?;
        let relative_letter =
            KEY_LETTERS[(root_letter_index + 7 - letter_offset) % 7];
        let relative_index = KEY_LETTERS
            .iter()
            .position(|&letter| letter == relative_letter)?;
        let relative_pc = (root_pc + semitone_delta).rem_euclid(12);
        let relative_alter =
            key_alter_diff(relative_pc, KEY_NATURAL_PCS[relative_index]);
        Self::from_tonic_spelling((relative_letter, relative_alter), KeySignatureMode::Major)
            .map(|signature| Self {
                mode,
                ..signature
            })
    }

    /// The major/minor tonal state this signature sets: tonic pitch
    /// class plus the `set_tonal_scale` index (0 major, 1 minor).
    pub fn to_tonal_scale(&self) -> (u8, u32) {
        (
            self.tonic_pitch_class(),
            match self.mode {
                KeySignatureMode::Major => 0,
                KeySignatureMode::Minor => 1,
            },
        )
    }

    fn spelling_for(&self, pitch: u8, letter_index: usize, alter: i8, accidental: Option<NotationAccidental>) -> PitchSpelling {
        let natural_midi = i32::from(pitch) - i32::from(alter);
        PitchSpelling {
            letter: KEY_LETTERS[letter_index],
            letter_index: letter_index as u8,
            alter,
            accidental,
            diatonic_step: (natural_midi.div_euclid(12) - 5) * 7 + letter_index as i32,
        }
    }

    /// Correct notation spelling of `pitch` under this signature.
    /// Diatonic pitches take their signature letter with no accidental;
    /// a pitch on a natural letter outside the signature takes a
    /// natural sign; any other black-key pitch takes a sharp on the
    /// letter below in sharp keys (fifths >= 0) or a flat on the letter
    /// above in flat keys. Display-only: callers keep the chromatic
    /// pitch and paint this spelling's step and accidental.
    pub fn spelling(&self, pitch: u8) -> PitchSpelling {
        let pc = i32::from(pitch % 12);
        for letter_index in 0..7 {
            let alter = self.key_alteration_index(letter_index);
            if (KEY_NATURAL_PCS[letter_index] + i32::from(alter)).rem_euclid(12) == pc {
                return self.spelling_for(pitch, letter_index, alter, None);
            }
        }
        if let Some(letter_index) = KEY_NATURAL_PCS.iter().position(|&natural| natural == pc) {
            return self.spelling_for(pitch, letter_index, 0, Some(NotationAccidental::Natural));
        }
        if self.fifths >= 0 {
            let letter_index = KEY_NATURAL_PCS
                .iter()
                .position(|&natural| natural == pc - 1)
                .expect("every black pitch class sits above a natural letter");
            self.spelling_for(pitch, letter_index, 1, Some(NotationAccidental::Sharp))
        } else {
            let letter_index = KEY_NATURAL_PCS
                .iter()
                .position(|&natural| natural == pc + 1)
                .expect("every black pitch class sits below a natural letter");
            self.spelling_for(pitch, letter_index, -1, Some(NotationAccidental::Flat))
        }
    }
}

impl AutomationPointContract {
    pub fn validate(&self) -> Result<()> {
        if !self.time.is_finite()
            || self.time < 0.0
            || self.time.fract() != 0.0
            || !self.value.is_finite()
            || !self.curve.is_valid()
        {
            bail!("invalid automation point");
        }
        Ok(())
    }
}

/// One key-signature change on the project timeline (batch 477):
/// from `beat` onward the signature is `fifths`/`minor` until the
/// next event. Events are stored in strictly increasing beat
/// order (document validation enforces the canonical order, like
/// markers). The single derived project signature
/// ([`KeySignatureContract`] via the tonal state) remains the
/// fallback before the first event and drives tonal consumers;
/// notation spelling and MusicXML interchange resolve per-onset
/// through [`key_signature_at`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct KeySignatureEventContract {
    pub beat: f64,
    pub fifths: i8,
    #[serde(default)]
    pub minor: bool,
}

/// One authored repeat section (batch 572): a repeat range
/// stored as project data, independent of the single transport
/// cycle. Sections are kept in canonical `(start_beat,
/// end_beat, id)` order and may not overlap (touching is fine).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepeatSectionContract {
    pub id: u32,
    pub start_beat: f64,
    pub end_beat: f64,
}

/// One custom drum-lane name override (batch 602): the lane
/// label shown for `pitch` in drum mode, replacing the
/// built-in GM table entry. Canonical order is pitch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrumLaneNameContract {
    pub pitch: u8,
    pub name: String,
}

impl DrumLaneNameContract {
    pub fn validate(&self) -> Result<()> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            bail!("drum lane name must be 1..=64 characters");
        }
        if name.chars().any(|c| c.is_control()) {
            bail!("drum lane name must not contain control characters");
        }
        Ok(())
    }
}

impl RepeatSectionContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0 {
            bail!("repeat section id must be nonzero");
        }
        if !self.start_beat.is_finite() || self.start_beat < 0.0 {
            bail!("repeat section start beat must be finite and non-negative");
        }
        if !self.end_beat.is_finite() || self.end_beat <= self.start_beat {
            bail!("repeat section end beat must be finite and after the start");
        }
        Ok(())
    }
}

impl KeySignatureEventContract {
    pub fn validate(&self) -> Result<()> {
        if !self.beat.is_finite() || self.beat < 0.0 {
            bail!("key signature event beat must be finite and non-negative");
        }
        if !(-7..=7).contains(&self.fifths) {
            bail!("key signature event fifths is outside -7..=7");
        }
        Ok(())
    }

    pub fn signature(&self) -> KeySignatureContract {
        KeySignatureContract::from_fifths(
            self.fifths,
            if self.minor {
                KeySignatureMode::Minor
            } else {
                KeySignatureMode::Major
            },
        )
        .unwrap_or_default()
    }
}

/// Signature active at `beat`: the last event at-or-before it, or
/// `fallback` (the derived project signature) before the first
/// event. `events` must be in the canonical strictly-increasing
/// beat order (document validation guarantees it); a non-finite
/// beat resolves to the fallback.
pub fn key_signature_at(
    events: &[KeySignatureEventContract],
    beat: f64,
    fallback: KeySignatureContract,
) -> KeySignatureContract {
    if !beat.is_finite() {
        return fallback;
    }
    let mut current = fallback;
    for event in events {
        if event.beat <= beat {
            current = event.signature();
        } else {
            break;
        }
    }
    current
}

/// A persisted macro fan-out edge.  Macro values stay normalized (0..=1),
/// while the edge carries the target parameter range and curve so the same
/// mapping can be reconstructed after reload on any plugin format.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MacroMappingContract {
    pub mapping_id: String,
    pub macro_index: u8,
    pub target_instance_id: String,
    pub target_parameter_id: String,
    #[serde(default = "zero")]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    #[serde(default)]
    pub curve: f32,
    #[serde(default)]
    pub invert: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WarpMarkerContract {
    pub marker_id: String,
    pub region_id: u32,
    pub source_sample: u64,
    pub timeline_sample: u64,
    #[serde(default = "default_algorithm")]
    pub algorithm: String,
    #[serde(default)]
    pub pitch_semitones: f32,
    #[serde(default)]
    pub transient: bool,
    #[serde(default)]
    pub analysis_generation: u64,
    #[serde(default)]
    pub cache_generation: u64,
}

/// One transient hitpoint inside a region's source window, in
/// source-file samples (at the source file's native rate). Detected
/// hitpoints are analysis results the user can slice at; manual ones
/// were placed by hand. `strength` is the detector's energy-jump ratio
/// for detected points and a free-form marker for manual ones.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HitpointContract {
    pub region_id: u32,
    pub source_sample: u64,
    #[serde(default)]
    pub strength: f32,
    #[serde(default)]
    pub manual: bool,
}

/// Which continuous MIDI controller lane a clip controller event
/// belongs to. Tagged `kind` with snake_case variants, following the
/// [`ExpressionMapOutput`] precedent in this file. The derived `Ord`
/// (pitch bend before CCs, CCs by number) is the canonical lane order
/// documents are validated and sorted in.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipControllerKind {
    PitchBend,
    Cc { number: u8 },
}

/// One continuous-controller event (pitch bend or a CC point) on a
/// track. `region_id == 0` keeps the lane track-scoped on the timeline,
/// like legacy track-scoped notes; a non-zero `region_id` binds the
/// event to that clip on the same track. `sample` is an absolute
/// timeline sample. `value` is signed pitch bend in `-8192..=8191` for
/// [`ClipControllerKind::PitchBend`] and a 7-bit `0..=127` value for
/// [`ClipControllerKind::Cc`]; validation is fail-closed per kind.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipControllerEventContract {
    pub track_id: u32,
    #[serde(default)]
    pub region_id: u32,
    pub kind: ClipControllerKind,
    pub sample: u64,
    pub value: i32,
}

impl ClipControllerEventContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 {
            bail!("clip controller event references track 0");
        }
        match self.kind {
            ClipControllerKind::PitchBend => {
                if !(-8192..=8191).contains(&self.value) {
                    bail!("pitch-bend value {} is outside -8192..=8191", self.value);
                }
            }
            ClipControllerKind::Cc { number } => {
                if number > 127 {
                    bail!("controller number {number} is outside 0..=127");
                }
                if !(0..=127).contains(&self.value) {
                    bail!(
                        "controller {} value {} is outside 0..=127",
                        number,
                        self.value
                    );
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum RenderTargetKind {
    Track,
    Bus,
    Master,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RenderTargetContract {
    pub target_id: String,
    pub kind: RenderTargetKind,
    pub source_id: u32,
    #[serde(default)]
    pub pre_fader: bool,
    #[serde(default)]
    pub include_inserts: bool,
    #[serde(default)]
    pub include_tail: bool,
    #[serde(default)]
    pub offline_generation: u64,
}

/// Persisted identity for a track freeze render. The file itself is an asset
/// and may be missing on another machine; the metadata lets the loader mark it
/// stale instead of silently using an unrelated replacement.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FreezeArtifactContract {
    pub track_id: u32,
    pub project_generation: u64,
    pub audio_generation: u64,
    pub total_samples: u64,
    pub sample_rate: u32,
    pub path: String,
    pub content_checksum: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenUtauVocalContract {
    pub source_path: String,
    pub rendered_audio_path: String,
    #[serde(default)]
    pub singer: String,
    #[serde(default)]
    pub source_generation: u64,
    /// Content identities make a source/render pair auditable after the
    /// project is moved, re-rendered, or edited by an external vocal tool.
    #[serde(default)]
    pub source_hash: String,
    #[serde(default)]
    pub rendered_audio_hash: String,
    #[serde(default)]
    pub rendered_audio_bytes: u64,
    #[serde(default)]
    pub rendered_sample_rate: Option<u32>,
    #[serde(default)]
    pub rendered_channels: Option<u16>,
    #[serde(default)]
    pub rendered_frames: Option<u64>,
    #[serde(default)]
    pub source_note_count: u64,
    #[serde(default)]
    pub source_singers: Vec<String>,
    /// Normalized Hirari tuning controls used to produce the rendered score.
    /// Keeping them beside the source/render hashes makes a vocal take
    /// reproducible after reload instead of treating tuning as UI-only state.
    #[serde(default = "default_tuning")]
    pub tuning: OpenUtauTuningContract,
}

/// Unscaled member-fader value for a Track Stack. Persisting this explicitly
/// avoids trying to recover it from a muted or clamped post-stack fader.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackStackBaseVolumeContract {
    pub track_id: u32,
    pub base_volume: f32,
}

/// Persisted Track Stack topology.  The stack is a control-plane grouping;
/// DSP routing remains owned by the native engine after hydration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackStackContract {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub member_track_ids: Vec<u32>,
    #[serde(default = "one")]
    pub master_gain: f32,
    #[serde(default)]
    pub collapsed: bool,
    /// Folder-track mute/solo state. The engine applies these to the
    /// member tracks' runtime mute/solo flags; skip-if-false keeps
    /// legacy documents byte-identical.
    #[serde(default, skip_serializing_if = "crate::project_contracts::is_false")]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "crate::project_contracts::is_false")]
    pub solo: bool,
}

/// Persisted VCA control topology. Unlike an audio bus, a VCA multiplies
/// member track faders without creating an audio summing node.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VcaGroupContract {
    pub id: u32,
    #[serde(default = "one")]
    pub gain: f32,
    #[serde(default)]
    pub track_ids: Vec<u32>,
}

impl VcaGroupContract {
    pub fn validate(&self) -> Result<()> {
        // `windows(2)` only catches adjacent repeats. Hydration assigns the
        // members through a set, so `[7, 8, 7]` would silently collapse to two
        // members after a save that accepted it.
        let mut members = HashSet::with_capacity(self.track_ids.len());
        if self.id == 0
            || !self.gain.is_finite()
            || !(0.0..=8.0).contains(&self.gain)
            || self.track_ids.contains(&0)
            || !self
                .track_ids
                .iter()
                .all(|track_id| members.insert(*track_id))
        {
            bail!("invalid VCA group");
        }
        Ok(())
    }
}

/// One track's chord-track-follow opt-in. This is the control-plane
/// mirror element for [`crate::project::ProjectTrack::follow_chord_track`]:
/// the document carries the flag on the track itself (skip-if-false, so
/// legacy files are byte-identical), while the running core keeps the
/// follower set in one sorted table that save overlays onto the
/// document tracks and load restores through
/// `restore_chord_follow_tracks_json`, mirroring the groove/marker
/// snapshot precedent. Follow is apply-on-demand only (see
/// `apply_chord_follow_to_track`); it never harmonizes live playback.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackChordFollowContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub follow_chord_track: bool,
}

impl TrackChordFollowContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 {
            bail!("invalid chord-follow track id");
        }
        Ok(())
    }
}

/// Largest packed track color: `0x00RRGGBB`. The top byte is reserved
/// (alpha / future flags), so a color above this bound is not representable
/// and every admission path (live setter, mirror restore, document
/// validation) refuses it instead of silently masking it.
pub const MAX_TRACK_COLOR: u32 = 0x00FF_FFFF;

/// One track's visual attributes: an optional packed `0x00RRGGBB` color
/// and a hide flag. This is the control-plane mirror element for
/// [`crate::project::ProjectTrack::color`] / `hidden`, mirroring
/// [`TrackChordFollowContract`]: the document carries the attributes on
/// the track itself (skip-if-none/false, so legacy files are
/// byte-identical), while the running core keeps them in one sorted
/// table that save overlays onto the document tracks and load restores
/// with native-id remapping. No row means the defaults (`color: None`,
/// `hidden: false`); the UI's palette-by-index fallback is unchanged.
/// Hide is purely a document/mirror attribute in this wave — arrange
/// filtering is a later UI wave, and the native engine is untouched.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackVisualContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
}

impl TrackVisualContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 || self.color.is_some_and(|color| color > MAX_TRACK_COLOR) {
            bail!("invalid track visual");
        }
        Ok(())
    }
}

/// Input-monitor mode codes persisted on each document track. Auto (0)
/// is the default every fresh track starts in, so the document field
/// skips serialization at zero and legacy documents stay byte-identical;
/// the engine stores the same codes in its per-track realtime runtime
/// (`crate::track_runtime::INPUT_MONITOR_*`).
pub const INPUT_MONITOR_MODE_AUTO: u8 = 0;
pub const INPUT_MONITOR_MODE_IN: u8 = 1;
pub const INPUT_MONITOR_MODE_OFF: u8 = 2;

/// One track's input-monitor mode. This is the control-plane mirror
/// element for [`crate::project::ProjectTrack::input_monitor_mode`],
/// mirroring [`TrackVisualContract`]: the document carries the mode on
/// the track itself (skip-if-Auto), while the running core keeps the
/// non-default modes in one sorted table that save overlays onto the
/// document tracks and load restores with native-id remapping before
/// pushing each mode back into the engine runtime. No row means Auto.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackInputMonitorContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub input_monitor_mode: u8,
}

impl TrackInputMonitorContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 || self.input_monitor_mode > INPUT_MONITOR_MODE_OFF {
            bail!("invalid track input monitor mode");
        }
        Ok(())
    }
}

/// One track's deactivation flag. This is the control-plane mirror
/// element for [`crate::project::ProjectTrack::deactivated`],
/// mirroring [`TrackInputMonitorContract`]: the document carries the
/// flag on the track itself (skip-if-false), while the running core
/// keeps the deactivated tracks in one sorted table that save overlays
/// onto the document tracks and load restores with native-id remapping
/// before pushing each flag back into the engine runtime, whose gate
/// silences the track (no audio, no DSP/plugins, frozen playback
/// included) without touching its data. No row means active. The flag
/// is a plain bool, so every value is representable and no range bound
/// is needed beyond the track id.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackDeactivatedContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub deactivated: bool,
}

impl TrackDeactivatedContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 {
            bail!("invalid track deactivation");
        }
        Ok(())
    }
}

pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

pub(crate) fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarkerContract {
    pub id: u32,
    pub label: String,
    pub beat: f64,
    #[serde(default)]
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_beat: Option<f64>,
}

impl MarkerContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.label.trim().is_empty()
            || self.label.len() > 128
            || self.label.contains('\0')
            || !self.beat.is_finite()
            || self.beat < 0.0
            || self.color.len() > 32
            || self.color.contains('\0')
            || self
                .end_beat
                .is_some_and(|end| !end.is_finite() || end <= self.beat)
        {
            bail!("invalid arrangement marker");
        }
        Ok(())
    }
}

/// Ticks per beat used by groove templates. Matches the engine clock
/// (`MusicalTime::TICKS_PER_BEAT`) and the MIDI quantizer, so a groove
/// point's ±240 tick clamp is one 16th note at 960 PPQN.
pub const GROOVE_TICKS_PER_BEAT: u64 = 960;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GroovePointContract {
    pub source_tick: u64,
    pub tick_offset: i32,
    #[serde(default = "one")]
    pub velocity_mult: f32,
}

/// A named groove template: per-grid-line timing/velocity offsets in
/// 960-PPQN ticks, persisted beside the markers. `length_ticks == 0`
/// keeps the legacy absolute semantics (points apply by absolute tick);
/// a positive length wraps the template every cycle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GrooveMapContract {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub points: Vec<GroovePointContract>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub length_ticks: u64,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

impl GrooveMapContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.contains('\0')
            || self.points.is_empty()
            || self.points.len() > 1_000_000
        {
            bail!("invalid groove template");
        }
        for (index, point) in self.points.iter().enumerate() {
            if !point.velocity_mult.is_finite()
                || !(0.0..=4.0).contains(&point.velocity_mult)
                || !(-240..=240).contains(&point.tick_offset)
            {
                bail!("invalid groove point in template {}", self.id);
            }
            if index > 0 && point.source_tick <= self.points[index - 1].source_tick {
                bail!(
                    "groove template {} points are not strictly increasing",
                    self.id
                );
            }
        }
        if self.length_ticks != 0
            && self
                .points
                .last()
                .is_some_and(|last| self.length_ticks <= last.source_tick)
        {
            bail!(
                "groove template {} length does not exceed its last point",
                self.id
            );
        }
        Ok(())
    }
}

/// One arranger track segment: a named time range the arranger surface
/// edits and the section primitives (move / delete / repeat) operate on.
/// Ranges are half-open `[start_sample, end_sample)` and never overlap.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArrangerSectionContract {
    pub id: u32,
    pub name: String,
    pub start_sample: u64,
    pub end_sample: u64,
}

impl ArrangerSectionContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.contains('\0')
            || self.end_sample <= self.start_sample
        {
            bail!("invalid arranger section");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenUtauTuningContract {
    #[serde(default = "default_tuning_value")]
    pub scoop: f32,
    #[serde(default = "default_tuning_value")]
    pub vibrato: f32,
    #[serde(default = "default_tuning_value")]
    pub dynamics: f32,
    #[serde(default = "default_tuning_value")]
    pub consonants: f32,
}

impl Default for OpenUtauTuningContract {
    fn default() -> Self {
        default_tuning()
    }
}

fn default_tuning_value() -> f32 {
    0.5
}
fn default_tuning() -> OpenUtauTuningContract {
    OpenUtauTuningContract {
        scoop: 0.35,
        vibrato: 0.45,
        dynamics: 0.60,
        consonants: 0.50,
    }
}

/// A recorded take available to the non-destructive comp editor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompTakeContract {
    pub id: u32,
    pub name: String,
    pub start_sample: u64,
    pub end_sample: u64,
    #[serde(default)]
    pub regions: Vec<CompTakeRegionContract>,
    /// MIDI comp-lane form (batch 420): exactly one region binding
    /// `{track_id, region_id: 0}` (the track-scoped lane). Audio
    /// takes keep `lane == false` with native-region links only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lane: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompTakeRegionContract {
    pub track_id: u32,
    pub region_id: u32,
}

impl CompTakeContract {
    pub fn validate(&self) -> Result<()> {
        let regions_valid = if self.lane {
            self.regions.len() == 1
                && self.regions[0].track_id != 0
                && self.regions[0].region_id == 0
        } else {
            self.regions
                .iter()
                .all(|region| region.track_id != 0 && region.region_id != 0)
        };
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.contains('\0')
            || self.name.len() > 128
            || self.end_sample <= self.start_sample
            || !regions_valid
            || self.regions.iter().enumerate().any(|(index, region)| {
                self.regions[..index]
                    .iter()
                    .any(|previous| previous == region)
            })
        {
            bail!("invalid comp take metadata");
        }
        Ok(())
    }
}

/// One non-destructive section selected from a recorded take.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompSegmentContract {
    pub take_id: u32,
    pub start_sample: u64,
    pub length_samples: u64,
    #[serde(default)]
    pub crossfade_samples: u32,
}

impl CompSegmentContract {
    pub fn validate(&self) -> Result<()> {
        if self.take_id == 0
            || self.length_samples == 0
            || self.crossfade_samples as u64 > self.length_samples
            || self.start_sample.checked_add(self.length_samples).is_none()
        {
            bail!("invalid comp segment bounds");
        }
        Ok(())
    }
}

fn zero() -> f32 {
    0.0
}
fn one() -> f32 {
    1.0
}
fn default_algorithm() -> String {
    "elastic".to_string()
}

include!("project_contracts_validation.rs");

#[cfg(test)]
#[path = "project_contracts_tests.rs"]
mod project_contracts_tests;

#[cfg(test)]
mod key_signature_tests {
    use super::*;

    fn tonic_text(signature: KeySignatureContract) -> String {
        let (letter, alter) = signature.tonic_spelling();
        let suffix = match alter {
            -1 => "b",
            1 => "#",
            _ => "",
        };
        format!("{letter}{suffix}")
    }

    #[test]
    fn all_fifteen_major_and_natural_minor_signatures_derive() {
        // The full fifths table: Cb..C# major and their relative
        // natural minors (signature alterations are shared per pair).
        let major_names = [
            "Cb", "Gb", "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#",
        ];
        let minor_names = [
            "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#", "G#", "D#", "A#",
        ];
        for (index, fifths) in (-7..=7).enumerate() {
            for mode in [KeySignatureMode::Major, KeySignatureMode::Minor] {
                let signature =
                    KeySignatureContract::from_fifths(fifths, mode).expect("fifths in range");
                signature.validate().expect("constructed signature validates");
                let expected_pc = (7 * i32::from(fifths)).rem_euclid(12);
                let expected_pc = match mode {
                    KeySignatureMode::Major => expected_pc,
                    KeySignatureMode::Minor => (expected_pc + 9).rem_euclid(12),
                };
                assert_eq!(signature.tonic_pitch_class() as i32, expected_pc, "{signature:?}");
                assert_eq!(
                    signature.sharp_count() + signature.flat_count(),
                    fifths.unsigned_abs() as u8,
                    "{signature:?} signature count"
                );
                assert_eq!(
                    signature.signature_alterations().len(),
                    fifths.unsigned_abs() as usize,
                    "{signature:?} altered letters"
                );
                let expected_name = match mode {
                    KeySignatureMode::Major => major_names[index],
                    KeySignatureMode::Minor => minor_names[index],
                };
                assert_eq!(tonic_text(signature), expected_name, "{signature:?}");
                assert_eq!(
                    signature.to_tonal_scale().0,
                    signature.tonic_pitch_class(),
                    "{signature:?} tonal round trip"
                );
            }
        }
        // Endpoints and canonical signature orders.
        let eb = KeySignatureContract::from_fifths(-3, KeySignatureMode::Major).unwrap();
        assert_eq!(eb.signature_alterations(), vec![('B', -1), ('E', -1), ('A', -1)]);
        assert_eq!(eb.tonic_name(), "Eb major");
        let a_sharp_major =
            KeySignatureContract::from_fifths(7, KeySignatureMode::Major).unwrap();
        assert_eq!(
            a_sharp_major.signature_alterations(),
            vec![
                ('F', 1),
                ('C', 1),
                ('G', 1),
                ('D', 1),
                ('A', 1),
                ('E', 1),
                ('B', 1)
            ]
        );
        assert_eq!(a_sharp_major.tonic_name(), "C# major");
        let c_minor = KeySignatureContract::from_fifths(-3, KeySignatureMode::Minor).unwrap();
        assert_eq!(c_minor.tonic_name(), "C minor");
        assert!(KeySignatureContract::from_fifths(8, KeySignatureMode::Major).is_none());
        assert!(KeySignatureContract::from_fifths(-8, KeySignatureMode::Minor).is_none());
        let invalid = KeySignatureContract {
            fifths: 8,
            mode: KeySignatureMode::Major,
        };
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn spelling_is_in_key_then_natural_then_key_directed() {
        // Every pitch class under every major signature: the spelling
        // reproduces the pitch class, exactly seven pitch classes are
        // diatonic (no accidental), and out-of-key accidentals follow
        // the key direction.
        for fifths in -7..=7 {
            let signature =
                KeySignatureContract::from_fifths(fifths, KeySignatureMode::Major).unwrap();
            let mut diatonic = 0;
            for pc in 0..12u8 {
                let spelling = signature.spelling(72 + pc);
                let spelled_pc = (KEY_NATURAL_PCS[spelling.letter_index as usize]
                    + i32::from(spelling.alter))
                .rem_euclid(12);
                assert_eq!(spelled_pc, i32::from(pc), "fifths {fifths} pc {pc}");
                if spelling.accidental.is_none() {
                    diatonic += 1;
                } else if KEY_NATURAL_PCS.contains(&i32::from(pc)) {
                    assert_eq!(
                        spelling.accidental,
                        Some(NotationAccidental::Natural),
                        "fifths {fifths} white pc {pc}"
                    );
                    assert_eq!(spelling.alter, 0, "fifths {fifths} pc {pc}");
                } else if fifths >= 0 {
                    assert_eq!(
                        spelling.accidental,
                        Some(NotationAccidental::Sharp),
                        "fifths {fifths} black pc {pc}"
                    );
                } else {
                    assert_eq!(
                        spelling.accidental,
                        Some(NotationAccidental::Flat),
                        "fifths {fifths} black pc {pc}"
                    );
                }
            }
            assert_eq!(diatonic, 7, "fifths {fifths} must have seven diatonic pcs");
        }

        // Flat key (Eb major): Eb is in key on the E row, Db/Gb are
        // flats on their own letters, E natural cancels the signature.
        let eb = KeySignatureContract::from_fifths(-3, KeySignatureMode::Major).unwrap();
        let spelled_eb = eb.spelling(63);
        assert_eq!(spelled_eb.letter, 'E');
        assert_eq!(spelled_eb.alter, -1);
        assert_eq!(spelled_eb.accidental, None);
        assert_eq!(spelled_eb.diatonic_step, 2, "Eb4 paints on the E4 row");
        assert_eq!(eb.spelling(61).letter, 'D');
        assert_eq!(eb.spelling(61).accidental, Some(NotationAccidental::Flat));
        assert_eq!(eb.spelling(61).diatonic_step, 1, "Db4 paints on the D4 row");
        assert_eq!(eb.spelling(66).letter, 'G');
        assert_eq!(eb.spelling(66).accidental, Some(NotationAccidental::Flat));
        assert_eq!(eb.spelling(64).letter, 'E');
        assert_eq!(
            eb.spelling(64).accidental,
            Some(NotationAccidental::Natural)
        );
        // Sharp key (G major): F# is in key with no glyph, F natural
        // cancels, other black keys sharpen.
        let g = KeySignatureContract::from_fifths(1, KeySignatureMode::Major).unwrap();
        assert_eq!(g.spelling(66).letter, 'F');
        assert_eq!(g.spelling(66).accidental, None);
        assert_eq!(
            g.spelling(65).accidental,
            Some(NotationAccidental::Natural)
        );
        assert_eq!(g.spelling(61).accidental, Some(NotationAccidental::Sharp));
        // Extreme signatures: Fb/E# are diatonic letters, not naturals
        // on the neighbouring row.
        let cb = KeySignatureContract::from_fifths(-7, KeySignatureMode::Major).unwrap();
        assert_eq!(cb.spelling(64).letter, 'F');
        assert_eq!(cb.spelling(64).alter, -1);
        assert_eq!(cb.spelling(64).accidental, None);
        let c_sharp = KeySignatureContract::from_fifths(7, KeySignatureMode::Major).unwrap();
        assert_eq!(c_sharp.spelling(65).letter, 'E');
        assert_eq!(c_sharp.spelling(65).alter, 1);
        assert_eq!(c_sharp.spelling(65).accidental, None);
        // ASCII glyphs.
        assert_eq!(NotationAccidental::Sharp.symbol(), "#");
        assert_eq!(NotationAccidental::Flat.symbol(), "b");
    }

    #[test]
    fn derivation_from_the_persisted_tonal_state() {
        // Major/minor tonics round-trip through the pitch-class root
        // under the canonical KEY spellings.
        for pc in 0..12u8 {
            for mode in [KeySignatureMode::Major, KeySignatureMode::Minor] {
                let signature = KeySignatureContract::from_tonic_pitch_class(pc, mode)
                    .expect("every pitch class has a canonical signature");
                let (root, scale_type) = signature.to_tonal_scale();
                assert_eq!(root, pc, "pc {pc} mode {mode:?}");
                assert_eq!(
                    KeySignatureContract::from_tonal_scale(i32::from(root), scale_type),
                    Some(signature),
                    "pc {pc} mode {mode:?}"
                );
            }
        }
        // Eb minor is the six-flat signature, not six sharps, even
        // though both share the pitch classes of the relative pair.
        let eb_minor = KeySignatureContract::from_tonal_scale(3, 1).unwrap();
        assert_eq!(eb_minor.fifths, -6);
        assert_eq!(eb_minor.mode, KeySignatureMode::Minor);
        // C# major follows the KEY cycler's C# spelling (seven sharps).
        assert_eq!(KeySignatureContract::from_tonal_scale(1, 0).unwrap().fifths, 7);
        // Modal projections onto their relative major/minor signatures.
        for (root, scale_type, fifths) in [
            (2, 4, 0),  // D Dorian -> C major signature
            (4, 5, 0),  // E Phrygian -> C major signature
            (5, 6, 0),  // F Lydian -> C major signature
            (7, 7, 0),  // G Mixolydian -> C major signature
            (11, 9, 0), // B Locrian -> C major signature
            (9, 2, 0),  // A harmonic minor -> C major signature
            (9, 3, 0),  // A melodic minor -> C major signature
            (9, 10, 3), // A pentatonic major is its own relative major below
        ] {
            let signature = KeySignatureContract::from_tonal_scale(root, scale_type)
                .expect("supported scale type");
            if scale_type == 10 {
                // Pentatonic major on A: A major signature (3 sharps).
                assert_eq!(signature.fifths, 3);
            } else {
                assert_eq!(signature.fifths, fifths, "root {root} scale {scale_type}");
            }
        }
        // Negative roots fold like the tonal state itself.
        assert_eq!(
            KeySignatureContract::from_tonal_scale(-1, 0),
            KeySignatureContract::from_tonal_scale(11, 0)
        );
        assert!(KeySignatureContract::from_tonal_scale(0, 12).is_none());
        assert!(KeySignatureContract::from_tonic_pitch_class(12, KeySignatureMode::Major).is_none());
    }

    #[test]
    fn contract_serde_round_trips_and_defaults_to_c_major() {
        let signature = KeySignatureContract::from_fifths(-3, KeySignatureMode::Minor).unwrap();
        let json = serde_json::to_string(&signature).unwrap();
        assert_eq!(json, r#"{"fifths":-3,"mode":"minor"}"#);
        let parsed: KeySignatureContract = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, signature);
        assert_eq!(
            KeySignatureContract::default(),
            KeySignatureContract {
                fifths: 0,
                mode: KeySignatureMode::Major
            }
        );
    }
}

#[cfg(test)]
mod aux_route_contract_tests {
    use super::*;

    fn route(source_bus_index: u32) -> AudioRouteContract {
        AudioRouteContract {
            source_id: 21,
            destination_id: 22,
            gain: 0.75,
            send: false,
            pre_fader: false,
            source_bus_index,
            source_plugin_index: 0,
        }
    }

    #[test]
    fn main_bus_index_is_legacy_byte_identical_and_defaults_to_zero() {
        // Legacy documents carry no bus key: parsing fills main bus 0,
        // and serializing a main-bus route omits the key again, so
        // pre-existing files round-trip byte-identically.
        let legacy: AudioRouteContract = serde_json::from_str(
            r#"{"source_id":21,"destination_id":22,"gain":0.75,"send":false,"pre_fader":false}"#,
        )
        .expect("legacy route parses");
        assert_eq!(legacy.source_bus_index, 0);
        let text = serde_json::to_string(&legacy).expect("legacy route serializes");
        assert_eq!(
            text,
            r#"{"source_id":21,"destination_id":22,"gain":0.75,"send":false,"pre_fader":false}"#,
            "main-bus routes must not grow a bus key"
        );
        assert_eq!(legacy, route(0));
    }

    #[test]
    fn aux_bus_index_round_trips_and_validates_its_range() {
        for bus in 1..=MAX_AUX_ROUTE_BUS_INDEX {
            let expected = route(bus);
            let text = serde_json::to_string(&expected).expect("aux route serializes");
            assert!(
                text.contains(&format!("\"source_bus_index\":{bus}")),
                "aux bus index must serialize: {text}"
            );
            let parsed: AudioRouteContract =
                serde_json::from_str(&text).expect("aux route reparses");
            assert_eq!(parsed, expected);
            expected.validate().expect("staged aux bus validates");
        }
        route(0).validate().expect("main bus validates");
        assert!(
            route(MAX_AUX_ROUTE_BUS_INDEX + 1).validate().is_err(),
            "a bus past the staged planes is unrepresentable"
        );
    }

    #[test]
    fn aux_route_plugin_index_round_trips_and_requires_a_bus_index() {
        // The slot identity rides beside the bus index: slot 0 (the
        // common case) stays omitted like the main-bus index, a later
        // chain slot serializes explicitly.
        let slotted = AudioRouteContract {
            source_plugin_index: 2,
            ..route(1)
        };
        let text = serde_json::to_string(&slotted).expect("slotted aux route serializes");
        assert!(text.contains("\"source_plugin_index\":2"), "{text}");
        assert!(text.contains("\"source_bus_index\":1"), "{text}");
        let parsed: AudioRouteContract =
            serde_json::from_str(&text).expect("slotted aux route reparses");
        assert_eq!(parsed, slotted);
        slotted.validate().expect("bus-indexed slot validates");
        // A slot index on a main-bus route has no persisted meaning:
        // the kernel snapshot never emits it, so admitting it would
        // lose the slot silently on the next save.
        let orphan_slot = AudioRouteContract {
            source_plugin_index: 2,
            ..route(0)
        };
        assert!(
            orphan_slot.validate().is_err(),
            "a plug-in index without a bus index is unrepresentable"
        );
    }

    #[test]
    fn aux_binding_registry_replaces_in_place_and_rejects_unrepresentable() {
        // Unique engine key per test run segment: the registry is
        // process-wide, and clear restores isolation afterwards.
        let engine_key = 0x4155_5852_4f55_5453usize.wrapping_add(std::process::id() as usize);
        clear_aux_output_bindings_for_engine(engine_key);
        let binding = AuxOutputBinding {
            engine_key,
            source_track_id: 7,
            plugin_index: 1,
            source_bus_index: 2,
            destination_track_id: 9,
            gain: 1.0,
        };
        assert!(register_aux_output_binding(binding));
        assert_eq!(aux_output_bindings_for_engine(engine_key), vec![binding]);
        assert!(aux_output_binding_count() >= 1, "fast-path counter must move");

        // Idempotent re-register (ENABLE OUTPUTS second run) replaces
        // the destination in place instead of stacking a duplicate.
        let rebound = AuxOutputBinding {
            destination_track_id: 11,
            gain: 0.5,
            ..binding
        };
        assert!(register_aux_output_binding(rebound));
        assert_eq!(aux_output_bindings_for_engine(engine_key), vec![rebound]);

        // A second bus for the same slot is a distinct binding.
        let second_bus = AuxOutputBinding {
            source_bus_index: 3,
            destination_track_id: 12,
            ..binding
        };
        assert!(register_aux_output_binding(second_bus));
        assert_eq!(aux_output_bindings_for_engine(engine_key).len(), 2);

        // Unrepresentable bindings are refused, never clamped.
        for bad in [
            AuxOutputBinding { engine_key: 0, ..binding },
            AuxOutputBinding { source_track_id: 0, ..binding },
            AuxOutputBinding { destination_track_id: 0, ..binding },
            AuxOutputBinding { destination_track_id: 7, ..binding },
            AuxOutputBinding { source_bus_index: 0, ..binding },
            AuxOutputBinding {
                source_bus_index: MAX_AUX_ROUTE_BUS_INDEX + 1,
                ..binding
            },
            AuxOutputBinding { gain: 0.0, ..binding },
            AuxOutputBinding { gain: f32::NAN, ..binding },
        ] {
            assert!(!register_aux_output_binding(bad), "must refuse {bad:?}");
        }
        assert_eq!(
            aux_output_bindings_for_engine(engine_key).len(),
            2,
            "refusals must not mutate the registry"
        );

        // Another engine's key never observes these bindings.
        assert!(aux_output_bindings_for_engine(engine_key + 1).is_empty());
        clear_aux_output_bindings_for_engine(engine_key);
        assert!(aux_output_bindings_for_engine(engine_key).is_empty());
    }
}

#[cfg(test)]
mod probe_identity_registry_key_and_hash_tests {
    use super::*;

    fn unique_path(tag: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        format!(
            "{}/hirari-probe-{tag}-{}-{nanos}.vst3",
            std::env::temp_dir().display(),
            std::process::id(),
        )
    }

    fn stamp_candidate(path: &str, binary_hash: &str) -> PluginInstanceContract {
        let mut plugin = PluginInstanceContract {
            instance_id: "probe-registry-test".into(),
            track_id: 1,
            slot_index: 0,
            format: PluginFormat::Vst3,
            bundle_path: path.to_owned(),
            plugin_id: "VendorCheck".into(),
            bus_layout: vec![],
            output_buses: vec![],
            component_ids: vec![],
            input_channels: 0,
            output_channels: 2,
            sidechain_channels: 0,
            parameter_ids: vec![],
            parameter_values: vec![],
            latency_samples: 0,
            state_blob: vec![],
            gui_state: vec![],
            editor_open: false,
            bypassed: false,
            offline: false,
            quarantined: false,
            binary_hash: binary_hash.to_owned(),
            capability: "sandbox".into(),
            vendor: None,
            plugin_version: String::new(),
            architecture: String::new(),
            state_schema_version: 1,
            state_generation: 0,
            kind: None,
        };
        stamp_plugin_probe_identities(std::slice::from_mut(&mut plugin), &[]);
        plugin
    }

    #[test]
    fn probe_identity_lexical_alias_forms_share_one_key() {
        // Non-existent paths: lexical normalization only (trailing
        // separator stripped, `..` resolved against the nearest
        // existing ancestor, duplicate separators collapsed).
        let base = unique_path("lexical");
        let dotted = format!("{}/sub/../", base.trim_end_matches(".vst3"));
        let alias = format!("{dotted}Plugin.vst3/");
        let plain = format!("{}/Plugin.vst3", base.trim_end_matches(".vst3"));
        let doubled = format!("{}//Plugin.vst3", base.trim_end_matches(".vst3"));
        let hash = "aa".repeat(32);
        register_plugin_probe_identity_with_hash(
            &alias,
            Some("Lexical Vendor"),
            "3.0",
            Some(&hash),
        );
        for form in [&plain, &doubled] {
            let identity = plugin_probe_identity_for_path(form)
                .unwrap_or_else(|| panic!("alias form {form} must hit the registry"));
            assert_eq!(identity.vendor.as_deref(), Some("Lexical Vendor"));
            assert_eq!(identity.version, "3.0");
            assert_eq!(identity.binary_hash.as_deref(), Some(hash.as_str()));
        }
        assert_eq!(
            normalized_plugin_probe_registry_key("hirari-probe-relative/Plugin.vst3/"),
            normalized_plugin_probe_registry_key("./hirari-probe-relative/Plugin.vst3"),
            "relative forms normalize to one lexical absolute key"
        );
        clear_plugin_probe_identity(&plain);
        assert_eq!(plugin_probe_identity_for_path(&alias), None);
    }

    #[cfg(unix)]
    #[test]
    fn probe_identity_symlink_dir_alias_hits_canonical_path() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "hirari-probe-alias-{}-{nanos}",
            std::process::id()
        ));
        let real_dir = root.join("real");
        std::fs::create_dir_all(&real_dir).expect("real dir");
        let real_file = real_dir.join("AliasPlugin.vst3");
        std::fs::write(&real_file, b"probe").expect("real file");
        let link_dir = root.join("link");
        std::os::unix::fs::symlink(&real_dir, &link_dir).expect("symlink dir");

        let hash = "bb".repeat(32);
        // Register through the symlink dir, with a trailing separator.
        let via_link = format!("{}/AliasPlugin.vst3/", link_dir.display());
        register_plugin_probe_identity_with_hash(
            &via_link,
            Some("Alias Vendor"),
            "1.2",
            Some(&hash),
        );
        // Lookup through the canonical real path must hit.
        let canonical = std::fs::canonicalize(&real_file).expect("canonical real file");
        let canonical_text = canonical.to_string_lossy().into_owned();
        let identity = plugin_probe_identity_for_path_and_hash(&canonical_text, Some(&hash))
            .expect("canonical lookup must hit the symlink-registered entry");
        assert_eq!(identity.vendor.as_deref(), Some("Alias Vendor"));
        assert_eq!(identity.version, "1.2");
        // And the stamp agrees for a matching-hash candidate.
        let stamped = stamp_candidate(&canonical_text, &hash);
        assert_eq!(stamped.vendor.as_deref(), Some("Alias Vendor"));

        clear_plugin_probe_identity(&canonical_text);
        assert_eq!(plugin_probe_identity_for_path(&via_link), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_identity_replaced_binary_hash_change_misses_and_resets() {
        let path = unique_path("replaced");
        let old_hash = "aa".repeat(32);
        let new_hash = "bb".repeat(32);
        // Registration cleans case: an uppercase stored hash binds
        // the lowercase candidate hash.
        register_plugin_probe_identity_with_hash(
            &path,
            Some("Old Vendor"),
            "1.0",
            Some(&old_hash.to_uppercase()),
        );
        let stamped = stamp_candidate(&path, &old_hash);
        assert_eq!(stamped.vendor.as_deref(), Some("Old Vendor"));
        assert_eq!(stamped.plugin_version, "1.0");

        // A different-hash candidate at the same path is a miss: the
        // replaced binary must not stamp the old vendor.
        let stamped = stamp_candidate(&path, &new_hash);
        assert_eq!(stamped.vendor, None, "changed hash must not inherit");
        assert_eq!(stamped.plugin_version, "");

        // A hash-less candidate cannot be discriminated and still
        // hits (declared legacy-compatible rule).
        let stamped = stamp_candidate(&path, "");
        assert_eq!(stamped.vendor.as_deref(), Some("Old Vendor"));

        // Re-probing the replaced binary (new hash, new vendor)
        // resets the old identity and rebinds.
        register_plugin_probe_identity_with_hash(
            &path,
            Some("New Vendor"),
            "2.0",
            Some(&new_hash),
        );
        let stamped = stamp_candidate(&path, &new_hash);
        assert_eq!(stamped.vendor.as_deref(), Some("New Vendor"));
        assert_eq!(stamped.plugin_version, "2.0");
        let stamped = stamp_candidate(&path, &old_hash);
        assert_eq!(stamped.vendor, None, "old hash no longer binds");

        // A hash-only report for yet another binary at this path
        // clears the identity fields describing the previous one.
        register_plugin_probe_identity_with_hash(&path, None, "", Some(&old_hash));
        let identity = plugin_probe_identity_for_path_and_hash(&path, Some(&old_hash))
            .expect("hash-only entry still resolves for its own hash");
        assert_eq!(identity.vendor, None);
        assert_eq!(identity.version, "");
        assert_eq!(identity.binary_hash.as_deref(), Some(old_hash.as_str()));

        clear_plugin_probe_identity(&path);
        assert_eq!(plugin_probe_identity_for_path(&path), None);
    }

    #[test]
    fn probe_identity_hashless_legacy_entry_still_stamps_any_candidate() {
        let path = unique_path("legacy");
        // The legacy 3-arg registration carries no hash binding.
        register_plugin_probe_identity(&path, Some("Legacy Vendor"), "0.9");
        let identity = plugin_probe_identity_for_path(&path).expect("legacy entry");
        assert_eq!(identity.binary_hash, None);

        let any_hash = "cc".repeat(32);
        let stamped = stamp_candidate(&path, &any_hash);
        assert_eq!(stamped.vendor.as_deref(), Some("Legacy Vendor"));
        assert_eq!(stamped.plugin_version, "0.9");
        let stamped = stamp_candidate(&path, "");
        assert_eq!(stamped.vendor.as_deref(), Some("Legacy Vendor"));

        clear_plugin_probe_identity(&path);
        assert_eq!(plugin_probe_identity_for_path(&path), None);
    }

    #[test]
    fn probe_identity_dawproject_import_different_hash_does_not_inherit() {
        // An earlier probe in this process registered the binary
        // then living at `path`; a DAWproject-imported instance now
        // sits at the same path carrying a different binary's hash.
        let path = unique_path("dawproject");
        let earlier_hash = "dd".repeat(32);
        let imported_hash = "ee".repeat(32);
        register_plugin_probe_identity_with_hash(
            &path,
            Some("Earlier Binary Vendor"),
            "5.0",
            Some(&earlier_hash),
        );
        let imported = stamp_candidate(&path, &imported_hash);
        assert_eq!(
            imported.vendor, None,
            "imported instance must not inherit the earlier binary's vendor"
        );
        assert_eq!(imported.plugin_version, "");

        // Seeding the imported instance (load path) rebinds the
        // entry to its hash without resurrecting the earlier vendor,
        // and a fresh probe of the imported binary then stamps only
        // candidates carrying its hash.
        register_plugin_probe_identity_with_hash(&path, None, "", Some(&imported_hash));
        let imported = stamp_candidate(&path, &imported_hash);
        assert_eq!(imported.vendor, None);
        register_plugin_probe_identity_with_hash(
            &path,
            Some("Imported Vendor"),
            "6.0",
            Some(&imported_hash),
        );
        let imported = stamp_candidate(&path, &imported_hash);
        assert_eq!(imported.vendor.as_deref(), Some("Imported Vendor"));
        assert_eq!(imported.plugin_version, "6.0");
        let earlier = stamp_candidate(&path, &earlier_hash);
        assert_eq!(earlier.vendor, None);

        clear_plugin_probe_identity(&path);
        assert_eq!(plugin_probe_identity_for_path(&path), None);
    }
}
