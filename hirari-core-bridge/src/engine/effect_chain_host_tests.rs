//! Tests split out of effect_chain_host.rs.
use super::*;
use crate::audio_buffer_ops::{
    hirari_audio_buffer_storage_reserve_buffer, hirari_audio_buffer_storage_resize,
};

fn chain() -> *mut c_void {
    hirari_effect_chain_create()
}

#[test]
fn builtins_keep_order_kind_and_bypass() {
    let state = chain();
    assert!(!state.is_null());
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 1, false, false) });
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 4, false, false) });
    assert!(!unsafe { hirari_effect_chain_add_builtin(state, 99, false, false) });
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 2);
    assert_eq!(
        unsafe { hirari_effect_chain_node_kind(state as *const _, 0) },
        1
    );
    assert!(unsafe { hirari_effect_chain_move(state, 0, 1) });
    assert_eq!(
        unsafe { hirari_effect_chain_node_kind(state as *const _, 1) },
        1
    );
    assert!(unsafe { hirari_effect_chain_set_bypass(state, 0, true) });
    assert!(unsafe { hirari_effect_chain_bypass(state as *const _, 0) });
    assert_eq!(
        unsafe { hirari_effect_chain_midi_instrument_count(state as *const _) },
        0
    );
    assert_eq!(
        unsafe { hirari_effect_chain_sandbox_slot_count(state as *const _) },
        0
    );
    unsafe { hirari_effect_chain_destroy(state) };
}

#[test]
fn the_bus_flag_only_diverges_for_the_limiter_slot() {
    let state = chain();
    // Slot 0 asks the catalog for Hirari/BusLimiter, which no DSP implements
    // yet, so a bus limiter insert is refused rather than silently inserted.
    assert!(!unsafe { hirari_effect_chain_add_builtin(state, 0, true, false) });
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 0);
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 0, false, false) });
    // Every later slot resolves to the same path for a bus and a track.
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 2, true, true) });
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 2, false, false) });
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 3);
    assert!(unsafe { hirari_effect_chain_bypass(state as *const _, 1) == false });
    unsafe { hirari_effect_chain_destroy(state) };
}

#[test]
fn removed_node_returns_through_a_detach_token() {
    let state = chain();
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 2, false, false) });
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 3, false, true) });
    let mut bypassed = true;
    let mut parallel = false;
    let mut kind = 0;
    let mut token = 0;
    assert!(unsafe {
        hirari_effect_chain_remove(
            state,
            1,
            &mut bypassed,
            &mut parallel,
            &mut kind,
            &mut token,
        )
    });
    assert_eq!(kind, 3);
    assert!(parallel);
    assert!(!bypassed);
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 1);
    assert!(unsafe { hirari_effect_chain_restore(state, 1, token, true, false) });
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 2);
    assert!(unsafe { hirari_effect_chain_bypass(state as *const _, 1) });
    assert_eq!(
        unsafe { hirari_effect_chain_node_kind(state as *const _, 1) },
        3
    );
    assert!(!unsafe { hirari_effect_chain_restore(state, 0, token + 500, false, false) });
    unsafe { hirari_effect_chain_destroy(state) };
}

#[test]
fn parameters_and_state_round_trip_through_a_builtin_node() {
    let state = chain();
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 1, false, false) });
    let count = unsafe { hirari_effect_chain_parameter_count(state as *const _, 0) };
    assert!(count > 0);
    assert!(unsafe { hirari_effect_chain_set_parameter(state, 0, 0, 0.75) });
    assert_eq!(
        unsafe { hirari_effect_chain_parameter(state as *const _, 0, 0) },
        0.75
    );
    assert!(!unsafe { hirari_effect_chain_set_parameter(state, 0, 0, f32::NAN) });
    let mut length = 0;
    let bytes = unsafe { hirari_effect_chain_processor_state(state, 0, &mut length) };
    assert!(!bytes.is_null());
    assert!(length > 0);
    let saved = unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec();
    unsafe { hirari_effect_chain_buffer_free(bytes, length) };
    assert!(unsafe { hirari_effect_chain_set_parameter(state, 0, 0, 0.1) });
    assert_eq!(
        unsafe { hirari_effect_chain_parameter(state as *const _, 0, 0) },
        0.1
    );
    assert!(unsafe {
        hirari_effect_chain_processor_state_restore(state, 0, saved.as_ptr(), saved.len())
    });
    assert_eq!(
        unsafe { hirari_effect_chain_parameter(state as *const _, 0, 0) },
        0.75
    );
    unsafe { hirari_effect_chain_reset(state) };
    let mut gui_len = 0usize;
    assert!(unsafe { hirari_effect_chain_processor_gui_state(state, 0, &mut gui_len) }.is_null());
    unsafe { hirari_effect_chain_destroy(state) };
}

