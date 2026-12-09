struct TrackFreezeWorker {
    progress: std::sync::Arc<crate::track_freeze_host::FreezeProgress>,
    thread: std::thread::JoinHandle<anyhow::Result<()>>,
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
        self.start_track_freeze_inner(track_id, project_path, None, tail_seconds, wet)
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
            track_id,
            project_path,
            Some((start, end)),
            tail_seconds,
            wet,
        )
    }

    fn start_track_freeze_inner(
        &self,
        track_id: u32,
        project_path: Option<String>,
        range: Option<(u64, u64)>,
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
                let _project = project_transaction
                    .try_lock()
                    .map_err(|_| anyhow::anyhow!("Project is busy"))?;
                if worker_progress.cancelled() {
                    anyhow::bail!("Track freeze cancelled");
                }
                // SAFETY: the owning Core retains and joins the worker before
                // shutting down its boxed engine. The format lock and freeze pin
                // exclude format changes, recording, bounce and device callbacks.
                let engine = unsafe { &*(host as *const crate::HirariUnifiedEngine) };
                let _format = crate::track_freeze_host::lock_freeze_format(&engine.freeze_format);
                anyhow::ensure!(!worker_progress.cancelled(), "Track freeze cancelled");
                anyhow::ensure!(
                    !crate::engine_transport::is_playing(engine),
                    "Stop playback before freezing a track"
                );
                anyhow::ensure!(
                    unsafe { crate::layout_gather::project_layout_revision(engine.host()) }
                        == layout,
                    "The project changed before freeze started. Try again."
                );
                let directory = Self::create_render_in_place_directory(project_path.as_deref())?;
                let path = directory.join("Freeze.wav");
                let accepted = path.to_str().is_some_and(|path| {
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
                if !accepted {
                    let _ = std::fs::remove_dir(&directory);
                    if worker_progress.cancelled() {
                        anyhow::bail!("Track freeze cancelled");
                    }
                    anyhow::bail!("The engine could not freeze this track");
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

    pub fn cancel_track_freeze(&self) -> bool {
        self.freeze_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|job| !job.thread.is_finished() && job.progress.cancel())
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
