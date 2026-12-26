

/// Abort a transaction without reacquiring the MIDI edit gate.
///
/// # Safety
/// `state` must be a live undo-manager handle and the caller must hold a
/// [`crate::midi_note_edit::MidiEditGateGuard`] until this function returns.
pub(crate) unsafe fn hirari_undo_manager_abort_and_invoke_locked(
    state: *mut std::ffi::c_void,
    _gate: &crate::midi_note_edit::MidiEditGateGuard,
) -> bool {
    let Some(state_mutex) = (unsafe { undo_state(state) }) else { return false; };
    let (callbacks, inverses) = {
        let mut state = state_mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.checked_replay_active {
            return false;
        }
        let Some((_, actions)) = state.transaction.as_ref() else { return false; };
        let mut expected_ids = actions.iter().rev().map(|action| action.undo_callback).collect::<Vec<_>>();
        let Some(callbacks) = callbacks_for(&state, &expected_ids) else { return false; };
        if callbacks.iter().any(|callback| callback.is_checked()) {
            let redo_ids = actions.iter().rev().map(|action| action.redo_callback).collect::<Vec<_>>();
            let Some(inverses) = callbacks_for(&state, &redo_ids) else { return false; };
            state.checked_replay_active = true;
            (callbacks, Some(inverses))
        } else {
            state.abort_transaction(&mut expected_ids);
            state.cleanup_native_callbacks();
            (callbacks, None)
        }
    };
    let Some(inverses) = inverses else {
        invoke_callbacks(callbacks);
        return true;
    };
    let applied = invoke_checked_callbacks(&callbacks, &inverses);
    let mut state = state_mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    state.checked_replay_active = false;
    if applied {
        state.abort_transaction(&mut vec![0; callbacks.len()]);
        state.cleanup_native_callbacks();
    }
    applied
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_begin_transaction(
    state: *mut std::ffi::c_void,
    name: *const u8,
    name_len: usize,
) -> bool {
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    let Some(name) = read_name(name, name_len) else { return false; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.checked_replay_active {
        return false;
    }
    state.begin_transaction(name)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_end_transaction(
    state: *mut std::ffi::c_void,
) -> bool {
    let mut entry_id = 0;
    unsafe { hirari_undo_manager_end_transaction_with_entry_id(state, &mut entry_id) }
}

/// Ends a transaction and reports the exact committed entry identity. Zero
/// means either no transaction was active or it contained no actions.
///
/// # Safety
/// `entry_id` must be null or writable for one `u64`.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_end_transaction_with_entry_id(
    state: *mut std::ffi::c_void,
    entry_id: *mut u64,
) -> bool {
    if let Some(entry_id) = unsafe { entry_id.as_mut() } {
        *entry_id = 0;
    }
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.checked_replay_active {
        return false;
    }
    let (ended, recorded_id) = state.end_transaction();
    state.cleanup_native_callbacks();
    if let (Some(entry_id), Some(recorded_id)) = (unsafe { entry_id.as_mut() }, recorded_id) {
        *entry_id = recorded_id;
    }
    ended
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_transaction_active(
    state: *const std::ffi::c_void,
) -> bool {
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).transaction.is_some()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_undo_count(
    state: *const std::ffi::c_void,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).undo.len()
}

/// Applies a new undo depth to a live manager (round-15 P3-12):
/// replaces the field `trim_undo` consults and trims immediately when
/// shrinking, then releases the native callback contexts of evicted
/// entries (pending callbacks stay retained, as after recording).
/// Returns false only for a null handle; the `.max(1)` floor inside
/// keeps a 0 from disabling history entirely.
///
/// # Safety
/// `state` must be a live undo-manager handle.
pub(crate) unsafe fn hirari_undo_manager_set_max_depth(
    state: *const std::ffi::c_void,
    max_depth: usize,
) -> bool {
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    state.set_max_depth(max_depth);
    state.cleanup_native_callbacks();
    true
}

/// The depth a live manager currently trims to, or 0 for a null handle
/// (callers substitute their own default; a live manager is always ≥ 1
/// by construction).
///
/// # Safety
/// `state` must be a live undo-manager handle.
pub(crate) unsafe fn hirari_undo_manager_max_depth(state: *const std::ffi::c_void) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).max_depth
}

/// Stable identity of the next undo/redo entry, or zero for an empty stack.
/// Unlike depth, this does not repeat after redo invalidation or ring eviction.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_top_entry_id(
    state: *const std::ffi::c_void,
    redo: bool,
) -> u64 {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0 };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let stack = if redo { &state.redo } else { &state.undo };
    stack.back().map(HistoryEntry::id).unwrap_or(0)
}

