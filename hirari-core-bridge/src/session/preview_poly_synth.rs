//! Polyphonic analog and FM built-in synth instruments used by the
//! preview/timeline fallback voice engine (engines 3 and 4).

use crate::preview_poly_presets::{PolySynthParams, SynthModel};
use crate::preview_synth::MidiEventView;

const POLY_VOICES: usize = 32;
const TWO_PI: f32 = std::f32::consts::TAU;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EnvStage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy)]
struct Env {
    stage: EnvStage,
    level: f32,
}

impl Env {
    fn idle() -> Self {
        Self {
            stage: EnvStage::Idle,
            level: 0.0,
        }
    }
    fn trigger(&mut self) {
        self.stage = EnvStage::Attack;
    }
    fn release(&mut self) {
        if self.stage != EnvStage::Idle {
            self.stage = EnvStage::Release;
        }
    }
    fn kill(&mut self) {
        self.stage = EnvStage::Idle;
        self.level = 0.0;
    }
    fn next(
        &mut self,
        attack: f32,
        decay: f32,
        sustain: f32,
        release: f32,
        sample_rate: f32,
    ) -> f32 {
        let sr = sample_rate.max(1.0);
        match self.stage {
            EnvStage::Idle => 0.0,
            EnvStage::Attack => {
                self.level += 1.0 / (attack.max(0.0005) * sr);
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = EnvStage::Decay;
                }
                self.level
            }
            EnvStage::Decay => {
                let sustain = sustain.clamp(0.0, 1.0);
                let step = (1.0 - sustain).max(0.0001) / (decay.max(0.001) * sr);
                self.level -= step;
                if self.level <= sustain {
                    self.level = sustain;
                    self.stage = EnvStage::Sustain;
                }
                self.level
            }
            EnvStage::Sustain => {
                self.level = sustain.clamp(0.0, 1.0);
                self.level
            }
            EnvStage::Release => {
                self.level -= 1.0 / (release.max(0.001) * sr);
                if self.level <= 0.0 {
                    self.level = 0.0;
                    self.stage = EnvStage::Idle;
                }
                self.level
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    fn reset(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
    }
    fn low_pass(&mut self, input: f32, cutoff_hz: f32, resonance: f32, sample_rate: f32) -> f32 {
        let sr = sample_rate.max(1.0);
        let cutoff = cutoff_hz.clamp(20.0, (sr * 0.45).max(20.0));
        let g = (std::f32::consts::PI * cutoff / sr).tan();
        let q = 0.707 + resonance.clamp(0.0, 0.95) * 9.0;
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = input - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        if self.ic1.is_finite() && self.ic2.is_finite() {
            v2
        } else {
            self.reset();
            0.0
        }
    }
}

#[derive(Clone, Copy)]
struct PolyVoice {
    active: bool,
    pitch: u8,
    channel: u8,
    velocity: f32,
    age: u64,
    amp_env: Env,
    filter_env: Env,
    phase1: f32,
    phase2: f32,
    sub_phase: f32,
    svf_l: Svf,
    svf_r: Svf,
    held_by_sustain: bool,
}

impl Default for PolyVoice {
    fn default() -> Self {
        Self {
            active: false,
            pitch: 60,
            channel: 0,
            velocity: 0.0,
            age: 0,
            amp_env: Env::idle(),
            filter_env: Env::idle(),
            phase1: 0.0,
            phase2: 0.0,
            sub_phase: 0.0,
            svf_l: Svf::default(),
            svf_r: Svf::default(),
            held_by_sustain: false,
        }
    }
}

pub(crate) struct PreviewPolySynth {
    voices: [PolyVoice; POLY_VOICES],
    sustain: bool,
    pitch_bend_semitones: f32,
    mod_wheel: f32,
    lfo_phase: f32,
    noise_state: u32,
    next_age: u64,
}

impl PreviewPolySynth {
    pub(crate) fn new() -> Self {
        Self {
            voices: [PolyVoice::default(); POLY_VOICES],
            sustain: false,
            pitch_bend_semitones: 0.0,
            mod_wheel: 0.0,
            lfo_phase: 0.0,
            noise_state: 0x1234_5678,
            next_age: 1,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.voices.fill(PolyVoice::default());
        self.sustain = false;
        self.pitch_bend_semitones = 0.0;
        self.mod_wheel = 0.0;
        self.lfo_phase = 0.0;
        self.next_age = 1;
    }

    fn note_on(&mut self, channel: u8, pitch: u8, velocity: u8) {
        let slot = if let Some(index) = self.voices.iter().position(|voice| !voice.active) {
            index
        } else if let Some((index, _)) = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, voice)| voice.amp_env.stage == EnvStage::Release)
            .min_by(|(_, left), (_, right)| left.amp_env.level.total_cmp(&right.amp_env.level))
        {
            index
        } else {
            self.voices
                .iter()
                .enumerate()
                .min_by_key(|(_, voice)| voice.age)
                .map(|(index, _)| index)
                .unwrap_or(0)
        };
        let age = self.next_age;
        self.next_age = self.next_age.wrapping_add(1);
        let voice = &mut self.voices[slot];
        voice.active = true;
        voice.pitch = pitch.min(127);
        voice.channel = channel & 0x0f;
        voice.velocity = f32::from(velocity.min(127)) / 127.0;
        voice.age = age;
        voice.amp_env = Env {
            stage: EnvStage::Attack,
            level: 0.0,
        };
        voice.filter_env = Env {
            stage: EnvStage::Attack,
            level: 0.0,
        };
        voice.phase1 = 0.0;
        voice.phase2 = 0.0;
        voice.sub_phase = 0.0;
        voice.svf_l.reset();
        voice.svf_r.reset();
        voice.held_by_sustain = false;
    }

    fn note_off(&mut self, channel: u8, pitch: u8) {
        let slot = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, voice)| {
                voice.active
                    && voice.channel == (channel & 0x0f)
                    && voice.pitch == pitch.min(127)
                    && voice.amp_env.stage != EnvStage::Release
                    && voice.amp_env.stage != EnvStage::Idle
            })
            .max_by_key(|(_, voice)| voice.age)
            .map(|(index, _)| index);
        if let Some(index) = slot {
            if self.sustain {
                self.voices[index].held_by_sustain = true;
            } else {
                self.voices[index].amp_env.release();
                self.voices[index].filter_env.release();
            }
        }
    }

    fn release_sustained(&mut self) {
        for voice in &mut self.voices {
            if voice.active && voice.held_by_sustain {
                voice.held_by_sustain = false;
                voice.amp_env.release();
                voice.filter_env.release();
            }
        }
    }

    fn release_all(&mut self, immediate: bool) {
        for voice in &mut self.voices {
            if voice.active {
                voice.held_by_sustain = false;
                if immediate {
                    voice.amp_env.kill();
                    voice.filter_env.kill();
                    voice.active = false;
                } else {
                    voice.amp_env.release();
                    voice.filter_env.release();
                }
            }
        }
    }

    fn handle_event(&mut self, event: &MidiEventView) {
        if event.size < 3 {
            let status = event.data[0] & 0xf0;
            if status == 0xc0 || status == 0xd0 {
                return;
            }
            return;
        }
        let status = event.data[0] & 0xf0;
        let channel = event.data[0] & 0x0f;
        let data1 = event.data[1] & 0x7f;
        let data2 = event.data[2] & 0x7f;
        match status {
            0x90 if data2 > 0 => self.note_on(channel, data1, data2),
            0x80 | 0x90 => self.note_off(channel, data1),
            0xb0 => match data1 {
                1 => self.mod_wheel = f32::from(data2) / 127.0,
                64 => {
                    let down = data2 >= 64;
                    if self.sustain && !down {
                        self.release_sustained();
                    }
                    self.sustain = down;
                }
                120 => self.release_all(true),
                123 => self.release_all(false),
                _ => {}
            },
            0xe0 if event.size >= 3 => {
                let value = (u16::from(data2) << 7) | u16::from(data1);
                let normalized = (f32::from(value) - 8192.0) / 8192.0;
                self.pitch_bend_semitones = normalized.clamp(-1.0, 1.0) * 2.0;
            }
            _ => {}
        }
    }

    fn pan_gains(pan: f32) -> (f32, f32) {
        let angle = (pan.clamp(-1.0, 1.0) * 0.5 + 0.5) * std::f32::consts::FRAC_PI_2;
        (angle.cos(), angle.sin())
    }

    pub(crate) fn process(
        &mut self,
        events: &[MidiEventView],
        left: &mut [f32],
        right: &mut [f32],
        frames: usize,
        sample_rate: f64,
        params: &PolySynthParams,
    ) {
        if frames == 0
            || left.len() < frames
            || right.len() < frames
            || !sample_rate.is_finite()
            || !(8_000.0..=384_000.0).contains(&sample_rate)
        {
            return;
        }
        let sr = sample_rate as f32;
        let (l1, r1) = Self::pan_gains(-params.stereo_spread);
        let (l2, r2) = Self::pan_gains(params.stereo_spread);
        let (lc, rc) = Self::pan_gains(0.0);
        let mut event_index = 0usize;
        for frame in 0..frames {
            while event_index < events.len()
                && events[event_index].sample_offset <= frame as u64
            {
                let event = &events[event_index];
                event_index += 1;
                if event.sample_offset == frame as u64 {
                    self.handle_event(event);
                }
            }
            let lfo = (self.lfo_phase * TWO_PI).sin();
            self.lfo_phase = (self.lfo_phase + params.lfo_rate_hz / sr).fract();
            self.noise_state ^= self.noise_state << 13;
            self.noise_state ^= self.noise_state >> 17;
            self.noise_state ^= self.noise_state << 5;
            let noise = (self.noise_state as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let pitch_bend_ratio = 2.0_f32.powf(self.pitch_bend_semitones / 12.0);
            let vibrato_cents = params.lfo_depth_cents + self.mod_wheel * 50.0;
            let vibrato_ratio = 2.0_f32.powf((lfo * vibrato_cents) / 1200.0);
            let mut sum_l = 0.0_f32;
            let mut sum_r = 0.0_f32;
            for voice in &mut self.voices {
                if !voice.active {
                    continue;
                }
                let amp_level = voice.amp_env.next(
                    params.attack,
                    params.decay,
                    params.sustain,
                    params.release,
                    sr,
                );
                if voice.amp_env.stage == EnvStage::Idle {
                    voice.active = false;
                    continue;
                }
                let filter_level = voice.filter_env.next(
                    params.filter_attack,
                    params.filter_decay,
                    params.filter_sustain,
                    params.release,
                    sr,
                );
                let freq = 440.0_f32
                    * 2.0_f32.powf((f32::from(voice.pitch) - 69.0) / 12.0)
                    * pitch_bend_ratio
                    * vibrato_ratio;
                let (raw_l, raw_r) = match params.model {
                    SynthModel::Analog => {
                        let detune = 2.0_f32.powf(params.detune_cents / 1200.0);
                        let inc1 = freq / sr;
                        let inc2 = freq * detune / sr;
                        let inc_sub = freq * 0.5 / sr;
                        let wave1 = oscillator_wave(params.osc1_wave, voice.phase1, inc1);
                        let wave2 = oscillator_wave(params.osc2_wave, voice.phase2, inc2);
                        let sub = (voice.sub_phase * TWO_PI).sin();
                        let mix = params.osc_mix.clamp(0.0, 1.0);
                        let center = sub * params.sub_level + noise * params.noise_level;
                        let l = wave1 * (1.0 - mix) * l1
                            + wave2 * mix * l2
                            + center * lc;
                        let r = wave1 * (1.0 - mix) * r1
                            + wave2 * mix * r2
                            + center * rc;
                        voice.phase1 = (voice.phase1 + inc1).fract();
                        voice.phase2 = (voice.phase2 + inc2).fract();
                        voice.sub_phase = (voice.sub_phase + inc_sub).fract();
                        (l, r)
                    }
                    SynthModel::Wave => {
                        let pos = (params.wt_position
                            + params.wt_lfo_depth * lfo * 0.5)
                            .clamp(0.0, 1.0);
                        let detune = 2.0_f32.powf(params.detune_cents / 1200.0);
                        let inc1 = freq / sr;
                        let inc2 = freq * detune / sr;
                        let inc_sub = freq * 0.5 / sr;
                        let wave1 = wavetable_morph_wave(pos, voice.phase1, inc1);
                        let wave2 = wavetable_morph_wave(1.0 - pos, voice.phase2, inc2);
                        let sub = (voice.sub_phase * TWO_PI).sin();
                        let mix = params.osc_mix.clamp(0.0, 1.0);
                        let center = sub * params.sub_level + noise * params.noise_level;
                        let l = wave1 * (1.0 - mix) * l1 + wave2 * mix * l2 + center * lc;
                        let r = wave1 * (1.0 - mix) * r1 + wave2 * mix * r2 + center * rc;
                        voice.phase1 = (voice.phase1 + inc1).fract();
                        voice.phase2 = (voice.phase2 + inc2).fract();
                        voice.sub_phase = (voice.sub_phase + inc_sub).fract();
                        (l, r)
                    }
                    SynthModel::Fm => {
                        let inc_c = freq / sr;
                        let inc_m = freq * params.fm_ratio / sr;
                        let modulator = (voice.phase2 * TWO_PI).sin();
                        let index = params.fm_index * (0.3 + 0.7 * filter_level);
                        let carrier =
                            (voice.phase1 * TWO_PI + index * modulator).sin();
                        let sub = (voice.sub_phase * TWO_PI).sin();
                        let extra_mix = params.osc_mix.clamp(0.0, 1.0);
                        let extra = oscillator_wave(params.osc2_wave, voice.sub_phase, inc_c);
                        let center = sub * params.sub_level + noise * params.noise_level;
                        let l = carrier * l1 + extra * extra_mix * l2 + center * lc;
                        let r = carrier * r1 + extra * extra_mix * r2 + center * rc;
                        voice.phase1 = (voice.phase1 + inc_c).fract();
                        voice.phase2 = (voice.phase2 + inc_m).fract();
                        voice.sub_phase = (voice.sub_phase + inc_c * 1.005).fract();
                        (l, r)
                    }
                };
                let drive = params.drive.max(0.1);
                let driven_l = (raw_l * drive).tanh();
                let driven_r = (raw_r * drive).tanh();
                let key_track = 2.0_f32
                    .powf(params.key_tracking * (f32::from(voice.pitch) - 60.0) / 12.0);
                let env_cut = 2.0_f32.powf(params.filter_env_amount * filter_level);
                let lfo_cut = 2.0_f32.powf(params.lfo_filter_depth * lfo);
                let cutoff = (params.cutoff_hz * key_track * env_cut * lfo_cut)
                    .clamp(20.0, sr * 0.45);
                let filtered_l =
                    voice
                        .svf_l
                        .low_pass(driven_l, cutoff, params.resonance, sr);
                let filtered_r =
                    voice
                        .svf_r
                        .low_pass(driven_r, cutoff, params.resonance, sr);
                let gain = amp_level * (0.25 + 0.75 * voice.velocity) * 0.22;
                sum_l += filtered_l * gain;
                sum_r += filtered_r * gain;
            }
            let out_l = (sum_l * 0.9).tanh() * params.output_gain;
            let out_r = (sum_r * 0.9).tanh() * params.output_gain;
            left[frame] += if out_l.is_finite() { out_l } else { 0.0 };
            right[frame] += if out_r.is_finite() { out_r } else { 0.0 };
        }
    }
}

