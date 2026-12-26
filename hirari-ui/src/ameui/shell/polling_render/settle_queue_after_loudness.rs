

impl HirariAmeApp {


    /// Settles the queue job whose WAV loudness settle thread has
    /// finished (batch 440): applies the same decision the
    /// synchronous settle did (Normalized → completed + suffix;
    /// Refused → remove file + failed; Skipped → completed +
    /// suffix) and advances the queue. `harvest` is the finished
    /// thread result (`None` = still running: the poll stays in
    /// the normalizing caption and the queue does not advance).
    fn settle_queue_after_loudness(
        &mut self,
        core: &HirariCore,
        harvest: Option<
            Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>,
        >,
        queue_target: Option<f32>,
    ) {
        let Some(harvest) = harvest else {
            return;
        };
        let core_ptr = core as *const HirariCore as usize;
        let Some((name, Some(destination))) = export_queue_current_run(core_ptr) else {
            return;
        };
        let mut queue_loudness: Option<(
            hirari_core_bridge::export::LoudnessNormalizeOutcome,
            f32,
        )> = None;
        let mut queue_normalize_failure: Option<String> = None;
        let mut queue_normalize_skipped: Option<String> = None;
        let target = queue_target.unwrap_or_default();
        match harvest {
            Ok(outcome) => queue_loudness = Some((outcome, target)),
            Err((true, detail)) => {
                let _ = std::fs::remove_file(&destination);
                queue_normalize_failure =
                    Some(format!("loudness normalize refused for {name}: {detail}"));
            }
            Err((false, detail)) => {
                queue_normalize_skipped = Some(format!("loudness normalize skipped: {detail}"));
            }
        }
        let queue_outcome = if queue_normalize_failure.is_some() {
            "failed"
        } else if self.audio_export_cancelling.get() {
            "cancelled"
        } else {
            "completed"
        };
        if let Some(settled) =
            self.settle_export_queue_job(core, queue_outcome, queue_normalize_failure.clone())
        {
            // Batch 558: auto-split the finished async-settled
            // queue job's WAV beside it.
            if settled.outcome == "completed" {
                self.auto_separate_finished_bounce(core, &destination);
            }
            if let Some(message) = &queue_normalize_failure {
                let caption = format!("Export queue failed: {message}");
                self.render_caption.set(caption.clone());
                self.set_transport_feedback(caption);
            } else if settled.outcome == "cancelled" {
                self.render_caption.set("Export cancelled".to_owned());
            } else {
                let suffix =
                    if settled.removed && settled.bridge_outcome == "completed" {
                        queue_loudness
                            .as_ref()
                            .map(|(outcome, target)| loudness_outcome_suffix(outcome, *target))
                            .or_else(|| queue_normalize_skipped.clone())
                            .or_else(|| {
                                settled.loudness.as_ref().zip(queue_target).map(
                                    |(outcome, target)| loudness_outcome_suffix(outcome, target),
                                )
                            })
                    } else {
                        None
                    };
                if settled.finished_all {
                    let message = queue_finished_caption(
                        settled.completed,
                        &settled.output_dir,
                        suffix.as_deref(),
                    );
                    self.render_caption.set(message.clone());
                    self.set_transport_feedback(message);
                } else {
                    let caption = queue_job_completed_caption(
                        settled.index,
                        settled.total,
                        &settled.name,
                        suffix.as_deref(),
                    );
                    if suffix.is_some() {
                        self.set_transport_feedback(caption.clone());
                    }
                    self.render_caption.set(caption);
                }
            }
        }
        self.drive_export_queue(core);
    }

