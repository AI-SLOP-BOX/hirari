include!("sandbox_statuses.rs");
include!("sandbox_snapshots.rs");


/// Live chain length of one track, for slot arithmetic after remove/append
/// relink steps (the chain FFI is the only count the control plane has).
fn plugin_chain_count(host: *mut std::ffi::c_void, track_id: u32) -> u32 {
    crate::track_session::TrackSession::open(host, track_id).map_or(0, |session| unsafe {
        crate::effect_chain_host::hirari_effect_chain_count(session.chain())
    })
}

/// Sorted, deduplicated exact-hash relink candidates: every non-quarantined
/// catalog row whose `binary_hash` equals `stored_hash`, plus the stored
/// path itself when the binary currently at that path hashes to
/// `stored_hash` (`stored_path_hash_matches`, computed by the caller via
/// the shared `binary_hash_for_path`) and is not quarantined
/// (`stored_path_quarantined` — the caller folds the catalog quarantine
/// store's hash check and path check into this one flag; see the call
/// site). The stored path receives exactly the catalog rows' quarantine
/// gate: a quarantined binary at the stored path is never a candidate,
/// even though its hash matches (round-19 C-R1). An empty `stored_hash`
/// yields no candidates (the caller then falls through to the portable
/// stage), matching the pre-existing guard.
fn hash_relink_candidate_paths(
    catalog: &[crate::plugin_catalog::InstalledPlugin],
    stored_path: &str,
    stored_hash: &str,
    stored_path_hash_matches: bool,
    stored_path_quarantined: bool,
) -> Vec<String> {
    if stored_hash.is_empty() {
        return Vec::new();
    }
    let mut paths: Vec<String> = catalog
        .iter()
        .filter(|plugin| plugin.binary_hash == stored_hash && !plugin.quarantined)
        .map(|plugin| plugin.path.clone())
        .collect();
    if stored_path_hash_matches
        && !stored_path_quarantined
        && !paths.iter().any(|path| path == stored_path)
    {
        paths.push(stored_path.to_owned());
    }
    paths.sort();
    paths.dedup();
    paths
}

/// The move that returns a just-appended placeholder to `slot`, or `None`
/// when no move may (or need) run. `count_after_append` is the chain
/// length after the append, so the placeholder sits at index
/// `count_after_append - 1` (append semantics of
/// `add_sandboxed_plugin_silent`). A move is required exactly when that
/// index differs from `slot`:
///
/// - second-from-last slot: appended index is `slot + 1`, so the move
///   `(slot + 1, slot)` must run;
/// - last slot: appended index already equals `slot`, no move runs —
///   the engine rejects `move_plugin(x, x)` outright
///   (`hirari_plugin_edit_move` returns false for `from == to`), so a
///   `count >= slot + 1` guard would attempt that rejected move and
///   still skip the bypass restore; `appended != slot` is the exact
///   condition `move_plugin(from, to)` (remove-then-insert) is both
///   defined and needed for.
///
/// Round-19 C-R2: the previous guard compared the *count* with
/// `> slot + 1` and reported `placeholder_restored: true` on append
/// success alone. That skipped the bypass restore in the last-slot
/// case and, worse, reported a restored placeholder when the move
/// itself failed — leaving the placeholder at the end of the chain,
/// filtered out of `missing_plugins_json`, and un-retryable
/// (`relink_placeholder_not_at_slot`).
fn placeholder_restore_move(count_after_append: u32, slot: u32) -> Option<(u32, u32)> {
    let appended_index = count_after_append.checked_sub(1)?;
    (appended_index != slot).then_some((appended_index, slot))
}

