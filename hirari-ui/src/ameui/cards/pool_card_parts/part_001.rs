use crate::ameui::*;

/// One audio clip's reference to its source file, as the core media-pool
/// diagnostic (`media_pool_diagnostic_json`) reports it. The arrange
/// mirror's `ArrangeClip` carries no source path (the layout parser
/// drops the region `path`), so the pool card reads this core snapshot
/// at paint instead — the same re-read-at-paint pattern as the history
/// card and the MIDI-learn bindings.
#[derive(Clone, Debug, PartialEq)]
struct PoolClipRef {
    path: String,
    track_id: u32,
    track_name: String,
    clip_id: i32,
    exists: bool,
}

/// The parsed core snapshot: per-clip source references plus the
/// project-folder audio listing the orphan scan subtracts from.
#[derive(Clone, Debug, Default, PartialEq)]
struct PoolSnapshot {
    clips: Vec<PoolClipRef>,
    project_files: Vec<String>,
    project_dir: String,
}

/// Parses `HirariCore::media_pool_diagnostic_json`. `None` is the
/// engine-unavailable / malformed response, kept distinct from an
/// empty (but readable) pool.
fn parse_media_pool(json: &str) -> Option<PoolSnapshot> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let clips = value
        .get("clips")
        .and_then(serde_json::Value::as_array)?
        .iter()
        .filter_map(|clip| {
            Some(PoolClipRef {
                path: clip.get("path")?.as_str()?.to_owned(),
                track_id: u32::try_from(clip.get("track_id")?.as_u64()?).ok()?,
                track_name: clip
                    .get("track_name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                clip_id: i32::try_from(clip.get("clip_id")?.as_i64()?).ok()?,
                exists: clip
                    .get("exists")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect();
    let project_files = value
        .get("project_files")
        .and_then(serde_json::Value::as_array)
        .map(|files| {
            files
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some(PoolSnapshot {
        clips,
        project_files,
        project_dir: value
            .get("project_dir")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

/// The parsed core collect result (`collect_media_diagnostic_json`):
/// how many referenced files were copied into `Media/` by this run,
/// how many were already collected there, and how many referenced
/// files are missing (kept referenced, listed on the feedback line).
#[derive(Clone, Debug, PartialEq)]
struct CollectMediaOutcome {
    copied: usize,
    already_collected: usize,
    missing_count: usize,
    missing: Vec<String>,
    referenced: usize,
    saved: bool,
}

/// Parses `HirariCore::collect_media_diagnostic_json`. `None` is the
/// refused/failed response (see [`collect_media_error`]).
fn parse_collect_media(json: &str) -> Option<CollectMediaOutcome> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    Some(CollectMediaOutcome {
        copied: value.get("copied")?.as_u64()? as usize,
        already_collected: value.get("already_collected")?.as_u64()? as usize,
        missing_count: value.get("missing_count")?.as_u64()? as usize,
        missing: value
            .get("missing")
            .and_then(serde_json::Value::as_array)
            .map(|paths| {
                paths
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        referenced: value.get("referenced")?.as_u64()? as usize,
        saved: value.get("saved")?.as_bool()?,
    })
}

/// The one-line failure text for a refused collect response.
fn collect_media_error(json: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    value
        .get("message")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .filter(|message| !message.is_empty())
        .or_else(|| {
            value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .map(|code| format!("collect refused ({code})"))
        })
        .unwrap_or_else(|| "the core collect was refused".to_owned())
}

/// Short status-bar line for a finished collect.
fn collect_media_status_line(outcome: &CollectMediaOutcome) -> String {
    format!(
        "COLLECT MEDIA · {} COPIED · {} MISSING",
        outcome.copied, outcome.missing_count
    )
}

/// Feedback-line text for a finished collect, naming the missing files
/// (they stay referenced; nothing is fabricated for them).
fn collect_media_feedback(outcome: &CollectMediaOutcome) -> String {
    let mut feedback = format!(
        "Collected media: {} copied, {} already in Media/, {} missing ({} referenced).",
        outcome.copied, outcome.already_collected, outcome.missing_count, outcome.referenced
    );
    if !outcome.missing.is_empty() {
        let shown: Vec<String> = outcome
            .missing
            .iter()
            .take(3)
            .map(|path| pool_display_name(path))
            .collect();
        feedback.push_str(&format!(" Missing: {}.", shown.join(", ")));
    }
    feedback
}

/// Resolves a clip's stored path against the project folder (relative
/// stored paths are saved-project relative) and lexically normalizes
/// separators and `.`/`..` segments so the used set and the folder
/// listing compare equal. No filesystem access: missing files have no
/// canonical form to compare anyway.
fn resolve_pool_path(stored: &str, project_dir: &str) -> String {
    let joined = if stored.starts_with(['/', '\\'])
        || stored
            .get(1..3)
            .is_some_and(|drive| drive.starts_with(':') && stored.len() > 2)
    {
        stored.to_owned()
    } else if project_dir.is_empty() {
        stored.to_owned()
    } else {
        format!("{}/{}", project_dir.trim_end_matches(['/', '\\']), stored)
    };
    normalize_pool_path(&joined)
}

fn normalize_pool_path(path: &str) -> String {
    let absolute = path.starts_with(['/', '\\']);
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                if matches!(parts.last(), Some(last) if *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            _ => parts.push(part),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// One distinct source file in the pool: every clip using it, by count.
#[derive(Clone, Debug, PartialEq)]
struct PoolRow {
    path: String,
    uses: usize,
    track_names: Vec<String>,
    missing: bool,
    first_track_id: u32,
    first_clip_id: i32,
}

/// Groups clip references by distinct source path (use count, owning
/// track names, missing flag from the core existence check) and
/// derives the orphan set: project-folder files no clip references.
/// Rows sort by path so the listing is stable between paints; orphan
/// paths keep their folder-listing (sorted) order. Pure, so the
/// aggregation is testable from fabricated clips and a temp folder.
fn aggregate_media_pool(
    clips: &[PoolClipRef],
    project_files: &[String],
    project_dir: &str,
) -> (Vec<PoolRow>, Vec<String>) {
    let mut rows: Vec<PoolRow> = Vec::new();
    for clip in clips {
        if clip.path.trim().is_empty() {
            continue;
        }
        match rows.iter_mut().find(|row| row.path == clip.path) {
            Some(row) => {
                row.uses += 1;
                if !row.track_names.contains(&clip.track_name) {
                    row.track_names.push(clip.track_name.clone());
                }
                row.missing &= clip.exists;
            }
            None => rows.push(PoolRow {
                path: clip.path.clone(),
                uses: 1,
                track_names: vec![clip.track_name.clone()],
                missing: !clip.exists,
                first_track_id: clip.track_id,
                first_clip_id: clip.clip_id,
            }),
        }
    }
    rows.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));

    let used: std::collections::HashSet<String> = clips
        .iter()
        .filter(|clip| !clip.path.trim().is_empty())
        .map(|clip| resolve_pool_path(&clip.path, project_dir))
        .collect();
    let mut orphans: Vec<String> = Vec::new();
    for file in project_files {
        let resolved = resolve_pool_path(file, project_dir);
        if !used.contains(&resolved) && !orphans.contains(file) {
            orphans.push(file.clone());
        }
    }
    (rows, orphans)
}

/// Basename of a stored path with the directory elided, mirroring the
/// browser-row labels (`elide_browser_label` in `view.rs`, whose
/// budget truncation this mirrors locally).
fn pool_display_name(path: &str) -> String {
    let file_name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    elide_pool_label(file_name, 36)
}

fn elide_pool_label(label: &str, max_chars: usize) -> String {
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

/// How long a parsed pool snapshot may serve paints before the core
/// diagnostic re-reads. The diagnostic walks the project folder, so
/// re-running it per paint is wasteful; the layout revision in the
/// cache key invalidates sooner when clips change, and the TTL bounds
/// how stale an externally deleted/added file's badge can be — the
/// same trade as the plugin-favorite catalog cache.
const MEDIA_POOL_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5);

thread_local! {
    static MEDIA_POOL_CACHE: std::cell::RefCell<
        Option<(usize, String, u64, std::time::Instant, PoolSnapshot)>,
    > = std::cell::RefCell::new(None);
}

/// The pool snapshot for one paint: core diagnostic re-reads are
/// cached behind [`MEDIA_POOL_CACHE_TTL`] keyed by (core identity,
/// project folder, layout revision), the plugin-strip catalog idiom.
/// A stale key (new project, edited arrangement) never serves.
fn cached_media_pool(core: &HirariCore, project_dir: &str) -> Option<PoolSnapshot> {
    let key = core as *const HirariCore as usize;
    let revision = core.project_layout_revision();
    MEDIA_POOL_CACHE.with(|slot| {
        let now = std::time::Instant::now();
        let mut slot = slot.borrow_mut();
        let fresh = matches!(&*slot, Some((k, dir, rev, at, _))
            if *k == key && dir == project_dir && *rev == revision
                && now.duration_since(*at) < MEDIA_POOL_CACHE_TTL);
        if !fresh {
            let parsed = parse_media_pool(&core.media_pool_diagnostic_json(project_dir));
            *slot = parsed.map(|snapshot| (key, project_dir.to_owned(), revision, now, snapshot));
        }
        slot.as_ref().map(|(_, _, _, _, snapshot)| snapshot.clone())
    })
}

/// Pool rows the card always paints, whether or not that many files
/// exist yet. Fixed like the history card's slots: pool and orphan
/// counts change as clips/files change, and inserting layout nodes
/// mid-rebuild is what the retained-layout harness cannot absorb —
/// with fixed slots a new file only changes slot contents. The slots
/// paint one page at a time (see [`pool_page_range`]); files past the
/// current page stay reachable through the PREVIOUS FILES / NEXT
/// FILES buttons instead of being cut off below the first page.
const POOL_VISIBLE_ROWS: usize = 12;

/// Fixed orphan slots, for the same fixed-census reason. Orphans past
/// the current page stay reachable through the PREVIOUS ORPHANS /
/// NEXT ORPHANS buttons.
const ORPHAN_VISIBLE_ROWS: usize = 6;

/// The page the fixed slots paint: `[start, end)` global indexes into
/// one listing, at most one page long. An unaligned or stale
/// `page_start` aligns down and clamps to the last page, so a stored
/// page can never point past the end of the listing. Generic over
/// `page_size` because the file and orphan listings page at their
/// own slot counts.
fn pool_page_range(page_start: usize, total: usize, page_size: usize) -> (usize, usize) {
    if total == 0 || page_size == 0 {
        return (0, 0);
    }
    let last_start = (total - 1) / page_size * page_size;
    let start = (page_start / page_size * page_size).min(last_start);
    (start, (start + page_size).min(total))
}

/// Page start for a NEXT button: the page after the current one in
/// listed order, or `None` when already on the last page (the button
/// stays disabled).
fn pool_next_page_start(page_start: usize, total: usize, page_size: usize) -> Option<usize> {
    if page_size == 0 {
        return None;
    }
    let (start, _) = pool_page_range(page_start, total, page_size);
    let next = start + page_size;
    (next < total).then_some(next)
}

/// Page start for a PREVIOUS button: the page before the current one,
/// or `None` when already on the first page (disabled then).
fn pool_previous_page_start(page_start: usize, total: usize, page_size: usize) -> Option<usize> {
    if page_size == 0 {
        return None;
    }
    let (start, _) = pool_page_range(page_start, total, page_size);
    (start > 0).then(|| start - page_size)
}

/// The footer's file-listing segment for the page being painted.
/// Empty when the whole listing fits on one page, preserving the
/// non-overflow footer exactly.
fn pool_files_caption(page_start: usize, page_end: usize, total: usize) -> String {
    if total > POOL_VISIBLE_ROWS {
        format!(
            "Showing files {}–{} of {total} · ",
            page_start + 1,
            page_end
        )
    } else {
        String::new()
    }
}

/// The footer's orphan-listing segment for the page being painted.
fn pool_orphans_caption(page_start: usize, page_end: usize, total: usize) -> String {
    if total > ORPHAN_VISIBLE_ROWS {
        format!(
            "Showing orphans {}–{} of {total} · ",
            page_start + 1,
            page_end
        )
    } else {
        String::new()
    }
}

/// The card footer: page-range segments for whichever listings
/// overflow their slots, then the standing hint.
fn pool_footer_text(
    has_snapshot: bool,
    has_project: bool,
    rows_len: usize,
    file_page_start: usize,
    file_page_end: usize,
    orphans_len: usize,
    orphan_page_start: usize,
    orphan_page_end: usize,
) -> String {
    if !has_snapshot {
        "Media pool unavailable — engine not ready.".to_owned()
    } else if !has_project {
        "Open a project to scan its folder for orphans.".to_owned()
    } else {
        let mut footer = pool_files_caption(file_page_start, file_page_end, rows_len);
        footer.push_str(&pool_orphans_caption(
            orphan_page_start,
            orphan_page_end,
            orphans_len,
        ));
        footer.push_str("Click a file to select its first clip.");
        footer
    }
}

// First index of the page each listing's fixed slots paint. Like the
// track-presets card, this card has no app-owned state slot for them,
// so the pages live in a thread-local side table and survive view
// rebuilds; the navigation buttons move them by one page.
// [`pool_page_range`] clamps a stale start (files removed elsewhere)
// to the last page. Paging is view-only: it never changes the clip
// selection made from a row.
thread_local! {
    static POOL_FILE_PAGE_START: std::cell::RefCell<usize> = std::cell::RefCell::new(0);
    static POOL_ORPHAN_PAGE_START: std::cell::RefCell<usize> = std::cell::RefCell::new(0);
}

fn pool_file_page_start() -> usize {
    POOL_FILE_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_pool_file_page_start(page_start: usize) {
    POOL_FILE_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

fn pool_orphan_page_start() -> usize {
    POOL_ORPHAN_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_pool_orphan_page_start(page_start: usize) {
    POOL_ORPHAN_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

/// Fixed slot height, identical for entry and pad slots.
const POOL_ROW_HEIGHT: u32 = 36;
