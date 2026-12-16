//! Parameter/MIDI staging and quarantine state machines for the isolated
//! plugin worker, split out of plugin_sandbox_host.rs.
use super::*;

/// Sanitizes a host-published editor content scale for the v14
/// mailbox bits: only finite values in `0.25..=8.0` are accepted
/// (returned unchanged); anything else — non-finite, non-positive,
/// or out of range — is rejected so the caller keeps the previously
/// published scale (0 bits = unknown on a fresh cache). Values are
/// never clamped into range: an out-of-range report is a caller bug
/// or a transient window-system reading, and silently publishing a
/// different scale than the window has would mislead scale-aware
/// views.
pub(in crate::plugin_sandbox_host) fn sanitize_ara_editor_content_scale(scale: f32) -> Option<f32> {
    if scale.is_finite() && (0.25..=8.0).contains(&scale) {
        Some(scale)
    } else {
        None
    }
}

/// Whether ARA session source metadata may be cached and seeded into a
/// worker mailbox: a non-empty source at a shared-range rate
/// (`dsp_limits`, the range the ARA protocol bind admits) with the
/// mono/stereo channel count the L/R window publisher carries (the
/// publish-window entrance and the session caller both refuse more
/// than 2). The cache is re-seeded into every fresh mapping, so a
/// request outside this range must be refused here rather than
/// cached for every later worker start to bind against.
pub(in crate::plugin_sandbox_host) fn ara_session_metadata_valid(
    sample_count: u64,
    sample_rate: f64,
    channels: u32,
) -> bool {
    sample_count > 0
        && (1..=2).contains(&channels)
        && crate::dsp_limits::is_supported_sample_rate(sample_rate)
}

impl SandboxHost {
    pub(in crate::plugin_sandbox_host) fn remember_parameter(
        &self,
        parameter_id: u32,
        value: f64,
    ) -> bool {
        self.parameter_cache.set(parameter_id, value)
    }

    pub(in crate::plugin_sandbox_host) fn parameter_value(
        &self,
        parameter_id: u32,
        value: &mut f64,
    ) -> bool {
        match self.parameter_cache.get(parameter_id) {
            Some(found) => {
                *value = found;
                true
            }
            None => false,
        }
    }

    pub(in crate::plugin_sandbox_host) fn set_generation_context(
        &self,
        project: u64,
        plugin: u64,
        audio: u64,
        state: u64,
    ) -> bool {
        let context = Generation {
            project,
            plugin,
            audio,
            state,
        };
        if !context.valid() {
            return false;
        }
        let _control = lock_control(&self.control);
        let mut state_lock = lock_control(&self.state);
        state_lock.generation = context;
        true
    }

    pub(in crate::plugin_sandbox_host) fn is_quarantined(&self) -> bool {
        self.failure() == FAILURE_PLUGIN_QUARANTINED
    }

    pub(in crate::plugin_sandbox_host) fn clear_quarantine(&self) {
        let mut control = lock_control(&self.control);
        if self.is_quarantined() {
            control.restart_attempts = 0;
            self.failure.store(FAILURE_NONE, Ordering::Release);
        }
    }

    pub(in crate::plugin_sandbox_host) fn can_retry(&self) -> bool {
        matches!(
            self.failure(),
            FAILURE_PLUGIN_QUARANTINED
                | FAILURE_PROCESS_EXITED
                | FAILURE_PROCESS_HUNG
                | FAILURE_PROCESS_FAILED
                | FAILURE_PLUGIN_LOAD_FAILED
                | FAILURE_PLUGIN_ABI_INVALID
                | FAILURE_PLUGIN_INSTANCE_FAILED
        )
    }

    pub(in crate::plugin_sandbox_host) fn can_auto_retry(&self) -> bool {
        let failure = self.failure();
        failure != FAILURE_NONE && failure != FAILURE_PLUGIN_QUARANTINED && self.can_retry()
    }

    pub(in crate::plugin_sandbox_host) fn enqueue_parameter_change(
        &self,
        parameter_id: u32,
        value: f64,
        sample_offset: u32,
    ) -> bool {
        if !value.is_finite() || sample_offset as usize > MAX_FRAMES {
            return false;
        }
        let write = self.parameters.write.load(Ordering::Relaxed);
        let read = self.parameters.read.load(Ordering::Acquire);
        if write.wrapping_sub(read) >= MAX_PARAMETER_CHANGES as u64 {
            return false;
        }
        let slot = (write % MAX_PARAMETER_CHANGES as u64) as usize;
        // SAFETY: The engine has a single producer for this queue; the index
        // was published after the previous slot write. Only this slot is
        // mutable, so the consumer may hold a shared reference to another slot.
        unsafe {
            *self.parameters.slots[slot].get() = WireParameterChange {
                parameter_id,
                sample_offset,
                value,
            };
        }
        self.parameters
            .write
            .store(write.wrapping_add(1), Ordering::Release);
        true
    }

