

/// Stores the live ARA archive from one slot's worker into caller
/// buffers. Returns the byte count copied (0 on failure/none).
/// `out_id` receives a NUL-terminated truncated copy when non-null.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_store_ara_archive(
    state: *mut c_void,
    slot: usize,
    out_id: *mut c_char,
    id_capacity: u32,
    out_bytes: *mut u8,
    capacity: u32,
) -> u32 {
    let Some(host) = (unsafe { host(state) }) else {
        return 0;
    };
    if out_bytes.is_null() || capacity == 0 {
        return 0;
    }
    let Some(node) = sandbox_slot(host, slot) else {
        return 0;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return 0;
    };
    let Some((id, bytes)) = sandbox.store_ara_archive() else {
        return 0;
    };
    if !out_id.is_null() && id_capacity > 0 {
        let take = (id_capacity as usize - 1).min(id.len());
        unsafe {
            core::ptr::copy_nonoverlapping(id.as_ptr(), out_id as *mut u8, take);
            *out_id.add(take) = 0;
        }
    }
    let copied = bytes.len().min(capacity as usize);
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), out_bytes, copied) };
    copied as u32
}

/// ARA editor-view lifecycle bitmask for one slot: bit0 role object
/// available, bit1 native view created, bit2 selection notified,
/// bit3 native view attached to the host parent window.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_ara_editor_view_state(
    state: *mut c_void,
    slot: usize,
) -> u32 {
    let Some(host) = (unsafe { host(state) }) else {
        return 0;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return 0;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return 0;
    };
    let (available, created, notified) = sandbox.ara_editor_view_state();
    (u32::from(available))
        | (u32::from(created) << 1)
        | (u32::from(notified) << 2)
        | (u32::from(sandbox.ara_editor_view_attached()) << 3)
}

/// ARA editor size handshake (protocol v14) for one slot: preferred
/// and plug-in-requested editor sizes, the host-published content
/// scale, and the worker's resize-dirty flag (`resize_requested`
/// receives 1 while a plug-in resize request awaits ack). Null
/// out-pointers are skipped; returns false when the chain/slot has
/// no sandbox node. Sizing ownership note: the plug-in owns its
/// child window (created inside the host parent at its preferred
/// size); this only surfaces the sizes, it does not resize any host
/// window.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_ara_editor_size(
    state: *mut c_void,
    slot: usize,
    preferred_width: *mut u32,
    preferred_height: *mut u32,
    requested_width: *mut u32,
    requested_height: *mut u32,
    content_scale: *mut f32,
    resize_requested: *mut u8,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    let (preferred_w, preferred_h, requested_w, requested_h, scale, dirty) =
        sandbox.ara_editor_size_state();
    unsafe {
        if !preferred_width.is_null() {
            *preferred_width = preferred_w;
        }
        if !preferred_height.is_null() {
            *preferred_height = preferred_h;
        }
        if !requested_width.is_null() {
            *requested_width = requested_w;
        }
        if !requested_height.is_null() {
            *requested_height = requested_h;
        }
        if !content_scale.is_null() {
            *content_scale = scale;
        }
        if !resize_requested.is_null() {
            *resize_requested = u8::from(dirty);
        }
    }
    true
}

/// Records the host native parent handle for one slot's editor-view
/// attach (X11 Window ID on Linux, NSView pointer on macOS).
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_set_ara_editor_parent(
    state: *mut c_void,
    slot: usize,
    parent_handle: u64,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    sandbox.set_ara_editor_parent_handle(parent_handle)
}

/// Reads the host-cached parent handle for one slot's editor-view
/// attach into `out_parent_handle` (0 = no offer). Returns false
/// when the chain/slot has no sandbox node or the out-pointer is
/// null. The editor-close transaction snapshots the offer through
/// here before clearing it, so a failed detach restart can restore
/// the previous handle exactly.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_ara_editor_parent(
    state: *mut c_void,
    slot: usize,
    out_parent_handle: *mut u64,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    if out_parent_handle.is_null() {
        return false;
    }
    unsafe {
        *out_parent_handle = sandbox.ara_editor_parent_handle();
    }
    true
}

