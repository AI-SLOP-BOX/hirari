/// Reclassifies the one host `Rejected` case that is not a rejection:
/// the edit ran and applied, but the host's post-edit history snapshot
/// failed, so it returns `Rejected` without attempting a record or a
/// rollback — the track stands published in its post-edit state. That
/// case upgrades to `AppliedUnrecorded`: the edit actually applied
/// (`edit_applied`) and the probed post-edit frozen state is the
/// intended one (`post_frozen == freezing`). Every other `Rejected`
/// stays honest as-is — the edit never ran or returned false, a failed
/// history record rolled back to the pre-edit state (probe differs),
/// or no probe evidence exists. The one degenerate case — re-freezing
/// an already-frozen track whose record failed and rolled back to the
/// PREVIOUS artifact (identical cache stamp, batch 426) — also stays
/// `Rejected` via `degenerate_rollback`: the probe reads frozen, but
/// the new freeze never landed, and upgrading would keep the orphaned
/// new directory while reporting success over stale audio. Pure so
/// the classification table is testable without a fault seam that
/// fails only the post-edit snapshot.
fn classify_sync_freeze_outcome(
    host_outcome: crate::track_freeze_host::FreezeEditOutcome,
    edit_applied: bool,
    freezing: bool,
    post_frozen: Option<bool>,
    degenerate_rollback: bool,
) -> crate::track_freeze_host::FreezeEditOutcome {
    use crate::track_freeze_host::FreezeEditOutcome;
    match host_outcome {
        // `degenerate_rollback` (batch 426): a re-freeze of an
        // already-frozen track whose record failed and rolled back
        // to the PREVIOUS artifact (identical cache stamp) — the
        // probe reads frozen, but the NEW freeze never landed, so
        // AppliedUnrecorded would keep the orphaned new directory
        // and report success over stale audio. Stay Rejected.
        FreezeEditOutcome::Rejected
            if edit_applied
                && post_frozen == Some(freezing)
                && !(degenerate_rollback && freezing) =>
        {
            FreezeEditOutcome::AppliedUnrecorded
        }
        outcome => outcome,
    }
}

/// Runs one synchronous freeze edit under the same non-blocking format
/// exclusion the boolean `edit_with_freeze_history` wrapper used, but
/// returns the honest outcome: a busy format lock means the edit never
/// applied (`Rejected`), while `AppliedUnrecorded` (history record and
/// rollback both failed) must not be collapsed into a plain failure by
/// synchronous callers — the track stands in its post-edit state. The
/// host's post-edit-snapshot failure returns `AppliedUnrecorded`
/// directly since batch 391; `classify_sync_freeze_outcome` remains
/// here as defense-in-depth for any other Rejected-after-applied
/// path, probing with the evidence-preserving checked query so a
/// failed probe never masquerades as a genuine state.
fn edit_with_freeze_history_sync(
    engine: &crate::HirariUnifiedEngine,
    track_id: u32,
    freezing: bool,
    edit: impl FnOnce() -> bool,
) -> crate::track_freeze_host::FreezeEditOutcome {
    use crate::track_freeze_host::FreezeEditOutcome;
    let Some(_format) = engine.freeze_format.try_lock() else {
        return FreezeEditOutcome::Rejected;
    };
    let edit_applied = std::cell::Cell::new(false);
    // Pre-edit cache identity for the degenerate-rollback check
    // (batch 426): captured under the same format lock, before the
    // host edit runs.
    let stamp_before = unsafe {
        crate::track_freeze_host::hirari_track_freeze_cache_stamp(engine.host(), track_id)
    };
    let host_outcome = crate::track_freeze_host::edit_with_freeze_history_at_current_format(
        engine,
        track_id,
        freezing,
        || {
            let applied = edit();
            edit_applied.set(applied);
            applied
        },
    );
    // Probe the published state only where the classification turns on
    // it — host `Rejected` after the edit applied — still under the
    // format lock, so no other freeze can interleave the verdict.
    // The checked probe keeps "could not look" (None) distinct from a
    // genuine false (round-35 P3): with the collapsing bool probe the
    // classifier's no-evidence case was dead in production — an
    // unfreeze + probe failure upgraded on Some(false), a freeze +
    // probe failure stayed Rejected. Now None genuinely never upgrades.
    let post_frozen = (host_outcome == FreezeEditOutcome::Rejected && edit_applied.get())
        .then(|| unsafe {
            crate::track_freeze_host::hirari_track_is_frozen_checked(engine.host(), track_id)
        })
        .flatten();
    // Degenerate rollback: freezing an already-frozen track whose
    // cache stamp is IDENTICAL after the attempt — the record
    // failure rolled back to the previous artifact, so the new
    // freeze never landed even though the probe reads frozen.
    let degenerate_rollback = freezing
        && matches!(stamp_before, Some(Some(_)))
        && unsafe {
            crate::track_freeze_host::hirari_track_freeze_cache_stamp(engine.host(), track_id)
        } == stamp_before;
    let outcome = classify_sync_freeze_outcome(
        host_outcome,
        edit_applied.get(),
        freezing,
        post_frozen,
        degenerate_rollback,
    );
    if outcome == FreezeEditOutcome::AppliedUnrecorded {
        // The host sets this for its own `AppliedUnrecorded`; the
        // reclassified post-edit-snapshot case returns before any host
        // store, so set it here either way (idempotent) for the UI poll.
        engine
            .freeze_history_rejected
            .store(true, std::sync::atomic::Ordering::Release);
    }
    outcome
}

