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

impl HirariCore {
    /// Queues a MusicXML/MIDI file export on a worker thread
    /// (batch 492), mirroring the save worker's retention
    /// contract. The export snapshots are read under the usual
    /// core locks; cancellation is boundary-checked only
    /// (before and after the export call — a cancelled export
    /// may still have written its file if the check after the
    /// call loses the race, declared). Refused while a load,
    /// restore, save, or archive is active.
    pub fn start_project_export(
        &self,
        kind: ProjectExportKind,
        path: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!path.trim().is_empty(), "export path is required");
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
        let mut slot = self
            .project_export_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        anyhow::ensure!(slot.is_none(), "A project export is already in progress");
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
        let path = path.to_owned();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("hirari-project-export".to_owned())
            .spawn(move || {
                // SAFETY: same contract as the project load/save
                // workers — retained by the owning Core and joined
                // (after cancelling) in Drop before engine shutdown.
                let core = unsafe { &*(core_ptr as *const HirariCore) };
                if worker_cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    anyhow::bail!("project export cancelled");
                }
                let count = match kind {
                    ProjectExportKind::MusicXml => core
                        .export_musicxml(&path)
                        .map_err(|error| anyhow::anyhow!("{error}"))?,
                    ProjectExportKind::Midi => core
                        .export_midi_file(&path)
                        .map_err(|error| anyhow::anyhow!("{error}"))?,
                };
                if worker_cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    anyhow::bail!("project export cancelled");
                }
                Ok(count)
            })?;
        *slot = Some(ProjectExportWorker { cancel, thread });
        Ok(())
    }

    pub fn project_export_active(&self) -> bool {
        self.project_export_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| !worker.thread.is_finished())
    }

    pub fn cancel_project_export(&self) -> bool {
        self.project_export_worker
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

    pub fn poll_project_export(&self) -> Option<anyhow::Result<usize>> {
        let job = {
            let mut slot = self
                .project_export_worker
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
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Project export worker stopped"))),
        )
    }
}

/// Which score-file import a `ProjectImportWorker` runs (batch 493).
#[derive(Clone, Copy)]
pub enum ProjectImportKind {
    Midi,
    MusicXml,
}

struct ProjectImportWorker {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<anyhow::Result<String>>,
}

impl HirariCore {
    /// Queues a MIDI/MusicXML file import on a worker thread
    /// (batch 493), mirroring the save worker's retention
    /// contract. The worker runs the synchronous diagnostic
    /// import (parse + transactional publish) and returns its
    /// diagnostic JSON verbatim for the host to report; an
    /// import failure rides INSIDE that diagnostic (ok:false),
    /// so Ok(diagnostic) here only means the worker ran.
    /// Cancellation is boundary-checked only (before the import
    /// and after it; an import cancelled after publish still
    /// reports its diagnostic — declared). Refused while a load,
    /// restore, save, archive, or export is active.
    pub fn start_project_import(
        &self,
        kind: ProjectImportKind,
        path: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!path.trim().is_empty(), "import path is required");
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
        let mut slot = self
            .project_import_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        anyhow::ensure!(slot.is_none(), "A project import is already in progress");
        let core_ptr = self as *const HirariCore as usize;
        let path = path.to_owned();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("hirari-project-import".to_owned())
            .spawn(move || {
                // SAFETY: same contract as the project load/save
                // workers — retained by the owning Core and joined
                // (after cancelling) in Drop before engine shutdown.
                let core = unsafe { &*(core_ptr as *const HirariCore) };
                if worker_cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    anyhow::bail!("project import cancelled");
                }
                let diagnostic = match kind {
                    ProjectImportKind::Midi => {
                        core.import_midi_file_diagnostic_json(&path)
                    }
                    ProjectImportKind::MusicXml => {
                        core.import_musicxml_file_diagnostic_json(&path)
                    }
                };
                if worker_cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    anyhow::bail!("project import cancelled");
                }
                Ok(diagnostic)
            })?;
        *slot = Some(ProjectImportWorker { cancel, thread });
        Ok(())
    }

    pub fn project_import_active(&self) -> bool {
        self.project_import_worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|worker| !worker.thread.is_finished())
    }

    pub fn cancel_project_import(&self) -> bool {
        self.project_import_worker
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

    pub fn poll_project_import(&self) -> Option<anyhow::Result<String>> {
        let job = {
            let mut slot = self
                .project_import_worker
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
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Project import worker stopped"))),
        )
    }
}

