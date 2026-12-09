//! History control for the engine facade.
//!
//! The undo/redo stacks, transactions, callback dispatch and counts are
//! already Rust-owned (`undo_transaction.rs`); the engine only owns the graph
//! resync that has to run after a structural edit is replayed. These entry
//! points are what the C++ facade shims call, so undo no longer round-trips
//! through engine wrappers just to reach the same Rust history.
//!
//! Every entry point runs on the control thread.

use std::ffi::c_void;

use crate::log_buffer::hirari_log_buffer_post;
use crate::midi_note_edit::MidiEditGateGuard;
use crate::undo_transaction::{
    hirari_undo_manager_abort_and_invoke_locked, hirari_undo_manager_apply_and_invoke_locked,
    hirari_undo_manager_begin_transaction, hirari_undo_manager_clear,
    hirari_undo_manager_end_transaction_with_entry_id, hirari_undo_manager_live_entry_ids_copy,
    hirari_undo_manager_redo_count, hirari_undo_manager_top_entry_id, hirari_undo_manager_top_name,
    hirari_undo_manager_transaction_active, hirari_undo_manager_undo_count,
};

const HISTORY_COMPONENT: u32 = 0xA001;
/// `Diagnostics::LogBuffer::kMaxLogLen - 1`: the ring's text field without the
/// terminator.
const MAX_LOG_MESSAGE: usize = 95;

extern "C" {
    pub(crate) fn hirari_engine_sync_structural_changes(host: *mut c_void);
}

fn post_history_log(log: *const c_void, prefix: &[u8], name: &[u8]) {
    let mut message = Vec::with_capacity(prefix.len() + name.len());
    message.extend_from_slice(prefix);
    message.extend_from_slice(name);
    let length = message.len().min(MAX_LOG_MESSAGE);
    unsafe { hirari_log_buffer_post(log, 0, HISTORY_COMPONENT, message.as_ptr(), length) };
}

fn top_name(undo: *const c_void, redo: bool) -> Vec<u8> {
    let required = unsafe { hirari_undo_manager_top_name(undo, redo, std::ptr::null_mut(), 0) };
    if required == 0 {
        return Vec::new();
    }
    let mut name = vec![0u8; required];
    let count = unsafe { hirari_undo_manager_top_name(undo, redo, name.as_mut_ptr(), required) };
    name.truncate(count.min(required));
    name
}

/// # Safety
/// `undo` and `log` must be the history and diagnostics addresses the engine
/// owns, and `host` the engine the callback resolves structural changes on.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_undo(
    undo: *mut c_void,
    log: *const c_void,
    host: *mut c_void,
) {
    let gate = MidiEditGateGuard::lock();
    unsafe { hirari_undo_edit_undo_locked(undo, log, host, &gate) };
}

/// Replay undo while the caller keeps MIDI publication and authoring mirrors
/// excluded through callback replay and structural graph synchronization.
///
/// # Safety
/// `undo`, `log`, and `host` must be the engine-owned handles, and the caller
/// must hold `gate` until this function returns.
pub(crate) unsafe fn hirari_undo_edit_undo_locked(
    undo: *mut c_void,
    log: *const c_void,
    host: *mut c_void,
    gate: &MidiEditGateGuard,
) -> bool {
    let name = top_name(undo, false);
    if !unsafe { hirari_undo_manager_apply_and_invoke_locked(undo, false, gate) } {
        let message: &[u8] = if unsafe { hirari_undo_manager_top_entry_id(undo, false) } == 0 {
            b"UNDO | STACK_EMPTY"
        } else {
            unsafe { hirari_engine_sync_structural_changes(host) };
            b"UNDO | REPLAY_REJECTED"
        };
        unsafe {
            hirari_log_buffer_post(log, 1, HISTORY_COMPONENT, message.as_ptr(), message.len())
        };
        return false;
    }
    post_history_log(log, b"UNDO | UNDONE | ", &name);
    unsafe { hirari_engine_sync_structural_changes(host) };
    true
}

