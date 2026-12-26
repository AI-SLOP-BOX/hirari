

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
