

#[cfg(test)]
mod tests {
    use crate::engine_edit_ext::TrackEditExt;
    use super::{
        hirari_undo_manager_abort_transaction, hirari_undo_manager_apply,
        hirari_undo_manager_apply_history, hirari_undo_manager_begin_transaction,
        hirari_undo_manager_clear, hirari_undo_manager_commit, hirari_undo_manager_create,
        hirari_undo_manager_destroy, hirari_undo_manager_end_transaction,
        hirari_undo_manager_end_transaction_with_entry_id, hirari_undo_manager_history_listing,
        hirari_undo_manager_invoke_native_callback,
        hirari_undo_manager_live_callback_count, hirari_undo_manager_live_entry_ids_copy, hirari_undo_manager_record,
        hirari_undo_manager_record_with_entry_id, hirari_undo_manager_register_native_callback,
        hirari_undo_manager_max_depth, hirari_undo_manager_restore,
        hirari_undo_manager_set_max_depth, hirari_undo_manager_snapshot,
        hirari_undo_manager_top_entry_id, hirari_undo_manager_transaction_active,
        hirari_undo_manager_undo_count,
    };

    unsafe extern "C" fn count_callback(context: *mut std::ffi::c_void) {
        unsafe { *(context as *mut i32) += 1 };
    }

    unsafe extern "C" fn drop_callback(_: *mut std::ffi::c_void) {}

    #[test]
    fn checked_transaction_rolls_back_partial_replay_and_can_be_retried() {
        use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
        use std::sync::Arc;

        let history = hirari_undo_manager_create(8, 0);
        let value = Arc::new(AtomicI32::new(3));
        let allow_undo = Arc::new(AtomicBool::new(false));
        let allow_redo = Arc::new(AtomicBool::new(true));
        let op = |delta: i32, allowed: Option<Arc<AtomicBool>>| {
            let value = value.clone();
            move || {
                if allowed.as_ref().is_some_and(|allowed| !allowed.load(SeqCst)) {
                    return false;
                }
                value.fetch_add(delta, SeqCst);
                true
            }
        };
        unsafe {
            assert!(hirari_undo_manager_begin_transaction(history, b"Batch".as_ptr(), 5));
            assert!(super::record_checked_action(
                history, "First", op(-1, Some(allow_undo.clone())), op(1, None),
            ));
            assert!(super::record_checked_action(
                history, "Second", op(-2, None), op(2, Some(allow_redo.clone())),
            ));

            assert!(!super::hirari_undo_manager_abort_and_invoke(history));
            assert!(hirari_undo_manager_transaction_active(history));
            assert_eq!(value.load(SeqCst), 3);
            assert!(hirari_undo_manager_end_transaction(history));
            let entry = hirari_undo_manager_top_entry_id(history, false);
            assert_ne!(entry, 0);

            assert!(!hirari_undo_manager_apply(history, false));
            assert_eq!(value.load(SeqCst), 3);
            assert_eq!(hirari_undo_manager_top_entry_id(history, false), entry);
            assert_eq!(hirari_undo_manager_top_entry_id(history, true), 0);
            allow_undo.store(true, SeqCst);
            assert!(hirari_undo_manager_apply(history, false));
            assert_eq!(value.load(SeqCst), 0);

            allow_redo.store(false, SeqCst);
            assert!(!hirari_undo_manager_apply(history, true));
            assert_eq!(value.load(SeqCst), 0);
            assert_eq!(hirari_undo_manager_top_entry_id(history, true), entry);
            assert_eq!(hirari_undo_manager_top_entry_id(history, false), 0);
            allow_redo.store(true, SeqCst);
            assert!(hirari_undo_manager_apply(history, true));
            assert_eq!(value.load(SeqCst), 3);
            assert_eq!(hirari_undo_manager_top_entry_id(history, false), entry);
            hirari_undo_manager_destroy(history);
        }
    }

