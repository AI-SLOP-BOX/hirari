

/// Stops the running device without unloading it; the negotiated buffers
/// stay allocated so a later start resumes on the same configuration.
pub fn stop(handle: Handle) {
    let Some(host) = (unsafe { handle.cast::<Host>().as_mut() }) else {
        return;
    };
    if !host.running.swap(false, Ordering::AcqRel) {
        return;
    }
    if !host.asio.is_null() && !host.buffers.is_empty() {
        let stop: unsafe extern "system" fn(Handle) -> i32 = unsafe { slot(host.asio, 8) };
        let _ = unsafe { stop(host.asio) };
    }
    host.refresh_current();
}

pub fn is_running(handle: Handle) -> bool {
    unsafe { handle.cast::<Host>().as_ref() }
        .is_some_and(|host| host.running.load(Ordering::Acquire))
}

pub fn sample_rate(handle: Handle) -> f64 {
    unsafe { handle.cast::<Host>().as_ref() }.map_or(FALLBACK_SAMPLE_RATE, |host| host.sample_rate)
}

pub fn buffer_size(handle: Handle) -> u32 {
    unsafe { handle.cast::<Host>().as_ref() }.map_or(FALLBACK_BUFFER_SIZE, |host| host.buffer_size)
}

pub fn status(handle: Handle) -> *const c_char {
    let Some(host) = (unsafe { handle.cast::<Host>().as_ref() }) else {
        return STATUS_UNAVAILABLE.as_ptr().cast::<c_char>();
    };
    if host.running.load(Ordering::Acquire) {
        STATUS_RUNNING.as_ptr().cast::<c_char>()
    } else if host.last_error.load(Ordering::Relaxed) != 0 {
        STATUS_START_FAILED.as_ptr().cast::<c_char>()
    } else if host.asio.is_null() {
        STATUS_UNAVAILABLE.as_ptr().cast::<c_char>()
    } else {
        STATUS_STOPPED.as_ptr().cast::<c_char>()
    }
}

pub fn last_error_code(handle: Handle) -> i32 {
    unsafe { handle.cast::<Host>().as_ref() }
        .map_or(0, |host| host.last_error.load(Ordering::Relaxed) as i32)
}

/// Retries a stopped or failed host with the device it last opened, or the
/// first registered driver when nothing was ever opened.
pub fn try_reconnect(handle: Handle) {
    let Some(host) = (unsafe { handle.cast::<Host>().as_mut() }) else {
        return;
    };
    if host.running.load(Ordering::Acquire) {
        return;
    }
    if host.asio.is_null() {
        let selected = if host.selected == usize::MAX {
            0
        } else {
            host.selected
        };
        let _ = host.open_driver(selected, host.sample_rate, host.buffer_size);
    }
    let _ = host.start();
}

pub fn reconfigure(handle: Handle, sample_rate: f64, buffer_size: u32) -> bool {
    let Some(host) = (unsafe { handle.cast::<Host>().as_mut() }) else {
        return false;
    };
    if host.selected == usize::MAX {
        return false;
    }
    let driver = host.selected;
    if !host.open_driver(driver, sample_rate, buffer_size) {
        return false;
    }
    host.start()
}

pub fn select_device(handle: Handle, device: u32, sample_rate: f64, buffer_size: u32) -> bool {
    let Some(host) = (unsafe { handle.cast::<Host>().as_mut() }) else {
        return false;
    };
    if !host.open_driver(device as usize, sample_rate, buffer_size) {
        return false;
    }
    host.start()
}

/// Reconfigures a live host and prepares the engine graph for the negotiated
/// format as one stop-the-world transition: the driver is stopped and its
/// buffers rebuilt, the graph is prepared while no callback can run, and the
/// driver is restarted only once preparation succeeded. A failure leaves the
/// driver closed rather than running with a graph prepared for another format.
pub(crate) fn configure_processing(
    handle: usize,
    sample_rate: f64,
    buffer_size: u32,
    prepare: impl FnOnce() -> bool,
) -> bool {
    let Some(host) = (unsafe { (handle as Handle).cast::<Host>().as_mut() }) else {
        return false;
    };
    if !host.running.load(Ordering::Acquire) || host.selected == usize::MAX {
        return false;
    }
    let driver = host.selected;
    if !host.open_driver(driver, sample_rate, buffer_size) {
        return false;
    }
    if !prepare() || !host.start() {
        host.close_driver();
        return false;
    }
    true
}