#[test]
fn compressor_lookahead_republishes_chain_latency_on_edit_bypass_and_restore() {
    let state = chain();
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 1, false, false) });
    assert!(unsafe { hirari_effect_chain_set_sample_rate(state, 48_000.0, 256) });
    let latency = || unsafe { hirari_effect_chain_total_latency_samples(state as *const _) };
    assert_eq!(latency(), 0);
    // 0.5 of the 20 ms lookahead range is 10 ms = 480 samples at 48 kHz.
    assert!(unsafe { hirari_effect_chain_set_parameter(state, 0, 6, 0.5) });
    assert_eq!(latency(), 480);
    assert!(unsafe { hirari_effect_chain_set_parameter(state, 0, 6, 0.0) });
    assert_eq!(latency(), 0);
    assert!(unsafe { hirari_effect_chain_set_parameter(state, 0, 6, 0.5) });
    assert!(unsafe { hirari_effect_chain_set_bypass(state, 0, true) });
    assert_eq!(latency(), 0);
    assert!(unsafe { hirari_effect_chain_set_bypass(state, 0, false) });
    assert_eq!(latency(), 480);
    let mut length = 0;
    let bytes = unsafe { hirari_effect_chain_processor_state(state, 0, &mut length) };
    assert!(!bytes.is_null());
    let saved = unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec();
    unsafe { hirari_effect_chain_buffer_free(bytes, length) };
    assert!(unsafe { hirari_effect_chain_set_parameter(state, 0, 6, 0.0) });
    assert_eq!(latency(), 0);
    assert!(unsafe {
        hirari_effect_chain_processor_state_restore(state, 0, saved.as_ptr(), saved.len())
    });
    assert_eq!(latency(), 480);
    unsafe { hirari_effect_chain_destroy(state) };
}

#[test]
fn traversal_runs_the_published_nodes() {
    let state = chain();
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 7, false, false) });
    assert!(unsafe { hirari_effect_chain_set_sample_rate(state, 48_000.0, 256) });
    let storage = { hirari_audio_buffer_storage_create() };
    assert_eq!(
        unsafe { hirari_audio_buffer_storage_reserve_buffer(storage, 2, 256) },
        0
    );
    assert!(unsafe { hirari_audio_buffer_storage_resize(storage, 2, 256) });
    let planes = unsafe { hirari_audio_buffer_storage_channel_pointers(storage as *const _) };
    for plane in 0..2 {
        let pointer = unsafe { *planes.add(plane) };
        assert!(!pointer.is_null());
        for frame in 0..256 {
            unsafe { pointer.add(frame).write(0.25) };
        }
    }
    let midi_state = { crate::midi_buffer_ops::hirari_midi_buffer_create() };
    unsafe {
        hirari_effect_chain_process(state, storage, midi_state, 120.0, std::ptr::null_mut(), 0)
    };
    for plane in 0..2 {
        for frame in 0..256 {
            let sample = unsafe { (*planes.add(plane)).add(frame).read() };
            assert!(sample.is_finite(), "chain output went non-finite: {sample}");
        }
    }
    unsafe {
        crate::midi_buffer_ops::hirari_midi_buffer_destroy(midi_state);
        hirari_audio_buffer_storage_destroy(storage);
        hirari_effect_chain_destroy(state);
    }
}

#[test]
fn set_sample_rate_refuses_rates_outside_the_shared_range() {
    // The stored rate is forwarded to every entry's prepare: internal nodes
    // gate on the shared dsp_limits range (44.1 kHz fallback), while a
    // sandbox worker accepts any positive rate as its device rate. Admission
    // must refuse out-of-range rates and keep the previously stored rate.
    let state = chain();
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 1, false, false) });
    assert!(unsafe { hirari_effect_chain_set_sample_rate(state, 48_000.0, 256) });
    for rejected in [
        0.0,
        -1.0,
        100.0,
        1_000.0,
        7_999.9,
        384_000.1,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        assert!(
            !unsafe { hirari_effect_chain_set_sample_rate(state, rejected, 256) },
            "{rejected} must be refused"
        );
        let host_ref = unsafe { host(state) }.expect("live chain");
        assert_eq!(
            inner_ref(host_ref).sample_rate,
            48_000.0,
            "{rejected} must leave the stored rate untouched"
        );
    }
    for accepted in [
        crate::dsp_limits::MIN_SAMPLE_RATE,
        44_100.0,
        48_000.0,
        crate::dsp_limits::MAX_SAMPLE_RATE,
    ] {
        assert!(
            unsafe { hirari_effect_chain_set_sample_rate(state, accepted, 256) },
            "{accepted} must be accepted"
        );
        let host_ref = unsafe { host(state) }.expect("live chain");
        assert_eq!(inner_ref(host_ref).sample_rate, accepted);
    }
    unsafe { hirari_effect_chain_destroy(state) };
}

