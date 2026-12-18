//! View cards for the AmeUI shell.
use crate::ameui::*;

/// One saved project-history commit as the core diagnostic
/// (`project_versions_diagnostic_json`) reports it. `created_unix_seconds`
/// is the commit's stored wall-clock field, shown raw (never converted
/// to a formatted clock time the panel would have to guess a timezone
/// for) — the same honesty rule as the undo-history card's monotonic
/// timestamps.
#[derive(Clone, Debug, PartialEq, Eq)]
struct VersionCommitRow {
    commit_id: String,
    parent: Option<String>,
    branch: String,
    message: String,
    created_unix_seconds: u64,
}

/// The parsed version listing: commits newest-first (the store's `log`
/// order) plus the branch/HEAD it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct VersionsSnapshot {
    branch: String,
    head: Option<String>,
    commits: Vec<VersionCommitRow>,
}

/// Parses `HirariCore::project_versions_diagnostic_json`. `None` is the
/// unavailable/malformed response, kept distinct from an empty (but
/// readable) history.
fn parse_project_versions(json: &str) -> Option<VersionsSnapshot> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let commits = value
        .get("commits")?
        .as_array()?
        .iter()
        .filter_map(|commit| {
            Some(VersionCommitRow {
                commit_id: commit.get("commit_id")?.as_str()?.to_owned(),
                parent: commit
                    .get("parent")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                branch: commit
                    .get("branch")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                message: commit
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                created_unix_seconds: commit
                    .get("created_unix_seconds")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            })
        })
        .collect();
    Some(VersionsSnapshot {
        branch: value
            .get("branch")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        head: value
            .get("head")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        commits,
    })
}

/// One selected version's diff against HEAD, as
/// `project_version_diff_diagnostic_json` reports it: the changed
/// section names plus the store's change-entry count, verbatim.
#[derive(Clone, Debug, PartialEq, Eq)]
struct VersionDiffSnapshot {
    from: String,
    to: String,
    changed_sections: Vec<String>,
    change_count: usize,
}

/// Parses `HirariCore::project_version_diff_diagnostic_json`.
fn parse_project_version_diff(json: &str) -> Option<VersionDiffSnapshot> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let changed_sections = value
        .get("changed_sections")?
        .as_array()?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let change_count = value
        .get("change_count")
        .and_then(serde_json::Value::as_u64)
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or_else(|| {
            value
                .get("changes")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len)
        });
    Some(VersionDiffSnapshot {
        from: value
            .get("from")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        to: value
            .get("to")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        changed_sections,
        change_count,
    })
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
/// for the feedback line after a failed restore.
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

/// Leading characters of a commit id for row labels (full ids stay one
/// click away in the tooltip/status, never invented shortenings beyond
/// truncation).
fn short_commit_id(commit_id: &str) -> String {
    const SHORT_LEN: usize = 12;
    if commit_id.chars().count() <= SHORT_LEN {
        return commit_id.to_owned();
    }
    let shortened: String = commit_id.chars().take(SHORT_LEN).collect();
    format!("{shortened}…")
}

/// Row label for one commit: short id, elided stored message, and the
/// stored `created_unix_seconds` shown raw after `@`.
fn version_row_label(row: &VersionCommitRow) -> String {
    let message = if row.message.trim().is_empty() {
        "(unnamed version)".to_owned()
    } else {
        elide_version_label(row.message.trim(), 40)
    };
    format!(
        "{} · {message} · @{}",
        short_commit_id(&row.commit_id),
        row.created_unix_seconds
    )
}

fn elide_version_label(label: &str, max_chars: usize) -> String {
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

/// One-line diff summary for a selected version, from the store's own
/// section/change names as-is.
fn format_version_diff(diff: &VersionDiffSnapshot) -> String {
    if diff.changed_sections.is_empty() {
        return format!(
            "No sections differ from HEAD {}.",
            short_commit_id(&diff.to)
        );
    }
    format!(
        "vs HEAD {}: {} section(s) changed ({} change(s)): {}",
        short_commit_id(&diff.to),
        diff.changed_sections.len(),
        diff.change_count,
        diff.changed_sections.join(", ")
    )
}

/// The commit the card treats as selected: the stored selection while
/// it still exists in the listing, else HEAD, else nothing.
fn effective_version_selection<'a>(
    commits: &'a [VersionCommitRow],
    head: Option<&'a str>,
    stored: Option<&'a str>,
) -> Option<&'a str> {
    if let Some(stored) = stored {
        if commits.iter().any(|commit| commit.commit_id == stored) {
            return Some(stored);
        }
    }
    head.filter(|head| commits.iter().any(|commit| &commit.commit_id == head))
        .or_else(|| commits.first().map(|commit| commit.commit_id.as_str()))
}

