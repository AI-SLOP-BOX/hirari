//! View cards for the AmeUI shell.
use crate::ameui::*;

/// One built-in step-sequencer preset (batch 473): lane pitches
/// plus per-lane windows. Resolution/feel stay with the current
/// pattern (a preset describes the grid contents, not tempo).
pub(in crate::ameui) struct StepSeqPreset {
    pub name: &'static str,
    pub lane_pitches: [u8; 6],
    pub lane_steps: [u8; 6],
}

pub(in crate::ameui) const STEP_SEQ_PRESETS: &[StepSeqPreset] = &[
    StepSeqPreset {
        name: "default kit",
        lane_pitches: [36, 38, 42, 46, 40, 45],
        lane_steps: [128; 6],
    },
    StepSeqPreset {
        name: "breakbeat",
        lane_pitches: [36, 38, 42, 46, 39, 51],
        lane_steps: [16, 16, 128, 32, 32, 64],
    },
    StepSeqPreset {
        name: "one bar",
        lane_pitches: [36, 38, 42, 46, 40, 45],
        lane_steps: [16; 6],
    },
    StepSeqPreset {
        name: "melodic",
        lane_pitches: [48, 50, 52, 55, 57, 60],
        lane_steps: [128; 6],
    },
    StepSeqPreset {
        name: "sparse",
        lane_pitches: [36, 38, 42, 46, 40, 45],
        lane_steps: [8; 6],
    },
];

/// The preset a pattern currently matches exactly (pitches +
/// lane steps), if any (batch 473).
pub(in crate::ameui) fn step_seq_preset_match(
    pattern: &hirari_core_bridge::project::StepSequencerPatternContract,
) -> Option<usize> {
    STEP_SEQ_PRESETS.iter().position(|preset| {
        preset.lane_pitches == pattern.lane_pitches && preset.lane_steps == pattern.lane_steps
    })
}

/// Applies a preset to a pattern in place; returns whether the
/// pattern actually changed (batch 473).
pub(in crate::ameui) fn apply_step_seq_preset(
    pattern: &mut hirari_core_bridge::project::StepSequencerPatternContract,
    preset: &StepSeqPreset,
) -> bool {
    if pattern.lane_pitches == preset.lane_pitches && pattern.lane_steps == preset.lane_steps {
        return false;
    }
    pattern.lane_pitches = preset.lane_pitches;
    pattern.lane_steps = preset.lane_steps;
    true
}

/// Scale-generator table (batch 474): name + pitch-class set.
/// Index 0 in the cycler is OFF (no snapping); the button cycles
/// OFF -> each entry -> OFF.
pub(in crate::ameui) const STEP_SEQ_SCALES: &[(&str, &[u8])] = &[
    ("C MAJOR", &[0, 2, 4, 5, 7, 9, 11]),
    ("A HARM MINOR", &[9, 11, 0, 2, 4, 5, 8]),
    ("C PENTA", &[0, 2, 4, 7, 9]),
    ("C BLUES", &[0, 3, 5, 6, 7, 10]),
];

/// Snaps lane pitches to a scale (batch 474): each pitch moves
/// to the nearest scale tone (ties resolve DOWN, declared),
/// then collisions bump upward to the next scale tone (wrapping
/// downward only past the top of the range) so the pattern's
/// uniqueness invariant survives. Already-in-scale pitches are
/// unchanged. Pure so tests pin the musical outcomes directly.
pub(in crate::ameui) fn snap_lane_pitches_to_scale(pitches: &[u8; 6], scale_pcs: &[u8]) -> [u8; 6] {
    let in_scale = |pitch: u8| scale_pcs.contains(&(pitch % 12));
    let nearest = |pitch: u8| -> u8 {
        for distance in 0..=6u8 {
            let below = pitch.checked_sub(distance);
            if let Some(candidate) = below {
                if in_scale(candidate) {
                    return candidate;
                }
            }
            if let Some(candidate) = pitch.checked_add(distance) {
                if candidate <= 127 && in_scale(candidate) {
                    return candidate;
                }
            }
        }
        pitch
    };
    let mut out = [0u8; 6];
    for (slot, &pitch) in pitches.iter().enumerate() {
        let mut candidate = nearest(pitch);
        while out[..slot].contains(&candidate) {
            // Bump to the next FREE scale tone above; wrap
            // downward only when no free tone exists above.
            let above = (candidate + 1..=127)
                .find(|&value| in_scale(value) && !out[..slot].contains(&value));
            let below = (0..candidate)
                .rev()
                .find(|&value| in_scale(value) && !out[..slot].contains(&value));
            match above.or(below) {
                Some(value) => candidate = value,
                // No free scale tone exists (degenerate scale);
                // keep the collision rather than loop forever.
                None => break,
            }
        }
        out[slot] = candidate;
    }
    out
}

/// Bar boundaries inside one page (batch 475), as page-relative
/// cell indexes (1..page_len) where a new bar starts, so the
/// cell row can break visually at bars under the project's
/// actual meter map instead of only at page edges. A bar start
/// lands on the step grid when its beat converts to a near-
/// integer step (0.01-step tolerance, the card's alignment
/// convention); off-grid starts (triplet feels against binary
/// meters can still land integer — 4 beats / (1/6) = 24 — but a
/// genuinely unaligned start) simply mint no separator.
pub(in crate::ameui) fn step_bar_boundaries(
    measure_beats: &[f32],
    step_beats: f64,
    first_step: usize,
    page_len: usize,
) -> Vec<usize> {
    if !step_beats.is_finite() || step_beats <= 0.0 || page_len == 0 {
        return Vec::new();
    }
    let mut out: Vec<usize> = Vec::new();
    for &beat in measure_beats {
        let beat = f64::from(beat);
        if !beat.is_finite() || beat < 0.0 {
            continue;
        }
        let step_float = beat / step_beats;
        let step = step_float.round();
        if (step_float - step).abs() > 0.01 || step < 0.0 {
            continue;
        }
        let step = step as usize;
        if step > first_step {
            let relative = step - first_step;
            if relative < page_len && !out.contains(&relative) {
                out.push(relative);
            }
        }
    }
    out.sort_unstable();
    out
}