fn poly_blep(phase: f32, inc: f32) -> f32 {
    if inc <= 0.0 {
        return 0.0;
    }
    if phase < inc {
        let t = phase / inc;
        t + t - t * t - 1.0
    } else if phase > 1.0 - inc {
        let t = (phase - 1.0) / inc;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

fn wavetable_morph_wave(position: f32, phase: f32, inc: f32) -> f32 {
    const SHAPES: [u8; 5] = [3, 4, 0, 1, 2];
    let pos = position.clamp(0.0, 1.0) * (SHAPES.len() - 1) as f32;
    let index = (pos.floor() as usize).min(SHAPES.len() - 1);
    let frac = pos - index as f32;
    let first = oscillator_wave(SHAPES[index], phase, inc);
    let second = oscillator_wave(SHAPES[(index + 1).min(SHAPES.len() - 1)], phase, inc);
    first + (second - first) * frac
}

fn oscillator_wave(wave: u8, phase: f32, inc: f32) -> f32 {
    let p = phase - phase.floor();
    match wave {
        0 => 2.0 * p - 1.0 - poly_blep(p, inc),
        1 => {
            let mut value = if p < 0.5 { 1.0 } else { -1.0 };
            value += poly_blep(p, inc);
            value -= poly_blep((p + 0.5).fract(), inc);
            value
        }
        2 => {
            let mut value = if p < 0.25 { 1.0 } else { -1.0 };
            value += poly_blep(p, inc);
            value -= poly_blep((p + 0.75).fract(), inc);
            value
        }
        3 => 1.0 - 4.0 * (p - 0.5).abs(),
        4 => (p * TWO_PI).sin(),
        _ => 0.0,
    }
}
