//! Formant peak estimation for VariAudio note segments.
//!
//! The note/formant editors store formant *offsets*; this detector gives the
//! strongest spectral-envelope peak of a segment in Hz so a formant view can
//! show what is actually being edited. It averages the segment's channels,
//! takes one Hann-windowed centre frame, computes the log power spectrum,
//! low-quefrency cepstral lifters it (order 16) to remove the harmonic
//! comb, and finds the interpolated peak inside the requested band.

use crate::fft::FftPlan;

const MAX_FORMANT_SAMPLES: usize = 4096;
const LIFTER_ORDER: usize = 128;

/// Estimates the strongest formant peak of `samples` inside
/// `min_hz..=max_hz`. Returns `None` for empty input, an unsupported
/// sample rate, invalid bounds, silence, or a degenerate spectrum.
pub fn estimate_formant_hz(
    samples: &[f32],
    sample_rate: f64,
    min_hz: f64,
    max_hz: f64,
) -> Option<f32> {
    if samples.is_empty()
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        || !min_hz.is_finite()
        || !max_hz.is_finite()
        || min_hz <= 0.0
        || max_hz <= min_hz
        || max_hz >= sample_rate * 0.5
    {
        return None;
    }
    let window_len = samples.len().min(MAX_FORMANT_SAMPLES);
    if window_len < 128 {
        return None;
    }
    let start = (samples.len() - window_len) / 2;
    let mut mean = 0.0_f64;
    let mut finite = 0usize;
    for sample in &samples[start..start + window_len] {
        if sample.is_finite() {
            mean += f64::from(*sample);
            finite += 1;
        }
    }
    if finite < window_len / 2 {
        return None;
    }
    mean /= finite as f64;
    let mut fft_size = 1usize;
    while fft_size < window_len * 2 {
        fft_size <<= 1;
    }
    let fft = FftPlan::new(fft_size)?;
    let mut real = vec![0.0_f32; fft_size];
    let mut imag = vec![0.0_f32; fft_size];
    for index in 0..window_len {
        let sample = samples[start + index];
        let value = if sample.is_finite() {
            f64::from(sample) - mean
        } else {
            0.0
        };
        let hann =
            0.5 - 0.5 * (2.0 * std::f64::consts::PI * index as f64 / (window_len - 1) as f64).cos();
        real[index] = (value * hann) as f32;
    }
    fft.forward(&mut real, &mut imag);
    let mut max_power = 0.0_f64;
    for bin in 0..fft_size {
        let power = f64::from(real[bin]) * f64::from(real[bin])
            + f64::from(imag[bin]) * f64::from(imag[bin]);
        if power.is_finite() && power > max_power {
            max_power = power;
        }
        real[bin] = (power + 1.0e-12).ln() as f32;
        imag[bin] = 0.0;
    }
    if max_power <= 1.0e-12 {
        return None;
    }
    fft.inverse(&mut real, &mut imag);
    let lifter = LIFTER_ORDER.min(fft_size / 4);
    for bin in lifter + 1..fft_size - lifter {
        real[bin] = 0.0;
        imag[bin] = 0.0;
    }
    imag.fill(0.0);
    fft.forward(&mut real, &mut imag);
    let low = ((min_hz * fft_size as f64 / sample_rate).ceil() as usize).max(1);
    let high = ((max_hz * fft_size as f64 / sample_rate).floor() as usize).min(fft_size / 2 - 2);
    if low >= high {
        return None;
    }
    // Pick the strongest interior local maximum so a monotone low-frequency
    // spectral tilt cannot win; a flat envelope falls back to the band max.
    let mut peak = None;
    let mut peak_value = f64::NEG_INFINITY;
    for bin in low + 1..high {
        let left = f64::from(real[bin - 1]);
        let value = f64::from(real[bin]);
        let right = f64::from(real[bin + 1]);
        if value.is_finite() && value >= left && value >= right && value > peak_value {
            peak_value = value;
            peak = Some(bin);
        }
    }
    let peak = match peak {
        Some(peak) => peak,
        None => {
            let mut best = low;
            let mut best_value = f64::NEG_INFINITY;
            for bin in low..=high {
                let value = f64::from(real[bin]);
                if value.is_finite() && value > best_value {
                    best_value = value;
                    best = bin;
                }
            }
            peak_value = best_value;
            best
        }
    };
    if !peak_value.is_finite() {
        return None;
    }
    let mut refined = peak as f64;
    if peak > low && peak < high {
        let left = f64::from(real[peak - 1]);
        let center = peak_value;
        let right = f64::from(real[peak + 1]);
        let denominator = left - 2.0 * center + right;
        if denominator.is_finite() && denominator.abs() > 1.0e-12 {
            refined += 0.5 * (left - right) / denominator;
        }
    }
    let hz = refined * sample_rate / fft_size as f64;
    hz.is_finite().then_some(hz as f32)
}

#[cfg(test)]
mod formant_detector_tests {
    use super::*;

    fn vowel(formant_hz: f64, sample_rate: f64, frames: usize) -> Vec<f32> {
        let mut samples = Vec::with_capacity(frames);
        let mut amplitude_sum = 0.0_f64;
        let mut amplitudes = Vec::new();
        for harmonic in 1..80 {
            let frequency = 100.0 * harmonic as f64;
            if frequency >= sample_rate * 0.45 {
                break;
            }
            let distance = (frequency - formant_hz) / 140.0;
            let amplitude = (-0.5 * distance * distance).exp() / (harmonic as f64).powf(0.3);
            amplitude_sum += amplitude;
            amplitudes.push((frequency, amplitude));
        }
        for frame in 0..frames {
            let time = frame as f64 / sample_rate;
            let mut sample = 0.0_f64;
            for (frequency, amplitude) in &amplitudes {
                sample += amplitude * (2.0 * std::f64::consts::PI * frequency * time).sin();
            }
            samples.push((sample / amplitude_sum * 0.8) as f32);
        }
        samples
    }

    #[test]
    fn formant_estimator_finds_the_spectral_envelope_peak() {
        let first = vowel(800.0, 48_000.0, 9_600);
        let hz = estimate_formant_hz(&first, 48_000.0, 250.0, 4_000.0).expect("800 Hz vowel");
        assert!((hz - 800.0).abs() < 120.0, "estimated {hz} Hz");
        let second = vowel(1_800.0, 48_000.0, 9_600);
        let hz = estimate_formant_hz(&second, 48_000.0, 250.0, 4_000.0).expect("1800 Hz vowel");
        assert!((hz - 1_800.0).abs() < 200.0, "estimated {hz} Hz");
    }

    #[test]
    fn formant_estimator_rejects_silence_and_invalid_requests() {
        assert!(estimate_formant_hz(&[], 48_000.0, 250.0, 4_000.0).is_none());
        assert!(estimate_formant_hz(&vec![0.0; 4096], 48_000.0, 250.0, 4_000.0).is_none());
        let tone = vowel(800.0, 48_000.0, 4096);
        assert!(estimate_formant_hz(&tone, 48_000.0, f64::NAN, 4_000.0).is_none());
        assert!(estimate_formant_hz(&tone, 48_000.0, 4_000.0, 250.0).is_none());
        assert!(estimate_formant_hz(&tone, 1_000.0, 250.0, 4_000.0).is_none());
        assert!(estimate_formant_hz(&tone[..100], 48_000.0, 250.0, 4_000.0).is_none());
    }
}
