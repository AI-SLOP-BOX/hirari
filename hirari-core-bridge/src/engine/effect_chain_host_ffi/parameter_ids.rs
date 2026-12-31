use super::*;

pub(crate) fn parameter_ids(chain: *const c_void, index: u32) -> Vec<u32> {
    let Some(host) = (unsafe { host(chain.cast_mut()) }) else {
        return Vec::new();
    };
    entry_node(host, index)
        .map(|node| node.parameter_ids())
        .unwrap_or_default()
}

pub(crate) fn parameter_controls(
    chain: *const c_void,
    index: u32,
) -> Vec<crate::plugin_parameters::PluginParameterControl> {
    let Some(host) = (unsafe { host(chain.cast_mut()) }) else {
        return Vec::new();
    };
    let entry = inner_ref(host)
        .entries
        .get(index as usize)
        .map(|entry| (Arc::clone(&entry.node), entry.kind));
    entry.map_or_else(Vec::new, |(node, kind)| node.parameter_controls(kind))
}

pub(crate) fn sandbox_parameter_name(
    chain: *const c_void,
    index: u32,
    parameter_id: u32,
) -> String {
    let Some(host) = (unsafe { host(chain.cast_mut()) }) else {
        return String::new();
    };
    entry_node(host, index)
        .map(|node| node.parameter_name(parameter_id))
        .unwrap_or_default()
}

/// Applies sample-accurate plugin automation inside one reader generation.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_parameter_automation(
    state: *mut c_void,
    events: *const TimedParameterEvent,
    event_count: usize,
) {
    let Some(host) = (unsafe { host(state) }) else {
        return;
    };
    if events.is_null() || event_count == 0 {
        return;
    }
    if !unsafe { effect_chain::hirari_effect_chain_runtime_enter_audio(host.runtime) } {
        return;
    }
    // The published snapshot is the same node list the traversal walks, so
    // automation lands on the processors this block actually hears. Addressed
    // through it, the realtime path allocates nothing.
    let snapshot = unsafe { effect_chain::audio_snapshot(host.runtime) };
    if !snapshot.is_null() {
        let events = unsafe { std::slice::from_raw_parts(events, event_count) };
        for event in events {
            if !event.normalized_value.is_finite() {
                continue;
            }
            let Some(node) = (unsafe { &*snapshot })
                .nodes
                .get(event.processor_index as usize)
                .and_then(|entry| unsafe { entry.node.cast::<ChainNode>().as_ref() })
            else {
                continue;
            };
            node.set_parameter_at_sample(
                event.parameter_id,
                event.normalized_value,
                event.sample_offset,
            );
        }
    }
    unsafe { effect_chain::hirari_effect_chain_runtime_leave_audio(host.runtime) };
}

unsafe fn read_state(host: &EffectChainHost, index: u32, gui: bool) -> Option<Vec<u8>> {
    let node = entry_node(host, index)?;
    Some(if gui { node.gui_state() } else { node.state() })
}

unsafe fn restore_state(
    host: &EffectChainHost,
    index: u32,
    data: *const u8,
    length: usize,
    gui: bool,
) -> bool {
    if length != 0 && data.is_null() {
        return false;
    }
    let Some(node) = entry_node(host, index) else {
        return false;
    };
    let bytes = if length == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data, length) }
    };
    // A project load restores while the audio thread reads the same nodes.
    let latency_before = node.latency_samples();
    unsafe { begin_mutation(host) };
    let restored = if gui {
        node.restore_gui_state(bytes)
    } else {
        node.restore_state(bytes)
    };
    if restored && node.latency_samples() != latency_before {
        let guard = inner_ref(host);
        unsafe { publish(host, &guard) };
    }
    unsafe { end_mutation(host) };
    restored
}

