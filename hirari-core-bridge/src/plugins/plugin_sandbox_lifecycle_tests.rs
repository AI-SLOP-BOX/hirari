use super::*;

#[test]
fn shared_memory_is_mapped_and_marked_close_on_exec() {
    let host = SandboxHost::new(
        "unused.clap".to_owned(),
        44_100.0,
        64,
        2,
        "CLAP".to_owned(),
    );
    let mut control = lock_control(&host.control);
    assert!(host.create_shared_memory(&mut control));
    assert!(control.shared_fd >= 0);
    assert!(!control.mapped.is_null());
    let flags = unsafe { libc::fcntl(control.shared_fd, libc::F_GETFD) };
    assert!(flags >= 0);
    assert_ne!(flags & libc::FD_CLOEXEC, 0);

    let name = control.shared_name.clone();
    host.release_shared(&mut control);
    assert_eq!(control.shared_fd, -1);
    assert!(control.mapped.is_null());
    let name = CString::new(name).expect("shared-memory name must be valid");
    let fd = unsafe { libc::shm_open(name.as_ptr(), libc::O_RDWR, 0) };
    assert_eq!(fd, -1, "released shared-memory object must be unlinked");
    assert_eq!(
        std::io::Error::last_os_error().kind(),
        std::io::ErrorKind::NotFound
    );
}
