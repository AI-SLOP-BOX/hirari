//! View cards for the AmeUI shell.
use crate::ameui::*;

/// One missing-plugin placeholder as `missing_plugins_json` reports it:
/// the stored identity a save re-emits and a relink matches on, plus the
/// load failure `reason`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct MissingPluginRow {
    track_id: u32,
    slot: u32,
    path: String,
    plugin_id: String,
    binary_hash: String,
    reason: String,
}

/// One hash-changed plugin as `changed_plugins_json` reports it: the
/// binary exists at the stored path but no longer hashes to the stored
/// hash. `state_applied` says whether the preserved state was accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ChangedPluginRow {
    track_id: u32,
    slot: u32,
    path: String,
    stored_hash: String,
    current_hash: String,
    state_applied: bool,
}

/// One quarantined entry of the installed-plugin catalog. There is no
/// dedicated quarantine-list core API; the listing is the existing
/// `installed_plugin_catalog_json` filtered on its per-plugin
/// `quarantined` flag, and clearing goes through
/// `clear_plugin_quarantine_diagnostic_json(path)`. The
/// vendor/version/architecture/bitness fields are the catalog's
/// probe-reported identity when a probe filled them (empty/0 from
/// the filesystem-only scan) and only paint when present. Orphan
/// quarantine hashes (no catalog row) are listed in the BLOCKLIST
/// section instead, with a clear-by-hash path.
#[derive(Clone, Debug, PartialEq, Eq)]
struct QuarantinedPluginRow {
    name: String,
    format: String,
    path: String,
    binary_hash: String,
    vendor: String,
    version: String,
    architecture: String,
    bitness: u64,
}

/// One BLOCKLIST row from `HirariCore::registry_snapshot_json`:
/// either a Plugin Manager registry inspection blocked with a
/// reason (clearable by path across quarantine + scan-cache +
/// registry), a fingerprint scan-cache blacklist record (clearable
/// by fingerprint, or by path when the record carries none), or an
/// orphan quarantine hash with no catalog row (clearable by hash).
/// Registry inspections carry no binary hash, so `binary_hash`
/// stays empty on blocked rows and is the full hash on orphan rows.
/// Scan-cache rows carry the stored numeric reason and fingerprint
/// in `scan_cache_reason` / `scan_cache_fingerprint` (the latter
/// `None` on legacy fingerprint-less records) and leave `reason`
/// empty; the fingerprint store has no name/vendor metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
struct BlocklistRow {
    name: String,
    path: String,
    reason: String,
    binary_hash: String,
    vendor: String,
    version: String,
    architecture: String,
    bitness: u64,
    orphan_hash: bool,
    scan_cache_entry: bool,
    scan_cache_reason: Option<u32>,
    scan_cache_fingerprint: Option<u64>,
}

/// One effective scan root as the registry snapshot reports it: the
/// folder the catalog scan actually walks plus which source
/// contributed it (`default` / `env` / `persisted`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct EffectiveScanRootRow {
    path: String,
    source: String,
}

/// One scan failure as the registry snapshot reports it: the unreadable
/// root/folder or unreadable-or-empty candidate, with the reason the
/// scan recorded for it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ScanFailureRow {
    path: String,
    reason: String,
}

/// Parses `HirariCore::missing_plugins_json`. `None` is the
/// unavailable/malformed response, kept distinct from an empty (but
/// readable) list.
fn parse_missing_plugins(json: &str) -> Option<Vec<MissingPluginRow>> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let entries = value.get("missing_plugins")?.as_array()?;
    Some(
        entries
            .iter()
            .filter_map(|entry| {
                Some(MissingPluginRow {
                    track_id: u32::try_from(entry.get("track_id")?.as_u64()?).ok()?,
                    slot: u32::try_from(entry.get("slot")?.as_u64()?).ok()?,
                    path: entry
                        .get("path")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    plugin_id: entry
                        .get("plugin_id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    binary_hash: entry
                        .get("binary_hash")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    reason: entry
                        .get("reason")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                })
            })
            .collect(),
    )
}

/// Parses `HirariCore::changed_plugins_json`; `None` mirrors
/// [`parse_missing_plugins`].
fn parse_changed_plugins(json: &str) -> Option<Vec<ChangedPluginRow>> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let entries = value.get("changed_plugins")?.as_array()?;
    Some(
        entries
            .iter()
            .filter_map(|entry| {
                Some(ChangedPluginRow {
                    track_id: u32::try_from(entry.get("track_id")?.as_u64()?).ok()?,
                    slot: u32::try_from(entry.get("slot")?.as_u64()?).ok()?,
                    path: entry
                        .get("path")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    stored_hash: entry
                        .get("stored_hash")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    current_hash: entry
                        .get("current_hash")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    state_applied: entry
                        .get("state_applied")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                })
            })
            .collect(),
    )
}

/// Parses the quarantined subset of `installed_plugin_catalog_json`,
/// preserving catalog order. Entries without a path cannot be cleared
/// (the core clear API is path-keyed), so they are skipped rather than
/// painted as dead rows.
fn parse_quarantined_plugins(catalog_json: &str) -> Vec<QuarantinedPluginRow> {
    let Ok(catalog) = serde_json::from_str::<serde_json::Value>(catalog_json) else {
        return Vec::new();
    };
    let Some(plugins) = catalog.get("plugins").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    plugins
        .iter()
        .filter(|plugin| {
            plugin
                .get("quarantined")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        })
        .filter_map(|plugin| {
            let path = plugin.get("path")?.as_str()?.to_owned();
            if path.trim().is_empty() {
                return None;
            }
            Some(QuarantinedPluginRow {
                name: plugin
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                format: plugin
                    .get("format")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                path,
                binary_hash: plugin
                    .get("binary_hash")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                vendor: plugin
                    .get("vendor")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                version: plugin
                    .get("version")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                architecture: plugin
                    .get("architecture")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                bitness: plugin
                    .get("bitness")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            })
        })
        .collect()
}

/// Human-readable block reason for one registry inspection: the
/// snapshot's `block_reason_text` when present, else the
/// externally-tagged `block_reason` enum decoded conservatively
/// (`{"LoadFailure":"..."}` → `load_failure: ...`, unit variants →
/// their snake-case names).
fn blocklist_reason_text(entry: &serde_json::Value) -> String {
    if let Some(text) = entry
        .get("block_reason_text")
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.trim().is_empty())
    {
        return text.to_owned();
    }
    match entry.get("block_reason") {
        Some(serde_json::Value::String(reason)) if !reason.trim().is_empty() => reason.clone(),
        Some(serde_json::Value::Object(map)) => {
            let Some((kind, detail)) = map.iter().next() else {
                return "blocked".to_owned();
            };
            let snake = kind
                .chars()
                .enumerate()
                .flat_map(|(index, ch)| {
                    if ch.is_ascii_uppercase() && index > 0 {
                        vec!['_', ch.to_ascii_lowercase()]
                    } else {
                        vec![ch.to_ascii_lowercase()]
                    }
                })
                .collect::<String>();
            match detail.as_str().filter(|text| !text.trim().is_empty()) {
                Some(message) => format!("{snake}: {message}"),
                None => snake,
            }
        }
        _ => "blocked".to_owned(),
    }
}

