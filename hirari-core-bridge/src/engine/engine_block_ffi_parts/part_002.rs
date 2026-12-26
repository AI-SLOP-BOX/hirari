

/// The device configuration generation the callbacks and queued commands are
/// tagged with.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_generation(state: *const c_void) -> u64 {
    block(state).map_or(1, |state| state.generation.load(Ordering::Acquire))
}

/// Moves to the next device configuration generation.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_bump_generation(state: *mut c_void) -> u64 {
    block(state).map_or(0, |state| state.generation.fetch_add(1, Ordering::AcqRel))
}

/// The sample rate the graph was last prepared for.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_device_sample_rate(state: *const c_void) -> f64 {
    block(state).map_or(0.0, |state| {
        f64::from_bits(state.device_sample_rate.load(Ordering::Acquire))
    })
}

/// The block size the graph was last prepared for.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_device_block_frames(state: *const c_void) -> u32 {
    block(state).map_or(0, |state| state.device_block_frames.load(Ordering::Acquire))
}

/// Records the device format the graph is being prepared for, before any track
/// re-preparation reads it back.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_set_device_format(
    state: *mut c_void,
    sample_rate: f64,
    block_frames: u32,
) {
    if let Some(state) = block(state) {
        state
            .device_sample_rate
            .store(sample_rate.to_bits(), Ordering::Release);
        state
            .device_block_frames
            .store(block_frames, Ordering::Release);
    }
}

/// The layout revision the engine's tracks mark.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_layout_revision(state: *const c_void) -> *mut c_void {
    block(state).map_or(ptr::null_mut(), |state| state.layout_revision)
}

/// The master fader the block tail mixes with.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_master_gain(state: *const c_void) -> f32 {
    block(state).map_or(1.0, |state| {
        f32::from_bits(state.master_gain.load(Ordering::Acquire))
    })
}

/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_set_master_gain(state: *mut c_void, gain: f32) {
    if let Some(state) = block(state) {
        state.master_gain.store(gain.to_bits(), Ordering::Release);
    }
}

/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_set_auto_record_mode(state: *mut c_void, mode: u32) {
    if let Some(state) = block(state) {
        state.auto_record_mode.store(mode, Ordering::Release);
    }
}

/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_is_shutdown(state: *const c_void) -> u8 {
    block(state).map_or(0, |state| u8::from(state.shutdown.load(Ordering::Acquire)))
}

/// Sets the shutdown flag and reports whether it was already set, so a second
/// shutdown can skip the once-only work.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_take_shutdown(state: *mut c_void) -> u8 {
    block(state).map_or(0, |state| {
        u8::from(state.shutdown.swap(true, Ordering::AcqRel))
    })
}

/// Counts a device callback as it enters and leaves the graph.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_callback_enter(state: *mut c_void) {
    if let Some(state) = block(state) {
        // Order callback admission against the freeze gate and its drain.
        state.callbacks_in_flight.fetch_add(1, Ordering::SeqCst);
    }
}

