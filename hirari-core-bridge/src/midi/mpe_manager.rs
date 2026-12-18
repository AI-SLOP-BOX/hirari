//! MPE manager: project-scoped MIDI Polyphonic Expression voice routing.
//!
//! One MPE Lower Zone: the master channel (MIDI channel 1) carries a
//! zone-wide pitch bend, and member channels 2..=16 each own at most one
//! sounding note with its own pressure (channel or polyphonic aftertouch),
//! timbre (CC 74) and per-note pitch bend. Pitch bend sensitivity follows
//! RPN 0: CC 6 sets the semitones (48 for a member note by default, 2 for
//! the master channel, as MPE specifies) and CC 38 adds the fine cents
//! (0.01 semitone steps, capped at the 96 semitone ceiling).
//!
//! The engine creates one manager per project. The audio block feeds every
//! live channel message and every preview-staged event through the manager
//! on the audio thread, so routing never allocates or locks. `reset` clears
//! the voices in place at project boundaries, where callbacks are joined.

use crate::midi_orchestration::MidiEvent;
use std::ffi::c_void;
use std::slice;

pub const MPE_MASTER_CHANNEL: u8 = 1;
pub const MPE_FIRST_MEMBER_CHANNEL: u8 = 2;
pub const MPE_LAST_MEMBER_CHANNEL: u8 = 16;
pub const MPE_MEMBER_VOICES: usize = 15;
pub const MPE_DEFAULT_NOTE_PITCH_BEND_RANGE: f32 = 48.0;
pub const MPE_DEFAULT_MASTER_PITCH_BEND_RANGE: f32 = 2.0;
pub const MPE_MAX_PITCH_BEND_RANGE: f32 = 96.0;

const MPE_MAX_EVENTS: usize = 1024;
const CC_TIMBRE: u8 = 74;
const CC_DATA_ENTRY_MSB: u8 = 6;
const CC_DATA_ENTRY_LSB: u8 = 38;
const CC_RPN_LSB: u8 = 100;
const CC_RPN_MSB: u8 = 101;
const CC_ALL_SOUND_OFF: u8 = 120;
const CC_RESET_ALL_CONTROLLERS: u8 = 121;
const CC_ALL_NOTES_OFF: u8 = 123;

#[derive(Clone, Copy)]
struct MemberVoice {
    active: bool,
    note: u8,
    pressure: f32,
    timbre: f32,
    pitch_bend: f32,
    note_range: f32,
    note_range_cents: u8,
}

impl Default for MemberVoice {
    fn default() -> Self {
        Self {
            active: false,
            note: 0,
            pressure: 0.0,
            timbre: 0.0,
            pitch_bend: 0.0,
            note_range: MPE_DEFAULT_NOTE_PITCH_BEND_RANGE,
            note_range_cents: 0,
        }
    }
}

impl MemberVoice {
    /// The channel's effective pitch bend sensitivity: RPN 0 semitones
    /// plus its fine cents, capped at the MPE ceiling.
    fn effective_range(&self) -> f32 {
        (self.note_range + f32::from(self.note_range_cents) / 100.0).min(MPE_MAX_PITCH_BEND_RANGE)
    }
}

/// Last RPN addressed on each channel, so data entry only lands on RPN 0.
#[derive(Clone, Copy)]
struct RpnState {
    msb: u8,
    lsb: u8,
}

/// Read-only snapshot of one sounding member-channel voice, handed to the
/// control side through [`hirari_mpe_manager_copy_voices`].
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct MpeVoiceSnapshot {
    pub channel: u32,
    pub note: u32,
    pub active: u32,
    pub pressure: f32,
    pub timbre: f32,
    pub pitch_bend: f32,
    pub pitch_bend_range_semitones: f32,
}

pub struct MpeManager {
    enabled: bool,
    master_bend: f32,
    master_range: f32,
    master_range_cents: u8,
    /// Zone-wide timbre set by CC 74 on the master channel: added to
    /// every member note's own timbre (clamped to 0..=1).
    master_timbre: f32,
    voices: [MemberVoice; MPE_MEMBER_VOICES],
    rpn: [RpnState; 16],
}

impl Default for MpeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl MpeManager {
    pub fn new() -> Self {
        Self {
            enabled: false,
            master_bend: 0.0,
            master_range: MPE_DEFAULT_MASTER_PITCH_BEND_RANGE,
            master_range_cents: 0,
            master_timbre: 0.0,
            voices: [MemberVoice::default(); MPE_MEMBER_VOICES],
            rpn: [RpnState { msb: 127, lsb: 127 }; 16],
        }
    }

