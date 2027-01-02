//! Realtime fallback synth for MIDI notes that have no target track.

use crate::preview_poly_synth::PreviewPolySynth;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

const VOICE_COUNT: usize = 16;
const MAX_FRAMES: usize = 65_536;
const MAX_EVENTS: usize = 1024;
const TWO_PI: f64 = std::f64::consts::TAU;

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_synth_set_poly_parameter(
    state: *mut c_void,
    id: u32,
    value: f32,
) -> u8 {
    let Some(state) = (unsafe { state.cast::<PreviewSynth>().as_mut() }) else {
        return 0;
    };
    if id >= crate::preview_poly_presets::PARAMETER_COUNT {
        return 0;
    }
    let mut params =
        crate::preview_poly_presets::preset_params(state.poly_preset.load(Ordering::Acquire));
    if !crate::preview_poly_presets::set_parameter_value(&mut params, id, value) {
        return 0;
    }
    state.poly_overrides[id as usize] = value;
    1
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_synth_reset_poly_parameters(state: *mut c_void) {
    let Some(state) = (unsafe { state.cast::<PreviewSynth>().as_mut() }) else {
        return;
    };
    state.poly_overrides.fill(f32::NAN);
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_synth_snapshot_params(
    state: *const c_void,
    out: *mut f32,
    capacity: usize,
) -> u32 {
    let count = crate::preview_poly_presets::PARAMETER_COUNT as usize;
    if out.is_null() || capacity < count {
        return 0;
    }
    let Some(state) = (unsafe { state.cast::<PreviewSynth>().as_ref() }) else {
        return 0;
    };
    let mut params =
        crate::preview_poly_presets::preset_params(state.poly_preset.load(Ordering::Acquire));
    for id in 0..crate::preview_poly_presets::PARAMETER_COUNT {
        let value = state.poly_overrides[id as usize];
        if value.is_finite() {
            crate::preview_poly_presets::set_parameter_value(&mut params, id, value);
        }
    }
    let slice = unsafe { std::slice::from_raw_parts_mut(out, count) };
    for id in 0..crate::preview_poly_presets::PARAMETER_COUNT {
        slice[id as usize] =
            crate::preview_poly_presets::parameter_value(&params, id).unwrap_or(0.0);
    }
    crate::preview_poly_presets::PARAMETER_COUNT
}

#[repr(C)]
pub(crate) struct MidiEventView {
    pub(crate) sample_offset: u64,
    pub(crate) size: u32,
    pub(crate) data: [u8; 256],
    pub(crate) articulation_id: u8,
}

#[derive(Clone, Copy)]
struct Voice {
    active: bool,
    pitch: u8,
    channel: u8,
    level: f32,
    phase: f64,
    release_at: u64,
    started_at: u64,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            active: false,
            pitch: 60,
            channel: 0,
            level: 0.0,
            phase: 0.0,
            release_at: u64::MAX,
            started_at: 0,
        }
    }
}

struct PreviewSynth {
    voices: [Voice; VOICE_COUNT],
    filter_state: f32,
    engine: AtomicU32,
    poly: PreviewPolySynth,
    poly_preset: AtomicU32,
    poly_overrides: [f32; 27],
    macro_values: [f32; 8],
}

impl PreviewSynth {
    fn new() -> Self {
        Self {
            voices: [Voice::default(); VOICE_COUNT],
            filter_state: 0.0,
            engine: AtomicU32::new(0),
            poly: PreviewPolySynth::new(),
            poly_preset: AtomicU32::new(0),
            poly_overrides: [f32::NAN; 27],
            macro_values: [0.5; 8],
        }
    }

    fn reset(&mut self) {
        self.voices.fill(Voice::default());
        self.filter_state = 0.0;
        self.poly.reset();
    }

