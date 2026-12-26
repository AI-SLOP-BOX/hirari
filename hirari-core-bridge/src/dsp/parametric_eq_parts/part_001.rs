
use std::sync::atomic::{AtomicU32, Ordering};

/// DSP parameters stay in Hz, dB, Q, and discrete type values. The effect-chain
/// boundary translates them to its shared normalized 0..=1 control scale.
pub const PARAM_COUNT: usize = 20;

// Parameter ids. Keep the table in `builtin_effect_names` aligned with these.
pub const ID_HPF_ENABLED: usize = 0;
pub const ID_HPF_FREQ: usize = 1;
const ID_BAND_BASE: usize = 2; // 4 bands x (type, freq, gain, Q)
pub const ID_LPF_ENABLED: usize = 18;
pub const ID_LPF_FREQ: usize = 19;

const BANDS: usize = 4;

pub fn is_band_type_parameter(id: usize) -> bool {
    id >= ID_BAND_BASE && id < ID_LPF_ENABLED && (id - ID_BAND_BASE) % 4 == 0
}

pub const FREQ_MIN: f32 = 20.0;
pub const FREQ_MAX: f32 = 20_000.0;
pub const GAIN_MAX_DB: f32 = 24.0;
pub const Q_MIN: f32 = 0.1;
pub const Q_MAX: f32 = 16.0;
pub const HPF_FREQ_MAX: f32 = 2_000.0;
pub const LPF_FREQ_MIN: f32 = 200.0;

/// Band types as stored in the type parameter.
pub const BAND_PEAK: f32 = 0.0;
pub const BAND_LOW_SHELF: f32 = 1.0;
pub const BAND_HIGH_SHELF: f32 = 2.0;
pub const BAND_NOTCH: f32 = 3.0;

const SMOOTHING_SECONDS: f32 = 0.005;

/// One second-order section. Stored in normalized (b/a0, a/a0) form.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    const FLAT: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    const SILENT: Self = Self {
        b0: 0.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    fn is_flat(&self) -> bool {
        self.b0 == 1.0 && self.b1 == 0.0 && self.b2 == 0.0 && self.a1 == 0.0 && self.a2 == 0.0
    }
}

/// Transposed direct form II state for one section on one channel.
#[derive(Clone, Copy)]
struct SectionState {
    z1: f32,
    z2: f32,
}

impl SectionState {
    const ZERO: Self = Self { z1: 0.0, z2: 0.0 };

    fn apply(&mut self, input: f32, c: &Biquad) -> f32 {
        let output = c.b0 * input + self.z1;
        let z1 = c.b1 * input - c.a1 * output + self.z2;
        let z2 = c.b2 * input - c.a2 * output;
        if !output.is_finite() || !z1.is_finite() || !z2.is_finite() {
            *self = Self::ZERO;
            return 0.0;
        }
        self.z1 = z1;
        self.z2 = z2;
        // Flush the denormal bias a silent channel otherwise accumulates.
        if self.z1.abs() < 1.0e-20 {
            self.z1 = 0.0;
        }
        if self.z2.abs() < 1.0e-20 {
            self.z2 = 0.0;
        }
        output
    }
}

/// Live audio-thread state: coefficient targets and per-channel sections.
struct EqRuntime {
    sample_rate: f32,
    /// Coefficients the last block derived from the published parameters.
    targets: [Biquad; 2 + BANDS],
    /// Coefficients the block render actually applies, gliding toward targets.
    current: [Biquad; 2 + BANDS],
    sections: [[SectionState; 2 + BANDS]; 2],
    /// One-pole glide factor for the current sample rate.
    glide: f32,
}

impl EqRuntime {
    fn new(sample_rate: f64) -> Self {
        let sample_rate = usable_sample_rate(sample_rate).unwrap_or(48_000.0);
        Self {
            sample_rate,
            targets: [Biquad::FLAT; 2 + BANDS],
            current: [Biquad::FLAT; 2 + BANDS],
            sections: [[SectionState::ZERO; 2 + BANDS]; 2],
            glide: 1.0,
        }
    }

