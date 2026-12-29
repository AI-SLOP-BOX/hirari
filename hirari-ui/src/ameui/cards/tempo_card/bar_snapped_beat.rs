use crate::ameui::*;

/// Snaps `playhead` down to the start of its bar under the signature
/// event map (defaulting to 4/4 before the first event), so meter
/// edits land on barlines rather than mid-bar.
fn bar_snapped_beat(events: &[(f64, u8, u8)], playhead: f64) -> f64 {
    let playhead = playhead.max(0.0);
    let mut segment_start = 0.0f64;
    let mut bar_len = 4.0f64;
    for &(beat, numerator, denominator) in events {
        if beat > playhead + 1e-6 {
            break;
        }
        segment_start = beat;
        bar_len = f64::from(numerator) * 4.0 / f64::from(denominator.max(1));
    }
    if !(bar_len > 0.0) || !bar_len.is_finite() {
        return segment_start;
    }
    segment_start + ((playhead - segment_start) / bar_len).floor() * bar_len
}

/// Parses the engine's flat `[beat, bpm, ramp, ...]` tempo stream into
/// typed events — the same parse the card and the tempo-graph paint
/// already did inline at each read site.
fn parse_tempo_events(flat: &[f64]) -> Vec<(f64, f64, bool)> {
    flat.chunks_exact(3)
        .map(|chunk| (chunk[0], chunk[1], chunk[2] != 0.0))
        .collect()
}

/// The tempo event addressed by the selection index state
/// (`tempo_event_selected`, shared with the tempo graph), if any. The
/// index defaults to 0, so with a non-empty map this is effectively
/// always `Some`; `None` means no selection (empty map / stale index).
fn selected_tempo_event(events: &[(f64, f64, bool)], selected: u32) -> Option<(f64, f64, bool)> {
    events.get(selected as usize).copied()
}

/// What a BPM± press does: nudge the selected event (beat and ramp
/// preserved, bpm clamped to the engine's 20..=300 range) when the
/// selection addresses a real event, otherwise the base tempo — the
/// pre-selection behavior, kept for the no-selection case.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TempoStep {
    BaseTempo(f32),
    Event { beat: f64, bpm: f64, ramp: bool },
}

fn tempo_step(
    events: &[(f64, f64, bool)],
    selected: u32,
    base_tempo: f32,
    delta: f64,
) -> TempoStep {
    match selected_tempo_event(events, selected) {
        Some((beat, bpm, ramp)) => TempoStep::Event {
            beat,
            bpm: (bpm + delta).clamp(20.0, 300.0),
            ramp,
        },
        None => TempoStep::BaseTempo((f64::from(base_tempo) + delta).clamp(20.0, 300.0) as f32),
    }
}

/// What the RAMP button does: flip the selected event's ramp in place
/// (beat/bpm preserved) when a selection exists; only when there is no
/// selection does it prime the mode for NEW events (`ADD EVT` reads
/// `tempo_event_ramp`). The new-event priming toggle is the
/// no-selection behavior, not the only behavior.
#[derive(Clone, Copy, Debug, PartialEq)]
enum RampToggle {
    FlipEvent { beat: f64, bpm: f64, ramp: bool },
    PrimeNext(bool),
}

fn ramp_toggle(events: &[(f64, f64, bool)], selected: u32, priming: bool) -> RampToggle {
    match selected_tempo_event(events, selected) {
        Some((beat, bpm, ramp)) => RampToggle::FlipEvent {
            beat,
            bpm,
            ramp: !ramp,
        },
        None => RampToggle::PrimeNext(!priming),
    }
}

/// One signature edit step, shared by the playhead steppers and the
/// per-row strip steppers so both surfaces step identically.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SignatureStep {
    NumDown,
    NumUp,
    DenCycle,
}

