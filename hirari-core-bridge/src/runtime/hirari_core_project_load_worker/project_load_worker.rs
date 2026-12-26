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
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                restore.is_none(),
                "A backup restore is already in progress"
            );
        }
        let mut slot = self
            .project_load_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        anyhow::ensure!(slot.is_none(), "A project load is already in progress");
        {
            let import = self
                .project_import_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                import.is_none(),
                "A project import is already in progress"
            );
        }
        {
            let archive = self
                .project_archive_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                archive.is_none(),
                "A project archive is already in progress"
            );
        }
        {
            let export = self
                .project_export_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                export.is_none(),
                "A project export is already in progress"
            );
        }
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
                            let mut slot = report_progress
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            *slot = (done, total);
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
        let slot = self
            .project_load_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let worker = slot.as_ref()?;
        let progress = *worker
            .progress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(progress)
    }

    pub fn project_load_active(&self) -> bool {
        self.project_load_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| !worker.thread.is_finished())
    }

    /// Requests cancellation of the active load. Returns true only when
    /// this call is the one that sets the flag on a running worker.
    pub fn cancel_project_load(&self) -> bool {
        self.project_load_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| {
                !worker.thread.is_finished()
                    && !worker
                        .cancel
                        .swap(true, std::sync::atomic::Ordering::SeqCst)
            })
    }

    /// Takes the finished worker's result, if any. Joining happens here
    /// (only once the thread has finished), mirroring track freeze.
    pub fn poll_project_load(&self) -> Option<anyhow::Result<()>> {
        let job = {
            let mut slot = self
                .project_load_worker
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
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        anyhow::ensure!(slot.is_none(), "A backup restore is already in progress");
        {
            let import = self
                .project_import_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                import.is_none(),
                "A project import is already in progress"
            );
        }
        {
            let archive = self
                .project_archive_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                archive.is_none(),
                "A project archive is already in progress"
            );
        }
        {
            let export = self
                .project_export_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                export.is_none(),
                "A project export is already in progress"
            );
        }
        {
            let load = self
                .project_load_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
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
                        let mut slot = report_progress
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        *slot = (done, total);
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
        let slot = self
            .backup_restore_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let worker = slot.as_ref()?;
        let progress = *worker
            .progress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(progress)
    }

    pub fn backup_restore_active(&self) -> bool {
        self.backup_restore_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| !worker.thread.is_finished())
    }

    /// Requests cancellation of the active backup restore. Returns
    /// true only when this call is the one that sets the flag on a
    /// running worker.
    pub fn cancel_backup_restore(&self) -> bool {
        self.backup_restore_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| {
                !worker.thread.is_finished()
                    && !worker
                        .cancel
                        .swap(true, std::sync::atomic::Ordering::SeqCst)
            })
    }

    /// Takes the finished restore worker's result, if any.
    pub fn poll_backup_restore(&self) -> Option<anyhow::Result<()>> {
        let job = {
            let mut slot = self
                .backup_restore_worker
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
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Backup restore worker stopped"))),
        )
    }
}

struct ProjectSaveWorker {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<anyhow::Result<()>>,
}