    /// Recomputes the target sections from one block's parameter snapshot.
    fn retarget(&mut self, params: &[f32; PARAM_COUNT]) {
        let sr = self.sample_rate;
        self.targets[0] = if params[ID_HPF_ENABLED] >= 0.5 {
            high_pass(params[ID_HPF_FREQ].clamp(FREQ_MIN, HPF_FREQ_MAX), sr)
        } else {
            Biquad::FLAT
        };
        for band in 0..BANDS {
            let base = ID_BAND_BASE + band * 4;
            let frequency = params[base + 1].clamp(FREQ_MIN, FREQ_MAX);
            let gain = params[base + 2].clamp(-GAIN_MAX_DB, GAIN_MAX_DB);
            let q = params[base + 3].clamp(Q_MIN, Q_MAX);
            self.targets[1 + band] = match params[base].clamp(BAND_PEAK, BAND_NOTCH).round() as i32
            {
                1 => shelf(frequency, gain, q, sr, false),
                2 => shelf(frequency, gain, q, sr, true),
                3 => notch(frequency, q, sr),
                // A zero-gain band is mathematically flat; keeping the exact
                // FLAT identity here also lets the render skip the section.
                _ if gain == 0.0 => Biquad::FLAT,
                _ => peak(frequency, gain, q, sr),
            };
        }
        self.targets[1 + BANDS] = if params[ID_LPF_ENABLED] >= 0.5 {
            low_pass(
                params[ID_LPF_FREQ].clamp(LPF_FREQ_MIN, FREQ_MAX),
                1.0 / 2.0_f32.sqrt(),
                sr,
            )
        } else {
            Biquad::FLAT
        };
        // A ramp that settles a parameter step in about SMOOTHING_SECONDS.
        let tau = (SMOOTHING_SECONDS * sr).max(1.0);
        self.glide = 1.0 - (-1.0 / tau).exp();
    }

    /// Glides the applied coefficients one sample toward the targets.
    fn glide_step(&mut self) {
        for (applied, target) in self.current.iter_mut().zip(self.targets.iter()) {
            if applied.is_flat() && target.is_flat() {
                continue;
            }
            if (applied.b0 - target.b0).abs() < 1.0e-9
                && (applied.b1 - target.b1).abs() < 1.0e-9
                && (applied.b2 - target.b2).abs() < 1.0e-9
                && (applied.a1 - target.a1).abs() < 1.0e-9
                && (applied.a2 - target.a2).abs() < 1.0e-9
            {
                *applied = *target;
            } else {
                applied.b0 += (target.b0 - applied.b0) * self.glide;
                applied.b1 += (target.b1 - applied.b1) * self.glide;
                applied.b2 += (target.b2 - applied.b2) * self.glide;
                applied.a1 += (target.a1 - applied.a1) * self.glide;
                applied.a2 += (target.a2 - applied.a2) * self.glide;
            }
        }
    }

    fn render(&mut self, channels: *mut *mut f32, channel_count: u32, frames: usize) {
        if channels.is_null() {
            return;
        }
        let count = (channel_count as usize).min(self.sections.len());
        for frame in 0..frames {
            self.glide_step();
            for channel in 0..count {
                let samples = unsafe { *channels.add(channel) };
                if samples.is_null() {
                    continue;
                }
                let mut sample = unsafe { *samples.add(frame) };
                if !sample.is_finite() {
                    // A non-finite sample poisons every section it touches;
                    // zero it before the filters so the block stays finite.
                    sample = 0.0;
                }
                for section in 0..self.targets.len() {
                    let applied = self.current[section];
                    if applied.is_flat() {
                        // An identity section has no useful delay state. Clear
                        // it so disabling and re-enabling a band cannot revive
                        // stale filter history as a transient.
                        self.sections[channel][section] = SectionState::ZERO;
                        continue;
                    }
                    sample = self.sections[channel][section].apply(sample, &applied);
                }
                unsafe { *samples.add(frame) = sample };
            }
        }
    }
}

/// The control/audio boundary. Parameters are published atomically; the audio
/// thread snapshots them once per block and never writes them.
pub struct ParametricEqState {
    params: [AtomicU32; PARAM_COUNT],
    runtime: std::cell::UnsafeCell<EqRuntime>,
}

/// The persisted blob: versioned magic (`HEQ1`), then raw parameter values.
const BLOB_MAGIC: &[u8; 4] = b"HEQ1";
pub const BLOB_LEN: usize = BLOB_MAGIC.len() + PARAM_COUNT * 4;

