struct TrackFreezeWorker {
    progress: std::sync::Arc<crate::track_freeze_host::FreezeProgress>,
    thread: std::thread::JoinHandle<anyhow::Result<()>>,
}

/// Batch freeze targets with zero ids and later duplicates dropped,
/// preserving first-seen order (the freeze order the progress segments
/// and per-track undo entries follow).
fn dedupe_freeze_targets(track_ids: Vec<u32>) -> Vec<u32> {
    let mut seen = std::collections::HashSet::new();
    track_ids
        .into_iter()
        .filter(|track_id| *track_id != 0 && seen.insert(*track_id))
        .collect()
}

impl HirariCore {
    /// Queue a freeze against the current project. The Core joins this worker
    /// before dropping the engine whose address the job carries.
    pub fn start_track_freeze(
        &self,
        track_id: u32,
        project_path: Option<String>,
        tail_seconds: u64,
        wet: bool,
    ) -> anyhow::Result<()> {
        // Full-range delegation: `None` keeps the dynamic project-end
        // sizing in the freeze host (the end is only known at render time).
        self.start_track_freeze_inner(vec![(track_id, None)], project_path, tail_seconds, wet)
    }

    /// Freeze only `[start, end)` (in samples, e.g. the cycle range):
    /// the published snapshot is padded to `end + tail` with silence
    /// before `start` (see `track_freeze_host` module doc).
    pub fn start_track_freeze_range(
        &self,
        track_id: u32,
        project_path: Option<String>,
        start: u64,
        end: u64,
        tail_seconds: u64,
        wet: bool,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            start < end,
            "Freeze range is empty: set a cycle range with a start before its end"
        );
        self.start_track_freeze_inner(
            vec![(track_id, Some((start, end)))],
            project_path,
            tail_seconds,
            wet,
        )
    }

    /// Freeze several tracks to project end in one sequential job: the
    /// same worker, format lock and progress overlay as a single freeze,
    /// repeated per track without re-entering the UI between tracks.
    /// Each track renders to its own cache artifact and records its own
    /// `Freeze Track` undo entry, exactly as freezing them one by one
    /// would — undo steps back one track at a time, and a failure or
    /// cancel partway leaves the already-frozen tracks frozen (each
    /// individually undoable/unfreezable) while the rest stay live.
    /// Duplicate and zero ids are dropped; an empty remainder is an
    /// error rather than a silent no-op job.
    pub fn start_track_freeze_all(
        &self,
        track_ids: Vec<u32>,
        project_path: Option<String>,
        tail_seconds: u64,
        wet: bool,
    ) -> anyhow::Result<()> {
        let jobs: Vec<(u32, Option<(u64, u64)>)> = dedupe_freeze_targets(track_ids)
            .into_iter()
            .map(|track_id| (track_id, None))
            .collect();
        anyhow::ensure!(!jobs.is_empty(), "No tracks to freeze");
        self.start_track_freeze_inner(jobs, project_path, tail_seconds, wet)
    }

    fn start_track_freeze_inner(
        &self,
        jobs: Vec<(u32, Option<(u64, u64)>)>,
        project_path: Option<String>,
        tail_seconds: u64,
        wet: bool,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!self.is_playing(), "Stop playback before freezing a track");
        anyhow::ensure!(
            tail_seconds <= 300,
            "Freeze tail is limited to 300 seconds"
        );
        let engine = self
            .engine_opt()
            .ok_or_else(|| anyhow::anyhow!("Audio engine is unavailable"))?;
        // Poison-safe, like progress/cancel/poll below: a poisoned lock
        // still yields the real slot guard, so freeze stays available
        // instead of hard-refusing forever after one poison event.
        let mut slot = self
            .freeze_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        anyhow::ensure!(slot.is_none(), "A track freeze is already in progress");
        let host = engine.get_core().host() as usize;
        let layout = engine.get_project_layout_revision();
        let project_transaction = self.project_transaction.clone();
        let progress = std::sync::Arc::new(crate::track_freeze_host::FreezeProgress::default());
        let worker_progress = progress.clone();
        let thread = std::thread::Builder::new()
            .name("hirari-track-freeze".to_owned())
            .spawn(move || {
                let total = jobs.len();
                let _project = project_transaction
                    .try_lock()
                    .map_err(|_| anyhow::anyhow!("Project is busy"))?;
                if worker_progress.cancelled() {
                    anyhow::bail!(
                        "{}",
                        crate::track_freeze_host::freeze_cancelled_message(0, total)
                    );
                }
                // SAFETY: the owning Core retains and joins the worker before
                // shutting down its boxed engine. The format lock and freeze pin
                // exclude format changes, recording, bounce and device callbacks.
                let engine = unsafe { &*(host as *const crate::HirariUnifiedEngine) };
                let _format = crate::track_freeze_host::lock_freeze_format(&engine.freeze_format);
                if worker_progress.cancelled() {
                    anyhow::bail!(
                        "{}",
                        crate::track_freeze_host::freeze_cancelled_message(0, total)
                    );
                }
                anyhow::ensure!(
                    !crate::engine_transport::is_playing(engine),
                    "Stop playback before freezing a track"
                );
                anyhow::ensure!(
                    unsafe { crate::layout_gather::project_layout_revision(engine.host()) }
                        == layout,
                    "The project changed before freeze started. Try again."
                );
                // Sequential per track, under the one format lock and
                // project transaction above: each track's render pins
                // and drains only itself (see `track_freeze_host`), and
                // `edit_with_freeze_history_at_current_format` records
                // one undo entry per track. Single-track jobs keep the
                // historical error strings byte-identical.
                let mut frozen = 0usize;
                for (index, (track_id, range)) in jobs.into_iter().enumerate() {
                    if worker_progress.cancelled() {
                        anyhow::bail!(
                            "{}",
                            crate::track_freeze_host::freeze_cancelled_message(frozen, total)
                        );
                    }
                    worker_progress.set_segment(index, total);
                    // A cancel latched during the previous segment's
                    // publish (or racing this boundary) stops the batch
                    // here, before this segment renders; the in-flight
                    // track was already counted when it completed.
                    if worker_progress.cancelled() {
                        anyhow::bail!(
                            "{}",
                            crate::track_freeze_host::freeze_cancelled_message(frozen, total)
                        );
                    }
                    let directory = Self::create_render_in_place_directory(
                        project_path.as_deref(),
                    )
                    .map_err(|error| {
                        anyhow::anyhow!(
                            "{}: {error}",
                            crate::track_freeze_host::freeze_batch_failure_message(
                                track_id, frozen, total,
                            )
                        )
                    })?;
                    let path = directory.join("Freeze.wav");
                    let outcome = path.to_str().map_or(
                        crate::track_freeze_host::FreezeEditOutcome::Rejected,
                        |path| {
                        crate::track_freeze_host::edit_with_freeze_history_at_current_format(
                            engine,
                            track_id,
                            true,
                            || unsafe {
                                let host = host as *mut std::ffi::c_void;
                                let rate = engine.get_sample_rate().round() as u32;
                                match range {
                                    Some((start, end)) => {
                                        crate::track_freeze_host::freeze_range_to_file(
                                            host,
                                            track_id,
                                            rate,
                                            start,
                                            end,
                                            tail_seconds,
                                            path,
                                            wet,
                                            Some(&worker_progress),
                                        )
                                    }
                                    None => crate::track_freeze_host::freeze_project_end_to_file(
                                        host,
                                        track_id,
                                        rate,
                                        tail_seconds,
                                        path,
                                        wet,
                                        Some(&worker_progress),
                                    ),
                                }
                            },
                        )
                    });
                    match outcome {
                        crate::track_freeze_host::FreezeEditOutcome::Recorded => {
                            frozen += 1;
                        }
                        crate::track_freeze_host::FreezeEditOutcome::AppliedUnrecorded => {
                            // History record and rollback both failed: this
                            // track was left published/frozen without an undo
                            // entry (the freeze_history_rejected flag is set
                            // for the UI poll), so it counts as frozen and
                            // its artifact directory must stay. The batch
                            // still stops here rather than piling up further
                            // unrecorded freezes.
                            anyhow::bail!(
                                "{}",
                                crate::track_freeze_host::freeze_applied_unrecorded_message(
                                    track_id, frozen, total,
                                )
                            );
                        }
                        crate::track_freeze_host::FreezeEditOutcome::Rejected => {
                            let _ = std::fs::remove_dir(&directory);
                            if worker_progress.cancelled() {
                                anyhow::bail!(
                                    "{}",
                                    crate::track_freeze_host::freeze_cancelled_message(
                                        frozen, total,
                                    )
                                );
                            }
                            anyhow::bail!(
                                "{}",
                                crate::track_freeze_host::freeze_batch_failure_message(
                                    track_id, frozen, total,
                                )
                            );
                        }
                    }
                }
                Ok(())
            })?;
        *slot = Some(TrackFreezeWorker { progress, thread });
        Ok(())
    }

    pub fn track_freeze_progress(&self) -> Option<u8> {
        self.freeze_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(|job| job.progress.percent())
    }

    pub fn take_freeze_history_rejection(&self) -> bool {
        self.engine_opt().is_some_and(|engine| {
            engine
                .get_core()
                .freeze_history_rejected
                .swap(false, std::sync::atomic::Ordering::AcqRel)
        })
    }

    /// Requests cancellation of the freeze job in the slot. Returns
    /// `true` whenever a job is present — running, publishing (the
    /// cancel latches while that segment completes and records, then
    /// the batch stops), or finished-but-not-yet-polled (the latch is
    /// a no-op success: the worker already exited, so the user's
    /// "stop it" intent is moot and the next poll surfaces the real
    /// result instead of a spurious cancel failure). Returns `false`
    /// only when the slot is empty — no job was started, or the
    /// finished job was already taken by `poll_track_freeze`.
    pub fn cancel_track_freeze(&self) -> bool {
        // Slot-present semantics (round-25 H1): true whenever a job
        // occupies the slot — running, publishing, or finished but
        // not yet polled (the next poll surfaces the real result
        // instead of a spurious FAILED). The progress latch is
        // always applied first (a no-op state-wise on an exited
        // worker); false only when no job exists.
        let slot = self
            .freeze_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match slot.as_ref() {
            Some(job) => {
                job.progress.cancel();
                true
            }
            None => false,
        }
    }

    pub fn poll_track_freeze(&self) -> Option<anyhow::Result<()>> {
        let job = {
            // Poison-safe: recover the guard instead of conflating a
            // poisoned lock with "no worker", which would strand a
            // finished job in the slot forever. An empty slot still
            // yields `None` via the `as_ref()?`/`take()?` below.
            let mut slot = self
                .freeze_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !slot.as_ref()?.thread.is_finished() {
                return None;
            }
            slot.take()?
        };
        Some(
            job.thread
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Track freeze worker stopped"))),
        )
    }
}
