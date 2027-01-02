//! Presets and parameter model for Hirari's built-in Poly and FM synths.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SynthModel {
    Analog,
    Fm,
    Wave,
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
    pub wt_position: f32,
    pub wt_lfo_depth: f32,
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
pub const WAVE_ENGINE: u32 = 5;
pub const FM_PRESET_START: u32 = 8;
pub const WAVE_PRESET_START: u32 = 14;
pub const PRESET_COUNT: u32 = 20;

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
        wt_position: 0.0,
        wt_lfo_depth: 0.0,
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
        wt_position: 0.0,
        wt_lfo_depth: 0.0,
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
    if id >= WAVE_PRESET_START && id < PRESET_COUNT {
        WAVE_ENGINE
    } else if id >= FM_PRESET_START && id < PRESET_COUNT {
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
        14 => "WT Glass",
        15 => "WT Bass",
        16 => "WT Pad",
        17 => "WT Lead",
        18 => "WT Pluck",
        19 => "WT Sweep",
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
        14 => "Morphing glass pluck with wavetable LFO movement",
        15 => "Wavetable bass with sub and drive",
        16 => "Slow wide wavetable pad with morph sweep",
        17 => "Bright wavetable lead",
        18 => "Short rhythmic wavetable pluck",
        19 => "Deep slow wavetable sweep pad",
        _ => "Unknown preset",
    }
}

