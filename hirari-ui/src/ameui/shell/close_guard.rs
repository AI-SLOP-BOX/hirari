//! Coordinates explicit saves and transitions that replace the current session.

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
}

impl HirariAmeApp {
    pub(in crate::ameui) fn mark_project_clean(&self) {
        if let Some(core) = self.core.as_ref() {
            self.dirty_baseline.set(Some(core.project_state_revision()));
        }
    }

    pub(in crate::ameui) fn project_dirty(&self) -> bool {
        self.core
            .as_ref()
            .is_some_and(|core| Some(core.project_state_revision()) != self.dirty_baseline.get())
    }

    pub(in crate::ameui) fn write_autosave(&self, core: &HirariCore, path: &Path) {
        // Batch 490: autosaves ride the same core save worker as
        // manual saves (off the poll thread); a busy worker skips
        // this round and the next interval retries.
        if core.project_save_active() {
            return;
        }
        match core.start_project_save(&path.to_string_lossy(), false) {
            Ok(()) => {
                self.save_request.set(Some(SaveRequest {
                    path: path.to_string_lossy().into_owned(),
                    manual: false,
                }));
            }
            Err(error) => {
                log::warn!("session autosave failed: {}: {error}", path.display());
            }
        }
    }

    /// Harvests the finished core save worker (batch 490), run
    /// from the poll before the project-load harvest. Manual
    /// completion stamps path/clean/status and may finish a
    /// pending transition exactly as the synchronous save did;
    /// autosaves only log (their dirty baseline is untouched,
    /// matching the previous synchronous autosave semantics).
    pub(in crate::ameui) fn poll_project_save_harvest(&self, core: &HirariCore) {
        let Some(result) = core.poll_project_save() else {
            return;
        };
        let Some(request) = self.save_request.get() else {
            return;
        };
        self.save_request.set(None);
        match result {
            Ok(()) => {
                if request.manual {
                    self.project_path.replace(Some(request.path.clone()));
                    self.mark_project_clean();
                    self.status
                        .set(format!("SAVED {}", project_file_name(&request.path)));
                    if self.close_confirm.get() && !self.project_work_in_progress() {
                        self.finish_project_transition();
                    }
                } else {
                    log::info!("session autosave written: {}", request.path);
                }
            }
            Err(error) => {
                if request.manual {
                    self.status.set("SAVE FAILED".to_owned());
                    self.set_transport_feedback(
                        "Could not save the project. Use Save As to choose another location."
                            .to_owned(),
                    );
                    self.project_transition.replace(None);
                    self.close_confirm.set(false);
                } else {
                    log::warn!("session autosave failed: {}: {error}", request.path);
                }
            }
        }
    }

    pub(in crate::ameui) fn request_close(&self) {
        self.request_project_transition(ProjectTransition::Close);
    }

    pub(in crate::ameui) fn request_project_transition(&self, action: ProjectTransition) {
        if self.close_confirm.get()
            || self.save_dialog_open.get()
            || self.project_work_in_progress()
        {
            return;
        }
        if self.project_dirty() {
            self.project_transition.replace(Some(action));
            self.close_confirm.set(true);
        } else {
            self.apply_project_transition(action);
        }
    }

    fn project_work_in_progress(&self) -> bool {
        if self.freeze_track_name.get().is_some() {
            return true;
        }
        if self.project_load_request.get().is_some() {
            self.set_transport_feedback(
                "Finish or cancel the project load before leaving this project".to_owned(),
            );
            return true;
        }
        if self.backup_restore_request.get().is_some() {
            self.set_transport_feedback(
                "Finish or cancel the backup restore before leaving this project".to_owned(),
            );
            return true;
        }
        if self.recording_active.get() || self.recording_processing.get() {
            self.set_transport_feedback(
                "Finish the recording before leaving this project".to_owned(),
            );
            return true;
        }
        if self
            .core
            .as_ref()
            .is_some_and(|core| core.project_save_active())
        {
            self.set_transport_feedback(
                "Finish the project save before leaving this project".to_owned(),
            );
            return true;
        }
        let exporting = self.audio_export_busy();
        if exporting {
            self.set_transport_feedback(
                "Finish or cancel the export before leaving this project".to_owned(),
            );
        }
        exporting
    }

    pub(in crate::ameui) fn request_project_save(&self) {
        if self.project_transition_active() {
            return;
        }
        if !self.close_confirm.get() && !self.audio_export_busy() {
            self.save_or_choose_path();
        }
    }

    fn save_or_choose_path(&self) {
        if self.core.is_none() || self.save_dialog_open.get() {
            return;
        }
        let current_path = self.project_path.borrow().clone();
        if let Some(path) = current_path {
            self.save_to_path(path);
            return;
        }
        self.request_project_save_as();
    }

    pub(in crate::ameui) fn request_project_save_as(&self) {
        // A second Save As while the save dialog is already up
        // reports the conflict instead of dead-clicking quietly
        // (the export-card dialog-busy reports' style).
        if self.save_dialog_open.get() {
            self.set_transport_feedback("SAVE AS: ANOTHER FILE DIALOG IS OPEN".to_owned());
            return;
        }
        if self.project_transition_active()
            || self.core.is_none()
            || self.audio_export_busy()
        {
            return;
        }
        self.save_dialog_open.set(true);
        let pending = self.pending_save.clone();
        let project_path = self.project_path.borrow();
        let name = project_path
            .as_deref()
            .map(project_file_name)
            .unwrap_or("Untitled.hirari");
        let dialog = ame_ui::platform::NativeFileDialog::new()
            .set_file_name(name)
            .add_filter("Hirari project", &["hirari"]);
        let dialog = match project_path
            .as_deref()
            .and_then(|path| Path::new(path).parent())
        {
            Some(parent) => dialog.set_directory(parent),
            None => dialog,
        };
        store_dialog_handle(&pending, dialog.save_file_handle());
    }

