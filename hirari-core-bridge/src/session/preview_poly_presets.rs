//! Presets and parameter model for Hirari's built-in Poly and FM synths.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SynthModel {
    Analog,
    Fm,
}

#[derive(Clone, Copy)]
pub struct PolySynthParams {
    pub model: SynthModel,
    pub osc1_wave: u8,
    pub osc2_wave: u8,
    pub osc_mix: f32,
    pub detune_cents: f32,
    pub sub_level: f32,
    pub noise_level: f32,
    pub fm_ratio: f32,
    pub fm_index: f32,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub filter_attack: f32,
    pub filter_decay: f32,
    pub filter_sustain: f32,
    pub cutoff_hz: f32,
    pub resonance: f32,
    pub filter_env_amount: f32,
    pub key_tracking: f32,
    pub lfo_rate_hz: f32,
    pub lfo_depth_cents: f32,
    pub lfo_filter_depth: f32,
    pub stereo_spread: f32,
    pub drive: f32,
    pub output_gain: f32,
}

pub const POLY_ENGINE: u32 = 3;
pub const FM_ENGINE: u32 = 4;
pub const FM_PRESET_START: u32 = 8;
pub const PRESET_COUNT: u32 = 14;

const fn analog_base() -> PolySynthParams {
    PolySynthParams {
        model: SynthModel::Analog,
        osc1_wave: 0,
        osc2_wave: 0,
        osc_mix: 0.35,
        detune_cents: 7.0,
        sub_level: 0.18,
        noise_level: 0.0,
        fm_ratio: 1.0,
        fm_index: 0.0,
        attack: 0.01,
        decay: 0.25,
        sustain: 0.7,
        release: 0.25,
        filter_attack: 0.005,
        filter_decay: 0.3,
        filter_sustain: 0.4,
        cutoff_hz: 1800.0,
        resonance: 0.2,
        filter_env_amount: 2.0,
        key_tracking: 0.5,
        lfo_rate_hz: 5.0,
        lfo_depth_cents: 6.0,
        lfo_filter_depth: 0.15,
        stereo_spread: 0.35,
        drive: 1.2,
        output_gain: 0.5,
    }
}

const fn fm_base() -> PolySynthParams {
    PolySynthParams {
        model: SynthModel::Fm,
        osc1_wave: 4,
        osc2_wave: 4,
        osc_mix: 0.0,
        detune_cents: 0.0,
        sub_level: 0.0,
        noise_level: 0.0,
        fm_ratio: 1.0,
        fm_index: 2.0,
        attack: 0.002,
        decay: 0.9,
        sustain: 0.25,
        release: 0.5,
        filter_attack: 0.001,
        filter_decay: 0.5,
        filter_sustain: 0.2,
        cutoff_hz: 8000.0,
        resonance: 0.05,
        filter_env_amount: 0.8,
        key_tracking: 0.4,
        lfo_rate_hz: 5.0,
        lfo_depth_cents: 4.0,
        lfo_filter_depth: 0.05,
        stereo_spread: 0.35,
        drive: 1.0,
        output_gain: 0.5,
    }
}

pub fn preset_engine(id: u32) -> u32 {
    if id >= FM_PRESET_START && id < PRESET_COUNT {
        FM_ENGINE
    } else {
        POLY_ENGINE
    }
}

pub fn preset_name(id: u32) -> &'static str {
    match id {
        0 => "Poly Saw",
        1 => "Warm Pad",
        2 => "Analog Brass",
        3 => "Pluck Synth",
        4 => "Acid Bass",
        5 => "String Ensemble",
        6 => "Soft Keys",
        7 => "Lead Saw",
        8 => "FM Electric Piano",
        9 => "FM Bell",
        10 => "FM Bass",
        11 => "FM Brass",
        12 => "FM Marimba",
        13 => "FM Pad",
        _ => "Unknown",
    }
}

pub fn preset_description(id: u32) -> &'static str {
    match id {
        0 => "Dual detuned saw poly synth with sub and resonant low-pass",
        1 => "Slow triangle/saw pad with wide stereo and gentle vibrato",
        2 => "Brass-style attack with strong filter envelope",
        3 => "Short filter-envelope pluck",
        4 => "Resonant acid bass with sub oscillator and drive",
        5 => "Detuned string ensemble with wide spread and vibrato",
        6 => "Soft triangle/sine keys",
        7 => "Bright detuned lead saw",
        8 => "Two-operator FM electric piano",
        9 => "High-ratio FM bell with long decay",
        10 => "Ratio-0.5 FM bass with filter movement",
        11 => "FM brass with rising brightness",
        12 => "Short FM marimba",
        13 => "Slow FM pad",
        _ => "Unknown preset",
    }
}

