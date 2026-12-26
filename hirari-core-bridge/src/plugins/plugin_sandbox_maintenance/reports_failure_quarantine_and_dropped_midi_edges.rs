

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static EVENTS: RefCell<Vec<(u32, u32, f32, String)>> = const { RefCell::new(Vec::new()) };
    }

    thread_local! {
        static SCRIPTS: RefCell<Vec<(u32, Vec<HirariPluginSandboxStatus>)>> =
            const { RefCell::new(Vec::new()) };
    }

    unsafe extern "C" fn statuses(
        _host: *mut c_void,
        context: *mut c_void,
        visitor: Option<StatusVisitorFn>,
    ) -> bool {
        let Some(visitor) = visitor else { return false };
        let next = SCRIPTS.with(|s| {
            let mut s = s.borrow_mut();
            if s.is_empty() {
                (0, Vec::new())
            } else {
                s.remove(0)
            }
        });
        for status in next.1 {
            if !unsafe { visitor(context, next.0, &status) } {
                break;
            }
        }
        true
    }

    unsafe extern "C" fn maintain(
        _host: *mut c_void,
        track_id: u32,
        _auto: bool,
        context: *mut c_void,
        visitor: Option<StatusVisitorFn>,
    ) -> u32 {
        let Some(visitor) = visitor else { return 0 };
        let next = SCRIPTS.with(|s| {
            let mut s = s.borrow_mut();
            if s.is_empty() {
                (0, Vec::new())
            } else {
                s.remove(0)
            }
        });
        for status in next.1 {
            if !unsafe { visitor(context, track_id, &status) } {
                break;
            }
        }
        0
    }

    unsafe extern "C" fn publish_event(
        _host: *mut c_void,
        event_type: u32,
        track_id: u32,
        value: f32,
        label: *const u8,
        length: usize,
    ) {
        let label = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(label, length) })
            .into_owned();
        EVENTS.with(|events| {
            events
                .borrow_mut()
                .push((event_type, track_id, value, label))
        });
    }

    /// The host table is process-wide and the engine installs its own copy,
    /// so these tests hand it back when they finish.
    struct HostOpsGuard(Option<HirariPluginSandboxHostOps>);

    impl Drop for HostOpsGuard {
        fn drop(&mut self) {
            match self.0.take() {
                Some(ops) => unsafe { hirari_plugin_sandbox_maintenance_host_install(&ops) },
                None => unsafe { hirari_plugin_sandbox_maintenance_host_install(ptr::null()) },
            }
        }
    }

    fn install() -> HostOpsGuard {
        let previous = HostOpsGuard(host_ops());
        let ops = HirariPluginSandboxHostOps {
            statuses: Some(statuses),
            maintain: Some(maintain),
            publish_event: Some(publish_event),
        };
        unsafe { hirari_plugin_sandbox_maintenance_host_install(&ops) };
        previous
    }

    fn status(alive: bool, failure: u8, dropped: u32) -> HirariPluginSandboxStatus {
        HirariPluginSandboxStatus {
            plugin_index: 3,
            alive,
            can_retry: true,
            failure,
            dropped_output_midi: dropped,
            ..Default::default()
        }
    }

    #[test]
    fn reports_failure_quarantine_and_dropped_midi_edges() {
        let _engine_guard = crate::tests::native_engine_test_guard();
        let _host_ops = install();
        EVENTS.with(|events| events.borrow_mut().clear());
        SCRIPTS.with(|s| {
            s.borrow_mut().clear();
            s.borrow_mut().push((7, vec![status(true, 0, 0)]));
            s.borrow_mut().push((7, vec![status(true, 0, 0)]));
            s.borrow_mut().push((7, vec![status(false, 2, 4)]));
            s.borrow_mut().push((7, vec![status(false, 2, 4)]));
        });
        let host = 0x1234usize as *mut c_void;
        unsafe {
            hirari_plugin_sandbox_maintenance_forget(host);
            assert_eq!(hirari_plugin_sandbox_maintain(host, false), 0);
            assert_eq!(hirari_plugin_sandbox_maintain(host, false), 0);
        }
        let events = EVENTS.with(|events| events.borrow().clone());
        assert_eq!(
            events.iter().map(|event| event.0).collect::<Vec<_>>(),
            vec![0x61, 0x60, 0x63, 0x62]
        );
        assert_eq!(events[1].3, "PLUGIN_SANDBOX_FAILED #3");
        unsafe { hirari_plugin_sandbox_maintenance_forget(host) };
    }

    #[test]
    fn reports_recovery_on_the_poll_after_restart() {
        let _engine_guard = crate::tests::native_engine_test_guard();
        let _host_ops = install();
        EVENTS.with(|events| events.borrow_mut().clear());
        SCRIPTS.with(|s| {
            s.borrow_mut().clear();
            s.borrow_mut().push((7, vec![status(false, 5, 0)]));
            s.borrow_mut().push((7, vec![status(false, 5, 0)]));
            s.borrow_mut().push((7, vec![status(true, 0, 0)]));
            s.borrow_mut().push((7, vec![status(true, 0, 0)]));
        });
        let host = 0x5678usize as *mut c_void;
        unsafe {
            hirari_plugin_sandbox_maintenance_forget(host);
            hirari_plugin_sandbox_maintain(host, true);
            hirari_plugin_sandbox_maintain(host, true);
        }
        let events = EVENTS.with(|events| events.borrow().clone());
        assert_eq!(
            events.iter().map(|event| event.0).collect::<Vec<_>>(),
            vec![0x63, 0x61]
        );
        assert_eq!(events[1].3, "PLUGIN_SANDBOX_RECOVERED #3");
        unsafe { hirari_plugin_sandbox_maintenance_forget(host) };
    }

    #[test]
    fn packs_statuses_for_the_ui_protocol() {
        let _engine_guard = crate::tests::native_engine_test_guard();
        let _host_ops = install();
        SCRIPTS.with(|s| {
            s.borrow_mut().clear();
            s.borrow_mut().push((7, vec![status(true, 0, 3)]));
        });
        let packed = sandbox_statuses_packed(0x9abc);
        assert_eq!(packed[0], 0x4155_5209);
        assert_eq!(&packed[1..5], &[7, 3, 1, 1]);
        assert_eq!(packed[6], 3);
        assert_eq!(packed.len(), 10);
    }

    #[test]
    fn transport_retries_only_cover_transient_failures() {
        for code in 0..=255u8 {
            let delay = hirari_plugin_sandbox_transport_retry_delay(0, code);
            assert_eq!(delay != 0, matches!(code, 3 | 4 | 11));
        }
        assert_eq!(hirari_plugin_sandbox_transport_retry_delay(0, 3), 25);
        assert_eq!(hirari_plugin_sandbox_transport_retry_delay(4, 11), 400);
        assert_eq!(hirari_plugin_sandbox_transport_retry_delay(32, 3), 0);
    }
}
