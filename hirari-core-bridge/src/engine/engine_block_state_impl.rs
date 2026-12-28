//! Engine block state edit ops, split out of engine_block_host.rs.
use super::*;

/// Applies a per-track MIDI transpose to a note pitch (both note-on
/// and note-off use this so the held voice is released on the same
/// transposed key).
fn modified_note_pitch(pitch: u8, transpose: i32) -> u8 {
    (i32::from(pitch) + transpose).clamp(0, 127) as u8
}

/// Applies the per-track velocity scale then shift, clamped to the
/// MIDI note-on range 1..=127 (a zero velocity would mean note-off).
fn modified_note_velocity(velocity: u8, shift: f32, scale: f32) -> u8 {
    crate::track_runtime::modified_note_velocity(velocity, shift, scale, 0.0, 127.0)
}

impl EngineBlockState {
    /// The device format the graph was last prepared for. The engine used to hold
    /// its own copy and pass it in as an argument on every block.
    pub(super) fn sample_rate(&self) -> f64 {
        f64::from_bits(self.device_sample_rate.load(Ordering::Relaxed))
    }

    pub(super) fn storage(&self, track: *mut c_void, kind: u32) -> *mut c_void {
        unsafe { hirari_track_storage(track, kind) }
    }

    pub(super) fn track_type(&self, track: *mut c_void) -> u8 {
        unsafe { hirari_track_type_byte(track) }
    }

