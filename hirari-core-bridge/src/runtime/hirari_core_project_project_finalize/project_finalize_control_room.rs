(|| {

        // Restore saved MIDI track versions with native-id remapping: track
        // ids map through native_track_ids and note region ids through
        // native_region_ids. Malformed persisted entries refuse the load.
        let mut restored_versions =
            Vec::with_capacity(document.track_versions.len());
        for entry in &document.track_versions {
            if !entry.validate() {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains an invalid track version table"
                )));
            }
            let native_track = *native_track_ids.get(&entry.track_id).ok_or_else(|| {
                rollback_error(anyhow::anyhow!(
                    "track version table references an unknown track"
                ))
            })?;
            let mut mapped = entry.clone();
            mapped.track_id = native_track;
            for version in &mut mapped.versions {
                for note in &mut version.notes {
                    note.track_id = native_track;
                    if note.region_id != 0 {
                        note.region_id = *native_region_ids.get(&note.region_id).ok_or_else(|| {
                            rollback_error(anyhow::anyhow!(
                                "track version note references an unknown region"
                            ))
                        })?;
                    }
                }
            }
            restored_versions.push(mapped);
        }
        if !self.restore_track_versions_document(restored_versions) {
            return Err(rollback_error(anyhow::anyhow!(
                "failed to restore track versions"
            )));
        }

        // Restore audio region versions with the track id remapped; snapshot
        // region ids stay internal to each version and only need consistency
        // with their own warp markers/hitpoints, while every region's
        // track_id follows the native track.
        let mut restored_audio_versions =
            Vec::with_capacity(document.audio_track_versions.len());
        for entry in &document.audio_track_versions {
            if !entry.validate() {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains an invalid audio track version table"
                )));
            }
            let native_track = *native_track_ids.get(&entry.track_id).ok_or_else(|| {
                rollback_error(anyhow::anyhow!(
                    "audio track version table references an unknown track"
                ))
            })?;
            let mut mapped = entry.clone();
            mapped.track_id = native_track;
            for version in &mut mapped.versions {
                for region in &mut version.regions {
                    region.track_id = native_track;
                }
            }
            restored_audio_versions.push(mapped);
        }
        if !self.restore_audio_track_versions_document(restored_audio_versions) {
            return Err(rollback_error(anyhow::anyhow!(
                "failed to restore audio track versions"
            )));
        }

        if !self.restore_score_system_breaks(document.score_system_breaks.clone()) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid score system breaks"
            )));
        }
        if !self.restore_score_page_breaks(document.score_page_breaks.clone()) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid score page breaks"
            )));
        }
        if !self.restore_score_publication(document.score_publication.clone()) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid score publication metadata"
            )));
        }
        if !self.restore_workspace_layouts(document.workspace_layouts.clone()) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid workspace layouts"
            )));
        }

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