/// Re-appends a missing placeholder (silently, as the loader does) and
/// returns it to `slot`, re-applying the forced bypass the loader gave
/// it. Returns `true` only when the placeholder is verified back at the
/// slot afterwards (same sandbox-slot identity `missing_plugins_json`
/// and the relink entry check use), so `placeholder_restored` /
/// `placeholder_intact` never claim a slot the graph does not hold.
/// The missing-placeholder registry entry is deliberately untouched
/// here: only a successful relink consumes it, so a failed restore
/// still retains the stored identity/state for a later retry once the
/// slot question is resolved.
fn restore_missing_placeholder_at_slot(
    core: &HirariCore,
    host: *mut std::ffi::c_void,
    track_id: u32,
    slot: u32,
    placeholder_path: &str,
) -> bool {
    if !core.add_sandboxed_plugin_silent(track_id, placeholder_path) {
        return false;
    }
    let count_after_append = plugin_chain_count(host, track_id);
    if let Some((from_index, to_index)) = placeholder_restore_move(count_after_append, slot) {
        if !core.move_plugin(track_id, from_index, to_index) {
            return false;
        }
    }
    let _ = core.set_plugin_bypass(track_id, slot, true);
    crate::plugin_sandbox_maintenance::sandbox_slots(host)
        .iter()
        .any(|existing| {
            existing.track_id == track_id
                && existing.plugin_index == slot
                && existing.path == placeholder_path
        })
}

/// One `relink_all_missing_plugin_json` result row, mirroring the single
/// relink response shape. Additive round-19 fields: `parameters_applied`
/// threaded from the per-slot single relink (the single success response
/// carries the count; refusals, which never applied parameters, carry
/// `null` here exactly like `state_applied`), and `placeholder_restored`
/// passthrough so a batch move/insert failure reports the same restore
/// honesty as the single relink. Existing card consumers read `code` /
/// `match_kind` / `matches` and ignore unknown fields.
fn relink_all_result_entry(
    track_id: u32,
    slot: u32,
    succeeded: bool,
    value: &serde_json::Value,
) -> serde_json::Value {
    let code = value
        .get("code")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let previous_path = value
        .get("previous_path")
        .or_else(|| value.get("path"))
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    serde_json::json!({
        "track_id": track_id,
        "slot": slot,
        "ok": succeeded,
        "code": code,
        "match_kind": value.get("match_kind").cloned().unwrap_or(serde_json::Value::Null),
        "previous_path": previous_path,
        "new_path": value.get("new_path").cloned().unwrap_or(serde_json::Value::Null),
        "new_binary_hash": value.get("new_binary_hash").cloned().unwrap_or(serde_json::Value::Null),
        "matches": value.get("matches").cloned().unwrap_or(serde_json::json!(0)),
        "candidate_paths": value.get("candidate_paths").cloned().unwrap_or(serde_json::json!([])),
        "state_applied": value.get("state_applied").cloned().unwrap_or(serde_json::Value::Null),
        "parameters_applied": value.get("parameters_applied").cloned().unwrap_or(serde_json::Value::Null),
        "placeholder_restored": value.get("placeholder_restored").cloned().unwrap_or(serde_json::Value::Null),
    })
}

// --- Portable (cross-OS) relink identity ---------------------------------
//
// A project saved on macOS stores the Mach-O bundle's content hash; the
// Linux build of the same plug-in (ELF `.so` inside the `.vst3` bundle,
// or a flat `.clap`) can never hash to it, so the exact-hash relink stage
// necessarily misses cross-OS. The portable identity below is the subset
// of catalog metadata that exists on BOTH sides without inventing
// anything:
//
// - name: the catalog derives `InstalledPlugin::name` from the bundle
//   file stem, and a save derives the stored `plugin_id` the same way,
//   so the stored path's stem is the same name on either OS. It is
//   compared under the catalog's own normalization (ASCII alphanumerics
//   lowercased, everything else dropped — `normalized` in the catalog
//   crate), so `Foo Bar.vst3` and `FooBar.vst3` agree while genuinely
//   different stems do not.
// - format: the extension classification both sides already use
//   (`vst3` / `clap` / `au` for `.component`), spelled as the catalog
//   spells it. Cross-format substitution (a saved AU matched to a VST3
//   build) is refused: the state blob and component identity belong to
//   the saved format.
// - vendor: compared only when BOTH sides actually report one. The
//   placeholder record persists the stored vendor/version when the
//   save reported one (legacy saves record none), but the
//   filesystem-only catalog scan leaves candidate `vendor` empty
//   (only a worker probe fills it), so in production relink the vendor
//   component is normally one-sided (stored only) and does not
//   discriminate: two same-name+format builds from different vendors
//   stay ambiguous and are refused rather than guessed between. (The
//   relink registration below must therefore never assert a stored
//   vendor onto a portable candidate the probe did not verify —
//   round-23 P2#4.)
// - version / architecture / bitness: deliberately absent. None is
//   persisted per placeholder in a form comparable across OSes (the
//   saved `architecture` is the saving host's, and a different-OS build
//   of the same plug-in version still differs), so requiring them
//   would defeat the fallback's purpose.

