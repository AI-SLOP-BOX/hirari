

/// The engine's graph lock, driven by its address through the same ABI the
/// Rust edit-host sessions already use (`track_session.rs`). The mutex is the
/// engine's own, so the graph is guarded against every control-plane edit.
///
/// # Safety
/// `tracks_mutex` must be the address of the engine's `Mutex<()>`.
#[no_mangle]
pub unsafe extern "C" fn hirari_tracks_mutex_lock(tracks_mutex: *mut c_void) {
    if !tracks_mutex.is_null() {
        let mutex = unsafe { &*(tracks_mutex as *const Mutex<()>) };
        // The guard is intentionally leaked: the lock is released by the
        // matching `hirari_tracks_mutex_unlock` on the same thread, exactly as
        // the C++ `std::mutex::lock`/`unlock` pair behaved.
        std::mem::forget(mutex.lock());
    }
}

/// # Safety
/// `tracks_mutex` must be the address of the engine's `Mutex<()>` currently
/// locked by this thread.
#[no_mangle]
pub unsafe extern "C" fn hirari_tracks_mutex_unlock(tracks_mutex: *mut c_void) {
    if !tracks_mutex.is_null() {
        let mutex = unsafe { &*(tracks_mutex as *const Mutex<()>) };
        unsafe { mutex.force_unlock() };
    }
}

/// One section marker per detected arrangement section; the section length
/// travels as the event value.
unsafe extern "C" fn emit_structure_marker(context: *mut c_void, start: u64, length: u64) {
    let engine = unsafe { &*(context as *const HirariUnifiedEngine) };
    unsafe {
        crate::engine_rings::hirari_engine_event_ring_push(
            engine.handle(H_ENGINE_RINGS).cast(),
            start,
            0x50, // EVENT_TYPE_STRUCTURE_MARKER
            0,
            length as f32,
            ptr::null(),
            0,
        );
    }
    log_post(0, 0, "AI | ARRANGEMENT | SECTION_DETECTED");
}

#[path = "../engine_native_sync.rs"]
mod sync_;

#[cfg(test)]
mod aux_binding_drop_tests {
    // Engine-drop home declared here (not track_runtime_contract.rs,
    // an FFI integration test that cannot see the pub(crate) registry):
    // dropping the owning core/engine must clear its aux bindings so a
    // recycled block-state address starts empty on the next engine.
    #[test]
    fn dropping_a_core_clears_its_aux_bindings_and_a_recreated_core_starts_empty() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let engine_key = core
            .engine_opt()
            .expect("engine must exist")
            .engine_block_state();
        assert_ne!(engine_key, 0);
        crate::project_contracts::clear_aux_output_bindings_for_engine(engine_key);
        let binding = crate::project_contracts::AuxOutputBinding {
            engine_key,
            source_track_id: 101,
            plugin_index: 0,
            source_bus_index: 1,
            destination_track_id: 102,
            gain: 1.0,
        };
        assert!(crate::project_contracts::register_aux_output_binding(binding));
        assert_eq!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key),
            vec![binding]
        );

        drop(core);
        assert!(
            crate::project_contracts::aux_output_bindings_for_engine(engine_key).is_empty(),
            "engine drop must clear its aux bindings"
        );

        let recreated = crate::HirariCore::new_offline().expect("recreated core must initialize");
        let recreated_key = recreated
            .engine_opt()
            .expect("engine must exist")
            .engine_block_state();
        assert_ne!(recreated_key, 0);
        assert!(
            crate::project_contracts::aux_output_bindings_for_engine(recreated_key).is_empty(),
            "a recreated engine must not inherit bindings from a recycled address"
        );
    }
}

#[cfg(test)]
mod project_scale_gate_tests {
    #[test]
    fn set_project_scale_refuses_pairs_outside_the_shared_project_ranges() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let engine = core.engine_opt().expect("engine must exist");
        let block = engine.engine_block_state() as *mut std::ffi::c_void;
        let stored = |block: *mut std::ffi::c_void| unsafe {
            (
                crate::engine_block_host::hirari_engine_block_root_note(block),
                crate::engine_block_host::hirari_engine_block_scale_type(block),
            )
        };

        assert!(engine.set_project_scale(7, 4), "the in-range pair must be admitted");
        assert_eq!(stored(block), (7, 4));

        // Root pitch classes are 0..=11 and the scale index is the
        // `from_index` range 0..=10 (11 stays refused); a refused pair
        // must not disturb the stored pair a save would write back.
        for (root, scale_type) in [
            (-1, 4),
            (12, 4),
            (i32::MIN, 0),
            (7, -1),
            (7, 11),
            (7, i32::MAX),
        ] {
            assert!(
                !engine.set_project_scale(root, scale_type),
                "root {root} / scale {scale_type} must be refused"
            );
            assert_eq!(
                stored(block),
                (7, 4),
                "a refused pair must leave the stored scale untouched"
            );
        }

        for (root, scale_type) in [(0, 0), (11, 10), (11, 0), (0, 10)] {
            assert!(
                engine.set_project_scale(root, scale_type),
                "root {root} / scale {scale_type} at the shared bounds must be admitted"
            );
            assert_eq!(stored(block), (root, scale_type));
        }
    }
}
