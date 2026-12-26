
use super::*;

/// The worker publishes a heartbeat on every loop iteration, including
/// while idle, so a heartbeat that has not changed for this long means
/// a plug-in callback (state save, archive store, reset) is wedged —
/// a state the requested/completed progress check cannot observe when
/// no audio block is outstanding.
const HEARTBEAT_STALL_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a worker must run stably after a start before the
/// automatic-restart budget is earned back. Without this, cumulative
/// attempts from long-past crashes eventually quarantine a plug-in
/// that has been healthy for many consecutive runs.
const RESTART_BUDGET_STABLE_FOR: Duration = Duration::from_secs(30);

fn heartbeat_stalled(last_change: Instant, now: Instant) -> bool {
    now.duration_since(last_change) > HEARTBEAT_STALL_TIMEOUT
}

fn restart_budget_recoverable(attempts: u32, started_at: Instant, now: Instant) -> bool {
    attempts > 0 && now.duration_since(started_at) > RESTART_BUDGET_STABLE_FOR
}

/// Inline drop-teardown budget: the retry loop below mirrors the old
/// behaviour, but expiry no longer releases anything (round-18 P1-1).
#[cfg(unix)]
const DROP_TEARDOWN_INLINE_TIMEOUT: Duration = Duration::from_secs(2);

/// How long the detached drop finisher polls the drain counters before
/// deliberately leaking the plain resources instead of releasing them
/// under a still-live audio caller. A bounded leak (fds, one mapping,
/// one shm object, possibly one zombie) is strictly better than
/// munmapping under a descheduled thread, which segfaults on resume.
#[cfg(unix)]
const DROP_FINISH_DRAIN_TIMEOUT: Duration = Duration::from_secs(30);

/// Reap budget inside the finisher, separate from its drain budget:
/// reaping never touches the mapping, so it runs first and promptly.
#[cfg(unix)]
const DROP_FINISH_REAP_TIMEOUT: Duration = Duration::from_secs(2);

/// Plain (Send) resources detached from `Control` under its lock by the
/// dropping thread. The worker groups were already SIGKILLed (only for
/// pids probed as still-our-child; see `take_drop_finisher_resources`)
/// and `Control` was inerted, so nothing here can be double-released.
#[cfg(unix)]
struct DropFinisherResources {
    pids: Vec<i32>,
    control_fd: i32,
    status_fd: i32,
    shared_fd: i32,
    shared_name: String,
    mapped: usize,
    mapped_len: usize,
}

#[cfg(unix)]
impl DropFinisherResources {
    fn is_empty(&self) -> bool {
        self.pids.is_empty()
            && self.control_fd < 0
            && self.status_fd < 0
            && self.shared_fd < 0
            && self.mapped == 0
            && self.shared_name.is_empty()
    }

    /// Bounded reap of the (already SIGKILLed) worker groups.
    fn reap_pids(&self) {
        let deadline = Instant::now() + DROP_FINISH_REAP_TIMEOUT;
        let mut remaining = self.pids.clone();
        while !remaining.is_empty() && Instant::now() < deadline {
            remaining.retain(|&pid| {
                !matches!(
                    wait_for_child(pid),
                    ChildWait::Exited | ChildWait::Absent | ChildWait::Failed
                )
            });
            if !remaining.is_empty() {
                usleep(5000);
            }
        }
    }

    /// Close/unlink/unmap. Only called once both drain counters read
    /// zero (see `finish`), mirroring `release_shared`'s ordering for
    /// the mapping itself.
    fn release_plain(&self) {
        close_fd(self.control_fd);
        close_fd(self.status_fd);
        if self.mapped != 0 {
            unsafe {
                libc::munmap(self.mapped as *mut c_void, self.mapped_len);
            }
        }
        close_fd(self.shared_fd);
        if !self.shared_name.is_empty() {
            if let Ok(name) = CString::new(self.shared_name.clone()) {
                unsafe {
                    libc::shm_unlink(name.as_ptr());
                }
            }
        }
    }