/// Hands a state buffer to a C++ caller. The allocation must have exact
/// capacity so `hirari_effect_chain_buffer_free` can rebuild a boxed slice from
/// the pointer and length alone.
fn leak_bytes(bytes: Vec<u8>, out_len: *mut usize) -> *mut u8 {
    let mut boxed = bytes.into_boxed_slice();
    let len = boxed.len();
    if !out_len.is_null() {
        unsafe { out_len.write(len) };
    }
    if len == 0 {
        return std::ptr::null_mut();
    }
    let pointer = boxed.as_mut_ptr();
    std::mem::forget(boxed);
    pointer
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_processor_state(
    state: *mut c_void,
    index: u32,
    out_len: *mut usize,
) -> *mut u8 {
    let Some(host) = (unsafe { host(state) }) else {
        return std::ptr::null_mut();
    };
    match unsafe { read_state(host, index, false) } {
        Some(bytes) => leak_bytes(bytes, out_len),
        None => {
            if !out_len.is_null() {
                unsafe { out_len.write(0) };
            }
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_processor_gui_state(
    state: *mut c_void,
    index: u32,
    out_len: *mut usize,
) -> *mut u8 {
    let Some(host) = (unsafe { host(state) }) else {
        return std::ptr::null_mut();
    };
    match unsafe { read_state(host, index, true) } {
        Some(bytes) => leak_bytes(bytes, out_len),
        None => {
            if !out_len.is_null() {
                unsafe { out_len.write(0) };
            }
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_processor_state_restore(
    state: *mut c_void,
    index: u32,
    data: *const u8,
    length: usize,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    unsafe { restore_state(host, index, data, length, false) }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_processor_gui_state_restore(
    state: *mut c_void,
    index: u32,
    data: *const u8,
    length: usize,
) -> bool {
    if length > 1024 * 1024 {
        return false;
    }
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    unsafe { restore_state(host, index, data, length, true) }
}

/// Releases a buffer returned by the state accessors above.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_buffer_free(pointer: *mut u8, length: usize) {
    if pointer.is_null() || length == 0 {
        return;
    }
    drop(unsafe { Box::<[u8]>::from_raw(std::slice::from_raw_parts_mut(pointer, length)) });
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_total_latency_samples(state: *const c_void) -> u32 {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return 0;
    };
    unsafe { effect_chain::hirari_effect_chain_runtime_total_latency_samples(host.runtime) }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_metric(state: *const c_void, metric: u32) -> u64 {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return 0;
    };
    let guard = inner_ref(host);
    node_metric(&guard, metric)
}

/// Non-blocking diagnostic read for `noexcept` pollers. Returns false while a
/// control-thread mutation holds the chain so callers keep their last sample.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_metric_try(
    state: *const c_void,
    metric: u32,
    out_value: *mut u64,
) -> bool {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return false;
    };
    let Ok(guard) = host.inner.try_lock() else {
        return false;
    };
    let value = node_metric(&guard, metric);
    if !out_value.is_null() {
        unsafe { out_value.write(value) };
    }
    true
}

/// The polled non-finite sample count. A contended read keeps the last
/// measurement, so a UI poll never waits behind a control-thread edit.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_non_finite_samples(state: *const c_void) -> u64 {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return 0;
    };
    let Ok(guard) = host.inner.try_lock() else {
        return host.last_non_finite.load(Ordering::Relaxed);
    };
    let value = node_metric(&guard, 1);
    host.last_non_finite.store(value, Ordering::Relaxed);
    value
}

/// Folds node diagnostics and effect tails over the current chain order. Metric
/// 2 is the serial tail plus the longest parallel branch; the rest sum.
fn node_metric(inner: &HostInner, metric: u32) -> u64 {
    let mut total = 0_u64;
    let mut serial_tail = 0_u64;
    let mut parallel_tail = 0_u32;
    for entry in &inner.entries {
        let value = entry.node.metric(metric);
        match metric {
            0 | 1 => total = total.wrapping_add(value),
            2 if !entry.bypassed => {
                let tail = value as u32;
                if entry.parallel {
                    parallel_tail = parallel_tail.max(tail);
                } else {
                    serial_tail = serial_tail
                        .saturating_add(u64::from(tail))
                        .min(u64::from(u32::MAX));
                }
            }
            2 => {}
            _ => return 0,
        }
    }
    if metric == 2 {
        serial_tail
            .saturating_add(u64::from(parallel_tail))
            .min(u64::from(u32::MAX))
    } else {
        total
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_reclaim(state: *mut c_void) {
    let Some(host) = (unsafe { host(state) }) else {
        return;
    };
    // `reclaim_retired_locked` performs the reader-drain gate (and the
    // runtime snapshot reclaim) while the guard is held and transfers
    // ownership of the retired arcs out of `inner.retired` via
    // `mem::take`, so no other caller can observe or reclaim them.
    // Dropping that vec must wait until the guard is released: dropping
    // the last `Arc<ChainNode>` may run `SandboxNode` teardown
    // (`host.stop()`, a bounded wait), which must not run under the
    // chain lock. This does not weaken the drain guarantee — retired
    // nodes are absent from the published snapshot, so readers entering
    // after the guard drops never touch them, and readers active at
    // the gate kept the vec intact.
    let retired = {
        let mut guard = inner_ref(host);
        unsafe { reclaim_retired_locked(host, &mut guard) }
    };
    drop(retired);
}

struct RealtimeContext {
    main: BlockAudio,
    parallel: BlockAudio,
    snapshot: *const RuntimeSnapshot,
    midi: *mut c_void,
    bpm: f64,
    sidechain_gate: *mut c_void,
    sidechain_track: u32,
}

unsafe extern "C" fn realtime_node_info(
    user_data: *mut c_void,
    index: u32,
    bypassed: *mut bool,
    parallel: *mut bool,
) -> bool {
    let Some(context) = (unsafe { user_data.cast::<RealtimeContext>().as_ref() }) else {
        return false;
    };
    if context.snapshot.is_null() {
        return false;
    }
    let Some(node) = (unsafe { &*context.snapshot }).nodes.get(index as usize) else {
        return false;
    };
    unsafe {
        bypassed.write(node.bypassed);
        parallel.write(node.parallel);
    }
    true
}

unsafe extern "C" fn realtime_process_node(
    user_data: *mut c_void,
    index: u32,
    parallel: bool,
    mix: *mut f32,
) -> bool {
    let Some(context) = (unsafe { user_data.cast::<RealtimeContext>().as_ref() }) else {
        return false;
    };
    if context.snapshot.is_null() {
        return false;
    }
    let Some(node) = (unsafe { &*context.snapshot }).nodes.get(index as usize) else {
        return false;
    };
    let Some(chain) = (unsafe { node.node.cast::<ChainNode>().as_ref() }) else {
        return false;
    };
    unsafe { mix.write(chain.mix()) };
    chain.set_sidechain_context(context.sidechain_gate, context.sidechain_track, index);
    chain.process(
        if parallel {
            &context.parallel
        } else {
            &context.main
        },
        context.bpm,
        context.midi,
    )
}

/// Runs the published node list over one buffer. `frames` and the channel table
/// come from the caller's own storage, exactly as the C++ callback did.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_process(
    state: *mut c_void,
    audio_storage: *mut c_void,
    midi_state: *mut c_void,
    bpm: f64,
    sidechain_gate: *mut c_void,
    sidechain_track: u32,
) {
    let Some(host) = (unsafe { host(state) }) else {
        return;
    };
    let channels =
        unsafe { hirari_audio_buffer_storage_channel_pointers(audio_storage as *const _) };
    let channel_count = unsafe { hirari_audio_buffer_storage_channels(audio_storage as *const _) };
    let frames = unsafe { hirari_audio_buffer_storage_samples(audio_storage as *const _) };
    let main = BlockAudio::new(channels, channel_count, frames);
    if !unsafe { effect_chain::hirari_effect_chain_runtime_enter_audio(host.runtime) } {
        main.clear();
        return;
    }
    let parallel = BlockAudio::new(
        unsafe { hirari_audio_buffer_storage_channel_pointers(host.parallel_storage as *const _) },
        PARALLEL_CHANNELS,
        PARALLEL_FRAMES,
    );
    let context = RealtimeContext {
        main,
        parallel,
        snapshot: unsafe { effect_chain::audio_snapshot(host.runtime) },
        midi: midi_state,
        bpm,
        sidechain_gate,
        sidechain_track,
    };
    let node_count = if context.snapshot.is_null() {
        0
    } else {
        unsafe { (&*context.snapshot).nodes.len() as u32 }
    };
    unsafe {
        effect_chain::hirari_effect_chain_process_block(
            (&context as *const RealtimeContext).cast_mut().cast(),
            node_count,
            channels,
            channel_count,
            parallel.pointer_array(),
            parallel.channels(),
            parallel.samples(),
            frames,
            Some(realtime_node_info),
            Some(realtime_process_node),
        );
        effect_chain::hirari_effect_chain_runtime_leave_audio(host.runtime);
    }
}

/// Chain-owned sandbox slot list. Slot `i` addresses the chain index recorded
/// when the worker was added, so removal and reordering carry it along.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_slot_count(state: *const c_void) -> usize {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return 0;
    };
    let guard = inner_ref(host);
    unsafe { hirari_sandbox_slots_len(guard.slots as *const _) }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_slot_index(
    state: *const c_void,
    slot: usize,
) -> u32 {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return u32::MAX;
    };
    let guard = inner_ref(host);
    unsafe { hirari_sandbox_slots_index(guard.slots as *const _, slot) }
}

/// Copies one slot's plugin path. Returns its length whether or not it fitted,
/// so a caller can size a buffer with a null `out` probe.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_slot_path(
    state: *const c_void,
    slot: usize,
    out: *mut u8,
    capacity: usize,
) -> usize {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return 0;
    };
    let guard = inner_ref(host);
    let length = unsafe { hirari_sandbox_slots_path_size(guard.slots as *const _, slot) };
    if out.is_null() || length > capacity {
        return length;
    }
    unsafe { hirari_sandbox_slots_path_copy(guard.slots as *const _, slot, out, capacity) }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_status(
    state: *const c_void,
    slot: usize,
    out: *mut SandboxStatusOut,
) -> bool {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return false;
    };
    if out.is_null() {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    let index = {
        let guard = inner_ref(host);
        unsafe { hirari_sandbox_slots_index(guard.slots as *const _, slot) }
    };
    unsafe {
        out.write(SandboxStatusOut {
            plugin_index: index,
            alive: u8::from(sandbox.is_alive()),
            can_retry: u8::from(sandbox.can_retry()),
            failure: sandbox.failure_code(),
            recovery_mode: u8::from(sandbox.recovery_failed()),
            dropped_output_midi: sandbox.take_dropped_output_midi(),
            mailbox_overruns: sandbox.take_mailbox_overruns(),
            input_midi_truncations: sandbox.take_input_midi_truncations(),
        });
    }
    true
}

/// Publishes one ARA audio window into one slot's worker mailbox.
/// `channels` is 1 or 2; plane pointers must cover `frames` samples
/// (right may be null for mono). Returns false without a live worker.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_publish_ara_window(
    state: *mut c_void,
    slot: usize,
    start_frame: u64,
    channels: u32,
    left: *const f32,
    right: *const f32,
    frames: u32,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    if channels == 0 || channels > 2 || left.is_null() || frames == 0 {
        return false;
    }
    if channels > 1 && right.is_null() {
        return false;
    }
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    let left_slice = unsafe { core::slice::from_raw_parts(left, frames as usize) };
    let right_slice: &[f32] = if channels > 1 {
        unsafe { core::slice::from_raw_parts(right, frames as usize) }
    } else {
        left_slice
    };
    sandbox.publish_ara_audio_window(start_frame, channels, left_slice, right_slice)
}