/// Publishes the host window content scale (DPI factor) for one
/// slot's editor view. Mirrors the parent-handle setter: cached
/// host-side and re-seeded into every fresh worker mapping, and
/// written to a live worker's mailbox. Only finite scales in
/// `0.25..=8.0` are accepted (the previous scale is kept otherwise);
/// returns false on rejection or when the slot has no sandbox node.
/// Never restarts the worker and never resizes any host window —
/// the worker forwards accepted scales to
/// `IPlugViewContentScaleSupport` views at attach time.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_set_ara_editor_content_scale(
    state: *mut c_void,
    slot: usize,
    content_scale: f32,
    applied_scale: *mut f32,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    match sandbox.set_ara_editor_content_scale(content_scale) {
        Some(applied) => {
            if !applied_scale.is_null() {
                unsafe { *applied_scale = applied };
            }
            true
        }
        None => false,
    }
}

/// Acknowledges one slot's pending editor resize request: clears
/// the worker's resize-dirty flag in its mailbox while keeping the
/// requested width/height as the last-known plug-in request.
/// Returns false when the slot has no sandbox node or no live
/// worker mailbox is mapped.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_ack_ara_editor_resize(
    state: *mut c_void,
    slot: usize,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    sandbox.ack_ara_editor_resize()
}

/// Restarts one worker. `record_success` distinguishes the explicit user
/// restart from the retry path, which also clears the path's scan-cache fault.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_restart(
    state: *mut c_void,
    slot: usize,
    force: bool,
    record_success: bool,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    if !sandbox.restart(force) {
        return false;
    }
    if record_success {
        let path = {
            let guard = inner_ref(host);
            slot_path(&guard, slot)
        };
        unsafe {
            hirari_plugin_scan_cache_record_success(path.as_ptr(), path.len());
        }
    }
    true
}

/// Polls every worker and restarts the unhealthy ones the caller allows,
/// clearing each recovered path's scan-cache fault exactly as the engine's
/// maintenance pass did.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_maintain(
    state: *mut c_void,
    auto_restart: bool,
) -> u32 {
    let Some(host) = (unsafe { host(state) }) else {
        return 0;
    };
    let mut recovered = 0;
    for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(state as *const _) } {
        let Some(node) = sandbox_slot(host, slot) else {
            continue;
        };
        let Some(sandbox) = node.sandbox_node() else {
            continue;
        };
        if sandbox.poll_health() {
            continue;
        }
        if auto_restart && sandbox.can_auto_retry() && sandbox.auto_restart() {
            let path = {
                let guard = inner_ref(host);
                slot_path(&guard, slot)
            };
            unsafe {
                hirari_plugin_scan_cache_record_success(path.as_ptr(), path.len());
            }
            recovered += 1;
        }
    }
    recovered
}

/// Answers a control caller has for a slot with no live worker.
static STATE_ERROR_UNAVAILABLE_TEXT: &[u8] = b"state-unavailable\0";

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_state_error(
    state: *const c_void,
    slot: usize,
) -> u8 {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return STATE_ERROR_UNAVAILABLE;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return STATE_ERROR_UNAVAILABLE;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return STATE_ERROR_UNAVAILABLE;
    };
    sandbox.state_error_code()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_state_error_text(
    state: *const c_void,
    slot: usize,
) -> *const c_char {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return STATE_ERROR_UNAVAILABLE_TEXT.as_ptr().cast();
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return STATE_ERROR_UNAVAILABLE_TEXT.as_ptr().cast();
    };
    let Some(sandbox) = node.sandbox_node() else {
        return STATE_ERROR_UNAVAILABLE_TEXT.as_ptr().cast();
    };
    sandbox.state_error_text()
}

/// Control/test boundary for validating an isolated worker with a caller-owned
/// block. The normal transport still uses the chain traversal.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_process_sandbox_block(
    state: *mut c_void,
    slot: usize,
    left: *mut f32,
    right: *mut f32,
    frames: u32,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    if left.is_null() || right.is_null() || frames == 0 || frames > SandboxNode::max_frames() {
        return false;
    }
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let planes = [left, right];
    let audio = BlockAudio::new(planes.as_ptr(), 2, frames);
    let midi_state = crate::midi_buffer_ops::hirari_midi_buffer_create();
    let produced = node.process(&audio, 0.0, midi_state);
    unsafe { crate::midi_buffer_ops::hirari_midi_buffer_destroy(midi_state) };
    produced
}