fn clamp_parameter(id: usize, value: f32) -> f32 {
    let value = if value.is_finite() {
        value
    } else {
        return default_parameter(id);
    };
    match id {
        ID_HPF_ENABLED | ID_LPF_ENABLED => {
            if value >= 0.5 {
                1.0
            } else {
                0.0
            }
        }
        ID_HPF_FREQ => value.clamp(FREQ_MIN, HPF_FREQ_MAX),
        ID_LPF_FREQ => value.clamp(LPF_FREQ_MIN, FREQ_MAX),
        _ => {
            let field = (id - ID_BAND_BASE) % 4;
            match field {
                0 => value.clamp(BAND_PEAK, BAND_NOTCH).round(),
                1 => value.clamp(FREQ_MIN, FREQ_MAX),
                2 => value.clamp(-GAIN_MAX_DB, GAIN_MAX_DB),
                _ => value.clamp(Q_MIN, Q_MAX),
            }
        }
    }
}

pub fn default_parameter(id: usize) -> f32 {
    match id {
        ID_HPF_ENABLED | ID_LPF_ENABLED => 0.0,
        ID_HPF_FREQ => 80.0,
        ID_LPF_FREQ => 18_000.0,
        _ => {
            let field = (id - ID_BAND_BASE) % 4;
            match field {
                0 => BAND_PEAK,
                1 => [100.0, 500.0, 3_000.0, 10_000.0][(id - ID_BAND_BASE) / 4],
                2 => 0.0,
                _ => 0.71,
            }
        }
    }
}

/// The effect-chain API exposes every parameter on a normalized 0..=1 scale.
/// Keep the DSP state in useful units, and translate only at that boundary.
pub fn from_normalized_parameter(id: usize, value: f32) -> Option<f32> {
    if id >= PARAM_COUNT || !value.is_finite() {
        return None;
    }
    let value = value.clamp(0.0, 1.0);
    let raw = match id {
        ID_HPF_ENABLED | ID_LPF_ENABLED => value,
        ID_HPF_FREQ => log_map(value, FREQ_MIN, HPF_FREQ_MAX),
        ID_LPF_FREQ => log_map(value, LPF_FREQ_MIN, FREQ_MAX),
        _ => {
            let field = (id - ID_BAND_BASE) % 4;
            match field {
                0 => (value * BAND_NOTCH).round(),
                1 => log_map(value, FREQ_MIN, FREQ_MAX),
                2 => -GAIN_MAX_DB + value * (2.0 * GAIN_MAX_DB),
                _ => log_map(value, Q_MIN, Q_MAX),
            }
        }
    };
    Some(clamp_parameter(id, raw))
}

pub fn to_normalized_parameter(id: usize, value: f32) -> Option<f32> {
    if id >= PARAM_COUNT || !value.is_finite() {
        return None;
    }
    let value = clamp_parameter(id, value);
    let normalized = match id {
        ID_HPF_ENABLED | ID_LPF_ENABLED => value,
        ID_HPF_FREQ => inverse_log_map(value, FREQ_MIN, HPF_FREQ_MAX),
        ID_LPF_FREQ => inverse_log_map(value, LPF_FREQ_MIN, FREQ_MAX),
        _ => {
            let field = (id - ID_BAND_BASE) % 4;
            match field {
                0 => value / BAND_NOTCH,
                1 => inverse_log_map(value, FREQ_MIN, FREQ_MAX),
                2 => (value + GAIN_MAX_DB) / (2.0 * GAIN_MAX_DB),
                _ => inverse_log_map(value, Q_MIN, Q_MAX),
            }
        }
    };
    Some(normalized.clamp(0.0, 1.0))
}

fn log_map(normalized: f32, min: f32, max: f32) -> f32 {
    min * (max / min).powf(normalized)
}

fn inverse_log_map(value: f32, min: f32, max: f32) -> f32 {
    (value / min).ln() / (max / min).ln()
}

