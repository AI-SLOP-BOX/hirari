// Track freeze. The engine only pins a track and reports its block size, so
// these run against a live engine track to cover what the Rust freeze host now
// owns: the offline render and its publication, the disk artifact and its
// restore, project-end sizing, the cache path, admission limits and the
// retention of replaced renders.
static FREEZE_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[test]
fn deleted_track_survives_undo_and_is_released_once_a_reader_drains() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let id = core.add_midi_track();
    assert_ne!(id, 0);
    assert!(core.freeze_track_to_project_end(id));
    let audio = core.engine_opt().unwrap();
    let engine = audio.get_core();
    let host = engine.host();
    let owner = engine.take_track_owner(id);
    assert!(!owner.is_null());
    let witness = unsafe {
        let owner = Box::from_raw(owner.cast::<std::sync::Arc<crate::engine_track::Track>>());
        std::sync::Arc::downgrade(&owner)
    };
    let identity = crate::region_jobs::recording_track_identity(host, id);
    assert!(core.remove_track(id));
    crate::engine_transport::stop_at_host(host);
    assert!(witness.upgrade().is_some(), "Undo still owns the removed track");
    core.undo();
    assert_eq!(crate::region_jobs::recording_track_identity(host, id), identity);
    assert!(core.is_track_frozen(id));
    core.redo();
    assert_eq!(crate::region_jobs::recording_track_identity(host, id), 0);
    audio.clear_undo_history();

    let block = engine.block();
    unsafe { crate::engine_block_host::hirari_engine_block_callback_enter(block) };
    let address = host as usize;
    let stop = std::thread::spawn(move || crate::engine_transport::stop_at_host(address as *mut _));
    let bounce = engine.handle(crate::engine_session::H_BOUNCE_SESSION);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while crate::bounce_driver::hirari_bounce_offline_active(bounce) == 0
        && std::time::Instant::now() < deadline
    {
        std::thread::yield_now();
    }
    let blocked = !stop.is_finished() && crate::bounce_driver::hirari_bounce_offline_active(bounce) != 0;
    let still_alive = witness.upgrade().is_some();
    unsafe { crate::engine_block_host::hirari_engine_block_callback_leave(block) };
    stop.join().unwrap();
    assert!(blocked && still_alive);
    assert!(witness.upgrade().is_none(), "the table must release the old track");
}

#[test]
fn project_reset_drops_old_tracks_and_rejects_pending_audio_for_reused_ids() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    core.new_project();
    let id = 1;
    let engine = core.engine_opt().unwrap().get_core();
    let host = engine.host();
    let identity = crate::region_jobs::recording_track_identity(host, id);
    assert_ne!(identity, 0);
    let owner = engine.take_track_owner(id);
    assert!(!owner.is_null());
    let witness = unsafe {
        let owner = Box::from_raw(owner.cast::<std::sync::Arc<crate::engine_track::Track>>());
        std::sync::Arc::downgrade(&owner)
    };
    let path = std::env::temp_dir().join(format!("hirari-deferred-import-{}.wav", std::process::id()));
    write_test_tone_wav(&path, 48_000, 2000);
    let audio = crate::region_jobs::PreparedRegionAudio::decode(path.to_str().unwrap()).unwrap();
    core.new_project();
    let current = crate::region_jobs::recording_track_identity(host, id);
    assert_ne!(current, 0);
    assert_ne!(current, identity);
    assert!(witness.upgrade().is_none());
    assert!(audio.commit(host, id, identity, path.to_str().unwrap(), 0).is_none());
    let prepared = crate::region_jobs::PreparedRegionAudio::decode(path.to_str().unwrap()).unwrap();
    assert!(prepared.commit(host, id, current, path.to_str().unwrap(), 0).is_some());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn stopping_reclaims_invalidated_renders_after_offline_ownership_ends() {
    use crate::track_frozen_store::hirari_track_frozen_store_retained_count;

    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let edited = core.add_midi_track();
    let unchanged = core.add_midi_track();
    assert_ne!(edited, 0);
    assert_ne!(unchanged, 0);
    core.set_midi_note(edited, 69, 100, 0, 4096);
    core.set_midi_note(unchanged, 72, 100, 0, 4096);
    assert!(core.freeze_track_to_project_end(edited));
    assert!(core.freeze_track_to_project_end(unchanged));

    let engine = core.engine_opt().unwrap().get_core();
    let retained = |track| {
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        unsafe { hirari_track_frozen_store_retained_count(session.frozen()) }
    };
    core.set_midi_note(edited, 76, 100, 8192, 4096);
    assert!(!core.is_track_frozen(edited));
    assert_eq!(retained(edited), 1);

    let bounce = crate::bounce_driver::bounce_session(
        engine.handle(crate::engine_session::H_BOUNCE_SESSION),
    ).unwrap();
    let render = bounce.reserve_freeze().unwrap();
    crate::engine_transport::stop_at_host(engine.host());
    assert_eq!(retained(edited), 1, "the render still owns the graph");
    drop(render);

    assert!(core.try_set_playing(false));
    assert_eq!(retained(edited), 0);
    assert_eq!(retained(unchanged), 1);
    assert!(core.is_track_frozen(unchanged));

    // A session-only freeze has no WAV to read, so its history can still
    // restore the audio after the track releases its own reference.
    assert!(core.unfreeze_track(unchanged));
    assert_eq!(retained(unchanged), 0);
    core.undo();
    assert_eq!(retained(unchanged), 1);
    assert!(core.is_track_frozen(unchanged));
}