/// Records the live-session request for one slot's worker mailbox.
/// The worker binds at load, so this takes effect on next restart.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_set_ara_session(
    state: *mut c_void,
    slot: usize,
    enabled: u8,
    sample_count: u64,
    sample_rate: f64,
    channels: u32,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    sandbox.set_ara_session(enabled != 0, sample_count, sample_rate, channels)
}

/// C mirror of one harvested ARA note segment (mailbox staging layout).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AraNoteSegmentOut {
    pub start_sample: u64,
    pub end_sample: u64,
    pub pitch: f32,
    pub gain_db: f32,
    pub formant: f32,
    pub reserved: u32,
}

/// Whether one slot's worker bound its live ARA session at load
/// (batch 466).
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_ara_session_active(
    state: *mut c_void,
    slot: usize,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    sandbox.ara_session_active()
}

/// Whether one slot's worker currently has a harvest request armed
/// in its mailbox (batch 454): lets pollers avoid re-arming an
/// in-flight harvest (which starves the async analysis).
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_ara_harvest_requested(
    state: *mut c_void,
    slot: usize,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    sandbox.ara_harvest_requested()
}

/// Asks one slot's worker to harvest analyzed note segments into its
/// mailbox staging snapshot on the next process block.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_request_ara_harvest(
    state: *mut c_void,
    slot: usize,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    sandbox.request_ara_harvest()
}

