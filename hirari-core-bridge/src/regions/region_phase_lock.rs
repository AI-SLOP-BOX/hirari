//! Phase-coherent multitrack group warp refinement.
//!
//! Group quantize builds each sync-group member's warp markers from a
//! shared RMS envelope. The envelope gives the musical timing, but the
//! members' waveform phase can still differ inside their source audio, so
//! the summed mix combs. After the group maps exist, every non-reference
//! member's interior markers search a small source window for the
//! zero-mean normalized cross-correlation peak against the reference
//! member (sampled through the reference's own warp map at the same
//! timeline positions), keeping strict marker ordering and 0.25..=4.0
//! local source/timeline ratios.

use crate::region_warp::{hirari_region_source_position_at, HirariWarpMarker};

const PHASE_WINDOW: isize = 32;
const PHASE_SEARCH: isize = 192;
const PHASE_MIN_CORRELATION: f64 = 0.5;
const PHASE_MIN_IMPROVEMENT: f64 = 0.02;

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

/// Refines one non-reference member's interior warp markers against the
/// already-quantized reference member. For a marker's fixed timeline
/// position, both maps are evaluated at the same timeline window; the
/// target source position shifts by a candidate delta while the reference
/// source position comes from the reference's own warp map. A marker's
/// source position moves only for a clearly better waveform correlation
/// inside its neighbours' source bounds and the 0.25..=4.0 local ratio
/// range.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn refine_group_warp_markers(
    reference_channels: &[*const f32],
    reference_offset: usize,
    reference_span: usize,
    reference_markers: &[HirariWarpMarker],
    reference_rate: f64,
    target_channels: &[*const f32],
    target_offset: usize,
    target_span: usize,
    target_rate: f64,
    timeline_span: u64,
    target_markers: &mut [HirariWarpMarker],
) {
    if target_markers.len() < 3
        || reference_markers.len() < 2
        || reference_span == 0
        || target_span == 0
        || timeline_span == 0
        || !reference_rate.is_finite()
        || reference_rate <= 0.0
        || !target_rate.is_finite()
        || target_rate <= 0.0
    {
        return;
    }
    let timeline_limit = (timeline_span - 1) as f64;
    let target_limit = (target_span - 1) as f64;
    let original_markers = target_markers.to_vec();
    let mut last_source = target_markers[0].source_sample;
    for index in 1..target_markers.len() - 1 {
        let timeline = target_markers[index].timeline_sample;
        let original_source = target_markers[index].source_sample;
        let previous_timeline = target_markers[index - 1].timeline_sample;
        let next_timeline = target_markers[index + 1].timeline_sample;
        let next_source = target_markers[index + 1].source_sample;
        let mut chosen = original_source;
        if timeline > previous_timeline && next_timeline > timeline && timeline < timeline_span {
            let mut best_delta = 0_i64;
            let mut best_score = f64::NEG_INFINITY;
            let mut zero_score = f64::NEG_INFINITY;
            for delta in -PHASE_SEARCH..=PHASE_SEARCH {
                let candidate = original_source as i64 + delta as i64;
                if candidate < 0 || candidate as u64 > target_span as u64 {
                    continue;
                }
                let delta_f = delta as f64;
                let mut sum_r = 0.0_f64;
                let mut sum_t = 0.0_f64;
                let mut sum_rr = 0.0_f64;
                let mut sum_tt = 0.0_f64;
                let mut sum_rt = 0.0_f64;
                let mut count = 0_u64;
                for window in -PHASE_WINDOW..=PHASE_WINDOW {
                    let timeline_position = timeline as f64 + window as f64;
                    if timeline_position < 0.0 || timeline_position > timeline_limit {
                        continue;
                    }
                    let timeline_sample =
                        timeline_position.round().clamp(0.0, timeline_limit) as u64;
                    let reference_position = unsafe {
                        hirari_region_source_position_at(
                            reference_markers.as_ptr(),
                            reference_markers.len(),
                            timeline_sample,
                            reference_rate,
                            reference_span as u64,
                        )
                    };
                    if reference_position < 0.0 || reference_position > reference_span as f64 {
                        continue;
                    }
                    let baseline = unsafe {
                        hirari_region_source_position_at(
                            original_markers.as_ptr(),
                            original_markers.len(),
                            timeline_sample,
                            target_rate,
                            target_span as u64,
                        )
                    };
                    let target_position = baseline + delta_f;
                    if target_position < 0.0 || target_position > target_limit {
                        continue;
                    }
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
                let candidate = original_source as i64 + best_delta;
                if candidate > last_source as i64 && candidate < next_source as i64 {
                    let new_source = candidate as u64;
                    let left_ratio =
                        (new_source - last_source) as f64 / (timeline - previous_timeline) as f64;
                    let right_ratio =
                        (next_source - new_source) as f64 / (next_timeline - timeline) as f64;
                    if left_ratio.is_finite()
                        && right_ratio.is_finite()
                        && (0.25..=4.0).contains(&left_ratio)
                        && (0.25..=4.0).contains(&right_ratio)
                    {
                        chosen = new_source;
                    }
                }
            }
        }
        target_markers[index].source_sample = chosen;
        last_source = chosen;
    }
}

#[cfg(test)]
mod region_phase_lock_tests {
    use super::*;

    fn noise_blocks(len: usize, period: usize) -> Vec<f32> {
        let mut state = 0x1234_5678u32;
        let mut samples = Vec::with_capacity(len);
        for index in 0..len {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let noise = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let envelope = if (index / period) % 2 == 0 { 0.2 } else { 0.8 };
            samples.push(noise * envelope);
        }
        samples
    }

    fn identity_markers(span: u64) -> Vec<HirariWarpMarker> {
        let mut markers = Vec::new();
        let mut position = 0u64;
        while position <= span {
            markers.push(HirariWarpMarker {
                source_sample: position,
                timeline_sample: position,
                transient: 1,
            });
            position += 1024;
        }
        if markers
            .last()
            .map_or(true, |marker| marker.timeline_sample < span)
        {
            markers.push(HirariWarpMarker {
                source_sample: span,
                timeline_sample: span,
                transient: 0,
            });
        }
        markers
    }

    #[test]
    fn group_warp_markers_lock_the_target_phase_to_the_reference() {
        let span = 8192usize;
        let shift = 13usize;
        let reference = noise_blocks(span, 512);
        let mut target = vec![0.0f32; span];
        target[shift..].copy_from_slice(&reference[..span - shift]);
        let reference_channels = [reference.as_ptr()];
        let target_channels = [target.as_ptr()];
        let markers = identity_markers(span as u64);
        let mut target_markers = markers.clone();
        unsafe {
            refine_group_warp_markers(
                &reference_channels,
                0,
                span,
                &markers,
                1.0,
                &target_channels,
                0,
                span,
                1.0,
                span as u64,
                &mut target_markers,
            );
        }
        let mut checked = 0usize;
        for (index, marker) in target_markers.iter().enumerate() {
            if index == 0 || index + 1 == target_markers.len() {
                assert_eq!(*marker, markers[index], "endpoints stay fixed");
                continue;
            }
            let timeline = marker.timeline_sample as i64;
            if timeline < shift as i64 + PHASE_WINDOW as i64
                || timeline > span as i64 - PHASE_WINDOW as i64
            {
                continue;
            }
            checked += 1;
            let source = marker.source_sample as i64;
            assert!(
                (source - (timeline + shift as i64)).abs() <= 1,
                "marker {index}: timeline {timeline} source {source} expected {}",
                timeline + shift as i64
            );
        }
        assert!(
            checked >= 4,
            "phase lock must refine interior markers ({checked})"
        );
    }

    #[test]
    fn aligned_member_markers_stay_in_place() {
        let span = 8192usize;
        let reference = noise_blocks(span, 512);
        let channels = [reference.as_ptr()];
        let markers = identity_markers(span as u64);
        let mut target_markers = markers.clone();
        unsafe {
            refine_group_warp_markers(
                &channels,
                0,
                span,
                &markers,
                1.0,
                &channels,
                0,
                span,
                1.0,
                span as u64,
                &mut target_markers,
            );
        }
        assert_eq!(target_markers, markers);
    }
}
