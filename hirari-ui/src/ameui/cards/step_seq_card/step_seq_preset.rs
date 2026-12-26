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
