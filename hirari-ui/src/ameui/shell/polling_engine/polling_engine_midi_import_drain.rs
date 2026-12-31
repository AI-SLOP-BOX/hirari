(|| {

        // MIDI import dialog result: run the engine import into the
        // picked file's tracks. Skipped ENTIRELY while the save dialog
        // is open, like the project-dialog drains; on a pick the WHOLE
        // slot is consumed (round-10 R2 hygiene, as for open/save).
        if !self.save_dialog_open.get() {
            let mut imported = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_midi_import) {
                if imported {
                    break;
                }
                for outcome in outcomes {
                    if imported {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_midi_import);
                            imported = true;
                            if self.arrange_locked.get() {
                                self.set_transport_feedback("Arrange is locked".to_owned());
                            } else {
                                // Batch 493: parse + publish run on
                                // the core import worker; the harvest
                                // below reports the diagnostic.
                                match core.start_project_import(
                                    hirari_core_bridge::ProjectImportKind::Midi,
                                    &path.to_string_lossy(),
                                ) {
                                    Ok(()) => self.note_import_request.set(Some("MIDI")),
                                    Err(error) => self.set_transport_feedback(format!(
                                        "MIDI import failed: {error}"
                                    )),
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.set_transport_feedback(format!("MIDI import failed: {error}"))
                        }
                    }
                }
            }
        }
        // MusicXML import dialog result: same shape as the MIDI import
        // drain above, through the score importer.
        if !self.save_dialog_open.get() {
            let mut imported = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_musicxml_import) {
                if imported {
                    break;
                }
                for outcome in outcomes {
                    if imported {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_musicxml_import);
                            imported = true;
                            if self.arrange_locked.get() {
                                self.set_transport_feedback("Arrange is locked".to_owned());
                            } else {
                                match core.start_project_import(
                                    hirari_core_bridge::ProjectImportKind::MusicXml,
                                    &path.to_string_lossy(),
                                ) {
                                    Ok(()) => self.note_import_request.set(Some("MusicXML")),
                                    Err(error) => self.set_transport_feedback(format!(
                                        "MusicXML import failed: {error}"
                                    )),
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.set_transport_feedback(format!("MusicXML import failed: {error}"))
                        }
                    }
                }
            }
        }
        // REAPER migration import dialog result: run the core import
        // and publish the completion report overlay. Same guards and
        // whole-slot consumption as the MIDI/MusicXML drains above.
        if !self.save_dialog_open.get() {
            let mut imported = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_daw_import) {
                if imported {
                    break;
                }
                for outcome in outcomes {
                    if imported {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_daw_import);
                            imported = true;
                            if self.arrange_locked.get() {
                                self.set_transport_feedback("Arrange is locked".to_owned());
                            } else {
                                let diagnostic = core
                                    .import_reaper_project_diagnostic_json(&path.to_string_lossy());
                                self.report_reaper_import_result(
                                    &core,
                                    &diagnostic,
                                    &path.to_string_lossy(),
                                );
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.set_transport_feedback(format!("REAPER import failed: {error}"))
                        }
                    }
                }
            }
        }
        // Ableton Live Set migration import dialog result.
        if !self.save_dialog_open.get() {
            let mut imported = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_ableton_import) {
                if imported {
                    break;
                }
                for outcome in outcomes {
                    if imported {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_ableton_import);
                            imported = true;
                            if self.arrange_locked.get() {
                                self.set_transport_feedback("Arrange is locked".to_owned());
                            } else {
                                let diagnostic = core
                                    .import_ableton_live_set_diagnostic_json(&path.to_string_lossy());
                                self.report_ableton_import_result(
                                    &core,
                                    &diagnostic,
                                    &path.to_string_lossy(),
                                );
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.set_transport_feedback(format!("Ableton import failed: {error}"))
                        }
                    }
                }
            }
        }
        // Export-queue execution dialog result: arm an async queue run
        // into the picked folder. The drive below starts the front job
        // on the render worker and returns immediately; each later job
        // starts from the settle path in `poll_render`, one job at a
        // time, so this poll never renders audio itself. (The sync
        // `execute_export_queue_json` remains the CLI caller's path.)
        for outcome in drain_dialog_outcomes(&self.pending_export_queue) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    let total = parse_export_queue_snapshot(&core.export_queue_snapshot_json())
                        .map(|(count, _)| count as usize)
                        .unwrap_or(0);
                    if total == 0 {
                        let message =
                            format!("Export queue finished: 0 file(s) in {}", path.display());
                        self.render_caption.set(message.clone());
                        self.set_transport_feedback(message);
                    } else {
                        // Dropped (with the run it would orphan) while
                        // an earlier run's job is still in flight.
                        self.begin_export_queue_run(&core, path, total);
                    }
                }
                Ok(None) => {}
                Err(error) => self.set_transport_feedback(format!("Export queue failed: {error}")),
            }
        }
        // Archive destination pick: collect the project file and every
        // referenced media asset into the picked folder (sources are
        // never modified; the engine reports the collected file
        // count). Skipped ENTIRELY while the save dialog is open, like
        // the project-dialog drains: outcomes wait untouched in their
        // handles. On a pick the WHOLE slot is consumed (round-10 R2
        // hygiene, as for open/save): the rest of this handle's queue
        // is discarded and every later pending handle is cleared, so
        // no second pick can replay after the archive.
        if !self.save_dialog_open.get() {
            let mut archived = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_archive) {
                if archived {
                    break;
                }
                for outcome in outcomes {
                    if archived {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_archive);
                            archived = true;
                            let project_path = self
                                .project_path
                                .borrow()
                                .clone()
                                .filter(|path| !path.trim().is_empty());
                            match project_path {
                                Some(project_path) => {
                                    // Batch 491: collection + copy run
                                    // on the core archive worker; the
                                    // harvest below reports the outcome.
                                    match core.start_archive_project(
                                        &project_path,
                                        &path.to_string_lossy(),
                                    ) {
                                        Ok(()) => {
                                            self.archive_request.set(Some(
                                                crate::ameui::shell::close_guard::ArchiveRequest {
                                                    dir_display: path.display().to_string(),
                                                },
                                            ));
                                            self.status.set("ARCHIVING PROJECT…".to_owned());
                                        }
                                        Err(error) => {
                                            // Checked failure feedback;
                                            // the project mirror (path,
                                            // dirty state) is untouched.
                                            self.status.set("ARCHIVE FAILED".to_owned());
                                            self.set_transport_feedback(format!(
                                                "Project archive failed for {}: {error}",
                                                path.display()
                                            ));
                                        }
                                    }
                                }
                                None => {
                                    self.status.set("ARCHIVE FAILED".to_owned());
                                    self.set_transport_feedback(
                                        "Project archive failed: save the project first".to_owned(),
                                    );
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.status.set("ARCHIVE FAILED".to_owned());
                            self.set_transport_feedback(format!("Project archive failed: {error}"));
                        }
                    }
                }
            }
        }
        // Save-as-Template dialog result: write a snapshot of the live
        // project to the picked path WITHOUT adopting it. Isolation
        // mechanism: the core autosave writer builds and publishes the
        // same project document as `save_project` but skips the
        // recording acknowledgement (a template snapshot is not the
        // project's durable save), and — unlike the UI `save_to_path`
        // wrapper behind Save/Save As — nothing here touches
        // `project_path`, the dirty baseline, or any pending project
        // transition. The template file is an independent snapshot;
        // the current project stays exactly as it was, dirty or
        // clean, and a failed write leaves it untouched. Skipped
        // ENTIRELY while the save dialog is open (outcomes wait
        // untouched in their handles), and a pick consumes the WHOLE
        // slot (round-10 R2 hygiene, as for open/save/archive):
        // the rest of this handle's queue is discarded and every
        // later pending handle is cleared, so no second pick can
        // replay. Overwrite confirmation is the OS dialog's; the
        // only fix-up is the `.hirari` extension the Save As drain
        // also applies to extensionless picks.
        if !self.save_dialog_open.get() {
            let mut saved_template = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_template) {
                if saved_template {
                    break;
                }
                for outcome in outcomes {
                    if saved_template {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(mut path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_template);
                            saved_template = true;
                            if path.extension().is_none() {
                                path.set_extension("hirari");
                            }
                            if core.save_project_autosave(&path.to_string_lossy()) {
                                self.status
                                    .set(format!("TEMPLATE SAVED: {}", path.display()));
                                self.set_transport_feedback(format!(
                                    "Template saved to {}",
                                    path.display()
                                ));
                            } else {
                                self.status.set("TEMPLATE SAVE FAILED".to_owned());
                                self.set_transport_feedback(format!(
                                    "Could not save template to {}",
                                    path.display()
                                ));
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.status.set("TEMPLATE SAVE FAILED".to_owned());
                            self.set_transport_feedback(format!("Template save failed: {error}"));
                        }
                    }
                }
            }
        }
        // Per-poll queue advance: starts the next job only when no
        // bounce is active (a settle in this poll's `poll_render`
        // already confirmed the finished job); otherwise a no-op.
        self.drive_export_queue(&core);
        // Export-queue snapshot mirror (count + last error readout).
        if self.tick % 10 == 1 {
            if let Some((count, readout)) =
                parse_export_queue_snapshot(&core.export_queue_snapshot_json())
            {
                self.export_queue_count.set(count);
                self.export_queue_readout.set(readout);
            }
        }
        self.poll_audio_export_dialog(&core);
        self.poll_recording_recovery(&core);
        self.refresh_canvas_scene_revisions();
    
})()