pub fn dispatch_process(_host: Handle, _left: *mut f32, _right: *mut f32, _frames: u32) -> bool {
    false
}

pub fn poll_input(handle: Handle) -> InputBlock {
    let Some(host) = (unsafe { handle.cast::<Host>().as_ref() }) else {
        return InputBlock::default();
    };
    let channels = host.input_channels as usize;
    if channels == 0 || channels > MAX_INPUT_CHANNELS {
        return InputBlock::default();
    }
    static POLL_SCRATCH: std::sync::Mutex<Vec<f32>> = std::sync::Mutex::new(Vec::new());
    let mut scratch = POLL_SCRATCH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stride = INPUT_QUEUE_FRAMES as usize;
    if scratch.len() < channels * stride {
        scratch.resize(channels * stride, 0.0);
    }
    let base = scratch.as_mut_ptr();
    let mut planes = [ptr::null_mut::<f32>(); MAX_INPUT_CHANNELS];
    for (channel, plane) in planes.iter_mut().take(channels).enumerate() {
        *plane = base.wrapping_add(channel * stride);
    }
    let mut channel_count = 0u32;
    let mut frame_count = 0u32;
    let mut dropped = 0u64;
    let polled = unsafe {
        host.input_queue.poll(
            planes.as_ptr(),
            channels as u32,
            INPUT_QUEUE_FRAMES,
            &mut channel_count,
            &mut frame_count,
            &mut dropped,
        )
    };
    if dropped > 0 {
        host.dropped_input.fetch_add(dropped, Ordering::Relaxed);
    }
    if !polled {
        return InputBlock {
            dropped_blocks: dropped,
            ..InputBlock::default()
        };
    }
    InputBlock {
        interleaved: crate::runtime_views::interleave_planar_audio_input(
            &scratch,
            channel_count,
            frame_count,
            INPUT_QUEUE_FRAMES,
        ),
        channel_count,
        dropped_blocks: dropped,
    }
}

pub fn discard_pending_input(handle: Handle) {
    if let Some(host) = unsafe { handle.cast::<Host>().as_ref() } {
        host.input_queue.discard_pending();
    }
}

