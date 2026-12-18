use crate::region_warp::HirariWarpMarker;

const ALIGNMENT_BINS: usize = 1024;
const MAX_ALIGNMENT_SAMPLES: usize = 16 * 1024 * 1024;
const MAX_ALIGNMENT_CHANNELS: usize = 32;
const MAX_OUTPUT_MARKERS: usize = 257;
/// Half-width of the waveform window compared around each DTW marker,
/// and how far (in target source frames) the timeline position may move
/// to lock onto the reference waveform.
const PHASE_WINDOW: isize = 32;
const PHASE_SEARCH: isize = 192;
/// The refined marker must reach at least this zero-mean normalized
/// cross-correlation with the reference, and beat the DTW position by a
/// clear margin, or the DTW timeline position is kept.
const PHASE_MIN_CORRELATION: f64 = 0.5;
const PHASE_MIN_IMPROVEMENT: f64 = 0.02;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HirariRegionAlignmentTargetId {
    pub track_id: u32,
    pub region_id: u32,
}

/// Validates the complete target set before the native engine captures tracks.
/// Keeping uniqueness and self-alignment rules here makes the Rust boundary
/// authoritative for the alignment request contract.
#[no_mangle]
pub unsafe extern "C" fn hirari_region_alignment_target_ids_valid(
    reference_track_id: u32,
    reference_region_id: u32,
    targets: *const HirariRegionAlignmentTargetId,
    target_count: usize,
) -> bool {
    if reference_track_id == 0
        || reference_region_id == 0
        || target_count == 0
        || target_count > 32
        || targets.is_null()
    {
        return false;
    }
    let targets = unsafe { std::slice::from_raw_parts(targets, target_count) };
    targets.iter().enumerate().all(|(index, target)| {
        target.track_id != 0
            && target.region_id != 0
            && (target.track_id, target.region_id) != (reference_track_id, reference_region_id)
            && targets[..index].iter().all(|previous| {
                (previous.track_id, previous.region_id) != (target.track_id, target.region_id)
            })
    })
}

unsafe fn normalized_envelope(
    channels: &[*const f32],
    source_offset: usize,
    source_span: usize,
) -> Option<[f64; ALIGNMENT_BINS]> {
    if channels.is_empty()
        || channels.len() > MAX_ALIGNMENT_CHANNELS
        || source_span < ALIGNMENT_BINS
        || source_span > MAX_ALIGNMENT_SAMPLES
    {
        return None;
    }
    let mut values = [0.0; ALIGNMENT_BINS];
    for (bin, value) in values.iter_mut().enumerate() {
        let begin = bin * source_span / ALIGNMENT_BINS;
        let end = (bin + 1) * source_span / ALIGNMENT_BINS;
        let step = ((end - begin) / 128).max(1);
        let mut energy = 0.0_f64;
        let mut count = 0_u64;
        for channel in channels.iter().copied() {
            if channel.is_null() {
                continue;
            }
            for frame in (begin..end).step_by(step) {
                let sample = unsafe { *channel.add(source_offset + frame) };
                if sample.is_finite() {
                    energy += sample as f64 * sample as f64;
                    count += 1;
                }
            }
        }
        let rms = if count > 0 {
            (energy / count as f64).sqrt()
        } else {
            0.0
        };
        *value = (rms * 32.0).ln_1p();
    }

    let mut smoothed = [0.0; ALIGNMENT_BINS];
    for (index, value) in smoothed.iter_mut().enumerate() {
        let left = index.saturating_sub(1);
        let right = (index + 1).min(ALIGNMENT_BINS - 1);
        *value = (values[left] + 2.0 * values[index] + values[right]) * 0.25;
    }
    let mean = smoothed.iter().sum::<f64>() / ALIGNMENT_BINS as f64;
    let variance = smoothed
        .iter()
        .map(|value| (value - mean) * (value - mean))
        .sum::<f64>()
        / ALIGNMENT_BINS as f64;
    let scale = variance.sqrt();
    if !scale.is_finite() || scale <= 1.0e-6 {
        return None;
    }
    for value in &mut smoothed {
        *value = (*value - mean) / scale;
    }
    Some(smoothed)
}