#[cfg(test)]
mod project_load_worker_poison_recovery_tests {
    #[test]
    fn poll_project_load_recovers_poisoned_slot_and_returns_result() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let thread = std::thread::spawn(|| Ok::<(), anyhow::Error>(()));
        *core.project_load_worker.lock().unwrap() = Some(super::ProjectLoadWorker {
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            progress: std::sync::Arc::new(std::sync::Mutex::new((0u32, 0u32))),
            thread,
        });
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = core.project_load_worker.lock().unwrap();
            panic!("poison project load slot for recovery test");
        }));
        assert!(poisoned.is_err());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let result = loop {
            if let Some(result) = core.poll_project_load() {
                break result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "finished worker was never polled"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert!(result.is_ok());
        assert!(!core.project_load_active());
        assert_eq!(core.project_load_progress(), None);
    }
    #[test]
    fn project_save_worker_round_trips_and_second_start_refuses() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = std::env::temp_dir().join(format!(
            "hirari-save-worker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("saved.hirari");
        core.start_project_save(path.to_str().unwrap(), true)
            .expect("save must start");
        // A second start while the slot is occupied refuses (the
        // worker may already have finished on a fast machine, so
        // only assert refusal-or-clean-state, never a race).
        if core.project_save_active() {
            assert!(core.start_project_save(path.to_str().unwrap(), true).is_err());
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let result = loop {
            if let Some(result) = core.poll_project_save() {
                break result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "save worker never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        result.expect("async save must succeed");
        assert!(path.is_file() && std::fs::metadata(&path).unwrap().len() > 0);
        let loaded = crate::project::ProjectDocument::load(path.to_str().unwrap())
            .expect("saved document must load");
        assert!(loaded.sample_rate > 0.0, "sample rate persists: {}", loaded.sample_rate);
        assert!(!core.project_save_active());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_save_worker_cancel_never_publishes_partial_file() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = std::env::temp_dir().join(format!(
            "hirari-save-cancel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cancelled.hirari");
        core.start_project_save(path.to_str().unwrap(), true)
            .expect("save must start");
        core.cancel_project_save();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let result = loop {
            if let Some(result) = core.poll_project_save() {
                break result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "save worker never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        // Atomicity invariant: success <=> a complete file exists;
        // cancellation (or a lost race to completion) never leaves
        // a partial publication behind.
        assert_eq!(path.is_file(), result.is_ok(), "result: {result:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_archive_worker_archives_and_refuses_overlap() {
        // Batch 491: start/poll round trip archives the saved
        // project; a second start while active refuses.
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = std::env::temp_dir().join(format!(
            "hirari-archive-worker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let project_path = dir.join("session.hirari");
        assert!(core.save_project(project_path.to_str().unwrap()));
        let archive_dir = dir.join("out");
        core.start_archive_project(
            project_path.to_str().unwrap(),
            archive_dir.to_str().unwrap(),
        )
        .expect("archive must start");
        if core.project_archive_active() {
            assert!(
                core.start_archive_project(
                    project_path.to_str().unwrap(),
                    archive_dir.to_str().unwrap(),
                )
                .is_err(),
                "overlapping archive start must refuse"
            );
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let result = loop {
            if let Some(result) = core.poll_project_archive() {
                break result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "archive worker never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        result.expect("async archive must succeed");
        assert!(archive_dir.join("session.hirari").is_file());
        assert!(archive_dir.join("archive-manifest.tsv").is_file());
        assert!(!core.project_archive_active());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_export_worker_writes_musicxml_and_midi() {
        // Batch 492: both export kinds run on the worker and
        // harvest to the note count; overlapping starts refuse
        // while active (race-tolerant assert like the save test).
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 64, 90, 0, 4800);
        let dir = std::env::temp_dir().join(format!(
            "hirari-export-worker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let poll_until_done = |core: &crate::HirariCore| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                if let Some(result) = core.poll_project_export() {
                    return result;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "export worker never finished"
                );
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        let xml_path = dir.join("score.musicxml");
        core.start_project_export(
            crate::ProjectExportKind::MusicXml,
            xml_path.to_str().unwrap(),
        )
        .expect("musicxml export must start");
        if core.project_export_active() {
            assert!(
                core.start_project_export(
                    crate::ProjectExportKind::Midi,
                    dir.join("x.mid").to_str().unwrap(),
                )
                .is_err(),
                "overlapping export start must refuse"
            );
        }
        assert_eq!(poll_until_done(&core).expect("musicxml export"), 1);
        let xml = std::fs::read_to_string(&xml_path).expect("musicxml written");
        assert!(xml.contains("<score-partwise"), "{xml}");
        assert!(!core.project_export_active());

        let mid_path = dir.join("score.mid");
        core.start_project_export(
            crate::ProjectExportKind::Midi,
            mid_path.to_str().unwrap(),
        )
        .expect("midi export must start");
        assert_eq!(poll_until_done(&core).expect("midi export"), 1);
        let bytes = std::fs::read(&mid_path).expect("midi written");
        assert_eq!(&bytes[0..4], b"MThd");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_import_worker_imports_midi_and_musicxml() {
        // Batch 493: both kinds run on the worker and harvest to
        // their synchronous diagnostic envelopes.
        let _guard = crate::tests::native_engine_test_guard();
        let source = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = source.add_midi_track();
        assert_ne!(track, 0);
        source.set_midi_note(track, 64, 90, 0, 4800);
        let dir = std::env::temp_dir().join(format!(
            "hirari-import-worker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let poll_until_done = |core: &crate::HirariCore| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                if let Some(result) = core.poll_project_import() {
                    return result;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "import worker never finished"
                );
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        // MIDI round trip.
        let mid_path = dir.join("score.mid");
        assert_eq!(
            source.export_midi_file(mid_path.to_str().unwrap()),
            Ok(1)
        );
        let mid_core = crate::HirariCore::new_offline().expect("offline core must initialize");
        mid_core
            .start_project_import(
                crate::ProjectImportKind::Midi,
                mid_path.to_str().unwrap(),
            )
            .expect("midi import must start");
        if mid_core.project_import_active() {
            assert!(
                mid_core
                    .start_project_import(
                        crate::ProjectImportKind::MusicXml,
                        mid_path.to_str().unwrap(),
                    )
                    .is_err(),
                "overlapping import start must refuse"
            );
        }
        let diagnostic = poll_until_done(&mid_core).expect("midi import diagnostic");
        let value: serde_json::Value = serde_json::from_str(&diagnostic).unwrap();
        assert_eq!(value["ok"], true, "midi import diagnostic: {diagnostic}");
        assert_eq!(value["notes"], 1);
        // MusicXML round trip.
        let xml_path = dir.join("score.musicxml");
        assert_eq!(
            source.export_musicxml(xml_path.to_str().unwrap()).expect("musicxml export"),
            1
        );
        let xml_core = crate::HirariCore::new_offline().expect("offline core must initialize");
        xml_core
            .start_project_import(
                crate::ProjectImportKind::MusicXml,
                xml_path.to_str().unwrap(),
            )
            .expect("musicxml import must start");
        let diagnostic = poll_until_done(&xml_core).expect("musicxml import diagnostic");
        let value: serde_json::Value = serde_json::from_str(&diagnostic).unwrap();
        assert_eq!(value["ok"], true, "musicxml import diagnostic: {diagnostic}");
        assert_eq!(value["notes"], 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

}