    #[test]
    fn second_begin_refuses_and_first_transaction_actions_survive_to_abort() {
        // Round-17 P3-5: beginning a transaction while one is active must
        // refuse instead of replacing it (which discarded the first
        // transaction's actions without invoking their undo callbacks).
        unsafe {
            let state = hirari_undo_manager_create(8, 0);
            assert!(hirari_undo_manager_begin_transaction(state, b"first".as_ptr(), 5));
            record(state, "one", 1, 2, 10, false);
            assert!(
                !hirari_undo_manager_begin_transaction(state, b"second".as_ptr(), 6),
                "a second begin must refuse while the first transaction is active"
            );
            assert!(hirari_undo_manager_transaction_active(state));
            // The first transaction's recorded action is intact: aborting
            // reports exactly its undo callback, nothing from "second".
            let mut callbacks = [0u64; 1];
            assert_eq!(hirari_undo_manager_abort_transaction(state, callbacks.as_mut_ptr(), 1), 1);
            assert_eq!(callbacks, [1]);
            assert!(!hirari_undo_manager_transaction_active(state));
            // Normal cycle after the refusal: begin -> record -> commit.
            assert!(hirari_undo_manager_begin_transaction(state, b"second".as_ptr(), 6));
            record(state, "two", 3, 4, 11, false);
            assert!(hirari_undo_manager_end_transaction(state));
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(listing.entries.len(), 1);
            assert_eq!(listing.entries[0].name, "second");
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn failed_abort_then_refused_begin_leaves_first_transaction_committable_and_abortable() {
        use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
        use std::sync::Arc;

        // Force the abort-failure path of the bug report: a checked undo
        // callback that refuses leaves the transaction intact, and a begin
        // attempted in that state must refuse rather than overwrite it.
        let make_op = |value: Arc<AtomicI32>, delta: i32, allowed: Option<Arc<AtomicBool>>| {
            move || {
                if allowed.as_ref().is_some_and(|allowed| !allowed.load(SeqCst)) {
                    return false;
                }
                value.fetch_add(delta, SeqCst);
                true
            }
        };

        // Committable: after the failed abort and the refused begin, the
        // first transaction still ends as one entry under its own name.
        unsafe {
            let history = hirari_undo_manager_create(8, 0);
            let value = Arc::new(AtomicI32::new(3));
            let allow_undo = Arc::new(AtomicBool::new(false));
            assert!(hirari_undo_manager_begin_transaction(history, b"Batch".as_ptr(), 5));
            assert!(super::record_checked_action(
                history,
                "First",
                make_op(value.clone(), -1, Some(allow_undo.clone())),
                make_op(value.clone(), 1, None),
            ));
            assert!(!super::hirari_undo_manager_abort_and_invoke(history));
            assert!(hirari_undo_manager_transaction_active(history));
            assert_eq!(value.load(SeqCst), 3);
            assert!(
                !hirari_undo_manager_begin_transaction(history, b"Other".as_ptr(), 5),
                "begin must refuse while the un-aborted transaction is active"
            );
            assert!(hirari_undo_manager_transaction_active(history));
            assert!(hirari_undo_manager_end_transaction(history));
            let listing = hirari_undo_manager_history_listing(history).expect("live manager");
            assert_eq!(listing.entries.len(), 1);
            assert_eq!(listing.entries[0].name, "Batch");
            hirari_undo_manager_destroy(history);
        }

        // Abortable: same refusal, then allowing the undo lets the first
        // transaction abort and roll back, after which a new begin works.
        unsafe {
            let history = hirari_undo_manager_create(8, 0);
            let value = Arc::new(AtomicI32::new(3));
            let allow_undo = Arc::new(AtomicBool::new(false));
            assert!(hirari_undo_manager_begin_transaction(history, b"Batch".as_ptr(), 5));
            assert!(super::record_checked_action(
                history,
                "First",
                make_op(value.clone(), -1, Some(allow_undo.clone())),
                make_op(value.clone(), 1, None),
            ));
            assert!(!super::hirari_undo_manager_abort_and_invoke(history));
            assert!(!hirari_undo_manager_begin_transaction(history, b"Other".as_ptr(), 5));
            assert!(hirari_undo_manager_transaction_active(history));
            allow_undo.store(true, SeqCst);
            assert!(super::hirari_undo_manager_abort_and_invoke(history));
            assert_eq!(value.load(SeqCst), 2);
            assert!(!hirari_undo_manager_transaction_active(history));
            assert!(hirari_undo_manager_begin_transaction(history, b"Next".as_ptr(), 4));
            assert!(hirari_undo_manager_end_transaction(history));
            hirari_undo_manager_destroy(history);
        }
    }

    #[test]
    fn commit_and_apply_run_redo_then_undo_and_report_empty_stacks() {
        unsafe {
            let state = hirari_undo_manager_create(8, 0);
            let mut invocations = 0i32;
            let context = &mut invocations as *mut i32 as *mut std::ffi::c_void;
            let undo_id = hirari_undo_manager_register_native_callback(
                state, context, Some(count_callback), Some(drop_callback));
            let redo_id = hirari_undo_manager_register_native_callback(
                state, context, Some(count_callback), Some(drop_callback));
            assert!(undo_id != 0 && redo_id != 0);
            assert!(hirari_undo_manager_commit(
                state, b"gain".as_ptr(), 4, undo_id, redo_id, false, true));
            assert_eq!(invocations, 1);
            assert_eq!(hirari_undo_manager_undo_count(state), 1);
            assert!(hirari_undo_manager_apply(state, false));
            assert_eq!(invocations, 2);
            assert!(hirari_undo_manager_apply(state, true));
            assert_eq!(invocations, 3);
            assert!(!hirari_undo_manager_apply(state, true));
            assert_eq!(invocations, 3);
            hirari_undo_manager_destroy(state);
        }
    }

    unsafe fn record(state: *mut std::ffi::c_void, name: &str, undo: u64, redo: u64, time: u64, coalesce: bool) {
        assert!(unsafe {
            hirari_undo_manager_record(
                state, name.as_ptr(), name.len(), undo, redo, time, coalesce,
            )
        });
    }

    #[test]
    fn coalescing_preserves_first_undo_and_latest_redo_callback() {
        unsafe {
            let state = hirari_undo_manager_create(128, 300);
            record(state, "gain", 1, 2, 1000, true);
            record(state, "gain", 3, 4, 1100, true);
            assert_eq!(hirari_undo_manager_undo_count(state), 1);
            assert_eq!(hirari_undo_manager_live_callback_count(state), 2);
            let mut callbacks = [0u64; 2];
            assert_eq!(hirari_undo_manager_apply_history(state, false, callbacks.as_mut_ptr(), 2), 1);
            assert_eq!(callbacks[0], 1);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn history_listing_is_chronological_across_both_stacks_and_pure() {
        unsafe {
            let state = hirari_undo_manager_create(128, 300);
            record(state, "one", 1, 2, 1_000, false);
            record(state, "two", 3, 4, 1_100, false);
            // Undo once: "two" moves to the redo stack. The listing must
            // still read chronologically — undo front-to-back, then redo
            // back-to-front — with the cursor (`undo_depth`) on "one".
            let mut callbacks = [0u64; 1];
            assert_eq!(
                hirari_undo_manager_apply_history(state, false, callbacks.as_mut_ptr(), 1),
                1
            );
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(
                listing
                    .entries
                    .iter()
                    .map(|entry| (entry.name.as_str(), entry.timestamp_ms))
                    .collect::<Vec<_>>(),
                vec![("one", Some(1_000)), ("two", Some(1_100))]
            );
            assert_eq!(listing.undo_depth, 1);
            assert_eq!(listing.redo_depth, 1);
            assert!(!listing.transaction_active);
            // Pure read: a second listing is identical and the depths hold.
            assert_eq!(
                hirari_undo_manager_history_listing(state).expect("live manager"),
                listing
            );
            // An open transaction is flagged, never listed as an entry.
            hirari_undo_manager_begin_transaction(state, b"batch".as_ptr(), 5);
            record(state, "inside", 5, 6, 1_200, false);
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert!(listing.transaction_active);
            assert_eq!(listing.entries.len(), 2);
            assert!(hirari_undo_manager_end_transaction(state));
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert!(!listing.transaction_active);
            // Committing the transaction is a new branch: it clears the
            // redo stack ("two" is gone) and lands as one named entry.
            assert_eq!(listing.undo_depth, 2);
            assert_eq!(listing.redo_depth, 0);
            assert_eq!(listing.entries.len(), 2);
            assert_eq!(listing.entries[1].name, "batch");
            // A transaction entry carries no timestamp of its own.
            assert_eq!(listing.entries[1].timestamp_ms, None);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn transaction_undo_runs_reverse_and_redo_runs_forward() {
        unsafe {
            let state = hirari_undo_manager_create(128, 300);
            hirari_undo_manager_begin_transaction(state, b"compound".as_ptr(), 8);
            record(state, "one", 10, 11, 10, true);
            record(state, "two", 20, 21, 11, true);
            assert!(hirari_undo_manager_end_transaction(state));
            let mut callbacks = [0u64; 2];
            assert_eq!(hirari_undo_manager_apply_history(state, false, callbacks.as_mut_ptr(), 2), 2);
            assert_eq!(callbacks, [20, 10]);
            assert_eq!(hirari_undo_manager_apply_history(state, true, callbacks.as_mut_ptr(), 2), 2);
            assert_eq!(callbacks, [11, 21]);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn exact_entry_ids_survive_coalescing_stack_moves_and_eviction() {
        unsafe {
            let state = hirari_undo_manager_create(2, 300);
            let mut first = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"gain".as_ptr(), 4, 1, 2, 1_000, true, &mut first
            ));
            assert_ne!(first, 0);
            let mut coalesced = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"gain".as_ptr(), 4, 3, 4, 1_100, true, &mut coalesced
            ));
            assert_eq!(coalesced, first);

            hirari_undo_manager_begin_transaction(state, b"compound".as_ptr(), 8);
            let mut collected = u64::MAX;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"one".as_ptr(), 3, 10, 11, 1_200, false, &mut collected
            ));
            assert_eq!(collected, 0);
            let mut transaction = 0u64;
            assert!(hirari_undo_manager_end_transaction_with_entry_id(state, &mut transaction));
            assert_ne!(transaction, 0);
            assert_ne!(transaction, first);
            assert_eq!(hirari_undo_manager_top_entry_id(state, false), transaction);

            let mut applied = [0u64; 1];
            assert_eq!(
                hirari_undo_manager_apply_history(state, false, applied.as_mut_ptr(), 1),
                1
            );
            assert_eq!(hirari_undo_manager_top_entry_id(state, true), transaction);
            let mut live = [0u64; 4];
            assert_eq!(hirari_undo_manager_live_entry_ids_copy(state, live.as_mut_ptr(), 4), 2);
            assert!(live[..2].contains(&first));
            assert!(live[..2].contains(&transaction));

            // A new branch invalidates the redo entry, then ring eviction drops
            // the old standalone entry. Neither path may recycle either ID.
            let mut branch = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"pan".as_ptr(), 3, 20, 21, 1_300, false, &mut branch
            ));
            assert!(!live[..2].contains(&branch));
            let mut evicted = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"pan".as_ptr(), 3, 22, 23, 1_400, false, &mut evicted
            ));
            assert_ne!(evicted, branch);
            assert_ne!(evicted, first);
            assert_ne!(evicted, transaction);
            assert_eq!(hirari_undo_manager_undo_count(state), 2);