/// Mixes all finite channels at a fractional source-frame position
/// (linear interpolation), returning the channel average.
unsafe fn mixed_sample(
    channels: &[*const f32],
    base: usize,
    span: usize,
    position: f64,
) -> Option<f64> {
    if channels.is_empty() || span == 0 || !position.is_finite() {
        return None;
    }
    let last = span - 1;
    let clamped = position.clamp(0.0, last as f64);
    let left = clamped.floor() as usize;
    let right = (left + 1).min(last);
    let fraction = clamped - left as f64;
    let mut sum = 0.0_f64;
    let mut count = 0_u32;
    for &channel in channels {
        if channel.is_null() {
            continue;
        }
        let a = unsafe { *channel.add(base + left) };
        let b = unsafe { *channel.add(base + right) };
        if a.is_finite() && b.is_finite() {
            sum += a as f64 + (b as f64 - a as f64) * fraction;
            count += 1;
        }
    }
    (count > 0).then_some(sum / count as f64)
}

/// Refines the interior DTW warp markers to sample-accurate, phase-
/// coherent positions: each marker's timeline position searches a local
/// window around the DTW position for the zero-mean normalized cross-
/// correlation peak between the reference waveform and the target
/// waveform at that source sample. Endpoints stay fixed, markers stay
/// strictly ordered with the same 0.25..=4.0 local ratio bounds, and a
/// marker keeps its DTW position when no clearly better correlation is
/// found.
unsafe fn refine_warp_phase(
    reference_channels: &[*const f32],
    reference_offset: usize,
    reference_span: usize,
    target_channels: &[*const f32],
    target_offset: usize,
    target_span: usize,
    target_timeline_length: u64,
    markers: &mut [HirariWarpMarker],
) {
    if markers.len() < 3 || target_span == 0 || target_timeline_length == 0 {
        return;
    }
    let timeline_limit = (target_timeline_length - 1) as f64;
    let target_limit = (target_span - 1) as f64;
    let reference_last = (reference_span - 1) as f64;
    let mut last_timeline = markers[0].timeline_sample;
    for index in 1..markers.len() - 1 {
        let source = markers[index].source_sample as f64;
        let original = markers[index].timeline_sample;
        let previous_source = markers[index - 1].source_sample as f64;
        let next_source = markers[index + 1].source_sample as f64;
        let next_timeline = markers[index + 1].timeline_sample;
        let mut chosen = original;
        if markers[index].transient != 0 && original > last_timeline && next_timeline > original + 1
        {
            let mut best_delta = 0_i64;
            let mut best_score = f64::NEG_INFINITY;
            let mut zero_score = f64::NEG_INFINITY;
            for delta in -PHASE_SEARCH..=PHASE_SEARCH {
                let candidate = original as i64 + delta as i64;
                if candidate < 0 || candidate as u64 > target_timeline_length {
                    continue;
                }
                let candidate_f = candidate as f64;
                let mut sum_r = 0.0_f64;
                let mut sum_t = 0.0_f64;
                let mut sum_rr = 0.0_f64;
                let mut sum_tt = 0.0_f64;
                let mut sum_rt = 0.0_f64;
                let mut count = 0_u64;
                for window in -PHASE_WINDOW..=PHASE_WINDOW {
                    let target_position = source + window as f64;
                    if target_position < 0.0 || target_position > target_limit {
                        continue;
                    }
                    let timeline_position = candidate_f + window as f64;
                    if timeline_position < 0.0 || timeline_position > timeline_limit {
                        continue;
                    }
                    let reference_position = (timeline_position * reference_span as f64
                        / target_timeline_length as f64)
                        .clamp(0.0, reference_last);
                    let Some(reference_sample) = (unsafe {
                        mixed_sample(
                            reference_channels,
                            reference_offset,
                            reference_span,
                            reference_position,
                        )
                    }) else {
                        continue;
                    };
                    let Some(target_sample) = (unsafe {
                        mixed_sample(target_channels, target_offset, target_span, target_position)
                    }) else {
                        continue;
                    };
                    sum_r += reference_sample;
                    sum_t += target_sample;
                    sum_rr += reference_sample * reference_sample;
                    sum_tt += target_sample * target_sample;
                    sum_rt += reference_sample * target_sample;
                    count += 1;
                }
                if count < (2 * PHASE_WINDOW + 1) as u64 / 2 {
                    continue;
                }
                let n = count as f64;
                let var_r = sum_rr - sum_r * sum_r / n;
                let var_t = sum_tt - sum_t * sum_t / n;
                if var_r <= 1.0e-12 || var_t <= 1.0e-12 {
                    continue;
                }
                let covariance = sum_rt - sum_r * sum_t / n;
                let score = covariance / (var_r * var_t).sqrt();
                if !score.is_finite() {
                    continue;
                }
                if delta == 0 {
                    zero_score = score;
                }
                if score > best_score {
                    best_score = score;
                    best_delta = delta as i64;
                }
            }
            if best_delta != 0
                && best_score >= PHASE_MIN_CORRELATION
                && best_score > zero_score + PHASE_MIN_IMPROVEMENT
            {
                let candidate = original as i64 + best_delta;
                if candidate > last_timeline as i64 && candidate < next_timeline as i64 {
                    let new_timeline = candidate as u64;
                    let left_ratio =
                        (source - previous_source) / (new_timeline - last_timeline) as f64;
                    let right_ratio =
                        (next_source - source) / (next_timeline - new_timeline) as f64;
                    if left_ratio.is_finite()
                        && right_ratio.is_finite()
                        && (0.25..=4.0).contains(&left_ratio)
                        && (0.25..=4.0).contains(&right_ratio)
                    {
                        chosen = new_timeline;
                    }
                }
            }
        }
        markers[index].timeline_sample = chosen;
        last_timeline = chosen;
    }
}