/// Card-local selection + pending-restore state, keyed by project path
/// (the clip-inspector text-buffer precedent for state that must
/// survive view rebuilds without a new app field). The selected commit
/// drives the diff readout; the pending commit is what the confirm row
/// acts on — restore never runs from the row button itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct VersionsUiState {
    selected: Option<String>,
    pending_restore: Option<String>,
    page_start: usize,
}

thread_local! {
    static VERSIONS_UI_STATE: std::cell::RefCell<
        std::collections::HashMap<String, VersionsUiState>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

fn versions_ui_state(project_path: &str) -> VersionsUiState {
    VERSIONS_UI_STATE.with(|cell| cell.borrow().get(project_path).cloned().unwrap_or_default())
}

fn set_versions_selected(project_path: &str, commit_id: &str) {
    VERSIONS_UI_STATE.with(|cell| {
        let mut cell = cell.borrow_mut();
        let state = cell.entry(project_path.to_owned()).or_default();
        state.selected = Some(commit_id.to_owned());
        // A pending restore names the previously selected commit;
        // selecting another version must not leave it armed.
        state.pending_restore = None;
    });
}

/// Moves the slot window to another page of the listing. Paging only
/// changes which commits the fixed slots paint; it never touches the
/// selection or an armed restore, so the diff readout and the confirm
/// row keep naming the same version.
fn set_versions_page_start(project_path: &str, page_start: usize) {
    VERSIONS_UI_STATE.with(|cell| {
        cell.borrow_mut()
            .entry(project_path.to_owned())
            .or_default()
            .page_start = page_start;
    });
}

fn set_versions_pending_restore(project_path: &str, commit_id: &str) {
    VERSIONS_UI_STATE.with(|cell| {
        cell.borrow_mut()
            .entry(project_path.to_owned())
            .or_default()
            .pending_restore = Some(commit_id.to_owned());
    });
}

fn take_versions_pending_restore(project_path: &str) -> Option<String> {
    VERSIONS_UI_STATE.with(|cell| {
        cell.borrow_mut()
            .entry(project_path.to_owned())
            .or_default()
            .pending_restore
            .take()
    })
}

fn clear_versions_pending_restore(project_path: &str) {
    let _ = take_versions_pending_restore(project_path);
}

thread_local! {
    /// One-entry diff cache keyed by (project path, selected commit,
    /// HEAD): a diff loads two snapshots in the core, so re-running it
    /// on every paint is wasteful; the key invalidates as soon as the
    /// selection or HEAD moves (the media-pool TTL-cache idiom, keyed
    /// instead of timed because HEAD/selection changes are the only
    /// inputs).
    static VERSION_DIFF_CACHE: std::cell::RefCell<
        Option<(String, String, String, VersionDiffSnapshot)>,
    > = std::cell::RefCell::new(None);
}

fn cached_version_diff(
    core: &HirariCore,
    project_path: &str,
    commit_id: &str,
    head: &str,
) -> Option<VersionDiffSnapshot> {
    VERSION_DIFF_CACHE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let fresh = matches!(&*slot, Some((path, commit, cached_head, _))
            if path == project_path && commit == commit_id && cached_head == head);
        if !fresh {
            let parsed = parse_project_version_diff(
                &core.project_version_diff_diagnostic_json(project_path, commit_id),
            );
            *slot = parsed.map(|diff| {
                (
                    project_path.to_owned(),
                    commit_id.to_owned(),
                    head.to_owned(),
                    diff,
                )
            });
        }
        slot.as_ref().map(|(_, _, _, diff)| diff.clone())
    })
}

/// Version slots the panel always paints, whether or not that many
/// commits exist yet. Fixed like the history card's slots: a newly
/// committed version would otherwise insert layout nodes mid-rebuild,
/// which the retained layout cannot absorb — with fixed slots a new
/// commit only changes slot contents. The slots paint one page of the
/// newest-first listing at a time (see [`versions_page_range`]);
/// commits past the current page stay reachable through the OLDER /
/// NEWER buttons instead of being cut off below the first page.
const VERSION_VISIBLE_ROWS: usize = 8;

