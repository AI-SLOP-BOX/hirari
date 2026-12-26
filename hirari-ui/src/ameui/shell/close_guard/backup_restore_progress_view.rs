

impl HirariAmeApp {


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
