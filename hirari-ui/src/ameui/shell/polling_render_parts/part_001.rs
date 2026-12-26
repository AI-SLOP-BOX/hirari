

impl HirariAmeApp {

    pub(in crate::ameui) fn audio_export_busy(&self) -> bool {
        self.project_load_request.get().is_some()
            || self.backup_restore_request.get().is_some()
            || self.freeze_track_name.get().is_some()
            || self.audio_export_request.borrow().is_some()
            || self.render_in_place.borrow().is_some()
            || self.audio_export_active.get()
            // Batch 439: a running single-WAV loudness settle keeps
            // the export busy (its caption/file are not final yet).
            || self.single_loudness_settle.borrow().is_some()
            // Batch 440: a running queue WAV settle also owns busy.
            || queue_loudness_settle_with(|slot| slot.is_some())
            || self.stem_export_active.get()
            || self
                .core
                .as_ref()
                .and_then(|core| core.get_bounce_status())
                .is_some_and(|(state, _)| matches!(state, 1 | 2 | 6))
    }

    /// Drops the in-flight single-export scratch file (failure /
    /// cancel paths; the encode wrapper consumes it on settle).
    fn remove_single_export_scratch(&self) {
        if let Some(scratch) = self.audio_export_scratch.get() {
            self.audio_export_scratch.set(None);
            let _ = std::fs::remove_file(scratch);
        }
    }

    /// Settle step for single Mix/Cycle exports in encoder formats
    /// (4-7): encodes the bounce scratch WAV to the chosen
    /// destination through the bridge writers. `Some(Err)` carries
    /// the failure detail for the caption; `None` means "not a
    /// single-codec export" (WAV singles and queue jobs keep their
    /// existing settle paths) or a racing cancel (scratch removed,
    /// caller captions the cancel). `Ok(Some((outcome, target)))`
    /// carries the loudness normalization outcome applied to the
    /// scratch before encoding, so the caller captions the achieved
    /// result exactly like the single-WAV path; `Ok(None)` is a
    /// normalize-off encode.
    fn finish_single_export_encode(
        &self,
        core: &HirariCore,
    ) -> Option<Result<Option<(hirari_core_bridge::export::LoudnessNormalizeOutcome, f32)>, String>>
    {
        let scratch = self.audio_export_scratch.get()?;
        self.audio_export_scratch.set(None);
        let destination = self.audio_export_destination.get()?;
        let format = render_format_for_extension(destination.extension()?.to_str()?)?;
        let (codec, _) = single_export_codec(format)?;
        if self.audio_export_cancelling.get() {
            let _ = std::fs::remove_file(&scratch);
            return None;
        }
        let core_ptr = core as *const HirariCore as usize;
        // Stored export loudness preset: the gain lands on the
        // scratch WAV before encoding, so the encoder and every
        // downstream consumer only ever see the normalized copy. A
        // refusal (silence) fails the export here — no destination
        // file is published unnormalized under a normalized request.
        let mut normalized = None;
        if let Some(preset) = crate::ameui::cards::queue_loudness_preset(core_ptr) {
            let (target, ceiling) = preset.limits();
            match normalize_published_wav_loudness(&scratch, target, ceiling) {
                Ok(outcome) => normalized = Some((outcome, target)),
                Err(error) => {
                    let _ = std::fs::remove_file(&scratch);
                    return Some(Err(format!(
                        "loudness normalize refused: {}",
                        loudness_normalize_refusal(&error)
                    )));
                }
            }
        }
        let bitrate = crate::ameui::cards::queue_lossy_bitrate(core_ptr, format);
        let response: serde_json::Value = serde_json::from_str(&core.encode_single_export_json(
            codec,
            u32::from(bitrate),
            &scratch.to_string_lossy(),
            &destination.to_string_lossy(),
        ))
        .unwrap_or_default();
        if response["ok"].as_bool().unwrap_or(false) {
            Some(Ok(normalized))
        } else {
            let detail = response["error"]
                .as_str()
                .or_else(|| response["code"].as_str())
                .unwrap_or("encoding failed")
                .to_owned();
            Some(Err(detail))
        }
    }