pub fn default_preset_for_engine(engine: u32) -> u32 {
    if engine == FM_ENGINE {
        FM_PRESET_START
    } else {
        0
    }
}

pub fn preset_params(id: u32) -> PolySynthParams {
    match id {
        1 => PolySynthParams {
            osc1_wave: 3,
            osc2_wave: 0,
            osc_mix: 0.45,
            detune_cents: 14.0,
            attack: 0.8,
            decay: 1.5,
            sustain: 0.85,
            release: 1.6,
            filter_attack: 0.6,
            filter_decay: 1.2,
            filter_sustain: 0.6,
            cutoff_hz: 900.0,
            resonance: 0.15,
            filter_env_amount: 1.2,
            lfo_rate_hz: 0.4,
            lfo_depth_cents: 5.0,
            lfo_filter_depth: 0.25,
            stereo_spread: 0.8,
            drive: 1.0,
            output_gain: 0.55,
            ..analog_base()
        },
        2 => PolySynthParams {
            detune_cents: 8.0,
            attack: 0.08,
            decay: 0.5,
            sustain: 0.8,
            release: 0.25,
            filter_attack: 0.05,
            filter_decay: 0.4,
            filter_sustain: 0.5,
            cutoff_hz: 500.0,
            resonance: 0.25,
            filter_env_amount: 3.0,
            drive: 1.5,
            ..analog_base()
        },
        3 => PolySynthParams {
            osc2_wave: 1,
            osc_mix: 0.5,
            detune_cents: 4.0,
            attack: 0.001,
            decay: 0.25,
            sustain: 0.0,
            release: 0.2,
            filter_attack: 0.001,
            filter_decay: 0.18,
            filter_sustain: 0.0,
            cutoff_hz: 700.0,
            resonance: 0.35,
            filter_env_amount: 3.5,
            stereo_spread: 0.25,
            ..analog_base()
        },
        4 => PolySynthParams {
            osc2_wave: 1,
            osc_mix: 0.7,
            detune_cents: 2.0,
            sub_level: 0.4,
            attack: 0.002,
            decay: 0.2,
            sustain: 0.55,
            release: 0.12,
            filter_attack: 0.001,
            filter_decay: 0.18,
            filter_sustain: 0.15,
            cutoff_hz: 280.0,
            resonance: 0.72,
            filter_env_amount: 4.0,
            key_tracking: 0.2,
            drive: 2.2,
            output_gain: 0.55,
            ..analog_base()
        },
        5 => PolySynthParams {
            osc_mix: 0.5,
            detune_cents: 18.0,
            attack: 0.35,
            decay: 0.8,
            sustain: 0.85,
            release: 0.9,
            filter_attack: 0.3,
            filter_decay: 0.8,
            filter_sustain: 0.55,
            cutoff_hz: 1400.0,
            resonance: 0.2,
            filter_env_amount: 1.3,
            lfo_rate_hz: 5.5,
            lfo_depth_cents: 8.0,
            stereo_spread: 0.9,
            drive: 1.05,
            output_gain: 0.45,
            ..analog_base()
        },
        6 => PolySynthParams {
            osc1_wave: 3,
            osc2_wave: 4,
            osc_mix: 0.4,
            detune_cents: 3.0,
            sub_level: 0.25,
            attack: 0.01,
            decay: 0.6,
            sustain: 0.45,
            release: 0.55,
            filter_attack: 0.005,
            filter_decay: 0.5,
            filter_sustain: 0.2,
            cutoff_hz: 1200.0,
            resonance: 0.1,
            filter_env_amount: 2.0,
            stereo_spread: 0.4,
            drive: 1.0,
            output_gain: 0.55,
            ..analog_base()
        },
        7 => PolySynthParams {
            osc_mix: 0.55,
            detune_cents: 12.0,
            attack: 0.008,
            decay: 0.2,
            sustain: 0.85,
            release: 0.2,
            cutoff_hz: 2200.0,
            resonance: 0.35,
            filter_env_amount: 2.5,
            lfo_rate_hz: 5.5,
            lfo_depth_cents: 12.0,
            stereo_spread: 0.15,
            drive: 1.5,
            ..analog_base()
        },
        8 => PolySynthParams {
            fm_ratio: 1.0,
            fm_index: 1.6,
            osc_mix: 0.25,
            detune_cents: 3.0,
            attack: 0.002,
            decay: 1.2,
            sustain: 0.25,
            release: 0.6,
            cutoff_hz: 9000.0,
            resonance: 0.0,
            filter_env_amount: 0.5,
            key_tracking: 0.3,
            ..fm_base()
        },
        9 => PolySynthParams {
            fm_ratio: 3.5,
            fm_index: 4.0,
            osc_mix: 0.1,
            attack: 0.001,
            decay: 1.8,
            sustain: 0.0,
            release: 1.2,
            cutoff_hz: 12000.0,
            resonance: 0.1,
            filter_env_amount: 0.8,
            lfo_rate_hz: 0.2,
            lfo_depth_cents: 2.0,
            stereo_spread: 0.6,
            ..fm_base()
        },
        10 => PolySynthParams {
            fm_ratio: 0.5,
            fm_index: 2.2,
            osc_mix: 0.2,
            attack: 0.002,
            decay: 0.35,
            sustain: 0.45,
            release: 0.15,
            cutoff_hz: 1200.0,
            resonance: 0.35,
            filter_env_amount: 2.2,
            filter_decay: 0.25,
            filter_sustain: 0.2,
            drive: 1.8,
            ..fm_base()
        },
        11 => PolySynthParams {
            fm_ratio: 1.0,
            fm_index: 2.6,
            osc_mix: 0.3,
            attack: 0.06,
            decay: 0.4,
            sustain: 0.75,
            release: 0.3,
            cutoff_hz: 1800.0,
            resonance: 0.25,
            filter_env_amount: 2.0,
            drive: 1.4,
            ..fm_base()
        },
        12 => PolySynthParams {
            fm_ratio: 4.0,
            fm_index: 2.0,
            osc_mix: 0.15,
            attack: 0.001,
            decay: 0.45,
            sustain: 0.0,
            release: 0.3,
            cutoff_hz: 9000.0,
            resonance: 0.05,
            filter_env_amount: 1.0,
            stereo_spread: 0.4,
            ..fm_base()
        },
        13 => PolySynthParams {
            fm_ratio: 2.0,
            fm_index: 1.2,
            osc_mix: 0.35,
            attack: 0.9,
            decay: 1.5,
            sustain: 0.8,
            release: 1.8,
            cutoff_hz: 2400.0,
            resonance: 0.15,
            filter_env_amount: 1.2,
            lfo_rate_hz: 0.35,
            lfo_depth_cents: 4.0,
            stereo_spread: 0.8,
            ..fm_base()
        },
        _ => {
            if preset_engine(id) == FM_ENGINE {
                fm_base()
            } else {
                analog_base()
            }
        }
    }
}

