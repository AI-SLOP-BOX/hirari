

/// The send path behind `hirari_core_midi_send_message`: encode, resolve
/// the addressed destination against a fresh writable-port enumeration
/// (macOS `destination == 0` → `false`), then deliver immediately.
fn send_message_bytes(unique_id: u32, data: &[u8]) -> bool {
    if data.is_empty() || data.len() > MAX_PACKET_BYTES {
        return false;
    }
    let Some(encoded) = encode_seq_event(data) else {
        return false;
    };
    let Some(dest) = decode_destination(unique_id) else {
        return false;
    };
    let mut state = lock_output();
    let Some((api, handle, port)) = ensure_output_port(&mut state) else {
        return false;
    };
    if !(0..=0xff).contains(&port) {
        return false;
    }
    let my_client = unsafe { (api.client_id)(handle) };
    let ports = enumerate_ports(api, handle, my_client);
    if !ports.iter().any(|candidate| candidate.addr == dest && candidate.writable) {
        return false;
    }
    let mut event = build_seq_event(&encoded, port as u8, dest, data.as_ptr());
    (unsafe { (api.event_output_direct)(handle, &mut event) }) >= 0
}

fn process_event(event: *mut SeqEvent) -> bool {
    // Returns true when an announce event asks for a subscription rescan.
    if event.is_null() {
        return false;
    }
    let current = unsafe { &*event };
    if (EVENT_CLIENT_START..=EVENT_PORT_CHANGE).contains(&current.event_type) {
        return true;
    }
    let sysex_bytes: Vec<u8> = if current.event_type == EVENT_SYSEX {
        // `snd_seq_ev_ext_t` is packed: len (u32) at 0, ptr at offset 4.
        let len = u32::from_le_bytes(current.data[0..4].try_into().unwrap_or([0; 4])) as usize;
        let data_ptr =
            unsafe { (current.data.as_ptr().add(4) as *const usize).read_unaligned() as *const u8 };
        if data_ptr.is_null() || len == 0 || len > 4096 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(data_ptr, len) }.to_vec()
        }
    } else {
        Vec::new()
    };
    let sysex = (current.event_type == EVENT_SYSEX).then_some(sysex_bytes.as_slice());
    let source = encode_source(current.source.client, current.source.port);
    let host_time = monotonic_now_ns();
    for packet in decode_seq_event(current.event_type, current.flags, &current.data, sysex) {
        // External-sync tap (phase-1 wiring completed at landing): the
        // packet is still queued unchanged below, so note input is
        // unaffected; the follower ignores everything until configured.
        // Tagged with the encoded ALSA source address (the same
        // `source_unique_id` space the send side addresses), so a
        // MidiPort-configured follower only chases its configured port.
        crate::sync_transport::feed_external_sync_from_host_sourced(
            &packet,
            host_time / 1_000,
            Some(source as u32),
        );
        push_event(source, host_time, packet);
    }
    false
}