#[test]
fn freeze_and_unfreeze_history_replay_the_original_audio_after_retirement() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    core.set_midi_note(track, 69, 100, 0, 4096);
    let parent = std::env::temp_dir().join(format!("hirari-freeze-history-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    let engine = core.engine_opt().unwrap().get_core();
    let depth = core.undo_depth();
    core.start_track_freeze(track, Some(project), 2, false).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        if let Some(result) = core.poll_track_freeze() {
            result.unwrap();
            break;
        }
        assert!(std::time::Instant::now() < deadline, "freeze worker did not finish");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let read_audio = || {
        use crate::track_frozen_store::*;
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        unsafe {
            let store = session.frozen();
            let audio = hirari_track_frozen_store_current(store);
            assert!(!audio.is_null());
            let frames = hirari_track_frozen_store_total_samples(store) as usize;
            let left = crate::audio_buffer_ops::hirari_audio_buffer_storage_read_pointer(audio, 0, 0);
            std::slice::from_raw_parts(left, frames).to_vec()
        }
    };
    let expected = read_audio();
    assert!(expected.iter().any(|sample| sample.abs() > 0.001));
    let original_render = {
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        unsafe { crate::track_frozen_store::capture_history_render(session.frozen()) }.unwrap()
    };
    let cache = std::path::PathBuf::from(std::str::from_utf8(&original_render.path).unwrap());
    assert_eq!(core.undo_depth(), depth + 1);
    core.undo();
    assert!(!core.is_track_frozen(track));
    let retained = || {
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        unsafe { crate::track_frozen_store::hirari_track_frozen_store_retained_count(session.frozen()) }
    };
    assert_eq!(retained(), 0);
    assert!(original_render.audio().is_none(), "file-backed history must release the whole buffer");
    core.redo();
    assert_eq!(read_audio(), expected);
    assert_eq!(retained(), 1);

    assert!(core.unfreeze_track(track));
    assert_eq!(retained(), 0);
    assert_eq!(core.undo_depth(), depth + 2);
    assert!(core.unfreeze_track(track));
    assert_eq!(core.undo_depth(), depth + 2, "unfreezing an already live track is a no-op");
    core.undo();
    assert_eq!(read_audio(), expected);
    core.redo();
    assert!(!core.is_track_frozen(track));
    assert_eq!(retained(), 0);
    core.undo();
    core.undo();
    assert_eq!(core.undo_depth(), depth);
    assert!(!core.is_track_frozen(track));

    // A different WAV at the same path must never become this freeze.
    let replacement = cache.with_extension("replacement.wav");
    let original = cache.with_extension("original.wav");
    let mut bytes = std::fs::read(&cache).unwrap();
    let end = bytes.len();
    bytes[end - 4..].copy_from_slice(&0.125_f32.to_le_bytes());
    std::fs::write(&replacement, bytes).unwrap();
    std::fs::rename(&cache, &original).unwrap();
    std::fs::rename(replacement, &cache).unwrap();
    let redo = core.redo_depth();
    let next = core.engine_opt().unwrap().undo_top_entry_id(true);
    core.redo();
    assert!(!core.is_track_frozen(track));
    assert_eq!(core.redo_depth(), redo);
    assert_eq!(core.undo_depth(), depth);
    assert_eq!(core.engine_opt().unwrap().undo_top_entry_id(true), next);
    assert!(core.take_freeze_history_rejection());
    assert!(!core.take_freeze_history_rejection());
    std::fs::rename(original, cache).unwrap();
    core.redo();
    assert_eq!(read_audio(), expected);
    assert_eq!(core.undo_depth(), depth + 1);
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn background_freeze_can_be_cancelled_before_it_publishes() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    core.set_midi_note(track, 69, 100, 0, 44_100);
    let parent = std::env::temp_dir().join(format!("hirari-cancel-freeze-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    let engine = core.engine_opt().unwrap().get_core();
    let format = engine.freeze_format.lock();
    core.start_track_freeze(track, Some(project.clone()), 2, false).unwrap();
    assert_eq!(core.track_freeze_progress(), Some(0));
    assert!(core.start_track_freeze(track, Some(project), 2, false).is_err());
    assert!(core.cancel_track_freeze());
    drop(format);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let error = loop {
        if let Some(result) = core.poll_track_freeze() {
            break result.unwrap_err();
        }
        assert!(std::time::Instant::now() < deadline, "freeze worker did not stop");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(error.to_string(), "Track freeze cancelled");
    assert_eq!(core.track_freeze_progress(), None);
    assert!(!core.is_track_frozen(track));
    let renders = parent.join("Rendered Audio");
    assert!(!renders.exists() || std::fs::read_dir(renders).unwrap().next().is_none());
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn freeze_cancelled_mid_write_leaves_no_render_dir_and_retries_clean() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    // A long note makes the disk-write phase (progress 85..=99) long
    // enough to cancel inside it deterministically: the offline render
    // can only publish percents <= 85, so observing >= 86 proves the
    // write loop is running, with most of it still ahead.
    core.set_midi_note(track, 69, 100, 0, 1_440_000);
    let parent =
        std::env::temp_dir().join(format!("hirari-freeze-write-cancel-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    core.start_track_freeze(track, Some(project.clone()), 0, false).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if matches!(core.track_freeze_progress(), Some(percent) if percent >= 86) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "freeze worker never reached its write phase"
        );
        std::thread::yield_now();
    }
    assert!(core.cancel_track_freeze());
    let error = loop {
        if let Some(result) = core.poll_track_freeze() {
            break result.unwrap_err();
        }
        assert!(std::time::Instant::now() < deadline, "freeze worker did not stop");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(error.to_string(), "Track freeze cancelled");
    assert!(!core.is_track_frozen(track));
    // The streaming failure must leave no partial Freeze.wav (and no
    // stream temp/lock sibling) behind: the unique render directory is
    // gone, not leaked next to a partial artifact.
    let renders = parent.join("Rendered Audio");
    assert!(
        !renders.exists() || std::fs::read_dir(&renders).unwrap().next().is_none(),
        "mid-write cancel must not leak its render directory"
    );
    // A retry freeze succeeds clean against the same project.
    core.start_track_freeze(track, Some(project.clone()), 0, false).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if let Some(result) = core.poll_track_freeze() {
            result.unwrap();
            break;
        }
        assert!(std::time::Instant::now() < deadline, "freeze worker did not finish");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(core.is_track_frozen(track));
    let artifact_found = std::fs::read_dir(&renders)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .any(|entry| entry.path().join("Freeze.wav").is_file());
    assert!(artifact_found, "retry freeze must publish its Freeze.wav artifact");
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn freeze_all_freezes_each_target_once_with_per_track_undo_and_persists() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let first = core.add_midi_track();
    let second = core.add_midi_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    core.set_midi_note(first, 69, 100, 0, 4096);
    core.set_midi_note(second, 72, 100, 0, 4096);
    // Empty and all-zero target lists are rejected, never an empty job.
    assert!(core.start_track_freeze_all(vec![], None, 2, false).is_err());
    assert!(core.start_track_freeze_all(vec![0, 0], None, 2, false).is_err());

    let parent = std::env::temp_dir().join(format!("hirari-freeze-all-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    let depth = core.undo_depth();
    // Duplicate and zero ids in the target list are dropped: still
    // exactly one freeze (and one undo entry) per real track.
    core.start_track_freeze_all(vec![first, second, first, 0], Some(project.clone()), 2, false)
        .unwrap();
    assert_eq!(core.track_freeze_progress(), Some(0));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        if let Some(result) = core.poll_track_freeze() {
            result.unwrap();
            break;
        }
        assert!(std::time::Instant::now() < deadline, "freeze-all worker did not finish");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(core.is_track_frozen(first));
    assert!(core.is_track_frozen(second));
    assert_eq!(core.track_freeze_progress(), None);
    assert_eq!(core.undo_depth(), depth + 2, "one Freeze Track entry per target");

    // Undo steps back one track at a time, last frozen first, exactly
    // as if the tracks had been frozen individually.
    core.undo();
    assert!(core.is_track_frozen(first));
    assert!(!core.is_track_frozen(second));
    core.redo();
    assert!(core.is_track_frozen(second));

    // Both freezes survive a save/load round trip (each track has its
    // own cache artifact under the project Rendered Audio folder).
    core.save_project_v2(&project, "Session", 120.0).unwrap();
    core.load_project_v2(&project).unwrap();
    let layout: serde_json::Value =
        serde_json::from_str(&core.get_project_layout_json()).unwrap();
    let frozen_ids: Vec<u32> = layout
        .as_array()
        .expect("layout is a track array")
        .iter()
        .filter_map(|track| track.get("id").and_then(serde_json::Value::as_u64))
        .map(|id| id as u32)
        .filter(|id| core.is_track_frozen(*id))
        .collect();
    assert_eq!(frozen_ids.len(), 2, "both batch freezes persist across save/load");
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn freeze_applied_unrecorded_wording_claims_undo_only_for_recorded_tracks() {
    // Pure wording pin (no engine): the applied-unrecorded track has
    // no undo entry, so the batch suffix may claim undoability only
    // for previously frozen (recorded) tracks, while the frozen count
    // still includes the unrecorded one.
    let batch = crate::track_freeze_host::freeze_applied_unrecorded_message(7, 1, 3);
    assert_eq!(
        batch,
        "Track 7 was frozen but its freeze history could not be recorded \
         (2 of 3 tracks frozen; each previously frozen track can be \
         unfrozen or undone individually, but track 7 stands frozen \
         without an undo entry (unfreeze it individually))"
    );
    assert!(
        !batch.contains("each frozen track can be unfrozen or undone individually"),
        "batch suffix must not claim undoability for the unrecorded track: {batch}"
    );
    let single = crate::track_freeze_host::freeze_applied_unrecorded_message(7, 0, 1);
    assert_eq!(
        single,
        "Track 7 was frozen but its freeze history could not be recorded; \
         it stands frozen without an undo entry (unfreeze it individually)"
    );
    assert!(
        !single.contains("undone"),
        "single unrecorded freeze must not claim undoability: {single}"
    );
    // Recorded-only batch wording is byte-identical to before.
    assert_eq!(
        crate::track_freeze_host::freeze_cancelled_message(1, 3),
        "Track freeze cancelled (1 of 3 tracks frozen before the \
         cancellation; each frozen track can be unfrozen or undone individually)"
    );
    assert_eq!(
        crate::track_freeze_host::freeze_batch_failure_message(7, 1, 3),
        "The engine could not freeze track 7 (1 of 3 tracks frozen before \
         the failure; each frozen track can be unfrozen or undone individually)"
    );
}

#[test]
fn freeze_all_cancel_message_carries_the_frozen_count() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let first = core.add_midi_track();
    let second = core.add_midi_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    core.set_midi_note(first, 69, 100, 0, 4096);
    core.set_midi_note(second, 72, 100, 0, 4096);
    let parent = std::env::temp_dir().join(format!("hirari-freeze-all-cancel-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    let engine = core.engine_opt().unwrap().get_core();
    // Hold the format lock so the worker parks before its first segment;
    // the cancel then lands before any track freezes.
    let format = engine.freeze_format.lock();
    core.start_track_freeze_all(vec![first, second], Some(project), 2, false).unwrap();
    assert!(core.cancel_track_freeze());
    drop(format);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let error = loop {
        if let Some(result) = core.poll_track_freeze() {
            break result.unwrap_err();
        }
        assert!(std::time::Instant::now() < deadline, "freeze-all worker did not stop");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(
        error.to_string(),
        "Track freeze cancelled (0 of 2 tracks frozen before the cancellation; \
         each frozen track can be unfrozen or undone individually)"
    );
    assert!(!core.is_track_frozen(first));
    assert!(!core.is_track_frozen(second));
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn freeze_all_names_the_track_when_the_render_directory_cannot_be_created() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let first = core.add_midi_track();
    let second = core.add_midi_track();
    assert_ne!(first, 0);
    assert_ne!(second, 0);
    core.set_midi_note(first, 69, 100, 0, 4096);
    core.set_midi_note(second, 72, 100, 0, 4096);
    let parent = std::env::temp_dir().join(format!("hirari-freeze-all-dir-fail-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    // A regular file where the Rendered Audio directory must go makes
    // the per-segment directory creation fail with a raw IO error.
    std::fs::write(parent.join("Rendered Audio"), b"not a directory").unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    core.start_track_freeze_all(vec![first, second], Some(project), 2, false).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let error = loop {
        if let Some(result) = core.poll_track_freeze() {
            break result.unwrap_err();
        }
        assert!(std::time::Instant::now() < deadline, "freeze-all worker did not stop");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let message = error.to_string();
    assert!(
        message.contains(&format!("The engine could not freeze track {first}")),
        "directory failure names the segment's track: {message}"
    );
    assert!(
        message.contains("0 of 2 tracks frozen before the failure"),
        "directory failure carries the frozen count: {message}"
    );
    assert!(!core.is_track_frozen(first));
    assert!(!core.is_track_frozen(second));
    std::fs::remove_dir_all(parent).unwrap();
}

struct TrackFreezeEngine {
    _guard: std::sync::MutexGuard<'static, ()>,
    engine: Box<crate::AudioEngine>,
    track: u32,
    dir: std::path::PathBuf,
}

impl TrackFreezeEngine {
    fn new() -> Self {
        let guard = native_engine_test_guard();
        let engine = crate::new_audio_engine();
        assert!(!false);
        let reference = &*engine;
        let track = reference.add_track(0);
        assert_ne!(track, 0);
        reference.clear_undo_history();
        let unique = FREEZE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hirari-track-freeze-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self {
            _guard: guard,
            engine,
            track,
            dir,
        }
    }

    fn engine(&self) -> &crate::AudioEngine {
        &*self.engine
    }

    fn host(&self) -> *mut std::ffi::c_void {
        crate::audio_engine_delegate_ext::host(self.engine())
    }

    fn block_size(&self) -> u32 {
        crate::engine_config::block_frames(self.engine())
    }

    fn session(&self) -> crate::track_session::TrackSession {
        crate::track_session::TrackSession::open(self.host(), self.track)
            .expect("the engine's track is addressable")
    }

    /// The freeze store the engine's track publishes into.
    fn frozen(&self) -> *mut std::ffi::c_void {
        self.session().frozen()
    }

    fn is_frozen(&self) -> bool {
        unsafe { crate::track_freeze_host::hirari_track_is_frozen(self.host(), self.track) }
    }

    fn total_samples(&self) -> u64 {
        unsafe { crate::track_frozen_store::hirari_track_frozen_store_total_samples(self.frozen()) }
    }

    fn sample_rate(&self) -> u32 {
        unsafe { crate::track_frozen_store::hirari_track_frozen_store_sample_rate(self.frozen()) }
    }

    fn retained(&self) -> usize {
        unsafe { crate::track_frozen_store::hirari_track_frozen_store_retained_count(self.frozen()) }
    }

    fn cache_path(&self) -> Vec<u8> {
        let length =
            unsafe { crate::track_frozen_store::hirari_track_frozen_store_path_len(self.frozen()) };
        let mut path = vec![0u8; length];
        if length != 0 {
            let written = unsafe {
                crate::track_frozen_store::hirari_track_frozen_store_path_copy(
                    self.frozen(),
                    path.as_mut_ptr(),
                    length,
                )
            };
            assert_eq!(written, length);
        }
        path
    }

    /// A path inside this fixture's own directory, so artifacts from parallel
    /// targets cannot collide.
    fn artifact(&self, name: &str) -> std::path::PathBuf {
        let unique = FREEZE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.dir.join(format!("{name}-{unique}.wav"))
    }

    /// The rendered planes the audio thread is meant to copy.
    fn current_sample(&self, channel: u32, index: u32) -> f32 {
        let current =
            unsafe { crate::track_frozen_store::hirari_track_frozen_store_current(self.frozen()) };
        assert!(!current.is_null());
        unsafe {
            *crate::audio_buffer_ops::hirari_audio_buffer_storage_read_pointer(
                current.cast_mut(),
                channel,
                0,
            )
                .add(index as usize)
        }
    }
}

impl Drop for TrackFreezeEngine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn freeze(host: *mut std::ffi::c_void, track: u32, total: u64, rate: u32) -> bool {
    unsafe { crate::track_freeze_host::hirari_track_freeze(host, track, total, rate) }
}

/// Writes a stereo-16 PCM WAV holding a constant amplitude inside each
/// `(start, end, amplitude)` window and silence elsewhere: the
/// deterministic sidechain-pulse fixture, with no tone phase to track
/// through the taps.
fn write_pulse_wav(
    path: &std::path::Path,
    sample_rate: u32,
    frames: u32,
    windows: &[(u32, u32, f32)],
) {
    let mut wav = Vec::with_capacity(44 + frames as usize * 4);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(frames * 4).to_le_bytes());
    for i in 0..frames {
        let sample = windows
            .iter()
            .find(|(start, end, _)| i >= *start && i < *end)
            .map_or(0.0, |(_, _, amplitude)| *amplitude);
        let pcm = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
        wav.extend_from_slice(&pcm.to_le_bytes());
    }
    std::fs::write(path, &wav).expect("fixture wav must be writable");
}

fn storage(channels: u32, samples: u32) -> *mut std::ffi::c_void {
    let handle = crate::audio_buffer_ops::hirari_audio_buffer_storage_create();
    assert_eq!(
        unsafe {
            crate::audio_buffer_ops::hirari_audio_buffer_storage_reserve_buffer(
                handle, channels, samples,
            )
        },
        0
    );
    assert!(unsafe {
        crate::audio_buffer_ops::hirari_audio_buffer_storage_resize(handle, channels, samples)
    });
    handle
}

#[test]
fn a_freeze_replaces_the_live_graph_with_a_render_of_the_requested_length() {
    let fixture = TrackFreezeEngine::new();
    assert!(!fixture.is_frozen());
    assert!(freeze(fixture.host(), fixture.track, 4_096, 48_000));
    assert!(fixture.is_frozen());
    assert_eq!(fixture.total_samples(), 4_096);
    assert_eq!(fixture.sample_rate(), 48_000);
    // The store keeps exactly the render it published, so one freeze leaks
    // nothing back to the caller.
    assert_eq!(fixture.retained(), 1);
    assert!(fixture.cache_path().is_empty());

    assert!(unsafe { crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), fixture.track) });
    assert!(!fixture.is_frozen());
    assert_eq!(fixture.total_samples(), 0);
    // This control entry point drains the callback and frees the old render
    // before it returns.
    assert_eq!(fixture.retained(), 0);
}

#[test]
fn admission_rejects_empty_oversized_and_unknown_requests() {
    let fixture = TrackFreezeEngine::new();
    let host = fixture.host();
    assert!(!freeze(host, fixture.track, 0, 48_000));
    assert!(!freeze(host, fixture.track, 4_096, 0));
    assert!(!freeze(
        host,
        fixture.track,
        crate::track_freeze_host::MAX_FREEZE_SAMPLES + 1,
        48_000,
    ));
    assert!(!freeze(host, 9_999, 4_096, 48_000));
    assert!(!fixture.is_frozen());
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_freeze_to_file(
            host,
            fixture.track,
            std::ptr::null(),
            0,
            4_096,
            48_000,
        )
    });
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_restore_freeze(
            host,
            fixture.track,
            b"/tmp/missing.wav".as_ptr(),
            16,
            4_096,
            48_000,
        )
    });
    assert_eq!(fixture.retained(), 0);
}

#[test]
fn project_end_freeze_uses_the_larger_of_last_region_and_two_blocks() {
    let fixture = TrackFreezeEngine::new();
    // A freshly installed region table is empty, so the two-block round trip
    // decides the length.
    let mut project_end = u64::MAX;
    assert!(unsafe {
        crate::region_store::hirari_region_store_project_end(
            fixture.session().track(),
            &mut project_end,
        )
    });
    assert_eq!(project_end, 0);
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_freeze_to_project_end(
            fixture.host(),
            fixture.track,
            44_100,
        )
    });
    assert_eq!(
        fixture.total_samples(),
        u64::from(fixture.block_size().max(1)) * 2
    );
    assert_eq!(fixture.sample_rate(), 44_100);

    // A region that reaches past the fallback wins, because freezing to project
    // end is meant to cover the whole take.
    let source = fixture.artifact("project-end");
    write_test_tone_wav(&source, 48_000, 4_800);
    assert!(fixture
        .engine()
        .add_region(fixture.track, source.to_str().unwrap(), 0.0));

    let mut region_end = 0_u64;
    assert!(unsafe {
        crate::region_store::hirari_region_store_project_end(
            fixture.session().track(),
            &mut region_end,
        )
    });
    assert!(region_end > u64::from(fixture.block_size()) * 2);
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), fixture.track)
    });
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_freeze_to_project_end(
            fixture.host(),
            fixture.track,
            44_100,
        )
    });
    // A non-empty project also captures the processor tail beyond the last
    // region so releases are flushed into the frozen snapshot.
    assert_eq!(
        fixture.total_samples(),
        region_end + 44_100 * crate::track_freeze_host::FREEZE_TAIL_SECONDS
    );
}