/// Runs one worker block with a caller-supplied MIDI event and returns its last
/// output event as a leaked buffer, freed by `hirari_effect_chain_buffer_free`.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_process_sandbox_midi_block(
    state: *mut c_void,
    slot: usize,
    frames: u32,
    midi_data: *const u8,
    midi_size: usize,
    out_len: *mut usize,
) -> *mut u8 {
    let Some(host) = (unsafe { host(state) }) else {
        return std::ptr::null_mut();
    };
    if midi_data.is_null() || midi_size == 0 || frames == 0 || frames > SandboxNode::max_frames() {
        return std::ptr::null_mut();
    }
    let Some(node) = sandbox_slot(host, slot) else {
        return std::ptr::null_mut();
    };
    let midi_state = crate::midi_buffer_ops::hirari_midi_buffer_create();
    let mut midi = MidiView::new(midi_state);
    if midi_size > SandboxNode::max_payload_bytes() {
        if let Some(sandbox) = node.sandbox_node() {
            sandbox.record_input_midi_rejection();
        }
        unsafe { crate::midi_buffer_ops::hirari_midi_buffer_destroy(midi_state) };
        return std::ptr::null_mut();
    }
    let data = unsafe { std::slice::from_raw_parts(midi_data, midi_size) };
    midi.add(0, data, 0);
    let mut scratch = vec![0_f32; frames as usize * 2];
    let planes = [scratch.as_mut_ptr(), unsafe {
        scratch.as_mut_ptr().add(frames as usize)
    }];
    let audio = BlockAudio::new(planes.as_ptr(), 2, frames);
    let produced = node.process(&audio, 0.0, midi_state);
    let last = if produced && midi.len() >= 2 {
        midi.event(midi.len() - 1)
            .map(|(_, _, bytes)| bytes.to_vec())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    unsafe { crate::midi_buffer_ops::hirari_midi_buffer_destroy(midi_state) };
    leak_bytes(last, out_len)
}

#[cfg(test)]
#[path = "../effect_chain_host_tests.rs"]
mod effect_chain_host_tests;

#[cfg(test)]
mod reclaim_drain_tests {
    use super::*;
    use std::sync::Arc;

    /// The FFI reclaim must fully drain retired nodes once audio
    /// readers have drained, and must keep them alive while a reader
    /// is active. Lock-freedom of the drop itself is by construction
    /// (the guard is released before the retired vec drops); this
    /// asserts the observable drain behaviour through
    /// `hirari_effect_chain_reclaim`.
    #[test]
    fn ffi_reclaim_drains_retired_nodes_only_after_readers_drain() {
        let state = hirari_effect_chain_create();
        assert!(!state.is_null());
        assert!(unsafe { hirari_effect_chain_add_builtin(state, 1, false, false) });
        let host_ref = unsafe { host(state) }.expect("live chain");
        let weak_node = {
            let guard = inner_ref(host_ref);
            Arc::downgrade(&guard.entries[0].node)
        };
        // `clear` moves the entry into `retired` and publishes an empty
        // snapshot, so the node stays alive solely via the retired arc.
        unsafe { clear(state) };
        assert!(
            weak_node.upgrade().is_some(),
            "retired node must stay alive until reclaimed"
        );
        assert!(unsafe {
            crate::effect_chain::hirari_effect_chain_runtime_enter_audio(host_ref.runtime)
        });
        unsafe { hirari_effect_chain_reclaim(state) };
        assert!(
            weak_node.upgrade().is_some(),
            "reclaim must keep retired nodes while audio readers are active"
        );
        unsafe {
            crate::effect_chain::hirari_effect_chain_runtime_leave_audio(host_ref.runtime)
        };
        unsafe { hirari_effect_chain_reclaim(state) };
        assert!(
            weak_node.upgrade().is_none(),
            "reclaim after readers drain must drop the retired nodes"
        );
        unsafe { hirari_effect_chain_destroy(state) };
    }
}