    pub(super) fn runtime(&self, track: *mut c_void) -> Option<&'static TrackRuntime> {
        track_runtime::runtime(self.storage(track, STORAGE_RUNTIME))
    }

    pub(super) fn bus_state(&self, track: *mut c_void) -> *mut c_void {
        if self.track_type(track) != TRACK_TYPE_BUS {
            return ptr::null_mut();
        }
        self.storage(track, STORAGE_BUS_STATE)
    }

    pub(super) fn solo(&self, track: *mut c_void) -> bool {
        unsafe { hirari_channel_strip_is_solo(self.storage(track, STORAGE_STRIP)) }
    }

    pub(super) fn record(&self, track: *mut c_void, playhead: u64) {
        unsafe { hirari_track_record_state(track, playhead) };
    }

    pub(super) fn click(&self, side: usize) -> *mut f32 {
        let scratch = unsafe { &mut *self.click };
        scratch[side].as_mut_ptr()
    }

    /// The stereo master window the device callback owns, or null when the
    /// declared block does not fit the buffer holding it.
    pub(super) fn window(
        &self,
        output: *mut c_void,
        off: u32,
        frames: u32,
    ) -> Option<(*mut f32, *mut f32, *const *mut f32, u32)> {
        let (planes, count, capacity) = track_runtime::channels_of(output);
        if planes.is_null() || count < 2 || capacity < off.checked_add(frames)? {
            return None;
        }
        let planes = unsafe { slice::from_raw_parts(planes, count as usize) };
        if planes[0].is_null() || planes[1].is_null() {
            return None;
        }
        let offset = off as usize;
        Some((
            unsafe { planes[0].add(offset) },
            unsafe { planes[1].add(offset) },
            planes.as_ptr(),
            count,
        ))
    }

    // ---- the block head: what the callback reads from a Track ----------

    pub(super) fn pin_tracks(&self) -> Option<crate::engine_track_table::SnapshotRead<'_>> {
        unsafe { crate::engine_track_table::pin_snapshot(self.track_table) }
    }

    pub(super) fn view<'a>(
        tracks: Option<&'a crate::engine_track_table::SnapshotRead<'_>>,
    ) -> View<'a> {
        tracks.map_or_else(View::default, |tracks| View {
            tracks: tracks.active(),
            map: tracks.track_map(),
            generation: tracks.generation(),
        })
    }

    /// Silences the window the device callback owns, the whole buffer's
    /// channel set, exactly as `output.clear(off, frames)` did.
    pub(super) fn clear_window(planes: *const *mut f32, count: u32, off: usize, frames: usize) {
        if planes.is_null() || frames == 0 {
            return;
        }
        for index in 0..count as usize {
            let plane = unsafe { *planes.add(index) };
            if !plane.is_null() {
                unsafe { ptr::write_bytes(plane.add(off), 0, frames) };
            }
        }
    }

    pub(super) fn midi_input(&self, track: *mut c_void) -> bool {
        matches!(
            self.track_type(track),
            TRACK_TYPE_MIDI | TRACK_TYPE_INSTRUMENT
        )
    }

    pub(super) fn articulation(&self, track: *mut c_void) -> *mut c_void {
        self.storage(track, STORAGE_ARTICULATION)
    }

    pub(super) fn plugin_midi(&self, track: *mut c_void) -> *mut c_void {
        self.storage(track, STORAGE_PLUGIN_MIDI)
    }

    /// One slot of the held preview-voice table, or null when the pair is out of
    /// range for a malformed scheduled note.
    pub(super) fn held_note(&self, channel: u8, pitch: u8) -> *mut u32 {
        let channel = usize::from(channel);
        let pitch = usize::from(pitch);
        if channel >= FALLBACK_CHANNELS || pitch >= FALLBACK_PITCHES {
            return ptr::null_mut();
        }
        let table = unsafe { &mut *self.fallback_notes };
        unsafe { table[channel].as_mut_ptr().add(pitch) }
    }

    /// Copies one note's generated events into the track's own input buffer, the
    /// same expansion the C++ wrapper performed for every MIDI input.
    pub(super) fn push_generated(&self, midi: *mut c_void, events: &[GeneratedMidiEvent]) {
        if midi.is_null() {
            return;
        }
        for event in events {
            unsafe {
                hirari_midi_buffer_add(
                    midi,
                    event.sample_offset,
                    event.data.as_ptr(),
                    u32::from(event.size),
                    event.articulation_id,
                )
            };
        }
    }

    pub(super) fn clear_midi(&self, track: *mut c_void) {
        let midi = self.plugin_midi(track);
        if !midi.is_null() {
            unsafe { hirari_midi_buffer_clear(midi) };
        }
    }

    /// Sends one playback note-expression message as raw MIDI into the
    /// owning track's plugin buffer at `offset` within the block.
    pub(super) fn expression_message(
        &self,
        view: View,
        expression: crate::midi_expression_playback::PlaybackExpression,
        offset: u64,
    ) {
        let target = view.track_id(expression.track_id);
        if target.is_null() || !self.midi_input(target) {
            return;
        }
        let midi = self.plugin_midi(target);
        if midi.is_null() || unsafe { hirari_midi_buffer_remaining_capacity(midi) } == 0 {
            return;
        }
        let (bytes, size) = crate::midi_expression_playback::expression_midi_bytes(expression);
        unsafe { hirari_midi_buffer_add(midi, offset, bytes.as_ptr(), size, 0) };
    }

    fn midi_modifiers(&self, track: *mut c_void) -> (i32, f32, f32, f32, f32) {
        let Some(runtime) = self.runtime(track) else {
            return (0, 0.0, 1.0, 0.0, 127.0);
        };
        let (transpose, velocity_shift, velocity_scale, compression, limit) =
            runtime.midi_modifiers();
        let transpose = if transpose.is_finite() && velocity_scale.is_finite() {
            transpose.round() as i32
        } else {
            0
        };
        let velocity_shift = if velocity_shift.is_finite() {
            velocity_shift
        } else {
            0.0
        };
        let velocity_scale = if velocity_scale.is_finite() && velocity_scale > 0.0 {
            velocity_scale
        } else {
            1.0
        };
        let compression = if compression.is_finite() {
            compression.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let limit = if limit.is_finite() {
            limit.round().clamp(1.0, 127.0)
        } else {
            127.0
        };
        (transpose, velocity_shift, velocity_scale, compression, limit)
    }

    pub(super) fn note_on(
        &self,
        track: *mut c_void,
        channel: u8,
        pitch: u8,
        velocity: u8,
        offset: u64,
        articulation: u8,
    ) {
        let (transpose, velocity_shift, velocity_scale, compression, limit) =
            self.midi_modifiers(track);
        let pitch = modified_note_pitch(pitch, transpose);
        let velocity = crate::track_runtime::modified_note_velocity(
            velocity,
            velocity_shift,
            velocity_scale,
            compression,
            limit,
        );
        let state = self.articulation(track);
        if state.is_null() {
            return;
        }
        let mut events = [GeneratedMidiEvent::default(); MAX_GENERATED_EVENTS];
        let count = unsafe {
            hirari_track_midi_note_on(
                state,
                channel,
                pitch,
                velocity,
                offset,
                articulation,
                events.as_mut_ptr(),
                events.len(),
            )
        };
        self.push_generated(self.plugin_midi(track), &events[..count]);
    }

    pub(super) fn note_off(
        &self,
        track: *mut c_void,
        channel: u8,
        pitch: u8,
        offset: u64,
        articulation: u8,
    ) {
        let (transpose, ..) = self.midi_modifiers(track);
        let pitch = modified_note_pitch(pitch, transpose);
        let state = self.articulation(track);
        if state.is_null() {
            return;
        }
        let mut events = [GeneratedMidiEvent::default(); MAX_GENERATED_EVENTS];
        let count = unsafe {
            hirari_track_midi_note_off(
                state,
                channel,
                pitch,
                offset,
                articulation,
                events.as_mut_ptr(),
                events.len(),
            )
        };
        self.push_generated(self.plugin_midi(track), &events[..count]);
    }

    pub(super) fn all_notes_off(&self, track: *mut c_void, offset: u64) {
        let state = self.articulation(track);
        let midi = self.plugin_midi(track);
        if state.is_null() || midi.is_null() {
            return;
        }
        let mut events = [GeneratedMidiEvent::default(); MAX_MIDI_EVENTS];
        let capacity = unsafe { hirari_midi_buffer_remaining_capacity(midi) }.min(events.len());
        let count = unsafe {
            hirari_track_midi_all_notes_off(
                state,
                offset,
                if capacity == 0 {
                    ptr::null_mut()
                } else {
                    events.as_mut_ptr()
                },
                capacity,
            )
        };
        self.push_generated(midi, &events[..count]);
    }

    /// Emits one articulation's timed key-switch note-offs, mapped through the
    /// engine's tempo map at the block's sample rate. `transition` selects the
    /// pre-Note-On set, which the instrument must release before the key switch
    /// itself sounds.
    pub(super) fn schedule_key_switches(
        &self,
        track: *mut c_void,
        articulation: u8,
        transition: bool,
        start_beat: f64,
        sample_rate: f64,
        offset: u64,
    ) {
        let state = self.articulation(track);
        if state.is_null() {
            return;
        }
        let mut outputs = [TimedKeySwitchOutput::default(); 16];
        let count = unsafe {
            hirari_track_midi_timed_outputs(
                state,
                articulation,
                transition,
                outputs.as_mut_ptr(),
                outputs.len(),
            )
        };
        let midi = self.plugin_midi(track);
        for output in &outputs[..count] {
            let end_beat = start_beat + f64::from(output.length_ticks) / 960.0;
            let end_sample =
                unsafe { hirari_tempo_map_beats_to_samples(self.tempo, end_beat, sample_rate) };
            if !unsafe {
                hirari_track_midi_schedule_note_off(state, output.channel, output.pitch, end_sample)
            } {
                // An overloaded schedule must still release the physical key.
                if !midi.is_null() {
                    unsafe {
                        hirari_midi_buffer_add_note_off(
                            midi,
                            output.channel + 1,
                            output.pitch,
                            offset,
                        )
                    };
                }
            }
        }
    }

    /// Releases every voice the callback held: the built-in synth, the fallback
    /// counts and each instrument's held keys.
    pub(super) fn reset_preview_voices(&self, view: View) {
        unsafe { hirari_preview_synth_reset(self.preview_synth) };
        let table = unsafe { &mut *self.fallback_notes };
        for channel in table.iter_mut() {
            channel.fill(0);
        }
        for &track in view.active() {
            if !track.is_null() && self.midi_input(track) {
                self.all_notes_off(track, 0);
            }
        }
    }

    /// Applies the commands that arrived while the callback was rendering. A
    /// command that waited in the queue through a device rebuild never applies
    /// to a different audio configuration.
    pub(super) fn drain_commands(&self, generation: u64, view: View) {
        let rings = self.rings.cast::<EngineRings>();
        let mut record = CommandRecord::default();
        while unsafe { hirari_engine_command_ring_pop(rings, &mut record) } {
            if record.expected_audio_generation != generation {
                continue;
            }
            let track = view.track_id(record.tid);
            if track.is_null() {
                continue;
            }
            let mut value = 0.0_f32;
            let command =
                unsafe { hirari_engine_audio_command(record.type_, record.val, &mut value) };
            if matches!(
                command,
                AUDIO_COMMAND_VOLUME | AUDIO_COMMAND_PAN | AUDIO_COMMAND_MUTE | AUDIO_COMMAND_SOLO
            ) {
                self.apply_scalar(track, command, value);
            }
        }
    }

    /// Writes one drained mixer command without invalidating the insert cache.
    pub(super) fn apply_scalar(&self, track: *mut c_void, command: u32, value: f32) {
        let strip = self.storage(track, STORAGE_STRIP);
        match command {
            AUDIO_COMMAND_VOLUME => unsafe { hirari_channel_strip_set_gain(strip, value) },
            AUDIO_COMMAND_PAN => unsafe { hirari_channel_strip_set_pan(strip, value) },
            AUDIO_COMMAND_MUTE => unsafe {
                hirari_track_runtime_set_muted(
                    self.storage(track, STORAGE_RUNTIME),
                    u8::from(value >= 0.5),
                )
            },
            _ => unsafe { hirari_channel_strip_set_solo(strip, value >= 0.5) },
        }
        unsafe { hirari_track_end_edit(track) };
    }

    /// Whether any live audition message is queued for the next block.
    /// Read by the head's stopped-priming widening without taking the
    /// queue lock.
    pub(in crate::engine_block_host) fn has_pending_live_midi(&self) -> bool {
        self.live_midi_pending.load(Ordering::Acquire) > 0
    }

    /// Queued live entries, for diagnostics and tests.
    pub(in crate::engine_block_host) fn live_midi_pending_count(&self) -> u32 {
        self.live_midi_pending.load(Ordering::Acquire)
    }

    /// Live entries evicted by the drop-oldest cap since creation.
    pub(in crate::engine_block_host) fn live_midi_dropped_count(&self) -> u64 {
        self.live_midi_dropped.load(Ordering::Relaxed)
    }

    /// Enqueues one live channel-voice message for `track_id`. Control
    /// thread only; never blocks the callback — the lock covers one
    /// push (or a drop-oldest pop plus push at capacity).
    pub(in crate::engine_block_host) fn enqueue_live_midi(
        &self,
        track_id: u32,
        data: &[u8],
    ) -> bool {
        if track_id == 0 || !live_midi_message_valid(data) {
            return false;
        }
        let mut event = LiveMidiEvent {
            track_id,
            len: data.len() as u8,
            data: [0; 3],
        };
        event.data[..data.len()].copy_from_slice(data);
        let mut queue = self
            .live_midi
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if queue.entries.len() >= LIVE_MIDI_QUEUE_CAPACITY {
            queue.entries.pop_front();
            queue.dropped += 1;
            self.live_midi_dropped.fetch_add(1, Ordering::Relaxed);
        }
        queue.entries.push_back(event);
        self.live_midi_pending
            .store(queue.entries.len() as u32, Ordering::Release);
        true
    }

    /// Drains the live queue into per-track buffers, after the head
    /// clear and after timeline staging (whose panic reconcile must
    /// not release a just-drained live note-on). Notes enter through
    /// the same articulation `note_on`/`note_off` expansion a timeline
    /// note receives; CC 123 (all-notes-off) through the articulation
    /// all-notes-off, which emits CC 123 on every channel plus a
    /// note-off per held key; every other channel message (CC,
    /// pitchbend, aftertouch, program) is written raw, exactly the
    /// buffer shape `push_generated` produces. Messages for a missing
    /// or non-MIDI track are dropped. The lock is held only for the
    /// `mem::take` swap; expansion runs outside it.
    pub(in crate::engine_block_host) fn drain_live_midi(&self, view: View) {
        if !self.has_pending_live_midi() {
            return;
        }
        let entries = {
            let mut queue = self
                .live_midi
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let entries = std::mem::take(&mut queue.entries);
            self.live_midi_pending.store(0, Ordering::Release);
            entries
        };
        for event in entries {
            let target = view.track_id(event.track_id);
            if target.is_null() || !self.midi_input(target) {
                continue;
            }
            // A live channel message that reaches a MIDI track is MPE input
            // too: the project voice router follows the same notes.
            unsafe {
                hirari_mpe_manager_process_message(
                    self.mpe_manager,
                    event.data.as_ptr(),
                    event.len as usize,
                );
            }
            let status = event.data[0];
            let channel = (status & 0x0f) + 1;
            let data1 = event.data[1];
            let data2 = event.data[2];
            match status & 0xf0 {
                0x90 if data2 > 0 => {
                    self.note_on(target, channel, data1, data2, 0, 0);
                }
                0x80 | 0x90 => {
                    self.note_off(target, channel, data1, 0, 0);
                }
                0xb0 if data1 == 123 => {
                    self.all_notes_off(target, 0);
                }
                _ => {
                    let midi = self.plugin_midi(target);
                    if !midi.is_null() {
                        unsafe {
                            hirari_midi_buffer_add(
                                midi,
                                0,
                                event.data.as_ptr(),
                                u32::from(event.len),
                                0,
                            )
                        };
                    }
                }
            }
        }
    }

    /// Hands the timeline's scheduled notes to the graph: a note addressed to a
    /// live track enters that track's input, an orphan note feeds the built-in
    /// preview, and a transport discontinuity releases every held voice.
    pub(in crate::engine_block_host) unsafe fn stage_midi(
        &self,
        frames: u32,
        playhead: u64,
        sample_rate: f64,
        playback_active: bool,
        view: View,
    ) {
        let mut tracks_to_chase = [0; MAX_TRACKS];
        let mut chase_count = 0;
        if playback_active
            && hirari_bounce_offline_thread() == 0
            && self.pending_track_midi_chase.swap(false, Ordering::AcqRel)
        {
            for &track in view.active() {
                let Some(runtime) = self.runtime(track) else {
                    continue;
                };
                if runtime.take_midi_chase_request() {
                    self.all_notes_off(track, 0);
                    tracks_to_chase[chase_count] = runtime.track_id();
                    chase_count += 1;
                }
            }
        }
        let mut stage = MidiStage {
            state: self,
            view,
            sample_rate,
            playhead,
        };
        let context = ptr::from_mut(&mut stage).cast();
        unsafe {
            prepare_block_with_track_chase(
                self.midi_clock,
                self.midi_snapshots,
                playhead,
                frames,
                u8::from(playback_active),
                context,
                Some(stage_panic),
                Some(stage_note),
                &tracks_to_chase[..chase_count],
            )
        };
        if playback_active {
            let state = self;
            crate::midi_expression_playback::schedule_block(
                self.midi_expressions.cast_const(),
                playhead..playhead.saturating_add(u64::from(frames)),
                |expression, offset| {
                    state.expression_message(view, expression, offset);
                },
            );
        }
        // Live audition drains after the head clear (which emptied each
        // track's input at block head) and after timeline staging, so a
        // panic reconcile above cannot release a live note-on drained
        // into this same block. Offline bounce never consumes live
        // input: queued messages wait for the live graph.
        if hirari_bounce_offline_thread() == 0 {
            self.drain_live_midi(view);
        }
        // Preview dispatch reads the block in timestamp order, same-sample events
        // in the order they were scheduled.
        unsafe { hirari_midi_buffer_sort_owned(self.block_midi) };
    }

    /// Runs the native MIDI policy over the staged block, then the built-in
    /// voices that make playback audible without a plug-in.
    pub(in crate::engine_block_host) unsafe fn render_preview(
        &self,
        left: *mut f32,
        right: *mut f32,
        frames: u32,
        playhead: u64,
        sample_rate: f64,
        offline: bool,
    ) {
        let events = unsafe { hirari_midi_buffer_event_data(self.block_midi) };
        let count = unsafe { hirari_midi_buffer_event_count(self.block_midi) };
        let mpe = self.mpe.cast::<MpeState>();
        unsafe {
            hirari_midi_process_mpe(mpe, events, count);
            // The preview-staged events are live input for the project voice
            // router; an offline stem render never mutates live MPE state.
            if !offline {
                hirari_mpe_manager_process_midi(self.mpe_manager, events, count);
            }
            hirari_midi_apply_articulations_from_state(mpe.cast_const(), events, count);
        }
        let rate = sample_rate.max(1.0);
        unsafe {
            hirari_preview_synth_process(
                self.preview_synth,
                events,
                count,
                left,
                right,
                frames,
                playhead,
                rate,
                self.macro_control,
            );
            if !offline {
                hirari_preview_sampler_render(self.preview_sampler, rate, left, right, frames);
            }
        }
        if !offline && self.test_tone.load(Ordering::Relaxed) {
            unsafe { hirari_audio_test_tone_render(left, right, frames, playhead, sample_rate) };
        }
    }
}