    /// Finisher body (detached thread): reap first (mapping-safe), then
    /// poll the retained drain counters until both reach zero, and only
    /// then release. The extractor published `process_alive = false`
    /// before detaching, and an acquirer increments its counter SeqCst
    /// before checking that gate, so zero here means no live caller can
    /// still dereference the mapping — the same predicate as
    /// `wait_for_audio_calls`. On drain timeout the plain resources are
    /// deliberately forgotten (leaked): the mapping and fds stay valid
    /// for any lingering caller and the thread still exits bounded.
    fn finish(self, process_calls: Arc<AtomicU32>, shared_users: Arc<AtomicU32>) {
        self.reap_pids();
        let deadline = Instant::now() + DROP_FINISH_DRAIN_TIMEOUT;
        loop {
            if process_calls.load(Ordering::SeqCst) == 0
                && shared_users.load(Ordering::SeqCst) == 0
            {
                self.release_plain();
                return;
            }
            if Instant::now() >= deadline {
                debug_log(
                    "sandbox drop finisher drain timeout; deliberately leaking \
                     IPC fds/shared mapping instead of releasing under live audio callers",
                );
                std::mem::forget(self);
                return;
            }
            usleep(5000);
        }
    }
}

/// Whether `Control` still holds plain IPC/shared resources whose
/// release must be drain-gated.
#[cfg(unix)]
fn control_has_plain_resources(control: &Control) -> bool {
    !control.mapped.is_null()
        || control.shared_fd >= 0
        || control.control_fd >= 0
        || control.status_fd >= 0
        || !control.shared_name.is_empty()
}include!("start_locked.rs");
include!("stop_locked.rs");


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heartbeat_stall_requires_the_full_timeout_without_change() {
        let start = Instant::now();
        assert!(!heartbeat_stalled(start, start));
        assert!(!heartbeat_stalled(
            start,
            start + HEARTBEAT_STALL_TIMEOUT - Duration::from_millis(1)
        ));
        assert!(heartbeat_stalled(
            start,
            start + HEARTBEAT_STALL_TIMEOUT + Duration::from_millis(1)
        ));
    }

    #[test]
    fn restart_budget_recovers_only_after_a_stable_run() {
        let start = Instant::now();
        // No recorded attempts: nothing to recover, however long it ran.
        assert!(!restart_budget_recoverable(
            0,
            start,
            start + RESTART_BUDGET_STABLE_FOR + Duration::from_secs(60)
        ));
        // Recorded attempts but the run is still short.
        assert!(!restart_budget_recoverable(
            3,
            start,
            start + RESTART_BUDGET_STABLE_FOR - Duration::from_millis(1)
        ));
        // Recorded attempts and a long stable run since this start.
        assert!(restart_budget_recoverable(
            3,
            start,
            start + RESTART_BUDGET_STABLE_FOR + Duration::from_millis(1)
        ));
    }

    // The worker takes the prepared rate as its device rate as-is, while
    // the built-in nodes sharing the chain gate on the shared dsp_limits
    // range, so admission here must refuse out-of-range rates and keep the
    // previously prepared rate instead of reconfiguring the worker to one.
    #[test]
    fn prepare_and_reconfigure_refuse_rates_outside_the_shared_range() {
        let host = new_sandbox_host("unused.clap", 48_000.0, 512, 2, "CLAP");
        assert!(host.prepare(48_000.0, 512));
        for rejected in [
            0.0,
            -1.0,
            100.0,
            7_999.9,
            384_000.1,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert!(!host.prepare(rejected, 512), "{rejected} must be refused");
            assert!(
                !host.reconfigure(rejected, 512),
                "{rejected} must be refused by reconfigure"
            );
            assert_eq!(
                f64::from_bits(host.sample_rate_bits.load(Ordering::Acquire)),
                48_000.0,
                "{rejected} must leave the stored rate untouched"
            );
            assert_eq!(
                f64::from_bits(host.prepared_rate_bits.load(Ordering::Acquire)),
                48_000.0,
                "{rejected} must leave the prepared rate untouched"
            );
        }
        for accepted in [
            crate::dsp_limits::MIN_SAMPLE_RATE,
            44_100.0,
            crate::dsp_limits::MAX_SAMPLE_RATE,
        ] {
            assert!(host.prepare(accepted, 512), "{accepted} must be accepted");
            assert_eq!(
                f64::from_bits(host.sample_rate_bits.load(Ordering::Acquire)),
                accepted
            );
        }
    }

    // The load-time auto-bind writes the host cache (via
    // `set_ara_session`); the worker only ever sees the mailbox, so
    // the cache must seed a fresh mapping before spawn. This pins
    // that seam: an enabled cache publishes session metadata +
    // enabled=1 into the new mapping, a default cache leaves it 0.
    #[cfg(unix)]
    #[test]
    fn ara_session_cache_seeds_the_mailbox_at_shared_memory_creation() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        assert!(host.set_ara_session(true, 240_000, 48_000.0, 2));
        {
            let mut control = lock_control(&host.control);
            assert!(host.create_shared_memory(&mut control));
            assert!(!control.mapped.is_null());
            // SAFETY: create_shared_memory just mapped the block and
            // exclusively owns it before spawn.
            let block = unsafe { &*control.mapped };
            assert_eq!(block.ara_session_enabled.load(Ordering::Acquire), 1);
            assert_eq!(
                block.ara_source_sample_count.load(Ordering::Acquire),
                240_000
            );
            assert_eq!(block.ara_source_channels.load(Ordering::Acquire), 2);
            host.release_shared(&mut control);
        }

        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        let mut control = lock_control(&host.control);
        assert!(host.create_shared_memory(&mut control));
        // SAFETY: see above.
        let block = unsafe { &*control.mapped };
        assert_eq!(block.ara_session_enabled.load(Ordering::Acquire), 0);
        host.release_shared(&mut control);
    }

    // Same seam for the v14 content scale: the setter caches the
    // sanitized bits host-side (no live worker yet), and the fresh
    // mapping must carry them before spawn so the worker forwards
    // the scale at editor attach. A rejected update must not
    // displace the cached bits, and a default cache seeds 0
    // (unknown).
    #[cfg(unix)]
    #[test]
    fn ara_editor_content_scale_cache_seeds_the_mailbox_at_shared_memory_creation() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        assert_eq!(host.set_ara_editor_content_scale(1.5), Some(1.5));
        assert_eq!(host.set_ara_editor_content_scale(f32::NAN), None);
        {
            let mut control = lock_control(&host.control);
            assert!(host.create_shared_memory(&mut control));
            // SAFETY: create_shared_memory just mapped the block and
            // exclusively owns it before spawn.
            let block = unsafe { &*control.mapped };
            assert_eq!(
                block
                    .ara_editor_content_scale_bits
                    .load(Ordering::Acquire),
                1.5f32.to_bits()
            );
            assert_eq!(block.ara_editor_content_scale(), 1.5);
            host.release_shared(&mut control);
        }

        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        let mut control = lock_control(&host.control);
        assert!(host.create_shared_memory(&mut control));
        // SAFETY: see above.
        let block = unsafe { &*control.mapped };
        assert_eq!(block.ara_editor_content_scale(), 0.0);
        host.release_shared(&mut control);
    }

    // Round-21 S1 residual: the contended `Box`-path drop fallback
    // (`teardown_for_drop` WouldBlock) must SIGKILL the worker group
    // from the lock-free pid mirror before deliberately leaking the
    // plain resources, instead of leaving a live worker processing a
    // leaked mapping. The holder thread leaks its control guard
    // (`mem::forget`) so the mutex stays locked -- and the `Box` drop
    // contends -- after the holder exits and its borrow ends.
    #[cfg(unix)]
    #[test]
    fn contended_box_drop_signals_mirrored_worker_group_before_leaking() {
        if !std::path::Path::new("/bin/sleep").exists() {
            return;
        }
        use std::os::unix::process::CommandExt;

        let child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("/bin/sleep must spawn");
        let pid = child.id() as i32;
        // The contended drop path leaks (never reaps); the test reaps
        // the zombie itself during cleanup below.
        std::mem::forget(child);

        let host = new_sandbox_host("unused.clap", 44_100.0, 64, 2, "CLAP");
        // Park the sleep worker like a drain/reap timeout leaves it,
        // publishing the mirror exactly as `start_locked` does at spawn.
        let (shared_name, mapped, control_fd, status_fd, shared_fd) = {
            let mut control = lock_control(&host.control);
            assert!(host.create_shared_memory(&mut control));
            let mut descriptors = [-1_i32; 2];
            assert!(create_cloexec_pipe(&mut descriptors));
            control.control_fd = descriptors[0];
            control.status_fd = descriptors[1];
            control.pid = pid;
            host.worker_pid_mirror.store(pid, Ordering::SeqCst);
            control.unreaped_pids.push(pid);
            control.deferred_release = true;
            assert!(!control.mapped.is_null());
            (
                control.shared_name.clone(),
                control.mapped as usize,
                control.control_fd,
                control.status_fd,
                control.shared_fd,
            )
        };
        assert_eq!(observe_child_exit(pid), ChildWait::Running);

        // Holder thread: lock control, signal readiness, wait for the
        // release, then leak the guard so the mutex stays locked (the
        // `Box` drop below contends) after this thread -- and its
        // borrow of `host` -- ends at scope exit.
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        // Capture `&SandboxHost` (Sync) rather than `&host.control`:
        // `Mutex<Control>` is not Sync (the mapped raw pointer), while
        // the host itself carries the unsafe Sync impl. The channels
        // move into the closure (`Receiver` is not Sync either).
        let host_ref = &*host;
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let guard = lock_control(&host_ref.control);
                let _ = ready_tx.send(());
                let _ = release_rx.recv_timeout(Duration::from_secs(10));
                std::mem::forget(guard);
            });
            ready_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("holder thread must acquire the control lock");
            release_tx.send(()).expect("holder must receive release");
        });

        let started = Instant::now();
        drop(host);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "contended Box drop must return promptly"
        );

        // The mirrored worker group was SIGKILLed: the pid is now a
        // zombie (`Exited` under `WNOWAIT`) or already gone, never
        // still running.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if matches!(
                observe_child_exit(pid),
                ChildWait::Exited | ChildWait::Absent
            ) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "contended Box drop must signal mirrored worker pid {pid}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        // The plain resources leaked deliberately: the mapping is
        // still mapped/valid and the shm object still linked.
        let block = unsafe { &*(mapped as *const SharedAudioBlock) };
        assert_eq!(
            block.protocol_version.load(Ordering::Acquire),
            AUDIO_BLOCK_PROTOCOL_VERSION,
            "contended Box drop must leak (not munmap) the shared mapping"
        );
        let name = CString::new(shared_name.clone()).expect("shared-memory name must be valid");
        let fd = unsafe { libc::shm_open(name.as_ptr(), libc::O_RDWR, 0) };
        assert!(fd >= 0, "contended Box drop must not unlink the shm object");
        close_fd(fd);

        // Cleanup of the deliberately leaked plain resources and the
        // zombie, so the test does not pollute later tests.
        unsafe {
            libc::munmap(mapped as *mut c_void, std::mem::size_of::<SharedAudioBlock>());
        }
        close_fd(control_fd);
        close_fd(status_fd);
        close_fd(shared_fd);
        if let Ok(name) = CString::new(shared_name.clone()) {
            unsafe {
                libc::shm_unlink(name.as_ptr());
            }
        }
        let reap_deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match wait_for_child(pid) {
                ChildWait::Exited | ChildWait::Absent => break,
                _ => {
                    assert!(Instant::now() < reap_deadline, "leaked zombie pid {pid} must reap");
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
        assert_eq!(wait_for_child(pid), ChildWait::Absent);
    }
}
