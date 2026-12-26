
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