impl ParametricEqState {
    pub fn new(sample_rate: f64) -> Self {
        let params: [AtomicU32; PARAM_COUNT] =
            std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits()));
        for (id, slot) in params.iter().enumerate() {
            slot.store(default_parameter(id).to_bits(), Ordering::Relaxed);
        }
        Self {
            params,
            runtime: std::cell::UnsafeCell::new(EqRuntime::new(sample_rate)),
        }
    }

    /// The runtime is only reached from the audio render path and the quiesced
    /// prepare/reset paths, matching the other built-ins. Those paths never
    /// overlap, so mutable access through `&self` is sound by design.
    #[allow(clippy::mut_from_ref)] // audio-thread-only interior state by design
    fn runtime(&self) -> &mut EqRuntime {
        unsafe { &mut *self.runtime.get() }
    }

    pub fn set_parameter(&self, id: usize, value: f32) {
        if id >= PARAM_COUNT {
            return;
        }
        self.params[id].store(clamp_parameter(id, value).to_bits(), Ordering::Relaxed);
    }

    pub fn get_parameter(&self, id: usize) -> f32 {
        if id >= PARAM_COUNT {
            return 0.0;
        }
        f32::from_bits(self.params[id].load(Ordering::Relaxed))
    }

    pub fn prepare(&self, sample_rate: f64) {
        let runtime = self.runtime();
        runtime.sample_rate = usable_sample_rate(sample_rate).unwrap_or(runtime.sample_rate);
        runtime.sections = [[SectionState::ZERO; 2 + BANDS]; 2];
        runtime.current = [Biquad::FLAT; 2 + BANDS];
    }

    pub fn reset(&self) {
        let runtime = self.runtime();
        runtime.sections = [[SectionState::ZERO; 2 + BANDS]; 2];
    }

    pub fn process(&self, channels: *mut *mut f32, channel_count: u32, frames: u32) {
        if frames == 0 {
            return;
        }
        let runtime = self.runtime();
        let mut snapshot = [0.0f32; PARAM_COUNT];
        for (id, slot) in snapshot.iter_mut().enumerate() {
            *slot = f32::from_bits(self.params[id].load(Ordering::Relaxed));
        }
        runtime.retarget(&snapshot);
        runtime.render(channels, channel_count, frames as usize);
    }

    /// Serialized parameters; the shared host envelope keeps bypass/mix.
    ///
    /// # Safety
    ///
    /// `output` must be valid for writes of `capacity` bytes.
    pub unsafe fn save_state(&self, output: *mut u8, capacity: usize) -> usize {
        if output.is_null() || capacity < BLOB_LEN {
            return 0;
        }
        let mut blob = [0u8; BLOB_LEN];
        blob[..4].copy_from_slice(BLOB_MAGIC);
        for (id, slot) in blob[4..].chunks_exact_mut(4).enumerate() {
            slot.copy_from_slice(&self.params[id].load(Ordering::Relaxed).to_le_bytes());
        }
        unsafe { std::ptr::copy_nonoverlapping(blob.as_ptr(), output, BLOB_LEN) };
        BLOB_LEN
    }

    /// Restores parameters from a blob this engine wrote. Invalid blobs are
    /// rejected before any parameter is changed.
    ///
    /// # Safety
    ///
    /// `bytes` must be valid for reads of `size` bytes.
    pub unsafe fn restore_state(&self, bytes: *const u8, size: usize) -> bool {
        if bytes.is_null() || size != BLOB_LEN {
            return false;
        }
        let blob = unsafe { std::slice::from_raw_parts(bytes, size) };
        if blob[..4] != *BLOB_MAGIC {
            return false;
        }
        for (id, slot) in blob[4..].chunks_exact(4).enumerate() {
            let value = f32::from_le_bytes(slot.try_into().unwrap());
            self.params[id].store(clamp_parameter(id, value).to_bits(), Ordering::Relaxed);
        }
        // Filter state is dropped, not restored: coefficients depend on the
        // current sample rate, and a fresh engine starts silent anyway.
        self.reset();
        true
    }
}