/// The page the fixed slots paint: `[start, end)` global indexes into
/// the newest-first listing, at most one page long. An unaligned or
/// stale `page_start` aligns down and clamps to the last page, so a
/// stored page can never point past the end of the listing.
fn versions_page_range(page_start: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let last_start = (total - 1) / VERSION_VISIBLE_ROWS * VERSION_VISIBLE_ROWS;
    let start = (page_start / VERSION_VISIBLE_ROWS * VERSION_VISIBLE_ROWS).min(last_start);
    (start, (start + VERSION_VISIBLE_ROWS).min(total))
}

/// Page start for the OLDER button: the page after the current one, or
/// `None` when already on the last page (the button stays disabled).
fn versions_older_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = versions_page_range(page_start, total);
    let next = start + VERSION_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the NEWER button: the page before the current one,
/// or `None` when already on the first page (disabled then).
fn versions_newer_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = versions_page_range(page_start, total);
    (start > 0).then(|| start - VERSION_VISIBLE_ROWS)
}

/// The footer's listing segment for the page being painted.
fn versions_page_caption(page_start: usize, page_end: usize, total: usize) -> String {
    if total > VERSION_VISIBLE_ROWS {
        format!(
            "Showing versions {}–{} of {total} · ",
            page_start + 1,
            page_end
        )
    } else {
        format!("{total} version(s) · ")
    }
}

/// Fixed slot-row height, identical for entry and pad slots (see the
/// slot-count note on [`VERSION_VISIBLE_ROWS`]).
const VERSION_ROW_HEIGHT: u32 = 28;

impl HirariAmeApp {
    pub(crate) fn versions_card_view(&self) -> View {
        // VERSIONS card (PROJECT page, trailing after the media pool):
        // the project-history commit store read live from the core at
        // paint — the same re-read-at-paint pattern as the history and
        // pool cards, so no mirrored app state is needed. Selecting a
        // version shows the store's diff of it against HEAD; restoring
        // goes through the inline confirm row below (the close-guard
        // `with_project_confirmation` shape — explanatory text plus
        // Cancel/confirm buttons — localized to this card because that
        // overlay helper is close-specific and this card owns no app
        // state). Restore is only ever fired by the confirm button.
        let project_path = self
            .project_path
            .borrow()
            .clone()
            .filter(|path| !path.trim().is_empty());
        let path_key = project_path.clone().unwrap_or_default();
        let snapshot = match (&self.core, &project_path) {
            (Some(core), Some(path)) => {
                parse_project_versions(&core.project_versions_diagnostic_json(path))
            }
            _ => None,
        };
        let ui_state = versions_ui_state(&path_key);
        let head = snapshot.as_ref().and_then(|snapshot| snapshot.head.clone());
        let selected_id: Option<String> = snapshot.as_ref().and_then(|snapshot| {
            effective_version_selection(
                &snapshot.commits,
                head.as_deref(),
                ui_state.selected.as_deref(),
            )
            .map(str::to_owned)
        });
        let pending_id: Option<String> = snapshot.as_ref().and_then(|snapshot| {
            let pending = ui_state.pending_restore.as_ref()?;
            snapshot
                .commits
                .iter()
                .any(|commit| &commit.commit_id == pending)
                .then(|| pending.clone())
        });

        let mut rows: Vec<View> = Vec::new();
        let commit_count = snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.commits.len());
        let branch_caption = snapshot
            .as_ref()
            .filter(|snapshot| !snapshot.branch.trim().is_empty())
            .map(|snapshot| format!("branch {}", snapshot.branch))
            .unwrap_or_default();
        rows.push(View::HStack(vec![
            icon("save"),
            View::Text(format!("VERSIONS · {commit_count}")),
            View::Caption(branch_caption),
        ]));