/// # Safety
/// Same contract as [`hirari_undo_edit_undo`], in the redo direction.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_redo(
    undo: *mut c_void,
    log: *const c_void,
    host: *mut c_void,
) {
    let gate = MidiEditGateGuard::lock();
    unsafe { hirari_undo_edit_redo_locked(undo, log, host, &gate) };
}

/// Gate-held redo counterpart to [`hirari_undo_edit_undo_locked`].
///
/// # Safety
/// Same handle contract as [`hirari_undo_edit_undo_locked`].
pub(crate) unsafe fn hirari_undo_edit_redo_locked(
    undo: *mut c_void,
    log: *const c_void,
    host: *mut c_void,
    gate: &MidiEditGateGuard,
) -> bool {
    let name = top_name(undo, true);
    if !unsafe { hirari_undo_manager_apply_and_invoke_locked(undo, true, gate) } {
        let message: &[u8] = if unsafe { hirari_undo_manager_top_entry_id(undo, true) } == 0 {
            b"UNDO | REDO_STACK_EMPTY"
        } else {
            unsafe { hirari_engine_sync_structural_changes(host) };
            b"UNDO | REDO_REPLAY_REJECTED"
        };
        unsafe {
            hirari_log_buffer_post(log, 1, HISTORY_COMPONENT, message.as_ptr(), message.len())
        };
        return false;
    }
    post_history_log(log, b"UNDO | REDONE | ", &name);
    unsafe { hirari_engine_sync_structural_changes(host) };
    true
}

/// # Safety
/// `undo` must be the history address the engine owns.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_transaction_active(undo: *const c_void) -> bool {
    unsafe { hirari_undo_manager_transaction_active(undo) }
}

/// # Safety
/// `undo` must be the history address the engine owns; `name` must be valid
/// for `name_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_begin_transaction(
    undo: *mut c_void,
    name: *const u8,
    name_len: usize,
) {
    // Starting a new transaction rolls back an unfinished one, exactly as the
    // facade's manager did before replacing it. Keep replay and replacement in
    // one gate interval so a MIDI writer cannot publish between them.
    let gate = MidiEditGateGuard::lock();
    if unsafe { hirari_undo_manager_transaction_active(undo) }
        && !unsafe { hirari_undo_manager_abort_and_invoke_locked(undo, &gate) }
    {
        return;
    }
    unsafe { hirari_undo_manager_begin_transaction(undo, name, name_len) };
}

/// # Safety
/// `undo` must be the history address the engine owns.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_end_transaction(undo: *mut c_void) -> bool {
    unsafe { hirari_undo_manager_end_transaction_with_entry_id(undo, std::ptr::null_mut()) }
}

/// # Safety
/// `undo` must be the history address the engine owns; `entry_id` must be null
/// or writable for one `u64`.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_end_transaction_with_entry_id(
    undo: *mut c_void,
    entry_id: *mut u64,
) -> bool {
    unsafe { hirari_undo_manager_end_transaction_with_entry_id(undo, entry_id) }
}

/// # Safety
/// `undo` must be the history address the engine owns, and `host` the engine
/// the callback resolves structural changes on.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_abort_transaction(
    undo: *mut c_void,
    host: *mut c_void,
) -> bool {
    let gate = MidiEditGateGuard::lock();
    unsafe { hirari_undo_edit_abort_transaction_locked(undo, host, &gate) }
}

/// Gate-held transaction abort used by Core when authoring baselines must be
/// restored in the same critical section as native rollback callbacks.
///
/// # Safety
/// Same handle contract as [`hirari_undo_edit_undo_locked`].
pub(crate) unsafe fn hirari_undo_edit_abort_transaction_locked(
    undo: *mut c_void,
    host: *mut c_void,
    gate: &MidiEditGateGuard,
) -> bool {
    if !unsafe { hirari_undo_manager_abort_and_invoke_locked(undo, gate) } {
        unsafe { hirari_engine_sync_structural_changes(host) };
        return false;
    }
    unsafe { hirari_engine_sync_structural_changes(host) };
    true
}

