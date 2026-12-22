pub(crate) struct SamplerState {
    samples: Vec<f32>,
    source_rate: f64,
    root_pitch: u8,
    root_detected: bool,
    root_override: Option<u8>,
    loop_enabled: bool,
    attack_ms: f32,
    decay_ms: f32,
    sustain: f32,
    release_ms: f32,
    filter_mode: u32,
    filter_cutoff_hz: f32,
    filter_resonance: f32,
    sample_start: f32,
    sample_end: f32,
    reverse: bool,
    name: String,
    alt_samples: Vec<f32>,
    alt_source_rate: f64,
    alt_root_pitch: u8,
    alt_root_detected: bool,
    alt_root_override: Option<u8>,
    alt_name: String,
    round_robin: bool,
    next_alt: bool,
    velocity: u8,
    velocity_low: u8,
    velocity_high: u8,
    alt_velocity_low: u8,
    alt_velocity_high: u8,
    key_low: u8,
    key_high: u8,
    alt_key_low: u8,
    alt_key_high: u8,
    gain_db: f32,
    tune_cents: f32,
}

impl SamplerState {
    pub(crate) fn new() -> Self {
        Self {
            samples: Vec::new(),
            source_rate: 48_000.0,
            root_pitch: 60,
            root_detected: false,
            root_override: None,
            loop_enabled: false,
            attack_ms: 0.0,
            decay_ms: 0.0,
            sustain: 1.0,
            release_ms: 0.0,
            filter_mode: 0,
            filter_cutoff_hz: 20_000.0,
            filter_resonance: 0.0,
            sample_start: 0.0,
            sample_end: 1.0,
            reverse: false,
            name: String::new(),
            alt_samples: Vec::new(),
            alt_source_rate: 48_000.0,
            alt_root_pitch: 60,
            alt_root_detected: false,
            alt_root_override: None,
            alt_name: String::new(),
            round_robin: false,
            next_alt: false,
            velocity: 100,
            velocity_low: 0,
            velocity_high: 127,
            alt_velocity_low: 0,
            alt_velocity_high: 127,
            key_low: 0,
            key_high: 127,
            alt_key_low: 0,
            alt_key_high: 127,
            gain_db: 0.0,
            tune_cents: 0.0,
        }
    }

    fn effective_root(&self) -> u8 {
        self.root_override.unwrap_or(self.root_pitch)
    }

    fn layer_effective_root(&self, alt: bool) -> u8 {
        if alt {
            self.alt_root_override.unwrap_or(self.alt_root_pitch)
        } else {
            self.effective_root()
        }
    }

    fn layer_name(&self, alt: bool) -> &str {
        if alt { &self.alt_name } else { &self.name }
    }

    fn layer_root(&self, alt: bool) -> u8 {
        if alt { self.alt_root_pitch } else { self.root_pitch }
    }

    fn layer_detected(&self, alt: bool) -> bool {
        if alt {
            self.alt_root_detected && self.alt_root_override.is_none()
        } else {
            self.root_detected && self.root_override.is_none()
        }
    }

    fn layer_override(&self, alt: bool) -> bool {
        if alt {
            self.alt_root_override.is_some()
        } else {
            self.root_override.is_some()
        }
    }

    fn layer_frames(&self, alt: bool) -> usize {
        if alt {
            self.alt_samples.len()
        } else {
            self.samples.len()
        }
    }

    fn layer_loaded(&self, alt: bool) -> bool {
        self.layer_frames(alt) > 0
    }

    fn layer_velocity_range(&self, alt: bool) -> (u8, u8) {
        if alt {
            (self.alt_velocity_low, self.alt_velocity_high)
        } else {
            (self.velocity_low, self.velocity_high)
        }
    }

    fn layer_accepts_velocity(&self, alt: bool, velocity: u8) -> bool {
        let (low, high) = self.layer_velocity_range(alt);
        (low..=high).contains(&velocity)
    }

    fn layer_key_range(&self, alt: bool) -> (u8, u8) {
        if alt {
            (self.alt_key_low, self.alt_key_high)
        } else {
            (self.key_low, self.key_high)
        }
    }

    fn layer_accepts_key(&self, alt: bool, pitch: u8) -> bool {
        let (low, high) = self.layer_key_range(alt);
        (low..=high).contains(&pitch)
    }
}

const SAMPLER_GAIN_MIN_DB: f32 = -24.0;
const SAMPLER_GAIN_MAX_DB: f32 = 24.0;
const SAMPLER_TUNE_MIN_CENTS: f32 = -100.0;
const SAMPLER_TUNE_MAX_CENTS: f32 = 100.0;