#[test]
fn freezing_a_file_region_renders_its_audio_into_the_snapshot() {
    // The offline loop walks the track's real graph, so the published snapshot
    // carries the take rather than the silence an unprepared render would give.
    let fixture = TrackFreezeEngine::new();
    let source = fixture.artifact("take");
    write_test_tone_wav(&source, 48_000, 4_800);
    assert!(fixture
        .engine()
        .add_region(fixture.track, source.to_str().unwrap(), 0.0));
    let (runtime, strip) = {
        let session = fixture.session();
        (
            crate::track_runtime::runtime(session.runtime()).unwrap(),
            session.strip(),
        )
    };
    let process_block = |export_pre_insert| {
        runtime.stage(128, 120.0, true);
        let routed = [0.05; 128];
        assert!(runtime.add_input(routed.as_ptr(), routed.as_ptr(), 128));
        runtime.process_accumulated(128, 256, export_pre_insert);
    };
    let pre_insert = || {
        let tap = runtime.pre_insert(128).unwrap();
        unsafe {
            (
                std::slice::from_raw_parts(tap.left, 128).to_vec(),
                std::slice::from_raw_parts(tap.right, 128).to_vec(),
            )
        }
    };
    assert!(fixture.engine().set_track_volume(fixture.track, 1.0));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    process_block(false);
    let live_pre_insert = pre_insert();
    assert!(live_pre_insert.0.iter().any(|sample| sample.abs() > 0.1));

    assert!(fixture.engine().set_track_mute(fixture.track, true));
    assert!(freeze(fixture.host(), fixture.track, 4_800, 48_000));
    let peak = (0..4_800_u32).fold(0.0f32, |peak, index| {
        peak.max(fixture.current_sample(0, index).abs())
            .max(fixture.current_sample(1, index).abs())
    });
    assert!(peak > 0.01, "the freeze render must be audible (peak {peak})");
    assert!(fixture.engine().set_track_mute(fixture.track, false));
    assert!(fixture.is_frozen());

    // Replay the cached audio through the same mixer path used by the graph,
    // and change the strip without re-rendering the track.
    let tap_peak = |tap: crate::track_runtime::Tap| {
        let left = unsafe { std::slice::from_raw_parts(tap.left, 128) };
        left.iter().fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
    };
    assert!(fixture.engine().set_track_volume(fixture.track, 1.0));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    process_block(false);
    let unity = tap_peak(runtime.work(128).unwrap());
    assert!(unity > 0.01);
    assert!(tap_peak(runtime.send_pre(128).unwrap()) > 0.01);
    assert_eq!(tap_peak(runtime.pre_insert(128).unwrap()), 0.0);
    process_block(true);
    assert_eq!(pre_insert(), live_pre_insert);

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    runtime.set_sidechain_gate(gate);
    assert!(unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_register_silent_link(
            gate, fixture.track + 1, 0, fixture.track, 128, 48_000, 1, 1.0, 0,
        )
    });
    process_block(false);
    assert_eq!(pre_insert(), live_pre_insert);

    assert!(fixture.engine().set_track_volume(fixture.track, 0.25));
    assert!(fixture.is_frozen());
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    process_block(false);
    assert!((tap_peak(runtime.work(128).unwrap()) - unity * 0.25).abs() < 1e-5);
    assert!((tap_peak(runtime.send_post(128).unwrap()) - unity * 0.25).abs() < 1e-5);
    assert!(tap_peak(runtime.send_pre(128).unwrap()) > 0.01);

    assert!(fixture.engine().set_track_pan(fixture.track, 1.0));
    assert!(fixture.engine().set_track_solo(fixture.track, true));
    assert!(fixture.is_frozen());
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    process_block(false);
    let work = runtime.work(128).unwrap();
    assert!(unsafe { std::slice::from_raw_parts(work.right, 128) }
        .iter()
        .any(|sample| sample.abs() > 0.01));
    assert!(tap_peak(work) < 1e-5);

    assert!(fixture.engine().set_track_mute(fixture.track, true));
    assert!(fixture.is_frozen());
    process_block(false);
    assert_eq!(tap_peak(runtime.work(128).unwrap()), 0.0);
    assert_eq!(tap_peak(runtime.send_pre(128).unwrap()), 0.0);
    assert_eq!(tap_peak(runtime.send_post(128).unwrap()), 0.0);
    assert_eq!(tap_peak(runtime.pre_insert(128).unwrap()), 0.0);

    assert!(fixture.engine().set_track_mute(fixture.track, false));
    assert!(fixture.engine().set_track_pan(fixture.track, 0.0));
    assert!(fixture.engine().set_automation_data(fixture.track, 0, vec![0.0, 0.0, 0.0]));
    assert!(fixture.is_frozen());
    process_block(false);
    assert!(tap_peak(runtime.send_pre(128).unwrap()) > 0.01);
    assert_eq!(tap_peak(runtime.send_post(128).unwrap()), 0.0);
}