    /// Clears every sounding voice and the zone state, keeping the manager
    /// allocation itself alive for the next project.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Enables or disables routing. Disabling releases every voice; the
    /// per-channel pitch bend sensitivity (a controller setting) survives.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            for voice in &mut self.voices {
                let note_range = voice.note_range;
                let note_range_cents = voice.note_range_cents;
                *voice = MemberVoice {
                    note_range,
                    note_range_cents,
                    ..MemberVoice::default()
                };
            }
            self.master_bend = 0.0;
            self.master_timbre = 0.0;
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn member_index(channel: u8) -> Option<usize> {
        if (1..=15).contains(&channel) {
            Some(usize::from(channel - 1))
        } else {
            None
        }
    }

    /// Routes one channel message (`data` is the status byte followed by its
    /// data bytes). Returns true when the message changed MPE state.
    pub fn process_message(&mut self, data: &[u8]) -> bool {
        if !self.enabled || data.is_empty() {
            return false;
        }
        let status = data[0] & 0xf0;
        if status == 0xf0 || status == 0xc0 {
            return false;
        }
        let needed = if status == 0xd0 { 2 } else { 3 };
        if data.len() < needed {
            return false;
        }
        let channel = data[0] & 0x0f;
        let data1 = data[1];
        let data2 = if needed == 3 { data[2] } else { 0 };
        match status {
            0xb0 => self.control_change(channel, data1, data2),
            0x90 if data2 > 0 => self.note_on(channel, data1),
            0x80 | 0x90 => self.note_off(channel, data1),
            0xa0 => self.poly_pressure(channel, data1, data2),
            0xd0 => self.channel_pressure(channel, data1),
            0xe0 => self.pitch_bend(channel, data1, data2),
            _ => false,
        }
    }

    fn note_on(&mut self, channel: u8, note: u8) -> bool {
        let Some(index) = Self::member_index(channel) else {
            return false;
        };
        if note > 127 {
            return false;
        }
        // A member channel owns one note: a second note-on retriggers it
        // and starts from neutral expression.
        let note_range = self.voices[index].note_range;
        let note_range_cents = self.voices[index].note_range_cents;
        self.voices[index] = MemberVoice {
            active: true,
            note,
            note_range,
            note_range_cents,
            ..MemberVoice::default()
        };
        true
    }

    fn note_off(&mut self, channel: u8, note: u8) -> bool {
        let Some(index) = Self::member_index(channel) else {
            return false;
        };
        let voice = &mut self.voices[index];
        if !voice.active || voice.note != note {
            return false;
        }
        let note_range = voice.note_range;
        let note_range_cents = voice.note_range_cents;
        *voice = MemberVoice {
            note_range,
            note_range_cents,
            ..MemberVoice::default()
        };
        true
    }

    fn channel_pressure(&mut self, channel: u8, value: u8) -> bool {
        let Some(index) = Self::member_index(channel) else {
            return false;
        };
        let voice = &mut self.voices[index];
        if !voice.active {
            return false;
        }
        voice.pressure = f32::from(value.min(127)) / 127.0;
        true
    }

    fn poly_pressure(&mut self, channel: u8, note: u8, value: u8) -> bool {
        let Some(index) = Self::member_index(channel) else {
            return false;
        };
        let voice = &mut self.voices[index];
        if !voice.active || voice.note != note {
            return false;
        }
        voice.pressure = f32::from(value.min(127)) / 127.0;
        true
    }

    fn control_change(&mut self, channel: u8, controller: u8, value: u8) -> bool {
        let value = value.min(127);
        if controller == CC_ALL_NOTES_OFF || controller == CC_ALL_SOUND_OFF {
            return self.release_all();
        }
        if controller == CC_RESET_ALL_CONTROLLERS {
            self.master_bend = 0.0;
            self.master_range = MPE_DEFAULT_MASTER_PITCH_BEND_RANGE;
            self.master_range_cents = 0;
            self.master_timbre = 0.0;
            self.rpn = [RpnState { msb: 127, lsb: 127 }; 16];
            for voice in &mut self.voices {
                let active = voice.active;
                let note = voice.note;
                *voice = MemberVoice {
                    active,
                    note,
                    ..MemberVoice::default()
                };
            }
            return true;
        }
        if let Some(rpn) = self.rpn.get_mut(usize::from(channel)) {
            match controller {
                CC_RPN_MSB => {
                    rpn.msb = value;
                    return true;
                }
                CC_RPN_LSB => {
                    rpn.lsb = value;
                    return true;
                }
                CC_DATA_ENTRY_MSB if rpn.msb == 0 && rpn.lsb == 0 => {
                    let range = f32::from(value).min(MPE_MAX_PITCH_BEND_RANGE);
                    if channel == 0 {
                        self.master_range = range;
                        self.master_range_cents = 0;
                    } else if let Some(index) = Self::member_index(channel) {
                        self.voices[index].note_range = range;
                        self.voices[index].note_range_cents = 0;
                    }
                    return true;
                }
                CC_DATA_ENTRY_LSB if rpn.msb == 0 && rpn.lsb == 0 => {
                    // Data entry LSB is the fine tenths of a semitone. MIDI
                    // allows 0..=127 here; the cents field holds 0..=99.
                    let cents = value.min(99);
                    if channel == 0 {
                        self.master_range_cents = cents;
                    } else if let Some(index) = Self::member_index(channel) {
                        self.voices[index].note_range_cents = cents;
                    }
                    return true;
                }
                _ => {}
            }
        }
        if controller != CC_TIMBRE {
            return false;
        }
        if channel == 0 {
            // CC 74 on the master channel sets the zone-wide timbre.
            self.master_timbre = f32::from(value) / 127.0;
            return true;
        }
        let Some(index) = Self::member_index(channel) else {
            return false;
        };
        let voice = &mut self.voices[index];
        if !voice.active {
            return false;
        }
        voice.timbre = f32::from(value) / 127.0;
        true
    }

    fn release_all(&mut self) -> bool {
        let mut released = false;
        for voice in &mut self.voices {
            if voice.active {
                let note_range = voice.note_range;
                let note_range_cents = voice.note_range_cents;
                *voice = MemberVoice {
                    note_range,
                    note_range_cents,
                    ..MemberVoice::default()
                };
                released = true;
            }
        }
        if self.master_bend != 0.0 {
            self.master_bend = 0.0;
            released = true;
        }
        released
    }

    fn pitch_bend(&mut self, channel: u8, lsb: u8, msb: u8) -> bool {
        let raw = (i32::from(msb & 0x7f) << 7) | i32::from(lsb & 0x7f);
        let normalized = ((raw - 8192) as f32 / 8192.0).clamp(-1.0, 1.0);
        if channel == 0 {
            self.master_bend = normalized;
            return true;
        }
        let Some(index) = Self::member_index(channel) else {
            return false;
        };
        let voice = &mut self.voices[index];
        if !voice.active {
            return false;
        }
        voice.pitch_bend = normalized;
        true
    }

    /// The zone-wide timbre offset from CC 74 on the master channel
    /// (0.0..=1.0), added to every member note's own timbre.
    pub fn master_timbre(&self) -> f32 {
        self.master_timbre
    }

    /// Sets the zone-wide master-channel timbre offset (0.0..=1.0); a
    /// refusal leaves the offset alone.
    pub fn set_master_timbre(&mut self, value: f32) -> bool {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return false;
        }
        self.master_timbre = value;
        true
    }

    /// The zone's effective master-channel pitch-bend sensitivity:
    /// the RPN 0 master semitones plus its fine cents, capped at the ceiling.
    pub fn master_pitch_bend_range(&self) -> f32 {
        (self.master_range + f32::from(self.master_range_cents) / 100.0)
            .min(MPE_MAX_PITCH_BEND_RANGE)
    }

    /// The effective pitch-bend sensitivity of member channel `channel`
    /// (2..=16); 0.0 for any channel outside the member range.
    pub fn note_pitch_bend_range(&self, channel: u32) -> f32 {
        let Ok(channel) = u8::try_from(channel) else {
            return 0.0;
        };
        if !(MPE_FIRST_MEMBER_CHANNEL..=MPE_LAST_MEMBER_CHANNEL).contains(&channel) {
            return 0.0;
        }
        self.voices[usize::from(channel - MPE_FIRST_MEMBER_CHANNEL)].effective_range()
    }

    /// Sets the pitch-bend sensitivity of member channel `channel`
    /// (2..=16) in semitones (RPN 0 on that channel), clearing its fine
    /// cents; values must be finite in 0.0..=96 and a refusal leaves every
    /// voice alone.
    pub fn set_note_pitch_bend_range(&mut self, channel: u32, semitones: f32) -> bool {
        let Ok(channel) = u8::try_from(channel) else {
            return false;
        };
        if !(MPE_FIRST_MEMBER_CHANNEL..=MPE_LAST_MEMBER_CHANNEL).contains(&channel)
            || !semitones.is_finite()
            || !(0.0..=MPE_MAX_PITCH_BEND_RANGE).contains(&semitones)
        {
            return false;
        }
        let voice = &mut self.voices[usize::from(channel - MPE_FIRST_MEMBER_CHANNEL)];
        voice.note_range = semitones;
        voice.note_range_cents = 0;
        true
    }

    /// Sets the zone-wide master-channel pitch-bend sensitivity in
    /// semitones (RPN 0 on channel 1), clearing its fine cents; values
    /// must be finite in 0.0..=96 and a refusal leaves the range alone.
    pub fn set_master_pitch_bend_range(&mut self, semitones: f32) -> bool {
        if !semitones.is_finite() || !(0.0..=MPE_MAX_PITCH_BEND_RANGE).contains(&semitones) {
            return false;
        }
        self.master_range = semitones;
        self.master_range_cents = 0;
        true
    }

    /// The frequency ratio for one member channel's sounding note: the
    /// per-note bend at its channel's sensitivity plus the master bend at
    /// the master sensitivity, in twelve-tone equal temperament. Inactive or
    /// non-member channels are in tune (1.0).
    pub fn frequency_multiplier(&self, channel: u32) -> f64 {
        let Ok(channel) = u8::try_from(channel) else {
            return 1.0;
        };
        let Some(index) = Self::member_index(channel.saturating_sub(1)) else {
            return 1.0;
        };
        let voice = &self.voices[index];
        if !voice.active {
            return 1.0;
        }
        let semitones = f64::from(voice.pitch_bend * voice.effective_range())
            + f64::from(self.master_bend * self.master_pitch_bend_range());
        2.0f64.powf(semitones / 12.0)
    }

    pub fn voice_count(&self) -> u32 {
        self.voices.iter().filter(|voice| voice.active).count() as u32
    }

    pub fn note_for_channel(&self, channel: u32) -> i32 {
        let Ok(channel) = u8::try_from(channel) else {
            return -1;
        };
        if !(2..=16).contains(&channel) {
            return -1;
        }
        let voice = self.voices[usize::from(channel - 2)];
        if voice.active {
            i32::from(voice.note)
        } else {
            -1
        }
    }

    pub fn audit(&self) -> bool {
        self.master_bend.is_finite()
            && (-1.0..=1.0).contains(&self.master_bend)
            && self.master_range.is_finite()
            && (0.0..=MPE_MAX_PITCH_BEND_RANGE).contains(&self.master_range)
            && self.master_range_cents <= 99
            && (0.0..=1.0).contains(&self.master_timbre)
            && self.voices.iter().all(|voice| {
                voice.note <= 127
                    && voice.pressure.is_finite()
                    && (0.0..=1.0).contains(&voice.pressure)
                    && voice.timbre.is_finite()
                    && (0.0..=1.0).contains(&voice.timbre)
                    && voice.pitch_bend.is_finite()
                    && (-1.0..=1.0).contains(&voice.pitch_bend)
                    && voice.note_range.is_finite()
                    && (0.0..=MPE_MAX_PITCH_BEND_RANGE).contains(&voice.note_range)
                    && voice.note_range_cents <= 99
            })
            && self.rpn.iter().all(|rpn| rpn.msb <= 127 && rpn.lsb <= 127)
    }
}

