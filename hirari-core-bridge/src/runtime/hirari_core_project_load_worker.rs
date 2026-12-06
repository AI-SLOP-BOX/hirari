struct ProjectLoadWorker {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    progress: std::sync::Arc<std::sync::Mutex<(u32, u32)>>,
    thread: std::thread::JoinHandle<anyhow::Result<()>>,
}

struct BackupRestoreWorker {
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
    /// indeterminate progress; cancellation is checked at wrapper
    /// boundaries and rolls back, but cannot interrupt the reader.
    pub fn start_project_load(&self, path: &str) -> anyhow::Result<()> {
        {
            let restore = self
                .backup_restore_worker
                .lock()
                .map_err(|_| anyhow::anyhow!("Backup restore is unavailable"))?;
            anyhow::ensure!(
                restore.is_none(),
                "A backup restore is already in progress"
            );
        }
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
                    core.load_project_with_outcome_cancellable(&path, &worker_cancel)
                        .map_err(|failure| match failure {
                            // Exact string contract with the UI poll,
                            // which classifies LOAD CANCELLED by it.
                            ProjectLoadFailure::Cancelled => {
                                anyhow::anyhow!("project load cancelled")
                            }
                            failure => {
                                anyhow::anyhow!("legacy project load failed: {failure:?}")
                            }
                        })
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

    /// Queue a backup-generation restore on a worker thread so hosts
    /// can render a progress overlay and offer cancellation while the
    /// restore runs. The Core retains the worker and joins it
    /// (cancelling first) before dropping the engine whose state the
    /// restore mutates. Cancellation is boundary-checked inside
    /// `restore_project_backup_cancellable` and rolls back; the
    /// native reader and checkpoint save remain uninterruptible.
    /// Refused while a project load or another restore is active.
    pub fn start_project_backup_restore(
        &self,
        path: &str,
        generation: u32,
    ) -> anyhow::Result<()> {
        let mut slot = self
            .backup_restore_worker
            .lock()
            .map_err(|_| anyhow::anyhow!("Backup restore is unavailable"))?;
        anyhow::ensure!(slot.is_none(), "A backup restore is already in progress");
        {
            let load = self
                .project_load_worker
                .lock()
                .map_err(|_| anyhow::anyhow!("Project load is unavailable"))?;
            anyhow::ensure!(load.is_none(), "A project load is already in progress");
        }
        let core_ptr = self as *const HirariCore as usize;
        let path = path.to_owned();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let progress = std::sync::Arc::new(std::sync::Mutex::new((0u32, 0u32)));
        let worker_cancel = cancel.clone();
        let worker_progress = progress.clone();
        let thread = std::thread::Builder::new()
            .name("hirari-backup-restore".to_owned())
            .spawn(move || {
                // SAFETY: same contract as the project load worker —
                // the owning Core retains this worker in its slot and
                // joins it (after cancelling) in Drop before the boxed
                // engine is shut down, so the Core reference stays
                // valid for the worker's whole life.
                let core = unsafe { &*(core_ptr as *const HirariCore) };
                let report_progress = worker_progress.clone();
                core.restore_project_backup_cancellable_with_progress(
                    &path,
                    generation,
                    &worker_cancel,
                    &move |done, total| {
                        if let Ok(mut slot) = report_progress.lock() {
                            *slot = (done, total);
                        }
                    },
                )
                .map_err(|failure| match failure {
                    // Exact string contract with the UI poll, which
                    // classifies RESTORE CANCELLED by it.
                    ProjectLoadFailure::Cancelled => {
                        anyhow::anyhow!("backup restore cancelled")
                    }
                    failure => anyhow::anyhow!("backup restore failed: {failure:?}"),
                })
            })?;
        *slot = Some(BackupRestoreWorker {
            cancel,
            progress,
            thread,
        });
        Ok(())
    }

    /// The latest `(done, total)` reported by the active restore
    /// worker. `total == 0` means indeterminate (before the first
    /// stage boundary). `None` when no restore is queued.
    pub fn backup_restore_progress(&self) -> Option<(u32, u32)> {
        let slot = self.backup_restore_worker.lock().ok()?;
        let worker = slot.as_ref()?;
        worker.progress.lock().ok().map(|progress| *progress)
    }

    pub fn backup_restore_active(&self) -> bool {
        self.backup_restore_worker
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|worker| !worker.thread.is_finished()))
            .unwrap_or(false)
    }

    /// Requests cancellation of the active backup restore. Returns
    /// true only when this call is the one that sets the flag on a
    /// running worker.
    pub fn cancel_backup_restore(&self) -> bool {
        self.backup_restore_worker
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

    /// Takes the finished restore worker's result, if any.
    pub fn poll_backup_restore(&self) -> Option<anyhow::Result<()>> {
        let job = {
            let mut slot = self.backup_restore_worker.lock().ok()?;
            if !slot.as_ref()?.thread.is_finished() {
                return None;
            }
            slot.take()?
        };
        Some(
            job.thread
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Backup restore worker stopped"))),
        )
    }
}
