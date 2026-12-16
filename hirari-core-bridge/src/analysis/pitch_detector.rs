pub struct PitchDetectorEngine {
    pub sample_rate: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct DetectedPitchSegment {
    pub start_sample: u64,
    pub end_sample: u64,
    pub midi_note: u8,
    pub frequency_hz: f32,
    pub confidence: f32,
}

impl PitchDetectorEngine {
    pub fn new(sample_rate: f64) -> Self {
        Self { sample_rate }
    }

    /// INDUSTRIAL: Estimates the fundamental frequency (Hz) of an audio block.
    pub fn estimate_frequency(&self, buffer: &[f32]) -> f32 {
        let size = buffer.len();
        if size < 512 || !crate::dsp_limits::is_supported_sample_rate(self.sample_rate) {
            return 0.0;
        }

        // Normalized autocorrelation over the musical range. Selecting the
        // strongest correlation (rather than the first local peak) avoids the
        // common octave-up error on harmonic-rich vocals and instruments.
        let max_lag = (size / 2).min((self.sample_rate / 20.0) as usize);
        let min_lag = ((self.sample_rate / 2_000.0) as usize).max(2);
        if min_lag >= max_lag {
            return 0.0;
        }
        let usable = size - max_lag;
        let mut best_lag = 0usize;
        let mut best_score = 0.0f64;
        let mut scores = vec![0.0f64; max_lag + 1];
        for lag in min_lag..=max_lag {
            let mut cross = 0.0f64;
            let mut e0 = 0.0f64;
            let mut e1 = 0.0f64;
            for i in 0..usable {
                let a = buffer[i] as f64;
                let b = buffer[i + lag] as f64;
                if a.is_finite() && b.is_finite() {
                    cross += a * b;
                    e0 += a * a;
                    e1 += b * b;
                }
            }
            if e0 > 1.0e-12 && e1 > 1.0e-12 {
                let score = cross / (e0 * e1).sqrt();
                scores[lag] = score;
                if score > best_score {
                    best_score = score;
                    best_lag = lag;
                }
            }
        }
        if best_lag == 0 || best_score < 0.2 {
            return 0.0;
        }

        // Prefer the first strong local maximum. Long frames can make a
        // subharmonic marginally stronger because of window alignment.
        let acceptance = best_score * 0.80;
        for lag in (min_lag + 1)..max_lag {
            if scores[lag] >= acceptance
                && scores[lag] >= scores[lag - 1]
                && scores[lag] >= scores[lag + 1]
            {
                best_lag = lag;
                best_score = scores[lag];
                break;
            }
        }

        // Sub-sample peak interpolation improves cents-level stability.
        let score_at = |lag: usize| -> f64 {
            let mut cross = 0.0f64;
            let mut e0 = 0.0f64;
            let mut e1 = 0.0f64;
            for i in 0..usable {
                let a = buffer[i] as f64;
                let b = buffer[i + lag] as f64;
                if a.is_finite() && b.is_finite() {
                    cross += a * b;
                    e0 += a * a;
                    e1 += b * b;
                }
            }
            if e0 > 1.0e-12 && e1 > 1.0e-12 {
                cross / (e0 * e1).sqrt()
            } else {
                0.0
            }
        };
        let left = if best_lag > min_lag {
            score_at(best_lag - 1)
        } else {
            best_score
        };
        let right = if best_lag < max_lag {
            score_at(best_lag + 1)
        } else {
            best_score
        };
        let denom = left - 2.0 * best_score + right;
        let offset = if denom.abs() > 1.0e-12 {
            0.5 * (left - right) / denom
        } else {
            0.0
        };
        self.sample_rate as f32 / (best_lag as f64 + offset.clamp(-0.5, 0.5)) as f32
    }

    /// Detects stable note regions for a VariAudio-style editor. Frames are
    /// overlapped, low-energy/uncertain frames are ignored, and adjacent
    /// frames with the same quantized note are merged deterministically.
    pub fn detect_segments(
        &self,
        buffer: &[f32],
        frame_size: usize,
        hop_size: usize,
    ) -> Vec<DetectedPitchSegment> {
        if frame_size < 512
            || hop_size == 0
            || buffer.len() < frame_size
            || !self.audit_pitch_detector()
        {
            return Vec::new();
        }
        let mut segments: Vec<DetectedPitchSegment> = Vec::new();
        let mut frame_start = 0usize;
        while frame_start + frame_size <= buffer.len() {
            let frame = &buffer[frame_start..frame_start + frame_size];
            let energy = (frame
                .iter()
                .map(|sample| {
                    if sample.is_finite() {
                        *sample as f64 * *sample as f64
                    } else {
                        0.0
                    }
                })
                .sum::<f64>()
                / frame_size as f64)
                .sqrt() as f32;
            let frequency = if energy > 1e-5 {
                self.estimate_frequency(frame)
            } else {
                0.0
            };
            if frequency.is_finite() && frequency >= 20.0 {
                let midi = Self::frequency_to_midi(frequency);
                let confidence = energy.min(1.0).clamp(0.0, 1.0);
                let start = frame_start as u64;
                let end = (frame_start + frame_size) as u64;
                if let Some(last) = segments.last_mut() {
                    if last.midi_note == midi
                        && start <= last.end_sample.saturating_add(hop_size as u64)
                    {
                        last.end_sample = end;
                        last.frequency_hz = (last.frequency_hz + frequency) * 0.5;
                        last.confidence = (last.confidence + confidence) * 0.5;
                    } else {
                        segments.push(DetectedPitchSegment {
                            start_sample: start,
                            end_sample: end,
                            midi_note: midi,
                            frequency_hz: frequency,
                            confidence,
                        });
                    }
                } else {
                    segments.push(DetectedPitchSegment {
                        start_sample: start,
                        end_sample: end,
                        midi_note: midi,
                        frequency_hz: frequency,
                        confidence,
                    });
                }
            }
            frame_start = frame_start.saturating_add(hop_size);
        }
        segments
    }

    /// INDUSTRIAL: Converts Frequency to nearest MIDI Note.
    pub fn frequency_to_midi(freq: f32) -> u8 {
        if !freq.is_finite() || freq < 10.0 {
            return 0;
        }
        (12.0 * (freq / 440.0).log2() + 69.0)
            .round()
            .clamp(0.0, 127.0) as u8
    }

    /// INDUSTRIAL: Performs a forensic audit of the project-wide Pitch Detector state.
    pub fn audit_pitch_detector(&self) -> bool {
        // INDUSTRIAL: Implementation of forensic Pitch Detector auditing logic.
        // The same shared supported-rate range (dsp_limits, 8_000..=384_000 Hz)
        // that the sibling analysis engines gate on; a merely positive rate
        // passed an audit the project validators refuse.
        crate::dsp_limits::is_supported_sample_rate(self.sample_rate)
    }
}

/// Compatibility implementation for the native `PitchDetector` API. It keeps
/// its original mean-centered raw autocorrelation semantics while moving the
/// sample loop out of C++.
pub fn estimate_frequency_native(buffer: &[f32], sample_rate: f64) -> f32 {
    let size = buffer.len();
    if size < 3 || !crate::dsp_limits::is_supported_sample_rate(sample_rate) {
        return 0.0;
    }
    let mean = buffer
        .iter()
        .filter(|sample| sample.is_finite())
        .map(|sample| f64::from(*sample))
        .sum::<f64>()
        / size as f64;
    let energy = buffer
        .iter()
        .filter(|sample| sample.is_finite())
        .map(|sample| {
            let value = f64::from(*sample) - mean;
            value * value
        })
        .sum::<f64>();
    if energy <= 1.0e-12 {
        return 0.0;
    }
    let min_lag = ((sample_rate / 2000.0) as usize).max(2);
    let max_lag = (size - 1).min((sample_rate / 20.0) as usize);
    if min_lag >= max_lag {
        return 0.0;
    }
    let mut best = -1.0f64;
    let mut best_lag = 0usize;
    for lag in min_lag..=max_lag {
        let mut correlation = 0.0f64;
        for index in lag..size {
            let current = buffer[index];
            let previous = buffer[index - lag];
            if current.is_finite() && previous.is_finite() {
                correlation += (f64::from(current) - mean) * (f64::from(previous) - mean);
            }
        }
        if correlation > best {
            best = correlation;
            best_lag = lag;
        }
    }
    if best_lag == 0 {
        0.0
    } else {
        (sample_rate / best_lag as f64) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::{estimate_frequency_native, PitchDetectorEngine};

    #[test]
    fn detects_sustained_pitch_segments() {
        let engine = PitchDetectorEngine::new(48_000.0);
        let buffer: Vec<f32> = (0..4096)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin())
            .collect();
        let segments = engine.detect_segments(&buffer, 1024, 512);
        assert!(!segments.is_empty());
        assert!(segments.iter().all(|segment| segment.midi_note == 69));
    }

    #[test]
    fn normalized_autocorrelation_tracks_fundamental_without_octave_error() {
        let engine = PitchDetectorEngine::new(48_000.0);
        let buffer: Vec<f32> = (0..4096)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                (2.0 * std::f32::consts::PI * 110.0 * t).sin()
                    + 0.8 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
                    + 0.4 * (2.0 * std::f32::consts::PI * 330.0 * t).sin()
            })
            .collect();
        let detected = engine.estimate_frequency(&buffer);
        assert!((detected - 110.0).abs() < 1.0, "detected {detected}");
    }

    #[test]
    fn pitch_detector_gates_follow_the_shared_sample_rate_range() {
        // Every sibling analysis engine gates on dsp_limits'
        // 8_000..=384_000 Hz range; the pitch detector used to accept any
        // positive rate in its audit and in both estimates, so a state the
        // project validators refuse still passed `audit_pitch_detector` and
        // ran autocorrelation lag math for an unsupported rate.
        for accepted in [8_000.0, 44_100.0, 48_000.0, 384_000.0] {
            let engine = PitchDetectorEngine::new(accepted);
            assert!(engine.audit_pitch_detector(), "rate {accepted}");
        }
        let buffer: Vec<f32> = (0..4096)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 8_000.0).sin())
            .collect();
        let in_range = PitchDetectorEngine::new(8_000.0);
        assert!(in_range.estimate_frequency(&buffer) > 400.0);
        assert!(estimate_frequency_native(&buffer, 8_000.0) > 400.0);
        for rejected in [0.0, -1.0, 1.0, 7_999.0, 384_001.0, f64::NAN, f64::INFINITY] {
            let engine = PitchDetectorEngine::new(rejected);
            assert!(!engine.audit_pitch_detector(), "rate {rejected:?}");
            assert_eq!(
                engine.estimate_frequency(&buffer),
                0.0,
                "engine estimate must refuse rate {rejected:?}"
            );
            assert_eq!(
                estimate_frequency_native(&buffer, rejected),
                0.0,
                "native estimate must refuse rate {rejected:?}"
            );
        }
    }
}
