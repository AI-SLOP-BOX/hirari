//! Fail-closed inherited-descriptor policy for the isolated worker.

#[cfg(unix)]
use super::close;

#[cfg(unix)]
fn descriptor_close_ranges(preserved: &[i32]) -> Vec<(u32, u32)> {
    let mut boundaries = Vec::with_capacity(preserved.len() + 1);
    for &fd in preserved {
        if fd >= 3 {
            boundaries.push(fd as u32);
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut ranges = Vec::with_capacity(boundaries.len() + 1);
    let mut first = 3_u32;
    for boundary in boundaries {
        if first < boundary {
            ranges.push((first, boundary - 1));
        }
        first = boundary.saturating_add(1);
    }
    ranges.push((first, u32::MAX));
    ranges
}

#[cfg(target_os = "linux")]
fn close_descriptor_range(first: u32, last: u32) -> std::io::Result<()> {
    if first > last {
        return Ok(());
    }
    // `close_range` is atomic with respect to this single-threaded startup and
    // avoids probing a hostile inherited descriptor table one fd at a time.
    let result = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            first as libc::c_ulong,
            last as libc::c_ulong,
            0 as libc::c_ulong,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(all(not(target_os = "linux"), unix))]
fn close_descriptor_range(_first: u32, _last: u32) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(libc::ENOSYS))
}

#[cfg(unix)]
fn close_descriptors_by_enumeration(preserved: &[i32]) -> bool {
    let root = if cfg!(target_os = "linux") {
        "/proc/self/fd"
    } else {
        "/dev/fd"
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    // Finish directory traversal before closing descriptors: the directory
    // handle itself can be present in the listing on Unix implementations.
    // Every traversal and name-decoding failure is fatal; silently skipping an
    // entry could leave an inherited descriptor available to plugin code.
    let mut descriptors = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let Ok(name) = entry.file_name().into_string() else {
            return false;
        };
        let Ok(fd) = name.parse::<i32>() else {
            return false;
        };
        if fd >= 3 && !preserved.contains(&fd) {
            descriptors.push(fd);
        }
    }
    for fd in descriptors {
        let result = unsafe { close(fd) };
        if result != 0 {
            let error = std::io::Error::last_os_error().raw_os_error();
            if error != Some(libc::EBADF) {
                return false;
            }
        }
    }
    true
}

/// Close every inherited descriptor except stdio and the explicitly preserved
/// worker IPC channels. This runs before any plugin adapter is entered and is
/// intentionally fail-closed: an uninspectable descriptor table prevents load.
#[no_mangle]
pub(crate) unsafe extern "C" fn hirari_plugin_worker_close_unexpected_fds(
    preserved: *const i32,
    preserved_count: usize,
) -> bool {
    #[cfg(unix)]
    unsafe {
        if preserved_count > 8 || (preserved_count != 0 && preserved.is_null()) {
            return false;
        }
        let preserved = if preserved_count == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(preserved, preserved_count)
        };
        if preserved.iter().any(|fd| !(0..=1024).contains(fd)) {
            return false;
        }
        for (first, last) in descriptor_close_ranges(preserved) {
            match close_descriptor_range(first, last) {
                Ok(()) => {}
                Err(error)
                    if matches!(
                        error.raw_os_error(),
                        Some(libc::ENOSYS) | Some(libc::EINVAL)
                    ) =>
                {
                    return close_descriptors_by_enumeration(preserved);
                }
                Err(_) => return false,
            }
        }
        true
    }
    #[cfg(not(unix))]
    {
        let _ = (preserved, preserved_count);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn worker_descriptor_ranges_preserve_only_the_ipc_channels() {
        assert_eq!(
            descriptor_close_ranges(&[12, 10, 11, 10]),
            vec![(3, 9), (13, u32::MAX)]
        );
        assert_eq!(descriptor_close_ranges(&[1, 2]), vec![(3, u32::MAX)]);
        assert_eq!(descriptor_close_ranges(&[]), vec![(3, u32::MAX)]);
    }
}
