use crate::ameui::*;

/// Meter-true count-in span: how many beats of clicks run before a
/// record start, and whether the timeline start cut it short.
///
/// The span covers `bars` measure segments ending at the playhead,
/// measured between real measure starts (the ruler's meter map), so a
/// bar of 3/4 counts 3 beats and a bar of 6/8 counts 3 quarter-note
/// beats — never the old flat `bars * 4`. When the playhead sits
/// mid-bar the final segment is partial (the count-in starts at that
/// bar's downbeat); when the playhead sits exactly on a barline the
/// final segment is the whole bar ending there. `truncated` is set
/// when fewer than `bars` segments exist before the playhead, i.e.
/// the walk clamped at the first measure instead of silently
/// shortening the count-in.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PrecountSpan {
    beats: f64,
    truncated: bool,
}

fn precount_span(measure_start_beats: &[f32], playhead_beat: f64, bars: u32) -> PrecountSpan {
    if bars == 0 || !playhead_beat.is_finite() || playhead_beat <= 0.0 {
        return PrecountSpan {
            beats: 0.0,
            truncated: false,
        };
    }
    if measure_start_beats.is_empty() {
        // No meter map at all: the pre-meter-map fallback (4/4 bars).
        return PrecountSpan {
            beats: f64::from(bars) * 4.0,
            truncated: false,
        };
    }
    // The segment ending at the playhead: the last measure start
    // strictly before it (or the first start, when the playhead is in
    // the opening bar). A playhead exactly on a barline therefore
    // counts the bar that ends there as its final segment.
    const EPSILON: f64 = 1e-6;
    let end_index = measure_start_beats
        .iter()
        .rposition(|start| f64::from(*start) < playhead_beat - EPSILON)
        .unwrap_or(0);
    let available_segments = (end_index + 1) as u32;
    let start_index = end_index + 1 - available_segments.min(bars) as usize;
    let start_beat = f64::from(measure_start_beats[start_index.min(measure_start_beats.len() - 1)]);
    PrecountSpan {
        beats: (playhead_beat - start_beat).max(0.0),
        truncated: available_segments < bars,
    }
}

/// Whether a record start with a count-in must switch the click on.
/// The count-in selector is offered unconditionally, but clicks only
/// sound with the metronome enabled (engine-owned, persisted in the
/// project document), so bars > 0 with the click off auto-enables it
/// instead of silently recording without a count-in.
fn should_auto_enable_metronome(precount_bars: u32, metronome_enabled: bool) -> bool {
    precount_bars > 0 && !metronome_enabled
}

/// Makes the count-in click available for one record start: with a
/// count-in requested and the click off, enables the (void,
/// engine-owned) metronome setter and verifies by re-reading — the
/// same checked pattern the transport metronome button uses. The
/// click stays on afterwards; the start feedback names it. Returns
/// `(auto_enabled, click_available)`; either record path (audio
/// capture or MIDI-only) consumes the pair identically.
fn ensure_count_in_click(
    core: &HirariCore,
    metronome_mirror: &State<bool>,
    precount_bars: u32,
) -> (bool, bool) {
    let mut metronome_auto_enabled = false;
    if should_auto_enable_metronome(precount_bars, core.is_metronome_enabled()) {
        core.set_metronome_enabled(true);
        metronome_auto_enabled = core.is_metronome_enabled();
        if metronome_auto_enabled {
            metronome_mirror.set(true);
        } else {
            log::warn!("count-in requested but the metronome could not be enabled");
        }
    }
    let click_available = precount_bars == 0 || core.is_metronome_enabled();
    (metronome_auto_enabled, click_available)
}

/// Combined record leader for one capture anchor (the punch-in when
/// punching, otherwise the record position): how far before the anchor
/// the transport must start rolling so the player hears context, and
/// how much of that span is count-in click bars.
///
/// Order is count-in first, then pre-roll, then capture: the pre-roll
/// span covers `preroll_bars` measure segments ending at the anchor
/// (the same meter-true walk as `precount_span`), and the count-in
/// span then covers `precount_bars` segments ending at the pre-roll
/// start. The count-in segment only exists when the click is
/// available; the pre-roll segment needs no click. Either span clamps
/// at sample zero with its `*_truncated` flag set instead of silently
/// shortening. With `preroll_bars == 0` the pre-roll start is the
/// anchor and the count-in span is exactly the historical one ending
/// at the playhead.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RecordLeader {
    /// Transport start sample: anchor − pre-roll − count-in.
    playback_start: u64,
    preroll_frames: u64,
    precount_frames: u64,
    preroll_truncated: bool,
    precount_truncated: bool,
}

fn record_leader(
    measure_start_beats: &[f32],
    anchor_sample: u64,
    preroll_bars: u32,
    precount_bars: u32,
    click_available: bool,
    samples_to_beats: impl Fn(u64) -> f64,
    beats_to_samples: impl Fn(f64) -> u64,
) -> RecordLeader {
    let preroll = precount_span(
        measure_start_beats,
        samples_to_beats(anchor_sample),
        preroll_bars,
    );
    let preroll_requested = beats_to_samples(preroll.beats);
    let preroll_frames = preroll_requested.min(anchor_sample);
    let preroll_start = anchor_sample - preroll_frames;
    let effective_precount_bars = if click_available { precount_bars } else { 0 };
    let count_in = precount_span(
        measure_start_beats,
        samples_to_beats(preroll_start),
        effective_precount_bars,
    );
    let precount_requested = beats_to_samples(count_in.beats);
    let precount_frames = precount_requested.min(preroll_start);
    RecordLeader {
        playback_start: preroll_start - precount_frames,
        preroll_frames,
        precount_frames,
        preroll_truncated: preroll_bars > 0
            && (preroll.truncated || preroll_requested > anchor_sample),
        precount_truncated: effective_precount_bars > 0
            && (count_in.truncated || precount_requested > preroll_start),
    }
}

/// Whether any MIDI/Instrument track is record-armed. Used to let a
/// MIDI-only record start through without an audio input device: the
/// MIDI capture is host-time based and rides the shared CoreMIDI
/// stream, not the audio driver queue.
fn has_armed_midi_track(core: &HirariCore) -> bool {
    parse_arrange_tracks(&core.get_project_layout_json(), |sample| {
        core.samples_to_beats(sample)
    })
    .iter()
    .any(|track| {
        track.record_armed && matches!(track.kind.as_str(), "Midi" | "MIDI" | "Instrument")
    })
}

/// Whether a layout kind carries MIDI audition. The arrange mirror
/// spells the piano kind `Midi`.
fn is_midi_audition_kind(kind: &str) -> bool {
    matches!(kind, "Midi" | "MIDI" | "Instrument")
}

/// Live-audition target decision, pure: while a recording runs or the
/// MIDI LEARN panel is open, neither owns the stream for audition
/// (recording drains it in `poll_transport_recording` first, the
/// learn poll owns it while open). Otherwise the first armed
/// MIDI/Instrument track wins, falling back to the piano-selected
/// track when that track is a MIDI kind. `armed_track` /
/// `selected_track` are the already-kind-filtered ids.
fn live_audition_decision(
    recording: bool,
    learn_open: bool,
    armed_track: Option<u32>,
    selected_track: Option<u32>,
) -> Option<u32> {
    if recording || learn_open {
        return None;
    }
    armed_track.or(selected_track)
}

/// The previous audition track to release with all-notes-off when
/// the audition target changes or audition stops: `Some(previous)`
/// exactly when a previous target exists and differs from the next
/// (including `None`, i.e. stop).
fn live_audition_release_on_switch(previous: Option<u32>, next: Option<u32>) -> Option<u32> {
    match previous {
        Some(previous) if next != Some(previous) => Some(previous),
        _ => None,
    }
}

/// Last live-audition target per core, so a track switch can release
/// the previous track's held notes. Keyed by core address, following
/// the shell's seen-scene thread-local precedent.
thread_local! {
    static LAST_LIVE_AUDITION_TRACK: std::cell::RefCell<Option<(usize, u32)>> =
        const { std::cell::RefCell::new(None) };
}

/// Independent punch window for a MIDI take: the punch points when
/// enabled with a complete ordered pair the playhead has not passed.
/// The cycle range is no longer borrowed as a punch: it travels as its
/// own session input (see `midi_transport_cycle`) so the core can apply
/// punch per pass while the take keeps cycling.
fn midi_transport_punch(core: &HirariCore, playhead: u64) -> (Option<u64>, Option<u64>) {
    if core.is_punch_enabled() {
        if let (Some(start), Some(end)) = (core.punch_start_sample(), core.punch_end_sample()) {
            if start < end && playhead < end {
                return (Some(playhead.max(start)), Some(end));
            }
        }
    }
    (None, None)
}

/// Cycle range for a MIDI take while the loop is on, mirroring the
/// audio capture's `set_recording_capture_cycle_range` gate: an ordered
/// range the playhead has not passed. With a cycle the core folds every
/// pass onto the span and punch-out no longer auto-stops the take.
fn midi_transport_cycle(core: &HirariCore, playhead: u64) -> Option<(u64, u64)> {
    if core.is_loop_enabled() {
        let cycle_start = core.cycle_start_sample();
        let cycle_end = core.cycle_end_sample();
        if cycle_start < cycle_end && playhead < cycle_end {
            return Some((cycle_start, cycle_end));
        }
    }
    None
}

/// Punch locator range in beats for the arrange ruler band, or `None`
/// when punch is disabled or either point is missing/inverted. Pure
/// segment construction: the caller supplies the sample-to-beat
/// conversion (the core's, like the cycle mirror), so the enabled/set
/// gating is unit-testable without an engine. The cycle range is
/// deliberately not consulted — punch and cycle render independently.
pub(in crate::ameui) fn punch_locator_range_beats(
    enabled: bool,
    start_sample: Option<u64>,
    end_sample: Option<u64>,
    samples_to_beats: impl Fn(u64) -> f64,
) -> Option<(f64, f64)> {
    if !enabled {
        return None;
    }
    let (start_sample, end_sample) = (start_sample?, end_sample?);
    if start_sample >= end_sample {
        return None;
    }
    let start_beat = samples_to_beats(start_sample);
    let end_beat = samples_to_beats(end_sample);
    if !start_beat.is_finite() || !end_beat.is_finite() || end_beat <= start_beat {
        return None;
    }
    Some((start_beat, end_beat))
}