/// Applies the eight SYNTH card macro sliders (0..1, centered at 0.5)
/// onto a preset's base parameters.
pub fn effective_params(mut params: PolySynthParams, macro_value: impl Fn(u32) -> f32) -> PolySynthParams {
    let m = |index: u32| macro_value(index).clamp(0.0, 1.0);
    params.cutoff_hz = (params.cutoff_hz * 2.0_f32.powf((m(0) - 0.5) * 3.0)).clamp(30.0, 18_000.0);
    params.resonance = (params.resonance + (m(1) - 0.5) * 0.5).clamp(0.0, 0.92);
    params.attack = (params.attack * 2.0_f32.powf((m(2) - 0.5) * 2.0)).clamp(0.0005, 4.0);
    params.detune_cents = (params.detune_cents + (m(3) - 0.5) * 20.0).clamp(0.0, 40.0);
    params.drive = (params.drive * (0.6 + m(4) * 1.8)).clamp(0.2, 6.0);
    let lfo_scale = 0.25 + m(5) * 1.5;
    params.lfo_depth_cents = (params.lfo_depth_cents * lfo_scale).clamp(0.0, 100.0);
    params.lfo_filter_depth = (params.lfo_filter_depth * lfo_scale).clamp(0.0, 1.0);
    params.osc_mix = (params.osc_mix + (m(6) - 0.5) * 0.5).clamp(0.0, 1.0);
    params.output_gain = (params.output_gain * 2.0_f32.powf((m(7) - 0.5) * 2.0)).clamp(0.05, 2.0);
    params
}

pub fn descriptors_json() -> serde_json::Value {
    let mut entries = Vec::with_capacity(PRESET_COUNT as usize);
    for id in 0..PRESET_COUNT {
        let params = preset_params(id);
        entries.push(serde_json::json!({
            "id": id,
            "name": preset_name(id),
            "engine": preset_engine(id),
            "model": if params.model == SynthModel::Fm { "fm" } else { "analog" },
            "description": preset_description(id),
            "cutoff_hz": params.cutoff_hz,
            "resonance": params.resonance,
        }));
    }
    serde_json::Value::Array(entries)
}
