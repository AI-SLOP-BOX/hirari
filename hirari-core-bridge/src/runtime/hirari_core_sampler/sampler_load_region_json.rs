

impl HirariCore {
    /// Loads one audio region's source into the sampler pad and detects
    /// its root pitch. Warped regions are refused (v1); the first
    /// 1,048,576 source frames are loaded when the region is longer.
    pub fn sampler_load_region_json(&self, track_id: u32, region_id: u32) -> String {
        self.sampler_load_layer_json(0, track_id, region_id)
    }

    /// Loads a region into sampler layer A (0) or B (1). Each layer
    /// keeps its own samples, source rate, root and name; tone settings
    /// (loop, envelope, filter, sample range, reverse) are shared.
    pub fn sampler_load_layer_json(
        &self,
        layer: u32,
        track_id: u32,
        region_id: u32,
    ) -> String {
        if layer > 1 {
            return sampler_error_json("invalid_layer");
        }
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
        if layer == 0 {
            state.samples = samples;
            state.source_rate = source_rate;
            state.root_pitch = root_pitch;
            state.root_detected = root_detected;
            state.root_override = None;
            state.name = name.clone();
        } else {
            state.alt_samples = samples;
            state.alt_source_rate = source_rate;
            state.alt_root_pitch = root_pitch;
            state.alt_root_detected = root_detected;
            state.alt_root_override = None;
            state.alt_name = name.clone();
        }
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "region_id": region_id,
            "layer": layer,
            "layer_name": if layer == 0 { "A" } else { "B" },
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
        let layer_view = |alt: bool| {
            let root = state.layer_effective_root(alt);
            serde_json::json!({
                "layer": if alt { 1 } else { 0 },
                "layer_name": if alt { "B" } else { "A" },
                "loaded": state.layer_loaded(alt),
                "frames": state.layer_frames(alt),
                "source_rate": if alt { state.alt_source_rate } else { state.source_rate },
                "root_pitch": root,
                "root_name": sampler_note_name(root),
                "root_detected": state.layer_detected(alt),
                "root_override": state.layer_override(alt),
                "detected_root_pitch": state.layer_root(alt),
                "velocity_low": state.layer_velocity_range(alt).0,
                "velocity_high": state.layer_velocity_range(alt).1,
                "key_low": state.layer_key_range(alt).0,
                "key_high": state.layer_key_range(alt).1,
                "name": state.layer_name(alt),
            })
        };
        let layers = vec![layer_view(false), layer_view(true)];
        let main_loaded = state.layer_loaded(false);
        let alt_loaded = state.layer_loaded(true);
        if !main_loaded && !alt_loaded {
            let root = state.effective_root();
            return serde_json::json!({
                "ok": true,
                "loaded": false,
                "frames": 0,
                "source_rate": state.source_rate,
                "root_pitch": root,
                "root_name": sampler_note_name(root),
                "root_detected": false,
                "root_override": state.root_override.is_some(),
                "detected_root_pitch": state.root_pitch,
                "loop": state.loop_enabled,
                "attack_ms": state.attack_ms,
                "decay_ms": state.decay_ms,
                "sustain": state.sustain,
                "release_ms": state.release_ms,
                "filter_mode": state.filter_mode,
                "filter_name": sampler_filter_mode_name(state.filter_mode),
                "filter_cutoff_hz": state.filter_cutoff_hz,
                "filter_resonance": state.filter_resonance,
                "sample_start": state.sample_start,
                "sample_end": state.sample_end,
                "reverse": state.reverse,
                "gain_db": state.gain_db,
                "tune_cents": state.tune_cents,
                "round_robin": state.round_robin,
                "next_layer": if state.next_alt { "B" } else { "A" },
                "velocity": state.velocity,
                "layers": layers,
                "name": "",
            })
            .to_string();
        }
        let active_alt = !main_loaded;
        let root = state.layer_effective_root(active_alt);
        serde_json::json!({
            "ok": true,
            "loaded": true,
            "active_layer": if active_alt { "B" } else { "A" },
            "frames": state.layer_frames(active_alt),
            "source_rate": if active_alt { state.alt_source_rate } else { state.source_rate },
            "root_pitch": root,
            "root_name": sampler_note_name(root),
            "root_detected": state.layer_detected(active_alt),
            "root_override": state.layer_override(active_alt),
            "detected_root_pitch": state.layer_root(active_alt),
            "loop": state.loop_enabled,
            "attack_ms": state.attack_ms,
            "decay_ms": state.decay_ms,
            "sustain": state.sustain,
            "release_ms": state.release_ms,
            "filter_mode": state.filter_mode,
            "filter_name": sampler_filter_mode_name(state.filter_mode),
            "filter_cutoff_hz": state.filter_cutoff_hz,
            "filter_resonance": state.filter_resonance,
            "sample_start": state.sample_start,
            "sample_end": state.sample_end,
            "reverse": state.reverse,
            "gain_db": state.gain_db,
            "tune_cents": state.tune_cents,
            "round_robin": state.round_robin,
            "next_layer": if state.next_alt { "B" } else { "A" },
            "velocity": state.velocity,
            "layers": layers,
            "name": state.layer_name(active_alt),
        })
        .to_string()
    }