pub fn default_preset_for_engine(engine: u32) -> u32 {
    if engine == WAVE_ENGINE {
        WAVE_PRESET_START
    } else if engine == FM_ENGINE {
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
        14 => PolySynthParams {
            model: SynthModel::Wave,
            wt_position: 0.25,
            wt_lfo_depth: 0.15,
            attack: 0.01,
            decay: 0.3,
            sustain: 0.5,
            release: 0.4,
            cutoff_hz: 3200.0,
            resonance: 0.3,
            filter_env_amount: 1.8,
            stereo_spread: 0.55,
            drive: 1.2,
            ..analog_base()
        },
        15 => PolySynthParams {
            model: SynthModel::Wave,
            wt_position: 0.55,
            wt_lfo_depth: 0.1,
            sub_level: 0.35,
            attack: 0.002,
            decay: 0.25,
            sustain: 0.55,
            release: 0.15,
            cutoff_hz: 420.0,
            resonance: 0.55,
            filter_env_amount: 3.2,
            stereo_spread: 0.25,
            drive: 1.8,
            output_gain: 0.55,
            ..analog_base()
        },
        16 => PolySynthParams {
            model: SynthModel::Wave,
            wt_position: 0.35,
            wt_lfo_depth: 0.45,
            detune_cents: 12.0,
            attack: 0.8,
            decay: 1.4,
            sustain: 0.85,
            release: 1.8,
            cutoff_hz: 1100.0,
            resonance: 0.15,
            filter_env_amount: 1.2,
            lfo_rate_hz: 0.25,
            lfo_depth_cents: 5.0,
            stereo_spread: 0.85,
            output_gain: 0.5,
            ..analog_base()
        },
        17 => PolySynthParams {
            model: SynthModel::Wave,
            wt_position: 0.68,
            wt_lfo_depth: 0.25,
            detune_cents: 7.0,
            attack: 0.005,
            decay: 0.2,
            sustain: 0.8,
            release: 0.22,
            cutoff_hz: 2400.0,
            resonance: 0.35,
            filter_env_amount: 2.2,
            lfo_rate_hz: 5.5,
            lfo_depth_cents: 10.0,
            stereo_spread: 0.2,
            drive: 1.4,
            ..analog_base()
        },
        18 => PolySynthParams {
            model: SynthModel::Wave,
            wt_position: 0.42,
            wt_lfo_depth: 0.5,
            attack: 0.001,
            decay: 0.22,
            sustain: 0.0,
            release: 0.18,
            filter_attack: 0.001,
            filter_decay: 0.16,
            filter_sustain: 0.0,
            cutoff_hz: 900.0,
            resonance: 0.4,
            filter_env_amount: 3.2,
            stereo_spread: 0.35,
            ..analog_base()
        },
        19 => PolySynthParams {
            model: SynthModel::Wave,
            wt_position: 0.12,
            wt_lfo_depth: 0.85,
            attack: 0.05,
            decay: 0.6,
            sustain: 0.7,
            release: 0.7,
            cutoff_hz: 1400.0,
            resonance: 0.3,
            filter_env_amount: 2.4,
            lfo_rate_hz: 0.15,
            lfo_depth_cents: 3.0,
            lfo_filter_depth: 0.4,
            stereo_spread: 0.7,
            ..analog_base()
        },
        _ => {
            if preset_engine(id) == WAVE_ENGINE {
                PolySynthParams {
                    model: SynthModel::Wave,
                    ..analog_base()
                }
            } else if preset_engine(id) == FM_ENGINE {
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
        entries.push(descriptor_with_parameters(&preset_params(id), id));
    }
    serde_json::Value::Array(entries)
}

pub const PARAMETER_COUNT: u32 = 27;

pub fn parameter_name(id: u32) -> Option<&'static str> {
    match id {
        0 => Some("osc1_wave"),
        1 => Some("osc2_wave"),
        2 => Some("osc_mix"),
        3 => Some("detune_cents"),
        4 => Some("sub_level"),
        5 => Some("noise_level"),
        6 => Some("fm_ratio"),
        7 => Some("fm_index"),
        8 => Some("attack"),
        9 => Some("decay"),
        10 => Some("sustain"),
        11 => Some("release"),
        12 => Some("filter_attack"),
        13 => Some("filter_decay"),
        14 => Some("filter_sustain"),
        15 => Some("cutoff_hz"),
        16 => Some("resonance"),
        17 => Some("filter_env_amount"),
        18 => Some("key_tracking"),
        19 => Some("lfo_rate_hz"),
        20 => Some("lfo_depth_cents"),
        21 => Some("lfo_filter_depth"),
        22 => Some("stereo_spread"),
        23 => Some("drive"),
        24 => Some("output_gain"),
        25 => Some("wt_position"),
        26 => Some("wt_lfo_depth"),
        _ => None,
    }
}

pub fn parameter_range(id: u32) -> Option<(f32, f32)> {
    match id {
        0 | 1 => Some((0.0, 4.0)),
        2 => Some((0.0, 1.0)),
        3 => Some((0.0, 40.0)),
        4 | 5 => Some((0.0, 1.0)),
        6 => Some((0.25, 8.0)),
        7 => Some((0.0, 10.0)),
        8 => Some((0.0005, 4.0)),
        9 => Some((0.001, 4.0)),
        10 => Some((0.0, 1.0)),
        11 => Some((0.001, 5.0)),
        12 => Some((0.0005, 4.0)),
        13 => Some((0.001, 4.0)),
        14 => Some((0.0, 1.0)),
        15 => Some((30.0, 18_000.0)),
        16 => Some((0.0, 0.92)),
        17 => Some((0.0, 6.0)),
        18 => Some((0.0, 1.0)),
        19 => Some((0.05, 30.0)),
        20 => Some((0.0, 100.0)),
        21 => Some((0.0, 1.0)),
        22 => Some((0.0, 1.0)),
        23 => Some((0.2, 6.0)),
        24 => Some((0.05, 2.0)),
        25 | 26 => Some((0.0, 1.0)),
        _ => None,
    }
}

pub fn parameter_value(params: &PolySynthParams, id: u32) -> Option<f32> {
    Some(match id {
        0 => f32::from(params.osc1_wave),
        1 => f32::from(params.osc2_wave),
        2 => params.osc_mix,
        3 => params.detune_cents,
        4 => params.sub_level,
        5 => params.noise_level,
        6 => params.fm_ratio,
        7 => params.fm_index,
        8 => params.attack,
        9 => params.decay,
        10 => params.sustain,
        11 => params.release,
        12 => params.filter_attack,
        13 => params.filter_decay,
        14 => params.filter_sustain,
        15 => params.cutoff_hz,
        16 => params.resonance,
        17 => params.filter_env_amount,
        18 => params.key_tracking,
        19 => params.lfo_rate_hz,
        20 => params.lfo_depth_cents,
        21 => params.lfo_filter_depth,
        22 => params.stereo_spread,
        23 => params.drive,
        24 => params.output_gain,
        25 => params.wt_position,
        26 => params.wt_lfo_depth,
        _ => return None,
    })
}

pub fn set_parameter_value(params: &mut PolySynthParams, id: u32, value: f32) -> bool {
    if !value.is_finite() {
        return false;
    }
    let Some((min, max)) = parameter_range(id) else {
        return false;
    };
    if !(min..=max).contains(&value) {
        return false;
    }
    match id {
        0 => params.osc1_wave = value.round() as u8,
        1 => params.osc2_wave = value.round() as u8,
        2 => params.osc_mix = value,
        3 => params.detune_cents = value,
        4 => params.sub_level = value,
        5 => params.noise_level = value,
        6 => params.fm_ratio = value,
        7 => params.fm_index = value,
        8 => params.attack = value,
        9 => params.decay = value,
        10 => params.sustain = value,
        11 => params.release = value,
        12 => params.filter_attack = value,
        13 => params.filter_decay = value,
        14 => params.filter_sustain = value,
        15 => params.cutoff_hz = value,
        16 => params.resonance = value,
        17 => params.filter_env_amount = value,
        18 => params.key_tracking = value,
        19 => params.lfo_rate_hz = value,
        20 => params.lfo_depth_cents = value,
        21 => params.lfo_filter_depth = value,
        22 => params.stereo_spread = value,
        23 => params.drive = value,
        24 => params.output_gain = value,
        25 => params.wt_position = value,
        26 => params.wt_lfo_depth = value,
        _ => return false,
    }
    true
}

pub fn params_json(params: &PolySynthParams) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert(
        "model".to_owned(),
        serde_json::Value::String(
            match params.model {
                SynthModel::Fm => "fm",
                SynthModel::Wave => "wave",
                SynthModel::Analog => "analog",
            }
            .to_owned(),
        ),
    );
    for id in 0..PARAMETER_COUNT {
        if let (Some(name), Some(value)) = (parameter_name(id), parameter_value(params, id)) {
            map.insert(name.to_owned(), serde_json::json!(value));
        }
    }
    serde_json::Value::Object(map)
}

pub fn parameters_list_json() -> serde_json::Value {
    let mut entries = Vec::with_capacity(PARAMETER_COUNT as usize);
    for id in 0..PARAMETER_COUNT {
        let Some((min, max)) = parameter_range(id) else {
            continue;
        };
        entries.push(serde_json::json!({
            "id": id,
            "name": parameter_name(id).unwrap_or(""),
            "min": min,
            "max": max,
        }));
    }
    serde_json::Value::Array(entries)
}

pub fn descriptor_with_parameters(params: &PolySynthParams, id: u32) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": preset_name(id),
        "engine": preset_engine(id),
        "model": match params.model {
            SynthModel::Fm => "fm",
            SynthModel::Wave => "wave",
            SynthModel::Analog => "analog",
        },
        "description": preset_description(id),
        "cutoff_hz": params.cutoff_hz,
        "resonance": params.resonance,
        "parameters": params_json(params),
    })
}
