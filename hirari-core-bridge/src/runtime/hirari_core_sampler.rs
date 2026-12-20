pub(crate) struct SamplerState {
    samples: Vec<f32>,
    source_rate: f64,
    root_pitch: u8,
    root_detected: bool,
    name: String,
}

impl SamplerState {
    pub(crate) fn new() -> Self {
        Self {
            samples: Vec::new(),
            source_rate: 48_000.0,
            root_pitch: 60,
            root_detected: false,
            name: String::new(),
        }
    }
}

const SAMPLER_NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

fn sampler_note_name(pitch: u8) -> String {
    format!(
        "{}{}",
        SAMPLER_NOTE_NAMES[(pitch % 12) as usize],
        i32::from(pitch) / 12 - 1
    )
}

fn sampler_error_json(code: &str) -> String {
    serde_json::json!({"ok": false, "code": code}).to_string()
}

impl HirariCore {
    /// Loads one audio region's source into the sampler pad and detects
    /// its root pitch. Warped regions are refused (v1); the first
    /// 1,048,576 source frames are loaded when the region is longer.
    pub fn sampler_load_region_json(&self, track_id: u32, region_id: u32) -> String {
        if track_id == 0 || region_id == 0 {
            return sampler_error_json("no_region");
        }
        let Some(engine) = self.engine_opt() else {
            return sampler_error_json("engine_unavailable");
        };
        let Ok(layout) = serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return sampler_error_json("no_region");
        };
        let Some(region) = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(track_id))
                })
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| {
                regions.iter().find(|region| {
                    region.get("id").and_then(serde_json::Value::as_u64)
                        == Some(u64::from(region_id))
                })
            })
        else {
            return sampler_error_json("no_region");
        };
        let name = region
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Region")
            .to_owned();
        let reverse = region
            .get("reverse")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let warp_markers = region
            .get("warp_markers")
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len);
        if warp_markers != 0 {
            return sampler_error_json("unsupported_region");
        }
        let source_rate = engine.get_region_sample_rate(track_id, region_id);
        if !crate::dsp_limits::is_supported_sample_rate(source_rate) {
            return sampler_error_json("unsupported_region");
        }
        let channels = engine.get_region_channel_count(track_id, region_id);
        if channels == 0 || channels > 32 {
            return sampler_error_json("region_audio_read_failed");
        }
        let source_offset = region
            .get("source_offset")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let source_span = region
            .get("source_length")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if source_span == 0 {
            return sampler_error_json("region_silent");
        }
        const MAX_SAMPLER_FRAMES: u64 = 1_048_576;
        let frames = source_span.min(MAX_SAMPLER_FRAMES) as u32;
        let interleaved = engine.get_region_audio_interleaved_range(
            track_id,
            region_id,
            source_offset,
            frames,
            channels,
        );
        if interleaved.len() != frames as usize * channels as usize {
            return sampler_error_json("region_audio_read_failed");
        }
        let mut samples = vec![0.0_f32; frames as usize];
        for frame in 0..frames as usize {
            let mut sum = 0.0_f32;
            let mut count = 0u32;
            for channel in 0..channels as usize {
                let sample = interleaved[frame * channels as usize + channel];
                if sample.is_finite() {
                    sum += sample;
                    count += 1;
                }
            }
            samples[frame] = if count > 0 { sum / count as f32 } else { 0.0 };
        }
        if reverse {
            samples.reverse();
        }
        if samples.iter().all(|sample| sample.abs() < 1.0e-7) {
            return sampler_error_json("region_silent");
        }
        let detector = crate::pitch_detector::PitchDetectorEngine::new(source_rate);
        let frequency = detector.estimate_frequency(&samples);
        let root_detected = frequency.is_finite() && frequency > 0.0;
        let root_pitch = if root_detected {
            crate::pitch_detector::PitchDetectorEngine::frequency_to_midi(frequency)
        } else {
            60
        };
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        *state = SamplerState {
            samples,
            source_rate,
            root_pitch,
            root_detected,
            name: name.clone(),
        };
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "region_id": region_id,
            "name": name,
            "frames": frames,
            "source_rate": source_rate,
            "root_pitch": root_pitch,
            "root_name": sampler_note_name(root_pitch),
            "root_detected": root_detected,
            "frequency_hz": if root_detected { frequency } else { 0.0 },
        })
        .to_string()
    }

    pub fn sampler_state_json(&self) -> String {
        let Ok(state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        if state.samples.is_empty() {
            return serde_json::json!({
                "ok": true,
                "loaded": false,
                "frames": 0,
                "source_rate": state.source_rate,
                "root_pitch": state.root_pitch,
                "root_name": sampler_note_name(state.root_pitch),
                "root_detected": false,
                "name": "",
            })
            .to_string();
        }
        serde_json::json!({
            "ok": true,
            "loaded": true,
            "frames": state.samples.len(),
            "source_rate": state.source_rate,
            "root_pitch": state.root_pitch,
            "root_name": sampler_note_name(state.root_pitch),
            "root_detected": state.root_detected,
            "name": state.name,
        })
        .to_string()
    }

    /// Plays the loaded sampler sample at the requested note by
    /// resampling it relative to the detected root pitch, then triggers
    /// the engine's preview sampler.
    pub fn sampler_trigger_note_json(&self, pitch: u8) -> String {
        let (samples, source_rate, root_pitch, name) = {
            let Ok(state) = self.sampler.lock() else {
                return sampler_error_json("sampler_unavailable");
            };
            if state.samples.is_empty() {
                return sampler_error_json("not_loaded");
            }
            (
                state.samples.clone(),
                state.source_rate,
                state.root_pitch,
                state.name.clone(),
            )
        };
        let ratio = 2.0_f64.powf((f64::from(pitch) - f64::from(root_pitch)) / 12.0);
        if !ratio.is_finite() || ratio <= 0.0 {
            return sampler_error_json("invalid_pitch");
        }
        let output_len = ((samples.len() as f64) / ratio).ceil() as usize;
        if output_len == 0 {
            return sampler_error_json("empty_sample");
        }
        const MAX_OUTPUT_FRAMES: usize = 2_097_152;
        let output_len = output_len.min(MAX_OUTPUT_FRAMES);
        let mut pitched = Vec::with_capacity(output_len);
        let mut cursor = 0.0_f64;
        let last = samples.len() - 1;
        for _ in 0..output_len {
            let index = cursor as usize;
            if index > last {
                break;
            }
            let a = samples[index];
            let b = samples.get(index + 1).copied().unwrap_or(a);
            let fraction = (cursor - index as f64) as f32;
            pitched.push(a + (b - a) * fraction);
            cursor += ratio;
        }
        if pitched.is_empty() {
            return sampler_error_json("empty_sample");
        }
        let Some(engine) = self.engine_opt() else {
            return sampler_error_json("engine_unavailable");
        };
        engine.set_preview_sample(&pitched, source_rate);
        engine.trigger_preview_sample();
        serde_json::json!({
            "ok": true,
            "pitch": pitch,
            "note_name": sampler_note_name(pitch),
            "root_pitch": root_pitch,
            "root_name": sampler_note_name(root_pitch),
            "name": name,
            "frames": pitched.len(),
        })
        .to_string()
    }

    pub fn sampler_clear_json(&self) -> String {
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        *state = SamplerState::new();
        serde_json::json!({"ok": true, "loaded": false}).to_string()
    }
}