#[cfg(test)]
mod midi_modifier_math_tests {
    use super::{modified_note_pitch, modified_note_velocity};

    #[test]
    fn midi_modifier_math_transposes_and_scales_within_midi_bounds() {
        assert_eq!(modified_note_pitch(60, 12), 72);
        assert_eq!(modified_note_pitch(60, -12), 48);
        assert_eq!(modified_note_pitch(120, 12), 127);
        assert_eq!(modified_note_pitch(5, -12), 0);
        assert_eq!(modified_note_velocity(100, 0.0, 1.0), 100);
        assert_eq!(modified_note_velocity(100, -20.0, 0.5), 30);
        assert_eq!(modified_note_velocity(100, 0.0, 2.0), 127);
        assert_eq!(modified_note_velocity(1, -100.0, 0.25), 1);
        assert_eq!(modified_note_velocity(0, 0.0, 1.0), 1);
        assert_eq!(modified_note_velocity(127, 100.0, 4.0), 127);
        // Compression pulls toward 64 and the limit caps the result.
        assert_eq!(
            crate::track_runtime::modified_note_velocity(120, 0.0, 1.0, 0.5, 127.0),
            92
        );
        assert_eq!(
            crate::track_runtime::modified_note_velocity(120, 0.0, 1.0, 0.5, 90.0),
            90
        );
        assert_eq!(
            crate::track_runtime::modified_note_velocity(20, 0.0, 1.0, 0.5, 127.0),
            42
        );
        assert_eq!(
            crate::track_runtime::modified_note_velocity(127, 0.0, 1.0, 1.0, 127.0),
            64
        );
        assert_eq!(
            crate::track_runtime::modified_note_velocity(1, 0.0, 1.0, 0.0, 30.0),
            1
        );
    }
}
