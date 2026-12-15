//! Tempo map read/commit helpers, split out of tempo.rs.
use super::*;

pub(crate) fn recalculate_tempo_events(events: &mut [NativeTempoMapEvent], sample_rate: f64) {
    let (mut current_beats, mut previous_sample, mut previous_bpm, mut previous_ramp) =
        (0.0_f64, 0_u64, 120.0_f64, false);
    for event in events {
        let step = event.sample_pos.saturating_sub(previous_sample);
        if step > 0
            && previous_bpm.is_finite()
            && previous_bpm > 0.0
            && event.bpm.is_finite()
            && event.bpm > 0.0
        {
            let average_bpm = if previous_ramp {
                (previous_bpm + event.bpm) * 0.5
            } else {
                previous_bpm
            };
            current_beats += (step as f64 / sample_rate) * (average_bpm / 60.0);
        }
        event.world_beats = current_beats;
        previous_sample = event.sample_pos;
        previous_bpm = event.bpm;
        previous_ramp = event.ramp;
    }
}

/// One anchor position scaled between rates: round-to-nearest (so positions
/// exact at both rates stay exact), saturating at `u64::MAX`, and 0 stays 0.
/// Callers must pass finite, positive rates.
pub(crate) fn rescaled_sample_pos(samples: u64, old_rate: f64, new_rate: f64) -> u64 {
    if samples == 0 {
        return 0;
    }
    let scaled = samples as f64 * (new_rate / old_rate);
    if !scaled.is_finite() || scaled >= u64::MAX as f64 {
        u64::MAX
    } else if scaled <= 0.0 {
        0
    } else {
        scaled.round() as u64
    }
}

fn anchor_rates_valid(old_rate: f64, new_rate: f64) -> bool {
    old_rate.is_finite() && old_rate > 0.0 && new_rate.is_finite() && new_rate > 0.0
}

/// Scales every tempo anchor's `sample_pos` from `old_rate` to `new_rate`,
/// leaving `bpm`, `ramp` and `world_beats` untouched so the beat map is
/// preserved. Scaling by a positive ratio with round-to-nearest is monotonic
/// non-decreasing, so anchor order survives; anchors a frame apart can
/// collapse onto one position on downscale. Collapsed anchors are retained
/// in order (never merged or dropped): `beats_to_samples` still separates
/// them by `world_beats`, while `samples_to_beats` at the shared position
/// resolves to the last collapsed anchor, as its partition walk already
/// does for equal positions. Returns false, untouched, on invalid rates.
pub(crate) fn rescale_tempo_events(
    events: &mut [NativeTempoMapEvent],
    old_rate: f64,
    new_rate: f64,
) -> bool {
    if !anchor_rates_valid(old_rate, new_rate) {
        return false;
    }
    if old_rate == new_rate {
        return true;
    }
    for event in events {
        event.sample_pos = rescaled_sample_pos(event.sample_pos, old_rate, new_rate);
    }
    true
}