#[test]
fn freezing_a_midi_instrument_renders_its_own_notes_and_release_tail() {
    use crate::midi_note_edit::{hirari_midi_snapshot_store_publish, ScheduledMidiNoteFfi};

    let mut fixture = TrackFreezeEngine::new();
    let other_track = fixture.engine().add_track(1);
    fixture.track = fixture.engine().add_track(1);
    let rate = fixture.engine().get_sample_rate() as u32;
    let start = u64::from(rate) / 2;
    let end = u64::from(rate);
    let notes = [
        ScheduledMidiNoteFfi {
            track_id: other_track,
            pitch: 54,
            velocity: 100,
            length_samples: end * 6,
            probability: 100,
            ..Default::default()
        },
        ScheduledMidiNoteFfi {
            track_id: fixture.track,
            pitch: 69,
            velocity: 110,
            start_sample: start,
            length_samples: end - start,
            probability: 100,
            ..Default::default()
        },
    ];
    let store = fixture.engine().get_core().midi_snapshot_store() as *mut _;
    assert!(unsafe { hirari_midi_snapshot_store_publish(store, notes.as_ptr(), notes.len()) });
    assert!(fixture.engine().freeze_track_to_project_end(fixture.track, rate));
    assert_eq!(fixture.total_samples(), end + u64::from(rate) * crate::track_freeze_host::FREEZE_TAIL_SECONDS);
    let peak = |range: std::ops::Range<u64>| {
        range.map(|i| fixture.current_sample(0, i as u32).abs()).fold(0.0_f32, f32::max)
    };
    assert_eq!(peak(0..start), 0.0);
    assert!(peak(start..end) > 0.01);
    assert!(peak(end..end + 1024) > 0.001);
    assert_eq!(peak(fixture.total_samples() - 512..fixture.total_samples()), 0.0);
}

/// Copies the gate tap the sandbox submit path reads for
/// `(destination, plugin 0)` — the exact signal a sidechain-driven insert
/// consumes during the freeze render.
fn staged_sidechain_tap(gate: *mut std::ffi::c_void, destination: u32) -> Vec<f32> {
    let mut left = vec![0.0f32; 1024];
    let mut right = vec![0.0f32; 1024];
    let mut metadata = [0u64; 6];
    let copied = unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_copy_link(
            gate,
            destination,
            0,
            left.as_mut_ptr(),
            right.as_mut_ptr(),
            1024,
            metadata.as_mut_ptr(),
        )
    };
    assert_eq!(copied, 1024, "one published chunk per freeze block");
    left
}

#[test]
fn freezing_a_sidechain_fed_track_stages_source_taps_over_the_offline_window() {
    // The offline loop must publish each chunk's source tap before the
    // target processes it, in timeline order — never the stale tap the
    // last live block left behind. The gate is poisoned with a loud
    // constant first: any chunk that reads it instead of staging the
    // source fails the envelope assertions below.
    let mut fixture = TrackFreezeEngine::new();
    let source = fixture.engine().add_track(0);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    // The fixture engine's device rate is process state other tests may
    // have set; write and freeze at that rate so the pulse windows land
    // on the asserted chunk boundaries at any rate.
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("sidechain-pulses");
    write_pulse_wav(
        &pulses,
        rate,
        8192,
        &[(2048, 4096, 0.9), (6144, 8192, 0.9)],
    );
    assert!(fixture.engine().add_region(source, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("sidechain-program");
    write_pulse_wav(&program, rate, 8192, &[(0, 8192, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 1, true));
    assert!(fixture.engine().has_sidechain_link(source, target, 0));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    let poison = vec![0.99f32; 128];
    assert!(unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_register_link(
            gate, target, 0, source,
            poison.as_ptr(), poison.as_ptr(), 128, rate, 1, 1.0, 1,
        )
    });

    // Freeze once per chunk boundary and collect the tap published by the
    // final chunk: the stitched envelope is the detector signal the
    // target's chain saw, window by window, in timeline order.
    let mut envelope = Vec::with_capacity(8192);
    for end in (1024..=8192u64).step_by(1024) {
        if fixture.is_frozen() {
            assert!(unsafe {
                crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target)
            });
        }
        assert!(freeze(fixture.host(), target, end, rate), "freeze to {end}");
        envelope.extend(staged_sidechain_tap(gate, target));
    }
    assert_eq!(envelope.len(), 8192);
    let mean_abs = |window: &[f32]| {
        window.iter().map(|sample| sample.abs()).sum::<f32>() / window.len() as f32
    };
    for chunk in 0..8 {
        let window = &envelope[chunk * 1024..(chunk + 1) * 1024];
        if (2..4).contains(&chunk) || (6..8).contains(&chunk) {
            assert!(
                mean_abs(window) > 0.8,
                "pulse chunk {chunk} must stage the source signal, got {}",
                mean_abs(window)
            );
            assert!(
                window.iter().all(|sample| sample.abs() < 0.95),
                "pulse chunk {chunk} must not replay the poisoned stale tap"
            );
        } else {
            assert_eq!(
                mean_abs(window),
                0.0,
                "silent chunk {chunk} must stage silence, not a stale tap"
            );
        }
    }

    // Synthetic ducking consumer at the delivery seam: the staged
    // envelope drives the sidechain compressor kernel the sandbox
    // adapters feed. Pulse windows duck the constant program; a silent
    // control sidechain leaves it untouched.
    let rms = |window: &[f32]| {
        (window.iter().map(|sample| sample * sample).sum::<f32>() / window.len() as f32).sqrt()
    };
    let mut ducked = vec![0.5f32; 8192];
    let mut ducked_right = vec![0.5f32; 8192];
    let mut compressor =
        crate::sidechain_compressor::SidechainCompressorEngine::new(f64::from(rate));
    compressor.set_params(0.1, 10.0, 0.1, 20.0);
    compressor.process(&mut ducked, &mut ducked_right, Some((&envelope, &envelope)));
    assert!(compressor.current_gain < 1.0, "pulses must engage gain reduction");
    let silent_window = rms(&ducked[1024..2048]);
    let pulse_window = rms(&ducked[3072..4096]);
    assert!(
        pulse_window < silent_window * 0.6,
        "frozen detector must duck inside pulses: pulse {pulse_window} vs silent {silent_window}"
    );

    let silence = vec![0.0f32; 8192];
    let mut control = vec![0.5f32; 8192];
    let mut control_right = vec![0.5f32; 8192];
    let mut control_compressor =
        crate::sidechain_compressor::SidechainCompressorEngine::new(f64::from(rate));
    control_compressor.set_params(0.1, 10.0, 0.1, 20.0);
    control_compressor.process(&mut control, &mut control_right, Some((&silence, &silence)));
    assert!(
        (rms(&control[3072..4096]) - 0.5).abs() < 1e-4,
        "a silent sidechain control must not reduce the program"
    );
    assert!(
        pulse_window < rms(&control[3072..4096]) * 0.6,
        "ducking is measured against the silent control"
    );

    // The target capture itself is the dry chain output, unchanged by
    // staging: constant 0.5 program throughout.
    let peak = (0..8192_u32)
        .map(|i| fixture.current_sample(0, i).abs())
        .fold(0.0f32, f32::max);
    assert!((0.49..=0.51).contains(&peak), "target program peak {peak}");
}

#[test]
fn freezing_stages_midi_sidechain_sources() {
    use crate::midi_note_edit::{hirari_midi_snapshot_store_publish, ScheduledMidiNoteFfi};

    let mut fixture = TrackFreezeEngine::new();
    let source = fixture.engine().add_track(1);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let program = fixture.artifact("midi-sidechain-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    let notes = [ScheduledMidiNoteFfi {
        track_id: source,
        pitch: 69,
        velocity: 110,
        start_sample: 2048,
        length_samples: 2048,
        probability: 100,
        ..Default::default()
    }];
    let store = fixture.engine().get_core().midi_snapshot_store() as *mut _;
    assert!(unsafe { hirari_midi_snapshot_store_publish(store, notes.as_ptr(), notes.len()) });
    // Pre-FX tap: the tap a link consumer reads before the source's inserts.
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 0, true));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    // A freeze ending before the note stages a silent detector chunk.
    assert!(freeze(fixture.host(), target, 2048, rate));
    let silent_tap = staged_sidechain_tap(gate, target);
    assert!(
        silent_tap.iter().all(|sample| *sample == 0.0),
        "pre-note chunks stage silence"
    );
    assert!(unsafe { crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target) });
    // A freeze covering the note stages the built-in instrument's audio.
    assert!(freeze(fixture.host(), target, 4096, rate));
    let tap = staged_sidechain_tap(gate, target);
    let peak = tap.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    assert!(peak > 0.001, "the note window must stage instrument audio (peak {peak})");
}