fn event_thread(owned: OwnedSeq, my_port: c_int, stop: Arc<AtomicBool>) {
    // `owned` owns the sequencer handle and closes it on drop, at thread
    // exit — the same teardown point as CoreMIDI's stop.
    let api = owned.api;
    let handle = owned.handle;
    let my_client = unsafe { (api.client_id)(handle) };
    if my_client < 0 || my_port < 0 {
        return;
    }
    let mut subscribed: HashSet<SeqAddr> = HashSet::new();
    scan_and_subscribe(api, handle, my_client, my_port, &mut subscribed);
    let mut descriptors: Vec<libc::pollfd> = Vec::new();
    while !stop.load(Ordering::Acquire) {
        let count = unsafe { (api.poll_descriptors_count)(handle, SEQ_POLLIN) };
        if count <= 0 {
            std::thread::sleep(std::time::Duration::from_millis(POLL_TIMEOUT_MS as u64));
            scan_and_subscribe(api, handle, my_client, my_port, &mut subscribed);
            continue;
        }
        descriptors.clear();
        descriptors.resize_with(count as usize, || libc::pollfd {
            fd: -1,
            events: 0,
            revents: 0,
        });
        let filled = unsafe {
            (api.poll_descriptors)(
                handle,
                descriptors.as_mut_ptr(),
                count as c_uint,
                SEQ_POLLIN,
            )
        };
        if filled <= 0 {
            std::thread::sleep(std::time::Duration::from_millis(POLL_TIMEOUT_MS as u64));
            scan_and_subscribe(api, handle, my_client, my_port, &mut subscribed);
            continue;
        }
        let ready = unsafe {
            libc::poll(
                descriptors.as_mut_ptr(),
                filled as libc::nfds_t,
                POLL_TIMEOUT_MS,
            )
        };
        let mut needs_scan = ready <= 0;
        if ready > 0 {
            for _ in 0..MAX_EVENTS_PER_WAKEUP {
                let mut event: *mut SeqEvent = ptr::null_mut();
                // `snd_seq_event_input` returns 1 when it hands back an
                // event, 0 when none is pending, and a negative errno on
                // failure — breaking on any nonzero code would discard
                // every event (live-verified against the builder's
                // sequencer while testing the send path below).
                if unsafe { (api.event_input)(handle, &mut event) } < 0 || event.is_null() {
                    break;
                }
                needs_scan |= process_event(event);
                unsafe { (api.free_event)(event) };
            }
        }
        if needs_scan {
            scan_and_subscribe(api, handle, my_client, my_port, &mut subscribed);
        }
    }
}

fn monotonic_ns(tv_sec: i64, tv_nsec: i64) -> u64 {
    if tv_sec < 0 || tv_nsec < 0 {
        return 0;
    }
    (tv_sec as u64).saturating_mul(1_000_000_000) + tv_nsec as u64
}

fn monotonic_now_ns() -> u64 {
    let mut timespec = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timespec) } != 0 {
        return 0;
    }
    monotonic_ns(timespec.tv_sec, timespec.tv_nsec)
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_list_devices_json() -> *mut c_char {
    let mut json = String::from("[");
    let Ok(api) = api() else {
        json.push(']');
        return into_c_string(json);
    };
    let Some(handle) = open_seq_client(api, SEQ_OPEN_INPUT) else {
        json.push(']');
        return into_c_string(json);
    };
    let my_client = unsafe { (api.client_id)(handle) };
    let ports = enumerate_ports(api, handle, my_client);
    unsafe { (api.close)(handle) };
    // One entry per direction endpoint, like the macOS source/destination
    // lists; a duplex ALSA port therefore appears twice.
    let mut first = true;
    let mut input_index = 0usize;
    let mut output_index = 0usize;
    for port in &ports {
        let name = if !port.name.is_empty() {
            port.name.clone()
        } else if !port.client_name.is_empty() {
            port.client_name.clone()
        } else {
            format!("{}:{}", port.addr.client, port.addr.port)
        };
        let unique_id = encode_source(port.addr.client, port.addr.port);
        let directions: [(&str, bool, &mut usize); 2] = [
            ("input", port.readable, &mut input_index),
            ("output", port.writable, &mut output_index),
        ];
        for (direction, present, index) in directions {
            if !present {
                continue;
            }
            if !first {
                json.push(',');
            }
            first = false;
            json.push_str(&format!(
                "{{\"id\":\"alsa:{unique_id}:{direction}\",\"name\":"
            ));
            append_json_string(&mut json, &name);
            json.push_str(&format!(
                ",\"direction\":\"{direction}\",\"index\":{index}}}"
            ));
            *index += 1;
        }
    }
    json.push(']');
    into_c_string(json)
}

