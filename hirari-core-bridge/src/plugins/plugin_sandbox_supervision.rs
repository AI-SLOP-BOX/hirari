//! Process-supervision primitives shared by the plugin worker lifecycle.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ChildWait {
    Running,
    Exited,
    Interrupted,
    Absent,
    Failed,
}

fn classify_wait_result(result: i32, child: i32, error: i32) -> ChildWait {
    if result == child {
        ChildWait::Exited
    } else if result == 0 {
        ChildWait::Running
    } else {
        match error {
            libc::EINTR => ChildWait::Interrupted,
            libc::ECHILD => ChildWait::Absent,
            _ => ChildWait::Failed,
        }
    }
}

pub(super) fn wait_for_child(child: i32) -> ChildWait {
    let mut status = 0;
    let result = unsafe { libc::waitpid(child, &mut status, libc::WNOHANG) };
    let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    classify_wait_result(result, child, error)
}

/// Signal the worker's whole process group. The worker is spawned as a
/// group leader (`POSIX_SPAWN_SETPGROUP` with pgid 0), so `-child` targets
/// the leader and any descendants it spawned. While the leader is our
/// unreaped zombie that pid/pgid is still reserved to us, so the group
/// signal cannot hit an unrelated process. If the group is already gone
/// (`ESRCH`) fall back to signalling the leader alone.
pub(super) fn signal_child_group(child: i32, signal: i32) -> bool {
    if child <= 0 {
        return false;
    }
    if unsafe { libc::kill(-child, signal) } == 0 {
        return true;
    }
    let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    error == libc::ESRCH && unsafe { libc::kill(child, signal) } == 0
}

/// Observe whether the child has exited without reaping it, mirroring
/// `observe_probe_child` in `amekit-plugin-catalog`'s
/// `plugin_catalog_scan.rs` (including its
/// Linux/macOS `si_pid` split). `WNOWAIT` keeps the zombie — and therefore
/// its pid/pgid reservation — in place so a subsequent group signal stays
/// aimed at our own process group.
pub(super) fn observe_child_exit(child: i32) -> ChildWait {
    if child <= 0 {
        return ChildWait::Absent;
    }
    // Zeroed so the no-event `WNOHANG` reply (pid 0) does not read
    // uninitialized `siginfo` storage.
    let mut information = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
    loop {
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                child as libc::id_t,
                information.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == 0 {
            let information = unsafe { information.assume_init() };
            #[cfg(target_os = "linux")]
            // SAFETY: waitid initialized the SIGCHLD payload on success.
            let pid = unsafe { information.si_pid() };
            #[cfg(not(target_os = "linux"))]
            let pid = information.si_pid;
            return if pid == 0 {
                ChildWait::Running
            } else {
                ChildWait::Exited
            };
        }
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        return match error.raw_os_error() {
            Some(libc::ECHILD) => ChildWait::Absent,
            _ => ChildWait::Failed,
        };
    }
}

/// The close callback is injected so tests can assert the cleanup order
/// without racing other tests for descriptor numbers.
#[cfg(any(not(target_os = "linux"), test))]
fn configure_cloexec_pipe(
    descriptors: &mut [i32; 2],
    mut set_close_on_exec: impl FnMut(i32) -> bool,
    mut close: impl FnMut(i32),
) -> bool {
    for &fd in descriptors.iter() {
        if !set_close_on_exec(fd) {
            close(descriptors[0]);
            close(descriptors[1]);
            *descriptors = [-1, -1];
            return false;
        }
    }
    true
}

pub(super) fn create_cloexec_pipe(descriptors: &mut [i32; 2]) -> bool {
    // Callers also clean up on failure. Publish -1 before cleanup so a
    // partially acquired pipe can never have its descriptor numbers closed a
    // second time after another thread reuses them.
    *descriptors = [-1, -1];
    #[cfg(target_os = "linux")]
    unsafe {
        if libc::pipe2(descriptors.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            *descriptors = [-1, -1];
            return false;
        }
        return true;
    }
    #[cfg(not(target_os = "linux"))]
    unsafe {
        if libc::pipe(descriptors.as_mut_ptr()) != 0 {
            *descriptors = [-1, -1];
            return false;
        }
        configure_cloexec_pipe(
            descriptors,
            |fd| {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                flags >= 0 && libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) == 0
            },
            |fd| close_fd(fd),
        )
    }
}