#[cfg(test)]
mod sampler_tests {
    use super::*;

    fn write_sine_wav(path: &std::path::Path, frequency: f64, frames: u32) {
        let sample_rate = 48_000.0_f64;
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for frame in 0..frames {
            let time = f64::from(frame) / sample_rate;
            let sample = (2.0 * std::f64::consts::PI * frequency * time).sin() * 0.6;
            let pcm = (sample * 32_767.0) as i16;
            wav.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(path, wav).expect("sampler wav must be writable");
    }

    #[test]
    fn sampler_loads_a_region_detects_the_root_and_triggers_pitched_notes() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-pad-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 0.0));
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let region = layout
            .as_array()
            .and_then(|tracks| tracks.first())
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| regions.first())
            .and_then(|region| region.get("id"))
            .and_then(serde_json::Value::as_u64)
            .expect("region id") as u32;

        let loaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(loaded["ok"], true, "{loaded}");
        assert_eq!(loaded["root_pitch"], 69);
        assert_eq!(loaded["root_name"], "A4");
        assert_eq!(loaded["root_detected"], true);
        assert_eq!(loaded["frames"], 4_800);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["loaded"], true);
        assert_eq!(state["root_name"], "A4");

        let octave_up: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(81)).expect("trigger JSON");
        assert_eq!(octave_up["ok"], true, "{octave_up}");
        assert_eq!(octave_up["note_name"], "A5");
        assert_eq!(octave_up["frames"], 2_400);
        let octave_down: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(57)).expect("trigger JSON");
        assert_eq!(octave_down["ok"], true, "{octave_down}");
        assert_eq!(octave_down["note_name"], "A3");
        assert_eq!(octave_down["frames"], 9_600);

        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&core.sampler_clear_json()).expect("clear")
                ["loaded"],
            false
        );
        let not_loaded: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(not_loaded["code"], "not_loaded");
        let missing: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, 0)).expect("load JSON");
        assert_eq!(missing["code"], "no_region");
        let _ = std::fs::remove_file(&path);
    }
}
