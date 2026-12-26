

impl SandboxHost {


    /// ARA editor size handshake (protocol v14): `(preferred_width,
    /// preferred_height, requested_width, requested_height,
    /// content_scale, resize_requested)` published by the worker;
    /// all zero/false when no mailbox is mapped or no view was
    /// created. `content_scale` is the host-published scale
    /// sanitized to 0.0 when unset. `resize_requested` is the
    /// worker's resize-dirty flag: the worker raises it (with
    /// Release ordering, after the requested size) from
    /// `IPlugFrame::resizeView`; the host clears it via
    /// `ack_ara_editor_resize` after observing the request.
    pub(in crate::plugin_sandbox_host) fn ara_editor_size_state(
        &self,
    ) -> (u32, u32, u32, u32, f32, bool) {
        let Some(access) = self.acquire_shared_access() else {
            return (0, 0, 0, 0, 0.0, false);
        };
        // SAFETY: `access` pins the mapping for these reads.
        unsafe {
            let block = &*access.ptr;
            (
                block.ara_editor_preferred_width.load(Ordering::Acquire),
                block.ara_editor_preferred_height.load(Ordering::Acquire),
                block.ara_editor_requested_width.load(Ordering::Acquire),
                block.ara_editor_requested_height.load(Ordering::Acquire),
                block.ara_editor_content_scale(),
                block.ara_editor_resize_requested.load(Ordering::Acquire) != 0,
            )
        }
    }

    /// Publishes the host window content scale (DPI scale factor)
    /// for the worker's `IPlugViewContentScaleSupport` forwarding.
    /// Mirrors `set_ara_editor_parent_handle` exactly: the sanitized
    /// value is cached host-side so every future worker start seeds
    /// its fresh mapping with the bits before spawn, and written
    /// into a running worker's mailbox for its next editor attach.
    /// Returns the sanitized scale actually published, or `None`
    /// when the input is rejected (non-finite or outside
    /// `0.25..=8.0`), in which case the previously published scale
    /// is kept untouched. Publishing a scale never resizes anything
    /// host-side and never restarts the worker: the worker forwards
    /// the bits to scale-supporting views at attach time, and
    /// sizing ownership stays with the plug-in (see the v14
    /// handshake in mailbox.rs).
    pub(in crate::plugin_sandbox_host) fn set_ara_editor_content_scale(
        &self,
        scale: f32,
    ) -> Option<f32> {
        let scale = sanitize_ara_editor_content_scale(scale)?;
        {
            let mut cache = lock_control(&self.ara_session);
            cache.editor_content_scale_bits = scale.to_bits();
        }
        if let Some(access) = self.acquire_shared_access() {
            // SAFETY: `access` pins the mapping for this write.
            unsafe {
                (*access.ptr)
                    .ara_editor_content_scale_bits
                    .store(scale.to_bits(), Ordering::Release)
            };
        }
        Some(scale)
    }

    /// Acknowledges the worker's pending editor resize request.
    /// Ack semantics (matching the worker's v14 `resizeView`
    /// writes): the dirty flag `ara_editor_resize_requested` is
    /// cleared, and the requested width/height are kept as the
    /// last-known plug-in request — they are diagnostics of what
    /// the plug-in last asked for, not a queue to drain, and the
    /// next `resizeView` overwrites them before re-raising dirty.
    /// Returns false when no live worker mailbox is mapped (nothing
    /// to ack; a fresh mapping always starts with dirty cleared).
    /// A `resizeView` racing the clear re-raises the flag after
    /// storing its size, so no request is lost.
    pub(in crate::plugin_sandbox_host) fn ack_ara_editor_resize(&self) -> bool {
        let Some(access) = self.acquire_shared_access() else {
            return false;
        };
        // SAFETY: `access` pins the mapping for this write.
        unsafe {
            (*access.ptr)
                .ara_editor_resize_requested
                .store(0, Ordering::Release)
        };
        true
    }