/// Next per-lane length in the card cycler (batch 472):
/// 4 -> 8 -> 16 -> 32 -> 64 -> 128 -> 4. Values outside the
/// table advance to the next table step above them (or wrap).
pub(in crate::ameui) fn next_lane_length(current: u8) -> u8 {
    const STEPS: [u8; 6] = [4, 8, 16, 32, 64, 128];
    STEPS
        .iter()
        .copied()
        .find(|step| *step > current)
        .unwrap_or(STEPS[0])
}

/// Retrogrades the step pattern (batch 464): every note on
/// `track_id` (region 0) whose pitch is a lane pitch and whose
/// onset sits on the step grid within its lane's window
/// (`lane_steps[lane]`, batch 472; the full 128 when unset)
/// moves to the mirrored step (`window - 1 - step`), keeping
/// its length and every other field. Off-lane, off-grid,
/// beyond-window and other-track notes pass through untouched.
/// Returns the new list plus the reversed count, or `None` when
/// nothing would change, so the caller can refuse without
/// minting an undo entry. Alignment mirrors the card's
/// active-cell detection (0.01-beat tolerance).
pub(in crate::ameui) fn reverse_step_pattern_notes(
    notes: &[PianoNote],
    track_id: u32,
    lane_pitches: &[u8; 6],
    lane_steps: &[u8; 6],
    step_beats: f64,
) -> Option<(Vec<PianoNote>, usize)> {
    if track_id == 0 || !step_beats.is_finite() || step_beats <= 0.0 {
        return None;
    }
    let mut out: Vec<PianoNote> = notes.to_vec();
    let mut changed = 0usize;
    for note in &mut out {
        if note.track_id != track_id || note.region_id != 0 {
            continue;
        }
        let Some(lane) = lane_pitches.iter().position(|pitch| *pitch == note.pitch) else {
            continue;
        };
        // An unset entry (0) mirrors across the full window, like
        // the absent field's serde default; valid stored entries
        // are already 1..=128, so the clamp only guards mirrors
        // built outside the engine's validation.
        let window = if lane_steps[lane] == 0 {
            128
        } else {
            usize::from(lane_steps[lane].clamp(1, 128))
        };
        let Ok(step) = usize::try_from(((note.start_beat / step_beats as f32).round()) as i64)
        else {
            continue;
        };
        if step >= window || (note.start_beat - step as f32 * step_beats as f32).abs() > 0.01 {
            continue;
        }
        note.start_beat = (window - 1 - step) as f32 * step_beats as f32;
        changed += 1;
    }
    if changed == 0 {
        None
    } else {
        Some((out, changed))
    }
}

