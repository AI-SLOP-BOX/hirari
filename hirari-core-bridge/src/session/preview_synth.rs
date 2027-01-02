//! Realtime fallback synth for MIDI notes that have no target track.

use crate::preview_poly_synth::PreviewPolySynth;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

const VOICE_COUNT: usize = 16;
const MAX_FRAMES: usize = 65_536;
const MAX_EVENTS: usize = 1024;
const TWO_PI: f64 = std::f64::consts::TAU;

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
            let preset = self.poly_preset.load(Ordering::Acquire);
            let params = crate::preview_poly_presets::effective_params(
                crate::preview_poly_presets::preset_params(preset),
                |index| macros[index as usize],
            );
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
    let engine = engine.min(4);
    let mut preset = state.poly_preset.load(Ordering::Acquire);
    if engine == crate::preview_poly_presets::FM_ENGINE
        && preset < crate::preview_poly_presets::FM_PRESET_START
    {
        preset = crate::preview_poly_presets::FM_PRESET_START;
    } else if engine == crate::preview_poly_presets::POLY_ENGINE
        && preset >= crate::preview_poly_presets::FM_PRESET_START
    {
        preset = 0;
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
mod tests {
    use super::*;

    #[test]
    fn preview_voice_params_follow_macro_targets() {
        let mid = preview_voice_params(|_| 0.5);
        assert_eq!(mid.morph, 0.5);
        assert_eq!(mid.detune_ratio, 1.0);
        assert_eq!(mid.drive, 0.75 + 0.5 * 3.0);
        assert_eq!(mid.cutoff, 0.01 + 0.5 * 0.35);
        assert_eq!(mid.resonance, 0.5 * 0.25);
        assert_eq!(mid.output_gain, 0.25 + 0.5 * 1.25);

        let low = preview_voice_params(|_| 0.0);
        assert_eq!(low.detune_ratio, 2.0_f64.powf(-0.5 * 40.0 / 1200.0));
        assert_eq!(low.output_gain, 0.25);

        let high = preview_voice_params(|_| 1.0);
        assert_eq!(high.detune_ratio, 2.0_f64.powf(0.5 * 40.0 / 1200.0));
        assert_eq!(high.drive, 3.75);
        assert_eq!(high.output_gain, 1.5);
    }

    #[cfg(feature = "dsp-differential-reference")]
    unsafe extern "C" {
        fn hirari_preview_synth_reference_create() -> *mut c_void;
        fn hirari_preview_synth_reference_destroy(state: *mut c_void);
        fn hirari_preview_synth_reference_set_engine(state: *mut c_void, engine: u32);
        fn hirari_preview_synth_reference_reset(state: *mut c_void);
        fn hirari_preview_synth_reference_process(
            state: *mut c_void,
            events: *const MidiEventView,
            event_count: usize,
            left: *mut f32,
            right: *mut f32,
            frames: u32,
            playhead: u64,
            sample_rate: f64,
            morph: f32,
            detune_ratio: f64,
            drive: f32,
            cutoff: f32,
            resonance: f32,
            output_gain: f32,
        );
    }

    #[cfg(feature = "dsp-differential-reference")]
    #[test]
    fn fallback_voice_matches_cpp_across_waveforms_blocks_and_note_overlap() {
        let events = [
            midi(0, [0x90, 60, 100]),
            midi(13, [0x91, 67, 72]),
            midi(40, [0x90, 60, 80]),
            midi(75, [0x80, 60, 0]),
            midi(120, [0x81, 67, 0]),
            midi(180, [0x90, 72, 110]),
            midi(300, [0x80, 72, 0]),
        ];
        for engine in 0..=2 {
            let mut rust = PreviewSynth::new();
            rust.engine.store(engine, Ordering::Release);
            let cpp = unsafe { hirari_preview_synth_reference_create() };
            assert!(!cpp.is_null());
            unsafe {
                hirari_preview_synth_reference_set_engine(cpp, engine);
            }
            let mut rust_left = [0.0_f32; 384];
            let mut rust_right = [0.0_f32; 384];
            let mut cpp_left = [0.0_f32; 384];
            let mut cpp_right = [0.0_f32; 384];
            for (start, end) in [(0usize, 64usize), (64, 160), (160, 256), (256, 384)] {
                let block_events: Vec<_> = events
                    .iter()
                    .filter_map(|event| {
                        (event.sample_offset >= start as u64 && event.sample_offset < end as u64)
                            .then(|| MidiEventView {
                                sample_offset: event.sample_offset - start as u64,
                                size: 3,
                                data: event.data,
                                articulation_id: 0,
                            })
                    })
                    .collect();
                unsafe {
                    rust.process(
                        block_events.as_ptr(),
                        block_events.len(),
                        rust_left[start..].as_mut_ptr(),
                        rust_right[start..].as_mut_ptr(),
                        end - start,
                        start as u64,
                        48_000.0,
                        0.37,
                        1.0004,
                        1.35,
                        0.12,
                        0.08,
                        0.91,
                    );
                    hirari_preview_synth_reference_process(
                        cpp,
                        block_events.as_ptr(),
                        block_events.len(),
                        cpp_left[start..].as_mut_ptr(),
                        cpp_right[start..].as_mut_ptr(),
                        (end - start) as u32,
                        start as u64,
                        48_000.0,
                        0.37,
                        1.0004,
                        1.35,
                        0.12,
                        0.08,
                        0.91,
                    );
                }
            }
            unsafe {
                hirari_preview_synth_reference_destroy(cpp);
            }
            for (actual, expected) in rust_left.iter().zip(cpp_left) {
                assert!(
                    (actual - expected).abs() <= 1.0e-6,
                    "engine={engine}: {actual} != {expected}"
                );
            }
            assert_eq!(rust_left, rust_right);
            assert_eq!(cpp_left, cpp_right);
        }
    }

    #[cfg(feature = "dsp-differential-reference")]
    #[test]
    fn reset_clears_active_preview_voices_and_filter_history() {
        let mut rust = PreviewSynth::new();
        let cpp = unsafe { hirari_preview_synth_reference_create() };
        let event = midi(0, [0x90, 60, 127]);
        let mut rust_out = [0.0_f32; 64];
        let mut cpp_out = [0.0_f32; 64];
        unsafe {
            rust.process(
                &event,
                1,
                rust_out.as_mut_ptr(),
                rust_out.as_mut_ptr(),
                64,
                0,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
            hirari_preview_synth_reference_process(
                cpp,
                &event,
                1,
                cpp_out.as_mut_ptr(),
                cpp_out.as_mut_ptr(),
                64,
                0,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
            hirari_preview_synth_reference_reset(cpp);
        }
        rust.reset();
        let mut rust_silence = [0.0_f32; 16];
        let mut cpp_silence = [0.0_f32; 16];
        unsafe {
            rust.process(
                std::ptr::null(),
                0,
                rust_silence.as_mut_ptr(),
                rust_silence.as_mut_ptr(),
                16,
                64,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
            hirari_preview_synth_reference_process(
                cpp,
                std::ptr::null(),
                0,
                cpp_silence.as_mut_ptr(),
                cpp_silence.as_mut_ptr(),
                16,
                64,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
            hirari_preview_synth_reference_destroy(cpp);
        }
        assert_eq!(rust_silence, cpp_silence);
    }

    #[cfg(feature = "dsp-differential-reference")]
    fn midi(sample_offset: u64, data: [u8; 3]) -> MidiEventView {
        let mut bytes = [0; 256];
        bytes[..3].copy_from_slice(&data);
        MidiEventView {
            sample_offset,
            size: 3,
            data: bytes,
            articulation_id: 0,
        }
    }
    fn poly_midi(sample_offset: u64, data: [u8; 3]) -> MidiEventView {
        let mut bytes = [0; 256];
        bytes[..3].copy_from_slice(&data);
        MidiEventView {
            sample_offset,
            size: 3,
            data: bytes,
            articulation_id: 0,
        }
    }

    #[test]
    fn poly_and_fm_engines_render_audible_stereo_and_release_to_silence() {
        for (engine, preset) in [(3u32, 0u32), (3, 4), (4, 8), (4, 9)] {
            let mut synth = PreviewSynth::new();
            unsafe {
                hirari_preview_synth_set_engine(&mut synth as *mut _ as *mut c_void, engine);
                hirari_preview_synth_set_poly_preset(&mut synth as *mut _ as *mut c_void, preset);
                assert_eq!(
                    hirari_preview_synth_poly_preset(&synth as *const _ as *const c_void),
                    preset
                );
            }
            let events = [
                poly_midi(0, [0x90, 60, 110]),
                poly_midi(2400, [0x80, 60, 0]),
            ];
            let mut left = vec![0.0_f32; 4800];
            let mut right = vec![0.0_f32; 4800];
            unsafe {
                synth.process(
                    events.as_ptr(),
                    events.len(),
                    left.as_mut_ptr(),
                    right.as_mut_ptr(),
                    4800,
                    0,
                    48_000.0,
                    0.5,
                    1.0,
                    1.0,
                    0.1,
                    0.0,
                    1.0,
                );
            }
            assert!(
                left.iter().chain(right.iter()).all(|v| v.is_finite()),
                "engine {engine} preset {preset} must stay finite"
            );
            let peak = left
                .iter()
                .chain(right.iter())
                .fold(0.0_f32, |peak, value| peak.max(value.abs()));
            assert!(
                peak > 0.005,
                "engine {engine} preset {preset} peak {peak}"
            );
            let stereo: f32 = left
                .iter()
                .zip(&right)
                .map(|(l, r)| (l - r) * (l - r))
                .sum::<f32>();
            assert!(
                stereo > 1.0e-6,
                "engine {engine} preset {preset} must carry stereo spread"
            );
            let mut tail_l = vec![0.0_f32; 72_000];
            let mut tail_r = vec![0.0_f32; 72_000];
            unsafe {
                synth.process(
                    std::ptr::null(),
                    0,
                    tail_l.as_mut_ptr(),
                    tail_r.as_mut_ptr(),
                    72_000,
                    4800,
                    48_000.0,
                    0.5,
                    1.0,
                    1.0,
                    0.1,
                    0.0,
                    1.0,
                );
            }
            let tail_end_rms = (tail_l[71_000..]
                .iter()
                .map(|v| v * v)
                .sum::<f32>()
                / 1000.0)
                .sqrt();
            assert!(
                tail_end_rms < 1.0e-3,
                "engine {engine} preset {preset} release tail must decay, rms {tail_end_rms}"
            );
        }
    }

    #[test]
    fn poly_synth_sustain_pedal_holds_notes_until_lifted() {
        let mut synth = PreviewSynth::new();
        unsafe {
            hirari_preview_synth_set_engine(&mut synth as *mut _ as *mut c_void, 3);
        }
        let held_events = [
            poly_midi(0, [0x90, 60, 110]),
            poly_midi(10, [0xb0, 64, 127]),
            poly_midi(100, [0x80, 60, 0]),
        ];
        let mut left = vec![0.0_f32; 2400];
        let mut right = vec![0.0_f32; 2400];
        unsafe {
            synth.process(
                held_events.as_ptr(),
                held_events.len(),
                left.as_mut_ptr(),
                right.as_mut_ptr(),
                2400,
                0,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
        }
        let mut held_l = vec![0.0_f32; 2400];
        let mut held_r = vec![0.0_f32; 2400];
        unsafe {
            synth.process(
                std::ptr::null(),
                0,
                held_l.as_mut_ptr(),
                held_r.as_mut_ptr(),
                2400,
                2400,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
        }
        let held_rms = (held_l.iter().map(|v| v * v).sum::<f32>() / 2400.0).sqrt();
        assert!(held_rms > 0.002, "sustained note must keep sounding: {held_rms}");
        let lift = [poly_midi(0, [0xb0, 64, 0])];
        let mut lift_l = vec![0.0_f32; 2400];
        let mut lift_r = vec![0.0_f32; 2400];
        unsafe {
            synth.process(
                lift.as_ptr(),
                lift.len(),
                lift_l.as_mut_ptr(),
                lift_r.as_mut_ptr(),
                2400,
                4800,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
        }
        let mut tail_l = vec![0.0_f32; 24_000];
        let mut tail_r = vec![0.0_f32; 24_000];
        unsafe {
            synth.process(
                std::ptr::null(),
                0,
                tail_l.as_mut_ptr(),
                tail_r.as_mut_ptr(),
                24_000,
                7200,
                48_000.0,
                0.5,
                1.0,
                1.0,
                0.1,
                0.0,
                1.0,
            );
        }
        let tail_end_rms = (tail_l[23_000..].iter().map(|v| v * v).sum::<f32>() / 1000.0).sqrt();
        assert!(
            tail_end_rms < 1.0e-3,
            "released sustain tail must decay: {tail_end_rms}"
        );
    }

}