/// # Safety
/// `data` must be valid for reads of `size` bytes, or null. Mirrors the
/// macOS host's signature and gates: null, empty, and over-256-byte
/// packets are rejected before the destination is even resolved.
#[no_mangle]
pub unsafe extern "C" fn hirari_core_midi_send_message(
    unique_id: u32,
    data: *const u8,
    size: usize,
) -> bool {
    if data.is_null() || size == 0 || size > MAX_PACKET_BYTES {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, size) };
    send_message_bytes(unique_id, bytes)
}

/// Retires the stored event thread when it has already finished (it
/// exited at once, e.g. `my_client < 0` in `event_thread`, or it
/// panicked), following the `poll_project_load` precedent of checking
/// `is_finished` before trusting the stored handle. Joining is safe
/// under the input lock here: a finished thread no longer touches the
/// state, so the join returns immediately instead of deadlocking on
/// `push_event`. Returns true when a finished thread was retired; a
/// still-running thread is left untouched.
fn retire_finished_input_thread(state: &mut MidiInputState) -> bool {
    let finished = state
        .thread
        .as_ref()
        .is_some_and(|thread| thread.is_finished());
    if !finished {
        return false;
    }
    if let Some(stop) = state.stop.take() {
        stop.store(true, Ordering::Release);
    }
    if let Some(thread) = state.thread.take() {
        let _ = thread.join();
    }
    true
}

/// The start state machine behind `hirari_core_midi_start_input`, with
/// the spawn step injected so tests can drive it without ALSA: retire a
/// finished thread, report success without respawning when one is still
/// running, otherwise spawn and store the new thread. The queue is
/// never cleared here (only `stop_input` clears it).
fn start_input_locked<F>(state: &mut MidiInputState, spawn: F) -> bool
where
    F: FnOnce() -> Option<(JoinHandle<()>, Arc<AtomicBool>)>,
{
    retire_finished_input_thread(state);
    if state.thread.is_some() {
        return true;
    }
    match spawn() {
        Some((thread, stop)) => {
            state.thread = Some(thread);
            state.stop = Some(stop);
            true
        }
        None => false,
    }
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_start_input() -> bool {
    let mut state = lock_input();
    start_input_locked(&mut state, || {
        let api = api().ok()?;
        let (handle, port) = open_seq(api)?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let owned = OwnedSeq { api, handle };
        std::thread::Builder::new()
            .name("hirari-alsa-midi".to_owned())
            .spawn(move || event_thread(owned, port, thread_stop))
            .ok()
            .map(|thread| (thread, stop))
    })
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_stop_input() {
    let (thread, stop) = {
        let mut state = lock_input();
        state.queue.clear();
        (state.thread.take(), state.stop.take())
    };
    if let Some(stop) = stop {
        stop.store(true, Ordering::Release);
    }
    if let Some(thread) = thread {
        let _ = thread.join();
    }
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_poll_input_json() -> *mut c_char {
    let mut state = lock_input();
    into_c_string(poll_json_from_queue(&mut state.queue))
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_host_time_now() -> u64 {
    monotonic_now_ns()
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_host_time_delta_samples(
    start: u64,
    event: u64,
    sample_rate: f64,
) -> u64 {
    if event <= start || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return 0;
    }
    // Host times are CLOCK_MONOTONIC nanoseconds on Linux (see the
    // module docs), so elapsed frames are a plain ns-to-samples scale.
    let frames = (event - start) as f64 * sample_rate / 1_000_000_000.0;
    if !frames.is_finite() || frames <= 0.0 || frames >= u64::MAX as f64 {
        return 0;
    }
    (frames + 0.5) as u64
}

#[no_mangle]
pub extern "C" fn hirari_core_midi_dropped_input_events() -> u64 {
    DROPPED_INPUT_EVENTS.load(Ordering::Relaxed)
}

/// # Safety
/// `value` must be null or a pointer returned by one of this module's string
/// getters, and must not be used again after this call.
#[no_mangle]
pub unsafe extern "C" fn hirari_core_midi_string_free(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

fn into_c_string(value: String) -> *mut c_char {
    match CString::new(value) {
        Ok(value) => value.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}