    /// Plays the loaded sampler sample at the requested note by
    /// resampling it relative to the detected root pitch, then triggers
    /// the engine's preview sampler.
    pub fn sampler_trigger_note_json(&self, pitch: u8) -> String {
        self.sampler_trigger_inner(pitch, None)
    }

    /// Triggers a note with an explicit velocity (1..=127) instead of the
    /// sampler's stored pad velocity.
    pub fn sampler_trigger_note_velocity_json(&self, pitch: u8, velocity: u8) -> String {
        if velocity == 0 || velocity > 127 {
            return sampler_error_json("invalid_velocity");
        }
        self.sampler_trigger_inner(pitch, Some(velocity))
    }

    fn sampler_trigger_inner(&self, pitch: u8, velocity: Option<u8>) -> String {
        let (
            samples,
            source_rate,
            root_pitch,
            name,
            layer_alt,
            round_robin,
            loop_enabled,
            attack_ms,
            decay_ms,
            sustain,
            release_ms,
            filter_mode,
            filter_cutoff_hz,
            filter_resonance,
            sample_start,
            sample_end,
            reverse,
            gain_db,
            tune_cents,
            trigger_velocity,
        ) = {
            let Ok(mut state) = self.sampler.lock() else {
                return sampler_error_json("sampler_unavailable");
            };
            let main_loaded = state.layer_loaded(false);
            let alt_loaded = state.layer_loaded(true);
            if !main_loaded && !alt_loaded {
                return sampler_error_json("not_loaded");
            }
            let trigger_velocity = velocity.unwrap_or(state.velocity);
            let main_match = main_loaded
                && state.layer_accepts_velocity(false, trigger_velocity)
                && state.layer_accepts_key(false, pitch);
            let alt_match = alt_loaded
                && state.layer_accepts_velocity(true, trigger_velocity)
                && state.layer_accepts_key(true, pitch);
            let use_alt = if main_loaded && alt_loaded {
                if main_match && alt_match {
                    state.round_robin && state.next_alt
                } else if alt_match {
                    true
                } else if main_match {
                    false
                } else {
                    state.round_robin && state.next_alt
                }
            } else {
                alt_loaded
            };
            if main_loaded && alt_loaded && state.round_robin && main_match && alt_match {
                state.next_alt = !use_alt;
            }
            (
                if use_alt {
                    state.alt_samples.clone()
                } else {
                    state.samples.clone()
                },
                if use_alt {
                    state.alt_source_rate
                } else {
                    state.source_rate
                },
                state.layer_effective_root(use_alt),
                state.layer_name(use_alt).to_owned(),
                use_alt,
                state.round_robin,
                state.loop_enabled,
                state.attack_ms,
                state.decay_ms,
                state.sustain,
                state.release_ms,
                state.filter_mode,
                state.filter_cutoff_hz,
                state.filter_resonance,
                state.sample_start,
                state.sample_end,
                state.reverse,
                state.gain_db,
                state.tune_cents,
                trigger_velocity,
            )
        };
        let total_frames = samples.len();
        let start_frame = ((sample_start.clamp(0.0, 1.0) * total_frames as f32).floor() as usize)
            .min(total_frames.saturating_sub(1));
        let end_frame = ((sample_end.clamp(0.0, 1.0) * total_frames as f32).ceil() as usize)
            .clamp(start_frame.saturating_add(1), total_frames);
        if start_frame >= end_frame {
            return sampler_error_json("empty_sample");
        }
        let mut source = samples[start_frame..end_frame].to_vec();
        if reverse {
            source.reverse();
        }
        let ratio = 2.0_f64.powf(
            (f64::from(pitch) - f64::from(root_pitch) + f64::from(tune_cents) / 100.0) / 12.0,
        );
        if !ratio.is_finite() || ratio <= 0.0 {
            return sampler_error_json("invalid_pitch");
        }
        let output_len = ((source.len() as f64) / ratio).ceil() as usize;
        if output_len == 0 {
            return sampler_error_json("empty_sample");
        }
        const MAX_OUTPUT_FRAMES: usize = 2_097_152;
        let output_len = output_len.min(MAX_OUTPUT_FRAMES);
        let mut pitched = Vec::with_capacity(output_len);
        let mut cursor = 0.0_f64;
        let last = source.len() - 1;
        for _ in 0..output_len {
            let index = cursor as usize;
            if index > last {
                break;
            }
            let a = source[index];
            let b = source.get(index + 1).copied().unwrap_or(a);
            let fraction = (cursor - index as f64) as f32;
            pitched.push(a + (b - a) * fraction);
            cursor += ratio;
        }
        if pitched.is_empty() {
            return sampler_error_json("empty_sample");
        }
        apply_sampler_filter(
            &mut pitched,
            source_rate,
            filter_mode,
            filter_cutoff_hz,
            filter_resonance,
        );
        apply_sampler_envelope(
            &mut pitched,
            source_rate,
            attack_ms,
            decay_ms,
            sustain,
            release_ms,
        );
        let gain = 10.0_f32.powf(gain_db / 20.0);
        if gain.is_finite() {
            for sample in &mut pitched {
                *sample *= gain;
            }
        }
        let peak = pitched
            .iter()
            .filter(|sample| sample.is_finite())
            .map(|sample| sample.abs())
            .fold(0.0_f32, f32::max);
        let Some(engine) = self.engine_opt() else {
            return sampler_error_json("engine_unavailable");
        };
        engine.set_preview_sample_loop(loop_enabled);
        engine.set_preview_sample(&pitched, source_rate);
        engine.trigger_preview_sample();
        serde_json::json!({
            "ok": true,
            "pitch": pitch,
            "note_name": sampler_note_name(pitch),
            "root_pitch": root_pitch,
            "root_name": sampler_note_name(root_pitch),
            "name": name,
            "layer": if layer_alt { 1 } else { 0 },
            "layer_name": if layer_alt { "B" } else { "A" },
            "round_robin": round_robin,
            "velocity": trigger_velocity,
            "frames": pitched.len(),
            "peak": peak,
            "filter_mode": filter_mode,
            "filter_name": sampler_filter_mode_name(filter_mode),
            "sample_start": sample_start,
            "sample_end": sample_end,
            "reverse": reverse,
            "gain_db": gain_db,
            "tune_cents": tune_cents,
        })
        .to_string()
    }

