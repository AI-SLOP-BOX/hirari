#[test]
#[ignore = "requires the repository CLAP fixture and sandbox worker"]
fn state_timeout_kills_worker_without_publishing_invalid_audio() {
    let _guard = native_engine_test_guard();
    let fixture = std::env::var("HIRARI_CLAP_FIXTURE").expect("fixture path must be configured");
    std::env::set_var("HIRARI_CLAP_FIXTURE_STATE_DELAY_MS", "10000");
    let core = HirariCore::new().expect("core must initialize");
    let track_id = core.add_track(0);
    assert!(core.add_sandboxed_plugin(track_id, &fixture));

    let state = core.sandbox_plugin_state(track_id, 0);
    assert!(
        !state.is_empty(),
        "fixture must expose state before the timeout"
    );
    let diagnostic = core.sandbox_plugin_state_diagnostic(track_id, 0, &state);
    std::env::remove_var("HIRARI_CLAP_FIXTURE_STATE_DELAY_MS");
    assert!(
        !diagnostic.ok,
        "a state callback beyond the deadline must fail"
    );
    assert_eq!(
        diagnostic.code, 7,
        "expected the bounded state timeout code"
    );
    assert_eq!(diagnostic.message, "state-timeout");

    let mut left = vec![0.25_f32; 32];
    let mut right = vec![0.25_f32; 32];
    let _ = core.process_sandboxed_plugin_block(track_id, 0, &mut left, &mut right);
    assert!(left
        .iter()
        .chain(right.iter())
        .all(|sample| sample.is_finite()));
    let status = core
        .sandbox_statuses()
        .into_iter()
        .next()
        .expect("sandbox status must remain available after timeout");
    assert!(
        !status.alive,
        "timed-out worker must be detached from the graph"
    );
    assert!(status.failure != 0, "timeout must publish a failure state");
}

#[test]
#[ignore = "requires the repository CLAP fixture and sandbox worker"]
fn repeated_mailbox_overruns_quarantine_then_recover_to_audio() {
    let _guard = native_engine_test_guard();
    let fixture = std::env::var("HIRARI_CLAP_FIXTURE").expect("fixture path must be configured");
    std::env::set_var("HIRARI_CLAP_FIXTURE_DELAY_MS", "50");
    let core = HirariCore::new().expect("core must initialize");
    let track_id = core.add_track(0);
    assert!(core.add_sandboxed_plugin(track_id, &fixture));

    let mut quarantined = false;
    let mut saw_overruns = 0;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        let mut left = vec![1.0_f32; 4];
        let mut right = vec![1.0_f32; 4];
        let _ = core.process_sandboxed_plugin_block(track_id, 0, &mut left, &mut right);
        let statuses = core.sandbox_statuses();
        saw_overruns += statuses
            .iter()
            .map(|status| status.mailbox_overruns)
            .sum::<u32>();
        quarantined = statuses.iter().any(|status| status.is_quarantined());
        assert!(left
            .iter()
            .chain(right.iter())
            .all(|sample| sample.is_finite()));
        if quarantined {
            break;
        }
        std::hint::spin_loop();
    }
    assert!(
        saw_overruns > 0,
        "expected mailbox overruns before quarantine; observed={saw_overruns}"
    );
    assert!(quarantined, "repeated overruns must quarantine the sandbox");

    std::env::remove_var("HIRARI_CLAP_FIXTURE_DELAY_MS");
    assert!(core.restart_sandboxed_plugin(track_id, 0));
    let mut left = vec![1.0_f32; 4];
    let mut right = vec![1.0_f32; 4];
    let input_left = left.clone();
    let input_right = right.clone();
    wait_for_audio_block(
        &core,
        track_id,
        &input_left,
        &input_right,
        &mut left,
        &mut right,
    );
    assert_eq!(left, vec![0.5; 4]);
    assert_eq!(right, vec![0.5; 4]);

    // Recovery must publish the current block exactly once, not an older
    // mailbox result.  Verify the MIDI lane as well so a recovered worker
    // cannot duplicate or silently drop the first post-recovery event.
    let recovered_note = [0x90_u8, 64, 96];
    assert!(core
        .process_sandboxed_plugin_midi_block(track_id, 0, 4, &recovered_note)
        .is_empty());
    assert_eq!(
        wait_for_midi(&core, track_id, &recovered_note),
        recovered_note
    );
    let status = core
        .sandbox_statuses()
        .into_iter()
        .next()
        .expect("status must remain");
    assert!(status.alive);
    assert!(!status.is_quarantined());
}

