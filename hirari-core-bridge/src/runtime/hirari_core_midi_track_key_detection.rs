/// Krumhansl-Schmuckler key estimation over one MIDI track's scheduled
/// notes. The returned JSON names the best-correlated major or minor key,
/// its root pitch class, scale type index (0 major, 1 minor), rounded
/// correlation confidence, and the note count used as evidence.
impl HirariCore {
    pub fn detect_key_from_midi_track_json(&self, track_id: u32) -> String {
        if track_id == 0 {
            return serde_json::json!({
                "ok": false,
                "code": "invalid_track_id",
                "retryable": false,
            })
            .to_string();
        }
        let Ok(notes) = self.scheduled_midi_notes.lock() else {
            return serde_json::json!({
                "ok": false,
                "code": "midi_state_unavailable",
                "retryable": true,
            })
            .to_string();
        };
        let mut histogram = [0.0f64; 12];
        let mut note_count = 0usize;
        for note in notes.iter().filter(|note| note.track_id == track_id) {
            if note.validate().is_err() {
                continue;
            }
            let weight = note.length_samples.max(1) as f64;
            if !weight.is_finite() || weight <= 0.0 {
                continue;
            }
            histogram[(note.pitch % 12) as usize] += weight;
            note_count += 1;
        }
        drop(notes);
        if note_count == 0 {
            return serde_json::json!({
                "ok": false,
                "code": "midi_notes_not_found",
                "retryable": false,
                "track_id": track_id,
            })
            .to_string();
        }
        let detected = detect_key_from_pitch_class_histogram(&histogram);
        serde_json::json!({
            "ok": true,
            "operation": "detect_key_from_midi_track",
            "track_id": track_id,
            "root": detected.root,
            "scale_type": detected.scale_type,
            "scale": if detected.scale_type == 0 { "major" } else { "minor" },
            "confidence": (detected.correlation * 1000.0).round() / 1000.0,
            "notes": note_count,
        })
        .to_string()
    }
}

const KEY_MAJOR_PROFILE: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const KEY_MINOR_PROFILE: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

struct DetectedKey {
    root: i32,
    scale_type: u32,
    correlation: f64,
}

fn key_histogram_correlation(histogram: &[f64; 12], profile: &[f64; 12], root: usize) -> f64 {
    let mut sx = 0.0f64;
    let mut sy = 0.0f64;
    let mut sxx = 0.0f64;
    let mut syy = 0.0f64;
    let mut sxy = 0.0f64;
    for pitch_class in 0..12usize {
        let h = histogram[pitch_class];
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
    if denominator <= 1e-12 {
        0.0
    } else {
        numerator / denominator
    }
}

fn detect_key_from_pitch_class_histogram(histogram: &[f64; 12]) -> DetectedKey {
    let mut best = DetectedKey {
        root: 0,
        scale_type: 0,
        correlation: f64::NEG_INFINITY,
    };
    for root in 0..12usize {
        for (scale_type, profile) in [
            (0u32, &KEY_MAJOR_PROFILE),
            (1u32, &KEY_MINOR_PROFILE),
        ] {
            let correlation = key_histogram_correlation(histogram, profile, root);
            if correlation > best.correlation {
                best = DetectedKey {
                    root: root as i32,
                    scale_type,
                    correlation,
                };
            }
        }
    }
    best
}