    pub fn sampler_set_root_json(&self, pitch: u8) -> String {
        if pitch > 127 {
            return sampler_error_json("invalid_pitch");
        }
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        if state.samples.is_empty() && state.alt_samples.is_empty() {
            return sampler_error_json("not_loaded");
        }
        let alt = state.samples.is_empty();
        if alt {
            state.alt_root_override = Some(pitch);
        } else {
            state.root_override = Some(pitch);
        }
        serde_json::json!({
            "ok": true,
            "root_pitch": pitch,
            "root_name": sampler_note_name(pitch),
            "root_override": true,
            "layer": if alt { 1 } else { 0 },
        })
        .to_string()
    }

    pub fn sampler_set_loop_json(&self, enabled: bool) -> String {
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        state.loop_enabled = enabled;
        serde_json::json!({"ok": true, "loop": enabled}).to_string()
    }

    pub fn sampler_set_envelope_json(
        &self,
        attack_ms: f32,
        decay_ms: f32,
        sustain: f32,
        release_ms: f32,
    ) -> String {
        if !attack_ms.is_finite()
            || !decay_ms.is_finite()
            || !sustain.is_finite()
            || !release_ms.is_finite()
            || !(0.0..=2_000.0).contains(&attack_ms)
            || !(0.0..=2_000.0).contains(&decay_ms)
            || !(0.0..=1.0).contains(&sustain)
            || !(0.0..=5_000.0).contains(&release_ms)
        {
            return sampler_error_json("invalid_envelope");
        }
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        state.attack_ms = attack_ms;
        state.decay_ms = decay_ms;
        state.sustain = sustain;
        state.release_ms = release_ms;
        serde_json::json!({
            "ok": true,
            "attack_ms": attack_ms,
            "decay_ms": decay_ms,
            "sustain": sustain,
            "release_ms": release_ms,
        })
        .to_string()
    }

    pub fn sampler_set_bounds_json(
        &self,
        start: f32,
        end: f32,
        reverse: bool,
    ) -> String {
        if !start.is_finite()
            || !end.is_finite()
            || !(0.0..=1.0).contains(&start)
            || !(0.0..=1.0).contains(&end)
            || end <= start
        {
            return sampler_error_json("invalid_bounds");
        }
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        state.sample_start = start;
        state.sample_end = end;
        state.reverse = reverse;
        serde_json::json!({
            "ok": true,
            "sample_start": start,
            "sample_end": end,
            "reverse": reverse,
        })
        .to_string()
    }