const SAMPLER_FILTER_OFF: u32 = 0;
const SAMPLER_FILTER_LP: u32 = 1;
const SAMPLER_FILTER_HP: u32 = 2;
const SAMPLER_FILTER_BP: u32 = 3;
const SAMPLER_FILTER_MIN_HZ: f32 = 20.0;
const SAMPLER_FILTER_MAX_HZ: f32 = 20_000.0;

fn sampler_filter_mode_name(mode: u32) -> &'static str {
    match mode {
        SAMPLER_FILTER_LP => "LP",
        SAMPLER_FILTER_HP => "HP",
        SAMPLER_FILTER_BP => "BP",
        _ => "OFF",
    }
}

/// Two-pole trapezoidal state-variable filter (Zavalishin TPT SVF).
/// The state stays bounded for any positive cutoff and Q, and each
/// sample is guarded against non-finite input/output so one bad frame
/// cannot poison the rest of the preview buffer.
struct SamplerSvf {
    ic1: f32,
    ic2: f32,
}

impl SamplerSvf {
    fn new() -> Self {
        Self { ic1: 0.0, ic2: 0.0 }
    }

    fn process(&mut self, input: f32, g: f32, k: f32, mode: u32) -> f32 {
        let v0 = if input.is_finite() { input } else { 0.0 };
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = v0 - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        if !self.ic1.is_finite() || !self.ic2.is_finite() {
            self.ic1 = 0.0;
            self.ic2 = 0.0;
            return 0.0;
        }
        let output = match mode {
            SAMPLER_FILTER_LP => v2,
            SAMPLER_FILTER_HP => v0 - k * v1 - v2,
            SAMPLER_FILTER_BP => v1 * k,
            _ => v0,
        };
        if output.is_finite() {
            output
        } else {
            0.0
        }
    }
}

/// Applies the sampler's filter to the resampled preview buffer.
/// Cutoff is clamped below the source Nyquist so the bilinear transform
/// stays well conditioned even for low-rate source files.
fn apply_sampler_filter(
    samples: &mut [f32],
    sample_rate: f64,
    mode: u32,
    cutoff_hz: f32,
    resonance: f32,
) {
    if mode == SAMPLER_FILTER_OFF
        || samples.is_empty()
        || !sample_rate.is_finite()
        || sample_rate <= 0.0
    {
        return;
    }
    let nyquist_guard = (sample_rate as f32 * 0.45).max(SAMPLER_FILTER_MIN_HZ);
    let cutoff = cutoff_hz.clamp(SAMPLER_FILTER_MIN_HZ, nyquist_guard);
    let g = (std::f32::consts::PI * cutoff / sample_rate as f32).tan();
    if !g.is_finite() || g <= 0.0 {
        return;
    }
    let q = 0.707_106_77 + resonance.clamp(0.0, 1.0) * 9.292_893;
    let k = 1.0 / q;
    let mut svf = SamplerSvf::new();
    for sample in samples.iter_mut() {
        *sample = svf.process(*sample, g, k, mode);
    }
}

