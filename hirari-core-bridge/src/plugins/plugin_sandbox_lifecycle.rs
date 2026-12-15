//! Worker lifecycle: start/stop, sandbox spawn, parameter replay, restart,
//! reconfigure and recovery policy, split out of plugin_sandbox_host.rs.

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
}

impl SandboxHost {
    pub(crate) fn start(&self) -> bool {
        let mut control = lock_control(&self.control);
        if !self.start_locked(&mut control) {
            return false;
        }
        // Lifecycle replay: a restarted worker starts silent, so the cached
        // control values are pushed back before audio resumes.
        self.recovery_failed.store(false, Ordering::Release);
        self.consecutive_overruns.store(0, Ordering::Release);
        if self.replay_parameters() {
            return true;
        }
        self.recovery_failed.store(true, Ordering::Release);
        self.stop_locked(&mut control);
        false
    }

    #[cfg(not(unix))]
    pub(crate) fn start_locked(&self, _control: &mut Control) -> bool {
        self.failure
            .store(FAILURE_UNSUPPORTED_PLATFORM, Ordering::Release);
        false
    }

    #[cfg(unix)]
    pub(crate) fn start_locked(&self, control: &mut Control) -> bool {
        self.failure.store(FAILURE_NONE, Ordering::Release);
        if control.plugin_path.is_empty() {
            self.failure
                .store(FAILURE_INVALID_PLUGIN_PATH, Ordering::Release);
            return false;
        }
        // Direct sandbox users share the registry's admission boundary.
        // Built-in protocol URIs are resolved by the worker and are exempt.
        if !control.plugin_path.starts_with("builtin://") {
            let expected = match control.requested_format.as_str() {
                "vst3" | "VST3" => "VST3",
                "au" | "AU" => "AU",
                "clap" | "CLAP" => "CLAP",
                _ => "",
            };
            if !crate::plugin_admission::safe_candidate(Path::new(&control.plugin_path), expected) {
                self.failure
                    .store(FAILURE_INVALID_PLUGIN_PATH, Ordering::Release);
                return false;
            }
        }
        if self.is_alive() {
            return false;
        }
        // A previous teardown that timed out draining audio calls (or
        // reaping its worker) still owns the shared mapping / fds. Finish
        // that release before creating anything new; starting on top of
        // the deferred state would leak or double-release it.
        if !self.retry_deferred_locked(control) {
            if self.failure() == FAILURE_NONE {
                self.failure.store(FAILURE_PROCESS_HUNG, Ordering::Release);
            }
            return false;
        }
        let Some(helper_path) = resolve_helper_path() else {
            self.failure
                .store(FAILURE_MISSING_HELPER, Ordering::Release);
            return false;
        };

        if !self.create_shared_memory(control) {
            self.release_shared(control);
            self.close_ipc_fds(control);
            self.failure.store(FAILURE_SPAWN_FAILED, Ordering::Release);
            return false;
        }

        let mut parent_to_child = [-1i32; 2];
        let mut child_to_parent = [-1i32; 2];
        if !create_cloexec_pipe(&mut parent_to_child) || !create_cloexec_pipe(&mut child_to_parent)
        {
            debug_log(format!(
                "IPC pipe setup failed: {}",
                std::io::Error::last_os_error()
            ));
            self.close_pipes(&mut parent_to_child, &mut child_to_parent);
            self.release_shared(control);
            self.close_ipc_fds(control);
            self.failure.store(FAILURE_SPAWN_FAILED, Ordering::Release);
            return false;
        }

        // Move child-bound sources above the stable target descriptors so a
        // dup2 cannot clobber a later source that the actions still need.
        let spawn_control_fd = duplicate_spawn_source(parent_to_child[0]);
        let spawn_status_fd = duplicate_spawn_source(child_to_parent[1]);
        let spawn_shared_fd = duplicate_spawn_source(control.shared_fd);
        if spawn_control_fd < 0 || spawn_status_fd < 0 || spawn_shared_fd < 0 {
            debug_log(format!(
                "spawn descriptor duplication failed: control={spawn_control_fd} status={spawn_status_fd} shared={spawn_shared_fd}: {}",
                std::io::Error::last_os_error()
            ));
            close_fd(spawn_control_fd);
            close_fd(spawn_status_fd);
            close_fd(spawn_shared_fd);
            self.close_pipes(&mut parent_to_child, &mut child_to_parent);
            self.release_shared(control);
            self.close_ipc_fds(control);
            self.failure.store(FAILURE_SPAWN_FAILED, Ordering::Release);
            return false;
        }

        const CONTROL_FD: i32 = 10;
        const STATUS_FD: i32 = 11;
        const SHARED_FD: i32 = 12;
        let mut actions = std::mem::MaybeUninit::<libc::posix_spawn_file_actions_t>::uninit();
        let actions_initialized =
            unsafe { libc::posix_spawn_file_actions_init(actions.as_mut_ptr()) } == 0;
        let mut actions_ready = actions_initialized;
        if actions_ready {
            actions_ready = configure_spawn_file_actions(
                actions.as_mut_ptr(),
                spawn_control_fd,
                spawn_status_fd,
                spawn_shared_fd,
            );
        }
        let mut attributes = std::mem::MaybeUninit::<libc::posix_spawnattr_t>::uninit();
        let attributes_initialized =
            actions_ready && unsafe { libc::posix_spawnattr_init(attributes.as_mut_ptr()) } == 0;
        let mut attributes_ready = attributes_initialized;
        if attributes_ready {
            attributes_ready = configure_spawn_attributes(attributes.as_mut_ptr());
        }

        let format = worker_format(&control.plugin_path, &control.requested_format);
        let mut args: Vec<CString> = Vec::with_capacity(22);
        for value in [
            helper_path.clone(),
            "--plugin".to_string(),
            control.plugin_path.clone(),
            "--format".to_string(),
            format,
            "--control-fd".to_string(),
            CONTROL_FD.to_string(),
            "--status-fd".to_string(),
            STATUS_FD.to_string(),
            "--shared-fd".to_string(),
            SHARED_FD.to_string(),
            "--shared-name".to_string(),
            control.shared_name.clone(),
            "--sample-rate".to_string(),
            // Match the previous std::to_string formatting for helpers that
            // log or compare the activation string.
            format!("{:.6}", control.sample_rate),
            "--min-frames".to_string(),
            "1".to_string(),
            "--max-frames".to_string(),
            control.max_block_size.to_string(),
            "--channels".to_string(),
            control.channels.to_string(),
        ] {
            args.push(CString::new(value).unwrap_or_default());
        }
        let mut argv: Vec<*mut c_char> = args
            .iter()
            .map(|value| value.as_ptr() as *mut c_char)
            .collect();
        argv.push(std::ptr::null_mut());
        let (environment_owned, environment) = spawn_environment();

        let mut child: libc::pid_t = -1;
        let helper_c = CString::new(helper_path).unwrap_or_default();
        let spawn_result = if actions_ready && attributes_ready {
            unsafe {
                libc::posix_spawn(
                    &mut child,
                    helper_c.as_ptr(),
                    actions.as_ptr(),
                    attributes.as_ptr(),
                    argv.as_mut_ptr(),
                    environment.as_ptr(),
                )
            }
        } else {
            libc::EINVAL
        };
        drop(environment_owned);
        debug_log(format!(
            "posix_spawn result={spawn_result} child={child} actions_ready={actions_ready} attributes_ready={attributes_ready}"
        ));
        if attributes_initialized {
            unsafe {
                libc::posix_spawnattr_destroy(attributes.assume_init_mut());
            }
        }
        if actions_initialized {
            unsafe {
                libc::posix_spawn_file_actions_destroy(actions.assume_init_mut());
            }
        }
        close_fd(spawn_control_fd);
        close_fd(spawn_status_fd);
        close_fd(spawn_shared_fd);

        if spawn_result != 0 {
            self.close_pipes(&mut parent_to_child, &mut child_to_parent);
            self.release_shared(control);
            self.close_ipc_fds(control);
            self.failure.store(FAILURE_SPAWN_FAILED, Ordering::Release);
            return false;
        }

        close_fd(parent_to_child[0]);
        close_fd(child_to_parent[1]);
        control.control_fd = parent_to_child[1];
        control.status_fd = child_to_parent[0];
        let flags = unsafe { libc::fcntl(control.status_fd, libc::F_GETFL) };
        if flags >= 0 {
            unsafe { libc::fcntl(control.status_fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
        }
        control.pid = child;
        // Publish the lock-free mirror before the handshake wait: every
        // later failure path (`wait_for_ready` -> `stop_locked`) and the
        // contended drop fallback read the worker pid through it.
        self.worker_pid_mirror.store(child, Ordering::SeqCst);

        let timeout_ms = ready_timeout_ms();
        if !self.wait_for_ready(control, timeout_ms) {
            self.stop_locked(control);
            if self.failure() == FAILURE_NONE {
                self.failure
                    .store(FAILURE_HANDSHAKE_TIMEOUT, Ordering::Release);
            }
            return false;
        }
        // The worker publishes its reported latency before READY, while the
        // host still owns the mapping exclusively.
        let shared = self.shared();
        let latency = if shared.is_null() {
            0
        } else {
            unsafe { (*shared).plugin_latency_samples.load(Ordering::Acquire) }
        };
        self.latency_samples.store(latency, Ordering::Release);

        self.audio_state_mut().reset_for_new_worker();
        self.process_alive.store(true, Ordering::SeqCst);
        let now = Instant::now();
        control.last_heartbeat = 0;
        control.last_completed_sequence = 0;
        control.last_heartbeat_time = now;
        control.last_progress_time = now;
        control.worker_started_at = now;
        true
    }

    #[cfg(unix)]
    pub(crate) fn create_shared_memory(&self, control: &mut Control) -> bool {
        let counter = SHARED_NAME_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
        control.shared_name = format!("/hirari_plugin_{}_{}", std::process::id(), counter);
        let Ok(name) = CString::new(control.shared_name.clone()) else {
            debug_log("shared-memory name is invalid");
            return false;
        };
        // Darwin's shm_open rejects O_CLOEXEC even though open(2) accepts it.
        // Set FD_CLOEXEC immediately after creation, before any spawn can run.
        let fd = unsafe {
            libc::shm_open(
                name.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
                0o600,
            )
        };
        if fd < 0 {
            debug_log(format!(
                "shm_open({}) failed: {}",
                control.shared_name,
                std::io::Error::last_os_error()
            ));
            return false;
        }
        control.shared_fd = fd;
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } != 0 {
            debug_log(format!(
                "shared-memory FD_CLOEXEC setup failed: {}",
                std::io::Error::last_os_error()
            ));
            return false;
        }
        let length = std::mem::size_of::<SharedAudioBlock>();
        if unsafe { libc::ftruncate(fd, length as libc::off_t) } != 0 {
            debug_log(format!(
                "ftruncate({length}) failed: {}",
                std::io::Error::last_os_error()
            ));
            return false;
        }
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            debug_log(format!(
                "mmap({length}) failed: {}",
                std::io::Error::last_os_error()
            ));
            return false;
        }
        let mapped = mapped.cast::<SharedAudioBlock>();
        // Fresh shm is zero-filled; construct the protocol version and the
        // extended-MIDI ring, whose Rust-side layout the worker also uses.
        unsafe {
            (*mapped)
                .protocol_version
                .store(AUDIO_BLOCK_PROTOCOL_VERSION, Ordering::Release);
            let ring = std::ptr::addr_of_mut!((*mapped).extended_midi.bytes).cast::<c_void>();
            hirari_midi_extended_ring_init(ring, RING_STORAGE_BYTES);
            // Seed the cached ARA session request + archive before
            // spawn so the worker binds and restores from them.
            let cache = lock_control(&self.ara_session);
            if cache.enabled {
                (*mapped).set_ara_session(
                    true,
                    cache.sample_count,
                    cache.sample_rate,
                    cache.channels,
                );
            }
            if !cache.archive.is_empty() {
                (*mapped).publish_ara_archive(&cache.archive_id, &cache.archive);
            }
            if cache.editor_parent_handle != 0 {
                (*mapped)
                    .ara_editor_parent_handle
                    .store(cache.editor_parent_handle, Ordering::Relaxed);
            }
            if cache.editor_content_scale_bits != 0 {
                (*mapped)
                    .ara_editor_content_scale_bits
                    .store(cache.editor_content_scale_bits, Ordering::Relaxed);
            }
        }
        control.mapped = mapped;
        control.mapped_len = length;
        self.shared.store(mapped, Ordering::Release);
        true
    }

