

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
    let start = (page_start / EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS * EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS)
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
    let start = (page_start / CHANGED_VISIBLE_ROWS * CHANGED_VISIBLE_ROWS).min(last_start);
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
    let start = (page_start / QUARANTINE_VISIBLE_ROWS * QUARANTINE_VISIBLE_ROWS).min(last_start);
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
    let start = (page_start / MISSING_VISIBLE_ROWS * MISSING_VISIBLE_ROWS).min(last_start);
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
    let start = (page_start / SCAN_PATH_VISIBLE_ROWS * SCAN_PATH_VISIBLE_ROWS).min(last_start);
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