/// The exact magnitude response in dB at `frequency` for one normalized
/// parameter snapshot (REQ-669). Builds the same sections the audio thread's
/// `retarget` builds, then evaluates the cascade analytically, so a UI curve
/// drawn from this cannot disagree with what the filters render.
pub fn magnitude_response_db(
    sample_rate: f64,
    normalized: &[f32; PARAM_COUNT],
    frequency_hz: f64,
) -> f32 {
    let Some(sr) = usable_sample_rate(sample_rate) else {
        return 0.0;
    };
    // The caller speaks the effect-chain's normalized scale; the section
    // builders below speak raw Hz/dB/Q/type units.
    let mut params = [0.0_f32; PARAM_COUNT];
    for (id, value) in normalized.iter().take(PARAM_COUNT).enumerate() {
        params[id] = from_normalized_parameter(id, *value).unwrap_or(default_parameter(id));
    }
    let frequency = frequency_hz.clamp(1.0, sr as f64 * 0.5);
    let mut sections: Vec<Biquad> = Vec::with_capacity(1 + BANDS + 1);
    sections.push(if params[ID_HPF_ENABLED] >= 0.5 {
        high_pass(params[ID_HPF_FREQ].clamp(FREQ_MIN, HPF_FREQ_MAX), sr)
    } else {
        Biquad::FLAT
    });
    for band in 0..BANDS {
        let base = ID_BAND_BASE + band * 4;
        let band_frequency = params[base + 1].clamp(FREQ_MIN, FREQ_MAX);
        let gain = params[base + 2].clamp(-GAIN_MAX_DB, GAIN_MAX_DB);
        let q = params[base + 3].clamp(Q_MIN, Q_MAX);
        sections.push(
            match params[base].clamp(BAND_PEAK, BAND_NOTCH).round() as i32 {
                1 => shelf(band_frequency, gain, q, sr, false),
                2 => shelf(band_frequency, gain, q, sr, true),
                3 => notch(band_frequency, q, sr),
                _ if gain == 0.0 => Biquad::FLAT,
                _ => peak(band_frequency, gain, q, sr),
            },
        );
    }
    sections.push(if params[ID_LPF_ENABLED] >= 0.5 {
        low_pass(
            params[ID_LPF_FREQ].clamp(LPF_FREQ_MIN, FREQ_MAX),
            1.0 / 2.0_f32.sqrt(),
            sr,
        )
    } else {
        Biquad::FLAT
    });
    let w = 2.0 * std::f64::consts::PI * frequency / sr as f64;
    if w >= std::f64::consts::PI {
        return 0.0;
    }
    let (cos_w, sin_w) = (w.cos() as f32, w.sin() as f32);
    let (cos_2w, sin_2w) = ((2.0 * w).cos() as f32, (2.0 * w).sin() as f32);
    let mut magnitude_sq = 1.0_f32;
    for section in &sections {
        if section.is_flat() {
            continue;
        }
        let numerator_re = section.b0 + section.b1 * cos_w + section.b2 * cos_2w;
        let numerator_im = -(section.b1 * sin_w + section.b2 * sin_2w);
        let denominator_re = 1.0 + section.a1 * cos_w + section.a2 * cos_2w;
        let denominator_im = -(section.a1 * sin_w + section.a2 * sin_2w);
        let denominator_sq = denominator_re * denominator_re + denominator_im * denominator_im;
        if denominator_sq < 1.0e-20 {
            continue;
        }
        let section_sq =
            (numerator_re * numerator_re + numerator_im * numerator_im) / denominator_sq;
        magnitude_sq *= section_sq;
    }
    10.0 * magnitude_sq.max(1.0e-20).log10()
}

fn usable_sample_rate(sample_rate: f64) -> Option<f32> {
    crate::dsp_limits::is_supported_sample_rate(sample_rate).then_some(sample_rate as f32)
}

fn high_pass(cutoff: f32, sr: f32) -> Biquad {
    if cutoff >= sr * 0.5 {
        return Biquad::SILENT;
    }
    let (b0, b1, b2, a0, a1, a2) =
        rbj_parts(cutoff, sr, 1.0 / 2.0_f32.sqrt(), |_, cosw0, alpha| {
            (
                (1.0 + cosw0) * 0.5,
                -(1.0 + cosw0),
                (1.0 + cosw0) * 0.5,
                1.0 + alpha,
                -2.0 * cosw0,
                1.0 - alpha,
            )
        });
    normalize(b0, b1, b2, a0, a1, a2)
}

fn low_pass(cutoff: f32, q: f32, sr: f32) -> Biquad {
    let (b0, b1, b2, a0, a1, a2) = rbj_parts(cutoff, sr, q, |_w0, cosw0, alpha| {
        (
            (1.0 - cosw0) * 0.5,
            1.0 - cosw0,
            (1.0 - cosw0) * 0.5,
            1.0 + alpha,
            -2.0 * cosw0,
            1.0 - alpha,
        )
    });
    normalize(b0, b1, b2, a0, a1, a2)
}

