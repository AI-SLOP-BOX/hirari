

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
}