    pub(in crate::ameui) fn poll_project_dialogs(&self) {
        // Open outcomes drain per launched handle in launch order.
        // While the save dialog is up the open drain is skipped
        // ENTIRELY (round-10 R8): outcomes wait untouched in their
        // handles and consume in order once the save dialog closes.
        // (The open launch guard already refuses a new open launch
        // while the save dialog is open.)
        if !self.save_dialog_open.get() {
            let open_groups = drain_dialog_outcome_groups(&self.pending_open);
            let mut picked = false;
            for (handle, outcomes) in open_groups {
                if picked {
                    // A Picked already requested the transition:
                    // every later drained outcome is discarded with
                    // its handle, never replayed after the load.
                    break;
                }
                for outcome in outcomes {
                    if picked {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            // Discard the rest of THIS handle's queue
                            // and clear the ENTIRE slot (round-10 R2):
                            // a still-pending later handle must not
                            // survive the load (polls early-return
                            // during it) and replay afterwards. Its
                            // dialog thread pushes into a dead handle.
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_open);
                            self.request_project_transition(ProjectTransition::Open(path));
                            picked = true;
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.status.set(format!("LOAD FAILED: {error}"));
                            self.set_transport_feedback(format!("Could not open project: {error}"));
                        }
                    }
                }
            }
        }
        // Save outcomes drain the same way. Every outcome (pick,
        // cancel, error) closes the dialog session, as the old
        // `Some(None)` cancel did.
        let mut saved_pick = false;
        for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_save) {
            if saved_pick {
                break;
            }
            for outcome in outcomes {
                if saved_pick {
                    break;
                }
                self.save_dialog_open.set(false);
                match dialog_picked_path(outcome) {
                    Ok(Some(mut path)) => {
                        // Discard the rest of THIS handle's queue
                        // and clear the ENTIRE slot (round-10 R2, as
                        // for open): no later pending handle replays.
                        discard_dialog_queue(&handle);
                        clear_dialog_slot(&self.pending_save);
                        saved_pick = true;
                        if path.extension().is_none() {
                            path.set_extension("hirari");
                            if !matches!(path.try_exists(), Ok(false)) {
                                self.set_transport_feedback(
                                    "Choose the full file name, including .hirari, to replace an existing project.".to_owned(),
                                );
                                self.confirm_close_cancel();
                                return;
                            }
                        }
                        self.save_to_path(path.to_string_lossy().into_owned());
                    }
                    Ok(None) => {}
                    Err(error) => {
                        self.status.set(format!("SAVE FAILED: {error}"));
                        self.set_transport_feedback(format!("Could not save the project: {error}"));
                    }
                }
            }
        }
        // Score export outcomes drain the same way on their own
        // slot (batch 429 PNG; batch 540 PDF): one pick renders +
        // writes through the offscreen path in the format chosen
        // when the dialog opened; cancel/error close the session
        // loudly.
        if self.score_export_dialog_open.get() {
            let pdf = self.score_export_pdf.get();
            let all_pages = pdf && self.score_export_all_pages.get();
            let vector = pdf && self.score_export_vector.get();
            let format = if pdf { "PDF" } else { "PNG" };
            let mut exported = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_score_export) {
                if exported {
                    break;
                }
                for outcome in outcomes {
                    if exported {
                        break;
                    }
                    self.score_export_dialog_open.set(false);
                    self.score_export_pdf.set(false);
                    self.score_export_all_pages.set(false);
                    self.score_export_vector.set(false);
                    match dialog_picked_path(outcome) {
                        Ok(Some(mut path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_score_export);
                            exported = true;
                            if path.extension().is_none() {
                                path.set_extension(if pdf { "pdf" } else { "png" });
                            }
                            let result = if vector && all_pages {
                                self.export_score_pdf_vector_all(&path)
                            } else if vector {
                                self.export_score_pdf_vector(&path)
                            } else if all_pages {
                                self.export_score_pdf_all(&path)
                            } else if pdf {
                                self.export_score_pdf(&path)
                            } else {
                                self.export_score_png(&path)
                            };
                            match result {
                                Ok(()) => {
                                    self.status.set(format!(
                                        "SCORE {format} EXPORTED: {}",
                                        path.display()
                                    ));
                                    self.set_transport_feedback(format!(
                                        "Score {format} exported: {}",
                                        path.display()
                                    ));
                                }
                                Err(error) => {
                                    self.status.set(format!(
                                        "SCORE {format} EXPORT FAILED: {error}"
                                    ));
                                    self.set_transport_feedback(format!(
                                        "Score {format} export failed: {error}"
                                    ));
                                }
                            }
                        }
                        Ok(None) => {
                            self.status
                                .set(format!("SCORE {format} EXPORT CANCELLED"));
                        }
                        Err(error) => {
                            self.status
                                .set(format!("SCORE {format} EXPORT FAILED: {error}"));
                            self.set_transport_feedback(format!(
                                "Score {format} export failed: {error}"
                            ));
                        }
                    }
                }
            }
        }
        // Center-stem separation outcomes (batch 556): one WAV
        // pick separates beside the input via the core's
        // classical four-stem diagnostic; cancel/error close
        // the session loudly.
        if self.center_stem_dialog_open.get() {
            let mut separated = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_center_stem) {
                if separated {
                    break;
                }
                for outcome in outcomes {
                    if separated {
                        break;
                    }
                    self.center_stem_dialog_open.set(false);
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_center_stem);
                            separated = true;
                            let Some(core) = &self.core else {
                                self.status
                                    .set("CENTER SEPARATION FAILED: no engine".to_owned());
                                continue;
                            };
                            let document: serde_json::Value = serde_json::from_str(
                                &core.separate_four_stems_diagnostic_json(
                                    &path.to_string_lossy(),
                                ),
                            )
                            .unwrap_or_default();
                            if document["ok"].as_bool() == Some(true) {
                                let vocals = document["paths"]["vocals"]
                                    .as_str()
                                    .unwrap_or_default();
                                self.status
                                    .set(format!("CENTER STEMS SEPARATED: {vocals}"));
                                self.set_transport_feedback(
                                    "Center stems separated beside the mix (classical separation)"
                                        .to_owned(),
                                );
                            } else {
                                let error =
                                    document["error"].as_str().unwrap_or("unknown error");
                                self.status
                                    .set(format!("CENTER SEPARATION FAILED: {error}"));
                                self.set_transport_feedback(format!(
                                    "Center separation failed: {error}"
                                ));
                            }
                        }
                        Ok(None) => {
                            self.status.set("CENTER SEPARATION CANCELLED".to_owned());
                        }
                        Err(error) => {
                            self.status
                                .set(format!("CENTER SEPARATION FAILED: {error}"));
                            self.set_transport_feedback(format!(
                                "Center separation failed: {error}"
                            ));
                        }
                    }
                }
            }
        }
    }

    fn save_to_path(&self, path: String) {
        if self.project_transition_active() {
            return;
        }
        let Some(core) = &self.core else { return };
        // Batch 490: the save runs on the core save worker; the
        // poll harvest stamps path/clean/status and may finish a
        // pending transition (see poll_project_save_harvest).
        match core.start_project_save(&path, true) {
            Ok(()) => {
                self.save_request.set(Some(SaveRequest {
                    path,
                    manual: true,
                }));
                self.status.set("SAVING…".to_owned());
            }
            Err(_) => {
                self.status.set("SAVE FAILED".to_owned());
                self.set_transport_feedback(
                    "Could not save the project. Use Save As to choose another location."
                        .to_owned(),
                );
                // Return to the session and show the failure where its status is visible.
                self.project_transition.replace(None);
                self.close_confirm.set(false);
            }
        }
    }

    fn apply_project_transition(&self, action: ProjectTransition) {
        if matches!(action, ProjectTransition::Close) {
            self.exit_requested.set(true);
            return;
        }
        let Some(core) = &self.core else { return };
        let recovered = matches!(&action, ProjectTransition::Recover(_));
        match action {
            ProjectTransition::New => {
                core.new_project();
                self.project_path.replace(None);
                self.untitled_project_name.set("UNTITLED SESSION");
                self.show_genesis.set(true);
                self.status.set("NEW PROJECT".to_owned());
                self.mark_project_clean();
            }
            ProjectTransition::Template(template) => {
                if template == "BLANK" {
                    core.new_project();
                    self.mark_project_clean();
                } else if let Err(error) = create_template_project(core, &template) {
                    self.status.set(format!("TEMPLATE FAILED: {error}"));
                    return;
                }
                self.project_path.replace(None);
                self.untitled_project_name.set(if template == "ELECTRONIC" {
                    "Mesa Bloom"
                } else {
                    "UNTITLED SESSION"
                });
                self.show_genesis.set(false);
                self.status.set(format!("STARTED {template}"));
                if template == "ELECTRONIC" {
                    if let Some(track) =
                        parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
                            core.samples_to_beats(samples)
                        })
                        .into_iter()
                        .find(|track| track.name == "Vocals")
                    {
                        self.piano_track.set(track.id);
                    }
                }
            }
            ProjectTransition::Open(path) | ProjectTransition::Recover(path) => {
                let path_text = path.to_string_lossy();
                let name = project_file_name(&path_text).to_owned();
                match core.start_project_load(&path_text) {
                    Ok(()) => {
                        self.project_load_progress.set((0, 0));
                        self.project_load_cancelling.set(false);
                        self.project_load_request.set(Some((path, recovered)));
                        self.status.set(format!("OPENING {name}"));
                        return;
                    }
                    Err(_) => {
                        self.status.set("LOAD FAILED".to_owned());
                        self.set_transport_feedback(format!(
                            "Could not open {}",
                            project_file_name(&path_text)
                        ));
                        return;
                    }
                }
            }
            ProjectTransition::Close => unreachable!(),
        }
        self.selected_clip.set(None);
        self.recovery_target.set(None);
        self.refresh_arrange_state(core);
    }

    fn finish_project_transition(&self) {
        let action = self.project_transition.take();
        self.close_confirm.set(false);
        if let Some(action) = action {
            self.apply_project_transition(action);
        }
    }

    pub(in crate::ameui) fn poll_project_load(&self, core: &HirariCore) -> bool {
        let Some((path, recovered)) = self.project_load_request.get() else {
            return false;
        };
        if let Some(result) = core.poll_project_load() {
            self.project_load_request.set(None);
            self.project_load_progress.set((0, 0));
            self.project_load_cancelling.set(false);
            let path_text = path.to_string_lossy().into_owned();
            match result {
                Ok(()) => {
                    if recovered {
                        self.project_path.replace(None);
                        self.untitled_project_name.set("RECOVERED PROJECT");
                        self.dirty_baseline.set(None);
                        self.status.set("RECOVERED PROJECT".to_owned());
                        self.set_transport_feedback(
                            "Recovered project. Choose Save to keep a working copy.".to_owned(),
                        );
                    } else {
                        self.status
                            .set(format!("OPENED {}", project_file_name(&path_text)));
                        self.project_path.replace(Some(path_text.clone()));
                        self.mark_project_clean();
                    }
                    self.show_genesis.set(false);
                    self.selected_clip.set(None);
                    self.recovery_target.set(None);
                    self.refresh_arrange_state(core);
                }
                Err(error) => {
                    if error.to_string().contains("cancelled") {
                        self.status.set("LOAD CANCELLED".to_owned());
                        self.set_transport_feedback(
                            "Project load cancelled. The current project is unchanged.".to_owned(),
                        );
                    } else {
                        self.status.set("LOAD FAILED".to_owned());
                        self.set_transport_feedback(format!(
                            "Could not open {}: {error}",
                            project_file_name(&path_text)
                        ));
                    }
                    self.refresh_arrange_state(core);
                }
            }
        } else if let Some(progress) = core.project_load_progress() {
            self.project_load_progress.set(progress);
        }
        true
    }

    pub(in crate::ameui) fn cancel_project_load(&self) {
        if self.project_load_request.get().is_none() {
            return;
        }
        if self
            .core
            .as_ref()
            .is_some_and(|core| core.cancel_project_load())
        {
            self.project_load_cancelling.set(true);
        } else {
            self.set_transport_feedback("Project load cancel FAILED".to_owned());
        }
    }

    pub(in crate::ameui) fn project_load_progress_view(&self, name: String) -> View {
        let cancelling = self.project_load_cancelling.get();
        let (done, total) = self.project_load_progress.get();
        let percent = if total > 0 {
            (done.saturating_mul(100) / total).min(100) as u8
        } else {
            0
        };
        View::Card(vec![
            View::Text(if cancelling {
                format!("Cancelling load of {name}…")
            } else if total > 0 {
                format!("Opening {name}… ({done}/{total})")
            } else {
                format!("Opening {name}…")
            })
            .font_size(15),
            View::ProgressBar(percent),
            View::HStack(vec![
                View::Spacer,
                ButtonView::new("Cancel")
                    .content(
                        View::Center(vec![View::Text("Cancel".to_owned())])
                            .frame(Some(64), Some(20)),
                    )
                    .action_id("project_load.cancel")
                    .secondary()
                    .disabled(cancelling)
                    .into(),
            ]),
        ])
        .frame(Some(400), None)
    }

    /// True while a load or backup-restore worker owns the Core.
    /// Gates that must not run mid-transition check this instead of
    /// either request alone.
    pub(in crate::ameui) fn project_transition_active(&self) -> bool {
        self.project_load_request.get().is_some() || self.backup_restore_request.get().is_some()
    }

    pub(in crate::ameui) fn refresh_backup_candidates(&self, core: &HirariCore) {
        let Some(path) = self.project_path.borrow().clone() else {
            self.backup_generations.set(Vec::new());
            return;
        };
        let candidates =
            serde_json::from_str::<serde_json::Value>(&core.recovery_candidates_json(&path))
                .ok()
                .and_then(|value| value.as_array().cloned())
                .unwrap_or_default();
        self.backup_generations.set(
            candidates
                .iter()
                .filter_map(|candidate| {
                    Some((
                        candidate.get("generation")?.as_u64()? as u32,
                        candidate.get("bytes")?.as_u64()?,
                        candidate.get("modified_unix_seconds")?.as_u64()?,
                    ))
                })
                .collect(),
        );
    }

    pub(in crate::ameui) fn start_backup_restore(&self, generation: u32) {
        if self.project_transition_active() {
            return;
        }
        if self.project_dirty() {
            self.set_transport_feedback(
                "Save or discard changes before restoring a backup".to_owned(),
            );
            return;
        }
        let Some(core) = &self.core else { return };
        let Some(path) = self.project_path.borrow().clone() else {
            return;
        };
        match core.start_project_backup_restore(&path, generation) {
            Ok(()) => {
                // The restore is queued: any armed confirm for this
                // project is consumed, whatever started it.
                clear_backup_pending_restore(&path);
                self.backup_restore_cancelling.set(false);
                self.backup_restore_progress.set((0, 0));
                self.backup_restore_request
                    .set(Some((std::path::PathBuf::from(path), generation)));
                self.status.set(format!("RESTORING BACKUP {generation}"));
            }
            Err(error) => {
                self.status.set("RESTORE FAILED".to_owned());
                self.set_transport_feedback(format!(
                    "Could not restore backup generation {generation}: {error}"
                ));
            }
        }
    }

    pub(in crate::ameui) fn cancel_backup_restore(&self) {
        if self.backup_restore_request.get().is_none() {
            return;
        }
        if self
            .core
            .as_ref()
            .is_some_and(|core| core.cancel_backup_restore())
        {
            self.backup_restore_cancelling.set(true);
        } else {
            self.set_transport_feedback("Backup restore cancel FAILED".to_owned());
        }
    }

    pub(in crate::ameui) fn poll_backup_restore(&self, core: &HirariCore) -> bool {
        let Some((_, generation)) = self.backup_restore_request.get() else {
            return false;
        };
        if let Some(result) = core.poll_backup_restore() {
            self.backup_restore_request.set(None);
            self.backup_restore_cancelling.set(false);
            self.backup_restore_progress.set((0, 0));
            match result {
                Ok(()) => {
                    // The restored generation differs from the file on
                    // disk until saved, mirroring the recovered-load
                    // contract (dirty baseline cleared).
                    self.dirty_baseline.set(None);
                    self.status.set(format!("RESTORED BACKUP {generation}"));
                    self.set_transport_feedback(
                        "Backup restored. Save to keep this version.".to_owned(),
                    );
                    self.selected_clip.set(None);
                    self.recovery_target.set(None);
                    self.refresh_arrange_state(core);
                }
                Err(error) => {
                    if error.to_string().contains("cancelled") {
                        self.status.set("RESTORE CANCELLED".to_owned());
                        self.set_transport_feedback(
                            "Backup restore cancelled. The current project is unchanged."
                                .to_owned(),
                        );
                    } else {
                        self.status.set("RESTORE FAILED".to_owned());
                        self.set_transport_feedback(format!(
                            "Could not restore backup generation {generation}: {error}"
                        ));
                    }
                }
            }
        } else if let Some(progress) = core.backup_restore_progress() {
            self.backup_restore_progress.set(progress);
        }
        true
    }

    pub(in crate::ameui) fn backup_restore_progress_view(&self, generation: u32) -> View {
        let cancelling = self.backup_restore_cancelling.get();
        let (done, total) = self.backup_restore_progress.get();
        let percent = if total > 0 {
            (done.saturating_mul(100) / total).min(100) as u8
        } else {
            0
        };
        View::Card(vec![
            View::Text(if cancelling {
                format!("Cancelling backup restore (generation {generation})…")
            } else if total > 0 {
                format!("Restoring backup generation {generation}… ({done}/{total})")
            } else {
                format!("Restoring backup generation {generation}…")
            })
            .font_size(15),
            View::ProgressBar(percent),
            View::HStack(vec![
                View::Spacer,
                ButtonView::new("Cancel")
                    .content(
                        View::Center(vec![View::Text("Cancel".to_owned())])
                            .frame(Some(64), Some(20)),
                    )
                    .action_id("backup_restore.cancel")
                    .secondary()
                    .disabled(cancelling)
                    .into(),
            ]),
        ])
        .frame(Some(400), None)
    }

    pub(in crate::ameui) fn backup_recovery_card_view(&self) -> View {
        let mut rows = vec![View::Text("PROJECT BACKUPS".to_owned()).font_size(15)];
        let project_path = self.project_path.borrow().clone();
        if project_path.is_none() {
            rows.push(View::Caption(
                "Open a project to see its backup generations.".to_owned(),
            ));
        } else if self.backup_generations.get().is_empty() {
            rows.push(View::Caption(
                "No backup generations for this project yet — they appear after the second save."
                    .to_owned(),
            ));
        } else {
            let transition_active = self.project_transition_active();
            // The card's rows carry only generation/bytes/modified
            // (see `refresh_backup_candidates`); no generation is
            // marked as the current project file — generations are
            // previous saves (`{project}.bak.{generation}`), so there
            // is no identifiable current-equivalent row to disable.
            let generations = self.backup_generations.get();
            let path_key = project_path.clone().unwrap_or_default();
            // A pending generation that has rotated out of the list
            // is no longer armable or confirmable.
            let pending = backup_pending_restore(&path_key)
                .filter(|pending| generations.iter().any(|(g, _, _)| g == pending));
            for (generation, bytes, modified) in &generations {
                let is_pending = pending == Some(*generation);
                let arm_path = path_key.clone();
                let arm_generation = *generation;
                let arm_button = ButtonView::new("Restore")
                    .action_id(format!("project.backup_arm.{arm_generation}"))
                    .tooltip("Restore this generation after confirmation")
                    .disabled(transition_active)
                    .on_press(move |_| {
                        if !transition_active {
                            set_backup_pending_restore(&arm_path, arm_generation);
                        }
                    });
                let arm_button: View = if is_pending {
                    arm_button.primary().into()
                } else {
                    arm_button.secondary().into()
                };
                rows.push(View::HStack(vec![
                    View::Caption(format!(
                        "Generation {generation} · {} · saved {modified}",
                        backup_generation_size_label(*bytes)
                    )),
                    arm_button,
                    View::Caption(if is_pending {
                        "PENDING".to_owned()
                    } else {
                        String::new()
                    }),
                ]));
            }
            // Confirm row (the versions-card shape, inline): honest
            // restore semantics from the verified core path — the
            // worker copies the current on-disk project file to
            // `{path}.before-restore` before attempting the restore,
            // then loads the generation in place of the open project;
            // the restored generation differs from the file on disk
            // until saved. `start_backup_restore` additionally
            // refuses while the project is dirty. Alongside the
            // size/timestamp text, the armed generation carries a
            // read-only content diff of the generation against the
            // saved project file (the core's backup-diff diagnostic,
            // cached per paint key) — computed from the on-disk
            // files regardless of dirty state, since a diff mutates
            // nothing, and captioned as "vs saved file" for exactly
            // that reason.
            if let Some(generation) = pending {
                if let Some(&(_, bytes, modified)) =
                    generations.iter().find(|(g, _, _)| *g == generation)
                {
                    let current_metadata = std::fs::metadata(&path_key)
                        .ok()
                        .filter(|meta| meta.is_file());
                    let file_name = project_file_name(&path_key).to_owned();
                    let mut confirm_text = format!(
                        "Restore generation {generation} ({} · saved {modified})? ",
                        backup_generation_size_label(bytes)
                    );
                    if current_metadata.is_some() {
                        confirm_text.push_str(&format!(
                        "The current project file is copied to {file_name}.before-restore first. "
                    ));
                    }
                    confirm_text.push_str(
                        "The generation then loads in place of the open project and differs \
                     from the file on disk until saved.",
                    );
                    if let Some(metadata) = &current_metadata {
                        let current_modified = metadata
                            .modified()
                            .ok()
                            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|duration| duration.as_secs())
                            .unwrap_or_default();
                        confirm_text.push_str(&format!(
                            " Current file: {} · modified {}.",
                            backup_generation_size_label(metadata.len()),
                            current_modified
                        ));
                    }
                    if self.project_dirty() {
                        confirm_text.push_str(
                            " Unsaved changes are present — save or discard them first; \
                         restore is refused while dirty.",
                        );
                    }
                    rows.push(View::Caption(confirm_text));
                    let (current_modified, current_len) = match &current_metadata {
                        Some(metadata) => (
                            metadata
                                .modified()
                                .ok()
                                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|duration| duration.as_secs())
                                .unwrap_or_default(),
                            metadata.len(),
                        ),
                        None => (0, 0),
                    };
                    let diff_caption = match &self.core {
                        Some(core) => backup_diff_caption(&cached_backup_diff(
                            core,
                            &path_key,
                            generation,
                            current_modified,
                            current_len,
                        )),
                        None => "Diff vs saved file unavailable (engine_unavailable)".to_owned(),
                    };
                    rows.push(View::Caption(diff_caption));
                    let cancel_path = path_key.clone();
                    let cancel_button = ButtonView::new("Cancel")
                        .action_id("project.backup_restore_cancel")
                        .tooltip("Keep the current project unchanged")
                        .secondary()
                        .disabled(transition_active)
                        .on_press(move |_| clear_backup_pending_restore(&cancel_path));
                    let confirm_path = path_key.clone();
                    // Carrying the existing restore action is what
                    // executes the unchanged `start_backup_restore` path;
                    // its press only disarms the pending state.
                    let confirm_button = ButtonView::new("Confirm restore")
                        .action_id(format!("project.restore_backup.{generation}"))
                        .tooltip(format!("Restore generation {generation} now"))
                        .destructive()
                        .disabled(transition_active)
                        .on_press(move |_| clear_backup_pending_restore(&confirm_path));
                    rows.push(View::HStack(vec![
                        cancel_button.into(),
                        confirm_button.into(),
                    ]));
                }
            }
        }
        View::Card(rows)
    }

    pub(in crate::ameui) fn confirm_close_save(&self) {
        if self.close_confirm.get() && !self.project_work_in_progress() {
            self.save_or_choose_path();
        }
    }

    pub(in crate::ameui) fn confirm_close_discard(&self) {
        if self.close_confirm.get()
            && !self.save_dialog_open.get()
            && !self.project_work_in_progress()
        {
            self.finish_project_transition();
        }
    }

    pub(in crate::ameui) fn confirm_close_cancel(&self) {
        if !self.save_dialog_open.get() {
            self.project_transition.replace(None);
            self.close_confirm.set(false);
        }
    }

    pub(in crate::ameui) fn with_project_confirmation(&self, base: View) -> View {
        if !self.close_confirm.get() {
            return base;
        }
        let message = match self.project_transition.borrow().as_ref() {
            Some(ProjectTransition::Close) => "Save your changes before closing Hirari?",
            Some(ProjectTransition::Open(_) | ProjectTransition::Recover(_)) => {
                "Save your changes before opening another project?"
            }
            _ => "Save your changes before starting a new project?",
        };
        let busy = self.save_dialog_open.get();
        let dialog = View::Card(vec![View::VStack(vec![
            View::Text("Unsaved changes".to_owned()).font_size(16),
            View::Caption(message.to_owned()),
            View::HStack(vec![
                View::Spacer,
                ButtonView::new("Cancel")
                    .content(
                        View::Center(vec![View::Text("Cancel".to_owned())])
                            .frame(Some(58), Some(20)),
                    )
                    .action_id("close.cancel")
                    .secondary()
                    .disabled(busy)
                    .into(),
                ButtonView::new("Discard")
                    .content(
                        View::Center(vec![View::Text("Discard".to_owned())])
                            .frame(Some(62), Some(20)),
                    )
                    .action_id("close.discard")
                    .destructive()
                    .disabled(busy)
                    .into(),
                ButtonView::new("Save")
                    .content(
                        View::Center(vec![View::Text("Save".to_owned())]).frame(Some(58), Some(20)),
                    )
                    .action_id("close.save")
                    .disabled(busy)
                    .into(),
            ]),
        ])]);
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![dialog.frame(Some(420), None)])),
            dismiss_action_id: Some("close.cancel".to_owned()),
        }
    }
}

