//! Frozen pre-Rust sampler voice engine (polyphonic, zone based).

#[derive(Clone, Copy)]
struct Voice {
    active: bool,
    position: f64,
    pitch: f64,
    base_pitch: f64,
    sample_rate_ratio: f64,
    velocity: f32,
    envelope: f32,
    envelope_state: u32,
    note: u8,
    channel: u8,
    key_released: bool,
    left: *const f32,
    right: *const f32,
    length: u32,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            active: false,
            position: 0.0,
            pitch: 1.0,
            base_pitch: 1.0,
            sample_rate_ratio: 1.0,
            velocity: 1.0,
            envelope: 0.0,
            envelope_state: 0,
            note: 0,
            channel: 0,
            key_released: false,
            left: std::ptr::null(),
            right: std::ptr::null(),
            length: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Zone {
    data: *const f32,
    length: u32,
    sample_rate: f64,
    root: u8,
    low_key: u8,
    high_key: u8,
    low_velocity: u8,
    high_velocity: u8,
}

struct SamplerReference {
    sample_rate: f64,
    voices: [Voice; 64],
    free_stack: [u32; 64],
    free_count: usize,
    sustain: [bool; 16],
    zones: Vec<Zone>,
    round_robin: [u32; 128],
}

impl SamplerReference {
    fn new(sample_rate: f64) -> Self {
        let mut sampler = Self {
            sample_rate,
            voices: [Voice::default(); 64],
            free_stack: [0; 64],
            free_count: 0,
            sustain: [false; 16],
            zones: Vec::new(),
            round_robin: [0; 128],
        };
        let mut index = 64u32;
        while index > 0 {
            index -= 1;
            sampler.free_stack[sampler.free_count] = index;
            sampler.free_count += 1;
        }
        sampler
    }
}

fn interpolate(data: &[f32], position: f64) -> f32 {
    if data.is_empty() || !position.is_finite() {
        return 0.0;
    }
    let at = |raw: i64| -> f32 {
        let index = raw.clamp(0, data.len() as i64 - 1);
        let value = data[index as usize];
        if value.is_finite() { value } else { 0.0 }
    };
    let i = position.floor() as i64;
    let t = (position - i as f64) as f32;
    let y0 = at(i - 1);
    let y1 = at(i);
    let y2 = at(i + 1);
    let y3 = at(i + 2);
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    let value = ((c3 * t + c2) * t + c1) * t + y1;
    if value.is_finite() { value } else { y1 }
}

fn allocate(sampler: &mut SamplerReference) -> u32 {
    if sampler.free_count != 0 {
        sampler.free_count -= 1;
        return sampler.free_stack[sampler.free_count];
    }
    let mut quietest = 0usize;
    for index in 1..sampler.voices.len() {
        if sampler.voices[index].envelope < sampler.voices[quietest].envelope {
            quietest = index;
        }
    }
    quietest as u32
}

fn start_voice(
    sampler: &mut SamplerReference,
    note: u8,
    velocity: u8,
    channel: u8,
    zone: &Zone,
) {
    let mut voice = Voice::default();
    voice.active = true;
    voice.note = note;
    voice.channel = channel;
    voice.velocity = velocity as f32 / 127.0;
    voice.pitch = 2.0f64.powf((note as f64 - zone.root as f64) / 12.0);
    voice.base_pitch = voice.pitch;
    voice.sample_rate_ratio = if crate::dsp_limits::is_supported_sample_rate(zone.sample_rate)
        && crate::dsp_limits::is_supported_sample_rate(sampler.sample_rate)
    {
        zone.sample_rate / sampler.sample_rate
    } else {
        1.0
    };
    voice.envelope_state = 1;
    voice.left = zone.data;
    voice.right = zone.data;
    voice.length = zone.length;
    let index = allocate(sampler) as usize;
    sampler.voices[index] = voice;
}

#[no_mangle]
pub unsafe extern "C" fn sampler_reference_note_on_zone(
    state: *mut std::ffi::c_void,
    note: u8,
    velocity: u8,
    channel: u8,
) {
    if state.is_null() {
        return;
    }
    let sampler = &mut *(state as *mut SamplerReference);
    let matches_zone = |zone: &Zone| {
        note >= zone.low_key
            && note <= zone.high_key
            && velocity >= zone.low_velocity
            && velocity <= zone.high_velocity
    };
    let mut best_velocity_span = u32::MAX;
    let mut best_key_span = u32::MAX;
    let mut matches = 0usize;
    for zone in &sampler.zones {
        if !matches_zone(zone) {
            continue;
        }
        let velocity_span = zone.high_velocity as u32 - zone.low_velocity as u32;
        let key_span = zone.high_key as u32 - zone.low_key as u32;
        if velocity_span < best_velocity_span
            || (velocity_span == best_velocity_span && key_span < best_key_span)
        {
            best_velocity_span = velocity_span;
            best_key_span = key_span;
            matches = 1;
        } else if velocity_span == best_velocity_span && key_span == best_key_span {
            matches += 1;
        }
    }
    if matches == 0 {
        return;
    }
    let target = if matches > 1 {
        let slot = &mut sampler.round_robin[note as usize];
        let value = *slot % matches as u32;
        *slot = (*slot).wrapping_add(1);
        value as usize
    } else {
        0
    };
    let mut ordinal = 0usize;
    let mut selected = None;
    for (index, zone) in sampler.zones.iter().enumerate() {
        if !matches_zone(zone) {
            continue;
        }
        let velocity_span = zone.high_velocity as u32 - zone.low_velocity as u32;
        let key_span = zone.high_key as u32 - zone.low_key as u32;
        if velocity_span != best_velocity_span || key_span != best_key_span {
            continue;
        }
        if ordinal == target {
            selected = Some(index);
            break;
        }
        ordinal += 1;
    }
    if let Some(index) = selected {
        let zone = sampler.zones[index];
        start_voice(sampler, note, velocity, channel, &zone);
    }
}

#[no_mangle]
pub unsafe extern "C" fn sampler_reference_note_off(
    state: *mut std::ffi::c_void,
    note: u8,
    channel: u8,
) {
    if state.is_null() {
        return;
    }
    let sampler = &mut *(state as *mut SamplerReference);
    for voice in sampler.voices.iter_mut() {
        if voice.active && voice.note == note && (channel == 0xff || voice.channel == channel) {
            if channel < 16 && sampler.sustain[channel as usize] {
                voice.key_released = true;
            } else {
                voice.envelope_state = 4;
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn sampler_reference_set_sustain(
    state: *mut std::ffi::c_void,
    channel: u8,
    held: bool,
) {
    if state.is_null() || channel >= 16 {
        return;
    }
    let sampler = &mut *(state as *mut SamplerReference);
    sampler.sustain[channel as usize] = held;
    if !held {
        for voice in sampler.voices.iter_mut() {
            if voice.active && voice.channel == channel && voice.key_released {
                voice.key_released = false;
                voice.envelope_state = 4;
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn sampler_reference_pitch_bend(
    state: *mut std::ffi::c_void,
    channel: u8,
    bend: f32,
) {
    if state.is_null() || !bend.is_finite() {
        return;
    }
    let sampler = &mut *(state as *mut SamplerReference);
    let ratio = 2.0f64.powf((bend as f64).clamp(-1.0, 1.0) * (2.0 / 12.0));
    for voice in sampler.voices.iter_mut() {
        if voice.active && voice.channel == channel {
            voice.pitch = voice.base_pitch * ratio;
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn sampler_reference_process(
    state: *mut std::ffi::c_void,
    left: *mut f32,
    right: *mut f32,
    frames: u32,
) {
    if state.is_null() || left.is_null() || frames == 0 {
        return;
    }
    let sampler = &mut *(state as *mut SamplerReference);
    let frames = frames as usize;
    let left_slice = std::slice::from_raw_parts_mut(left, frames);
    left_slice.fill(0.0);
    let mut right_slice = if right.is_null() {
        None
    } else {
        let slice = std::slice::from_raw_parts_mut(right, frames);
        slice.fill(0.0);
        Some(slice)
    };

    for index in 0..sampler.voices.len() {
        if !sampler.voices[index].active
            || sampler.voices[index].left.is_null()
            || sampler.voices[index].length == 0
        {
            continue;
        }
        for frame in 0..frames {
            if sampler.voices[index].envelope_state == 0 || !sampler.voices[index].active {
                sampler.voices[index].active = false;
                sampler.voices[index].left = std::ptr::null();
                sampler.voices[index].right = std::ptr::null();
                sampler.free_stack[sampler.free_count] = index as u32;
                sampler.free_count += 1;
                break;
            }
            if sampler.voices[index].position as u64 >= sampler.voices[index].length as u64 {
                sampler.voices[index].active = false;
                sampler.voices[index].envelope_state = 0;
                sampler.voices[index].left = std::ptr::null();
                sampler.voices[index].right = std::ptr::null();
                sampler.free_stack[sampler.free_count] = index as u32;
                sampler.free_count += 1;
                break;
            }
            let voice = sampler.voices[index];
            let source_left = std::slice::from_raw_parts(voice.left, voice.length as usize);
            let source_right = std::slice::from_raw_parts(voice.right, voice.length as usize);
            let sample_left = interpolate(source_left, voice.position);
            let sample_right = interpolate(source_right, voice.position);
            if voice.envelope_state == 1 {
                sampler.voices[index].envelope += 0.002;
                if sampler.voices[index].envelope >= 1.0 {
                    sampler.voices[index].envelope = 1.0;
                    sampler.voices[index].envelope_state = 2;
                }
            } else if voice.envelope_state == 2 {
                sampler.voices[index].envelope -= 0.0005;
                if sampler.voices[index].envelope <= 0.8 {
                    sampler.voices[index].envelope = 0.8;
                    sampler.voices[index].envelope_state = 3;
                }
            } else if voice.envelope_state == 4 {
                sampler.voices[index].envelope -= 0.001;
                if sampler.voices[index].envelope <= 0.0 {
                    sampler.voices[index].envelope = 0.0;
                    sampler.voices[index].active = false;
                    sampler.voices[index].envelope_state = 0;
                }
            }
            let gain = sampler.voices[index].envelope * voice.velocity;
            let out_left = sample_left * gain;
            let out_right = sample_right * gain;
            if out_left.is_finite() {
                left_slice[frame] += out_left;
            }
            if let Some(right_slice) = right_slice.as_mut() {
                if out_right.is_finite() {
                    right_slice[frame] += out_right;
                }
            }
            sampler.voices[index].position += voice.pitch * voice.sample_rate_ratio;
        }
    }
}

#[repr(C)]
struct MidiEventReference {
    sample_offset: u64,
    size: u32,
    data: [u8; 256],
    articulation_id: u8,
}

const _: () = assert!(std::mem::size_of::<MidiEventReference>() == 272);

#[cfg(test)]
mod tests {
    use super::*;

    static ZONE_DATA: [f32; 4] = [0.25, -0.5, 0.75, -1.0];

    fn started_ratio(sampler_rate: f64, zone_rate: f64) -> f64 {
        let mut sampler = SamplerReference::new(sampler_rate);
        let zone = Zone {
            data: ZONE_DATA.as_ptr(),
            length: ZONE_DATA.len() as u32,
            sample_rate: zone_rate,
            root: 60,
            low_key: 0,
            high_key: 127,
            low_velocity: 1,
            high_velocity: 127,
        };
        start_voice(&mut sampler, 60, 100, 0, &zone);
        sampler
            .voices
            .iter()
            .find(|voice| voice.active)
            .expect("start_voice activates a voice")
            .sample_rate_ratio
    }

    #[test]
    fn supported_rates_keep_the_zone_to_sampler_ratio() {
        assert_eq!(started_ratio(48_000.0, 44_100.0), 44_100.0 / 48_000.0);
        assert_eq!(started_ratio(8_000.0, 384_000.0), 48.0);
        assert_eq!(started_ratio(384_000.0, 8_000.0), 8_000.0 / 384_000.0);
        assert_eq!(started_ratio(48_000.0, 48_000.0), 1.0);
    }

    #[test]
    fn unsupported_sampler_rates_fall_back_to_unity_ratio() {
        for rejected in [
            0.0,
            -48_000.0,
            100.0,
            7_999.9,
            384_000.1,
            1_000_000.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ] {
            assert_eq!(
                started_ratio(rejected, 48_000.0),
                1.0,
                "sampler rate {rejected} must fall back to a unity ratio"
            );
        }
    }

    #[test]
    fn unsupported_zone_rates_still_fall_back_to_unity_ratio() {
        for rejected in [100.0, 7_999.9, 384_000.1, f64::INFINITY, f64::NAN] {
            assert_eq!(
                started_ratio(48_000.0, rejected),
                1.0,
                "zone rate {rejected} must fall back to a unity ratio"
            );
        }
    }
}