#[test]
fn freezing_a_sidechain_source_fed_by_a_send_stages_the_routed_content() {
    // A -(pre-fader send)-> S(bus, silent own signal) -(detector)-> T.
    // The staged detector envelope for T must follow A's pulses even
    // though S itself contributes nothing: the send into S is
    // accumulated offline in the same chunk cadence. With the send
    // disabled the same source stages silence (unrouted unchanged).
    let mut fixture = TrackFreezeEngine::new();
    let feeder = fixture.engine().add_track(0);
    let source = fixture.engine().add_track(3);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("routed-sidechain-pulses");
    write_pulse_wav(
        &pulses,
        rate,
        8192,
        &[(2048, 4096, 0.9), (6144, 8192, 0.9)],
    );
    assert!(fixture.engine().add_region(feeder, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("routed-sidechain-program");
    write_pulse_wav(&program, rate, 8192, &[(0, 8192, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(
        fixture.engine().set_send_route(feeder, source, 1.0, true, true),
        "pre-fader send into the bus source"
    );
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 1, true));
    assert!(fixture.engine().has_sidechain_link(source, target, 0));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    let mut envelope = Vec::with_capacity(8192);
    for end in (1024..=8192u64).step_by(1024) {
        if fixture.is_frozen() {
            assert!(unsafe {
                crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target)
            });
        }
        assert!(freeze(fixture.host(), target, end, rate), "freeze to {end}");
        envelope.extend(staged_sidechain_tap(gate, target));
    }
    assert_eq!(envelope.len(), 8192);
    let mean_abs = |window: &[f32]| {
        window.iter().map(|sample| sample.abs()).sum::<f32>() / window.len() as f32
    };
    for chunk in 0..8 {
        let window = &envelope[chunk * 1024..(chunk + 1) * 1024];
        if (2..4).contains(&chunk) || (6..8).contains(&chunk) {
            assert!(
                mean_abs(window) > 0.5,
                "routed pulse chunk {chunk} must stage the send into S, got {}",
                mean_abs(window)
            );
        } else {
            assert_eq!(
                mean_abs(window),
                0.0,
                "silent chunk {chunk} must stage silence (S has no own signal)"
            );
        }
    }

    // The routed envelope ducks a constant program at the delivery seam,
    // following the feeder's pulses window by window.
    let rms = |window: &[f32]| {
        (window.iter().map(|sample| sample * sample).sum::<f32>() / window.len() as f32).sqrt()
    };
    let mut ducked = vec![0.5f32; 8192];
    let mut ducked_right = vec![0.5f32; 8192];
    let mut compressor =
        crate::sidechain_compressor::SidechainCompressorEngine::new(f64::from(rate));
    compressor.set_params(0.1, 10.0, 0.1, 20.0);
    compressor.process(&mut ducked, &mut ducked_right, Some((&envelope, &envelope)));
    assert!(
        rms(&ducked[3072..4096]) < rms(&ducked[1024..2048]) * 0.6,
        "routed pulses must duck inside their windows: pulse {} vs silent {}",
        rms(&ducked[3072..4096]),
        rms(&ducked[1024..2048])
    );

    // Unrouted source unchanged: disabling the send leaves S silent, so
    // the staged tap is silence even where A pulses.
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target)
    });
    assert!(fixture.engine().set_send_route(feeder, source, 0.0, true, false));
    assert!(freeze(fixture.host(), target, 4096, rate));
    let unrouted = staged_sidechain_tap(gate, target);
    assert!(
        unrouted.iter().all(|sample| *sample == 0.0),
        "without the send the source stages its own silence"
    );
}

#[test]
fn freezing_a_send_fed_sidechain_source_applies_the_live_send_pdc_delay() {
    // Feeder -(pre-fader send, live PDC delay D)-> S(bus, silent own signal)
    // -(detector)-> T. Live, the send tap reaches S delayed by D, so the
    // staged detector envelope must lag the feeder's pulses by exactly D.
    // The freeze-local kernel seeded from the live link reproduces that
    // shift against a zero-delay control freeze, and the live kernel state
    // stays byte-identical across both freezes (freeze never advances it).
    let mut fixture = TrackFreezeEngine::new();
    let feeder = fixture.engine().add_track(0);
    let source = fixture.engine().add_track(3);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("pdc-send-pulses");
    write_pulse_wav(&pulses, rate, 8192, &[(2048, 4096, 0.9)]);
    assert!(fixture.engine().add_region(feeder, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("pdc-send-program");
    write_pulse_wav(&program, rate, 8192, &[(0, 8192, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(
        fixture.engine().set_send_route(feeder, source, 1.0, true, true),
        "pre-fader send into the bus source"
    );
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 1, true));
    assert!(fixture.engine().has_sidechain_link(source, target, 0));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    let routing = fixture.engine().get_core().handle(crate::engine_session::H_ROUTING);
    const DELAY: usize = 300;
    assert!(unsafe {
        crate::routing_engine_core::hirari_routing_engine_set_send_pdc(
            routing,
            feeder,
            source,
            DELAY as u32,
        )
    });
    let live_before = unsafe {
        crate::routing_engine_core::hirari_routing_engine_send_pdc_snapshot(
            routing, feeder, source,
        )
    }
    .expect("live send kernel slot");
    assert_eq!(live_before.requested, DELAY as u32);

    let collect_envelope = |fixture: &TrackFreezeEngine| -> Vec<f32> {
        let mut envelope = Vec::with_capacity(8192);
        for end in (1024..=8192u64).step_by(1024) {
            if fixture.is_frozen() {
                assert!(unsafe {
                    crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target)
                });
            }
            assert!(freeze(fixture.host(), target, end, rate), "freeze to {end}");
            envelope.extend(staged_sidechain_tap(gate, target));
        }
        assert_eq!(envelope.len(), 8192);
        envelope
    };

    let delayed = collect_envelope(&fixture);
    let live_after = unsafe {
        crate::routing_engine_core::hirari_routing_engine_send_pdc_snapshot(
            routing, feeder, source,
        )
    }
    .expect("live send kernel slot");
    assert_eq!(
        live_before, live_after,
        "freeze must not advance or mutate the live send-PDC history"
    );

    // Zero-delay control: same graph, PDC request zeroed (slot retained).
    assert!(unsafe {
        crate::routing_engine_core::hirari_routing_engine_set_send_pdc(
            routing, feeder, source, 0,
        )
    });
    let control = collect_envelope(&fixture);

    // The delayed envelope is the control envelope shifted by exactly D:
    // silence through the pulse start plus D, then sample-equal content.
    assert!(
        delayed[..2048 + DELAY].iter().all(|sample| *sample == 0.0),
        "no staged signal may arrive before the compensated delay"
    );
    assert!(
        control[..2048].iter().all(|sample| *sample == 0.0),
        "control stages the pulse at its undelayed position"
    );
    for t in DELAY..8192 {
        assert!(
            (delayed[t] - control[t - DELAY]).abs() <= 1.0e-6,
            "envelope at {t} must equal the control shifted by {DELAY}: {} vs {}",
            delayed[t],
            control[t - DELAY]
        );
    }
    let mean_abs = |window: &[f32]| {
        window.iter().map(|sample| sample.abs()).sum::<f32>() / window.len() as f32
    };
    assert!(
        mean_abs(&delayed[2048 + DELAY..4096 + DELAY]) > 0.5,
        "the compensated pulse must stage inside its shifted window"
    );
}

#[test]
fn freezing_a_sidechain_source_fed_by_a_route_stages_the_routed_content() {
    // A -(normal route)-> S(silent own signal) -(detector)-> T: the route
    // contribution (A's post-fader work at the route gain) is accumulated
    // into S's work buffer before S processes, so S's published tap
    // carries A's constant pulse.
    let mut fixture = TrackFreezeEngine::new();
    let feeder = fixture.engine().add_track(0);
    let source = fixture.engine().add_track(0);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("route-fed-pulses");
    write_pulse_wav(&pulses, rate, 4096, &[(0, 4096, 0.9)]);
    assert!(fixture.engine().add_region(feeder, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("route-fed-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(
        fixture.engine().set_route_gain(feeder, source, 1.0, true),
        "normal route into the source"
    );
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 2, true));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    assert!(freeze(fixture.host(), target, 4096, rate));
    let tap = staged_sidechain_tap(gate, target);
    let mean_abs = tap.iter().map(|sample| sample.abs()).sum::<f32>() / tap.len() as f32;
    // Post-fader work tap: the feeder's strip shapes the 0.9 pulse, so
    // assert a clearly staged signal (silence would be exactly 0).
    assert!(
        mean_abs > 0.35,
        "the routed source tap must carry the feeder pulse, got {mean_abs}"
    );
}

#[test]
fn freezing_a_sidechain_source_fed_through_a_contributor_stages_both_levels() {
    // A -(pre-fader send)-> M(bus, silent) -(normal route)-> S(bus, silent)
    // -(detector)-> T. The routed closure is transitive: M is a routed
    // contributor of the detector source S, and A is a routed contributor
    // of M, so the staged walk must render A, then M, then S in one
    // sub-chunk cadence and S's published tap must carry A's pulse even
    // though neither M nor S contributes any signal of its own. This also
    // exercises the route-into-bus fanout (M's post-fader work summed at
    // the route gain into S's pre-FX stage, read over S's work buffer at
    // its step) on top of the send-into-bus accumulation at M.
    let mut fixture = TrackFreezeEngine::new();
    let feeder = fixture.engine().add_track(0);
    let middle = fixture.engine().add_track(3);
    let source = fixture.engine().add_track(3);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("two-level-fed-pulses");
    write_pulse_wav(&pulses, rate, 4096, &[(0, 4096, 0.9)]);
    assert!(fixture.engine().add_region(feeder, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("two-level-fed-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(
        fixture.engine().set_send_route(feeder, middle, 1.0, true, true),
        "pre-fader send into the middle bus"
    );
    assert!(
        fixture.engine().set_route_gain(middle, source, 1.0, true),
        "normal route from the middle bus into the source bus"
    );
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 2, true));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    assert!(freeze(fixture.host(), target, 4096, rate));
    let tap = staged_sidechain_tap(gate, target);
    let mean_abs = tap.iter().map(|sample| sample.abs()).sum::<f32>() / tap.len() as f32;
    // Both bus stages pass the pulse through their (unity, no-insert)
    // chains, so assert a clearly staged signal at the second level:
    // breaking either accumulation level stages silence instead.
    assert!(
        mean_abs > 0.35,
        "the two-level routed source tap must carry the feeder pulse, got {mean_abs}"
    );
}

#[test]
fn freezing_with_a_routed_cycle_in_the_sidechain_closure_still_completes() {
    // bus_a -> bus_b (send) plus gate-only detector links both ways form
    // a cycle in the combined closure of the detector source bus_b. The
    // staged walk is bounded by its visited set: the freeze must complete
    // (back-edge contributions contribute nothing) rather than hang or
    // drop the target capture.
    let mut fixture = TrackFreezeEngine::new();
    let bus_a = fixture.engine().add_track(3);
    let bus_b = fixture.engine().add_track(3);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let program = fixture.artifact("cycle-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));
    assert!(fixture.engine().set_send_route(bus_a, bus_b, 1.0, true, true));
    assert!(fixture.engine().set_sidechain_link(bus_b, target, 0, 2, true));

    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    // The edit host refuses a second send closing the cycle, so register
    // the back detector links directly in the gate (the stale-tap cycle
    // the 343 staging already had to survive): bus_b reads bus_a and
    // bus_a reads bus_b. The closure BFS is visited-bounded regardless.
    let silent = vec![0.0f32; 128];
    assert!(unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_register_link(
            gate, bus_b, 0, bus_a,
            silent.as_ptr(), silent.as_ptr(), 128, rate, 1, 1.0, 2,
        )
    });
    assert!(unsafe {
        crate::sidechain_manager::hirari_sidechain_engine_register_link(
            gate, bus_a, 0, bus_b,
            silent.as_ptr(), silent.as_ptr(), 128, rate, 1, 1.0, 2,
        )
    });
    assert!(
        freeze(fixture.host(), target, 4096, rate),
        "a routed cycle must not hang the freeze"
    );
    // The target capture is its own program, unaffected by the cycle.
    let peak = (0..4096_u32)
        .map(|i| fixture.current_sample(0, i).abs())
        .fold(0.0f32, f32::max);
    assert!((0.49..=0.51).contains(&peak), "target program peak {peak}");
    // The detector tap was still published for the final chunk.
    let tap = staged_sidechain_tap(gate, target);
    assert_eq!(tap.len(), 1024);
}

#[test]
fn freeze_without_a_sidechain_link_captures_the_target_unchanged() {
    let mut fixture = TrackFreezeEngine::new();
    let source = fixture.engine().add_track(0);
    fixture.track = fixture.engine().add_track(0);
    let target = fixture.track;
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let pulses = fixture.artifact("plain-pulses");
    write_pulse_wav(&pulses, rate, 4096, &[(0, 4096, 0.9)]);
    assert!(fixture.engine().add_region(source, pulses.to_str().unwrap(), 0.0));
    let program = fixture.artifact("plain-program");
    write_pulse_wav(&program, rate, 4096, &[(0, 4096, 0.5)]);
    assert!(fixture.engine().add_region(target, program.to_str().unwrap(), 0.0));

    assert!(freeze(fixture.host(), target, 4096, rate));
    let without_link: Vec<f32> = (0..4096_u32).map(|i| fixture.current_sample(0, i)).collect();
    let gate = fixture.engine().get_core().handle(crate::engine_session::H_SIDECHAIN_ENGINE);
    let mut left = [0.0f32; 16];
    let mut right = [0.0f32; 16];
    let mut metadata = [0u64; 6];
    assert_eq!(
        unsafe {
            crate::sidechain_manager::hirari_sidechain_engine_copy_link(
                gate, target, 0,
                left.as_mut_ptr(), right.as_mut_ptr(), 16, metadata.as_mut_ptr(),
            )
        },
        0,
        "no link means no staged tap"
    );

    assert!(unsafe { crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), target) });
    // With the link staged, the target capture is byte-identical: staging
    // publishes detector taps, it never alters the target's own signal.
    assert!(fixture.engine().set_sidechain_link(source, target, 0, 2, true));
    assert!(freeze(fixture.host(), target, 4096, rate));
    let with_link: Vec<f32> = (0..4096_u32).map(|i| fixture.current_sample(0, i)).collect();
    assert_eq!(without_link, with_link);
    let tap = staged_sidechain_tap(gate, target);
    let mean_abs = tap.iter().map(|sample| sample.abs()).sum::<f32>() / tap.len() as f32;
    // PostFader tap: the strip gain shapes the 0.9 pulse, so assert a
    // clearly staged signal rather than the raw region amplitude.
    assert!(mean_abs > 0.25, "the linked freeze staged the source tap (mean {mean_abs})");
}

