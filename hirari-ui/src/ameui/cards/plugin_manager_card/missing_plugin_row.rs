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