    /// Records the host native parent handle for editor-view attach.
    /// Cached host-side and re-seeded into every fresh mapping (the
    /// attach itself happens when the worker binds/loads).
    pub(in crate::plugin_sandbox_host) fn set_ara_editor_parent_handle(&self, handle: u64) -> bool {
        {
            let mut cache = lock_control(&self.ara_session);
            cache.editor_parent_handle = handle;
        }
        if let Some(access) = self.acquire_shared_access() {
            // SAFETY: `access` pins the mapping for this write.
            unsafe {
                (*access.ptr)
                    .ara_editor_parent_handle
                    .store(handle, Ordering::Release)
            };
        }
        true
    }

    /// The host-cached parent handle (see the setter): 0 = no offer.
    /// Read by the editor-close transaction to snapshot the offer
    /// before clearing it, so a close whose detach restart fails can
    /// restore the exact previous handle instead of stranding the
    /// slot with a cleared offer it never asked to drop.
    pub(in crate::plugin_sandbox_host) fn ara_editor_parent_handle(&self) -> u64 {
        lock_control(&self.ara_session).editor_parent_handle
    }

    /// Whether the worker attached its native editor view.
    pub(in crate::plugin_sandbox_host) fn ara_editor_view_attached(&self) -> bool {
        let Some(access) = self.acquire_shared_access() else {
            return false;
        };
        // SAFETY: `access` pins the mapping for this read.
        unsafe {
            (*access.ptr)
                .ara_editor_view_attached
                .load(Ordering::Acquire)
                != 0
        }
    }

    /// Whether a harvest request is currently armed in the mailbox
    /// (batch 454): the worker clears the flag after harvesting, so
    /// pollers can tell "in flight" from "idle" without re-arming.
    pub(in crate::plugin_sandbox_host) fn ara_harvest_requested(&self) -> bool {
        let Some(access) = self.acquire_shared_access() else {
            return false;
        };
        // SAFETY: `access` pins the mapping for this read.
        unsafe {
            (*access.ptr)
                .ara_harvest_requested
                .load(Ordering::Acquire)
                != 0
        }
    }

    /// Asks the worker to harvest the plug-in's analyzed note segments
    /// into the mailbox staging snapshot on its next process block.
    pub(in crate::plugin_sandbox_host) fn request_ara_harvest(&self) -> bool {
        let Some(access) = self.acquire_shared_access() else {
            return false;
        };
        // SAFETY: `access` pins the mapping for this write.
        unsafe {
            (*access.ptr)
                .ara_harvest_requested
                .store(1, Ordering::Release)
        };
        true
    }

    /// Copies the latest harvested note-segment snapshot. Returns the
    /// number of segments copied (also the snapshot count when the
    /// caller's buffer is large enough).
    pub(in crate::plugin_sandbox_host) fn copy_ara_note_segments(
        &self,
        out: &mut [AraNoteSegmentStaging],
    ) -> u32 {
        let Some(access) = self.acquire_shared_access() else {
            return 0;
        };
        // SAFETY: `access` pins the mapping; the worker publishes the
        // count with Release after writing the staging planes.
        let shared = unsafe { &*access.ptr };
        let count = shared
            .ara_note_segment_count
            .load(Ordering::Acquire)
            .min(MAX_ARA_NOTE_SEGMENTS as u32) as usize;
        let copied = count.min(out.len());
        out[..copied].copy_from_slice(&shared.ara_note_segments[..copied]);
        copied as u32
    }

    pub(in crate::plugin_sandbox_host) fn set_state(&self, data: &[u8]) -> bool {
        let mut control = lock_control(&self.control);
        let mut state = lock_control(&self.state);
        let _transition = TransitionGuard::enter(&self.state_transition);
        self.last_state_error
            .store(STATE_ERROR_NONE_CODE, Ordering::Release);
        self.set_state_locked(&mut control, &mut state, data)
    }

    pub(in crate::plugin_sandbox_host) fn get_state(&self) -> Vec<u8> {
        let mut control = lock_control(&self.control);
        let mut state = lock_control(&self.state);
        let _transition = TransitionGuard::enter(&self.state_transition);
        self.last_state_error
            .store(STATE_ERROR_NONE_CODE, Ordering::Release);
        self.get_state_locked(&mut control, &mut state)
    }

    pub(in crate::plugin_sandbox_host) fn state_error_code(&self) -> u8 {
        self.last_state_error.load(Ordering::Acquire)
    }