#[test]
fn midi_edits_undo_and_redo_invalidate_only_the_changed_track_freeze() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let first = core.add_midi_track();
    let second = core.add_midi_track();
    assert_ne!(first, second);
    let rate = core.get_sample_rate() as u32;
    let engine = core.engine_opt().unwrap();
    core.set_midi_note(first, 60, 100, 0, 2048);
    core.set_midi_note(second, 67, 100, 0, 2048);
    assert!(engine.freeze_track(first, 4096, rate));
    assert!(engine.freeze_track(second, 4096, rate));

    core.set_midi_note(first, 60, 100, 0, 2048);
    assert!(engine.is_track_frozen(first), "an unchanged note keeps the cache");
    core.set_midi_note(first, 60, 90, 0, 2048);
    assert!(!engine.is_track_frozen(first));
    assert!(engine.is_track_frozen(second));

    assert!(engine.freeze_track(first, 4096, rate));
    core.undo();
    assert!(!engine.is_track_frozen(first));
    assert!(engine.is_track_frozen(second));

    assert!(engine.freeze_track(first, 4096, rate));
    core.redo();
    assert!(!engine.is_track_frozen(first));
    assert!(engine.is_track_frozen(second));
}

#[test]
fn unfreezing_during_playback_chases_only_the_released_track() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let thawed = core.add_midi_track();
    let continuous = core.add_midi_track();
    let rate = core.get_sample_rate();
    let driver = core.engine_opt().unwrap();
    let engine = driver.get_core();
    for id in [thawed, continuous] {
        core.set_midi_note(id, 69, 100, 0, rate as u64);
    }
    assert!(driver.freeze_track(thawed, rate as u64, rate as u32));

    let runtime = |track| {
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        crate::track_runtime::runtime(session.runtime()).unwrap()
    };
    let live = runtime(thawed);
    let uninterrupted = runtime(continuous);
    const FRAMES: usize = 512;
    let run_block = || {
        let mut left = [0.0; FRAMES];
        let mut right = [0.0; FRAMES];
        let mut buffers = [left.as_mut_ptr(), right.as_mut_ptr()];
        unsafe { engine.process_block_direct(buffers.as_mut_ptr(), 2, FRAMES as u32) };
    };
    unsafe { crate::engine_block_host::hirari_engine_block_set_playing(engine.block(), 1) };
    run_block();
    run_block();
    let tap = uninterrupted.work(FRAMES as u32).unwrap();
    let (penultimate, last) = unsafe { (*tap.left.add(FRAMES - 2), *tap.left.add(FRAMES - 1)) };
    let expected_next = 2.0 * (std::f64::consts::TAU * 440.0 / rate).cos() * f64::from(last)
        - f64::from(penultimate);

    assert!(core.unfreeze_track(thawed));
    run_block();
    let tap = live.work(FRAMES as u32).unwrap();
    assert!(unsafe { std::slice::from_raw_parts(tap.left, FRAMES) }
        .iter().any(|sample| sample.abs() > 0.01));
    let next = unsafe { *uninterrupted.work(FRAMES as u32).unwrap().left };
    assert!((f64::from(next) - expected_next).abs() < 1e-5,
        "the other instrument's sustained note must keep its phase");
    assert_eq!(core.get_playhead(), (3 * FRAMES) as u64);
    assert!(core.try_set_playing(false));
}

#[test]
fn a_disk_freeze_writes_an_artifact_and_restore_reads_that_artifact_back() {
    let fixture = TrackFreezeEngine::new();
    let host = fixture.host();
    let artifact = fixture.artifact("freeze");
    let path = artifact.to_string_lossy().into_owned();
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_freeze_to_file(
            host,
            fixture.track,
            path.as_ptr().cast::<u8>(),
            path.len(),
            2_048,
            48_000,
        )
    });
    let written = std::fs::read(&artifact).expect("the freeze writes its artifact");
    assert_eq!(&written[0..4], b"RIFF");
    assert_eq!(&written[8..12], b"WAVE");
    // Two float32 channels of the rendered length, plus the WAV header.
    assert!(written.len() >= 44 + 2_048 * 2 * std::mem::size_of::<f32>());
    assert_eq!(fixture.cache_path(), path.as_bytes());
    assert!(fixture.is_frozen());

    // Restoring re-publishes the bytes from disk rather than re-rendering, so
    // the recorded path survives and the same length is visible to the callback.
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_restore_freeze(
            host,
            fixture.track,
            path.as_ptr().cast::<u8>(),
            path.len(),
            2_048,
            48_000,
        )
    });
    assert!(fixture.is_frozen());
    assert_eq!(fixture.total_samples(), 2_048);
    assert_eq!(fixture.cache_path(), path.as_bytes());

    // A reader-only artifact at the wrong rate is refused and leaves the
    // previous freeze untouched.
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_restore_freeze(
            host,
            fixture.track,
            path.as_ptr().cast::<u8>(),
            path.len(),
            2_048,
            44_100,
        )
    });
    assert_eq!(fixture.sample_rate(), 48_000);
}

