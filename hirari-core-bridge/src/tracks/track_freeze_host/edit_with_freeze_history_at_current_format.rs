

/// Record a control-plane freeze edit. Project hydration uses the raw
/// publication calls, so restoring a saved session adds no history.
/// Callers provide the freeze-format exclusion: the background worker
/// holds the format lock, and the synchronous helper try-locks it
/// (reporting `Rejected` when busy) before delegating here.
pub(crate) fn edit_with_freeze_history_at_current_format(
    engine: &crate::HirariUnifiedEngine,
    track_id: u32,
    freezing: bool,
    edit: impl FnOnce() -> bool,
) -> FreezeEditOutcome {
    let snapshot = || {
        let session = TrackSession::open(engine.host(), track_id)?;
        let render = unsafe { capture_history_render(session.frozen()) };
        drop(session);
        Some(render.map(|render| FreezeHistoryState {
            cache_stamp: FreezeCacheStamp::read(&render.path),
            render,
        }))
    };
    let Some(before) = snapshot() else {
        return FreezeEditOutcome::Rejected;
    };
    if !edit() {
        return FreezeEditOutcome::Rejected;
    }
    let Some(after) = snapshot() else {
        // The edit applied (and may have published the freeze), but the
        // post-edit history snapshot could not be captured — the track
        // session vanished between the two snapshots. The post-edit
        // state stands with no undo entry, exactly like the
        // record-failed-and-rollback-failed branch below: reporting
        // Rejected would claim the track is unchanged (and let sync
        // callers bail + remove the render directory) while the freeze
        // actually stands published. Flag it for the UI poll and keep
        // the artifact, mirroring AppliedUnrecorded semantics.
        engine
            .freeze_history_rejected
            .store(true, Ordering::Release);
        log::warn!(
            "Track {track_id} freeze edit applied but its post-edit history snapshot \
             could not be captured; the edit stands without an undo entry"
        );
        return FreezeEditOutcome::AppliedUnrecorded;
    };
    if before.is_none() && after.is_none() {
        return FreezeEditOutcome::Recorded;
    }
    let host = engine.host() as usize;
    let log = crate::log_buffer::hirari_log_buffer_default_state();
    let replay = move |render: Option<&FreezeHistoryState>| {
        // History belongs to this engine. Do not block on the format lock:
        // Undo already holds the MIDI edit gate, which a freeze may need.
        let engine = unsafe { &*(host as *const crate::HirariUnifiedEngine) };
        let restored = engine
            .freeze_format
            .try_lock()
            .is_some_and(|_format| apply_freeze_history(engine, track_id, render));
        if !restored {
            engine
                .freeze_history_rejected
                .store(true, Ordering::Release);
            let message = b"Could not restore track freeze history: device format or freeze cache unavailable";
            unsafe {
                crate::log_buffer::hirari_log_buffer_post(
                    log,
                    1,
                    0x2102,
                    message.as_ptr(),
                    message.len(),
                );
            }
        }
        restored
    };
    let undo_state = engine.handle(crate::engine_session::H_UNDO);
    let undo_render = before.clone();
    if crate::undo_transaction::record_checked_action(
        undo_state,
        if freezing {
            "Freeze Track"
        } else {
            "Unfreeze Track"
        },
        move || replay(undo_render.as_ref()),
        move || replay(after.as_ref()),
    ) {
        return FreezeEditOutcome::Recorded;
    }
    if !apply_freeze_history(engine, track_id, before.as_ref()) {
        engine
            .freeze_history_rejected
            .store(true, Ordering::Release);
        log::warn!(
            "Could not roll back track freeze after history record failed; \
             freeze state may differ from history"
        );
        // The post-edit state stands without an undo entry: callers
        // must not count this track as not frozen.
        return FreezeEditOutcome::AppliedUnrecorded;
    }
    FreezeEditOutcome::Rejected
}

fn set_cache_path_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    path: &[u8],
) -> bool {
    if path.is_empty() {
        return false;
    }
    let Some(_pin) = acquire(ops, host, track_id, false) else {
        return false;
    };
    let Some(session) = TrackSession::open(host, track_id) else {
        return false;
    };
    let recorded =
        unsafe { hirari_track_frozen_store_set_path(session.frozen(), path.as_ptr(), path.len()) };
    if recorded {
        session.mark_layout();
    }
    recorded
}

