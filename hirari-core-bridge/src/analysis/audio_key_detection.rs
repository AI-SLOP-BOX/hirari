//! Key detection from decoded region audio.
//!
//! The estimator builds a 12-bin chroma histogram by running windowed
//! Goertzel probes at semitone frequencies across three octaves (MIDI
//! 48..=83), then scores Krumhansl-Schmuckler major/minor profiles
//! against all 24 keys. It is deliberately small and deterministic:
//! good enough for tonal loops and sustained chords, and honest about
//! failure (`None`) for silence or low-confidence material.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioKeyDetection {
    pub root: i32,
    pub scale_type: u32,
    pub confidence: f64,
}

const MAX_ANALYSIS_SECONDS: f64 = 12.0;
const MIN_CONFIDENCE: f64 = 0.2;
const MIN_SEMITONE: u32 = 48;
const MAX_SEMITONE: u32 = 83;

const KEY_MAJOR_PROFILE: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const KEY_MINOR_PROFILE: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

pub fn detect_key_audio(mono: &[f32], sample_rate: f64) -> Option<AudioKeyDetection> {
    if !crate::dsp_limits::is_supported_sample_rate(sample_rate) || mono.len() < 2 {
        return None;
    }
    let max_samples = (MAX_ANALYSIS_SECONDS * sample_rate) as usize;
    let mono = &mono[..mono.len().min(max_samples)];
    let window_len = ((sample_rate * 0.17).round() as usize).clamp(1024, 8192);
    if mono.len() < window_len {
        return None;
    }
    let hop = (window_len / 2).max(1);
    let frames = (mono.len() - window_len) / hop + 1;
    if frames == 0 {
        return None;
    }
    let window: Vec<f64> = (0..window_len)
        .map(|index| {
            0.5 - 0.5
                * (2.0 * std::f64::consts::PI * index as f64 / (window_len - 1) as f64).cos()
        })
        .collect();
    let targets: Vec<(usize, f64)> = (MIN_SEMITONE..=MAX_SEMITONE)
        .map(|midi| {
            let frequency = 440.0 * 2.0f64.powf((midi as f64 - 69.0) / 12.0);
            let omega = 2.0 * std::f64::consts::PI * frequency / sample_rate;
            ((midi % 12) as usize, 2.0 * omega.cos())
        })
        .collect();
    let mut chroma = [0.0f64; 12];
    for frame in 0..frames {
        let slice = &mono[frame * hop..frame * hop + window_len];
        if !slice.iter().any(|sample| sample.is_finite() && sample.abs() > 1.0e-5) {
            continue;
        }
        for &(pitch_class, coefficient) in &targets {
            let mut s1 = 0.0f64;
            let mut s2 = 0.0f64;
            for (index, &sample) in slice.iter().enumerate() {
                let value = if sample.is_finite() {
                    f64::from(sample.clamp(-1.0, 1.0))
                } else {
                    0.0
                };
                let s0 = value * window[index] + coefficient * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            let power = s1 * s1 + s2 * s2 - coefficient * s1 * s2;
            if power.is_finite() && power > 0.0 {
                chroma[pitch_class] += power;
            }
        }
    }
    if chroma.iter().sum::<f64>() <= 1.0e-9 {
        return None;
    }
    let (root, scale_type, confidence) = best_key_for_chroma(&chroma);
    if confidence < MIN_CONFIDENCE {
        return None;
    }
    Some(AudioKeyDetection {
        root,
        scale_type,
        confidence,
    })
}

fn chroma_correlation(chroma: &[f64; 12], profile: &[f64; 12], root: usize) -> f64 {
    let mut sx = 0.0f64;
    let mut sy = 0.0f64;
    let mut sxx = 0.0f64;
    let mut syy = 0.0f64;
    let mut sxy = 0.0f64;
    for pitch_class in 0..12usize {
        let h = chroma[pitch_class];
        let p = profile[(pitch_class + 12 - root) % 12];
        sx += h;
        sy += p;
        sxx += h * h;
        syy += p * p;
        sxy += h * p;
    }
    let n = 12.0f64;
    let numerator = n * sxy - sx * sy;
    let denominator = ((n * sxx - sx * sx) * (n * syy - sy * sy)).sqrt();
    if denominator <= 1.0e-12 {
        0.0
    } else {
        numerator / denominator
    }
}

fn best_key_for_chroma(chroma: &[f64; 12]) -> (i32, u32, f64) {
    let mut best = (0i32, 0u32, f64::NEG_INFINITY);
    for root in 0..12usize {
        for (scale_type, profile) in [
            (0u32, &KEY_MAJOR_PROFILE),
            (1u32, &KEY_MINOR_PROFILE),
        ] {
            let confidence = chroma_correlation(chroma, profile, root);
            if confidence > best.2 {
                best = (root as i32, scale_type, confidence);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_chord(midi_notes: &[u32], sample_rate: f64, seconds: f64) -> Vec<f32> {
        let frames = (sample_rate * seconds) as usize;
        let mut samples = Vec::with_capacity(frames);
        for frame in 0..frames {
            let t = frame as f64 / sample_rate;
            let mut value = 0.0f64;
            for &midi in midi_notes {
                let frequency = 440.0 * 2.0f64.powf((midi as f64 - 69.0) / 12.0);
                value += (2.0 * std::f64::consts::PI * frequency * t).sin();
            }
            samples.push((value / midi_notes.len().max(1) as f64 * 0.4) as f32);
        }
        samples
    }

    #[test]
    fn detects_major_and_minor_triads_and_refuses_silence_or_short_audio() {
        let c_major = sine_chord(&[60, 64, 67], 48_000.0, 1.5);
        let detected = detect_key_audio(&c_major, 48_000.0).expect("C major triad");
        assert_eq!(detected.root, 0);
        assert_eq!(detected.scale_type, 0);
        assert!(detected.confidence > 0.5, "{detected:?}");

        let a_minor = sine_chord(&[57, 60, 64], 48_000.0, 1.5);
        let detected = detect_key_audio(&a_minor, 48_000.0).expect("A minor triad");
        assert_eq!(detected.root, 9);
        assert_eq!(detected.scale_type, 1);
        assert!(detected.confidence > 0.5, "{detected:?}");

        assert!(detect_key_audio(&[], 48_000.0).is_none());
        assert!(detect_key_audio(&vec![0.0f32; 48_000], 48_000.0).is_none());
        assert!(detect_key_audio(&sine_chord(&[60, 64, 67], 44_100.0, 0.1), 44_100.0).is_none());
    }
}