#[test]
fn a_failed_disk_freeze_leaves_no_orphan_artifact() {
    let fixture = TrackFreezeEngine::new();
    // A path in a directory that does not exist cannot be written, so the
    // render is abandoned before publication.
    let missing = fixture.dir.join("absent").join("take.wav");
    let path = missing.to_string_lossy().into_owned();
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_freeze_to_file(
            fixture.host(),
            fixture.track,
            path.as_ptr().cast::<u8>(),
            path.len(),
            2_048,
            48_000,
        )
    });
    assert!(!fixture.is_frozen());
    assert!(!missing.exists());
    assert_eq!(fixture.retained(), 0);
}

#[test]
fn checked_is_frozen_distinguishes_missing_session_from_unfrozen() {
    // Round-35 P3: the checked probe returns None when the track
    // session cannot be opened (unknown track), Some(false) for a
    // real unfrozen track — the sync classifier's no-evidence case
    // must be reachable, unlike the collapsing bool FFI.
    // (No outer native_engine_test_guard: the fixture takes and holds
    // it — taking it here too would self-deadlock.)
    let fixture = TrackFreezeEngine::new();
    let host = fixture.host();
    assert_eq!(
        unsafe { crate::track_freeze_host::hirari_track_is_frozen_checked(host, fixture.track) },
        Some(false),
        "a real unfrozen track probes Some(false)"
    );
    assert_eq!(
        unsafe { crate::track_freeze_host::hirari_track_is_frozen_checked(host, 999_999) },
        None,
        "an unknown track has no session to probe: None, not a false verdict"
    );
    // The bool FFI keeps its historical collapse for external callers.
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_is_frozen(host, 999_999)
    });
}

#[test]
fn cancel_during_freeze_write_preserves_preexisting_artifact() {
    // Host-level companion to the worker mid-write cancel test: the
    // artifact path is pre-populated with a complete earlier file, and
    // the cancel lands inside the write loop (progress >= 86 is only
    // reachable there — the offline render publishes at most 85). The
    // streaming writer writes a temp sibling and renames over the
    // artifact only on completion, so a mid-write cancel never
    // replaced the pre-existing file — the `!streamed` branch must
    // leave it byte-identical (an existing snapshot may reference it)
    // while the writer's own temp/lock cleanup still runs. Only a
    // file THIS stream created (post-rename sync failure) is removed;
    // that case is covered by the worker test's unique-directory
    // cleanup assertion.
    let fixture = TrackFreezeEngine::new();
    let rate = fixture.engine().get_sample_rate() as u32;
    assert!(rate > 0);
    let source = fixture.artifact("write-cancel-take");
    write_test_tone_wav(&source, rate, rate * 20);
    assert!(fixture.engine().add_region(fixture.track, source.to_str().unwrap(), 0.0));
    let artifact_dir = fixture.dir.join("render-cancelled-write");
    std::fs::create_dir_all(&artifact_dir).unwrap();
    let artifact = artifact_dir.join("Freeze.wav");
    std::fs::write(&artifact, b"partial").unwrap();
    let artifact_path = artifact.to_string_lossy().into_owned();

    let progress = std::sync::Arc::new(crate::track_freeze_host::FreezeProgress::default());
    let thread_progress = progress.clone();
    let host = fixture.host() as usize;
    let track = fixture.track;
    let freeze_thread = std::thread::spawn(move || unsafe {
        crate::track_freeze_host::freeze_project_end_to_file(
            host as *mut std::ffi::c_void,
            track,
            rate,
            0,
            &artifact_path,
            false,
            Some(&thread_progress),
        )
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while progress.percent() < 86 {
        assert!(
            std::time::Instant::now() < deadline,
            "freeze never reached its write phase"
        );
        std::thread::yield_now();
    }
    assert!(progress.cancel());
    assert!(!freeze_thread.join().unwrap(), "a mid-write cancel must fail the freeze");
    assert!(!fixture.is_frozen());
    assert_eq!(
        std::fs::read(&artifact).expect("pre-existing artifact must survive"),
        b"partial",
        "a cancelled stream never renamed over the pre-existing artifact"
    );
    assert_eq!(
        std::fs::read_dir(&artifact_dir).unwrap().count(),
        1,
        "no stream temp or lock file may remain beside the preserved artifact"
    );
    // With the preserved file removed by its owner, the worker's
    // non-recursive `remove_dir` cleanup succeeds on the empty
    // directory — no writer debris strands it.
    std::fs::remove_file(&artifact).unwrap();
    std::fs::remove_dir(&artifact_dir).unwrap();

    // A retry to the same artifact succeeds clean.
    std::fs::create_dir_all(&artifact_dir).unwrap();
    let retry_path = artifact.to_string_lossy().into_owned();
    assert!(unsafe {
        crate::track_freeze_host::freeze_project_end_to_file(
            fixture.host(),
            fixture.track,
            rate,
            0,
            &retry_path,
            false,
            None,
        )
    });
    assert!(fixture.is_frozen());
    let written = std::fs::read(&artifact).expect("retry freeze writes its artifact");
    assert_eq!(&written[0..4], b"RIFF");
}

#[test]
fn the_cache_path_records_only_for_a_live_freeze() {
    let fixture = TrackFreezeEngine::new();
    let host = fixture.host();
    let path = b"cache/take.wav";
    // Nothing is published yet, so there is nothing to annotate.
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_set_freeze_cache_path(
            host,
            fixture.track,
            path.as_ptr(),
            path.len(),
        )
    });
    assert!(freeze(host, fixture.track, 512, 48_000));
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_set_freeze_cache_path(
            host,
            fixture.track,
            path.as_ptr(),
            path.len(),
        )
    });
    assert_eq!(fixture.cache_path(), path.to_vec());
    assert!(!unsafe {
        crate::track_freeze_host::hirari_track_set_freeze_cache_path(host, fixture.track, path.as_ptr(), 0)
    });
    assert_eq!(fixture.cache_path(), path.to_vec());
}

#[test]
fn repeated_freezes_retire_down_to_the_current_render() {
    let fixture = TrackFreezeEngine::new();
    let host = fixture.host();
    for total in [512_u64, 1_024, 2_048] {
        assert!(freeze(host, fixture.track, total, 48_000));
        assert_eq!(fixture.total_samples(), total);
        assert_eq!(fixture.retained(), 1);
    }
    assert!(fixture.is_frozen());
}

#[test]
fn the_audio_block_copies_the_published_snapshot() {
    // The contract the realtime path depends on: a snapshot published off the
    // audio thread is what `Track::process` copies, bypassing the live
    // region/effect graph entirely.
    let fixture = TrackFreezeEngine::new();
    // A session holds the engine's tracks lock, and every freeze entry below
    // takes its own, so only the handles are carried out of this scope.
    let (frozen, runtime) = {
        let session = fixture.session();
        (session.frozen(), session.runtime())
    };
    let rendered = storage(2, 8);
    for index in 0..8_u32 {
        unsafe {
            *crate::audio_buffer_ops::hirari_audio_buffer_storage_write_pointer(rendered, 0)
                .add(index as usize) = index as f32 + 1.0;
            *crate::audio_buffer_ops::hirari_audio_buffer_storage_write_pointer(rendered, 1)
                .add(index as usize) = 100.0 + index as f32;
        }
    }
    assert!(unsafe {
        crate::track_frozen_store::hirari_track_frozen_store_publish(
            frozen,
            rendered,
            2,
            8,
            8,
            48_000,
            11,
            13,
            std::ptr::null(),
            0,
        )
    });
    assert!(fixture.is_frozen());

    let block = storage(2, 8);
    unsafe {
        crate::audio_buffer_ops::hirari_audio_buffer_storage_clear(block, 0, 8);
        crate::track_runtime::hirari_track_process_block(runtime, block, 8, 0, 1);
    }
    let read = |channel: u32, index: u32| -> f32 {
        unsafe {
            *crate::audio_buffer_ops::hirari_audio_buffer_storage_read_pointer(block, channel, 0)
                .add(index as usize)
        }
    };
    assert_eq!(read(0, 0), 1.0);
    assert_eq!(read(0, 7), 8.0);
    assert_eq!(read(1, 0), 100.0);
    assert_eq!(read(1, 7), 107.0);
    // Playback past the snapshot is silent rather than a wrap-around read.
    unsafe {
        crate::track_runtime::hirari_track_process_block(runtime, block, 8, 8_000, 1);
    }
    assert_eq!(read(0, 0), 0.0);
    assert_eq!(read(1, 7), 0.0);

    unsafe {
        crate::audio_buffer_ops::hirari_audio_buffer_storage_destroy(block);
        crate::track_frozen_store::hirari_track_frozen_store_clear(frozen);
        assert!(!fixture.is_frozen());
        assert_eq!(
            crate::track_frozen_store::hirari_track_frozen_store_retained_count(frozen),
            1
        );
        crate::track_frozen_store::hirari_track_frozen_store_retire(frozen);
    }
    assert_eq!(
        unsafe { crate::track_frozen_store::hirari_track_frozen_store_retained_count(frozen) },
        0
    );
}