/// On macOS, close-on-exec-by-default provides the child-side equivalent of
/// Linux's close-from action. File actions below explicitly retain the three
/// stable IPC descriptors.
#[cfg(target_os = "macos")]
pub(super) fn configure_spawn_attributes(attributes: *mut libc::posix_spawnattr_t) -> bool {
    unsafe {
        libc::posix_spawnattr_setflags(
            attributes,
            (libc::POSIX_SPAWN_CLOEXEC_DEFAULT as libc::c_short)
                | (libc::POSIX_SPAWN_SETPGROUP as libc::c_short),
        ) == 0
            && libc::posix_spawnattr_setpgroup(attributes, 0) == 0
    }
}

#[cfg(target_os = "linux")]
pub(super) fn configure_spawn_attributes(attributes: *mut libc::posix_spawnattr_t) -> bool {
    unsafe {
        libc::posix_spawnattr_setflags(attributes, libc::POSIX_SPAWN_SETPGROUP as libc::c_short)
            == 0
            && libc::posix_spawnattr_setpgroup(attributes, 0) == 0
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn configure_spawn_attributes(_attributes: *mut libc::posix_spawnattr_t) -> bool {
    true
}

/// Install the three stable IPC descriptors, then close every other inherited
/// descriptor in the child. macOS supplies the close policy through
/// `configure_spawn_attributes`: `POSIX_SPAWN_CLOEXEC_DEFAULT` preserves the
/// dup2 targets while closing everything else. Linux has no equivalent
/// attribute, and a `closefrom` file action runs in order — after the dup2 it
/// would erase the freshly installed IPC descriptors, so the child closes an
/// explicit range around the live sources first, then dup2 installs the stable
/// descriptors, then the original sources are closed.
pub(super) fn configure_spawn_file_actions(
    actions: *mut libc::posix_spawn_file_actions_t,
    control_fd: i32,
    status_fd: i32,
    shared_fd: i32,
) -> bool {
    #[cfg(target_os = "linux")]
    unsafe {
        let sources = [control_fd, status_fd, shared_fd];
        let max_fd = highest_open_descriptor().max(1023);
        for fd in 3..=max_fd {
            if sources.contains(&fd) {
                continue;
            }
            if libc::posix_spawn_file_actions_addclose(actions, fd) != 0 {
                return false;
            }
        }
        if !(libc::posix_spawn_file_actions_adddup2(actions, control_fd, 10) == 0
            && libc::posix_spawn_file_actions_adddup2(actions, status_fd, 11) == 0
            && libc::posix_spawn_file_actions_adddup2(actions, shared_fd, 12) == 0)
        {
            return false;
        }
        // The dup2 targets now own the IPC descriptors; drop the sources once
        // each (duplicate sources must not trigger a second, failing close).
        for (index, source) in sources.iter().copied().enumerate() {
            if sources[..index].contains(&source) {
                continue;
            }
            if libc::posix_spawn_file_actions_addclose(actions, source) != 0 {
                return false;
            }
        }
        true
    }
    #[cfg(not(target_os = "linux"))]
    unsafe {
        libc::posix_spawn_file_actions_adddup2(actions, control_fd, 10) == 0
            && libc::posix_spawn_file_actions_adddup2(actions, status_fd, 11) == 0
            && libc::posix_spawn_file_actions_adddup2(actions, shared_fd, 12) == 0
    }
}

#[cfg(target_os = "linux")]
fn highest_open_descriptor() -> i32 {
    // A descriptor opened by a racing thread above the observed maximum could
    // leak into the worker; the floor keeps the common case fully covered even
    // when /proc is unavailable.
    std::fs::read_dir("/proc/self/fd")
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter_map(|name| name.parse::<i32>().ok())
                .max()
                .unwrap_or(2)
        })
        .unwrap_or(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    #[test]
    fn wait_result_distinguishes_interruption_from_a_missing_child() {
        assert_eq!(classify_wait_result(42, 42, 0), ChildWait::Exited);
        assert_eq!(classify_wait_result(0, 42, 0), ChildWait::Running);
        assert_eq!(
            classify_wait_result(-1, 42, libc::EINTR),
            ChildWait::Interrupted
        );
        assert_eq!(
            classify_wait_result(-1, 42, libc::ECHILD),
            ChildWait::Absent
        );
        assert_eq!(
            classify_wait_result(-1, 42, libc::EINVAL),
            ChildWait::Failed
        );
    }

    #[test]
    fn spawn_pipes_are_created_with_close_on_exec() {
        let mut descriptors = [-1_i32; 2];
        assert!(create_cloexec_pipe(&mut descriptors));
        for fd in descriptors {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            assert!(flags >= 0);
            assert_ne!(flags & libc::FD_CLOEXEC, 0, "fd {fd}");
        }
        close_fd(descriptors[0]);
        close_fd(descriptors[1]);
    }

    #[test]
    fn failed_pipe_configuration_closes_once_and_resets_slots() {
        let mut descriptors = [-1_i32; 2];
        assert!(create_cloexec_pipe(&mut descriptors));
        let acquired = descriptors;
        // The real close is injected: asserting on live descriptor numbers
        // would race with other tests in this binary that allocate new fds
        // into the just-closed range.
        let mut closed = Vec::new();
        assert!(!configure_cloexec_pipe(
            &mut descriptors,
            |_| false,
            |fd| closed.push(fd)
        ));
        assert_eq!(descriptors, [-1, -1]);
        assert_eq!(closed, acquired.to_vec());
        close_fd(acquired[0]);
        close_fd(acquired[1]);
    }

    #[test]
    fn spawn_actions_preserve_ipc_and_close_other_inherited_descriptors() {
        let mut pipes = [-1_i32; 2];
        assert!(create_cloexec_pipe(&mut pipes));
        let source = duplicate_spawn_source(pipes[0]);
        assert!(source >= 0, "duplicate spawn source");
        let flags = unsafe { libc::fcntl(source, libc::F_GETFD) };
        assert!(flags >= 0);
        assert_ne!(flags & libc::FD_CLOEXEC, 0, "spawn source must be CLOEXEC");

        let mut actions = std::mem::MaybeUninit::<libc::posix_spawn_file_actions_t>::uninit();
        assert_eq!(
            unsafe { libc::posix_spawn_file_actions_init(actions.as_mut_ptr()) },
            0
        );
        let actions_ready =
            configure_spawn_file_actions(actions.as_mut_ptr(), source, source, source);
        assert!(actions_ready, "spawn file actions must be available");
        let mut attributes = std::mem::MaybeUninit::<libc::posix_spawnattr_t>::uninit();
        assert_eq!(
            unsafe { libc::posix_spawnattr_init(attributes.as_mut_ptr()) },
            0
        );
        let attributes_ready = configure_spawn_attributes(attributes.as_mut_ptr());
        assert!(attributes_ready, "spawn attributes must be available");

        let script = CString::new(format!(
            "test -e /dev/fd/10 && test -e /dev/fd/11 && test -e /dev/fd/12 && test ! -e /dev/fd/{source}"
        ))
        .unwrap();
        let shell = CString::new("/bin/sh").unwrap();
        let option = CString::new("-c").unwrap();
        let mut argv = [
            shell.as_ptr() as *mut libc::c_char,
            option.as_ptr() as *mut libc::c_char,
            script.as_ptr() as *mut libc::c_char,
            std::ptr::null_mut(),
        ];
        let mut child = -1;
        let spawned = unsafe {
            libc::posix_spawn(
                &mut child,
                shell.as_ptr(),
                actions.as_ptr(),
                attributes.as_ptr(),
                argv.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        unsafe {
            libc::posix_spawnattr_destroy(attributes.assume_init_mut());
            libc::posix_spawn_file_actions_destroy(actions.assume_init_mut());
        };
        close_fd(source);
        close_fd(pipes[0]);
        close_fd(pipes[1]);
        assert_eq!(
            spawned,
            0,
            "posix_spawn failed: {}",
            std::io::Error::from_raw_os_error(spawned)
        );
        assert!(child > 0);

        let mut status = 0;
        let waited = loop {
            let result = unsafe { libc::waitpid(child, &mut status, 0) };
            if result == child {
                break true;
            }
            if result < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            break false;
        };
        assert!(waited, "failed to reap spawn-action test child");
        assert!(libc::WIFEXITED(status));
        assert_eq!(libc::WEXITSTATUS(status), 0, "inherited fd was not closed");
    }
}