    pub(in crate::plugin_sandbox_host) fn reset_staged_midi(&self) {
        let Some(_access) = self.acquire_audio_access() else {
            return;
        };
        self.audio_state_mut().pending_midi_count = 0;
    }

    pub(in crate::plugin_sandbox_host) fn stage_input_midi(
        &self,
        sample_offset: u64,
        articulation_id: u8,
        data: &[u8],
        frames: u32,
    ) -> bool {
        let Some(_audio_access) = self.acquire_audio_access() else {
            return false;
        };
        let Some(access) = self.acquire_shared_access() else {
            return false;
        };
        // SAFETY: The access guard keeps the mapping alive until this event is
        // staged and prevents a state transition from overlapping the write.
        let shared = unsafe { &mut *access.ptr };
        let completed = shared.completed_sequence.load(Ordering::Acquire);
        let audio_state = self.audio_state();
        if audio_state.last_submitted != 0
            && shared.request_sequence.load(Ordering::Acquire) != completed
        {
            return false;
        }
        if sample_offset >= frames as u64 {
            shared
                .input_midi_truncations
                .fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let audio = self.audio_state_mut();
        if data.len() > MAX_MIDI_PAYLOAD_BYTES {
            let ring = std::ptr::addr_of_mut!((*shared).extended_midi.bytes).cast::<c_void>();
            let ok = unsafe {
                hirari_midi_extended_ring_push(
                    ring,
                    sample_offset,
                    articulation_id,
                    data.as_ptr(),
                    data.len(),
                )
            };
            if !ok {
                shared
                    .input_midi_truncations
                    .fetch_add(1, Ordering::Relaxed);
            }
            return ok;
        }
        if audio.pending_midi_count as usize >= MAX_MIDI_EVENTS {
            shared
                .input_midi_truncations
                .fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let event = &mut audio.pending_midi[audio.pending_midi_count as usize];
        event.sample_offset = sample_offset;
        event.size = data.len() as u32;
        event.articulation_id = articulation_id;
        event.data[..data.len()].copy_from_slice(data);
        audio.pending_midi_count += 1;
        true
    }

    pub(in crate::plugin_sandbox_host) fn process(
        &self,
        left: &mut [f32],
        right: &mut [f32],
        channels: u32,
        frames: u32,
    ) -> u8 {
        const PRODUCED: u8 = 1;
        const CLEAR_MIDI: u8 = 2;
        self.last_process_overrun.store(false, Ordering::Release);
        let Some(_audio_access) = self.acquire_audio_access() else {
            return CLEAR_MIDI;
        };
        let Some(_shared_access) = self.acquire_shared_access() else {
            return CLEAR_MIDI;
        };
        self.process_locked(left, right, channels, frames, PRODUCED, CLEAR_MIDI)
    }

    pub(in crate::plugin_sandbox_host) fn process_locked(
        &self,
        left: &mut [f32],
        right: &mut [f32],
        channels: u32,
        frames: u32,
        produced_flag: u8,
        clear_midi_flag: u8,
    ) -> u8 {
        self.audio_state_mut().output_midi_count = 0;
        if !self.is_alive() || self.state_transition.load(Ordering::Acquire) {
            return clear_midi_flag;
        }
        let shared_ptr = self.shared();
        if shared_ptr.is_null() {
            return clear_midi_flag;
        }
        let frames_usize = frames as usize;
        let channels_usize = channels as usize;
        if channels == 0
            || channels > self.configured_channels.load(Ordering::Acquire)
            || channels_usize > MAX_CHANNELS
            || frames == 0
            || frames_usize > MAX_FRAMES
            || left.len() < frames_usize
            || (channels_usize > 1 && right.len() < frames_usize)
        {
            return clear_midi_flag;
        }
        // SAFETY: Liveness was checked and the mapping outlives this call.
        let shared = unsafe { &mut *shared_ptr };
        let audio = self.audio_state_mut();
        let completed = shared.completed_sequence.load(Ordering::Acquire);
        let request_in_flight = audio.last_submitted != 0
            && shared.request_sequence.load(Ordering::Acquire) != completed;
        if request_in_flight {
            // This call cannot stage a new block. The stale pending audio is
            // resubmitted after collection (matching the one-block pipeline),
            // but MIDI and parameter automation belong to the rejected call
            // and must not be replayed with it.
            audio.pending_midi_count = 0;
            audio.pending_parameter_count = 0;
        } else {
            for channel in 0..channels_usize {
                let source = if channel == 0 { &*left } else { &*right };
                audio.pending_input[channel][..frames_usize]
                    .copy_from_slice(&source[..frames_usize]);
            }
            audio.pending_channels = channels;
            audio.pending_frames = frames;
            let write = self.parameters.write.load(Ordering::Acquire);
            let read = self.parameters.read.load(Ordering::Relaxed);
            let available = write.wrapping_sub(read);
            let count = available.min(MAX_PARAMETER_CHANGES as u64) as u32;
            for index in 0..count as usize {
                let slot = ((read + index as u64) % MAX_PARAMETER_CHANGES as u64) as usize;
                // SAFETY: Single-consumer queue; the producer publishes the
                // write index with Release after filling each slot. Reading
                // through this slot's UnsafeCell does not alias the Box itself.
                let change = unsafe { std::ptr::read(self.parameters.slots[slot].get()) };
                shared.parameter_change[index] = change;
            }
            self.parameters
                .read
                .store(read.wrapping_add(count as u64), Ordering::Release);
            audio.pending_parameter_count = count;
        }

        let mut produced = false;
        if audio.last_submitted != 0 && completed == audio.last_submitted {
            for channel in 0..channels_usize {
                let destination = if channel == 0 {
                    &mut *left
                } else {
                    &mut *right
                };
                destination[..frames_usize]
                    .copy_from_slice(&shared.output.samples[channel][..frames_usize]);
            }
            let output_count = shared
                .output_midi_events
                .load(Ordering::Acquire)
                .min(MAX_MIDI_EVENTS as u32);
            let mut kept = 0u32;
            for index in 0..output_count as usize {
                let event = &shared.output_midi[index];
                if (event.sample_offset as u32) < frames
                    && event.size > 0
                    && event.size as usize <= MAX_MIDI_PAYLOAD_BYTES
                {
                    audio.output_midi[kept as usize] = *event;
                    kept += 1;
                }
            }
            audio.output_midi_count = kept;
            // Stage the extra output-bus planes (protocol v15) at the
            // same collection point as the main pair: once this call
            // resubmits below, the worker may overwrite the mailbox
            // planes with the next block, so readers must copy from
            // host staging, never from the mailbox directly.
            audio.aux_output_count = shared.copy_aux_outputs_into(&mut audio.aux_outputs);
            produced = true;
            audio.completed_sequence_had_overrun = audio.sequence_had_overrun;
            audio.sequence_had_overrun = false;
            audio.last_submitted = 0;
            audio.pending_age_frames = 0;
            audio.overrun_reported_for_sequence = false;
            if shared.process_errors.swap(0, Ordering::AcqRel) > 0 {
                self.failure
                    .store(FAILURE_PROCESS_FAILED, Ordering::Release);
                return 0;
            }
        }

        if shared.request_sequence.load(Ordering::Acquire) != completed {
            // Audio-thread deadline accounting is expressed in frames rather
            // than wall-clock calls; hang detection stays on pollHealth().
            let deadline_frames = (self.sample_rate() * 0.005).max(1.0);
            audio.pending_age_frames = audio.pending_age_frames.saturating_add(frames as u64);
            if !audio.overrun_reported_for_sequence
                && audio.pending_age_frames as f64 >= deadline_frames
            {
                shared.mailbox_overruns.fetch_add(1, Ordering::Relaxed);
                self.last_process_overrun.store(true, Ordering::Release);
                audio.sequence_had_overrun = true;
                audio.overrun_reported_for_sequence = true;
            }
            return if produced { produced_flag } else { 0 };
        }

        let submit_channels = audio.pending_channels;
        let submit_frames = audio.pending_frames;
        if submit_channels == 0
            || submit_channels > MAX_CHANNELS as u32
            || submit_frames == 0
            || submit_frames > MAX_FRAMES as u32
        {
            return if produced { produced_flag } else { 0 };
        }
        shared.channels.store(submit_channels, Ordering::Relaxed);
        shared.frames.store(submit_frames, Ordering::Relaxed);
        // Sidechain delivery: fetch this block's published source for the
        // (destination track, plugin) link into the mailbox so adapters with
        // a sidechain bus receive the detector signal. No link means zero
        // frames, which every adapter treats as silence (no behavior change).
        let gate = self.sidechain_gate.load(Ordering::Acquire);
        if gate.is_null() {
            shared.sidechain_frames.store(0, Ordering::Relaxed);
        } else {
            let mut metadata = [0u64; 6];
            let copied = unsafe {
                crate::sidechain_manager::hirari_sidechain_engine_copy_link(
                    gate.cast_const(),
                    self.sidechain_track.load(Ordering::Relaxed),
                    self.sidechain_plugin.load(Ordering::Relaxed),
                    shared.sidechain_left.as_mut_ptr(),
                    shared.sidechain_right.as_mut_ptr(),
                    submit_frames,
                    metadata.as_mut_ptr(),
                )
            };
            let frames = copied.min(submit_frames);
            if frames > 0 {
                let level = f32::from_bits(metadata[1] as u32);
                if level != 1.0 && level.is_finite() {
                    for index in 0..frames as usize {
                        shared.sidechain_left[index] *= level;
                        shared.sidechain_right[index] *= level;
                    }
                }
            }
            shared.sidechain_frames.store(frames, Ordering::Release);
        }
        for channel in 0..submit_channels as usize {
            shared.input.samples[channel][..submit_frames as usize]
                .copy_from_slice(&audio.pending_input[channel][..submit_frames as usize]);
        }
        for index in 0..audio.pending_midi_count as usize {
            shared.midi[index] = audio.pending_midi[index];
        }
        shared
            .midi_events
            .store(audio.pending_midi_count, Ordering::Relaxed);
        shared
            .parameter_changes
            .store(audio.pending_parameter_count, Ordering::Release);
        shared.output_midi_events.store(0, Ordering::Relaxed);
        shared.output_midi_dropped.store(0, Ordering::Relaxed);
        audio.sequence = audio.sequence.wrapping_add(1);
        audio.last_submitted = audio.sequence;
        audio.pending_age_frames = 0;
        audio.overrun_reported_for_sequence = false;
        shared
            .request_sequence
            .store(audio.sequence, Ordering::Release);
        if produced {
            produced_flag
        } else {
            0
        }
    }

    /// Number of extra stereo output buses staged from the last
    /// collected block (protocol v15): bus `i` (0-based here) is
    /// plug-in output bus `i + 1`, capped at `MAX_AUX_OUTPUT_BUSES`.
    pub(in crate::plugin_sandbox_host) fn aux_output_bus_count(&self) -> u32 {
        let Some(_access) = self.acquire_audio_access() else {
            return 0;
        };
        self.audio_state()
            .aux_output_count
            .min(MAX_AUX_OUTPUT_BUSES as u32)
    }

    /// Copies one staged extra output bus (protocol v15) into the
    /// caller's stereo buffers. Returns false when `bus` is at or
    /// past the staged count (or no audio access is held); the
    /// buffers are then left untouched. Non-stereo plug-in buses are
    /// staged as silence by the worker, so a true return can still
    /// copy zeros — that is the bus's honest v1 signal.
    pub(in crate::plugin_sandbox_host) fn copy_aux_output_bus(
        &self,
        bus: u32,
        left: &mut [f32],
        right: &mut [f32],
    ) -> bool {
        let Some(_access) = self.acquire_audio_access() else {
            return false;
        };
        let audio = self.audio_state();
        if bus as usize >= MAX_AUX_OUTPUT_BUSES || bus >= audio.aux_output_count {
            return false;
        }
        let frames = left.len().min(right.len()).min(MAX_FRAMES);
        let plane = &audio.aux_outputs[bus as usize].samples;
        left[..frames].copy_from_slice(&plane[0][..frames]);
        right[..frames].copy_from_slice(&plane[1][..frames]);
        true
    }

    /// The (track, chain-index) staging context the realtime traversal
    /// refreshed immediately before this node's `process` call
    /// (`realtime_process_node` stamps the sidechain context on every
    /// node pass). The aux publish step in the chain keys its staged
    /// planes by this pair; a context never stamped reads track 0 and
    /// publishes nowhere.
    pub(in crate::plugin_sandbox_host) fn aux_staging_context(&self) -> (u32, u32) {
        (
            self.sidechain_track.load(Ordering::Relaxed),
            self.sidechain_plugin.load(Ordering::Relaxed),
        )
    }

    /// Copies every staged aux plane (protocol v15) into `out` and
    /// returns the staged count. The caller owns `out` (the chain's
    /// publish registry entry), so this stays a plain staging read.
    pub(in crate::plugin_sandbox_host) fn copy_staged_aux_planes(
        &self,
        out: &mut [[[f32; MAX_FRAMES]; 2]; MAX_AUX_OUTPUT_BUSES],
    ) -> u32 {
        let Some(_access) = self.acquire_audio_access() else {
            return 0;
        };
        let audio = self.audio_state();
        let count = audio
            .aux_output_count
            .min(MAX_AUX_OUTPUT_BUSES as u32) as usize;
        for (index, plane) in out.iter_mut().take(count).enumerate() {
            plane[0].copy_from_slice(&audio.aux_outputs[index].samples[0]);
            plane[1].copy_from_slice(&audio.aux_outputs[index].samples[1]);
        }
        count as u32
    }

    pub(in crate::plugin_sandbox_host) fn output_midi_count(&self) -> u32 {
        let Some(_access) = self.acquire_audio_access() else {
            return 0;
        };
        self.audio_state().output_midi_count
    }

    pub(in crate::plugin_sandbox_host) fn copy_output_midi(
        &self,
        index: u32,
        sample_offset: &mut u64,
        articulation_id: &mut u8,
        data: &mut [u8],
    ) -> u32 {
        let Some(_access) = self.acquire_audio_access() else {
            return 0;
        };
        let audio = self.audio_state();
        if index >= audio.output_midi_count {
            return 0;
        }
        let event = &audio.output_midi[index as usize];
        let size = event.size as usize;
        if size == 0 || size > MAX_MIDI_PAYLOAD_BYTES || data.len() < size {
            return 0;
        }
        *sample_offset = event.sample_offset;
        *articulation_id = event.articulation_id;
        data[..size].copy_from_slice(&event.data[..size]);
        event.size
    }

    pub(in crate::plugin_sandbox_host) fn take_last_process_overrun(&self) -> bool {
        self.last_process_overrun.swap(false, Ordering::AcqRel)
    }

    pub(in crate::plugin_sandbox_host) fn take_completed_sequence_overrun(&self) -> bool {
        let Some(_access) = self.acquire_audio_access() else {
            return false;
        };
        let audio = self.audio_state_mut();
        let value = audio.completed_sequence_had_overrun;
        audio.completed_sequence_had_overrun = false;
        value
    }

    pub(in crate::plugin_sandbox_host) fn take_dropped_output_midi(&self) -> u32 {
        let Some(access) = self.acquire_shared_access() else {
            return 0;
        };
        let shared = access.ptr;
        // SAFETY: Telemetry counter read is valid while the mapping is owned.
        unsafe { (*shared).output_midi_dropped.swap(0, Ordering::AcqRel) }
    }

    pub(in crate::plugin_sandbox_host) fn take_mailbox_overruns(&self) -> u32 {
        let Some(access) = self.acquire_shared_access() else {
            return 0;
        };
        let shared = access.ptr;
        // SAFETY: Telemetry counter read is valid while the mapping is owned.
        unsafe { (*shared).mailbox_overruns.swap(0, Ordering::AcqRel) }
    }

    pub(in crate::plugin_sandbox_host) fn take_input_midi_truncations(&self) -> u32 {
        let Some(access) = self.acquire_shared_access() else {
            return 0;
        };
        let shared = access.ptr;
        // SAFETY: Telemetry counter read is valid while the mapping is owned.
        unsafe { (*shared).input_midi_truncations.swap(0, Ordering::AcqRel) }
    }

    pub(in crate::plugin_sandbox_host) fn record_input_midi_rejection(&self) {
        if let Some(access) = self.acquire_shared_access() {
            // SAFETY: Telemetry counter read is valid while the mapping is owned.
            unsafe {
                (*access.ptr)
                    .input_midi_truncations
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub(in crate::plugin_sandbox_host) fn is_midi_instrument(&self) -> bool {
        let Some(access) = self.acquire_shared_access() else {
            return false;
        };
        let shared = access.ptr;
        // SAFETY: Telemetry read is valid while the mapping is owned.
        unsafe { (*shared).midi_instrument.load(Ordering::Acquire) != 0 }
    }

    pub(in crate::plugin_sandbox_host) fn latency_samples(&self) -> u32 {
        self.latency_samples.load(Ordering::Acquire)
    }

    pub(in crate::plugin_sandbox_host) fn plugin_path(&self) -> String {
        lock_control(&self.control).plugin_path.clone()
    }

    pub(in crate::plugin_sandbox_host) fn set_sidechain_context(
        &self,
        gate: *mut c_void,
        track: u32,
        plugin: u32,
    ) {
        self.sidechain_gate.store(gate, Ordering::Release);
        self.sidechain_track.store(track, Ordering::Relaxed);
        self.sidechain_plugin.store(plugin, Ordering::Relaxed);
    }

    /// Publishes one window of region audio into the worker mailbox
    /// for the worker-side ARA audio-access reader. Control-plane
    /// only: the caller fills the window ahead of need and the worker
    /// serves positions inside it (silence outside). Returns false
    /// when no live worker mapping is available.
    pub(in crate::plugin_sandbox_host) fn publish_ara_audio_window(
        &self,
        start_frame: u64,
        channels: u32,
        left: &[f32],
        right: &[f32],
    ) -> bool {
        let Some(access) = self.acquire_shared_access() else {
            return false;
        };
        // SAFETY: `access` pins the mapping and excludes state
        // transitions; the publish method writes through the cell with
        // Release metadata ordering (see mailbox.rs).
        unsafe { (*access.ptr).publish_ara_audio_window(start_frame, channels, left, right) };
        true
    }

    /// Records the live-session request (bound region's source
    /// metadata + enable). Cached host-side so every future worker
    /// start re-seeds its fresh mapping with the request; also
    /// written into a running worker's mailbox for its next restart.
    /// Metadata outside `ara_session_metadata_valid` is refused and
    /// the cached request is left untouched.
    pub(in crate::plugin_sandbox_host) fn set_ara_session(
        &self,
        enabled: bool,
        sample_count: u64,
        sample_rate: f64,
        channels: u32,
    ) -> bool {
        if !ara_session_metadata_valid(sample_count, sample_rate, channels) {
            return false;
        }
        {
            let mut cache = lock_control(&self.ara_session);
            cache.enabled = enabled;
            cache.sample_count = sample_count;
            cache.sample_rate = sample_rate;
            cache.channels = channels;
        }
        if let Some(access) = self.acquire_shared_access() {
            // SAFETY: `access` pins the mapping; see mailbox.rs ordering.
            unsafe { (*access.ptr).set_ara_session(enabled, sample_count, sample_rate, channels) };
        }
        true
    }

    /// Caches a persisted ARA document archive for restore at the
    /// next worker start. The bytes are intentionally not written
    /// into a running worker's mailbox: seeding happens exclusively
    /// at shared-memory creation, before spawn.
    pub(in crate::plugin_sandbox_host) fn set_ara_archive(&self, id: &str, bytes: &[u8]) -> bool {
        if bytes.len() > MAX_ARA_ARCHIVE_BYTES {
            return false;
        }
        let mut cache = lock_control(&self.ara_session);
        cache.archive_id = id.to_string();
        cache.archive = bytes.to_vec();
        true
    }

    /// Asks the worker to store its live document archive into the
    /// mailbox staging cells, waits for completion, copies the
    /// snapshot out, and caches it for the next restart. Returns
    /// `(archive_id, bytes)` or `None` on timeout/failure/no session.
    pub(in crate::plugin_sandbox_host) fn store_ara_archive(&self) -> Option<(String, Vec<u8>)> {
        let access = self.acquire_shared_access()?;
        // SAFETY: `access` pins the mapping for this control call.
        let shared = unsafe { &*access.ptr };
        let mut request = shared
            .ara_archive_request_sequence
            .load(Ordering::Acquire)
            .wrapping_add(1);
        if request == 0 {
            request = 1;
        }
        shared.ara_archive_store_ok.store(0, Ordering::Relaxed);
        shared
            .ara_archive_request_sequence
            .store(request, Ordering::Release);
        let deadline = Instant::now() + Duration::from_millis(5000);
        while shared
            .ara_archive_completed_sequence
            .load(Ordering::Acquire)
            != request
            && Instant::now() < deadline
        {
            usleep(1000);
        }
        if shared
            .ara_archive_completed_sequence
            .load(Ordering::Acquire)
            != request
            || shared.ara_archive_store_ok.load(Ordering::Acquire) == 0
        {
            return None;
        }
        let mut id_buffer = [0u8; 64];
        let mut bytes = vec![0u8; MAX_ARA_ARCHIVE_BYTES];
        let (id_len, copied) = shared.copy_ara_archive(&mut id_buffer, &mut bytes);
        bytes.truncate(copied as usize);
        let id = String::from_utf8_lossy(&id_buffer[..id_len as usize]).into_owned();
        drop(access);
        {
            let mut cache = lock_control(&self.ara_session);
            cache.archive_id = id.clone();
            cache.archive = bytes.clone();
        }
        Some((id, bytes))
    }

    /// Whether the running worker bound its live ARA session at load.
    pub(in crate::plugin_sandbox_host) fn ara_session_active(&self) -> bool {
        let Some(access) = self.acquire_shared_access() else {
            return false;
        };
        // SAFETY: `access` pins the mapping for this read.
        unsafe { (*access.ptr).ara_session_active.load(Ordering::Acquire) != 0 }
    }

    /// ARA editor-view lifecycle report published by the worker at
    /// bind: `(role_object_available, native_view_created,
    /// selection_notified)`.
    pub(in crate::plugin_sandbox_host) fn ara_editor_view_state(&self) -> (bool, bool, bool) {
        let Some(access) = self.acquire_shared_access() else {
            return (false, false, false);
        };
        // SAFETY: `access` pins the mapping for these reads.
        unsafe {
            (
                (*access.ptr)
                    .ara_editor_view_available
                    .load(Ordering::Acquire)
                    != 0,
                (*access.ptr)
                    .ara_editor_view_created
                    .load(Ordering::Acquire)
                    != 0,
                (*access.ptr)
                    .ara_editor_selection_notified
                    .load(Ordering::Acquire)
                    != 0,
            )
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_content_scale_sanitization_accepts_only_the_finite_window() {
        // Boundaries are inclusive: 0.25x (quarter-density) through
        // 8x (extreme HiDPI) publish unchanged.
        assert_eq!(sanitize_ara_editor_content_scale(0.25), Some(0.25));
        assert_eq!(sanitize_ara_editor_content_scale(1.0), Some(1.0));
        assert_eq!(sanitize_ara_editor_content_scale(1.5), Some(1.5));
        assert_eq!(sanitize_ara_editor_content_scale(2.0), Some(2.0));
        assert_eq!(sanitize_ara_editor_content_scale(8.0), Some(8.0));
        // Outside the window the value is IGNORED, never clamped into
        // range: a misreported scale must not publish a fabricated one.
        assert_eq!(sanitize_ara_editor_content_scale(0.0), None);
        assert_eq!(sanitize_ara_editor_content_scale(0.24), None);
        assert_eq!(sanitize_ara_editor_content_scale(-1.0), None);
        assert_eq!(sanitize_ara_editor_content_scale(8.01), None);
        assert_eq!(sanitize_ara_editor_content_scale(100.0), None);
        // Non-finite garbage (uninitialized window-system reads) too.
        assert_eq!(sanitize_ara_editor_content_scale(f32::NAN), None);
        assert_eq!(sanitize_ara_editor_content_scale(f32::INFINITY), None);
        assert_eq!(sanitize_ara_editor_content_scale(f32::NEG_INFINITY), None);
    }

    #[test]
    fn editor_content_scale_setter_keeps_the_previous_value_on_reject() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        assert_eq!(host.set_ara_editor_content_scale(2.0), Some(2.0));
        // A rejected update leaves the cached bits untouched, so the
        // next worker start still seeds the last good scale.
        assert_eq!(host.set_ara_editor_content_scale(f32::NAN), None);
        assert_eq!(host.set_ara_editor_content_scale(0.0), None);
        assert_eq!(host.set_ara_editor_content_scale(16.0), None);
        let cache = lock_control(&host.ara_session);
        assert_eq!(cache.editor_content_scale_bits, 2.0f32.to_bits());
    }

    #[test]
    fn ara_session_metadata_bounds_match_the_shared_ranges() {
        for (count, rate, channels) in [
            (1_u64, 8_000.0_f64, 1_u32),
            (240_000, 48_000.0, 2),
            (1, 384_000.0, 2),
        ] {
            assert!(
                ara_session_metadata_valid(count, rate, channels),
                "count {count} rate {rate} channels {channels} must be admitted"
            );
        }
        for (count, rate, channels) in [
            (0_u64, 48_000.0_f64, 2_u32),
            (240_000, 0.0, 2),
            (240_000, -1.0, 2),
            (240_000, 100.0, 2),
            (240_000, 7_999.9, 2),
            (240_000, 384_000.1, 2),
            (240_000, f64::NAN, 2),
            (240_000, f64::INFINITY, 2),
            (240_000, 48_000.0, 0),
            (240_000, 48_000.0, 3),
        ] {
            assert!(
                !ara_session_metadata_valid(count, rate, channels),
                "count {count} rate {rate} channels {channels} must be refused"
            );
        }
    }

    #[test]
    fn ara_session_setter_refuses_invalid_metadata_without_displacing_the_cache() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        assert!(host.set_ara_session(true, 240_000, 48_000.0, 2));
        for (count, rate, channels) in [
            (0_u64, 48_000.0_f64, 2_u32),
            (240_000, 100.0, 2),
            (240_000, 384_000.1, 2),
            (240_000, f64::NAN, 2),
            (240_000, 48_000.0, 0),
            (240_000, 48_000.0, 3),
        ] {
            assert!(
                !host.set_ara_session(true, count, rate, channels),
                "count {count} rate {rate} channels {channels} must be refused"
            );
            assert!(
                !host.set_ara_session(false, count, rate, channels),
                "a disable carrying the same invalid metadata must be refused too"
            );
        }
        {
            let cache = lock_control(&host.ara_session);
            assert!(cache.enabled, "a refused request must not displace the cached session");
            assert_eq!(cache.sample_count, 240_000);
            assert_eq!(cache.sample_rate, 48_000.0);
            assert_eq!(cache.channels, 2);
        }
        // A valid request (including a disable) still records as before.
        assert!(host.set_ara_session(false, 240_000, 48_000.0, 2));
        let cache = lock_control(&host.ara_session);
        assert!(!cache.enabled);
        assert_eq!(cache.sample_count, 240_000);
        assert_eq!(cache.sample_rate, 48_000.0);
        assert_eq!(cache.channels, 2);
    }

    #[test]
    fn aux_output_bus_accessor_copies_only_staged_buses() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        // No audio access held: count reads zero, copies refuse.
        let mut left = [7.0f32; 4];
        let mut right = [8.0f32; 4];
        assert_eq!(host.aux_output_bus_count(), 0);
        assert!(!host.copy_aux_output_bus(0, &mut left, &mut right));
        assert_eq!(left, [7.0; 4], "refused copy leaves buffers untouched");

        host.process_alive.store(true, Ordering::SeqCst);
        {
            let audio = host.audio_state_mut();
            audio.aux_outputs[0].samples[0][..4].copy_from_slice(&[0.1, 0.2, 0.3, 0.4]);
            audio.aux_outputs[0].samples[1][..4].copy_from_slice(&[-0.1, -0.2, -0.3, -0.4]);
            audio.aux_output_count = 1;
        }
        assert_eq!(host.aux_output_bus_count(), 1);
        assert!(host.copy_aux_output_bus(0, &mut left, &mut right), "staged bus copies");
        assert_eq!(left, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(right, [-0.1, -0.2, -0.3, -0.4]);
        // Bus 1 was never staged: refused, buffers untouched. Bus
        // indices past the v15 cap refuse even if a corrupt count
        // claims more.
        assert!(!host.copy_aux_output_bus(1, &mut left, &mut right));
        assert_eq!(left, [0.1, 0.2, 0.3, 0.4]);
        host.audio_state_mut().aux_output_count = 99;
        assert_eq!(host.aux_output_bus_count(), MAX_AUX_OUTPUT_BUSES as u32);
        assert!(!host.copy_aux_output_bus(4, &mut left, &mut right));
        host.process_alive.store(false, Ordering::SeqCst);
    }

    #[cfg(unix)]
    #[test]
    fn editor_resize_ack_clears_dirty_only_and_keeps_the_requested_size() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        // No live mailbox: nothing to ack.
        assert!(!host.ack_ara_editor_resize());
        {
            let mut control = lock_control(&host.control);
            assert!(host.create_shared_memory(&mut control));
            // SAFETY: create_shared_memory just mapped the block and
            // exclusively owns it before spawn.
            let block = unsafe { &*control.mapped };
            // Simulate the worker's resizeView writes (requested size
            // first, dirty flag last with Release — see the adapter).
            block
                .ara_editor_requested_width
                .store(640, Ordering::Relaxed);
            block
                .ara_editor_requested_height
                .store(480, Ordering::Relaxed);
            block
                .ara_editor_resize_requested
                .store(1, Ordering::Release);
            // The mailbox accessors require a live worker; the mapping
            // is the same one a running worker would share.
            host.process_alive.store(true, Ordering::SeqCst);
            assert!(host.ack_ara_editor_resize());
            assert_eq!(block.ara_editor_resize_requested.load(Ordering::Acquire), 0);
            // The requested size survives the ack as last-known state.
            assert_eq!(
                block.ara_editor_requested_width.load(Ordering::Acquire),
                640
            );
            assert_eq!(
                block.ara_editor_requested_height.load(Ordering::Acquire),
                480
            );
            let (_, _, requested_w, requested_h, _, dirty) = host.ara_editor_size_state();
            assert_eq!((requested_w, requested_h), (640, 480));
            assert!(!dirty);
            host.process_alive.store(false, Ordering::SeqCst);
            host.release_shared(&mut control);
        }
    }
}