#[test]
fn clear_retires_nodes_and_metrics_stay_readable() {
    let state = chain();
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 0, false, false) });
    assert_eq!(
        unsafe { hirari_effect_chain_node_kind(state as *const _, 0) },
        0
    );
    assert_eq!(
        unsafe { hirari_effect_chain_metric(state as *const _, 0) },
        0
    );
    assert_eq!(
        unsafe { hirari_effect_chain_metric(state as *const _, 1) },
        0
    );
    assert_eq!(
        unsafe { hirari_effect_chain_metric(state as *const _, 9) },
        0
    );
    let mut value = 0_u64;
    assert!(unsafe { hirari_effect_chain_metric_try(state as *const _, 2, &mut value) });
    unsafe { hirari_effect_chain_reclaim(state) };
    unsafe { clear(state) };
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 0);
    assert_eq!(
        unsafe { hirari_effect_chain_total_latency_samples(state as *const _) },
        0
    );
    unsafe { hirari_effect_chain_destroy(state) };
}

#[test]
fn diagnostics_never_block_on_control_thread_mutation() {
    let state = chain();
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 1, false, false) });
    let address = state as usize;
    let stop = Arc::new(AtomicU8::new(0));
    let hog_stop = stop.clone();
    let hog = std::thread::spawn(move || {
        let state = address as *mut c_void;
        while hog_stop.load(Ordering::Acquire) == 0 {
            unsafe { hirari_effect_chain_set_sample_rate(state, 48_000.0, 512) };
        }
    });
    let mut worst = Duration::ZERO;
    for _ in 0..300 {
        let started = Instant::now();
        let mut value = 0_u64;
        unsafe {
            let _ = hirari_effect_chain_metric_try(state as *const _, 2, &mut value);
            let _ = hirari_effect_chain_metric_try(state as *const _, 1, &mut value);
            let _ = hirari_effect_chain_non_finite_samples(state as *const _);
        }
        worst = worst.max(started.elapsed());
        std::thread::yield_now();
    }
    stop.store(1, Ordering::Release);
    let _ = hog.join();
    assert!(
        worst < Duration::from_millis(5),
        "diagnostic reader blocked on the control thread: {worst:?}"
    );
    assert_eq!(
        unsafe { hirari_effect_chain_non_finite_samples(state as *const _) },
        unsafe { hirari_effect_chain_metric(state as *const _, 1) },
        "the cached non-finite poll must report the same count as the blocking read"
    );
    unsafe { hirari_effect_chain_destroy(state) };
}

#[test]
fn unknown_sandbox_paths_are_rejected_with_a_stable_text() {
    let state = chain();
    let path = b"/nonexistent/definitely-not-a-plugin.vst3";
    assert!(!unsafe { hirari_effect_chain_add_sandbox(state, path.as_ptr(), path.len()) });
    let text = unsafe { hirari_effect_chain_last_sandbox_failure_text(state as *const _) };
    assert!(!text.is_null());
    let actual = unsafe { CStr::from_ptr(text) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(!actual.is_empty());
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 0);
    assert_eq!(
        unsafe { hirari_effect_chain_sandbox_state_error(state as *const _, 0) },
        STATE_ERROR_UNAVAILABLE
    );
    unsafe { hirari_effect_chain_destroy(state) };
}

#[test]
fn detached_retention_is_bounded_oldest_first() {
    let state = chain();
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 2, false, false) });
    let host_ref = unsafe { host(state) }.expect("live chain");
    let node = inner_ref(host_ref).entries[0].node.clone();
    let mut pruned = Vec::new();
    {
        let mut guard = inner_ref(host_ref);
        for token in 1..=(MAX_DETACHED_ENTRIES as u32 + 5) {
            guard.detached.push((
                token,
                Entry {
                    node: node.clone(),
                    bypassed: false,
                    parallel: false,
                    kind: 2,
                    sandbox_path: Vec::new(),
                    saved_state: Vec::new(),
                },
            ));
        }
        pruned = prune_detached_locked(&mut guard);
        assert_eq!(guard.detached.len(), MAX_DETACHED_ENTRIES);
        assert_eq!(guard.detached.first().map(|(token, _)| *token), Some(6));
        assert_eq!(
            guard.detached.last().map(|(token, _)| *token),
            Some(MAX_DETACHED_ENTRIES as u32 + 5)
        );
    }
    // The drained excess is handed back for drop outside the lock (see
    // `prune_detached_locked`); assert its oldest-first contents here.
    let pruned_tokens: Vec<u32> = pruned.iter().map(|(token, _)| *token).collect();
    assert_eq!(pruned_tokens, vec![1, 2, 3, 4, 5]);
    drop(pruned);
    unsafe { hirari_effect_chain_destroy(state) };
}

