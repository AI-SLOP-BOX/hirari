//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

impl HirariAmeApp {
    pub(in crate::ameui) fn audio_export_busy(&self) -> bool {
        self.project_load_request.get().is_some()
            || self.backup_restore_request.get().is_some()
            || self.freeze_track_name.get().is_some()
            || self.audio_export_request.borrow().is_some()
            || self.render_in_place.borrow().is_some()
            || self.audio_export_active.get()
            || self.stem_export_active.get()
            || self
                .core
                .as_ref()
                .and_then(|core| core.get_bounce_status())
                .is_some_and(|(state, _)| matches!(state, 1 | 2 | 6))
    }

    pub(in crate::ameui) fn choose_audio_export(&self, kind: AudioExportKind) {
        if self.project_load_request.get().is_some()
            || self.audio_export_busy()
            || self.save_dialog_open.get()
            || self.close_confirm.get()
        {
            return;
        }
        let Some(core) = &self.core else { return };
        self.workspace_screen.set("PROJECT".to_owned());
        self.show_spotlight.set(false);
        self.audio_export_destination.set(None);
        self.audio_export_cancelling.set(false);
        if self.recording_active.get() || self.recording_processing.get() {
            self.render_caption
                .set("Finish recording before exporting audio".to_owned());
            return;
        }
        let range = if matches!(kind, AudioExportKind::Cycle) {
            let start = core.beats_to_samples(f64::from(self.cycle_start_beats.get()));
            let end = core.beats_to_samples(f64::from(self.cycle_end_beats.get()));
            if start >= end {
                self.render_caption
                    .set("Set a cycle range before exporting it".to_owned());
                return;
            }
            Some(start..end)
        } else {
            None
        };
        self.audio_export_request.replace(Some(AudioExportRequest {
            kind,
            format: self.export_format.get(),
            tail_seconds: render_tail_seconds(self.export_tail_index.get() as i32),
            range,
        }));
        self.render_caption
            .set("Choosing an export destination…".to_owned());
        let slot = self.audio_export_dialog_result.clone();
        let project_path = self.project_path.borrow();
        let project = project_path.as_deref().map(std::path::Path::new);
        let mut dialog = ame_ui::platform::NativeFileDialog::new();
        if let Some(folder) = project.and_then(std::path::Path::parent) {
            dialog = dialog.set_directory(folder);
        }
        match kind {
            AudioExportKind::Stems => {
                store_dialog_handle(&slot, dialog.pick_folder_handle());
            }
            AudioExportKind::Mix | AudioExportKind::Cycle => {
                let name = project
                    .and_then(std::path::Path::file_stem)
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("Untitled");
                let suffix = if matches!(kind, AudioExportKind::Cycle) {
                    "cycle"
                } else {
                    "mix"
                };
                let handle = dialog
                    .set_file_name(format!("{name}-{suffix}.wav"))
                    .add_filter("WAV audio", &["wav"])
                    .save_file_handle();
                store_dialog_handle(&slot, handle);
            }
        }
    }

    pub(in crate::ameui) fn poll_audio_export_dialog(&self, core: &HirariCore) {
        // FIFO drain (round 9 A1): each drained outcome pairs with
        // at most one pending request, in launch order; an outcome
        // with no request waiting is discarded, as a stray single
        // take was before.
        for outcome in drain_dialog_outcomes(&self.audio_export_dialog_result) {
            let Some(request) = self.audio_export_request.take() else {
                continue;
            };
            let destination = match dialog_picked_path(outcome) {
                Ok(Some(path)) => path,
                Ok(None) => {
                    self.render_caption.set("Export cancelled".to_owned());
                    continue;
                }
                Err(error) => {
                    self.render_caption
                        .set(format!("Could not start export: {error}"));
                    continue;
                }
            };
            let mut destination = destination;
            if !matches!(request.kind, AudioExportKind::Stems) && destination.extension().is_none()
            {
                destination.set_extension("wav");
            }
            self.audio_export_destination.set(Some(destination.clone()));
            if self.recording_active.get() || self.recording_processing.get() {
                self.render_caption
                    .set("Finish recording before exporting audio".to_owned());
                continue;
            }
            if matches!(request.kind, AudioExportKind::Stems) {
                self.start_stem_export(core, &destination, request.format, request.tail_seconds);
                continue;
            }
            match core.queue_audio_export(
                &destination,
                request.format,
                request.range,
                request.tail_seconds,
            ) {
                Ok(()) => {
                    self.audio_export_active.set(true);
                    self.render_caption
                        .set(format!("{} export queued", range_label(request.kind)));
                }
                Err(error) => self
                    .render_caption
                    .set(format!("Could not start export: {error}")),
            }
        }
    }