    unsafe fn process(
        &mut self,
        events: *const MidiEventView,
        event_count: usize,
        left: *mut f32,
        right: *mut f32,
        frames: usize,
        playhead: u64,
        sample_rate: f64,
        morph: f32,
        detune_ratio: f64,
        drive: f32,
        cutoff: f32,
        resonance: f32,
        output_gain: f32,
    ) {
        if left.is_null()
            || right.is_null()
            || frames == 0
            || frames > MAX_FRAMES
            || event_count > MAX_EVENTS
        {
            return;
        }
        let events = if event_count == 0 {
            &[][..]
        } else if events.is_null() {
            return;
        } else {
            unsafe { std::slice::from_raw_parts(events, event_count) }
        };
        let left = unsafe { std::slice::from_raw_parts_mut(left, frames) };
        let right = unsafe { std::slice::from_raw_parts_mut(right, frames) };
        let engine = self.engine.load(Ordering::Acquire);
        if engine >= 3 {
            let macros = self.macro_values;
            let overrides = self.poly_overrides;
            let preset = self.poly_preset.load(Ordering::Acquire);
            let mut params = crate::preview_poly_presets::effective_params(
                crate::preview_poly_presets::preset_params(preset),
                |index| macros[index as usize],
            );
            for id in 0..crate::preview_poly_presets::PARAMETER_COUNT {
                let value = overrides[id as usize];
                if value.is_finite() {
                    crate::preview_poly_presets::set_parameter_value(&mut params, id, value);
                }
            }
            self.poly
                .process(events, left, right, frames, sample_rate, &params);
            return;
        }
        let mut event_index = 0;
        for frame in 0..frames {
            let absolute_sample = playhead.saturating_add(frame as u64);
            while event_index < events.len() && events[event_index].sample_offset <= frame as u64 {
                let event = &events[event_index];
                event_index += 1;
                if event.sample_offset != frame as u64 || event.size < 3 {
                    continue;
                }
                let status = event.data[0] & 0xf0;
                let channel = event.data[0] & 0x0f;
                let pitch = event.data[1] & 0x7f;
                if status == 0x90 && event.data[2] > 0 {
                    let index = self
                        .voices
                        .iter()
                        .position(|voice| !voice.active)
                        .unwrap_or(0);
                    let voice = &mut self.voices[index];
                    voice.active = true;
                    voice.pitch = pitch;
                    voice.channel = channel;
                    voice.level = event.data[2] as f32 / 127.0 * 0.65;
                    voice.phase = 0.0;
                    voice.release_at = u64::MAX;
                    voice.started_at = absolute_sample;
                } else if status == 0x80 || (status == 0x90 && event.data[2] == 0) {
                    let oldest = self
                        .voices
                        .iter()
                        .enumerate()
                        .filter(|(_, voice)| {
                            voice.active
                                && voice.pitch == pitch
                                && voice.channel == channel
                                && voice.release_at == u64::MAX
                        })
                        .min_by_key(|(_, voice)| voice.started_at)
                        .map(|(index, _)| index);
                    if let Some(index) = oldest {
                        self.voices[index].release_at = absolute_sample;
                    }
                }
            }
            let mut sample = 0.0_f32;
            for voice in &mut self.voices {
                if !voice.active {
                    continue;
                }
                if absolute_sample >= voice.release_at {
                    voice.level *= 0.995;
                    if voice.level < 0.0005 {
                        voice.active = false;
                        continue;
                    }
                }
                let frequency =
                    440.0 * 2.0_f64.powf((voice.pitch as i32 - 69) as f64 / 12.0) * detune_ratio;
                let sine = voice.phase.sin() as f32;
                let normalized_phase = ((voice.phase + TWO_PI) % TWO_PI) as f32 / TWO_PI as f32;
                let saw = normalized_phase * 2.0 - 1.0;
                let oscillator = if engine == 1 {
                    sine * (1.0 - morph) + saw * morph
                } else if engine == 2 {
                    let triangle = 1.0 - 4.0 * (normalized_phase - 0.5).abs();
                    triangle * (1.0 - morph) + saw * morph
                } else {
                    sine
                };
                sample += oscillator * voice.level;
                voice.phase += TWO_PI * frequency / sample_rate;
                if voice.phase >= TWO_PI {
                    voice.phase %= TWO_PI;
                }
            }
            let driven = (sample * drive).tanh();
            self.filter_state += cutoff * (driven - self.filter_state);
            let output =
                (self.filter_state + resonance * (driven - self.filter_state)) * output_gain;
            left[frame] += output;
            right[frame] += output;
        }
    }
}