impl HirariCore {
    /// Queue a project save on a worker thread (batch 490): the
    /// document build (native layout capture + mirror clones),
    /// finalization, serialization, and atomic publication run
    /// off the caller's thread under the project transaction
    /// lock, mirroring the synchronous save's semantics exactly
    /// (including the generation check: a project changed during
    /// the save reports failure even though bytes landed).
    /// Cancellation is boundary-checked (before capture and
    /// before publication); a cancelled save never publishes.
    /// Refused while a load or backup restore is active.
    pub fn start_project_save(
        &self,
        path: &str,
        acknowledge_recordings: bool,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!path.trim().is_empty(), "project save path is required");
        {
            let load = self
                .project_load_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(load.is_none(), "A project load is already in progress");
        }
        {
            let restore = self
                .backup_restore_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                restore.is_none(),
                "A backup restore is already in progress"
            );
        }
        let mut slot = self
            .project_save_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        anyhow::ensure!(slot.is_none(), "A project save is already in progress");
        {
            let import = self
                .project_import_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                import.is_none(),
                "A project import is already in progress"
            );
        }
        {
            let archive = self
                .project_archive_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                archive.is_none(),
                "A project archive is already in progress"
            );
        }
        {
            let export = self
                .project_export_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                export.is_none(),
                "A project export is already in progress"
            );
        }
        let core_ptr = self as *const HirariCore as usize;
        let path = path.to_owned();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("hirari-project-save".to_owned())
            .spawn(move || {
                // SAFETY: same contract as the project load worker —
                // the owning Core retains this worker in its slot
                // and joins it (after cancelling) in Drop before the
                // boxed engine is shut down, so the Core reference
                // stays valid for the worker's whole life. Hosts
                // must not call into the Core from another thread
                // while a save is active beyond the poll/active
                // queries; the save holds project_transaction
                // throughout, exactly like the synchronous save.
                let core = unsafe { &*(core_ptr as *const HirariCore) };
                let cancelled = || {
                    worker_cancel.load(std::sync::atomic::Ordering::SeqCst)
                };
                if cancelled() {
                    anyhow::bail!("project save cancelled");
                }
                let _project_transaction = core
                    .project_transaction
                    .lock()
                    .map_err(|_| anyhow::anyhow!("project transaction lock poisoned"))?;
                let save_generation = core.project_generation();
                let name = std::path::Path::new(&path)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .filter(|stem| !stem.trim().is_empty())
                    .unwrap_or_else(|| "Untitled".to_owned());
                let bpm = core
                    .engine_opt()
                    .map(|engine| engine.get_tempo())
                    .filter(|bpm| bpm.is_finite() && (20.0..=300.0).contains(bpm))
                    .unwrap_or(120.0);
                let mut document =
                    core.build_project_document_v2_with_layout(&name, bpm, None)?;
                if cancelled() {
                    anyhow::bail!("project save cancelled");
                }
                Self::finalize_project_document_snapshot_v2(&path, &mut document)?;
                document.save_atomic(&path)?;
                if acknowledge_recordings {
                    core.acknowledge_saved_recordings(&path, &document);
                }
                if core.project_generation() != save_generation
                    || !std::fs::metadata(&path)
                        .map(|meta| meta.is_file() && meta.len() > 0)
                        .unwrap_or(false)
                {
                    anyhow::bail!("project changed during save");
                }
                Ok(())
            })?;
        *slot = Some(ProjectSaveWorker { cancel, thread });
        Ok(())
    }

    pub fn project_save_active(&self) -> bool {
        self.project_save_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| !worker.thread.is_finished())
    }

    /// Requests cancellation of the active save. Returns true only
    /// when this call is the one that sets the flag on a running
    /// worker.
    pub fn cancel_project_save(&self) -> bool {
        self.project_save_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| {
                !worker.thread.is_finished()
                    && !worker
                        .cancel
                        .swap(true, std::sync::atomic::Ordering::SeqCst)
            })
    }

    /// Takes the finished save worker's result, if any.
    pub fn poll_project_save(&self) -> Option<anyhow::Result<()>> {
        let job = {
            let mut slot = self
                .project_save_worker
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
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Project save worker stopped"))),
        )
    }
}

struct ProjectArchiveWorker {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<anyhow::Result<usize>>,
}

impl HirariCore {
    /// Queues a project archive (media collection + copy) on a
    /// worker thread (batch 491), mirroring the save worker's
    /// retention contract: the Core owns and joins the thread in
    /// Drop (after cancelling) before engine shutdown. The
    /// archive captures the project layout up front; edits made
    /// during the copy are not included (declared). Cancellation
    /// is boundary-checked only (before collection and before
    /// the project-file copy); a cancelled archive may leave
    /// collected media in the destination but never a partial
    /// manifest decision — callers treat Err as "not archived".
    /// Refused while a load, restore, or save is active (and
    /// those starts refuse while an archive is active).
    pub fn start_archive_project(
        &self,
        project_path: &str,
        archive_dir: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !project_path.trim().is_empty() && !archive_dir.trim().is_empty(),
            "project and archive paths are required"
        );
        {
            let load = self
                .project_load_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(load.is_none(), "A project load is already in progress");
        }
        {
            let restore = self
                .backup_restore_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                restore.is_none(),
                "A backup restore is already in progress"
            );
        }
        {
            let save = self
                .project_save_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(save.is_none(), "A project save is already in progress");
        }
        let mut slot = self
            .project_archive_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        anyhow::ensure!(slot.is_none(), "A project archive is already in progress");
        {
            let import = self
                .project_import_worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            anyhow::ensure!(
                import.is_none(),
                "A project import is already in progress"
            );
        }
        let core_ptr = self as *const HirariCore as usize;
        let project_path = project_path.to_owned();
        let archive_dir = archive_dir.to_owned();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("hirari-project-archive".to_owned())
            .spawn(move || {
                // SAFETY: same contract as the project load/save
                // workers — retained by the owning Core and joined
                // (after cancelling) in Drop before engine shutdown.
                let core = unsafe { &*(core_ptr as *const HirariCore) };
                if worker_cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    anyhow::bail!("project archive cancelled");
                }
                let collected = core.archive_project(&project_path, &archive_dir)?;
                if worker_cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    anyhow::bail!("project archive cancelled");
                }
                Ok(collected)
            })?;
        *slot = Some(ProjectArchiveWorker { cancel, thread });
        Ok(())
    }

    pub fn project_archive_active(&self) -> bool {
        self.project_archive_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| !worker.thread.is_finished())
    }

    pub fn cancel_project_archive(&self) -> bool {
        self.project_archive_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| {
                !worker.thread.is_finished()
                    && !worker
                        .cancel
                        .swap(true, std::sync::atomic::Ordering::SeqCst)
            })
    }

    pub fn poll_project_archive(&self) -> Option<anyhow::Result<usize>> {
        let job = {
            let mut slot = self
                .project_archive_worker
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
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Project archive worker stopped"))),
        )
    }
}

/// Which file export a `ProjectExportWorker` runs (batch 492).
#[derive(Clone, Copy)]
pub enum ProjectExportKind {
    MusicXml,
    Midi,
}

struct ProjectExportWorker {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<anyhow::Result<usize>>,
}