    fn start_stem_export(
        &self,
        core: &HirariCore,
        directory: &std::path::Path,
        format: u32,
        tail: f32,
    ) {
        let Some(directory) = directory.to_str() else {
            self.render_caption
                .set("The output folder must be valid UTF-8".to_owned());
            return;
        };
        let prepared = core.stem_batch_prepare(directory, format, &[], tail, false, true);
        if let Some(reason) = prepare_rejected(&prepared) {
            self.render_caption.set(reason);
        } else {
            self.queue_next_stem(core, "Stem export started".to_owned());
        }
    }

    pub(in crate::ameui) fn queue_next_stem(&self, core: &HirariCore, caption: String) {
        match stem_step(&core.stem_batch_next()) {
            StemStep::Ready { output, format, .. } if kick_stem(core, &output, format) => {
                self.stem_export_active.set(true);
                self.render_caption.set(caption);
            }
            step => {
                core.stem_batch_abort();
                self.stem_export_active.set(false);
                let reason = match step {
                    StemStep::Failed(reason) => reason,
                    StemStep::Ready { output, .. } => {
                        format!("Could not queue {}", output.display())
                    }
                    _ => "Stem export queue is invalid".to_owned(),
                };
                self.render_caption.set(reason);
            }
        }
    }

    pub(in crate::ameui) fn cancel_audio_export(&self) {
        let Some(core) = &self.core else { return };
        let stems = self.stem_export_active.get();
        if self
            .render_in_place
            .borrow()
            .as_ref()
            .is_some_and(|job| job.decoding.is_some())
        {
            self.audio_export_cancelling.set(true);
            self.set_transport_feedback("Cancelling render in place…".to_owned());
            return;
        }
        if self.audio_export_active.get() || stems {
            if core.cancel_render()
                || (stems
                    && core
                        .get_bounce_status()
                        .is_some_and(|(state, _)| state == 3))
            {
                self.audio_export_cancelling.set(true);
                self.render_caption.set("Cancelling export…".to_owned());
                if self.render_in_place.borrow().is_some() {
                    self.set_transport_feedback("Cancelling render in place…".to_owned());
                }
            } else {
                self.set_transport_feedback("Export could not be cancelled".to_owned());
            }
        }
    }