/// # Safety
/// `undo` must be the history address the engine owns.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_clear(undo: *mut c_void) {
    unsafe { hirari_undo_manager_clear(undo) };
}

/// # Safety
/// `undo` must be the history address the engine owns.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_undo_count(undo: *const c_void) -> u32 {
    unsafe { hirari_undo_manager_undo_count(undo) }.min(u32::MAX as usize) as u32
}

/// # Safety
/// `undo` must be the history address the engine owns.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_top_entry_id(undo: *const c_void, redo: bool) -> u64 {
    unsafe { hirari_undo_manager_top_entry_id(undo, redo) }
}

/// # Safety
/// `undo` must be the history address the engine owns. When non-null, `output`
/// must be valid for `capacity` `u64` values.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_live_entry_ids(
    undo: *const c_void,
    output: *mut u64,
    capacity: usize,
) -> usize {
    unsafe { hirari_undo_manager_live_entry_ids_copy(undo, output, capacity) }
}

/// # Safety
/// `undo` must be the history address the engine owns.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_edit_redo_count(undo: *const c_void) -> u32 {
    unsafe { hirari_undo_manager_redo_count(undo) }.min(u32::MAX as usize) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo_transaction::{
        hirari_undo_manager_apply_history, hirari_undo_manager_begin_transaction,
        hirari_undo_manager_clear, hirari_undo_manager_create, hirari_undo_manager_destroy,
        hirari_undo_manager_end_transaction, hirari_undo_manager_live_entry_ids_copy,
        hirari_undo_manager_record, hirari_undo_manager_register_native_callback,
        hirari_undo_manager_undo_count,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    static ABORTED: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn mark(_context: *mut c_void) {
        ABORTED.fetch_add(1, Ordering::SeqCst);
    }

    unsafe extern "C" fn forget(_context: *mut c_void) {}

    #[test]
    fn starting_a_transaction_rolls_back_an_unfinished_one() {
        unsafe {
            ABORTED.store(0, Ordering::SeqCst);
            let state = hirari_undo_manager_create(8, 300);
            let undo = hirari_undo_manager_register_native_callback(
                state,
                std::ptr::null_mut(),
                Some(mark),
                Some(forget),
            );
            let redo = hirari_undo_manager_register_native_callback(
                state,
                std::ptr::null_mut(),
                Some(mark),
                Some(forget),
            );
            assert!(hirari_undo_manager_begin_transaction(
                state,
                b"first".as_ptr(),
                5,
            ));
            assert!(hirari_undo_manager_record(
                state,
                b"edit".as_ptr(),
                4,
                undo,
                redo,
                0,
                false,
            ));

            hirari_undo_edit_begin_transaction(state, b"second".as_ptr(), 6);

            assert_eq!(ABORTED.load(Ordering::SeqCst), 1);
            assert!(hirari_undo_manager_transaction_active(state));
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn stable_entry_ids_survive_coalescing_and_stack_moves() {
        unsafe {
            let state = hirari_undo_manager_create(8, 300);
            assert!(hirari_undo_manager_record(
                state,
                b"gain".as_ptr(),
                4,
                1,
                2,
                1_000,
                true,
            ));
            let first = hirari_undo_edit_top_entry_id(state, false);
            assert_ne!(first, 0);
            assert!(hirari_undo_manager_record(
                state,
                b"gain".as_ptr(),
                4,
                3,
                4,
                1_100,
                true,
            ));
            assert_eq!(hirari_undo_edit_top_entry_id(state, false), first);

            let mut callbacks = [0u64; 2];
            assert_eq!(
                hirari_undo_manager_apply_history(state, false, callbacks.as_mut_ptr(), 2),
                1
            );
            assert_eq!(hirari_undo_edit_top_entry_id(state, false), 0);
            assert_eq!(hirari_undo_edit_top_entry_id(state, true), first);
            assert_eq!(
                hirari_undo_manager_apply_history(state, true, callbacks.as_mut_ptr(), 2),
                1
            );
            assert_eq!(hirari_undo_edit_top_entry_id(state, false), first);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn live_entry_ids_include_both_stacks_and_report_required_capacity() {
        unsafe {
            let state = hirari_undo_manager_create(8, 0);
            assert!(hirari_undo_manager_record(
                state,
                b"a".as_ptr(),
                1,
                1,
                2,
                10,
                false
            ));
            let first = hirari_undo_edit_top_entry_id(state, false);
            assert!(hirari_undo_manager_record(
                state,
                b"b".as_ptr(),
                1,
                3,
                4,
                20,
                false
            ));
            let second = hirari_undo_edit_top_entry_id(state, false);
            let mut callbacks = [0u64; 1];
            assert_eq!(
                hirari_undo_manager_apply_history(state, false, callbacks.as_mut_ptr(), 1),
                1
            );

            assert_eq!(
                hirari_undo_manager_live_entry_ids_copy(state, std::ptr::null_mut(), 0),
                2
            );
            let mut too_small = [0u64; 1];
            assert_eq!(
                hirari_undo_manager_live_entry_ids_copy(
                    state,
                    too_small.as_mut_ptr(),
                    too_small.len(),
                ),
                2
            );
            assert_eq!(too_small, [0]);
            let mut ids = [0u64; 2];
            assert_eq!(
                hirari_undo_manager_live_entry_ids_copy(state, ids.as_mut_ptr(), ids.len()),
                2
            );
            assert_eq!(ids, [first, second]);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn entry_ids_are_not_reused_after_invalidation_eviction_or_clear() {
        unsafe {
            let state = hirari_undo_manager_create(1, 0);
            assert!(hirari_undo_manager_record(
                state,
                b"a".as_ptr(),
                1,
                1,
                2,
                10,
                false
            ));
            let first = hirari_undo_edit_top_entry_id(state, false);
            assert!(hirari_undo_manager_record(
                state,
                b"b".as_ptr(),
                1,
                3,
                4,
                20,
                false
            ));
            let second = hirari_undo_edit_top_entry_id(state, false);
            assert_ne!(first, second);
            assert_eq!(hirari_undo_manager_undo_count(state), 1);

            let mut callbacks = [0u64; 1];
            assert_eq!(
                hirari_undo_manager_apply_history(state, false, callbacks.as_mut_ptr(), 1),
                1
            );
            assert!(hirari_undo_manager_record(
                state,
                b"c".as_ptr(),
                1,
                5,
                6,
                30,
                false
            ));
            let third = hirari_undo_edit_top_entry_id(state, false);
            assert!(third != first && third != second);
            assert_eq!(hirari_undo_edit_top_entry_id(state, true), 0);

            hirari_undo_manager_clear(state);
            assert!(hirari_undo_manager_record(
                state,
                b"d".as_ptr(),
                1,
                7,
                8,
                40,
                false
            ));
            let fourth = hirari_undo_edit_top_entry_id(state, false);
            assert!(fourth != first && fourth != second && fourth != third);

            let before_empty_transaction = hirari_undo_edit_top_entry_id(state, false);
            assert!(hirari_undo_manager_begin_transaction(
                state,
                b"empty".as_ptr(),
                5,
            ));
            assert!(hirari_undo_manager_end_transaction(state));
            assert_eq!(
                hirari_undo_edit_top_entry_id(state, false),
                before_empty_transaction
            );
            assert_eq!(hirari_undo_manager_undo_count(state), 1);
            hirari_undo_manager_destroy(state);
        }
    }
}
