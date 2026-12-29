
#[no_mangle]
pub unsafe extern "C" fn hirari_control_room_cue_bus(handle: *mut c_void, id: u32) -> u32 {
    let Some(state) = (unsafe { state(handle) }) else {
        return 0;
    };
    state
        .lock_model()
        .cues
        .iter()
        .find(|cue| cue.id == id)
        .map_or(0, |cue| cue.bus_track_id)
}
#[no_mangle]
pub unsafe extern "C" fn hirari_control_room_active_cue_gain(handle: *const c_void) -> f32 {
    unsafe { handle.cast::<ControlRoomRuntime>().as_ref() }.map_or(0.0, |s| {
        f32::from_bits(s.active_cue_gain.load(Ordering::Acquire))
    })
}
#[no_mangle]
pub unsafe extern "C" fn hirari_control_room_active_cue_output(handle: *const c_void) -> u32 {
    unsafe { handle.cast::<ControlRoomRuntime>().as_ref() }
        .map_or(0, |s| s.active_cue_output_channel.load(Ordering::Acquire))
}
#[no_mangle]
pub unsafe extern "C" fn hirari_control_room_active_cue_click(handle: *const c_void) -> bool {
    unsafe { handle.cast::<ControlRoomRuntime>().as_ref() }
        .is_some_and(|s| s.active_cue_click_enabled.load(Ordering::Acquire))
}
#[no_mangle]
pub unsafe extern "C" fn hirari_control_room_is_cue_bus(handle: *const c_void, id: u32) -> bool {
    let Some(state) = (unsafe { handle.cast::<ControlRoomRuntime>().as_ref() }) else {
        return false;
    };
    id != 0
        && state
            .cue_bus_ids
            .iter()
            .any(|cue_id| cue_id.load(Ordering::Acquire) == id)
}
#[no_mangle]
pub unsafe extern "C" fn hirari_control_room_cue_gain(handle: *mut c_void, id: u32) -> f32 {
    let Some(state) = (unsafe { state(handle) }) else {
        return 0.0;
    };
    state
        .lock_model()
        .cues
        .iter()
        .find(|cue| cue.id == id)
        .map_or(0.0, |cue| if cue.enabled { cue.gain } else { 0.0 })
}

#[no_mangle]
pub unsafe extern "C" fn hirari_control_room_validate(handle: *mut c_void) -> bool {
    let Some(state) = (unsafe { state(handle) }) else {
        return false;
    };
    let model = state.lock_model();
    if model.speakers.is_empty()
        || model.active_speaker >= model.speakers.len()
        || model.cues.len() > MAX_CUES
        || !valid_gain(model.monitor_level)
    {
        return false;
    }
    if model
        .speakers
        .iter()
        .any(|s| !valid_speaker_name(&s.name) || !valid_gain(s.gain))
    {
        return false;
    }
    for (index, cue) in model.cues.iter().enumerate() {
        if cue.id == 0 || !valid_gain(cue.gain) || !valid_output_channel(cue.output_channel) {
            return false;
        }
        if model.cues[..index].iter().any(|prev| {
            prev.id == cue.id || (cue.bus_track_id != 0 && prev.bus_track_id == cue.bus_track_id)
        }) {
            return false;
        }
    }
    let active = state.active_cue_id.load(Ordering::Relaxed);
    active == 0
        || model
            .cues
            .iter()
            .any(|cue| cue.id == active && cue.enabled && cue.bus_track_id != 0)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_control_room_speaker_snapshot(
    handle: *mut c_void,
    output: *mut SpeakerSnapshot,
    capacity: usize,
) -> usize {
    let Some(state) = (unsafe { state(handle) }) else {
        return 0;
    };
    let model = state.lock_model();
    if output.is_null() {
        return model.speakers.len();
    }
    let count = model.speakers.len().min(capacity);
    for index in 0..count {
        let speaker = &model.speakers[index];
        let mut snapshot = SpeakerSnapshot {
            name: [0; 128],
            name_length: speaker.name.len() as u32,
            gain: speaker.gain,
            enabled: u8::from(speaker.enabled),
        };
        snapshot.name[..speaker.name.len()].copy_from_slice(&speaker.name);
        unsafe {
            output.add(index).write(snapshot);
        }
    }
    count
}

#[cfg(test)]
#[path = "../control_room_runtime_tests.rs"]
mod tests;
