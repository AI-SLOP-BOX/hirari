(|| {

        let (control_room_runtime, control_room_mirror) =
            match persisted_control_room.as_ref() {
                Some(state) => crate::control_room_runtime::ControlRoomRuntimeSnapshot::from_state(
                    state,
                    native_track_ids,
                    &native_bus_track_ids,
                )
                .map_err(&rollback_error)?,
                None => (
                    crate::control_room_runtime::ControlRoomRuntimeSnapshot::default(),
                    crate::control_room::ControlRoomState::default(),
                ),
            };
        let control_room_handle = engine.control_room_state() as *mut std::ffi::c_void;
        if !unsafe {
            crate::control_room_runtime::hirari_control_room_restore(
                control_room_handle,
                &control_room_runtime,
            )
        } || !unsafe {
            crate::control_room_runtime::hirari_control_room_validate(control_room_handle)
        } {
            return Err(rollback_error(anyhow::anyhow!(
                "failed to restore Control Room runtime"
            )));
        }
        *self
            .control_room
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("control room lock poisoned")))? =
            control_room_mirror;

        // ARA activation is last and best-effort: tracks, plug-ins and
        // regions are fully restored (and the ARA2 endpoint above),
        // so binding only seeds each capable worker's session cache
        // and restarts it once. A slot that fails to bind is logged
        // and skipped — the load has already succeeded atomically and
        // must not roll back over an optional editor bridge. Nothing
        // in the UI binds on load, so without this hook no project
        // load would ever enable a worker ARA session.
        for outcome in
            self.ara2_auto_bind_loaded_project(document, native_track_ids, native_region_ids)
        {
            if outcome.bound {
                eprintln!(
                    "[hirari-ara] auto-bind track {} slot {} region {:?} restarted={}",
                    outcome.track_id, outcome.plugin_index, outcome.region_id, outcome.restarted
                );
            } else {
                eprintln!(
                    "[hirari-ara] auto-bind failed track {} slot {} code={}",
                    outcome.track_id, outcome.plugin_index, outcome.code
                );
            }
        }

        let _ = std::fs::remove_file(&rollback_path);
        Ok(())
    
})()