    pub(in crate::ameui) fn choose_audio_export(&self, kind: AudioExportKind) {
        // The Mix/Cycle/Stems buttons stay enabled while the save
        // dialog is open (they disable only on `audio_export_busy`,
        // which excludes it), so this refusal must be reported like
        // the recording and cycle-range refusals below instead of
        // returning silently behind the open dialog.
        if self.save_dialog_open.get() {
            self.render_caption
                .set("Another file dialog is open".to_owned());
            return;
        }
        if self.project_load_request.get().is_some()
            || self.audio_export_busy()
            || self.close_confirm.get()
        {
            return;
        }
        let Some(core) = &self.core else { return };
        self.workspace_screen.set("PROJECT".to_owned());
        self.show_spotlight.set(false);
        self.audio_export_destination.set(None);
        self.audio_export_scratch.set(None);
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
                // Encoder formats (4-7) name/filter by codec: the
                // bounce renders a scratch WAV and the settle
                // encodes it to this destination (see
                // poll_audio_export_dialog).
                let format_code = self.export_format.get();
                let (extension, filter_label) = match single_export_codec(format_code) {
                    Some((_, extension)) => (extension, render_format_label(format_code)),
                    None => ("wav", "WAV audio"),
                };
                let handle = dialog
                    .set_file_name(format!("{name}-{suffix}.{extension}"))
                    .add_filter(filter_label, &[extension])
                    .save_file_handle();
                store_dialog_handle(&slot, handle);
            }
        }
    }

    /// Batch 557: when auto-split is on, separate a finished
    /// WAV bounce into classical stem files beside it and
    /// append the outcome to the render caption. Batch 558
    /// extends coverage to queue jobs and async loudness
    /// settles: callers hook every WAV completion point; the
    /// guards here skip while a loudness settle is pending
    /// (caption still "Normalizing loudness…"), for missing
    /// files, and for non-WAV destinations.
    pub(in crate::ameui) fn maybe_auto_separate_bounce(
        &self,
        core: &HirariCore,
        destination: &std::path::Path,
    ) {
        if !self.export_auto_separate.get() {
            return;
        }
        if self.render_caption.get() == "Normalizing loudness…" {
            return;
        }
        self.auto_separate_finished_bounce(core, destination);
    }

    /// Unconditional core of the auto-split (batch 558):
    /// callers at async/queue completion points invoke this
    /// directly after their outcome caption lands.
    pub(in crate::ameui) fn auto_separate_finished_bounce(
        &self,
        core: &HirariCore,
        destination: &std::path::Path,
    ) {
        if !self.export_auto_separate.get() {
            return;
        }
        if !destination.exists() {
            return;
        }
        let is_wav = destination
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("wav"))
            .unwrap_or(false);
        if !is_wav {
            return;
        }
        let document: serde_json::Value = serde_json::from_str(
            &core.separate_four_stems_diagnostic_json(&destination.to_string_lossy()),
        )
        .unwrap_or_default();
        let caption = self.render_caption.get();
        if document["ok"].as_bool() == Some(true) {
            self.render_caption
                .set(format!("{caption} · stems separated beside it"));
            self.set_transport_feedback(
                "Bounce separated into vocals/drums/bass/other WAVs (classical)".to_owned(),
            );
        } else {
            let error = document["error"].as_str().unwrap_or("unknown error");
            self.render_caption
                .set(format!("{caption} · stem separation failed: {error}"));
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
                let extension = single_export_codec(request.format)
                    .map(|(_, extension)| extension)
                    .unwrap_or("wav");
                destination.set_extension(extension);
            }
            self.audio_export_destination.set(Some(destination.clone()));
            // Batch 439: a new export supersedes any in-flight
            // loudness settle from the previous one.
            self.single_loudness_settle.borrow_mut().take();
            if self.recording_active.get() || self.recording_processing.get() {
                self.render_caption
                    .set("Finish recording before exporting audio".to_owned());
                continue;
            }
            if matches!(request.kind, AudioExportKind::Stems) {
                self.start_stem_export(core, &destination, request.format, request.tail_seconds);
                continue;
            }
            // Encoder formats (4-7) bounce to a PCM16 scratch WAV
            // (engine format 0); the settle encodes it to the chosen
            // destination. ffmpeg gates BEFORE the bounce so an
            // absent ffmpeg fails explicitly instead of after a
            // wasted render (queue parity).
            let (bounce_destination, bounce_format) = if let Some((codec, _)) =
                single_export_codec(request.format)
            {
                let gate: serde_json::Value =
                    serde_json::from_str(&core.export_ffmpeg_gate_json(codec)).unwrap_or_default();
                if !gate["ok"].as_bool().unwrap_or(false) {
                    let detail = gate["error"]
                        .as_str()
                        .or_else(|| gate["code"].as_str())
                        .unwrap_or("ffmpeg is required for this export format");
                    self.render_caption.set(format!("Export failed: {detail}"));
                    continue;
                }
                let scratch = single_export_scratch_path(&destination);
                self.audio_export_scratch.set(Some(scratch.clone()));
                (scratch, 0)
            } else {
                (destination.clone(), request.format)
            };
            match core.queue_audio_export(
                &bounce_destination,
                bounce_format,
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
        let core_ptr = core as *const HirariCore as usize;
        // A fresh batch supersedes any stale encode context for this
        // core (keyed address reuse / an earlier aborted batch).
        clear_stem_encode_run(core_ptr);
        // Encoder formats (4-7) render the stem batch at PCM16 WAV
        // (format 0: core names stems `.wav` regardless of the batch
        // format and settle validates WAV), then each stem WAV is
        // encoded to the chosen codec at batch Complete. ffmpeg gates
        // BEFORE the batch so an absent ffmpeg fails explicitly
        // instead of after a wasted render (queue / single parity);
        // WAV-family codes 0-3 keep today's exact path.
        let encoder = single_export_codec(format);
        if let Some((codec, _)) = encoder {
            if let Some(detail) = ffmpeg_gate_failure(core, codec) {
                self.render_caption
                    .set(format!("Stem export failed: {detail}"));
                return;
            }
        }
        let prepare_format = if encoder.is_some() { 0 } else { format };
        let prepared = core.stem_batch_prepare(directory, prepare_format, &[], tail, false, true);
        if let Some(reason) = prepare_rejected(&prepared) {
            self.render_caption.set(reason);
        } else {
            if let Some((codec, extension)) = encoder {
                let bitrate = crate::ameui::cards::queue_lossy_bitrate(core_ptr, format);
                arm_stem_encode_run(core_ptr, codec, extension, u32::from(bitrate));
            }
            self.queue_next_stem(core, "Stem export started".to_owned());
        }
    }

    /// One settle-encode tick for an encoder-format stems batch:
    /// encodes the front pending stem WAV to its codec destination
    /// (consuming the WAV) and captions progress per stem. Returns
    /// true when an encode-phase tick ran (the caller then skips the
    /// bounce match for this poll — the batch itself is Complete, so
    /// no bounce state may be settled again). Cancel stops the
    /// queue: already-encoded stems stay, remaining WAV stems stay
    /// as-is. An encode failure stops the queue the same way (the
    /// failed stem's WAV is consumed by the encode wrapper and its
    /// partial destination removed there), captioning stem + detail.
    fn drive_stem_encode(&mut self, core: &HirariCore) -> bool {
        let core_ptr = core as *const HirariCore as usize;
        let Some((wav, codec, extension, bitrate, index, total)) = stem_encode_run_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != core_ptr {
                return None;
            }
            let wav = run.pending.front()?.clone();
            Some((
                wav,
                run.codec,
                run.extension,
                run.bitrate_kbps,
                run.encoded + 1,
                run.total,
            ))
        }) else {
            return false;
        };
        if self.audio_export_cancelling.get() {
            clear_stem_encode_run(core_ptr);
            self.stem_export_active.set(false);
            self.audio_export_cancelling.set(false);
            self.render_caption.set("Export cancelled".to_owned());
            return true;
        }
        let destination = stem_encode_destination(&wav, extension);
        self.render_caption
            .set(stem_encode_progress_caption(index, total, &wav));
        let response: serde_json::Value = serde_json::from_str(&core.encode_single_export_json(
            codec,
            bitrate,
            &wav.to_string_lossy(),
            &destination.to_string_lossy(),
        ))
        .unwrap_or_default();
        if response["ok"].as_bool().unwrap_or(false) {
            let mut finished_total = None;
            stem_encode_run_with(|slot| {
                if let Some(run) = slot.as_mut() {
                    if run.core_ptr == core_ptr && run.pending.front() == Some(&wav) {
                        run.pending.pop_front();
                        run.encoded += 1;
                        if run.pending.is_empty() {
                            finished_total = Some(run.total);
                        }
                    }
                }
                if finished_total.is_some() {
                    *slot = None;
                }
            });
            if let Some(total) = finished_total {
                self.stem_export_active.set(false);
                self.audio_export_cancelling.set(false);
                let message = format!("Exported {total} stems");
                self.render_caption.set(message.clone());
                self.set_transport_feedback(message);
            }
        } else {
            let detail = response["error"]
                .as_str()
                .or_else(|| response["code"].as_str())
                .unwrap_or("encoding failed");
            clear_stem_encode_run(core_ptr);
            self.stem_export_active.set(false);
            self.audio_export_cancelling.set(false);
            self.render_caption
                .set(stem_encode_failure_caption(&wav, detail));
        }
        true
    }

    pub(in crate::ameui) fn queue_next_stem(&self, core: &HirariCore, caption: String) {
        match stem_step(&core.stem_batch_next()) {
            StemStep::Ready { output, format, .. } if kick_stem(core, &output, format) => {
                self.stem_export_active.set(true);
                self.render_caption.set(caption);
            }
            step => {
                core.stem_batch_abort();
                clear_stem_encode_run(core as *const HirariCore as usize);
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

    /// Arms a queue run for the folder the RUN QUEUE dialog picked.
    /// No-op while a job from an earlier run is still in flight: that
    /// run keeps its own folder and the new pick is dropped, rather
    /// than orphaning the in-flight job's settle. Returns false when
    /// the pick was dropped.
    pub(in crate::ameui) fn begin_export_queue_run(
        &self,
        core: &HirariCore,
        output_dir: std::path::PathBuf,
        total: usize,
    ) -> bool {
        let ptr = core as *const HirariCore as usize;
        let mut armed = false;
        export_queue_run_with(|slot| {
            let in_flight = slot
                .as_ref()
                .is_some_and(|run| run.core_ptr == ptr && run.current_name.is_some());
            if !in_flight {
                *slot = Some(ExportQueueRun {
                    core_ptr: ptr,
                    output_dir,
                    total,
                    completed: 0,
                    current_name: None,
                    current_destination: None,
                });
                armed = true;
            }
        });
        armed
    }

    /// The in-flight queue-job caption prefix (`Exporting queue job
    /// i/N: name`) for `core`, if a queue job is on the worker.
    fn export_queue_progress_prefix(&self, core: &HirariCore) -> Option<String> {
        let ptr = core as *const HirariCore as usize;
        export_queue_run_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != ptr {
                return None;
            }
            let name = run.current_name.as_ref()?;
            Some(format!(
                "Exporting queue job {}/{}: {}",
                run.completed + 1,
                run.total,
                name
            ))
        })
    }

    /// Settles the in-flight queue job on the bridge (completed drops
    /// exactly that front job; failed/cancelled drop it and stop the
    /// run) and clears the run context on every stop condition. Starts
    /// nothing itself — the next job is started by
    /// `drive_export_queue` at the end of the same poll.
    fn settle_export_queue_job(
        &mut self,
        core: &HirariCore,
        outcome: &str,
        error: Option<String>,
    ) -> Option<ExportQueueSettled> {
        let ptr = core as *const HirariCore as usize;
        let (name, total, completed_before, output_dir) = export_queue_run_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != ptr {
                return None;
            }
            let name = run.current_name.clone()?;
            Some((name, run.total, run.completed, run.output_dir.clone()))
        })?;
        let response: serde_json::Value = serde_json::from_str(&core.finish_export_queue_job_json(
            &name,
            outcome,
            error.as_deref(),
        ))
        .unwrap_or_default();
        let removed = response["removed"].as_bool().unwrap_or(false);
        let loudness = response["loudness"].as_object().and_then(|value| {
            Some(hirari_core_bridge::export::LoudnessNormalizeOutcome {
                applied_db: value["applied_db"].as_f64()? as f32,
                achieved_lufs: value["achieved_lufs"].as_f64().map(|v| v as f32),
                ceiling_capped: value["ceiling_capped"].as_bool().unwrap_or(false),
                peak_normalized_fallback: value["peak_normalized_fallback"]
                    .as_bool()
                    .unwrap_or(false),
                ceiling_dbtp: value["ceiling_dbtp"].as_f64().unwrap_or(0.0) as f32,
            })
        });
        let bridge_outcome = response["outcome"].as_str().unwrap_or(outcome).to_owned();
        let queued_after = response["queued"].as_u64().unwrap_or(0) as usize;
        let completed = completed_before + usize::from(outcome == "completed" && removed);
        let finished_all = outcome == "completed" && removed && queued_after == 0;
        let stop = outcome != "completed" || finished_all || !removed;
        export_queue_run_with(|slot| {
            let clear = match slot.as_mut() {
                Some(run) if run.core_ptr == ptr => {
                    run.completed = completed;
                    run.current_name = None;
                    run.current_destination = None;
                    stop
                }
                _ => false,
            };
            if clear {
                *slot = None;
            }
        });
        Some(ExportQueueSettled {
            loudness,
            outcome: outcome.to_owned(),
            bridge_outcome,
            removed,
            name,
            index: completed_before + 1,
            total,
            completed,
            finished_all,
            output_dir,
        })
    }

    /// Starts the next queue job when no bounce is active. Called from
    /// the export-queue drain in `poll_engine` and at the end of
    /// `poll_render` (so a settle advances the queue in the same poll
    /// the settle was observed in). The bridge start only enqueues on
    /// the render worker — this returns as soon as the job is queued,
    /// never when it is rendered.
    pub(in crate::ameui) fn drive_export_queue(&mut self, core: &HirariCore) {
        if self.audio_export_active.get() || self.stem_export_active.get() {
            return;
        }
        // Batch 440: never start the next job while a queue WAV
        // settle thread owns the current job's file.
        if queue_loudness_settle_with(|slot| slot.is_some()) {
            return;
        }
        // Another bounce (stem batch, render-in-place, …) owns the
        // worker; retry next poll instead of treating the bridge's
        // bounce_busy refusal as a queue failure.
        if core
            .bounce_snapshot()
            .is_some_and(|snapshot| matches!(snapshot.state, 1 | 2 | 6))
        {
            return;
        }
        let ptr = core as *const HirariCore as usize;
        let Some((output_dir, total, completed)) = export_queue_run_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != ptr || run.current_name.is_some() {
                return None;
            }
            Some((run.output_dir.clone(), run.total, run.completed))
        }) else {
            return;
        };
        let response: serde_json::Value = serde_json::from_str(
            &core.start_next_export_queue_job_json(&output_dir.to_string_lossy()),
        )
        .unwrap_or_default();
        if response["ok"].as_bool() == Some(true) && response["started"].as_bool() == Some(true) {
            let name = response["name"].as_str().unwrap_or_default().to_owned();
            let destination = response["destination"]
                .as_str()
                .map(std::path::PathBuf::from);
            export_queue_run_with(|slot| {
                if let Some(run) = slot.as_mut() {
                    if run.core_ptr == ptr {
                        run.current_name = Some(name.clone());
                        run.current_destination = destination.clone();
                    }
                }
            });
            if let Some(destination) = destination {
                self.audio_export_destination.set(Some(destination));
            }
            self.audio_export_active.set(true);
            self.audio_export_cancelling.set(false);
            self.render_caption.set(format!(
                "Exporting queue job {}/{}: {}",
                completed + 1,
                total,
                name
            ));
        } else if response["ok"].as_bool() == Some(true) {
            // Queue drained underneath the run (or a zero-job run):
            // finish with the count confirmed this run.
            export_queue_run_with(|slot| *slot = None);
            let message = format!(
                "Export queue finished: {completed} file(s) in {}",
                output_dir.display()
            );
            self.render_caption.set(message.clone());
            self.set_transport_feedback(message);
        } else {
            // Pre-start failure (codec, filename, destination): the
            // job stays queued on the bridge; stop this run here.
            export_queue_run_with(|slot| *slot = None);
            let detail = response["error"]
                .as_str()
                .or_else(|| response["code"].as_str())
                .unwrap_or("rejected");
            let message = format!("Export queue failed: {detail}");
            self.render_caption.set(message.clone());
            self.set_transport_feedback(message);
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
            // A pending stem-encode queue also accepts the cancel:
            // the bounce is already Complete there, so `drive_stem_encode`
            // observes `audio_export_cancelling` and stops encoding.
            let stem_encoding = stem_encode_pending_for(std::rc::Rc::as_ptr(core) as usize);
            if core.cancel_render()
                || stem_encoding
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

    /// Spawns the single-WAV loudness settle thread for a finished
    /// bounce (batch 439). Returns false for encoder formats (their
    /// settle encodes the scratch in-poll and must not race this
    /// thread on the destination file) — the caller then runs the
    /// historical synchronous settle.
    pub(in crate::ameui) fn try_spawn_single_wav_loudness_settle(
        &self,
        destination: std::path::PathBuf,
        target_lufs: f32,
        ceiling_dbtp: f32,
    ) -> bool {
        if single_export_codec(self.export_format.get()).is_some() {
            return false;
        }
        let generation = self.single_loudness_generation.get() + 1;
        self.single_loudness_generation.set(generation);
        let receiver = spawn_single_wav_loudness_settle(destination, target_lufs, ceiling_dbtp);
        *self.single_loudness_settle.borrow_mut() = Some((generation, receiver));
        true
    }
}
