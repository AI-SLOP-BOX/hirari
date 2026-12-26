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
}include!("set_transport_feedback.rs");
include!("finish_transport_recording.rs");


#[cfg(test)]
mod tests {
    include!("input_select.rs");
    include!("preroll_audio_recording_rolls_before_the_record_position.rs");
}