fn stepped_signature(numerator: u8, denominator: u8, step: SignatureStep) -> (u8, u8) {
    match step {
        SignatureStep::NumDown => (numerator.saturating_sub(1).max(1), denominator),
        SignatureStep::NumUp => (numerator.saturating_add(1).min(32), denominator),
        SignatureStep::DenCycle => {
            const DENOMS: [u8; 6] = [1, 2, 4, 8, 16, 32];
            let pos = DENOMS.iter().position(|d| *d == denominator).unwrap_or(3);
            (numerator, DENOMS[(pos + 1) % DENOMS.len()])
        }
    }
}

/// The `(numerator, denominator)` of the signature event exactly at
/// `beat`, if one exists — the strip rows act at their own beat rather
/// than the bar-snapped playhead.
fn signature_event_at(events: &[(f64, u8, u8)], beat: f64) -> Option<(u8, u8)> {
    events
        .iter()
        .find(|(event_beat, _, _)| (*event_beat - beat).abs() < 1.0e-6)
        .map(|&(_, numerator, denominator)| (numerator, denominator))
}

/// Index of the signature event active at `playhead` (the last event at
/// or before it), used to highlight that strip row.
fn active_signature_index(events: &[(f64, u8, u8)], playhead: f64) -> Option<usize> {
    events
        .iter()
        .rposition(|(beat, _, _)| *beat <= playhead.max(0.0) + 1.0e-6)
}

/// Applies one [`SignatureStep`] at an exact beat (a strip row's beat):
/// the current meter is re-read from the engine at press time so
/// sequential presses never act on stale captured values.
fn apply_signature_step(
    core: &HirariCore,
    beat: f64,
    step: SignatureStep,
    status: &ame_ui::app::State<String>,
) {
    let events = valid_time_signatures(&core.get_time_signature_events());
    let Some((num, den)) = signature_event_at(&events, beat) else {
        return;
    };
    let (next_num, next_den) = stepped_signature(num, den, step);
    if next_num == num && next_den == den {
        return;
    }
    if core.set_time_signature_event(beat, next_num, next_den) {
        status.set(format!("TS {next_num}/{next_den} @ BAR {beat:.1}"));
    }
}

/// Applies one signature step at the bar-snapped playhead from the
/// live engine map (keyboard sibling of the tempo-card NUM/DEN controls).
fn apply_signature_step_at_playhead(
    core: &HirariCore,
    playhead: f64,
    step: SignatureStep,
    status: &ame_ui::app::State<String>,
) -> bool {
    let events = valid_time_signatures(&core.get_time_signature_events());
    let (num, den) = time_signature_at(&events, playhead.max(0.0) as f32);
    let (next_num, next_den) = stepped_signature(num, den, step);
    if next_num == num && next_den == den {
        status.set(format!("TS {num}/{den} AT LIMIT"));
        return true;
    }
    let beat = bar_snapped_beat(&events, playhead.max(0.0));
    if core.set_time_signature_event(beat, next_num, next_den) {
        status.set(format!("TS {next_num}/{next_den} @ BAR {beat:.1}"));
        true
    } else {
        status.set("TS EDIT FAILED".to_owned());
        false
    }
}

/// Ctrl/Cmd+Alt+Shift+[ / ] in PROJECT: steps the active time signature
/// numerator at the playhead bar.
pub(in crate::ameui) fn time_signature_numerator_keyboard(
    core: &HirariCore,
    playhead: f64,
    delta: i32,
    status: &ame_ui::app::State<String>,
) -> bool {
    let step = if delta < 0 {
        SignatureStep::NumDown
    } else {
        SignatureStep::NumUp
    };
    apply_signature_step_at_playhead(core, playhead, step, status)
}

/// Ctrl/Cmd+Alt+Shift+/ in PROJECT: cycles the active time signature
/// denominator at the playhead bar through 1/2/4/8/16/32.
pub(in crate::ameui) fn time_signature_denominator_keyboard(
    core: &HirariCore,
    playhead: f64,
    status: &ame_ui::app::State<String>,
) -> bool {
    apply_signature_step_at_playhead(core, playhead, SignatureStep::DenCycle, status)
}

