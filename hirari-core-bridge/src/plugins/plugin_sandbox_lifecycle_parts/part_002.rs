

impl SandboxHost {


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