fn peak(frequency: f32, gain_db: f32, q: f32, sr: f32) -> Biquad {
    let amplitude = 10.0f32.powf(gain_db / 40.0);
    let (b0, b1, b2, a0, a1, a2) = rbj_parts(frequency, sr, q, |_w0, cosw0, alpha| {
        (
            1.0 + alpha * amplitude,
            -2.0 * cosw0,
            1.0 - alpha * amplitude,
            1.0 + alpha / amplitude,
            -2.0 * cosw0,
            1.0 - alpha / amplitude,
        )
    });
    normalize(b0, b1, b2, a0, a1, a2)
}

fn shelf(frequency: f32, gain_db: f32, q: f32, sr: f32, high: bool) -> Biquad {
    let amplitude = 10.0f32.powf(gain_db / 40.0);
    let (b0, b1, b2, a0, a1, a2) = rbj_parts(frequency, sr, q, |_w0, cosw0, alpha| {
        let slope = 2.0 * amplitude.sqrt() * alpha;
        let (ap1, am1) = (amplitude + 1.0, amplitude - 1.0);
        if high {
            (
                amplitude * (ap1 + am1 * cosw0 + slope),
                -2.0 * amplitude * (am1 + ap1 * cosw0),
                amplitude * (ap1 + am1 * cosw0 - slope),
                ap1 - am1 * cosw0 + slope,
                2.0 * (am1 - ap1 * cosw0),
                ap1 - am1 * cosw0 - slope,
            )
        } else {
            (
                amplitude * (ap1 - am1 * cosw0 + slope),
                2.0 * amplitude * (am1 - ap1 * cosw0),
                amplitude * (ap1 - am1 * cosw0 - slope),
                ap1 + am1 * cosw0 + slope,
                -2.0 * (am1 + ap1 * cosw0),
                ap1 + am1 * cosw0 - slope,
            )
        }
    });
    normalize(b0, b1, b2, a0, a1, a2)
}

fn notch(frequency: f32, q: f32, sr: f32) -> Biquad {
    let (b0, b1, b2, a0, a1, a2) = rbj_parts(frequency, sr, q, |_w0, cosw0, alpha| {
        (
            1.0,
            -2.0 * cosw0,
            1.0,
            1.0 + alpha,
            -2.0 * cosw0,
            1.0 - alpha,
        )
    });
    normalize(b0, b1, b2, a0, a1, a2)
}

fn rbj_parts(
    frequency: f32,
    sr: f32,
    q: f32,
    formula: impl Fn(f32, f32, f32) -> (f32, f32, f32, f32, f32, f32),
) -> (f32, f32, f32, f32, f32, f32) {
    let frequency = frequency.clamp(FREQ_MIN, FREQ_MAX);
    let w0 = 2.0 * std::f32::consts::PI * frequency / sr;
    // At or above Nyquist, this generic response has no in-band effect.
    // Return a finite identity section instead of singular coefficients.
    if w0 >= std::f32::consts::PI {
        return (1.0, -2.0, 1.0, 1.0, -2.0, 1.0);
    }
    let alpha = w0.sin() / (2.0 * q.max(0.01));
    formula(w0, w0.cos(), alpha)
}

fn normalize(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Biquad {
    if !a0.is_finite() || a0.abs() < 1.0e-12 {
        return Biquad::FLAT;
    }
    Biquad {
        b0: b0 / a0,
        b1: b1 / a0,
        b2: b2 / a0,
        a1: a1 / a0,
        a2: a2 / a0,
    }
}

/// FFI surface used by `native_builtin_dsp.rs`.
pub fn hirari_parametric_eq_create(sample_rate: f64) -> *mut std::ffi::c_void {
    Box::into_raw(Box::new(ParametricEqState::new(sample_rate))).cast()
}

pub fn hirari_parametric_eq_destroy(state: *mut std::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<ParametricEqState>()) });
    }
}

/// `state` must be a live handle; the audio callback may hold it concurrently
/// with control-thread parameter publishes, so every field it touches is an
/// atomic or reached through the same UnsafeCell discipline as the other kinds.
pub unsafe fn hirari_parametric_eq_process(
    state: *const std::ffi::c_void,
    channels: *mut *mut f32,
    channel_count: u32,
    frames: u32,
) {
    if let Some(state) = unsafe { state.cast::<ParametricEqState>().as_ref() } {
        state.process(channels, channel_count, frames);
    }
}