/// Ctrl/Cmd+Alt+Shift+X in PROJECT: removes the time signature event at
/// the bar-snapped playhead and reports the shared TS status.
pub(in crate::ameui) fn delete_time_signature_keyboard(
    core: &HirariCore,
    playhead: f64,
    status: &ame_ui::app::State<String>,
) -> bool {
    let events = valid_time_signatures(&core.get_time_signature_events());
    let beat = bar_snapped_beat(&events, playhead.max(0.0));
    if core.remove_time_signature_event(beat) {
        status.set(format!("TS EVENT REMOVED @ {beat:.1}"));
        true
    } else {
        status.set(format!("NO TS EVENT AT BAR {beat:.1}"));
        false
    }
}

/// Applies a BPM± press: nudges the selected tempo event when the
/// selection addresses one (base tempo untouched), otherwise writes
/// the base tempo. Events/selection are read at press time so graph
/// edits made since the view was built are honored.
pub(in crate::ameui) fn apply_tempo_step(
    core: &HirariCore,
    selected: &ame_ui::app::State<u32>,
    base_tempo: &ame_ui::app::State<f32>,
    delta: f64,
    status: &ame_ui::app::State<String>,
) {
    let events = parse_tempo_events(&core.get_tempo_events());
    match tempo_step(&events, selected.get(), base_tempo.get(), delta) {
        TempoStep::Event { beat, bpm, ramp } => {
            let report = status.clone();
            if engine_checked(
                core.set_tempo_event(beat, bpm, ramp),
                "Set tempo event",
                move |msg| report.set(msg),
            ) {
                status.set(format!("TEMPO {bpm:.1} BPM @ {beat:.2} BEATS"));
            }
        }
        TempoStep::BaseTempo(next) => {
            let report = status.clone();
            engine_checked(core.set_tempo(next), "Set tempo", move |msg| {
                report.set(msg)
            });
        }
    }
}

/// Applies the RAMP toggle: flips the selected event's ramp in place
/// when a selection exists; otherwise primes the mode for NEW events
/// (`tempo_event_ramp`, read by ADD EVT).
pub(in crate::ameui) fn apply_ramp_toggle(
    core: &HirariCore,
    selected: &ame_ui::app::State<u32>,
    priming: &ame_ui::app::State<bool>,
    status: &ame_ui::app::State<String>,
) {
    let events = parse_tempo_events(&core.get_tempo_events());
    match ramp_toggle(&events, selected.get(), priming.get()) {
        RampToggle::FlipEvent { beat, bpm, ramp } => {
            let report = status.clone();
            if engine_checked(
                core.set_tempo_event(beat, bpm, ramp),
                "Set tempo event",
                move |msg| report.set(msg),
            ) {
                status.set(format!(
                    "TEMPO {bpm:.1} BPM @ {beat:.2} BEATS {}",
                    if ramp { "RAMP" } else { "STEP" }
                ));
            }
        }
        // No selection: prime (only) the mode for new events.
        RampToggle::PrimeNext(next) => priming.set(next),
    }
}