/// Routes a synchronous cache freeze outcome to its caller result. Only
/// `Rejected` (nothing applied) removes the artifact directory and
/// bails; `AppliedUnrecorded` is a success with a warning — the freeze
/// stands published without an undo entry and the artifact in
/// `directory` IS the freeze, so it is retained (removing it would
/// silently fail on the non-empty directory anyway) and the caller
/// never hears that a frozen track failed to freeze. The host has
/// already set `freeze_history_rejected` for the UI poll; the warning
/// log carries the same message the batch worker reports.
fn finish_freeze_with_cache(
    outcome: crate::track_freeze_host::FreezeEditOutcome,
    track_id: u32,
    directory: &std::path::Path,
) -> anyhow::Result<()> {
    use crate::track_freeze_host::FreezeEditOutcome;
    match outcome {
        FreezeEditOutcome::Recorded => Ok(()),
        FreezeEditOutcome::AppliedUnrecorded => {
            log::warn!(
                "{}",
                crate::track_freeze_host::freeze_applied_unrecorded_message(track_id, 0, 1)
            );
            Ok(())
        }
        FreezeEditOutcome::Rejected => {
            let _ = std::fs::remove_dir(directory);
            anyhow::bail!("The engine could not freeze this track");
        }
    }
}

/// Named diagnostic for a track add refused at the publication cap
/// (`MAX_ACTIVE_TRACKS`): tracks beyond the cap exist in the graph but
/// publication never reaches them, so they would never sound. Pure in
/// the live count so the refusal is unit-testable without seeding a
/// full 256-track project.
fn track_limit_diagnostic_json(live_count: usize, t_type: u32) -> Option<String> {
    if !crate::engine_track_table::track_add_would_exceed(live_count) {
        return None;
    }
    Some(
        serde_json::json!({
            "ok": false,
            "code": crate::engine_track_table::TRACK_LIMIT_CODE,
            "track_type": t_type,
            "live_tracks": live_count,
            "max_tracks": crate::engine_track_table::MAX_ACTIVE_TRACKS,
            "retryable": false,
        })
        .to_string(),
    )
}include!("live_track_count.rs");
include!("set_track_color.rs");