    /// Harvests the single-WAV loudness settle thread (batch 439).
    /// True while a settle owns this poll tick: pending captions
    /// "Normalizing loudness…", finished captions the outcome (or
    /// the silent removal) exactly as the synchronous settle did.
    /// A cancel clears the slot and captions the cancellation; the
    /// detached thread may still finish its rewrite, but its
    /// result is discarded.
    /// Harvests an in-flight queue WAV loudness settle thread
    /// (batch 440). Returns `Some(result)` when the thread has
    /// finished and the run context still names this job on this
    /// core; `None` while pending (captioned as normalizing) or
    /// when no settle is in flight / the job moved on (discarded).
    pub(in crate::ameui) fn drive_queue_wav_loudness_settle(
        &self,
        core: &HirariCore,
    ) -> Option<Option<Result<hirari_core_bridge::export::LoudnessNormalizeOutcome, (bool, String)>>>
    {
        let core_ptr = core as *const HirariCore as usize;
        // A cancel owns the job now: discard the settle thread's
        // result (its rewrite may still land; the job settles
        // cancelled through the state-5 path, never from here).
        if self.audio_export_cancelling.get() {
            queue_loudness_settle_with(|slot| {
                if slot.as_ref().is_some_and(|run| run.core_ptr == core_ptr) {
                    *slot = None;
                }
            });
            return None;
        }
        let received = queue_loudness_settle_with(|slot| {
            let run = slot.as_ref()?;
            if run.core_ptr != core_ptr {
                return None;
            }
            // A run context naming a different job (or none) means
            // this settle is stale: drop it without harvesting.
            let current = export_queue_run_with(|run_slot| {
                run_slot
                    .as_ref()
                    .filter(|queue_run| queue_run.core_ptr == core_ptr)
                    .and_then(|queue_run| queue_run.current_name.clone())
            });
            if current.as_deref() != Some(run.name.as_str()) {
                *slot = None;
                return None;
            }
            match run.receiver.try_recv() {
                Ok(result) => {
                    *slot = None;
                    Some(Some(result))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => Some(None),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    *slot = None;
                    Some(Some(Err((false, "worker lost".to_owned()))))
                }
            }
        })?;
        if received.is_none() {
            self.render_caption.set("Normalizing loudness…".to_owned());
        }
        Some(received)
    }

    pub(in crate::ameui) fn drive_single_wav_loudness_settle(
        &self,
        core: &std::rc::Rc<HirariCore>,
    ) -> bool {
        let pending = {
            let slot = self.single_loudness_settle.borrow();
            slot.as_ref()
                .map(|(generation, receiver)| (*generation, receiver.try_recv()))
        };
        let Some((generation, received)) = pending else {
            return false;
        };
        if self.audio_export_cancelling.get() {
            self.single_loudness_settle.borrow_mut().take();
            self.render_caption.set("Export cancelled".to_owned());
            return true;
        }
        match received {
            Ok(result) => {
                self.single_loudness_settle.borrow_mut().take();
                if generation == self.single_loudness_generation.get() {
                    let core_ptr = std::rc::Rc::as_ptr(core) as usize;
                    if let (Some(preset), Some(destination)) = (
                        crate::ameui::cards::queue_loudness_preset(core_ptr),
                        self.audio_export_destination.get(),
                    ) {
                        let caption =
                            single_wav_settle_caption(&result, &destination, preset.limits().0);
                        self.render_caption.set(caption);
                        // Batch 558: auto-split the normalized
                        // file now that the async settle landed.
                        if destination.exists() {
                            self.auto_separate_finished_bounce(core, &destination);
                        }
                    }
                }
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.render_caption.set("Normalizing loudness…".to_owned());
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.single_loudness_settle.borrow_mut().take();
                self.render_caption
                    .set("Export failed: loudness normalize skipped: worker lost".to_owned());
                true
            }
        }
    }

