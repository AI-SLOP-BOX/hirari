

impl HirariCore {
    /// `(type, locked, frozen, record_armed)` for one track from the
    /// live layout, or `None` when the track does not exist. There is
    /// no track-level locked flag in the layout today; `frozen` is the
    /// track edit lock, and a future `locked` layout field is honored
    /// if present.
    fn midi_recording_layout_track(&self, track_id: u32) -> Option<(String, bool, bool, bool)> {
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let tracks = match &layout {
            serde_json::Value::Array(tracks) => tracks.as_slice(),
            serde_json::Value::Object(object) => {
                object.get("tracks").and_then(|tracks| tracks.as_array())?
            }
            _ => return None,
        };
        let track = tracks.iter().find(|track| {
            track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(track_id))
        })?;
        Some((
            track
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            track
                .get("locked")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            track
                .get("frozen")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            track
                .get("record_armed")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        ))
    }

    fn start_midi_recording_inner(
        &self,
        track_ids: &[u32],
        start_sample: u64,
        punch_in: Option<u64>,
        punch_out: Option<u64>,
        cycle_range: Option<(u64, u64)>,
    ) -> Result<(), (&'static str, String)> {
        if track_ids.is_empty()
            || track_ids.len() > 32
            || track_ids.contains(&0)
            || track_ids
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != track_ids.len()
        {
            return Err((
                "midi_recording_track_count_invalid",
                "MIDI recording needs 1 to 32 distinct armed MIDI tracks".to_owned(),
            ));
        }
        if let (Some(punch_in), Some(punch_out)) = (punch_in, punch_out) {
            if punch_out <= punch_in {
                return Err((
                    "midi_recording_punch_range_invalid",
                    "MIDI punch-out must be after punch-in".to_owned(),
                ));
            }
        }
        if punch_out.is_some_and(|punch_out| punch_out <= start_sample) {
            return Err((
                "midi_recording_punch_expired",
                "MIDI punch-out is at or before the record start".to_owned(),
            ));
        }
        // Cycle normalization mirrors the audio batch gate: an ordered
        // range the record start has not already passed enables cycling;
        // anything else is a plain single-pass session.
        let cycle_range =
            cycle_range.filter(|(start, end)| start < end && start_sample < *end);
        for &track_id in track_ids {
            let Some((track_type, locked, frozen, _record_armed)) =
                self.midi_recording_layout_track(track_id)
            else {
                return Err((
                    "midi_recording_track_not_found",
                    format!("MIDI recording track {track_id} does not exist"),
                ));
            };
            if !matches!(track_type.as_str(), "Midi" | "MIDI" | "Instrument") {
                return Err((
                    "midi_recording_track_not_midi",
                    format!("Track {track_id} is not a MIDI or Instrument track"),
                ));
            }
            if locked {
                return Err((
                    "midi_recording_track_locked",
                    format!("Track {track_id} is locked"),
                ));
            }
            if frozen {
                return Err((
                    "midi_recording_track_frozen",
                    format!("Track {track_id} is frozen"),
                ));
            }
        }
        {
            let slot = self
                .midi_recording_session
                .lock()
                .map_err(|_| {
                    (
                        "midi_recording_unavailable",
                        "MIDI recording session lock is poisoned".to_owned(),
                    )
                })?;
            if slot.as_ref().is_some_and(|session| session.active) {
                return Err((
                    "midi_recording_already_active",
                    "A MIDI recording is already active".to_owned(),
                ));
            }
        }
        let sample_rate = self.get_sample_rate();
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return Err((
                "midi_recording_invalid_sample_rate",
                "MIDI recording needs a valid project sample rate".to_owned(),
            ));
        }
        // Packets queued before this start belong to no capture: drain
        // and discard them so a note played before record cannot land
        // in the take. The learn panel's retrospective buffer keeps
        // only what it already consumed on earlier ticks.
        let _ = self.poll_midi_input_json();
        #[cfg(target_os = "macos")]
        if !self.start_midi_input() {
            return Err((
                "midi_input_unavailable",
                "CoreMIDI input could not be started".to_owned(),
            ));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = self.start_midi_input();
        let origin = self.midi_host_time_now();
        let session = MidiRecordingSession {
            track_ids: track_ids.to_vec(),
            start_sample,
            start_host_time: origin,
            synthetic_host_time: origin == 0,
            last_host_time: origin,
            punch_in,
            punch_out,
            cycle_range,
            last_elapsed_samples: 0,
            active: true,
            auto_stop_requested: false,
            running_status: HashMap::new(),
            open_notes: HashMap::new(),
            notes: Vec::new(),
            note_passes: Vec::new(),
            last_committed_notes: 0,
            last_committed_note_passes: Vec::new(),
        };
        let mut slot = self
            .midi_recording_session
            .lock()
            .map_err(|_| {
                (
                    "midi_recording_unavailable",
                    "MIDI recording session lock is poisoned".to_owned(),
                )
            })?;
        if slot.as_ref().is_some_and(|session| session.active) {
            return Err((
                "midi_recording_already_active",
                "A MIDI recording is already active".to_owned(),
            ));
        }
        *slot = Some(session);
        Ok(())
    }

    /// Starts transport MIDI recording on one track at the current
    /// playhead. Returns false (and starts nothing) for a missing,
    /// non-MIDI, locked, or frozen track; see the diagnostic twin for
    /// the refusal code.
    pub fn start_midi_recording(&self, track_id: u32) -> bool {
        self.start_midi_recording_inner(&[track_id], self.get_playhead(), None, None, None)
            .is_ok()
    }

    pub fn start_midi_recording_diagnostic_json(&self, track_id: u32) -> String {
        let start_sample = self.get_playhead();
        match self.start_midi_recording_inner(&[track_id], start_sample, None, None, None) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "start_midi_recording",
                "track_ids": [track_id],
                "start_sample": start_sample,
            })
            .to_string(),
            Err((code, message)) => midi_recording_error_json(code, &message, track_id),
        }
    }

    /// Multi-track start with the transport's punch range (samples),
    /// mirroring `start_recording_capture_with_punch` for audio.
    pub fn start_midi_recording_tracks_diagnostic_json(
        &self,
        track_ids: &[u32],
        start_sample: u64,
        punch_in: Option<u64>,
        punch_out: Option<u64>,
    ) -> String {
        self.start_midi_recording_tracks_with_cycle_diagnostic_json(
            track_ids,
            start_sample,
            punch_in,
            punch_out,
            None,
        )
    }

    /// Multi-track start with punch and an optional cycle range
    /// `(start, end)` in samples. With a cycle, passes fold onto the
    /// cycle span (see the session docs), punch applies per pass, and
    /// punch-out no longer auto-stops the take.
    pub fn start_midi_recording_tracks_with_cycle_diagnostic_json(
        &self,
        track_ids: &[u32],
        start_sample: u64,
        punch_in: Option<u64>,
        punch_out: Option<u64>,
        cycle_range: Option<(u64, u64)>,
    ) -> String {
        // Normalized exactly as the session does, so the diagnostic
        // reports the cycle that will actually run.
        let cycle_range =
            cycle_range.filter(|(start, end)| start < end && start_sample < *end);
        match self.start_midi_recording_inner(
            track_ids,
            start_sample,
            punch_in,
            punch_out,
            cycle_range,
        ) {
            Ok(()) => {
                let mut value = serde_json::json!({
                    "ok": true,
                    "operation": "start_midi_recording",
                    "track_ids": track_ids,
                    "start_sample": start_sample,
                    "punch_in": punch_in,
                    "punch_out": punch_out,
                });
                if let Some((cycle_start, cycle_end)) = cycle_range {
                    value["cycle_start"] = cycle_start.into();
                    value["cycle_end"] = cycle_end.into();
                }
                value.to_string()
            }
            Err((code, message)) => midi_recording_error_json(
                code,
                &message,
                track_ids.first().copied().unwrap_or(0),
            ),
        }
    }

    /// Feed seam shared by the real input drain and tests: packets in
    /// the `poll_midi_input_json` shape become session events. Returns
    /// the number of decoded note messages; 0 while no recording is
    /// active (the stream then belongs to the learn panel).
    pub fn append_midi_recording_input_json(&self, packets_json: &str) -> usize {
        let packets = serde_json::from_str::<Vec<MidiRecordingPacket>>(packets_json)
            .unwrap_or_default();
        self.feed_midi_recording_packets(packets)
    }

    fn feed_midi_recording_packets(&self, packets: Vec<MidiRecordingPacket>) -> usize {
        let mut slot = match self.midi_recording_session.lock() {
            Ok(slot) => slot,
            Err(_) => return 0,
        };
        let Some(session) = slot.as_mut().filter(|session| session.active) else {
            return 0;
        };
        let mut decoded = 0usize;
        for packet in packets {
            let mut host_time = packet.host_time;
            if host_time == 0 {
                host_time = self.midi_host_time_now();
                if host_time == 0 {
                    host_time = session.start_host_time;
                }
            }
            // A zero origin (no live host clock) or a timestamp before
            // the origin can only be the synthetic/test feed: adopt it
            // as the origin and use nanosecond elapsed math. The
            // last-host-time floor resets with the origin: it was seeded
            // from the live clock at start, which on hosts with a real
            // monotonic clock (Linux) sits far above a synthetic feed's
            // timestamps and would otherwise inflate the stop elapsed
            // by the host uptime.
            if session.start_host_time == 0 || host_time < session.start_host_time {
                session.start_host_time = host_time;
                session.last_host_time = host_time;
                session.last_elapsed_samples = 0;
                session.synthetic_host_time = true;
            }
            let elapsed = session.elapsed_samples(self, host_time);
            let sample = session.start_sample.saturating_add(elapsed);
            // A pass-boundary crossing closes every still-open note at
            // its pass end before this packet's messages run, so a held
            // note never bleeds across the wrap into the next pass.
            let previous_sample =
                session.start_sample.saturating_add(session.last_elapsed_samples);
            if session.pass_index_of(sample) > session.pass_index_of(previous_sample) {
                session.finish_open_notes(sample);
            }
            // Punch-out auto-stops only without a cycle: with cycling the
            // take keeps wrapping every pass until transport stop.
            if session.cycle_range.is_none()
                && session.punch_out.is_some_and(|punch_out| sample >= punch_out)
            {
                session.auto_stop_requested = true;
            }
            let mapped_sample = session.mapped_position(sample);
            let messages = {
                let running_status = session
                    .running_status
                    .entry(packet.source_unique_id)
                    .or_default();
                decode_midi_recording_messages(&packet.data_hex, running_status)
            };
            // Only note-decoding packets advance the session's
            // last-host-time floor: clock/keep-alive packets carry no
            // recording material, and on a shared host queue a foreign
            // real-clock packet drained at stop must not stretch a
            // synthetic session's elapsed time by the host uptime.
            if !messages.is_empty() {
                session.last_host_time = session.last_host_time.max(host_time);
                session.last_elapsed_samples = elapsed;
            }
            for message in messages {
                decoded += 1;
                match message {
                    MidiRecordingMessage::NoteOn {
                        channel,
                        pitch,
                        velocity,
                    } => {
                        // Punch is judged in folded coordinates, so the
                        // window applies inside every cycle pass; without
                        // a cycle the folded position is the absolute one.
                        if session.punch_in.is_some_and(|punch_in| mapped_sample < punch_in)
                            || session
                                .punch_out
                                .is_some_and(|punch_out| mapped_sample >= punch_out)
                        {
                            continue;
                        }
                        if velocity == 0 {
                            session.end_note(
                                packet.source_unique_id,
                                channel,
                                pitch,
                                sample,
                            );
                            continue;
                        }
                        let pass_index = session.pass_index_of(sample);
                        let queue = session
                            .open_notes
                            .entry((packet.source_unique_id, channel, pitch))
                            .or_default();
                        if queue.len() < 64 {
                            queue.push_back(MidiRecordingOpenNote {
                                mapped_start_sample: mapped_sample,
                                pass_index,
                                velocity,
                            });
                        }
                    }
                    MidiRecordingMessage::NoteOff { channel, pitch } => {
                        session.end_note(packet.source_unique_id, channel, pitch, sample);
                    }
                }
            }
        }
        decoded
    }

    /// Drains the shared CoreMIDI input queue into the active MIDI
    /// recording session and returns the decoded note count. While a
    /// recording is active this owns the drain (see the session type
    /// docs); while inactive it drains nothing.
    pub fn poll_midi_recording(&self) -> usize {
        if !self.midi_recording_active() {
            return 0;
        }
        let packets_json = self.poll_midi_input_json();
        self.append_midi_recording_input_json(&packets_json)
    }

    pub fn midi_recording_active(&self) -> bool {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.active))
            .unwrap_or(false)
    }

    pub fn midi_recording_auto_stop_requested(&self) -> bool {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.auto_stop_requested))
            .unwrap_or(false)
    }

    pub fn midi_recording_track_ids(&self) -> Vec<u32> {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .map(|session| session.track_ids.clone())
            })
            .unwrap_or_default()
    }

    /// Notes committed by the most recent stopped MIDI recording
    /// (0 after a discard or an empty capture).
    pub fn midi_recording_last_committed_notes(&self) -> usize {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .map(|session| session.last_committed_notes)
            })
            .unwrap_or(0)
    }

    /// Unwrapped pass index per note of the most recent committed
    /// MIDI recording, in captured (completion) order — the per-pass
    /// partition of the folded take, retained for the future MIDI
    /// comp registration point. Empty after a discard, an empty
    /// capture, or before any commit.
    pub(crate) fn midi_recording_last_committed_note_passes(&self) -> Vec<u64> {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .map(|session| session.last_committed_note_passes.clone())
            })
            .unwrap_or_default()
    }

    /// Completed notes captured so far in the active (or last) session.
    pub fn midi_recording_captured_notes(&self) -> usize {
        self.midi_recording_session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.notes.len()))
            .unwrap_or(0)
    }
}