#[test]
fn freeze_tail_parameter_controls_snapshot_length() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    core.set_midi_note(track, 69, 100, 0, 44_100);
    let parent =
        std::env::temp_dir().join(format!("hirari-freeze-tail-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    let engine = core.engine_opt().unwrap().get_core();
    let frozen_frames = |track: u32| {
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        unsafe {
            crate::track_frozen_store::hirari_track_frozen_store_total_samples(session.frozen())
        }
    };
    let freeze_and_poll = |tail_seconds: u64| {
        core.start_track_freeze(track, Some(project.clone()), tail_seconds, false)
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some(result) = core.poll_track_freeze() {
                result.unwrap();
                break;
            }
            assert!(std::time::Instant::now() < deadline, "freeze worker did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        frozen_frames(track)
    };

    // Zero tail: the snapshot ends exactly at the note/project end.
    assert_eq!(freeze_and_poll(0), 44_100);
    assert!(core.unfreeze_track(track));
    // A 3s tail extends the snapshot by exactly 3 seconds of frames.
    let rate = core.get_sample_rate() as u64;
    assert!(rate > 0);
    assert_eq!(freeze_and_poll(3), 44_100 + 3 * rate);
    assert!(core.unfreeze_track(track));
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn range_freeze_pads_silence_before_start_and_ends_at_end_plus_tail() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new_offline().unwrap();
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    // The note covers [0, 44100): a full freeze would carry its audio
    // through the first half, so silence there proves the range gate.
    core.set_midi_note(track, 69, 100, 0, 44_100);
    let parent =
        std::env::temp_dir().join(format!("hirari-freeze-range-{}", std::process::id()));
    std::fs::create_dir_all(&parent).unwrap();
    let project = parent.join("Session.hirari").to_string_lossy().into_owned();
    let engine = core.engine_opt().unwrap().get_core();
    let snapshot_left = || {
        let session = crate::track_session::TrackSession::open(engine.host(), track).unwrap();
        unsafe {
            let store = session.frozen();
            let audio = crate::track_frozen_store::hirari_track_frozen_store_current(store);
            assert!(!audio.is_null());
            let frames =
                crate::track_frozen_store::hirari_track_frozen_store_total_samples(store)
                    as usize;
            let left =
                crate::audio_buffer_ops::hirari_audio_buffer_storage_read_pointer(audio, 0, 0);
            std::slice::from_raw_parts(left, frames).to_vec()
        }
    };
    let freeze_range_and_poll = |start: u64, end: u64, tail_seconds: u64| {
        core.start_track_freeze_range(
            track,
            Some(project.clone()),
            start,
            end,
            tail_seconds,
            false,
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some(result) = core.poll_track_freeze() {
                result.unwrap();
                break;
            }
            assert!(std::time::Instant::now() < deadline, "freeze worker did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        snapshot_left()
    };

    // Empty/inverted ranges are refused before any worker is parked.
    assert!(core
        .start_track_freeze_range(track, Some(project.clone()), 44_100, 44_100, 0, false)
        .is_err());
    assert!(core
        .start_track_freeze_range(track, Some(project.clone()), 44_100, 1, 0, false)
        .is_err());
    assert_eq!(core.track_freeze_progress(), None);

    // Zero tail: snapshot length is exactly the range end; the first half
    // (inside the note, but before the range) is gated silence, the range
    // itself carries the note.
    let frozen = freeze_range_and_poll(22_050, 44_100, 0);
    assert_eq!(frozen.len(), 44_100);
    assert!(
        frozen[..22_050].iter().all(|sample| *sample == 0.0),
        "samples before the range start must be silent"
    );
    assert!(
        frozen[22_050..].iter().any(|sample| sample.abs() > 0.001),
        "the range must contain the note audio"
    );
    assert!(core.unfreeze_track(track));

    // A 1 s tail extends the padded snapshot past the range end only.
    let rate = core.get_sample_rate() as u64;
    assert!(rate > 0);
    let tailed = freeze_range_and_poll(22_050, 44_100, 1);
    assert_eq!(tailed.len() as u64, 44_100 + rate);
    assert!(tailed[..22_050].iter().all(|sample| *sample == 0.0));
    assert!(core.unfreeze_track(track));
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn wet_freeze_bakes_the_strip_and_playback_does_not_reapply_it() {
    // Freeze DRY is the historical pre-strip capture (live strip applies
    // on playback); freeze WET captures post-strip and playback skips
    // the strip. See `track_freeze_host` for the exact tap points.
    let fixture = TrackFreezeEngine::new();
    // Finalize applies the process-global VCA manager keyed by track id,
    // and earlier tests leave assignments behind for reused ids. Clear
    // it so the baked ratio below is exactly the strip's; the fixture
    // holds the engine guard, so no guarded test can interleave.
    crate::realtime_vca_manager::hirari_vca_clear();
    let source = fixture.artifact("wet-take");
    write_test_tone_wav(&source, 48_000, 4_800);
    assert!(fixture
        .engine()
        .add_region(fixture.track, source.to_str().unwrap(), 0.0));
    let (runtime, strip) = {
        let session = fixture.session();
        (
            crate::track_runtime::runtime(session.runtime()).unwrap(),
            session.strip(),
        )
    };
    let is_wet = || unsafe {
        crate::track_frozen_store::hirari_track_frozen_store_is_wet(fixture.frozen())
    };
    let snapshot_peak = |range: std::ops::Range<u32>| {
        range.fold(0.0f32, |peak, index| {
            peak.max(fixture.current_sample(0, index).abs())
                .max(fixture.current_sample(1, index).abs())
        })
    };
    let freeze_to_file = |name: &str, wet: bool| {
        let artifact = fixture.artifact(name);
        let path = artifact.to_string_lossy().into_owned();
        assert!(unsafe {
            crate::track_freeze_host::freeze_project_end_to_file(
                fixture.host(),
                fixture.track,
                48_000,
                0,
                &path,
                wet,
                None,
            )
        });
        artifact
    };

    // Dry baseline at unity: pre-strip capture, unmarked store, and an
    // artifact of exactly the writer's historical bytes.
    assert!(fixture.engine().set_track_volume(fixture.track, 1.0));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    let dry_artifact = freeze_to_file("wet-dry", false);
    assert!(fixture.is_frozen());
    assert!(!is_wet(), "dry snapshot must not be marked wet");
    // The region end is measured at the engine rate (44.1 kHz here), so
    // the snapshot length is whatever the dry project-end freeze chose;
    // the wet freeze must choose exactly the same length.
    let total = fixture.total_samples();
    assert!(total > 384, "snapshot must cover the playback segment");
    let dry_peak = snapshot_peak(0..total as u32);
    assert!(dry_peak > 0.01, "dry capture must be audible (peak {dry_peak})");
    assert!(!crate::track_freeze_host::freeze_artifact_is_wet(
        dry_artifact.to_string_lossy().as_bytes()
    ));
    let dry_bytes = std::fs::read(&dry_artifact).unwrap();
    assert!(unsafe { crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), fixture.track) });

    // Wet capture at fader 0.25: the strip (0.25 gain, constant-power
    // centre pan sqrt(2)/2 per channel, unity EQ) is baked in, so the
    // snapshot peak drops by exactly that factor versus the dry unity
    // capture. Length is unchanged; the artifact gains only the wet
    // marker chunk.
    assert!(fixture.engine().set_track_volume(fixture.track, 0.25));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    let wet_artifact = freeze_to_file("wet-wet", true);
    assert!(fixture.is_frozen());
    assert!(is_wet(), "wet snapshot must be marked wet in the store");
    assert_eq!(fixture.total_samples(), total);
    let wet_peak = snapshot_peak(0..total as u32);
    let expected = dry_peak * 0.25 * std::f32::consts::SQRT_2 / 2.0;
    assert!(
        (wet_peak / expected - 1.0).abs() < 0.05,
        "wet peak {wet_peak} must be the dry peak with the 0.25 strip baked in (expected ~{expected})"
    );
    assert!(crate::track_freeze_host::freeze_artifact_is_wet(
        wet_artifact.to_string_lossy().as_bytes()
    ));
    let wet_bytes = std::fs::read(&wet_artifact).unwrap();
    assert_eq!(
        wet_bytes.len(),
        dry_bytes.len() + 10,
        "wet artifact is the dry artifact plus the 10-byte marker chunk"
    );

    // Playback with the fader restored to unity must NOT re-apply the
    // strip: the work buffer carries the baked snapshot segment exactly,
    // and the send taps carry the same baked segment (not stale audio,
    // not a re-stripped copy). A re-applied centre pan alone would scale
    // the segment peak by sqrt(2)/2.
    assert!(fixture.engine().set_track_volume(fixture.track, 1.0));
    unsafe { crate::channel_strip::hirari_channel_strip_reset(strip) };
    let segment_peak = snapshot_peak(256..384);
    let tap_peak = |tap: crate::track_runtime::Tap| {
        let left = unsafe { std::slice::from_raw_parts(tap.left, 128) };
        let right = unsafe { std::slice::from_raw_parts(tap.right, 128) };
        left.iter()
            .chain(right.iter())
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
    };
    runtime.stage(128, 120.0, true);
    let routed = [0.05; 128];
    assert!(runtime.add_input(routed.as_ptr(), routed.as_ptr(), 128));
    runtime.process_accumulated(128, 256, false);
    let work_peak = tap_peak(runtime.work(128).unwrap());
    assert!(
        (work_peak - segment_peak).abs() < 1e-6,
        "wet playback must replay the baked segment verbatim (work {work_peak} vs snapshot {segment_peak})"
    );
    assert!((tap_peak(runtime.send_post(128).unwrap()) - segment_peak).abs() < 1e-6);
    assert!((tap_peak(runtime.send_pre(128).unwrap()) - segment_peak).abs() < 1e-6);

    // The marker survives the disk round trip the project load uses:
    // restoring the wet artifact republishes it as wet with identical
    // audio.
    assert!(unsafe { crate::track_freeze_host::hirari_track_unfreeze(fixture.host(), fixture.track) });
    assert!(!is_wet());
    let wet_path = wet_artifact.to_string_lossy().into_owned();
    assert!(unsafe {
        crate::track_freeze_host::hirari_track_restore_freeze(
            fixture.host(),
            fixture.track,
            wet_path.as_ptr(),
            wet_path.len(),
            total,
            48_000,
        )
    });
    assert!(is_wet(), "restored wet artifact must republish as wet");
    assert_eq!(fixture.total_samples(), total);
    assert_eq!(snapshot_peak(0..total as u32), wet_peak);
}