        let commits: &[VersionCommitRow] = snapshot
            .as_ref()
            .map_or(&[][..], |snapshot| snapshot.commits.as_slice());
        let (page_start, page_end) = versions_page_range(ui_state.page_start, commits.len());
        for slot in 0..VERSION_VISIBLE_ROWS {
            match commits.get(page_start + slot) {
                Some(commit) => {
                    let is_head = head.as_deref() == Some(commit.commit_id.as_str());
                    let is_selected = selected_id.as_deref() == Some(commit.commit_id.as_str());
                    let label = version_row_label(commit);
                    let select_core = self.core.clone();
                    let select_status = self.status.clone();
                    let select_path = path_key.clone();
                    let select_commit = commit.commit_id.clone();
                    let select_button = ButtonView::new(label.clone())
                        .action_id(format!("versions.select.{slot}"))
                        .tooltip(format!(
                            "Select version {} (@{})",
                            commit.commit_id, commit.created_unix_seconds
                        ))
                        .on_press(move |_| {
                            set_versions_selected(&select_path, &select_commit);
                            let summary = select_core.as_ref().and_then(|core| {
                                parse_project_version_diff(
                                    &core.project_version_diff_diagnostic_json(
                                        &select_path,
                                        &select_commit,
                                    ),
                                )
                            });
                            select_status.set(match &summary {
                                Some(diff) => {
                                    format!("VERSION DIFF · {}", format_version_diff(diff))
                                }
                                None => format!("VERSION · {}", short_commit_id(&select_commit)),
                            });
                        });
                    let select_button: View = if is_head {
                        select_button.primary().into()
                    } else {
                        select_button.secondary().into()
                    };
                    let tag = match (is_head, is_selected) {
                        (true, true) => "HEAD · SELECTED",
                        (true, false) => "HEAD",
                        (false, true) => "SELECTED",
                        (false, false) => "",
                    };
                    rows.push(
                        View::HStack(vec![select_button, View::Caption(tag.to_owned())])
                            .frame(None, Some(VERSION_ROW_HEIGHT)),
                    );
                }
                None => {
                    // Same node kinds and height as a version slot.
                    rows.push(
                        View::HStack(vec![
                            View::from(ButtonView::new("").ghost().disabled(true))
                                .with_accessibility_name("Empty version slot"),
                            View::Caption(String::new()),
                        ])
                        .frame(None, Some(VERSION_ROW_HEIGHT)),
                    );
                }
            }
        }

        // Diff readout for the effective selection. Both caption lines
        // always paint (empty when there is nothing to compare), so
        // selecting/emptying never changes the node census.
        let selected_commit = selected_id
            .as_ref()
            .and_then(|selected| commits.iter().find(|commit| &commit.commit_id == selected));
        let (diff_line, selected_line) = match (&self.core, &project_path, &selected_id, &head) {
            (Some(core), Some(path), Some(selected), Some(head)) if selected != head => {
                let diff = cached_version_diff(core, path, selected, head);
                let line = match &diff {
                    Some(diff) => format_version_diff(diff),
                    None => "Version diff unavailable for the selected version.".to_owned(),
                };
                let detail = selected_commit
                    .map(|commit| format!("Selected: {}", version_row_label(commit)))
                    .unwrap_or_default();
                (line, detail)
            }
            (_, _, Some(selected), Some(head)) if selected == head => (
                format!(
                    "HEAD {} is the current version — no sections differ.",
                    short_commit_id(selected)
                ),
                selected_commit
                    .map(|commit| format!("Selected: {}", version_row_label(commit)))
                    .unwrap_or_default(),
            ),
            _ => (String::new(), String::new()),
        };
        rows.push(View::Caption(diff_line));
        rows.push(View::Caption(selected_line));

        // Restore entry row: arms the confirm row, never restores
        // itself. Disabled with nothing older than HEAD selected.
        let restore_target = selected_id
            .clone()
            .filter(|selected| head.as_deref() != Some(selected.as_str()))
            .filter(|_| snapshot.is_some() && self.core.is_some());
        let restore_path = path_key.clone();
        let arm_target = restore_target.clone();
        let restore_arm = ButtonView::new("Restore selected version")
            .action_id("versions.restore")
            .tooltip("Restore the selected version after confirmation")
            .secondary()
            .disabled(restore_target.is_none())
            .on_press(move |_| {
                if let Some(target) = arm_target.clone() {
                    set_versions_pending_restore(&restore_path, &target);
                }
            });
        let restore_caption = match (&selected_id, &head) {
            (Some(selected), Some(head)) if selected == head => "CURRENT HEAD",
            _ if restore_target.is_some() => "Replaces the saved file",
            _ => "",
        };
        rows.push(View::HStack(vec![
            restore_arm.into(),
            View::Caption(restore_caption.to_owned()),
        ]));

