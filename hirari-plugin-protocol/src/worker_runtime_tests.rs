//! Tests split out of worker_runtime.rs.

use super::*;

#[cfg(target_os = "linux")]
#[test]
fn named_shared_memory_fallback_sets_close_on_exec_after_open() {
    use std::ffi::CString;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_NAME: AtomicU64 = AtomicU64::new(0);
    let name = CString::new(format!(
        "/hirari_worker_fallback_{}_{}",
        std::process::id(),
        NEXT_NAME.fetch_add(1, Ordering::Relaxed)
    ))
    .unwrap();
    let created = unsafe {
        shm_open(
            name.as_ptr(),
            libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
            0o600,
        )
    };
    assert!(created >= 0, "failed to create test shared memory");
    assert_eq!(unsafe { libc::ftruncate(created, 4096) }, 0);

    let reopened = unsafe { open_named_shared_memory(name.as_ptr()) };
    assert!(
        reopened >= 0,
        "failed to reopen test shared memory: {}",
        std::io::Error::last_os_error()
    );
    let flags = unsafe { fcntl(reopened, libc::F_GETFD) };
    assert!(flags >= 0);
    assert_ne!(flags & libc::FD_CLOEXEC, 0);

    unsafe {
        close(reopened);
        close(created);
        libc::shm_unlink(name.as_ptr());
    }
}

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
        match resource {
            RLIMIT_CORE => assert_eq!((limit.current, limit.maximum), (0, 0)),
            RLIMIT_NOFILE => assert_eq!((limit.current, limit.maximum), (32, 64)),
            RLIMIT_AS => assert_eq!((limit.current, limit.maximum), (1024, 4096)),
            _ => panic!("unexpected resource limit"),
        }
        0
    };
    assert!(apply_limits_with(get, set));
}

#[cfg(target_os = "macos")]
#[test]
fn worker_limits_do_not_require_unsupported_address_space_writes() {
    let get = |resource: i32, limit: &mut WorkerRLimit| {
        assert_ne!(resource, RLIMIT_AS, "Darwin rejects RLIMIT_AS writes");
        *limit = WorkerRLimit {
            current: 1024,
            maximum: 4096,
        };
        0
    };
    let set = |resource: i32, limit: &WorkerRLimit| {
        match resource {
            RLIMIT_CORE => assert_eq!((limit.current, limit.maximum), (0, 0)),
            RLIMIT_NOFILE => assert_eq!((limit.current, limit.maximum), (64, 64)),
            _ => panic!("unexpected resource limit"),
        }
        0
    };
    assert!(apply_limits_with(get, set));
}

#[cfg(target_os = "linux")]
#[test]
fn worker_limits_lower_soft_and_hard_limits_to_the_policy_cap() {
    let get = |resource: i32, limit: &mut WorkerRLimit| {
        *limit = match resource {
            RLIMIT_NOFILE => WorkerRLimit {
                current: 1024,
                maximum: 4096,
            },
            RLIMIT_AS => WorkerRLimit {
                current: 3 * 1024 * 1024 * 1024,
                maximum: 4 * 1024 * 1024 * 1024,
            },
            _ => WorkerRLimit {
                current: 0,
                maximum: 0,
            },
        };
        0
    };
    let set = |resource: i32, limit: &WorkerRLimit| {
        match resource {
            RLIMIT_CORE => assert_eq!((limit.current, limit.maximum), (0, 0)),
            RLIMIT_NOFILE => assert_eq!((limit.current, limit.maximum), (64, 64)),
            RLIMIT_AS => assert_eq!(
                (limit.current, limit.maximum),
                (2 * 1024 * 1024 * 1024, 2 * 1024 * 1024 * 1024)
            ),
            _ => panic!("unexpected resource limit"),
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

#[cfg(target_os = "linux")]
#[test]
fn worker_limits_fail_closed_when_address_space_limit_cannot_be_read() {
    let get = |resource: i32, limit: &mut WorkerRLimit| {
        if resource == RLIMIT_AS {
            return -1;
        }
        *limit = WorkerRLimit {
            current: 1024,
            maximum: 4096,
        };
        0
    };
    let set = |resource: i32, limit: &WorkerRLimit| {
        match resource {
            RLIMIT_CORE => assert_eq!((limit.current, limit.maximum), (0, 0)),
            RLIMIT_NOFILE => assert_eq!((limit.current, limit.maximum), (64, 64)),
            RLIMIT_AS => panic!("a failed read must not be followed by a write"),
            _ => panic!("unexpected resource limit"),
        }
        0
    };
    assert!(!apply_limits_with(get, set));
}

#[cfg(target_os = "linux")]
#[test]
fn worker_limits_fail_closed_when_address_space_limit_cannot_be_lowered() {
    let get = |resource: i32, limit: &mut WorkerRLimit| {
        *limit = match resource {
            RLIMIT_NOFILE => WorkerRLimit {
                current: 1024,
                maximum: 4096,
            },
            RLIMIT_AS => WorkerRLimit {
                current: 3 * 1024 * 1024 * 1024,
                maximum: 4 * 1024 * 1024 * 1024,
            },
            _ => WorkerRLimit {
                current: 0,
                maximum: 0,
            },
        };
        0
    };
    let set = |resource: i32, limit: &WorkerRLimit| {
        if resource == RLIMIT_AS {
            assert_eq!(
                (limit.current, limit.maximum),
                (2 * 1024 * 1024 * 1024, 2 * 1024 * 1024 * 1024),
                "both inherited sides must be lowered before the failing write"
            );
            -1
        } else {
            0
        }
    };
    assert!(!apply_limits_with(get, set));
}
