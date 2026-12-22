//! View cards for the AmeUI shell.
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

impl HirariAmeApp {
    pub(crate) fn media_pool_card_view(&self) -> View {
        // MEDIA POOL card (PROJECT page): used/missing visibility for
        // the project's audio files plus the orphan scan. The snapshot
        // is re-read from the core diagnostic at paint (behind the TTL
        // cache above), exactly like the history card's undo-history
        // read — the clip mirror carries no source path, and no poll
        // cell in `mod.rs` is needed. Clicking a pool row selects the
        // file's first clip (the find-source gesture); clicking an
        // orphan only reveals its path on the feedback line — there is
        // deliberately no delete action.
        let project_dir = self
            .project_path
            .borrow()
            .as_deref()
            .map(|path| {
                std::path::Path::new(path)
                    .parent()
                    .map(|parent| parent.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let has_project = self
            .project_path
            .borrow()
            .as_deref()
            .is_some_and(|path| !path.trim().is_empty());
        let snapshot = self
            .core
            .as_ref()
            .and_then(|core| cached_media_pool(core, &project_dir));
        let (rows, orphans) = match &snapshot {
            Some(snapshot) => aggregate_media_pool(
                &snapshot.clips,
                &snapshot.project_files,
                &snapshot.project_dir,
            ),
            None => (Vec::new(), Vec::new()),
        };
        let total_uses: usize = rows.iter().map(|row| row.uses).sum();
        let missing_count = rows.iter().filter(|row| row.missing).count();

        let mut views: Vec<View> = Vec::new();
        views.push(View::HStack(vec![
            icon("audio"),
            View::Text(format!(
                "MEDIA POOL · {} FILE(S) · {} CLIP(S)",
                rows.len(),
                total_uses
            )),
            View::Caption(if missing_count > 0 {
                format!("{missing_count} MISSING")
            } else {
                String::new()
            }),
        ]));
        let selected_clip = self.selected_clip.clone();
        let piano_track = self.piano_track.clone();
        let status = self.status.clone();
        let (file_page_start, file_page_end) =
            pool_page_range(pool_file_page_start(), rows.len(), POOL_VISIBLE_ROWS);
        for slot in 0..POOL_VISIBLE_ROWS {
            match rows.get(file_page_start + slot) {
                Some(row) => {
                    let is_selected =
                        self.selected_clip.get() == Some((row.first_track_id, row.first_clip_id));
                    let label = format!(
                        "{} · ×{} · {}",
                        pool_display_name(&row.path),
                        row.uses,
                        row.track_names.join(", ")
                    );
                    let select_clip = selected_clip.clone();
                    let select_track = piano_track.clone();
                    let select_status = status.clone();
                    let track_id = row.first_track_id;
                    let clip_id = row.first_clip_id;
                    let full_path = row.path.clone();
                    let button = ButtonView::new(label.clone())
                        .action_id(format!("pool.select.{track_id}.{clip_id}"))
                        .tooltip(format!("Select first clip using {}", full_path))
                        .on_press(move |_| {
                            select_track.set(track_id);
                            select_clip.set(Some((track_id, clip_id)));
                            select_status
                                .set(format!("MEDIA POOL · {}", pool_display_name(&full_path)));
                        });
                    let button: View = if is_selected {
                        button.primary().into()
                    } else {
                        button.secondary().into()
                    };
                    views.push(
                        View::HStack(vec![
                            button,
                            View::Caption(if row.missing {
                                "MISSING".to_owned()
                            } else {
                                String::new()
                            }),
                        ])
                        .frame(None, Some(POOL_ROW_HEIGHT)),
                    );
                }
                None => {
                    views.push(
                        View::HStack(vec![
                            View::from(ButtonView::new("").ghost().disabled(true))
                                .with_accessibility_name("Empty pool slot"),
                            View::Caption(String::new()),
                        ])
                        .frame(None, Some(POOL_ROW_HEIGHT)),
                    );
                }
            }
        }
        // Page navigation over the fixed file slots. The row always
        // paints (each button disabled at its end of the listing), so
        // paging changes only slot contents, never the node census.
        let file_page_tooltip = if rows.is_empty() {
            "No files in the media pool".to_owned()
        } else {
            format!(
                "Showing files {}–{} of {} (sorted by path)",
                file_page_start + 1,
                file_page_end,
                rows.len()
            )
        };
        let previous_file_target =
            pool_previous_page_start(file_page_start, rows.len(), POOL_VISIBLE_ROWS);
        let previous_file_button = ButtonView::new("PREVIOUS FILES")
            .small()
            .secondary()
            .action_id("pool.files_previous")
            .tooltip(file_page_tooltip.clone())
            .disabled(previous_file_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_file_target {
                    set_pool_file_page_start(target);
                }
            });
        let next_file_target = pool_next_page_start(file_page_start, rows.len(), POOL_VISIBLE_ROWS);
        let next_file_button = ButtonView::new("NEXT FILES")
            .small()
            .secondary()
            .action_id("pool.files_next")
            .tooltip(file_page_tooltip)
            .disabled(next_file_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_file_target {
                    set_pool_file_page_start(target);
                }
            });
        views.push(View::HStack(vec![
            previous_file_button.into(),
            next_file_button.into(),
        ]));

        views.push(View::Text(format!("ORPHANS · {}", orphans.len())));
        let feedback = self.transport_feedback.clone();
        let (orphan_page_start, orphan_page_end) =
            pool_page_range(pool_orphan_page_start(), orphans.len(), ORPHAN_VISIBLE_ROWS);
        for slot in 0..ORPHAN_VISIBLE_ROWS {
            match orphans.get(orphan_page_start + slot) {
                Some(path) => {
                    let reveal_feedback = feedback.clone();
                    let reveal_path = path.clone();
                    let button = ButtonView::new(pool_display_name(path))
                        .action_id(format!("pool.orphan.{slot}"))
                        .tooltip(format!("Show path of unused file {path}"))
                        .secondary()
                        .on_press(move |_| {
                            reveal_feedback.set(Some(format!(
                                "Orphan file (not used by any clip): {reveal_path}"
                            )));
                        });
                    views.push(
                        View::HStack(vec![button.into(), View::Caption("ORPHAN".to_owned())])
                            .frame(None, Some(POOL_ROW_HEIGHT)),
                    );
                }
                None => {
                    views.push(
                        View::HStack(vec![
                            View::from(ButtonView::new("").ghost().disabled(true))
                                .with_accessibility_name("Empty orphan slot"),
                            View::Caption(String::new()),
                        ])
                        .frame(None, Some(POOL_ROW_HEIGHT)),
                    );
                }
            }
        }
        // Page navigation over the fixed orphan slots, painted like
        // the file navigation above.
        let orphan_page_tooltip = if orphans.is_empty() {
            "No orphan files".to_owned()
        } else {
            format!(
                "Showing orphans {}–{} of {} (in listed order)",
                orphan_page_start + 1,
                orphan_page_end,
                orphans.len()
            )
        };
        let previous_orphan_target =
            pool_previous_page_start(orphan_page_start, orphans.len(), ORPHAN_VISIBLE_ROWS);
        let previous_orphan_button = ButtonView::new("PREVIOUS ORPHANS")
            .small()
            .secondary()
            .action_id("pool.orphans_previous")
            .tooltip(orphan_page_tooltip.clone())
            .disabled(previous_orphan_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_orphan_target {
                    set_pool_orphan_page_start(target);
                }
            });
        let next_orphan_target =
            pool_next_page_start(orphan_page_start, orphans.len(), ORPHAN_VISIBLE_ROWS);
        let next_orphan_button = ButtonView::new("NEXT ORPHANS")
            .small()
            .secondary()
            .action_id("pool.orphans_next")
            .tooltip(orphan_page_tooltip)
            .disabled(next_orphan_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_orphan_target {
                    set_pool_orphan_page_start(target);
                }
            });
        views.push(View::HStack(vec![
            previous_orphan_button.into(),
            next_orphan_button.into(),
        ]));