#[no_mangle]
pub extern "C" fn hirari_preview_synth_create() -> *mut c_void {
    Box::into_raw(Box::new(PreviewSynth::new())).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_synth_destroy(state: *mut c_void) {
    if !state.is_null() {
        unsafe { drop(Box::from_raw(state.cast::<PreviewSynth>())) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_synth_set_engine(state: *mut c_void, engine: u32) {
    let Some(state) = (unsafe { state.cast::<PreviewSynth>().as_mut() }) else {
        return;
    };
    let engine = engine.min(5);
    let previous_engine = state.engine.load(Ordering::Acquire);
    let mut preset = state.poly_preset.load(Ordering::Acquire);
    if engine == crate::preview_poly_presets::WAVE_ENGINE
        && preset < crate::preview_poly_presets::WAVE_PRESET_START
    {
        preset = crate::preview_poly_presets::WAVE_PRESET_START;
    } else if engine == crate::preview_poly_presets::FM_ENGINE
        && (preset < crate::preview_poly_presets::FM_PRESET_START
            || preset >= crate::preview_poly_presets::WAVE_PRESET_START)
    {
        preset = crate::preview_poly_presets::FM_PRESET_START;
    } else if engine == crate::preview_poly_presets::POLY_ENGINE
        && preset >= crate::preview_poly_presets::FM_PRESET_START
    {
        preset = 0;
    }
    if engine != previous_engine {
        state.poly_overrides.fill(f32::NAN);
    }
    state.poly_preset.store(preset, Ordering::Release);
    state.engine.store(engine, Ordering::Release);
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_synth_set_poly_preset(state: *mut c_void, preset: u32) {
    let Some(state) = (unsafe { state.cast::<PreviewSynth>().as_mut() }) else {
        return;
    };
    let preset = preset.min(crate::preview_poly_presets::PRESET_COUNT - 1);
    state.poly_overrides.fill(f32::NAN);
    state.poly_preset.store(preset, Ordering::Release);
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_synth_poly_preset(state: *const c_void) -> u32 {
    let Some(state) = (unsafe { state.cast::<PreviewSynth>().as_ref() }) else {
        return 0;
    };
    state.poly_preset.load(Ordering::Acquire)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_synth_reset(state: *mut c_void) {
    let Some(state) = (unsafe { state.cast::<PreviewSynth>().as_mut() }) else {
        return;
    };
    state.reset();
}

/// Built-in preview voice parameters derived from macro targets 0..5.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PreviewVoiceParams {
    morph: f32,
    detune_ratio: f64,
    drive: f32,
    cutoff: f32,
    resonance: f32,
    output_gain: f32,
}

fn preview_voice_params(value: impl Fn(u32) -> f32) -> PreviewVoiceParams {
    PreviewVoiceParams {
        morph: value(0),
        detune_ratio: 2.0_f64.powf((value(1) as f64 - 0.5) * 40.0 / 1200.0),
        drive: 0.75 + value(2) * 3.0,
        cutoff: 0.01 + value(3) * 0.35,
        resonance: value(4) * 0.25,
        output_gain: 0.25 + value(5) * 1.25,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_preview_synth_process(
    state: *mut c_void,
    events: *const c_void,
    event_count: usize,
    left: *mut f32,
    right: *mut f32,
    frames: u32,
    playhead: u64,
    sample_rate: f64,
    macros: *const c_void,
) {
    let Some(state) = (unsafe { state.cast::<PreviewSynth>().as_mut() }) else {
        return;
    };
    let params = preview_voice_params(|index| unsafe {
        crate::macro_mapping::hirari_macro_control_get_value(macros, index)
    });
    if state.engine.load(Ordering::Acquire) >= 3 {
        for index in 0..8 {
            state.macro_values[index] = unsafe {
                crate::macro_mapping::hirari_macro_control_get_value(macros, index as u32)
            };
        }
    }
    unsafe {
        state.process(
            events.cast(),
            event_count,
            left,
            right,
            frames as usize,
            playhead,
            sample_rate,
            params.morph,
            params.detune_ratio,
            params.drive,
            params.cutoff,
            params.resonance,
            params.output_gain,
        );
    }
}

#[cfg(test)]
#[path = "preview_synth_tests.rs"]
mod tests;