    pub(in crate::ameui) fn poll_render(&mut self) {
        self.poll_render_in_place_import();
        let stems = self.stem_export_active.get();
        if !stems && !self.audio_export_active.get() {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let Some(snapshot) = core.bounce_snapshot() else {
            return;
        };
        if self.render_in_place.borrow().is_some() && matches!(snapshot.state, 3..=5) {
            self.finish_render_in_place_bounce(&core, snapshot.state == 3);
            return;
        }
        match snapshot.state {
            3 if stems => match stem_step(&core.stem_batch_settle(true)) {
                StemStep::StemDone { .. } if self.audio_export_cancelling.get() => {
                    core.stem_batch_abort();
                    self.stem_export_active.set(false);
                    self.render_caption.set("Export cancelled".to_owned());
                }
                StemStep::StemDone { rendered, total } => self.queue_next_stem(
                    &core,
                    format!("Exported stem {rendered} of {total} · Next queued"),
                ),
                StemStep::Complete { outputs, .. } => {
                    self.stem_export_active.set(false);
                    // The batch has already settled, so a cancellation that
                    // landed during the final stem only changes the caption.
                    self.render_caption
                        .set(if self.audio_export_cancelling.get() {
                            "Export cancelled".to_owned()
                        } else {
                            format!("Exported {} stems", outputs.len())
                        });
                }
                step => {
                    core.stem_batch_abort();
                    self.stem_export_active.set(false);
                    self.render_caption.set(match step {
                        StemStep::Failed(reason) => reason,
                        _ => "Stem export reported an unexpected result".to_owned(),
                    });
                }
            },
            3 => {
                self.audio_export_active.set(false);
                self.render_caption
                    .set(if self.audio_export_cancelling.get() {
                        "Export cancelled".to_owned()
                    } else {
                        "Audio exported".to_owned()
                    });
            }
            4 => {
                let reason = core
                    .audio_export_failure()
                    .unwrap_or("The audio engine could not render the export");
                let message = if stems {
                    match stem_step(&core.stem_batch_settle(false)) {
                        StemStep::Failed(detail) => format!("{reason} · {detail}"),
                        _ => reason.to_owned(),
                    }
                } else if self
                    .audio_export_destination
                    .get()
                    .is_some_and(|path| std::fs::symlink_metadata(path).is_ok())
                {
                    format!("{reason}. A file already exists at the destination.")
                } else {
                    reason.to_owned()
                };
                self.audio_export_active.set(false);
                self.stem_export_active.set(false);
                self.render_caption.set(format!("Export failed: {message}"));
            }
            5 => {
                if stems {
                    core.stem_batch_abort();
                }
                self.audio_export_active.set(false);
                self.stem_export_active.set(false);
                self.render_caption.set("Export cancelled".to_owned());
            }
            1 | 2 if !self.audio_export_cancelling.get() => {
                if snapshot.progress_available {
                    let percent = snapshot.progress * 100.0;
                    let message = if let Some((rendered, total)) = core.stem_batch_progress() {
                        format!("Rendering stem {} of {total} · {percent:.0}%", rendered + 1)
                    } else {
                        format!("Rendering {percent:.0}%")
                    };
                    self.render_caption.set(message);
                } else {
                    self.render_caption.set("Rendering…".to_owned());
                }
            }
            6 if !self.audio_export_cancelling.get() => {
                self.render_caption.set("Export paused".to_owned())
            }
            0 => {
                // The queue paths set these flags only after the core
                // synchronously publishes QUEUED, and no transition leads
                // back to IDLE, so a real export cannot be seen here. The
                // flags themselves are also the busy signal other paths
                // poll (see the close-guard autosave test, which simulates
                // a busy export flag-only), so do not clear them or fail
                // the export on sight of IDLE — just make it visible.
                log::warn!("audio export active flags set while the bounce renderer is idle");
            }
            _ => {}
        }
        if !self.audio_export_active.get() && !self.stem_export_active.get() {
            self.audio_export_cancelling.set(false);
        }
    }

    /// Video frame poll (control rate, follows playhead): requests the
    /// frame for the playhead position and stashes it in `self.video_frame`
    /// when a new revision lands. The actual texture upload happens on the
    /// draw path, like the waveform.
    pub(in crate::ameui) fn poll_video(&mut self) {
        let Some(core) = self.core.clone() else {
            return;
        };
        if !self.show_video.get() {
            return;
        }
        let sample_rate = core.get_sample_rate().max(1.0);
        let seconds = core.get_playhead() as f64 / sample_rate;
        // Prefer the video-track clip covering the playhead (loads its
        // asset and requests clip-local time); fall back to the raw
        // single-asset request when no clip covers the position.
        let synced: serde_json::Value =
            serde_json::from_str(&core.sync_video_preview_json(seconds)).unwrap_or_default();
        if synced.get("ok") != Some(&serde_json::Value::Bool(true)) {
            let _ = core.request_video_frame(seconds);
        }
        let revision = core.get_video_frame_revision();
        // Poison-recovering read (round-11 B3): a poisoned lock used
        // to read as `last = 0` every poll, so the same revision was
        // reprocessed forever. The slot is a plain `u64` with no
        // invariant for a panic midway to break, and the `into_inner`
        // guard stays usable even though the poison flag itself
        // cannot be cleared on stable, so revision tracking keeps
        // working on a poisoned lock instead of spinning.
        let last = *self
            .video_revision
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if revision == 0 || revision == last {
            return;
        }
        let frame = core.get_video_frame();
        let (width, height) = if frame.len() >= 8 {
            (
                u32::from_le_bytes(frame[0..4].try_into().unwrap_or([0; 4])),
                u32::from_le_bytes(frame[4..8].try_into().unwrap_or([0; 4])),
            )
        } else {
            (0, 0)
        };
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || frame.len() < 8
            || frame.len() != expected.saturating_add(8)
        {
            // Malformed frame (B3): deliberately drop it AND advance
            // the revision, so the same malformed revision is not
            // refetched every poll (previously returned without
            // advancing, spinning on `get_video_frame` forever).
            // Surfaced once via the poll-mirror dedupe, which reports
            // through the transport feedback; a later valid frame
            // clears the source so a recurrence surfaces again.
            *self
                .video_revision
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = revision;
            self.note_poll_mirror_error("video frame", "Video frame invalid".to_owned());
            return;
        }
        self.video_frame = Some(frame[8..].to_vec());
        self.video_size = Some((width, height));
        self.clear_poll_mirror_error("video frame");
        // Advance through the poison-recovering guard too: the old
        // `if let Ok` skipped the advance on a poisoned lock and
        // re-stashed the identical frame every tick.
        *self
            .video_revision
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = revision;
    }

    /// Moufu connector poll. Same event discipline as the dock's live
    /// link timer: publish the snapshot when it changes while an outbound
    /// link is registered, and mirror the queue effects into the card.
    /// Runs every 8th tick (~250ms) so the drain does not contend with the
    /// 30 Hz engine poll.
    pub(in crate::ameui) fn poll_moufu(&mut self) {
        let Some(publisher) = self.moufu_publisher.clone() else {
            return;
        };
        if self.tick % 8 != 0 {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        if self.moufu_has_outbound.load(Ordering::Acquire) {
            let revision = core.project_layout_revision();
            let should_publish = self
                .moufu_last_revision
                .lock()
                .map(|last| *last != Some(revision))
                .unwrap_or(true);
            if should_publish {
                crate::ui_shared::moufu_layout::publish_project_snapshot(
                    &publisher,
                    &core,
                    core.audio_input_assignments()
                        .into_iter()
                        .map(|assignment| (assignment.track_id, assignment.channels))
                        .collect(),
                    true,
                );
                if let Ok(mut last) = self.moufu_last_revision.lock() {
                    *last = Some(revision);
                }
            }
        }
        for event in publisher.drain_events() {
            match event {
                MoufuEvent::ConnectionConfigured { enabled } => {
                    self.moufu_outbound_link_ids
                        .lock()
                        .map(|mut set| set.clear())
                        .unwrap_or(());
                    self.moufu_has_outbound.store(false, Ordering::Release);
                    self.moufu_last_revision
                        .lock()
                        .map(|mut rev| *rev = None)
                        .unwrap_or(());
                    self.moufu_remote_versions
                        .lock()
                        .map(|mut remote| remote.clear())
                        .unwrap_or(());
                    self.moufu_entity_labels.set(Vec::new());
                    self.moufu_entity_ids.set(Vec::new());
                    self.moufu_link_labels.set(Vec::new());
                    self.moufu_link_ids.set(Vec::new());
                    self.moufu_entity_selected.set(0);
                    self.moufu_link_selected.set(0);
                    self.moufu_remote_source.set(String::new());
                    self.moufu_preview
                        .set("No linked project state received.".to_owned());
                    self.moufu_status.set(if enabled {
                        "MOUFU CONNECTING".to_owned()
                    } else {
                        "MOUFU NOT CONFIGURED".to_owned()
                    });
                }
                MoufuEvent::Connected { server_version } => {
                    log::info!("Connected to Moufu server {server_version}");
                    self.moufu_status.set("MOUFU CONNECTED".to_owned());
                    let _ = publisher.list_entities();
                    let _ = publisher.list_links();
                }
                MoufuEvent::Disconnected { reason } => {
                    log::debug!("Moufu reconnect scheduled: {reason}");
                    self.moufu_outbound_link_ids
                        .lock()
                        .map(|mut set| set.clear())
                        .unwrap_or(());
                    self.moufu_has_outbound.store(false, Ordering::Release);
                    self.moufu_last_revision
                        .lock()
                        .map(|mut rev| *rev = None)
                        .unwrap_or(());
                    self.moufu_status.set("MOUFU RECONNECTING".to_owned());
                    self.status
                        .set(format!("MOUFU INTERRUPTED; RETRYING: {reason}"));
                }
                MoufuEvent::EntityList(entities) => {
                    let project_entities: Vec<_> = entities
                        .iter()
                        .filter(|entity| {
                            entity.data_type == HIRARI_PROJECT_DATA_TYPE
                                && entity.id.0 != HIRARI_PROJECT_ENTITY
                        })
                        .collect();
                    let labels: Vec<String> = project_entities
                        .iter()
                        .map(|entity| {
                            format!("{} · {} · {}", entity.source_app, entity.name, entity.id.0)
                        })
                        .collect();
                    let ids: Vec<String> = project_entities
                        .iter()
                        .map(|entity| entity.id.0.clone())
                        .collect();
                    let count = labels.len();
                    if !labels.is_empty() {
                        self.moufu_entity_selected.set(0);
                    }
                    self.moufu_entity_labels.set(labels);
                    self.moufu_entity_ids.set(ids);
                    self.moufu_status
                        .set(format!("MOUFU CONNECTED · {count} PROJECT ENTITIES"));
                }
                MoufuEvent::LinkList(links) => {
                    let outbound: HashSet<String> = links
                        .iter()
                        .filter(|link| {
                            link.source_entity.0 == HIRARI_PROJECT_ENTITY
                                && link.target_entity.0 != HIRARI_PROJECT_ENTITY
                                && link.status == LinkStatus::Active
                        })
                        .map(|link| link.link_id.to_string())
                        .collect();
                    let had_new = outbound.iter().any(|id| {
                        self.moufu_outbound_link_ids
                            .lock()
                            .map(|set| !set.contains(id))
                            .unwrap_or(true)
                    });
                    if had_new {
                        // A freshly linked peer needs the current snapshot
                        // even when the project has not moved. Only advance
                        // the revision once the republish actually lands,
                        // so a failed publish is retried next tick.
                        if publisher.republish_latest_layout() {
                            if let Ok(mut rev) = self.moufu_last_revision.lock() {
                                *rev = Some(core.project_layout_revision());
                            }
                        }
                    }
                    if outbound.is_empty() {
                        self.moufu_last_revision
                            .lock()
                            .map(|mut rev| *rev = None)
                            .unwrap_or(());
                    }
                    if let Ok(mut set) = self.moufu_outbound_link_ids.lock() {
                        *set = outbound.clone();
                    }
                    self.moufu_has_outbound
                        .store(!outbound.is_empty(), Ordering::Release);
                    let relevant: Vec<_> = links
                        .iter()
                        .filter(|link| {
                            link.source_entity.0 == HIRARI_PROJECT_ENTITY
                                || link.target_entity.0 == HIRARI_PROJECT_ENTITY
                        })
                        .collect();
                    let labels: Vec<String> = relevant
                        .iter()
                        .map(|link| {
                            format!(
                                "{} → {} · {:?}",
                                link.source_entity.0, link.target_entity.0, link.status
                            )
                        })
                        .collect();
                    let ids: Vec<String> = relevant
                        .iter()
                        .map(|link| link.link_id.to_string())
                        .collect();
                    let count = labels.len();
                    if !labels.is_empty() {
                        self.moufu_link_selected.set(0);
                    }
                    // Forget snapshots for sources whose links went away.
                    let inbound_sources: HashSet<&str> = links
                        .iter()
                        .filter(|link| {
                            link.target_entity.0 == HIRARI_PROJECT_ENTITY
                                && link.status == LinkStatus::Active
                        })
                        .map(|link| link.source_entity.0.as_str())
                        .collect();
                    if let Ok(mut versions) = self.moufu_remote_versions.lock() {
                        versions.retain(|source, _| inbound_sources.contains(source.as_str()));
                    }
                    let remote_source = self.moufu_remote_source.get();
                    if !remote_source.is_empty()
                        && !inbound_sources.contains(remote_source.as_str())
                    {
                        self.moufu_remote_source.set(String::new());
                        self.moufu_preview
                            .set("No active inbound project link.".to_owned());
                    }
                    self.moufu_link_labels.set(labels);
                    self.moufu_link_ids.set(ids);
                    self.moufu_status
                        .set(format!("MOUFU CONNECTED · {count} PROJECT LINKS"));
                }
                MoufuEvent::EntityUpdated(change) => {
                    let accepted = self
                        .moufu_remote_versions
                        .lock()
                        .map(|mut versions| {
                            accept_moufu_version(
                                &mut versions,
                                &change.entity_id.0,
                                change.version,
                                change.is_transient,
                            )
                        })
                        .unwrap_or(false);
                    if accepted {
                        let (source, preview) = linked_project_preview(
                            &change.entity_id.0,
                            change.version,
                            change.is_transient,
                            &change.payload,
                        );
                        self.moufu_remote_source.set(source);
                        self.moufu_preview.set(preview);
                    }
                }
                MoufuEvent::EntityState {
                    entity_id,
                    version,
                    payload,
                } => {
                    let accepted = self
                        .moufu_remote_versions
                        .lock()
                        .map(|mut versions| {
                            accept_moufu_version(&mut versions, &entity_id.0, version, false)
                        })
                        .unwrap_or(false);
                    if accepted {
                        let (source, preview) =
                            linked_project_preview(&entity_id.0, version, false, &payload);
                        self.moufu_remote_source.set(source);
                        self.moufu_preview.set(preview);
                    }
                }
                _ => {}
            }
        }
    }
}

fn range_label(kind: AudioExportKind) -> &'static str {
    match kind {
        AudioExportKind::Mix => "Mix",
        AudioExportKind::Cycle => "Cycle",
        AudioExportKind::Stems => "Stem",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn destination() -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("hirari-export-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        folder
    }

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
    }

    fn wait_for_dialog(app: &HirariAmeApp, core: &HirariCore) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.audio_export_request.borrow().is_some() && Instant::now() < deadline {
            app.poll_audio_export_dialog(core);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            app.audio_export_request.borrow().is_none(),
            "picker callback timed out"
        );
    }