#[no_mangle]
pub extern "C" fn hirari_mpe_manager_create() -> *mut c_void {
    Box::into_raw(Box::new(MpeManager::new())).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_destroy(state: *mut c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<MpeManager>()) });
    }
}

/// Clears the manager in place at project boundaries. The handle the engine
/// holds stays the same allocation for the next project.
#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_reset(state: *mut c_void) {
    if let Some(manager) = (unsafe { state.cast::<MpeManager>().as_mut() }) {
        manager.reset();
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_set_enabled(state: *mut c_void, enabled: bool) -> bool {
    let Some(manager) = (unsafe { state.cast::<MpeManager>().as_mut() }) else {
        return false;
    };
    manager.set_enabled(enabled);
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_enabled(state: *const c_void) -> bool {
    unsafe { state.cast::<MpeManager>().as_ref() }.is_some_and(MpeManager::is_enabled)
}

/// Routes one channel message on the audio thread. Returns true when the
/// message changed MPE state.
#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_process_message(
    state: *mut c_void,
    data: *const u8,
    size: usize,
) -> bool {
    let Some(manager) = (unsafe { state.cast::<MpeManager>().as_mut() }) else {
        return false;
    };
    if !manager.enabled || data.is_null() || size == 0 || size > 3 {
        return false;
    }
    let data = unsafe { slice::from_raw_parts(data, size) };
    manager.process_message(data)
}

/// Routes one staged block of MIDI events on the audio thread (the same
/// `MidiEvent` layout the MPE state processes). Returns how many events
/// changed MPE state.
#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_process_midi(
    state: *mut c_void,
    events: *const c_void,
    event_count: usize,
) -> usize {
    let Some(manager) = (unsafe { state.cast::<MpeManager>().as_mut() }) else {
        return 0;
    };
    if !manager.enabled || events.is_null() || event_count == 0 {
        return 0;
    }
    let events = unsafe {
        slice::from_raw_parts(
            events.cast::<MidiEvent>(),
            event_count.min(crate::midi_orchestration::MAX_EVENTS_PER_BLOCK),
        )
    };
    let mut routed = 0;
    for event in events {
        let size = (event.size as usize).min(event.data.len());
        if manager.process_message(&event.data[..size]) {
            routed += 1;
        }
    }
    routed
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_voice_count(state: *const c_void) -> u32 {
    unsafe { state.cast::<MpeManager>().as_ref() }.map_or(0, MpeManager::voice_count)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_note_for_channel(
    state: *const c_void,
    channel: u32,
) -> i32 {
    unsafe { state.cast::<MpeManager>().as_ref() }
        .map_or(-1, |manager| manager.note_for_channel(channel))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_frequency_multiplier(
    state: *const c_void,
    channel: u32,
) -> f64 {
    unsafe { state.cast::<MpeManager>().as_ref() }
        .map_or(1.0, |manager| manager.frequency_multiplier(channel))
}

/// Copies the sounding member-channel voices in channel order.
#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_copy_voices(
    state: *const c_void,
    output: *mut MpeVoiceSnapshot,
    capacity: usize,
) -> usize {
    let Some(manager) = (unsafe { state.cast::<MpeManager>().as_ref() }) else {
        return 0;
    };
    if output.is_null() || capacity == 0 {
        return 0;
    }
    let output = unsafe { slice::from_raw_parts_mut(output, capacity) };
    let mut written = 0;
    for (index, voice) in manager.voices.iter().enumerate() {
        if !voice.active || written >= output.len() {
            break;
        }
        output[written] = MpeVoiceSnapshot {
            channel: index as u32 + u32::from(MPE_FIRST_MEMBER_CHANNEL),
            note: u32::from(voice.note),
            active: 1,
            pressure: voice.pressure,
            timbre: (voice.timbre + manager.master_timbre).min(1.0),
            pitch_bend: voice.pitch_bend,
            pitch_bend_range_semitones: voice.effective_range(),
        };
        written += 1;
    }
    written
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_audit(state: *const c_void) -> bool {
    unsafe { state.cast::<MpeManager>().as_ref() }.is_some_and(MpeManager::audit)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_master_pitch_bend_range(state: *const c_void) -> f32 {
    unsafe { state.cast::<MpeManager>().as_ref() }.map_or(0.0, MpeManager::master_pitch_bend_range)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_pitch_bend_range(
    state: *const c_void,
    channel: u32,
) -> f32 {
    unsafe { state.cast::<MpeManager>().as_ref() }
        .map_or(0.0, |manager| manager.note_pitch_bend_range(channel))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_master_timbre(state: *const c_void) -> f32 {
    unsafe { state.cast::<MpeManager>().as_ref() }.map_or(0.0, MpeManager::master_timbre)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_set_master_timbre(
    state: *mut c_void,
    value: f32,
) -> bool {
    let Some(manager) = (unsafe { state.cast::<MpeManager>().as_mut() }) else {
        return false;
    };
    manager.set_master_timbre(value)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_set_master_pitch_bend_range(
    state: *mut c_void,
    semitones: f32,
) -> bool {
    let Some(manager) = (unsafe { state.cast::<MpeManager>().as_mut() }) else {
        return false;
    };
    manager.set_master_pitch_bend_range(semitones)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_mpe_manager_set_note_pitch_bend_range(
    state: *mut c_void,
    channel: u32,
    semitones: f32,
) -> bool {
    let Some(manager) = (unsafe { state.cast::<MpeManager>().as_mut() }) else {
        return false;
    };
    manager.set_note_pitch_bend_range(channel, semitones)
}

#[cfg(test)]
#[path = "mpe_manager_tests.rs"]
mod mpe_manager_tests;
