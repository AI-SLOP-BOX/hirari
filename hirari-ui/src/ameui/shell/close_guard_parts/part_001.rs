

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
        if self.project_transition_active() || self.core.is_none() || self.audio_export_busy() {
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
                                    self.status
                                        .set(format!("SCORE {format} EXPORT FAILED: {error}"));
                                    self.set_transport_feedback(format!(
                                        "Score {format} export failed: {error}"
                                    ));
                                }
                            }
                        }
                        Ok(None) => {
                            self.status.set(format!("SCORE {format} EXPORT CANCELLED"));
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
                                &core.separate_four_stems_diagnostic_json(&path.to_string_lossy()),
                            )
                            .unwrap_or_default();
                            if document["ok"].as_bool() == Some(true) {
                                let vocals =
                                    document["paths"]["vocals"].as_str().unwrap_or_default();
                                self.status.set(format!("CENTER STEMS SEPARATED: {vocals}"));
                                self.set_transport_feedback(
                                    "Center stems separated beside the mix (classical separation)"
                                        .to_owned(),
                                );
                            } else {
                                let error = document["error"].as_str().unwrap_or("unknown error");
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
                self.save_request
                    .set(Some(SaveRequest { path, manual: true }));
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
}
