include!("part_001.rs");
include!("part_002.rs");
include!("part_003.rs");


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
    include!("part_004.rs");
    include!("part_005.rs");
}