        // Confirm row (the `with_project_confirmation` shape, inline):
        // honest restore semantics in the text — the store replaces
        // the saved file and commits a new `revert …` commit on HEAD,
        // so the previous HEAD stays in the list above, but unsaved
        // editor changes are not snapshot-committed first and are lost.
        let confirm_text = match &pending_id {
            Some(pending) => format!(
                "Restore {}? Replaces the saved project file and adds a new \
                 revert commit on HEAD. The previous HEAD stays in this list; \
                 unsaved editor changes are not saved to history first and \
                 will be lost.",
                short_commit_id(pending)
            ),
            None => String::new(),
        };
        let confirm_path = path_key.clone();
        let cancel_path = path_key.clone();
        let cancel_button = ButtonView::new("Cancel")
            .action_id("versions.restore_cancel")
            .secondary()
            .disabled(pending_id.is_none())
            .on_press(move |_| clear_versions_pending_restore(&cancel_path));
        let confirm_core = self.core.clone();
        let confirm_tracks = self.tracks.clone();
        let confirm_selected_clip = self.selected_clip.clone();
        let confirm_tempo = self.tempo.clone();
        let confirm_status = self.status.clone();
        let confirm_feedback = self.transport_feedback.clone();
        let confirm_button = ButtonView::new("Confirm restore")
            .action_id("versions.restore_confirm")
            .tooltip("Restore the pending version now")
            .destructive()
            .disabled(pending_id.is_none())
            .on_press(move |_| {
                // Consumed either way: a failure reports on the
                // feedback line and leaves the pending state cleared.
                let Some(commit_id) = take_versions_pending_restore(&confirm_path) else {
                    return;
                };
                let Some(core) = &confirm_core else { return };
                let response =
                    core.project_version_restore_diagnostic_json(&confirm_path, &commit_id);
                if diagnostic_ok(&response) {
                    confirm_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    confirm_selected_clip.set(None);
                    confirm_tempo.set(core.get_tempo());
                    confirm_status.set(format!(
                        "VERSION RESTORED · {}",
                        short_commit_id(&commit_id)
                    ));
                    confirm_feedback.set(None);
                } else {
                    let message = diagnostic_message(&response)
                        .unwrap_or_else(|| "the engine restore was refused".to_owned());
                    confirm_status.set("VERSION RESTORE FAILED".to_owned());
                    confirm_feedback.set(Some(format!("Version restore failed: {message}")));
                }
            });
        rows.push(View::HStack(vec![
            View::Caption(confirm_text),
            cancel_button.into(),
            confirm_button.into(),
        ]));

        let footer = match (snapshot.as_ref(), &project_path) {
            (_, None) => "Open a project to see its saved versions.".to_owned(),
            (None, Some(_)) => {
                "Versions unavailable — could not read this project's history.".to_owned()
            }
            (Some(snapshot), Some(_)) if snapshot.commits.is_empty() => {
                "No saved versions yet — history commits for this project will appear here."
                    .to_owned()
            }
            (Some(snapshot), Some(_)) => {
                let mut footer =
                    versions_page_caption(page_start, page_end, snapshot.commits.len());
                footer.push_str("Select a version to compare it with HEAD.");
                footer
            }
        };
        rows.push(View::Caption(footer));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census.
        let page_tooltip = if commits.is_empty() {
            "No saved versions".to_owned()
        } else {
            format!(
                "Showing versions {}–{} of {} (newest first)",
                page_start + 1,
                page_end,
                commits.len()
            )
        };
        let older_target = versions_older_page_start(page_start, commits.len());
        let older_path = path_key.clone();
        let older_button = ButtonView::new("OLDER VERSIONS")
            .small()
            .secondary()
            .action_id("versions.older")
            .tooltip(page_tooltip.clone())
            .disabled(older_target.is_none())
            .on_press(move |_| {
                if let Some(target) = older_target {
                    set_versions_page_start(&older_path, target);
                }
            });
        let newer_target = versions_newer_page_start(page_start, commits.len());
        let newer_path = path_key.clone();
        let newer_button = ButtonView::new("NEWER VERSIONS")
            .small()
            .secondary()
            .action_id("versions.newer")
            .tooltip(page_tooltip)
            .disabled(newer_target.is_none())
            .on_press(move |_| {
                if let Some(target) = newer_target {
                    set_versions_page_start(&newer_path, target);
                }
            });
        rows.push(View::HStack(vec![older_button.into(), newer_button.into()]));
        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit_row(id: &str, message: &str, created: u64) -> VersionCommitRow {
        VersionCommitRow {
            commit_id: id.to_owned(),
            parent: None,
            branch: "main".to_owned(),
            message: message.to_owned(),
            created_unix_seconds: created,
        }
    }

