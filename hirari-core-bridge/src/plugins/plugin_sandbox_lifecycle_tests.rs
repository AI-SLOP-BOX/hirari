use super::*;

#[cfg(unix)]
fn new_test_host() -> Box<SandboxHost> {
    SandboxHost::new("unused.clap".to_owned(), 44_100.0, 64, 2, "CLAP".to_owned())
}

#[cfg(unix)]
#[test]
fn stop_with_blocked_audio_calls_defers_release_and_retry_clears_it() {
    let host = new_test_host();
    let mut control = lock_control(&host.control);
    // Simulate an audio call that never drains within the bounded wait.
    host.process_calls.fetch_add(1, Ordering::SeqCst);
    let started = Instant::now();
    host.stop_locked(&mut control);
    let elapsed = started.elapsed();
    host.process_calls.fetch_sub(1, Ordering::SeqCst);

    assert!(
        elapsed < Duration::from_secs(2),
        "stop_locked must use the bounded drain, took {elapsed:?}"
    );
    assert!(control.deferred_release, "drain timeout must defer");
    assert_eq!(host.failure(), FAILURE_PROCESS_HUNG);

    assert!(host.retry_deferred_locked(&mut control));
    assert!(!control.deferred_release);
    assert_eq!(control.pid, -1);
}

#[cfg(unix)]
#[test]
fn unreaped_retry_reaps_a_group_leader_sleep_process() {
    if !std::path::Path::new("/bin/sleep").exists() {
        return;
    }
    use std::os::unix::process::CommandExt;

    let host = new_test_host();
    let mut control = lock_control(&host.control);
    let child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .expect("/bin/sleep must spawn");
    let pid = child.id() as i32;
    // The retry path reaps via waitpid; forget the std handle so its drop
    // cannot wait on the same child a second time.
    std::mem::forget(child);
    assert_eq!(
        unsafe { libc::getpgid(pid) },
        pid,
        "sleep must be its own process-group leader"
    );
    control.unreaped_pids.push(pid);
    control.deferred_release = true;

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut cleared = false;
    while Instant::now() < deadline {
        if host.retry_deferred_locked(&mut control) {
            cleared = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if !cleared {
        signal_child_group(pid, libc::SIGKILL);
    }
    assert!(cleared, "deferred retry never reaped pid {pid}");
    assert!(control.unreaped_pids.is_empty());
    assert!(!control.deferred_release);
    assert_eq!(control.pid, -1);
    assert_eq!(wait_for_child(pid), ChildWait::Absent);
}

#[cfg(unix)]
#[test]
fn poll_health_defers_then_cleans_up_after_audio_calls_drain() {
    let host = new_test_host();
    let mut control = lock_control(&host.control);
    assert!(host.create_shared_memory(&mut control));
    assert!(control.shared_fd >= 0);
    control.deferred_release = true;
    host.process_calls.fetch_add(1, Ordering::SeqCst);

    // Draining is blocked: the top-of-function deferred retry must defer
    // and leave the mapping alone.
    assert!(!host.poll_health_locked(&mut control));
    assert!(control.deferred_release);
    assert!(control.shared_fd >= 0, "deferred poll must not release");

    host.process_calls.fetch_sub(1, Ordering::SeqCst);
    assert!(!host.poll_health_locked(&mut control));
    assert!(!control.deferred_release);
    assert_eq!(control.pid, -1);
    assert_eq!(control.shared_fd, -1, "retry must release shared memory");
    assert!(control.mapped.is_null());
}

#[cfg(unix)]
#[test]
fn drop_reaps_an_unreaped_worker_and_releases_shared_memory() {
    if !std::path::Path::new("/bin/sleep").exists() {
        return;
    }
    use std::os::unix::process::CommandExt;

    let host = new_test_host();
    let child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .expect("/bin/sleep must spawn");
    let pid = child.id() as i32;
    // Dropping the std handle must not wait on a child the host reaps.
    std::mem::forget(child);

    let shared_name = {
        let mut control = lock_control(&host.control);
        assert!(host.create_shared_memory(&mut control));
        let mut descriptors = [-1_i32; 2];
        assert!(create_cloexec_pipe(&mut descriptors));
        control.control_fd = descriptors[0];
        control.status_fd = descriptors[1];
        // Park the sleep worker exactly like a drain/reap timeout in
        // `stop_locked` leaves it: pid still recorded, release deferred.
        control.pid = pid;
        control.unreaped_pids.push(pid);
        control.deferred_release = true;
        // Read the parked pid through the guard already held: calling
        // a locking accessor here would re-lock the non-reentrant
        // control mutex on this thread and deadlock (this is exactly
        // how the first version of this test hung the full suite).
        assert_eq!(control.pid, pid);
        control.shared_name.clone()
    };
    assert_eq!(host.worker_pid(), pid);

    // No start/poll_health tick will ever run on this host again; the
    // Drop teardown alone must reap the worker and unlink the shm.
    drop(host);

    assert_eq!(
        wait_for_child(pid),
        ChildWait::Absent,
        "drop must reap the parked worker pid {pid}"
    );
    let name = CString::new(shared_name).expect("shared-memory name must be valid");
    let fd = unsafe { libc::shm_open(name.as_ptr(), libc::O_RDWR, 0) };
    assert_eq!(fd, -1, "drop must release the shared-memory object");
    assert_eq!(
        std::io::Error::last_os_error().kind(),
        std::io::ErrorKind::NotFound
    );
}

#[test]
fn shared_memory_is_mapped_and_marked_close_on_exec() {
    let host = SandboxHost::new("unused.clap".to_owned(), 44_100.0, 64, 2, "CLAP".to_owned());
    let mut control = lock_control(&host.control);
    assert!(host.create_shared_memory(&mut control));
    assert!(control.shared_fd >= 0);
    assert!(!control.mapped.is_null());
    let flags = unsafe { libc::fcntl(control.shared_fd, libc::F_GETFD) };
    assert!(flags >= 0);
    assert_ne!(flags & libc::FD_CLOEXEC, 0);

    let name = control.shared_name.clone();
    host.release_shared(&mut control);
    assert_eq!(control.shared_fd, -1);
    assert!(control.mapped.is_null());
    let name = CString::new(name).expect("shared-memory name must be valid");
    let fd = unsafe { libc::shm_open(name.as_ptr(), libc::O_RDWR, 0) };
    assert_eq!(fd, -1, "released shared-memory object must be unlinked");
    assert_eq!(
        std::io::Error::last_os_error().kind(),
        std::io::ErrorKind::NotFound
    );
}