/// Punch locator range read straight from the core getters at paint
/// time. No mirror state: unlike the cycle brace (draggable in the
/// ruler, hence mirrored into beats state by the arrange refresh),
/// punch points are only set by the transport buttons, and the paint
/// pass runs after those sets land.
pub(in crate::ameui) fn punch_locator_range(core: &HirariCore) -> Option<(f64, f64)> {
    punch_locator_range_beats(
        core.is_punch_enabled(),
        core.punch_start_sample(),
        core.punch_end_sample(),
        |sample| core.samples_to_beats(sample),
    )
}

/// Input-quantize strengths in cycler order, mirroring the piano
/// tool row's strength cycler (`piano.quantize_strength` cell).
const INPUT_QUANTIZE_STRENGTHS: [f32; 4] = [1.0, 0.75, 0.5, 0.25];

/// `(grid_beats, strength)` for an input-quantized MIDI commit, or
/// `None` when the toggle is off (today's unquantized behavior). The
/// grid follows the piano-roll Q button: `4.0 / snap_division`
/// beats, at the strength cycler's fraction.
fn input_quantize_params(
    enabled: bool,
    snap_division: f32,
    strength_index: u32,
) -> Option<(f32, f32)> {
    if !enabled {
        return None;
    }
    let step = 4.0 / snap_division.max(1.0);
    if !step.is_finite() || step <= 0.0 {
        return None;
    }
    Some((
        step,
        INPUT_QUANTIZE_STRENGTHS[strength_index.min(3) as usize],
    ))
}

/// Parses a core MIDI-recording diagnostic envelope into
/// `(ok, committed_notes, message, quantized, passes)`. A malformed
/// envelope is a failed start/commit carrying the raw text as its
/// message. `passes` is the elapsed cycle-pass count (1 without a
/// cycle, 0 on malformed/failed envelopes that omit it).
fn parse_midi_recording_diagnostic(json: &str) -> (bool, usize, String, bool, usize) {
    let value: serde_json::Value = match serde_json::from_str(json) {
        Ok(value) => value,
        Err(_) => return (false, 0, json.to_owned(), false, 0),
    };
    let ok = value
        .get("ok")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let committed_notes = value
        .get("committed_notes")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize;
    let quantized = value
        .get("quantized")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let passes = value
        .get("passes")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize;
    let message = value
        .get("message")
        .and_then(serde_json::Value::as_str)
        .or_else(|| value.get("code").and_then(serde_json::Value::as_str))
        .unwrap_or("MIDI recording failed")
        .to_owned();
    (ok, committed_notes, message, quantized, passes)
}

impl HirariAmeApp {
    pub(in crate::ameui) fn set_transport_feedback(&self, message: String) {
        self.transport_feedback.set(Some(message));
    }

    /// Session count-in length in bars, adopting the persisted
    /// preference over the untouched launch default (1) at the
    /// record-start sites that consume it: the session State resets
    /// each launch, so the stored preference (written by the
    /// audio-settings selector) wins over that default. A selector
    /// change persists immediately and moves the state off the
    /// default, so within a session this is a no-op after the first
    /// start and an explicit choice is never overridden.
    fn adopted_precount_bars(&self) -> u32 {
        let mut precount_bars = self.precount_bars.get().min(4);
        if precount_bars == 1 {
            if let Some(stored) = crate::settings::load_audio() {
                let stored_bars = stored.precount_bars.min(4);
                if stored_bars != precount_bars {
                    self.precount_bars.set(stored_bars);
                    precount_bars = stored_bars;
                }
            }
        }
        precount_bars
    }

    /// Records a poll-mirror parse failure and surfaces it once per
    /// distinct error: the caller keeps its last good state and the
    /// same error is not re-logged or re-shown every tick. A different
    /// error for the same source replaces the stored one and surfaces
    /// again; success clears the source via `clear_poll_mirror_error`.
    pub(in crate::ameui) fn note_poll_mirror_error(&self, source: &'static str, err: String) {
        {
            let mut errors = self.poll_mirror_errors.borrow_mut();
            if errors.get(source).is_some_and(|stored| stored == &err) {
                return;
            }
            errors.insert(source, err.clone());
        }
        log::warn!("poll mirror {source} failed: {err}; keeping last good state");
        self.set_transport_feedback(format!(
            "{source} unavailable — keeping last good state ({err})"
        ));
    }

    pub(in crate::ameui) fn clear_poll_mirror_error(&self, source: &'static str) {
        self.poll_mirror_errors.borrow_mut().remove(source);
    }

    pub(in crate::ameui) fn poll_transport_recording(&mut self, core: &HirariCore) {
        self.poll_recording_placement(core);
        let commands = std::mem::take(&mut *self.transport_commands.borrow_mut());
        for command in commands {
            match command {
                TransportCommand::Stop => self.finish_transport_recording(core, None),
                TransportCommand::TogglePlay if core.is_playing() => {
                    self.finish_transport_recording(core, None);
                }
                TransportCommand::TogglePlay => {
                    if !core.try_set_playing(true) {
                        self.set_transport_feedback(
                            "Playback needs an active audio device".to_owned(),
                        );
                    }
                }
                TransportCommand::ToggleRecord
                    if self.recording_routes.is_some() || core.midi_recording_active() =>
                {
                    self.finish_transport_recording(core, None);
                }
                TransportCommand::ToggleRecord if self.recording_processing.get() => {
                    self.set_transport_feedback("Preparing recorded audio…".to_owned());
                }
                TransportCommand::ToggleRecord if self.audio_export_busy() => {
                    self.set_transport_feedback(
                        "Finish or cancel the audio export before recording".to_owned(),
                    );
                }
                TransportCommand::ToggleRecord => {
                    let channels = core.get_audio_input_channel_count();
                    // A MIDI-only take needs no audio input; the start
                    // path below refuses when neither audio nor MIDI
                    // tracks are armed.
                    if (!core.is_audio_device_ready() || channels == 0)
                        && !has_armed_midi_track(core)
                    {
                        self.set_transport_feedback(
                            "Recording needs an active audio input".to_owned(),
                        );
                        continue;
                    }
                    if let Err(error) = self.start_transport_recording(core, channels) {
                        self.set_transport_feedback(format!("Recording could not start: {error}"));
                    } else if self.recording_routes.is_some()
                        && !core.is_playing()
                        && !core.try_set_playing(true)
                    {
                        self.finish_transport_recording(core, Some("Playback could not start"));
                    } else if self.recording_routes.is_none() && !core.is_playing() {
                        // MIDI-only capture progresses on host time even
                        // when the audio transport cannot roll; start
                        // playback best-effort for punch/cycle context.
                        let _ = core.try_set_playing(true);
                    }
                }
            }
        }
        if self.recording_routes.is_some() {
            let failure = core
                .poll_recording_capture()
                .err()
                .map(|error| error.to_string());
            if let Some(reason) = failure {
                self.finish_transport_recording(core, Some(&reason));
            } else if !core.is_playing()
                || !core.is_audio_device_ready()
                || core.get_audio_input_channel_count() == 0
            {
                self.finish_transport_recording(core, Some("Audio transport interrupted"));
            } else if core.recording_capture_auto_stop_requested() {
                self.finish_transport_recording(core, None);
            }
        }
        if core.midi_recording_active() {
            // Owns the destructive CoreMIDI drain while recording:
            // this poll runs before the MIDI LEARN poll in
            // `poll_engine`, so the learn panel sees no packets in
            // recording ticks and cannot double-consume them.
            core.poll_midi_recording();
            if core.midi_recording_auto_stop_requested() {
                self.finish_transport_recording(core, None);
            }
        }
        self.poll_live_midi_audition(core);
        self.playing.set(core.is_playing());
    }

    /// Live-audition fan-out (round-15 P1-1): when neither a recording
    /// nor the MIDI LEARN panel owns the shared CoreMIDI stream, this
    /// poll is the single drainer — it drains `poll_midi_input_json`
    /// and enqueues the channel messages to the audition target
    /// (first armed MIDI/Instrument track, else the piano-selected
    /// MIDI track), through the core wrapper's monitor gate. Runs
    /// after the recording poll above, so recording keeps first
    /// claim on the stream in recording ticks.
    ///
    /// A target change (or audition stopping) releases the previous
    /// track with all-notes-off before the new target is fed.
    /// `start_midi_input` is idempotent while the host port is open;
    /// the learn poll's `midi_input_started` flag is deliberately not
    /// touched here, so the engine poll's learn-closed branch does
    /// not stop the input out from under audition each tick (the
    /// learn panel still starts/stops its own ownership when it
    /// opens and closes).
    pub(in crate::ameui) fn poll_live_midi_audition(&mut self, core: &HirariCore) {
        let recording = self.recording_routes.is_some() || core.midi_recording_active();
        let learn_open = self.show_midi.get();
        let tracks = self.tracks.get();
        let armed_track = tracks
            .iter()
            .find(|track| track.record_armed && is_midi_audition_kind(&track.kind))
            .map(|track| track.id);
        let piano_track = self.piano_track.get();
        let selected_track = tracks
            .iter()
            .find(|track| track.id == piano_track && is_midi_audition_kind(&track.kind))
            .map(|track| track.id);
        let target = live_audition_decision(recording, learn_open, armed_track, selected_track);

        let core_key = core as *const HirariCore as usize;
        let previous = LAST_LIVE_AUDITION_TRACK.with(|last| {
            let mut slot = last.borrow_mut();
            let previous = slot
                .filter(|(key, _)| *key == core_key)
                .map(|(_, track_id)| track_id);
            *slot = target.map(|track_id| (core_key, track_id));
            previous
        });
        if let Some(release) = live_audition_release_on_switch(previous, target) {
            core.enqueue_live_midi_all_notes_off(release);
        }

        let Some(target) = target else {
            return;
        };
        if core.start_midi_input() {
            let packets = core.poll_midi_input_json();
            core.feed_live_midi_audition_json(&packets, target);
        }
    }

