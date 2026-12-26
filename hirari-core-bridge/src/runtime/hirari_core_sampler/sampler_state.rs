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