impl HirariCore {
    /// The engine block state behind this core, for live-MIDI enqueue.
    fn live_audition_block(&self) -> *mut std::ffi::c_void {
        self.engine_opt()
            .map_or(std::ptr::null_mut(), |engine| crate::get_unified_engine(engine).block())
    }

    /// Whether `track_id` may audition live input right now: the
    /// track must exist, be MIDI/Instrument, and be neither locked
    /// nor frozen, and its stored input-monitor mode must admit it
    /// (`TrackRuntime::input_monitor_audible_at`: In always, Off
    /// never, Auto only while record-armed or a recording/reserved
    /// capture is running). A track with no readable monitor mode is
    /// refused rather than guessed audible.
    fn live_audition_audible(&self, track_id: u32) -> bool {
        let Some((track_type, locked, frozen, armed)) =
            self.midi_recording_layout_track(track_id)
        else {
            return false;
        };
        if !matches!(track_type.as_str(), "Midi" | "MIDI" | "Instrument") || locked || frozen {
            return false;
        }
        let Some(mode) = self.track_input_monitor_mode(track_id) else {
            return false;
        };
        let recording = self.recording_preview_active() || self.midi_recording_active();
        crate::track_runtime::TrackRuntime::input_monitor_audible_at(mode, armed, recording)
    }