#[test]
#[ignore = "requires a real AU/VST3 fixture and an isolated worker"]
fn real_plugin_worker_fault_is_quarantined_without_nonfinite_audio() {
    let _guard = native_engine_test_guard();
    let fixture = std::env::var("HIRARI_VST3_FIXTURE").or_else(|_| std::env::var("HIRARI_AU_FIXTURE"));
    let Ok(fixture) = fixture else {
        eprintln!("real plugin fault test skipped: no AU/VST3 fixture is configured");
        return;
    };
    std::env::set_var("HIRARI_PLUGIN_TEST_FAULTS", "1");
    std::env::set_var("HIRARI_PLUGIN_WORKER_CRASH_AFTER_BLOCKS", "2");
    let core = HirariCore::new().expect("core must initialize");
    let track_id = core.add_track(0);
    assert!(core.add_sandboxed_plugin(track_id, &fixture));

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut quarantined = false;
    while std::time::Instant::now() < deadline {
        let mut left = vec![0.25_f32; 128];
        let mut right = vec![0.25_f32; 128];
        let _ = core.process_sandboxed_plugin_block(track_id, 0, &mut left, &mut right);
        assert!(left
            .iter()
            .chain(right.iter())
            .all(|sample| sample.is_finite()));
        for _ in 0..200 {
            let _ = core.maintain_sandboxes(true);
            if core
                .sandbox_statuses()
                .iter()
                .any(|status| !status.alive && status.failure != 0 && status.can_retry)
            {
                quarantined = true;
                break;
            }
            std::thread::yield_now();
        }
        if quarantined {
            break;
        }
    }
    std::env::remove_var("HIRARI_PLUGIN_TEST_FAULTS");
    std::env::remove_var("HIRARI_PLUGIN_WORKER_CRASH_AFTER_BLOCKS");
    assert!(
        quarantined,
        "real plugin worker crash must end in quarantine"
    );
}

