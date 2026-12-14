//! Six-band parametric EQ, the missing staple of the built-in catalog.
//!
//! Layout: high-pass, four fully parametric bands, low-pass. The engine keeps
//! one biquad per filter section and channel and re-derives target coefficients from the
//! published parameters at every block, so control-thread edits never touch
//! audio-thread state: they land in atomics and the next block reads them.
//! Coefficients glide toward their targets with a short one-pole ramp, which
//! keeps automation click-free without a lookahead buffer, and every parameter
//! is clamped and finite-checked at the boundary.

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

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;
    const BLOCK: u32 = 512;

    /// Stereo test rig: input vectors plus the pointer table the FFI takes.
    struct Rig {
        left: Vec<f32>,
        right: Vec<f32>,
        pointers: [*mut f32; 2],
    }

    impl Rig {
        fn filled(input: &[f32]) -> Self {
            let left = input.to_vec();
            let right = input.to_vec();
            let mut rig = Self {
                left,
                right,
                pointers: [std::ptr::null_mut(); 2],
            };
            rig.pointers[0] = rig.left.as_mut_ptr();
            rig.pointers[1] = rig.right.as_mut_ptr();
            rig
        }

        fn empty(frames: usize) -> Self {
            Self::filled(&vec![0.0; frames])
        }

        /// Renders the whole buffer through `state` in engine-sized blocks.
        fn run(&mut self, state: &ParametricEqState) {
            let frames = self.left.len();
            for start in (0..frames).step_by(BLOCK as usize) {
                let end = (start + BLOCK as usize).min(frames);
                self.pointers[0] = self.left[start..end].as_mut_ptr();
                self.pointers[1] = self.right[start..end].as_mut_ptr();
                state.process(self.pointers.as_mut_ptr(), 2, (end - start) as u32);
            }
        }

        fn tail(&self) -> &[f32] {
            &self.left[self.left.len() - 4_096..]
        }
    }

    /// The host calls set_parameter per id; this applies a full set at once.
    fn apply(state: &ParametricEqState, values: &[(usize, f32)]) {
        for &(id, value) in values {
            state.set_parameter(id, value);
        }
    }

    fn rms(samples: &[f32]) -> f32 {
        let sum: f32 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len() as f32).sqrt()
    }

    fn measure_gain_db(samples: &[f32], input_rms: f32) -> f32 {
        20.0 * (rms(samples) / input_rms).log10()
    }

    fn sine(freq: f64, sr: f64, frames: usize, amplitude: f32) -> Vec<f32> {
        (0..frames)
            .map(|n| amplitude * (2.0 * std::f64::consts::PI * freq * n as f64 / sr).sin() as f32)
            .collect()
    }

    fn eq(values: &[(usize, f32)]) -> ParametricEqState {
        let state = ParametricEqState::new(SR);
        apply(&state, values);
        state
    }

    #[test]
    fn defaults_are_flat_and_transparent() {
        let state = ParametricEqState::new(SR);
        for id in 0..PARAM_COUNT {
            assert_eq!(state.get_parameter(id), default_parameter(id), "id {id}");
        }
        let input = sine(1_000.0, SR, 16_384, 0.5);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.5 / 2.0_f32.sqrt());
        assert!((gain - 0.0).abs() < 0.1, "measured {gain} dB");
    }

    #[test]
    fn peak_band_boosts_its_center() {
        let state = eq(&[(2, BAND_PEAK), (3, 1_000.0), (4, 12.0), (5, 1.0)]);
        let input = sine(1_000.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!((gain - 12.0).abs() < 0.6, "measured {gain} dB");
    }

    #[test]
    fn notch_kills_its_center() {
        let state = eq(&[(2, BAND_NOTCH), (3, 1_000.0), (5, 4.0)]);
        let input = sine(1_000.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!(gain < -24.0, "measured {gain} dB");
    }

    #[test]
    fn hpf_attenuates_below_its_cutoff() {
        let state = eq(&[(ID_HPF_ENABLED, 1.0), (ID_HPF_FREQ, 200.0)]);
        let input = sine(20.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!(gain < -18.0, "measured {gain} dB");
    }

    #[test]
    fn lpf_attenuates_above_its_cutoff() {
        let state = eq(&[(ID_LPF_ENABLED, 1.0), (ID_LPF_FREQ, 2_000.0)]);
        let input = sine(15_000.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!(gain < -18.0, "measured {gain} dB");
    }

    #[test]
    fn low_shelf_boosts_the_bass() {
        // Keep the test tone well below the shelf knee, and use four exact
        // cycles in the measurement window so partial-cycle RMS cannot bias it.
        let state = eq(&[(2, BAND_LOW_SHELF), (3, 200.0), (4, 9.0), (5, 0.7)]);
        let input = sine(SR / 1_024.0, SR, 16_384, 0.4);
        let mut rig = Rig::filled(&input);
        rig.run(&state);
        let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
        assert!((gain - 9.0).abs() < 1.0, "measured {gain} dB");
    }

    #[test]
    fn parameter_edits_are_clamped_and_rejected_when_non_finite() {
        let state = ParametricEqState::new(SR);
        state.set_parameter(3, 30_000.0);
        assert_eq!(state.get_parameter(3), FREQ_MAX);
        state.set_parameter(4, 99.0);
        assert_eq!(state.get_parameter(4), GAIN_MAX_DB);
        state.set_parameter(5, 0.001);
        assert_eq!(state.get_parameter(5), Q_MIN);
        state.set_parameter(2, 7.5);
        assert_eq!(state.get_parameter(2), BAND_NOTCH);
        state.set_parameter(3, f32::NAN);
        assert_eq!(state.get_parameter(3), default_parameter(3));
        state.set_parameter(4, f32::INFINITY);
        assert_eq!(state.get_parameter(4), default_parameter(4));
    }

    #[test]
    fn state_blob_round_trips_parameters() {
        let values = [
            (0usize, 1.0f32),
            (1, 120.0),
            (2, BAND_HIGH_SHELF),
            (3, 4_000.0),
            (4, -6.0),
            (5, 2.0),
            (ID_LPF_ENABLED, 1.0),
            (ID_LPF_FREQ, 9_000.0),
        ];
        let state = eq(&values);
        let mut blob = [0u8; BLOB_LEN];
        let written = unsafe { state.save_state(blob.as_mut_ptr(), blob.len()) };
        assert_eq!(written, BLOB_LEN);

        let restored = ParametricEqState::new(SR);
        assert!(unsafe { restored.restore_state(blob.as_ptr(), blob.len()) });
        for id in 0..PARAM_COUNT {
            assert_eq!(
                restored.get_parameter(id),
                state.get_parameter(id),
                "id {id}"
            );
        }
    }

    #[test]
    fn state_blob_rejects_foreign_or_truncated_input() {
        let state = ParametricEqState::new(SR);
        let mut blob = [0u8; BLOB_LEN];
        let written = unsafe { state.save_state(blob.as_mut_ptr(), blob.len()) };
        assert_eq!(written, BLOB_LEN);
        blob[0] = b'X';
        assert!(!unsafe { state.restore_state(blob.as_ptr(), blob.len()) });
        assert!(!unsafe { state.restore_state(blob.as_ptr(), blob.len() - 1) });
        assert!(!unsafe { state.restore_state(std::ptr::null(), blob.len()) });
    }

    #[test]
    fn rapid_parameter_moves_stay_finite_and_bounded() {
        // Slam the master gain of band 1 every block while a sine runs; the
        // glide must keep every sample inside a sane envelope, with no NaN or
        // runaway that would later clip a mix.
        let state = ParametricEqState::new(SR);
        apply(&state, &[(2, BAND_PEAK), (3, 500.0), (4, 24.0), (5, 0.7)]);
        let frames = BLOCK as usize * 16;
        let mut rig = Rig::filled(&sine(500.0, SR, frames, 0.3));
        for block in 0..16 {
            if block % 2 == 1 {
                state.set_parameter(4, -24.0);
            } else {
                state.set_parameter(4, 24.0);
            }
            let start = block * BLOCK as usize;
            rig.pointers[0] = rig.left[start..start + BLOCK as usize].as_mut_ptr();
            rig.pointers[1] = rig.right[start..start + BLOCK as usize].as_mut_ptr();
            state.process(rig.pointers.as_mut_ptr(), 2, BLOCK);
        }
        for sample in rig.left.iter().chain(rig.right.iter()) {
            assert!(sample.is_finite(), "non-finite sample in output");
            assert!(sample.abs() <= 8.0, "runaway sample {sample}");
        }
    }

    #[test]
    fn reset_clears_filter_memory() {
        let state = eq(&[(2, BAND_PEAK), (3, 1_000.0), (4, 12.0), (5, 8.0)]);
        let mut warm = Rig::empty(4_096);
        for frame in warm.left.iter_mut() {
            *frame = 0.5;
        }
        warm.pointers[0] = warm.left.as_mut_ptr();
        warm.pointers[1] = warm.right.as_mut_ptr();
        state.process(warm.pointers.as_mut_ptr(), 2, 4_096);
        state.reset();
        let mut rig = Rig::empty(64);
        rig.run(&state);
        assert!(rig.left.iter().all(|s| s.abs() < 1.0e-6));
    }

    #[test]
    fn mono_blocks_process_the_single_channel() {
        let state = eq(&[(2, BAND_PEAK), (3, 1_000.0), (4, 12.0), (5, 1.0)]);
        let input = sine(1_000.0, SR, 8_192, 0.4);
        let mut mono = input.clone();
        let mut pointers = [mono.as_mut_ptr(), std::ptr::null_mut()];
        for chunk_start in (0..mono.len()).step_by(BLOCK as usize) {
            let end = (chunk_start + BLOCK as usize).min(mono.len());
            pointers[0] = mono[chunk_start..end].as_mut_ptr();
            state.process(pointers.as_mut_ptr(), 1, (end - chunk_start) as u32);
        }
        let gain = measure_gain_db(&mono[mono.len() - 2_048..], 0.4 / 2.0_f32.sqrt());
        assert!((gain - 12.0).abs() < 0.6, "measured {gain} dB");
    }

    #[test]
    fn response_tracks_the_sample_rate() {
        for sr in [44_100.0f64, 96_000.0] {
            let state = ParametricEqState::new(sr);
            apply(&state, &[(2, BAND_PEAK), (3, 1_000.0), (4, 12.0), (5, 1.0)]);
            let input = sine(1_000.0, sr, 24_000, 0.4);
            let mut rig = Rig::filled(&input);
            rig.run(&state);
            let gain = measure_gain_db(rig.tail(), 0.4 / 2.0_f32.sqrt());
            assert!((gain - 12.0).abs() < 0.8, "sr {sr}: measured {gain} dB");
        }
    }

    #[test]
    fn unsupported_rates_fall_back_at_construction_and_prepare() {
        for rejected in [
            0.0,
            -1.0,
            100.0,
            1_000.0,
            7_999.9,
            384_000.1,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let state = ParametricEqState::new(rejected);
            assert_eq!(
                state.runtime().sample_rate,
                48_000.0,
                "{rejected} must fall back at construction"
            );
            state.prepare(rejected);
            assert_eq!(
                state.runtime().sample_rate,
                48_000.0,
                "{rejected} must fall back at prepare"
            );
        }
        for accepted in [8_000.0, 48_000.0, 384_000.0] {
            let state = ParametricEqState::new(accepted);
            assert_eq!(
                state.runtime().sample_rate,
                accepted as f32,
                "{accepted} must be kept at construction"
            );
            state.prepare(accepted);
            assert_eq!(
                state.runtime().sample_rate,
                accepted as f32,
                "{accepted} must be kept at prepare"
            );
        }
    }

    #[test]
    fn analytic_response_refuses_unsupported_rates() {
        let mut raw = [0.0_f32; PARAM_COUNT];
        for (id, value) in raw.iter_mut().enumerate() {
            *value = default_parameter(id);
        }
        raw[ID_BAND_BASE] = BAND_PEAK;
        raw[ID_BAND_BASE + 1] = 40.0;
        raw[ID_BAND_BASE + 2] = 12.0;
        raw[ID_BAND_BASE + 3] = 1.0;
        let mut normalized = [0.0_f32; PARAM_COUNT];
        for (id, value) in raw.iter().enumerate() {
            normalized[id] = to_normalized_parameter(id, *value).unwrap_or(0.0);
        }
        // A 40 Hz peak reads ~12 dB at its center wherever it can be
        // evaluated, so a flat 0.0 here can only be the refusal fallback.
        for rejected in [100.0, 1_000.0, 384_000.1, f64::NAN] {
            assert_eq!(
                magnitude_response_db(rejected, &normalized, 40.0),
                0.0,
                "{rejected} must refuse"
            );
        }
        for accepted in [8_000.0, 384_000.0] {
            let gain = magnitude_response_db(accepted, &normalized, 40.0);
            assert!(gain > 6.0, "{accepted} must evaluate the peak: {gain} dB");
        }
    }
}

#[cfg(test)]
mod response_tests {
    use super::*;

    const SR: f64 = 48_000.0;

    /// The analytic response must agree with what the DSP actually renders
    /// to audio: a 12 dB peak at 1 kHz measured from rendered samples.
    #[test]
    fn analytic_response_matches_the_rendered_gain() {
        let mut params = [0.0_f32; PARAM_COUNT];
        for (id, value) in params.iter_mut().enumerate() {
            *value = to_normalized_parameter(id, default_parameter(id)).unwrap_or(0.0);
        }
        // The DSP state speaks raw units; the response API speaks normalized.
        let mut raw = [0.0_f32; PARAM_COUNT];
        for (id, value) in raw.iter_mut().enumerate() {
            *value = default_parameter(id);
        }
        raw[ID_BAND_BASE] = BAND_PEAK;
        raw[ID_BAND_BASE + 1] = 1_000.0;
        raw[ID_BAND_BASE + 2] = 12.0;
        raw[ID_BAND_BASE + 3] = 1.0;
        let mut normalized = [0.0_f32; PARAM_COUNT];
        for (id, value) in raw.iter().enumerate() {
            normalized[id] = to_normalized_parameter(id, *value).unwrap_or(0.0);
        }
        let analytic = magnitude_response_db(SR, &normalized, 1_000.0);
        let state = ParametricEqState::new(SR);
        for (id, value) in raw.iter().enumerate() {
            state.set_parameter(id, *value);
        }
        let input = sine(1_000.0, SR, 16_384, 0.4);
        let mut rig = RenderRig::filled(&input, state);
        rig.run();
        let measured = rig.measured_gain_db(0.4 / 2.0_f32.sqrt());
        eprintln!("[eq-response] analytic={analytic:.3} measured={measured:.3}");
        assert!(
            (analytic - measured).abs() < 0.6,
            "analytic {analytic:.3} dB vs rendered {measured:.3} dB"
        );
        assert!((analytic - 12.0).abs() < 0.4, "peak must land at 12 dB");
    }

    /// A flat default snapshot must read as flat at every frequency.
    #[test]
    fn default_snapshot_is_flat_at_every_frequency() {
        let params = default_params();
        for frequency in [40.0, 200.0, 1_000.0, 8_000.0, 16_000.0] {
            let gain = magnitude_response_db(SR, &params, frequency);
            assert!(gain.abs() < 0.05, "{frequency} Hz reads {gain:.4} dB");
        }
    }

    fn default_params() -> [f32; PARAM_COUNT] {
        let mut params = [0.0_f32; PARAM_COUNT];
        for (id, value) in params.iter_mut().enumerate() {
            *value = to_normalized_parameter(id, default_parameter(id)).unwrap_or(0.0);
        }
        params
    }

    // --- self-contained render harness (independent of mod tests) ---

    const RENDER_SR: f64 = 48_000.0;
    const BLOCK: usize = 256;

    fn sine(freq: f64, sr: f64, frames: usize, amplitude: f32) -> Vec<f32> {
        (0..frames)
            .map(|n| amplitude * (2.0 * std::f64::consts::PI * freq * n as f64 / sr).sin() as f32)
            .collect()
    }

    struct RenderRig {
        left: Vec<f32>,
        state: ParametricEqState,
    }

    impl RenderRig {
        fn filled(input: &[f32], state: ParametricEqState) -> Self {
            Self {
                left: input.to_vec(),
                state,
            }
        }

        fn run(&mut self) {
            let frames = self.left.len();
            let mut offset = 0;
            while offset < frames {
                let end = (offset + BLOCK).min(frames);
                let mut pointers = [self.left[offset..end].as_mut_ptr()];
                self.state
                    .process(pointers.as_mut_ptr(), 1, (end - offset) as u32);
                offset = end;
            }
        }

        fn measured_gain_db(&self, input_rms: f32) -> f32 {
            let tail = &self.left[self.left.len() - 4_096..];
            let sum: f32 = tail.iter().map(|s| s * s).sum();
            let rms = (sum / tail.len() as f32).sqrt();
            20.0 * (rms / input_rms).log10()
        }
    }
}