            hirari_undo_manager_clear(state);
            let mut after_clear = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"pan".as_ptr(), 3, 30, 31, 1_500, false, &mut after_clear
            ));
            assert_ne!(after_clear, 0);
            assert_ne!(after_clear, first);
            assert_ne!(after_clear, transaction);
            assert_ne!(after_clear, branch);
            assert_ne!(after_clear, evicted);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn abort_rolls_back_and_depth_eviction_releases_callbacks() {
        unsafe {
            let state = hirari_undo_manager_create(1, 300);
            hirari_undo_manager_begin_transaction(state, b"abort".as_ptr(), 5);
            record(state, "one", 1, 2, 10, false);
            record(state, "two", 3, 4, 11, false);
            let mut callbacks = [0u64; 2];
            assert_eq!(hirari_undo_manager_abort_transaction(state, callbacks.as_mut_ptr(), 2), 2);
            assert_eq!(callbacks, [3, 1]);
            record(state, "one", 5, 6, 20, false);
            record(state, "two", 7, 8, 30, false);
            assert_eq!(hirari_undo_manager_undo_count(state), 1);
            assert_eq!(hirari_undo_manager_live_callback_count(state), 2);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn creation_depth_trims_oldest_when_exceeded() {
        // Round-15 P3-12: a manager created at a small depth keeps only
        // the newest N entries; the oldest is evicted first.
        unsafe {
            let state = hirari_undo_manager_create(3, 300);
            record(state, "one", 1, 2, 10, false);
            record(state, "two", 3, 4, 20, false);
            record(state, "three", 5, 6, 30, false);
            record(state, "four", 7, 8, 40, false);
            assert_eq!(hirari_undo_manager_undo_count(state), 3);
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(
                listing.entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(),
                vec!["two", "three", "four"],
                "the oldest entry (one) is the one trimmed"
            );
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn live_set_max_depth_shrinks_grows_and_floors() {
        // Round-15 P3-12: the persisted-preference setter applies to a
        // live manager — shrinking trims immediately, growing raises
        // the ceiling for later records, and 0 floors to 1 rather than
        // disabling history.
        unsafe {
            let state = hirari_undo_manager_create(128, 300);
            record(state, "one", 1, 2, 10, false);
            record(state, "two", 3, 4, 20, false);
            record(state, "three", 5, 6, 30, false);
            record(state, "four", 7, 8, 40, false);
            assert_eq!(hirari_undo_manager_max_depth(state), 128);

            assert!(hirari_undo_manager_set_max_depth(state, 2));
            assert_eq!(hirari_undo_manager_max_depth(state), 2);
            assert_eq!(hirari_undo_manager_undo_count(state), 2);
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(
                listing.entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(),
                vec!["three", "four"]
            );

            // Growing does not resurrect evicted entries, but later
            // records may now accumulate past the old ceiling.
            assert!(hirari_undo_manager_set_max_depth(state, 4));
            record(state, "five", 9, 10, 50, false);
            record(state, "six", 11, 12, 60, false);
            assert_eq!(hirari_undo_manager_undo_count(state), 4);

            // The manager floor: 0 becomes 1, keeping the newest entry.
            assert!(hirari_undo_manager_set_max_depth(state, 0));
            assert_eq!(hirari_undo_manager_max_depth(state), 1);
            assert_eq!(hirari_undo_manager_undo_count(state), 1);
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(listing.entries[0].name, "six");

            // A null handle reports failure / 0 instead of applying.
            assert!(!hirari_undo_manager_set_max_depth(std::ptr::null(), 8));
            assert_eq!(hirari_undo_manager_max_depth(std::ptr::null()), 0);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn checkpoint_restores_stacks_callbacks_and_an_open_transaction() {
        unsafe {
            let state = hirari_undo_manager_create(8, 300);
            let mut invocations = 0i32;
            let context = &mut invocations as *mut i32 as *mut std::ffi::c_void;
            let register = || {
                hirari_undo_manager_register_native_callback(
                    state,
                    context,
                    Some(count_callback),
                    Some(drop_callback),
                )
            };
            let old_undo = register();
            let old_redo = register();
            record(state, "committed", old_undo, old_redo, 10, false);
            assert!(hirari_undo_manager_apply(state, false));
            let old_redo_entry = hirari_undo_manager_top_entry_id(state, true);

            // A callback not yet attached to an entry and an unfinished
            // transaction are session state too; neither may disappear when a
            // candidate project clears the live manager.
            let pending_callback = register();
            hirari_undo_manager_begin_transaction(state, b"unfinished".as_ptr(), 10);
            let transaction_undo = register();
            let transaction_redo = register();
            record(state, "inside", transaction_undo, transaction_redo, 11, false);
            let checkpoint = hirari_undo_manager_snapshot(state).unwrap();

            hirari_undo_manager_clear(state);
            let candidate_callback = register();
            record(state, "candidate", candidate_callback, candidate_callback, 12, false);
            assert!(!hirari_undo_manager_transaction_active(state));

            let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
            assert!(hirari_undo_manager_restore(state, &checkpoint, &gate));
            assert_eq!(invocations, 1);
            assert_eq!(hirari_undo_manager_undo_count(state), 0);
            assert_eq!(hirari_undo_manager_top_entry_id(state, true), old_redo_entry);
            assert!(hirari_undo_manager_transaction_active(state));
            assert!(hirari_undo_manager_invoke_native_callback(state, pending_callback));
            assert_eq!(invocations, 2);
            drop(gate);

            // The restored redo entry is still replayable until a new history
            // entry commits; committing the restored transaction then behaves
            // like any fresh edit and invalidates that redo branch.
            assert!(hirari_undo_manager_apply(state, true));
            assert_eq!(invocations, 3);
            assert!(hirari_undo_manager_end_transaction(state));
            assert_eq!(hirari_undo_manager_undo_count(state), 2);
            assert!(!hirari_undo_manager_apply(state, true));
            assert!(hirari_undo_manager_apply(state, false));
            assert_eq!(invocations, 4);
            assert!(hirari_undo_manager_apply(state, false));
            assert_eq!(invocations, 5);
            assert!(!hirari_undo_manager_transaction_active(state));
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn cxx_engine_transactions_invoke_rust_managed_callback_ids() {
        let engine = crate::new_audio_engine_offline();
        let engine = &*engine;
        let initial_tempo = engine.get_tempo();
        let initial_undo_count = engine.get_undo_count();

        engine.begin_undo_transaction("tempo transaction through Rust history");
        assert!(engine.set_tempo(96.0));
        assert!(engine.set_tempo(84.0));
        assert!(engine.end_undo_transaction());
        assert_eq!(engine.get_undo_count(), initial_undo_count + 1);
        assert_eq!(engine.get_tempo(), 84.0);

        engine.undo();
        assert_eq!(engine.get_tempo(), initial_tempo);
        engine.redo();
        assert_eq!(engine.get_tempo(), 84.0);
    }
}
