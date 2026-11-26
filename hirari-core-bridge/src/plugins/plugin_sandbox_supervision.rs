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

#[cfg(any(not(target_os = "linux"), test))]
fn configure_cloexec_pipe(
    descriptors: &mut [i32; 2],
    mut set_close_on_exec: impl FnMut(i32) -> bool,
) -> bool {
    for &fd in descriptors.iter() {
        if !set_close_on_exec(fd) {
            close_fd(descriptors[0]);
            close_fd(descriptors[1]);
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
        configure_cloexec_pipe(descriptors, |fd| {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            flags >= 0 && libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) == 0
        })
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
            libc::POSIX_SPAWN_CLOEXEC_DEFAULT as libc::c_short,
        ) == 0
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn configure_spawn_attributes(_attributes: *mut libc::posix_spawnattr_t) -> bool {
    true
}

/// Install the three stable IPC descriptors, then atomically close every other
/// inherited descriptor in the child. Linux uses close-from; macOS supplies the
/// close policy through `configure_spawn_attributes`. `dup2` runs first so the
/// close policy cannot remove a source before it has been installed at its
/// target.
pub(super) fn configure_spawn_file_actions(
    actions: *mut libc::posix_spawn_file_actions_t,
    control_fd: i32,
    status_fd: i32,
    shared_fd: i32,
) -> bool {
    unsafe {
        libc::posix_spawn_file_actions_adddup2(actions, control_fd, 10) == 0
            && libc::posix_spawn_file_actions_adddup2(actions, status_fd, 11) == 0
            && libc::posix_spawn_file_actions_adddup2(actions, shared_fd, 12) == 0
            && add_closefrom_action(actions)
    }
}

fn add_closefrom_action(actions: *mut libc::posix_spawn_file_actions_t) -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        return libc::posix_spawn_file_actions_addclosefrom_np(actions, 3) == 0;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = actions;
        true
    }
    #[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
    {
        let _ = actions;
        false
    }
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
        assert!(!configure_cloexec_pipe(&mut descriptors, |_| false));
        assert_eq!(descriptors, [-1, -1]);
        for fd in acquired {
            assert_eq!(unsafe { libc::fcntl(fd, libc::F_GETFD) }, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EBADF)
            );
        }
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
