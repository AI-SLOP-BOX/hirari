
/// Sums every channel of each frame into the frame's channel average
/// (Mono Sum DOP). Returns false when mono or all channels already match.
fn apply_mono_sum(interleaved: &mut [f32], channels: usize, span: usize) -> bool {
    if channels < 2 || interleaved.len() != span * channels {
        return false;
    }
    let mut identical = true;
    'mono_scan: for frame in 0..span {
        let first = interleaved[frame * channels];
        for channel in 1..channels {
            if interleaved[frame * channels + channel] != first {
                identical = false;
                break 'mono_scan;
            }
        }
    }
    if identical {
        return false;
    }
    for frame in 0..span {
        let base = frame * channels;
        let mut sum = 0.0f64;
        for channel in 0..channels {
            sum += f64::from(interleaved[base + channel]);
        }
        let mean = (sum / channels as f64) as f32;
        for channel in 0..channels {
            interleaved[base + channel] = mean;
        }
    }
    true
}

/// Scales each channel pair around its mid signal: width 0 collapses to
/// mono, 1.0 is unchanged, >1 widens, 0.5 narrows. Odd trailing channels
/// stay untouched; returns false when no stereo pair differs.
fn apply_stereo_width(interleaved: &mut [f32], channels: usize, span: usize, width: f32) -> bool {
    if channels < 2 || interleaved.len() != span * channels {
        return false;
    }
    let mut differs = false;
    for frame in 0..span {
        let base = frame * channels;
        for channel in (0..channels).step_by(2) {
            if channel + 1 < channels
                && interleaved[base + channel] != interleaved[base + channel + 1]
            {
                differs = true;
                break;
            }
        }
        if differs {
            break;
        }
    }
    if !differs {
        return false;
    }
    for frame in 0..span {
        let base = frame * channels;
        for channel in (0..channels).step_by(2) {
            if channel + 1 >= channels {
                continue;
            }
            let left = interleaved[base + channel];
            let right = interleaved[base + channel + 1];
            let mid = (left + right) * 0.5;
            let side = (left - right) * 0.5;
            interleaved[base + channel] = mid + width * side;
            interleaved[base + channel + 1] = mid - width * side;
        }
    }
    true
}