fn calculate_warp(
    reference: &[f64; ALIGNMENT_BINS],
    target: &[f64; ALIGNMENT_BINS],
    target_span: u64,
    target_timeline_length: u64,
) -> Option<Vec<HirariWarpMarker>> {
    let side = ALIGNMENT_BINS + 1;
    let mut cost = vec![f64::INFINITY; side * side];
    let at = |row: usize, col: usize| row * side + col;
    cost[0] = 0.0;
    for row in 1..=ALIGNMENT_BINS {
        for col in 1..=ALIGNMENT_BINS {
            let local = (reference[row - 1] - target[col - 1]).abs();
            cost[at(row, col)] = local
                + cost[at(row - 1, col - 1)]
                    .min((cost[at(row - 1, col)] + 0.08).min(cost[at(row, col - 1)] + 0.08));
        }
    }

    let mut row_sums = [0_u64; ALIGNMENT_BINS + 1];
    let mut row_counts = [0_u32; ALIGNMENT_BINS + 1];
    let (mut row, mut col) = (ALIGNMENT_BINS, ALIGNMENT_BINS);
    while row > 0 || col > 0 {
        if col <= ALIGNMENT_BINS {
            row_sums[col] += row as u64;
            row_counts[col] += 1;
        }
        if row == 0 {
            col -= 1;
            continue;
        }
        if col == 0 {
            row -= 1;
            continue;
        }
        let diagonal = cost[at(row - 1, col - 1)];
        let vertical = cost[at(row - 1, col)] + 0.08;
        let horizontal = cost[at(row, col - 1)] + 0.08;
        if diagonal <= vertical && diagonal <= horizontal {
            row -= 1;
            col -= 1;
        } else if vertical <= horizontal {
            row -= 1;
        } else {
            col -= 1;
        }
    }
    row_sums[0] = 0;
    row_counts[0] = 1;
    row_sums[ALIGNMENT_BINS] = ALIGNMENT_BINS as u64;
    row_counts[ALIGNMENT_BINS] = 1;

    let mut mapped_rows = [0.0; ALIGNMENT_BINS + 1];
    let mut present = [false; ALIGNMENT_BINS + 1];
    for index in 0..=ALIGNMENT_BINS {
        if row_counts[index] != 0 {
            mapped_rows[index] = row_sums[index] as f64 / row_counts[index] as f64;
            present[index] = true;
        }
    }
    for index in 1..ALIGNMENT_BINS {
        if present[index] {
            continue;
        }
        let mut left = index - 1;
        while left > 0 && !present[left] {
            left -= 1;
        }
        let mut right = index + 1;
        while right < ALIGNMENT_BINS && !present[right] {
            right += 1;
        }
        let fraction = (index - left) as f64 / (right - left) as f64;
        mapped_rows[index] =
            mapped_rows[left] + (mapped_rows[right] - mapped_rows[left]) * fraction;
    }

    let mut markers = Vec::with_capacity(MAX_OUTPUT_MARKERS);
    markers.push(HirariWarpMarker::default());
    let (mut previous_source, mut previous_timeline) = (0_u64, 0_u64);
    for bin in (4..ALIGNMENT_BINS).step_by(4) {
        let source = bin as u64 * target_span / ALIGNMENT_BINS as u64;
        let timeline = (mapped_rows[bin] * target_timeline_length as f64 / ALIGNMENT_BINS as f64)
            .round() as u64;
        if source <= previous_source
            || timeline <= previous_timeline
            || timeline >= target_timeline_length
        {
            continue;
        }
        let local_ratio = (source - previous_source) as f64 / (timeline - previous_timeline) as f64;
        if !local_ratio.is_finite() || !(0.25..=4.0).contains(&local_ratio) {
            continue;
        }
        markers.push(HirariWarpMarker {
            source_sample: source,
            timeline_sample: timeline,
            transient: 1,
        });
        previous_source = source;
        previous_timeline = timeline;
    }
    if target_span <= previous_source || target_timeline_length <= previous_timeline {
        return None;
    }
    let final_ratio = (target_span - previous_source) as f64
        / (target_timeline_length - previous_timeline) as f64;
    if !final_ratio.is_finite() || !(0.25..=4.0).contains(&final_ratio) {
        return None;
    }
    markers.push(HirariWarpMarker {
        source_sample: target_span,
        timeline_sample: target_timeline_length,
        transient: 0,
    });
    (markers.len() >= 2).then_some(markers)
}

