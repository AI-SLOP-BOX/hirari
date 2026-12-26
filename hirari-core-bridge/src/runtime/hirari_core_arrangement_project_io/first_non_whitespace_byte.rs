fn first_non_whitespace_byte(path: &std::path::Path) -> Option<u8> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut byte = [0u8; 1];
    loop {
        let read = std::io::Read::read(&mut file, &mut byte).ok()?;
        if read == 0 {
            return None;
        }
        if !byte[0].is_ascii_whitespace() {
            return Some(byte[0]);
        }
    }
}

fn has_arua_project_header(path: &std::path::Path) -> bool {
    if !std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() >= 8) {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 4];
    std::io::Read::read_exact(&mut file, &mut header).is_ok() && &header == b"ARUA"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectLoadFailure {
    InvalidPath,
    ProjectNotFound,
    CheckpointFailed,
    ProjectRejected,
    RollbackFailed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectTransactionLockFailure {
    Poisoned,
    Cancelled,
}

/// Acquire the project-transaction lock with cancellation: while a
/// holder is busy, poll `try_lock` (5 ms between tries — the pacing
/// the load-worker poll loops in `hirari_core_project_load_worker`
/// tests use) and bail out as soon as `cancel` is set instead of
/// blocking until the holder finishes, so a cancelled load exits
/// promptly without acquiring the lock or starting hydration. An
/// uncancelled waiter acquires exactly like the blocking `lock()`
/// it replaces: precisely one holder at a time, no lost lock to a
/// racing second loader. Poison surfaces on the first `try_lock`,
/// exactly as `lock()` surfaces it, so callers keep their existing
/// refusal (the v2 load's "project transaction lock poisoned" /
/// the legacy paths' `ProjectRejected`) instead of recovering the
/// guard. A cancel observed just as the lock frees still drops the
/// guard and reports `Cancelled`, mirroring the acquire-then-check
/// boundary the loaders already had after `lock()`.
pub(crate) fn lock_project_transaction_cancellable<'mutex>(
    mutex: &'mutex std::sync::Mutex<()>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<std::sync::MutexGuard<'mutex, ()>, ProjectTransactionLockFailure> {
    loop {
        match mutex.try_lock() {
            Ok(guard) => {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    drop(guard);
                    return Err(ProjectTransactionLockFailure::Cancelled);
                }
                return Ok(guard);
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(ProjectTransactionLockFailure::Poisoned);
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(ProjectTransactionLockFailure::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }
}

pub(crate) fn project_load_rollback_complete(
    native_restored: bool,
    comping_restored: bool,
    midi_restored: bool,
) -> bool {
    native_restored && comping_restored && midi_restored
}

pub(crate) fn project_load_failure_code(failure: ProjectLoadFailure) -> &'static str {
    match failure {
        ProjectLoadFailure::InvalidPath => "invalid_path",
        ProjectLoadFailure::ProjectNotFound => "project_not_found",
        ProjectLoadFailure::CheckpointFailed => "project_load_checkpoint_failed",
        ProjectLoadFailure::ProjectRejected => "project_load_failed",
        ProjectLoadFailure::RollbackFailed => "project_load_rollback_failed",
        ProjectLoadFailure::Cancelled => "project_load_cancelled",
    }
}include!("save_project.rs");
include!("restore_legacy_tables_after_load.rs");


#[cfg(test)]
mod project_transaction_lock_tests {
    use super::{lock_project_transaction_cancellable, ProjectTransactionLockFailure};

    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_project_path(label: &str) -> String {
        let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "hirari-{label}-{}-{unique}.hirari",
                std::process::id()
            ))
            .to_string_lossy()
            .into_owned()
    }

    fn poll_load_until_finished(core: &crate::HirariCore) -> anyhow::Result<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some(result) = core.poll_project_load() {
                return result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "load worker never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn poll_restore_until_finished(core: &crate::HirariCore) -> anyhow::Result<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some(result) = core.poll_backup_restore() {
                return result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "backup restore worker never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn cancellable_lock_wait_exits_on_cancel_without_acquiring() {
        let mutex = std::sync::Mutex::new(());
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let _held = mutex.lock().unwrap();
        let started = std::time::Instant::now();
        assert_eq!(
            lock_project_transaction_cancellable(&mutex, &cancel).map(|_| ()),
            Err(ProjectTransactionLockFailure::Cancelled),
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "a cancelled wait must exit promptly while the lock is held"
        );
        assert!(
            mutex.try_lock().is_err(),
            "the cancelled wait must not have acquired or displaced the holder"
        );
    }

    #[test]
    fn cancellable_lock_wait_acquires_after_release_when_not_cancelled() {
        let mutex = std::sync::Arc::new(std::sync::Mutex::new(()));
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let held = mutex.lock().unwrap();
        let waiter_mutex = mutex.clone();
        let acquired = std::thread::scope(|scope| {
            let waiter = scope.spawn(move || {
                lock_project_transaction_cancellable(&waiter_mutex, &cancel).map(|_| ())
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert!(
                !waiter.is_finished(),
                "an uncancelled waiter must keep waiting for the holder"
            );
            drop(held);
            waiter.join().unwrap()
        });
        assert_eq!(acquired, Ok(()));
    }

    #[test]
    fn cancellable_lock_wait_surfaces_poison_immediately() {
        let mutex = std::sync::Arc::new(std::sync::Mutex::new(()));
        let poison_mutex = mutex.clone();
        let panicked = std::thread::spawn(move || {
            let _held = poison_mutex.lock().unwrap();
            panic!("poison the project transaction lock for the helper test");
        })
        .join();
        assert!(panicked.is_err());
        let cancel = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(
            lock_project_transaction_cancellable(&mutex, &cancel).map(|_| ()),
            Err(ProjectTransactionLockFailure::Poisoned),
        );
    }

    // The v2 load worker blocked on a held project-transaction lock
    // must exit with the cancellation as soon as the flag is set —
    // while the test thread still holds the lock — without hydrating.
    #[test]
    fn v2_load_cancelled_while_waiting_for_transaction_lock_never_hydrates() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(core.set_track_name(audio, "keep-me"));
        let path = temp_project_path("v2-lock-cancelled");
        assert!(core.save_project(&path));
        let before = core.get_project_layout_json();

        let held = core.project_transaction.lock().unwrap();
        core.start_project_load(&path)
            .expect("load worker must queue");
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(
            core.project_load_active(),
            "worker must be waiting on the held transaction lock"
        );
        assert!(core.cancel_project_load());
        let error = poll_load_until_finished(&core)
            .expect_err("a load cancelled while waiting must abort");
        assert!(
            error.to_string().contains("cancelled"),
            "the refusal must name the cancellation: {error}"
        );
        assert!(!core.project_load_active());
        drop(held);
        assert_eq!(
            core.get_project_layout_json(),
            before,
            "a load cancelled at the lock must not hydrate anything"
        );
        let _ = std::fs::remove_file(&path);
    }

    // The same contention without cancellation: the waiter acquires
    // after release, exactly like the old blocking lock, and the
    // load completes.
    #[test]
    fn v2_load_waits_for_transaction_lock_and_completes_after_release() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        assert!(core.set_track_name(audio, "keep-me"));
        let path = temp_project_path("v2-lock-contended");
        assert!(core.save_project(&path));
        let before = core.get_project_layout_json();

        let held = core.project_transaction.lock().unwrap();
        core.start_project_load(&path)
            .expect("load worker must queue");
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(
            core.project_load_active(),
            "worker must be waiting on the held transaction lock"
        );
        drop(held);
        poll_load_until_finished(&core).expect("contended load must complete after release");
        assert_eq!(core.get_project_layout_json(), before);
        let _ = std::fs::remove_file(&path);
    }

    // Legacy ARUA load through the worker: cancelled while blocked
    // on the held lock, it reports the exact cancellation string
    // and leaves the open project untouched.
    #[test]
    fn legacy_load_cancelled_while_waiting_for_transaction_lock_never_hydrates() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "other project"));
        let path = temp_project_path("legacy-lock-cancelled");
        assert!(core.save_project_legacy_native(&path));
        let before = core.get_project_layout_json();

        let held = core.project_transaction.lock().unwrap();
        core.start_project_load(&path)
            .expect("load worker must queue");
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(
            core.project_load_active(),
            "worker must be waiting on the held transaction lock"
        );
        assert!(core.cancel_project_load());
        let error = poll_load_until_finished(&core)
            .expect_err("a load cancelled while waiting must abort");
        assert!(
            error.to_string().contains("project load cancelled"),
            "the refusal must name the cancellation: {error}"
        );
        assert!(!core.project_load_active());
        drop(held);
        assert_eq!(core.get_project_layout_json(), before);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{path}.comping.json"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json"));
    }

    // ARUA backup restore through its worker: cancelled while
    // blocked on the held lock, it reports the restore-cancellation
    // string and leaves the open project untouched.
    #[test]
    fn backup_restore_cancelled_while_waiting_for_transaction_lock_never_hydrates() {
        let _guard = crate::tests::native_engine_test_guard();
        let path = temp_project_path("restore-lock-cancelled");
        let before_restore = format!("{path}.before-restore");
        let _ = std::fs::remove_file(&before_restore);
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert!(core.set_midi_note_lyric(track, 74, 100, 0, 24_000, "backup note"));
        assert!(core.save_project_legacy_native(&path));
        // Second save rotates the first into `.bak.1`.
        assert!(core.save_project_legacy_native(&path));
        assert!(std::path::Path::new(&format!("{path}.bak.1")).is_file());
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "other project"));
        let before = core.get_project_layout_json();

        let held = core.project_transaction.lock().unwrap();
        core.start_project_backup_restore(&path, 1)
            .expect("restore worker must queue");
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(
            core.backup_restore_active(),
            "worker must be waiting on the held transaction lock"
        );
        assert!(core.cancel_backup_restore());
        let error = poll_restore_until_finished(&core)
            .expect_err("a restore cancelled while waiting must abort");
        assert!(
            error.to_string().contains("backup restore cancelled"),
            "the refusal must name the cancellation: {error}"
        );
        assert!(!core.backup_restore_active());
        drop(held);
        assert_eq!(core.get_project_layout_json(), before);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{path}.bak.1"));
        let _ = std::fs::remove_file(&before_restore);
        let _ = std::fs::remove_file(format!("{path}.comping.json"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json"));
    }
}