/// Moves the selected tempo event by `delta_beats` through the engine's
/// `move_tempo_event` (base event, non-positive targets, occupied beats
/// and missing selections are refused with a status reason). The moved
/// event is reselected after the map re-sorts.
pub(in crate::ameui) fn apply_tempo_event_move(
    core: &HirariCore,
    selected: &ame_ui::app::State<u32>,
    delta_beats: f64,
    status: &ame_ui::app::State<String>,
) -> bool {
    if !delta_beats.is_finite() || delta_beats.abs() < 1.0e-6 {
        return false;
    }
    let events = parse_tempo_events(&core.get_tempo_events());
    let Some((beat, bpm, _)) = events.get(selected.get() as usize).copied() else {
        status.set("NO TEMPO EVENT SELECTED".to_owned());
        return false;
    };
    let target = beat + delta_beats;
    if beat <= 0.0 || target <= 0.0 {
        status.set("TEMPO EVENT MOVE REFUSED".to_owned());
        return false;
    }
    if events
        .iter()
        .any(|(existing, _, _)| (existing - target).abs() < 1.0e-4)
    {
        status.set("TEMPO EVENT TARGET OCCUPIED".to_owned());
        return false;
    }
    // The engine keys tempo events by sample, and sample<->world-beat
    // conversion under a varying tempo can drift a moved node off the
    // requested beat (the tempo-graph drag has the same constraint), so
    // remove the old node and re-set it at the exact target beat with
    // its BPM and ramp preserved, restoring the old node on failure.
    let existing_ramp = events
        .get(selected.get() as usize)
        .map(|(_, _, ramp)| *ramp)
        .unwrap_or(false);
    if !core.remove_tempo_event(beat) {
        status.set("TEMPO EVENT MOVE REFUSED".to_owned());
        return false;
    }
    if !core.set_tempo_event(target, bpm, existing_ramp) {
        let _ = core.set_tempo_event(beat, bpm, existing_ramp);
        status.set("TEMPO EVENT MOVE REFUSED".to_owned());
        return false;
    }
    let moved = parse_tempo_events(&core.get_tempo_events());
    if let Some(index) = moved
        .iter()
        .position(|(existing, _, _)| (existing - target).abs() < 1.0e-3)
    {
        selected.set(index as u32);
    }
    status.set(format!("TEMPO EVENT → {target:.2} BEATS · {bpm:.1} BPM"));
    true
}

/// One tap-tempo press (the TAP TEMPO button delegates here). Extracted
/// so tests can drive the second tap through the same handler when the
/// harness centre-click hits the retained-layout fragility (AmeUI #118)
/// after the signature strip repaints — the F7 sibling-test precedent.
pub(in crate::ameui) fn apply_tap_tempo(
    taps: &std::rc::Rc<std::cell::RefCell<std::collections::VecDeque<std::time::Instant>>>,
    core: &Option<std::rc::Rc<HirariCore>>,
    status: &ame_ui::app::State<String>,
) {
    let now = std::time::Instant::now();
    let mut taps = taps.borrow_mut();
    if taps.back().is_some_and(|previous| {
        let elapsed = now.duration_since(*previous).as_secs_f64();
        !(0.2..=3.0).contains(&elapsed)
    }) {
        taps.clear();
    }
    taps.push_back(now);
    while taps.len() > 5 {
        taps.pop_front();
    }
    if taps.len() >= 2 {
        let intervals: Vec<f64> = taps
            .make_contiguous()
            .windows(2)
            .map(|pair| pair[1].duration_since(pair[0]).as_secs_f64())
            .collect();
        let average = intervals.iter().sum::<f64>() / intervals.len() as f64;
        let bpm = (60.0 / average).clamp(20.0, 300.0) as f32;
        if let Some(core) = core {
            let report = status.clone();
            if engine_checked(core.set_tempo(bpm), "Tap tempo", move |_| {
                report.set(format!("TAP TEMPO FAILED: {bpm:.2} BPM"));
            }) {
                status.set(format!("TAP TEMPO: {bpm:.2} BPM"));
            }
        }
    } else {
        status.set("TAP TEMPO: TAP AGAIN".to_owned());
    }
}

/// Removes the signature event at an exact beat, with the shared
/// status reporting (playhead DEL TS and strip-row DEL alike). Note
/// the core refuses beat 0 removals, which surfaces as the no-event
/// message exactly like the playhead DEL always has.
fn remove_signature_at_beat(core: &HirariCore, beat: f64, status: &ame_ui::app::State<String>) {
    if core.remove_time_signature_event(beat) {
        status.set(format!("TS EVENT REMOVED @ {beat:.1}"));
    } else {
        status.set(format!("NO TS EVENT AT BAR {beat:.1}"));
    }
}