impl HirariAmeApp {
    pub(crate) fn step_seq_card_view(&self) -> View {
        // STEP SEQ card (step sequencer): editing of the selected MIDI/
        // Instrument track's notes is the ground truth; the card stores
        // lane pitches, resolution and feel per track through the bridge's
        // step_sequencer_patterns_json API. Unscoped (region_id == 0)
        // patterns bind to the track itself.
        let step_seq_card = {
            let target = self.tracks.get().into_iter().find(|track| {
                track.id == self.piano_track.get()
                    && matches!(track.kind.as_str(), "Midi" | "MIDI" | "Instrument")
            });
            if let Some(target) = target {
                let track_id = target.id;
                let track_name = target.name.clone();
                let patterns = self.step_seq_patterns.get();
                let pattern = patterns
                    .iter()
                    .find(|pattern| pattern.track_id == track_id && pattern.region_id == 0)
                    .cloned()
                    .unwrap_or_else(
                        || hirari_core_bridge::project::StepSequencerPatternContract {
                            track_id,
                            region_id: 0,
                            lane_pitches: [36, 38, 42, 46, 40, 45],
                            resolution: 16,
                            feel: 0,
                            lane_steps: [128; 6],
                        },
                    );
                let step_beats = {
                    let mult = match pattern.feel {
                        1 => 2.0 / 3.0,
                        2 => 1.5,
                        _ => 1.0,
                    };
                    4.0 / f64::from(pattern.resolution) * mult
                };
                let lane_pitches = pattern.lane_pitches;
                let lane_steps = pattern.lane_steps;
                let resolution = pattern.resolution;
                let feel = pattern.feel;
                let page = self.step_page.get().clamp(1, 8);
                let first_step = ((page - 1) * 16) as usize;
                // Batch 475: bar-boundary separators for this page
                // from the project's meter map (measure starts).
                let bar_boundaries = {
                    let beats: Vec<f32> = self
                        .measure_starts
                        .get()
                        .iter()
                        .map(|measure| measure.beat)
                        .collect();
                    step_bar_boundaries(&beats, step_beats, first_step, 16)
                };
                let mut active = std::collections::HashSet::<(u8, usize)>::new();
                for note in self.piano_notes.get().iter() {
                    if note.track_id != track_id || note.region_id != 0 {
                        continue;
                    }
                    let Ok(step) =
                        usize::try_from(((note.start_beat / step_beats as f32).round()) as i64)
                    else {
                        continue;
                    };
                    if (note.start_beat - step as f32 * step_beats as f32).abs() > 0.01 {
                        continue;
                    }
                    if step >= first_step && step < first_step + 16 {
                        active.insert((note.pitch, step - first_step));
                    }
                }
                // Resolution cycler 4/8/16/32/64.
                let res_state = self.step_seq_patterns.clone();
                let res_core = self.core.clone();
                let res_feedback = self.transport_feedback.clone();
                let resolution_button = ButtonView::new(format!("1/{resolution}"))
                    .action_id("step_seq.resolution_cycle")
                    .primary()
                    .on_press(move |_| {
                        const SET: [u8; 5] = [4, 8, 16, 32, 64];
                        let current = res_state
                            .get()
                            .iter()
                            .find(|p| p.track_id == track_id && p.region_id == 0)
                            .map(|p| p.resolution)
                            .unwrap_or(16);
                        let next = SET
                            .iter()
                            .find(|res| **res > current)
                            .copied()
                            .unwrap_or(SET[0]);
                        let mut patterns = res_state.get();
                        match patterns
                            .iter()
                            .position(|p| p.track_id == track_id && p.region_id == 0)
                        {
                            Some(index) => patterns[index].resolution = next,
                            None => patterns.push(
                                hirari_core_bridge::project::StepSequencerPatternContract {
                                    track_id,
                                    region_id: 0,
                                    lane_pitches: [36, 38, 42, 46, 40, 45],
                                    resolution: next,
                                    feel: 0,
                                    lane_steps: [128; 6],
                                },
                            ),
                        }
                        if let Some(core) = &res_core {
                            let report = res_feedback.clone();
                            if engine_checked(
                                core.set_step_sequencer_patterns_json(
                                    &serde_json::to_string(&patterns).unwrap_or_default(),
                                ),
                                "Set step sequencer resolution",
                                move |msg| report.set(Some(msg)),
                            ) {
                                res_state.set(patterns);
                            }
                        }
                    });
                // Feel cycler straight/triplet/dotted.
                let feel_state = self.step_seq_patterns.clone();
                let feel_core = self.core.clone();
                let feel_feedback = self.transport_feedback.clone();
                let feel_label = match feel {
                    1 => "FEEL TRIPLET",
                    2 => "FEEL DOTTED",
                    _ => "FEEL STRAIGHT",
                };
                let feel_button = ButtonView::new(feel_label)
                    .action_id("step_seq.feel_cycle")
                    .secondary()
                    .on_press(move |_| {
                        let next = (feel + 1) % 3;
                        let mut patterns = feel_state.get();
                        match patterns
                            .iter()
                            .position(|p| p.track_id == track_id && p.region_id == 0)
                        {
                            Some(index) => patterns[index].feel = next,
                            None => patterns.push(
                                hirari_core_bridge::project::StepSequencerPatternContract {
                                    track_id,
                                    region_id: 0,
                                    lane_pitches: [36, 38, 42, 46, 40, 45],
                                    resolution: 16,
                                    feel: next,
                                    lane_steps: [128; 6],
                                },
                            ),
                        }
                        if let Some(core) = &feel_core {
                            let report = feel_feedback.clone();
                            if engine_checked(
                                core.set_step_sequencer_patterns_json(
                                    &serde_json::to_string(&patterns).unwrap_or_default(),
                                ),
                                "Set step sequencer feel",
                                move |msg| report.set(Some(msg)),
                            ) {
                                feel_state.set(patterns);
                            }
                        }
                    });
                // Retrograde (batch 464): mirror every on-grid lane
                // note within the first 128 steps (one undo entry
                // through the shared whole-list replace).
                let reverse_core = self.core.clone();
                let reverse_notes = self.piano_notes.clone();
                let reverse_feedback = self.transport_feedback.clone();
                let reverse_status = self.status.clone();
                let reverse_button = ButtonView::new("REVERSE")
                    .action_id("step_seq.reverse_pattern")
                    .secondary()
                    .tooltip("Mirror the pattern's lane notes within the first 128 steps (one undo entry)")
                    .on_press(move |_| {
                        let Some(core) = &reverse_core else { return };
                        let notes = reverse_notes.get();
                        let Some((reversed, count)) =
                            reverse_step_pattern_notes(
                                &notes,
                                track_id,
                                &lane_pitches,
                                &lane_steps,
                                step_beats,
                            )
                        else {
                            reverse_feedback.set(Some(
                                "No lane notes on the step grid to reverse".to_owned(),
                            ));
                            return;
                        };
                        let applied = replace_notes(core, &reverse_notes, reversed, Some(&reverse_feedback));
                        if applied {
                            reverse_status.set(format!("STEP SEQ REVERSED: {count} NOTES"));
                        }
                    });
                // Preset cycler (batch 473): applies the next
                // built-in preset (pitches + lane windows) to the
                // pattern through the checked commit; an unmatched
                // pattern reads CUSTOM and starts at the first.
                let preset_state = self.step_seq_patterns.clone();
                let preset_core = self.core.clone();
                let preset_feedback = self.transport_feedback.clone();
                let preset_status = self.status.clone();
                let current_preset_name = patterns
                    .iter()
                    .find(|p| p.track_id == track_id && p.region_id == 0)
                    .and_then(step_seq_preset_match)
                    .map(|index| STEP_SEQ_PRESETS[index].name)
                    .unwrap_or("custom");
                let preset_button =
                    ButtonView::new(format!("PRESET {}", current_preset_name.to_uppercase()))
                        .action_id("step_seq.preset_cycle")
                        .secondary()
                        .tooltip("Apply the next step-sequencer preset (lane pitches + lengths)")
                        .on_press(move |_| {
                            let mut patterns = preset_state.get();
                            // Materialize the card's fallback default first
                            // so an unstored pattern advances from the
                            // preset it displays (the default kit).
                            let existing = match patterns
                                .iter()
                                .position(|p| p.track_id == track_id && p.region_id == 0)
                            {
                                Some(index) => index,
                                None => {
                                    patterns.push(
                                        hirari_core_bridge::project::StepSequencerPatternContract {
                                            track_id,
                                            region_id: 0,
                                            lane_pitches: STEP_SEQ_PRESETS[0].lane_pitches,
                                            resolution: 16,
                                            feel: 0,
                                            lane_steps: STEP_SEQ_PRESETS[0].lane_steps,
                                        },
                                    );
                                    patterns.len() - 1
                                }
                            };
                            let index = match step_seq_preset_match(&patterns[existing]) {
                                Some(current) => (current + 1) % STEP_SEQ_PRESETS.len(),
                                None => 0,
                            };
                            apply_step_seq_preset(
                                &mut patterns[existing],
                                &STEP_SEQ_PRESETS[index],
                            );
                            let name = STEP_SEQ_PRESETS[index].name;
                            if let Some(core) = &preset_core {
                                let report = preset_feedback.clone();
                                if engine_checked(
                                    core.set_step_sequencer_patterns_json(
                                        &serde_json::to_string(&patterns).unwrap_or_default(),
                                    ),
                                    "Set step sequencer preset",
                                    move |msg| report.set(Some(msg)),
                                ) {
                                    preset_state.set(patterns);
                                    preset_status
                                        .set(format!("STEP SEQ PRESET {}", name.to_uppercase()));
                                }
                            }
                        });
                // Scale generator (batch 474): cycles OFF -> each
                // scale; choosing a scale snaps the lane pitches
                // into it through the checked commit (OFF only
                // changes the selector + status).
                let scale_state = self.step_seq_scale.clone();
                let scale_patterns_state = self.step_seq_patterns.clone();
                let scale_core = self.core.clone();
                let scale_feedback = self.transport_feedback.clone();
                let scale_status = self.status.clone();
                let scale_index = self.step_seq_scale.get() as usize;
                let scale_label = match STEP_SEQ_SCALES.get(scale_index.wrapping_sub(1)) {
                    _ if scale_index == 0 => "SCALE OFF".to_owned(),
                    Some((name, _)) => format!("SCALE {name}"),
                    None => "SCALE OFF".to_owned(),
                };
                let scale_button = ButtonView::new(scale_label)
                    .action_id("step_seq.scale_cycle")
                    .secondary()
                    .tooltip("Snap lane pitches to a scale (cycles OFF/C major/A harmonic minor/C pentatonic/C blues)")
                    .on_press(move |_| {
                        let next = (scale_state.get() as usize + 1)
                            % (STEP_SEQ_SCALES.len() + 1);
                        if next == 0 {
                            scale_state.set(0);
                            scale_status.set("STEP SEQ SCALE OFF".to_owned());
                            return;
                        }
                        let (name, pcs) = STEP_SEQ_SCALES[next - 1];
                        let mut patterns = scale_patterns_state.get();
                        let existing = match patterns
                            .iter()
                            .position(|p| p.track_id == track_id && p.region_id == 0)
                        {
                            Some(index) => index,
                            None => {
                                patterns.push(
                                    hirari_core_bridge::project::StepSequencerPatternContract {
                                        track_id,
                                        region_id: 0,
                                        lane_pitches: [36, 38, 42, 46, 40, 45],
                                        resolution: 16,
                                        feel: 0,
                                        lane_steps: [128; 6],
                                    },
                                );
                                patterns.len() - 1
                            }
                        };
                        patterns[existing].lane_pitches =
                            snap_lane_pitches_to_scale(&patterns[existing].lane_pitches, pcs);
                        if let Some(core) = &scale_core {
                            let report = scale_feedback.clone();
                            if engine_checked(
                                core.set_step_sequencer_patterns_json(
                                    &serde_json::to_string(&patterns).unwrap_or_default(),
                                ),
                                "Set step sequencer scale",
                                move |msg| report.set(Some(msg)),
                            ) {
                                scale_patterns_state.set(patterns);
                                scale_state.set(next as u32);
                                scale_status.set(format!("STEP SEQ SCALE {name}"));
                            }
                        }
                    });
                // Page cycler.
                let page_back_state = self.step_page.clone();
                let page_back = ButtonView::new("‹")
                    .action_id("step_seq.page_back")
                    .secondary()
                    .on_press(move |_| {
                        page_back_state.set(page_back_state.get().saturating_sub(1).max(1));
                    });
                let page_fwd_state = self.step_page.clone();
                let page_forward = ButtonView::new("›")
                    .action_id("step_seq.page_forward")
                    .secondary()
                    .on_press(move |_| {
                        page_fwd_state.set((page_fwd_state.get() + 1).min(8));
                    });
                // Lane rows with 16 toggle cells each.
                let velocity = self.step_velocity.get() as u8;
                let probability = self.step_probability.get() as u8;
                let gate = self.step_gate.get();
                let mut lane_rows: Vec<View> = Vec::with_capacity(6);
                for lane in 0..6usize {
                    let pitch = lane_pitches[lane];
                    let lane_pitch_state = self.step_seq_patterns.clone();
                    let lane_pitch_core = self.core.clone();
                    let lane_pitch_feedback = self.transport_feedback.clone();
                    let lane_minus = ButtonView::new("−")
                        .action_id(format!("step_seq.lane_minus.{lane}"))
                        .secondary()
                        .on_press(move |_| {
                            let mut patterns = lane_pitch_state.get();
                            match patterns
                                .iter()
                                .position(|p| p.track_id == track_id && p.region_id == 0)
                            {
                                Some(index) => {
                                    if patterns[index].lane_pitches[lane] > 0
                                        && !patterns[index]
                                            .lane_pitches
                                            .contains(&(patterns[index].lane_pitches[lane] - 1))
                                    {
                                        patterns[index].lane_pitches[lane] -= 1;
                                    }
                                }
                                None => {
                                    let mut contract =
                                        hirari_core_bridge::project::StepSequencerPatternContract {
                                            track_id,
                                            region_id: 0,
                                            lane_pitches: [36, 38, 42, 46, 40, 45],
                                            resolution: 16,
                                            feel: 0,
                                            lane_steps: [128; 6],
                                        };
                                    if contract.lane_pitches[lane] > 0
                                        && !contract
                                            .lane_pitches
                                            .contains(&(contract.lane_pitches[lane] - 1))
                                    {
                                        contract.lane_pitches[lane] -= 1;
                                    }
                                    patterns.push(contract);
                                }
                            }
                            if let Some(core) = &lane_pitch_core {
                                let report = lane_pitch_feedback.clone();
                                if engine_checked(
                                    core.set_step_sequencer_patterns_json(
                                        &serde_json::to_string(&patterns).unwrap_or_default(),
                                    ),
                                    "Set step sequencer lane pitch",
                                    move |msg| report.set(Some(msg)),
                                ) {
                                    lane_pitch_state.set(patterns);
                                }
                            }
                        });
                    let lane_pitch_state = self.step_seq_patterns.clone();
                    let lane_pitch_core = self.core.clone();
                    let lane_pitch_feedback = self.transport_feedback.clone();
                    let lane_plus = ButtonView::new("+")
                        .action_id(format!("step_seq.lane_plus.{lane}"))
                        .secondary()
                        .on_press(move |_| {
                            let mut patterns = lane_pitch_state.get();
                            match patterns
                                .iter()
                                .position(|p| p.track_id == track_id && p.region_id == 0)
                            {
                                Some(index) => {
                                    if patterns[index].lane_pitches[lane] < 127
                                        && !patterns[index]
                                            .lane_pitches
                                            .contains(&(patterns[index].lane_pitches[lane] + 1))
                                    {
                                        patterns[index].lane_pitches[lane] += 1;
                                    }
                                }
                                None => {
                                    let mut contract =
                                        hirari_core_bridge::project::StepSequencerPatternContract {
                                            track_id,
                                            region_id: 0,
                                            lane_pitches: [36, 38, 42, 46, 40, 45],
                                            resolution: 16,
                                            feel: 0,
                                            lane_steps: [128; 6],
                                        };
                                    if contract.lane_pitches[lane] < 127
                                        && !contract
                                            .lane_pitches
                                            .contains(&(contract.lane_pitches[lane] + 1))
                                    {
                                        contract.lane_pitches[lane] += 1;
                                    }
                                    patterns.push(contract);
                                }
                            }
                            if let Some(core) = &lane_pitch_core {
                                let report = lane_pitch_feedback.clone();
                                if engine_checked(
                                    core.set_step_sequencer_patterns_json(
                                        &serde_json::to_string(&patterns).unwrap_or_default(),
                                    ),
                                    "Set step sequencer lane pitch",
                                    move |msg| report.set(Some(msg)),
                                ) {
                                    lane_pitch_state.set(patterns);
                                }
                            }
                        });
                    // Per-lane length cycler (batch 472): steps at
                    // or beyond the lane length cannot gain new
                    // notes (removal still works) and REVERSE
                    // mirrors within the lane window.
                    let lane_len_state = self.step_seq_patterns.clone();
                    let lane_len_core = self.core.clone();
                    let lane_len_feedback = self.transport_feedback.clone();
                    let lane_len = lane_steps[lane];
                    let lane_len_button = ButtonView::new(format!("LEN{lane_len}"))
                        .action_id(format!("step_seq.lane_len.{lane}"))
                        .secondary()
                        .tooltip("Cycle this lane's step length (4/8/16/32/64/128)")
                        .on_press(move |_| {
                            let mut patterns = lane_len_state.get();
                            match patterns
                                .iter_mut()
                                .find(|p| p.track_id == track_id && p.region_id == 0)
                            {
                                Some(pattern) => {
                                    pattern.lane_steps[lane] =
                                        next_lane_length(pattern.lane_steps[lane]);
                                }
                                None => patterns.push(
                                    hirari_core_bridge::project::StepSequencerPatternContract {
                                        track_id,
                                        region_id: 0,
                                        lane_pitches: [36, 38, 42, 46, 40, 45],
                                        resolution: 16,
                                        feel: 0,
                                        lane_steps: [128; 6],
                                    },
                                ),
                            }
                            if let Some(core) = &lane_len_core {
                                let report = lane_len_feedback.clone();
                                if engine_checked(
                                    core.set_step_sequencer_patterns_json(
                                        &serde_json::to_string(&patterns).unwrap_or_default(),
                                    ),
                                    "Set step sequencer lane length",
                                    move |msg| report.set(Some(msg)),
                                ) {
                                    lane_len_state.set(patterns);
                                }
                            }
                        });
                    let mut cells: Vec<View> = Vec::with_capacity(16);
                    for step in 0..16usize {
                        let is_active = active.contains(&(pitch, step));
                        let cell_core = self.core.clone();
                        let cell_notes = self.piano_notes.clone();
                        let cell_track_id = track_id;
                        let cell_pitch = pitch;
                        let cell_first = first_step;
                        let ship_step_beats = step_beats;
                        let velocity = velocity;
                        let probability = probability;
                        let gate = gate;
                        let cell_lane_len = lane_len as usize;
                        let cell_button = ButtonView::new(if is_active { "×" } else { "·" })
                            .action_id(format!("step_seq.cell.{lane}.{step}"))
                            .secondary()
                            .on_press(move |_| {
                                let step_abs = cell_first + step;
                                let start_beat = step_abs as f32 * ship_step_beats as f32;
                                let length_beats =
                                    (ship_step_beats as f32 * (gate / 100.0)).max(0.015625);
                                let mut notes: Vec<PianoNote> = cell_notes.get();
                                let mut changed = false;
                                if let Some(index) = notes.iter().position(|note| {
                                    note.track_id == cell_track_id
                                        && note.region_id == 0
                                        && note.pitch == cell_pitch
                                        && (note.start_beat - start_beat).abs() < 0.01
                                }) {
                                    notes.remove(index);
                                    changed = true;
                                } else if step_abs < cell_lane_len {
                                    notes.push(PianoNote {
                                        track_id: cell_track_id,
                                        region_id: 0,
                                        pitch: cell_pitch,
                                        midi_channel: 0,
                                        articulation: 0,
                                        velocity: velocity.clamp(1, 127),
                                        start_beat,
                                        length_beats,
                                        lyric: String::new(),
                                        phoneme: String::new(),
                                        pitch_curve_cents: Vec::new(),
                                        vibrato_depth_cents: 0,
                                        vibrato_rate_millihz: 5_000,
                                        portamento_samples: 0,
                                        probability,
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
                                    });
                                    changed = true;
                                }
                                if changed {
                                    if let Some(core) = &cell_core {
                                        replace_notes(core, &cell_notes, notes, None);
                                    }
                                }
                            });
                        if bar_boundaries.contains(&step) {
                            cells.push(View::Spacer.frame(Some(3), None));
                        }
                        cells.push(cell_button.into());
                    }
                    let mut lane_row = vec![
                        View::Caption(format!("LANE {} · MIDI {pitch}", lane + 1)),
                        lane_minus.into(),
                        lane_plus.into(),
                        lane_len_button.into(),
                    ];
                    lane_row.extend(cells);
                    lane_rows.push(View::HStack(lane_row));
                }
                // Gate/Velocity/Probability sliders for new notes.
                let gate_state = self.step_gate.clone();
                let gate_slider = SliderView::new(self.step_gate.get(), 5.0, 400.0)
                    .action_id("step_seq.gate")
                    .on_change(move |v| gate_state.set(v.clamp(5.0, 400.0)));
                let velocity_state = self.step_velocity.clone();
                let velocity_slider = SliderView::new(self.step_velocity.get(), 1.0, 127.0)
                    .action_id("step_seq.velocity")
                    .on_change(move |v| velocity_state.set(v.clamp(1.0, 127.0)));
                let prob_state = self.step_probability.clone();
                let prob_slider = SliderView::new(self.step_probability.get(), 0.0, 100.0)
                    .action_id("step_seq.probability")
                    .on_change(move |v| prob_state.set(v.clamp(0.0, 100.0)));
                let velocity_pct = format!("{}", self.step_velocity.get() as u8);
                let probability_pct = format!("{}%", self.step_probability.get() as u8);
                let gate_pct = format!("{}%", self.step_gate.get() as u8);
                let mut rows: Vec<View> = Vec::with_capacity(lane_rows.len() + 5);
                rows.push(View::HStack(vec![
                    icon("midi"),
                    View::Text(format!("STEP SEQ · {track_name}")),
                    resolution_button.into(),
                    feel_button.into(),
                    reverse_button.into(),
                    preset_button.into(),
                    scale_button.into(),
                    page_back.into(),
                    View::Caption(format!("PAGE {page}/8")),
                    page_forward.into(),
                ]));
                rows.extend(lane_rows);
                rows.push(View::HStack(vec![
                    icon("drum"),
                    icon("velocity"),
                    View::Caption("GATE".to_owned()),
                    gate_slider.into(),
                    View::Caption(gate_pct),
                    View::Caption("VELOCITY".to_owned()),
                    velocity_slider.into(),
                    View::Caption(velocity_pct),
                    View::Caption("PROB".to_owned()),
                    prob_slider.into(),
                    View::Caption(probability_pct),
                ]));
                rows.push(View::Caption("Tap a step to toggle its note".to_owned()));
                View::Card(vec![View::VStack(rows)])
            } else {
                View::Card(vec![
                    View::HStack(vec![icon("drum"), View::Text("STEP SEQ".to_owned())]),
                    View::Caption(
                        "Select a MIDI or Instrument track in the track list to edit its step pattern."
                            .to_owned(),
                    ),
                ])
            }
        };

        step_seq_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step_note(track_id: u32, pitch: u8, start_beat: f32) -> PianoNote {
        PianoNote {
            track_id,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 90,
            start_beat,
            length_beats: 0.2,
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
        }
    }

    #[test]
    fn reverse_step_pattern_mirrors_only_on_grid_lane_notes() {
        // 1/16 straight: step = 0.25 beats; lane pitches are the
        // card defaults. Index 0 -> step 0, index 1 -> step 5,
        // index 2 -> step 127 (all lane notes on grid).
        let lanes = [36u8, 38, 42, 46, 40, 45];
        let notes = vec![
            step_note(1, 36, 0.0),
            step_note(1, 38, 5.0 * 0.25),
            step_note(1, 36, 127.0 * 0.25),
            step_note(1, 36, 0.13),         // off-grid: untouched
            step_note(1, 60, 0.0),          // non-lane pitch
            step_note(1, 40, 128.0 * 0.25), // past the 128 window
            step_note(2, 36, 0.0),          // other track
        ];
        let full = [128u8; 6];
        let (reversed, count) = reverse_step_pattern_notes(&notes, 1, &lanes, &full, 0.25)
            .expect("three notes reverse");
        assert_eq!(count, 3);
        assert_eq!(reversed[0].start_beat, 127.0 * 0.25);
        assert_eq!(reversed[1].start_beat, 122.0 * 0.25);
        assert_eq!(reversed[2].start_beat, 0.0);
        for index in 3..notes.len() {
            assert_eq!(reversed[index], notes[index], "index {index} untouched");
        }
        // Batch 472 per-lane windows: lane 0 (pitch 36) length 16
        // mirrors steps 0<->15 and leaves step 127 beyond its
        // window untouched; lane 1 (pitch 38) keeps the full
        // window. Lane-length cycler table pinned too.
        assert_eq!(next_lane_length(4), 8);
        assert_eq!(next_lane_length(16), 32);
        assert_eq!(next_lane_length(128), 4);
        assert_eq!(next_lane_length(0), 4);
        assert_eq!(next_lane_length(5), 8);
        let mut windowed = [128u8; 6];
        windowed[0] = 16;
        let (reversed, count) = reverse_step_pattern_notes(&notes, 1, &lanes, &windowed, 0.25)
            .expect("windowed reverse");
        assert_eq!(count, 2);
        assert_eq!(reversed[0].start_beat, 15.0 * 0.25);
        assert_eq!(reversed[1].start_beat, 122.0 * 0.25);
        assert_eq!(reversed[2], notes[2], "beyond lane window untouched");
        // Unset lane entries (0) mirror across the full 128-step
        // window, exactly like an explicit full entry.
        let unset = [0u8; 6];
        let (reversed, count) = reverse_step_pattern_notes(&notes, 1, &lanes, &unset, 0.25)
            .expect("unset lanes reverse");
        assert_eq!(count, 3);
        assert_eq!(reversed[0].start_beat, 127.0 * 0.25);
        assert_eq!(reversed[1].start_beat, 122.0 * 0.25);
        assert_eq!(reversed[2].start_beat, 0.0);
        // Nothing to reverse refuses: empty list, track 0, bad grid.
        assert_eq!(
            reverse_step_pattern_notes(&[], 1, &lanes, &full, 0.25),
            None
        );
        assert_eq!(
            reverse_step_pattern_notes(&notes, 0, &lanes, &full, 0.25),
            None
        );
        assert_eq!(
            reverse_step_pattern_notes(&notes, 1, &lanes, &full, 0.0),
            None
        );
        assert_eq!(
            reverse_step_pattern_notes(&[step_note(1, 60, 0.0)], 1, &lanes, &full, 0.25),
            None
        );
    }

    #[test]
    fn step_seq_preset_match_and_apply() {
        let mut pattern = hirari_core_bridge::project::StepSequencerPatternContract {
            track_id: 1,
            region_id: 0,
            lane_pitches: [36, 38, 42, 46, 40, 45],
            resolution: 32,
            feel: 2,
            lane_steps: [128; 6],
        };
        assert_eq!(
            step_seq_preset_match(&pattern),
            Some(0),
            "defaults match preset 0"
        );
        // Applying the matched preset changes nothing; resolution
        // and feel always survive a preset apply.
        assert!(!apply_step_seq_preset(&mut pattern, &STEP_SEQ_PRESETS[0]));
        assert!(apply_step_seq_preset(&mut pattern, &STEP_SEQ_PRESETS[1]));
        assert_eq!(pattern.lane_pitches, [36, 38, 42, 46, 39, 51]);
        assert_eq!(pattern.lane_steps, [16, 16, 128, 32, 32, 64]);
        assert_eq!((pattern.resolution, pattern.feel), (32, 2));
        assert_eq!(step_seq_preset_match(&pattern), Some(1));
        pattern.lane_pitches[0] = 35;
        assert_eq!(
            step_seq_preset_match(&pattern),
            None,
            "customized is custom"
        );
    }

    #[test]
    fn preset_button_applies_next_preset_and_commits() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_id = core.add_midi_track();
                assert_ne!(track_id, 0);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_step_seq.set(true);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.piano_track.set(track_id);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                harness.refresh().unwrap();
                let preset = harness
                    .find_button_by_action("step_seq.preset_cycle")
                    .expect("preset button must paint");
                assert!(harness.click_button(preset).unwrap());
                assert_eq!(harness.app().status.get(), "STEP SEQ PRESET BREAKBEAT");
                let stored: Vec<hirari_core_bridge::project::StepSequencerPatternContract> =
                    serde_json::from_str(&core.step_sequencer_patterns_json()).unwrap();
                assert_eq!(stored.len(), 1);
                assert_eq!(stored[0].lane_pitches, [36, 38, 42, 46, 39, 51]);
                assert_eq!(stored[0].lane_steps, [16, 16, 128, 32, 32, 64]);
                assert_eq!(
                    harness.app().step_seq_patterns.get()[0].lane_steps,
                    [16, 16, 128, 32, 32, 64],
                    "mirror moves only after the checked commit"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn snap_lane_pitches_picks_nearest_with_collision_bump() {
        let defaults = [36u8, 38, 42, 46, 40, 45];
        // C major: 42 (F#) ties F/G -> down to 41; 46 (A#) ties
        // A/B -> down to 45, colliding with lane 6's 45 which
        // then bumps up to 47.
        assert_eq!(
            snap_lane_pitches_to_scale(&defaults, STEP_SEQ_SCALES[0].1),
            [36, 38, 41, 45, 40, 47]
        );
        // C pentatonic: 42 -> 43 (G nearer than E), 46 -> 45,
        // lane 6's 45 then bumps to 48.
        assert_eq!(
            snap_lane_pitches_to_scale(&defaults, STEP_SEQ_SCALES[2].1),
            [36, 38, 43, 45, 40, 48]
        );
        // Already in scale: identity.
        let diatonic = [36u8, 38, 41, 43, 45, 47];
        assert_eq!(
            snap_lane_pitches_to_scale(&diatonic, STEP_SEQ_SCALES[0].1),
            diatonic
        );
        // Top-of-range collision wraps downward: two lanes near
        // 127 in C major (127=G?, 127 pc7 in scale; use 126/127:
        // 126 pc6 -> nearest 127 (G? pc7) dist1 vs 125 pc5 dist1
        // tie -> down 125; craft explicit: pitches [127,127]-style
        // inputs are invalid patterns, so just pin range safety:
        // every output stays <= 127 and unique.
        let high =
            snap_lane_pitches_to_scale(&[120, 122, 124, 125, 126, 127], STEP_SEQ_SCALES[0].1);
        let mut deduped = high.to_vec();
        deduped.sort();
        deduped.dedup();
        assert_eq!(deduped.len(), 6, "snapped lanes stay unique: {high:?}");
        assert!(high.iter().all(|pitch| *pitch <= 127));
    }

    #[test]
    fn scale_button_snaps_pitches_through_checked_commit() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_id = core.add_midi_track();
                assert_ne!(track_id, 0);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_step_seq.set(true);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.piano_track.set(track_id);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                harness.refresh().unwrap();
                let scale = harness
                    .find_button_by_action("step_seq.scale_cycle")
                    .expect("scale button must paint");
                assert!(harness.click_button(scale).unwrap());
                assert_eq!(harness.app().status.get(), "STEP SEQ SCALE C MAJOR");
                let stored: Vec<hirari_core_bridge::project::StepSequencerPatternContract> =
                    serde_json::from_str(&core.step_sequencer_patterns_json()).unwrap();
                assert_eq!(stored.len(), 1);
                assert_eq!(stored[0].lane_pitches, [36, 38, 41, 45, 40, 47]);
                assert_eq!(harness.app().step_seq_scale.get(), 1);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn step_bar_boundaries_follow_the_meter_map() {
        // 4/4 at 1/16 straight (0.25 beats/step): bars land every
        // 16 steps, exactly on page edges — no mid-page breaks.
        let bars4 = [0.0f32, 4.0, 8.0, 12.0];
        assert_eq!(
            step_bar_boundaries(&bars4, 0.25, 0, 16),
            Vec::<usize>::new()
        );
        assert_eq!(
            step_bar_boundaries(&bars4, 0.25, 16, 16),
            Vec::<usize>::new()
        );
        // 3/4: bars every 12 steps; page 2 (steps 16..32) breaks
        // at absolute step 24 -> relative 8.
        let bars3 = [0.0f32, 3.0, 6.0, 9.0, 12.0];
        assert_eq!(step_bar_boundaries(&bars3, 0.25, 0, 16), vec![12]);
        assert_eq!(step_bar_boundaries(&bars3, 0.25, 16, 16), vec![8]);
        // Triplet feel at 4/4: step = 0.25 * 2/3 beats; bars land
        // on step 24 — page 2 breaks at relative 8.
        assert_eq!(
            step_bar_boundaries(&bars4, 0.25 * 2.0 / 3.0, 16, 16),
            vec![8]
        );
        // Degenerate guards: bad step grid, empty page.
        assert_eq!(step_bar_boundaries(&bars4, 0.0, 0, 16), Vec::<usize>::new());
        assert_eq!(
            step_bar_boundaries(&bars4, f64::NAN, 0, 16),
            Vec::<usize>::new()
        );
        assert_eq!(step_bar_boundaries(&bars4, 0.25, 0, 0), Vec::<usize>::new());
        assert_eq!(step_bar_boundaries(&[], 0.25, 0, 16), Vec::<usize>::new());
    }

    #[test]
    fn refused_pattern_commit_leaves_mirror_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_id = core.add_midi_track();
                assert_ne!(track_id, 0);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_step_seq.set(true);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.piano_track.set(track_id);
                // Duplicate lane pitches: the core's uniqueness validation
                // refuses any payload carrying them, which forces the
                // checked commit down its failure path.
                let rejected = hirari_core_bridge::project::StepSequencerPatternContract {
                    track_id,
                    region_id: 0,
                    lane_pitches: [36, 36, 42, 46, 40, 45],
                    resolution: 16,
                    feel: 0,
                    lane_steps: [128; 6],
                };
                app.step_seq_patterns.set(vec![rejected.clone()]);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let mut probe = rejected.clone();
                probe.resolution = 32;
                assert!(
                    !core.set_step_sequencer_patterns_json(&serde_json::to_string(&probe).unwrap()),
                    "probe: duplicate lane pitches must refuse"
                );
                harness.app().transport_feedback.set(None);
                let cycle = harness
                    .find_button("1/16")
                    .expect("resolution cycler must paint");
                assert!(harness.click_button(cycle).unwrap());
                let patterns = harness.app().step_seq_patterns.get();
                assert_eq!(patterns.len(), 1);
                assert_eq!(
                    patterns[0].resolution, 16,
                    "refused commit must not move the mirror"
                );
                assert_eq!(patterns[0].lane_pitches, rejected.lane_pitches);
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Set step sequencer resolution FAILED")
                );

                // Success path: a valid pattern commits and only then
                // moves the mirror (and reports nothing).
                harness.app().step_seq_patterns.set(vec![
                    hirari_core_bridge::project::StepSequencerPatternContract {
                        track_id,
                        region_id: 0,
                        lane_pitches: [36, 38, 42, 46, 40, 45],
                        resolution: 16,
                        feel: 0,
                        lane_steps: [128; 6],
                    },
                ]);
                harness.refresh().unwrap();
                harness.app().transport_feedback.set(None);
                let cycle = harness
                    .find_button("1/16")
                    .expect("resolution cycler must repaint");
                assert!(harness.click_button(cycle).unwrap());
                let patterns = harness.app().step_seq_patterns.get();
                assert_eq!(patterns.len(), 1);
                assert_eq!(patterns[0].resolution, 32);
                assert_eq!(harness.app().transport_feedback.get(), None);
                let stored: Vec<hirari_core_bridge::project::StepSequencerPatternContract> =
                    serde_json::from_str(&core.step_sequencer_patterns_json()).unwrap();
                assert_eq!(stored.len(), 1);
                assert_eq!(stored[0].resolution, 32);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn reverse_button_mirrors_pattern_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_id = core.add_midi_track();
                assert_ne!(track_id, 0);
                // Lane notes at steps 0, 5 and 127 (0.25 beats at
                // 1/16 straight), lengths 0.2 beats.
                for (pitch, step) in [(36u8, 0.0f64), (38, 5.0), (36, 127.0)] {
                    let start = core.beats_to_samples(step * 0.25);
                    core.set_midi_note(
                        track_id,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(step * 0.25 + 0.2) - start,
                    );
                }
                app.workspace_screen.set("MIDI".to_owned());
                app.show_step_seq.set(true);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.piano_track.set(track_id);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let starts_of = |app: &HirariAmeApp| {
                    let mut starts: Vec<(u8, i64)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track_id)
                        .map(|note| (note.pitch, (note.start_beat * 100.0).round() as i64))
                        .collect();
                    starts.sort();
                    starts
                };
                assert_eq!(
                    starts_of(harness.app()),
                    vec![(36, 0), (36, 3175), (38, 125)]
                );
                let reverse = harness
                    .find_button_by_action("step_seq.reverse_pattern")
                    .expect("reverse button must paint");
                assert!(harness.click_button(reverse).unwrap());
                assert_eq!(harness.app().status.get(), "STEP SEQ REVERSED: 3 NOTES");
                assert_eq!(
                    starts_of(harness.app()),
                    vec![(36, 0), (36, 3175), (38, 3050)],
                    "steps mirror to 127/122/0 (x100 beats)"
                );

                // One engine undo restores the pattern, redo replays.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(
                    starts_of(harness.app()),
                    vec![(36, 0), (36, 3175), (38, 125)]
                );
                core.redo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(
                    starts_of(harness.app()),
                    vec![(36, 0), (36, 3175), (38, 3050)]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