    /// MIDI-only record start (no audio routes): opens the core MIDI
    /// recording session on the armed MIDI/Instrument tracks. The
    /// shared record leader applies exactly as on the audio path —
    /// count-in clicks first (auto-enabling the metronome when the
    /// click is off), then pre-roll context, then capture — with the
    /// transport rolling from the leader start, the session origin
    /// there, and the punch-in at the capture anchor dropping every
    /// note before it. Independent punch and the loop cycle both
    /// apply (punch per pass, passes folding onto the cycle span).
    fn start_midi_only_transport_recording(
        &mut self,
        core: &HirariCore,
        midi_tracks: &[u32],
    ) -> Result<(), String> {
        let playhead = core.get_playhead();
        let preroll_bars = self.session_preroll_bars().min(4);
        // Independent punch pair, gated exactly like
        // `midi_transport_punch`; the raw start is the pre-roll anchor
        // (that helper clamps it to the playhead for immediate capture).
        let punch_pair = if core.is_punch_enabled() {
            match (core.punch_start_sample(), core.punch_end_sample()) {
                (Some(start), Some(end)) if start < end && playhead < end => Some((start, end)),
                _ => None,
            }
        } else {
            None
        };
        let anchor = punch_pair.map(|(start, _)| start).unwrap_or(playhead);
        // Count-in for a MIDI-only start rides the same adoption and
        // click-availability rules as the audio capture path (see
        // `start_transport_recording`): the persisted length wins
        // over the launch default, and a requested count-in with the
        // click off turns the metronome on instead of silently
        // recording without one.
        let precount_bars = self.adopted_precount_bars();
        let (metronome_auto_enabled, click_available) =
            ensure_count_in_click(core, &self.metronome_enabled, precount_bars);
        let anchor_beat = core.samples_to_beats(anchor);
        let playhead_beat = core.samples_to_beats(playhead);
        let measure_starts = arrangement_measure_starts(
            &core.get_time_signature_events(),
            (anchor_beat.max(playhead_beat) + f64::from(precount_bars + preroll_bars) * 8.0 + 8.0)
                .max(0.0) as f32,
        );
        let start_beats: Vec<f32> = measure_starts.iter().map(|start| start.beat).collect();
        let leader = record_leader(
            &start_beats,
            anchor,
            preroll_bars,
            precount_bars,
            click_available,
            |sample| core.samples_to_beats(sample),
            |beats| core.beats_to_samples(beats),
        );
        // Any leader segment (count-in clicks, then pre-roll context)
        // rolls the transport from the leader start with the session
        // origin there and capture opening at the anchor; with no
        // leader the historical playhead/punch derivation is
        // byte-identical.
        let has_leader = preroll_bars > 0 || leader.precount_frames > 0;
        let (punch_in, punch_out) = if has_leader {
            match punch_pair {
                Some((start, end)) => (Some(start), Some(end)),
                None => (Some(anchor), None),
            }
        } else {
            midi_transport_punch(core, playhead)
        };
        let cycle = midi_transport_cycle(core, playhead);
        let session_start = if has_leader {
            leader.playback_start
        } else {
            playhead
        };
        if session_start != playhead {
            core.set_playhead(session_start);
            if core.get_playhead() != session_start {
                return Err("Transport could not move to the pre-roll position".to_owned());
            }
        }
        let diagnostic = core.start_midi_recording_tracks_with_cycle_diagnostic_json(
            midi_tracks,
            session_start,
            punch_in,
            punch_out,
            cycle,
        );
        let (ok, _, message, _, _) = parse_midi_recording_diagnostic(&diagnostic);
        if !ok {
            if session_start != playhead {
                core.set_playhead(playhead);
            }
            return Err(format!("MIDI recording could not start: {message}"));
        }
        let track_count = midi_tracks.len();
        let mut feedback = format!(
            "Recording MIDI on {} {}",
            track_count,
            if track_count == 1 { "track" } else { "tracks" },
        );
        if metronome_auto_enabled {
            feedback.push_str(" · count-in click on (metronome was off)");
        } else if precount_bars > 0 && !click_available {
            feedback.push_str(" · no count-in (metronome unavailable)");
        }
        if leader.precount_frames > 0 {
            if leader.precount_truncated {
                feedback.push_str(" · count-in shortened (playhead near start)");
            } else {
                feedback.push_str(&format!(
                    " · count-in {precount_bars} bar{}",
                    if precount_bars == 1 { "" } else { "s" }
                ));
            }
        }
        if preroll_bars > 0 {
            if leader.preroll_truncated {
                feedback.push_str(" · pre-roll shortened (start near timeline start)");
            } else {
                feedback.push_str(&format!(
                    " · pre-roll {preroll_bars} bar{}",
                    if preroll_bars == 1 { "" } else { "s" }
                ));
            }
        }
        self.set_transport_feedback(feedback);
        self.recording_active.set(true);
        Ok(())
    }

    fn start_transport_recording(
        &mut self,
        core: &HirariCore,
        channels: u16,
    ) -> Result<(), String> {
        let tracks = parse_arrange_tracks(&core.get_project_layout_json(), |sample| {
            core.samples_to_beats(sample)
        });
        let midi_tracks: Vec<u32> = tracks
            .iter()
            .filter(|track| {
                track.record_armed && matches!(track.kind.as_str(), "Midi" | "MIDI" | "Instrument")
            })
            .map(|track| track.id)
            .collect();
        let uid = core.audio_input_device_uid();
        let assignments = core.audio_input_assignments();
        let mut routes = Vec::new();
        for track in tracks
            .into_iter()
            .filter(|track| track.record_armed && matches!(track.kind.as_str(), "Audio" | "Vocal"))
        {
            let route = match assignments.iter().find(|input| input.track_id == track.id) {
                Some(input) if input.is_available(&uid, channels) => input.channels.clone(),
                Some(input) => {
                    return Err(format!(
                        "Input for {} is unavailable. Connect {} or choose another input",
                        track.name,
                        input
                            .device_name
                            .as_deref()
                            .unwrap_or("the assigned device"),
                    ));
                }
                None => (0..channels.min(2)).collect(),
            };
            routes.push((track.id, route));
        }
        if routes.is_empty() {
            if midi_tracks.is_empty() {
                return Err("Arm an audio track in the arrangement or mixer".to_owned());
            }
            return self.start_midi_only_transport_recording(core, &midi_tracks);
        }
        if routes.len() > 32 {
            return Err("Arm up to 32 audio tracks".to_owned());
        }

        // Capture writes the full take to disk; this budget only caps the
        // in-memory preview retained per take.
        const PREVIEW_FRAMES: usize = 16_384;
        let cycle_start = core.cycle_start_sample();
        let cycle_end = core.cycle_end_sample();
        let playhead = core.get_playhead();
        // Independent punch locators: when punch is enabled with a complete
        // ordered pair, the punch window comes from the punch points and
        // never from the cycle range. A playhead at/past punch-out cannot
        // punch (the session rejects the window as expired), so refuse
        // instead of silently recording outside the window. When punch is
        // disabled, the cycle punch derivation below is the legacy behavior,
        // unchanged.
        let punch_range = match (core.punch_start_sample(), core.punch_end_sample()) {
            (Some(start), Some(end)) if start < end => Some((start, end)),
            _ => None,
        };
        let independent_punch = if core.is_punch_enabled() {
            match punch_range {
                Some((punch_in, punch_out)) if playhead < punch_out => Some((punch_in, punch_out)),
                Some((_, punch_out)) => {
                    return Err(format!(
                        "Playhead is at or past punch-out ({punch_out}); move before punch-out or disable punch"
                    ));
                }
                None => None,
            }
        } else {
            None
        };
        let cycle_punching = independent_punch.is_none()
            && core.is_loop_enabled()
            && cycle_start < cycle_end
            && playhead < cycle_start;
        let punching = independent_punch.is_some() || cycle_punching;
        // Adopted count-in length and click availability, shared
        // with the MIDI-only start (see `adopted_precount_bars` and
        // `ensure_count_in_click`).
        let precount_bars = self.adopted_precount_bars();
        let (metronome_auto_enabled, click_available) =
            ensure_count_in_click(core, &self.metronome_enabled, precount_bars);
        // Session pre-roll length (adopted from the persisted
        // preference by the audio-settings card; see
        // `session_preroll_bars`). Zero is the historical behavior:
        // every start below then resolves to the same transport
        // position and session calls as before pre-roll existed.
        let preroll_bars = self.session_preroll_bars().min(4);
        // Capture anchor: punch-in when punching (independent points,
        // else the legacy cycle punch), else the record position. The
        // combined leader (count-in clicks, then pre-roll context)
        // lands before this anchor; `record_leader` documents the
        // order and the truncation clamps.
        let anchor = if let Some((punch_in, _)) = independent_punch {
            punch_in
        } else if cycle_punching {
            cycle_start
        } else {
            playhead
        };
        // Meter-true spans from the engine's live meter map (the same
        // events the ruler mirror is built from), regenerated through
        // the anchor so a stale/short mirror cannot shorten them.
        let playhead_beat = core.samples_to_beats(playhead);
        let anchor_beat = core.samples_to_beats(anchor);
        let measure_starts = arrangement_measure_starts(
            &core.get_time_signature_events(),
            (playhead_beat.max(anchor_beat) + f64::from(precount_bars + preroll_bars) * 8.0 + 8.0)
                .max(0.0) as f32,
        );
        let start_beats: Vec<f32> = measure_starts.iter().map(|start| start.beat).collect();
        let leader = record_leader(
            &start_beats,
            anchor,
            preroll_bars,
            precount_bars,
            click_available,
            |sample| core.samples_to_beats(sample),
            |beats| core.beats_to_samples(beats),
        );
        let precount_frames = leader.precount_frames;
        let preroll_frames = leader.preroll_frames;
        // Near the timeline start a leader span is shortened to what
        // fits before beat zero (kept, but surfaced in the feedback
        // below instead of silently). The count-in note keeps its
        // historical gating: with no pre-roll it names only
        // non-punching starts (punching starts already roll from the
        // playhead); with pre-roll armed it names any truncation.
        let precount_truncated = leader.precount_truncated && (preroll_bars > 0 || !punching);
        // Punching starts roll from the playhead today; only an armed
        // pre-roll repositions them (to punch-in minus the leader).
        let playback_start = if preroll_bars > 0 {
            leader.playback_start
        } else {
            playhead
        };
        let track_count = routes.len();
        if let Some((punch_in, punch_out)) = independent_punch {
            // Independent punch: input before punch-in is consumed and
            // nothing outside the punch window lands in the take. The
            // cycle range and loop state play no part here. With
            // pre-roll armed the transport first repositions to the
            // leader start (count-in, then pre-roll context) and the
            // session discards everything until punch-in; without it
            // the session current sample is the playhead, as before.
            if playback_start != playhead {
                core.set_playhead(playback_start);
                if core.get_playhead() != playback_start {
                    return Err("Transport could not move to the pre-roll position".to_owned());
                }
            }
            if let Err(error) = core.start_recording_capture_with_punch(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                playback_start,
                punch_in,
                punch_out,
            ) {
                if playback_start != playhead {
                    core.set_playhead(playhead);
                }
                return Err(error.to_string());
            }
        } else if cycle_punching {
            // Cycle punch (legacy path, punch disabled): input before
            // the cycle start is consumed and nothing outside the
            // range lands in the take. Pre-roll repositions the
            // transport to the leader start exactly as the
            // independent-punch branch above.
            if playback_start != playhead {
                core.set_playhead(playback_start);
                if core.get_playhead() != playback_start {
                    return Err("Transport could not move to the pre-roll position".to_owned());
                }
            }
            if let Err(error) = core.start_recording_capture_with_punch(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                playback_start,
                cycle_start,
                cycle_end,
            ) {
                if playback_start != playhead {
                    core.set_playhead(playhead);
                }
                return Err(error.to_string());
            }
        } else if precount_frames + preroll_frames > 0 {
            // Count-in and/or pre-roll leader: rewind the transport so
            // the click bars and context run before the record
            // position, then open the take exactly at the requested
            // position and keep recording until the user stops. The
            // session discards the whole leader span either way; this
            // uses the count-in host path directly (it used to abuse
            // the punch API with a `u64::MAX` punch-out sentinel).
            let leader_frames = precount_frames + preroll_frames;
            core.set_playhead(playhead - leader_frames);
            if core.get_playhead() != playhead - leader_frames {
                return Err(if preroll_frames > 0 {
                    "Transport could not move to the pre-roll position".to_owned()
                } else {
                    "Transport could not move to the count-in position".to_owned()
                });
            }
            if let Err(error) = core.start_recording_capture_with_count_in(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                playhead,
                leader_frames,
            ) {
                // Roll the transport back so a failed leader start does
                // not strand the user at the rewound position.
                core.set_playhead(playhead);
                return Err(error.to_string());
            }
        } else {
            core.start_recording_capture(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                core.get_playhead(),
            )
            .map_err(|error| error.to_string())?;

            if core.is_loop_enabled() {
                if cycle_start < cycle_end && core.get_playhead() < cycle_end {
                    if !core.set_recording_capture_cycle_range(Some((cycle_start, cycle_end))) {
                        // `finish_transport_recording` only queues the batch
                        // when routes are registered (it takes
                        // `recording_routes`), so register them before
                        // finishing. Returning Err stops the caller from
                        // restarting playback for a recording that is being
                        // finalized instead; the queued batch still reports
                        // the interruption reason when it lands.
                        self.recording_routes = Some(routes);
                        self.recording_active.set(true);
                        self.finish_transport_recording(
                            core,
                            Some("Cycle recording range could not be applied"),
                        );
                        return Err("Cycle recording range could not be applied".to_owned());
                    }
                }
            }
        }

        // Mixed armed takes run both hosts: the audio capture above
        // and a MIDI session on the armed MIDI/Instrument tracks,
        // with the same punch window the audio take just opened.
        // Leader notes (count-in, then pre-roll) are dropped by the
        // punch-in at the capture anchor while the session origin sits
        // at the rewound transport position, matching the audio
        // leader spool.
        let mut midi_track_count = 0usize;
        if !midi_tracks.is_empty() {
            // Independent punch travels as the punch window; the loop
            // cycle travels separately so the core applies punch per
            // pass and keeps cycling past punch-out. The audio side's
            // legacy cycle punch above is unchanged (audio semantics).
            let (punch_in, punch_out) = if let Some((window_in, window_out)) = independent_punch {
                // With pre-roll armed the session origin sits at the
                // leader start and the punch opens at punch-in (the
                // audio take's anchor); without it the punch clamps to
                // the playhead exactly as before.
                if preroll_bars > 0 {
                    (Some(window_in), Some(window_out))
                } else {
                    (Some(playhead.max(window_in)), Some(window_out))
                }
            } else if cycle_punching && preroll_bars > 0 {
                // Legacy cycle punch on the MIDI side: the cycle still
                // travels separately (passes fold, punch-out never
                // auto-stops while cycling), and the punch window at
                // the cycle span drops the pre-roll segment before the
                // first pass. Punch is judged in folded coordinates,
                // so it re-applies per pass.
                (Some(cycle_start), Some(cycle_end))
            } else if (precount_frames + preroll_frames > 0) && !punching {
                (Some(playhead), None)
            } else {
                (None, None)
            };
            let cycle = midi_transport_cycle(core, playhead);
            let session_start = if punching {
                playback_start
            } else if precount_frames + preroll_frames > 0 {
                playhead - (precount_frames + preroll_frames)
            } else {
                playhead
            };
            let diagnostic = core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &midi_tracks,
                session_start,
                punch_in,
                punch_out,
                cycle,
            );
            let (ok, _, message, _, _) = parse_midi_recording_diagnostic(&diagnostic);
            if !ok {
                // Roll the audio take into its finish path (routes are
                // registered first, as in the cycle-range failure
                // above) so no capture is left running behind the UI.
                self.recording_routes = Some(routes);
                self.recording_active.set(true);
                self.finish_transport_recording(core, Some("MIDI recording could not start"));
                return Err(format!("MIDI recording could not start: {message}"));
            }
            midi_track_count = midi_tracks.len();
        }