#[cfg(test)]
mod new_project_poison_recovery_tests {
    fn poison_plain<T>(mutex: &std::sync::Mutex<T>) {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = mutex.lock().unwrap();
            panic!("poison mutex for new_project recovery test");
        }));
        assert!(result.is_err());
    }

    fn seed_stem_batch(core: &crate::HirariCore) {
        *core.stem_batch.lock().unwrap() = Some(crate::stem_export::StemBatchState::new(
            vec![
                (1, std::path::PathBuf::from("one.wav")),
                (2, std::path::PathBuf::from("two.wav")),
            ],
            0,
            0,
            false,
            false,
        ));
    }

    #[test]
    fn track_limit_diagnostic_names_the_cap_only_at_the_cap() {
        use super::track_limit_diagnostic_json;
        // Below the cap there is no refusal.
        assert!(track_limit_diagnostic_json(0, 0).is_none());
        assert!(track_limit_diagnostic_json(
            crate::engine_track_table::MAX_ACTIVE_TRACKS - 1,
            0
        )
        .is_none());
        // At (and beyond) the cap the refusal is the named diagnostic,
        // carrying the live/max counts — never a silent 0 or a track
        // that exists but publication can never reach.
        for live in [
            crate::engine_track_table::MAX_ACTIVE_TRACKS,
            crate::engine_track_table::MAX_ACTIVE_TRACKS + 1,
        ] {
            let diagnostic = track_limit_diagnostic_json(live, 1)
                .expect("at-cap add must produce the named diagnostic");
            let value: serde_json::Value =
                serde_json::from_str(&diagnostic).expect("diagnostic must be JSON");
            assert_eq!(value["ok"], false);
            assert_eq!(
                value["code"],
                crate::engine_track_table::TRACK_LIMIT_CODE
            );
            assert_eq!(value["code"], "track_limit_exceeded");
            assert_eq!(value["live_tracks"], live);
            assert_eq!(
                value["max_tracks"],
                crate::engine_track_table::MAX_ACTIVE_TRACKS
            );
        }
    }

    #[test]
    fn add_track_diagnostic_below_cap_still_creates() {
        // Seeding a full 256-track graph to hit the refusal end-to-end
        // is disproportionate; the at-cap refusal is covered by the
        // pure diagnostic test above against the same predicate and
        // code the boundary consumes. This pins the below-cap path.
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let diagnostic = core.add_track_diagnostic_json(0);
        let value: serde_json::Value =
            serde_json::from_str(&diagnostic).expect("diagnostic must be JSON");
        assert_eq!(value["ok"], true, "below-cap add must succeed: {diagnostic}");
        assert_ne!(value["track_id"].as_u64(), Some(0));
    }

    #[test]
    fn stem_batch_progress_recovers_poisoned_lock() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        seed_stem_batch(&core);
        poison_plain(&core.stem_batch);
        assert_eq!(core.stem_batch_progress(), Some((0, 2)));
    }

    #[test]
    fn new_project_clears_poisoned_mirrors_stem_batch_and_editor_sessions() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.restore_hitpoints_json(
            "[{\"region_id\":5,\"source_sample\":1200,\"strength\":2.0,\"manual\":true}]"
        ));
        seed_stem_batch(&core);
        core.native_editor_sessions
            .lock()
            .unwrap()
            .adopt(3, 4, 11);
        assert_eq!(
            core.native_editor_sessions.lock().unwrap().session(3, 4),
            11
        );

        poison_plain(&core.stem_batch);
        poison_plain(&core.native_editor_sessions);
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = core.hitpoints.lock().expect("hitpoints lock");
            panic!("poison hitpoints for new_project recovery test");
        }));
        assert!(poisoned.is_err());

        core.new_project();

        assert!(core.hitpoints.lock_recover().is_empty());
        assert!(
            core.stem_batch
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_none()
        );
        assert_eq!(core.stem_batch_progress(), None);
        assert_eq!(
            core.native_editor_sessions
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .session(3, 4),
            0
        );
    }
}

#[cfg(test)]
mod sync_freeze_outcome_tests {
    use super::finish_freeze_with_cache;
    use crate::track_freeze_host::FreezeEditOutcome;