fn unfreeze_impl(ops: &HirariTrackFreezeHostOps, host: *mut c_void, track_id: u32) -> bool {
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    let Some(session) = TrackSession::open(host, track_id) else {
        return false;
    };
    if !unsafe { hirari_track_frozen_store_is_frozen(session.frozen()) } {
        // A content edit may already have cleared the publication while a
        // callback still owned the old buffer. The pin now makes it safe to
        // collect that buffer too.
        unsafe { hirari_track_frozen_store_retire(session.frozen()) };
        return true;
    }
    unsafe {
        hirari_track_frozen_store_clear(session.frozen());
        hirari_track_frozen_store_retire(session.frozen());
    }
    // The offline freeze render left the live processors at their end state.
    // Flush that tail before the live graph resumes so stale delay/reverb
    // state cannot leak into the unfrozen playback.
    unsafe { hirari_track_runtime_reset_for_offline_render(session.runtime()) };
    let block = crate::engine_session::handle_of_host(host, crate::engine_session::H_ENGINE_BLOCK);
    crate::engine_block_host::request_track_midi_chase(block, session.runtime());
    session.mark_layout();
    true
}

fn is_frozen_impl(ops: &HirariTrackFreezeHostOps, host: *mut c_void, track_id: u32) -> bool {
    is_frozen_impl_checked(ops, host, track_id).unwrap_or(false)
}

/// Evidence-preserving probe (round-35 P3): `None` when the pin or
/// the track session is unavailable, so callers that must distinguish
/// "not frozen" from "could not look" (the sync freeze classifier)
/// never mistake a failed probe for a genuine `false`. The FFI
/// bool above keeps its historical collapse (`None` → `false`).
fn is_frozen_impl_checked(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
) -> Option<bool> {
    let _pin = acquire(ops, host, track_id, false)?;
    let session = TrackSession::open(host, track_id)?;
    Some(unsafe { hirari_track_frozen_store_is_frozen(session.frozen()) })
}