    #[test]
    fn parse_versions_reads_stored_fields_and_rejects_unavailable() {
        let parsed = parse_project_versions(
            "{\"ok\":true,\"branch\":\"main\",\"head\":\"bbb\",\
             \"commits\":[{\"commit_id\":\"bbb\",\"parent\":\"aaa\",\"branch\":\"main\",\
             \"message\":\"beta-state\",\"created_unix_seconds\":1700000100,\
             \"snapshot_hash\":\"deadbeef\"},\
             {\"commit_id\":\"aaa\",\"parent\":null,\"branch\":\"main\",\
             \"message\":\"alpha\",\"created_unix_seconds\":1700000000}]}",
        )
        .expect("ok document parses");
        assert_eq!(parsed.branch, "main");
        assert_eq!(parsed.head.as_deref(), Some("bbb"));
        assert_eq!(parsed.commits.len(), 2);
        assert_eq!(parsed.commits[0].parent.as_deref(), Some("aaa"));
        assert_eq!(parsed.commits[0].created_unix_seconds, 1_700_000_100);
        assert_eq!(parsed.commits[1].parent, None);

        assert_eq!(
            parse_project_versions("{\"ok\":false,\"code\":\"engine_unavailable\"}"),
            None
        );
        assert_eq!(parse_project_versions("not json"), None);
    }

    #[test]
    fn parse_diff_and_format_summary_use_section_names_as_stored() {
        let diff = parse_project_version_diff(
            "{\"ok\":true,\"from\":\"aaa\",\"to\":\"bbb\",\
             \"changed_sections\":[\"metadata\",\"tracks\"],\"change_count\":3,\
             \"changes\":[{\"section\":\"metadata\",\"operation\":\"changed\",\"entity_id\":null}]}",
        )
        .expect("ok diff parses");
        assert_eq!(diff.changed_sections, vec!["metadata", "tracks"]);
        assert_eq!(diff.change_count, 3);
        let text = format_version_diff(&diff);
        assert!(
            text.contains("metadata") && text.contains("tracks"),
            "{text}"
        );
        assert!(text.contains("3 change(s)"), "{text}");

        let empty = VersionDiffSnapshot {
            from: "bbb".to_owned(),
            to: "bbb".to_owned(),
            changed_sections: Vec::new(),
            change_count: 0,
        };
        assert!(
            format_version_diff(&empty).contains("No sections differ"),
            "a HEAD self-diff must say so plainly"
        );
    }

    #[test]
    fn effective_selection_prefers_stored_then_head_then_first() {
        let commits = vec![
            commit_row("head-id", "newest", 30),
            commit_row("older-id", "older", 20),
        ];
        assert_eq!(
            effective_version_selection(&commits, Some("head-id"), Some("older-id")),
            Some("older-id"),
            "a stored selection still in the listing wins"
        );
        assert_eq!(
            effective_version_selection(&commits, Some("head-id"), Some("gone-id")),
            Some("head-id"),
            "a stale stored selection falls back to HEAD"
        );
        assert_eq!(
            effective_version_selection(&commits, Some("head-id"), None),
            Some("head-id")
        );
        assert_eq!(
            effective_version_selection(&commits, None, None),
            Some("head-id"),
            "without HEAD the newest commit is the selection"
        );
        assert_eq!(effective_version_selection(&[], None, None), None);
    }