#[test]
#[ignore = "requires a real AU/VST3 fixture and an isolated worker"]
fn real_plugin_overruns_quarantine_then_recover_audio_and_midi() {
    let _guard = native_engine_test_guard();
    let fixture = std::env::var("HIRARI_VST3_FIXTURE").or_else(|_| std::env::var("HIRARI_AU_FIXTURE"));
    let Ok(fixture) = fixture else {
        eprintln!("real plugin overrun test skipped: no AU/VST3 fixture is configured");
        return;
    };
    std::env::set_var("HIRARI_PLUGIN_TEST_FAULTS", "1");
    std::env::set_var("HIRARI_PLUGIN_WORKER_DELAY_MS", "100");
    let core = HirariCore::new().expect("core must initialize");
    let track_id = core.add_track(0);
    assert!(
        core.add_sandboxed_plugin(track_id, &fixture),
        "sandbox admission failed: {}",
        core.last_sandbox_failure_text(track_id)
    );

    // The injected 50 ms worker delay is intentional. Under repeated SDK
    // launches, scheduling can add several hundred milliseconds before the
    // overrun counter reaches its quarantine threshold.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut saw_overruns = 0_u32;
    let mut quarantined = false;
    while std::time::Instant::now() < deadline {
        let mut left = vec![1.0_f32; 4];
        let mut right = vec![1.0_f32; 4];
        let _ = core.process_sandboxed_plugin_block(track_id, 0, &mut left, &mut right);
        assert!(left
            .iter()
            .chain(right.iter())
            .all(|sample| sample.is_finite()));
        let statuses = core.sandbox_statuses();
        saw_overruns = saw_overruns.saturating_add(
            statuses
                .iter()
                .map(|status| status.mailbox_overruns)
                .sum::<u32>(),
        );
        quarantined = statuses.iter().any(|status| status.is_quarantined());
        if quarantined {
            break;
        }
        std::thread::yield_now();
    }
    std::env::remove_var("HIRARI_PLUGIN_TEST_FAULTS");
    std::env::remove_var("HIRARI_PLUGIN_WORKER_DELAY_MS");
    // The native processor applies the consecutive-overrun threshold before
    // the Rust status polling path necessarily observes every counter delta;
    // status reads are intentionally consuming.  Require an observed miss
    // and the resulting quarantine, rather than conflating those two APIs.
    assert!(
        saw_overruns > 0,
        "real plugin worker must expose mailbox overruns; observed={saw_overruns} quarantined={quarantined}"
    );
    assert!(
        quarantined,
        "real plugin overruns must quarantine the sandbox"
    );

    assert!(core.restart_sandboxed_plugin(track_id, 0));
    let mut left = vec![1.0_f32; 4];
    let mut right = vec![1.0_f32; 4];
    let input_left = left.clone();
    let input_right = right.clone();
    wait_for_audio_block(
        &core,
        track_id,
        &input_left,
        &input_right,
        &mut left,
        &mut right,
    );
    assert!(left
        .iter()
        .chain(right.iter())
        .all(|sample| sample.is_finite()));

    let midi = [0x90_u8, 67, 100];
    assert!(core
        .process_sandboxed_plugin_midi_block(track_id, 0, 4, &midi)
        .is_empty());
    // A real VST3 may consume MIDI without emitting host-facing MIDI. The
    // one submitted event must not destabilize the recovered worker; echo
    // semantics are covered by the dedicated CLAP fixture contract.
    let status = core
        .sandbox_statuses()
        .into_iter()
        .next()
        .expect("status must remain");
    assert!(status.alive);
    assert!(!status.is_quarantined());
}