pub(crate) fn view_status(handle: usize) -> String {
    unsafe { CStr::from_ptr(status(handle as Handle)) }
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn view_is_running(handle: usize) -> bool {
    is_running(handle as Handle)
}

pub(crate) fn view_error_code(handle: usize) -> i32 {
    last_error_code(handle as Handle)
}

pub(crate) fn view_output_peak(handle: usize) -> f32 {
    unsafe { (handle as Handle).cast::<Host>().as_ref() }.map_or(0.0, |host| {
        f32::from_bits(host.output_peak.load(Ordering::Relaxed))
    })
}

pub(crate) fn view_callback_count(handle: usize) -> u64 {
    unsafe { (handle as Handle).cast::<Host>().as_ref() }
        .map_or(0, |host| host.callbacks.load(Ordering::Relaxed))
}

pub(crate) fn view_input_channel_count(handle: usize) -> u32 {
    unsafe { (handle as Handle).cast::<Host>().as_ref() }
        .filter(|host| host.running.load(Ordering::Acquire))
        .map_or(0, |host| host.input_channels)
}

pub(crate) fn view_output_channel_count(handle: usize) -> u32 {
    unsafe { (handle as Handle).cast::<Host>().as_ref() }
        .filter(|host| host.running.load(Ordering::Acquire))
        .map_or(0, |host| host.output_channels)
}

pub(crate) fn view_dropped_input_blocks(handle: usize) -> u64 {
    unsafe { (handle as Handle).cast::<Host>().as_ref() }
        .map_or(0, |host| host.dropped_input.load(Ordering::Relaxed))
}

pub(crate) fn view_io_latency_secs(handle: usize) -> f64 {
    unsafe { (handle as Handle).cast::<Host>().as_ref() }.map_or(0.0, |host| {
        if !host.running.load(Ordering::Acquire) || host.sample_rate <= 0.0 {
            return 0.0;
        }
        let latency = u64::from(host.input_latency.load(Ordering::Relaxed))
            + u64::from(host.output_latency.load(Ordering::Relaxed));
        latency as f64 / host.sample_rate
    })
}

pub(crate) fn view_list_devices_json(handle: usize) -> String {
    let Some(host) = (unsafe { (handle as Handle).cast::<Host>().as_ref() }) else {
        return "[]".to_owned();
    };
    let devices: Vec<serde_json::Value> = enumerate_drivers()
        .iter()
        .enumerate()
        .map(|(index, driver)| {
            let selected = !host.asio.is_null() && host.selected == index;
            let input_channels = if selected { host.input_channels } else { 0 };
            let input_channel_names: Vec<String> = (0..input_channels)
                .map(|channel| format!("Input {}", channel + 1))
                .collect();
            serde_json::json!({
                "id": index as u64,
                "name": driver.name,
                "uid": format!("asio:{}", clsid_string(&driver.clsid)),
                "input_channel_names": input_channel_names,
                "input_channels": input_channels,
                "output_channels": if selected { host.output_channels } else { 0 },
            })
        })
        .collect();
    serde_json::Value::Array(devices).to_string()
}

pub(crate) fn view_selected_device_uid(handle: usize) -> String {
    let Some(host) = (unsafe { (handle as Handle).cast::<Host>().as_ref() }) else {
        return String::new();
    };
    if host.asio.is_null() || host.selected == usize::MAX {
        return String::new();
    }
    enumerate_drivers()
        .get(host.selected)
        .map(|driver| format!("asio:{}", clsid_string(&driver.clsid)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    struct MockProbe {
        blocks: AtomicU64,
        input_matches: AtomicU64,
        output_written: AtomicU64,
    }

    /// The engine-shaped process callback the mock ASIO driver drives: it
    /// checks the driver's injected input level and writes a constant output.
    #[cfg(target_os = "windows")]
    unsafe extern "C" fn mock_process(
        inputs: *const *const f32,
        input_channels: u32,
        outputs: *const *mut f32,
        output_channels: u32,
        frames: u32,
        context: *mut c_void,
    ) {
        let Some(probe) = (unsafe { (context as *const MockProbe).as_ref() }) else {
            return;
        };
        probe.blocks.fetch_add(1, Ordering::Relaxed);
        if input_channels < 2
            || output_channels < 2
            || inputs.is_null()
            || outputs.is_null()
            || frames == 0
        {
            return;
        }
        let left_in = unsafe { *inputs };
        let right_in = unsafe { *inputs.add(1) };
        let left_out = unsafe { *outputs };
        let right_out = unsafe { *outputs.add(1) };
        if left_in.is_null() || right_in.is_null() || left_out.is_null() || right_out.is_null() {
            return;
        }
        let mut matched = true;
        for frame in 0..frames as usize {
            let left = unsafe { *left_in.add(frame) };
            let right = unsafe { *right_in.add(frame) };
            if (left - 0.25).abs() > 1.0e-6 || (right + 0.5).abs() > 1.0e-6 {
                matched = false;
            }
        }
        if matched {
            probe.input_matches.fetch_add(1, Ordering::Relaxed);
        }
        for frame in 0..frames as usize {
            unsafe {
                *left_out.add(frame) = 0.75;
                *right_out.add(frame) = -0.25;
            }
        }
        probe.output_written.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn mock_asio_driver_streams_audio_through_the_host_when_registered() {
        let Some(index) = enumerate_drivers()
            .iter()
            .position(|driver| driver.name == "Hirari Mock ASIO")
        else {
            eprintln!("HIRARI_MOCK_ASIO_SKIPPED: no mock driver registered");
            return;
        };
        let mut probe = MockProbe {
            blocks: AtomicU64::new(0),
            input_matches: AtomicU64::new(0),
            output_written: AtomicU64::new(0),
        };
        let context = (&mut probe as *mut MockProbe).cast::<c_void>();
        let host = create(Some(mock_process), context);
        assert!(!host.is_null());
        assert!(!is_running(host));
        assert_eq!(view_status(host as usize), "unavailable");
        let selected = select_device(host, index as u32, 48_000.0, 512);
        assert!(
            selected,
            "select_device failed error={} status={}",
            last_error_code(host),
            view_status(host as usize)
        );
        assert!(is_running(host));
        assert_eq!(view_status(host as usize), "running");
        assert_eq!(sample_rate(host), 48_000.0);
        assert_eq!(buffer_size(host), 512);
        assert_eq!(view_input_channel_count(host as usize), 2);
        assert_eq!(view_output_channel_count(host as usize), 2);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut capture = None;
        while std::time::Instant::now() < deadline {
            let block = poll_input(host);
            if !block.interleaved.is_empty() {
                capture = Some(block);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let block = capture.expect("the mock driver delivered an input block");
        assert_eq!(block.channel_count, 2);
        assert!(block.interleaved.len() >= 2);
        assert!((block.interleaved[0] - 0.25).abs() < 1.0e-6);
        assert!((block.interleaved[1] + 0.5).abs() < 1.0e-6);

        while probe.output_written.load(Ordering::Relaxed) == 0
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(probe.blocks.load(Ordering::Relaxed) > 0);
        assert!(probe.input_matches.load(Ordering::Relaxed) > 0);
        assert!(probe.output_written.load(Ordering::Relaxed) > 0);
        assert!(view_callback_count(host as usize) > 0);
        assert!((view_output_peak(host as usize) - 0.75).abs() < 1.0e-5);
        assert!(view_io_latency_secs(host as usize) > 0.0);
        let devices = view_list_devices_json(host as usize);
        assert!(devices.contains("Hirari Mock ASIO"), "{devices}");
        assert!(view_selected_device_uid(host as usize).starts_with("asio:{"));
        eprintln!(
            "HIRARI_MOCK_ASIO_PASS: blocks={} callbacks={} devices={devices}",
            probe.blocks.load(Ordering::Relaxed),
            view_callback_count(host as usize)
        );

        // A live format transition reopens the mock at the new rate and size
        // and keeps streaming through the rebuilt buffers.
        assert!(configure_processing(host as usize, 44_100.0, 256, || true));
        assert!(is_running(host));
        assert_eq!(sample_rate(host), 44_100.0);
        assert_eq!(buffer_size(host), 256);
        let before = probe.blocks.load(Ordering::Relaxed);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while probe.blocks.load(Ordering::Relaxed) == before && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(probe.blocks.load(Ordering::Relaxed) > before);

        stop(host);
        assert!(!is_running(host));
        assert_eq!(view_status(host as usize), "stopped");
        discard_pending_input(host);
        assert!(poll_input(host).interleaved.is_empty());
        // SAFETY: the host is this test's own and is not used after this.
        unsafe { destroy(host) };
    }

    #[test]
    fn clsid_round_trips_through_the_catalog_string() {
        let parsed = parse_clsid("{12345678-9ABC-DEF0-1234-56789ABCDEF0}").expect("CLSID");
        assert_eq!(
            clsid_string(&parsed),
            "{12345678-9ABC-DEF0-1234-56789ABCDEF0}"
        );
        assert_eq!(parsed.data1, 0x1234_5678);
        assert_eq!(parsed.data2, 0x9ABC);
        assert_eq!(parsed.data3, 0xDEF0);
        assert_eq!(
            parsed.data4,
            [0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE, 0xF0]
        );
        assert!(parse_clsid("not-a-clsid").is_none());
        assert!(parse_clsid("{1234}").is_none());
    }

    #[test]
    fn asio_buffer_info_matches_the_windows_packed_layout() {
        // ASIOBool/long are 32-bit on Windows even on x64.
        assert_eq!(
            std::mem::size_of::<AsioBufferInfo>(),
            8 + 2 * std::mem::size_of::<Handle>()
        );
        assert_eq!(
            std::mem::size_of::<AsioCallbacks>(),
            4 * std::mem::size_of::<Handle>()
        );
        assert_eq!(std::mem::size_of::<Guid>(), 16);
    }

    #[test]
    fn wide_strings_stop_at_the_windows_terminator() {
        let units: Vec<u16> = "ASIO\0driver".encode_utf16().collect();
        assert_eq!(wide_string(&units), "ASIO");
        let value = wide("ASIOFireface");
        assert_eq!(value.last(), Some(&0));
    }
}