/// Round-18 P3-5: pruning past `MAX_DETACHED_ENTRIES` through the public
/// remove path evicts the oldest detached entry (its token no longer
/// restores) while the newest retained token still restores. Lock-freedom
/// of the pruned drop itself is by construction (`remove` drops the
/// drained vec after releasing the guard); this asserts the observable
/// cap/eviction/restore behaviour.
#[test]
fn prune_beyond_cap_evicts_oldest_and_newest_token_still_restores() {
    let state = chain();
    assert!(unsafe { hirari_effect_chain_add_builtin(state, 2, false, false) });
    let host_ref = unsafe { host(state) }.expect("live chain");
    let node = inner_ref(host_ref).entries[0].node.clone();
    {
        // Seed a full detached buffer with chain-local tokens that cannot
        // collide with the real token issued by the remove below.
        let mut guard = inner_ref(host_ref);
        for token in 1..=(MAX_DETACHED_ENTRIES as u32) {
            guard.detached.push((
                token,
                Entry {
                    node: node.clone(),
                    bypassed: false,
                    parallel: false,
                    kind: 2,
                    sandbox_path: Vec::new(),
                    saved_state: Vec::new(),
                },
            ));
        }
        guard.next_detach_token = MAX_DETACHED_ENTRIES as u32 + 1;
        assert_eq!(guard.detached.len(), MAX_DETACHED_ENTRIES);
    }
    let mut token = 0_u32;
    assert!(unsafe {
        hirari_effect_chain_remove(
            state,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut token,
        )
    });
    assert_eq!(token, MAX_DETACHED_ENTRIES as u32 + 1);
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 0);
    {
        let guard = inner_ref(host_ref);
        assert_eq!(guard.detached.len(), MAX_DETACHED_ENTRIES);
        assert_eq!(guard.detached.first().map(|(id, _)| *id), Some(2));
        assert_eq!(guard.detached.last().map(|(id, _)| *id), Some(token));
    }
    // The pruned oldest token (1) no longer restores; the newest does.
    assert!(!unsafe { hirari_effect_chain_restore(state, 0, 1, false, false) });
    assert!(unsafe { hirari_effect_chain_restore(state, 0, token, false, false) });
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 1);
    assert_eq!(
        unsafe { hirari_effect_chain_node_kind(state as *const _, 0) },
        2
    );
    unsafe { hirari_effect_chain_destroy(state) };
}

/// Pids of this process's `builtin://passthrough` worker children.
#[cfg(target_os = "linux")]
fn passthrough_worker_pids() -> Vec<i32> {
    let parent = std::process::id() as i32;
    let mut pids = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return pids;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<i32>().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(close) = stat.rfind(')') else {
            continue;
        };
        let mut fields = stat[close + 2..].split_whitespace();
        let _state = fields.next();
        let ppid = fields.next().and_then(|field| field.parse::<i32>().ok());
        if ppid != Some(parent) {
            continue;
        }
        let Ok(cmdline) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let cmdline = String::from_utf8_lossy(&cmdline);
        if cmdline.contains("hirari-plugin-host-worker")
            && cmdline.contains("builtin://passthrough")
        {
            pids.push(pid);
        }
    }
    pids
}