    pub fn sampler_set_round_robin_json(&self, enabled: bool) -> String {
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        state.round_robin = enabled;
        if enabled {
            state.next_alt = false;
        }
        serde_json::json!({
            "ok": true,
            "round_robin": enabled,
            "next_layer": if state.next_alt { "B" } else { "A" },
        })
        .to_string()
    }

    pub fn sampler_set_velocity_json(&self, velocity: u8) -> String {
        if velocity == 0 || velocity > 127 {
            return sampler_error_json("invalid_velocity");
        }
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        state.velocity = velocity;
        serde_json::json!({"ok": true, "velocity": velocity}).to_string()
    }

    pub fn sampler_set_layer_velocity_json(&self, layer: u32, low: u32, high: u32) -> String {
        if layer > 1 {
            return sampler_error_json("invalid_layer");
        }
        if low > 127 || high > 127 || low > high {
            return sampler_error_json("invalid_velocity_range");
        }
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        let low = low as u8;
        let high = high as u8;
        if layer == 0 {
            state.velocity_low = low;
            state.velocity_high = high;
        } else {
            state.alt_velocity_low = low;
            state.alt_velocity_high = high;
        }
        serde_json::json!({
            "ok": true,
            "layer": layer,
            "layer_name": if layer == 0 { "A" } else { "B" },
            "velocity_low": low,
            "velocity_high": high,
        })
        .to_string()
    }

    pub fn sampler_set_layer_key_json(&self, layer: u32, low: u32, high: u32) -> String {
        if layer > 1 {
            return sampler_error_json("invalid_layer");
        }
        if low > 127 || high > 127 || low > high {
            return sampler_error_json("invalid_key_range");
        }
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        let low = low as u8;
        let high = high as u8;
        if layer == 0 {
            state.key_low = low;
            state.key_high = high;
        } else {
            state.alt_key_low = low;
            state.alt_key_high = high;
        }
        serde_json::json!({
            "ok": true,
            "layer": layer,
            "layer_name": if layer == 0 { "A" } else { "B" },
            "key_low": low,
            "key_high": high,
        })
        .to_string()
    }

    pub fn sampler_set_gain_json(&self, gain_db: f32) -> String {
        if !gain_db.is_finite()
            || !(SAMPLER_GAIN_MIN_DB..=SAMPLER_GAIN_MAX_DB).contains(&gain_db)
        {
            return sampler_error_json("invalid_gain");
        }
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        state.gain_db = gain_db;
        serde_json::json!({"ok": true, "gain_db": gain_db}).to_string()
    }

    pub fn sampler_set_tune_json(&self, cents: f32) -> String {
        if !cents.is_finite()
            || !(SAMPLER_TUNE_MIN_CENTS..=SAMPLER_TUNE_MAX_CENTS).contains(&cents)
        {
            return sampler_error_json("invalid_tune");
        }
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        state.tune_cents = cents;
        serde_json::json!({"ok": true, "tune_cents": cents}).to_string()
    }

    pub fn sampler_set_filter_json(&self, mode: u32, cutoff_hz: f32, resonance: f32) -> String {
        if mode > SAMPLER_FILTER_BP
            || !cutoff_hz.is_finite()
            || !(SAMPLER_FILTER_MIN_HZ..=SAMPLER_FILTER_MAX_HZ).contains(&cutoff_hz)
            || !resonance.is_finite()
            || !(0.0..=1.0).contains(&resonance)
        {
            return sampler_error_json("invalid_filter");
        }
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        state.filter_mode = mode;
        state.filter_cutoff_hz = cutoff_hz;
        state.filter_resonance = resonance;
        serde_json::json!({
            "ok": true,
            "filter_mode": mode,
            "filter_name": sampler_filter_mode_name(mode),
            "filter_cutoff_hz": cutoff_hz,
            "filter_resonance": resonance,
        })
        .to_string()
    }

    pub fn sampler_clear_json(&self) -> String {
        let Ok(mut state) = self.sampler.lock() else {
            return sampler_error_json("sampler_unavailable");
        };
        *state = SamplerState::new();
        if let Some(engine) = self.engine_opt() {
            engine.set_preview_sample_loop(false);
        }
        serde_json::json!({"ok": true, "loaded": false}).to_string()
    }
}

#[cfg(test)]
mod sampler_tests {
    include!("write_sine_wav.rs");
    include!("sampler_loads_a_region_detects_the_root_and_triggers_pitched_notes.rs");
}