    /// Enqueues one raw channel-voice message for live audition,
    /// gated by the track's input-monitor mode (see
    /// `live_audition_audible`). A refusal is logged and enqueues
    /// nothing. The engine queue validates the message again.
    pub fn enqueue_live_midi_audition(&self, track_id: u32, data: &[u8]) -> bool {
        if !self.live_audition_audible(track_id) {
            log::debug!(
                "live MIDI audition refused for track {track_id}: input monitor does not admit it"
            );
            return false;
        }
        self.enqueue_live_midi_unchecked(track_id, data)
    }

    /// Enqueues without the monitor gate. For the feed below (which
    /// checks the gate once per batch) and for release messages.
    fn enqueue_live_midi_unchecked(&self, track_id: u32, data: &[u8]) -> bool {
        let block = self.live_audition_block();
        if block.is_null() || data.is_empty() || data.len() > 3 {
            return false;
        }
        unsafe {
            crate::engine_block_host::hirari_engine_block_enqueue_live_midi(
                block,
                track_id,
                data.as_ptr(),
                data.len() as u32,
            ) != 0
        }
    }

    /// All-notes-off for live audition: enqueues CC 123 on channel 1
    /// (`B0 7B 00`). The engine drain expands it through the
    /// articulation all-notes-off (CC 123 every channel plus a
    /// note-off per held key), so a track switch or transport stop
    /// releases held live notes even when the track's monitor mode
    /// has since changed — this release path is deliberately not
    /// monitor-gated.
    pub fn enqueue_live_midi_all_notes_off(&self, track_id: u32) -> bool {
        self.enqueue_live_midi_unchecked(track_id, &[0xb0, 123, 0])
    }

