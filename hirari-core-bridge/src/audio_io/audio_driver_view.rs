//! Platform-specific read view over the engine-owned audio driver.

/// The lifecycle state string the diagnostics envelope and health snapshot
/// publish. A zero handle is the absent host the C++ null guard named
/// "unavailable". Platforms without a device backend use the silent fallback.
pub(crate) fn status(handle: usize) -> String {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_status(handle).to_owned();
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_status(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_status(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        "silent-fallback".to_owned()
    }
}

/// Silent fallback means "nothing audible will ever come out of this device".
/// The unreadable host and a `start-failed` device both qualify, as they did in
/// the C++ forwarder this replaces.
pub(crate) fn is_silent_fallback(handle: usize) -> bool {
    #[cfg(target_os = "macos")]
    return matches!(
        crate::mac_audio_driver::view_status(handle),
        "unavailable" | "start-failed"
    );
    #[cfg(target_os = "linux")]
    return !crate::audio_driver_host::linux::view_is_running(handle);
    #[cfg(target_os = "windows")]
    return matches!(
        crate::audio_driver_host::win_asio::view_status(handle).as_str(),
        "unavailable" | "start-failed"
    );
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        true
    }
}

pub(crate) fn error_code(handle: usize) -> i32 {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_error_code(handle);
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_error_code(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_error_code(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        0
    }
}

pub(crate) fn output_peak(handle: usize) -> f32 {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_output_peak(handle);
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_output_peak(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_output_peak(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        0.0
    }
}

pub(crate) fn callback_count(handle: usize) -> u64 {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_callback_count(handle);
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_callback_count(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_callback_count(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        0
    }
}

pub(crate) fn io_latency_seconds(handle: usize) -> f64 {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_io_latency_secs(handle);
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_io_latency_secs(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_io_latency_secs(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        0.0
    }
}

pub(crate) fn input_channel_count(handle: usize) -> u32 {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_input_channel_count(handle);
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_input_channel_count(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_input_channel_count(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        0
    }
}

pub(crate) fn output_channel_count(handle: usize) -> u32 {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_output_channel_count(handle);
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_output_channel_count(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_output_channel_count(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        0
    }
}

pub(crate) fn dropped_input_blocks(handle: usize) -> u64 {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_dropped_input_blocks(handle);
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_dropped_input_blocks(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_dropped_input_blocks(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        0
    }
}

/// The physical device catalog. Absent hosts report the empty catalog, matching
/// the `!m_driver` branch the deleted forwarder carried.
pub(crate) fn list_devices_json(handle: usize) -> String {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_list_devices_json(handle);
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_list_devices_json(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_list_devices_json(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        "[]".to_owned()
    }
}

/// Stable endpoint UID for the device feeding the input callback; empty means no
/// physical endpoint.
pub(crate) fn selected_device_uid(handle: usize) -> String {
    #[cfg(target_os = "macos")]
    return crate::mac_audio_driver::view_selected_device_uid(handle);
    #[cfg(target_os = "linux")]
    return crate::audio_driver_host::linux::view_selected_device_uid(handle);
    #[cfg(target_os = "windows")]
    return crate::audio_driver_host::win_asio::view_selected_device_uid(handle);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        String::new()
    }
}
