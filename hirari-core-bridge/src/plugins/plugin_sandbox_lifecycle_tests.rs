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

/// Park a `/bin/sleep` group leader plus a fresh mapping/fd pair on
/// `host` exactly like a drain/reap timeout in `stop_locked` leaves it
/// (pid recorded, release deferred). Returns (pid, shared_name, mapped).
#[cfg(unix)]
fn park_sleep_worker(host: &SandboxHost) -> (i32, String, usize) {
    use std::os::unix::process::CommandExt;

    let child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .expect("/bin/sleep must spawn");
    let pid = child.id() as i32;
    // Dropping the std handle must not wait on a child the host reaps.
    std::mem::forget(child);

    let mut control = lock_control(&host.control);
    assert!(host.create_shared_memory(&mut control));
    let mut descriptors = [-1_i32; 2];
    assert!(create_cloexec_pipe(&mut descriptors));
    control.control_fd = descriptors[0];
    control.status_fd = descriptors[1];
    control.pid = pid;
    control.unreaped_pids.push(pid);
    control.deferred_release = true;
    let mapped = control.mapped as usize;
    let shared_name = control.shared_name.clone();
    assert!(!control.mapped.is_null());
    (pid, shared_name, mapped)
}

/// Poll (bounded) until the parked worker is reaped and the shm object
/// is unlinked. Used by the detached-finisher drop tests, where the
/// release legitimately completes after the dropping call returns.
#[cfg(unix)]
fn wait_for_reaped_and_unlinked(pid: i32, shared_name: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let reaped = wait_for_child(pid) == ChildWait::Absent;
        let name = CString::new(shared_name).expect("shared-memory name must be valid");
        let fd = unsafe { libc::shm_open(name.as_ptr(), libc::O_RDWR, 0) };
        if fd >= 0 {
            close_fd(fd);
        }
        if reaped && fd == -1 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

// Round-18 P1-1(a): a live audio caller (counters bumped via the same
// seam as `stop_with_blocked_audio_calls...`, standing in for a
// descheduled thread holding `SharedAccess`/`AudioAccess`) must keep
// the mapping valid across `drop(host)`. The inline bounded drain
// expires, so the plain resources detach to the finisher; only after
// the counters drain does it reap/unlink/munmap.
#[cfg(unix)]
#[test]
fn drop_with_live_audio_caller_defers_munmap_until_drain() {
    if !std::path::Path::new("/bin/sleep").exists() {
        return;
    }

    let host = new_test_host();
    let (pid, shared_name, mapped) = park_sleep_worker(&host);
    // Retained counter clones: the caller stand-in decrements these
    // allocations even after the host Box is gone (the finisher polls
    // the same allocations).
    let process_calls = Arc::clone(&host.process_calls);
    let shared_users = Arc::clone(&host.shared_users);
    process_calls.fetch_add(1, Ordering::SeqCst);
    shared_users.fetch_add(1, Ordering::SeqCst);

    let started = Instant::now();
    drop(host);
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(5),
        "inline drop teardown must stay bounded, took {elapsed:?}"
    );

    // The descheduled caller's mapping must still be valid: reading it
    // here is exactly the resume access that used to segfault when the
    // inline deadline munmapped under the live guard.
    let block = unsafe { &*(mapped as *const SharedAudioBlock) };
    assert_eq!(
        block.protocol_version.load(Ordering::Acquire),
        AUDIO_BLOCK_PROTOCOL_VERSION,
        "drop must not munmap while an audio caller is live"
    );
    let name = CString::new(shared_name.clone()).expect("shared-memory name must be valid");
    let fd = unsafe { libc::shm_open(name.as_ptr(), libc::O_RDWR, 0) };
    assert!(fd >= 0, "drop must not unlink shm while an audio caller is live");
    close_fd(fd);

    // Caller finishes and drops its guards (counter decrement).
    process_calls.fetch_sub(1, Ordering::SeqCst);
    shared_users.fetch_sub(1, Ordering::SeqCst);

    assert!(
        wait_for_reaped_and_unlinked(pid, &shared_name),
        "finisher must reap pid {pid} and unlink shm after drain"
    );
    assert_eq!(
        wait_for_child(pid),
        ChildWait::Absent,
        "parked worker pid {pid} must be reaped by the finisher"
    );
}

// Round-18 P2-6(b): control lock held on another thread while the Arc
// (production) drop trigger runs. `teardown_for_drop_arc` must return
// promptly (no blocking lock on the dropping thread, no bitwise
// transfer of the live `Mutex<Control>`), and the finisher owning the
// `Arc` clone must lock safely afterwards and reap/release.
#[cfg(unix)]
#[test]
fn drop_teardown_arc_with_contended_control_lock_reaps_worker_via_finisher() {
    if !std::path::Path::new("/bin/sleep").exists() {
        return;
    }

    let host: Arc<SandboxHost> = Arc::from(new_test_host());
    let (pid, shared_name, _mapped) = park_sleep_worker(&host);

    // Holder thread: lock_control, signal readiness, wait for release.
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let holder_host = Arc::clone(&host);
    let holder = std::thread::spawn(move || {
        let _guard = lock_control(&holder_host.control);
        let _ = ready_tx.send(());
        let _ = release_rx.recv();
    });
    ready_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("holder thread must acquire the control lock");

    // Drop trigger while contended: must not block and must not touch
    // the locked Control bitwise.
    let started = Instant::now();
    host.teardown_for_drop_arc();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "contended Arc drop trigger must return promptly, took {elapsed:?}"
    );

    // Let the holder finish; the finisher can now lock safely.
    release_tx.send(()).expect("holder must receive release");
    holder.join().expect("holder thread must finish");

    assert!(
        wait_for_reaped_and_unlinked(pid, &shared_name),
        "finisher must reap pid {pid} and unlink shm after contended drop"
    );
    assert_eq!(
        wait_for_child(pid),
        ChildWait::Absent,
        "parked worker pid {pid} must be reaped via the Arc finisher"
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