    /// Feeds one `poll_midi_input_json` batch to live audition on
    /// `track_id`: every channel-voice message (notes, pitchbend,
    /// CC, aftertouch, program) is enqueued in packet order. Returns
    /// the enqueued count; 0 when the monitor mode refuses the track
    /// (the batch is still consumed by the caller's drain — that is
    /// the point of the single-drainer arbitration) or when no
    /// packets decode. Running status is kept across calls per
    /// source (see `LIVE_AUDITION_RUNNING_STATUS`).
    pub fn feed_live_midi_audition_json(&self, packets_json: &str, track_id: u32) -> usize {
        if !self.live_audition_audible(track_id) {
            log::debug!(
                "live MIDI audition refused for track {track_id}: input monitor does not admit it"
            );
            return 0;
        }
        let packets = serde_json::from_str::<Vec<MidiRecordingPacket>>(packets_json)
            .unwrap_or_default();
        let core_key = self as *const HirariCore as usize;
        let mut enqueued = 0usize;
        for packet in packets {
            let messages = LIVE_AUDITION_RUNNING_STATUS.with(|statuses| {
                let mut statuses = statuses.borrow_mut();
                let running = statuses.entry((core_key, packet.source_unique_id)).or_default();
                decode_live_audition_messages(&packet.data_hex, running)
            });
            for message in messages {
                if self.enqueue_live_midi_unchecked(track_id, &message.data[..message.len as usize])
                {
                    enqueued += 1;
                }
            }
        }
        enqueued
    }

    /// Live audition messages queued in the engine for the next block.
    pub fn live_midi_audition_pending(&self) -> u32 {
        let block = self.live_audition_block();
        if block.is_null() {
            return 0;
        }
        unsafe { crate::engine_block_host::hirari_engine_block_live_midi_pending(block) }
    }

    /// Live audition messages evicted by the engine queue's cap.
    pub fn live_midi_audition_dropped(&self) -> u64 {
        let block = self.live_audition_block();
        if block.is_null() {
            return 0;
        }
        unsafe { crate::engine_block_host::hirari_engine_block_live_midi_dropped(block) }
    }
}