/// Selects a signature strip row: moves the engine playhead (and its
/// UI mirror) to the row's beat so the playhead signature controls
/// and the transport highlight context sit on that event.
fn apply_signature_select(
    core: Option<&HirariCore>,
    playhead: &ame_ui::app::State<f64>,
    status: &ame_ui::app::State<String>,
    beat: f64,
    numerator: u8,
    denominator: u8,
) {
    if let Some(core) = core {
        core.set_playhead(core.beats_to_samples(beat));
    }
    playhead.set(beat);
    status.set(format!(
        "TS {numerator}/{denominator} @ BAR {beat:.1} SELECTED"
    ));
}

/// Pitch-class names for the KEY root cycler (index = `tonal_root()`).
const KEY_ROOT_NAMES: [&str; 12] = [
    "C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B",
];

/// Scale names for the KEY scale cycler (index = `tonal_scale_type()`,
/// 0..=10: the range `set_tonal_scale` accepts).
const KEY_SCALE_NAMES: [&str; 11] = [
    "Major",
    "Minor",
    "Harmonic Min",
    "Melodic Min",
    "Dorian",
    "Phrygian",
    "Lydian",
    "Mixolydian",
    "Aeolian",
    "Locrian",
    "Pentatonic Maj",
];

/// Derived key-signature label for the KEY row (`3b`, `2#`, or `none`
/// for C major / A minor), computed from the same tonal root/scale the
/// cyclers below write — the signature itself is never stored apart
/// from that state.
fn key_signature_label(root: i32, scale_type: u32) -> String {
    match hirari_core_bridge::project_contracts::KeySignatureContract::from_tonal_scale(
        root, scale_type,
    ) {
        Some(signature) if signature.fifths > 0 => {
            format!("{}#", signature.sharp_count())
        }
        Some(signature) if signature.fifths < 0 => format!("{}b", signature.flat_count()),
        Some(_) => "none".to_owned(),
        None => "?".to_owned(),
    }
}

/// Applies a project key change to both scale mirrors, exactly like
/// project loading does: the Core tonal copy (what piano ghosting, the
/// transport KEY readout and save persistence read) and the native
/// engine scale. If the engine rejects, the Core copy is rolled back.
pub(in crate::ameui) fn apply_tonal_scale(
    core: &HirariCore,
    root: i32,
    scale_type: u32,
    status: &ame_ui::app::State<String>,
) -> bool {
    let previous_root = core.tonal_root();
    let previous_scale = core.tonal_scale_type();
    if !core.set_tonal_scale(root, scale_type) {
        return false;
    }
    let response = core.set_project_scale_diagnostic_json(root, scale_type as i32);
    let accepted: serde_json::Value = serde_json::from_str(&response).unwrap_or_default();
    if accepted["ok"].as_bool().unwrap_or(false) {
        status.set(format!(
            "KEY {} {} SIG {}",
            KEY_ROOT_NAMES[root.rem_euclid(12) as usize],
            KEY_SCALE_NAMES[scale_type as usize],
            key_signature_label(root, scale_type)
        ));
        true
    } else {
        core.set_tonal_scale(previous_root, previous_scale);
        false
    }
}

/// Parses a `detect_region_tempo_json` response into `(bpm,
/// confidence)`. On refusal the core's error `code` is returned (or a
/// generic code for malformed/missing fields), so the caller can
/// surface it in the status line instead of failing silently.
fn parse_tempo_detection(response: &str) -> Result<(f64, f64), String> {
    let value: serde_json::Value = serde_json::from_str(response)
        .map_err(|_| "invalid_tempo_detection_response".to_owned())?;
    if value["ok"].as_bool() != Some(true) {
        return Err(value["code"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| "tempo_detect_failed".to_owned()));
    }
    let bpm = value["bpm"]
        .as_f64()
        .filter(|bpm| bpm.is_finite() && *bpm > 0.0)
        .ok_or_else(|| "invalid_tempo_detection_response".to_owned())?;
    let confidence = value["confidence"]
        .as_f64()
        .filter(|confidence| confidence.is_finite())
        .ok_or_else(|| "invalid_tempo_detection_response".to_owned())?;
    Ok((bpm, confidence.clamp(0.0, 1.0)))
}