    fn unique_parent(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let parent = std::env::temp_dir().join(format!(
            "hirari-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&parent).expect("test parent must be creatable");
        parent
    }

    fn freeze_artifacts(parent: &std::path::Path) -> Vec<std::path::PathBuf> {
        let rendered = parent.join("Rendered Audio");
        let Ok(entries) = std::fs::read_dir(&rendered) else {
            return Vec::new();
        };
        let mut artifacts = Vec::new();
        for entry in entries.flatten() {
            let artifact = entry.path().join("Freeze.wav");
            if artifact.is_file() {
                artifacts.push(artifact);
            }
        }
        artifacts.sort();
        artifacts
    }

    fn seeded_core() -> (crate::HirariCore, u32, std::path::PathBuf) {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 69, 100, 0, 4096);
        let parent = unique_parent("sync-freeze-outcome");
        (core, track, parent)
    }

    #[test]
    fn sync_freeze_classification_reclassifies_only_applied_and_standing() {
        // No in-process seam stages the host's post-edit-snapshot
        // failure with the track still standing frozen: that snapshot
        // fails only when the track session itself is gone, which any
        // probe sees too. The pure classifier is therefore pinned by
        // table; the wrapper wiring (applied tracking, probe, flag) is
        // exercised end-to-end by the rollback test below, and the
        // reclassified outcome feeds the same caller branches the
        // AppliedUnrecorded routing test pins.
        use super::classify_sync_freeze_outcome;
        use crate::track_freeze_host::FreezeEditOutcome;
        // (host, edit_applied, freezing, post_frozen, degenerate) -> expected
        let cases: [(
            FreezeEditOutcome,
            bool,
            bool,
            Option<bool>,
            bool,
            FreezeEditOutcome,
        ); 14] = [
            // Host verdicts pass through untouched whatever applied.
            (
                FreezeEditOutcome::Recorded,
                true,
                true,
                Some(true), false,
                FreezeEditOutcome::Recorded,
            ),
            (
                FreezeEditOutcome::Recorded,
                false,
                false,
                None, false,
                FreezeEditOutcome::Recorded,
            ),
            (
                FreezeEditOutcome::AppliedUnrecorded,
                true,
                true,
                Some(true), false,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
            (
                FreezeEditOutcome::AppliedUnrecorded,
                true,
                false,
                Some(false), false,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
            // Edit never ran / returned false: plain rejection, even
            // when the pre-existing state already matches the intent
            // (a failed re-freeze of a frozen track applied nothing).
            (
                FreezeEditOutcome::Rejected,
                false,
                true,
                Some(true), false,
                FreezeEditOutcome::Rejected,
            ),
            (
                FreezeEditOutcome::Rejected,
                false,
                false,
                Some(false), false,
                FreezeEditOutcome::Rejected,
            ),
            // Post-edit snapshot failed after the edit applied and the
            // intended state stands: published but unrecorded.
            (
                FreezeEditOutcome::Rejected,
                true,
                true,
                Some(true), false,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
            (
                FreezeEditOutcome::Rejected,
                true,
                false,
                Some(false), false,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
            // Record failed and rollback restored the pre-edit state:
            // the rejection is honest and stays.
            (
                FreezeEditOutcome::Rejected,
                true,
                true,
                Some(false), false,
                FreezeEditOutcome::Rejected,
            ),
            (
                FreezeEditOutcome::Rejected,
                true,
                false,
                Some(true), false,
                FreezeEditOutcome::Rejected,
            ),
            // No probe evidence: never upgrade on a guess.
            (
                FreezeEditOutcome::Rejected,
                true,
                true,
                None, false,
                FreezeEditOutcome::Rejected,
            ),
            (
                FreezeEditOutcome::Rejected,
                true,
                false,
                None, false,
                FreezeEditOutcome::Rejected,
            ),
            // Degenerate rollback (batch 426): re-freeze of an
            // already-frozen track rolled back to the previous
            // artifact (identical stamp) — probe reads frozen but
            // the new freeze never landed: stay Rejected.
            (
                FreezeEditOutcome::Rejected,
                true,
                true,
                Some(true),
                true,
                FreezeEditOutcome::Rejected,
            ),
            // Same stamp match on the unfreeze side is not the
            // degenerate shape (wrapper only computes it when
            // freezing): upgrade stands.
            (
                FreezeEditOutcome::Rejected,
                true,
                false,
                Some(false),
                true,
                FreezeEditOutcome::AppliedUnrecorded,
            ),
        ];
        for (index, (host, applied, freezing, post_frozen, degenerate, expected)) in
            cases.into_iter().enumerate()
        {
            assert_eq!(
                classify_sync_freeze_outcome(host, applied, freezing, post_frozen, degenerate),
                expected,
                "case {index}: host={host:?} applied={applied} freezing={freezing} post={post_frozen:?}"
            );
        }
    }

    #[test]
    fn freeze_with_cache_applied_unrecorded_is_ok_and_keeps_artifact() {
        // A checked undo replay is the only in-process record-failure
        // seam (`checked_replay_active`), and replay holds the MIDI
        // edit gate that freeze publication must lock — staging a
        // freeze inside replay deadlocks on the same thread, and on
        // another thread the flag clears before the gate releases, so
        // the freeze records normally. The unfreeze mirror below
        // stages the same double failure end-to-end (unfreeze needs
        // no gate); this pins the freeze-side routing branch itself:
        // AppliedUnrecorded is Ok with the artifact retained, never
        // the old remove-dir-and-bail applied to a frozen track.
        let parent = unique_parent("freeze-outcome-routing");
        let seeded_dir = |name: &str| {
            let directory = parent.join(name);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join("Freeze.wav"), b"frozen").unwrap();
            directory
        };

        let applied = seeded_dir("applied-unrecorded");
        finish_freeze_with_cache(FreezeEditOutcome::AppliedUnrecorded, 7, &applied)
            .expect("applied-unrecorded freeze must report success, not bail");
        assert!(
            applied.join("Freeze.wav").is_file(),
            "the artifact directory IS the freeze and must be retained"
        );

        let recorded = seeded_dir("recorded");
        finish_freeze_with_cache(FreezeEditOutcome::Recorded, 7, &recorded)
            .expect("recorded freeze must succeed");
        assert!(recorded.join("Freeze.wav").is_file());

        // A rejected freeze owns an empty directory (the freeze host
        // removes its artifact file on failure), which is exactly
        // what the best-effort remove_dir can clean up.
        let rejected = parent.join("rejected");
        std::fs::create_dir_all(&rejected).unwrap();
        let error = finish_freeze_with_cache(FreezeEditOutcome::Rejected, 7, &rejected)
            .expect_err("rejected freeze must bail");
        assert_eq!(error.to_string(), "The engine could not freeze this track");
        assert!(
            !rejected.exists(),
            "only a rejected freeze removes its empty artifact directory"
        );

        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn sync_freeze_with_cache_recorded_and_rejected_paths_unchanged() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, parent) = seeded_core();
        let project = parent.join("Session.hirari").to_string_lossy().into_owned();
        let depth = core.undo_depth();

        core.freeze_track_with_cache(track, Some(&project))
            .expect("recorded sync freeze must succeed");
        assert!(core.is_track_frozen(track));
        assert!(!core.take_freeze_history_rejection());
        assert_eq!(core.undo_depth(), depth + 1, "one Freeze Track entry");
        let artifacts = freeze_artifacts(&parent);
        assert_eq!(artifacts.len(), 1, "exactly one cache artifact");
        assert!(
            std::fs::metadata(&artifacts[0]).unwrap().len() > 0,
            "the freeze artifact must be a real render"
        );

        // Rejected (unknown track surfaces before any edit applies):
        // the historical bail, and the just-created empty directory is
        // removed instead of stranding a render-* folder per failure.
        let error = core
            .freeze_track_with_cache(9_999, Some(&project))
            .expect_err("unknown track must bail");
        assert_eq!(error.to_string(), "The engine could not freeze this track");
        assert_eq!(
            freeze_artifacts(&parent).len(),
            1,
            "rejected freeze leaves no new artifact behind"
        );

        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn sync_unfreeze_applied_unrecorded_reports_success_and_sets_rejection_flag() {
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, parent) = seeded_core();
        let project = parent.join("Session.hirari").to_string_lossy().into_owned();
        core.freeze_track_with_cache(track, Some(&project))
            .expect("recorded sync freeze must succeed");
        assert!(core.is_track_frozen(track));
        assert!(!core.take_freeze_history_rejection(), "clear baseline flag");

        // Rollback-failure seam: with the cache file gone, restoring
        // the pre-unfreeze state fails its cache-current check.
        let artifacts = freeze_artifacts(&parent);
        assert_eq!(artifacts.len(), 1);
        std::fs::remove_file(&artifacts[0]).unwrap();

        // Record-failure seam: a checked undo replay owns
        // `checked_replay_active`, so history recording refuses while
        // the probe callback below performs the nested sync unfreeze.
        // Unfreeze publication needs no MIDI gate, so — unlike a
        // freeze — it can run inside the replay without deadlocking.
        let nested = std::sync::Arc::new(std::sync::Mutex::new(None::<bool>));
        let probe_result = std::sync::Arc::clone(&nested);
        let core_addr = &core as *const crate::HirariCore as usize;
        let depth_before_probe = core.undo_depth();
        let registered = {
            let engine = core.engine_opt().unwrap().get_core();
            let undo_state = engine.handle(crate::engine_session::H_UNDO);
            crate::undo_transaction::record_checked_action(
                undo_state,
                "Sync unfreeze outcome probe",
                move || {
                    // SAFETY: the probe runs synchronously inside
                    // `core.undo()` below, while `core` is alive and
                    // unmoved in this scope; only its address crosses.
                    let core_ref =
                        unsafe { &*(core_addr as *const crate::HirariCore) };
                    let unfrozen = core_ref.unfreeze_track(track);
                    *probe_result.lock().unwrap() = Some(unfrozen);
                    unfrozen
                },
                || true,
            )
        };
        assert!(registered, "probe entry must record outside replay");
        assert_eq!(core.undo_depth(), depth_before_probe + 1);

        core.undo();

        assert_eq!(
            *nested.lock().unwrap(),
            Some(true),
            "applied-unrecorded unfreeze must report success, not failure"
        );
        assert!(!core.is_track_frozen(track), "the track stands unfrozen");
        assert!(
            core.take_freeze_history_rejection(),
            "rejection flag surfaces the divergence to the UI poll"
        );
        assert!(!core.take_freeze_history_rejection());
        assert_eq!(
            core.undo_depth(),
            depth_before_probe,
            "the nested unfreeze recorded no undo entry"
        );

        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn sync_unfreeze_record_failure_with_successful_rollback_stays_rejected() {
        // The negative half of the post-edit classification: history
        // recording fails (checked-replay seam, as in the mirror test
        // above) but the cache file is intact, so the host rolls the
        // unfreeze back and returns a genuine `Rejected`. The sync
        // wrapper's probe must keep it rejected — the track stands
        // frozen again — and a plain retry afterwards records normally.
        let _guard = crate::tests::native_engine_test_guard();
        let (core, track, parent) = seeded_core();
        let project = parent.join("Session.hirari").to_string_lossy().into_owned();
        core.freeze_track_with_cache(track, Some(&project))
            .expect("recorded sync freeze must succeed");
        assert!(core.is_track_frozen(track));
        assert!(!core.take_freeze_history_rejection(), "clear baseline flag");

        let nested = std::sync::Arc::new(std::sync::Mutex::new(None::<bool>));
        let probe_result = std::sync::Arc::clone(&nested);
        let core_addr = &core as *const crate::HirariCore as usize;
        let depth_before_probe = core.undo_depth();
        let registered = {
            let engine = core.engine_opt().unwrap().get_core();
            let undo_state = engine.handle(crate::engine_session::H_UNDO);
            crate::undo_transaction::record_checked_action(
                undo_state,
                "Sync unfreeze rollback probe",
                move || {
                    // SAFETY: same scope discipline as the mirror test
                    // above — synchronous inside `core.undo()` below.
                    let core_ref =
                        unsafe { &*(core_addr as *const crate::HirariCore) };
                    let unfrozen = core_ref.unfreeze_track(track);
                    *probe_result.lock().unwrap() = Some(unfrozen);
                    unfrozen
                },
                || true,
            )
        };
        assert!(registered, "probe entry must record outside replay");

        core.undo();

        assert_eq!(
            *nested.lock().unwrap(),
            Some(false),
            "a rolled-back unfreeze must stay an honest rejection"
        );
        assert!(
            core.is_track_frozen(track),
            "rollback restored the pre-edit frozen state"
        );
        assert!(
            !core.take_freeze_history_rejection(),
            "no divergence flag for a cleanly rolled-back edit"
        );
        // The nested unfreeze recorded no undo entry of its own. (The
        // probe entry itself also survives: its replay action returned
        // false, so the undo machinery restores it — hence depths are
        // pinned relative to the post-undo value, not the pre-probe one.)
        let depth_after_undo = core.undo_depth();
        assert_eq!(depth_after_undo, depth_before_probe + 1);

        // Retry is sane: outside replay the same unfreeze applies and
        // records exactly one undo entry.
        assert!(core.unfreeze_track(track), "retry must unfreeze");
        assert!(!core.is_track_frozen(track));
        assert!(!core.take_freeze_history_rejection());
        assert_eq!(core.undo_depth(), depth_after_undo + 1);

        std::fs::remove_dir_all(&parent).unwrap();
    }
}
