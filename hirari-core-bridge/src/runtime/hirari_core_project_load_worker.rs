struct ProjectLoadWorker {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    progress: std::sync::Arc<std::sync::Mutex<(u32, u32)>>,
    thread: std::thread::JoinHandle<anyhow::Result<()>>,
}

impl HirariCore {
    /// Queue a project load on a worker thread so hosts can render
    /// progress and offer cancellation while hydration runs. The Core
    /// retains the worker and joins it (cancelling first) before
    /// dropping the engine whose state the load mutates. JSON (v2)
    /// projects load through the cancellable, progress-reporting path;
    /// legacy ARUA files load through the native reader with
    /// indeterminate progress and a pre-start-only cancellation check.
    pub fn start_project_load(&self, path: &str) -> anyhow::Result<()> {
        let mut slot = self
            .project_load_worker
            .lock()
            .map_err(|_| anyhow::anyhow!("Project load is unavailable"))?;
        anyhow::ensure!(slot.is_none(), "A project load is already in progress");
        let core_ptr = self as *const HirariCore as usize;
        let path = path.to_owned();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let progress = std::sync::Arc::new(std::sync::Mutex::new((0u32, 0u32)));
        let worker_cancel = cancel.clone();
        let worker_progress = progress.clone();
        let thread = std::thread::Builder::new()
            .name("hirari-project-load".to_owned())
            .spawn(move || {
                // SAFETY: the owning Core retains this worker in its slot
                // and joins it (after cancelling) in Drop before the boxed
                // engine is shut down, so the Core reference stays valid
                // for the worker's whole life. Hosts must not call into
                // the Core from another thread while a load is active;
                // the load itself holds project_transaction throughout.
                let core = unsafe { &*(core_ptr as *const HirariCore) };
                if first_non_whitespace_byte(std::path::Path::new(&path)) == Some(b'{') {
                    let report_progress = worker_progress.clone();
                    core.load_project_v2_cancellable_with_progress(
                        &path,
                        &worker_cancel,
                        &move |done, total| {
                            if let Ok(mut slot) = report_progress.lock() {
                                *slot = (done, total);
                            }
                        },
                    )
                } else {
                    if worker_cancel.load(std::sync::atomic::Ordering::SeqCst) {
                        anyhow::bail!("project load cancelled");
                    }
                    core.load_project_with_outcome(&path)
                        .map_err(|failure| anyhow::anyhow!("legacy project load failed: {failure:?}"))
                }
            })?;
        *slot = Some(ProjectLoadWorker {
            cancel,
            progress,
            thread,
        });
        Ok(())
    }

    /// The latest `(done, total)` reported by the active load worker.
    /// `total == 0` means progress is indeterminate (before the
    /// document is parsed, or a legacy ARUA load). `None` when no load
    /// is queued.
    pub fn project_load_progress(&self) -> Option<(u32, u32)> {
        let slot = self.project_load_worker.lock().ok()?;
        let worker = slot.as_ref()?;
        worker.progress.lock().ok().map(|progress| *progress)
    }

    pub fn project_load_active(&self) -> bool {
        self.project_load_worker
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|worker| !worker.thread.is_finished()))
            .unwrap_or(false)
    }

    /// Requests cancellation of the active load. Returns true only when
    /// this call is the one that sets the flag on a running worker.
    pub fn cancel_project_load(&self) -> bool {
        self.project_load_worker
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref().map(|worker| {
                    !worker.thread.is_finished()
                        && !worker
                            .cancel
                            .swap(true, std::sync::atomic::Ordering::SeqCst)
                })
            })
            .unwrap_or(false)
    }

    /// Takes the finished worker's result, if any. Joining happens here
    /// (only once the thread has finished), mirroring track freeze.
    pub fn poll_project_load(&self) -> Option<anyhow::Result<()>> {
        let job = {
            let mut slot = self.project_load_worker.lock().ok()?;
            if !slot.as_ref()?.thread.is_finished() {
                return None;
            }
            slot.take()?
        };
        Some(
            job.thread
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Project load worker stopped"))),
        )
    }
}