// Round-28 P2-1: a failed load that rolls back reloads the native
// snapshot, recreating the sandbox workers detached from their
// editors. The restored content is identical to the pre-load
// project, so without a load-generation bump the editor-open
// envelope (keyed into the UI published set) would still mark the
// slots done and the editors would never re-attach. Failures that
// return before any snapshot/reload must not bump.
#[cfg(test)]
mod project_load_rollback_generation_tests {
    use super::ProjectLoadFailure;

    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_project_path(label: &str) -> String {
        let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "hirari-{label}-{}-{unique}.hirari",
                std::process::id()
            ))
            .to_string_lossy()
            .into_owned()
    }

    fn envelope_generation(core: &crate::HirariCore) -> u64 {
        let envelope: serde_json::Value =
            serde_json::from_str(&core.plugin_editor_open_slots_json())
                .expect("editor-open envelope parses");
        envelope["load_generation"]
            .as_u64()
            .expect("envelope carries load_generation")
    }

    fn seed_editor_stash(core: &crate::HirariCore, track: u32) {
        core.plugin_editor_open_stash
            .lock()
            .unwrap()
            .insert(
                (track, 0),
                crate::project_contracts::PluginEditorOpenIdentity {
                    plugin_id: "rollback-probe-plugin".to_owned(),
                    binary_hash: String::new(),
                },
            );
    }

    fn editor_stash_contains(core: &crate::HirariCore, track: u32) -> bool {
        core.plugin_editor_open_stash
            .lock()
            .unwrap()
            .contains_key(&(track, 0))
    }

    // Mid-hydration failure (cancelled at finalize, after the
    // rollback snapshot was taken and the candidate graph built):
    // the v2 rollback reload must advance the load generation so
    // the envelope differs, while the active editor stash survives
    // untouched (only the pending set was seeded, never committed).
    #[test]
    fn v2_failed_load_rollback_advances_load_generation_and_preserves_stash() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        assert!(core.set_track_name(first, "keep-first"));
        assert!(core.set_track_name(second, "keep-second"));
        let path = temp_project_path("v2-rollback-generation");
        // Seed a real editor-open slot (missing-plugin placeholder,
        // mirroring the roundtrip editor-open fixtures) and load it
        // once so the active stash carries a matching identity: a
        // hand-inserted entry for a nonexistent slot would be
        // legitimately pruned by the save-time stamp inside the
        // rollback capture's document build.
        let mut document = core
            .project_document_snapshot_v2("candidate", core.get_tempo())
            .expect("project document snapshot must succeed");
        let schema = crate::project::PLUGIN_STATE_SCHEMA_VERSION;
        let track = document
            .tracks
            .iter_mut()
            .find(|track| track.id == first)
            .expect("the first audio track must be in the document");
        track.plugin_types = vec![u32::MAX];
        track.plugin_bypasses = vec![false];
        track.plugin_parameter_values = vec![Vec::new()];
        track.plugin_states = vec![Vec::new()];
        track.plugin_gui_states = vec![Vec::new()];
        track.plugin_state_versions = vec![schema];
        track.sandbox_plugin_paths = vec!["/nonexistent-hirari/RollbackProbePlugin.vst3".to_owned()];
        track.sandbox_plugin_states = vec![Vec::new()];
        track.sandbox_plugin_state_versions = vec![schema];
        document
            .plugin_instances
            .retain(|instance| instance.track_id != first);
        document
            .plugin_instances
            .push(crate::project_contracts::PluginInstanceContract {
                instance_id: format!("track:{first}:slot:0"),
                track_id: first,
                slot_index: 0,
                format: crate::project_contracts::PluginFormat::Vst3,
                bundle_path: "/nonexistent-hirari/RollbackProbePlugin.vst3".to_owned(),
                plugin_id: "rollback-probe-plugin".to_owned(),
                bus_layout: Vec::new(),
                output_buses: Vec::new(),
                component_ids: Vec::new(),
                input_channels: 0,
                output_channels: 2,
                sidechain_channels: 0,
                parameter_ids: Vec::new(),
                parameter_values: Vec::new(),
                latency_samples: 0,
                state_blob: Vec::new(),
                gui_state: Vec::new(),
                editor_open: true,
                bypassed: false,
                offline: false,
                quarantined: false,
                binary_hash: "cd".repeat(32),
                capability: "sandbox".to_owned(),
                vendor: None,
                plugin_version: String::new(),
                architecture: std::env::consts::ARCH.to_owned(),
                state_schema_version: schema,
                state_generation: 0,
                kind: None,
            });
        document.save_atomic(&path).unwrap();
        core.load_project_v2(&path)
            .expect("editor-open project must load");
        let mut open_slots: serde_json::Value = serde_json::Value::Null;
        for _ in 0..200 {
            open_slots =
                serde_json::from_str(&core.plugin_editor_open_slots_json()).expect("envelope");
            if open_slots["slots"]
                .as_array()
                .is_some_and(|slots| !slots.is_empty())
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let native_track = open_slots["slots"][0][0]
            .as_u64()
            .expect("seeded slot must publish after load") as u32;
        assert!(
            editor_stash_contains(&core, native_track),
            "the successful load must commit the editor stash: {open_slots}"
        );
        let before_generation = core.load_generation();
        let before_envelope = core.plugin_editor_open_slots_json();
        assert_eq!(envelope_generation(&core), before_generation);
        let before_layout = core.get_project_layout_json();

        // Cancel on the last progress unit before finalize: the
        // snapshot exists and candidate tracks were recreated, so
        // the failure flows through the native rollback reload.
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let error = core
            .load_project_v2_cancellable_with_progress(
                &path,
                &cancel,
                &|done, total| {
                    if done + 1 == total {
                        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                },
            )
            .expect_err("a load cancelled at finalize must abort");
        assert!(
            error.to_string().contains("cancelled"),
            "the refusal must name the cancellation: {error:#}"
        );
        assert_eq!(
            core.load_generation(),
            before_generation + 1,
            "the rollback reload must bump the load generation exactly once"
        );
        assert_eq!(envelope_generation(&core), core.load_generation());
        assert_ne!(
            core.plugin_editor_open_slots_json(),
            before_envelope,
            "the re-attachable envelope must differ from the pre-load one"
        );
        assert!(
            editor_stash_contains(&core, native_track),
            "rollback must preserve the outgoing project's editor stash"
        );
        let after_envelope: serde_json::Value =
            serde_json::from_str(&core.plugin_editor_open_slots_json()).expect("envelope");
        assert_eq!(
            after_envelope["slots"],
            serde_json::json!([[native_track, 0]]),
            "the restored slot must be re-attachable from the envelope: {after_envelope}"
        );
        assert_eq!(
            core.get_project_layout_json(),
            before_layout,
            "rollback must restore the previous project"
        );
        let _ = std::fs::remove_file(&path);
    }

    // Early failures (unparseable document, missing file, malformed
    // legacy sidecar) return before any snapshot or worker
    // recreation: no bump, or every refused open would storm a
    // needless re-attach.
    #[test]
    fn early_load_failures_do_not_advance_load_generation() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "keep-me"));
        let before_generation = core.load_generation();
        let before_envelope = core.plugin_editor_open_slots_json();
        let before_layout = core.get_project_layout_json();

        let garbage_path = temp_project_path("early-garbage");
        std::fs::write(&garbage_path, "{ not a project").unwrap();
        assert!(
            core.load_project_v2(&garbage_path).is_err(),
            "an unparseable document must be refused"
        );
        assert_eq!(core.load_generation(), before_generation);

        let missing_path = temp_project_path("early-missing");
        assert_eq!(
            core.load_project_with_outcome_cancellable(
                &missing_path,
                &std::sync::atomic::AtomicBool::new(false),
            ),
            Err(ProjectLoadFailure::ProjectNotFound)
        );
        assert_eq!(core.load_generation(), before_generation);

        // A malformed legacy sidecar is rejected by pre-validation,
        // before the rollback checkpoint is taken.
        let legacy_path = temp_project_path("early-legacy-sidecar");
        assert!(core.save_project_legacy_native(&legacy_path));
        std::fs::write(format!("{legacy_path}.midi-events.json"), "{broken").unwrap();
        assert_eq!(
            core.load_project_with_outcome_cancellable(
                &legacy_path,
                &std::sync::atomic::AtomicBool::new(false),
            ),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            core.load_generation(),
            before_generation,
            "early failures must not bump the load generation"
        );
        assert_eq!(core.plugin_editor_open_slots_json(), before_envelope);
        assert_eq!(core.get_project_layout_json(), before_layout);
        let _ = std::fs::remove_file(&garbage_path);
        let _ = std::fs::remove_file(&legacy_path);
        let _ = std::fs::remove_file(format!("{legacy_path}.comping.json"));
        let _ = std::fs::remove_file(format!("{legacy_path}.midi-events.json"));
    }

    // Legacy failure after the native graph loaded (midi sidecar
    // parses as JSON but not as events): the rollback tail reloads
    // the checkpoint, so the generation must advance. The editor
    // and GUI stashes survive because the legacy clear runs only
    // on the success path.
    #[test]
    fn legacy_failed_load_rollback_advances_generation_and_preserves_stashes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.set_midi_note_lyric(track, 67, 100, 0, 24_000, "keep lyric"));
        let path = temp_project_path("legacy-rollback-generation");
        assert!(core.save_project_legacy_native(&path));
        seed_editor_stash(&core, track);
        core.plugin_gui_state_stash
            .lock()
            .unwrap()
            .insert((track, 0), vec![1, 2, 3]);
        let before_generation = core.load_generation();
        let before_layout = core.get_project_layout_json();

        std::fs::write(format!("{path}.midi-events.json"), "{\"bogus\":true}").unwrap();
        assert_eq!(
            core.load_project_with_outcome_cancellable(
                &path,
                &std::sync::atomic::AtomicBool::new(false),
            ),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            core.load_generation(),
            before_generation + 1,
            "the legacy rollback reload must bump the load generation exactly once"
        );
        assert_eq!(envelope_generation(&core), core.load_generation());
        assert!(
            editor_stash_contains(&core, track),
            "rollback must preserve the editor-open stash"
        );
        assert_eq!(
            core.plugin_gui_state_stash.lock().unwrap().get(&(track, 0)),
            Some(&vec![1, 2, 3]),
            "rollback must preserve the GUI-state stash"
        );
        assert_eq!(core.get_project_layout_json(), before_layout);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{path}.comping.json"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json"));
    }

    // Backup restore failing at the comping stage (valid JSON,
    // wrong shape) flows through the same rollback tail: the
    // generation must advance and the editor stash survive.
    #[test]
    fn backup_failed_restore_rollback_advances_generation_and_preserves_stash() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.set_midi_note_lyric(track, 74, 100, 0, 24_000, "backup lyric"));
        let path = temp_project_path("backup-rollback-generation");
        let before_restore = format!("{path}.before-restore");
        let _ = std::fs::remove_file(&before_restore);
        assert!(core.save_project_legacy_native(&path));
        assert!(core.save_project_legacy_native(&path));
        assert!(std::path::Path::new(&format!("{path}.bak.1")).is_file());
        seed_editor_stash(&core, track);
        let before_generation = core.load_generation();
        let before_layout = core.get_project_layout_json();

        std::fs::write(
            format!("{path}.comping.json.bak.1"),
            "{\"takes\":\"bogus\",\"current_comp\":[]}",
        )
        .unwrap();
        assert_eq!(
            core.restore_project_backup_cancellable(
                &path,
                1,
                &std::sync::atomic::AtomicBool::new(false),
            ),
            Err(ProjectLoadFailure::ProjectRejected)
        );
        assert_eq!(
            core.load_generation(),
            before_generation + 1,
            "the backup rollback reload must bump the load generation exactly once"
        );
        assert_eq!(envelope_generation(&core), core.load_generation());
        assert!(
            editor_stash_contains(&core, track),
            "rollback must preserve the editor-open stash"
        );
        assert_eq!(core.get_project_layout_json(), before_layout);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{path}.bak.1"));
        let _ = std::fs::remove_file(&before_restore);
        let _ = std::fs::remove_file(format!("{path}.comping.json"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json"));
        let _ = std::fs::remove_file(format!("{path}.comping.json.bak.1"));
        let _ = std::fs::remove_file(format!("{path}.midi-events.json.bak.1"));
    }
}