/// Builds normalized energy envelopes and computes constrained DTW warp markers.
#[no_mangle]
pub unsafe extern "C" fn hirari_region_align_audio(
    reference_channels: *const *const f32,
    reference_channel_count: usize,
    reference_offset: usize,
    reference_span: usize,
    target_channels: *const *const f32,
    target_channel_count: usize,
    target_offset: usize,
    target_span: usize,
    target_timeline_length: u64,
    output_markers: *mut HirariWarpMarker,
    output_capacity: usize,
    output_count: *mut usize,
) -> bool {
    if reference_channels.is_null()
        || target_channels.is_null()
        || reference_channel_count == 0
        || reference_channel_count > MAX_ALIGNMENT_CHANNELS
        || target_channel_count == 0
        || target_channel_count > MAX_ALIGNMENT_CHANNELS
        || reference_offset.checked_add(reference_span).is_none()
        || target_offset.checked_add(target_span).is_none()
        || output_markers.is_null()
        || output_count.is_null()
        || output_capacity < MAX_OUTPUT_MARKERS
        || target_timeline_length == 0
    {
        return false;
    }
    let reference_channels =
        std::slice::from_raw_parts(reference_channels, reference_channel_count);
    let target_channels = std::slice::from_raw_parts(target_channels, target_channel_count);
    let Some(reference) =
        (unsafe { normalized_envelope(reference_channels, reference_offset, reference_span) })
    else {
        return false;
    };
    let Some(target) =
        (unsafe { normalized_envelope(target_channels, target_offset, target_span) })
    else {
        return false;
    };
    let Some(mut markers) = calculate_warp(
        &reference,
        &target,
        target_span as u64,
        target_timeline_length,
    ) else {
        return false;
    };
    unsafe {
        refine_warp_phase(
            reference_channels,
            reference_offset,
            reference_span,
            target_channels,
            target_offset,
            target_span,
            target_timeline_length,
            &mut markers,
        );
    }
    std::slice::from_raw_parts_mut(output_markers, markers.len()).copy_from_slice(&markers);
    *output_count = markers.len();
    true
}

#[cfg(test)]
mod tests {
    use super::{hirari_region_align_audio, PHASE_WINDOW};
    use crate::region_warp::HirariWarpMarker;