/// Copies the latest harvested note-segment snapshot for one slot.
/// Returns the number of segments written (0 when none harvested).
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_copy_ara_note_segments(
    state: *mut c_void,
    slot: usize,
    out: *mut AraNoteSegmentOut,
    capacity: u32,
) -> u32 {
    let Some(host) = (unsafe { host(state) }) else {
        return 0;
    };
    if out.is_null() || capacity == 0 {
        return 0;
    }
    let Some(node) = sandbox_slot(host, slot) else {
        return 0;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return 0;
    };
    let want = (capacity as usize).min(64);
    let mut staging = vec![Default::default(); want];
    let copied = sandbox.copy_ara_note_segments(&mut staging);
    for (index, segment) in staging[..copied as usize].iter().enumerate() {
        unsafe {
            out.add(index).write(AraNoteSegmentOut {
                start_sample: segment.start_sample,
                end_sample: segment.end_sample,
                pitch: segment.pitch,
                gain_db: segment.gain_db,
                formant: segment.formant,
                reserved: segment.reserved,
            });
        }
    }
    copied
}

/// Caches a persisted ARA archive on one slot for restore at the
/// next worker start. `id` may be null (treated as empty).
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_sandbox_set_ara_archive(
    state: *mut c_void,
    slot: usize,
    id: *const c_char,
    bytes: *const u8,
    len: u32,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    if len > 0 && bytes.is_null() {
        return false;
    }
    let Some(node) = sandbox_slot(host, slot) else {
        return false;
    };
    let Some(sandbox) = node.sandbox_node() else {
        return false;
    };
    let id_str = if id.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned()
    };
    let slice: &[u8] = if len == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(bytes, len as usize) }
    };
    sandbox.set_ara_archive(&id_str, slice)
}
