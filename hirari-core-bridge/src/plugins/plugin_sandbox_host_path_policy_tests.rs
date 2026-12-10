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
        // Generic spellings the protocol worker reads first; the
        // catalog probe allowlist forwards these too, so probes and
        // the live worker must agree.
        "AMEKIT_PLUGIN_KIND",
        "AMEKIT_PLUGIN_DEBUG",
        "AMEKIT_PLUGIN_TEST_FAULTS",
        "AMEKIT_PLUGIN_WORKER_CRASH_AFTER_BLOCKS",
        "AMEKIT_PLUGIN_WORKER_DELAY_MS",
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
        // Host-identity spellings stay excluded in generic form too:
        // HOST_BIN is resolved host-side, HOST_PID is injected by the
        // host at spawn (see `spawn_environment`).
        "AMEKIT_PLUGIN_HOST_BIN",
        "AMEKIT_PLUGIN_HOST_PID",
        "AMEKIT_PLUGIN_QUARANTINE_FILE",
        // No generic reader exists for the fixture variables (the
        // fixture plug-in reads only the legacy names in-process), so
        // the AMEKIT_CLAP_FIXTURE_* spellings are not forwarded.
        "AMEKIT_CLAP_FIXTURE_CRASH",
        "AMEKIT_CLAP_FIXTURE_DELAY_MS",
        "AMEKIT_CLAP_FIXTURE_STATE_DELAY_MS",
    ] {
        assert!(
            !plugin_worker_environment_key_allowed(OsStr::new(key)),
            "{key}"
        );
    }
}

#[cfg(unix)]
#[test]
fn configured_helper_path_prefers_generic_then_legacy_then_none() {
    use super::configured_helper_path;

    // The test binary itself is a guaranteed executable path.
    let executable = std::env::current_exe()
        .expect("test binary path")
        .to_string_lossy()
        .into_owned();
    let missing = "/nonexistent/hirari-plugin-host-worker";

    // Generic spelling wins over legacy when both are usable...
    assert_eq!(
        configured_helper_path(Some(executable.as_str()), Some(missing)),
        Some(executable.clone())
    );
    // ...legacy still works alone...
    assert_eq!(
        configured_helper_path(None, Some(executable.as_str())),
        Some(executable.clone())
    );
    // ...an empty generic falls through to legacy...
    assert_eq!(
        configured_helper_path(Some(""), Some(executable.as_str())),
        Some(executable.clone())
    );
    // ...and a stale (non-executable) generic falls through instead
    // of being selected and then failing at spawn.
    assert_eq!(
        configured_helper_path(Some(missing), Some(executable.as_str())),
        Some(executable.clone())
    );
    // Nothing usable configured -> sibling lookup upstream decides.
    assert_eq!(configured_helper_path(None, None), None);
    assert_eq!(configured_helper_path(Some(""), Some("")), None);
    assert_eq!(configured_helper_path(Some(missing), None), None);
}