    pub(in crate::plugin_sandbox_host) fn wait_for_audio_calls(&self) -> bool {
        for _ in 0..1000 {
            if self.process_calls.load(Ordering::SeqCst) == 0
                && self.shared_users.load(Ordering::SeqCst) == 0
            {
                return true;
            }
            usleep(100);
        }
        false
    }

    pub(in crate::plugin_sandbox_host) fn shared_ptr(&self) -> Option<*mut SharedAudioBlock> {
        let shared = self.shared();
        if shared.is_null() {
            None
        } else {
            Some(shared)
        }
    }

    pub(in crate::plugin_sandbox_host) fn set_state_locked(
        &self,
        control: &mut Control,
        state: &mut StateControl,
        data: &[u8],
    ) -> bool {
        if !self.is_alive() {
            self.last_state_error
                .store(STATE_ERROR_UNAVAILABLE, Ordering::Release);
            return false;
        }
        if data.len() > MAX_STATE_BYTES {
            self.last_state_error
                .store(STATE_ERROR_OVERSIZE, Ordering::Release);
            return false;
        }
        if !self.wait_for_audio_calls() {
            self.last_state_error
                .store(STATE_ERROR_TIMEOUT, Ordering::Release);
            return false;
        }
        // Do not create an exclusive reference to the shared block until all
        // audio calls that could access it have drained. `state_transition`
        // is already set by the caller, so new audio calls will leave before
        // dereferencing the mapping while this control operation proceeds.
        let Some(shared_ptr) = self.shared_ptr() else {
            self.last_state_error
                .store(STATE_ERROR_UNAVAILABLE, Ordering::Release);
            return false;
        };
        // SAFETY: `control` serializes unmapping, and the transition gate plus
        // the completed drain above excludes concurrent host audio access.
        let shared = unsafe { &mut *shared_ptr };
        let completed = shared.state_completed_sequence.load(Ordering::Acquire);
        if shared.state_request_sequence.load(Ordering::Acquire) != completed {
            self.last_state_error
                .store(STATE_ERROR_BUSY, Ordering::Release);
            return false;
        }
        let context = state.generation;
        if !context.valid() {
            self.last_state_error
                .store(STATE_ERROR_VERSION, Ordering::Release);
            return false;
        }
        shared.state[..data.len()].copy_from_slice(data);
        shared
            .state_size
            .store(data.len() as u32, Ordering::Relaxed);
        shared
            .state_version
            .store(STATE_PROTOCOL_VERSION, Ordering::Relaxed);
        shared
            .state_checksum
            .store(state_checksum(data), Ordering::Relaxed);
        shared
            .state_project_generation
            .store(context.project, Ordering::Relaxed);
        shared
            .state_plugin_generation
            .store(context.plugin, Ordering::Relaxed);
        shared
            .state_audio_generation
            .store(context.audio, Ordering::Relaxed);
        shared
            .state_generation
            .store(context.state, Ordering::Relaxed);
        shared.state_mode.store(2, Ordering::Relaxed);
        shared.state_result.store(0, Ordering::Relaxed);
        shared
            .state_error
            .store(STATE_ERROR_NONE_CODE, Ordering::Relaxed);
        state.sequence = state.sequence.wrapping_add(1);
        shared
            .state_request_sequence
            .store(state.sequence, Ordering::Release);
        let ok = self.wait_for_state(control, shared, state.sequence, false);
        let generation_ok = ok
            && shared.state_project_generation.load(Ordering::Acquire) == context.project
            && shared.state_plugin_generation.load(Ordering::Acquire) == context.plugin
            && shared.state_audio_generation.load(Ordering::Acquire) == context.audio
            && shared.state_generation.load(Ordering::Acquire) == context.state;
        let checksum_ok = generation_ok
            && shared.state_error.load(Ordering::Acquire) == STATE_ERROR_NONE
            && shared.state_checksum.load(Ordering::Acquire) == state_checksum(data);
        if checksum_ok {
            state.cache.clear();
            state.cache.extend_from_slice(data);
        }
        if !checksum_ok {
            let worker_error = shared.state_error.load(Ordering::Acquire);
            self.last_state_error.store(
                if worker_error == STATE_ERROR_NONE {
                    STATE_ERROR_TIMEOUT
                } else {
                    worker_error
                },
                Ordering::Release,
            );
        }
        checksum_ok
    }