/// The signature half of [`rescale_tempo_events`]: same scaling, with the
/// stored `beat` (and numerator/denominator) untouched.
pub(crate) fn rescale_time_signature_events(
    signatures: &mut [NativeTimeSignatureEvent],
    old_rate: f64,
    new_rate: f64,
) -> bool {
    if !anchor_rates_valid(old_rate, new_rate) {
        return false;
    }
    if old_rate == new_rate {
        return true;
    }
    for signature in signatures {
        signature.sample_pos = rescaled_sample_pos(signature.sample_pos, old_rate, new_rate);
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_replace_events_at_beats(
    events: *mut std::ffi::c_void,
    event_count: usize,
    sample_rate: f64,
) -> bool {
    // The rate shares the bpm gate below: this commit writes sample
    // positions scaled by the rate, and the map wrapper then records
    // the rate as the anchor for later rescales, so only the shared
    // supported range may commit.
    if events.is_null()
        || event_count == 0
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
    {
        return false;
    }
    let output = std::slice::from_raw_parts_mut(events.cast::<NativeTempoMapEvent>(), event_count);
    let mut candidate = output.to_vec();
    candidate.sort_by(|left, right| left.world_beats.total_cmp(&right.world_beats));
    if !candidate[0].world_beats.is_finite() || candidate[0].world_beats.abs() > 1.0e-9 {
        return false;
    }
    candidate[0].world_beats = 0.0;
    candidate[0].sample_pos = 0;
    for index in 0..candidate.len() {
        let event = candidate[index];
        if !event.world_beats.is_finite()
            || event.world_beats < 0.0
            || !event.bpm.is_finite()
            || !(20.0..=300.0).contains(&event.bpm)
            || (index > 0 && event.world_beats <= candidate[index - 1].world_beats)
        {
            return false;
        }
        if index == 0 {
            continue;
        }
        let previous = candidate[index - 1];
        let beat_delta = event.world_beats - previous.world_beats;
        let effective_bpm = if previous.ramp {
            (previous.bpm + event.bpm) * 0.5
        } else {
            previous.bpm
        };
        if !effective_bpm.is_finite() || effective_bpm <= 0.0 {
            return false;
        }
        let sample_delta = beat_delta * 60.0 / effective_bpm * sample_rate;
        let rounded_delta = (sample_delta + 0.5).floor();
        let maximum_delta = (u64::MAX - previous.sample_pos) as f64;
        if !rounded_delta.is_finite() || rounded_delta < 0.0 || rounded_delta > maximum_delta {
            return false;
        }
        let Some(sample_pos) = previous.sample_pos.checked_add(rounded_delta as u64) else {
            return false;
        };
        candidate[index].sample_pos = sample_pos;
    }
    output.copy_from_slice(&candidate);
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_bpm_at_sample(
    events: *const std::ffi::c_void,
    event_count: usize,
    sample_pos: u64,
) -> f64 {
    if events.is_null() || event_count == 0 {
        return 120.0;
    }
    let events = std::slice::from_raw_parts(events.cast::<NativeTempoMapEvent>(), event_count);
    if sample_pos < events[0].sample_pos {
        return events[0].bpm;
    }
    for (index, event) in events.iter().enumerate() {
        if event.sample_pos > sample_pos {
            break;
        }
        if event.ramp && index + 1 < events.len() && sample_pos < events[index + 1].sample_pos {
            let next = &events[index + 1];
            let span = (next.sample_pos - event.sample_pos) as f64;
            let t = if span > 0.0 {
                ((sample_pos - event.sample_pos) as f64 / span).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return event.bpm + (next.bpm - event.bpm) * t;
        }
    }
    events
        .iter()
        .rev()
        .find(|event| event.sample_pos <= sample_pos)
        .map(|event| event.bpm)
        .unwrap_or(events[0].bpm)
}

/// Tempo conversion used directly by the native engine's immutable event
/// snapshots. This ABI mirrors `TempoMap::Event`; it allocates nothing and
/// performs no synchronization on the audio thread.
#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_samples_to_beats(
    events: *const std::ffi::c_void,
    event_count: usize,
    samples: u64,
    sample_rate: f64,
) -> f64 {
    if !sample_rate.is_finite() || sample_rate <= 0.0 {
        return 0.0;
    }
    if event_count == 0 {
        return (samples as f64 / sample_rate) * 2.0;
    }
    if events.is_null() {
        return 0.0;
    }
    let events = std::slice::from_raw_parts(events.cast::<NativeTempoMapEvent>(), event_count);
    if samples < events[0].sample_pos {
        return (samples as f64 / sample_rate) * (events[0].bpm / 60.0);
    }
    let upper = events.partition_point(|event| event.sample_pos <= samples);
    let index = upper.saturating_sub(1).min(events.len() - 1);
    let event = events[index];
    let delta_seconds = (samples - event.sample_pos) as f64 / sample_rate;
    if event.ramp && index + 1 < events.len() {
        let next = events[index + 1];
        let segment_seconds = (next.sample_pos - event.sample_pos) as f64 / sample_rate;
        if segment_seconds > 0.0 {
            let t = (delta_seconds / segment_seconds).clamp(0.0, 1.0);
            let integrated =
                event.bpm * delta_seconds + 0.5 * (next.bpm - event.bpm) * segment_seconds * t * t;
            return event.world_beats + integrated / 60.0;
        }
    }
    event.world_beats + delta_seconds * (event.bpm / 60.0)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_tempo_beats_to_samples(
    events: *const std::ffi::c_void,
    event_count: usize,
    beats: f64,
    sample_rate: f64,
) -> u64 {
    if !beats.is_finite() || !sample_rate.is_finite() || sample_rate <= 0.0 || beats <= 0.0 {
        return 0;
    }
    if event_count == 0 {
        return (beats * 60.0 / 120.0 * sample_rate) as u64;
    }
    if events.is_null() {
        return 0;
    }
    let events = std::slice::from_raw_parts(events.cast::<NativeTempoMapEvent>(), event_count);
    let upper = events.partition_point(|event| event.world_beats <= beats);
    let index = upper.saturating_sub(1).min(events.len() - 1);
    let event = events[index];
    let delta_beats = beats - event.world_beats;
    if event.ramp && index + 1 < events.len() {
        let next = events[index + 1];
        let segment_seconds = (next.sample_pos - event.sample_pos) as f64 / sample_rate;
        if segment_seconds <= 0.0 || next.world_beats <= event.world_beats {
            return event.sample_pos;
        }
        let delta_bpm = next.bpm - event.bpm;
        let mut delta_seconds = (delta_beats * 60.0 / event.bpm).clamp(0.0, segment_seconds);
        for _ in 0..5 {
            let t = (delta_seconds / segment_seconds).clamp(0.0, 1.0);
            let residual = (event.bpm * delta_seconds + 0.5 * delta_bpm * segment_seconds * t * t)
                / 60.0
                - delta_beats;
            let derivative = (event.bpm + delta_bpm * t) / 60.0;
            if derivative.abs() < 1.0e-12 {
                break;
            }
            delta_seconds = (delta_seconds - residual / derivative).clamp(0.0, segment_seconds);
        }
        return safe_native_sample_offset(event.sample_pos, delta_seconds * sample_rate);
    }
    safe_native_sample_offset(
        event.sample_pos,
        delta_beats / (event.bpm / 60.0) * sample_rate,
    )
}

#[cfg(test)]
mod replace_events_at_beats_tests {
    use crate::tempo::NativeTempoMapEvent;

    fn events() -> [NativeTempoMapEvent; 2] {
        [
            NativeTempoMapEvent {
                sample_pos: 999,
                bpm: 120.0,
                ramp: false,
                world_beats: 0.0,
            },
            NativeTempoMapEvent {
                sample_pos: 999,
                bpm: 60.0,
                ramp: false,
                world_beats: 4.0,
            },
        ]
    }

    #[test]
    fn out_of_shared_rate_range_is_refused_without_touching_events() {
        // The bpm gate below already used the project range; the rate
        // must refuse the same way instead of committing positions
        // scaled by a rate no other path admits.
        for rejected in [
            0.0,
            -1.0,
            1.0,
            100.0,
            7_999.9,
            384_000.1,
            1.0e9,
            f64::NAN,
            f64::INFINITY,
        ] {
            let mut events = events();
            let accepted = unsafe {
                super::hirari_tempo_replace_events_at_beats(
                    events.as_mut_ptr().cast(),
                    events.len(),
                    rejected,
                )
            };
            assert!(!accepted, "sample_rate {rejected} must be refused");
            assert_eq!(
                (events[0].sample_pos, events[1].sample_pos, events[1].world_beats),
                (999, 999, 4.0),
                "sample_rate {rejected} must leave the events untouched"
            );
        }
        // The shared bpm gate is unchanged: an out-of-range bpm still
        // refuses at a supported rate.
        let mut events = events();
        events[1].bpm = 1_000.0;
        assert!(!unsafe {
            super::hirari_tempo_replace_events_at_beats(
                events.as_mut_ptr().cast(),
                events.len(),
                48_000.0,
            )
        });
        assert_eq!(events[1].sample_pos, 999);
    }

    #[test]
    fn shared_rate_bounds_commit_scaled_positions() {
        for accepted in [8_000.0, 48_000.0, 384_000.0] {
            let mut events = events();
            assert!(
                unsafe {
                    super::hirari_tempo_replace_events_at_beats(
                        events.as_mut_ptr().cast(),
                        events.len(),
                        accepted,
                    )
                },
                "sample_rate {accepted} must commit"
            );
            assert_eq!(events[0].sample_pos, 0);
            // Four beats at the previous event's 120 BPM is two seconds.
            assert_eq!(events[1].sample_pos, (2.0 * accepted) as u64);
        }
    }
}
