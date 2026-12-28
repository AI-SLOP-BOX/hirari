

impl MidiRecordingSession {
    fn elapsed_samples(&self, core: &HirariCore, host_time: u64) -> u64 {
        if host_time <= self.start_host_time {
            return 0;
        }
        let sample_rate = core.get_sample_rate();
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return 0;
        }
        let nanosecond_elapsed = (((host_time - self.start_host_time) as f64 * sample_rate)
            / 1_000_000_000.0)
            .round()
            .max(0.0) as u64;
        if self.synthetic_host_time {
            return nanosecond_elapsed;
        }
        let delta = core.midi_host_time_delta_samples(
            self.start_host_time,
            host_time,
            sample_rate,
        );
        if delta > 0 {
            return delta;
        }
        // The delta helper returns 0 for every pair when the host
        // clock is unavailable (non-mac); sub-sample deltas on a live
        // mach clock stay 0 rather than being read as nanoseconds.
        if core.midi_host_time_now() == 0 {
            nanosecond_elapsed
        } else {
            0
        }
    }

    /// Unwrapped pass index for an absolute sample: pass 0 runs from
    /// the record start to the cycle end, later passes span one cycle
    /// each. Without a cycle everything is pass 0.
    fn pass_index_of(&self, absolute_sample: u64) -> u64 {
        match self.cycle_range {
            Some((cycle_start, cycle_end)) if absolute_sample >= cycle_end => {
                1 + (absolute_sample - cycle_end) / (cycle_end - cycle_start)
            }
            _ => 0,
        }
    }

    /// Folded timeline position of an absolute sample: identity before
    /// the cycle end (so the first pass keeps a pre-cycle segment at its
    /// played positions, like the audio batch's first take), modulo the
    /// cycle span afterwards.
    fn mapped_position(&self, absolute_sample: u64) -> u64 {
        match self.cycle_range {
            Some((cycle_start, cycle_end)) if absolute_sample >= cycle_end => {
                cycle_start + (absolute_sample - cycle_end) % (cycle_end - cycle_start)
            }
            _ => absolute_sample,
        }
    }

    /// Mapped end a note may reach: the pass end (the cycle end, or
    /// unbounded without a cycle), clamped at `punch_out` when set.
    fn end_limit(&self) -> u64 {
        let pass_end = self.cycle_range.map_or(u64::MAX, |(_, end)| end);
        self.punch_out
            .map_or(pass_end, |punch_out| pass_end.min(punch_out))
    }

    /// Mapped end for a note closed by an event at `event_absolute`:
    /// events from a later pass close the note at its own pass limit.
    fn mapped_end_for(&self, note: &MidiRecordingOpenNote, event_absolute: u64) -> u64 {
        let limit = self.end_limit();
        if self.pass_index_of(event_absolute) > note.pass_index {
            return limit;
        }
        self.mapped_position(event_absolute).min(limit)
    }

    /// Passes elapsed up to an unwrapped stop sample: 1 without a cycle,
    /// otherwise one per started pass (a stop exactly on a boundary
    /// still belongs to the pass it completes).
    fn passes_elapsed_at(&self, stop_absolute: u64) -> u64 {
        match self.cycle_range {
            Some((cycle_start, cycle_end)) if stop_absolute > cycle_end => {
                2 + (stop_absolute - 1 - cycle_end) / (cycle_end - cycle_start)
            }
            _ => 1,
        }
    }

    fn end_note(&mut self, source_id: i32, channel: u8, pitch: u8, end_absolute_sample: u64) {
        let key = (source_id, channel, pitch);
        let Some(note) = self.open_notes.get_mut(&key).and_then(|queue| queue.pop_front())
        else {
            return;
        };
        if self.open_notes.get(&key).is_some_and(|queue| queue.is_empty()) {
            self.open_notes.remove(&key);
        }
        let length_samples = self
            .mapped_end_for(&note, end_absolute_sample)
            .saturating_sub(note.mapped_start_sample)
            .max(1);
        self.push_completed(channel, pitch, note, length_samples);
    }

    fn finish_open_notes(&mut self, stop_absolute_sample: u64) {
        let open = std::mem::take(&mut self.open_notes);
        for ((_, channel, pitch), queue) in open {
            for note in queue {
                let length_samples = self
                    .mapped_end_for(&note, stop_absolute_sample)
                    .saturating_sub(note.mapped_start_sample)
                    .max(1);
                self.push_completed(channel, pitch, note, length_samples);
            }
        }
    }

    fn push_completed(
        &mut self,
        channel: u8,
        pitch: u8,
        note: MidiRecordingOpenNote,
        length_samples: u64,
    ) {
        for track_id in &self.track_ids {
            self.note_passes.push(note.pass_index);
            self.notes.push(MidiNoteContract {
                track_id: *track_id,
                region_id: 0,
                pitch,
                midi_channel: channel,
                articulation: 0,
                velocity: note.velocity.clamp(1, 127),
                start_sample: note.mapped_start_sample,
                length_samples: length_samples.max(1),
                lyric: String::new(),
                phoneme: String::new(),
                pitch_curve_cents: Vec::new(),
                vibrato_depth_cents: 0,
                vibrato_rate_millihz: 5_000,
                portamento_samples: 0,
                probability: 100,
                repeat_count: 1,
                take_id: 0,
                voice: 0,
                grace: false,
                stem_up: None,
                fermata: false,
                volta: 0,
                slur_start: false,
                slur_end: false,
                hairpin: 0,
                breath: false,
                ottava: 0,
                ornament: 0,
                arpeggio: false,
                tremolo: 0,
                gliss_start: false,
                gliss_end: false,
                cue: false,
                harmonic: false,
                fingering: 0,
                let_ring: false,
                slash_head: false,
                string_number: 0,
                parenthesized: false,
                note_expression: Vec::new(),
            
                muted: false,});
        }
    }
}

