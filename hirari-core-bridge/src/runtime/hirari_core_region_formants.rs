impl HirariCore {
    /// Estimates the strongest formant peak (Hz) of every VariAudio note
    /// segment in an audio region from its source audio. v1 supports
    /// unwarped, unreversed regions; warped/reversed regions and regions
    /// without note segments answer with a stable error code.
    pub fn region_audio_note_formants_json(&self, tid: u32, rid: u32) -> String {
        if tid == 0 || rid == 0 {
            return r#"{"ok":false,"code":"no_region"}"#.to_owned();
        }
        let Some(engine) = self.engine_opt() else {
            return r#"{"ok":false,"code":"engine_unavailable"}"#.to_owned();
        };
        let Ok(layout) = serde_json::from_str::<serde_json::Value>(&self.get_project_layout_json())
        else {
            return r#"{"ok":false,"code":"no_region"}"#.to_owned();
        };
        let Some(region) = layout
            .as_array()
            .and_then(|tracks| {
                tracks.iter().find(|track| {
                    track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
                })
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| {
                regions.iter().find(|region| {
                    region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(rid))
                })
            })
        else {
            return r#"{"ok":false,"code":"no_region"}"#.to_owned();
        };
        let reverse = region
            .get("reverse")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let warp_markers = region
            .get("warp_markers")
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len);
        if reverse || warp_markers != 0 {
            return r#"{"ok":false,"code":"unsupported_region"}"#.to_owned();
        }
        let source_rate = engine.get_region_sample_rate(tid, rid);
        if !crate::dsp_limits::is_supported_sample_rate(source_rate) {
            return r#"{"ok":false,"code":"unsupported_region"}"#.to_owned();
        }
        let channels = engine.get_region_channel_count(tid, rid);
        if channels == 0 || channels > 32 {
            return r#"{"ok":false,"code":"region_audio_read_failed"}"#.to_owned();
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
            return r#"{"ok":false,"code":"region_silent"}"#.to_owned();
        }
        let Some(segments) = region
            .get("audio_note_segments")
            .and_then(serde_json::Value::as_array)
        else {
            return r#"{"ok":false,"code":"no_note_segments"}"#.to_owned();
        };
        if segments.is_empty() {
            return r#"{"ok":false,"code":"no_note_segments"}"#.to_owned();
        }
        let mut after = Vec::with_capacity(segments.len());
        for segment in segments {
            let start_seconds = segment
                .get("start")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let end_seconds = segment
                .get("end")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            if !start_seconds.is_finite()
                || !end_seconds.is_finite()
                || end_seconds <= start_seconds
            {
                continue;
            }
            let start_rel = (start_seconds * source_rate).round().max(0.0) as u64;
            let end_rel = (end_seconds * source_rate)
                .round()
                .clamp(0.0, source_span as f64) as u64;
            if end_rel <= start_rel {
                continue;
            }
            let span = (end_rel - start_rel).min(8_192);
            let center = start_rel + (end_rel - start_rel - span) / 2;
            let read_start = source_offset.saturating_add(center);
            let interleaved = engine.get_region_audio_interleaved_range(
                tid,
                rid,
                read_start,
                span as u32,
                channels,
            );
            if interleaved.len() != span as usize * channels as usize {
                return r#"{"ok":false,"code":"region_audio_read_failed"}"#.to_owned();
            }
            let mut mono = vec![0.0_f32; span as usize];
            for frame in 0..span as usize {
                let mut sum = 0.0_f32;
                let mut count = 0u32;
                for channel in 0..channels as usize {
                    let sample = interleaved[frame * channels as usize + channel];
                    if sample.is_finite() {
                        sum += sample;
                        count += 1;
                    }
                }
                mono[frame] = if count > 0 { sum / count as f32 } else { 0.0 };
            }
            let Some(formant_hz) =
                crate::formant_detector::estimate_formant_hz(&mono, source_rate, 250.0, 4_000.0)
            else {
                continue;
            };
            after.push(serde_json::json!({
                "start_seconds": start_seconds,
                "end_seconds": end_seconds,
                "detected_pitch_cents": segment
                    .get("detected_pitch_cents")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                "formant_hz": formant_hz,
            }));
        }
        if after.is_empty() {
            return r#"{"ok":false,"code":"formant_analysis_failed"}"#.to_owned();
        }
        serde_json::json!({
            "ok": true,
            "track_id": tid,
            "region_id": rid,
            "segments": after,
        })
        .to_string()
    }
}

#[cfg(test)]
mod region_formant_view_tests {
    use super::*;

    fn write_vowel_wav(path: &std::path::Path, formant_hz: f64, frames: u32) {
        let sample_rate = 48_000.0_f64;
        let mut amplitudes = Vec::new();
        let mut amplitude_sum = 0.0_f64;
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
            let mut sample = 0.0_f64;
            for (frequency, amplitude) in &amplitudes {
                sample += amplitude * (2.0 * std::f64::consts::PI * frequency * time).sin();
            }
            let pcm = (sample / amplitude_sum * 0.8 * 32_767.0) as i16;
            wav.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(path, wav).expect("vowel wav must be writable");
    }

    #[test]
    fn region_formant_view_measures_note_segment_formants() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-formant-view-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_vowel_wav(&path, 800.0, 9_600);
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
        assert!(core.set_region_audio_note_segment(track, region, 0.0, 0.2, 0.0, 0.0));

        let view: serde_json::Value =
            serde_json::from_str(&core.region_audio_note_formants_json(track, region))
                .expect("formant view JSON");
        assert_eq!(view["ok"], true);
        let segments = view["segments"].as_array().expect("segments");
        assert_eq!(segments.len(), 1);
        let formant_hz = segments[0]["formant_hz"].as_f64().expect("formant Hz");
        assert!(
            (formant_hz - 800.0).abs() < 140.0,
            "formant {formant_hz} Hz"
        );

        let missing: serde_json::Value =
            serde_json::from_str(&core.region_audio_note_formants_json(track, 0))
                .expect("formant view JSON");
        assert_eq!(missing["code"], "no_region");
        let _ = std::fs::remove_file(&path);
    }
}