/// Round-17 P2-4: removing a sandbox slot stops its worker at detach
/// (after saving state), and undo-restore restarts it processing.
#[cfg(target_os = "linux")]
#[test]
fn removing_a_sandbox_slot_stops_its_worker_and_restore_restarts_it() {
    use crate::audio_buffer_ops::hirari_audio_buffer_storage_channel_pointers;

    let state = chain();
    assert!(!state.is_null());
    assert!(unsafe { hirari_effect_chain_set_sample_rate(state, 48_000.0, 256) });
    let workers_before = passthrough_worker_pids();
    let path = b"builtin://passthrough";
    if !unsafe { hirari_effect_chain_add_sandbox(state, path.as_ptr(), path.len()) } {
        // The sandbox worker binary was not built for this run.
        unsafe { hirari_effect_chain_destroy(state) };
        return;
    }
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 1);
    let host_ref = unsafe { host(state) }.expect("live chain");
    let node = inner_ref(host_ref).entries[0].node.clone();
    let sandbox = node.sandbox_node().expect("sandbox node");
    assert!(sandbox.is_alive(), "worker must be running after insert");
    // Identify our worker pid precisely only when no parallel test
    // spawned a passthrough worker in the same window.
    let new_worker_pids: Vec<i32> = passthrough_worker_pids()
        .into_iter()
        .filter(|pid| !workers_before.contains(pid))
        .collect();

    let mut state_length = 0_usize;
    let state_bytes =
        unsafe { hirari_effect_chain_processor_state(state, 0, &mut state_length) };
    let saved_before = if state_bytes.is_null() || state_length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(state_bytes, state_length) }.to_vec()
    };
    if !state_bytes.is_null() {
        unsafe { hirari_effect_chain_buffer_free(state_bytes, state_length) };
    }

    let mut bypassed = false;
    let mut parallel = false;
    let mut kind = 0_u32;
    let mut token = 0_u32;
    assert!(unsafe {
        hirari_effect_chain_remove(
            state,
            0,
            &mut bypassed,
            &mut parallel,
            &mut kind,
            &mut token,
        )
    });
    assert_eq!(kind, SANDBOX_KIND);
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 0);
    assert!(
        !sandbox.is_alive(),
        "detach must stop the sandbox worker, not keep it running"
    );
    if new_worker_pids.len() == 1 {
        let pid = new_worker_pids[0];
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { libc::kill(pid, 0) } == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            unsafe { libc::kill(pid, 0) },
            -1,
            "detached worker pid {pid} must be dead and reaped"
        );
    }

    assert!(unsafe { hirari_effect_chain_restore(state, 0, token, false, false) });
    assert_eq!(unsafe { hirari_effect_chain_count(state as *const _) }, 1);
    assert!(sandbox.is_alive(), "restore must restart the worker");
    if !saved_before.is_empty() {
        let mut restored_length = 0_usize;
        let restored =
            unsafe { hirari_effect_chain_processor_state(state, 0, &mut restored_length) };
        assert!(!restored.is_null());
        let restored_bytes =
            unsafe { std::slice::from_raw_parts(restored, restored_length) }.to_vec();
        unsafe { hirari_effect_chain_buffer_free(restored, restored_length) };
        assert_eq!(
            restored_bytes, saved_before,
            "state saved at detach must round-trip through restore"
        );
    }

    // The restored node processes blocks again. `builtin://passthrough`
    // is silent (no plugin instance in the worker), so the observable
    // is produced-ness: the one-block pipeline only reports a produced
    // block once the restarted worker has completed one. A stopped
    // worker never produces.
    let storage = hirari_audio_buffer_storage_create();
    assert_eq!(
        unsafe { hirari_audio_buffer_storage_reserve_buffer(storage, 2, 256) },
        0
    );
    assert!(unsafe { hirari_audio_buffer_storage_resize(storage, 2, 256) });
    let midi_state = crate::midi_buffer_ops::hirari_midi_buffer_create();
    let mut produced = false;
    // Deadline-based wait (2s), not a fixed iteration count: the
    // worker polls its control fd on a ~1ms tick, so a tight loop —
    // or one phase-locked to that tick — can spin past many blocks
    // without ever observing a completion.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let planes = unsafe { hirari_audio_buffer_storage_channel_pointers(storage as *const _) };
        for plane in 0..2 {
            let pointer = unsafe { *planes.add(plane) };
            for frame in 0..256 {
                unsafe { pointer.add(frame).write(0.5) };
            }
        }
        let audio = crate::effect_chain_nodes::BlockAudio::new(planes, 2, 256);
        produced = sandbox.process(
            &audio,
            &mut crate::midi_buffer_ops::MidiView::new(midi_state),
        );
        if produced {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        produced,
        "restored sandbox node must complete blocks again (alive={}, failure={}, recovery={})",
        sandbox.is_alive(),
        sandbox.failure_code(),
        sandbox.recovery_failed()
    );
    // And the full chain traversal still runs the restored node.
    unsafe {
        hirari_effect_chain_process(state, storage, midi_state, 120.0, std::ptr::null_mut(), 0);
    }
    unsafe {
        crate::midi_buffer_ops::hirari_midi_buffer_destroy(midi_state);
        hirari_audio_buffer_storage_destroy(storage);
        hirari_effect_chain_destroy(state);
    }
}