    pub(crate) fn stop(&self) {
        let mut control = lock_control(&self.control);
        self.stop_locked(&mut control);
    }

    #[cfg(not(unix))]
    pub(crate) fn teardown_for_drop(&self) {
        self.process_alive.store(false, Ordering::SeqCst);
    }

    /// Drop-path teardown for the `&mut self` owner (round-17 P2-2,
    /// hardened in round-18 P1-1/P2-6). Never blocks on the control
    /// lock and never releases fds/mapping while an audio caller may
    /// still hold them:
    ///
    /// - try-lock succeeds (or poisoned): inline bounded teardown; if
    ///   drain/reap outlive the inline budget, the *plain* resources
    ///   are extracted under the lock and handed to the detached
    ///   finisher, which polls the retained `Arc` drain counters and
    ///   releases only after they reach zero (leaking on timeout).
    /// - try-lock contended: another thread holds the control guard.
    ///   Reading `Control` locklessly (the old bitwise `Mutex`
    ///   transfer, which races that guard's unlock/mutations — UB) is
    ///   forbidden. `&mut self` owns no `Arc` to hand to a locking
    ///   finisher, so this path first SIGKILLs the worker group from
    ///   the lock-free `worker_pid_mirror` snapshot (see
    ///   `signal_mirrored_worker_group_for_leaked_drop`) and then
    ///   deliberately leaks the plain resources: fds/mapping/shm are
    ///   simply never closed/unmapped/unlinked, which keeps them valid
    ///   for any lingering caller. The leak is bounded (fds, one
    ///   mapping, one shm object, possibly one zombie) and the worker
    ///   is dead, so paced resources cannot be processed further. The
    ///   production `Arc` path (`teardown_for_drop_arc`, invoked from
    ///   `SandboxNode::drop`) covers contention properly with a
    ///   finisher thread that locks safely on its own thread.
    #[cfg(unix)]
    pub(crate) fn teardown_for_drop(&mut self) {
        self.process_alive.store(false, Ordering::SeqCst);
        match self.control.try_lock() {
            Ok(mut control) => self.drop_teardown_locked(&mut control),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                let mut control = poisoned.into_inner();
                self.drop_teardown_locked(&mut control);
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                self.signal_mirrored_worker_group_for_leaked_drop();
            }
        }
    }

    /// Contended `Box`-path drop fallback (round-21 S1 residual): the
    /// control lock is held by another thread, so `Control` must not be
    /// read, but the plain resources are about to leak while this host
    /// allocation is freed. SIGKILL the worker group from the lock-free
    /// `worker_pid_mirror` snapshot first, so a leaked mapping cannot
    /// keep being processed. The signal is probe-gated: `WNOWAIT`
    /// observation must still report the pid as our running/exited
    /// child (pid/pgid still reserved to us); an `Absent`/`Failed`
    /// probe means the pid was already reaped (and may be reused), so
    /// it is never signalled. Only the current worker is mirrored;
    /// any parked `unreaped_pids` were already SIGKILLed when parked.
    /// The plain fds/mapping/shm still leak deliberately (bounded),
    /// keeping them valid for any lingering caller.
    #[cfg(unix)]
    fn signal_mirrored_worker_group_for_leaked_drop(&self) {
        let pid = self.worker_pid_mirror.load(Ordering::SeqCst);
        if pid <= 0 {
            debug_log(
                "sandbox drop teardown contended on control lock; no mirrored worker pid, \
                 deliberately leaking IPC fds/shared mapping (no-Arc fallback)",
            );
            return;
        }
        match observe_child_exit(pid) {
            ChildWait::Running | ChildWait::Interrupted | ChildWait::Exited => {
                signal_child_group(pid, libc::SIGKILL);
                self.worker_pid_mirror.store(-1, Ordering::SeqCst);
                debug_log(format!(
                    "sandbox drop teardown contended on control lock; \
                     SIGKILLed mirrored worker group pid={pid}, \
                     deliberately leaking IPC fds/shared mapping (no-Arc fallback)"
                ));
            }
            ChildWait::Absent | ChildWait::Failed => {
                debug_log(format!(
                    "sandbox drop teardown contended on control lock; mirrored worker \
                     pid={pid} no longer our child (already reaped/absent), not signalling, \
                     deliberately leaking IPC fds/shared mapping (no-Arc fallback)"
                ));
            }
        }
    }

    /// Production drop trigger (`SandboxNode::drop`, the `Arc` owner).
    /// Clones of this `Arc` keep the host — and with the counter-`Arc`
    /// guards, the drain counters — alive for as long as a finisher
    /// needs them, and a contended lock can be taken safely by blocking
    /// on the finisher's own thread instead of the dropping thread.
    #[cfg(unix)]
    pub(crate) fn teardown_for_drop_arc(self: &Arc<Self>) {
        self.process_alive.store(false, Ordering::SeqCst);
        match self.control.try_lock() {
            Ok(mut control) => self.drop_teardown_locked(&mut control),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                let mut control = poisoned.into_inner();
                self.drop_teardown_locked(&mut control);
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                self.spawn_contended_drop_finisher();
            }
        }
    }

    #[cfg(not(unix))]
    pub(crate) fn teardown_for_drop_arc(self: &Arc<Self>) {
        self.process_alive.store(false, Ordering::SeqCst);
    }

    /// Contended-lock finisher for the `Arc` path: owns an `Arc` clone,
    /// blocks on `lock_control` here (its own thread, so the dropping
    /// thread never waits unbounded), then runs the same bounded
    /// `drop_teardown_locked` — which itself detaches any still-pending
    /// plain resources to the drain-gated finisher. If the thread
    /// cannot spawn, the closure's `Arc` clone drops and the eventual
    /// `Host::Drop` contended fallback leaks instead of racing.
    #[cfg(unix)]
    fn spawn_contended_drop_finisher(self: &Arc<Self>) {
        let host = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("hirari-sandbox-drop-finisher".to_owned())
            .spawn(move || {
                let mut control = lock_control(&host.control);
                host.drop_teardown_locked(&mut control);
            });
        if spawned.is_err() {
            debug_log("sandbox contended drop finisher spawn failed; resources leak via Drop fallback");
        }
    }

    /// True while any release must not run inline: a deferred/unreaped
    /// teardown is pending, or plain resources exist while audio calls
    /// have not drained (`process_calls`/`shared_users` nonzero).
    #[cfg(unix)]
    fn drop_resources_pending(&self, control: &Control) -> bool {
        control.deferred_release
            || !control.unreaped_pids.is_empty()
            || control.pid > 0
            || (control_has_plain_resources(control) && !self.audio_calls_drained())
    }

    /// Extract the plain resources from `control` (caller holds its
    /// lock; `process_alive` already published false), inerting the
    /// control so a later field drop / inline pass cannot double-
    /// release. Only pids probed with `WNOWAIT` as still our child
    /// (running or zombie, hence pid/pgid still reserved to us) are
    /// SIGKILLed and handed to the finisher for reaping; a pid already
    /// reaped by an earlier retry is excluded, so pid reuse can never
    /// turn this into signalling an unrelated process group.
    #[cfg(unix)]
    fn take_drop_finisher_resources(
        &self,
        control: &mut Control,
    ) -> DropFinisherResources {
        let mut candidates: Vec<i32> = Vec::new();
        if control.pid > 0 {
            candidates.push(control.pid);
        }
        for &pid in &control.unreaped_pids {
            if pid > 0 && !candidates.contains(&pid) {
                candidates.push(pid);
            }
        }
        let mut pids = Vec::new();
        for pid in candidates {
            match observe_child_exit(pid) {
                ChildWait::Running | ChildWait::Interrupted | ChildWait::Exited => {
                    signal_child_group(pid, libc::SIGKILL);
                    pids.push(pid);
                }
                ChildWait::Absent | ChildWait::Failed => {}
            }
        }
        if !control.mapped.is_null() {
            self.shared.store(std::ptr::null_mut(), Ordering::Release);
        }
        let resources = DropFinisherResources {
            pids,
            control_fd: std::mem::replace(&mut control.control_fd, -1),
            status_fd: std::mem::replace(&mut control.status_fd, -1),
            shared_fd: std::mem::replace(&mut control.shared_fd, -1),
            shared_name: std::mem::take(&mut control.shared_name),
            mapped: control.mapped as usize,
            mapped_len: control.mapped_len,
        };
        control.mapped = std::ptr::null_mut();
        control.mapped_len = std::mem::size_of::<SharedAudioBlock>();
        control.pid = -1;
        // Clear the mirror under the lock before the finisher reaps the
        // extracted pids (reaping frees the pid for reuse).
        self.worker_pid_mirror.store(-1, Ordering::SeqCst);
        control.deferred_release = false;
        control.unreaped_pids.clear();
        resources
    }

    /// Detach whatever `drop_teardown_locked` could not finish inline
    /// to the plain-resource finisher. Spawn failure drops the closure
    /// (plain ints/pointer): fds/mapping/shm leak deliberately rather
    /// than being released under a live caller.
    #[cfg(unix)]
    fn detach_pending_drop_resources(&self, control: &mut Control) {
        let resources = self.take_drop_finisher_resources(control);
        if resources.is_empty() {
            return;
        }
        let (process_calls, shared_users) = self.drain_counters();
        let spawned = std::thread::Builder::new()
            .name("hirari-sandbox-drop-finisher".to_owned())
            .spawn(move || resources.finish(process_calls, shared_users));
        if spawned.is_err() {
            debug_log(
                "sandbox drop finisher spawn failed; deliberately leaking detached IPC resources",
            );
        }
    }

    #[cfg(unix)]
    fn drop_teardown_locked(&self, control: &mut Control) {
        self.process_alive.store(false, Ordering::SeqCst);
        // Never stopped: run the normal graceful stop first (bounded
        // drain/TERM/KILL/reap). It defers on timeout, which the
        // kill-and-retry block below then finishes.
        if control.pid > 0 && !control.deferred_release && control.unreaped_pids.is_empty() {
            self.stop_locked(control);
        }
        if control.deferred_release || !control.unreaped_pids.is_empty() || control.pid > 0 {
            if control.pid > 0 {
                signal_child_group(control.pid, libc::SIGKILL);
            }
            for index in 0..control.unreaped_pids.len() {
                let pid = control.unreaped_pids[index];
                signal_child_group(pid, libc::SIGKILL);
            }
            // Reuse the deferred machinery (it reaps parked pids, then
            // closes/releases once audio calls have drained), but bound
            // the retries by deadline instead of relying on a later
            // lifecycle tick that will never come. `retry_deferred_locked`
            // only releases after `wait_for_audio_calls` drains — expiry
            // here must NOT fall through to an unconditional release.
            let deadline = Instant::now() + DROP_TEARDOWN_INLINE_TIMEOUT;
            loop {
                if self.retry_deferred_locked(control) {
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
                usleep(5000);
            }
        }
        if self.drop_resources_pending(control) {
            // Not drained (or not reaped) within the inline budget: a
            // descheduled audio caller may still hold `SharedAccess`
            // and dereference the mapping on resume. Detach the plain
            // resources to the finisher, which releases only after the
            // retained counters drain (or leaks, never munmaps live).
            self.detach_pending_drop_resources(control);
            return;
        }
        self.close_ipc_fds(control);
        self.release_shared(control);
        control.pid = -1;
        self.worker_pid_mirror.store(-1, Ordering::SeqCst);
        control.deferred_release = false;
        control.unreaped_pids.clear();
    }

    #[cfg(not(unix))]
    pub(crate) fn stop_locked(&self, _control: &mut Control) {
        self.process_alive.store(false, Ordering::SeqCst);
    }

    /// Finish a teardown that previously timed out. Returns true when
    /// nothing is pending any more: every deferred child has been reaped
    /// and, if a release was deferred, the audio calls have drained and
    /// the IPC/shared-memory release has run.
    #[cfg(unix)]
    pub(crate) fn retry_deferred_locked(&self, control: &mut Control) -> bool {
        if !control.unreaped_pids.is_empty() {
            let mut still_running = false;
            let mut still: Vec<i32> = Vec::new();
            for &pid in &control.unreaped_pids {
                match wait_for_child(pid) {
                    ChildWait::Exited | ChildWait::Absent => {}
                    ChildWait::Running | ChildWait::Interrupted => {
                        still_running = true;
                        still.push(pid);
                    }
                    ChildWait::Failed => still.push(pid),
                }
            }
            control.unreaped_pids = still;
            if still_running
                && self.process_calls.load(Ordering::SeqCst) == 0
                && self.shared_users.load(Ordering::SeqCst) == 0
            {
                for &pid in &control.unreaped_pids {
                    signal_child_group(pid, libc::SIGKILL);
                }
                let mut still: Vec<i32> = Vec::new();
                for &pid in &control.unreaped_pids {
                    match wait_for_child(pid) {
                        ChildWait::Exited | ChildWait::Absent => {}
                        _ => still.push(pid),
                    }
                }
                control.unreaped_pids = still;
            }
        }
        if !control.unreaped_pids.is_empty() {
            return false;
        }
        if !control.deferred_release {
            return true;
        }
        if !self.wait_for_audio_calls() {
            return false;
        }
        self.close_ipc_fds(control);
        self.release_shared(control);
        control.pid = -1;
        self.worker_pid_mirror.store(-1, Ordering::SeqCst);
        control.deferred_release = false;
        true
    }

    #[cfg(unix)]
    pub(crate) fn stop_locked(&self, control: &mut Control) {
        // Publish the stop before touching the mapping. The audio callback
        // observes this flag and leaves without dereferencing shared memory.
        self.process_alive.store(false, Ordering::SeqCst);
        if !self.wait_for_audio_calls() {
            // Bounded drain timed out: audio calls may still touch the
            // mapping, so closing/releasing here would race them. Latch
            // the hang, remember the still-open worker (and kill its whole
            // group so it cannot linger), and defer the release + reap to
            // `retry_deferred_locked` on the next lifecycle tick.
            if self.failure() == FAILURE_NONE {
                self.failure.store(FAILURE_PROCESS_HUNG, Ordering::Release);
            }
            control.deferred_release = true;
            if control.pid > 0 && !control.unreaped_pids.contains(&control.pid) {
                control.unreaped_pids.push(control.pid);
            }
            if control.pid > 0 {
                signal_child_group(control.pid, libc::SIGKILL);
            }
            return;
        }
        if control.control_fd >= 0 {
            let command = [0xA2u8];
            unsafe {
                libc::write(control.control_fd, command.as_ptr().cast(), 1);
            }
            close_fd(control.control_fd);
            control.control_fd = -1;
        }
        if control.pid <= 0 {
            control.deferred_release = false;
            self.worker_pid_mirror.store(-1, Ordering::SeqCst);
            self.process_alive.store(false, Ordering::SeqCst);
            self.close_ipc_fds(control);
            self.release_shared(control);
            return;
        }
        let child = control.pid;
        // Observe without reaping first: even a leader that already exited
        // (unreaped zombie) still reserves its process group, so the group
        // SIGTERM below also reaches any descendants it left behind.
        let mut last_wait = observe_child_exit(child);
        if last_wait != ChildWait::Absent {
            signal_child_group(child, libc::SIGTERM);
            for _ in 0..100 {
                last_wait = observe_child_exit(child);
                if !matches!(last_wait, ChildWait::Running | ChildWait::Interrupted) {
                    break;
                }
                usleep(5000);
            }
        }
        if matches!(last_wait, ChildWait::Running | ChildWait::Interrupted) {
            signal_child_group(child, libc::SIGKILL);
            for _ in 0..100 {
                last_wait = observe_child_exit(child);
                if !matches!(last_wait, ChildWait::Running | ChildWait::Interrupted) {
                    break;
                }
                usleep(5000);
            }
        }
        // Only now that group termination had its chance, reap the leader.
        let mut last_wait = wait_for_child(child);
        for _ in 0..100 {
            if matches!(
                last_wait,
                ChildWait::Exited | ChildWait::Absent | ChildWait::Failed
            ) {
                break;
            }
            usleep(5000);
            last_wait = wait_for_child(child);
        }
        let reaped = matches!(last_wait, ChildWait::Exited | ChildWait::Absent);
        if !reaped {
            if self.failure() == FAILURE_NONE {
                let failure = if last_wait == ChildWait::Failed {
                    FAILURE_PROCESS_FAILED
                } else {
                    FAILURE_PROCESS_EXITED
                };
                self.failure.store(failure, Ordering::Release);
            }
            // Do not forget the child (and do not release the mapping under
            // it): park its pid for `retry_deferred_locked` to reap, then
            // run the deferred close/release once the reap lands.
            if !control.unreaped_pids.contains(&child) {
                control.unreaped_pids.push(child);
            }
            control.deferred_release = true;
            return;
        }
        control.pid = -1;
        self.worker_pid_mirror.store(-1, Ordering::SeqCst);
        control.deferred_release = false;
        self.process_alive.store(false, Ordering::SeqCst);
        self.close_ipc_fds(control);
        self.release_shared(control);
    }

    #[cfg(unix)]
    pub(crate) fn close_ipc_fds(&self, control: &mut Control) {
        close_fd(control.control_fd);
        control.control_fd = -1;
        close_fd(control.status_fd);
        control.status_fd = -1;
    }

    #[cfg(unix)]
    pub(crate) fn close_pipes(
        &self,
        parent_to_child: &mut [i32; 2],
        child_to_parent: &mut [i32; 2],
    ) {
        close_fd(parent_to_child[0]);
        close_fd(parent_to_child[1]);
        close_fd(child_to_parent[0]);
        close_fd(child_to_parent[1]);
        *parent_to_child = [-1, -1];
        *child_to_parent = [-1, -1];
    }

    #[cfg(unix)]
    pub(crate) fn release_shared(&self, control: &mut Control) {
        if !control.mapped.is_null() {
            self.shared.store(std::ptr::null_mut(), Ordering::Release);
            unsafe {
                libc::munmap(control.mapped.cast(), control.mapped_len);
            }
            control.mapped = std::ptr::null_mut();
        }
        close_fd(control.shared_fd);
        control.shared_fd = -1;
        if !control.shared_name.is_empty() {
            if let Ok(name) = CString::new(control.shared_name.clone()) {
                unsafe {
                    libc::shm_unlink(name.as_ptr());
                }
            }
            control.shared_name.clear();
        }
    }

    #[cfg(unix)]
    pub(crate) fn wait_for_ready(&self, control: &mut Control, timeout_ms: i32) -> bool {
        if control.status_fd < 0 {
            return false;
        }
        let mut descriptor = libc::pollfd {
            fd: control.status_fd,
            events: libc::POLLIN | libc::POLLHUP | libc::POLLERR,
            revents: 0,
        };
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(0) as u64);
        let result = loop {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(i32::MAX as u128) as i32;
            let result = unsafe { libc::poll(&mut descriptor, 1, remaining) };
            if result < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                && Instant::now() < deadline
            {
                continue;
            }
            break result;
        };
        debug_log(format!(
            "readiness poll result={result} revents={:#x} pid={}",
            descriptor.revents, control.pid
        ));
        if result <= 0 {
            return false;
        }
        if descriptor.revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            if control.pid > 0 && wait_for_child(control.pid) == ChildWait::Exited {
                self.failure
                    .store(FAILURE_PROCESS_EXITED, Ordering::Release);
            }
            return false;
        }
        if descriptor.revents & libc::POLLIN == 0 {
            return false;
        }
        let mut response = 0u8;
        let read = loop {
            let read =
                unsafe { libc::read(control.status_fd, (&mut response as *mut u8).cast(), 1) };
            if read < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            break read;
        };
        debug_log(format!("readiness read={read} response={response:#x}"));
        if read != 1 {
            return false;
        }
        let failure = match response {
            0xB0 => FAILURE_PLUGIN_LOAD_FAILED,
            0xB1 => FAILURE_PLUGIN_ABI_INVALID,
            0xB2 => FAILURE_PLUGIN_INSTANCE_FAILED,
            0xB3 => FAILURE_SECURITY_SETUP_FAILED,
            0xB4 => FAILURE_PLUGIN_FORMAT_UNSUPPORTED,
            0xAF => FAILURE_PLUGIN_LOAD_FAILED,
            _ => FAILURE_NONE,
        };
        if failure != FAILURE_NONE {
            self.failure.store(failure, Ordering::Release);
        }
        response == 0xA1
    }

    #[cfg(not(unix))]
    pub(crate) fn request_plugin_reset(&self) -> bool {
        false
    }

    pub(crate) fn poll_health(&self) -> bool {
        let mut control = lock_control(&self.control);
        self.poll_health_locked(&mut control)
    }

    #[cfg(not(unix))]
    pub(crate) fn poll_health_locked(&self, _control: &mut Control) -> bool {
        false
    }

    #[cfg(unix)]
    pub(crate) fn poll_health_locked(&self, control: &mut Control) -> bool {
        // A previous teardown may have deferred its release (bounded drain
        // or reap timed out). Retry it first; only fall through to the
        // normal health check once the cleanup has completed.
        if (control.deferred_release || !control.unreaped_pids.is_empty())
            && !self.retry_deferred_locked(control)
        {
            return false;
        }
        let child = control.pid;
        if !self.is_alive() || child <= 0 {
            return false;
        }
        let failure = match observe_child_exit(child) {
            ChildWait::Running => {
                let shared = self.shared();
                if !shared.is_null() {
                    let shared = unsafe { &*shared };
                    let heartbeat = shared.heartbeat.load(Ordering::Acquire);
                    if heartbeat != control.last_heartbeat {
                        control.last_heartbeat = heartbeat;
                        control.last_heartbeat_time = Instant::now();
                    } else if heartbeat_stalled(control.last_heartbeat_time, Instant::now()) {
                        self.failure.store(FAILURE_PROCESS_HUNG, Ordering::Release);
                        self.stop_locked(control);
                        return false;
                    }
                    let requested = shared.request_sequence.load(Ordering::Acquire);
                    let completed = shared.completed_sequence.load(Ordering::Acquire);
                    if completed != control.last_completed_sequence {
                        control.last_completed_sequence = completed;
                        control.last_progress_time = Instant::now();
                    } else if requested != completed
                        && control.last_progress_time.elapsed() > Duration::from_millis(250)
                    {
                        self.failure.store(FAILURE_PROCESS_HUNG, Ordering::Release);
                        self.stop_locked(control);
                        return false;
                    }
                }
                if restart_budget_recoverable(
                    control.restart_attempts,
                    control.worker_started_at,
                    Instant::now(),
                ) {
                    control.restart_attempts = 0;
                    control.worker_started_at = Instant::now();
                }
                return true;
            }
            ChildWait::Interrupted => return true,
            ChildWait::Exited => {
                // The leader is an unreaped zombie: its pid/pgid is still
                // reserved to us, so killing the group is safe and takes
                // any descendants down with it. Reap (bounded) before the
                // pid=-1 handling below; if the reap times out, park the
                // pid in `unreaped_pids` for the deferred retry instead of
                // forgetting it.
                signal_child_group(child, libc::SIGKILL);
                let mut reap_wait = wait_for_child(child);
                for _ in 0..100 {
                    if matches!(
                        reap_wait,
                        ChildWait::Exited | ChildWait::Absent | ChildWait::Failed
                    ) {
                        break;
                    }
                    usleep(5000);
                    reap_wait = wait_for_child(child);
                }
                if !matches!(reap_wait, ChildWait::Exited | ChildWait::Absent) {
                    self.failure
                        .store(FAILURE_PROCESS_EXITED, Ordering::Release);
                    if !control.unreaped_pids.contains(&child) {
                        control.unreaped_pids.push(child);
                    }
                    control.deferred_release = true;
                    return false;
                }
                FAILURE_PROCESS_EXITED
            }
            ChildWait::Absent | ChildWait::Failed => FAILURE_PROCESS_FAILED,
        };
        self.failure.store(failure, Ordering::Release);
        control.pid = -1;
        self.worker_pid_mirror.store(-1, Ordering::SeqCst);
        self.process_alive.store(false, Ordering::SeqCst);
        if !self.wait_for_audio_calls() {
            // Audio calls may still touch the mapping; leave the
            // close/release to the deferred retry on the next tick.
            control.deferred_release = true;
            return false;
        }
        control.deferred_release = false;
        self.close_ipc_fds(control);
        self.release_shared(control);
        false
    }

    pub(crate) fn restart(&self, force: bool) -> bool {
        let mut control = lock_control(&self.control);
        if !self.restart_locked(&mut control, force) {
            return false;
        }
        // A successful explicit restart is the recovery boundary: the
        // quarantine edge and the overrun streak that raced with the old
        // worker's shutdown are cleared here, not by the caller.
        self.clear_recovery_failure();
        if self.failure() == FAILURE_PLUGIN_QUARANTINED {
            control.restart_attempts = 0;
            self.failure.store(FAILURE_NONE, Ordering::Release);
        }
        if self.replay_parameters() {
            return true;
        }
        self.recovery_failed.store(true, Ordering::Release);
        self.stop_locked(&mut control);
        false
    }

    pub(crate) fn restart_locked(&self, control: &mut Control, force: bool) -> bool {
        let mut state = lock_control(&self.state);
        let _transition = TransitionGuard::enter(&self.state_transition);
        if force && self.failure() == FAILURE_PLUGIN_QUARANTINED {
            control.restart_attempts = 0;
            self.failure.store(FAILURE_NONE, Ordering::Release);
        }
        if !force
            && control
                .next_restart_time
                .is_some_and(|next| Instant::now() < next)
        {
            return false;
        }
        if self.is_alive() && !self.poll_health_locked(control) {
            return false;
        }
        let saved = self.get_state_locked(control, &mut state);
        self.stop_locked(control);
        // If the stop (or an earlier teardown) deferred its release, do not
        // count this as a restart attempt and do not arm a backoff for it:
        // the next restart call retries the deferred cleanup first.
        #[cfg(unix)]
        if (control.deferred_release || !control.unreaped_pids.is_empty())
            && !self.retry_deferred_locked(control)
        {
            return false;
        }
        control.restart_attempts = control.restart_attempts.saturating_add(1);
        if !self.start_locked(control) {
            let shift = (control.restart_attempts.saturating_sub(1)).min(8);
            control.next_restart_time =
                Some(Instant::now() + Duration::from_millis(100u64 << shift));
            return false;
        }
        if !saved.is_empty() && !self.set_state_locked(control, &mut state, &saved) {
            self.stop_locked(control);
            self.failure
                .store(FAILURE_PLUGIN_INSTANCE_FAILED, Ordering::Release);
            control.next_restart_time = Some(Instant::now() + Duration::from_secs(30));
            return false;
        }
        control.next_restart_time = None;
        true
    }

    pub(crate) fn auto_restart(&self) -> bool {
        const MAX_AUTOMATIC_RESTARTS: u32 = 5;
        let mut control = lock_control(&self.control);
        if control.restart_attempts >= MAX_AUTOMATIC_RESTARTS {
            self.failure
                .store(FAILURE_PLUGIN_QUARANTINED, Ordering::Release);
            return false;
        }
        if !self.restart_locked(&mut control, false) {
            return false;
        }
        self.clear_recovery_failure();
        if self.replay_parameters() {
            return true;
        }
        self.recovery_failed.store(true, Ordering::Release);
        self.stop_locked(&mut control);
        false
    }

    pub(crate) fn reconfigure(&self, sample_rate: f64, max_block_size: u32) -> bool {
        let mut control = lock_control(&self.control);
        let mut state = lock_control(&self.state);
        let _transition = TransitionGuard::enter(&self.state_transition);
        // Admission uses the shared rate range, matching the effect-chain
        // setter that forwards the stored rate here: the worker takes the
        // rate as its device rate as-is, so an out-of-range rate would run
        // one chain at two rates (built-ins gate on the shared range).
        if !crate::dsp_limits::is_supported_sample_rate(sample_rate)
            || max_block_size == 0
            || max_block_size as usize > MAX_FRAMES
        {
            self.failure
                .store(FAILURE_PROCESS_FAILED, Ordering::Release);
            return false;
        }
        let saved = self.get_state_locked(&mut control, &mut state);
        let was_alive = self.is_alive();
        let previous_sample_rate = control.sample_rate;
        let previous_block_size = control.max_block_size;
        if was_alive {
            self.stop_locked(&mut control);
        }
        control.sample_rate = sample_rate;
        control.max_block_size = max_block_size;
        self.sample_rate_bits
            .store(sample_rate.to_bits(), Ordering::Release);
        if !was_alive {
            return true;
        }
        if !self.start_locked(&mut control) {
            // A rejected format must not strand an otherwise healthy plugin.
            control.sample_rate = previous_sample_rate;
            control.max_block_size = previous_block_size;
            self.sample_rate_bits
                .store(previous_sample_rate.to_bits(), Ordering::Release);
            if self.start_locked(&mut control)
                && !saved.is_empty()
                && !self.set_state_locked(&mut control, &mut state, &saved)
            {
                self.stop_locked(&mut control);
            }
            return false;
        }
        if !saved.is_empty() && !self.set_state_locked(&mut control, &mut state, &saved) {
            self.stop_locked(&mut control);
            self.failure
                .store(FAILURE_PLUGIN_INSTANCE_FAILED, Ordering::Release);
            control.sample_rate = previous_sample_rate;
            control.max_block_size = previous_block_size;
            self.sample_rate_bits
                .store(previous_sample_rate.to_bits(), Ordering::Release);
            if self.start_locked(&mut control)
                && !saved.is_empty()
                && !self.set_state_locked(&mut control, &mut state, &saved)
            {
                self.stop_locked(&mut control);
            }
            return false;
        }
        true
    }

    /// Device-format change for the DSP wrapper. Argument validation, the
    /// unchanged fast path, the parameter replay and the failure latch are all
    /// lifecycle policy and stay on this side of the boundary.
    pub(crate) fn prepare(&self, sample_rate: f64, max_block_size: u32) -> bool {
        if !crate::dsp_limits::is_supported_sample_rate(sample_rate) || max_block_size == 0 {
            self.recovery_failed.store(true, Ordering::Release);
            return false;
        }
        let block_size = max_block_size.min(MAX_FRAMES as u32);
        if f64::from_bits(self.prepared_rate_bits.load(Ordering::Acquire)) == sample_rate
            && self.prepared_block.load(Ordering::Acquire) == block_size
        {
            return true;
        }
        if !self.reconfigure(sample_rate, block_size) {
            self.recovery_failed.store(true, Ordering::Release);
            return false;
        }
        self.prepared_rate_bits
            .store(sample_rate.to_bits(), Ordering::Release);
        self.prepared_block.store(block_size, Ordering::Release);
        if self.is_alive() && !self.replay_parameters() {
            self.recovery_failed.store(true, Ordering::Release);
            self.stop();
            return false;
        }
        self.recovery_failed.store(false, Ordering::Release);
        self.consecutive_overruns.store(0, Ordering::Release);
        true
    }

    pub(crate) fn replay_parameters(&self) -> bool {
        self.parameter_cache
            .visit(|parameter_id, value| self.enqueue_parameter_change(parameter_id, value, 0))
    }

    pub(crate) fn reset_recovery(&self) {
        self.recovery_failed.store(false, Ordering::Release);
        self.consecutive_overruns.store(0, Ordering::Release);
        self.clear_quarantine();
    }

    pub(crate) fn recovery_failed(&self) -> bool {
        self.recovery_failed.load(Ordering::Acquire)
    }

    pub(crate) fn clear_recovery_failure(&self) {
        self.recovery_failed.store(false, Ordering::Release);
        self.consecutive_overruns.store(0, Ordering::Release);
    }

    pub(crate) fn latch_recovery_failure(&self) {
        self.recovery_failed.store(true, Ordering::Release);
    }

    /// Realtime classification of one processed block. Returns the same flag
    /// bits as `hirari_plugin_sandbox_block_outcome`: a run of late blocks or a
    /// failed worker latches the processor, and a dead mailbox invalidates the
    /// input MIDI so it cannot leak into the recovery block.

    pub(in crate::plugin_sandbox_host) fn observe_block(
        &self,
        deadline_missed: bool,
        completed_late: bool,
        produced: bool,
    ) -> u32 {
        if deadline_missed || completed_late {
            self.consecutive_overruns.fetch_add(1, Ordering::AcqRel);
        } else if produced {
            self.consecutive_overruns.store(0, Ordering::Release);
        }
        let mut outcome = 0;
        if !self.recovery_failed() {
            if self.consecutive_overruns.load(Ordering::Acquire)
                >= crate::plugin_sandbox_status_text::CONSECUTIVE_OVERRUN_LIMIT
                || (!produced && self.failure() == FAILURE_PROCESS_FAILED)
            {
                outcome |= crate::plugin_sandbox_status_text::OUTCOME_LATCH_FAILURE;
                self.recovery_failed.store(true, Ordering::Release);
            }
        }
        if !produced
            && matches!(
                self.failure(),
                FAILURE_PLUGIN_QUARANTINED
                    | FAILURE_PROCESS_EXITED
                    | FAILURE_PROCESS_HUNG
                    | FAILURE_PROCESS_FAILED
            )
        {
            outcome |= crate::plugin_sandbox_status_text::OUTCOME_CLEAR_MIDI;
        }
        outcome
    }
}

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
