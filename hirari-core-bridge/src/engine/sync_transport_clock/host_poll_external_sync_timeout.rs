

/// Host-global [`ExternalSyncFollower::poll_timeout`]: expires a
/// stale clock/timecode lock on the global follower. Returns true
/// when the timeout dropped a running follower (engine playing
/// should stop). Delegates to the follower method under the same
/// lock as the rest of the host seam.
pub fn host_poll_external_sync_timeout(now_us: u64) -> bool {
    host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .poll_timeout(now_us)
}

/// Monotonic microseconds on the since-boot epoch the MIDI hosts use
/// for feed timestamps (`CLOCK_MONOTONIC`), for timeout comparisons
/// against `host_poll_external_sync_timeout` callers.
pub fn host_monotonic_now_us() -> u64 {
    #[cfg(unix)]
    {
        let mut timespec = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timespec) } == 0
            && timespec.tv_sec >= 0
            && timespec.tv_nsec >= 0
        {
            return (timespec.tv_sec as u64)
                .saturating_mul(1_000_000)
                .saturating_add((timespec.tv_nsec as u64) / 1_000);
        }
    }
    #[cfg(not(unix))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(0)
    }
    #[cfg(unix)]
    {
        0
    }
}

pub fn reset_host_external_sync() {
    let mut follower = host_external_sync()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *follower = ExternalSyncFollower::default();
}

#[cfg(test)]
mod external_sync_feed_tests {
    include!("clock_follower.rs");
    include!("host_wrappers_disabled_report_no_position_and_no_timeout.rs");
}
