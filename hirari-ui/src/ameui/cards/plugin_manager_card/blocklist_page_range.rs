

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
    let start = (page_start / BLOCKLIST_VISIBLE_ROWS * BLOCKLIST_VISIBLE_ROWS).min(last_start);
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
const PLUGIN_MANAGER_ROW_HEIGHT: u32 = 36;include!("plugin_manager_card_view.rs");


#[cfg(test)]
mod tests {
    include!("parse_missing_plugins_reads_stored_identity_and_rejects_unavailable.rs");
    include!("relink_with_no_catalog_match_is_refused_and_the_row_stays.rs");
    include!("blocklist_paging_reaches_overflow_and_clear_targets_painted_row.rs");
    include!("parse_effective_roots_and_scan_failures_read_the_snapshot_listings.rs");
    include!("scan_path_editor_adds_and_removes_persisted_folders.rs");
}