        let mut feedback = format!(
            "Recording {} {}",
            track_count,
            if track_count == 1 { "track" } else { "tracks" },
        );
        if metronome_auto_enabled {
            feedback.push_str(" · count-in click on (metronome was off)");
        } else if precount_bars > 0 && !click_available {
            feedback.push_str(" · no count-in (metronome unavailable)");
        }
        if precount_truncated {
            feedback.push_str(" · count-in shortened (playhead near start)");
        }
        if preroll_bars > 0 {
            if leader.preroll_truncated {
                feedback.push_str(" · pre-roll shortened (start near timeline start)");
            } else {
                feedback.push_str(&format!(
                    " · pre-roll {preroll_bars} bar{}",
                    if preroll_bars == 1 { "" } else { "s" }
                ));
            }
        }
        if let Some((punch_in, punch_out)) = independent_punch {
            feedback.push_str(&format!(" · punch {punch_in}..{punch_out}"));
        }
        if midi_track_count > 0 {
            feedback.push_str(&format!(
                " · MIDI on {} {}",
                midi_track_count,
                if midi_track_count == 1 {
                    "track"
                } else {
                    "tracks"
                },
            ));
        }
        self.set_transport_feedback(feedback);
        self.recording_routes = Some(routes);
        self.recording_active.set(true);
        Ok(())
    }

    fn finish_transport_recording(&mut self, core: &HirariCore, interruption: Option<&str>) {
        core.try_set_playing(false);
        if core.is_playing() {
            log::warn!("transport stop after recording finish did not land");
        }
        let routes = self.recording_routes.take();
        let midi_active = core.midi_recording_active();
        if routes.is_none() && !midi_active {
            return;
        }
        // MIDI commit is synchronous (one undo step in core): land it
        // before queueing the audio batch so the notes are published
        // even while audio placement prepares on its worker. Final
        // queued packets are drained first so the last played notes
        // are not stranded in the host queue.
        let midi_outcome = if midi_active {
            core.poll_midi_recording();
            let midi_track_count = core.midi_recording_track_ids().len();
            // Input quantize is read at stop time (the toggle and the
            // strength cycler are live cells): when on, the core
            // quantizes the local take inside its single commit
            // transaction, so the take stays one undo step.
            let diagnostic = match input_quantize_params(
                self.input_quantize_midi.get(),
                self.arrange_snap_division.get(),
                self.quantize_strength.get(),
            ) {
                Some((grid_beats, strength)) => {
                    core.stop_midi_recording_quantized_diagnostic_json(true, grid_beats, strength)
                }
                None => core.stop_midi_recording_diagnostic_json(true),
            };
            let (ok, committed, message, quantized, passes) =
                parse_midi_recording_diagnostic(&diagnostic);
            Some((ok, committed, message, midi_track_count, quantized, passes))
        } else {
            None
        };
        if let Some((true, committed, _, _, _, _)) = midi_outcome {
            if committed > 0 {
                self.refresh_arrange_state(core);
            }
        }
        self.recording_active.set(false);
        let Some(routes) = routes else {
            // MIDI-only finish: report the commit like an audio take.
            match midi_outcome {
                Some((true, committed, _, track_count, quantized, passes)) => {
                    let mut text = match interruption {
                        Some(reason) => format!("{reason} · kept {committed} MIDI notes"),
                        None => format!(
                            "Recorded {committed} MIDI {} on {} {}",
                            if committed == 1 { "note" } else { "notes" },
                            track_count,
                            if track_count == 1 { "track" } else { "tracks" },
                        ),
                    };
                    if quantized && committed > 0 {
                        text.push_str(" · notes quantized");
                    }
                    if passes > 1 && committed > 0 {
                        text.push_str(&format!(" · {passes} passes"));
                    }
                    self.set_transport_feedback(text);
                }
                Some((false, _, message, _, _, _)) => {
                    self.set_transport_feedback(match interruption {
                        Some(reason) => {
                            format!("{reason} · MIDI recording could not be placed: {message}")
                        }
                        None => format!("MIDI recording could not be placed: {message}"),
                    });
                }
                None => {}
            }
            return;
        };
        let input_error = core
            .poll_recording_capture()
            .err()
            .map(|error| error.to_string());
        let midi_notes = match &midi_outcome {
            Some((true, committed, _, _, _, _)) => *committed,
            _ => 0,
        };
        let midi_quantized = matches!(midi_outcome, Some((true, _, _, _, true, _)));
        let midi_passes = match &midi_outcome {
            Some((true, _, _, _, _, passes)) => *passes,
            _ => 0,
        };
        let interruption =
            interruption
                .map(str::to_owned)
                .or(input_error)
                .or_else(|| match &midi_outcome {
                    Some((false, _, message, _, _, _)) => {
                        Some(format!("MIDI recording could not be placed: {message}"))
                    }
                    _ => None,
                });
        let project = self.project_path.borrow().clone();
        let track_count = routes.len();
        match core.queue_recording_batch(routes, project) {
            Ok(batch) => {
                self.recording_processing.set(true);
                self.pending_recording = Some((
                    batch,
                    track_count,
                    interruption,
                    midi_notes,
                    midi_quantized,
                    midi_passes,
                ));
                self.set_transport_feedback("Preparing recorded audio…".to_owned());
            }
            Err(error) => self.report_recording_placement(
                core,
                Err(error),
                track_count,
                interruption,
                midi_notes,
                midi_quantized,
                midi_passes,
            ),
        }
    }

    fn poll_recording_placement(&mut self, core: &HirariCore) {
        let Some(result) = self
            .pending_recording
            .as_ref()
            .and_then(|(batch, _, _, _, _, _)| core.poll_recording_batch(batch))
        else {
            return;
        };
        let Some((_, track_count, interruption, midi_notes, midi_quantized, midi_passes)) =
            self.pending_recording.take()
        else {
            return;
        };
        self.recording_processing.set(false);
        self.report_recording_placement(
            core,
            result,
            track_count,
            interruption,
            midi_notes,
            midi_quantized,
            midi_passes,
        );
    }

    fn report_recording_placement(
        &self,
        core: &HirariCore,
        result: anyhow::Result<usize>,
        track_count: usize,
        interruption: Option<String>,
        midi_notes: usize,
        midi_quantized: bool,
        midi_passes: usize,
    ) {
        match result {
            Ok(frames) => {
                self.refresh_arrange_state(core);
                let mut message = match interruption {
                    Some(reason) => format!("{reason} · kept {frames} frames"),
                    None => format!(
                        "Recorded {} {}",
                        track_count,
                        if track_count == 1 { "track" } else { "tracks" }
                    ),
                };
                if midi_notes > 0 {
                    message.push_str(&format!(
                        " · recorded {midi_notes} MIDI {}",
                        if midi_notes == 1 { "note" } else { "notes" }
                    ));
                    if midi_quantized {
                        message.push_str(" · notes quantized");
                    }
                    if midi_passes > 1 {
                        message.push_str(&format!(" · {midi_passes} passes"));
                    }
                }
                self.set_transport_feedback(message);
            }
            Err(error) => {
                let mut status = match interruption {
                    Some(reason) => format!("{reason} · {error}"),
                    None => format!("Recording could not be placed: {error}"),
                };
                if midi_notes > 0 {
                    status.push_str(&format!(
                        " · recorded {midi_notes} MIDI {}",
                        if midi_notes == 1 { "note" } else { "notes" }
                    ));
                    if midi_quantized {
                        status.push_str(" · notes quantized");
                    }
                    if midi_passes > 1 {
                        status.push_str(&format!(" · {midi_passes} passes"));
                    }
                }
                if let Some(path) = core.recording_capture_spool_path() {
                    status.push_str(&format!(" · Take saved at {path}"));
                }
                self.set_transport_feedback(status);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_select(
        tree: &ame_ui::view::ViewTree,
        track: u32,
    ) -> Option<(ame_ui::view::ViewId, String, bool)> {
        let action = format!("inspector.recording_input.{track}");
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Select {
                action_id,
                selected,
                disabled,
                ..
            } = &node.kind
            {
                if action_id.as_deref() == Some(action.as_str()) {
                    return Some((node.id, selected.clone(), *disabled));
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

    #[test]
    fn transport_recording_buttons_commit_a_multitrack_take() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        let unarmed = core.add_audio_track();
        assert!(core.set_track_armed(first, true));
        assert!(core.set_track_armed(second, true));
        app.show_genesis.set(false);
        app.piano_track.set(first);
        app.refresh_arrange_state(&core);
        app.mark_project_clean();

        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 992,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        harness.app().audio_export_active.set(true);
        let record = harness.find_button("Record").expect("record button");
        assert!(harness.click_button(record).unwrap());
        harness.app_mut().poll_transport_recording(&core);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Finish or cancel the audio export before recording"),
        );
        assert!(!core.recording_preview_active());
        harness.app().audio_export_active.set(false);
        harness.app().transport_feedback.set(None);
        harness.refresh().unwrap();

        if !core.is_audio_device_ready() {
            let button = harness.find_button("Record").expect("record button");
            assert!(harness.click_button(button).unwrap());
            harness.app_mut().poll_transport_recording(&core);
            assert!(harness
                .app()
                .transport_feedback
                .get()
                .unwrap()
                .contains("active audio input"));
            assert!(!harness.app().recording_active.get());
            harness.refresh().unwrap();
            let dismiss = harness
                .find_button("Dismiss")
                .expect("visible recording feedback");
            assert!(harness.click_button(dismiss).unwrap());
            assert!(harness.app().transport_feedback.get().is_none());
        }

        let (input, selected, disabled) = input_select(harness.tree(), first).unwrap();
        assert_eq!(selected, "default");
        assert!(!disabled);
        assert!(harness.choose_select_option(input, "0").unwrap());
        assert!(harness.app().project_dirty());

        assert!(core.set_track_audio_input_assignment(
            second,
            Some("missing-device"),
            Some("Interface B"),
            &[1]
        ));
        harness.app().refresh_arrange_state(&core);
        harness.app().piano_track.set(second);
        harness.refresh().unwrap();
        let (input, selected, _) = input_select(harness.tree(), second).unwrap();
        assert_eq!(selected, "saved");
        let error = harness
            .app_mut()
            .start_transport_recording(&core, 2)
            .unwrap_err();
        assert!(error.contains("Interface B"));
        assert!(!core.recording_preview_active());
        assert!(harness.choose_select_option(input, "1").unwrap());

        // This test pins take placement at the record position, so
        // hold the count-in at zero here (its meter span, truncation
        // and click auto-enable are covered by the unit tests above);
        // an enabled count-in would rewind the transport first.
        harness.app().precount_bars.set(0);
        harness.app().set_session_preroll_bars(0);

        core.set_playhead(core.beats_to_samples(4.0));
        harness
            .app_mut()
            .start_transport_recording(&core, 2)
            .unwrap();
        core.append_recording_preview(&[0.4, -0.25].repeat(2048))
            .unwrap();
        core.set_playhead(core.beats_to_samples(12.0));
        assert_eq!(core.get_playhead(), core.beats_to_samples(4.0));
        harness.refresh().unwrap();
        assert!(harness.find_button("Finish recording").is_some());
        assert_eq!(
            input_select(harness.tree(), second)
                .map(|(_, selected, disabled)| (selected, disabled)),
            Some(("1".to_owned(), true))
        );
        assert!(!harness.app_mut().on_close_requested());
        assert!(!harness.app().exit_requested.get());
        harness
            .app()
            .set_transport_feedback("Recording 2 tracks".to_owned());
        harness.refresh().unwrap();
        if let Some(path) = std::env::var_os("HIRARI_TRANSPORT_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }

        let stop = harness.find_button("Stop").expect("stop button");
        assert!(harness.click_button(stop).unwrap());
        harness.app_mut().poll_transport_recording(&core);
        assert!(harness.app().recording_processing.get());
        assert!(!harness.app().recording_active.get());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Preparing recorded audio…"),
        );
        harness.refresh().unwrap();
        assert!(harness.find_button("Record").is_some());
        if let Some(path) = std::env::var_os("HIRARI_RECORDING_PROCESS_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }
        assert!(!harness.app_mut().on_close_requested());
        core.begin_undo_transaction("Unrelated edit gesture");
        harness.app_mut().poll_transport_recording(&core);
        assert!(harness.app().recording_processing.get());
        let _ = core.end_undo_transaction();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while harness.app().recording_processing.get() && std::time::Instant::now() < deadline {
            harness.app_mut().poll_transport_recording(&core);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(!harness.app().recording_processing.get());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Recorded 2 tracks")
        );
        assert!(!harness.app().recording_active.get());
        let tracks = harness.app().tracks.get();
        for id in [first, second] {
            let track = tracks.iter().find(|track| track.id == id).unwrap();
            assert_eq!(track.clips.len(), 1);
            assert_eq!(track.clips[0].start_beat, 4.0);
        }
        let other = tracks.iter().find(|track| track.id == unarmed).unwrap();
        assert!(other.clips.is_empty());

        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).unwrap();
        for (id, expected) in [(first, 0.4f32), (second, -0.25f32)] {
            let track = layout
                .as_array()
                .unwrap()
                .iter()
                .find(|track| track["id"] == id)
                .unwrap();
            let media = std::fs::read(track["regions"][0]["path"].as_str().unwrap()).unwrap();
            // Recording spools use a fixed RIFF/RF64 header with Float32 data.
            assert_eq!(&media[72..76], b"data");
            assert_eq!(u16::from_le_bytes([media[58], media[59]]), 1);
            let frames = media[80..].chunks_exact(4).collect::<Vec<_>>();
            assert_eq!(frames.len(), 2048);
            assert!(frames
                .iter()
                .all(|sample| **sample == expected.to_le_bytes()));
        }

        let directory =
            std::env::temp_dir().join(format!("hirari-input-assignment-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let project = directory.join("Recording.hirari");
        let path = project.to_str().unwrap();
        assert!(core.save_project(path));

        core.undo();
        harness.app().refresh_arrange_state(&core);
        let tracks = harness.app().tracks.get();
        assert!(tracks
            .iter()
            .filter(|track| [first, second].contains(&track.id))
            .all(|track| track.clips.is_empty()));

        core.new_project();
        assert!(core.audio_input_assignments().is_empty());
        assert!(core.load_project(path));
        let mut restored: Vec<_> = core
            .audio_input_assignments()
            .into_iter()
            .map(|input| input.channels)
            .collect();
        restored.sort();
        assert_eq!(restored, vec![vec![0], vec![1]]);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn midi_armed_transport_recording_starts_and_commits_without_audio() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(0);
        let start = core.beats_to_samples(2.0);
        core.set_playhead(start);

        // Zero audio channels: a MIDI-armed start must not fall into
        // the audio routes or its "Arm an audio track" refusal.
        app.start_transport_recording(&core, 0)
            .expect("MIDI-armed transport recording must start");
        assert!(core.midi_recording_active());
        assert!(app.recording_active.get());
        assert!(app.recording_routes.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Recording MIDI on 1 track")
        );

        // Feed one quarter-second note through the core seam (the
        // same packet shape the CoreMIDI drain produces), then finish
        // through the transport stop path.
        let packets = serde_json::json!([
            {"source_unique_id": 7, "host_time": 1_000_000_000_u64, "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": 1_250_000_000_u64, "data_hex": "803c00"},
        ])
        .to_string();
        assert_eq!(core.append_midi_recording_input_json(&packets), 2);
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert!(!app.recording_active.get());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Recorded 1 MIDI note on 1 track")
        );

        let notes: Vec<hirari_core_bridge::project_contracts::MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].track_id, midi);
        assert_eq!(notes[0].pitch, 60);
        assert_eq!(notes[0].velocity, 90);
        assert_eq!(notes[0].start_sample, start);

        // With nothing armed the audio refusal still fires verbatim.
        assert!(core.set_track_armed(midi, false));
        let error = app.start_transport_recording(&core, 0).unwrap_err();
        assert_eq!(error, "Arm an audio track in the arrangement or mixer");
    }

    #[test]
    fn midi_cycle_transport_recording_folds_passes_and_reports_them() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(0);

        let cycle_start = core.beats_to_samples(4.0);
        let cycle_end = core.beats_to_samples(8.0);
        let beat = (cycle_end - cycle_start) / 4;
        let span = cycle_end - cycle_start;
        assert!(core.set_cycle_range(cycle_start, cycle_end, true));
        core.set_loop(true);
        core.set_playhead(cycle_start);

        app.start_transport_recording(&core, 0)
            .expect("MIDI cycle transport recording must start");
        assert!(core.midi_recording_active());

        // Two passes through the shared CoreMIDI packet shape: pass 0
        // note 60, pass 1 note 62 at the same folded position.
        let rate = core.get_sample_rate();
        let host_at = |offset: u64| {
            1_000_000_000_u64 + (offset as f64 * 1_000_000_000.0 / rate).round() as u64
        };
        let packets = serde_json::json!([
            {"source_unique_id": 7, "host_time": 1_000_000_000_u64, "data_hex": "b00100"},
            {"source_unique_id": 7, "host_time": host_at(beat), "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": host_at(2 * beat), "data_hex": "803c00"},
            {"source_unique_id": 7, "host_time": host_at(span + beat), "data_hex": "903e46"},
            {"source_unique_id": 7, "host_time": host_at(span + 2 * beat), "data_hex": "803e00"},
        ])
        .to_string();
        assert_eq!(core.append_midi_recording_input_json(&packets), 4);
        // Cycling continues past the first pass: no auto-stop fires.
        app.poll_transport_recording(&core);
        assert!(core.midi_recording_active());

        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Recorded 2 MIDI notes on 1 track · 2 passes")
        );

        let mut notes: Vec<hirari_core_bridge::project_contracts::MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
        notes.sort_by_key(|note| note.pitch);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].pitch, 60);
        assert_eq!(notes[1].pitch, 62);
        for note in &notes {
            assert_eq!(
                note.start_sample,
                cycle_start + beat,
                "pass folds modulo cycle"
            );
            assert_eq!(note.length_samples, beat);
        }

        core.undo();
        assert_eq!(core.midi_notes_json(), "[]", "one undo removes every pass");
    }

    #[test]
    fn input_quantize_params_follow_snap_and_strength_cycler() {
        assert_eq!(input_quantize_params(false, 16.0, 0), None);
        assert_eq!(input_quantize_params(true, 16.0, 0), Some((0.25, 1.0)));
        assert_eq!(input_quantize_params(true, 8.0, 2), Some((0.5, 0.5)));
        // An out-of-range cycler index clamps to the weakest strength.
        assert_eq!(input_quantize_params(true, 16.0, 99), Some((0.25, 0.25)));
    }

    #[test]
    fn input_quantize_toggle_paints_and_recording_lands_quantized() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(0);

        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 992,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        // The toggle paints OFF by default (today's behavior) and a
        // click flips the cell the commit path reads.
        assert!(!harness.app().input_quantize_midi.get());
        let toggle = harness
            .find_button("IN Q OFF")
            .expect("input quantize toggle must paint");
        assert!(harness.click_button(toggle).unwrap());
        assert!(harness.app().input_quantize_midi.get());
        harness.refresh().unwrap();
        assert!(harness.find_button("IN Q ON").is_some());

        // Record one off-grid note (60ms into a 16th cell) through the
        // transport MIDI-only path, with input quantize on at the
        // default 100% strength.
        let start = core.beats_to_samples(2.0);
        core.set_playhead(start);
        harness
            .app_mut()
            .start_transport_recording(&core, 0)
            .expect("MIDI-armed transport recording must start");
        assert!(core.midi_recording_active());
        let packets = serde_json::json!([
            {"source_unique_id": 7, "host_time": 1_000_000_000_u64, "data_hex": "b00100"},
            {"source_unique_id": 7, "host_time": 1_060_000_000_u64, "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": 1_160_000_000_u64, "data_hex": "803c00"},
        ])
        .to_string();
        core.append_midi_recording_input_json(&packets);
        let depth_before = core.undo_depth();
        harness.app_mut().finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Recorded 1 MIDI note on 1 track · notes quantized")
        );
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "quantized take lands in the same single undo step"
        );

        let sample_rate = core.get_sample_rate();
        let played_start = start + (60_000_000.0 * sample_rate / 1_000_000_000.0).round() as u64;
        let grid = core.beats_to_samples(0.25);
        let target = ((played_start as f64 / grid as f64).round() * grid as f64) as u64;
        assert_ne!(played_start % grid, 0, "fixture note must start off-grid");
        let notes: Vec<hirari_core_bridge::project_contracts::MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].track_id, midi);
        assert_eq!(notes[0].pitch, 60);
        assert_eq!(notes[0].start_sample, target);

        core.undo();
        assert_eq!(core.midi_notes_json(), "[]", "one undo removes the take");
    }

    #[test]
    fn precount_span_is_meter_true_for_three_four_and_six_eight() {
        // 4/4 unchanged: one bar at beat 12 spans 4 beats, two span 8.
        let four_four = [0.0f32, 4.0, 8.0, 12.0, 16.0];
        assert_eq!(
            precount_span(&four_four, 12.0, 1),
            PrecountSpan {
                beats: 4.0,
                truncated: false
            }
        );
        assert_eq!(precount_span(&four_four, 12.0, 2).beats, 8.0);
        // 3/4: a bar is 3 beats, so the old bars*4 overcounted by a third.
        let three_four = [0.0f32, 3.0, 6.0, 9.0, 12.0, 15.0];
        assert_eq!(precount_span(&three_four, 12.0, 1).beats, 3.0);
        assert_eq!(
            precount_span(&three_four, 12.0, 2),
            PrecountSpan {
                beats: 6.0,
                truncated: false
            }
        );
        // 6/8: six eighth-note beats are 3 quarter-note beats per bar.
        let six_eight = [0.0f32, 3.0, 6.0, 9.0, 12.0];
        assert_eq!(precount_span(&six_eight, 12.0, 1).beats, 3.0);
        assert_eq!(precount_span(&six_eight, 12.0, 4).beats, 12.0);
        // A meter change inside the span: 4/4 bars then 3/4 at beat 8;
        // two bars ending at beat 14 span the two real 3-beat bars,
        // and two bars ending at the change span 4 + 3.
        let changed = [0.0f32, 4.0, 8.0, 11.0, 14.0];
        assert_eq!(precount_span(&changed, 14.0, 2).beats, 6.0);
        assert_eq!(precount_span(&changed, 11.0, 2).beats, 7.0);
        // Mid-bar playhead: the count-in starts at that bar's downbeat.
        assert_eq!(precount_span(&four_four, 10.0, 1).beats, 2.0);
        assert_eq!(precount_span(&four_four, 10.0, 2).beats, 6.0);
        // No count-in requested, at the origin, or without a meter map.
        assert_eq!(precount_span(&four_four, 12.0, 0).beats, 0.0);
        assert_eq!(precount_span(&four_four, 0.0, 2).beats, 0.0);
        assert_eq!(precount_span(&[], 12.0, 2).beats, 8.0);
    }

    #[test]
    fn precount_span_reports_truncation_at_the_timeline_start() {
        let three_four = [0.0f32, 3.0, 6.0, 9.0];
        // Two bars requested at the second barline: only one bar fits.
        assert_eq!(
            precount_span(&three_four, 3.0, 2),
            PrecountSpan {
                beats: 3.0,
                truncated: true
            }
        );
        // Exactly enough bars before the playhead is not truncated.
        assert!(!precount_span(&three_four, 3.0, 1).truncated);
        assert!(!precount_span(&three_four, 6.0, 2).truncated);
    }

    #[test]
    fn record_leader_span_math_is_meter_true_for_preroll_bars() {
        // Synthetic conversions: one beat == 1000 samples.
        let to_beats = |sample: u64| sample as f64 / 1000.0;
        let to_samples = |beats: f64| (beats * 1000.0) as u64;
        // 4/4: two pre-roll bars ending at beat 12 span 8 beats.
        let four_four = [0.0f32, 4.0, 8.0, 12.0, 16.0];
        let leader = record_leader(&four_four, 12_000, 2, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 8_000);
        assert_eq!(leader.precount_frames, 0);
        assert_eq!(leader.playback_start, 4_000);
        assert!(!leader.preroll_truncated);
        // 3/4: bars are 3 beats, so two bars span 6 beats.
        let three_four = [0.0f32, 3.0, 6.0, 9.0, 12.0, 15.0];
        let leader = record_leader(&three_four, 12_000, 2, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 6_000);
        assert_eq!(leader.playback_start, 6_000);
        assert!(!leader.preroll_truncated);
        // 6/8: bars are 3 quarter-note beats; four bars reach beat 0
        // exactly and are not truncated.
        let six_eight = [0.0f32, 3.0, 6.0, 9.0, 12.0];
        let leader = record_leader(&six_eight, 12_000, 4, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 12_000);
        assert_eq!(leader.playback_start, 0);
        assert!(!leader.preroll_truncated);
    }

    #[test]
    fn record_leader_orders_count_in_before_preroll_and_clamps_at_zero() {
        let to_beats = |sample: u64| sample as f64 / 1000.0;
        let to_samples = |beats: f64| (beats * 1000.0) as u64;
        // Meter change pins the order: at beat 18 the final 4/4 bar
        // spans 4 beats (14..18) and the 3/4 bar before it spans 3
        // (11..14). Pre-roll-first would swap the two frame counts;
        // count-in-before-pre-roll makes the count-in the 3-beat span
        // ending at the pre-roll start (beat 14).
        let changed = [0.0f32, 4.0, 8.0, 11.0, 14.0, 18.0];
        let leader = record_leader(&changed, 18_000, 1, 1, true, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 4_000);
        assert_eq!(leader.precount_frames, 3_000);
        assert_eq!(leader.playback_start, 11_000);
        assert!(!leader.preroll_truncated && !leader.precount_truncated);
        // Without an available click the count-in segment vanishes
        // but the pre-roll context stays.
        let leader = record_leader(&changed, 18_000, 1, 2, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 4_000);
        assert_eq!(leader.precount_frames, 0);
        assert_eq!(leader.playback_start, 14_000);
        // Zero pre-roll reproduces the historical count-in span ending
        // at the anchor (two 4/4 bars before beat 12).
        let four_four = [0.0f32, 4.0, 8.0, 12.0, 16.0];
        let leader = record_leader(&four_four, 12_000, 0, 2, true, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 0);
        assert_eq!(leader.precount_frames, 8_000);
        assert_eq!(leader.playback_start, 4_000);
        // Truncation at the timeline start: two 3/4 bars requested at
        // the second barline fit only one, and the fallback span
        // (no meter map, 4/4 bars) clamps sample-wise too.
        let three_four = [0.0f32, 3.0, 6.0, 9.0];
        let leader = record_leader(&three_four, 3_000, 2, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 3_000);
        assert_eq!(leader.playback_start, 0);
        assert!(leader.preroll_truncated);
        let leader = record_leader(&[], 4_000, 2, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 4_000);
        assert_eq!(leader.playback_start, 0);
        assert!(leader.preroll_truncated);
    }

    #[test]
    fn count_in_auto_enables_the_click_only_when_bars_requested_and_off() {
        assert!(should_auto_enable_metronome(1, false));
        assert!(should_auto_enable_metronome(4, false));
        assert!(
            !should_auto_enable_metronome(0, false),
            "no count-in, no click"
        );
        assert!(!should_auto_enable_metronome(2, true), "click already on");
        assert!(!should_auto_enable_metronome(0, true));
    }

    #[test]
    fn poll_mirror_error_surfaces_once_per_distinct_error_until_cleared() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.note_poll_mirror_error("comping takes", "boom".to_owned());
        let first = app.transport_feedback.get();
        assert!(first
            .as_deref()
            .is_some_and(|msg| msg.contains("comping takes") && msg.contains("boom")));
        // The same error repeats silently: dismiss the notice and poll
        // again without a new surface.
        app.transport_feedback.set(None);
        app.note_poll_mirror_error("comping takes", "boom".to_owned());
        assert!(app.transport_feedback.get().is_none());
        // A different error for the same source surfaces again.
        app.note_poll_mirror_error("comping takes", "bang".to_owned());
        assert!(app
            .transport_feedback
            .get()
            .is_some_and(|msg| msg.contains("bang")));
        // Clearing on success re-arms the original error.
        app.clear_poll_mirror_error("comping takes");
        app.transport_feedback.set(None);
        app.note_poll_mirror_error("comping takes", "bang".to_owned());
        assert!(app
            .transport_feedback
            .get()
            .is_some_and(|msg| msg.contains("bang")));
    }

    /// Headless app + core with one armed audio track and no count-in, for
    /// driving `start_transport_recording`/`finish_transport_recording`
    /// directly (button wiring is covered in `cards/transport.rs`).
    fn punch_recording_app() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_armed(track, true));
        app.precount_bars.set(0);
        app.set_session_preroll_bars(0);
        (app, core, track)
    }

    /// Finishes the active recording and waits for placement, returning the
    /// placed clip's start beat and the published media frame count.
    fn finish_and_place(app: &mut HirariAmeApp, core: &HirariCore, track_id: u32) -> (f32, usize) {
        app.finish_transport_recording(core, None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.recording_processing.get() && std::time::Instant::now() < deadline {
            app.poll_transport_recording(core);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            !app.recording_processing.get(),
            "recording placement timed out"
        );
        app.refresh_arrange_state(core);
        let tracks = app.tracks.get();
        let track = tracks.iter().find(|track| track.id == track_id).unwrap();
        assert_eq!(track.clips.len(), 1, "expected one placed take");
        let start_beat = track.clips[0].start_beat;
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).unwrap();
        let track_json = layout
            .as_array()
            .unwrap()
            .iter()
            .find(|track| track["id"] == track_id)
            .unwrap();
        let media = std::fs::read(track_json["regions"][0]["path"].as_str().unwrap()).unwrap();
        // Recording spools use a fixed RF64 header with Float32 data at 80.
        // The single default-routed track publishes a stereo file, so one
        // frame is two Float32 samples (8 bytes).
        let frames = media[80..].chunks_exact(8).count();
        (start_beat, frames)
    }

    #[test]
    fn punch_enabled_recording_uses_punch_points_not_cycle() {
        let (mut app, core, track) = punch_recording_app();
        // A looping cycle elsewhere: the legacy derivation would punch at
        // beat 12. The independent punch points at beats 4..8 must win.
        assert!(core.set_cycle_range(
            core.beats_to_samples(12.0),
            core.beats_to_samples(16.0),
            true
        ));
        core.set_loop(true);
        let punch_in = core.beats_to_samples(4.0);
        let punch_out = core.beats_to_samples(8.0);
        assert!(core.set_punch_points(Some(punch_in), Some(punch_out), true));
        core.set_playhead(core.beats_to_samples(3.0));

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains(&format!("punch {punch_in}..{punch_out}")),
            "feedback must name the punch window: {feedback}"
        );
        // One beat of pre-roll, the whole 4-beat window, then excess past
        // punch-out that must never land in the take.
        let playhead = core.beats_to_samples(3.0);
        let total_frames = (punch_out - playhead) as usize + 4096;
        core.append_recording_preview(&vec![0.5f32; total_frames * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 4.0, "take must open at punch-in, not the cycle");
        assert_eq!(frames, (punch_out - punch_in) as usize);
    }

    #[test]
    fn punch_disabled_recording_falls_back_to_cycle_punch() {
        let (mut app, core, track) = punch_recording_app();
        assert!(core.set_cycle_range(core.beats_to_samples(4.0), core.beats_to_samples(8.0), true));
        core.set_loop(true);
        // Punch points exist but punch is disabled: they are ignored and
        // the legacy cycle punch derivation behaves exactly as before.
        assert!(core.set_punch_points(
            Some(core.beats_to_samples(12.0)),
            Some(core.beats_to_samples(16.0)),
            false
        ));
        core.set_playhead(core.beats_to_samples(2.0));

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        let playhead = core.beats_to_samples(2.0);
        let cycle_start = core.beats_to_samples(4.0);
        let total_frames = (cycle_start - playhead) as usize + 4096;
        core.append_recording_preview(&vec![0.5f32; total_frames * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 4.0, "disabled punch must keep the cycle punch");
        assert_eq!(frames, 4096);
    }

    #[test]
    fn punch_enabled_past_punch_out_refuses_to_record() {
        let (mut app, core, _track) = punch_recording_app();
        assert!(core.set_punch_points(
            Some(core.beats_to_samples(4.0)),
            Some(core.beats_to_samples(8.0)),
            true
        ));
        core.set_playhead(core.beats_to_samples(8.0));
        let error = app.start_transport_recording(&core, 2).unwrap_err();
        assert!(
            error.contains("punch-out"),
            "refusal must name punch-out: {error}"
        );
        assert!(!core.recording_preview_active());
    }

    #[test]
    fn preroll_audio_recording_rolls_before_the_record_position() {
        let (mut app, core, track) = punch_recording_app();
        app.set_session_preroll_bars(1);
        let anchor = core.beats_to_samples(8.0);
        core.set_playhead(anchor);

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(4.0),
            "transport must roll from one bar before the record position"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );
        // One bar of discarded pre-roll audio, then the real take.
        let preroll_frames = (anchor - core.beats_to_samples(4.0)) as usize;
        core.append_recording_preview(&vec![0.5f32; (preroll_frames + 4096) * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 8.0, "take must open at the record position");
        assert_eq!(frames, 4096, "pre-roll audio must not land in the take");
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn preroll_punch_recording_opens_take_at_punch_in_not_preroll_start() {
        let (mut app, core, track) = punch_recording_app();
        app.set_session_preroll_bars(1);
        let punch_in = core.beats_to_samples(8.0);
        let punch_out = core.beats_to_samples(12.0);
        assert!(core.set_punch_points(Some(punch_in), Some(punch_out), true));
        // Playhead exactly at punch-in: without pre-roll there is no
        // context segment at all.
        core.set_playhead(punch_in);

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(4.0),
            "transport must roll from one bar before punch-in"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );
        assert!(
            feedback.contains(&format!("punch {punch_in}..{punch_out}")),
            "feedback must still name the punch window: {feedback}"
        );
        let playback_start = core.beats_to_samples(4.0);
        let total_frames = (punch_out - playback_start) as usize + 4096;
        core.append_recording_preview(&vec![0.5f32; total_frames * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 8.0, "take must open at punch-in, not pre-roll");
        assert_eq!(frames, (punch_out - punch_in) as usize);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn preroll_and_count_in_combine_count_in_first_on_audio() {
        let (mut app, core, track) = punch_recording_app();
        app.precount_bars.set(1);
        app.set_session_preroll_bars(1);
        core.set_metronome_enabled(true);
        let anchor = core.beats_to_samples(8.0);
        core.set_playhead(anchor);

        app.start_transport_recording(&core, 2).unwrap();
        // Count-in bar (beats 0..4 of the leader) then pre-roll bar
        // (beats 4..8): the transport starts two bars before anchor.
        assert_eq!(core.get_playhead(), core.beats_to_samples(0.0));
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );
        let leader_frames = anchor as usize;
        core.append_recording_preview(&vec![0.5f32; (leader_frames + 4096) * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 8.0, "take must open at the record position");
        assert_eq!(frames, 4096, "the whole leader must be discarded");
        app.set_session_preroll_bars(0);
    }

    /// Feeds the shared CoreMIDI packet shape at sample offsets from
    /// the session origin: a dropped note one beat into the pre-roll
    /// (pitch 60) and a kept note one beat after the anchor at beat 8
    /// (pitch 62), relative to a session origin at beat 4. The leading
    /// control-change packet seeds the synthetic host-time origin at
    /// the session start (the cycle test's pattern), so offsets land
    /// on their absolute beats.
    fn preroll_midi_packets(core: &HirariCore) -> String {
        let rate = core.get_sample_rate();
        let beat = core.beats_to_samples(1.0);
        let host_at = |offset: u64| {
            1_000_000_000_u64 + (offset as f64 * 1_000_000_000.0 / rate).round() as u64
        };
        serde_json::json!([
            {"source_unique_id": 7, "host_time": host_at(0), "data_hex": "b00100"},
            {"source_unique_id": 7, "host_time": host_at(beat), "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": host_at(2 * beat), "data_hex": "803c00"},
            {"source_unique_id": 7, "host_time": host_at(5 * beat), "data_hex": "903e46"},
            {"source_unique_id": 7, "host_time": host_at(6 * beat), "data_hex": "803e00"},
        ])
        .to_string()
    }

    fn assert_only_anchor_note_committed(core: &HirariCore, midi: u32) {
        let notes: Vec<hirari_core_bridge::project_contracts::MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
        assert_eq!(notes.len(), 1, "pre-roll notes must be dropped: {notes:?}");
        assert_eq!(notes[0].track_id, midi);
        assert_eq!(notes[0].pitch, 62);
        assert_eq!(notes[0].start_sample, core.beats_to_samples(9.0));
    }

    #[test]
    fn midi_only_preroll_drops_notes_before_the_record_anchor() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(1);
        core.set_playhead(core.beats_to_samples(8.0));

        app.start_transport_recording(&core, 0)
            .expect("MIDI-only pre-roll recording must start");
        assert!(core.midi_recording_active());
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(4.0),
            "transport must roll from one bar before the record position"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );

        assert_eq!(
            core.append_midi_recording_input_json(&preroll_midi_packets(&core)),
            4
        );
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_only_anchor_note_committed(&core, midi);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn midi_only_preroll_drops_notes_before_punch_in() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(1);
        assert!(core.set_punch_points(
            Some(core.beats_to_samples(8.0)),
            Some(core.beats_to_samples(12.0)),
            true
        ));
        core.set_playhead(core.beats_to_samples(8.0));

        app.start_transport_recording(&core, 0)
            .expect("MIDI-only punch pre-roll recording must start");
        assert!(core.midi_recording_active());
        assert_eq!(core.get_playhead(), core.beats_to_samples(4.0));

        assert_eq!(
            core.append_midi_recording_input_json(&preroll_midi_packets(&core)),
            4
        );
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_only_anchor_note_committed(&core, midi);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn midi_only_count_in_drops_notes_before_the_record_anchor() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        // Count-in only, click off: the start must auto-enable the
        // metronome and roll one bar early, exactly like pre-roll.
        app.precount_bars.set(1);
        app.set_session_preroll_bars(0);
        assert!(!core.is_metronome_enabled());
        core.set_playhead(core.beats_to_samples(8.0));

        app.start_transport_recording(&core, 0)
            .expect("MIDI-only count-in recording must start");
        assert!(core.midi_recording_active());
        assert!(
            core.is_metronome_enabled(),
            "a requested count-in must switch the click on"
        );
        assert!(
            app.metronome_enabled.get(),
            "the auto-enable must move the mirror like the audio path"
        );
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(4.0),
            "transport must roll from one count-in bar before the record position"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("count-in 1 bar"),
            "feedback must name the count-in: {feedback}"
        );
        assert!(
            feedback.contains("count-in click on (metronome was off)"),
            "feedback must name the auto-enabled click: {feedback}"
        );

        assert_eq!(
            core.append_midi_recording_input_json(&preroll_midi_packets(&core)),
            4
        );
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_only_anchor_note_committed(&core, midi);
    }

    #[test]
    fn midi_only_count_in_and_preroll_combine_count_in_first() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        // Count-in bar, then pre-roll bar: the transport starts two
        // bars before the anchor at beat 8 (the audio-path order).
        app.precount_bars.set(1);
        app.set_session_preroll_bars(1);
        core.set_metronome_enabled(true);
        core.set_playhead(core.beats_to_samples(8.0));

        app.start_transport_recording(&core, 0)
            .expect("MIDI-only count-in + pre-roll recording must start");
        assert!(core.midi_recording_active());
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(0.0),
            "transport must roll from count-in, then pre-roll, before the anchor"
        );
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("count-in 1 bar"),
            "feedback must name the count-in: {feedback}"
        );
        assert!(
            feedback.contains("pre-roll 1 bar"),
            "feedback must name the pre-roll: {feedback}"
        );

        // Session origin at beat 0: a dropped note one beat in
        // (inside the count-in bar) and a kept note one beat after
        // the anchor at beat 8.
        let rate = core.get_sample_rate();
        let beat = core.beats_to_samples(1.0);
        let host_at = |offset: u64| {
            1_000_000_000_u64 + (offset as f64 * 1_000_000_000.0 / rate).round() as u64
        };
        let packets = serde_json::json!([
            {"source_unique_id": 7, "host_time": host_at(0), "data_hex": "b00100"},
            {"source_unique_id": 7, "host_time": host_at(beat), "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": host_at(2 * beat), "data_hex": "803c00"},
            {"source_unique_id": 7, "host_time": host_at(9 * beat), "data_hex": "903e46"},
            {"source_unique_id": 7, "host_time": host_at(10 * beat), "data_hex": "803e00"},
        ])
        .to_string();
        assert_eq!(core.append_midi_recording_input_json(&packets), 4);
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_only_anchor_note_committed(&core, midi);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn mixed_preroll_punch_drops_midi_before_punch_in_and_keeps_audio_window() {
        let (mut app, core, track) = punch_recording_app();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.refresh_arrange_state(&core);
        app.set_session_preroll_bars(1);
        let punch_in = core.beats_to_samples(8.0);
        let punch_out = core.beats_to_samples(12.0);
        assert!(core.set_punch_points(Some(punch_in), Some(punch_out), true));
        core.set_playhead(punch_in);

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        assert!(core.midi_recording_active());
        assert_eq!(core.get_playhead(), core.beats_to_samples(4.0));

        assert_eq!(
            core.append_midi_recording_input_json(&preroll_midi_packets(&core)),
            4
        );
        let playback_start = core.beats_to_samples(4.0);
        let total_frames = (punch_out - playback_start) as usize + 4096;
        core.append_recording_preview(&vec![0.5f32; total_frames * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 8.0, "audio take must open at punch-in");
        assert_eq!(frames, (punch_out - punch_in) as usize);
        assert_only_anchor_note_committed(&core, midi);
        app.set_session_preroll_bars(0);
    }

    #[test]
    fn live_audition_decision_arbitrates_recording_learn_and_target() {
        // Recording or an open learn panel owns the stream: no drain.
        assert_eq!(live_audition_decision(true, false, Some(7), Some(9)), None);
        assert_eq!(live_audition_decision(false, true, Some(7), Some(9)), None);
        assert_eq!(live_audition_decision(true, true, Some(7), Some(9)), None);
        // Idle: the armed MIDI track wins over the piano selection.
        assert_eq!(
            live_audition_decision(false, false, Some(7), Some(9)),
            Some(7)
        );
        // No armed track: the (kind-checked) piano selection is next.
        assert_eq!(live_audition_decision(false, false, None, Some(9)), Some(9));
        assert_eq!(live_audition_decision(false, false, None, None), None);
    }

    #[test]
    fn live_audition_release_fires_on_switch_and_stop_only() {
        assert_eq!(live_audition_release_on_switch(Some(7), Some(7)), None);
        assert_eq!(live_audition_release_on_switch(Some(7), Some(9)), Some(7));
        assert_eq!(live_audition_release_on_switch(Some(7), None), Some(7));
        assert_eq!(live_audition_release_on_switch(None, Some(9)), None);
        assert_eq!(live_audition_release_on_switch(None, None), None);
        assert!(is_midi_audition_kind("Midi"));
        assert!(is_midi_audition_kind("Instrument"));
        assert!(!is_midi_audition_kind("Audio"));
    }

    #[test]
    fn punch_locator_range_beats_gates_on_enabled_and_both_points() {
        let to_beats = |sample: u64| sample as f64 / 1000.0;
        // Enabled with an ordered pair: segment spans punch-in..out.
        assert_eq!(
            punch_locator_range_beats(true, Some(4000), Some(8000), to_beats),
            Some((4.0, 8.0))
        );
        // Disabled punch never paints, even with both points set.
        assert_eq!(
            punch_locator_range_beats(false, Some(4000), Some(8000), to_beats),
            None
        );
        // Either point missing: no segment.
        assert_eq!(
            punch_locator_range_beats(true, None, Some(8000), to_beats),
            None
        );
        assert_eq!(
            punch_locator_range_beats(true, Some(4000), None, to_beats),
            None
        );
        assert_eq!(punch_locator_range_beats(true, None, None, to_beats), None);
        // Empty or inverted pairs paint nothing.
        assert_eq!(
            punch_locator_range_beats(true, Some(4000), Some(4000), to_beats),
            None
        );
        assert_eq!(
            punch_locator_range_beats(true, Some(8000), Some(4000), to_beats),
            None
        );
        // A conversion that yields non-finite beats paints nothing.
        assert_eq!(
            punch_locator_range_beats(true, Some(4000), Some(8000), |_| f64::NAN),
            None
        );
    }

    #[test]
    fn punch_locator_range_reads_core_and_coexists_with_cycle() {
        let (_app, core, _track) = punch_recording_app();
        // Unset punch: no segment.
        assert_eq!(punch_locator_range(&core), None);

        // Cycle 6..10 beats behind punch 4..8 beats: the overlap must
        // not suppress either range — punch paints from its own
        // getters while the cycle brace keeps its own.
        assert!(core.set_cycle_range(
            core.beats_to_samples(6.0),
            core.beats_to_samples(10.0),
            true
        ));
        assert!(core.set_punch_points(
            Some(core.beats_to_samples(4.0)),
            Some(core.beats_to_samples(8.0)),
            true
        ));
        let (start, end) = punch_locator_range(&core).expect("enabled punch segment");
        assert!((start - 4.0).abs() < 1e-6, "punch-in beat: {start}");
        assert!((end - 8.0).abs() < 1e-6, "punch-out beat: {end}");
        assert!((core.samples_to_beats(core.cycle_start_sample()) - 6.0).abs() < 1e-6);
        assert!((core.samples_to_beats(core.cycle_end_sample()) - 10.0).abs() < 1e-6);

        // Points stay set but punch disabled: today's bare ruler.
        assert!(core.set_punch_points(core.punch_start_sample(), core.punch_end_sample(), false));
        assert_eq!(punch_locator_range(&core), None);
    }
}