/// Copies the stable identities of every entry still reachable from either
/// stack. The return value is the required capacity, including when `output`
/// is null; no entries are written when the supplied buffer is too small.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_live_entry_ids_copy(
    state: *const std::ffi::c_void,
    output: *mut u64,
    capacity: usize,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else {
        return 0;
    };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let ids = state.live_entry_ids();
    if !output.is_null() && capacity >= ids.len() {
        unsafe { std::slice::from_raw_parts_mut(output, ids.len()).copy_from_slice(&ids) };
    }
    ids.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_redo_count(
    state: *const std::ffi::c_void,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).redo.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_apply_history(
    state: *mut std::ffi::c_void,
    redo: bool,
    output: *mut u64,
    capacity: usize,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.checked_replay_active {
        return 0;
    }
    let required = state.next_callback_count(redo);
    if required == 0 || output.is_null() || capacity < required {
        return required;
    }
    state.apply_history(redo, unsafe { std::slice::from_raw_parts_mut(output, capacity) })
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_abort_transaction(
    state: *mut std::ffi::c_void,
    output: *mut u64,
    capacity: usize,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.checked_replay_active {
        return 0;
    }
    let Some(required) = state.transaction.as_ref().map(|(_, actions)| actions.len()) else { return 0; };
    if required > capacity || (required > 0 && output.is_null()) {
        return required;
    }
    let output = if required == 0 { &mut [] } else {
        unsafe { std::slice::from_raw_parts_mut(output, capacity) }
    };
    state.abort_transaction(output).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_top_name(
    state: *const std::ffi::c_void,
    redo: bool,
    output: *mut u8,
    capacity: usize,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let stack = if redo { &state.redo } else { &state.undo };
    let Some(entry) = stack.back() else { return 0; };
    let name = entry.name().as_bytes();
    if !output.is_null() {
        let count = capacity.min(name.len());
        unsafe { std::slice::from_raw_parts_mut(output, count).copy_from_slice(&name[..count]) };
    }
    name.len()
}

/// Read-only chronological listing of both history stacks (names and, for
/// standalone actions, monotonic timestamps), for the history panel and
/// labeled Undo/Redo. Pure read: takes the same lock as the counts and
/// mutates nothing.
///
/// # Safety
/// `state` must be a live undo-manager handle.
pub(crate) unsafe fn hirari_undo_manager_history_listing(
    state: *const std::ffi::c_void,
) -> Option<UndoHistoryListing> {
    let Some(state) = (unsafe { undo_state(state) }) else {
        return None;
    };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    Some(state.history_listing())
}

/// Name of the next undo/redo step (the stack top), or empty for an empty
/// stack. The `String` twin of [`hirari_undo_manager_top_name`] for Rust
/// callers that already hold the manager handle.
///
/// # Safety
/// `state` must be a live undo-manager handle.
pub(crate) unsafe fn hirari_undo_manager_top_entry_name(
    state: *const std::ffi::c_void,
    redo: bool,
) -> String {
    undo_top_name(state, redo)
}

/// Diagnostics line for a completed history operation, clipped to the ring's
/// 95-byte text field exactly as the native facade clipped it.
fn post_undo_log(level: u32, prefix: &str, name: &str) {
    let mut message = String::with_capacity(prefix.len() + name.len());
    message.push_str(prefix);
    message.push_str(name);
    let length = message.len().min(95);
    let log = crate::log_buffer::hirari_log_buffer_default_state();
    unsafe { crate::log_buffer::hirari_log_buffer_post(log, level, 0xA001, message.as_ptr(), length) };
}

fn undo_top_name(state: *const std::ffi::c_void, redo: bool) -> String {
    let Some(state) = (unsafe { undo_state(state) }) else { return String::new(); };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let stack = if redo { &state.redo } else { &state.undo };
    stack.back().map(|entry| entry.name().to_string()).unwrap_or_default()
}

/// Commit an edit the caller already applied (`perform == false`) or wants
/// replayed now (`perform == true`): invoke the redo side when asked, record
/// the pair, and then log it. Any failure leaves neither side registered nor
/// recorded, matching the native facade.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_commit(
    state: *mut c_void,
    name: *const u8,
    name_len: usize,
    undo_callback: u64,
    redo_callback: u64,
    coalesce: bool,
    perform: bool,
) -> bool {
    if undo_callback == 0 || redo_callback == 0 {
        return false;
    }
    let Some(name) = read_name(name, name_len) else { return false; };
    let recorded = (!perform
        || unsafe { hirari_undo_manager_invoke_native_callback(state, redo_callback) })
        && unsafe {
            hirari_undo_manager_record(
                state,
                name.as_ptr(),
                name.len(),
                undo_callback,
                redo_callback,
                hirari_undo_manager_timestamp_ms(),
                coalesce,
            )
        };
    if !recorded {
        unsafe {
            hirari_undo_manager_discard_native_callback(state, undo_callback);
            hirari_undo_manager_discard_native_callback(state, redo_callback);
        }
        return false;
    }
    post_undo_log(
        0,
        if perform { "UNDO | PERFORMED | " } else { "UNDO | RECORDED | " },
        &name,
    );
    true
}

/// Move one step through history, invoking the recorded callbacks. An empty
/// stack is an observable diagnostic, not a silent no-op.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_apply(
    state: *mut c_void,
    redo: bool,
) -> bool {
    let name = undo_top_name(state, redo);
    if !unsafe { hirari_undo_manager_apply_and_invoke(state, redo) } {
        let empty = unsafe { hirari_undo_manager_top_entry_id(state, redo) } == 0;
        let message = match (redo, empty) {
            (true, true) => "REDO_STACK_EMPTY",
            (false, true) => "STACK_EMPTY",
            (true, false) => "REDO_REPLAY_REJECTED",
            (false, false) => "REPLAY_REJECTED",
        };
        post_undo_log(1, "UNDO | ", message);
        return false;
    }
    post_undo_log(0, if redo { "UNDO | REDONE | " } else { "UNDO | UNDONE | " }, &name);
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_live_callback_count(
    state: *const std::ffi::c_void,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).live_callback_ids().len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_clear(state: *mut std::ffi::c_void) {
    let _gate = crate::midi_note_edit::MIDI_EDIT_GATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    unsafe { hirari_undo_manager_clear_locked(state) };
}

/// Clears history without taking the MIDI gate. The caller must hold
/// `MIDI_EDIT_GATE`, which lets project reset clear history and realtime notes
/// as one indivisible control-plane operation.
pub(crate) unsafe fn hirari_undo_manager_clear_locked(state: *mut std::ffi::c_void) {
    let Some(state) = (unsafe { undo_state(state) }) else { return; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    state.undo.clear();
    state.redo.clear();
    state.transaction = None;
    state.pending_callbacks.clear();
    state.native_callbacks.clear();
}
