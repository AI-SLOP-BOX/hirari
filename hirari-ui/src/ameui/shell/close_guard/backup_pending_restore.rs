
use crate::ameui::*;
use std::path::Path;

/// Pending backup-restore confirmation, keyed by the current project
/// path (the versions-card thread-local precedent for card state that
/// must survive view rebuilds without a new app field). The value is
/// the armed `.bak.{generation}` number for that project's file.
/// Arming a row only records this state — restore never runs from the
/// row button itself; the confirm row's button carries the existing
/// `project.restore_backup.{generation}` action, so confirming still
/// executes the unchanged `start_backup_restore` path.
thread_local! {
    static BACKUP_PENDING_RESTORE: std::cell::RefCell<
        std::collections::HashMap<String, u32>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

fn backup_pending_restore(project_path: &str) -> Option<u32> {
    BACKUP_PENDING_RESTORE.with(|cell| cell.borrow().get(project_path).copied())
}

fn set_backup_pending_restore(project_path: &str, generation: u32) {
    BACKUP_PENDING_RESTORE.with(|cell| {
        cell.borrow_mut()
            .insert(project_path.to_owned(), generation);
    });
}

fn clear_backup_pending_restore(project_path: &str) {
    BACKUP_PENDING_RESTORE.with(|cell| {
        cell.borrow_mut().remove(project_path);
    });
}

/// The size label the backup rows have always shown, factored out so
/// the confirm row formats the current file the same way.
fn backup_generation_size_label(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else {
        format!("{bytes} B")
    }
}

/// One armed generation's diff against the saved project file, as
/// `HirariCore::backup_diff_diagnostic_json` reports it: the changed
/// section names plus the change-entry count, verbatim. A failure
/// keeps the diagnostic code so the caption can show it honestly
/// instead of faking an empty diff.
#[derive(Clone, Debug, PartialEq, Eq)]
enum BackupDiffOutcome {
    Diff {
        changed_sections: Vec<String>,
        change_count: usize,
    },
    Failed(String),
}

/// Parses `HirariCore::backup_diff_diagnostic_json` (the versions
/// diff's field shape: `changed_sections` / `change_count`).
fn parse_backup_diff(json: &str) -> BackupDiffOutcome {
    let value: serde_json::Value = match serde_json::from_str(json) {
        Ok(value) => value,
        Err(_) => return BackupDiffOutcome::Failed("backup_diff_failed".to_owned()),
    };
    if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        let code = value
            .get("code")
            .and_then(serde_json::Value::as_str)
            .filter(|code| !code.trim().is_empty())
            .unwrap_or("backup_diff_failed");
        return BackupDiffOutcome::Failed(code.to_owned());
    }
    let Some(changed_sections) = value
        .get("changed_sections")
        .and_then(serde_json::Value::as_array)
    else {
        return BackupDiffOutcome::Failed("backup_diff_failed".to_owned());
    };
    let changed_sections = changed_sections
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
    BackupDiffOutcome::Diff {
        changed_sections,
        change_count,
    }
}

/// The confirm row's diff caption. Success names the sections as
/// stored (`Diff vs saved file: … (N changes)` — the saved file,
/// never unsaved editor state); failure shows the diagnostic code.
fn backup_diff_caption(outcome: &BackupDiffOutcome) -> String {
    match outcome {
        BackupDiffOutcome::Diff {
            changed_sections,
            change_count,
        } if !changed_sections.is_empty() => format!(
            "Diff vs saved file: {} ({change_count} changes)",
            changed_sections.join(", ")
        ),
        BackupDiffOutcome::Diff { change_count, .. } => {
            format!("Diff vs saved file: no sections differ ({change_count} changes)")
        }
        BackupDiffOutcome::Failed(code) => {
            format!("Diff vs saved file unavailable ({code})")
        }
    }
}

thread_local! {
    /// One-entry backup-diff cache keyed by (project path, generation,
    /// current file modified seconds, current file length) — the
    /// versions card's one-entry idiom, with the saved file's stat as
    /// the invalidation key: a diff loads two documents in the core,
    /// so re-running it on every paint is wasteful, and the key moves
    /// exactly when the saved file changes. Failures cache too, so a
    /// corrupt generation does not re-read per paint.
    static BACKUP_DIFF_CACHE: std::cell::RefCell<
        Option<(String, u32, u64, u64, BackupDiffOutcome)>,
    > = std::cell::RefCell::new(None);
}

fn cached_backup_diff(
    core: &HirariCore,
    project_path: &str,
    generation: u32,
    current_modified_unix_seconds: u64,
    current_len: u64,
) -> BackupDiffOutcome {
    BACKUP_DIFF_CACHE.with(|slot| {
        let fresh = matches!(&*slot.borrow(), Some((path, cached_generation, modified, len, _))
            if path == project_path
                && *cached_generation == generation
                && *modified == current_modified_unix_seconds
                && *len == current_len);
        if !fresh {
            let outcome =
                parse_backup_diff(&core.backup_diff_diagnostic_json(project_path, generation));
            *slot.borrow_mut() = Some((
                project_path.to_owned(),
                generation,
                current_modified_unix_seconds,
                current_len,
                outcome,
            ));
        }
        slot.borrow()
            .as_ref()
            .map(|(_, _, _, _, outcome)| outcome.clone())
            .unwrap_or_else(|| BackupDiffOutcome::Failed("backup_diff_failed".to_owned()))
    })
}

/// An in-flight async project save (batch 490): recorded at
/// start, harvested by the poll. Manual saves stamp the path,
/// mark clean, and may complete a pending transition; autosaves
/// only log.
#[derive(Clone, PartialEq)]
pub(in crate::ameui) struct SaveRequest {
    pub path: String,
    pub manual: bool,
}

/// An in-flight async project archive (batch 491): only the
/// destination display string is needed at harvest time.
#[derive(Clone, PartialEq)]
pub(in crate::ameui) struct ArchiveRequest {
    pub dir_display: String,
}

/// An in-flight async MusicXML/MIDI file export (batch 492).
#[derive(Clone, PartialEq)]
pub(in crate::ameui) struct PendingExport {
    pub kind_label: &'static str,
    pub path_display: String,
}include!("mark_project_clean.rs");
include!("backup_restore_progress_view.rs");


fn project_file_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    include!("test_app.rs");
    include!("backup_restore_ui_flow_restores_generation_and_cancels_cleanly.rs");
    include!("export_queue_enqueue_and_execute_writes_mixdown.rs");
    include!("previews_arrange_toolbar_auto_mode.rs");
}