/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`] and a
/// matching [`hirari_engine_block_callback_enter`] must have run.
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_callback_leave(state: *mut c_void) {
    if let Some(state) = block(state) {
        state.callbacks_in_flight.fetch_sub(1, Ordering::Release);
    }
}

/// Waits for every callback in flight to finish. A control/shutdown path, never
/// the realtime callback: yielding keeps it from spinning a whole core while it
/// avoids putting a mutex in the audio path.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_join_callbacks(state: *const c_void) {
    let Some(state) = block(state) else {
        return;
    };
    while state.callbacks_in_flight.load(Ordering::SeqCst) != 0 {
        std::thread::yield_now();
    }
}

/// The control-plane edit token, mixed with the layout revision and the MIDI
/// snapshot revision into a project state revision.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_control_revision(state: *const c_void) -> u64 {
    block(state).map_or(0, |state| state.control_revision.load(Ordering::Acquire))
}

/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_mark_control(state: *mut c_void) -> u64 {
    block(state).map_or(0, |state| {
        state.control_revision.fetch_add(1, Ordering::AcqRel)
    })
}

/// The project root note a save writes back into its document.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_root_note(state: *const c_void) -> i32 {
    block(state).map_or(0, |state| state.root_note.load(Ordering::Relaxed))
}

/// The project scale type a save writes back into its document.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_scale_type(state: *const c_void) -> i32 {
    block(state).map_or(0, |state| state.scale_type.load(Ordering::Relaxed))
}

/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_set_project_scale(
    state: *mut c_void,
    root: i32,
    scale: i32,
) {
    if let Some(state) = block(state) {
        state.root_note.store(root, Ordering::Relaxed);
        state.scale_type.store(scale, Ordering::Relaxed);
    }
}

/// The engine track table the block was created with. Rust analysis reads walk
/// its published snapshot directly instead of asking C++ for the graph.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_track_table(state: *const c_void) -> *mut c_void {
    block(state).map_or(ptr::null_mut(), |state| state.track_table)
}

/// The master limiter the block tail guards. Latency is the device block plus its
/// lookahead, so a read of the engine's delay needs no accessor of its own.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_master_limiter(state: *const c_void) -> *mut c_void {
    block(state).map_or(ptr::null_mut(), |state| state.master_limiter)
}

/// Prepares one track for the device format this block already holds — the step
/// a new bootstrap track and every session re-prepare needs, so neither reads a
/// rate and length off the engine.
///
/// Returns the runtime's allocation status: 0 ready, 1 a growth the realtime
/// guard declined, 2 an impossible size, 3 an exhausted allocation.
///
/// # Safety
/// `state` must be a pointer from [`hirari_engine_block_create`] and `track` a
/// live track object the caller keeps alive across the call.
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_prepare_track(
    state: *mut c_void,
    track: *mut c_void,
) -> u8 {
    let Some(state) = block(state) else {
        return 0;
    };
    unsafe {
        hirari_track_prepare(
            track,
            state.sample_rate(),
            state.device_block_frames.load(Ordering::Relaxed),
        )
    }
}

/// Prepares every live track for a new device format. A freeze the new rate
/// cannot replay is dropped and retired, taking the layout revision with it, the
/// track's blocks and DSP retune, and a work block that reached the new length
/// re-offers its taps to the sidechain graph at this generation.
///
/// Returns 0 once the graph is prepared, or the first allocation status a block
/// growth could not satisfy — 2 an impossible size, 3 an exhausted allocation —
/// which stops the walk so the host can report a failed preparation.
///
/// # Safety
/// `state` must be a pointer from [`hirari_engine_block_create`] and the caller
/// must hold the engine's tracks lock, so the table is one graph for the walk.
#[no_mangle]
pub unsafe extern "C" fn hirari_engine_block_prepare_tracks(state: *mut c_void) -> u8 {
    let Some(state) = block(state) else {
        return 0;
    };
    let sample_rate = state.sample_rate();
    let block_frames = state.device_block_frames.load(Ordering::Relaxed);
    let rate = sample_rate as u32;
    let generation = state.generation.load(Ordering::Acquire);
    let count = unsafe { hirari_engine_track_count(state.track_table) };
    let pointers = unsafe { hirari_engine_track_ptrs(state.track_table) };
    for &track in unsafe { slice::from_raw_parts(pointers, count) } {
        if track.is_null() {
            continue;
        }
        let Some(runtime) = state.runtime(track) else {
            continue;
        };
        if runtime.invalidate_stale_freeze(rate) {
            unsafe { hirari_track_end_edit(track) };
        }
        let status = runtime.prepare(track, sample_rate, block_frames);
        if status != 0 {
            return status;
        }
        let work = runtime.work_storage();
        if unsafe { hirari_audio_buffer_storage_samples(work) } < block_frames {
            continue;
        }
        let left = unsafe { hirari_audio_buffer_storage_read_pointer(work, 0, 0) };
        let right = if unsafe { hirari_audio_buffer_storage_channels(work) } > 1 {
            unsafe { hirari_audio_buffer_storage_read_pointer(work, 1, 0) }
        } else {
            left
        };
        unsafe {
            hirari_sidechain_engine_refresh_source(
                state.sidechain,
                runtime.track_id(),
                left,
                right,
                block_frames,
                rate,
                generation,
            )
        };
    }
    0
}

/// Closes callback admission while the control thread replaces the buffers a
/// callback traverses.
///
/// # Safety
/// `state` must be null or a pointer from [`hirari_engine_block_create`].
#[path = "../engine_block_ffi_state.rs"]
mod block_ffi_state;
pub use block_ffi_state::*;