        // COLLECT MEDIA: copies every referenced existing file into
        // the project folder's Media/ directory and saves the project
        // with Media/ relative paths (core `collect_media_diagnostic_json`
        // owns the copy/verify/rewrite transaction; missing files stay
        // referenced and are named on the feedback line). The saved
        // file is reloaded only when the session is clean and nothing
        // is missing, so unsaved edits are never silently discarded
        // and a project with missing media keeps its live session.
        let collect_core = self.core.clone();
        let collect_project_path = self.project_path.borrow().clone();
        let collect_feedback = self.transport_feedback.clone();
        let collect_status = self.status.clone();
        let collect_baseline = self.dirty_baseline.clone();
        let collect_tracks = self.tracks.clone();
        let collect_selected_clip = self.selected_clip.clone();
        let can_collect = has_project && snapshot.is_some() && self.core.is_some();
        let collect_button = ButtonView::new("COLLECT MEDIA")
            .action_id("pool.collect_media")
            .tooltip(
                "Copy referenced media into the project Media folder and save \
                 the project with Media/ relative paths",
            )
            .secondary()
            .disabled(!can_collect)
            .on_press(move |_| {
                let (Some(core), Some(project_path)) =
                    (&collect_core, collect_project_path.as_deref())
                else {
                    collect_feedback.set(Some(
                        "COLLECT MEDIA unavailable — open a project first.".to_owned(),
                    ));
                    return;
                };
                if project_path.trim().is_empty() {
                    collect_feedback.set(Some(
                        "COLLECT MEDIA unavailable — open a project first.".to_owned(),
                    ));
                    return;
                }
                let response = core.collect_media_diagnostic_json(project_path);
                let Some(outcome) = parse_collect_media(&response) else {
                    collect_status.set("COLLECT MEDIA FAILED".to_owned());
                    collect_feedback.set(Some(format!(
                        "Collect media failed: {}",
                        collect_media_error(&response)
                    )));
                    return;
                };
                let mut feedback = collect_media_feedback(&outcome);
                let dirty = collect_baseline.get() != Some(core.project_state_revision());
                if dirty {
                    feedback.push_str(
                        " Unsaved changes kept — reopen the project to apply Media/ paths.",
                    );
                } else if outcome.missing_count > 0 {
                    feedback.push_str(
                        " Reopen after relinking the missing file(s) to apply Media/ paths.",
                    );
                } else if outcome.saved && core.load_project(project_path) {
                    collect_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    collect_selected_clip.set(None);
                    feedback.push_str(" Project reloaded with Media/ paths.");
                } else if outcome.saved {
                    feedback.push_str(" Saved — reopen the project to apply Media/ paths.");
                }
                collect_status.set(collect_media_status_line(&outcome));
                collect_feedback.set(Some(feedback));
            });
        views.push(
            View::HStack(vec![collect_button.into(), View::Caption(String::new())])
                .frame(None, Some(POOL_ROW_HEIGHT)),
        );
        let footer = pool_footer_text(
            snapshot.is_some(),
            has_project,
            rows.len(),
            file_page_start,
            file_page_end,
            orphans.len(),
            orphan_page_start,
            orphan_page_end,
        );
        views.push(View::Caption(footer));
        View::Card(vec![View::VStack(views)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip_ref(
        path: &str,
        track_id: u32,
        track_name: &str,
        clip_id: i32,
        exists: bool,
    ) -> PoolClipRef {
        PoolClipRef {
            path: path.to_owned(),
            track_id,
            track_name: track_name.to_owned(),
            clip_id,
            exists,
        }
    }

    fn write_constant_wav(path: &std::path::Path, frames: u32) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&256i16.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-media-pool-card-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("pool fixture dir");
        dir
    }

    #[test]
    fn aggregation_groups_uses_tracks_missing_and_orphans() {
        let dir = fixture_dir();
        let shared = dir.join("shared.wav");
        let orphan = dir.join("orphan.wav");
        write_constant_wav(&shared, 4800);
        std::fs::write(&orphan, b"unused").expect("orphan fixture");
        let shared_text = shared.to_string_lossy().into_owned();
        let orphan_text = orphan.to_string_lossy().into_owned();
        let missing_text = dir.join("gone.wav").to_string_lossy().into_owned();

        // Fabricated clips: the shared file backs two clips on two
        // tracks; the missing file's existence comes from the real
        // filesystem (temp files above).
        let clips = vec![
            clip_ref(&shared_text, 1, "Drums", 10, shared.exists()),
            clip_ref(&shared_text, 2, "Bass", 20, shared.exists()),
            clip_ref(&shared_text, 1, "Drums", 11, shared.exists()),
            clip_ref(&missing_text, 1, "Drums", 12, false),
        ];
        let project_files = vec![shared_text.clone(), orphan_text.clone()];
        let (rows, orphans) = aggregate_media_pool(&clips, &project_files, &dir.to_string_lossy());

        assert_eq!(rows.len(), 2, "two distinct source paths: {rows:?}");
        let shared_row = rows
            .iter()
            .find(|row| row.path == shared_text)
            .expect("shared row");
        assert_eq!(shared_row.uses, 3);
        assert_eq!(
            shared_row.track_names,
            vec!["Drums".to_owned(), "Bass".to_owned()]
        );
        assert!(!shared_row.missing);
        assert_eq!(
            (shared_row.first_track_id, shared_row.first_clip_id),
            (1, 10)
        );
        let missing_row = rows
            .iter()
            .find(|row| row.path == missing_text)
            .expect("missing row");
        assert_eq!(missing_row.uses, 1);
        assert!(missing_row.missing, "deleted source must badge MISSING");
        assert_eq!(
            orphans,
            vec![orphan_text],
            "only the unreferenced file is an orphan"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aggregation_resolves_relative_clip_paths_against_project_dir() {
        let clips = vec![clip_ref("audio/take.wav", 1, "Keys", 3, true)];
        let project_files = vec![
            "/proj/audio/take.wav".to_owned(),
            "/proj/audio/unused.wav".to_owned(),
            "/proj/audio/../audio/take.wav".to_owned(),
        ];
        let (_rows, orphans) = aggregate_media_pool(&clips, &project_files, "/proj");
        assert_eq!(
            orphans,
            vec!["/proj/audio/unused.wav".to_owned()],
            "relative clip paths and .. segments must resolve to the used file"
        );
    }

    #[test]
    fn parse_media_pool_rejects_unavailable_documents() {
        assert_eq!(
            parse_media_pool("{\"ok\":false,\"code\":\"engine_unavailable\"}"),
            None
        );
        assert_eq!(parse_media_pool("not json"), None);
        let parsed = parse_media_pool(
            "{\"ok\":true,\"project_dir\":\"/p\",\"clips\":[{\"path\":\"a.wav\",\"track_id\":1,\"track_name\":\"T\",\"clip_id\":2,\"exists\":true}],\"project_files\":[\"/p/a.wav\"]}",
        )
        .expect("ok document parses");
        assert_eq!(parsed.clips.len(), 1);
        assert_eq!(parsed.clips[0].track_name, "T");
        assert_eq!(parsed.project_files, vec!["/p/a.wav".to_owned()]);
    }

    #[test]
    fn pool_rows_select_first_clip_and_orphan_click_reveals_path() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let dir = fixture_dir();
                let shared = dir.join("shared.wav");
                let missing = dir.join("gone.wav");
                let orphan = dir.join("orphan.wav");
                write_constant_wav(&shared, 4800);
                write_constant_wav(&missing, 4800);
                std::fs::write(&orphan, b"unused").expect("orphan fixture");

                let track_a = core.add_audio_track();
                let track_b = core.add_audio_track();
                assert_ne!(track_a, 0);
                assert_ne!(track_b, 0);
                assert!(core.add_region(track_a, &shared.to_string_lossy(), 0.0));
                assert!(core.add_region(track_b, &shared.to_string_lossy(), 0.0));
                assert!(core.add_region(track_a, &missing.to_string_lossy(), 4.0));
                std::fs::remove_file(&missing).expect("missing fixture removal");
                *app.project_path.borrow_mut() =
                    Some(dir.join("session.hirari").to_string_lossy().into_owned());

                // Expectations come from the same core snapshot the card
                // paints, so the assertions pin the card's wiring rather
                // than re-deriving the aggregation here (the pure tests
                // above pin the aggregation itself).
                let snapshot =
                    parse_media_pool(&core.media_pool_diagnostic_json(&dir.to_string_lossy()))
                        .expect("seeded pool snapshot must parse");
                let (rows, orphans) = aggregate_media_pool(
                    &snapshot.clips,
                    &snapshot.project_files,
                    &snapshot.project_dir,
                );
                let shared_row = rows
                    .iter()
                    .find(|row| row.path.ends_with("shared.wav"))
                    .expect("shared pool row");
                assert_eq!(shared_row.uses, 2);
                assert!(!shared_row.missing);
                let missing_row = rows
                    .iter()
                    .find(|row| row.path.ends_with("gone.wav"))
                    .expect("missing pool row");
                assert!(missing_row.missing);
                assert_eq!(orphans.len(), 1);
                assert!(orphans[0].ends_with("orphan.wav"));

                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        // The PROJECT page stacks several cards above
                        // this one; tall enough that its rows paint.
                        height: 4000,
                    },
                )
                .unwrap();

                // Row click selects the file's first clip and its track.
                let shared_button = harness
                    .find_button_by_action(&format!(
                        "pool.select.{}.{}",
                        shared_row.first_track_id, shared_row.first_clip_id
                    ))
                    .expect("shared pool row must paint as a select button");
                let _ = harness.click_button(shared_button);
                assert_eq!(
                    harness.app().selected_clip.get(),
                    Some((shared_row.first_track_id, shared_row.first_clip_id)),
                    "row click must set selected_clip to the file's first clip"
                );
                assert_eq!(harness.app().piano_track.get(), shared_row.first_track_id);

                // The missing file's row paints too (its MISSING badge
                // is pinned by the aggregation assertions above).
                let _ = harness.refresh();
                let missing_button = harness
                    .find_button_by_action(&format!(
                        "pool.select.{}.{}",
                        missing_row.first_track_id, missing_row.first_clip_id
                    ))
                    .expect("missing pool row must paint as a select button");
                let _ = harness.click_button(missing_button);
                assert_eq!(
                    harness.app().selected_clip.get(),
                    Some((missing_row.first_track_id, missing_row.first_clip_id))
                );

                // Orphan click reveals the path text only.
                let _ = harness.refresh();
                let orphan_button = harness
                    .find_button_by_action("pool.orphan.0")
                    .expect("orphan row must paint as a reveal button");
                let _ = harness.click_button(orphan_button);
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|text| text.contains("orphan.wav")),
                    "orphan click must reveal its path, got {feedback:?}"
                );

                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn pool_page_navigation_matrix() {
        let total = 2 * POOL_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS
        // stays disabled.
        assert_eq!(
            pool_page_range(0, total, POOL_VISIBLE_ROWS),
            (0, POOL_VISIBLE_ROWS)
        );
        assert_eq!(
            pool_next_page_start(0, total, POOL_VISIBLE_ROWS),
            Some(POOL_VISIBLE_ROWS)
        );
        assert_eq!(pool_previous_page_start(0, total, POOL_VISIBLE_ROWS), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            pool_page_range(POOL_VISIBLE_ROWS + 2, total, POOL_VISIBLE_ROWS),
            (POOL_VISIBLE_ROWS, 2 * POOL_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * POOL_VISIBLE_ROWS;
        assert_eq!(
            pool_page_range(last, total, POOL_VISIBLE_ROWS),
            (last, total)
        );
        assert_eq!(pool_next_page_start(last, total, POOL_VISIBLE_ROWS), None);
        assert_eq!(
            pool_previous_page_start(last, total, POOL_VISIBLE_ROWS),
            Some(POOL_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(
            pool_page_range(usize::MAX, total, POOL_VISIBLE_ROWS),
            (last, total)
        );
        assert_eq!(
            pool_page_range(total, total, POOL_VISIBLE_ROWS),
            (last, total)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(pool_page_range(0, 0, POOL_VISIBLE_ROWS), (0, 0));
        assert_eq!(pool_next_page_start(0, 0, POOL_VISIBLE_ROWS), None);
        assert_eq!(pool_previous_page_start(0, 0, POOL_VISIBLE_ROWS), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(pool_page_range(0, 3, POOL_VISIBLE_ROWS), (0, 3));
        assert_eq!(pool_next_page_start(0, 3, POOL_VISIBLE_ROWS), None);
        assert_eq!(pool_previous_page_start(0, 3, POOL_VISIBLE_ROWS), None);
        // The orphan listing pages at its own (smaller) slot count
        // through the same helpers.
        let orphan_total = 2 * ORPHAN_VISIBLE_ROWS + 1;
        assert_eq!(
            pool_page_range(0, orphan_total, ORPHAN_VISIBLE_ROWS),
            (0, ORPHAN_VISIBLE_ROWS)
        );
        assert_eq!(
            pool_next_page_start(0, orphan_total, ORPHAN_VISIBLE_ROWS),
            Some(ORPHAN_VISIBLE_ROWS)
        );
        assert_eq!(
            pool_page_range(orphan_total, orphan_total, ORPHAN_VISIBLE_ROWS),
            (2 * ORPHAN_VISIBLE_ROWS, orphan_total)
        );
        assert_eq!(
            pool_previous_page_start(2 * ORPHAN_VISIBLE_ROWS, orphan_total, ORPHAN_VISIBLE_ROWS),
            Some(ORPHAN_VISIBLE_ROWS)
        );
        // A zero page size never divides or navigates.
        assert_eq!(pool_page_range(0, 5, 0), (0, 0));
        assert_eq!(pool_next_page_start(0, 5, 0), None);
        assert_eq!(pool_previous_page_start(0, 5, 0), None);
    }

    #[test]
    fn pool_footer_names_page_ranges_only_when_a_listing_overflows() {
        assert_eq!(
            pool_footer_text(false, false, 0, 0, 0, 0, 0, 0),
            "Media pool unavailable — engine not ready."
        );
        assert_eq!(
            pool_footer_text(true, false, 0, 0, 0, 0, 0, 0),
            "Open a project to scan its folder for orphans."
        );
        // Both listings fit on one page: the footer is the standing
        // hint alone, exactly as before paging.
        assert_eq!(
            pool_footer_text(true, true, 3, 0, 3, 2, 0, 2),
            "Click a file to select its first clip."
        );
        // Files overflow: the footer names the painted range.
        let file_total = POOL_VISIBLE_ROWS + 1;
        let (file_start, file_end) = pool_page_range(0, file_total, POOL_VISIBLE_ROWS);
        let footer = pool_footer_text(true, true, file_total, file_start, file_end, 1, 0, 1);
        assert!(
            footer.contains(&format!("Showing files 1–{file_end} of {file_total} · ")),
            "{footer}"
        );
        assert!(
            footer.ends_with("Click a file to select its first clip."),
            "{footer}"
        );
        // Orphans overflow onto a later page: both segments name
        // their own ranges.
        let orphan_total = 2 * ORPHAN_VISIBLE_ROWS + 1;
        let (orphan_start, orphan_end) =
            pool_page_range(ORPHAN_VISIBLE_ROWS, orphan_total, ORPHAN_VISIBLE_ROWS);
        let footer = pool_footer_text(
            true,
            true,
            file_total,
            file_start,
            file_end,
            orphan_total,
            orphan_start,
            orphan_end,
        );
        assert!(
            footer.contains(&format!(
                "Showing orphans {}–{orphan_end} of {orphan_total} · ",
                orphan_start + 1
            )),
            "{footer}"
        );
    }

    #[test]
    fn collect_outcome_parses_counts_and_names_missing() {
        let outcome = parse_collect_media(
            "{\"ok\":true,\"referenced\":3,\"copied\":1,\"already_collected\":1,\"missing_count\":1,\"missing\":[\"/elsewhere/gone.wav\"],\"saved\":true}",
        )
        .expect("ok collect document parses");
        assert_eq!(outcome.copied, 1);
        assert_eq!(outcome.already_collected, 1);
        assert_eq!(outcome.missing_count, 1);
        assert_eq!(outcome.referenced, 3);
        assert!(outcome.saved);
        let feedback = collect_media_feedback(&outcome);
        assert!(
            feedback.contains("1 copied"),
            "feedback names copied count: {feedback}"
        );
        assert!(
            feedback.contains("gone.wav"),
            "feedback names the missing file: {feedback}"
        );
        assert_eq!(
            collect_media_status_line(&outcome),
            "COLLECT MEDIA · 1 COPIED · 1 MISSING"
        );
        assert_eq!(
            parse_collect_media("{\"ok\":false,\"code\":\"project_not_found\"}"),
            None
        );
        assert!(collect_media_error("{\"ok\":false,\"message\":\"nope\"}").contains("nope"));
    }

    #[test]
    fn collect_media_button_copies_external_media_and_reloads() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let root = fixture_dir();
                let project_dir = root.join("proj");
                std::fs::create_dir_all(&project_dir).expect("project fixture dir");
                let external = root.join("external.wav");
                write_constant_wav(&external, 4800);
                let project_path = project_dir.join("session.hirari");

                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_region(track, &external.to_string_lossy(), 0.0));
                assert!(
                    core.save_project(&project_path.to_string_lossy()),
                    "seed project must save"
                );
                *app.project_path.borrow_mut() = Some(project_path.to_string_lossy().into_owned());
                app.mark_project_clean();

                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();

                let collect_button = harness
                    .find_button_by_action("pool.collect_media")
                    .expect("collect media button must paint on the PROJECT page");
                let _ = harness.click_button(collect_button);

                // Feedback reports the copy; the file landed in Media/
                // byte-identical and the saved document references it
                // relatively.
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|text| text.contains("1 copied")),
                    "collect click must report one copied file, got {feedback:?}"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "COLLECT MEDIA · 1 COPIED · 0 MISSING"
                );
                let collected = project_dir.join("Media").join("external.wav");
                assert_eq!(
                    std::fs::read(&collected).expect("collected media must exist"),
                    std::fs::read(&external).expect("source media"),
                );
                let saved_text =
                    std::fs::read_to_string(&project_path).expect("saved project must read");
                assert!(
                    saved_text.contains("\"Media/external.wav\""),
                    "saved document must reference Media/ relatively: {saved_text}"
                );

                // The clean session was reloaded from the collected
                // file, so the pool now resolves the Media/ copy.
                let snapshot = parse_media_pool(
                    &core.media_pool_diagnostic_json(&project_dir.to_string_lossy()),
                )
                .expect("pool snapshot after collect must parse");
                assert_eq!(snapshot.clips.len(), 1, "{snapshot:?}");
                assert!(
                    snapshot.clips[0].exists,
                    "collected clip must exist: {snapshot:?}"
                );
                assert!(
                    snapshot.clips[0].path.ends_with("Media/external.wav"),
                    "pool must resolve the collected path: {snapshot:?}"
                );

                let _ = std::fs::remove_dir_all(&root);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