/// Decode note messages from one packet, mirroring the UI learn
/// poll's running-status handling. Other messages only advance the
/// running-status state; they are not recording material.
fn decode_midi_recording_messages(
    data_hex: &str,
    running_status: &mut Option<u8>,
) -> Vec<MidiRecordingMessage> {
    let bytes = data_hex
        .as_bytes()
        .chunks_exact(2)
        .filter_map(|pair| {
            let high = (pair[0] as char).to_digit(16)?;
            let low = (pair[1] as char).to_digit(16)?;
            Some(((high << 4) | low) as u8)
        })
        .collect::<Vec<_>>();
    let mut events = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte >= 0xf8 {
            index += 1;
            continue;
        }
        if byte >= 0x80 {
            if byte >= 0xf0 {
                *running_status = None;
                index += 1;
                while index < bytes.len() && bytes[index] < 0x80 {
                    index += 1;
                }
                continue;
            }
            *running_status = Some(byte);
            index += 1;
            continue;
        }
        let Some(status) = *running_status else {
            index += 1;
            continue;
        };
        let kind = status & 0xf0;
        let data_len = if matches!(kind, 0xc0 | 0xd0) { 1 } else { 2 };
        if index + data_len > bytes.len() {
            break;
        }
        let data1 = bytes[index];
        let data2 = if data_len == 2 { bytes[index + 1] } else { 0 };
        if data1 < 128 && data2 < 128 {
            let channel = status & 0x0f;
            match kind {
                0x80 => events.push(MidiRecordingMessage::NoteOff {
                    channel,
                    pitch: data1,
                }),
                0x90 if data2 > 0 => events.push(MidiRecordingMessage::NoteOn {
                    channel,
                    pitch: data1,
                    velocity: data2,
                }),
                0x90 => events.push(MidiRecordingMessage::NoteOff {
                    channel,
                    pitch: data1,
                }),
                _ => {}
            }
        }
        index += data_len;
    }
    events
}