    fn wait_for_render(app: &mut HirariAmeApp) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.audio_export_busy() && Instant::now() < deadline {
            app.poll_render();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            !app.audio_export_busy(),
            "export did not reach a terminal state"
        );
    }

    #[test]
    fn pause_and_resume_buttons_drive_the_bounce() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        // A long cycle range keeps the offline bounce in flight long
        // enough to pause it deterministically.
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(64.0);
        app.export_format.set(0);
        app.export_tail_index.set(0);
        let dir = destination();
        let path = dir.join("long cycle.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(dir.join("long cycle"));
        invoke(&mut app, "export.bounce_selection");
        wait_for_dialog(&app, &core);
        assert!(app.audio_export_active.get());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !core.pause_render() {
            assert!(Instant::now() < deadline, "export never became pausable");
            std::thread::sleep(Duration::from_millis(2));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.poll_render();
            if app.render_caption.get() == "Export paused" {
                break;
            }
            assert!(Instant::now() < deadline, "export did not pause");
            std::thread::sleep(Duration::from_millis(2));
        }

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let pause = harness
            .find_button("Pause export")
            .expect("pause button must paint");
        assert!(
            !harness.click_button(pause).unwrap(),
            "pause must be disabled while already paused"
        );
        if let Ok(output) = std::env::var("HIRARI_PAUSE_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&output))
                .unwrap();
        }
        let resume = harness
            .find_button("Resume export")
            .expect("resume button must paint");
        assert!(harness.click_button(resume).unwrap(), "resume must engage");

        let deadline = Instant::now() + Duration::from_secs(30);
        while harness.app().audio_export_busy() {
            harness.app_mut().poll_render();
            assert!(
                Instant::now() < deadline,
                "export did not finish after resume"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(harness.app().render_caption.get(), "Audio exported");
        let wav = std::fs::read(&path).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cycle_export_keeps_the_selected_path_format_and_frame_range() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.cycle_start_beats.set(1.0);
        app.cycle_end_beats.set(1.5);
        app.export_format.set(3);
        app.export_tail_index.set(5);
        let dir = destination();
        let path = dir.join("chosen cycle.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(dir.join("chosen cycle"));
        invoke(&mut app, "export.bounce_selection");
        // The picker must retain the initial settings even if state changes
        // before its result is delivered back to the UI.
        app.export_format.set(0);
        app.cycle_end_beats.set(6.0);
        wait_for_dialog(&app, &core);
        assert!(app.audio_export_active.get());
        wait_for_render(&mut app);
        assert_eq!(app.render_caption.get(), "Audio exported");
        assert_eq!(app.audio_export_destination.get(), Some(path.clone()));
        let wav = std::fs::read(&path).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        let fmt_chunk = wav.windows(4).position(|window| window == b"fmt ").unwrap();
        assert_eq!(
            u16::from_le_bytes(wav[fmt_chunk + 22..fmt_chunk + 24].try_into().unwrap()),
            24
        );
        let chunk = wav.windows(4).position(|window| window == b"data").unwrap();
        let data_len = u32::from_le_bytes(wav[chunk + 4..chunk + 8].try_into().unwrap());
        let frames = core.beats_to_samples(1.5) - core.beats_to_samples(1.0);
        assert_eq!(u64::from(data_len), frames * 2 * 3);

        ame_ui::platform::test_hooks::set_next_save_dialog(&path);
        invoke(&mut app, "spotlight.render master");
        wait_for_dialog(&app, &core);
        assert!(app.render_caption.get().contains("already exists"));
        assert_eq!(std::fs::read(&path).unwrap(), wav);
        app.poll_render();
        assert!(app.render_caption.get().contains("already exists"));

        let mix = dir.join("separate mix.wav");
        app.export_format.set(2);
        app.export_tail_index.set(1);
        ame_ui::platform::test_hooks::set_next_save_dialog(&mix);
        invoke(&mut app, "export.render");
        wait_for_dialog(&app, &core);
        wait_for_render(&mut app);
        assert_eq!(app.render_caption.get(), "Audio exported");
        assert_eq!(app.audio_export_destination.get(), Some(mix.clone()));
        assert!(core.validate_render_output(mix.to_str().unwrap(), false));
        if let Ok(shot) = std::env::var("HIRARI_AUDIO_EXPORT_SHOT") {
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 806,
                },
            )
            .unwrap();
            harness.set_full_bleed(true).unwrap();
            harness
                .render_frame_png(std::path::Path::new(&shot))
                .unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelling_between_stems_rolls_back_the_already_published_stem() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        assert_ne!(core.add_audio_track(), 0);
        assert_ne!(core.add_audio_track(), 0);
        let dir = destination();
        app.export_tail_index.set(0);
        ame_ui::platform::test_hooks::set_next_folder_dialog(&dir);
        invoke(&mut app, "export.stems");
        wait_for_dialog(&app, &core);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !core
            .get_bounce_status()
            .is_some_and(|(state, _)| state == 3)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(core.get_bounce_status().unwrap().0, 3);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        invoke(&mut app, "export.cancel");
        wait_for_render(&mut app);
        assert_eq!(app.render_caption.get(), "Export cancelled");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
