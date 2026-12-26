

/// Appends a sandboxed bundle while the portable loader hydrates a project:
/// same admission as the interactive insert, but no undo entry and no
/// per-instance structural publish. The loader publishes one structural
/// rebuild for the whole hydration and clears the history as its last step.
///
/// # Safety
/// `host` must be an engine host pointer whose session bag is still live and
/// `path` must be readable for `path_length` bytes.
#[no_mangle]
pub unsafe extern "C" fn hirari_plugin_edit_add_sandboxed_silent(
    host: *mut c_void,
    track_id: u32,
    path: *const u8,
    path_length: usize,
) -> bool {
    if path.is_null() || path_length == 0 {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, path_length) };
    if !unsafe {
        crate::plugin_sandbox_host::hirari_plugin_sandbox_path_supported(
            bytes.as_ptr(),
            bytes.len(),
        )
    } {
        return false;
    }
    insert_plugin(host, track_id, &AppendKind::Sandboxed(bytes), false).is_some()
}

/// Removes a plugin and records one `Remove Plugin` undo entry whose undo
/// re-inserts the captured processor at the same index.
///
/// # Safety
/// `host` must be an engine host pointer whose session bag is still live.
#[no_mangle]
pub unsafe extern "C" fn hirari_plugin_edit_remove(
    host: *mut c_void,
    track_id: u32,
    plugin_index: u32,
) -> bool {
    let removed = chain_edit(host, track_id, |chain, _| {
        let mut bypassed = false;
        let mut parallel = false;
        let mut kind = 0_u32;
        let mut token = 0_u32;
        let applied = unsafe {
            hirari_effect_chain_remove(
                chain,
                plugin_index,
                &mut bypassed,
                &mut parallel,
                &mut kind,
                &mut token,
            )
        };
        (
            applied,
            applied.then_some(CapturedPlugin {
                token,
                bypassed,
                parallel,
            }),
        )
    });
    let Some(Some(snapshot)) = removed else {
        return false;
    };
    record_applied(
        host,
        "Remove Plugin",
        move || replay_restore(host, track_id, plugin_index, snapshot),
        move || replay_remove(host, track_id, plugin_index),
    );
    sync_structural_changes(host);
    true
}