/// One raw channel-voice message for live audition: the wire bytes as
/// fed to the engine queue (notes, pitchbend, control change,
/// aftertouch, program change). Unlike the recording decoder above,
/// audition forwards every channel message, not only notes.
#[derive(Clone, Copy)]
struct LiveAuditionMessage {
    len: u8,
    data: [u8; 3],
}

/// Decodes channel-voice messages from one packet for live audition,
/// mirroring [`decode_midi_recording_messages`]' running-status
/// handling. System bytes are skipped; a split message at the packet
/// tail is dropped (the host packetizes whole messages in practice).
fn decode_live_audition_messages(
    data_hex: &str,
    running_status: &mut Option<u8>,
) -> Vec<LiveAuditionMessage> {
    let bytes = data_hex
        .as_bytes()
        .chunks_exact(2)
        .filter_map(|pair| {
            let high = (pair[0] as char).to_digit(16)?;
            let low = (pair[1] as char).to_digit(16)?;
            Some(((high << 4) | low) as u8)
        })
        .collect::<Vec<_>>();
    let mut events = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte >= 0xf8 {
            index += 1;
            continue;
        }
        if byte >= 0x80 {
            if byte >= 0xf0 {
                *running_status = None;
                index += 1;
                while index < bytes.len() && bytes[index] < 0x80 {
                    index += 1;
                }
                continue;
            }
            *running_status = Some(byte);
            index += 1;
            continue;
        }
        let Some(status) = *running_status else {
            index += 1;
            continue;
        };
        let kind = status & 0xf0;
        let data_len = if matches!(kind, 0xc0 | 0xd0) { 1 } else { 2 };
        if index + data_len > bytes.len() {
            break;
        }
        let data1 = bytes[index];
        let data2 = if data_len == 2 { bytes[index + 1] } else { 0 };
        if data1 < 128 && data2 < 128 {
            events.push(LiveAuditionMessage {
                len: (data_len + 1) as u8,
                data: [status, data1, data2],
            });
        }
        index += data_len;
    }
    events
}

/// Running status kept across audition feed calls, per
/// `(core, source)`: the live input stream is long-lived, so a
/// running-status packet sequence may span UI poll ticks. Keyed by
/// the core's address the way the UI shell's seen-scene table is.
/// Entries for retired cores are reaped when a new core reuses the
/// slot only by overwrite — a stale entry is inert because its key
/// no longer matches any live core's address check below.
thread_local! {
    static LIVE_AUDITION_RUNNING_STATUS: std::cell::RefCell<
        HashMap<(usize, i32), Option<u8>>,
    > = std::cell::RefCell::new(HashMap::new());
}

/// Input-quantize math for a captured take, mirroring
/// `quantize_track_midi` exactly (round-to-nearest grid target, then
/// move `strength` of the way there; lengths unchanged) so recording
/// commit and the piano-roll Q button agree note for note. Runs on
/// the take's local notes before the single commit transaction, so
/// quantized and unquantized takes share one undo step. `false` only
/// for an invalid grid/strength or a position outside `u64`.
fn quantize_midi_recording_notes(
    notes: &mut [MidiNoteContract],
    grid_samples: u64,
    strength: f32,
) -> bool {
    if grid_samples == 0 || !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
        return false;
    }
    for note in notes.iter_mut() {
        let target = ((note.start_sample as f64 / grid_samples as f64).round()
            * grid_samples as f64) as u64;
        let position = note.start_sample as f64
            + (target as f64 - note.start_sample as f64) * strength as f64;
        if !position.is_finite() || position < 0.0 || position > u64::MAX as f64 {
            return false;
        }
        note.start_sample = position.round() as u64;
    }
    true
}

fn midi_recording_error_json(code: &str, message: &str, track_id: u32) -> String {
    serde_json::json!({
        "ok": false,
        "code": code,
        "message": message,
        "retryable": false,
        "track_id": track_id,
    })
    .to_string()
}
