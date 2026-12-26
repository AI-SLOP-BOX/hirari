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