fn path_slice<'a>(path: *const u8, length: usize) -> &'a [u8] {
    if path.is_null() || length == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(path, length) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_freeze(
    host: *mut c_void,
    track_id: u32,
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    match host_ops() {
        Some(ops) => freeze_impl(&ops, host, track_id, total_samples, sample_rate, None),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_freeze_to_project_end(
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
) -> bool {
    match host_ops() {
        Some(ops) => freeze_to_project_end_impl(
            &ops,
            host,
            track_id,
            sample_rate,
            FREEZE_TAIL_SECONDS,
            None,
            false,
            None,
        ),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_freeze_to_file(
    host: *mut c_void,
    track_id: u32,
    path: *const u8,
    path_length: usize,
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    match host_ops() {
        Some(ops) => freeze_to_file_impl(
            &ops,
            host,
            track_id,
            path_slice(path, path_length),
            total_samples,
            sample_rate,
        ),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_restore_freeze(
    host: *mut c_void,
    track_id: u32,
    path: *const u8,
    path_length: usize,
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    match host_ops() {
        Some(ops) => restore_from_file_impl(
            &ops,
            host,
            track_id,
            path_slice(path, path_length),
            total_samples,
            sample_rate,
        ),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_set_freeze_cache_path(
    host: *mut c_void,
    track_id: u32,
    path: *const u8,
    path_length: usize,
) -> bool {
    match host_ops() {
        Some(ops) => set_cache_path_impl(&ops, host, track_id, path_slice(path, path_length)),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_unfreeze(host: *mut c_void, track_id: u32) -> bool {
    match host_ops() {
        Some(ops) => unfreeze_impl(&ops, host, track_id),
        None => false,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_track_is_frozen(host: *mut c_void, track_id: u32) -> bool {
    match host_ops() {
        Some(ops) => is_frozen_impl(&ops, host, track_id),
        None => false,
    }
}

/// Cache-artifact identity for one track: outer `None` = pin/session
/// unavailable (no evidence), inner `None` = no published cache
/// artifact (unfrozen or pathless), `Some(stamp)` = the exact file
/// (device/inode/size/mtime) the frozen snapshot points at. Lets the
/// sync classifier tell a freshly published freeze from a rollback
/// that restored the PREVIOUS artifact (batch 426 degenerate case).
pub(crate) unsafe fn hirari_track_freeze_cache_stamp(
    host: *mut c_void,
    track_id: u32,
) -> Option<Option<FreezeCacheStamp>> {
    let ops = host_ops()?;
    let _pin = acquire(&ops, host, track_id, false)?;
    let session = TrackSession::open(host, track_id)?;
    let render = unsafe { capture_history_render(session.frozen()) };
    Some(
        render
            .as_ref()
            .and_then(|render| FreezeCacheStamp::read(&render.path)),
    )
}

/// Checked internal probe: `None` = pin/session unavailable (see
/// `is_frozen_impl_checked`). Internal Rust callers only.
pub(crate) unsafe fn hirari_track_is_frozen_checked(
    host: *mut c_void,
    track_id: u32,
) -> Option<bool> {
    match host_ops() {
        Some(ops) => is_frozen_impl_checked(&ops, host, track_id),
        None => None,
    }
}

#[cfg(test)]
mod freeze_format_lock_tests {
    use super::lock_freeze_format;

    #[test]
    fn lock_freeze_format_still_excludes_after_holder_panics() {
        let mutex = std::sync::Arc::new(parking_lot::Mutex::new(()));
        let holder = std::sync::Arc::clone(&mutex);
        let thread = std::thread::spawn(move || {
            let _guard = holder.lock();
            panic!("holder panics while holding the freeze format lock");
        });
        assert!(
            thread.join().is_err(),
            "the poisoning thread must have panicked"
        );

        let guard = lock_freeze_format(&mutex);
        assert!(
            mutex.try_lock().is_none(),
            "the recovered guard must still exclude other acquirers"
        );
        drop(guard);
        assert!(
            mutex.try_lock().is_some(),
            "the lock is free once the guard drops"
        );
    }
}

#[cfg(test)]
mod progress_segment_tests {
    use std::sync::atomic::Ordering;

    use super::FreezeProgress;

    #[test]
    fn segment_percent_partitions_the_bar_and_zero_span_is_identity() {
        // Never segmented (legacy single-track jobs): raw passes through.
        assert_eq!(FreezeProgress::segment_percent(0, 0, 0), 0);
        assert_eq!(FreezeProgress::segment_percent(0, 0, 73), 73);
        assert_eq!(FreezeProgress::segment_percent(0, 0, 100), 100);
        // Two segments: first ends at 50, second ends exactly at 100.
        assert_eq!(FreezeProgress::segment_percent(0, 50, 0), 0);
        assert_eq!(FreezeProgress::segment_percent(0, 50, 50), 25);
        assert_eq!(FreezeProgress::segment_percent(0, 50, 100), 50);
        assert_eq!(FreezeProgress::segment_percent(50, 50, 0), 50);
        assert_eq!(FreezeProgress::segment_percent(50, 50, 100), 100);
        // Three segments: 0..=33, 33..=66, 66..=100.
        assert_eq!(FreezeProgress::segment_percent(0, 33, 100), 33);
        assert_eq!(FreezeProgress::segment_percent(33, 33, 100), 66);
        assert_eq!(FreezeProgress::segment_percent(66, 34, 100), 100);
        // Raw percents above 100 saturate inside the segment.
        assert_eq!(FreezeProgress::segment_percent(50, 50, 255), 100);
    }

    #[test]
    fn set_segment_publishes_the_segment_base_and_scales_updates() {
        let progress = FreezeProgress::default();
        progress.set_segment(0, 2);
        assert_eq!(progress.percent(), 0);
        assert!(progress.update(100));
        assert_eq!(progress.percent(), 50);
        // Starting the next segment resets to its base, never backwards
        // past what the finished segment published.
        progress.set_segment(1, 2);
        assert_eq!(progress.percent(), 50);
        assert!(progress.update(50));
        assert_eq!(progress.percent(), 75);
        assert!(progress.update(100));
        assert_eq!(progress.percent(), 100);
        // A single-track job is one full-width segment: identity.
        progress.set_segment(0, 1);
        assert_eq!(progress.percent(), 0);
        assert!(progress.update(42));
        assert_eq!(progress.percent(), 42);
    }

    #[test]
    fn set_segment_rearms_publish_gate_without_resurrecting_cancel() {
        // Segment 1 publishes (RUNNING -> COMMITTING); segment 2 must
        // be able to publish again on the same shared progress.
        let progress = FreezeProgress::default();
        progress.set_segment(0, 2);
        assert!(progress.begin_publish(), "first segment publishes");
        assert!(!progress.begin_publish(), "stage stays COMMITTING");
        progress.set_segment(1, 2);
        assert!(progress.begin_publish(), "second segment publishes again");
        // A cancel between segments is never resurrected by re-arming.
        let cancelled = FreezeProgress::default();
        cancelled.set_segment(0, 2);
        assert!(cancelled.cancel());
        cancelled.set_segment(1, 2);
        assert!(cancelled.cancelled());
        assert!(!cancelled.update(10), "updates refuse after cancel");
        assert!(!cancelled.begin_publish(), "cancelled segment cannot publish");
    }

    #[test]
    fn cancel_during_committing_latches_and_stops_the_next_segment() {
        // Segment 1's publish wins the gate (RUNNING -> COMMITTING);
        // a cancel landing in that window cannot un-win it, so it
        // latches: the in-flight segment still completes, and the
        // latch stops the batch at the next segment boundary.
        let progress = FreezeProgress::default();
        progress.set_segment(0, 2);
        assert!(progress.begin_publish(), "first segment is committing");
        assert!(
            progress.cancel(),
            "cancel during COMMITTING is accepted as a latch"
        );
        assert!(progress.cancelled(), "latched cancel is observable");
        assert!(
            progress.pending_cancel.load(Ordering::Acquire),
            "the latch itself is set"
        );
        // The worker boundary for the next segment: set_segment must
        // not clear the latch or re-arm the publish gate past it.
        progress.set_segment(1, 2);
        assert!(
            progress.pending_cancel.load(Ordering::Acquire),
            "set_segment never clears a latched cancel"
        );
        assert!(progress.cancelled(), "cancel survives the boundary");
        assert!(
            !progress.begin_publish(),
            "the next segment cannot publish after a latched cancel"
        );
        assert!(!progress.update(50), "updates refuse after a latched cancel");
        // Idempotent: a repeated cancel stays accepted and cancelled.
        assert!(progress.cancel());
        assert!(progress.cancelled());
    }

    #[test]
    fn cancel_before_any_segment_is_never_resurrected_by_set_segment() {
        // Cancel requested before the worker's first segment (stage
        // still RUNNING): immediate, latched, and segment setup keeps
        // it cancelled.
        let progress = FreezeProgress::default();
        assert!(progress.cancel());
        progress.set_segment(0, 2);
        assert!(progress.cancelled());
        assert!(!progress.begin_publish());
        assert!(!progress.update(10));
    }
}

#[cfg(test)]
mod freeze_message_tests {
    use super::{
        freeze_applied_unrecorded_message, freeze_batch_failure_message,
        freeze_cancelled_message,
    };

    #[test]
    fn cancel_message_carries_the_frozen_count_for_batches_only() {
        // Single-track jobs keep the historical bare string.
        assert_eq!(freeze_cancelled_message(0, 1), "Track freeze cancelled");
        assert_eq!(
            freeze_cancelled_message(0, 2),
            "Track freeze cancelled (0 of 2 tracks frozen before the \
             cancellation; each frozen track can be unfrozen or undone individually)"
        );
        assert_eq!(
            freeze_cancelled_message(1, 3),
            "Track freeze cancelled (1 of 3 tracks frozen before the \
             cancellation; each frozen track can be unfrozen or undone individually)"
        );
    }

    #[test]
    fn failure_message_names_the_track_and_the_frozen_before_count() {
        assert_eq!(
            freeze_batch_failure_message(7, 0, 1),
            "The engine could not freeze this track"
        );
        assert_eq!(
            freeze_batch_failure_message(7, 1, 3),
            "The engine could not freeze track 7 (1 of 3 tracks frozen before \
             the failure; each frozen track can be unfrozen or undone individually)"
        );
    }

    #[test]
    fn applied_unrecorded_message_counts_the_published_track_as_frozen() {
        // History record and rollback both failed: the track stands
        // frozen, so the count includes it (frozen_before + 1). The
        // batch suffix claims undoability only for the previously
        // frozen (recorded) tracks; track 7 has no undo entry.
        let batch = freeze_applied_unrecorded_message(7, 1, 3);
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
        // First track of a batch unrecorded: no recorded track exists,
        // so nothing may be described as undoable.
        let first = freeze_applied_unrecorded_message(7, 0, 3);
        assert_eq!(
            first,
            "Track 7 was frozen but its freeze history could not be recorded \
             (1 of 3 tracks frozen; it stands frozen without an undo entry \
             (unfreeze it individually))"
        );
        assert!(
            !first.contains("undone"),
            "no recorded track to undo in a first-track failure: {first}"
        );
        // Single-track (the sync diagnostic callers pass 0/1): honest
        // about the missing undo entry, with no undo claim at all.
        let single = freeze_applied_unrecorded_message(7, 0, 1);
        assert_eq!(
            single,
            "Track 7 was frozen but its freeze history could not be recorded; \
             it stands frozen without an undo entry (unfreeze it individually)"
        );
        assert!(
            !single.contains("undone"),
            "single unrecorded freeze must not claim undoability: {single}"
        );
    }
}

#[cfg(test)]
mod range_freeze_tests {
    use super::{apply_silent_before, range_freeze_total};

    #[test]
    fn range_total_is_end_plus_tail_and_rejects_empty_ranges() {
        assert_eq!(range_freeze_total(1_000, 3_000, 0), Some(3_000));
        assert_eq!(range_freeze_total(1_000, 3_000, 48_000), Some(51_000));
        assert_eq!(range_freeze_total(3_000, 3_000, 0), None);
        assert_eq!(range_freeze_total(3_001, 3_000, 0), None);
        assert_eq!(range_freeze_total(0, u64::MAX, 1), None);
        // A zero start is a full freeze: length is just end + tail.
        assert_eq!(range_freeze_total(0, 44_100, 0), Some(44_100));
    }

    #[test]
    fn silent_before_gates_whole_and_straddling_blocks() {
        // Entirely before the range: everything is gated.
        let mut block = [1.0f32; 8];
        apply_silent_before(&mut block, 0, 16);
        assert_eq!(block, [0.0; 8]);
        // Straddling: only samples before the start are gated, the rest
        // (inside the range) keep their captured audio.
        let mut block = [1.0f32; 8];
        apply_silent_before(&mut block, 12, 16);
        assert_eq!(block, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        // At/after the start and for full freezes: untouched.
        let mut block = [1.0f32; 8];
        apply_silent_before(&mut block, 16, 16);
        assert_eq!(block, [1.0; 8]);
        apply_silent_before(&mut block, 0, 0);
        assert_eq!(block, [1.0; 8]);
    }
}

#[cfg(test)]
mod freeze_rate_gate_tests {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{
        freeze_impl, freeze_range_impl, freeze_to_project_end_impl, restore_from_file_impl,
        valid_freeze_sample_rate, HirariTrackFreezeHostOps,
    };

    static ACQUIRE_CALLS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn spy_acquire(
        _host: *mut c_void,
        _track_id: u32,
        _wait: bool,
    ) -> *mut c_void {
        ACQUIRE_CALLS.fetch_add(1, Ordering::AcqRel);
        std::ptr::null_mut()
    }

    unsafe extern "C" fn noop_release(_raw: *mut c_void) {}

    unsafe extern "C" fn spy_block_size(_host: *mut c_void) -> u32 {
        512
    }

    fn spy_ops() -> HirariTrackFreezeHostOps {
        HirariTrackFreezeHostOps {
            acquire: Some(spy_acquire),
            release: Some(noop_release),
            block_size: Some(spy_block_size),
        }
    }

    #[test]
    fn freeze_rates_follow_the_shared_supported_range() {
        for accepted in [8_000u32, 44_100, 48_000, 384_000] {
            assert!(valid_freeze_sample_rate(accepted), "rate {accepted}");
        }
        for rejected in [0u32, 1, 7_999, 384_001, u32::MAX] {
            assert!(!valid_freeze_sample_rate(rejected), "rate {rejected}");
        }
    }

    #[test]
    fn out_of_range_rates_are_refused_before_the_track_is_acquired() {
        // The acquire spy returns null, so every entrance that admits the
        // rate stops at acquisition; the refusal this pins is observable
        // purely as "acquire was (not) reached". Out-of-range rates must
        // be refused before acquisition (no render is ever started for a
        // rate the freeze writer and the frozen store both refuse), while
        // an in-range rate still reaches acquisition exactly as before.
        let ops = spy_ops();
        let host = std::ptr::null_mut();
        for rejected in [1u32, 7_999, 384_001] {
            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!freeze_impl(&ops, host, 1, 100, rejected, None));
            assert_eq!(
                ACQUIRE_CALLS.load(Ordering::Acquire),
                0,
                "freeze {rejected}"
            );

            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!freeze_to_project_end_impl(
                &ops, host, 1, rejected, 2, None, false, None,
            ));
            assert_eq!(
                ACQUIRE_CALLS.load(Ordering::Acquire),
                0,
                "project-end {rejected}"
            );

            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!freeze_range_impl(
                &ops, host, 1, rejected, 0, 1_000, 0, None, false, None,
            ));
            assert_eq!(ACQUIRE_CALLS.load(Ordering::Acquire), 0, "range {rejected}");

            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!restore_from_file_impl(
                &ops,
                host,
                1,
                b"fake.wav",
                100,
                rejected
            ));
            assert_eq!(
                ACQUIRE_CALLS.load(Ordering::Acquire),
                0,
                "restore {rejected}"
            );
        }
        for accepted in [8_000u32, 48_000, 384_000] {
            ACQUIRE_CALLS.store(0, Ordering::Release);
            assert!(!freeze_impl(&ops, host, 1, 100, accepted, None));
            assert_eq!(
                ACQUIRE_CALLS.load(Ordering::Acquire),
                1,
                "freeze {accepted}"
            );
        }
    }
}