    #[test]
    fn versions_page_navigation_matrix() {
        let total = 2 * VERSION_VISIBLE_ROWS + 3;
        // First page by default: OLDER reaches page two, NEWER stays
        // disabled.
        assert_eq!(versions_page_range(0, total), (0, VERSION_VISIBLE_ROWS));
        assert_eq!(
            versions_older_page_start(0, total),
            Some(VERSION_VISIBLE_ROWS)
        );
        assert_eq!(versions_newer_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            versions_page_range(VERSION_VISIBLE_ROWS + 2, total),
            (VERSION_VISIBLE_ROWS, 2 * VERSION_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and re-enables
        // NEWER back to the previous page start.
        let last = 2 * VERSION_VISIBLE_ROWS;
        assert_eq!(versions_page_range(last, total), (last, total));
        assert_eq!(versions_older_page_start(last, total), None);
        assert_eq!(
            versions_newer_page_start(last, total),
            Some(VERSION_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(versions_page_range(usize::MAX, total), (last, total));
        assert_eq!(versions_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(versions_page_range(0, 0), (0, 0));
        assert_eq!(versions_older_page_start(0, 0), None);
        assert_eq!(versions_newer_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(versions_page_range(0, 3), (0, 3));
        assert_eq!(versions_older_page_start(0, 3), None);
        assert_eq!(versions_newer_page_start(0, 3), None);
        // The footer caption names the painted page only when the
        // listing actually overflows the slots.
        assert_eq!(
            versions_page_caption(VERSION_VISIBLE_ROWS, total, total),
            format!(
                "Showing versions {}–{} of {total} · ",
                VERSION_VISIBLE_ROWS + 1,
                total
            )
        );
        assert_eq!(versions_page_caption(0, 3, 3), "3 version(s) · ");
    }

    #[test]
    fn row_label_and_short_id_show_stored_fields_raw() {
        let row = commit_row(
            "0123456789abcdef0123456789abcdef",
            "beta-state",
            1_700_000_100,
        );
        let label = version_row_label(&row);
        assert!(label.starts_with("0123456789ab…"), "elided id: {label}");
        assert!(label.contains("beta-state"), "{label}");
        assert!(
            label.contains("@1700000100"),
            "the stored unix seconds show raw, not as a made-up clock time: {label}"
        );
        assert_eq!(short_commit_id("short"), "short");
    }

    /// Unique temp project file (pid + nanos, the media-pool fixture
    /// idiom) so each harness test owns its history store and its
    /// thread-local card state.
    fn versions_fixture() -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "hirari-versions-card-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("versions fixture dir");
        let path = dir.join("Song.hirari");
        (dir, path)
    }

    #[test]
    fn versions_list_select_diff_and_restore_behind_confirm() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let (dir, path) = versions_fixture();
                let path_text = path.to_string_lossy().into_owned();

                // Seed two store commits through the engine's own save
                // path + the store's CLI entry point: Alpha at bpm 91
                // with one named track, then Beta (bpm 111, renamed).
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.set_track_name(track, "Versions Alpha Track"));
                assert!(core.set_tempo(91.0));
                assert!(core.save_project(&path_text), "alpha save must succeed");
                let store =
                    hirari_core_bridge::project_history::ProjectHistoryStore::open_project_file(
                        &path,
                    )
                    .expect("history store must open");
                let alpha = store
                    .commit_file(&path, "alpha-state")
                    .expect("alpha commit");
                assert!(core.set_track_name(track, "Versions Beta Track"));
                assert!(core.set_tempo(111.0));
                assert!(core.save_project(&path_text), "beta save must succeed");
                let beta = store.commit_file(&path, "beta-state").expect("beta commit");
                drop(store);
                assert_ne!(alpha.commit_id, beta.commit_id);
                assert_eq!(core.get_tempo(), 111.0);

                *app.project_path.borrow_mut() = Some(path_text.clone());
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

                // List paints newest-first: slot 0 is HEAD (Beta),
                // slot 1 is Alpha.
                assert!(
                    harness.find_button_by_action("versions.select.0").is_some(),
                    "HEAD row must paint"
                );
                let alpha_button = harness
                    .find_button_by_action("versions.select.1")
                    .expect("older version row must paint as a select button");
                let _ = harness.click_button(alpha_button);

                // Selecting Alpha reports the store diff on the status
                // line (the painted caption carries the same text).
                let status = harness.app().status.get();
                assert!(
                    status.contains("VERSION DIFF") && status.contains("metadata"),
                    "select must surface the diff summary, got status {status:?}"
                );

                // Cancel path: arm restore, then cancel — nothing moves.
                let _ = harness.refresh();
                let arm_button = harness
                    .find_button_by_action("versions.restore")
                    .expect("restore arm button must paint");
                let _ = harness.click_button(arm_button);
                let _ = harness.refresh();
                assert!(
                    harness.find_button("Confirm restore").is_some(),
                    "arming must paint the confirm button"
                );
                let cancel_button = harness
                    .find_button_by_action("versions.restore_cancel")
                    .expect("cancel button must paint while armed");
                let _ = harness.click_button(cancel_button);
                assert_eq!(
                    core.get_tempo(),
                    111.0,
                    "cancelling the restore must leave the project untouched"
                );
                let layout = core.get_project_layout_json();
                assert!(layout.contains("Versions Beta Track"), "{layout}");

                // Confirm path: re-arm and confirm — the marker values
                // swap back to Alpha and a revert commit lands on HEAD.
                let _ = harness.refresh();
                let arm_button = harness
                    .find_button_by_action("versions.restore")
                    .expect("restore arm button must repaint");
                let _ = harness.click_button(arm_button);
                let _ = harness.refresh();
                let confirm_button = harness
                    .find_button_by_action("versions.restore_confirm")
                    .expect("confirm button must paint while armed");
                let _ = harness.click_button(confirm_button);
                assert_eq!(
                    harness.app().status.get(),
                    format!("VERSION RESTORED · {}", short_commit_id(&alpha.commit_id))
                );
                assert_eq!(
                    core.get_tempo(),
                    91.0,
                    "confirming must restore the Alpha tempo marker"
                );
                let layout = core.get_project_layout_json();
                assert!(
                    layout.contains("Versions Alpha Track")
                        && !layout.contains("Versions Beta Track"),
                    "confirming must restore the Alpha track marker: {layout}"
                );

                let listing =
                    parse_project_versions(&core.project_versions_diagnostic_json(&path_text))
                        .expect("listing must parse after restore");
                assert_eq!(listing.commits.len(), 3, "revert adds one commit");
                assert_eq!(
                    listing.commits[0].message,
                    format!("revert {}", alpha.commit_id)
                );
                assert_eq!(
                    listing.commits[0].parent.as_deref(),
                    Some(beta.commit_id.as_str()),
                    "the previous HEAD stays reachable as the revert parent"
                );

                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Seeds one more commit than the fixed slots paint, then pages
    /// the slot window: OLDER puts the overflow commit in slot 0 and
    /// selecting it names that commit, NEWER returns to the first
    /// page. Paging alone never changes the selection.
    #[test]
    fn versions_paging_reaches_commits_beyond_the_first_page() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let (dir, path) = versions_fixture();
                let path_text = path.to_string_lossy().into_owned();

                // Seed VERSION_VISIBLE_ROWS + 1 commits through the
                // engine's own save path + the store's CLI entry
                // point, oldest first, so the first page holds the
                // newest VERSION_VISIBLE_ROWS and the overflow commit
                // sits alone on page two.
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                let mut ids_oldest_first = Vec::new();
                for index in 0..=VERSION_VISIBLE_ROWS {
                    assert!(core.set_tempo(90.0 + index as f32));
                    assert!(core.save_project(&path_text), "save {index} must succeed");
                    let store =
                        hirari_core_bridge::project_history::ProjectHistoryStore::open_project_file(
                            &path,
                        )
                        .expect("history store must open");
                    let committed = store
                        .commit_file(&path, &format!("state-{index}"))
                        .expect("commit must land");
                    drop(store);
                    ids_oldest_first.push(committed.commit_id);
                }
                let listing =
                    parse_project_versions(&core.project_versions_diagnostic_json(&path_text))
                        .expect("seeded listing must parse");
                assert_eq!(
                    listing.commits.len(),
                    VERSION_VISIBLE_ROWS + 1,
                    "the seeded listing must overflow the first page"
                );
                let overflow_id = ids_oldest_first[0].clone();
                let head_id = ids_oldest_first[VERSION_VISIBLE_ROWS].clone();
                assert_eq!(listing.commits[0].commit_id, head_id);
                assert_eq!(listing.commits[VERSION_VISIBLE_ROWS].commit_id, overflow_id);

                *app.project_path.borrow_mut() = Some(path_text.clone());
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
                assert_eq!(
                    versions_ui_state(&path_text).page_start,
                    0,
                    "paging starts on the newest page"
                );

                // OLDER moves the slot window to page two: slot 0 now
                // paints the overflow commit, and selecting it stores
                // exactly that commit.
                let older = harness
                    .find_button_by_action("versions.older")
                    .expect("older paging button must paint");
                assert!(harness.click_button(older).unwrap());
                assert_eq!(
                    versions_ui_state(&path_text).page_start,
                    VERSION_VISIBLE_ROWS,
                    "OLDER must move the slot window to the second page"
                );
                harness.refresh().unwrap();
                let overflow_button = harness
                    .find_button_by_action("versions.select.0")
                    .expect("page-two slot 0 must paint as a select button");
                assert!(harness.click_button(overflow_button).unwrap());
                assert_eq!(
                    versions_ui_state(&path_text).selected.as_deref(),
                    Some(overflow_id.as_str()),
                    "selecting page-two slot 0 must name the overflow commit"
                );

                // NEWER returns to the first page without touching
                // the selection; slot 0 is HEAD again.
                let newer = harness
                    .find_button_by_action("versions.newer")
                    .expect("newer paging button must paint");
                assert!(harness.click_button(newer).unwrap());
                assert_eq!(
                    versions_ui_state(&path_text).page_start,
                    0,
                    "NEWER must move the slot window back to the first page"
                );
                assert_eq!(
                    versions_ui_state(&path_text).selected.as_deref(),
                    Some(overflow_id.as_str()),
                    "paging alone must not change the selection"
                );
                harness.refresh().unwrap();
                let head_button = harness
                    .find_button_by_action("versions.select.0")
                    .expect("first-page slot 0 must paint as a select button");
                assert!(harness.click_button(head_button).unwrap());
                assert_eq!(
                    versions_ui_state(&path_text).selected.as_deref(),
                    Some(head_id.as_str()),
                    "selecting first-page slot 0 must name HEAD again"
                );

                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
