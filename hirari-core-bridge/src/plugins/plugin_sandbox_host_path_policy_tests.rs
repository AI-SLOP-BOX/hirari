//! Tests split out of plugin_sandbox_host.rs.

use super::supported_bundle_path;

#[test]
fn bundles_are_recognised_case_insensitively() {
    assert!(supported_bundle_path(
        b"/Library/Audio/Plug-Ins/VST3/Test.VST3"
    ));
    assert!(supported_bundle_path(
        b"/Library/Audio/Plug-Ins/Components/Test.component"
    ));
    assert!(supported_bundle_path(b"plugin.clap"));
    assert!(supported_bundle_path(b"builtin://passthrough"));
    assert!(supported_bundle_path(b"BUILTIN://Passthrough"));
}

#[test]
fn unsupported_or_malformed_paths_are_rejected() {
    assert!(!supported_bundle_path(b""));
    assert!(!supported_bundle_path(b"plugin.dll"));
    assert!(!supported_bundle_path(b"plugin.vst3\0trailing"));
    assert!(supported_bundle_path(b".vst3"));
    assert!(!supported_bundle_path(&vec![b'a'; 4097]));
}

#[cfg(unix)]
#[test]
fn plugin_worker_environment_is_allowlisted() {
    use super::plugin_worker_environment_key_allowed;
    use std::ffi::OsStr;

    for key in [
        "HOME",
        "PATH",
        "TMPDIR",
        "XDG_CONFIG_HOME",
        "DISPLAY",
        "HIRARI_PLUGIN_KIND",
        "HIRARI_PLUGIN_DEBUG",
        "HIRARI_PLUGIN_TEST_FAULTS",
        "HIRARI_PLUGIN_WORKER_CRASH_AFTER_BLOCKS",
        "HIRARI_PLUGIN_WORKER_DELAY_MS",
        "HIRARI_CLAP_FIXTURE_CRASH",
        "HIRARI_CLAP_FIXTURE_DELAY_MS",
        "HIRARI_CLAP_FIXTURE_STATE_DELAY_MS",
    ] {
        assert!(
            plugin_worker_environment_key_allowed(OsStr::new(key)),
            "{key}"
        );
    }

    for key in [
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "SSH_AUTH_SOCK",
        "DYLD_INSERT_LIBRARIES",
        "LD_PRELOAD",
        "HIRARI_PLUGIN_HOST_BIN",
        "HIRARI_PLUGIN_HOST_PID",
        "HIRARI_PLUGIN_QUARANTINE_FILE",
    ] {
        assert!(
            !plugin_worker_environment_key_allowed(OsStr::new(key)),
            "{key}"
        );
    }
}