    #[test]
    fn identical_audio_produces_identity_alignment_endpoints() {
        let samples: Vec<f32> = (0..4096)
            .map(|index| {
                let bin = index / 4;
                if (bin / 32) % 2 == 0 {
                    0.1
                } else {
                    0.8
                }
            })
            .collect();
        let channels = [samples.as_ptr()];
        let mut markers = [HirariWarpMarker::default(); 257];
        let mut count = 0;
        assert!(unsafe {
            hirari_region_align_audio(
                channels.as_ptr(),
                1,
                0,
                samples.len(),
                channels.as_ptr(),
                1,
                0,
                samples.len(),
                samples.len() as u64,
                markers.as_mut_ptr(),
                markers.len(),
                &mut count,
            )
        });
        assert_eq!(markers[0].source_sample, 0);
        assert_eq!(markers[0].timeline_sample, 0);
        assert_eq!(markers[count - 1].source_sample, samples.len() as u64);
        assert_eq!(markers[count - 1].timeline_sample, samples.len() as u64);
        assert!(markers[..count]
            .iter()
            .all(|marker| marker.source_sample == marker.timeline_sample));
        assert!(markers[..count].windows(2).all(|pair| {
            pair[0].source_sample < pair[1].source_sample
                && pair[0].timeline_sample < pair[1].timeline_sample
        }));
    }

    #[test]
    fn constant_audio_and_invalid_output_capacity_are_rejected() {
        let samples = vec![0.25_f32; 4096];
        let channels = [samples.as_ptr()];
        let mut markers = [HirariWarpMarker::default(); 257];
        let mut count = 0;
        assert!(!unsafe {
            hirari_region_align_audio(
                channels.as_ptr(),
                1,
                0,
                samples.len(),
                channels.as_ptr(),
                1,
                0,
                samples.len(),
                samples.len() as u64,
                markers.as_mut_ptr(),
                markers.len(),
                &mut count,
            )
        });
        assert!(!unsafe {
            hirari_region_align_audio(
                channels.as_ptr(),
                1,
                0,
                samples.len(),
                channels.as_ptr(),
                1,
                0,
                samples.len(),
                samples.len() as u64,
                markers.as_mut_ptr(),
                markers.len() - 1,
                &mut count,
            )
        });
    }

    #[test]
    fn phase_refinement_locks_markers_onto_a_shifted_waveform() {
        let span = 8192usize;
        let shift = 37usize;
        let mut state = 0x1234_5678u32;
        let mut base = Vec::with_capacity(span);
        for index in 0..span {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let noise = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let block = index / 512;
            let envelope = if block % 2 == 0 { 0.2 } else { 0.8 };
            base.push(noise * envelope);
        }
        // The target carries the same waveform delayed by `shift`
        // source frames; only the waveform correlation can recover an
        // exact offset (the RMS envelope bins are eight samples wide).
        let mut target = vec![0.0_f32; span];
        target[shift..].copy_from_slice(&base[..span - shift]);
        let reference_channels = [base.as_ptr()];
        let target_channels = [target.as_ptr()];
        let mut markers = [HirariWarpMarker::default(); 257];
        let mut count = 0;
        assert!(unsafe {
            hirari_region_align_audio(
                reference_channels.as_ptr(),
                1,
                0,
                span,
                target_channels.as_ptr(),
                1,
                0,
                span,
                span as u64,
                markers.as_mut_ptr(),
                markers.len(),
                &mut count,
            )
        });
        assert!(count >= 3, "alignment must produce interior markers");
        assert_eq!(markers[0].source_sample, 0);
        assert_eq!(markers[0].timeline_sample, 0);
        assert_eq!(markers[count - 1].source_sample, span as u64);
        assert_eq!(markers[count - 1].timeline_sample, span as u64);
        let mut checked = 0usize;
        for marker in &markers[..count] {
            if marker.transient == 0 {
                continue;
            }
            let source = marker.source_sample as i64;
            if source < (PHASE_WINDOW as i64 + shift as i64)
                || source > (span as i64 - PHASE_WINDOW as i64)
            {
                continue;
            }
            checked += 1;
            let expected = source - shift as i64;
            let timeline = marker.timeline_sample as i64;
            assert!(
                (timeline - expected).abs() <= 1,
                "marker source {source} timeline {timeline} expected {expected}"
            );
            // Confirm the aligned samples really correlate: the
            // reference at the refined timeline matches the target at
            // the marker's source sample.
            let reference_sample = base[timeline as usize];
            let target_sample = target[source as usize];
            assert!(
                (reference_sample - target_sample).abs() < 1.0e-6,
                "aligned waveform must match at source {source}"
            );
        }
        assert!(checked >= 4, "phase refinement must be checked on markers");
    }
}
