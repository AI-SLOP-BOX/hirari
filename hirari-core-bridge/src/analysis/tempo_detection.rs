//! Tempo detection from decoded region audio.
//!
//! The estimator builds a 2.5 ms onset envelope (positive RMS energy
//! differences), then picks the beat lag by normalized autocorrelation
//! over the 40–240 BPM range with a subharmonic fold-down correction
//! and parabolic peak interpolation. It is deliberately small and
//! deterministic: good enough for steady-tempo material (clicks,
//! loops, drums), and honest about failure through `confidence`.

/// A detected tempo: beats per minute plus autocorrelation confidence
/// in `0.0..=1.0` (values under the acceptance floor never reach here).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempoDetection {
    pub bpm: f64,
    pub confidence: f64,
}

const MIN_BPM: f64 = 40.0;
const MAX_BPM: f64 = 240.0;
/// Below this normalized autocorrelation the estimate is not trusted.
const MIN_CONFIDENCE: f64 = 0.08;
/// Cap analysis audio so worst-case cost stays bounded on long regions.
const MAX_ANALYSIS_SECONDS: f64 = 120.0;

/// Detects a steady tempo from mono samples. Returns `None` for
/// silence, steady tones without onsets, too-short input, or when no
/// lag reaches the confidence floor.
pub fn detect_tempo(mono: &[f32], sample_rate: f64) -> Option<TempoDetection> {
    // Admission uses the shared `dsp_limits` range like the caller's
    // channel gate (1..=32) and the stored source-rate admission
    // (8_000..=384_000 Hz): a merely positive rate would estimate a
    // tempo from audio at a rate no stored region can carry. Refusal
    // stays the existing `None`.
    if !crate::dsp_limits::is_supported_sample_rate(sample_rate) || mono.len() < 2 {
        return None;
    }
    let max_samples = (MAX_ANALYSIS_SECONDS * sample_rate) as usize;
    let mono = if mono.len() > max_samples {
        &mono[..max_samples]
    } else {
        mono
    };
    if (mono.len() as f64) < 2.0 * sample_rate {
        return None;
    }

    // 2.5 ms hops: at coarser hops a fractional beat period (e.g.
    // 34.48 frames at 174 BPM) misaligns integer lags enough that
    // the doubled period wins the peak pick.
    let hop = ((sample_rate * 0.0025).round() as usize).max(32);
    // Hann-weighted ~43 ms windows: plain rectangular RMS of a steady
    // tone ripples with the window/period aliasing and fakes a beat;
    // the tapered average over many periods stays flat instead.
    let window_len = ((sample_rate * 0.0427).round() as usize).clamp(256, 4096);
    if mono.len() < window_len + hop * 8 {
        return None;
    }
    let frames = (mono.len() - window_len) / hop + 1;
    if frames < 8 {
        return None;
    }
    let weights: Vec<f64> = (0..window_len)
        .map(|i| {
            0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (window_len - 1) as f64).cos()
        })
        .collect();
    let weight_sum: f64 = weights.iter().sum();
    // Onset envelope: positive log-energy increases per hop frame.
    let mut envelope = Vec::with_capacity(frames);
    let mut previous_log_energy = 0.0f64;
    let mut peak_onset = 0.0f64;
    for frame in 0..frames {
        let window = &mono[frame * hop..frame * hop + window_len];
        let energy: f64 = window
            .iter()
            .zip(&weights)
            .map(|(sample, weight)| weight * f64::from(sample.clamp(-1.0, 1.0)).powi(2))
            .sum::<f64>()
            / weight_sum;
        let log_energy = (energy + 1.0e-12).ln();
        let onset = (log_energy - previous_log_energy).max(0.0);
        previous_log_energy = log_energy;
        peak_onset = peak_onset.max(onset);
        envelope.push(onset);
    }
    // Steady tones now sit near zero; require a real energy jump
    // (log-domain, so quiet onsets still qualify) before trusting
    // any periodicity.
    if peak_onset < 0.25 {
        return None;
    }
    // Smooth over ±2 frames (5 ms each side): fractional beat periods
    // misalign integer lags by up to half a frame, and unsmoothed
    // onset spikes are sharp enough for that to sink the true lag
    // below its doubled period.
    {
        let mut prefix = vec![0.0f64; envelope.len() + 1];
        for (i, value) in envelope.iter().enumerate() {
            prefix[i + 1] = prefix[i] + *value;
        }
        let smoothed: Vec<f64> = (0..envelope.len())
            .map(|i| {
                let lo = i.saturating_sub(2);
                let hi = (i + 3).min(envelope.len());
                (prefix[hi] - prefix[lo]) / (hi - lo) as f64
            })
            .collect();
        envelope = smoothed;
    }
    let mean = envelope.iter().sum::<f64>() / envelope.len() as f64;
    for value in &mut envelope {
        *value -= mean;
    }
    let zero_lag: f64 = envelope.iter().map(|v| v * v).sum();
    if zero_lag <= 0.0 {
        return None;
    }
    let autocorr = |lag: usize| -> f64 {
        if lag == 0 || lag >= envelope.len() {
            return 0.0;
        }
        let mut sum = 0.0;
        for i in 0..envelope.len() - lag {
            sum += envelope[i] * envelope[i + lag];
        }
        sum / zero_lag
    };

    let frames_per_second = sample_rate / hop as f64;
    let min_lag = (frames_per_second * 60.0 / MAX_BPM).floor().max(1.0) as usize;
    let max_lag = ((frames_per_second * 60.0 / MIN_BPM).floor() as usize).min(envelope.len() - 1);
    if max_lag <= min_lag {
        return None;
    }
    let (mut best_lag, mut best_score) = (min_lag, f64::MIN);
    for lag in min_lag..=max_lag {
        let score = autocorr(lag);
        if score > best_score {
            best_score = score;
            best_lag = lag;
        }
    }
    // Fold down a doubled period: when half the lag correlates almost
    // as strongly, the true beat is the shorter period (octave-up).
    loop {
        let half = best_lag / 2;
        if half < min_lag || half == 0 {
            break;
        }
        let half_score = (half - 1..=half + 1)
            .filter_map(|lag| (lag >= min_lag).then_some(lag))
            .map(autocorr)
            .fold(f64::MIN, f64::max);
        if half_score >= 0.85 * best_score {
            best_lag = half;
            best_score = half_score;
        } else {
            break;
        }
    }
    if !(best_score >= MIN_CONFIDENCE) {
        return None;
    }
    // Parabolic refinement around the peak lag.
    let refined_lag = if best_lag > min_lag && best_lag < max_lag {
        let before = autocorr(best_lag - 1);
        let at = best_score;
        let after = autocorr(best_lag + 1);
        let denom = before - 2.0 * at + after;
        let offset = if denom.abs() > f64::EPSILON {
            (0.5 * (before - after) / denom).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        best_lag as f64 + offset
    } else {
        best_lag as f64
    };
    if refined_lag <= 0.0 {
        return None;
    }
    let bpm = 60.0 * frames_per_second / refined_lag;
    if !bpm.is_finite() || !(MIN_BPM..=MAX_BPM).contains(&bpm) {
        return None;
    }
    Some(TempoDetection {
        bpm,
        confidence: best_score.clamp(0.0, 1.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click_track(sample_rate: f64, bpm: f64, seconds: f64) -> Vec<f32> {
        let total = (sample_rate * seconds) as usize;
        let beat = sample_rate * 60.0 / bpm;
        let click_len = (sample_rate * 0.03) as usize;
        let mut samples = vec![0.0f32; total];
        let mut position = 0.0f64;
        while (position as usize) < total {
            let start = position as usize;
            for i in 0..click_len {
                if start + i >= total {
                    break;
                }
                let decay = (-(i as f64) / (sample_rate * 0.008)).exp();
                // Deterministic pseudo-noise burst so RMS clearly rises.
                let noise = ((i * 37 + 11) % 13) as f32 / 13.0 - 0.5;
                samples[start + i] = (0.9 * decay as f32) * (0.5 + noise);
            }
            position += beat;
        }
        samples
    }

    #[test]
    fn detects_steady_click_tempos() {
        for (bpm, seconds) in [(120.0, 8.0), (90.0, 10.0), (174.0, 8.0)] {
            let track = click_track(48_000.0, bpm, seconds);
            let detected = detect_tempo(&track, 48_000.0)
                .unwrap_or_else(|| panic!("{bpm} BPM clicks must detect"));
            assert!(
                (detected.bpm - bpm).abs() <= 2.0,
                "{bpm} BPM expected, got {} (confidence {})",
                detected.bpm,
                detected.confidence
            );
            assert!(
                detected.confidence > 0.5,
                "confidence too low: {detected:?}"
            );
        }
    }

    #[test]
    fn rates_outside_the_shared_range_are_refused_before_detection() {
        // Out-of-range rates are refused up front (the existing `None`)
        // instead of estimating a tempo at a rate the shared admission
        // range excludes; in-range detection is pinned by
        // `detects_steady_click_tempos`.
        let track = click_track(48_000.0, 120.0, 8.0);
        for rejected in [
            0.0, -1.0, 100.0, 4_000.0, 7_999.9, 384_000.1, 1.0e9, f64::NAN, f64::INFINITY,
        ] {
            assert_eq!(
                detect_tempo(&track, rejected),
                None,
                "rate {rejected} must be refused"
            );
        }
        // The shared floor itself still detects.
        let floor_track = click_track(8_000.0, 120.0, 8.0);
        let detected =
            detect_tempo(&floor_track, 8_000.0).expect("the 8 kHz floor must still detect");
        assert!(
            (detected.bpm - 120.0).abs() <= 2.0,
            "bpm {}",
            detected.bpm
        );
    }

    #[test]
    fn rejects_silence_tone_and_short_input() {
        assert_eq!(detect_tempo(&vec![0.0; 48_000 * 4], 48_000.0), None);
        let tone: Vec<f32> = (0..48_000 * 4)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin() * 0.5)
            .collect();
        assert_eq!(detect_tempo(&tone, 48_000.0), None);
        assert_eq!(detect_tempo(&[0.5; 4800], 48_000.0), None);
        assert_eq!(detect_tempo(&[], 0.0), None);
    }
}