// X11 parent window for the GUI-fixture editor-attach test below.
// The sandboxed worker opens its own display connection and creates
// the plug-in child window under the published XID, exactly as it
// does under the real AmeUI shell's native window.
#[cfg(target_os = "linux")]
mod gui_fixture_x11 {
    #[link(name = "X11")]
    extern "C" {
        pub fn XOpenDisplay(display_name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
        pub fn XDefaultRootWindow(display: *mut std::ffi::c_void) -> u64;
        pub fn XCreateSimpleWindow(
            display: *mut std::ffi::c_void,
            parent: u64,
            x: i32,
            y: i32,
            width: u32,
            height: u32,
            border_width: u32,
            border: u64,
            background: u64,
        ) -> u64;
        pub fn XMapWindow(display: *mut std::ffi::c_void, window: u64) -> i32;
        pub fn XSync(display: *mut std::ffi::c_void, discard: i32) -> i32;
        pub fn XDestroyWindow(display: *mut std::ffi::c_void, window: u64) -> i32;
        pub fn XCloseDisplay(display: *mut std::ffi::c_void) -> i32;
    }

    pub struct ParentWindow {
        display: *mut std::ffi::c_void,
        pub window: u64,
    }

    impl ParentWindow {
        pub fn create() -> Option<Self> {
            let display = unsafe { XOpenDisplay(std::ptr::null()) };
            if display.is_null() {
                return None;
            }
            let root = unsafe { XDefaultRootWindow(display) };
            let window = unsafe { XCreateSimpleWindow(display, root, 0, 0, 800, 600, 0, 0, 0) };
            if window == 0 {
                unsafe { XCloseDisplay(display) };
                return None;
            }
            unsafe {
                XMapWindow(display, window);
                XSync(display, 0);
            }
            Some(Self { display, window })
        }
    }

    impl Drop for ParentWindow {
        fn drop(&mut self) {
            unsafe {
                XDestroyWindow(self.display, self.window);
                XCloseDisplay(self.display);
            }
        }
    }
}

// Real GUI fixture editor attach (mailbox protocol v13/v14/v15):
// loads hirari-gui.vst3 through the sandbox host, processes blocks,
// publishes a real X11 parent handle plus content scale (which
// restarts the worker so the fresh mapping seeds both), and proves
// the worker attaches the plug-in's native view and publishes its
// preferred size (320x240 for the stock fixture) into the mailbox
// fields surfaced by `ara2_editor_view_state_json`.
//
// Resize: the stock fixture's view is fixed-size and never calls
// `IPlugFrame::resizeView` (gui_view.cpp: fixed 320x240 rect, no
// resizeView call), so with the stock fixture the requested size is
// the seeded preferred size and the dirty flag stays clear. A
// resize-capable fixture build can be pointed at instead with
// HIRARI_VST3_GUI_FIXTURE_EXPECTED_REQUESTED=WxH (e.g. "640x480"):
// then the plug-in's resizeView request must land in the requested
// fields with the dirty flag set, the preferred size must follow
// the completed onSize handshake, and the ack must clear only the
// dirty flag. Fixture resolution: HIRARI_VST3_GUI_FIXTURE, then
// HIRARI_VST3_FIXTURE, then /tmp/vst3fix/hirari-gui.vst3. The
// fixture directory must also be listed in HIRARI_PLUGIN_PATHS for
// sandbox admission discovery, and the worker binary must be
// reachable via HIRARI_PLUGIN_HOST_BIN (SDK-built, vst3:true).
#[test]
#[ignore = "requires the hirari-gui.vst3 fixture, sandbox worker, libX11, and a headless X11 display (xvfb-run)"]
#[cfg(target_os = "linux")]
fn vst3_gui_fixture_editor_attach_preferred_size_and_clean_close() {
    let _guard = native_engine_test_guard();
    let fixture = std::env::var("HIRARI_VST3_GUI_FIXTURE")
        .or_else(|_| std::env::var("HIRARI_VST3_FIXTURE"))
        .unwrap_or_else(|_| "/tmp/vst3fix/hirari-gui.vst3".to_owned());
    if !std::path::Path::new(&fixture).exists() {
        eprintln!("GUI fixture editor test skipped: {fixture} does not exist");
        return;
    }
    if std::env::var_os("DISPLAY").is_none_or(|value| value.is_empty()) {
        eprintln!("GUI fixture editor test skipped: DISPLAY is unset (run under xvfb-run)");
        return;
    }
    let expected_requested = std::env::var("HIRARI_VST3_GUI_FIXTURE_EXPECTED_REQUESTED")
        .ok()
        .and_then(|value| {
            let (width, height) = value.split_once('x')?;
            Some((
                width.trim().parse::<u64>().ok()?,
                height.trim().parse::<u64>().ok()?,
            ))
        });
    let Some(parent) = gui_fixture_x11::ParentWindow::create() else {
        eprintln!("GUI fixture editor test skipped: could not create an X11 parent window");
        return;
    };
    eprintln!("gui fixture parent window: {:#x}", parent.window);

    let core = HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 128));
    let track_id = core.add_track(0);
    assert_ne!(track_id, 0);
    assert!(
        core.add_sandboxed_plugin(track_id, &fixture),
        "GUI fixture admission failed: {} diagnostic={}",
        core.last_sandbox_failure_text(track_id),
        core.add_sandboxed_plugin_diagnostic_json(track_id, &fixture)
    );
    let process_block = |core: &HirariCore| {
        let input_left = vec![0.125_f32; 128];
        let input_right = vec![-0.125_f32; 128];
        let mut left = input_left.clone();
        let mut right = input_right.clone();
        wait_for_audio_block(
            core,
            track_id,
            &input_left,
            &input_right,
            &mut left,
            &mut right,
        );
        assert!(left
            .iter()
            .chain(right.iter())
            .all(|sample| sample.is_finite()));
    };
    let editor_state = |core: &HirariCore| -> serde_json::Value {
        serde_json::from_str(&core.ara2_editor_view_state_json(track_id, 0))
            .expect("editor state must be JSON")
    };
    process_block(&core);

    // Before any parent is published the worker loads without a
    // native view: nothing created/attached, sizes zero.
    let initial = editor_state(&core);
    eprintln!("gui editor state before parent: {initial}");
    assert_eq!(initial["ok"], true, "initial editor state: {initial}");
    assert_eq!(
        initial["attached"], false,
        "initial editor state: {initial}"
    );
    assert_eq!(
        initial["preferred_width"], 0,
        "initial editor state: {initial}"
    );

    // Publish the content scale first (cached, re-seeded at spawn),
    // then the parent handle (restarts the worker; the fresh
    // mapping seeds both before the worker binds/loads).
    let scale: serde_json::Value =
        serde_json::from_str(&core.ara2_set_editor_content_scale_json(track_id, 0, 1.5)).unwrap();
    eprintln!("gui editor content-scale publish: {scale}");
    assert_eq!(scale["ok"], true, "content-scale publish: {scale}");
    let parent_result: serde_json::Value =
        serde_json::from_str(&core.ara2_set_editor_parent_json(track_id, 0, parent.window))
            .unwrap();
    eprintln!("gui editor parent publish: {parent_result}");
    assert_eq!(parent_result["ok"], true, "parent publish: {parent_result}");
    assert_eq!(
        parent_result["restarted"], true,
        "parent publish: {parent_result}"
    );

    // Poll until the restarted worker attaches and the size
    // handshake settles at the expected values for this fixture.
    let (want_width, want_height) = expected_requested.unwrap_or((320, 240));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut state: serde_json::Value;
    loop {
        state = editor_state(&core);
        let settled = state["attached"] == true
            && state["preferred_width"] == want_width
            && state["preferred_height"] == want_height
            && state["requested_width"] == want_width
            && state["requested_height"] == want_height
            && state["content_scale"] == 1.5;
        if settled {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "editor attach/size did not settle within deadline; last state: {state}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    eprintln!("gui editor state after attach: {state}");
    assert_eq!(state["ok"], true, "attached editor state: {state}");
    assert_eq!(state["created"], true, "attached editor state: {state}");
    assert_eq!(state["attached"], true, "attached editor state: {state}");
    assert_eq!(
        state["preferred_width"], want_width,
        "attached editor state: {state}"
    );
    assert_eq!(
        state["preferred_height"], want_height,
        "attached editor state: {state}"
    );
    assert_eq!(
        state["requested_width"], want_width,
        "attached editor state: {state}"
    );
    assert_eq!(
        state["requested_height"], want_height,
        "attached editor state: {state}"
    );
    assert_eq!(
        state["content_scale"], 1.5,
        "attached editor state: {state}"
    );
    // A plug-in resizeView request leaves the dirty flag set until
    // the host acks; the stock fixed-size fixture never requests,
    // so its flag stays clear.
    assert_eq!(
        state["resize_requested"],
        expected_requested.is_some(),
        "attached editor state: {state}"
    );
    process_block(&core);

    // Ack: clears only the dirty flag; the requested size stays as
    // the last-known plug-in request.
    let ack: serde_json::Value =
        serde_json::from_str(&core.ara2_ack_editor_resize_json(track_id, 0)).unwrap();
    eprintln!("gui editor resize ack: {ack}");
    assert_eq!(ack["ok"], true, "resize ack: {ack}");
    assert_eq!(ack["resize_requested"], false, "resize ack: {ack}");
    assert_eq!(ack["requested_width"], want_width, "resize ack: {ack}");
    assert_eq!(ack["requested_height"], want_height, "resize ack: {ack}");

    // Clean close/restart: the cached parent handle re-seeds the
    // fresh worker, which re-attaches and blocks keep flowing.
    assert!(core.restart_sandboxed_plugin(track_id, 0));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        state = editor_state(&core);
        if state["attached"] == true
            && state["preferred_width"] == want_width
            && state["requested_width"] == want_width
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "editor did not re-attach after restart; last state: {state}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    eprintln!("gui editor state after restart: {state}");
    process_block(&core);
    let status = core
        .sandbox_statuses()
        .into_iter()
        .next()
        .expect("sandbox status must remain");
    assert!(
        status.alive,
        "worker must stay alive after restart: {status:?}"
    );
    assert!(!status.is_quarantined());

    // Close: the explicit counterpart to the parent publish. The
    // editor is live-attached, so the close must report a real
    // detach (parent offer cleared + restart), the fresh worker
    // must bind with no parent and stay detached, audio blocks
    // keep flowing, and a document snapshot stamps the slot closed
    // (stash entry removed, nothing live-attached to re-union).
    let stamped_editor_open = |core: &HirariCore| -> bool {
        let document = core
            .project_document_snapshot_v2("candidate", core.get_tempo())
            .expect("project snapshot must succeed");
        let value =
            serde_json::to_value(&document).expect("project document must serialize");
        value["plugin_instances"]
            .as_array()
            .expect("plugin instances must serialize as an array")
            .iter()
            .find(|instance| instance["slot_index"] == 0)
            .is_some_and(|instance| instance["editor_open"] == true)
    };
    let close: serde_json::Value =
        serde_json::from_str(&core.ara2_close_editor_json(track_id, 0)).unwrap();
    eprintln!("gui editor close: {close}");
    assert_eq!(close["ok"], true, "editor close: {close}");
    assert_eq!(close["was_attached"], true, "editor close: {close}");
    assert_eq!(close["detached"], true, "editor close: {close}");
    assert_eq!(close["restarted"], true, "editor close: {close}");
    assert_eq!(close["parent_handle"], 0, "editor close: {close}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        state = editor_state(&core);
        if state["attached"] == false {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "editor did not detach after close; last state: {state}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    eprintln!("gui editor state after close: {state}");
    process_block(&core);
    assert!(
        !stamped_editor_open(&core),
        "closed editor must stamp closed in the saved document"
    );

    // Reopen through the existing parent publish (the ARA PARENT
    // press): the worker re-attaches, and the next snapshot's
    // live-attached union stamps the slot open again.
    let reopen: serde_json::Value =
        serde_json::from_str(&core.ara2_set_editor_parent_json(track_id, 0, parent.window))
            .unwrap();
    eprintln!("gui editor reopen parent publish: {reopen}");
    assert_eq!(reopen["ok"], true, "editor reopen: {reopen}");
    assert_eq!(reopen["restarted"], true, "editor reopen: {reopen}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        state = editor_state(&core);
        if state["attached"] == true && state["preferred_width"] == want_width {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "editor did not re-attach after reopen; last state: {state}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    eprintln!("gui editor state after reopen: {state}");
    process_block(&core);
    assert!(
        stamped_editor_open(&core),
        "reopened editor must stamp open via the live-attached union"
    );

    // Clean shutdown: dropping the core stops the worker (removing
    // the native view); the X11 parent is destroyed afterwards.
    drop(core);
    drop(parent);
}

#[test]
#[ignore = "requires a real third-party AU/VST3/CLAP fixture and isolated worker"]
fn third_party_fixture_compatibility_smoke() {
    let _guard = native_engine_test_guard();
    let Ok(fixture) = std::env::var("HIRARI_COMPAT_FIXTURE") else {
        eprintln!("compatibility fixture is not configured");
        return;
    };
    let core = HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 128));
    let track_id = core.add_track(0);
    assert!(
        core.add_sandboxed_plugin(track_id, &fixture),
        "third-party admission failed for {fixture}: {}",
        core.last_sandbox_failure_text(track_id)
    );
    let state = core.sandbox_plugin_state(track_id, 0);
    assert!(state.len() <= 4 * 1024 * 1024);

    let mut left = vec![0.0_f32; 128];
    let mut right = vec![0.0_f32; 128];
    left[0] = 1.0;
    right[0] = 1.0;
    let input_left = left.clone();
    let input_right = right.clone();
    wait_for_audio_block(
        &core,
        track_id,
        &input_left,
        &input_right,
        &mut left,
        &mut right,
    );
    assert!(left
        .iter()
        .chain(right.iter())
        .all(|sample| sample.is_finite()));

    if !state.is_empty() {
        assert!(core.set_sandbox_plugin_state(track_id, 0, &state));
    }
    assert!(core.restart_sandboxed_plugin(track_id, 0));
    let status = core
        .sandbox_statuses()
        .into_iter()
        .next()
        .expect("third-party status must remain available");
    assert!(status.alive && !status.is_quarantined());
}