    pub(in crate::plugin_sandbox_host) fn get_state_locked(
        &self,
        control: &mut Control,
        state: &mut StateControl,
    ) -> Vec<u8> {
        if !self.is_alive() {
            self.last_state_error
                .store(STATE_ERROR_UNAVAILABLE, Ordering::Release);
            return state.cache.clone();
        }
        if !self.wait_for_audio_calls() {
            self.last_state_error
                .store(STATE_ERROR_TIMEOUT, Ordering::Release);
            return state.cache.clone();
        }
        // See `set_state_locked`: `state_transition` prevents new audio calls
        // from touching shared memory, and existing calls must drain before
        // this exclusive reference is formed.
        let Some(shared_ptr) = self.shared_ptr() else {
            self.last_state_error
                .store(STATE_ERROR_UNAVAILABLE, Ordering::Release);
            return state.cache.clone();
        };
        // SAFETY: `control` serializes unmapping, and the transition gate plus
        // the completed drain above excludes concurrent host audio access.
        let shared = unsafe { &mut *shared_ptr };
        let completed = shared.state_completed_sequence.load(Ordering::Acquire);
        if shared.state_request_sequence.load(Ordering::Acquire) != completed {
            self.last_state_error
                .store(STATE_ERROR_BUSY, Ordering::Release);
            return state.cache.clone();
        }
        shared.state_size.store(0, Ordering::Relaxed);
        shared.state_version.store(0, Ordering::Relaxed);
        shared.state_mode.store(1, Ordering::Relaxed);
        shared.state_result.store(0, Ordering::Relaxed);
        shared
            .state_error
            .store(STATE_ERROR_NONE_CODE, Ordering::Relaxed);
        state.sequence = state.sequence.wrapping_add(1);
        shared
            .state_request_sequence
            .store(state.sequence, Ordering::Release);
        if !self.wait_for_state(control, shared, state.sequence, true) {
            self.last_state_error
                .store(STATE_ERROR_TIMEOUT, Ordering::Release);
            return state.cache.clone();
        }
        let size = shared.state_size.load(Ordering::Acquire) as usize;
        if size > MAX_STATE_BYTES {
            self.last_state_error
                .store(STATE_ERROR_OVERSIZE, Ordering::Release);
            return state.cache.clone();
        }
        let state_vec = shared.state[..size].to_vec();
        let worker_error = shared.state_error.load(Ordering::Acquire);
        let validation_error = validate_state(
            &state_vec,
            shared.state_version.load(Ordering::Acquire),
            shared.state_checksum.load(Ordering::Acquire),
        );
        if validation_error != STATE_ERROR_NONE || worker_error != STATE_ERROR_NONE {
            self.last_state_error.store(
                if worker_error != STATE_ERROR_NONE {
                    worker_error
                } else {
                    validation_error
                },
                Ordering::Release,
            );
            return state.cache.clone();
        }
        state.cache = state_vec.clone();
        state_vec
    }

    pub(in crate::plugin_sandbox_host) fn wait_for_state(
        &self,
        control: &mut Control,
        shared: &SharedAudioBlock,
        sequence: u64,
        allow_empty: bool,
    ) -> bool {
        for _ in 0..5000 {
            if !self.is_alive() {
                return false;
            }
            if sequence_reached(
                shared.state_completed_sequence.load(Ordering::Acquire),
                sequence,
            ) {
                let result = shared.state_result.load(Ordering::Acquire) != 0;
                return result
                    && (allow_empty
                        || shared.state_size.load(Ordering::Acquire) as usize <= MAX_STATE_BYTES);
            }
            usleep(1000);
        }
        // The worker may still be blocked inside a vendor state callback. It
        // must leave the graph, but unmapping here would race the unwinding
        // control call, so only kill; the serialized teardown path reaps.
        // Kill the whole process group (the worker may have spawned helpers
        // of its own), but deliberately do not reap here: this call runs on
        // the unwinding control path and the serialized teardown owns the
        // waitpid / shared-memory release.
        self.failure.store(FAILURE_PROCESS_HUNG, Ordering::Release);
        self.process_alive.store(false, Ordering::SeqCst);
        #[cfg(unix)]
        if control.pid > 0 {
            signal_child_group(control.pid, libc::SIGKILL);
        }
        false
    }

}