/// One side's portable identity: normalized name + format, plus the
/// vendor key when that side genuinely reports a vendor.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PortablePluginIdentity {
    /// Bundle stem as written (diagnostics only; matching uses `name_key`).
    name: String,
    name_key: String,
    /// Catalog spelling: `clap` / `vst3` / `au`.
    format: String,
    vendor_key: Option<String>,
}

/// The catalog's name normalization, mirrored exactly: ASCII
/// alphanumerics kept, lowercased, everything else dropped.
fn portable_name_key(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Last path segment, splitting on both separators so a Windows-saved
/// path still reads correctly on a POSIX host (and vice versa).
fn portable_last_segment(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The bundle stem of `path` (last segment minus its final extension).
fn portable_path_stem(path: &str) -> &str {
    let segment = portable_last_segment(path);
    match segment.rfind('.') {
        // A leading dot is an extension-only segment (".vst3"): no stem.
        Some(0) => "",
        None => segment,
        Some(index) => &segment[..index],
    }
}

/// Format of a stored/candidate path by extension, in catalog spelling.
/// Manual segment parsing (not `Path::extension`) so a path saved on
/// another OS still classifies on this host.
fn portable_format_for_path(path: &str) -> Option<String> {
    let segment = portable_last_segment(path);
    let (_, extension) = segment.rsplit_once('.')?;
    if extension.eq_ignore_ascii_case("vst3") {
        Some("vst3".to_owned())
    } else if extension.eq_ignore_ascii_case("clap") {
        Some("clap".to_owned())
    } else if extension.eq_ignore_ascii_case("component") {
        Some("au".to_owned())
    } else {
        None
    }
}

/// Normalized vendor key, or `None` when the vendor is unreported
/// (empty/blank) or carries the registry's `unknown` sentinel — an
/// unreported vendor must never compare equal to (or against) a real one.
fn portable_vendor_key(vendor: &str) -> Option<String> {
    let key = portable_name_key(vendor);
    (!key.is_empty() && key != "unknown").then_some(key)
}

/// Portable identity of a stored (missing) plug-in from its persisted
/// path/id. `None` when no format can be derived from the stored path
/// (the format is never guessed from the id) or the name normalizes to
/// empty.
fn portable_identity_for_stored_path(
    stored_path: &str,
    plugin_id: &str,
) -> Option<PortablePluginIdentity> {
    portable_identity_for_stored_path_with_vendor(stored_path, plugin_id, None)
}

/// [`portable_identity_for_stored_path`] with a caller-known vendor.
/// Production relink passes the placeholder's persisted vendor
/// (`entry.vendor`, `None` only for legacy saves that recorded none),
/// so a reported vendor discriminates same-name candidates whenever
/// the candidate side reports one too.
fn portable_identity_for_stored_path_with_vendor(
    stored_path: &str,
    plugin_id: &str,
    vendor: Option<&str>,
) -> Option<PortablePluginIdentity> {
    let format = portable_format_for_path(stored_path)?;
    let stem = portable_path_stem(stored_path);
    let name = if stem.trim().is_empty() {
        plugin_id.trim()
    } else {
        stem
    };
    let name_key = portable_name_key(name);
    if name_key.is_empty() {
        return None;
    }
    Some(PortablePluginIdentity {
        name: name.to_owned(),
        name_key,
        format,
        vendor_key: vendor.and_then(portable_vendor_key),
    })
}

/// Portable identity of one catalog candidate. The catalog `name` is
/// already the bundle stem; a blank name falls back to its path stem.
/// `None` for formats outside the catalog's set or an empty name key.
fn portable_identity_for_candidate(
    plugin: &crate::plugin_catalog::InstalledPlugin,
) -> Option<PortablePluginIdentity> {
    let format = plugin.format.trim().to_ascii_lowercase();
    if !matches!(format.as_str(), "clap" | "vst3" | "au") {
        return None;
    }
    let name = if plugin.name.trim().is_empty() {
        portable_path_stem(&plugin.path)
    } else {
        plugin.name.trim()
    };
    let name_key = portable_name_key(name);
    if name_key.is_empty() {
        return None;
    }
    Some(PortablePluginIdentity {
        name: name.to_owned(),
        name_key,
        format,
        vendor_key: portable_vendor_key(&plugin.vendor),
    })
}

/// Name+format must match exactly; vendor must match when both sides
/// report one (a one-sided vendor never blocks: it is unreported, not
/// evidence of a different plug-in).
fn portable_identity_matches(
    stored: &PortablePluginIdentity,
    candidate: &PortablePluginIdentity,
) -> bool {
    stored.name_key == candidate.name_key
        && stored.format == candidate.format
        && match (&stored.vendor_key, &candidate.vendor_key) {
            (Some(stored_vendor), Some(candidate_vendor)) => stored_vendor == candidate_vendor,
            _ => true,
        }
}

/// Sorted, deduplicated paths of the non-quarantined catalog entries
/// whose portable identity matches `stored`. The caller decides:
/// exactly one path relinks, zero refuses `relink_no_match`, several
/// refuse `relink_ambiguous` with this list — never a silent pick.
fn portable_relink_candidate_paths(
    stored: &PortablePluginIdentity,
    catalog: &[crate::plugin_catalog::InstalledPlugin],
) -> Vec<String> {
    let mut paths: Vec<String> = catalog
        .iter()
        .filter(|plugin| !plugin.quarantined)
        .filter_map(|plugin| {
            let candidate = portable_identity_for_candidate(plugin)?;
            portable_identity_matches(stored, &candidate).then(|| plugin.path.clone())
        })
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Cleans one relink binary hash for equality/binding, mirroring
/// `clean_plugin_probe_binary_hash` in the contracts crate (trimmed,
/// lowercased; blank/oversize/control-carrying is absent).
fn clean_relink_binary_hash(value: &str) -> Option<String> {
    let text = value.trim();
    (!text.is_empty()
        && text.len() <= 256
        && !text.chars().any(|character| character.is_control()))
    .then(|| text.to_ascii_lowercase())
}

/// Registers the descriptor identity (vendor/version) of a successful
/// relink candidate under the candidate path, so the save-time stamp
/// (`stamp_plugin_probe_identities`, keyed by bundle path) finds it on
/// the next save.
///
/// Round-21 P2#3: the relink insert (`add_sandboxed_plugin`) performs
/// admission+insert only — unlike the named-insert/diagnostic paths it
/// never probes, so nothing registered the candidate's identity; load
/// had seeded the registry only under the *stored* path. After a
/// portable relink to a new path the placeholder (the stamp's other
/// source) is removed, the stamp lookup for the new path missed, and
/// the resaved instance carried `vendor: None` — losing the very
/// discrimination a later cross-OS relink needs (it would then accept
/// a different-vendor build one-sided).
///
/// Round-23 P2#3+P2#4 (batch 334): the round-21 registration was
/// hash-blind and its carryover premise was vacuous in production.
/// The portable matcher never compares vendor (the filesystem scan
/// leaves candidate vendor empty), so "the match decision asserted
/// the vendor" asserted nothing: a unique same-name+format
/// different-vendor candidate whose probe fails (or AU, which
/// reports no vendor) inherited the stored vendor under the
/// candidate path bound to the candidate hash, and the resave
/// persisted the wrong vendor permanently. Symmetrically, the
/// same-path branch assumed hash-stage byte-identity but also fired
/// for portable-stage same-path candidates (binary replaced in
/// place, hash changed): with no newer probe it left the load-seeded
/// `H_old` binding in place (stamp miss, vendor dropped), and with a
/// probe already run it legacy-merged placeholder values over the
/// `H_new`-bound probed truth (stamp hit, stale vendor persisted
/// onto the new binary). Exact decision table (`byte_identical` =
/// `match_kind == "binary_hash"` with a non-empty candidate hash
/// equal to the stored hash — hash equality proves byte-identity;
/// every registration is hash-bound to `candidate_binary_hash` via
/// `register_plugin_probe_identity_with_hash`, never the legacy
/// hash-less form):
///
/// | # | condition | registration |
/// |---|---|---|
/// | 1 | `candidate == entry.stored_path` and byte-identical | placeholder vendor+version, hash-bound; no probe |
/// | 2 | catalog row reports a vendor | catalog vendor+version, hash-bound; no probe |
/// | 3 | probe reports a vendor (hash-aware lookup at the candidate path hits) | probed vendor+version win, (re)bound to candidate hash |
/// | 4 | probe reports no vendor and byte-identical (moved copy found by the hash stage) | stored vendor carried (vendor only), hash-bound |
/// | 5 | otherwise — portable different-path, or same-path with a replaced binary (hash differs), probe reporting no vendor or unavailable | NO stored-vendor carry: hash-only registration (binds candidate hash; clears stale fields on hash change) — or nothing when the candidate hash is empty |
///
/// Row 5 is the P2#4 fix: a portable match judged only name+format
/// (candidate vendor unreported in production), so it carries no
/// evidence about the candidate's vendor; asserting the stored
/// vendor would fabricate identity. Row 4 keeps the carry only
/// where the hash stage proved byte-identity. A same-path candidate
/// whose hash differs is NOT row 1: it falls through to rows 2/3/5
/// exactly like a portable candidate (P2#3). The row-3 lookup is
/// hash-aware so a load-seeded `H_old` entry at the candidate path
/// is never mistaken for probe truth, and a probe that already ran
/// (registered `H_new` truth) is preserved rather than overwritten
/// by placeholder values. Version is not carried in rows 4/5: the
/// portable matcher never compares version; row 4's vendor-only
/// carry preserves the pre-existing hash-stage behavior. A
/// failing/empty probe never fails the relink: registration is
/// best-effort identity bookkeeping after the committed swap.
fn register_relinked_plugin_identity(
    entry: &crate::project::MissingPluginPlaceholder,
    candidate: &str,
    candidate_binary_hash: &str,
    match_kind: &str,
    catalog_vendor: &str,
    catalog_version: &str,
    probe: impl FnOnce(&str),
) {
    let clean = crate::project_contracts::clean_plugin_probe_identity_text;
    let placeholder_vendor = entry.vendor.as_deref().and_then(clean);
    let placeholder_version = clean(&entry.plugin_version).unwrap_or_default();
    let candidate_hash = clean_relink_binary_hash(candidate_binary_hash);
    let stored_hash = clean_relink_binary_hash(&entry.binary_hash);
    let byte_identical = match_kind == "binary_hash"
        && candidate_hash.is_some()
        && candidate_hash == stored_hash;
    let hash_binding = candidate_hash.as_deref();
    let register = |vendor: Option<&str>, version: &str| {
        crate::project_contracts::register_plugin_probe_identity_with_hash(
            candidate,
            vendor,
            version,
            hash_binding,
        );
    };
    // Row 1: same-path byte-identical (hash equality proves identity).
    if candidate == entry.stored_path && byte_identical {
        register(placeholder_vendor.as_deref(), &placeholder_version);
        return;
    }
    // Row 2: catalog-reported vendor wins without probing.
    if let Some(vendor) = clean(catalog_vendor) {
        let version = clean(catalog_version).unwrap_or_default();
        register(Some(vendor.as_str()), &version);
        return;
    }
    // Row 3: probe the candidate first; a probe-reported vendor is
    // the candidate binary's own truth. The lookup is hash-aware so a
    // stale load-seeded entry bound to the old hash cannot masquerade
    // as probe truth, and an already-run probe's truth survives.
    probe(candidate);
    if let Some(probed) =
        crate::project_contracts::plugin_probe_identity_for_path_and_hash(candidate, hash_binding)
    {
        if let Some(vendor) = probed.vendor.as_deref() {
            register(Some(vendor), &probed.version);
            return;
        }
    }
    // Row 4: byte-identical moved copy (hash stage) — carry vendor only.
    if byte_identical {
        register(placeholder_vendor.as_deref(), "");
        return;
    }
    // Row 5: no carry. Hash-only binding (or nothing when the
    // candidate hash is empty, per the contracts no-op rule).
    register(None, "");
}
