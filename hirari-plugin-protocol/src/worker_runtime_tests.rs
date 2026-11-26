//! Tests split out of worker_runtime.rs.

use super::*;

#[test]
fn parse_error_kinds_report_their_diagnostic() {
    let text = |kind| unsafe {
        core::ffi::CStr::from_ptr(hirari_plugin_worker_parse_error_text(kind))
            .to_str()
            .unwrap()
    };
    assert_eq!(text(1), "missing command-line option value");
    assert_eq!(text(3), "required worker argument is invalid");
    assert_eq!(text(4), "requested plugin format is invalid");
    assert_eq!(text(5), "requested audio configuration is invalid");
    assert_eq!(text(2), "unknown or invalid command-line option");
    assert_eq!(text(0), "unknown or invalid command-line option");
    assert_eq!(text(200), "unknown or invalid command-line option");
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn worker_limits_accept_existing_stricter_limits() {
    let get = |resource: i32, limit: &mut WorkerRLimit| {
        *limit = match resource {
            RLIMIT_NOFILE => WorkerRLimit {
                current: 32,
                maximum: 1024,
            },
            RLIMIT_AS => WorkerRLimit {
                current: 1024,
                maximum: 4096,
            },
            _ => WorkerRLimit {
                current: 0,
                maximum: 0,
            },
        };
        0
    };
    let set = |resource: i32, limit: &WorkerRLimit| {
        if resource == RLIMIT_CORE {
            assert_eq!((limit.current, limit.maximum), (0, 0));
        }
        0
    };
    assert!(apply_limits_with(get, set));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn worker_limits_fail_closed_when_core_limit_cannot_be_set() {
    assert!(!apply_limits_with(|_, _| 0, |_, _| -1));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn worker_limits_fail_closed_when_a_limit_cannot_be_read() {
    let get = |resource: i32, limit: &mut WorkerRLimit| {
        if resource == RLIMIT_NOFILE {
            -1
        } else {
            *limit = WorkerRLimit {
                current: 1024,
                maximum: 4096,
            };
            0
        }
    };
    assert!(!apply_limits_with(get, |_, _| 0));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn worker_limits_fail_closed_when_a_limit_cannot_be_lowered() {
    let get = |resource: i32, limit: &mut WorkerRLimit| {
        *limit = match resource {
            RLIMIT_NOFILE => WorkerRLimit {
                current: 128,
                maximum: 1024,
            },
            RLIMIT_AS => WorkerRLimit {
                current: 1024,
                maximum: 4096,
            },
            _ => WorkerRLimit {
                current: 0,
                maximum: 0,
            },
        };
        0
    };
    let set = |resource: i32, _: &WorkerRLimit| {
        if resource == RLIMIT_NOFILE {
            -1
        } else {
            0
        }
    };
    assert!(!apply_limits_with(get, set));
}