/// Parses `HirariCore::registry_snapshot_json` into BLOCKLIST rows:
/// registry-blocked inspections first (by path, with reason), then
/// fingerprint scan-cache blacklist records (by path, with the
/// stored numeric reason and fingerprint), then orphan quarantine
/// hashes (quarantined hashes with no catalog row). Rows already
/// covered by the QUARANTINED section — a blocked inspection whose
/// path is a quarantined catalog row, or a hash that catalog row
/// carries — are skipped so the same plug-in never paints two
/// clear actions. Scan-cache rows are instead deduped against the
/// registry blocklist by path: the registry clear-by-path already
/// reaches the scan-cache store, so a twin row would offer the same
/// removal twice; a quarantined catalog clear reaches only the
/// quarantine store, so a scan-cache row for a quarantined path
/// stays (its clear is a distinct store). Scan-cache entries
/// without a path or a numeric stored reason are skipped rather
/// than painted with invented values. `None` is the
/// unavailable/malformed response, kept distinct from an empty
/// (but readable) list.
fn parse_blocklist_snapshot(
    snapshot_json: &str,
    quarantined: &[QuarantinedPluginRow],
) -> Option<Vec<BlocklistRow>> {
    let value: serde_json::Value = serde_json::from_str(snapshot_json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let catalog_paths: std::collections::HashSet<&str> =
        quarantined.iter().map(|row| row.path.as_str()).collect();
    let catalog_hashes: std::collections::HashSet<&str> = quarantined
        .iter()
        .map(|row| row.binary_hash.as_str())
        .filter(|hash| !hash.is_empty())
        .collect();
    // Every registry-blocklist path in the snapshot, whether or not
    // the row itself paints (a catalogued row is deduped below):
    // scan-cache twins of any of them are skipped, because the
    // registry clear-by-path reaches the scan-cache store too.
    let registry_blocklist_paths: std::collections::HashSet<&str> = value
        .get("blocklist")
        .and_then(serde_json::Value::as_array)
        .map(|blocklist| {
            blocklist
                .iter()
                .filter_map(|entry| entry.get("path").and_then(serde_json::Value::as_str))
                .filter(|path| !path.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    let mut rows = Vec::new();
    if let Some(blocklist) = value.get("blocklist").and_then(serde_json::Value::as_array) {
        for entry in blocklist {
            let Some(path) = entry.get("path").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if path.trim().is_empty() || catalog_paths.contains(path) {
                continue;
            }
            rows.push(BlocklistRow {
                name: entry
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                path: path.to_owned(),
                reason: blocklist_reason_text(entry),
                binary_hash: entry
                    .get("binary_hash")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                vendor: entry
                    .get("vendor")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                version: entry
                    .get("version")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                architecture: entry
                    .get("architecture")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                bitness: entry
                    .get("bitness")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
                orphan_hash: false,
                scan_cache_entry: false,
                scan_cache_reason: None,
                scan_cache_fingerprint: None,
            });
        }
    }
    if let Some(entries) = value
        .get("blacklist_entries")
        .and_then(serde_json::Value::as_array)
    {
        let mut seen_scan_cache_paths: std::collections::HashSet<&str> =
            std::collections::HashSet::new();
        for entry in entries {
            let Some(path) = entry.get("path").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if path.trim().is_empty()
                || registry_blocklist_paths.contains(path)
                || !seen_scan_cache_paths.insert(path)
            {
                continue;
            }
            let Some(reason) = entry
                .get("reason")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
            else {
                continue;
            };
            rows.push(BlocklistRow {
                name: String::new(),
                path: path.to_owned(),
                reason: String::new(),
                binary_hash: String::new(),
                vendor: String::new(),
                version: String::new(),
                architecture: String::new(),
                bitness: 0,
                orphan_hash: false,
                scan_cache_entry: true,
                scan_cache_reason: Some(reason),
                scan_cache_fingerprint: entry
                    .get("fingerprint")
                    .and_then(serde_json::Value::as_u64),
            });
        }
    }
    if let Some(hashes) = value
        .get("quarantined_hashes")
        .and_then(serde_json::Value::as_array)
    {
        for hash in hashes {
            let Some(hash) = hash.as_str() else { continue };
            if hash.trim().is_empty() || catalog_hashes.contains(hash) {
                continue;
            }
            rows.push(BlocklistRow {
                name: String::new(),
                path: String::new(),
                reason: "orphan quarantine".to_owned(),
                binary_hash: hash.to_owned(),
                vendor: String::new(),
                version: String::new(),
                architecture: String::new(),
                bitness: 0,
                orphan_hash: true,
                scan_cache_entry: false,
                scan_cache_reason: None,
                scan_cache_fingerprint: None,
            });
        }
    }
    Some(rows)
}

/// Parses the `effective_scan_roots` listing of
/// `HirariCore::registry_snapshot_json` (`{path, source}` rows in scan
/// order). Entries without a path are skipped (nothing to show); a
/// missing/unknown source reads as `default` rather than inventing a
/// label. `None` is the unavailable/malformed response, kept distinct
/// from an empty (but readable) list.
fn parse_effective_scan_roots(snapshot_json: &str) -> Option<Vec<EffectiveScanRootRow>> {
    let value: serde_json::Value = serde_json::from_str(snapshot_json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let entries = value.get("effective_scan_roots")?.as_array()?;
    Some(
        entries
            .iter()
            .filter_map(|entry| {
                let path = entry.get("path")?.as_str()?.trim();
                if path.is_empty() {
                    return None;
                }
                let source = entry
                    .get("source")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|source| !source.is_empty())
                    .unwrap_or("default")
                    .to_owned();
                Some(EffectiveScanRootRow {
                    path: path.to_owned(),
                    source,
                })
            })
            .collect(),
    )
}

/// Parses the `scan_failures` listing of the same snapshot (`{path,
/// reason}` rows from the most recent completed scan). Entries
/// without a path are skipped; a missing reason reads as
/// `scan failed`. `None` mirrors [`parse_effective_scan_roots`].
fn parse_scan_failures(snapshot_json: &str) -> Option<Vec<ScanFailureRow>> {
    let value: serde_json::Value = serde_json::from_str(snapshot_json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let entries = value.get("scan_failures")?.as_array()?;
    Some(
        entries
            .iter()
            .filter_map(|entry| {
                let path = entry.get("path")?.as_str()?.trim();
                if path.is_empty() {
                    return None;
                }
                let reason = entry
                    .get("reason")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|reason| !reason.is_empty())
                    .unwrap_or("scan failed")
                    .to_owned();
                Some(ScanFailureRow {
                    path: path.to_owned(),
                    reason,
                })
            })
            .collect(),
    )
}

/// Whether a bridge diagnostic response (`{"ok":true,...}`) accepted
/// the call. Mirrors the synth/history cards' helper.
fn diagnostic_ok(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

/// The human message of a refused diagnostic (`message`, else `code`),
/// for the feedback line after a failed quarantine clear.
fn diagnostic_message(response: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(response).ok()?;
    value
        .get("message")
        .and_then(serde_json::Value::as_str)
        .filter(|message| !message.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
}

/// The interpreted outcome of one `relink_missing_plugin_json` call.
/// The core reports `ok` as "state applied" on the success path, so a
/// relink whose plugin swapped in but whose state blob was rejected
/// (`relink_state_rejected`, with a `new_path`) is a relinked slot with
/// a feedback note, never a refusal — the placeholder is gone either
/// way. Every other non-`relinked` code refused and left the
/// placeholder intact, even `relink_insert_failed`, which also carries
/// a `new_path`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RelinkOutcome {
    relinked: bool,
    status: String,
    feedback: Option<String>,
}

fn format_relink_outcome(response: &str) -> RelinkOutcome {
    let value: serde_json::Value = match serde_json::from_str(response) {
        Ok(value) => value,
        Err(_) => {
            return RelinkOutcome {
                relinked: false,
                status: "PLUGIN RELINK FAILED".to_owned(),
                feedback: Some("Plugin relink failed: invalid engine response".to_owned()),
            }
        }
    };
    let code = value
        .get("code")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let new_path = value
        .get("new_path")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    // A cross-OS portable-identity substitution swapped in a different
    // OS/arch build of the same plug-in (its binary hash necessarily
    // differs from the stored one): the status names that honestly
    // instead of implying the exact stored binary was found.
    let portable_suffix = if value.get("match_kind").and_then(serde_json::Value::as_str)
        == Some("portable_identity")
    {
        " · portable identity (different OS/arch build)"
    } else {
        ""
    };
    if code == "relinked" {
        let status = match &new_path {
            Some(path) => format!("PLUGIN RELINKED · {path}{portable_suffix}"),
            None => format!("PLUGIN RELINKED{portable_suffix}"),
        };
        return RelinkOutcome {
            relinked: true,
            status,
            feedback: None,
        };
    }
    if code == "relink_state_rejected" {
        if let Some(path) = &new_path {
            return RelinkOutcome {
                relinked: true,
                status: format!("PLUGIN RELINKED · {path}{portable_suffix}"),
                feedback: Some(
                    "Plugin relinked, but its preserved state was rejected \
                     by the new binary"
                        .to_owned(),
                ),
            };
        }
    }
    let mut feedback = format!(
        "Plugin relink failed: {}",
        if code.is_empty() {
            "engine refused the relink"
        } else {
            code.as_str()
        }
    );
    if let Some(matches) = value.get("matches").and_then(serde_json::Value::as_u64) {
        feedback.push_str(&format!(" · {matches} match(es)"));
    }
    RelinkOutcome {
        relinked: false,
        status: "PLUGIN RELINK FAILED".to_owned(),
        feedback: Some(feedback),
    }
}

/// The interpreted outcome of one `relink_all_missing_plugin_json`
/// call: per-plugin results relayed honestly — relinked slots (clean
/// or state-rejected, hash or portable) counted, refused slots named
/// with their diagnostic codes in the feedback line, never a single
/// blanket success when some slots refused.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RelinkAllOutcome {
    total: usize,
    relinked: usize,
    refused: usize,
    status: String,
    feedback: Option<String>,
}

fn format_relink_all_outcome(response: &str) -> RelinkAllOutcome {
    let value: serde_json::Value = match serde_json::from_str(response) {
        Ok(value) => value,
        Err(_) => {
            return RelinkAllOutcome {
                total: 0,
                relinked: 0,
                refused: 0,
                status: "PLUGIN RELINK FAILED".to_owned(),
                feedback: Some("Plugin relink failed: invalid engine response".to_owned()),
            }
        }
    };
    let results = value
        .get("results")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let total = value
        .get("total")
        .and_then(serde_json::Value::as_u64)
        .map(|count| count as usize)
        .unwrap_or(results.len());
    let mut relinked = 0usize;
    let mut state_rejected = 0usize;
    let mut portable = 0usize;
    let mut refusals: Vec<String> = Vec::new();
    for entry in &results {
        let code = entry
            .get("code")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let is_portable = entry.get("match_kind").and_then(serde_json::Value::as_str)
            == Some("portable_identity");
        match code {
            "relinked" => {
                relinked += 1;
                if is_portable {
                    portable += 1;
                }
            }
            "relink_state_rejected" => {
                relinked += 1;
                state_rejected += 1;
                if is_portable {
                    portable += 1;
                }
            }
            _ => {
                let track_id = entry.get("track_id").and_then(serde_json::Value::as_u64);
                let slot = entry.get("slot").and_then(serde_json::Value::as_u64);
                let mut refusal = match (track_id, slot) {
                    (Some(track_id), Some(slot)) => {
                        format!("track {track_id} slot {slot}: {code}")
                    }
                    _ => code.to_owned(),
                };
                if let Some(matches) = entry.get("matches").and_then(serde_json::Value::as_u64) {
                    refusal.push_str(&format!(" · {matches} match(es)"));
                }
                refusals.push(refusal);
            }
        }
    }
    let refused = refusals.len();
    let status = if total == 0 {
        "NO MISSING PLUGINS".to_owned()
    } else if relinked == 0 {
        "PLUGIN RELINK FAILED".to_owned()
    } else if refused == 0 {
        format!("PLUGINS RELINKED · {relinked}")
    } else {
        format!("PLUGINS RELINKED · {relinked} of {total}")
    };
    let mut notes: Vec<String> = Vec::new();
    if refused > 0 {
        notes.push(format!("Relink refused: {}", refusals.join("; ")));
    }
    if state_rejected > 0 {
        notes.push(format!(
            "{state_rejected} relinked plug-in(s) rejected preserved state"
        ));
    }
    if portable > 0 {
        notes.push(format!(
            "{portable} relinked by portable identity (different OS/arch build)"
        ));
    }
    RelinkAllOutcome {
        total,
        relinked,
        refused,
        status,
        feedback: (!notes.is_empty()).then(|| elide_plugin_label(&notes.join(" · "), 220)),
    }
}

fn elide_plugin_label(label: &str, max_chars: usize) -> String {
    if label.chars().count() <= max_chars {
        return label.to_owned();
    }
    if max_chars == 0 {
        return String::new();
    }
    if max_chars == 1 {
        return "…".to_owned();
    }
    let kept: String = label.chars().take(max_chars - 1).collect();
    format!("{}…", kept.trim_end())
}

/// Leading characters of a binary hash for row labels (full hashes stay
/// in the tooltip/status, never invented shortenings beyond truncation).
fn short_binary_hash(hash: &str) -> String {
    const SHORT_LEN: usize = 8;
    if hash.chars().count() <= SHORT_LEN {
        return hash.to_owned();
    }
    let shortened: String = hash.chars().take(SHORT_LEN).collect();
    format!("{shortened}…")
}

/// Track display name for one diagnostic row: the tracks mirror name
/// when the mirror still holds the track, else a plain `Track <id>`
/// fallback (the mirror refreshes on poll/open, so a stale id can only
/// be a just-loaded project whose mirror has not caught up yet).
fn plugin_track_label(tracks: &[ArrangeTrack], track_id: u32) -> String {
    tracks
        .iter()
        .find(|track| track.id == track_id)
        .map(|track| track.name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| format!("Track {track_id}"))
}

/// Row label for one missing plugin: track, slot, stored path (or the
/// stored plugin id when the path is empty), and the failure reason as
/// stored. The stored path is elided to a caption-safe length; the full
/// identity rides in the RELINK tooltip.
fn missing_row_label(row: &MissingPluginRow, track_name: &str) -> String {
    let identity = if row.path.trim().is_empty() {
        if row.plugin_id.trim().is_empty() {
            "(unknown plugin)".to_owned()
        } else {
            row.plugin_id.clone()
        }
    } else {
        row.path.clone()
    };
    let reason = if row.reason.trim().is_empty() {
        "missing"
    } else {
        row.reason.trim()
    };
    elide_plugin_label(
        &format!("{track_name} · slot {} · {} · {reason}", row.slot, identity),
        88,
    )
}

/// Row label for one changed-hash plugin: track, slot, path, and
/// whether the preserved state was applied, with both hashes shortened
/// to their leading characters.
fn changed_row_label(row: &ChangedPluginRow, track_name: &str) -> String {
    let path = if row.path.trim().is_empty() {
        "(unknown path)"
    } else {
        row.path.as_str()
    };
    let state = if row.state_applied {
        "state applied"
    } else {
        "state NOT applied"
    };
    elide_plugin_label(
        &format!(
            "{track_name} · slot {} · {path} · {state} · {}→{}",
            row.slot,
            short_binary_hash(&row.stored_hash),
            short_binary_hash(&row.current_hash)
        ),
        88,
    )
}

/// ` · vendor · version · architecture · N-bit` suffix painted
/// only from probe-reported catalog fields that are actually
/// present (the filesystem-only scan leaves them empty/0).
fn catalog_metadata_suffix(
    vendor: &str,
    version: &str,
    architecture: &str,
    bitness: u64,
) -> String {
    let mut suffix = String::new();
    for value in [vendor, version, architecture] {
        if !value.trim().is_empty() {
            suffix.push_str(&format!(" · {}", value.trim()));
        }
    }
    if matches!(bitness, 32 | 64) {
        suffix.push_str(&format!(" · {bitness}-bit"));
    }
    suffix
}

/// Row label for one quarantined catalog plugin.
fn quarantine_row_label(row: &QuarantinedPluginRow) -> String {
    let name = if row.name.trim().is_empty() {
        std::path::Path::new(&row.path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("plugin")
            .to_owned()
    } else {
        row.name.clone()
    };
    let format = if row.format.trim().is_empty() {
        String::new()
    } else {
        format!(" · {}", row.format)
    };
    let metadata =
        catalog_metadata_suffix(&row.vendor, &row.version, &row.architecture, row.bitness);
    elide_plugin_label(&format!("{name}{format}{metadata} · {}", row.path), 88)
}

/// Row label for one blocklist entry: name/path/reason for a
/// registry-blocked plug-in (with probe metadata when the snapshot
/// carries it), `scan-cache · path · reason <stored number>` for a
/// fingerprint-blacklist record (the stored reason is an opaque
/// numeric code, painted verbatim; the fingerprint is shortened to
/// its leading digits here and rides full in the CLEAR tooltip), or
/// the shortened orphan hash for a quarantine entry with no catalog
/// row (the full hash rides in the CLEAR tooltip).
fn blocklist_row_label(row: &BlocklistRow) -> String {
    if row.scan_cache_entry {
        let reason = row
            .scan_cache_reason
            .map_or_else(String::new, |reason| reason.to_string());
        let fingerprint = row
            .scan_cache_fingerprint
            .map(|fingerprint| format!(" · fp {}", short_binary_hash(&fingerprint.to_string())))
            .unwrap_or_default();
        return elide_plugin_label(
            &format!("scan-cache · {} · reason {reason}{fingerprint}", row.path),
            88,
        );
    }
    if row.orphan_hash {
        return elide_plugin_label(
            &format!(
                "orphan quarantine · {}",
                short_binary_hash(&row.binary_hash)
            ),
            88,
        );
    }
    let name = if row.name.trim().is_empty() {
        std::path::Path::new(&row.path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("plugin")
            .to_owned()
    } else {
        row.name.clone()
    };
    let metadata =
        catalog_metadata_suffix(&row.vendor, &row.version, &row.architecture, row.bitness);
    let reason = if row.reason.trim().is_empty() {
        "blocked"
    } else {
        row.reason.trim()
    };
    elide_plugin_label(&format!("{name}{metadata} · {} · {reason}", row.path), 88)
}

fn missing_footer(
    missing: &Option<Vec<MissingPluginRow>>,
    page_start: usize,
    page_end: usize,
) -> String {
    match missing {
        None => "Missing plugins unavailable — engine not ready.".to_owned(),
        Some(rows) if rows.is_empty() => "No missing plugins.".to_owned(),
        Some(rows) if rows.len() > MISSING_VISIBLE_ROWS => format!(
            "Showing missing plugins {}–{page_end} of {} — \
             RELINK searches by stored binary hash, then portable \
             name+format identity (cross-OS builds).",
            page_start + 1,
            rows.len()
        ),
        Some(rows) => format!(
            "{} missing plugin(s) — RELINK searches by stored binary hash, \
             then portable name+format identity (cross-OS builds).",
            rows.len()
        ),
    }
}

fn changed_footer(
    changed: &Option<Vec<ChangedPluginRow>>,
    page_start: usize,
    page_end: usize,
) -> String {
    match changed {
        None => "Changed plugins unavailable — engine not ready.".to_owned(),
        Some(rows) if rows.is_empty() => "No changed plugins.".to_owned(),
        Some(rows) if rows.len() > CHANGED_VISIBLE_ROWS => format!(
            "Showing changed plugins {}–{page_end} of {} — informational only; \
             no reset action is offered yet.",
            page_start + 1,
            rows.len()
        ),
        Some(rows) => format!(
            "{} changed plugin(s) — informational only; no reset action \
             is offered yet.",
            rows.len()
        ),
    }
}

fn quarantine_footer(
    quarantined: &Option<Vec<QuarantinedPluginRow>>,
    page_start: usize,
    page_end: usize,
) -> String {
    match quarantined {
        None => "Quarantined plugins unavailable — engine not ready.".to_owned(),
        Some(rows) if rows.is_empty() => "No quarantined plugins.".to_owned(),
        Some(rows) if rows.len() > QUARANTINE_VISIBLE_ROWS => format!(
            "Showing quarantined plugins {}–{page_end} of {} — CLEAR \
             re-admits the installed binary.",
            page_start + 1,
            rows.len()
        ),
        Some(rows) => format!(
            "{} quarantined plugin(s) — CLEAR re-admits the installed binary.",
            rows.len()
        ),
    }
}

fn blocklist_footer(
    blocklisted: &Option<Vec<BlocklistRow>>,
    page_start: usize,
    page_end: usize,
) -> String {
    match blocklisted {
        None => "Blocklist unavailable — engine not ready.".to_owned(),
        Some(rows) if rows.is_empty() => {
            "No blocklisted plugins, scan-cache entries, or orphan quarantine entries.".to_owned()
        }
        Some(rows) if rows.len() > BLOCKLIST_VISIBLE_ROWS => format!(
            "Showing blocklist entries {}–{page_end} of {} — \
             CLEAR re-admits the plug-in, clears a scan-cache entry, or removes \
             the orphan hash.",
            page_start + 1,
            rows.len()
        ),
        Some(rows) => format!(
            "{} blocklist entr{} — CLEAR re-admits the plug-in, clears a \
             scan-cache entry, or removes the orphan hash.",
            rows.len(),
            if rows.len() == 1 { "y" } else { "ies" }
        ),
    }
}

/// The catalog JSON rescans plugin roots and probes the sandbox
/// worker, so it cannot be re-read on every paint. Cache the parsed
/// quarantined subset keyed by core address with a short TTL (the
/// plugin-strip favorites idiom), and update the cached entry in place
/// only after the core accepts a clear. The missing/changed
/// diagnostics are cheap in-memory reads and are re-read at paint time
/// like the MIDI-learn bindings, so they carry no cache.
const PLUGIN_MANAGER_CATALOG_TTL: std::time::Duration = std::time::Duration::from_secs(5);

thread_local! {
    static PLUGIN_MANAGER_CATALOG: std::cell::RefCell<
        Option<(usize, std::time::Instant, Vec<QuarantinedPluginRow>)>,
    > = std::cell::RefCell::new(None);
}

fn cached_quarantined_plugins(core: &HirariCore) -> Vec<QuarantinedPluginRow> {
    let key = core as *const HirariCore as usize;
    PLUGIN_MANAGER_CATALOG.with(|slot| {
        let now = std::time::Instant::now();
        let mut slot = slot.borrow_mut();
        let fresh = matches!(&*slot, Some((k, at, _))
            if *k == key && now.duration_since(*at) < PLUGIN_MANAGER_CATALOG_TTL);
        if !fresh {
            let parsed = parse_quarantined_plugins(&core.installed_plugin_catalog_json());
            *slot = Some((key, now, parsed));
        }
        slot.as_ref()
            .map(|(_, _, entries)| entries.clone())
            .unwrap_or_default()
    })
}

fn note_quarantine_cleared(core: &HirariCore, path: &str) {
    let key = core as *const HirariCore as usize;
    PLUGIN_MANAGER_CATALOG.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some((k, _, entries)) = slot.as_mut() {
            if *k == key {
                entries.retain(|entry| entry.path != path);
            }
        }
    });
}

/// Drops the cached catalog entry for `core` so the next paint rescans
/// instead of serving the TTL-stale quarantined subset.
fn invalidate_plugin_manager_catalog(core: &HirariCore) {
    let key = core as *const HirariCore as usize;
    PLUGIN_MANAGER_CATALOG.with(|slot| {
        let mut slot = slot.borrow_mut();
        if matches!(&*slot, Some((k, _, _)) if *k == key) {
            *slot = None;
        }
    });
}

/// Seeds the cache from a rescan the card just paid for, so the fresh
/// quarantined subset paints immediately without a second scan.
fn seed_plugin_manager_catalog(core: &HirariCore, entries: Vec<QuarantinedPluginRow>) {
    let key = core as *const HirariCore as usize;
    PLUGIN_MANAGER_CATALOG.with(|slot| {
        *slot.borrow_mut() = Some((key, std::time::Instant::now(), entries));
    });
}

/// Interpreted outcome of one `rescan_plugins_diagnostic_json` call:
/// the found/skipped counts the status line names, plus the fresh
/// quarantined subset parsed from the same response.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RescanReport {
    ok: bool,
    status: String,
    feedback: Option<String>,
    quarantined: Vec<QuarantinedPluginRow>,
    skipped_count: usize,
    scan_failures: Vec<ScanFailureRow>,
}

/// RESCAN feedback line: the skipped count (historical wording,
/// unchanged when no failure entries are known) plus, when the scan
/// recorded failures, their count and the first failure's path and
/// reason so an unreadable folder is visible without hunting.
fn rescan_feedback_text(skipped_count: usize, failures: &[ScanFailureRow]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if skipped_count > 0 {
        parts.push(format!(
            "Plugin rescan skipped {skipped_count} unreadable or invalid entr{}",
            if skipped_count == 1 { "y" } else { "ies" }
        ));
    }
    if !failures.is_empty() {
        let first = &failures[0];
        let first_label = elide_plugin_label(
            &format!(
                "{}: {} — {}",
                if skipped_count > 0 {
                    "first scan failure"
                } else {
                    "Plugin rescan reported scan failures"
                },
                first.path,
                first.reason
            ),
            120,
        );
        let count_label = format!(
            "{count} scan failure{plural}",
            count = failures.len(),
            plural = if failures.len() == 1 { "" } else { "s" }
        );
        parts.push(if skipped_count > 0 {
            format!("{count_label} ({first_label})")
        } else {
            first_label
        });
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn format_rescan_report(response: &str) -> RescanReport {
    let parsed = (|| -> Option<(usize, usize, Vec<ScanFailureRow>)> {
        let value: serde_json::Value = serde_json::from_str(response).ok()?;
        if value.get("ok")?.as_bool()? != true {
            return None;
        }
        let plugin_count = usize::try_from(value.get("plugin_count")?.as_u64()?).ok()?;
        let skipped_count = usize::try_from(
            value
                .get("skipped_count")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
        )
        .ok()?;
        // Forward-compatible: a rescan diagnostic that grows a
        // `scan_failures` listing parses here; older responses simply
        // carry none (the card merges the registry snapshot's listing).
        let scan_failures = value
            .get("scan_failures")
            .and_then(serde_json::Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| {
                        let path = entry.get("path")?.as_str()?.trim();
                        if path.is_empty() {
                            return None;
                        }
                        Some(ScanFailureRow {
                            path: path.to_owned(),
                            reason: entry
                                .get("reason")
                                .and_then(serde_json::Value::as_str)
                                .map(str::trim)
                                .filter(|reason| !reason.is_empty())
                                .unwrap_or("scan failed")
                                .to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some((plugin_count, skipped_count, scan_failures))
    })();
    match parsed {
        Some((plugin_count, skipped_count, scan_failures)) => {
            let feedback = rescan_feedback_text(skipped_count, &scan_failures);
            RescanReport {
                ok: true,
                status: format!("PLUGINS RESCANNED · {plugin_count} found"),
                feedback,
                quarantined: parse_quarantined_plugins(response),
                skipped_count,
                scan_failures,
            }
        }
        None => RescanReport {
            ok: false,
            status: "PLUGIN RESCAN FAILED".to_owned(),
            feedback: Some(format!(
                "Plugin rescan failed: {}",
                diagnostic_message(response)
                    .unwrap_or_else(|| "the engine refused the rescan".to_owned())
            )),
            quarantined: Vec::new(),
            skipped_count: 0,
            scan_failures: Vec::new(),
        },
    }
}

/// Extra scan-folder rows the panel always paints (see
/// [`MISSING_VISIBLE_ROWS`]). The slots paint one page of folders
/// at a time (see [`scan_paths_page_range`]), so folders past the
/// first page stay reachable through the NEXT / PREVIOUS buttons
/// instead of being cut off below the first page.
const SCAN_PATH_VISIBLE_ROWS: usize = 4;

// In-progress scan-path editor text. The card has no app-owned state
// slot, so the draft lives in a thread-local side table (the
// inspector track-name field precedent) and survives view rebuilds;
// a successful ADD clears it.
thread_local! {
    static PLUGIN_SCAN_PATH_DRAFT: std::cell::RefCell<String> =
        std::cell::RefCell::new(String::new());
}

fn scan_path_draft() -> String {
    PLUGIN_SCAN_PATH_DRAFT.with(|draft| draft.borrow().clone())
}

fn set_scan_path_draft(text: String) {
    PLUGIN_SCAN_PATH_DRAFT.with(|draft| *draft.borrow_mut() = text);
}

fn clear_scan_path_draft() {
    PLUGIN_SCAN_PATH_DRAFT.with(|draft| draft.borrow_mut().clear());
}

/// ADD (and field-submit) commit: validates the draft against the
/// persisted list, stores persist-first, and only then clears the
/// draft and reports success. The painted list re-reads preferences,
/// so a refused store never moves it.
fn add_scan_path_from_draft(status: &State<String>, feedback: &State<Option<String>>) -> bool {
    let candidate = scan_path_draft();
    let candidate = candidate.trim().to_owned();
    if candidate.is_empty() {
        feedback.set(Some("Plugin scan path rejected: path is empty".to_owned()));
        return false;
    }
    let current = crate::ui_shared::preferences::load_plugin_scan_paths();
    let Some(next) = crate::ui_shared::preferences::append_plugin_scan_path(&current, &candidate)
    else {
        feedback.set(Some(format!(
            "Plugin scan path rejected: invalid or already added: {candidate}"
        )));
        return false;
    };
    match crate::ui_shared::preferences::store_plugin_scan_paths(&next) {
        Ok(()) => {
            clear_scan_path_draft();
            status.set(format!("PLUGIN SCAN PATH ADDED · {candidate}"));
            feedback.set(None);
            true
        }
        Err(error) => {
            status.set("PLUGIN SCAN PATH FAILED".to_owned());
            feedback.set(Some(format!("Add plugin scan path failed: {error}")));
            false
        }
    }
}

/// REMOVE commit for one persisted folder: stores the list without it
/// and reports success only after the store accepts.
fn remove_scan_path(path: &str, status: &State<String>, feedback: &State<Option<String>>) -> bool {
    let current = crate::ui_shared::preferences::load_plugin_scan_paths();
    let next: Vec<String> = current
        .iter()
        .filter(|entry| entry.as_str() != path)
        .cloned()
        .collect();
    if next.len() == current.len() {
        feedback.set(Some(format!("Plugin scan path not found: {path}")));
        return false;
    }
    match crate::ui_shared::preferences::store_plugin_scan_paths(&next) {
        Ok(()) => {
            status.set(format!("PLUGIN SCAN PATH REMOVED · {path}"));
            feedback.set(None);
            true
        }
        Err(error) => {
            status.set("PLUGIN SCAN PATH FAILED".to_owned());
            feedback.set(Some(format!("Remove plugin scan path failed: {error}")));
            false
        }
    }
}

fn scan_path_row_label(path: &str) -> String {
    elide_plugin_label(path, 88)
}

/// Effective-root slots (defaults + env + persisted), fixed for the
/// same reason as [`MISSING_VISIBLE_ROWS`]. Eight covers every
/// platform's default list (macOS/Linux: six) plus a couple of
/// env/persisted roots inline; the slots paint one page of roots at
/// a time (see [`effective_roots_page_range`]), so any further
/// env/persisted roots stay reachable through the NEXT / PREVIOUS
/// buttons instead of being cut off below the first page.
const EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS: usize = 8;

/// Scan-failure slots from the most recent scan, fixed like
/// [`MISSING_VISIBLE_ROWS`]. The slots paint one page of failures
/// at a time (see [`scan_failures_page_range`]), so failures past
/// the first page stay reachable through the NEXT / PREVIOUS
/// buttons instead of being cut off below the first page.
const SCAN_FAILURE_VISIBLE_ROWS: usize = 4;

/// Row label for one effective scan root: source, then path (elided
/// to a caption-safe length; the source rides verbatim for the three
/// known labels and unknown sources paint as reported).
fn effective_root_row_label(row: &EffectiveScanRootRow) -> String {
    elide_plugin_label(&format!("{} · {}", row.source, row.path), 88)
}

/// Row label for one scan failure: path, then the recorded reason.
fn scan_failure_row_label(row: &ScanFailureRow) -> String {
    let reason = if row.reason.trim().is_empty() {
        "scan failed"
    } else {
        row.reason.trim()
    };
    elide_plugin_label(&format!("{} · {}", row.path, reason), 88)
}

/// The page the fixed slots paint: `[start, end)` global indexes into
/// the effective-root listing, at most one page long. An unaligned or
/// stale `page_start` aligns down and clamps to the last page, so a
/// stored page can never point past the end of the listing.
fn effective_roots_page_range(page_start: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let last_start =
        (total - 1) / EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS * EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS;
    let start =
        (page_start / EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS * EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS)
            .min(last_start);
    (start, (start + EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS).min(total))
}

/// Page start for the NEXT button: the page after the current one in
/// the listed (defaults, then env, then persisted) order, or `None`
/// when already on the last page (the button stays disabled).
fn effective_roots_next_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = effective_roots_page_range(page_start, total);
    let next = start + EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the PREVIOUS button: the page before the current
/// one, or `None` when already on the first page (disabled then).
fn effective_roots_previous_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = effective_roots_page_range(page_start, total);
    (start > 0).then(|| start - EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS)
}

/// The page the fixed slots paint: `[start, end)` global indexes into
/// the scan-failure listing, at most one page long. An unaligned or
/// stale `page_start` aligns down and clamps to the last page, so a
/// stored page can never point past the end of the listing.
fn scan_failures_page_range(page_start: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let last_start = (total - 1) / SCAN_FAILURE_VISIBLE_ROWS * SCAN_FAILURE_VISIBLE_ROWS;
    let start =
        (page_start / SCAN_FAILURE_VISIBLE_ROWS * SCAN_FAILURE_VISIBLE_ROWS).min(last_start);
    (start, (start + SCAN_FAILURE_VISIBLE_ROWS).min(total))
}

/// Page start for the NEXT button: the page after the current one in
/// the listed order, or `None` when already on the last page (the
/// button stays disabled).
fn scan_failures_next_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = scan_failures_page_range(page_start, total);
    let next = start + SCAN_FAILURE_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the PREVIOUS button: the page before the current
/// one, or `None` when already on the first page (disabled then).
fn scan_failures_previous_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = scan_failures_page_range(page_start, total);
    (start > 0).then(|| start - SCAN_FAILURE_VISIBLE_ROWS)
}

/// The page the fixed slots paint: `[start, end)` global indexes into
/// the changed-plugin listing, at most one page long. An unaligned or
/// stale `page_start` aligns down and clamps to the last page, so a
/// stored page can never point past the end of the listing.
fn changed_plugins_page_range(page_start: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let last_start = (total - 1) / CHANGED_VISIBLE_ROWS * CHANGED_VISIBLE_ROWS;
    let start =
        (page_start / CHANGED_VISIBLE_ROWS * CHANGED_VISIBLE_ROWS).min(last_start);
    (start, (start + CHANGED_VISIBLE_ROWS).min(total))
}

/// Page start for the NEXT button: the page after the current one in
/// the listed order, or `None` when already on the last page (the
/// button stays disabled).
fn changed_plugins_next_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = changed_plugins_page_range(page_start, total);
    let next = start + CHANGED_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the PREVIOUS button: the page before the current
/// one, or `None` when already on the first page (disabled then).
fn changed_plugins_previous_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = changed_plugins_page_range(page_start, total);
    (start > 0).then(|| start - CHANGED_VISIBLE_ROWS)
}

/// The page the fixed slots paint: `[start, end)` global indexes into
/// the quarantined-plugin listing, at most one page long. An unaligned
/// or stale `page_start` aligns down and clamps to the last page, so a
/// stored page can never point past the end of the listing (a CLEAR on
/// the last page, or a later scan reporting fewer quarantined plugins,
/// shrinks the listing under the stored page the same way).
fn quarantined_plugins_page_range(page_start: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let last_start = (total - 1) / QUARANTINE_VISIBLE_ROWS * QUARANTINE_VISIBLE_ROWS;
    let start =
        (page_start / QUARANTINE_VISIBLE_ROWS * QUARANTINE_VISIBLE_ROWS).min(last_start);
    (start, (start + QUARANTINE_VISIBLE_ROWS).min(total))
}

/// Page start for the NEXT button: the page after the current one in
/// the listed order, or `None` when already on the last page (the
/// button stays disabled).
fn quarantined_plugins_next_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = quarantined_plugins_page_range(page_start, total);
    let next = start + QUARANTINE_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the PREVIOUS button: the page before the current
/// one, or `None` when already on the first page (disabled then).
fn quarantined_plugins_previous_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = quarantined_plugins_page_range(page_start, total);
    (start > 0).then(|| start - QUARANTINE_VISIBLE_ROWS)
}

/// The page the fixed slots paint: `[start, end)` global indexes into
/// the missing-plugin listing, at most one page long. An unaligned or
/// stale `page_start` aligns down and clamps to the last page, so a
/// stored page can never point past the end of the listing (a RELINK on
/// the painted page removing its last row, or a later load reporting
/// fewer missing plugins, shrinks the listing under the stored page
/// the same way).
fn missing_plugins_page_range(page_start: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let last_start = (total - 1) / MISSING_VISIBLE_ROWS * MISSING_VISIBLE_ROWS;
    let start =
        (page_start / MISSING_VISIBLE_ROWS * MISSING_VISIBLE_ROWS).min(last_start);
    (start, (start + MISSING_VISIBLE_ROWS).min(total))
}

/// Page start for the NEXT button: the page after the current one in
/// the listed order, or `None` when already on the last page (the
/// button stays disabled).
fn missing_plugins_next_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = missing_plugins_page_range(page_start, total);
    let next = start + MISSING_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the PREVIOUS button: the page before the current
/// one, or `None` when already on the first page (disabled then).
fn missing_plugins_previous_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = missing_plugins_page_range(page_start, total);
    (start > 0).then(|| start - MISSING_VISIBLE_ROWS)
}

/// The page the fixed slots paint: `[start, end)` global indexes into
/// the persisted scan-folder listing, at most one page long. An
/// unaligned or stale `page_start` aligns down and clamps to the
/// last page, so a stored page can never point past the end of the
/// listing.
fn scan_paths_page_range(page_start: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let last_start = (total - 1) / SCAN_PATH_VISIBLE_ROWS * SCAN_PATH_VISIBLE_ROWS;
    let start =
        (page_start / SCAN_PATH_VISIBLE_ROWS * SCAN_PATH_VISIBLE_ROWS).min(last_start);
    (start, (start + SCAN_PATH_VISIBLE_ROWS).min(total))
}

/// Page start for the NEXT button: the page after the current one in
/// the listed order, or `None` when already on the last page (the
/// button stays disabled).
fn scan_paths_next_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = scan_paths_page_range(page_start, total);
    let next = start + SCAN_PATH_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the PREVIOUS button: the page before the current
/// one, or `None` when already on the first page (disabled then).
fn scan_paths_previous_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = scan_paths_page_range(page_start, total);
    (start > 0).then(|| start - SCAN_PATH_VISIBLE_ROWS)
}

/// The page the fixed slots paint: `[start, end)` global indexes into
/// the blocklist listing, at most one page long. An unaligned or
/// stale `page_start` aligns down and clamps to the last page, so a
/// stored page can never point past the end of the listing (a CLEAR
/// on the last page, or a later snapshot reporting fewer blocklist
/// entries, shrinks the listing under the stored page the same way).
fn blocklist_page_range(page_start: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let last_start = (total - 1) / BLOCKLIST_VISIBLE_ROWS * BLOCKLIST_VISIBLE_ROWS;
    let start =
        (page_start / BLOCKLIST_VISIBLE_ROWS * BLOCKLIST_VISIBLE_ROWS).min(last_start);
    (start, (start + BLOCKLIST_VISIBLE_ROWS).min(total))
}

/// Page start for the NEXT button: the page after the current one in
/// the listed order, or `None` when already on the last page (the
/// button stays disabled).
fn blocklist_next_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = blocklist_page_range(page_start, total);
    let next = start + BLOCKLIST_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the PREVIOUS button: the page before the current
/// one, or `None` when already on the first page (disabled then).
fn blocklist_previous_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = blocklist_page_range(page_start, total);
    (start > 0).then(|| start - BLOCKLIST_VISIBLE_ROWS)
}

// First index of the scan-path page the fixed slots paint. Like the
// scan-path draft above, the card has no app-owned state slot for
// this, so the page lives in a thread-local side table and survives
// view rebuilds; NEXT / PREVIOUS move it by one page.
// [`scan_paths_page_range`] clamps a stale start (folders removed
// since the page was turned) to the last page.
thread_local! {
    static SCAN_PATH_PAGE_START: std::cell::RefCell<usize> =
        std::cell::RefCell::new(0);
}

fn scan_path_page_start() -> usize {
    SCAN_PATH_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_scan_path_page_start(page_start: usize) {
    SCAN_PATH_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

// First index of the changed-plugin page the fixed slots paint. Like
// the effective-root page below, the card has no app-owned state
// slot for this, so the page lives in a thread-local side table and
// survives view rebuilds; NEXT / PREVIOUS move it by one page.
// [`changed_plugins_page_range`] clamps a stale start (a later load
// reporting fewer changed plugins) to the last page.
thread_local! {
    static CHANGED_PLUGIN_PAGE_START: std::cell::RefCell<usize> =
        std::cell::RefCell::new(0);
}

fn changed_plugin_page_start() -> usize {
    CHANGED_PLUGIN_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_changed_plugin_page_start(page_start: usize) {
    CHANGED_PLUGIN_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

// First index of the missing-plugin page the fixed slots paint. Like
// the changed-plugin page above, the card has no app-owned state slot
// for this, so the page lives in a thread-local side table and
// survives view rebuilds; NEXT / PREVIOUS move it by one page.
// [`missing_plugins_page_range`] clamps a stale start (a RELINK
// removing the painted page's last row, or a later load reporting
// fewer missing plugins) to the last page.
thread_local! {
    static MISSING_PLUGIN_PAGE_START: std::cell::RefCell<usize> =
        std::cell::RefCell::new(0);
}

fn missing_plugin_page_start() -> usize {
    MISSING_PLUGIN_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_missing_plugin_page_start(page_start: usize) {
    MISSING_PLUGIN_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

// First index of the quarantined-plugin page the fixed slots paint.
// Like the changed-plugin page above, the card has no app-owned state
// slot for this, so the page lives in a thread-local side table and
// survives view rebuilds; NEXT / PREVIOUS move it by one page.
// [`quarantined_plugins_page_range`] clamps a stale start (a CLEAR
// removing the painted page's last row, or a later scan reporting
// fewer quarantined plugins) to the last page.
thread_local! {
    static QUARANTINED_PLUGIN_PAGE_START: std::cell::RefCell<usize> =
        std::cell::RefCell::new(0);
}

fn quarantined_plugin_page_start() -> usize {
    QUARANTINED_PLUGIN_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_quarantined_plugin_page_start(page_start: usize) {
    QUARANTINED_PLUGIN_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

// First index of the scan-failure page the fixed slots paint. Like
// the effective-root page below, the card has no app-owned state
// slot for this, so the page lives in a thread-local side table and
// survives view rebuilds; NEXT / PREVIOUS move it by one page.
// [`scan_failures_page_range`] clamps a stale start (a later scan
// reporting fewer failures) to the last page.
thread_local! {
    static SCAN_FAILURE_PAGE_START: std::cell::RefCell<usize> =
        std::cell::RefCell::new(0);
}

fn scan_failure_page_start() -> usize {
    SCAN_FAILURE_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_scan_failure_page_start(page_start: usize) {
    SCAN_FAILURE_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

// First index of the effective-root page the fixed slots paint. Like
// the scan-path draft above, the card has no app-owned state slot for
// this, so the page lives in a thread-local side table and survives
// view rebuilds; NEXT / PREVIOUS move it by one page.
// [`effective_roots_page_range`] clamps a stale start (roots removed
// from the env/persisted lists) to the last page.
thread_local! {
    static EFFECTIVE_SCAN_ROOT_PAGE_START: std::cell::RefCell<usize> =
        std::cell::RefCell::new(0);
}

fn effective_scan_root_page_start() -> usize {
    EFFECTIVE_SCAN_ROOT_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_effective_scan_root_page_start(page_start: usize) {
    EFFECTIVE_SCAN_ROOT_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

// First index of the blocklist page the fixed slots paint. Like the
// effective-root page above, the card has no app-owned state slot for
// this, so the page lives in a thread-local side table and survives
// view rebuilds; NEXT / PREVIOUS move it by one page.
// [`blocklist_page_range`] clamps a stale start (a CLEAR removing the
// painted page's last row, or a later snapshot reporting fewer
// blocklist entries) to the last page.
thread_local! {
    static BLOCKLIST_PAGE_START: std::cell::RefCell<usize> =
        std::cell::RefCell::new(0);
}

fn blocklist_page_start() -> usize {
    BLOCKLIST_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_blocklist_page_start(page_start: usize) {
    BLOCKLIST_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

fn effective_roots_footer(
    roots: &Option<Vec<EffectiveScanRootRow>>,
    page_start: usize,
    page_end: usize,
) -> String {
    match roots {
        None => "Effective scan roots unavailable — engine not ready.".to_owned(),
        Some(rows) if rows.is_empty() => "No effective scan roots.".to_owned(),
        Some(rows) if rows.len() > EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS => format!(
            "Showing effective scan roots {}–{page_end} of {} — defaults, then \
             HIRARI_PLUGIN_PATHS, then persisted folders.",
            page_start + 1,
            rows.len()
        ),
        Some(rows) => format!(
            "{} effective scan root(s) — defaults, then HIRARI_PLUGIN_PATHS, \
             then persisted folders.",
            rows.len()
        ),
    }
}

fn scan_failures_footer(
    failures: &Option<Vec<ScanFailureRow>>,
    page_start: usize,
    page_end: usize,
) -> String {
    match failures {
        None => "Scan failures unavailable — engine not ready.".to_owned(),
        Some(rows) if rows.is_empty() => {
            "No scan failures in the last scan — every root was readable.".to_owned()
        }
        Some(rows) if rows.len() > SCAN_FAILURE_VISIBLE_ROWS => format!(
            "Showing scan failures {}–{page_end} of {} from the last scan — \
             path and reason.",
            page_start + 1,
            rows.len()
        ),
        Some(rows) => format!(
            "{} scan failure(s) from the last scan — path and reason.",
            rows.len()
        ),
    }
}

fn scan_paths_footer(paths: &[String], page_start: usize, page_end: usize) -> String {
    match paths.len() {
        0 => "No extra scan folders — defaults and HIRARI_PLUGIN_PATHS only.".to_owned(),
        count if count > SCAN_PATH_VISIBLE_ROWS => format!(
            "Showing scan paths {}–{page_end} of {count} extra scan \
             folder(s) — appended after HIRARI_PLUGIN_PATHS; RESCAN applies changes.",
            page_start + 1
        ),
        count => format!(
            "{count} extra scan folder(s) — appended after HIRARI_PLUGIN_PATHS; \
             RESCAN applies changes."
        ),
    }
}

/// Missing-plugin slots the panel always paints, whether or not that
/// many placeholders exist yet. Fixed like the history/versions cards:
/// counts change between frames (a relink removes a row, a load adds
/// one), and a mid-rebuild insertion is exactly what the retained
/// layout cannot absorb — with fixed slots a change only alters slot
/// contents, never the node census. The slots paint one page of
/// missing plugins at a time (see [`missing_plugins_page_range`]), so
/// entries past the first page stay reachable through the NEXT /
/// PREVIOUS buttons instead of being cut off below the first page.
const MISSING_VISIBLE_ROWS: usize = 4;

/// Changed-hash slots, fixed for the same reason as
/// [`MISSING_VISIBLE_ROWS`]. The slots paint one page of changed
/// plugins at a time (see [`changed_plugins_page_range`]), so entries
/// past the first page stay reachable through the NEXT / PREVIOUS
/// buttons instead of being cut off below the first page.
const CHANGED_VISIBLE_ROWS: usize = 4;

/// Quarantined-plugin slots, fixed for the same reason as
/// [`MISSING_VISIBLE_ROWS`]. The slots paint one page of quarantined
/// plugins at a time (see [`quarantined_plugins_page_range`]), so
/// entries past the first page stay reachable through the NEXT /
/// PREVIOUS buttons instead of being cut off below the first page.
const QUARANTINE_VISIBLE_ROWS: usize = 4;

/// Blocklist slots (registry-blocked plug-ins + scan-cache entries +
/// orphan quarantine hashes), fixed for the same reason as
/// [`MISSING_VISIBLE_ROWS`]. The slots paint one page of blocklist
/// entries at a time (see [`blocklist_page_range`]), so entries past
/// the first page stay reachable through the NEXT / PREVIOUS buttons
/// instead of being cut off below the first page.
const BLOCKLIST_VISIBLE_ROWS: usize = 4;

/// Fixed slot-row height, identical for entry and pad slots (see the
/// slot-count note on [`MISSING_VISIBLE_ROWS`]).
const PLUGIN_MANAGER_ROW_HEIGHT: u32 = 28;

impl HirariAmeApp {
    pub(crate) fn plugin_manager_card_view(&self) -> View {
        // PLUGIN MANAGER card (PLUGINS page, trailing after the plugin
        // strip): missing placeholders with per-slot RELINK (stored
        // binary hash, then portable name+format identity for
        // cross-OS builds) plus a RELINK ALL header action,
        // hash-changed plugins as informational captions (their
        // reset action needs a core API decision first), and the
        // catalog's quarantined plugins with CLEAR. Diagnostics are
        // re-read at paint (the MIDI-learn/history pattern, no mirrored
        // app state); only the expensive catalog scan is TTL-cached.
        // The plugin strip's own rows are deliberately unchanged: its
        // per-selected-track rows would need a second gated diagnostics
        // read in a view that paints on every page, and this card
        // already names every missing track/slot.
        let tracks = self.tracks.get();
        let missing: Option<Vec<MissingPluginRow>> = self
            .core
            .as_ref()
            .map(|core| parse_missing_plugins(&core.missing_plugins_json()))
            .unwrap_or(None);
        let changed: Option<Vec<ChangedPluginRow>> = self
            .core
            .as_ref()
            .map(|core| parse_changed_plugins(&core.changed_plugins_json()))
            .unwrap_or(None);
        // The catalog scan is the expensive read, so it is gated to
        // the PLUGINS page (the plugin-strip favorites precedent):
        // describe() builds every card on every page, and an ungated
        // TTL cache would still rescan on pages where this card never
        // paints. Off-page the section reads as an empty (discarded)
        // list; the missing/changed diagnostics above are cheap
        // in-memory reads and stay ungated like the MIDI-learn list.
        let quarantined: Option<Vec<QuarantinedPluginRow>> =
            if self.workspace_screen.get() == "PLUGINS" {
                self.core
                    .as_ref()
                    .map(|core| cached_quarantined_plugins(core))
            } else {
                self.core.as_ref().map(|_| Vec::new())
            };
        // Registry/blocklist snapshot: cheap in-memory reads like
        // the missing/changed diagnostics, but deduped against the
        // quarantined catalog rows above, so it shares their
        // PLUGINS gating (off-page the catalog subset is empty and
        // every blocked row would otherwise look uncatalogued).
        // One registry snapshot feeds the blocklist, the effective
        // scan roots, and the last scan's failures. Fetched after
        // the quarantined catalog read above so a just-completed
        // catalog scan's failures are the ones that paint.
        let snapshot_json: Option<String> = if self.workspace_screen.get() == "PLUGINS" {
            self.core.as_ref().map(|core| core.registry_snapshot_json())
        } else {
            None
        };
        let blocklisted: Option<Vec<BlocklistRow>> = if self.workspace_screen.get() == "PLUGINS" {
            snapshot_json.as_ref().and_then(|snapshot| {
                parse_blocklist_snapshot(snapshot, quarantined.as_deref().unwrap_or(&[]))
            })
        } else {
            self.core.as_ref().map(|_| Vec::new())
        };
        // Effective roots + last-scan failures share the snapshot's
        // PLUGINS gating (off-page views are discarded here).
        let effective_roots: Option<Vec<EffectiveScanRootRow>> =
            if self.workspace_screen.get() == "PLUGINS" {
                snapshot_json
                    .as_deref()
                    .and_then(parse_effective_scan_roots)
            } else {
                self.core.as_ref().map(|_| Vec::new())
            };
        let scan_failures: Option<Vec<ScanFailureRow>> = if self.workspace_screen.get() == "PLUGINS"
        {
            snapshot_json.as_deref().and_then(parse_scan_failures)
        } else {
            self.core.as_ref().map(|_| Vec::new())
        };
        // Persisted extra scan folders, read at paint like the cheap
        // diagnostics (a small JSON read) and gated to PLUGINS with
        // the catalog above: off-page views are discarded here, and
        // the file only needs re-reading where the editor paints.
        let scan_paths: Vec<String> = if self.workspace_screen.get() == "PLUGINS" {
            crate::ui_shared::preferences::load_plugin_scan_paths()
        } else {
            Vec::new()
        };

        let missing_count = missing.as_ref().map_or(0, Vec::len);
        let changed_count = changed.as_ref().map_or(0, Vec::len);
        let quarantined_count = quarantined.as_ref().map_or(0, Vec::len);
        let blocklisted_count = blocklisted.as_ref().map_or(0, Vec::len);

        let mut rows: Vec<View> = Vec::new();
        rows.push(View::HStack(vec![
            icon("effects"),
            View::Text("PLUGIN MANAGER".to_owned()),
            View::Caption(format!(
                "{missing_count} missing · {changed_count} changed · \
                 {quarantined_count} quarantined · {blocklisted_count} blocklisted"
            )),
        ]));

        // Scan-path editor + RESCAN: extra folders persist in
        // preferences and extend the catalog roots after defaults and
        // HIRARI_PLUGIN_PATHS (core `roots_with_extras`); RESCAN forces
        // the catalog entry point now and busts/seeds the TTL cache
        // above from that same response, so the sections below repaint
        // from the fresh scan instead of the stale subset.
        rows.push(View::Caption("SCAN PATHS".to_owned()));
        let draft_state = scan_path_draft();
        let add_status = self.status.clone();
        let add_feedback = self.transport_feedback.clone();
        let submit_status = self.status.clone();
        let submit_feedback = self.transport_feedback.clone();
        let path_field = TextFieldView::new(draft_state, "plugin scan folder path")
            .change_action_id("plugin_manager.scan_path.text")
            .submit_action_id("plugin_manager.scan_path_add")
            .on_change(move |value| set_scan_path_draft(value))
            .on_submit(move || {
                add_scan_path_from_draft(&submit_status, &submit_feedback);
            });
        let add_button = ButtonView::new("ADD")
            .action_id("plugin_manager.scan_path_add")
            .tooltip("Add this folder to the persisted plugin scan paths")
            .secondary()
            .on_press(move |_| {
                add_scan_path_from_draft(&add_status, &add_feedback);
            });
        rows.push(
            View::HStack(vec![View::from(path_field).grow(1), add_button.into()])
                .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
        );
        let rescan_core = self.core.clone();
        let rescan_status = self.status.clone();
        let rescan_feedback = self.transport_feedback.clone();
        let rescan_button = ButtonView::new("RESCAN")
            .action_id("plugin_manager.rescan")
            .tooltip("Rescan plugin folders now and refresh this card")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &rescan_core else { return };
                let mut report = format_rescan_report(&core.rescan_plugins_diagnostic_json());
                // The rescan diagnostic carries counts only; the
                // registry snapshot recorded this scan's failures, so
                // merge them into the feedback when the diagnostic
                // itself listed none.
                if report.ok && report.scan_failures.is_empty() {
                    if let Some(failures) = parse_scan_failures(&core.registry_snapshot_json()) {
                        if !failures.is_empty() {
                            report.feedback = rescan_feedback_text(report.skipped_count, &failures);
                            report.scan_failures = failures;
                        }
                    }
                }
                if report.ok {
                    seed_plugin_manager_catalog(core, report.quarantined.clone());
                } else {
                    invalidate_plugin_manager_catalog(core);
                }
                rescan_status.set(report.status);
                rescan_feedback.set(report.feedback);
            });
        rows.push(
            View::HStack(vec![
                View::Caption(
                    "Extra folders extend the defaults and HIRARI_PLUGIN_PATHS.".to_owned(),
                ),
                View::Spacer,
                rescan_button.into(),
            ])
            .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
        );
        let (page_start, page_end) =
            scan_paths_page_range(scan_path_page_start(), scan_paths.len());
        for slot in 0..SCAN_PATH_VISIBLE_ROWS {
            match scan_paths.get(page_start + slot) {
                Some(path) => {
                    let remove_status = self.status.clone();
                    let remove_feedback = self.transport_feedback.clone();
                    let remove_path = path.clone();
                    let remove_button = ButtonView::new("REMOVE")
                        .action_id(format!("plugin_manager.scan_path_remove.{slot}"))
                        .tooltip(format!("Remove scan folder {path}"))
                        .secondary()
                        .on_press(move |_| {
                            remove_scan_path(&remove_path, &remove_status, &remove_feedback);
                        });
                    rows.push(
                        View::HStack(vec![
                            View::Caption(scan_path_row_label(path)),
                            View::Spacer,
                            remove_button.into(),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
                None => {
                    rows.push(
                        View::HStack(vec![
                            View::Caption(String::new()),
                            View::Spacer,
                            View::from(ButtonView::new("").ghost().disabled(true)).with_accessibility_name("Empty scan folder slot"),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(View::Caption(scan_paths_footer(
            &scan_paths,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. A page
        // turn cannot retarget a REMOVE: every paint rebuilds each
        // slot's closure from the row that slot paints in that frame
        // (`scan_paths.get(page_start + slot)` above, capturing that
        // row's exact path) while the action_id stays slot-based, so
        // pressing REMOVE removes the painted row's captured path —
        // never a path recomputed from the slot index at press time.
        let page_tooltip = if scan_paths.is_empty() {
            "No extra scan folders".to_owned()
        } else {
            format!(
                "Showing scan paths {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                scan_paths.len()
            )
        };
        let previous_target =
            scan_paths_previous_page_start(page_start, scan_paths.len());
        let previous_button = ButtonView::new("PREVIOUS PATHS")
            .small()
            .secondary()
            .action_id("plugin_manager.scan_paths_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_scan_path_page_start(target);
                }
            });
        let next_target = scan_paths_next_page_start(page_start, scan_paths.len());
        let next_button = ButtonView::new("NEXT PATHS")
            .small()
            .secondary()
            .action_id("plugin_manager.scan_paths_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_scan_path_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        // EFFECTIVE ROOTS: the full root list the scan walks
        // (platform defaults, HIRARI_PLUGIN_PATHS, persisted extras),
        // read-only — only the persisted subset above is editable.
        rows.push(View::Caption("EFFECTIVE ROOTS".to_owned()));
        let effective_root_rows: &[EffectiveScanRootRow] =
            effective_roots.as_deref().unwrap_or(&[]);
        let (page_start, page_end) = effective_roots_page_range(
            effective_scan_root_page_start(),
            effective_root_rows.len(),
        );
        for slot in 0..EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS {
            let label = match effective_root_rows.get(page_start + slot) {
                Some(entry) => effective_root_row_label(entry),
                None => String::new(),
            };
            rows.push(
                View::HStack(vec![View::Caption(label)])
                    .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
            );
        }
        rows.push(View::Caption(effective_roots_footer(
            &effective_roots,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. Paging is
        // view-only: the listing is read-only, so no row action can be
        // retargeted by a page turn.
        let page_tooltip = if effective_root_rows.is_empty() {
            "No effective scan roots".to_owned()
        } else {
            format!(
                "Showing effective scan roots {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                effective_root_rows.len()
            )
        };
        let previous_target =
            effective_roots_previous_page_start(page_start, effective_root_rows.len());
        let previous_button = ButtonView::new("PREVIOUS ROOTS")
            .small()
            .secondary()
            .action_id("plugin_manager.effective_roots_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_effective_scan_root_page_start(target);
                }
            });
        let next_target =
            effective_roots_next_page_start(page_start, effective_root_rows.len());
        let next_button = ButtonView::new("NEXT ROOTS")
            .small()
            .secondary()
            .action_id("plugin_manager.effective_roots_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_effective_scan_root_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        // SCAN FAILURES: unreadable roots/folders and unreadable-or-
        // empty candidates from the most recent scan, with reasons.
        rows.push(View::Caption("SCAN FAILURES".to_owned()));
        let scan_failure_rows: &[ScanFailureRow] = scan_failures.as_deref().unwrap_or(&[]);
        let (page_start, page_end) = scan_failures_page_range(
            scan_failure_page_start(),
            scan_failure_rows.len(),
        );
        for slot in 0..SCAN_FAILURE_VISIBLE_ROWS {
            let label = match scan_failure_rows.get(page_start + slot) {
                Some(entry) => scan_failure_row_label(entry),
                None => String::new(),
            };
            rows.push(
                View::HStack(vec![View::Caption(label)])
                    .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
            );
        }
        rows.push(View::Caption(scan_failures_footer(
            &scan_failures,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. Paging is
        // view-only: the listing is read-only captions with no per-row
        // action, selection, or closure, so no row target can be
        // retargeted by a page turn.
        let page_tooltip = if scan_failure_rows.is_empty() {
            "No scan failures".to_owned()
        } else {
            format!(
                "Showing scan failures {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                scan_failure_rows.len()
            )
        };
        let previous_target =
            scan_failures_previous_page_start(page_start, scan_failure_rows.len());
        let previous_button = ButtonView::new("PREVIOUS FAILURES")
            .small()
            .secondary()
            .action_id("plugin_manager.scan_failures_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_scan_failure_page_start(target);
                }
            });
        let next_target = scan_failures_next_page_start(page_start, scan_failure_rows.len());
        let next_button = ButtonView::new("NEXT FAILURES")
            .small()
            .secondary()
            .action_id("plugin_manager.scan_failures_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_scan_failure_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        // RELINK ALL paints permanently (like RESCAN above) so the
        // node census never changes between frames; it is disabled
        // while nothing is missing instead of appearing/disappearing.
        let relink_all_core = self.core.clone();
        let relink_all_tracks = self.tracks.clone();
        let relink_all_status = self.status.clone();
        let relink_all_feedback = self.transport_feedback.clone();
        let mut relink_all_button = ButtonView::new("RELINK ALL")
            .action_id("plugin_manager.relink_all")
            .tooltip(
                "Relink every missing plug-in: stored binary hash first, \
                 then portable name+format identity for cross-OS builds",
            )
            .secondary()
            .on_press(move |_| {
                let Some(core) = &relink_all_core else { return };
                let outcome = format_relink_all_outcome(&core.relink_all_missing_plugin_json());
                if outcome.relinked > 0 {
                    relink_all_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                }
                relink_all_status.set(outcome.status);
                relink_all_feedback.set(outcome.feedback);
            });
        if missing_count == 0 {
            relink_all_button = relink_all_button.disabled(true);
        }
        rows.push(
            View::HStack(vec![
                View::Caption("MISSING PLUGINS".to_owned()),
                View::Spacer,
                relink_all_button.into(),
            ])
            .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
        );
        let missing_rows: &[MissingPluginRow] = missing.as_deref().unwrap_or(&[]);
        let (page_start, page_end) = missing_plugins_page_range(
            missing_plugin_page_start(),
            missing_rows.len(),
        );
        for slot in 0..MISSING_VISIBLE_ROWS {
            match missing_rows.get(page_start + slot) {
                Some(entry) => {
                    let track_name = plugin_track_label(&tracks, entry.track_id);
                    let label = missing_row_label(entry, &track_name);
                    let tooltip_identity = if entry.path.trim().is_empty() {
                        entry.plugin_id.clone()
                    } else {
                        entry.path.clone()
                    };
                    let relink_core = self.core.clone();
                    let relink_tracks = self.tracks.clone();
                    let relink_status = self.status.clone();
                    let relink_feedback = self.transport_feedback.clone();
                    let track_id = entry.track_id;
                    let plugin_slot = entry.slot;
                    let relink_button = ButtonView::new("RELINK")
                        .action_id(format!("plugin_manager.relink.{track_id}.{plugin_slot}"))
                        .tooltip(format!(
                            "Relink {tooltip_identity} ({}) by stored binary hash, \
                             then portable name+format identity{}",
                            entry.plugin_id,
                            if entry.reason.trim().is_empty() {
                                String::new()
                            } else {
                                format!(" — {}", entry.reason)
                            }
                        ))
                        .secondary()
                        .on_press(move |_| {
                            let Some(core) = &relink_core else { return };
                            let outcome = format_relink_outcome(
                                &core.relink_missing_plugin_json(track_id, plugin_slot),
                            );
                            if outcome.relinked {
                                relink_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                                relink_status.set(outcome.status);
                                relink_feedback.set(outcome.feedback);
                            } else {
                                relink_status.set(outcome.status);
                                if let Some(feedback) = outcome.feedback {
                                    relink_feedback.set(Some(feedback));
                                }
                            }
                        });
                    rows.push(
                        View::HStack(vec![
                            View::Caption(label),
                            View::Spacer,
                            relink_button.into(),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
                None => {
                    // Same node kinds and height as a missing slot.
                    rows.push(
                        View::HStack(vec![
                            View::Caption(String::new()),
                            View::Spacer,
                            View::from(ButtonView::new("").ghost().disabled(true)).with_accessibility_name("Empty missing-plugin slot"),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(View::Caption(missing_footer(
            &missing,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. A page
        // turn cannot retarget a RELINK: every paint rebuilds each
        // slot's closure from the row that slot paints in that frame
        // (`missing_rows.get(page_start + slot)` above, capturing that
        // row's exact track_id/slot copies) and the action_id stays
        // identity-based (`relink.{track_id}.{slot}`), so pressing
        // RELINK on page two paints and invokes the overflow row's
        // identity — never a track/slot recomputed from the slot index
        // at press time, and never the first page's row kept from an
        // earlier frame (which would repaint the first page's
        // identity action_id in the slot). A successful relink
        // removes its captured row at paint, and
        // [`missing_plugins_page_range`] clamps the stored page when
        // that shrink leaves it past the end.
        let page_tooltip = if missing_rows.is_empty() {
            "No missing plugins".to_owned()
        } else {
            format!(
                "Showing missing plugins {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                missing_rows.len()
            )
        };
        let previous_target =
            missing_plugins_previous_page_start(page_start, missing_rows.len());
        let previous_button = ButtonView::new("PREVIOUS MISSING")
            .small()
            .secondary()
            .action_id("plugin_manager.missing_plugins_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_missing_plugin_page_start(target);
                }
            });
        let next_target = missing_plugins_next_page_start(page_start, missing_rows.len());
        let next_button = ButtonView::new("NEXT MISSING")
            .small()
            .secondary()
            .action_id("plugin_manager.missing_plugins_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_missing_plugin_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        rows.push(View::Caption("CHANGED PLUGINS".to_owned()));
        let changed_rows: &[ChangedPluginRow] = changed.as_deref().unwrap_or(&[]);
        let (page_start, page_end) = changed_plugins_page_range(
            changed_plugin_page_start(),
            changed_rows.len(),
        );
        for slot in 0..CHANGED_VISIBLE_ROWS {
            let label = match changed_rows.get(page_start + slot) {
                Some(entry) => {
                    let track_name = plugin_track_label(&tracks, entry.track_id);
                    changed_row_label(entry, &track_name)
                }
                None => String::new(),
            };
            rows.push(
                View::HStack(vec![View::Caption(label)])
                    .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
            );
        }
        rows.push(View::Caption(changed_footer(
            &changed,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. Paging is
        // view-only: the listing is informational captions with no
        // per-row action, selection, or closure capturing a
        // track/slot or path, so no row target can be retargeted by a
        // page turn — only the rendered rows are swapped to the
        // current page.
        let page_tooltip = if changed_rows.is_empty() {
            "No changed plugins".to_owned()
        } else {
            format!(
                "Showing changed plugins {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                changed_rows.len()
            )
        };
        let previous_target =
            changed_plugins_previous_page_start(page_start, changed_rows.len());
        let previous_button = ButtonView::new("PREVIOUS CHANGED")
            .small()
            .secondary()
            .action_id("plugin_manager.changed_plugins_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_changed_plugin_page_start(target);
                }
            });
        let next_target = changed_plugins_next_page_start(page_start, changed_rows.len());
        let next_button = ButtonView::new("NEXT CHANGED")
            .small()
            .secondary()
            .action_id("plugin_manager.changed_plugins_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_changed_plugin_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        rows.push(View::Caption("QUARANTINED PLUGINS".to_owned()));
        let quarantined_rows: &[QuarantinedPluginRow] = quarantined.as_deref().unwrap_or(&[]);
        let (page_start, page_end) = quarantined_plugins_page_range(
            quarantined_plugin_page_start(),
            quarantined_rows.len(),
        );
        for slot in 0..QUARANTINE_VISIBLE_ROWS {
            match quarantined_rows.get(page_start + slot) {
                Some(entry) => {
                    let label = quarantine_row_label(entry);
                    let clear_core = self.core.clone();
                    let clear_status = self.status.clone();
                    let clear_feedback = self.transport_feedback.clone();
                    let clear_path = entry.path.clone();
                    let clear_name = if entry.name.trim().is_empty() {
                        entry.path.clone()
                    } else {
                        entry.name.clone()
                    };
                    // Single click, no confirm row: clearing only
                    // re-admits the installed binary (the versions
                    // card's destructive confirm is for file-replacing
                    // restores); a mistaken clear is undone by
                    // quarantining again, and the status line names
                    // what was cleared.
                    let clear_button = ButtonView::new("CLEAR")
                        .action_id(format!("plugin_manager.quarantine_clear.{slot}"))
                        .tooltip(format!("Clear quarantine for {}", entry.path))
                        .secondary()
                        .on_press(move |_| {
                            let Some(core) = &clear_core else { return };
                            let response =
                                core.clear_plugin_quarantine_diagnostic_json(&clear_path);
                            if diagnostic_ok(&response) {
                                note_quarantine_cleared(core, &clear_path);
                                clear_status
                                    .set(format!("PLUGIN QUARANTINE CLEARED · {clear_name}"));
                                clear_feedback.set(None);
                            } else {
                                let message = diagnostic_message(&response)
                                    .unwrap_or_else(|| "the engine clear was refused".to_owned());
                                clear_status.set("PLUGIN QUARANTINE CLEAR FAILED".to_owned());
                                clear_feedback.set(Some(format!(
                                    "Clear plugin quarantine failed: {message}"
                                )));
                            }
                        });
                    rows.push(
                        View::HStack(vec![
                            View::Caption(label),
                            View::Spacer,
                            clear_button.into(),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
                None => {
                    rows.push(
                        View::HStack(vec![
                            View::Caption(String::new()),
                            View::Spacer,
                            View::from(ButtonView::new("").ghost().disabled(true)).with_accessibility_name("Empty quarantined-plugin slot"),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(View::Caption(quarantine_footer(
            &quarantined,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. A page
        // turn cannot retarget a CLEAR: every paint rebuilds each
        // slot's closure from the row that slot paints in that frame
        // (`quarantined_rows.get(page_start + slot)` above, capturing
        // that row's exact path) while the action_id stays slot-based,
        // so pressing CLEAR clears the painted row's captured path —
        // never a path recomputed from the slot index at press time,
        // and never the first page's row kept from an earlier frame.
        // The TTL-cached listing above follows the same rule: a clear
        // removes its captured path from the cache in place, and
        // [`quarantined_plugins_page_range`] clamps the stored page
        // when that shrink leaves it past the end.
        let page_tooltip = if quarantined_rows.is_empty() {
            "No quarantined plugins".to_owned()
        } else {
            format!(
                "Showing quarantined plugins {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                quarantined_rows.len()
            )
        };
        let previous_target =
            quarantined_plugins_previous_page_start(page_start, quarantined_rows.len());
        let previous_button = ButtonView::new("PREVIOUS QUARANTINED")
            .small()
            .secondary()
            .action_id("plugin_manager.quarantined_plugins_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_quarantined_plugin_page_start(target);
                }
            });
        let next_target =
            quarantined_plugins_next_page_start(page_start, quarantined_rows.len());
        let next_button = ButtonView::new("NEXT QUARANTINED")
            .small()
            .secondary()
            .action_id("plugin_manager.quarantined_plugins_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_quarantined_plugin_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        // BLOCKLIST: Plugin Manager registry entries blocked with a
        // reason (clear by path across quarantine + scan-cache +
        // registry), fingerprint scan-cache records (clear by
        // fingerprint, or by path when the record stores none), and
        // orphan quarantine hashes with no catalog row (clear by
        // hash). Re-read at paint like the other cheap diagnostics,
        // so a successful clear removes its own row on the next
        // frame with no cache to bust.
        rows.push(View::Caption("BLOCKLIST".to_owned()));
        let blocklisted_rows: &[BlocklistRow] = blocklisted.as_deref().unwrap_or(&[]);
        let (page_start, page_end) = blocklist_page_range(
            blocklist_page_start(),
            blocklisted_rows.len(),
        );
        for slot in 0..BLOCKLIST_VISIBLE_ROWS {
            match blocklisted_rows.get(page_start + slot) {
                Some(entry) => {
                    let label = blocklist_row_label(entry);
                    let clear_core = self.core.clone();
                    let clear_status = self.status.clone();
                    let clear_feedback = self.transport_feedback.clone();
                    let orphan_hash = entry.orphan_hash;
                    let scan_cache_entry = entry.scan_cache_entry;
                    let clear_fingerprint = entry
                        .scan_cache_fingerprint
                        .map(|fingerprint| fingerprint.to_string());
                    let clear_path = entry.path.clone();
                    let clear_hash = entry.binary_hash.clone();
                    let clear_name = if orphan_hash {
                        short_binary_hash(&entry.binary_hash)
                    } else if entry.name.trim().is_empty() {
                        entry.path.clone()
                    } else {
                        entry.name.clone()
                    };
                    let tooltip = if orphan_hash {
                        format!(
                            "Remove orphan quarantine hash {} (no installed plug-in carries it)",
                            entry.binary_hash
                        )
                    } else if scan_cache_entry {
                        match (entry.scan_cache_reason, &clear_fingerprint) {
                            (Some(reason), Some(fingerprint)) => format!(
                                "Clear scan-cache blacklist entry for {} — \
                                 reason {reason}, fingerprint {fingerprint}",
                                entry.path
                            ),
                            (Some(reason), None) => format!(
                                "Clear blocklist entry for {} — reason {reason} \
                                 (no fingerprint stored)",
                                entry.path
                            ),
                            (None, Some(fingerprint)) => format!(
                                "Clear scan-cache blacklist entry for {} — \
                                 fingerprint {fingerprint}",
                                entry.path
                            ),
                            (None, None) => {
                                format!("Clear blocklist entry for {}", entry.path)
                            }
                        }
                    } else {
                        format!(
                            "Clear blocklist entry for {} — {}",
                            entry.path, entry.reason
                        )
                    };
                    let clear_button = ButtonView::new("CLEAR")
                        .action_id(format!("plugin_manager.blocklist_clear.{slot}"))
                        .tooltip(tooltip)
                        .secondary()
                        .on_press(move |_| {
                            let Some(core) = &clear_core else { return };
                            let response = if orphan_hash {
                                core.clear_quarantine_hash_diagnostic_json(&clear_hash)
                            } else if scan_cache_entry {
                                // By fingerprint when the record carries
                                // one (reaches binaries that are gone);
                                // the combined path clear otherwise.
                                match &clear_fingerprint {
                                    Some(fingerprint) => core
                                        .clear_blacklist_fingerprint_diagnostic_json(fingerprint),
                                    None => core.clear_blocklist_entry_diagnostic_json(&clear_path),
                                }
                            } else {
                                core.clear_blocklist_entry_diagnostic_json(&clear_path)
                            };
                            if diagnostic_ok(&response) {
                                clear_status
                                    .set(format!("PLUGIN BLOCKLIST ENTRY CLEARED · {clear_name}"));
                                clear_feedback.set(None);
                            } else {
                                let message = diagnostic_message(&response)
                                    .unwrap_or_else(|| "the engine clear was refused".to_owned());
                                clear_status.set("PLUGIN BLOCKLIST CLEAR FAILED".to_owned());
                                clear_feedback
                                    .set(Some(format!("Clear blocklist entry failed: {message}")));
                            }
                        });
                    rows.push(
                        View::HStack(vec![
                            View::Caption(label),
                            View::Spacer,
                            clear_button.into(),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
                None => {
                    rows.push(
                        View::HStack(vec![
                            View::Caption(String::new()),
                            View::Spacer,
                            View::from(ButtonView::new("").ghost().disabled(true)).with_accessibility_name("Empty blocklist slot"),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(View::Caption(blocklist_footer(
            &blocklisted,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. A page
        // turn cannot retarget a CLEAR: every paint rebuilds each
        // slot's closure from the row that slot paints in that frame
        // (`blocklisted_rows.get(page_start + slot)` above, capturing
        // that row's exact path/hash/fingerprint and its
        // registry / scan-cache / orphan branch) while the action_id
        // stays slot-based, so pressing CLEAR clears the painted
        // row's captured identity through the matching core API —
        // never an identity recomputed from the slot index at press
        // time, and never the first page's row kept from an earlier
        // frame. A successful clear removes its captured row at the
        // next paint (the snapshot is re-read every frame, so there
        // is no cache to bust), and [`blocklist_page_range`] clamps
        // the stored page when that shrink leaves it past the end.
        let page_tooltip = if blocklisted_rows.is_empty() {
            "No blocklisted plugins".to_owned()
        } else {
            format!(
                "Showing blocklist entries {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                blocklisted_rows.len()
            )
        };
        let previous_target =
            blocklist_previous_page_start(page_start, blocklisted_rows.len());
        let previous_button = ButtonView::new("PREVIOUS BLOCKLIST")
            .small()
            .secondary()
            .action_id("plugin_manager.blocklist_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_blocklist_page_start(target);
                }
            });
        let next_target = blocklist_next_page_start(page_start, blocklisted_rows.len());
        let next_button = ButtonView::new("NEXT BLOCKLIST")
            .small()
            .secondary()
            .action_id("plugin_manager.blocklist_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_blocklist_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_missing_plugins_reads_stored_identity_and_rejects_unavailable() {
        let parsed = parse_missing_plugins(
            "{\"ok\":true,\"missing_plugins\":[{\"track_id\":7,\"slot\":2,\
             \"path\":\"/gone/Old.vst3\",\"plugin_id\":\"old\",\"binary_hash\":\"abcd\",\
             \"reason\":\"sandbox load failed\"}]}",
        )
        .expect("ok document parses");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].track_id, 7);
        assert_eq!(parsed[0].slot, 2);
        assert_eq!(parsed[0].path, "/gone/Old.vst3");
        assert_eq!(parsed[0].plugin_id, "old");
        assert_eq!(parsed[0].reason, "sandbox load failed");

        assert_eq!(
            parse_missing_plugins("{\"ok\":false,\"code\":\"engine_unavailable\"}"),
            None
        );
        assert_eq!(parse_missing_plugins("not json"), None);
        assert_eq!(
            parse_missing_plugins("{\"ok\":true,\"missing_plugins\":[]}"),
            Some(Vec::new()),
            "an empty readable list stays distinct from unavailable"
        );
    }

    #[test]
    fn parse_changed_and_quarantined_read_their_diagnostic_shapes() {
        let changed = parse_changed_plugins(
            "{\"ok\":true,\"changed_plugins\":[{\"track_id\":3,\"slot\":0,\
             \"path\":\"/bin/Gain.clap\",\"stored_hash\":\"aaaa\",\"current_hash\":\"bbbb\",\
             \"state_applied\":false}]}",
        )
        .expect("ok document parses");
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].stored_hash, "aaaa");
        assert_eq!(changed[0].current_hash, "bbbb");
        assert!(!changed[0].state_applied);
        assert_eq!(
            parse_changed_plugins("{\"ok\":false}"),
            None,
            "a refused changed diagnostic is unavailable, not empty"
        );

        let quarantined = parse_quarantined_plugins(
            "{\"ok\":true,\"plugins\":[\
             {\"id\":\"a\",\"name\":\"Good\",\"format\":\"clap\",\"path\":\"/bin/Good.clap\",\
             \"quarantined\":false},\
             {\"id\":\"b\",\"name\":\"Bad\",\"format\":\"vst3\",\"path\":\"/bin/Bad.vst3\",\
             \"quarantined\":true,\"binary_hash\":\"badhash\",\"vendor\":\"Acme\",\
             \"version\":\"3.1\",\"architecture\":\"x86_64\",\"bitness\":64},\
             {\"id\":\"c\",\"name\":\"NoPath\",\"format\":\"clap\",\"path\":\"\",\
             \"quarantined\":true}]}",
        );
        assert_eq!(
            quarantined,
            vec![QuarantinedPluginRow {
                name: "Bad".to_owned(),
                format: "vst3".to_owned(),
                path: "/bin/Bad.vst3".to_owned(),
                binary_hash: "badhash".to_owned(),
                vendor: "Acme".to_owned(),
                version: "3.1".to_owned(),
                architecture: "x86_64".to_owned(),
                bitness: 64,
            }],
            "only quarantined catalog entries with a clearable path list"
        );
        assert!(parse_quarantined_plugins("not json").is_empty());
    }

    #[test]
    fn row_labels_name_track_slot_identity_and_state() {
        let missing = MissingPluginRow {
            track_id: 5,
            slot: 1,
            path: "/gone/Old.vst3".to_owned(),
            plugin_id: "old".to_owned(),
            binary_hash: "ab".repeat(32),
            reason: "binary not found".to_owned(),
        };
        let label = missing_row_label(&missing, "Keys");
        assert!(label.contains("Keys"), "{label}");
        assert!(label.contains("slot 1"), "{label}");
        assert!(label.contains("/gone/Old.vst3"), "{label}");
        assert!(label.contains("binary not found"), "{label}");

        // Empty stored path falls back to the plugin id, and a long
        // path elides instead of wrapping the fixed-height row.
        let mut unnamed = missing.clone();
        unnamed.path = String::new();
        unnamed.plugin_id = "long-".repeat(30);
        let label = missing_row_label(&unnamed, "Track 5");
        assert!(label.contains("long-"), "{label}");
        assert!(label.ends_with('…'), "long labels elide: {label}");

        let changed = ChangedPluginRow {
            track_id: 5,
            slot: 0,
            path: "/bin/Gain.clap".to_owned(),
            stored_hash: "a".repeat(64),
            current_hash: "b".repeat(64),
            state_applied: true,
        };
        let label = changed_row_label(&changed, "Keys");
        assert!(label.contains("Keys · slot 0"), "{label}");
        assert!(label.contains("state applied"), "{label}");
        assert!(label.contains("aaaaaaaa…"), "{label}");

        assert_eq!(plugin_track_label(&[], 9), "Track 9");
        assert_eq!(
            quarantine_row_label(&QuarantinedPluginRow {
                name: "Bad".to_owned(),
                format: "vst3".to_owned(),
                path: "/bin/Bad.vst3".to_owned(),
                binary_hash: "badhash".to_owned(),
                vendor: String::new(),
                version: String::new(),
                architecture: String::new(),
                bitness: 0,
            }),
            "Bad · vst3 · /bin/Bad.vst3"
        );

        // Probe-reported identity paints only when the catalog
        // record actually carries it.
        let labelled = quarantine_row_label(&QuarantinedPluginRow {
            name: "Bad".to_owned(),
            format: "vst3".to_owned(),
            path: "/bin/Bad.vst3".to_owned(),
            binary_hash: "badhash".to_owned(),
            vendor: "Acme".to_owned(),
            version: "3.1".to_owned(),
            architecture: "x86_64".to_owned(),
            bitness: 64,
        });
        assert_eq!(
            labelled,
            "Bad · vst3 · Acme · 3.1 · x86_64 · 64-bit · /bin/Bad.vst3"
        );
    }

    #[test]
    fn parse_blocklist_snapshot_lists_blocked_and_orphans_without_duplicates() {
        let catalogued = vec![QuarantinedPluginRow {
            name: "Bad".to_owned(),
            format: "vst3".to_owned(),
            path: "/bin/Bad.vst3".to_owned(),
            binary_hash: "cataloguedhash".to_owned(),
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        }];
        let snapshot = "{\"ok\":true,\"operation\":\"plugin_registry_snapshot\",\
            \"blacklisted_ids\":[\"bad\",\"crashy\"],\
            \"blocklist\":[\
              {\"id\":\"bad\",\"name\":\"Bad\",\"path\":\"/bin/Bad.vst3\",\
               \"block_reason\":{\"LoadFailure\":\"quarantined\"}},\
              {\"id\":\"crashy\",\"name\":\"Crashy\",\"path\":\"/bin/Crashy.clap\",\
               \"vendor\":\"Acme\",\"version\":\"9.9\",\"bitness\":64,\
               \"block_reason_text\":\"scan_crash\"}],\
            \"quarantined_hashes\":[\"cataloguedhash\",\"orphanhashvalue\"]}";
        let rows = parse_blocklist_snapshot(snapshot, &catalogued).expect("ok snapshot parses");
        assert_eq!(rows.len(), 2, "{rows:?}");
        // The catalogued quarantined plug-in is covered by the
        // QUARANTINED section, so its blocklist twin is deduped.
        assert_eq!(rows[0].name, "Crashy");
        assert_eq!(rows[0].path, "/bin/Crashy.clap");
        assert_eq!(rows[0].reason, "scan_crash");
        assert_eq!(rows[0].vendor, "Acme");
        assert_eq!(rows[0].bitness, 64);
        assert!(!rows[0].orphan_hash);
        let label = blocklist_row_label(&rows[0]);
        assert!(label.contains("Crashy · Acme · 9.9 · 64-bit"), "{label}");
        assert!(label.contains("/bin/Crashy.clap"), "{label}");
        assert!(label.contains("scan_crash"), "{label}");
        // The catalogued hash is not an orphan; the uncatalogued
        // one is, clearable by its full hash.
        assert!(rows[1].orphan_hash);
        assert_eq!(rows[1].binary_hash, "orphanhashvalue");
        assert_eq!(
            blocklist_row_label(&rows[1]),
            "orphan quarantine · orphanha…"
        );

        // The externally-tagged enum decodes when no text is present.
        assert_eq!(
            blocklist_reason_text(&serde_json::json!({
                "block_reason": {"LoadFailure": "quarantined"}
            })),
            "load_failure: quarantined"
        );
        assert_eq!(
            blocklist_reason_text(&serde_json::json!({
                "block_reason": "ScanCrash"
            })),
            "ScanCrash"
        );

        assert_eq!(parse_blocklist_snapshot("{\"ok\":false}", &[]), None);
        assert_eq!(parse_blocklist_snapshot("not json", &[]), None);
        assert_eq!(
            parse_blocklist_snapshot(
                "{\"ok\":true,\"blocklist\":[],\"quarantined_hashes\":[]}",
                &[]
            ),
            Some(Vec::new()),
            "an empty readable snapshot stays distinct from unavailable"
        );
    }

    #[test]
    fn parse_blocklist_snapshot_lists_scan_cache_entries_deduped_against_registry() {
        // A scan-cache record for a quarantined catalog path still
        // paints: the QUARANTINED clear reaches only the quarantine
        // store, so the scan-cache row is a distinct clear. The
        // registry-twin record does not paint — the registry
        // clear-by-path already reaches the scan-cache store.
        let catalogued = vec![QuarantinedPluginRow {
            name: "ScanBad".to_owned(),
            format: "clap".to_owned(),
            path: "/bin/ScanBad.clap".to_owned(),
            binary_hash: "scanbadhash".to_owned(),
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 0,
        }];
        let snapshot = "{\"ok\":true,\"operation\":\"plugin_registry_snapshot\",\
            \"blocklist\":[\
              {\"id\":\"crashy\",\"name\":\"Crashy\",\"path\":\"/bin/Crashy.clap\",\
               \"block_reason_text\":\"scan_crash\"}],\
            \"quarantined_hashes\":[],\
            \"blacklist_entries\":[\
              {\"path\":\"/bin/Crashy.clap\",\"reason\":7,\"fingerprint\":111},\
              {\"path\":\"/bin/ScanBad.clap\",\"reason\":17,\
               \"fingerprint\":1469598103934665603},\
              {\"path\":\"/bin/Legacy.clap\",\"reason\":3,\"fingerprint\":null},\
              {\"path\":\"\",\"reason\":1,\"fingerprint\":5},\
              {\"reason\":1,\"fingerprint\":5},\
              {\"path\":\"/bin/NoReason.clap\",\"fingerprint\":5}\
            ]}";
        let rows = parse_blocklist_snapshot(snapshot, &catalogued).expect("ok snapshot parses");
        assert_eq!(rows.len(), 3, "{rows:?}");
        // Registry row first, untouched by the scan-cache twin.
        assert!(!rows[0].scan_cache_entry);
        assert_eq!(rows[0].path, "/bin/Crashy.clap");
        // Scan-cache rows follow with stored reason/fingerprint.
        assert!(rows[1].scan_cache_entry);
        assert!(!rows[1].orphan_hash);
        assert_eq!(rows[1].path, "/bin/ScanBad.clap");
        assert_eq!(rows[1].scan_cache_reason, Some(17));
        assert_eq!(rows[1].scan_cache_fingerprint, Some(1469598103934665603));
        let label = blocklist_row_label(&rows[1]);
        assert!(label.starts_with("scan-cache · "), "{label}");
        assert!(label.contains("/bin/ScanBad.clap"), "{label}");
        assert!(label.contains("reason 17"), "{label}");
        assert!(label.contains("fp 14695981…"), "{label}");
        // Legacy fingerprint-less records list by path + reason,
        // with no invented fingerprint.
        assert!(rows[2].scan_cache_entry);
        assert_eq!(rows[2].path, "/bin/Legacy.clap");
        assert_eq!(rows[2].scan_cache_reason, Some(3));
        assert_eq!(rows[2].scan_cache_fingerprint, None);
        let legacy_label = blocklist_row_label(&rows[2]);
        assert!(legacy_label.contains("/bin/Legacy.clap"), "{legacy_label}");
        assert!(legacy_label.contains("reason 3"), "{legacy_label}");
        assert!(!legacy_label.contains("fp "), "{legacy_label}");

        // A snapshot from before `blacklist_entries` existed still
        // parses, and an explicit empty list stays distinct from
        // unavailable.
        assert_eq!(
            parse_blocklist_snapshot(
                "{\"ok\":true,\"blocklist\":[],\"quarantined_hashes\":[]}",
                &[]
            ),
            Some(Vec::new())
        );
        assert_eq!(
            parse_blocklist_snapshot("{\"ok\":true,\"blacklist_entries\":[]}", &[]),
            Some(Vec::new())
        );
    }

    #[test]
    fn blocklist_footer_is_honest_about_empty_unavailable_and_overflow() {
        assert_eq!(
            blocklist_footer(&None, 0, 0),
            "Blocklist unavailable — engine not ready."
        );
        assert_eq!(
            blocklist_footer(&Some(Vec::new()), 0, 0),
            "No blocklisted plugins, scan-cache entries, or orphan quarantine entries."
        );
        let row = BlocklistRow {
            name: "Bad".to_owned(),
            path: "/bin/Bad.vst3".to_owned(),
            reason: "scan_crash".to_owned(),
            binary_hash: String::new(),
            vendor: String::new(),
            version: String::new(),
            architecture: String::new(),
            bitness: 64,
            orphan_hash: false,
            scan_cache_entry: false,
            scan_cache_reason: None,
            scan_cache_fingerprint: None,
        };
        let (overflow_start, overflow_end) =
            blocklist_page_range(0, BLOCKLIST_VISIBLE_ROWS + 1);
        let overflow = blocklist_footer(
            &Some(vec![row; BLOCKLIST_VISIBLE_ROWS + 1]),
            overflow_start,
            overflow_end,
        );
        assert!(
            overflow.contains(&format!(
                "Showing blocklist entries {}–{} of {}",
                overflow_start + 1,
                overflow_end,
                BLOCKLIST_VISIBLE_ROWS + 1
            )),
            "{overflow}"
        );
    }

    #[test]
    fn footers_are_honest_about_empty_unavailable_and_overflow() {
        assert_eq!(
            missing_footer(&None, 0, 0),
            "Missing plugins unavailable — engine not ready."
        );
        assert_eq!(
            missing_footer(&Some(Vec::new()), 0, 0),
            "No missing plugins."
        );
        assert_eq!(
            changed_footer(&Some(Vec::new()), 0, 0),
            "No changed plugins."
        );
        assert_eq!(
            quarantine_footer(&Some(Vec::new()), 0, 0),
            "No quarantined plugins."
        );

        let row = MissingPluginRow {
            track_id: 1,
            slot: 0,
            path: "/gone.vst3".to_owned(),
            plugin_id: "gone".to_owned(),
            binary_hash: String::new(),
            reason: "gone".to_owned(),
        };
        let (overflow_start, overflow_end) =
            missing_plugins_page_range(0, MISSING_VISIBLE_ROWS + 1);
        let overflow = missing_footer(
            &Some(vec![row; MISSING_VISIBLE_ROWS + 1]),
            overflow_start,
            overflow_end,
        );
        assert!(
            overflow.contains(&format!(
                "Showing missing plugins {}–{} of {}",
                overflow_start + 1,
                overflow_end,
                MISSING_VISIBLE_ROWS + 1
            )),
            "{overflow}"
        );
    }

    #[test]
    fn relink_outcome_distinguishes_success_state_rejection_and_refusal_counts() {
        let success = format_relink_outcome(
            "{\"ok\":true,\"code\":\"relinked\",\"track_id\":1,\"slot\":0,\
             \"previous_path\":\"/gone.vst3\",\"new_path\":\"/moved/New.vst3\",\
             \"state_applied\":true,\"parameters_applied\":2}",
        );
        assert!(success.relinked);
        assert_eq!(success.status, "PLUGIN RELINKED · /moved/New.vst3");
        assert_eq!(success.feedback, None);

        // The slot swapped in but the new binary rejected the preserved
        // state: relinked, with the rejection on the feedback line.
        let rejected = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_state_rejected\",\
             \"new_path\":\"/moved/New.vst3\",\"state_applied\":false}",
        );
        assert!(
            rejected.relinked,
            "the placeholder was replaced: {rejected:?}"
        );
        assert!(rejected.status.contains("/moved/New.vst3"));
        assert!(
            rejected
                .feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains("state was rejected")),
            "{:?}",
            rejected.feedback
        );

        let refused = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_no_match\",\"matches\":0,\
             \"candidate_paths\":[]}",
        );
        assert!(!refused.relinked);
        assert_eq!(refused.status, "PLUGIN RELINK FAILED");
        assert_eq!(
            refused.feedback.as_deref(),
            Some("Plugin relink failed: relink_no_match · 0 match(es)")
        );

        let ambiguous = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_ambiguous\",\"matches\":2,\
             \"candidate_paths\":[\"/a.clap\",\"/b.clap\"]}",
        );
        assert!(!ambiguous.relinked);
        assert!(
            ambiguous
                .feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains("relink_ambiguous · 2")),
            "{:?}",
            ambiguous.feedback
        );

        // An insert failure carries a new_path yet restored the
        // placeholder, so it must read as a refusal.
        let insert_failed = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_insert_failed\",\
             \"new_path\":\"/moved/New.vst3\",\"placeholder_restored\":true}",
        );
        assert!(!insert_failed.relinked);

        let garbage = format_relink_outcome("not json");
        assert!(!garbage.relinked);
        assert_eq!(garbage.status, "PLUGIN RELINK FAILED");
    }

    #[test]
    fn relink_outcome_names_a_portable_substitution_honestly() {
        let portable = format_relink_outcome(
            "{\"ok\":true,\"code\":\"relinked\",\"track_id\":1,\"slot\":0,\
             \"previous_path\":\"/Library/Audio/Plug-Ins/VST3/Foo.vst3\",\
             \"new_path\":\"/usr/lib/vst3/Foo.vst3\",\"binary_hash\":\"aaaa\",\
             \"new_binary_hash\":\"bbbb\",\"match_kind\":\"portable_identity\",\
             \"state_applied\":true}",
        );
        assert!(portable.relinked);
        assert_eq!(
            portable.status,
            "PLUGIN RELINKED · /usr/lib/vst3/Foo.vst3 · portable identity (different OS/arch build)",
            "a portable (cross-OS) substitution must not read as an exact-hash find"
        );

        // A portable refusal at a stage with several candidates keeps
        // the generic refusal shape (code + match count).
        let ambiguous = format_relink_outcome(
            "{\"ok\":false,\"code\":\"relink_ambiguous\",\"matches\":2,\
             \"match_kind\":\"portable_identity\",\
             \"candidate_paths\":[\"/a/Foo.vst3\",\"/b/Foo.vst3\"]}",
        );
        assert!(!ambiguous.relinked);
        assert!(
            ambiguous
                .feedback
                .as_deref()
                .is_some_and(|feedback| feedback.contains("relink_ambiguous · 2")),
            "{:?}",
            ambiguous.feedback
        );
    }

    #[test]
    fn relink_all_outcome_relays_per_plugin_results_honestly() {
        // Partial: one hash relink, one portable relink, one refusal.
        let partial = format_relink_all_outcome(
            "{\"ok\":false,\"code\":\"relink_all_partial\",\"total\":3,\
             \"relinked\":2,\"refused\":1,\"results\":[\
             {\"track_id\":1,\"slot\":0,\"ok\":true,\"code\":\"relinked\",\
             \"match_kind\":\"binary_hash\",\"new_path\":\"/moved/A.clap\",\"matches\":1},\
             {\"track_id\":1,\"slot\":1,\"ok\":true,\"code\":\"relinked\",\
             \"match_kind\":\"portable_identity\",\"new_path\":\"/usr/lib/B.vst3\",\"matches\":1},\
             {\"track_id\":2,\"slot\":0,\"ok\":false,\"code\":\"relink_no_match\",\
             \"match_kind\":\"portable_identity\",\"matches\":0,\"candidate_paths\":[]}]}",
        );
        assert_eq!(
            (partial.total, partial.relinked, partial.refused),
            (3, 2, 1)
        );
        assert_eq!(partial.status, "PLUGINS RELINKED · 2 of 3");
        let feedback = partial.feedback.expect("a refusal must be relayed");
        assert!(
            feedback.contains("track 2 slot 0: relink_no_match"),
            "{feedback}"
        );
        assert!(feedback.contains("0 match(es)"), "{feedback}");
        assert!(
            feedback.contains("1 relinked by portable identity"),
            "{feedback}"
        );

        // Complete with a state rejection: still relinked, noted.
        let complete = format_relink_all_outcome(
            "{\"ok\":true,\"code\":\"relink_all_complete\",\"total\":2,\
             \"relinked\":2,\"refused\":0,\"results\":[\
             {\"track_id\":1,\"slot\":0,\"ok\":true,\"code\":\"relinked\",\
             \"match_kind\":\"binary_hash\",\"new_path\":\"/a.clap\"},\
             {\"track_id\":2,\"slot\":0,\"ok\":false,\"code\":\"relink_state_rejected\",\
             \"match_kind\":\"binary_hash\",\"new_path\":\"/b.clap\",\"state_applied\":false}]}",
        );
        assert_eq!(complete.status, "PLUGINS RELINKED · 2");
        assert!(
            complete
                .feedback
                .as_deref()
                .is_some_and(|text| text.contains("rejected preserved state")),
            "{:?}",
            complete.feedback
        );

        // Nothing relinked: failed status, refusals still named.
        let none = format_relink_all_outcome(
            "{\"ok\":false,\"code\":\"relink_all_partial\",\"total\":1,\
             \"relinked\":0,\"refused\":1,\"results\":[\
             {\"track_id\":3,\"slot\":2,\"ok\":false,\"code\":\"relink_ambiguous\",\
             \"match_kind\":\"portable_identity\",\"matches\":2,\
             \"candidate_paths\":[\"/a/Foo.vst3\",\"/b/Foo.vst3\"]}]}",
        );
        assert_eq!(none.status, "PLUGIN RELINK FAILED");
        assert!(
            none.feedback
                .as_deref()
                .is_some_and(|text| text.contains("relink_ambiguous · 2 match(es)")),
            "{:?}",
            none.feedback
        );

        // Empty run and malformed response stay distinct and honest.
        let empty = format_relink_all_outcome(
            "{\"ok\":true,\"code\":\"relink_all_complete\",\"total\":0,\
             \"relinked\":0,\"refused\":0,\"results\":[]}",
        );
        assert_eq!(empty.status, "NO MISSING PLUGINS");
        assert_eq!(empty.feedback, None);
        let garbage = format_relink_all_outcome("not json");
        assert_eq!(garbage.status, "PLUGIN RELINK FAILED");
        assert_eq!(
            garbage.feedback.as_deref(),
            Some("Plugin relink failed: invalid engine response")
        );
    }

    struct MissingSlotSpec {
        path: String,
        plugin_id: String,
        binary_hash: String,
        state_blob: Vec<u8>,
        gui_state: Vec<u8>,
        parameter_values: Vec<f32>,
        bypassed: bool,
    }

    fn plugin_format_for_test_path(
        path: &str,
    ) -> hirari_core_bridge::project_contracts::PluginFormat {
        use hirari_core_bridge::project_contracts::PluginFormat;
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".clap") {
            PluginFormat::Clap
        } else if lower.ends_with(".vst3") {
            PluginFormat::Vst3
        } else if lower.ends_with(".component") {
            PluginFormat::AudioUnit
        } else {
            PluginFormat::BuiltIn
        }
    }

    /// The core P1-1 fixture pattern (`document_with_sandbox_slots` in
    /// the core round-trip tests), rebuilt on the UI harness core: a
    /// saved document whose sandbox slot names a vanished binary loads
    /// as a bypassed placeholder and lists in `missing_plugins_json`.
    fn document_with_sandbox_slots(
        core: &HirariCore,
        audio: u32,
        slots: Vec<MissingSlotSpec>,
    ) -> hirari_core_bridge::project::ProjectDocument {
        // A just-added sandbox plugin settles asynchronously (worker
        // state updates bump the project revision mid-serialize), so
        // the snapshot can transiently reject; retry until it settles.
        let mut document = None;
        let mut last_error = None;
        for _ in 0..50 {
            match core.project_document_snapshot_v2("candidate", core.get_tempo()) {
                Ok(snapshot) => {
                    document = Some(snapshot);
                    break;
                }
                Err(error) => {
                    last_error = Some(error);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        }
        let mut document = document.unwrap_or_else(|| {
            panic!("project document snapshot must succeed: {last_error:?}")
        });
        let schema = hirari_core_bridge::project::PLUGIN_STATE_SCHEMA_VERSION;
        let track = document
            .tracks
            .iter_mut()
            .find(|track| track.id == audio)
            .expect("the audio track must be in the document");
        track.plugin_types = vec![u32::MAX; slots.len()];
        track.plugin_bypasses = slots.iter().map(|slot| slot.bypassed).collect();
        track.plugin_parameter_values = slots
            .iter()
            .map(|slot| slot.parameter_values.clone())
            .collect();
        track.plugin_states = vec![Vec::new(); slots.len()];
        track.plugin_gui_states = slots.iter().map(|slot| slot.gui_state.clone()).collect();
        track.plugin_state_versions = vec![schema; slots.len()];
        track.sandbox_plugin_paths = slots.iter().map(|slot| slot.path.clone()).collect();
        track.sandbox_plugin_states = slots.iter().map(|slot| slot.state_blob.clone()).collect();
        track.sandbox_plugin_state_versions = vec![schema; slots.len()];
        document
            .plugin_instances
            .retain(|instance| instance.track_id != audio);
        for (slot_index, spec) in slots.into_iter().enumerate() {
            document.plugin_instances.push(
                hirari_core_bridge::project_contracts::PluginInstanceContract {
                    instance_id: format!("track:{audio}:slot:{slot_index}"),
                    track_id: audio,
                    slot_index: slot_index as u32,
                    format: plugin_format_for_test_path(&spec.path),
                    bundle_path: spec.path,
                    plugin_id: spec.plugin_id,
                    bus_layout: Vec::new(),
                    output_buses: Vec::new(),
                    component_ids: Vec::new(),
                    input_channels: 0,
                    output_channels: 2,
                    sidechain_channels: 0,
                    parameter_ids: Vec::new(),
                    parameter_values: spec.parameter_values,
                    latency_samples: 0,
                    state_blob: spec.state_blob,
                    gui_state: spec.gui_state,
                    editor_open: false,
                    bypassed: spec.bypassed,
                    offline: false,
                    quarantined: false,
                    binary_hash: spec.binary_hash,
                    capability: "sandbox".to_owned(),
                    vendor: None,
                    plugin_version: String::new(),
                    architecture: std::env::consts::ARCH.to_owned(),
                    state_schema_version: schema,
                    state_generation: 0,
                    kind: None,
                },
            );
        }
        document
    }

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-plugin-manager-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("plugin manager fixture dir");
        dir
    }

    /// Points `HIRARI_PLUGIN_HOST_BIN` at the sandbox worker the
    /// missing-placeholder load path needs. Search order matters:
    /// a fresh `target/debug` worker (built by the worker-runtime
    /// gate) wins over `build-tools/`, whose copy can be arbitrarily
    /// stale in a long-lived checkout — a stale binary fails the
    /// spawn handshake (`spawn-failed` at load) even though a
    /// current worker sits in target. `build-tools/` remains the
    /// fallback for plain `cargo test` invocations with no target
    /// build. Returns false when no worker exists anywhere, in
    /// which case the fixture test skips like the core
    /// fixture-gated tests.
    fn ensure_plugin_worker_env() -> bool {
        if std::env::var_os("HIRARI_PLUGIN_HOST_BIN")
            .is_some_and(|value| std::path::Path::new(&value).is_file())
        {
            return true;
        }
        let mut roots: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(executable) = std::env::current_exe() {
            roots.extend(executable.ancestors().map(std::path::Path::to_path_buf));
        }
        if let Ok(cwd) = std::env::current_dir() {
            roots.extend(cwd.ancestors().map(std::path::Path::to_path_buf));
        }
        for root in &roots {
            let candidate = root.join("debug/hirari-plugin-host-worker");
            if candidate.is_file() {
                std::env::set_var("HIRARI_PLUGIN_HOST_BIN", &candidate);
                return true;
            }
        }
        for root in roots {
            let candidate = root.join("build-tools/hirari-plugin-host-worker");
            if candidate.is_file() {
                std::env::set_var("HIRARI_PLUGIN_HOST_BIN", &candidate);
                return true;
            }
        }
        false
    }

    /// Restores an environment variable the quarantine fixture changed
    /// (the core `PluginPathsGuard` idiom).
    fn restore_env_var(name: &str, previous: Option<std::ffi::OsString>) {
        match previous {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }

    #[test]
    fn relink_with_no_catalog_match_is_refused_and_the_row_stays() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                if !ensure_plugin_worker_env() {
                    eprintln!(
                        "plugin manager relink test skipped: no \
                         hirari-plugin-host-worker (build it via \
                         scripts/build_plugin_worker.sh or set \
                         HIRARI_PLUGIN_HOST_BIN)"
                    );
                    return;
                }
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("missing");
                let path = directory.join("candidate.hirari");
                let path_text = path.to_string_lossy().into_owned();

                let audio = core.add_audio_track();
                assert_ne!(audio, 0);
                assert!(core.set_track_name(audio, "Plugin Manager Missing Track"));
                let gone_path = "/nonexistent-hirari/NowherePlugin.clap";
                let document = document_with_sandbox_slots(
                    &core,
                    audio,
                    vec![MissingSlotSpec {
                        path: gone_path.to_owned(),
                        plugin_id: "nowhere-plugin".to_owned(),
                        binary_hash: "cd".repeat(32),
                        state_blob: vec![1, 2, 3],
                        gui_state: Vec::new(),
                        parameter_values: vec![0.5],
                        bypassed: true,
                    }],
                );
                document
                    .save_atomic(&path_text)
                    .expect("the missing-slot document must save");
                core.load_project_v2(&path_text)
                    .expect("a project with a vanished plugin must still load");

                let missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(missing.len(), 1, "one placeholder must list: {missing:?}");
                assert_eq!(missing[0].path, gone_path);
                let track_id = missing[0].track_id;
                let plugin_slot = missing[0].slot;
                assert!(
                    core.sandbox_plugin_paths()
                        .iter()
                        .any(|path| path.starts_with("builtin://hirari-missing-plugin-")),
                    "slot must hold the bypassed placeholder: {:?}",
                    core.sandbox_plugin_paths()
                );

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        // Tall enough that the trailing manager card's
                        // rows paint inside the viewport.
                        height: 4000,
                    },
                )
                .unwrap();
                let relink_action = format!("plugin_manager.relink.{track_id}.{plugin_slot}");
                let relink = harness
                    .find_button_by_action(&relink_action)
                    .expect("RELINK button must paint on the missing row");
                let _ = harness.click_button(relink);

                assert_eq!(harness.app().status.get(), "PLUGIN RELINK FAILED");
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Plugin relink failed: relink_no_match · 0 match(es)"),
                    "the refusal must surface the diagnostic code and match count"
                );
                let still_missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(
                    still_missing.len(),
                    1,
                    "a refused relink must leave the placeholder (and its row) in place"
                );
                assert_eq!(still_missing[0].path, gone_path);

                let _ = harness.refresh();
                assert!(
                    harness.find_button_by_action(&relink_action).is_some(),
                    "the RELINK row must still paint after the refusal"
                );

                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// RELINK ALL over a placeholder with no catalog match: the
    /// header action paints, runs the all-missing relink, relays the
    /// per-plugin refusal (code named), and leaves the row in place.
    #[test]
    fn relink_all_with_no_catalog_match_is_refused_and_the_row_stays() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                if !ensure_plugin_worker_env() {
                    eprintln!(
                        "plugin manager relink-all test skipped: no \
                         hirari-plugin-host-worker (build it via \
                         scripts/build_plugin_worker.sh or set \
                         HIRARI_PLUGIN_HOST_BIN)"
                    );
                    return;
                }
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("missing-all");
                let path = directory.join("candidate.hirari");
                let path_text = path.to_string_lossy().into_owned();

                let audio = core.add_audio_track();
                assert_ne!(audio, 0);
                assert!(core.set_track_name(audio, "Plugin Manager Missing Track"));
                let gone_path = "/nonexistent-hirari/NowherePlugin.clap";
                let document = document_with_sandbox_slots(
                    &core,
                    audio,
                    vec![MissingSlotSpec {
                        path: gone_path.to_owned(),
                        plugin_id: "nowhere-plugin".to_owned(),
                        binary_hash: "cd".repeat(32),
                        state_blob: vec![1, 2, 3],
                        gui_state: Vec::new(),
                        parameter_values: vec![0.5],
                        bypassed: true,
                    }],
                );
                document
                    .save_atomic(&path_text)
                    .expect("the missing-slot document must save");
                core.load_project_v2(&path_text)
                    .expect("a project with a vanished plugin must still load");

                let missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(missing.len(), 1, "one placeholder must list: {missing:?}");

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                let relink_all = harness
                    .find_button_by_action("plugin_manager.relink_all")
                    .expect("RELINK ALL button must paint in the missing section header");
                let _ = harness.click_button(relink_all);

                assert_eq!(harness.app().status.get(), "PLUGIN RELINK FAILED");
                let feedback = harness
                    .app()
                    .transport_feedback
                    .get()
                    .expect("the refusal must surface in feedback");
                assert!(
                    feedback.contains("relink_no_match") && feedback.contains("0 match(es)"),
                    "the per-plugin refusal must be relayed: {feedback}"
                );
                let still_missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(
                    still_missing.len(),
                    1,
                    "a refused relink-all must leave the placeholder in place"
                );
                assert_eq!(still_missing[0].path, gone_path);

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.relink_all")
                        .is_some(),
                    "RELINK ALL must still paint after the refusal (stable census)"
                );

                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Serializes the tests in this module that mutate the
    /// process-global `HIRARI_PLUGIN_PATHS` / `HIRARI_CONFIG_DIR`
    /// env vars: without it, a parallel quarantine test can replace
    /// the rescan fixture's scan root mid-scan and the found/skipped
    /// counts assert on another test's fixture.
    static PLUGIN_MANAGER_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn plugin_manager_env_lock() -> std::sync::MutexGuard<'static, ()> {
        PLUGIN_MANAGER_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn quarantine_clear_removes_the_seeded_catalog_entry() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("quarantine");
                // A fake installed plugin: the catalog scan only needs
                // a `.vst3` path with readable bytes under
                // HIRARI_PLUGIN_PATHS (the core relink fixture idiom).
                let fake = directory.join("QuarantinedFake.vst3");
                std::fs::write(
                    &fake,
                    format!(
                        "hirari fake quarantined plugin {}\n",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos()
                    ),
                )
                .expect("fake plugin must write");
                // The catalog stores canonical paths, so key every
                // comparison on the canonical form of the fake file.
                let fake_text = std::fs::canonicalize(&fake)
                    .expect("fake plugin must canonicalize")
                    .to_string_lossy()
                    .into_owned();
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_quarantine = std::env::var_os("HIRARI_PLUGIN_QUARANTINE_FILE");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var(
                    "HIRARI_PLUGIN_QUARANTINE_FILE",
                    directory
                        .join("quarantined-plugins.txt")
                        .to_string_lossy()
                        .as_ref(),
                );

                let quarantined = core.quarantine_plugin_diagnostic_json(&fake_text);
                assert!(
                    diagnostic_ok(&quarantined),
                    "seeding the quarantine must be accepted: {quarantined}"
                );
                let seeded = parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                let seeded_slot = seeded
                    .iter()
                    .position(|entry| entry.path == fake_text)
                    .unwrap_or_else(|| {
                        panic!("fake plugin must list as quarantined, got {seeded:?}")
                    });
                assert!(seeded_slot < QUARANTINE_VISIBLE_ROWS);

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                let clear_action = format!("plugin_manager.quarantine_clear.{seeded_slot}");
                let clear = harness
                    .find_button_by_action(&clear_action)
                    .expect("CLEAR button must paint on the quarantined row");
                let _ = harness.click_button(clear);

                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    harness.app().status.get(),
                    "PLUGIN QUARANTINE CLEARED · QuarantinedFake"
                );
                let after = parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                assert!(
                    !after.iter().any(|entry| entry.path == fake_text),
                    "the cleared plugin must leave the quarantine list: {after:?}"
                );

                let _ = harness.refresh();
                assert!(
                    harness.find_button_by_action(&clear_action).is_none()
                        || !parse_quarantined_plugins(&core.installed_plugin_catalog_json())
                            .iter()
                            .any(|entry| entry.path == fake_text),
                    "the cleared row must not repaint as quarantined"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_PLUGIN_QUARANTINE_FILE", previous_quarantine);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the quarantined plugin past the first page and
    /// the CLEAR on that page targets the row painted beside it: NEXT
    /// moves the slot window, PREVIOUS returns it, NEXT again paints
    /// the overflow entry in slot 0 (action_id stays slot-based), and
    /// clicking that slot's CLEAR clears exactly that entry — a
    /// closure that recomputed its target from the slot index at
    /// press time, or kept the first page's captured row, would have
    /// cleared the first page's slot-0 entry instead. The paging row
    /// paints on every page (stable node census), as does the
    /// fixed-slot listing after the clear shrinks it to one page.
    #[test]
    fn quarantine_paging_reaches_overflow_and_clear_targets_painted_row() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("quarantine-paging");
                // Fake installed plugins like the single-clear test
                // above: the catalog scan only needs `.vst3` paths
                // with readable bytes under HIRARI_PLUGIN_PATHS.
                let mut fake_texts: Vec<String> = Vec::new();
                for index in 0..QUARANTINE_VISIBLE_ROWS + 1 {
                    let fake = directory.join(format!("PagingQuarantined{index}.vst3"));
                    std::fs::write(
                        &fake,
                        format!(
                            "hirari fake quarantined plugin paging {index} {}\n",
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_nanos()
                        ),
                    )
                    .expect("fake plugin must write");
                    // The catalog stores canonical paths, so key every
                    // comparison on the canonical form of the fake file.
                    fake_texts.push(
                        std::fs::canonicalize(&fake)
                            .expect("fake plugin must canonicalize")
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_quarantine = std::env::var_os("HIRARI_PLUGIN_QUARANTINE_FILE");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var(
                    "HIRARI_PLUGIN_QUARANTINE_FILE",
                    directory
                        .join("quarantined-plugins.txt")
                        .to_string_lossy()
                        .as_ref(),
                );
                set_quarantined_plugin_page_start(0);

                for fake_text in &fake_texts {
                    let quarantined = core.quarantine_plugin_diagnostic_json(fake_text);
                    assert!(
                        diagnostic_ok(&quarantined),
                        "seeding the quarantine must be accepted: {quarantined}"
                    );
                }
                // Derive the targets from the listing itself (catalog
                // order), not from fixture file names: slot 0 of page
                // two paints the entry at global index
                // QUARANTINE_VISIBLE_ROWS, and the first page's slot-0
                // entry is the row a stale slot-based target would hit.
                let seeded = parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                assert!(
                    seeded.len() > QUARANTINE_VISIBLE_ROWS,
                    "seeded fakes must overflow one page: {seeded:?}"
                );
                let target = seeded[QUARANTINE_VISIBLE_ROWS].clone();
                let first_page_path = seeded[0].path.clone();
                let expected_name = if target.name.trim().is_empty() {
                    target.path.clone()
                } else {
                    target.name.clone()
                };

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                assert_eq!(quarantined_plugin_page_start(), 0, "paging starts on the first page");

                let next = harness
                    .find_button_by_action("plugin_manager.quarantined_plugins_next")
                    .expect("NEXT QUARANTINED must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    quarantined_plugin_page_start(),
                    QUARANTINE_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.quarantined_plugins_previous")
                    .expect("PREVIOUS QUARANTINED must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    quarantined_plugin_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                let next = harness
                    .find_button_by_action("plugin_manager.quarantined_plugins_next")
                    .expect("NEXT QUARANTINED must still paint on the first page (stable census)");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land again (bounds={bounds:?})"
                );
                assert_eq!(quarantined_plugin_page_start(), QUARANTINE_VISIBLE_ROWS);

                // Slot 0 now paints the overflow entry. Its CLEAR
                // keeps the slot-based action_id, but the closure
                // captured that painted row's path at paint time.
                let _ = harness.refresh();
                let clear = harness
                    .find_button_by_action("plugin_manager.quarantine_clear.0")
                    .expect("CLEAR must paint in slot 0 on the second page");
                let bounds = harness.button_bounds(clear);
                assert!(
                    matches!(harness.click_button(clear), Ok(true)),
                    "CLEAR click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN QUARANTINE CLEARED · {expected_name}"),
                    "CLEAR must name the entry painted beside it on page two"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                let after = parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                assert!(
                    !after.iter().any(|entry| entry.path == target.path),
                    "only the painted overflow entry is cleared: {after:?}"
                );
                assert!(
                    after.iter().any(|entry| entry.path == first_page_path),
                    "the first page's slot-0 entry stays quarantined \
                     (a slot-index or stale first-page target would \
                     have cleared it): {after:?}"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.quarantined_plugins_next")
                        .is_some(),
                    "NEXT QUARANTINED must still paint after the clear (stable census)"
                );
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.quarantined_plugins_previous")
                        .is_some(),
                    "PREVIOUS QUARANTINED must still paint after the clear (stable census)"
                );

                set_quarantined_plugin_page_start(0);
                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_PLUGIN_QUARANTINE_FILE", previous_quarantine);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the blocklist entry past the first page and the
    /// CLEAR on that page targets the row painted beside it: NEXT
    /// moves the slot window, PREVIOUS returns it, NEXT again moves
    /// to the target orphan's page, and clicking that slot's CLEAR
    /// clears exactly that entry — a closure that recomputed its
    /// target from the slot index at press time, or kept the first
    /// page's captured row, would have cleared the first page's
    /// slot-0 entry instead. Seeding uses orphan quarantine rows
    /// through the safe diagnostic only: fake catalog plugins are
    /// quarantined like the quarantine-paging fixture above, their
    /// hashes are captured from the catalog, then the fake files are
    /// deleted so no catalog row carries those hashes (a still-
    /// catalogued quarantined fake is deduped against the
    /// QUARANTINED section and never paints here). The fingerprint
    /// scan-cache store is deliberately not seeded: its only seeding
    /// export is the unsafe record-failure FFI. The target is the
    /// first seeded orphan at or past the first page in the listing
    /// itself, so registry/scan-cache rows ahead of the orphan
    /// segment cannot shift the test onto a row it did not seed.
    #[test]
    fn blocklist_paging_reaches_overflow_and_clear_targets_painted_row() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("blocklist-paging");
                let mut fake_paths: Vec<std::path::PathBuf> = Vec::new();
                let mut fake_texts: Vec<String> = Vec::new();
                for index in 0..BLOCKLIST_VISIBLE_ROWS + 1 {
                    let fake = directory.join(format!("PagingBlocklisted{index}.vst3"));
                    std::fs::write(
                        &fake,
                        format!(
                            "hirari fake blocklisted plugin paging {index} {}\n",
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_nanos()
                        ),
                    )
                    .expect("fake plugin must write");
                    // The catalog stores canonical paths, so key every
                    // comparison on the canonical form of the fake file.
                    fake_texts.push(
                        std::fs::canonicalize(&fake)
                            .expect("fake plugin must canonicalize")
                            .to_string_lossy()
                            .into_owned(),
                    );
                    fake_paths.push(fake);
                }
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_quarantine = std::env::var_os("HIRARI_PLUGIN_QUARANTINE_FILE");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var(
                    "HIRARI_PLUGIN_QUARANTINE_FILE",
                    directory
                        .join("quarantined-plugins.txt")
                        .to_string_lossy()
                        .as_ref(),
                );
                set_blocklist_page_start(0);

                for fake_text in &fake_texts {
                    let quarantined = core.quarantine_plugin_diagnostic_json(fake_text);
                    assert!(
                        diagnostic_ok(&quarantined),
                        "seeding the quarantine must be accepted: {quarantined}"
                    );
                }
                // Capture the seeded hashes from the catalog while the
                // fakes still exist, then delete the fakes so those
                // hashes have no catalog row and list as orphans.
                let seeded_hashes: Vec<String> =
                    parse_quarantined_plugins(&core.installed_plugin_catalog_json())
                        .iter()
                        .filter(|entry| fake_texts.contains(&entry.path))
                        .map(|entry| entry.binary_hash.clone())
                        .collect();
                assert_eq!(
                    seeded_hashes.len(),
                    BLOCKLIST_VISIBLE_ROWS + 1,
                    "every seeded fake must quarantine with a catalog hash: \
                     {seeded_hashes:?}"
                );
                assert!(
                    seeded_hashes.iter().all(|hash| !hash.is_empty()),
                    "seeded fakes must carry binary hashes: {seeded_hashes:?}"
                );
                for fake in &fake_paths {
                    std::fs::remove_file(fake).expect("fake plugin must delete");
                }

                // The paint-time listing, rebuilt exactly as the card
                // builds it (catalogued subset first, then the
                // snapshot deduped against it).
                let listing = |core: &HirariCore| -> Vec<BlocklistRow> {
                    let catalogued =
                        parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                    parse_blocklist_snapshot(&core.registry_snapshot_json(), &catalogued)
                        .expect("blocklist snapshot parses")
                };
                let rows = listing(&core);
                assert!(
                    rows.len() > BLOCKLIST_VISIBLE_ROWS,
                    "seeded orphans must overflow one page: {rows:?}"
                );
                let seeded_positions: Vec<usize> = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| {
                        entry.orphan_hash && seeded_hashes.contains(&entry.binary_hash)
                    })
                    .map(|(index, _)| index)
                    .collect();
                assert_eq!(
                    seeded_positions.len(),
                    BLOCKLIST_VISIBLE_ROWS + 1,
                    "every seeded hash must list as an orphan row: {rows:?}"
                );
                let target_index = seeded_positions
                    .iter()
                    .copied()
                    .find(|index| *index >= BLOCKLIST_VISIBLE_ROWS)
                    .expect("a seeded orphan must reach past the first page");
                let target = rows[target_index].clone();
                let target_page_start =
                    target_index / BLOCKLIST_VISIBLE_ROWS * BLOCKLIST_VISIBLE_ROWS;
                let target_slot = target_index % BLOCKLIST_VISIBLE_ROWS;
                let expected_name = short_binary_hash(&target.binary_hash);

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                assert_eq!(blocklist_page_start(), 0, "paging starts on the first page");

                let next = harness
                    .find_button_by_action("plugin_manager.blocklist_next")
                    .expect("NEXT BLOCKLIST must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    blocklist_page_start(),
                    BLOCKLIST_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.blocklist_previous")
                    .expect("PREVIOUS BLOCKLIST must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    blocklist_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                // Move to the page that paints the seeded orphan.
                while blocklist_page_start() < target_page_start {
                    let _ = harness.refresh();
                    let next = harness
                        .find_button_by_action("plugin_manager.blocklist_next")
                        .expect("NEXT BLOCKLIST must paint on the way to the target page");
                    let bounds = harness.button_bounds(next);
                    assert!(
                        matches!(harness.click_button(next), Ok(true)),
                        "NEXT click must land (bounds={bounds:?})"
                    );
                }
                assert_eq!(blocklist_page_start(), target_page_start);

                // The target slot now paints the seeded orphan. Its
                // CLEAR keeps the slot-based action_id, but the
                // closure captured that painted row's hash (and its
                // orphan branch) at paint time.
                let _ = harness.refresh();
                let clear_action = format!("plugin_manager.blocklist_clear.{target_slot}");
                let clear = harness
                    .find_button_by_action(&clear_action)
                    .expect("CLEAR must paint in the target slot on the target page");
                let bounds = harness.button_bounds(clear);
                assert!(
                    matches!(harness.click_button(clear), Ok(true)),
                    "CLEAR click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN BLOCKLIST ENTRY CLEARED · {expected_name}"),
                    "CLEAR must name the entry painted beside it"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                let after = listing(&core);
                assert!(
                    !after.iter().any(|entry| {
                        entry.orphan_hash && entry.binary_hash == target.binary_hash
                    }),
                    "only the painted orphan entry is cleared: {after:?}"
                );
                assert!(
                    after.iter().any(|entry| {
                        entry.orphan_hash
                            && entry.binary_hash != target.binary_hash
                            && seeded_hashes.contains(&entry.binary_hash)
                    }),
                    "the other seeded orphans stay listed: {after:?}"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.blocklist_next")
                        .is_some(),
                    "NEXT BLOCKLIST must still paint after the clear (stable census)"
                );
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.blocklist_previous")
                        .is_some(),
                    "PREVIOUS BLOCKLIST must still paint after the clear (stable census)"
                );

                // Remove the remaining seeded hashes from the
                // process-wide quarantine store (the target's second
                // clear is a no-op success) while the quarantine-file
                // env override still points at this fixture.
                for hash in &seeded_hashes {
                    let cleared = core.clear_quarantine_hash_diagnostic_json(hash);
                    assert!(
                        diagnostic_ok(&cleared),
                        "seeded orphan cleanup must succeed: {cleared}"
                    );
                }

                set_blocklist_page_start(0);
                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_PLUGIN_QUARANTINE_FILE", previous_quarantine);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the missing placeholder past the first page and
    /// the RELINK on that page targets the row painted beside it: NEXT
    /// moves the slot window, PREVIOUS returns it, NEXT again paints
    /// the overflow placeholder in slot 0, and clicking that slot's
    /// RELINK relinks exactly that placeholder — a closure that
    /// recomputed its target from the slot index at press time, or
    /// kept the first page's captured row, would have relinked (and
    /// refused, for lack of a catalog match) the first page's slot 0
    /// instead. Seeding mirrors the core relink-by-hash fixture: the
    /// real fixture binary is copied to an isolated moved folder, its
    /// catalog hash is read back, the first page's slots store a
    /// nowhere hash, and the overflow slot stores the moved copy's
    /// hash under a bogus path, so only the overflow slot can relink.
    /// Gates on the sandbox fixture + worker like the core relink
    /// test and skips when either is absent.
    #[test]
    fn missing_paging_reaches_overflow_and_relink_targets_painted_row() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                if !ensure_plugin_worker_env() {
                    eprintln!(
                        "plugin manager missing-paging test skipped: no \
                         hirari-plugin-host-worker (build it via \
                         scripts/build_plugin_worker.sh or set \
                         HIRARI_PLUGIN_HOST_BIN)"
                    );
                    return;
                }
                let Some(fixture_path) = std::env::var_os("HIRARI_CLAP_FIXTURE")
                    .or_else(|| std::env::var_os("HIRARI_VST3_FIXTURE"))
                    .map(std::path::PathBuf::from)
                    .filter(|path| path.is_file())
                else {
                    eprintln!(
                        "plugin manager missing-paging test skipped: no \
                         HIRARI_CLAP_FIXTURE/HIRARI_VST3_FIXTURE"
                    );
                    return;
                };
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("missing-paging");
                let path = directory.join("candidate.hirari");
                let path_text = path.to_string_lossy().into_owned();
                let extension = fixture_path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or("clap")
                    .to_owned();
                let is_minimal_gain_clap = extension.eq_ignore_ascii_case("clap");

                let audio = core.add_audio_track();
                assert_ne!(audio, 0);
                assert!(core.set_track_name(audio, "Plugin Manager Missing Track"));

                // The core relink-by-hash fixture: a copy of the real
                // binary under an isolated moved folder, found by the
                // catalog under HIRARI_PLUGIN_PATHS.
                let moved_dir = directory.join("moved-plugins");
                std::fs::create_dir_all(&moved_dir).expect("moved plugin dir must create");
                let moved_path = moved_dir.join(format!("RenamedGain.{extension}"));
                std::fs::copy(&fixture_path, &moved_path)
                    .expect("fixture plugin must copy to the moved path");
                let moved_string = moved_path.to_string_lossy().into_owned();
                let expected_new_path = std::fs::canonicalize(&moved_path)
                    .expect("moved fixture must canonicalize")
                    .to_string_lossy()
                    .into_owned();
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                std::env::set_var("HIRARI_PLUGIN_PATHS", moved_dir.to_string_lossy().as_ref());
                if !core.add_sandboxed_plugin(audio, &moved_string) {
                    eprintln!(
                        "plugin manager missing-paging test skipped: \
                         fixture not admittable in this environment"
                    );
                    restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                    let _ = std::fs::remove_dir_all(&directory);
                    return;
                }
                if is_minimal_gain_clap {
                    let _ = core.set_plugin_parameter(audio, 0, 401, 0.75);
                }
                let captured_state = core.sandbox_plugin_state(audio, 0);

                // The moved copy's catalog hash is the overflow slot's
                // stored identity; the first page's slots store a
                // nowhere hash with no catalog match.
                let catalog: serde_json::Value =
                    serde_json::from_str(&core.installed_plugin_catalog_json())
                        .expect("catalog must parse");
                let moved_hash = catalog
                    .get("plugins")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|plugins| {
                        plugins.iter().find(|plugin| {
                            plugin
                                .get("path")
                                .and_then(serde_json::Value::as_str)
                                .is_some_and(|path| {
                                    path == expected_new_path || path == moved_string
                                })
                        })
                    })
                    .and_then(|plugin| {
                        plugin
                            .get("binary_hash")
                            .and_then(serde_json::Value::as_str)
                    })
                    .filter(|hash| !hash.is_empty())
                    .unwrap_or_else(|| {
                        panic!("moved fixture must list in the catalog with a hash: {catalog}")
                    })
                    .to_owned();

                let mut specs: Vec<MissingSlotSpec> = (0..MISSING_VISIBLE_ROWS)
                    .map(|index| MissingSlotSpec {
                        path: format!("/nonexistent-hirari/NowherePlugin{index}.{extension}"),
                        plugin_id: "nowhere-plugin".to_owned(),
                        binary_hash: "cd".repeat(32),
                        state_blob: vec![1, 2, 3],
                        gui_state: Vec::new(),
                        parameter_values: vec![0.5],
                        bypassed: true,
                    })
                    .collect();
                specs.push(MissingSlotSpec {
                    path: format!("/nonexistent-hirari/OldPluginLocation.{extension}"),
                    plugin_id: "old-plugin".to_owned(),
                    binary_hash: moved_hash.clone(),
                    state_blob: captured_state.clone(),
                    gui_state: Vec::new(),
                    parameter_values: if is_minimal_gain_clap {
                        vec![0.75]
                    } else {
                        Vec::new()
                    },
                    bypassed: false,
                });
                let document = document_with_sandbox_slots(&core, audio, specs);
                document
                    .save_atomic(&path_text)
                    .expect("the missing-slot document must save");
                core.load_project_v2(&path_text)
                    .expect("a project with vanished plugins must still load");

                // Derive the targets from the listing itself, not from
                // fixture order assumptions: slot 0 of page two paints
                // the entry at global index MISSING_VISIBLE_ROWS, and
                // the first page's slot-0 entry is the row a stale
                // slot-based target would hit.
                let missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(
                    missing.len(),
                    MISSING_VISIBLE_ROWS + 1,
                    "seeded placeholders must overflow one page: {missing:?}"
                );
                let target = missing[MISSING_VISIBLE_ROWS].clone();
                assert_eq!(
                    target.slot,
                    MISSING_VISIBLE_ROWS as u32,
                    "the overflow row must be the seeded overflow slot: {target:?}"
                );
                assert_eq!(target.binary_hash, moved_hash);
                let first_page_path = missing[0].path.clone();
                let first_page_action = format!(
                    "plugin_manager.relink.{}.{}",
                    missing[0].track_id, missing[0].slot
                );
                let target_action = format!(
                    "plugin_manager.relink.{}.{}",
                    target.track_id, target.slot
                );
                set_missing_plugin_page_start(0);

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                assert_eq!(missing_plugin_page_start(), 0, "paging starts on the first page");

                let next = harness
                    .find_button_by_action("plugin_manager.missing_plugins_next")
                    .expect("NEXT MISSING must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    missing_plugin_page_start(),
                    MISSING_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.missing_plugins_previous")
                    .expect("PREVIOUS MISSING must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    missing_plugin_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                let next = harness
                    .find_button_by_action("plugin_manager.missing_plugins_next")
                    .expect("NEXT MISSING must still paint on the first page (stable census)");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land again (bounds={bounds:?})"
                );
                assert_eq!(missing_plugin_page_start(), MISSING_VISIBLE_ROWS);

                // Slot 0 now paints the overflow placeholder. Its
                // RELINK keeps the identity-based action_id, but the
                // closure captured that painted row's track_id/slot at
                // paint time; the first page's identity must not
                // repaint in the slot.
                let _ = harness.refresh();
                let relink = harness
                    .find_button_by_action(&target_action)
                    .expect("RELINK must paint for the overflow row on page two");
                assert!(
                    harness.find_button_by_action(&first_page_action).is_none(),
                    "the first page's RELINK identity must not paint on page two"
                );
                let bounds = harness.button_bounds(relink);
                assert!(
                    matches!(harness.click_button(relink), Ok(true)),
                    "RELINK click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN RELINKED · {expected_new_path}"),
                    "RELINK must name the catalog binary swapped into the painted overflow slot"
                );
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback.is_none()
                        || feedback
                            .as_deref()
                            .is_some_and(|text| text.contains("state was rejected")),
                    "a clean or state-rejected relink feedback is honest: {feedback:?}"
                );
                let after =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(
                    after.len(),
                    MISSING_VISIBLE_ROWS,
                    "only the painted overflow placeholder is relinked: {after:?}"
                );
                assert!(
                    !after
                        .iter()
                        .any(|entry| entry.track_id == target.track_id
                            && entry.slot == target.slot),
                    "the overflow placeholder must leave the missing list: {after:?}"
                );
                assert!(
                    after.iter().any(|entry| entry.path == first_page_path),
                    "the first page's slot-0 placeholder stays missing \
                     (a slot-index or stale first-page target would \
                     have refused against it): {after:?}"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.missing_plugins_next")
                        .is_some(),
                    "NEXT MISSING must still paint after the relink (stable census)"
                );
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.missing_plugins_previous")
                        .is_some(),
                    "PREVIOUS MISSING must still paint after the relink (stable census)"
                );

                set_missing_plugin_page_start(0);
                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn empty_manager_paints_no_relink_or_clear_actions() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert_eq!(
                    parse_missing_plugins(&core.missing_plugins_json()),
                    Some(Vec::new())
                );
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.relink.0.0")
                        .is_none(),
                    "no missing rows may paint RELINK actions"
                );
                // Quarantine state is machine-global catalog data, so
                // only assert the missing side here: a quarantined
                // entry installed on the test machine would paint a
                // legitimate CLEAR row.
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn rescan_report_names_counts_and_seeds_the_quarantined_subset() {
        let report = format_rescan_report(
            "{\"ok\":true,\"plugin_count\":3,\"skipped_count\":1,\"plugins\":[\
             {\"name\":\"Bad\",\"format\":\"vst3\",\"path\":\"/bin/Bad.vst3\",\
             \"quarantined\":true}]}",
        );
        assert!(report.ok);
        assert_eq!(report.status, "PLUGINS RESCANNED · 3 found");
        assert_eq!(
            report.feedback.as_deref(),
            Some("Plugin rescan skipped 1 unreadable or invalid entry")
        );
        assert_eq!(report.quarantined.len(), 1);
        assert_eq!(report.quarantined[0].path, "/bin/Bad.vst3");

        let clean = format_rescan_report(
            "{\"ok\":true,\"plugin_count\":0,\"skipped_count\":0,\"plugins\":[]}",
        );
        assert!(clean.ok);
        assert_eq!(clean.status, "PLUGINS RESCANNED · 0 found");
        assert_eq!(clean.feedback, None);

        let refused = format_rescan_report("{\"ok\":false,\"code\":\"rescan_failed\"}");
        assert!(!refused.ok);
        assert_eq!(refused.status, "PLUGIN RESCAN FAILED");
        assert_eq!(
            refused.feedback.as_deref(),
            Some("Plugin rescan failed: rescan_failed")
        );
        assert_eq!(
            format_rescan_report("not json").status,
            "PLUGIN RESCAN FAILED"
        );

        assert!(scan_paths_footer(&[], 0, 0).starts_with("No extra scan folders"));
        assert!(
            scan_paths_footer(&["/a".to_owned()], 0, 1).contains("1 extra scan folder")
        );
        let overflow_paths = vec!["/a".to_owned(); SCAN_PATH_VISIBLE_ROWS + 1];
        let (overflow_start, overflow_end) =
            scan_paths_page_range(0, overflow_paths.len());
        let overflow = scan_paths_footer(&overflow_paths, overflow_start, overflow_end);
        assert!(
            overflow.contains(&format!(
                "Showing scan paths {}–{} of {}",
                overflow_start + 1,
                overflow_end,
                overflow_paths.len()
            )),
            "{overflow}"
        );
    }

    #[test]
    fn parse_effective_roots_and_scan_failures_read_the_snapshot_listings() {
        let snapshot = "{\"ok\":true,\"effective_scan_roots\":[\
            {\"path\":\"/usr/lib/vst3\",\"source\":\"default\"},\
            {\"path\":\"/env/plugins\",\"source\":\"env\"},\
            {\"path\":\"/extra/plugins\",\"source\":\"persisted\"},\
            {\"path\":\"\",\"source\":\"env\"},\
            {\"path\":\"/no-source\"}],\
            \"scan_failures\":[\
            {\"path\":\"/locked\",\"reason\":\"Permission denied (os error 13)\"},\
            {\"path\":\"/bin/Empty.vst3\"},\
            {\"path\":\"\"}]}";
        let roots = parse_effective_scan_roots(snapshot).expect("ok snapshot parses");
        assert_eq!(
            roots,
            vec![
                EffectiveScanRootRow {
                    path: "/usr/lib/vst3".to_owned(),
                    source: "default".to_owned(),
                },
                EffectiveScanRootRow {
                    path: "/env/plugins".to_owned(),
                    source: "env".to_owned(),
                },
                EffectiveScanRootRow {
                    path: "/extra/plugins".to_owned(),
                    source: "persisted".to_owned(),
                },
                EffectiveScanRootRow {
                    path: "/no-source".to_owned(),
                    source: "default".to_owned(),
                },
            ],
            "empty paths skip; a missing source reads as default"
        );
        assert_eq!(effective_root_row_label(&roots[1]), "env · /env/plugins");

        let failures = parse_scan_failures(snapshot).expect("ok snapshot parses");
        assert_eq!(failures.len(), 2, "{failures:?}");
        assert_eq!(failures[0].path, "/locked");
        assert_eq!(failures[0].reason, "Permission denied (os error 13)");
        assert_eq!(failures[1].reason, "scan failed");
        let label = scan_failure_row_label(&failures[0]);
        assert!(label.contains("/locked"), "{label}");
        assert!(label.contains("Permission denied"), "{label}");

        assert_eq!(parse_effective_scan_roots("{\"ok\":false}"), None);
        assert_eq!(parse_scan_failures("not json"), None);
        assert_eq!(
            parse_effective_scan_roots("{\"ok\":true,\"effective_scan_roots\":[]}"),
            Some(Vec::new()),
            "an empty readable listing stays distinct from unavailable"
        );
        assert_eq!(
            parse_scan_failures("{\"ok\":true,\"scan_failures\":[]}"),
            Some(Vec::new())
        );

        assert_eq!(
            effective_roots_footer(&None, 0, 0),
            "Effective scan roots unavailable — engine not ready."
        );
        assert_eq!(
            effective_roots_footer(&Some(Vec::new()), 0, 0),
            "No effective scan roots."
        );
        let overflow_rows: Vec<EffectiveScanRootRow> = roots
            .clone()
            .into_iter()
            .chain((0..EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS + 1).map(|index| {
                EffectiveScanRootRow {
                    path: format!("/extra-{index}"),
                    source: "env".to_owned(),
                }
            }))
            .collect();
        let overflow_total = overflow_rows.len();
        let (page_start, page_end) = effective_roots_page_range(0, overflow_total);
        let overflow = effective_roots_footer(&Some(overflow_rows), page_start, page_end);
        assert!(
            overflow.contains(&format!(
                "Showing effective scan roots 1–{page_end} of {overflow_total}"
            )),
            "{overflow}"
        );

        assert_eq!(
            scan_failures_footer(&None, 0, 0),
            "Scan failures unavailable — engine not ready."
        );
        assert!(
            scan_failures_footer(&Some(Vec::new()), 0, 0).contains("No scan failures"),
            "empty failures read as a clean last scan"
        );
        let failure_rows = vec![
            ScanFailureRow {
                path: "/locked".to_owned(),
                reason: "denied".to_owned(),
            };
            SCAN_FAILURE_VISIBLE_ROWS + 1
        ];
        let failure_total = failure_rows.len();
        let (failure_page_start, failure_page_end) =
            scan_failures_page_range(0, failure_total);
        let failure_overflow =
            scan_failures_footer(&Some(failure_rows), failure_page_start, failure_page_end);
        assert!(
            failure_overflow.contains(&format!(
                "Showing scan failures 1–{failure_page_end} of {failure_total}"
            )),
            "{failure_overflow}"
        );
    }

    #[test]
    fn effective_roots_page_navigation_matrix() {
        let total = 2 * EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            effective_roots_page_range(0, total),
            (0, EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS)
        );
        assert_eq!(
            effective_roots_next_page_start(0, total),
            Some(EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS)
        );
        assert_eq!(effective_roots_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            effective_roots_page_range(EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS + 2, total),
            (
                EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS,
                2 * EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS
            )
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS;
        assert_eq!(effective_roots_page_range(last, total), (last, total));
        assert_eq!(effective_roots_next_page_start(last, total), None);
        assert_eq!(
            effective_roots_previous_page_start(last, total),
            Some(EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(effective_roots_page_range(usize::MAX, total), (last, total));
        assert_eq!(effective_roots_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(effective_roots_page_range(0, 0), (0, 0));
        assert_eq!(effective_roots_next_page_start(0, 0), None);
        assert_eq!(effective_roots_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(effective_roots_page_range(0, 3), (0, 3));
        assert_eq!(effective_roots_next_page_start(0, 3), None);
        assert_eq!(effective_roots_previous_page_start(0, 3), None);
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = effective_roots_footer(
            &Some(vec![
                EffectiveScanRootRow {
                    path: "/x".to_owned(),
                    source: "env".to_owned(),
                };
                total
            ]),
            last,
            total,
        );
        assert!(
            last_footer.contains(&format!(
                "Showing effective scan roots {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn scan_failures_page_navigation_matrix() {
        let total = 2 * SCAN_FAILURE_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            scan_failures_page_range(0, total),
            (0, SCAN_FAILURE_VISIBLE_ROWS)
        );
        assert_eq!(
            scan_failures_next_page_start(0, total),
            Some(SCAN_FAILURE_VISIBLE_ROWS)
        );
        assert_eq!(scan_failures_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            scan_failures_page_range(SCAN_FAILURE_VISIBLE_ROWS + 2, total),
            (
                SCAN_FAILURE_VISIBLE_ROWS,
                2 * SCAN_FAILURE_VISIBLE_ROWS
            )
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * SCAN_FAILURE_VISIBLE_ROWS;
        assert_eq!(scan_failures_page_range(last, total), (last, total));
        assert_eq!(scan_failures_next_page_start(last, total), None);
        assert_eq!(
            scan_failures_previous_page_start(last, total),
            Some(SCAN_FAILURE_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(scan_failures_page_range(usize::MAX, total), (last, total));
        assert_eq!(scan_failures_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(scan_failures_page_range(0, 0), (0, 0));
        assert_eq!(scan_failures_next_page_start(0, 0), None);
        assert_eq!(scan_failures_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(scan_failures_page_range(0, 3), (0, 3));
        assert_eq!(scan_failures_next_page_start(0, 3), None);
        assert_eq!(scan_failures_previous_page_start(0, 3), None);
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = scan_failures_footer(
            &Some(vec![
                ScanFailureRow {
                    path: "/locked".to_owned(),
                    reason: "denied".to_owned(),
                };
                total
            ]),
            last,
            total,
        );
        assert!(
            last_footer.contains(&format!(
                "Showing scan failures {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn changed_plugins_page_navigation_matrix() {
        let total = 2 * CHANGED_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            changed_plugins_page_range(0, total),
            (0, CHANGED_VISIBLE_ROWS)
        );
        assert_eq!(
            changed_plugins_next_page_start(0, total),
            Some(CHANGED_VISIBLE_ROWS)
        );
        assert_eq!(changed_plugins_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            changed_plugins_page_range(CHANGED_VISIBLE_ROWS + 2, total),
            (CHANGED_VISIBLE_ROWS, 2 * CHANGED_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * CHANGED_VISIBLE_ROWS;
        assert_eq!(changed_plugins_page_range(last, total), (last, total));
        assert_eq!(changed_plugins_next_page_start(last, total), None);
        assert_eq!(
            changed_plugins_previous_page_start(last, total),
            Some(CHANGED_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(changed_plugins_page_range(usize::MAX, total), (last, total));
        assert_eq!(changed_plugins_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(changed_plugins_page_range(0, 0), (0, 0));
        assert_eq!(changed_plugins_next_page_start(0, 0), None);
        assert_eq!(changed_plugins_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(changed_plugins_page_range(0, 3), (0, 3));
        assert_eq!(changed_plugins_next_page_start(0, 3), None);
        assert_eq!(changed_plugins_previous_page_start(0, 3), None);
        // Unavailable reads as empty through the footer.
        assert_eq!(
            changed_footer(&None, 0, 0),
            "Changed plugins unavailable — engine not ready."
        );
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = changed_footer(
            &Some(vec![
                ChangedPluginRow {
                    track_id: 1,
                    slot: 0,
                    path: "/bin/Gain.clap".to_owned(),
                    stored_hash: "a".repeat(64),
                    current_hash: "b".repeat(64),
                    state_applied: false,
                };
                total
            ]),
            last,
            total,
        );
        assert!(
            last_footer.contains(&format!(
                "Showing changed plugins {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn missing_plugins_page_navigation_matrix() {
        let total = 2 * MISSING_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            missing_plugins_page_range(0, total),
            (0, MISSING_VISIBLE_ROWS)
        );
        assert_eq!(
            missing_plugins_next_page_start(0, total),
            Some(MISSING_VISIBLE_ROWS)
        );
        assert_eq!(missing_plugins_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            missing_plugins_page_range(MISSING_VISIBLE_ROWS + 2, total),
            (MISSING_VISIBLE_ROWS, 2 * MISSING_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * MISSING_VISIBLE_ROWS;
        assert_eq!(missing_plugins_page_range(last, total), (last, total));
        assert_eq!(missing_plugins_next_page_start(last, total), None);
        assert_eq!(
            missing_plugins_previous_page_start(last, total),
            Some(MISSING_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(missing_plugins_page_range(usize::MAX, total), (last, total));
        assert_eq!(missing_plugins_page_range(total, total), (last, total));
        // A stale start one page past a shrink-to-one-page listing (a
        // RELINK removing the painted page's last row) falls back to
        // the only page.
        assert_eq!(
            missing_plugins_page_range(MISSING_VISIBLE_ROWS, MISSING_VISIBLE_ROWS),
            (0, MISSING_VISIBLE_ROWS)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(missing_plugins_page_range(0, 0), (0, 0));
        assert_eq!(missing_plugins_next_page_start(0, 0), None);
        assert_eq!(missing_plugins_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(missing_plugins_page_range(0, 3), (0, 3));
        assert_eq!(missing_plugins_next_page_start(0, 3), None);
        assert_eq!(missing_plugins_previous_page_start(0, 3), None);
        // Unavailable reads as empty through the footer.
        assert_eq!(
            missing_footer(&None, 0, 0),
            "Missing plugins unavailable — engine not ready."
        );
        // The slot a RELINK paints on page two is the page's first
        // global row: slot index plus painted page start, which is the
        // identity the closure captures at paint time (the painted
        // row's exact track_id/slot copies), never a slot-index
        // recomputation at press time. The identity-based action_id
        // names that same row, so page two cannot repaint page one's
        // slot-0 identity.
        let rows: Vec<MissingPluginRow> = (0..total)
            .map(|index| MissingPluginRow {
                track_id: 40 + index as u32,
                slot: index as u32,
                path: format!("/gone/Missing{index}.vst3"),
                plugin_id: format!("missing-{index}"),
                binary_hash: String::new(),
                reason: "binary not found".to_owned(),
            })
            .collect();
        let (page_start, _) = missing_plugins_page_range(MISSING_VISIBLE_ROWS, total);
        assert_eq!(rows[page_start].slot, MISSING_VISIBLE_ROWS as u32);
        assert_eq!(
            format!(
                "plugin_manager.relink.{}.{}",
                rows[page_start].track_id, rows[page_start].slot
            ),
            format!(
                "plugin_manager.relink.{}.{}",
                40 + MISSING_VISIBLE_ROWS as u32,
                MISSING_VISIBLE_ROWS
            )
        );
        assert_ne!(
            format!(
                "plugin_manager.relink.{}.{}",
                rows[page_start].track_id, rows[page_start].slot
            ),
            format!(
                "plugin_manager.relink.{}.{}",
                rows[0].track_id, rows[0].slot
            ),
            "page two must not repaint the first page's slot-0 identity"
        );
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = missing_footer(&Some(rows), last, total);
        assert!(
            last_footer.contains(&format!(
                "Showing missing plugins {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn quarantined_plugins_page_navigation_matrix() {
        let total = 2 * QUARANTINE_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            quarantined_plugins_page_range(0, total),
            (0, QUARANTINE_VISIBLE_ROWS)
        );
        assert_eq!(
            quarantined_plugins_next_page_start(0, total),
            Some(QUARANTINE_VISIBLE_ROWS)
        );
        assert_eq!(quarantined_plugins_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            quarantined_plugins_page_range(QUARANTINE_VISIBLE_ROWS + 2, total),
            (QUARANTINE_VISIBLE_ROWS, 2 * QUARANTINE_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * QUARANTINE_VISIBLE_ROWS;
        assert_eq!(quarantined_plugins_page_range(last, total), (last, total));
        assert_eq!(quarantined_plugins_next_page_start(last, total), None);
        assert_eq!(
            quarantined_plugins_previous_page_start(last, total),
            Some(QUARANTINE_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(quarantined_plugins_page_range(usize::MAX, total), (last, total));
        assert_eq!(quarantined_plugins_page_range(total, total), (last, total));
        // A stale start one page past a listing shrunk to a single
        // page (the painted page's last row was CLEARed while it was
        // painted) falls back to the only page.
        assert_eq!(
            quarantined_plugins_page_range(QUARANTINE_VISIBLE_ROWS, QUARANTINE_VISIBLE_ROWS),
            (0, QUARANTINE_VISIBLE_ROWS)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(quarantined_plugins_page_range(0, 0), (0, 0));
        assert_eq!(quarantined_plugins_next_page_start(0, 0), None);
        assert_eq!(quarantined_plugins_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(quarantined_plugins_page_range(0, 3), (0, 3));
        assert_eq!(quarantined_plugins_next_page_start(0, 3), None);
        assert_eq!(quarantined_plugins_previous_page_start(0, 3), None);
        // Unavailable reads as empty through the footer.
        assert_eq!(
            quarantine_footer(&None, 0, 0),
            "Quarantined plugins unavailable — engine not ready."
        );
        // The slot a CLEAR paints on page two is the page's first
        // global row: slot index plus painted page start, which is
        // the identity the closure captures at paint time (the
        // painted row's exact path), never a slot-index recomputation
        // at press time.
        let rows: Vec<QuarantinedPluginRow> = (0..total)
            .map(|index| QuarantinedPluginRow {
                name: format!("Bad{index}"),
                format: "vst3".to_owned(),
                path: format!("/bin/Quarantined{index}.vst3"),
                binary_hash: String::new(),
                vendor: String::new(),
                version: String::new(),
                architecture: String::new(),
                bitness: 0,
            })
            .collect();
        let (page_start, _) = quarantined_plugins_page_range(QUARANTINE_VISIBLE_ROWS, total);
        assert_eq!(
            rows[page_start].path,
            format!("/bin/Quarantined{QUARANTINE_VISIBLE_ROWS}.vst3")
        );
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = quarantine_footer(&Some(rows), last, total);
        assert!(
            last_footer.contains(&format!(
                "Showing quarantined plugins {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn blocklist_page_navigation_matrix() {
        let total = 2 * BLOCKLIST_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            blocklist_page_range(0, total),
            (0, BLOCKLIST_VISIBLE_ROWS)
        );
        assert_eq!(
            blocklist_next_page_start(0, total),
            Some(BLOCKLIST_VISIBLE_ROWS)
        );
        assert_eq!(blocklist_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            blocklist_page_range(BLOCKLIST_VISIBLE_ROWS + 2, total),
            (BLOCKLIST_VISIBLE_ROWS, 2 * BLOCKLIST_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * BLOCKLIST_VISIBLE_ROWS;
        assert_eq!(blocklist_page_range(last, total), (last, total));
        assert_eq!(blocklist_next_page_start(last, total), None);
        assert_eq!(
            blocklist_previous_page_start(last, total),
            Some(BLOCKLIST_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(blocklist_page_range(usize::MAX, total), (last, total));
        assert_eq!(blocklist_page_range(total, total), (last, total));
        // A stale start one page past a listing shrunk to a single
        // page (a CLEAR removing the painted page's last row) falls
        // back to the only page.
        assert_eq!(
            blocklist_page_range(BLOCKLIST_VISIBLE_ROWS, BLOCKLIST_VISIBLE_ROWS),
            (0, BLOCKLIST_VISIBLE_ROWS)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(blocklist_page_range(0, 0), (0, 0));
        assert_eq!(blocklist_next_page_start(0, 0), None);
        assert_eq!(blocklist_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(blocklist_page_range(0, 3), (0, 3));
        assert_eq!(blocklist_next_page_start(0, 3), None);
        assert_eq!(blocklist_previous_page_start(0, 3), None);
        // Unavailable reads as empty through the footer.
        assert_eq!(
            blocklist_footer(&None, 0, 0),
            "Blocklist unavailable — engine not ready."
        );
        assert_eq!(
            blocklist_footer(&Some(Vec::new()), 0, 0),
            "No blocklisted plugins, scan-cache entries, or orphan quarantine entries."
        );
        // The slot a CLEAR paints on page two is the page's first
        // global row: slot index plus painted page start, which is
        // the identity the closure captures at paint time (the
        // painted row's exact path/hash/fingerprint and branch),
        // never a slot-index recomputation at press time.
        let rows: Vec<BlocklistRow> = (0..total)
            .map(|index| BlocklistRow {
                name: format!("Bad{index}"),
                path: format!("/bin/Blocklisted{index}.vst3"),
                reason: "scan_crash".to_owned(),
                binary_hash: String::new(),
                vendor: String::new(),
                version: String::new(),
                architecture: String::new(),
                bitness: 0,
                orphan_hash: false,
                scan_cache_entry: false,
                scan_cache_reason: None,
                scan_cache_fingerprint: None,
            })
            .collect();
        let (page_start, _) = blocklist_page_range(BLOCKLIST_VISIBLE_ROWS, total);
        assert_eq!(
            rows[page_start].path,
            format!("/bin/Blocklisted{BLOCKLIST_VISIBLE_ROWS}.vst3")
        );
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = blocklist_footer(&Some(rows), last, total);
        assert!(
            last_footer.contains(&format!(
                "Showing blocklist entries {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn scan_paths_page_navigation_matrix() {
        let total = 2 * SCAN_PATH_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            scan_paths_page_range(0, total),
            (0, SCAN_PATH_VISIBLE_ROWS)
        );
        assert_eq!(
            scan_paths_next_page_start(0, total),
            Some(SCAN_PATH_VISIBLE_ROWS)
        );
        assert_eq!(scan_paths_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            scan_paths_page_range(SCAN_PATH_VISIBLE_ROWS + 2, total),
            (SCAN_PATH_VISIBLE_ROWS, 2 * SCAN_PATH_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * SCAN_PATH_VISIBLE_ROWS;
        assert_eq!(scan_paths_page_range(last, total), (last, total));
        assert_eq!(scan_paths_next_page_start(last, total), None);
        assert_eq!(
            scan_paths_previous_page_start(last, total),
            Some(SCAN_PATH_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(scan_paths_page_range(usize::MAX, total), (last, total));
        assert_eq!(scan_paths_page_range(total, total), (last, total));
        // A stale start one page past a shrink-to-one-page listing
        // (folders removed while a later page was painted) falls
        // back to the only page.
        assert_eq!(
            scan_paths_page_range(SCAN_PATH_VISIBLE_ROWS, SCAN_PATH_VISIBLE_ROWS),
            (0, SCAN_PATH_VISIBLE_ROWS)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(scan_paths_page_range(0, 0), (0, 0));
        assert_eq!(scan_paths_next_page_start(0, 0), None);
        assert_eq!(scan_paths_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(scan_paths_page_range(0, 3), (0, 3));
        assert_eq!(scan_paths_next_page_start(0, 3), None);
        assert_eq!(scan_paths_previous_page_start(0, 3), None);
        // The slot a REMOVE paints on page two is the page's first
        // global row: slot index plus painted page start, which is
        // the identity the closure captures at paint time.
        let rows: Vec<String> = (0..total).map(|index| format!("/scan-{index}")).collect();
        let (page_start, _) = scan_paths_page_range(SCAN_PATH_VISIBLE_ROWS, total);
        assert_eq!(rows[page_start], format!("/scan-{SCAN_PATH_VISIBLE_ROWS}"));
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = scan_paths_footer(
            &vec!["/a".to_owned(); total],
            last,
            total,
        );
        assert!(
            last_footer.contains(&format!(
                "Showing scan paths {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn rescan_report_surfaces_scan_failures_in_feedback() {
        // A diagnostic that lists failures names the first one.
        let report = format_rescan_report(
            "{\"ok\":true,\"plugin_count\":2,\"skipped_count\":1,\"plugins\":[],\
             \"scan_failures\":[{\"path\":\"/locked\",\"reason\":\"Permission denied\"}]}",
        );
        assert!(report.ok);
        assert_eq!(report.scan_failures.len(), 1);
        let feedback = report.feedback.expect("failures produce feedback");
        assert!(feedback.contains("Plugin rescan skipped 1"), "{feedback}");
        assert!(feedback.contains("1 scan failure"), "{feedback}");
        assert!(feedback.contains("/locked"), "{feedback}");
        assert!(feedback.contains("Permission denied"), "{feedback}");

        // Failures with no skipped candidates still surface.
        let only_failures = format_rescan_report(
            "{\"ok\":true,\"plugin_count\":2,\"skipped_count\":0,\"plugins\":[],\
             \"scan_failures\":[{\"path\":\"/locked\",\"reason\":\"Permission denied\"}]}",
        );
        let feedback = only_failures.feedback.expect("failures produce feedback");
        assert!(feedback.contains("/locked"), "{feedback}");
        assert_eq!(only_failures.skipped_count, 0);

        // The snapshot-merge path rebuilds the same feedback shape.
        let merged = rescan_feedback_text(
            1,
            &[ScanFailureRow {
                path: "/bin/Empty.vst3".to_owned(),
                reason: "unreadable or empty binary identity".to_owned(),
            }],
        )
        .expect("failures produce feedback");
        assert!(merged.contains("/bin/Empty.vst3"), "{merged}");
        assert!(
            merged.contains("unreadable or empty binary identity"),
            "{merged}"
        );
    }

    #[test]
    fn scan_path_editor_adds_and_removes_persisted_folders() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let config_dir = unique_temp_dir("scanpath-config");
                let target_dir = unique_temp_dir("scanpath-target");
                let target = target_dir.to_string_lossy().into_owned();
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);
                set_scan_path_draft(String::new());

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let _ = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();

                assert!(
                    harness.find_text_field("plugin scan folder path").is_some(),
                    "the scan-path editor field must paint"
                );
                assert!(harness
                    .type_text_in_field("plugin scan folder path", &target)
                    .unwrap());
                let add = harness
                    .find_button_by_action("plugin_manager.scan_path_add")
                    .expect("ADD button must paint beside the scan-path field");
                let _ = harness.click_button(add);

                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN SCAN PATH ADDED · {target}")
                );
                assert_eq!(
                    crate::ui_shared::preferences::load_plugin_scan_paths(),
                    vec![target.clone()],
                    "the added folder must persist in preferences"
                );

                let _ = harness.refresh();
                let remove = harness
                    .find_button_by_action("plugin_manager.scan_path_remove.0")
                    .expect("REMOVE must paint on the persisted folder row");
                let _ = harness.click_button(remove);
                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN SCAN PATH REMOVED · {target}")
                );
                assert!(
                    crate::ui_shared::preferences::load_plugin_scan_paths().is_empty(),
                    "REMOVE must persist the empty list"
                );

                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&config_dir);
                let _ = std::fs::remove_dir_all(&target_dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the scan folder past the first page and the
    /// REMOVE on that page targets the row painted beside it: NEXT
    /// moves the slot window, PREVIOUS returns it, NEXT again paints
    /// the overflow folder in slot 0 (action_id stays slot-based),
    /// and clicking that slot's REMOVE removes exactly that folder —
    /// a closure that recomputed its target from the slot index at
    /// press time, or kept the first page's captured row, would have
    /// removed the first folder instead. The paging row paints on
    /// every page (stable node census).
    #[test]
    fn scan_paths_paging_reaches_overflow_and_remove_targets_painted_row() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let directory = unique_temp_dir("scanpath-paging");
                let seeded: Vec<String> = (0..SCAN_PATH_VISIBLE_ROWS + 1)
                    .map(|index| {
                        let folder = directory.join(format!("folder-{index}"));
                        std::fs::create_dir_all(&folder).expect("scan folder fixture must create");
                        folder.to_string_lossy().into_owned()
                    })
                    .collect();
                let config_dir = unique_temp_dir("scanpath-paging-config");
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);
                set_scan_path_page_start(0);
                crate::ui_shared::preferences::store_plugin_scan_paths(&seeded)
                    .expect("seeded scan paths must store");
                assert_eq!(
                    crate::ui_shared::preferences::load_plugin_scan_paths(),
                    seeded,
                    "the seeded folders must persist in listed order"
                );

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let _ = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                assert_eq!(scan_path_page_start(), 0, "paging starts on the first page");

                let next = harness
                    .find_button_by_action("plugin_manager.scan_paths_next")
                    .expect("NEXT PATHS must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    scan_path_page_start(),
                    SCAN_PATH_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.scan_paths_previous")
                    .expect("PREVIOUS PATHS must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    scan_path_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                let next = harness
                    .find_button_by_action("plugin_manager.scan_paths_next")
                    .expect("NEXT PATHS must still paint on the first page (stable census)");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land again (bounds={bounds:?})"
                );
                assert_eq!(scan_path_page_start(), SCAN_PATH_VISIBLE_ROWS);

                // Slot 0 now paints the overflow folder. Its REMOVE
                // keeps the slot-based action_id, but the closure
                // captured that painted row's path at paint time.
                let _ = harness.refresh();
                let remove = harness
                    .find_button_by_action("plugin_manager.scan_path_remove.0")
                    .expect("REMOVE must paint in slot 0 on the second page");
                let bounds = harness.button_bounds(remove);
                assert!(
                    matches!(harness.click_button(remove), Ok(true)),
                    "REMOVE click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    format!(
                        "PLUGIN SCAN PATH REMOVED · {}",
                        seeded[SCAN_PATH_VISIBLE_ROWS]
                    ),
                    "REMOVE must name the folder painted beside it on page two"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    crate::ui_shared::preferences::load_plugin_scan_paths(),
                    seeded[..SCAN_PATH_VISIBLE_ROWS].to_vec(),
                    "only the painted overflow folder is removed; the first page stays intact"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.scan_paths_next")
                        .is_some(),
                    "NEXT PATHS must still paint after the removal (stable census)"
                );
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.scan_paths_previous")
                        .is_some(),
                    "PREVIOUS PATHS must still paint after the removal (stable census)"
                );

                set_scan_path_page_start(0);
                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&config_dir);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn rescan_button_invokes_the_catalog_scan_and_reports_counts() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let directory = unique_temp_dir("rescan");
                std::fs::write(
                    directory.join("RescanFake.vst3"),
                    b"hirari fake plugin bytes for the rescan test\n",
                )
                .expect("fake plugin must write");
                std::fs::write(directory.join("RescanEmpty.vst3"), b"")
                    .expect("empty fixture must write");
                let config_dir = unique_temp_dir("rescan-config");
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let _ = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();

                let rescan = harness
                    .find_button_by_action("plugin_manager.rescan")
                    .expect("RESCAN button must paint in the manager card");
                let _ = harness.click_button(rescan);

                let status = harness.app().status.get();
                assert!(
                    status.starts_with("PLUGINS RESCANNED · ") && status.ends_with(" found"),
                    "RESCAN must name the found count: {status}"
                );
                assert!(
                    !status.ends_with("· 0 found"),
                    "the fixture plugin must be found: {status}"
                );
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|message| message.contains("skipped")),
                    "the empty fixture bundle must surface as skipped: {feedback:?}"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&directory);
                let _ = std::fs::remove_dir_all(&config_dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn rescan_feedback_names_the_empty_fixture_as_a_scan_failure() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let directory = unique_temp_dir("rescan-failure");
                std::fs::write(directory.join("FailureEmpty.vst3"), b"")
                    .expect("empty fixture must write");
                let config_dir = unique_temp_dir("rescan-failure-config");
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();

                // The effective-roots + failure listings paint from
                // the registry snapshot after the paint-time catalog
                // scan recorded the empty fixture as a failure.
                let snapshot = core.registry_snapshot_json();
                let failures = parse_scan_failures(&snapshot).expect("snapshot parses");
                assert!(
                    failures
                        .iter()
                        .any(|failure| failure.path.ends_with("FailureEmpty.vst3")),
                    "the empty fixture must list as a scan failure: {failures:?}"
                );
                let roots = parse_effective_scan_roots(&snapshot).expect("snapshot parses");
                assert!(
                    roots.iter().any(
                        |root| root.source == "env" && root.path == directory.to_string_lossy()
                    ),
                    "the env root must list with its source: {roots:?}"
                );

                let rescan = harness
                    .find_button_by_action("plugin_manager.rescan")
                    .expect("RESCAN button must paint in the manager card");
                let _ = harness.click_button(rescan);

                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|message| message.contains("scan failure")
                            && message.contains("FailureEmpty.vst3")),
                    "RESCAN feedback must name the failure: {feedback:?}"
                );

                // The new fixed sections paint and survive a refresh
                // (stable node census).
                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.rescan")
                        .is_some(),
                    "the card must still paint after the failure refresh"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&directory);
                let _ = std::fs::remove_dir_all(&config_dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the scan failure past the first page: NEXT
    /// moves the slot window, PREVIOUS returns it, and the paging
    /// row paints on both pages (stable node census). The listing
    /// is view-only captions with no per-row action, so a page turn
    /// has no row target to retarget.
    #[test]
    fn scan_failures_paging_reaches_failures_beyond_the_first_page() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let directory = unique_temp_dir("scan-failure-paging");
                for index in 0..SCAN_FAILURE_VISIBLE_ROWS + 1 {
                    std::fs::write(
                        directory.join(format!("PagingEmpty{index}.vst3")),
                        b"",
                    )
                    .expect("empty fixture must write");
                }
                let config_dir = unique_temp_dir("scan-failure-paging-config");
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);
                set_scan_failure_page_start(0);

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();

                // The paint-time catalog scan records every empty
                // candidate as a failure (the rescan-failure
                // precedent above), so the listing overflows one
                // page and NEXT is enabled.
                let failures =
                    parse_scan_failures(&core.registry_snapshot_json()).expect("snapshot parses");
                assert!(
                    failures.len() > SCAN_FAILURE_VISIBLE_ROWS,
                    "empty fixtures must overflow one page: {failures:?}"
                );
                assert_eq!(scan_failure_page_start(), 0, "paging starts on the first page");

                let next = harness
                    .find_button_by_action("plugin_manager.scan_failures_next")
                    .expect("NEXT FAILURES must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    scan_failure_page_start(),
                    SCAN_FAILURE_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.scan_failures_previous")
                    .expect("PREVIOUS FAILURES must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    scan_failure_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.scan_failures_next")
                        .is_some(),
                    "NEXT FAILURES must still paint on the first page (stable census)"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&directory);
                let _ = std::fs::remove_dir_all(&config_dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the changed plugin past the first page: NEXT
    /// moves the slot window, PREVIOUS returns it, and the paging
    /// row paints on both pages (stable node census). The listing
    /// is view-only informational captions with no per-row action,
    /// selection, or closure capturing a track/slot or path, so a
    /// page turn has no row target to retarget — only the rendered
    /// rows swap to the current page. Seeding needs a real
    /// admittable binary (a changed entry is a stored hash that no
    /// longer matches the binary at the stored path), so the test
    /// gates on the sandbox fixture + worker like the core
    /// changed-hash test and skips when either is absent.
    #[test]
    fn changed_plugins_paging_reaches_entries_beyond_the_first_page() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                if !ensure_plugin_worker_env() {
                    eprintln!(
                        "plugin manager changed-paging test skipped: no \
                         hirari-plugin-host-worker (build it via \
                         scripts/build_plugin_worker.sh or set \
                         HIRARI_PLUGIN_HOST_BIN)"
                    );
                    return;
                }
                let Some(fixture_path) = std::env::var_os("HIRARI_CLAP_FIXTURE")
                    .or_else(|| std::env::var_os("HIRARI_VST3_FIXTURE"))
                    .map(|path| std::path::PathBuf::from(path))
                    .filter(|path| path.is_file())
                else {
                    eprintln!(
                        "plugin manager changed-paging test skipped: no \
                         HIRARI_CLAP_FIXTURE/HIRARI_VST3_FIXTURE"
                    );
                    return;
                };
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("changed-paging");
                let path = directory.join("candidate.hirari");
                let path_text = path.to_string_lossy().into_owned();
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let fixture_parent = fixture_path
                    .parent()
                    .map(|parent| parent.to_string_lossy().into_owned())
                    .unwrap_or_default();
                std::env::set_var("HIRARI_PLUGIN_PATHS", &fixture_parent);
                set_changed_plugin_page_start(0);

                let audio = core.add_audio_track();
                assert_ne!(audio, 0);
                assert!(core.set_track_name(audio, "Plugin Manager Changed Track"));
                let fixture_string = fixture_path.to_string_lossy().into_owned();
                if !core.add_sandboxed_plugin(audio, &fixture_string) {
                    eprintln!(
                        "plugin manager changed-paging test skipped: \
                         fixture not admittable in this environment"
                    );
                    restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                    let _ = std::fs::remove_dir_all(&directory);
                    return;
                }
                let is_minimal_gain_clap = fixture_path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("clap"));
                if is_minimal_gain_clap {
                    let _ = core.set_plugin_parameter(audio, 0, 401, 0.75);
                }
                let captured_state = core.sandbox_plugin_state(audio, 0);
                let tampered_hash = "00".repeat(32);
                // Identical sandbox paths collapse into one loaded slot,
                // so seed each slot from its own copy of the fixture
                // binary (same content, hence the same current hash).
                fn copy_fixture(source: &std::path::Path, dest: &std::path::Path) {
                    if source.is_dir() {
                        std::fs::create_dir_all(dest).unwrap();
                        for entry in std::fs::read_dir(source).unwrap() {
                            let entry = entry.unwrap();
                            copy_fixture(&entry.path(), &dest.join(entry.file_name()));
                        }
                    } else {
                        std::fs::copy(source, dest).unwrap();
                    }
                }
                let slot_paths: Vec<String> = (0..CHANGED_VISIBLE_ROWS + 1)
                    .map(|index| {
                        let stem = fixture_path
                            .file_stem()
                            .map(|stem| stem.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "fixture".to_owned());
                        let extension = fixture_path
                            .extension()
                            .map(|ext| ext.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let copy_name = if extension.is_empty() {
                            format!("{stem}-{index}")
                        } else {
                            format!("{stem}-{index}.{extension}")
                        };
                        let copy_path = directory.join(copy_name);
                        copy_fixture(&fixture_path, &copy_path);
                        copy_path.to_string_lossy().into_owned()
                    })
                    .collect();
                // The copies must be inside a scanned root for the
                // loader to rate them changed instead of missing.
                let scan_roots = std::env::join_paths([
                    directory.as_path(),
                    std::path::Path::new(&fixture_parent),
                ])
                .unwrap_or_default();
                std::env::set_var("HIRARI_PLUGIN_PATHS", scan_roots);
                let specs: Vec<MissingSlotSpec> = (0..CHANGED_VISIBLE_ROWS + 1)
                    .map(|index| MissingSlotSpec {
                        path: slot_paths[index].clone(),
                        plugin_id: "gain".to_owned(),
                        binary_hash: tampered_hash.clone(),
                        state_blob: captured_state.clone(),
                        gui_state: Vec::new(),
                        parameter_values: if is_minimal_gain_clap {
                            vec![0.75]
                        } else {
                            Vec::new()
                        },
                        bypassed: false,
                    })
                    .collect();
                let document = document_with_sandbox_slots(&core, audio, specs);
                document
                    .save_atomic(&path_text)
                    .expect("the changed-slot document must save");
                core.load_project_v2(&path_text)
                    .expect("a changed binary must not block the load");

                // Every tampered slot lists as changed, so the
                // listing overflows one page and NEXT is enabled.
                let changed = parse_changed_plugins(&core.changed_plugins_json())
                    .expect("changed diagnostic parses");
                assert!(
                    changed.len() > CHANGED_VISIBLE_ROWS,
                    "tampered slots must overflow one page: {changed:?}"
                );
                assert!(
                    changed
                        .iter()
                        .all(|entry| entry.stored_hash == tampered_hash),
                    "every seeded slot must list with the stored hash: {changed:?}"
                );

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                assert_eq!(
                    changed_plugin_page_start(),
                    0,
                    "paging starts on the first page"
                );

                let next = harness
                    .find_button_by_action("plugin_manager.changed_plugins_next")
                    .expect("NEXT CHANGED must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    changed_plugin_page_start(),
                    CHANGED_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.changed_plugins_previous")
                    .expect("PREVIOUS CHANGED must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    changed_plugin_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.changed_plugins_next")
                        .is_some(),
                    "NEXT CHANGED must still paint on the first page (stable census)"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
