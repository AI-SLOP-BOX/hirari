include!("control_room_handle.rs");
include!("inject_sandbox_plugin_paths.rs");
include!("paste_track_strip_preset_json.rs");


/// Test fault seam for the sandbox sidecar injection in
/// `save_track_preset_json_in_dir`: when armed on the calling thread,
/// `atomic_replace_preset_file_text` fails as if its temp
/// write/fsync/rename had failed, so a test can drive the full save
/// through the injection-failure branch (which a read-only directory
/// cannot reach — the initial atomic publish needs the directory
/// writable). Thread-local so parallel tests never arm each other;
/// production builds do not carry it.
#[cfg(test)]
thread_local! {
    static SANDBOX_PRESET_INJECTION_FAULT: std::cell::Cell<bool> = const {
        std::cell::Cell::new(false)
    };
}

#[cfg(test)]
mod track_preset_tests {
    include!("preset_temp_dir.rs");
    include!("sandbox_injection_failure_keeps_published_preset_byte_identical.rs");
}