    pub(in crate::ameui) fn poll_render(&mut self) {
        self.poll_render_in_place_import();
        let stems = self.stem_export_active.get();
        // Batch 439: an in-flight loudness settle keeps the poll
        // alive after the bounce flags clear (harvested below).
        if !stems
            && !self.audio_export_active.get()
            && self.single_loudness_settle.borrow().is_none()
            && queue_loudness_settle_with(|slot| slot.is_none())
        {
            return;
        }
        let Some(core) = self.core.clone() else {
            return;
        };
        let core_ptr = std::rc::Rc::as_ptr(&core) as usize;
        // Encoder-format stems settle phase: the batch is Complete and
        // pending WAV stems encode one per tick. This runs before the
        // bounce match (which would try to settle the finished batch
        // again) and needs no live bounce snapshot.
        if self.drive_stem_encode(&core) {
            return;
        }
        // Batch 439: harvest a finished single-WAV loudness settle
        // (or keep captioning its pending state) before the bounce
        // match — by now the bounce itself is already terminal, so
        // the settle's caption is the export's final word.
        if self.drive_single_wav_loudness_settle(&core) {
            return;
        }
        // Batch 440: harvest an in-flight queue WAV settle before
        // drive_export_queue below can start the next job. A
        // still-running settle owns this poll tick (normalizing
        // caption already set); a finished one settles the job.
        if let Some(harvest) = self.drive_queue_wav_loudness_settle(&core) {
            let queue_target = export_queue_current_run(core_ptr)
                .and_then(|(name, _)| export_queue_job_loudness(&core, &name))
                .map(|job| job.target_lufs);
            self.settle_queue_after_loudness(&core, harvest, queue_target);
            return;
        }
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
                    clear_stem_encode_run(core_ptr);
                    self.stem_export_active.set(false);
                    self.render_caption.set("Export cancelled".to_owned());
                }
                StemStep::StemDone { rendered, total } => self.queue_next_stem(
                    &core,
                    format!("Exported stem {rendered} of {total} · Next queued"),
                ),
                StemStep::Complete { outputs, .. } => {
                    if self.audio_export_cancelling.get() {
                        // The batch has already settled, so a cancellation
                        // that landed during the final stem only changes
                        // the caption (encoder stems likewise stay WAV,
                        // unencoded).
                        clear_stem_encode_run(core_ptr);
                        self.stem_export_active.set(false);
                        self.render_caption.set("Export cancelled".to_owned());
                    } else if seed_stem_encode_run(
                        core_ptr,
                        outputs
                            .iter()
                            .map(|output| std::path::PathBuf::from(output.as_str()))
                            .collect(),
                    ) {
                        // Encoder-format batch: keep the stem-active
                        // flag (busy/cancel surface) and encode one
                        // stem per poll tick, starting with this tick.
                        self.stem_export_active.set(true);
                        self.drive_stem_encode(&core);
                    } else {
                        clear_stem_encode_run(core_ptr);
                        self.stem_export_active.set(false);
                        self.render_caption
                            .set(format!("Exported {} stems", outputs.len()));
                    }
                }
                step => {
                    core.stem_batch_abort();
                    clear_stem_encode_run(core_ptr);
                    self.stem_export_active.set(false);
                    self.render_caption.set(match step {
                        StemStep::Failed(reason) => reason,
                        _ => "Stem export reported an unexpected result".to_owned(),
                    });
                }
            },
            3 => {
                self.audio_export_active.set(false);
                // Queue job settled successfully (or finished despite a
                // racing cancel, mirroring the single-export caption):
                // confirm exactly that job on the bridge. A completed
                // run reports the finished count; a mid-queue settle
                // captions the done job and the drive below starts the
                // next one.
                // WAV queue jobs bounce straight to their destination;
                // a normalize job takes its loudness gain on that
                // published file now, before the job is confirmed.
                // Only the true silence refusal removes the
                // unnormalized file and settles the job as failed
                // (see `queue_wav_loudness_settle`); decode-capacity /
                // IO / format errors keep the published file, settle
                // the job completed, and caption the honest
                // skipped-normalize suffix — single-WAV parity, no
                // deleting a successfully bounced programme. Non-WAV
                // jobs normalize inside their settle encode (core)
                // and the bridge returns the achieved outcome on the
                // settle response (batch 427), captioned below from
                // `settled.loudness`. Either way a
                // successful normalize's outcome is captioned on the
                // job completion status below (reached /
                // ceiling-capped / unmeasured fallback, like the
                // single-WAV caption); normalize-off jobs caption
                // exactly as before.
                let mut queue_normalize_failure: Option<String> = None;
                let mut queue_loudness: Option<(
                    hirari_core_bridge::export::LoudnessNormalizeOutcome,
                    f32,
                )> = None;
                let mut queue_normalize_skipped: Option<String> = None;
                let mut queue_target: Option<f32> = None;
                let mut queue_destination: Option<std::path::PathBuf> = None;
                if !self.audio_export_cancelling.get() {
                    if let Some((name, Some(destination))) = export_queue_current_run(core_ptr) {
                        queue_destination = Some(destination.clone());
                        if let Some(job) = export_queue_job_loudness(&core, &name) {
                            let target = job.target_lufs;
                            queue_target = Some(target);
                            if job.codec == "WAV" {
                                let ceiling =
                                    hirari_core_bridge::export::loudness_ceiling_for_target(target);
                                // Batch 440: the WAV normalize runs
                                // on a worker thread; this tick only
                                // spawns it (captioned normalizing).
                                // The job settles from the thread
                                // result in settle_queue_after_loudness
                                // — same decisions, off the poll thread.
                                queue_loudness_settle_with(|slot| {
                                    *slot = Some(QueueLoudnessSettleRun {
                                        core_ptr,
                                        name: name.clone(),
                                        receiver: spawn_queue_wav_loudness_settle(
                                            destination.clone(),
                                            target,
                                            ceiling,
                                        ),
                                    });
                                });
                                self.render_caption.set("Normalizing loudness…".to_owned());
                                return;
                                #[allow(unreachable_code)]
                                match queue_wav_loudness_settle(
                                    &name,
                                    normalize_published_wav_loudness(&destination, target, ceiling),
                                ) {
                                    QueueWavLoudnessSettle::Normalized(outcome) => {
                                        queue_loudness = Some((outcome, target))
                                    }
                                    QueueWavLoudnessSettle::Refused { message } => {
                                        let _ = std::fs::remove_file(&destination);
                                        queue_normalize_failure = Some(message);
                                    }
                                    QueueWavLoudnessSettle::Skipped { suffix } => {
                                        // Keep the published file and
                                        // settle completed below; the
                                        // skipped suffix is captioned
                                        // only on a confirmed completion.
                                        queue_normalize_skipped = Some(suffix);
                                    }
                                }
                            }
                            // Non-WAV jobs: the loudness outcome rides the
                            // settle response (batch 427) and is captioned
                            // from `settled.loudness` below — no measure-only
                            // recompute from the scratch anymore.
                        }
                    }
                }
                let queue_outcome = if queue_normalize_failure.is_some() {
                    "failed"
                } else if self.audio_export_cancelling.get() {
                    "cancelled"
                } else {
                    "completed"
                };
                if let Some(settled) = self.settle_export_queue_job(
                    &core,
                    queue_outcome,
                    queue_normalize_failure.clone(),
                ) {
                    // Batch 558: auto-split the finished queue
                    // job's WAV beside it.
                    if settled.outcome == "completed" {
                        if let Some(destination) = &queue_destination {
                            self.auto_separate_finished_bounce(&core, destination);
                        }
                    }
                    if let Some(message) = &queue_normalize_failure {
                        let caption = format!("Export queue failed: {message}");
                        self.render_caption.set(caption.clone());
                        self.set_transport_feedback(caption);
                    } else if settled.outcome == "cancelled" {
                        self.render_caption.set("Export cancelled".to_owned());
                    } else {
                        // The loudness outcome is captioned only when
                        // the bridge confirmed this job completed
                        // (an encoder settle-encode failure records
                        // `failed` on the bridge and must not gain a
                        // success outcome claim).
                        let suffix = if settled.removed && settled.bridge_outcome == "completed" {
                            queue_loudness
                                .as_ref()
                                .map(|(outcome, target)| loudness_outcome_suffix(outcome, *target))
                                .or_else(|| queue_normalize_skipped.clone())
                                .or_else(|| {
                                    settled.loudness.as_ref().zip(queue_target).map(
                                        |(outcome, target)| {
                                            loudness_outcome_suffix(outcome, target)
                                        },
                                    )
                                })
                        } else {
                            None
                        };
                        if settled.finished_all {
                            let message = queue_finished_caption(
                                settled.completed,
                                &settled.output_dir,
                                suffix.as_deref(),
                            );
                            self.render_caption.set(message.clone());
                            self.set_transport_feedback(message);
                        } else {
                            let caption = queue_job_completed_caption(
                                settled.index,
                                settled.total,
                                &settled.name,
                                suffix.as_deref(),
                            );
                            // The drive below replaces the render
                            // caption with the next job's progress in
                            // this same poll; a completed normalized
                            // job also surfaces its outcome on the
                            // transport feedback so it stays visible.
                            if suffix.is_some() {
                                self.set_transport_feedback(caption.clone());
                            }
                            self.render_caption.set(caption);
                        }
                    }
                } else if let Some(encoded) = self.finish_single_export_encode(&core) {
                    // Single encoder-format export: the bounce just
                    // finished into scratch; encode it to the chosen
                    // destination now (consuming the scratch either
                    // way) and caption from the encode outcome — a
                    // failed encode is never reported as exported.
                    match encoded {
                        Ok(Some((outcome, target))) => self
                            .render_caption
                            .set(loudness_normalized_caption(&outcome, target)),
                        Ok(None) => self.render_caption.set("Audio exported".to_owned()),
                        Err(detail) => self.render_caption.set(format!("Export failed: {detail}")),
                    }
                } else if self.audio_export_cancelling.get() {
                    self.render_caption.set("Export cancelled".to_owned());
                } else {
                    // Single WAV-family bounce (formats 0-3 bounce
                    // straight to the destination): the stored
                    // export loudness preset, when selected, takes
                    // its gain on the published file now. Silence
                    // refuses honestly — the unnormalized file is
                    // removed rather than reported as the normalized
                    // export the user asked for. A destination the
                    // decoder cannot re-read (e.g. WAVE64) keeps its
                    // bounce and captions the skip instead. Success
                    // captions from the achieved outcome (reached /
                    // ceiling-capped / unmeasured fallback) so a
                    // capped or unmeasured programme never claims
                    // the LUFS target was reached — and on this
                    // single-WAV path the outcome's achieved loudness
                    // is remeasured on the gained samples (see
                    // `normalize_published_wav_loudness_measured`),
                    // not the integrated+applied estimate.
                    let caption = match (
                        crate::ameui::cards::queue_loudness_preset(core_ptr),
                        self.audio_export_destination.get(),
                    ) {
                        (Some(preset), Some(destination)) => {
                            let (target, ceiling) = preset.limits();
                            // Batch 439: the measured settle runs on a
                            // worker thread (this tick captions the
                            // pending state; the harvest captions the
                            // outcome). Encoder formats never spawn —
                            // their in-poll settle owns the destination
                            // file — and keep the synchronous path.
                            if self.try_spawn_single_wav_loudness_settle(
                                destination.clone(),
                                target,
                                ceiling,
                            ) {
                                "Normalizing loudness…".to_owned()
                            } else {
                                match normalize_published_wav_loudness_measured(
                                    &destination,
                                    target,
                                    ceiling,
                                ) {
                                    Ok(outcome) => loudness_normalized_caption(&outcome, target),
                                    Err(
                                        hirari_core_bridge::export::WavExportError::SilentBuffer,
                                    ) => {
                                        let _ = std::fs::remove_file(&destination);
                                        "Export failed: loudness normalize refused — silent \
                                         programme has no loudness to normalize"
                                            .to_owned()
                                    }
                                    Err(error) => format!(
                                        "Audio exported (loudness normalize skipped: {})",
                                        loudness_normalize_refusal(&error)
                                    ),
                                }
                            }
                        }
                        _ => "Audio exported".to_owned(),
                    };
                    self.render_caption.set(caption);
                    // Batch 557: opt-in classical stem split of
                    // the just-published WAV bounce.
                    if let Some(destination) = self.audio_export_destination.get() {
                        self.maybe_auto_separate_bounce(&core, &destination);
                    }
                }
            }
            4 => {
                let reason = core
                    .audio_export_failure()
                    .unwrap_or("The audio engine could not render the export");
                // A queue job's destination is chosen by the bridge and
                // a partial publish there is not the single-export
                // "file already exists" story, so queue failures keep
                // the bare engine reason.
                let queue_job = !stems && self.export_queue_progress_prefix(&core).is_some();
                let message = if stems {
                    match stem_step(&core.stem_batch_settle(false)) {
                        StemStep::Failed(detail) => format!("{reason} · {detail}"),
                        _ => reason.to_owned(),
                    }
                } else if queue_job {
                    reason.to_owned()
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
                if stems {
                    clear_stem_encode_run(core_ptr);
                }
                // A failed single-codec bounce leaves its scratch WAV
                // behind (queue scratches are bridge-owned and this
                // cell is None for queue jobs, so this is a no-op
                // there).
                self.remove_single_export_scratch();
                // Queue failure: drop the failed job on the bridge,
                // record the same message as its last_error, and stop
                // the run with the remaining jobs still queued.
                if self
                    .settle_export_queue_job(&core, "failed", Some(message.clone()))
                    .is_some()
                {
                    let caption = format!("Export queue failed: {message}");
                    self.render_caption.set(caption.clone());
                    self.set_transport_feedback(caption);
                } else {
                    self.render_caption.set(format!("Export failed: {message}"));
                }
            }
            5 => {
                if stems {
                    core.stem_batch_abort();
                    clear_stem_encode_run(core_ptr);
                }
                self.audio_export_active.set(false);
                self.stem_export_active.set(false);
                self.remove_single_export_scratch();
                // Cancelled queue job: drop exactly that job on the
                // bridge and stop the run; later jobs stay queued.
                let _ = self.settle_export_queue_job(&core, "cancelled", None);
                self.render_caption.set("Export cancelled".to_owned());
            }
            1 | 2 if !self.audio_export_cancelling.get() => {
                // Queue jobs keep their per-job caption through the
                // render, with the bounce percentage appended.
                let queue_prefix = self.export_queue_progress_prefix(&core);
                if snapshot.progress_available {
                    let percent = snapshot.progress * 100.0;
                    let message = if let Some((rendered, total)) = core.stem_batch_progress() {
                        format!("Rendering stem {} of {total} · {percent:.0}%", rendered + 1)
                    } else if let Some(prefix) = &queue_prefix {
                        format!("{prefix} · Rendering {percent:.0}%")
                    } else {
                        format!("Rendering {percent:.0}%")
                    };
                    self.render_caption.set(message);
                } else if let Some(prefix) = &queue_prefix {
                    self.render_caption.set(format!("{prefix} · Rendering…"));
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
            // A queue settle above (or a run armed by this poll's
            // dialog drain) advances to the next job right away; the
            // start itself only enqueues on the render worker.
            self.drive_export_queue(&core);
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
}