fn apply_sampler_envelope(
    samples: &mut [f32],
    sample_rate: f64,
    attack_ms: f32,
    decay_ms: f32,
    sustain: f32,
    release_ms: f32,
) {
    let frames = samples.len();
    if frames == 0 || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return;
    }
    let attack = (f64::from(attack_ms) * sample_rate / 1000.0)
        .round()
        .max(0.0) as usize;
    let decay = (f64::from(decay_ms) * sample_rate / 1000.0)
        .round()
        .max(0.0) as usize;
    let release = (f64::from(release_ms) * sample_rate / 1000.0)
        .round()
        .max(0.0) as usize;
    for (index, sample) in samples.iter_mut().enumerate() {
        let mut gain = if index < attack {
            index as f32 / attack.max(1) as f32
        } else if index < attack.saturating_add(decay) {
            1.0 - (1.0 - sustain) * ((index - attack) as f32 / decay.max(1) as f32)
        } else {
            sustain
        };
        if release > 0 && index >= frames.saturating_sub(release) {
            let remaining = frames - index;
            gain *= remaining as f32 / release as f32;
        }
        *sample *= gain.clamp(0.0, 1.0);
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

    fn write_split_amplitude_wav(
        path: &std::path::Path,
        frequency: f64,
        frames: u32,
        first_amp: f64,
        second_amp: f64,
    ) {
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
            let amp = if frame < frames / 2 {
                first_amp
            } else {
                second_amp
            };
            let sample = (2.0 * std::f64::consts::PI * frequency * time).sin() * amp;
            let pcm = (sample * 32_767.0) as i16;
            wav.extend_from_slice(&pcm.to_le_bytes());
        }
        std::fs::write(path, wav).expect("sampler wav must be writable");
    }

    #[test]
    fn sampler_second_layer_and_round_robin_alternate_triggers() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let first_track = core.add_audio_track();
        let second_track = core.add_audio_track();
        assert_ne!(first_track, 0);
        assert_ne!(second_track, 0);
        let base = format!(
            "hirari-sampler-layers-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let first_path = std::env::temp_dir().join(format!("{base}-a.wav"));
        let second_path = std::env::temp_dir().join(format!("{base}-b.wav"));
        write_sine_wav(&first_path, 440.0, 4_800);
        write_sine_wav(&second_path, 220.0, 4_800);
        assert!(core.add_region(first_track, first_path.to_str().expect("path"), 0.0));
        assert!(core.add_region(second_track, second_path.to_str().expect("path"), 0.0));
        let region_for = |track_id: u32| -> u32 {
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            layout
                .as_array()
                .and_then(|tracks| {
                    tracks.iter().find(|track| {
                        track.get("id").and_then(serde_json::Value::as_u64)
                            == Some(u64::from(track_id))
                    })
                })
                .and_then(|track| track.get("regions"))
                .and_then(serde_json::Value::as_array)
                .and_then(|regions| regions.first())
                .and_then(|region| region.get("id"))
                .and_then(serde_json::Value::as_u64)
                .expect("region id") as u32
        };
        let first_region = region_for(first_track);
        let second_region = region_for(second_track);
        let loaded_a: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(first_track, first_region))
                .expect("load JSON");
        assert_eq!(loaded_a["ok"], true);
        assert_eq!(loaded_a["layer_name"], "A");
        assert_eq!(loaded_a["root_pitch"], 69);
        let loaded_b: serde_json::Value = serde_json::from_str(
            &core.sampler_load_layer_json(1, second_track, second_region),
        )
        .expect("load JSON");
        assert_eq!(loaded_b["ok"], true);
        assert_eq!(loaded_b["layer_name"], "B");
        assert_eq!(loaded_b["root_pitch"], 57);
        let invalid: serde_json::Value = serde_json::from_str(
            &core.sampler_load_layer_json(2, second_track, second_region),
        )
        .expect("load JSON");
        assert_eq!(invalid["code"], "invalid_layer");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["layers"][0]["loaded"], true);
        assert_eq!(state["layers"][0]["root_pitch"], 69);
        assert_eq!(state["layers"][1]["loaded"], true);
        assert_eq!(state["layers"][1]["root_pitch"], 57);
        assert_eq!(state["round_robin"], false);

        let first: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(first["layer_name"], "A");
        assert_eq!(first["root_pitch"], 69);
        let rr: serde_json::Value =
            serde_json::from_str(&core.sampler_set_round_robin_json(true))
                .expect("round robin JSON");
        assert_eq!(rr["ok"], true);
        assert_eq!(rr["round_robin"], true);
        assert_eq!(rr["next_layer"], "A");
        let a: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(a["layer_name"], "A");
        assert_eq!(a["root_pitch"], 69);
        let b: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(b["layer_name"], "B");
        assert_eq!(b["root_pitch"], 57);
        let next_a: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(next_a["layer_name"], "A");

        // Clearing resets both layers and round robin.
        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["loaded"], false);
        assert_eq!(state["round_robin"], false);
        assert_eq!(state["layers"][0]["loaded"], false);
        assert_eq!(state["layers"][1]["loaded"], false);

        // Layer B alone also triggers and reports as the active layer.
        let loaded_b: serde_json::Value = serde_json::from_str(
            &core.sampler_load_layer_json(1, second_track, second_region),
        )
        .expect("load JSON");
        assert_eq!(loaded_b["ok"], true);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["loaded"], true);
        assert_eq!(state["active_layer"], "B");
        assert_eq!(state["root_pitch"], 57);
        let b_only: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(b_only["layer_name"], "B");
        assert_eq!(b_only["root_pitch"], 57);
        let _ = std::fs::remove_file(&first_path);
        let _ = std::fs::remove_file(&second_path);
    }

    #[test]
    fn sampler_velocity_ranges_select_layers_and_validate_bounds() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let first_track = core.add_audio_track();
        let second_track = core.add_audio_track();
        assert_ne!(first_track, 0);
        assert_ne!(second_track, 0);
        let base = format!(
            "hirari-sampler-velocity-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let first_path = std::env::temp_dir().join(format!("{base}-a.wav"));
        let second_path = std::env::temp_dir().join(format!("{base}-b.wav"));
        write_sine_wav(&first_path, 440.0, 4_800);
        write_sine_wav(&second_path, 220.0, 4_800);
        assert!(core.add_region(first_track, first_path.to_str().expect("path"), 0.0));
        assert!(core.add_region(second_track, second_path.to_str().expect("path"), 0.0));
        let region_for = |track_id: u32| -> u32 {
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            layout
                .as_array()
                .and_then(|tracks| {
                    tracks.iter().find(|track| {
                        track.get("id").and_then(serde_json::Value::as_u64)
                            == Some(u64::from(track_id))
                    })
                })
                .and_then(|track| track.get("regions"))
                .and_then(serde_json::Value::as_array)
                .and_then(|regions| regions.first())
                .and_then(|region| region.get("id"))
                .and_then(serde_json::Value::as_u64)
                .expect("region id") as u32
        };
        let first_region = region_for(first_track);
        let second_region = region_for(second_track);
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(first_track, first_region))
                .expect("load JSON");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_load_layer_json(
            1,
            second_track,
            second_region,
        ))
        .expect("load JSON");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["velocity"], 100);
        assert_eq!(state["layers"][0]["velocity_low"], 0);
        assert_eq!(state["layers"][0]["velocity_high"], 127);
        assert_eq!(state["layers"][1]["velocity_low"], 0);
        assert_eq!(state["layers"][1]["velocity_high"], 127);

        let split_a: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(0, 1, 50))
                .expect("layer range JSON");
        assert_eq!(split_a["ok"], true);
        assert_eq!(split_a["layer_name"], "A");
        let split_b: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(1, 51, 127))
                .expect("layer range JSON");
        assert_eq!(split_b["ok"], true);
        assert_eq!(split_b["velocity_low"], 51);
        for (layer, low, high) in [(2, 1, 127), (0, 70, 60), (1, 0, 128)] {
            let invalid: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_velocity_json(layer, low, high))
                    .expect("range JSON");
            let expected = if layer == 2 {
                "invalid_layer"
            } else {
                "invalid_velocity_range"
            };
            assert_eq!(invalid["code"], expected);
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["layers"][0]["velocity_low"], 1);
        assert_eq!(state["layers"][0]["velocity_high"], 50);
        assert_eq!(state["layers"][1]["velocity_low"], 51);
        assert_eq!(state["layers"][1]["velocity_high"], 127);

        let low_vel: serde_json::Value =
            serde_json::from_str(&core.sampler_set_velocity_json(40)).expect("velocity JSON");
        assert_eq!(low_vel["velocity"], 40);
        let low_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(low_note["layer_name"], "A");
        assert_eq!(low_note["root_pitch"], 69);
        assert_eq!(low_note["velocity"], 40);
        let high_vel: serde_json::Value =
            serde_json::from_str(&core.sampler_set_velocity_json(100)).expect("velocity JSON");
        assert_eq!(high_vel["velocity"], 100);
        let high_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(high_note["layer_name"], "B");
        assert_eq!(high_note["root_pitch"], 57);
        assert_eq!(high_note["velocity"], 100);

        // An explicit velocity overrides the stored pad velocity.
        let forced_low: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(69, 25))
                .expect("trigger JSON");
        assert_eq!(forced_low["layer_name"], "A");
        assert_eq!(forced_low["velocity"], 25);
        let forced_high: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(69, 120))
                .expect("trigger JSON");
        assert_eq!(forced_high["layer_name"], "B");
        assert_eq!(forced_high["velocity"], 120);
        let invalid_trigger: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(69, 0))
                .expect("trigger JSON");
        assert_eq!(invalid_trigger["code"], "invalid_velocity");
        let invalid_set: serde_json::Value =
            serde_json::from_str(&core.sampler_set_velocity_json(128)).expect("velocity JSON");
        assert_eq!(invalid_set["code"], "invalid_velocity");
        let invalid_zero: serde_json::Value =
            serde_json::from_str(&core.sampler_set_velocity_json(0)).expect("velocity JSON");
        assert_eq!(invalid_zero["code"], "invalid_velocity");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["velocity"], 100);

        // Round robin still alternates when both layers accept the velocity.
        let full_a: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(0, 0, 127))
                .expect("range JSON");
        assert_eq!(full_a["ok"], true);
        let full_b: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(1, 0, 127))
                .expect("range JSON");
        assert_eq!(full_b["ok"], true);
        let rr: serde_json::Value =
            serde_json::from_str(&core.sampler_set_round_robin_json(true))
                .expect("round robin JSON");
        assert_eq!(rr["round_robin"], true);
        let first_rr: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(first_rr["layer_name"], "A");
        let second_rr: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(second_rr["layer_name"], "B");

        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["velocity"], 100);
        assert_eq!(state["layers"][0]["velocity_low"], 0);
        assert_eq!(state["layers"][0]["velocity_high"], 127);
        assert_eq!(state["layers"][1]["velocity_low"], 0);
        assert_eq!(state["layers"][1]["velocity_high"], 127);
        let _ = std::fs::remove_file(&first_path);
        let _ = std::fs::remove_file(&second_path);
    }

    #[test]
    fn sampler_key_ranges_select_layers_with_velocity_and_validate_bounds() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let first_track = core.add_audio_track();
        let second_track = core.add_audio_track();
        assert_ne!(first_track, 0);
        assert_ne!(second_track, 0);
        let base = format!(
            "hirari-sampler-keyrange-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let first_path = std::env::temp_dir().join(format!("{base}-a.wav"));
        let second_path = std::env::temp_dir().join(format!("{base}-b.wav"));
        write_sine_wav(&first_path, 440.0, 4_800);
        write_sine_wav(&second_path, 220.0, 4_800);
        assert!(core.add_region(first_track, first_path.to_str().expect("path"), 0.0));
        assert!(core.add_region(second_track, second_path.to_str().expect("path"), 0.0));
        let region_for = |track_id: u32| -> u32 {
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            layout
                .as_array()
                .and_then(|tracks| {
                    tracks.iter().find(|track| {
                        track.get("id").and_then(serde_json::Value::as_u64)
                            == Some(u64::from(track_id))
                    })
                })
                .and_then(|track| track.get("regions"))
                .and_then(serde_json::Value::as_array)
                .and_then(|regions| regions.first())
                .and_then(|region| region.get("id"))
                .and_then(serde_json::Value::as_u64)
                .expect("region id") as u32
        };
        let first_region = region_for(first_track);
        let second_region = region_for(second_track);
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(first_track, first_region))
                .expect("load JSON");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_load_layer_json(
            1,
            second_track,
            second_region,
        ))
        .expect("load JSON");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["layers"][0]["key_low"], 0);
        assert_eq!(state["layers"][0]["key_high"], 127);
        assert_eq!(state["layers"][1]["key_low"], 0);
        assert_eq!(state["layers"][1]["key_high"], 127);

        let split_a: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_key_json(0, 0, 59))
                .expect("layer key JSON");
        assert_eq!(split_a["ok"], true);
        assert_eq!(split_a["layer_name"], "A");
        let split_b: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_key_json(1, 60, 127))
                .expect("layer key JSON");
        assert_eq!(split_b["ok"], true);
        assert_eq!(split_b["key_low"], 60);
        for (layer, low, high) in [(2, 0, 127), (0, 70, 60), (1, 0, 128)] {
            let invalid: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_key_json(layer, low, high))
                    .expect("layer key JSON");
            let expected = if layer == 2 {
                "invalid_layer"
            } else {
                "invalid_key_range"
            };
            assert_eq!(invalid["code"], expected);
        }
        let low_key: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(48)).expect("trigger JSON");
        assert_eq!(low_key["layer_name"], "A");
        assert_eq!(low_key["root_pitch"], 69);
        assert_eq!(low_key["velocity"], 100);
        let high_key: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(72)).expect("trigger JSON");
        assert_eq!(high_key["layer_name"], "B");
        assert_eq!(high_key["root_pitch"], 57);

        // Key and velocity ranges both have to accept the note for a layer.
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(0, 1, 50))
                .expect("velocity JSON");
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_set_layer_velocity_json(1, 51, 127))
                .expect("velocity JSON");
        let a_both: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(48, 40))
                .expect("trigger JSON");
        assert_eq!(a_both["layer_name"], "A");
        assert_eq!(a_both["velocity"], 40);
        let b_both: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(72, 90))
                .expect("trigger JSON");
        assert_eq!(b_both["layer_name"], "B");
        assert_eq!(b_both["velocity"], 90);
        // Neither layer matches both ranges: fall back to the main layer.
        let fallback_key: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(48, 90))
                .expect("trigger JSON");
        assert_eq!(fallback_key["layer_name"], "A");
        let fallback_velocity: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_velocity_json(72, 40))
                .expect("trigger JSON");
        assert_eq!(fallback_velocity["layer_name"], "A");

        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["layers"][0]["key_low"], 0);
        assert_eq!(state["layers"][0]["key_high"], 127);
        assert_eq!(state["layers"][1]["key_low"], 0);
        assert_eq!(state["layers"][1]["key_high"], 127);
        assert_eq!(state["layers"][0]["velocity_low"], 0);
        assert_eq!(state["layers"][0]["velocity_high"], 127);
        assert_eq!(state["layers"][1]["velocity_low"], 0);
        assert_eq!(state["layers"][1]["velocity_high"], 127);
        let _ = std::fs::remove_file(&first_path);
        let _ = std::fs::remove_file(&second_path);
    }

    #[test]
    fn sampler_gain_and_tune_shape_the_triggered_sample() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-gaintune-{}-{}.wav",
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
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region))
                .expect("load JSON");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["gain_db"], 0.0);
        assert_eq!(state["tune_cents"], 0.0);
        let raw: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(raw["frames"], 4_800);
        assert_eq!(raw["gain_db"], 0.0);
        assert_eq!(raw["tune_cents"], 0.0);
        let raw_peak = raw["peak"].as_f64().expect("peak");

        let quiet: serde_json::Value =
            serde_json::from_str(&core.sampler_set_gain_json(-6.0)).expect("gain JSON");
        assert_eq!(quiet["ok"], true);
        let quiet_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(quiet_note["frames"], 4_800);
        assert_eq!(quiet_note["gain_db"], -6.0);
        let quiet_peak = quiet_note["peak"].as_f64().expect("peak");
        assert!((quiet_peak - raw_peak * 0.501_187).abs() < 0.03, "{quiet_peak}");
        for invalid in [25.0_f32, -25.0, f32::NAN] {
            let rejected: serde_json::Value =
                serde_json::from_str(&core.sampler_set_gain_json(invalid)).expect("gain JSON");
            assert_eq!(rejected["code"], "invalid_gain");
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["gain_db"], -6.0);

        // Fine tune shifts pitch continuously: +100 cents matches one
        // semitone up, and -100 cents matches one semitone down.
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_gain_json(0.0))
            .expect("gain JSON");
        let tuned_up: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(100.0))
            .expect("tune JSON");
        assert_eq!(tuned_up["ok"], true);
        let up_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(up_note["tune_cents"], 100.0);
        let up_frames = up_note["frames"].as_u64().expect("frames");
        assert!(up_frames < 4_800 && up_frames > 4_400, "{up_frames}");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(0.0))
            .expect("tune JSON");
        let semitone_up: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(70)).expect("trigger JSON");
        assert_eq!(semitone_up["frames"].as_u64().expect("frames"), up_frames);

        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(-100.0))
            .expect("tune JSON");
        let down_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(down_note["tune_cents"], -100.0);
        let down_frames = down_note["frames"].as_u64().expect("frames");
        assert!(down_frames > 4_800 && down_frames < 5_200, "{down_frames}");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(0.0))
            .expect("tune JSON");
        let semitone_down: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(68)).expect("trigger JSON");
        assert_eq!(
            semitone_down["frames"].as_u64().expect("frames"),
            down_frames
        );
        for invalid in [101.0_f32, -101.0, f32::NAN] {
            let rejected: serde_json::Value =
                serde_json::from_str(&core.sampler_set_tune_json(invalid)).expect("tune JSON");
            assert_eq!(rejected["code"], "invalid_tune");
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["tune_cents"], 0.0);

        // Reloading a region keeps the output gain and fine tune.
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_gain_json(-6.0))
            .expect("gain JSON");
        let _: serde_json::Value = serde_json::from_str(&core.sampler_set_tune_json(50.0))
            .expect("tune JSON");
        let _: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region))
                .expect("load JSON");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["gain_db"], -6.0);
        assert_eq!(state["tune_cents"], 50.0);

        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["gain_db"], 0.0);
        assert_eq!(state["tune_cents"], 0.0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sampler_sample_bounds_and_reverse_shape_the_triggered_sample() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-bounds-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_split_amplitude_wav(&path, 440.0, 4_800, 0.6, 0.2);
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
        let initial: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(initial["sample_start"], 0.0);
        assert_eq!(initial["sample_end"], 1.0);
        assert_eq!(initial["reverse"], false);
        let raw: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(raw["frames"], 4_800);
        let raw_peak = raw["peak"].as_f64().expect("peak");
        assert!((raw_peak - 0.6).abs() < 0.05, "raw peak {raw_peak}");

        let first_half: serde_json::Value =
            serde_json::from_str(&core.sampler_set_bounds_json(0.0, 0.5, false))
                .expect("bounds JSON");
        assert_eq!(first_half["ok"], true);
        let first: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(first["frames"], 2_400);
        let first_peak = first["peak"].as_f64().expect("peak");
        assert!((first_peak - 0.6).abs() < 0.05, "first peak {first_peak}");

        assert!(serde_json::from_str::<serde_json::Value>(
            &core.sampler_set_bounds_json(0.5, 1.0, false)
        )
        .expect("bounds JSON")["ok"]
            == true);
        let second: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(second["frames"], 2_400);
        let second_peak = second["peak"].as_f64().expect("peak");
        assert!((second_peak - 0.2).abs() < 0.05, "second peak {second_peak}");

        for invalid in [
            core.sampler_set_bounds_json(0.5, 0.5, false),
            core.sampler_set_bounds_json(0.75, 0.25, false),
            core.sampler_set_bounds_json(-0.1, 0.5, false),
            core.sampler_set_bounds_json(0.0, 1.1, false),
            core.sampler_set_bounds_json(f32::NAN, 1.0, false),
        ] {
            let parsed: serde_json::Value =
                serde_json::from_str(&invalid).expect("bounds JSON");
            assert_eq!(parsed["code"], "invalid_bounds", "{parsed}");
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["sample_start"], 0.5);
        assert_eq!(state["sample_end"], 1.0);

        // With a full-length attack ramp, reversing the sample changes which
        // amplitude half is attenuated: normal peaks near 0.3, reversed near 0.6.
        assert!(serde_json::from_str::<serde_json::Value>(
            &core.sampler_set_envelope_json(100.0, 0.0, 1.0, 0.0)
        )
        .expect("envelope JSON")["ok"]
            == true);
        assert!(serde_json::from_str::<serde_json::Value>(
            &core.sampler_set_bounds_json(0.0, 1.0, false)
        )
        .expect("bounds JSON")["ok"]
            == true);
        let normal: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let normal_peak = normal["peak"].as_f64().expect("peak");
        let reversed: serde_json::Value =
            serde_json::from_str(&core.sampler_set_bounds_json(0.0, 1.0, true))
                .expect("bounds JSON");
        assert_eq!(reversed["reverse"], true);
        let flipped: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let flipped_peak = flipped["peak"].as_f64().expect("peak");
        assert!(
            flipped_peak > normal_peak + 0.15,
            "normal peak {normal_peak}, reversed peak {flipped_peak}"
        );

        // Reloading a region keeps bounds and reverse.
        assert!(serde_json::from_str::<serde_json::Value>(
            &core.sampler_set_bounds_json(0.25, 0.75, true)
        )
        .expect("bounds JSON")["ok"]
            == true);
        let reloaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(reloaded["ok"], true);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["sample_start"], 0.25);
        assert_eq!(state["sample_end"], 0.75);
        assert_eq!(state["reverse"], true);
        let _ = core.sampler_clear_json();
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["sample_start"], 0.0);
        assert_eq!(state["sample_end"], 1.0);
        assert_eq!(state["reverse"], false);
        let _ = std::fs::remove_file(&path);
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

    #[test]
    fn sampler_root_override_and_envelope_shape_the_triggered_sample() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-env-{}-{}.wav",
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
        assert_eq!(loaded["ok"], true);
        let raw: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        assert_eq!(raw["root_pitch"], 69);
        assert_eq!(raw["frames"], 4_800);
        let raw_peak = raw["peak"].as_f64().expect("peak");
        assert!((raw_peak - 0.6).abs() < 0.05, "raw peak {raw_peak}");

        let root: serde_json::Value =
            serde_json::from_str(&core.sampler_set_root_json(81)).expect("root JSON");
        assert_eq!(root["ok"], true);
        assert_eq!(root["root_name"], "A5");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["root_pitch"], 81);
        assert_eq!(state["root_override"], true);
        assert_eq!(state["detected_root_pitch"], 69);
        let same_note: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(81)).expect("trigger JSON");
        assert_eq!(same_note["frames"], 4_800);
        let octave: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(93)).expect("trigger JSON");
        assert_eq!(octave["frames"], 2_400);

        let envelope: serde_json::Value =
            serde_json::from_str(&core.sampler_set_envelope_json(0.0, 0.0, 0.5, 0.0))
                .expect("envelope JSON");
        assert_eq!(envelope["ok"], true);
        assert_eq!(envelope["sustain"], 0.5);
        let shaped: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let shaped_peak = shaped["peak"].as_f64().expect("peak");
        assert!(
            (shaped_peak - 0.3).abs() < 0.05,
            "shaped peak {shaped_peak}"
        );
        let invalid: serde_json::Value =
            serde_json::from_str(&core.sampler_set_envelope_json(-1.0, 0.0, 1.5, 0.0))
                .expect("envelope JSON");
        assert_eq!(invalid["code"], "invalid_envelope");

        // Reloading a region clears the manual root override but keeps envelope.
        let loop_on: serde_json::Value =
            serde_json::from_str(&core.sampler_set_loop_json(true)).expect("loop JSON");
        assert_eq!(loop_on["ok"], true);
        assert_eq!(loop_on["loop"], true);
        let looped_state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(looped_state["loop"], true);
        let reloaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(reloaded["root_pitch"], 69);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["root_override"], false);
        assert_eq!(state["sustain"], 0.5);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sampler_filter_shapes_the_triggered_sample_and_validates_its_settings() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-sampler-filter-{}-{}.wav",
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
        assert_eq!(loaded["ok"], true);
        let initial: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(initial["filter_mode"], 0);
        assert_eq!(initial["filter_name"], "OFF");
        assert_eq!(initial["filter_cutoff_hz"], 20_000.0);
        assert_eq!(initial["filter_resonance"], 0.0);
        let raw: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let raw_peak = raw["peak"].as_f64().expect("peak");
        assert!((raw_peak - 0.6).abs() < 0.05, "raw peak {raw_peak}");

        let lowpass: serde_json::Value =
            serde_json::from_str(&core.sampler_set_filter_json(1, 100.0, 0.0))
                .expect("filter JSON");
        assert_eq!(lowpass["ok"], true);
        assert_eq!(lowpass["filter_name"], "LP");
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["filter_mode"], 1);
        assert_eq!(state["filter_cutoff_hz"], 100.0);
        let filtered: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let lowpass_peak = filtered["peak"].as_f64().expect("peak");
        assert!(
            lowpass_peak < 0.15 && lowpass_peak > 0.0,
            "low-pass peak {lowpass_peak}"
        );

        let highpass: serde_json::Value =
            serde_json::from_str(&core.sampler_set_filter_json(2, 100.0, 0.0))
                .expect("filter JSON");
        assert_eq!(highpass["ok"], true);
        let highpassed: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let highpass_peak = highpassed["peak"].as_f64().expect("peak");
        assert!(
            (0.4..0.7).contains(&highpass_peak),
            "high-pass peak {highpass_peak}"
        );

        let bandpass: serde_json::Value =
            serde_json::from_str(&core.sampler_set_filter_json(3, 100.0, 0.0))
                .expect("filter JSON");
        assert_eq!(bandpass["ok"], true);
        assert_eq!(bandpass["filter_name"], "BP");
        let bandpassed: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let bandpass_peak = bandpassed["peak"].as_f64().expect("peak");
        assert!(
            bandpass_peak > 0.02 && bandpass_peak < 0.4,
            "band-pass peak {bandpass_peak}"
        );

        // Invalid settings leave the current filter untouched.
        for invalid in [
            core.sampler_set_filter_json(4, 1_000.0, 0.0),
            core.sampler_set_filter_json(1, 10.0, 0.0),
            core.sampler_set_filter_json(1, 25_000.0, 0.0),
            core.sampler_set_filter_json(1, 1_000.0, 1.5),
            core.sampler_set_filter_json(1, f32::NAN, 0.0),
        ] {
            let parsed: serde_json::Value = serde_json::from_str(&invalid).expect("filter JSON");
            assert_eq!(parsed["code"], "invalid_filter", "{parsed}");
        }
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["filter_mode"], 3);
        assert_eq!(state["filter_cutoff_hz"], 100.0);

        // Reloading a region keeps the filter; OFF restores the raw peak.
        let reloaded: serde_json::Value =
            serde_json::from_str(&core.sampler_load_region_json(track, region)).expect("load JSON");
        assert_eq!(reloaded["ok"], true);
        let state: serde_json::Value =
            serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
        assert_eq!(state["filter_mode"], 3);
        assert_eq!(state["filter_cutoff_hz"], 100.0);
        let off: serde_json::Value =
            serde_json::from_str(&core.sampler_set_filter_json(0, 20_000.0, 0.0))
                .expect("filter JSON");
        assert_eq!(off["ok"], true);
        let restored: serde_json::Value =
            serde_json::from_str(&core.sampler_trigger_note_json(69)).expect("trigger JSON");
        let restored_peak = restored["peak"].as_f64().expect("peak");
        assert!(
            (restored_peak - raw_peak).abs() < 0.05,
            "restored peak {restored_peak}"
        );
        let _ = std::fs::remove_file(&path);
    }
}
