//! View cards for the AmeUI shell.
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

impl HirariAmeApp {
    pub(crate) fn tempo_card_view(&self) -> View {
        // TEMPO card (global tempo editor parity): base tempo ±,
        // tap tempo, NUM±/DEN signature steppers (DEN cycles
        // 1/2/4/8/16/32) at the bar-snapped playhead, tempo-map
        // event cycler with add/remove and ramp/step mode.
        // BPM±: with a selected tempo event, nudge THAT event (ramp
        // preserved, base tempo untouched); with no selection, keep the
        // original base-tempo behavior. Events and selection are read
        // fresh at press time so graph edits made since this view was
        // built are honored.
        let make_tempo_step_button =
            |label: &'static str, action: &'static str, delta: f64| -> ame_ui::view::ButtonView {
                let core = self.core.clone();
                let base_tempo = self.tempo.clone();
                let selected = self.tempo_event_selected.clone();
                let status = self.status.clone();
                ButtonView::new(label)
                    .action_id(action)
                    .secondary()
                    .on_press(move |_| {
                        let Some(core) = &core else { return };
                        apply_tempo_step(core, &selected, &base_tempo, delta, &status);
                    })
            };
        let tempo_down = make_tempo_step_button("BPM-", "tempo.decrement", -1.0);
        let tempo_up = make_tempo_step_button("BPM+", "tempo.increment", 1.0);
        let tap_core = self.core.clone();
        let tap_taps = self.tempo_taps.clone();
        let tap_status = self.status.clone();
        let tempo_tap = ButtonView::new("TAP TEMPO")
            .action_id("tempo.tap")
            .secondary()
            .on_press(move |_| apply_tap_tempo(&tap_taps, &tap_core, &tap_status));
        // Tempo detection: analyze the selected audio clip (positive
        // region ids only; negative ids are MIDI ranges/placeholders)
        // and apply the result through the same `set_tempo` path as
        // TAP TEMPO above. Detection runs with `apply: false`, so the
        // decoded-audio analysis happens once and the returned bpm is
        // applied locally — a second `apply: true` call would re-decode
        // and re-analyze the region for the same answer.
        let detect_core = self.core.clone();
        let detect_selected_clip = self.selected_clip.clone();
        let detect_status = self.status.clone();
        let detect_tempo = self.tempo.clone();
        let tempo_detect = ButtonView::new("DETECT")
            .action_id("tempo.detect")
            .tooltip("Detect tempo from the selected clip and apply it")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &detect_core else {
                    detect_status.set("TEMPO DETECT FAILED: engine_unavailable".to_owned());
                    return;
                };
                let Some((track_id, clip_id)) = detect_selected_clip
                    .get()
                    .filter(|&(track_id, clip_id)| track_id > 0 && clip_id > 0)
                else {
                    detect_status.set("NO CLIP SELECTED FOR TEMPO DETECT".to_owned());
                    return;
                };
                let response = core.detect_region_tempo_json(track_id, clip_id as u32, false);
                match parse_tempo_detection(&response) {
                    Ok((bpm, confidence)) => {
                        if core.set_tempo(bpm as f32) {
                            detect_tempo.set(bpm as f32);
                            detect_status.set(format!(
                                "TEMPO DETECTED {bpm:.1} BPM ({:.0}%)",
                                confidence * 100.0
                            ));
                        } else {
                            detect_status.set("TEMPO DETECT FAILED: tempo_apply_failed".to_owned());
                        }
                    }
                    Err(code) => {
                        detect_status.set(format!("TEMPO DETECT FAILED: {code}"));
                    }
                }
            });
        // Time-signature controls: the displayed meter is derived
        // from the engine's event map at the playhead (never a local
        // guess), NUM/DEN steppers write at the bar-snapped playhead,
        // and DEL removes the event at that bar.
        let signature_events = self
            .core
            .as_ref()
            .map(|core| valid_time_signatures(&core.get_time_signature_events()))
            .unwrap_or_default();
        let signature_playhead_beat = self.playhead_beats.get();
        let (sig_num, sig_den) =
            time_signature_at(&signature_events, signature_playhead_beat as f32);
        let make_signature_button = |label: &'static str,
                                     action: &'static str,
                                     step: SignatureStep|
         -> ame_ui::view::ButtonView {
            let core = self.core.clone();
            let events = signature_events.clone();
            let playhead = self.playhead_beats.clone();
            let status = self.status.clone();
            ButtonView::new(label)
                .action_id(action)
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &core else { return };
                    let at = playhead.get();
                    let (num, den) = time_signature_at(&events, at as f32);
                    let (next_num, next_den) = stepped_signature(num, den, step);
                    if next_num == num && next_den == den {
                        return;
                    }
                    let beat = bar_snapped_beat(&events, at);
                    if core.set_time_signature_event(beat, next_num, next_den) {
                        status.set(format!("TS {next_num}/{next_den} @ BAR {beat:.1}"));
                    }
                })
        };
        let sig_num_down =
            make_signature_button("NUM-", "tempo.signature_num_down", SignatureStep::NumDown);
        let sig_num_up =
            make_signature_button("NUM+", "tempo.signature_num_up", SignatureStep::NumUp);
        let sig_den_button =
            make_signature_button("DEN", "tempo.signature_den_cycle", SignatureStep::DenCycle);
        let sig_del_core = self.core.clone();
        let sig_del_events = signature_events.clone();
        let sig_del_playhead = self.playhead_beats.clone();
        let sig_del_status = self.status.clone();
        let sig_del_button = ButtonView::new("DEL TS")
            .action_id("tempo.signature_delete")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &sig_del_core else { return };
                let beat = bar_snapped_beat(&sig_del_events, sig_del_playhead.get());
                remove_signature_at_beat(core, beat, &sig_del_status);
            });
        // Signature strip: one row per real signature event (no rows
        // when the engine has none). Clicking a row's label moves the
        // playhead to that event's beat — the row active at the
        // playhead is highlighted — and each row's own NUM/DEN/DEL
        // steppers act at that exact beat, so editing a non-playhead
        // event never depends on bar-snapping from elsewhere.
        let active_signature = active_signature_index(&signature_events, signature_playhead_beat);
        let make_signature_row_button = |beat: f64,
                                         label: String,
                                         action: String,
                                         step: SignatureStep|
         -> ame_ui::view::ButtonView {
            let core = self.core.clone();
            let status = self.status.clone();
            ButtonView::new(label)
                .action_id(action)
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &core else { return };
                    apply_signature_step(core, beat, step, &status);
                })
        };
        let mut signature_rows: Vec<View> = Vec::with_capacity(signature_events.len());
        for (index, (beat, numerator, denominator)) in signature_events.iter().enumerate() {
            let (beat, numerator, denominator) = (*beat, *numerator, *denominator);
            let row_core = self.core.clone();
            let row_playhead = self.playhead_beats.clone();
            let row_status = self.status.clone();
            let select_label = format!("TS {numerator}/{denominator} @ {beat:.1}");
            let select_button = ButtonView::new(select_label)
                .action_id(format!("tempo.signature_strip.{index}.select"))
                .tooltip(format!(
                    "Move the playhead to the {numerator}/{denominator} signature at {beat:.1} beats"
                ))
                .on_press(move |_| {
                    apply_signature_select(
                        row_core.as_deref(),
                        &row_playhead,
                        &row_status,
                        beat,
                        numerator,
                        denominator,
                    );
                });
            let select_button: View = if active_signature == Some(index) {
                select_button.primary().into()
            } else {
                select_button.secondary().into()
            };
            let row_num_down = make_signature_row_button(
                beat,
                format!("NUM-@{beat:.1}"),
                format!("tempo.signature_strip.{index}.num_down"),
                SignatureStep::NumDown,
            );
            let row_num_up = make_signature_row_button(
                beat,
                format!("NUM+@{beat:.1}"),
                format!("tempo.signature_strip.{index}.num_up"),
                SignatureStep::NumUp,
            );
            let row_den = make_signature_row_button(
                beat,
                format!("DEN@{beat:.1}"),
                format!("tempo.signature_strip.{index}.den_cycle"),
                SignatureStep::DenCycle,
            );
            let row_del_core = self.core.clone();
            let row_del_status = self.status.clone();
            let row_del_button = ButtonView::new(format!("DEL@{beat:.1}"))
                .action_id(format!("tempo.signature_strip.{index}.delete"))
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &row_del_core else { return };
                    remove_signature_at_beat(core, beat, &row_del_status);
                });
            signature_rows.push(View::HStack(vec![
                select_button,
                row_num_down.into(),
                row_num_up.into(),
                row_den.into(),
                row_del_button.into(),
            ]));
        }
        let tempo_events: Vec<(f64, f64, bool)> = self
            .core
            .as_ref()
            .map(|core| parse_tempo_events(&core.get_tempo_events()))
            .unwrap_or_default();
        let event_total = tempo_events.len();
        let event_selected = self.tempo_event_selected.get() as usize;
        let event_summary = tempo_events
            .get(event_selected)
            .map(|(beat, bpm, ramp)| {
                format!(
                    "EVT {}/{} @ {:.2}B {:.1}{}",
                    event_selected + 1,
                    event_total,
                    beat,
                    bpm,
                    if *ramp { " RAMP" } else { " STEP" }
                )
            })
            .unwrap_or_else(|| "NO EVENTS".to_owned());
        let event_selected_state = self.tempo_event_selected.clone();
        let event_prev = ButtonView::new("EV-")
            .action_id("tempo.event_prev")
            .secondary()
            .on_press(move |_| {
                let selected = event_selected_state.get();
                if selected > 0 {
                    event_selected_state.set(selected - 1);
                }
            });
        let event_vector = tempo_events.clone();
        let event_selected_state = self.tempo_event_selected.clone();
        let event_next = ButtonView::new("EV+")
            .action_id("tempo.event_next")
            .secondary()
            .on_press(move |_| {
                let selected = event_selected_state.get();
                if (selected as usize) + 1 < event_vector.len() {
                    event_selected_state.set(selected + 1);
                }
            });
        // RAMP toggle: with a selected tempo event it flips that
        // event's ramp/step in place (the label then reflects the
        // selected event); with no selection it only primes the mode
        // for NEW events (ADD EVT reads `tempo_event_ramp`).
        let ramp_priming = self.tempo_event_ramp.get();
        let ramp_label_on = selected_tempo_event(&tempo_events, self.tempo_event_selected.get())
            .map(|(_, _, ramp)| ramp)
            .unwrap_or(ramp_priming);
        let event_ramp_core = self.core.clone();
        let event_ramp_selected = self.tempo_event_selected.clone();
        let event_ramp_state = self.tempo_event_ramp.clone();
        let event_ramp_status = self.status.clone();
        let event_ramp = ButtonView::new(if ramp_label_on {
            "RAMP ON"
        } else {
            "STEP ON"
        })
        .action_id("tempo.ramp_toggle")
        .tooltip("Flip the selected tempo event between ramp and step; with no event selected, prime the mode for new events")
        .secondary()
        .on_press(move |_| {
            let Some(core) = &event_ramp_core else {
                event_ramp_state.set(!event_ramp_state.get());
                return;
            };
            apply_ramp_toggle(
                core,
                &event_ramp_selected,
                &event_ramp_state,
                &event_ramp_status,
            );
        });
        let event_core = self.core.clone();
        let event_add_playhead = self.playhead_beats.clone();
        let event_add_tempo = self.tempo.clone();
        let event_add_ramp = self.tempo_event_ramp.clone();
        let event_add_selected = self.tempo_event_selected.clone();
        let event_add_count = event_total as u32;
        let event_add = ButtonView::new("ADD EVT")
            .action_id("tempo.event_add")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &event_core else { return };
                let beat = event_add_playhead.get().max(0.0);
                let bpm = f64::from(event_add_tempo.get());
                let ramp = event_add_ramp.get();
                if core.set_tempo_event(beat, bpm, ramp) {
                    event_add_selected.set(event_add_count);
                }
            });
        let event_del_core = self.core.clone();
        let event_del_status = self.status.clone();
        let event_del_target = tempo_events.get(event_selected).map(|(beat, _, _)| *beat);
        let event_del_button = ButtonView::new("DEL EVT")
            .action_id("tempo.event_delete")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &event_del_core else { return };
                if let Some(beat) = event_del_target {
                    let report = event_del_status.clone();
                    engine_checked(
                        core.remove_tempo_event(beat),
                        "Tempo event delete",
                        move |msg| report.set(msg),
                    );
                }
            });
        // Project key: root/scale cyclers over the same tonal state the
        // transport KEY readout and piano-roll scale ghosting consume.
        let key_root = self
            .core
            .as_ref()
            .map_or(0, |core| core.tonal_root().rem_euclid(12));
        let key_scale = self
            .core
            .as_ref()
            .map_or(0, |core| core.tonal_scale_type().min(10));
        let key_root_core = self.core.clone();
        let key_root_status = self.status.clone();
        let key_root_button =
            ButtonView::new(format!("ROOT: {}", KEY_ROOT_NAMES[key_root as usize]))
                .action_id("tempo.key_root_cycle")
                .tooltip("Cycle the project key root")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &key_root_core else {
                        return;
                    };
                    let next_root = (core.tonal_root().rem_euclid(12) + 1) % 12;
                    let scale = core.tonal_scale_type().min(10);
                    apply_tonal_scale(core, next_root, scale, &key_root_status);
                });
        let key_scale_core = self.core.clone();
        let key_scale_status = self.status.clone();
        let key_scale_button =
            ButtonView::new(format!("SCALE: {}", KEY_SCALE_NAMES[key_scale as usize]))
                .action_id("tempo.key_scale_cycle")
                .tooltip("Cycle the project scale")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &key_scale_core else {
                        return;
                    };
                    let root = core.tonal_root().rem_euclid(12);
                    let next_scale = (core.tonal_scale_type().min(10) + 1) % 11;
                    apply_tonal_scale(core, root, next_scale, &key_scale_status);
                });
        let mut card_children: Vec<View> = vec![
            View::HStack(vec![
                icon("meter"),
                View::Text("TEMPO".to_owned()),
                View::Spacer,
                View::Caption(format!("{:.1} BPM", self.tempo.get())),
            ]),
            // The tempo map itself: nodes, ramp/step segments and the
            // playhead, directly editable like the transport's other
            // curves.
            View::canvas("tempo_graph").frame(None, Some(132)),
            View::grid(
                2,
                8,
                vec![
                    tempo_down.into(),
                    tempo_up.into(),
                    tempo_tap.into(),
                    tempo_detect.into(),
                ],
            ),
            View::HStack(vec![
                View::Caption(format!("TS {sig_num}/{sig_den}")),
                sig_num_down.into(),
                sig_num_up.into(),
                sig_den_button.into(),
                sig_del_button.into(),
            ]),
        ];
        card_children.extend([
            View::HStack(vec![
                View::Caption(format!(
                    "KEY {} {} SIG {}",
                    KEY_ROOT_NAMES[key_root as usize],
                    KEY_SCALE_NAMES[key_scale as usize],
                    key_signature_label(key_root, key_scale)
                )),
                key_root_button.into(),
                key_scale_button.into(),
            ]),
            View::grid(
                3,
                8,
                vec![event_prev.into(), event_next.into(), View::Spacer],
            ),
            View::Caption(event_summary),
            View::grid(
                3,
                8,
                vec![event_ramp.into(), event_add.into(), event_del_button.into()],
            ),
        ]);
        // Signature strip (one row per signature event) goes LAST:
        // the engine's signature count can change between frames as
        // polls land, and trailing rows cannot shift the retained
        // layout paths of the controls above them.
        card_children.extend(signature_rows);
        let tempo_card = View::Card(vec![View::VStack(card_children)]);

        tempo_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_snapped_beat_follows_signature_segments() {
        let events = [(0.0, 4, 4), (8.0, 3, 4), (16.0, 6, 8)];
        assert_eq!(bar_snapped_beat(&events, 0.0), 0.0);
        assert_eq!(bar_snapped_beat(&events, 5.0), 4.0);
        assert_eq!(bar_snapped_beat(&events, 10.5), 8.0);
        assert_eq!(bar_snapped_beat(&events, 12.0), 11.0);
        assert_eq!(bar_snapped_beat(&events, 20.0), 19.0);
        // Before the first event the implicit 4/4 segment applies.
        assert_eq!(bar_snapped_beat(&[(8.0, 3, 4)], 5.0), 4.0);
        assert_eq!(bar_snapped_beat(&[], 5.0), 4.0);
    }

    fn tempo_events_of(core: &HirariCore) -> Vec<(f64, f64, bool)> {
        parse_tempo_events(&core.get_tempo_events())
    }

    // The harness tests below assert the buttons paint (find_button)
    // and then call the same `apply_*` free functions the buttons'
    // on_press closures delegate to, with the app's own states: a
    // physical centre-click errors with "missing retained layout
    // node" after tempo-map mutations grow the undo-history card
    // (view.rs harness precedent), while the delegated logic under
    // test is identical.

    #[test]
    fn tempo_step_nudges_selected_event_preserving_ramp() {
        let events = [(0.0, 120.0, false), (4.0, 90.0, true)];
        // Selected event: beat/ramp preserved, only bpm moves.
        assert_eq!(
            tempo_step(&events, 1, 100.0, 1.0),
            TempoStep::Event {
                beat: 4.0,
                bpm: 91.0,
                ramp: true
            }
        );
        assert_eq!(
            tempo_step(&events, 0, 100.0, -1.0),
            TempoStep::Event {
                beat: 0.0,
                bpm: 119.0,
                ramp: false
            }
        );
        // Clamp at the engine range instead of overshooting.
        assert_eq!(
            tempo_step(&[(0.0, 300.0, false)], 0, 100.0, 1.0),
            TempoStep::Event {
                beat: 0.0,
                bpm: 300.0,
                ramp: false
            }
        );
        assert_eq!(
            tempo_step(&[(0.0, 20.0, true)], 0, 100.0, -1.0),
            TempoStep::Event {
                beat: 0.0,
                bpm: 20.0,
                ramp: true
            }
        );
    }

    #[test]
    fn tempo_step_without_selection_falls_back_to_base_tempo() {
        // Empty map and stale index both mean "no selection".
        assert_eq!(tempo_step(&[], 0, 120.0, 1.0), TempoStep::BaseTempo(121.0));
        assert_eq!(
            tempo_step(&[(0.0, 120.0, false)], 7, 120.0, -1.0),
            TempoStep::BaseTempo(119.0)
        );
        assert_eq!(tempo_step(&[], 0, 300.0, 1.0), TempoStep::BaseTempo(300.0));
    }

    #[test]
    fn ramp_toggle_flips_selected_event_or_primes_next() {
        let events = [(0.0, 120.0, false), (4.0, 90.0, true)];
        // Selected STEP event flips to RAMP in place (beat/bpm kept).
        assert_eq!(
            ramp_toggle(&events, 0, true),
            RampToggle::FlipEvent {
                beat: 0.0,
                bpm: 120.0,
                ramp: true
            }
        );
        // Selected RAMP event flips to STEP.
        assert_eq!(
            ramp_toggle(&events, 1, false),
            RampToggle::FlipEvent {
                beat: 4.0,
                bpm: 90.0,
                ramp: false
            }
        );
        // No selection: only the new-event priming mode toggles.
        assert_eq!(ramp_toggle(&[], 0, true), RampToggle::PrimeNext(false));
        assert_eq!(ramp_toggle(&[], 0, false), RampToggle::PrimeNext(true));
        assert_eq!(ramp_toggle(&events, 9, true), RampToggle::PrimeNext(false));
    }

    #[test]
    fn stepped_signature_clamps_cycles_and_finds_row_events() {
        assert_eq!(stepped_signature(3, 4, SignatureStep::NumUp), (4, 4));
        assert_eq!(
            stepped_signature(1, 8, SignatureStep::NumDown),
            (1, 8),
            "numerator clamps at 1"
        );
        assert_eq!(
            stepped_signature(32, 8, SignatureStep::NumUp),
            (32, 8),
            "numerator clamps at 32"
        );
        assert_eq!(stepped_signature(6, 8, SignatureStep::DenCycle), (6, 16));
        assert_eq!(
            stepped_signature(6, 32, SignatureStep::DenCycle),
            (6, 1),
            "denominator cycle wraps 32 -> 1"
        );
        let events = [(0.0, 4, 4), (8.0, 3, 4), (16.0, 6, 8)];
        assert_eq!(signature_event_at(&events, 8.0), Some((3, 4)));
        assert_eq!(signature_event_at(&events, 9.0), None);
        // Strip highlight: the last event at or before the playhead.
        assert_eq!(active_signature_index(&events, 0.0), Some(0));
        assert_eq!(active_signature_index(&events, 12.0), Some(1));
        assert_eq!(active_signature_index(&events, 99.0), Some(2));
        assert_eq!(active_signature_index(&[], 0.0), None);
        assert_eq!(
            active_signature_index(&[(8.0, 3, 4)], 0.0),
            None,
            "no event at/before the playhead yet"
        );
    }

    #[test]
    fn selected_tempo_event_bpm_nudge_only_changes_that_event() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tempo_event(40.0, 120.0, false));
        assert!(core.set_tempo_event(44.0, 90.0, true));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let events_before = tempo_events_of(&core);
        let target = events_before
            .iter()
            .position(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-6)
            .expect("seeded 44-beat event must exist");
        app.tempo_event_selected.set(target as u32);
        let base_before = core.get_tempo();
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        assert!(
            harness.find_button("BPM+").is_some(),
            "BPM+ button must paint"
        );
        apply_tempo_step(
            &core,
            &harness.app().tempo_event_selected,
            &harness.app().tempo,
            1.0,
            &harness.app().status,
        );
        let events_after = tempo_events_of(&core);
        assert_eq!(events_after.len(), events_before.len());
        for (before, after) in events_before.iter().zip(events_after.iter()) {
            if (before.0 - 44.0).abs() < 1.0e-6 {
                assert_eq!(*after, (44.0, 91.0, true), "selected event nudged +1 BPM");
            } else {
                assert_eq!(after, before, "every other event untouched");
            }
        }
        assert_eq!(
            core.get_tempo(),
            base_before,
            "selected-event nudge must not move the base tempo"
        );
        assert_eq!(harness.app().status.get(), "TEMPO 91.0 BPM @ 44.00 BEATS");

        // BPM- walks the same selected event back down.
        assert!(
            harness.find_button("BPM-").is_some(),
            "BPM- button must repaint"
        );
        apply_tempo_step(
            &core,
            &harness.app().tempo_event_selected,
            &harness.app().tempo,
            -1.0,
            &harness.app().status,
        );
        let target_event = tempo_events_of(&core)
            .into_iter()
            .find(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-6)
            .expect("44-beat event still exists");
        assert_eq!(target_event, (44.0, 90.0, true));
        assert_eq!(core.get_tempo(), base_before);
    }

    #[test]
    fn ramp_toggle_flips_selected_event_in_place() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tempo_event(40.0, 120.0, false));
        assert!(core.set_tempo_event(44.0, 90.0, true));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let events_before = tempo_events_of(&core);
        let target = events_before
            .iter()
            .position(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-6)
            .expect("seeded 44-beat event must exist");
        let step_target = events_before
            .iter()
            .position(|(beat, _, _)| (*beat - 40.0).abs() < 1.0e-6)
            .expect("seeded 40-beat event must exist");
        // Start selected on the STEP event: the toggle must paint
        // STEP ON even though new-event priming defaults to RAMP, so
        // the label provably reflects the selected event.
        app.tempo_event_selected.set(step_target as u32);
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("STEP ON").is_some(),
            "ramp toggle must paint the selected STEP event's mode"
        );
        harness.app().tempo_event_selected.set(target as u32);
        apply_ramp_toggle(
            &core,
            &harness.app().tempo_event_selected,
            &harness.app().tempo_event_ramp,
            &harness.app().status,
        );
        let events_after = tempo_events_of(&core);
        assert_eq!(events_after.len(), events_before.len());
        for (before, after) in events_before.iter().zip(events_after.iter()) {
            if (before.0 - 44.0).abs() < 1.0e-6 {
                assert_eq!(
                    *after,
                    (44.0, 90.0, false),
                    "selected event flipped RAMP -> STEP, beat/bpm kept"
                );
            } else {
                assert_eq!(after, before, "every other event untouched");
            }
        }
        assert_eq!(
            harness.app().status.get(),
            "TEMPO 90.0 BPM @ 44.00 BEATS STEP"
        );

        // Pressing again flips it back to RAMP.
        apply_ramp_toggle(
            &core,
            &harness.app().tempo_event_selected,
            &harness.app().tempo_event_ramp,
            &harness.app().status,
        );
        let target_event = tempo_events_of(&core)
            .into_iter()
            .find(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-6)
            .expect("44-beat event still exists");
        assert_eq!(target_event, (44.0, 90.0, true));
        // Both presses flipped the selected event in place; the
        // new-event priming mode was never touched.
        assert!(harness.app().tempo_event_ramp.get());
    }

    #[test]
    fn signature_strip_rows_select_step_and_delete_at_their_beat() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_time_signature_event(8.0, 3, 4));
        assert!(core.set_time_signature_event(16.0, 6, 8));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        // All strip rows paint (select label + per-row steppers).
        for label in ["TS 6/8 @ 16.0", "NUM+@16.0", "DEN@8.0", "DEL@8.0"] {
            assert!(
                harness.find_button(label).is_some(),
                "signature strip control {label} must paint"
            );
        }
        // Selecting a strip row moves the playhead context to its beat.
        apply_signature_select(
            Some(&core),
            &harness.app().playhead_beats,
            &harness.app().status,
            16.0,
            6,
            8,
        );
        assert_eq!(harness.app().playhead_beats.get(), 16.0);

        // The row's own NUM+ acts at 16 exactly, leaving 8 untouched.
        apply_signature_step(&core, 16.0, SignatureStep::NumUp, &harness.app().status);
        let signatures = valid_time_signatures(&core.get_time_signature_events());
        assert_eq!(signature_event_at(&signatures, 16.0), Some((7, 8)));
        assert_eq!(signature_event_at(&signatures, 8.0), Some((3, 4)));

        // The other row's DEN cycles at 8; 16 is untouched by it.
        apply_signature_step(&core, 8.0, SignatureStep::DenCycle, &harness.app().status);
        let signatures = valid_time_signatures(&core.get_time_signature_events());
        assert_eq!(signature_event_at(&signatures, 8.0), Some((3, 8)));
        assert_eq!(signature_event_at(&signatures, 16.0), Some((7, 8)));

        // Row DEL removes only that row's event.
        remove_signature_at_beat(&core, 8.0, &harness.app().status);
        let signatures = valid_time_signatures(&core.get_time_signature_events());
        assert_eq!(signature_event_at(&signatures, 8.0), None);
        assert_eq!(signature_event_at(&signatures, 16.0), Some((7, 8)));
        assert_eq!(harness.app().status.get(), "TS EVENT REMOVED @ 8.0");
    }

    #[test]
    fn parse_tempo_detection_reads_success_and_refusals() {
        // Real success shape from detect_region_tempo_json(apply: false).
        let detected = parse_tempo_detection(
            "{\"ok\":true,\"operation\":\"detect_region_tempo\",\"track_id\":1,\
             \"region_id\":2,\"bpm\":126.0,\"confidence\":0.84,\"applied\":false}",
        );
        assert_eq!(detected, Ok((126.0, 0.84)));
        // Refusal surfaces the core error code.
        assert_eq!(
            parse_tempo_detection("{\"ok\":false,\"code\":\"tempo_not_detected\"}"),
            Err("tempo_not_detected".to_owned())
        );
        // Missing fields / malformed JSON are errors, never a panic.
        assert!(parse_tempo_detection("{\"ok\":true,\"bpm\":126.0}").is_err());
        assert!(parse_tempo_detection("{\"ok\":true,\"confidence\":0.84}").is_err());
        assert!(parse_tempo_detection("not json").is_err());
        assert!(parse_tempo_detection("{\"ok\":false}").is_err());
    }

    #[test]
    fn tempo_detect_without_clip_says_so_in_status() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let _core = app.core.clone().expect("headless core must exist");
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        app.selected_clip.set(None);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        let button = harness
            .find_button("DETECT")
            .expect("tempo detect button must paint");
        // Rendering/polling may reselect a clip; clear again so the
        // no-clip branch is the one exercised.
        harness.app().selected_clip.set(None);
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            harness.app().status.get(),
            "NO CLIP SELECTED FOR TEMPO DETECT"
        );
    }

    #[test]
    fn key_cyclers_update_project_scale() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        // Normalize to C major first (the starter project loads as A minor).
        assert!(core.set_tonal_scale(0, 0));
        let applied: serde_json::Value =
            serde_json::from_str(&core.set_project_scale_diagnostic_json(0, 0)).unwrap();
        assert_eq!(applied["ok"], true);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        let button = harness
            .find_button("ROOT: C")
            .expect("key root cycler must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(core.tonal_root(), 1, "root cycler must advance C to C#");
        assert!(harness.find_button("ROOT: C♯").is_some());
        // C# major contains C# (61) but not D natural (62, relative 1).
        assert!(core.is_note_in_tonal_scale(61));
        assert!(!core.is_note_in_tonal_scale(62));

        let button = harness
            .find_button("SCALE: Major")
            .expect("key scale cycler must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            core.tonal_scale_type(),
            1,
            "scale cycler must advance to Minor"
        );
        assert!(harness.find_button("SCALE: Minor").is_some());
        assert!(harness.app().status.get().contains("KEY C♯ Minor"));
        // Engine mirror accepts the same values (persistence reads the
        // Core copy, loading applies both).
        let applied: serde_json::Value =
            serde_json::from_str(&core.set_project_scale_diagnostic_json(1, 1)).unwrap();
        assert_eq!(applied["ok"], true);
    }

    #[test]
    fn key_signature_label_derives_from_the_cycler_state() {
        assert_eq!(key_signature_label(0, 0), "none");
        assert_eq!(key_signature_label(9, 1), "none");
        assert_eq!(key_signature_label(3, 0), "3b");
        assert_eq!(key_signature_label(0, 1), "3b");
        assert_eq!(key_signature_label(2, 0), "2#");
        assert_eq!(key_signature_label(1, 1), "4#");
    }

    #[test]
    fn tap_tempo_two_taps_reports_tapped_bpm() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let _core = app.core.clone().expect("headless core must exist");
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let tap = harness
            .find_button("TAP TEMPO")
            .expect("tap tempo button must paint");
        assert!(harness.click_button(tap).unwrap());
        assert_eq!(harness.app().status.get(), "TAP TEMPO: TAP AGAIN");
        // Tap-tempo rejects intervals outside 0.2..=3.0s, so space the
        // second tap like a human beat (~0.3s => ~200 BPM).
        std::thread::sleep(std::time::Duration::from_millis(300));
        // Second tap through the same handler the button delegates to:
        // after the first tap the signature strip repaints and the
        // harness centre-click resolves against a stale retained layout
        // (AmeUI #118; the F7 sibling tests use the same pattern).
        let app = harness.app();
        apply_tap_tempo(&app.tempo_taps, &app.core, &app.status);
        let status = harness.app().status.get();
        assert!(
            status.starts_with("TAP TEMPO: ") && status.ends_with(" BPM"),
            "two taps must report the tapped tempo: {status}"
        );
        assert!(!status.contains("FAILED"), "tap must succeed: {status}");
    }

    #[test]
    fn previews_tempo_card_key_cyclers() {
        let Ok(output) = std::env::var("HIRARI_KEY_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tonal_scale(9, 1));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("ROOT: A").is_some());
        assert!(harness.find_button("SCALE: Minor").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn previews_tempo_card_with_project_signature() {
        let Ok(output) = std::env::var("HIRARI_TEMPO_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_time_signature_event(0.0, 3, 4));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("NUM+").is_some(),
            "signature steppers must paint"
        );
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn previews_ruler_with_project_signature() {
        let Ok(output) = std::env::var("HIRARI_RULER_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_time_signature_event(0.0, 3, 4));
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }
}