fn project_file_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> HirariAmeApp {
        let context = ame_ui::app::StateContext::default();
        create_app(&context, None, None)
    }

    /// Batch 490: saves are async now; pump the harvest until the
    /// request clears (bounded, so a wedged worker fails loudly).
    fn finish_save(app: &HirariAmeApp, core: &HirariCore) {
        for _ in 0..500 {
            if app.save_request.get().is_none() && !core.project_save_active() {
                return;
            }
            app.poll_project_save_harvest(core);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("async save never harvested");
    }

    #[test]
    fn a_mutated_project_guards_close_until_saved() {
        let app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        assert!(!app.project_dirty(), "a fresh project starts clean");
        // Any layout mutation diverges the generation from the baseline.
        core.add_track(0);
        assert!(app.project_dirty(), "a layout mutation must count as dirty");

        // A durable save re-syncs the baseline and the close exits directly.
        let path =
            std::env::temp_dir().join(format!("hirari-close-guard-{}.hirari", std::process::id()));
        assert!(
            core.save_project(path.to_str().unwrap()),
            "offline save must succeed"
        );
        app.mark_project_clean();
        assert!(!app.project_dirty());
        app.request_close();
        assert!(
            !app.close_confirm.get() && app.exit_requested.get(),
            "a clean project must exit without the confirm overlay"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_dirty_project_raises_the_confirm_overlay_and_cancel_keeps_the_app() {
        let app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        core.add_track(0);
        app.request_close();
        assert!(
            app.close_confirm.get() && !app.exit_requested.get(),
            "a dirty close must veto and raise the overlay"
        );
        app.confirm_close_cancel();
        assert!(!app.close_confirm.get() && !app.exit_requested.get());
    }

    #[test]
    fn discard_confirms_the_exit_without_saving() {
        let app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        core.add_track(0);
        app.request_close();
        app.confirm_close_discard();
        assert!(app.exit_requested.get() && !app.close_confirm.get());
    }

    #[test]
    fn overlay_buttons_route_through_action_invoked_events() {
        let mut app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        // The overlay buttons carry only action ids; the single close-guard
        // implementations must fire through on_event — not view-layer
        // closures — so this pins the exact event contract the runtime uses.
        let invoked = |action_id: &str| ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        };

        // CANCEL keeps the app open and clears the overlay.
        core.add_track(0);
        app.request_close();
        app.on_event(&invoked("close.cancel"));
        assert!(!app.close_confirm.get() && !app.exit_requested.get());

        // DISCARD exits without saving.
        app.request_close();
        app.on_event(&invoked("close.discard"));
        assert!(app.exit_requested.get() && !app.close_confirm.get());
    }

    fn fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-project-transition-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    fn finish_project_load(app: &HirariAmeApp, core: &hirari_core_bridge::HirariCore) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while app.project_load_request.get().is_some() {
            app.poll_project_load(core);
            assert!(
                std::time::Instant::now() < deadline,
                "project load did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
    }

    /// Every painted text/caption in the harness tree, so caption
    /// assertions read what the user sees rather than the
    /// view-build inputs. Delegates to upstream `texts()` (#132),
    /// which also covers SelectableText/TextWeighted/Markdown.
    fn backup_harness_texts(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> Vec<String> {
        harness.texts()
    }

    #[test]
    fn backup_diff_parse_and_caption_name_sections_count_and_failure_code() {
        let diff = parse_backup_diff(
            "{\"ok\":true,\"operation\":\"project_backup_diff\",\"from\":\"backup:1\",\
             \"to\":\"saved_file\",\"generation\":1,\"changed_sections\":[\"tracks\"],\
             \"change_count\":2,\"changes\":[{\"section\":\"tracks\",\"operation\":\"changed\",\
             \"entity_id\":\"1\"}]}",
        );
        assert_eq!(
            backup_diff_caption(&diff),
            "Diff vs saved file: tracks (2 changes)"
        );

        let empty = parse_backup_diff(
            "{\"ok\":true,\"changed_sections\":[],\"change_count\":0,\"changes\":[]}",
        );
        assert_eq!(
            backup_diff_caption(&empty),
            "Diff vs saved file: no sections differ (0 changes)"
        );

        let failed = parse_backup_diff("{\"ok\":false,\"code\":\"backup_corrupt\"}");
        assert_eq!(
            backup_diff_caption(&failed),
            "Diff vs saved file unavailable (backup_corrupt)"
        );
    }

    #[test]
    fn autosave_keeps_tempo_edits_dirty_and_close_save_updates_the_named_file() {
        let dir = fixture_dir();
        let project = dir.join("project.hirari");
        let autosave = dir.join("autosave.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        app.save_to_path(project.to_str().unwrap().to_owned());
        finish_save(&app, &core);
        assert!(!app.project_dirty());
        let original = std::fs::read(&project).unwrap();
        assert!(core.set_tempo(131.0));
        assert!(
            app.project_dirty(),
            "tempo changes must trigger a save prompt"
        );

        app.write_autosave(&core, &autosave);
        finish_save(&app, &core);
        assert!(autosave.is_file());
        assert_eq!(std::fs::read(&project).unwrap(), original);
        invoke(&mut app, "window.close");
        assert!(app.close_confirm.get());
        invoke(&mut app, "close.save");
        finish_save(&app, &core);
        assert!(app.exit_requested.get());
        assert!(!app.project_dirty());
        assert_ne!(std::fs::read(&project).unwrap(), original);
        assert!(core.load_project(project.to_str().unwrap()));
        assert_eq!(core.get_tempo(), 131.0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_dialog_cancel_keeps_edits_and_save_then_open_loads_the_requested_project() {
        let dir = fixture_dir();
        let target = dir.join("open.hirari");
        let save_as = dir.join("working copy");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert!(core.save_project(target.to_str().unwrap()));
        assert_ne!(core.add_audio_track(), 0);
        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(target));
        app.poll_project_dialogs();
        assert!(app.close_confirm.get());

        // Exercise both native file-picker results without opening an OS dialog.
        app.save_dialog_open.set(true);
        push_dialog_outcome(&app.pending_save, DialogOutcome::Cancelled);
        app.poll_project_dialogs();
        assert!(!app.save_dialog_open.get());
        assert!(app.close_confirm.get());
        assert!(app.project_dirty());

        app.save_dialog_open.set(true);
        push_dialog_outcome(&app.pending_save, DialogOutcome::Picked(save_as.clone()));
        app.poll_project_dialogs();
        finish_save(&app, &core);
        finish_project_load(&app, &core);
        assert!(!app.close_confirm.get());
        assert!(!app.project_dirty());
        assert!(!app.exit_requested.get());
        assert!(app.tracks.get().is_empty());
        assert!(core.load_project(save_as.with_extension("hirari").to_str().unwrap()));
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_as_reports_while_another_file_dialog_is_open() {
        let app = test_app();
        app.save_dialog_open.set(true);
        app.request_project_save_as();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("SAVE AS: ANOTHER FILE DIALOG IS OPEN"),
            "a Save As behind the open save dialog must report the conflict"
        );
        assert!(
            !dialog_slot_pending(&app.pending_save),
            "no second save dialog may launch behind the open one"
        );
        assert!(
            app.save_dialog_open.get(),
            "the open dialog session stays owned by the first launch"
        );
    }

    #[test]
    fn two_picked_open_outcomes_on_one_handle_request_one_transition() {
        let dir = fixture_dir();
        let target = dir.join("open.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert!(core.save_project(target.to_str().unwrap()));
        assert_ne!(core.add_audio_track(), 0);
        // Two picks queued on the same (synthetic) handle: the
        // first requests the (dirty-guarded) transition, the rest
        // of that handle's queue is discarded with it.
        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(target.clone()));
        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(target.clone()));
        app.poll_project_dialogs();
        assert!(app.close_confirm.get(), "dirty project must confirm first");
        app.confirm_close_discard();
        finish_project_load(&app, &core);
        assert!(app.tracks.get().is_empty());

        // The second pick must not replay as another open after
        // the load settled.
        app.poll_project_dialogs();
        assert!(!app.close_confirm.get());
        assert!(app.project_load_request.get().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_outcome_waits_undrained_while_the_save_dialog_is_open() {
        let dir = fixture_dir();
        let target = dir.join("open.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert!(core.save_project(target.to_str().unwrap()));
        app.mark_project_clean();
        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(target));

        // Round-10 R8: the open drain is skipped entirely while the
        // save dialog is up — the outcome waits untouched in its
        // handle (no drain, so no requeue bookkeeping) and nothing
        // is consumed under the transition guard.
        app.save_dialog_open.set(true);
        app.poll_project_dialogs();
        assert!(app.save_dialog_open.get());
        assert!(
            !app.close_confirm.get() && app.project_load_request.get().is_none(),
            "the open outcome must wait undrained while the save dialog is open"
        );
        assert!(
            dialog_slot_pending(&app.pending_open),
            "the open handle must still be queued, untouched"
        );
        assert_eq!(app.pending_open.borrow().len(), 1);

        // Once the save dialog closes, the waiting outcome drives
        // the open on the next poll — none lost.
        app.save_dialog_open.set(false);
        app.poll_project_dialogs();
        assert!(
            app.project_load_request.get().is_some(),
            "the waited open outcome must drive the load once the save dialog closes"
        );
        finish_project_load(&app, &core);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_second_open_handle_is_cleared_when_the_first_pick_consumes() {
        let dir = fixture_dir();
        let first = dir.join("first.hirari");
        let second = dir.join("second.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert!(core.save_project(first.to_str().unwrap()));
        assert!(core.save_project(second.to_str().unwrap()));
        app.mark_project_clean();

        // Two launched open dialogs: the first completes now, the
        // second is still pending when the pick consumes.
        let first_handle = FileDialogHandle::new();
        let second_handle = FileDialogHandle::new();
        let second_completion = second_handle.clone();
        store_dialog_handle(&app.pending_open, first_handle.clone());
        store_dialog_handle(&app.pending_open, second_handle);
        first_handle.push(DialogOutcome::Picked(first.clone()));

        app.poll_project_dialogs();
        assert!(
            app.project_load_request.get().is_some(),
            "the first pick must drive its load"
        );
        assert!(
            !dialog_slot_pending(&app.pending_open),
            "consuming a pick clears the ENTIRE slot, pending handles included"
        );
        finish_project_load(&app, &core);

        // The still-pending second dialog completes only now, after
        // the load (its thread pushes into the orphaned handle).
        // It must replay no second transition.
        second_completion.push(DialogOutcome::Picked(second));
        app.poll_project_dialogs();
        assert!(!app.close_confirm.get());
        assert!(
            app.project_load_request.get().is_none(),
            "the orphaned second completion must not start another load"
        );
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first.to_str().unwrap()),
            "the first project stays open"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_second_save_handle_is_cleared_when_the_first_pick_consumes() {
        let dir = fixture_dir();
        let first = dir.join("first copy");
        let second = dir.join("second copy");
        let mut app = test_app();
        app.save_dialog_open.set(true);
        let first_handle = FileDialogHandle::new();
        let second_handle = FileDialogHandle::new();
        let second_completion = second_handle.clone();
        store_dialog_handle(&app.pending_save, first_handle.clone());
        store_dialog_handle(&app.pending_save, second_handle);
        first_handle.push(DialogOutcome::Picked(first.clone()));

        app.poll_project_dialogs();
        finish_save(&app, app.core.as_ref().expect("core"));
        assert!(!app.save_dialog_open.get());
        let first_saved = first.with_extension("hirari");
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first_saved.to_str().unwrap())
        );
        assert!(
            !dialog_slot_pending(&app.pending_save),
            "consuming a save pick clears the ENTIRE slot"
        );

        second_completion.push(DialogOutcome::Picked(second.clone()));
        app.poll_project_dialogs();
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first_saved.to_str().unwrap()),
            "the orphaned second completion must not save elsewhere"
        );
        assert!(!second.with_extension("hirari").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn second_picked_save_outcome_on_one_handle_is_discarded() {
        let dir = fixture_dir();
        let first = dir.join("first copy");
        let second = dir.join("second copy");
        let mut app = test_app();
        app.save_dialog_open.set(true);
        push_dialog_outcome(&app.pending_save, DialogOutcome::Picked(first.clone()));
        push_dialog_outcome(&app.pending_save, DialogOutcome::Picked(second.clone()));
        app.poll_project_dialogs();
        finish_save(&app, app.core.as_ref().expect("core"));
        assert!(!app.save_dialog_open.get());
        let first_saved = first.with_extension("hirari");
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first_saved.to_str().unwrap())
        );

        // The second pick on the same handle was discarded with
        // the first: a later poll must not save there instead.
        app.poll_project_dialogs();
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first_saved.to_str().unwrap())
        );
        assert!(!second.with_extension("hirari").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_button_launch_defers_to_an_open_save_dialog() {
        let mut app = test_app();
        app.show_genesis.set(false);
        app.save_dialog_open.set(true);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("project.open")
            .expect("open button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            harness.app().pending_open.borrow().is_empty(),
            "the open launch must early-return while the save dialog is open"
        );
    }

    #[test]
    fn open_button_reports_while_another_file_dialog_is_open() {
        // The project-bar Open button already refuses a launch behind
        // the open save dialog; it must report that refusal on the
        // transport feedback line (the Save As / export / video cards'
        // dialog-busy reports' style) instead of dead-clicking quietly,
        // and it must still launch no second dialog behind the open one.
        let mut app = test_app();
        app.show_genesis.set(false);
        app.save_dialog_open.set(true);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("project.open")
            .expect("open button must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("OPEN PROJECT: ANOTHER FILE DIALOG IS OPEN"),
            "a busy Open click must report the dialog conflict"
        );
        assert!(
            harness.app().pending_open.borrow().is_empty(),
            "the open launch must not stack a dialog behind the save dialog"
        );
        assert!(
            harness.app().save_dialog_open.get(),
            "the open dialog session stays owned by the save dialog"
        );
    }

    #[test]
    fn video_load_launch_defers_to_a_pending_video_load() {
        let mut app = test_app();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        // A video-load dialog is already pending in the slot.
        store_dialog_handle(&app.pending_video_load, FileDialogHandle::new());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("video.load")
            .expect("video load button must paint");
        // Disabled while pending; even if the harness fires the
        // press, the launch guard must append no second handle.
        let _ = harness.click_button(button);
        assert_eq!(
            harness.app().pending_video_load.borrow().len(),
            1,
            "a second video-load launch must not stack behind the pending one"
        );
    }

    #[test]
    fn failed_save_and_export_keep_the_pending_editor_open() {
        let dir = fixture_dir();
        let blocked = dir.join("blocked");
        std::fs::write(&blocked, b"an existing file").unwrap();
        let bad_destination = blocked.join("project.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        let id = core.add_audio_track();
        assert_ne!(id, 0);
        app.project_path
            .replace(Some(bad_destination.to_string_lossy().into_owned()));

        app.stem_export_active.set(true);
        invoke(&mut app, "spotlight.new project");
        assert!(!app.close_confirm.get());
        assert!(app.transport_feedback.get().unwrap().contains("export"));
        app.stem_export_active.set(false);
        invoke(&mut app, "spotlight.new project");
        assert!(app.close_confirm.get());
        invoke(&mut app, "close.save");
        finish_save(&app, &core);
        assert!(app.project_dirty());
        assert!(!app.exit_requested.get());
        assert!(app
            .transport_feedback
            .get()
            .unwrap()
            .contains("Could not save"));
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get()[0].id, id);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovered_project_prompts_for_its_own_save_path() {
        let dir = fixture_dir();
        let recovery = dir.join("recovery.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert_ne!(core.add_audio_track(), 0);
        assert!(core.save_project_autosave(recovery.to_str().unwrap()));
        core.new_project();
        app.mark_project_clean();
        app.recovery_notice = Some(recovery);
        invoke(&mut app, "project.recover");
        finish_project_load(&app, &core);
        assert!(app.project_path.borrow().is_none());
        assert!(app.project_dirty());
        assert_eq!(app.tracks.get().len(), 1);
        app.request_close();
        assert!(app.close_confirm.get());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_async_open_keeps_the_previous_project() {
        let dir = fixture_dir();
        let missing = dir.join("missing.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.mark_project_clean();
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), 1);

        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(missing));
        app.poll_project_dialogs();
        finish_project_load(&app, &core);

        assert_eq!(app.status.get(), "LOAD FAILED");
        assert!(app.project_path.borrow().is_none());
        assert_eq!(
            app.tracks.get().len(),
            1,
            "previous project must stay intact"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn previews_confirmation_over_the_start_screen() {
        let Ok(output) = std::env::var("HIRARI_PROJECT_CONFIRM_SHOT") else {
            return;
        };
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert_ne!(core.add_audio_track(), 0);
        invoke(&mut app, "genesis.template.BLANK");
        assert!(app.show_genesis.get() && app.close_confirm.get());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(harness.find_button("Discard").is_some());
        harness.render_frame_png(Path::new(&output)).unwrap();
    }

    #[test]
    fn previews_project_load_overlay_without_workspace() {
        let Ok(output) = std::env::var("HIRARI_PROJECT_LOAD_SHOT") else {
            return;
        };
        let app = test_app();
        app.project_load_request
            .set(Some((std::path::PathBuf::from("fixture.hirari"), false)));
        app.project_load_progress.set((3, 10));
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("Cancel").is_some(),
            "load overlay foreground must paint its Cancel button"
        );
        harness.render_frame_png(Path::new(&output)).unwrap();
    }

    #[test]
    fn previews_backup_restore_overlay() {
        let Ok(output) = std::env::var("HIRARI_BACKUP_RESTORE_SHOT") else {
            return;
        };
        let app = test_app();
        app.backup_restore_request
            .set(Some((std::path::PathBuf::from("fixture.hirari"), 1)));
        app.backup_restore_progress.set((2, 3));
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("Cancel").is_some(),
            "restore overlay foreground must paint its Cancel button"
        );
        harness.render_frame_png(Path::new(&output)).unwrap();
    }

    #[test]
    fn project_load_guards_canvas_queries() {
        let mut app = test_app();
        let core = app.core.as_ref().expect("headless core must initialize");
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(core);
        assert!(!app.tracks.get().is_empty());

        // Baseline (no load): the arrange overview cursor is
        // unconditional and the arrange a11y list carries the track.
        assert!(app.canvas_cursor("arrange_overview", 0.0, 0.0).is_some());
        assert!(!app.canvas_accessibility_items("arrange").is_empty());
        // Consume the seen-state snapshots once (poll-time now) so
        // later comparisons are stable.
        app.refresh_canvas_scene_revisions();
        let settled_revision = app.canvas_scene_revision("arrange");
        assert!(settled_revision.is_some());

        app.project_load_request
            .set(Some((std::path::PathBuf::from("fixture.hirari"), false)));
        assert_eq!(app.canvas_cursor("arrange_overview", 0.0, 0.0), None);
        assert!(app.canvas_accessibility_items("arrange").is_empty());
        assert_eq!(app.canvas_scene_revision("arrange"), None);
        assert!(app.canvas_scene_dirty("arrange"));

        // The transition guard must not consume seen-state: flip the
        // layout counter while loading and run the poll-time refresh;
        // the revision must stay settled until the first post-load
        // refresh bumps it.
        app.dirty_layout
            .set(app.dirty_layout_seen.get().wrapping_add(1));
        app.refresh_canvas_scene_revisions();
        app.project_load_request.set(None);
        assert_eq!(app.canvas_scene_revision("arrange"), settled_revision);
        app.refresh_canvas_scene_revisions();
        assert_ne!(app.canvas_scene_revision("arrange"), settled_revision);
        assert!(!app.canvas_scene_dirty("arrange"));
        assert!(app.canvas_cursor("arrange_overview", 0.0, 0.0).is_some());
        assert!(!app.canvas_accessibility_items("arrange").is_empty());

        // During a freeze the workspace stays visible (and keeps
        // drawing), but pointer interaction is suspended, so the
        // cursor must not advertise interactive affordances.
        app.freeze_track_name.set(Some("Track 1".to_owned()));
        assert_eq!(app.canvas_cursor("arrange_overview", 0.0, 0.0), None);
        app.freeze_track_name.set(None);
        assert!(app.canvas_cursor("arrange_overview", 0.0, 0.0).is_some());
    }

    #[test]
    fn backup_restore_ui_flow_restores_generation_and_cancels_cleanly() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let dir = fixture_dir();
        let path = dir.join("restore-flow.hirari");
        let path_text = path.to_string_lossy().into_owned();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "gen-one"));
        assert!(core.save_project(&path_text));
        assert!(core.set_track_name(track, "gen-two"));
        assert!(core.save_project(&path_text));
        app.project_path.replace(Some(path_text));
        app.mark_project_clean();

        app.refresh_backup_candidates(&core);
        assert!(
            app.backup_generations.get().iter().any(|(g, _, _)| *g == 1),
            "generation 1 must be listed after two saves"
        );

        app.start_backup_restore(1);
        assert_eq!(
            app.backup_restore_request.get(),
            Some((path.clone(), 1)),
            "restore must be queued"
        );
        // A second start while active is a no-op.
        app.start_backup_restore(1);
        assert_eq!(app.backup_restore_request.get(), Some((path.clone(), 1)));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while app.backup_restore_request.get().is_some() {
            app.poll_backup_restore(&core);
            assert!(
                std::time::Instant::now() < deadline,
                "backup restore did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let layout = core.get_project_layout_json();
        assert!(
            layout.contains("gen-one") && !layout.contains("gen-two"),
            "generation one must be restored: {layout}"
        );
        assert!(app.status.get().contains("RESTORED BACKUP"));
        assert!(
            app.project_dirty(),
            "a restored older generation reads dirty until saved"
        );

        // Cancel path: with a clean baseline the restore queues again;
        // cancelling through the overlay action drains to either
        // outcome, both of which keep generation one in place.
        app.mark_project_clean();
        app.start_backup_restore(1);
        assert!(app.backup_restore_request.get().is_some());
        invoke(&mut app, "backup_restore.cancel");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while app.backup_restore_request.get().is_some() {
            app.poll_backup_restore(&core);
            assert!(
                std::time::Instant::now() < deadline,
                "cancelled backup restore did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(app.backup_restore_request.get().is_none());
        assert!(
            core.get_project_layout_json().contains("gen-one"),
            "generation one must survive either cancel outcome"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backup_restore_row_arms_until_confirmed_and_cancel_keeps_project() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let dir = fixture_dir();
        let path = dir.join("restore-confirm.hirari");
        let path_text = path.to_string_lossy().into_owned();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "gen-one"));
        assert!(core.save_project(&path_text));
        assert!(core.set_track_name(track, "gen-two"));
        assert!(core.save_project(&path_text));
        assert!(core.set_track_name(track, "gen-three"));
        assert!(core.save_project(&path_text));
        app.project_path.replace(Some(path_text.clone()));
        app.mark_project_clean();
        app.refresh_backup_candidates(&core);
        let generations = app.backup_generations.get();
        assert!(
            generations.iter().any(|(g, _, _)| *g == 1)
                && generations.iter().any(|(g, _, _)| *g == 2),
            "generations 1 and 2 must be listed after three saves: {generations:?}"
        );
        assert_eq!(backup_pending_restore(&path_text), None);
        let saved_bytes = std::fs::read(&path).unwrap();

        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                // The PROJECT page stacks several cards above the
                // backups card; tall enough that its rows paint.
                height: 4000,
            },
        )
        .unwrap();

        // Row clicks only arm: the restore must not be queued and
        // neither the in-memory marker nor the project file moves.
        // Arming a second row moves the pending generation. Click
        // results are tolerated (versions-card precedent): the press
        // dispatches, then the harness rebuild can report the
        // retained-layout fragility (AmeUI #118); the assertions below
        // verify the dispatched state.
        for generation in [2, 1] {
            let _ = harness.refresh();
            let arm_button = harness
                .find_button_by_action(&format!("project.backup_arm.{generation}"))
                .unwrap_or_else(|| panic!("generation {generation} arm row must paint"));
            let _ = harness.click_button(arm_button);
            assert_eq!(backup_pending_restore(&path_text), Some(generation));
            assert!(
                harness.app().backup_restore_request.get().is_none(),
                "arming generation {generation} must not queue a restore"
            );
            assert!(
                core.get_project_layout_json().contains("gen-three"),
                "arming must leave the current project untouched"
            );
            assert_eq!(std::fs::read(&path).unwrap(), saved_bytes);
        }

        // Arming paints the diff caption for the armed generation:
        // generation 1 holds the gen-two save, the saved file holds
        // gen-three, and only the track name moved between them.
        let _ = harness.refresh();
        let armed_texts = backup_harness_texts(&harness);
        let diff_caption = armed_texts
            .iter()
            .find(|text| text.starts_with("Diff vs saved file"))
            .unwrap_or_else(|| panic!("armed row must paint a diff caption: {armed_texts:?}"));
        assert!(
            diff_caption.contains("tracks") && diff_caption.contains("changes"),
            "the diff caption must name the changed section and count: {diff_caption}"
        );

        // Cancel disarms and changes nothing.
        let _ = harness.refresh();
        assert!(
            harness.find_button("Confirm restore").is_some(),
            "arming must paint the confirm row"
        );
        let cancel_button = harness
            .find_button_by_action("project.backup_restore_cancel")
            .expect("confirm-row cancel button must paint while armed");
        let _ = harness.click_button(cancel_button);
        assert_eq!(backup_pending_restore(&path_text), None);
        let _ = harness.refresh();
        assert!(
            !backup_harness_texts(&harness)
                .iter()
                .any(|text| text.starts_with("Diff vs saved file")),
            "cancelling must disarm the diff caption with the confirm row"
        );
        assert!(harness.app().backup_restore_request.get().is_none());
        assert!(core.get_project_layout_json().contains("gen-three"));
        assert_eq!(std::fs::read(&path).unwrap(), saved_bytes);

        // Re-arm generation 1 and confirm: the existing restore path
        // runs, the marker swaps, and the safety copy of the current
        // file sits beside the project.
        let _ = harness.refresh();
        let arm_button = harness
            .find_button_by_action("project.backup_arm.1")
            .expect("generation 1 arm row must repaint");
        let _ = harness.click_button(arm_button);
        let _ = harness.refresh();
        let confirm_button = harness
            .find_button_by_action("project.restore_backup.1")
            .expect("confirm button must carry the restore action while armed");
        let _ = harness.click_button(confirm_button);
        assert_eq!(
            backup_pending_restore(&path_text),
            None,
            "confirming must consume the pending state"
        );
        assert_eq!(
            harness.app().backup_restore_request.get(),
            Some((path.clone(), 1)),
            "confirming must queue the existing restore"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while harness.app().backup_restore_request.get().is_some() {
            harness.app_mut().poll_backup_restore(&core);
            assert!(
                std::time::Instant::now() < deadline,
                "confirmed backup restore did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let layout = core.get_project_layout_json();
        // `.bak.1` is always the newest recoverable generation
        // (persistence.rs rotation), so after three saves generation 1
        // holds the gen-two save, not gen-one (that is generation 2).
        assert!(
            layout.contains("gen-two")
                && !layout.contains("gen-one")
                && !layout.contains("gen-three"),
            "confirming must restore generation 1 (the gen-two save): {layout}"
        );
        assert!(harness.app().status.get().contains("RESTORED BACKUP"));
        let before_restore = std::path::PathBuf::from(format!("{path_text}.before-restore"));
        assert_eq!(
            std::fs::read(&before_restore).unwrap(),
            saved_bytes,
            "the safety copy must hold the pre-restore project file"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            saved_bytes,
            "the restore loads the generation in memory; the file on disk changes only on save"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn previews_duplicate_track_footer() {
        let Ok(output) = std::env::var("HIRARI_DUPLICATE_SHOT") else {
            return;
        };
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Source"));
        app.show_genesis.set(false);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(harness.find_button("Duplicate track").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn duplicate_track_button_clones_selected_track() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Source"));
        app.show_genesis.set(false);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        let button = harness
            .find_button("Duplicate track")
            .expect("duplicate track button must paint in the track header footer");
        assert!(harness.click_button(button).unwrap());

        let app = harness.app();
        assert_eq!(
            app.tracks.get().len(),
            before + 1,
            "duplicate must add a track"
        );
        assert_ne!(
            app.piano_track.get(),
            track,
            "selection must move to the duplicate"
        );
        assert_eq!(
            app.tracks
                .get()
                .iter()
                .filter(|candidate| candidate.name.starts_with("Source"))
                .count(),
            2,
            "the clone must carry the source track's name (with its copy suffix)"
        );
        assert!(app.status.get().contains("DUPLICATED"));
    }

    #[test]
    fn automation_record_mode_button_cycles_engine_mode() {
        let mut app = test_app();
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert_eq!(harness.app().auto_record_mode.get(), 0);
        for expected in [1u32, 2, 3, 4, 0] {
            let button = harness
                .find_button_by_action("arrange.auto_record_mode")
                .expect("automation record mode button must paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(harness.app().auto_record_mode.get(), expected);
        }
        assert!(harness.app().status.get().contains("READ"));
    }

    #[test]
    fn library_scan_failure_is_reported_instead_of_stuck_scanning() {
        let mut app = test_app();
        let dir = fixture_dir();
        // A regular file as the scan root: the worker indexing fails
        // (not a directory), and the completed-scan error must surface
        // instead of leaving the status stuck on SCANNING.
        let file = dir.join("not-a-directory.bin");
        std::fs::write(&file, b"x").unwrap();
        push_dialog_outcome(&app.pending_library, DialogOutcome::Picked(file.clone()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            app.poll_engine();
            if app.status.get().contains("FAILED") {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "library scan failure never surfaced (status: {})",
                app.status.get()
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(app.status.get(), "LIBRARY SCAN FAILED");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("Library scan failed"),
            "transport feedback must name the failure: {feedback}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn low_latency_toggle_wires_to_engine_mode() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        // A previous run may have persisted the mode on; normalize first.
        core.set_low_latency_mode(false);
        assert!(!core.low_latency_mode());
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button("LOW LATENCY")
            .expect("low latency toggle must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            core.low_latency_mode(),
            "toggle must enable low-latency mode"
        );
        assert!(harness.app().low_latency_mode.get());
        // Toggle back off so the persisted preference returns to the
        // default for other tests sharing the settings file.
        let button = harness
            .find_button("LOW LATENCY")
            .expect("low latency toggle must repaint");
        assert!(harness.click_button(button).unwrap());
        assert!(!core.low_latency_mode());
    }

    #[test]
    fn previews_audio_settings_low_latency() {
        let Ok(output) = std::env::var("HIRARI_AUDIO_SHOT") else {
            return;
        };
        let mut app = test_app();
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("LOW LATENCY").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn external_sync_setup_wires_to_engine() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        // Normalize to the documented default (MIDI Clock / internal / off).
        let normalized: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_json("midi_clock", "internal", false),
        )
        .expect("sync configure JSON");
        assert_eq!(normalized["ok"], true);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert_eq!(app.ext_sync_protocol.get(), 0);
        assert_eq!(app.ext_sync_source.get(), 0);
        assert!(!app.ext_sync_enabled.get());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        // Protocol cycle to MTC while disabled is accepted.
        let button = harness
            .find_button("SYNC: MIDI CLOCK")
            .expect("protocol cycler paints");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(harness.app().ext_sync_protocol.get(), 1);

        // Enabling with an internal source under MTC is rejected by the
        // engine: state must not advance and the rejection surfaces.
        let button = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle paints");
        assert!(harness.click_button(button).unwrap());
        assert!(
            !harness.app().ext_sync_enabled.get(),
            "rejected enable must not stick"
        );
        let feedback = harness.app().transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("External sync rejected"),
            "rejection must surface as feedback: {feedback}"
        );

        // Switch the source to MIDI port 1, then enabling succeeds.
        let button = harness
            .find_button("SRC: INTERNAL")
            .expect("source cycler paints");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(harness.app().ext_sync_source.get(), 1);
        let button = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle repaints");
        assert!(harness.click_button(button).unwrap());
        // Batch 423/425: the press advances Internal -> the first
        // enumerated MIDI endpoint (host unique id). With no
        // endpoints enumerated the entry list is Internal-only, the
        // press wraps to Internal itself, and enabling under MTC is
        // rejected — assert that honest outcome instead.
        let first_endpoint =
            crate::ameui::shell::polling_engine::parse_midi_input_endpoints(
                &core.list_midi_devices_json(),
            )
            .first()
            .map(|(unique_id, _)| *unique_id);
        let status: serde_json::Value =
            serde_json::from_str(&core.external_sync_status_json()).expect("sync status JSON");
        assert_eq!(status["protocol"], "Mtc");
        match first_endpoint {
            Some(unique_id) => {
                assert!(harness.app().ext_sync_enabled.get());
                assert_eq!(status["enabled"], true);
                assert_eq!(status["source"], format!("MidiPort({unique_id})"));
            }
            None => {
                assert!(
                    !harness.app().ext_sync_enabled.get(),
                    "Internal + MTC enable must stay rejected with no endpoints"
                );
                assert_eq!(status["enabled"], false);
                assert_eq!(status["source"], "Internal");
            }
        }

        // Toggle back off so the engine returns to its default.
        let button = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle repaints");
        assert!(harness.click_button(button).unwrap());
        assert!(!harness.app().ext_sync_enabled.get());
    }

    #[test]
    fn previews_audio_external_sync() {
        let Ok(output) = std::env::var("HIRARI_EXT_SYNC_SHOT") else {
            return;
        };
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let configured: serde_json::Value =
            serde_json::from_str(&core.configure_external_sync_json("mtc", "midi:1", true))
                .expect("sync configure JSON");
        assert_eq!(configured["ok"], true);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert!(
            app.ext_sync_enabled.get(),
            "poll must mirror the enabled sync"
        );
        assert_eq!(app.ext_sync_protocol.get(), 1);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("SYNC: MTC").is_some());
        assert!(harness.find_button("SRC: MIDI 1").is_some());
        assert!(harness.find_button("EXTERNAL SYNC").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn arpeggio_button_places_selected_notes_at_playhead() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(0.5);
        for (pitch, velocity) in [(60u8, 100u8), (64, 90), (67, 80)] {
            core.set_midi_note(track, pitch, velocity, start, length);
        }
        app.piano_track.set(track);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let notes = app.piano_notes.get();
        assert_eq!(notes.len(), 3);
        let indexes: Vec<usize> = [60u8, 64, 67]
            .iter()
            .map(|pitch| notes.iter().position(|note| note.pitch == *pitch).unwrap())
            .collect();
        app.selected_notes.set(indexes.clone());
        app.selected_note.set(Some(indexes[0]));
        core.set_playhead(core.beats_to_samples(4.0));
        app.playhead_beats.set(4.0);
        app.workspace_screen.set("MIDI".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2800,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("PAT:UP").is_some());
        assert!(harness.find_button("STP8").is_some());
        assert!(harness.find_button("OCT1").is_some());
        let button = harness.find_button("ARP").expect("arp button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(harness.app().status.get().contains("ARP PLACED: 8"));

        let parse = || {
            parse_midi_notes(&core.midi_notes_json(), |samples| {
                core.samples_to_beats(samples)
            })
        };
        let placed: Vec<PianoNote> = parse()
            .into_iter()
            .filter(|note| note.track_id == track && note.start_beat >= 4.0)
            .collect();
        assert_eq!(placed.len(), 8, "default ARP must place 8 steps");
        assert_eq!(
            placed.iter().map(|note| note.pitch).collect::<Vec<_>>(),
            vec![60, 64, 67, 60, 64, 67, 60, 64],
            "UP pattern must cycle the held chord tones"
        );
        for (index, note) in placed.iter().enumerate() {
            let expected = 4.0 + index as f32 * 0.25;
            assert!(
                (note.start_beat - expected).abs() < 0.001,
                "step {index} must land at beat {expected}, got {}",
                note.start_beat
            );
        }
        core.undo();
        let restored = parse()
            .into_iter()
            .filter(|note| note.track_id == track)
            .count();
        assert_eq!(restored, 3, "placement must undo in one step");
    }

    #[test]
    fn previews_piano_arpeggio() {
        let Ok(output) = std::env::var("HIRARI_ARP_SHOT") else {
            return;
        };
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(0.5);
        for pitch in [60u8, 64, 67] {
            core.set_midi_note(track, pitch, 100, start, length);
        }
        app.piano_track.set(track);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let notes = app.piano_notes.get();
        app.selected_notes
            .set(notes.iter().enumerate().map(|(index, _)| index).collect());
        app.selected_note.set(Some(0));
        core.set_playhead(core.beats_to_samples(4.0));
        app.playhead_beats.set(4.0);
        app.workspace_screen.set("MIDI".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        app.timeline_end_beats.set(8.0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2800,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness.find_button("ARP").expect("arp button must paint");
        assert!(harness.click_button(button).unwrap());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn export_queue_enqueue_and_execute_writes_mixdown() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(1.0);
        core.set_midi_note(track, 60, 100, start, length);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        assert_eq!(app.export_queue_count.get(), 0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button("Queue mix")
            .expect("queue button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(harness.app().status.get().contains("QUEUED MIX"));
        assert_eq!(harness.app().export_queue_count.get(), 1);
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).expect("queue snapshot");
        assert_eq!(snapshot["jobs"].as_array().unwrap().len(), 1);
        assert_eq!(snapshot["jobs"][0]["codec"], "WAV");
        assert!(
            snapshot["jobs"][0]["name"]
                .as_str()
                .unwrap_or_default()
                .ends_with("-mix"),
            "queued job must be a mix job: {snapshot}"
        );

        // Execute into a temp folder through the pending-slot poll path.
        let dir = std::env::temp_dir().join(format!(
            "hirari-export-queue-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        push_dialog_outcome(
            &harness.app_mut().pending_export_queue,
            DialogOutcome::Picked(dir.clone()),
        );
        harness.app_mut().poll_engine();
        // Queue execution runs one job at a time on the render
        // worker (the starting poll only arms it); drive the settle
        // path until the run reports completion.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !harness
            .app()
            .transport_feedback
            .get()
            .unwrap_or_default()
            .contains("Export queue finished: 1")
        {
            harness.app_mut().poll_render();
            assert!(
                std::time::Instant::now() < deadline,
                "queue execution must report completion: feedback={:?} caption={}",
                harness.app().transport_feedback.get(),
                harness.app().render_caption.get()
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let written: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .collect();
        assert_eq!(written.len(), 1, "one mixdown file must be written");
        assert!(
            written[0]
                .path()
                .extension()
                .is_some_and(|ext| ext == "wav"),
            "queued mix must render as WAV"
        );
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        assert_eq!(
            harness.app().export_queue_count.get(),
            0,
            "queue drains after execution"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn previews_export_queue() {
        let Ok(output) = std::env::var("HIRARI_EXPORT_QUEUE_SHOT") else {
            return;
        };
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let job = serde_json::json!({
            "name": "hirari-mix",
            "codec": "WAV",
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": false,
            "lufs_target": -23.0,
        });
        let queued: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job.to_string())).unwrap();
        assert_eq!(queued["ok"], true);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        assert_eq!(app.export_queue_count.get(), 1);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("Queue mix").is_some());
        assert!(harness.find_button("Run export queue").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn split_silence_button_splits_audio_at_gaps() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // Loud - silent - loud mono WAV (0.5 s each at 48 kHz).
        let wav = std::env::temp_dir().join(format!(
            "hirari-silence-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 72_000;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for i in 0..frames {
            let sample: i16 = if (24_000..48_000).contains(&i) {
                0
            } else if i % 2 == 0 {
                26_000
            } else {
                -26_000
            };
            bytes.extend(sample.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        let clip_count = |app: &HirariAmeApp| {
            app.tracks
                .get()
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.clips.len())
                .unwrap_or(0)
        };
        assert_eq!(clip_count(&app), 1);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        let button = harness
            .find_button("SPLIT SILENCE")
            .expect("split silence button must paint");
        assert!(harness.click_button(button).unwrap());
        let feedback = harness.app().transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("Split at silence: 2 cut(s)"),
            "expected two silence cuts: {feedback}"
        );
        assert_eq!(
            clip_count(harness.app()),
            3,
            "silence gap must split into three clips"
        );
        if let Ok(output) = std::env::var("HIRARI_SILENCE_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&output))
                .unwrap();
        }
        core.undo();
        harness.app().refresh_arrange_state(&core);
        assert_eq!(
            clip_count(harness.app()),
            1,
            "silence splits must undo in one step"
        );
        core.redo();
        harness.app().refresh_arrange_state(&core);
        assert_eq!(
            clip_count(harness.app()),
            3,
            "silence splits must redo in one step"
        );
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn variaudio_buttons_analyze_reset_and_clear() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // 1 s of 440 Hz sine at 48 kHz: the engine analysis must find
        // pitch segments near A4 (mirrors the core ARA2 publish test).
        let wav = std::env::temp_dir().join(format!(
            "hirari-variaudio-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 48_000;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for i in 0..frames {
            // 440 Hz tone, silence gap, then 660 Hz tone so analysis
            // yields separated segments with room to move/duplicate.
            let sample = if i < 14_400 {
                let phase = 2.0 * std::f64::consts::PI * 440.0 * f64::from(i) / 48_000.0;
                (phase.sin() * 20_000.0) as i16
            } else if i < 33_600 {
                0
            } else {
                let phase = 2.0 * std::f64::consts::PI * 660.0 * f64::from(i) / 48_000.0;
                (phase.sin() * 20_000.0) as i16
            };
            bytes.extend(sample.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        assert_eq!(
            core.region_audio_note_analysis_status(track, clip_id as u32),
            0
        );
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        let feedback_of = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
            harness.app().transport_feedback.get().unwrap_or_default()
        };
        let button = harness
            .find_button("ANALYZE")
            .expect("analyze button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio analyzed"),
            "analysis must succeed: {}",
            feedback_of(&harness)
        );
        assert_eq!(
            core.region_audio_note_analysis_status(track, clip_id as u32),
            3,
            "finalized analysis must report APPLIED"
        );
        // Poll-mirrored segment list drives the per-segment ops.
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        harness.refresh().unwrap();
        let segments = harness.app().variaudio_segments.get();
        assert!(
            !segments.is_empty(),
            "analysis must mirror segments for the cycler"
        );
        let seg_total = segments.len();
        let button = harness
            .find_button("SEG+")
            .expect("next segment button must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(harness.app().variaudio_cursor.get(), 1 % seg_total);
        let button = harness
            .find_button("QNTZ")
            .expect("quantize button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio quantized:"),
            "segment quantize must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("FLATTEN")
            .expect("flatten button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio flattened:"),
            "segment flatten must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("ALL")
            .expect("all-segments toggle must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(harness.app().variaudio_all.get());
        let button = harness
            .find_button("QNTZ")
            .expect("quantize button must repaint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio quantized:"),
            "all-segments quantize must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("SMOOTH")
            .expect("smooth button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio smoothed:"),
            "segment smooth must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("PITCH+100")
            .expect("pitch up button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio pitch +100"),
            "pitch up must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("PITCH-100")
            .expect("pitch down button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio pitch -100"),
            "pitch down must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("MOVE+")
            .expect("move+ button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio moved:"),
            "segment move must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("COPY")
            .expect("duplicate button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio duplicated:"),
            "segment duplicate must report: {}",
            feedback_of(&harness)
        );
        // Refresh the mirrored segment list after move/copy shifted and
        // added segments, then exercise the timing pilots.
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        harness.refresh().unwrap();
        for (label, phrase) in [
            ("TRIM-", "VariAudio trimmed:"),
            ("TRIM+", "VariAudio trimmed:"),
            ("WARP+", "VariAudio warped:"),
            ("WARP-", "VariAudio warped:"),
            ("VSPLIT", "VariAudio split:"),
        ] {
            let button = harness
                .find_button(label)
                .unwrap_or_else(|| panic!("{label} button must paint"));
            assert!(harness.click_button(button).unwrap(), "{label}");
            assert!(
                feedback_of(&harness).contains(phrase),
                "{label} must report: {}",
                feedback_of(&harness)
            );
            for _ in 0..12 {
                harness.app_mut().poll_engine();
            }
            harness.refresh().unwrap();
        }
        let button = harness.find_button("JOIN").expect("join button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio joined:"),
            "segment join must report: {}",
            feedback_of(&harness)
        );
        // Anchor cursor ops on the cycler segment.
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        harness.refresh().unwrap();
        let button = harness
            .find_button("ADD ANCH")
            .expect("add anchor button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio anchor added at"),
            "anchor add must report: {}",
            feedback_of(&harness)
        );
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        harness.refresh().unwrap();
        assert!(
            !harness.app().variaudio_anchors.get().is_empty(),
            "added anchor must mirror into the anchor list"
        );
        let button = harness
            .find_button("ANCH+100")
            .expect("anchor pitch+ button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio anchor pitch +100"),
            "anchor shift must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("SNAP ANCH")
            .expect("snap anchors button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio anchors snapped:"),
            "anchor snap must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("DEL ANCH")
            .expect("delete anchor button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio anchor removed at"),
            "anchor remove must report: {}",
            feedback_of(&harness)
        );
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        harness.refresh().unwrap();
        let button = harness
            .find_button("TIME+")
            .expect("anchor time+ button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio anchor moved:"),
            "anchor move must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("SNAP TIME")
            .expect("snap time button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio anchor timing snapped:"),
            "anchor timing snap must report: {}",
            feedback_of(&harness)
        );
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        harness.refresh().unwrap();
        let button = harness
            .find_button("FORM+")
            .expect("formant+ button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio anchor formant +100"),
            "anchor formant shift must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("FSMOOTH")
            .expect("formant smooth button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio formant smoothed:"),
            "formant smooth must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("FFLAT")
            .expect("formant flatten button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio formant flattened:"),
            "formant flatten must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("FSHIFT+")
            .expect("formant shift button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio formant +100¢:"),
            "formant shift must report: {}",
            feedback_of(&harness)
        );
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        harness.refresh().unwrap();
        let seg_total = harness.app().variaudio_segments.get().len();
        assert!(seg_total > 0, "segments must mirror before extraction");
        let button = harness
            .find_button("TO MIDI")
            .expect("extract button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains(&format!("VariAudio extracted: {seg_total}")),
            "extraction must report every segment: {} (segments {seg_total})",
            feedback_of(&harness)
        );
        let extracted = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .filter(|note| note.track_id == track)
        .count();
        assert_eq!(extracted, seg_total, "one MIDI note per segment must exist");
        for (label, phrase) in [
            ("DEV-", "VariAudio deviations scaled:"),
            ("DEV+", "VariAudio deviations scaled:"),
        ] {
            let button = harness
                .find_button(label)
                .unwrap_or_else(|| panic!("{label} button must paint"));
            assert!(harness.click_button(button).unwrap(), "{label}");
            assert!(
                feedback_of(&harness).contains(phrase),
                "{label} must report: {}",
                feedback_of(&harness)
            );
        }
        let button = harness
            .find_button("TGT+")
            .expect("pitch target+ button must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(harness.app().variaudio_target_pitch.get(), 70.0);
        let button = harness
            .find_button("SET TGT")
            .expect("set pitch target button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio pitch set:"),
            "pitch target must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("FTGT+")
            .expect("formant target+ button must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(harness.app().variaudio_formant_target.get(), 100.0);
        let button = harness
            .find_button("SET FTGT")
            .expect("set formant target button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio formant set to +100¢:"),
            "formant target must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("SEG RESET")
            .expect("segment reset button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio segment reset:"),
            "segment reset must report: {}",
            feedback_of(&harness)
        );
        let button = harness
            .find_button("FDEV+")
            .expect("formant deviation+ button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio formant deviations scaled:"),
            "formant deviation scale must report: {}",
            feedback_of(&harness)
        );
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        harness.refresh().unwrap();
        let button = harness
            .find_button("FTIME+")
            .expect("formant anchor time+ button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio anchor formant moved:"),
            "formant anchor move must report: {}",
            feedback_of(&harness)
        );
        for _ in 0..12 {
            harness.app_mut().poll_engine();
        }
        harness.refresh().unwrap();
        let button = harness
            .find_button("SNAP")
            .expect("timing quantize button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio timing quantized:"),
            "timing quantize must report: {}",
            feedback_of(&harness)
        );
        if let Ok(output) = std::env::var("HIRARI_VARIAUDIO_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&output))
                .unwrap();
        }

        let button = harness
            .find_button("VA RESET")
            .expect("reset button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio reset:"),
            "reset must report its segment count: {}",
            feedback_of(&harness)
        );

        let button = harness
            .find_button("VA CLEAR")
            .expect("clear button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio segments cleared"),
            "clear must succeed: {}",
            feedback_of(&harness)
        );
        core.undo();
        let button = harness
            .find_button("VA RESET")
            .expect("reset button must repaint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            feedback_of(&harness).contains("VariAudio reset:"),
            "one undo must restore cleared segments: {}",
            feedback_of(&harness)
        );
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn previews_diagnostics_ara_sdk() {
        let Ok(output) = std::env::var("HIRARI_ARA_SHOT") else {
            return;
        };
        let mut app = test_app();
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        app.show_diagnostics.set(true);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 2600,
            },
        )
        .unwrap();
        assert!(harness.find_button("RECOVER").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn previews_arrange_toolbar_auto_mode() {
        let Ok(output) = std::env::var("HIRARI_AUTO_MODE_SHOT") else {
            return;
        };
        let app = test_app();
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(harness.find_button("AUTO READ").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn refresh_again_preserves_tracks_and_clip_selection() {
        let app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // 0.1 s of mono 48 kHz tone so the track carries a real clip.
        let wav = std::env::temp_dir().join(format!(
            "hirari-refresh-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 4_800;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for i in 0..frames {
            let sample: i16 = if i % 2 == 0 { 10_000 } else { -10_000 };
            bytes.extend(sample.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));

        app.refresh_arrange_state(&core);
        let clip_id = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| item.clips.first())
            .map(|clip| clip.id)
            .expect("audio clip must exist after refresh");
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        app.selected_clips.set(vec![(track, clip_id)]);
        app.piano_track.set(track);

        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), 1);
        assert_eq!(app.tracks.get()[0].id, track);
        assert_eq!(app.tracks.get()[0].clips.len(), 1);
        assert_eq!(app.selected_clip.get(), Some((track, clip_id)));
        assert_eq!(app.selected_clips.get(), vec![(track, clip_id)]);
        assert_eq!(app.piano_track.get(), track);
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn new_project_refresh_publishes_instead_of_keeping_last_good() {
        let app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        assert_ne!(core.add_audio_track(), 0);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), 2);
        let published_rev = app.arrange_layout_revision.get();
        assert_ne!(published_rev, 0, "a publish must store its layout revision");

        // `new_project` bootstraps one audio track, so the refresh must
        // replace the previous project's two tracks with that one
        // instead of keeping the last good arrangement.
        core.new_project();
        app.refresh_arrange_state(&core);
        assert_eq!(
            app.tracks.get().len(),
            1,
            "the new project's arrangement must publish over the last good one"
        );
        assert_eq!(
            app.arrange_layout_revision.get(),
            core.project_layout_revision(),
            "the publish stores the new revision"
        );

        // Removing the last track advances the revision again, so the
        // legitimately empty layout publishes instead of being kept.
        let bootstrap_id = app.tracks.get()[0].id;
        assert!(core.remove_track(bootstrap_id));
        app.refresh_arrange_state(&core);
        assert!(
            app.tracks.get().is_empty(),
            "an empty layout at an advanced revision must publish legitimately"
        );
        assert_eq!(
            app.arrange_layout_revision.get(),
            core.project_layout_revision(),
            "the empty publish stores the new revision"
        );
    }

    #[test]
    fn recovery_notice_surfaces_before_the_load_early_return_without_autosave() {
        let mut app = test_app();
        let _core = app.core.clone().expect("headless core must initialize");
        let dir = fixture_dir();
        let recovery = dir.join("autosave.hirari");
        app.recovery_notice = Some(recovery.clone());
        app.recovery_seen.set(false);
        let due_before = std::time::Instant::now() - std::time::Duration::from_secs(1);
        app.autosave_due.set(due_before);
        // A pending load makes poll_engine return right after its
        // project-load poll; the notice must still surface first.
        app.project_load_request
            .set(Some((dir.join("fixture.hirari"), false)));

        app.poll_engine();

        assert!(app.recovery_seen.get(), "notice must be consumed once");
        assert!(
            app.status.get().contains(&format!(
                "AUTOSAVE RECOVERY AVAILABLE: {}",
                recovery.display()
            )),
            "status must surface the recovery notice: {}",
            app.status.get()
        );
        assert_eq!(
            app.autosave_due.get(),
            due_before,
            "the timed autosave must not run (or advance its due) during the load"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn busy_export_retries_autosave_next_tick_instead_of_advancing_due() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        assert_ne!(core.add_audio_track(), 0);
        assert!(app.project_dirty(), "the autosave must have work to do");
        let past_due = std::time::Instant::now() - std::time::Duration::from_secs(10);
        app.autosave_due.set(past_due);
        app.audio_export_active.set(true);
        assert!(app.audio_export_busy());

        app.poll_engine();

        let due = app.autosave_due.get();
        assert!(
            due <= std::time::Instant::now(),
            "a busy autosave retries next tick instead of waiting a full interval"
        );
        assert!(
            due < past_due + std::time::Duration::from_secs(300),
            "the busy poll must not advance the due by the autosave interval"
        );
        assert!(app.project_dirty(), "no write was attempted while busy");
    }

    #[test]
    fn claim_ticker_wins_only_once() {
        let app = test_app();
        assert!(app.claim_ticker(), "first claim starts the ticker");
        assert!(!app.claim_ticker(), "second claim must not spawn another");
        assert!(!app.claim_ticker());
    }
}
