

impl HirariCore {


    /// Restores a failed candidate load. The snapshot is removed only after
    /// every layer succeeds; a partial restore remains diagnosable on disk.
    pub(crate) fn restore_project_load_rollback(
        &self,
        state: &ProjectLoadRollbackState,
    ) -> anyhow::Result<()> {
        let engine = self
            .engine_opt()
            .ok_or_else(|| anyhow::anyhow!("AudioEngine is unavailable"))?;
        crate::engine_transport::set_playing(engine, engine.get_core(), false);
        if !engine.load_project(state.native_snapshot.to_string_lossy().as_ref()) {
            anyhow::bail!("native project rollback failed");
        }

        let landed_sample_rate = engine.get_sample_rate().round() as u32;
        let landed_block_size = crate::engine_config::block_frames(engine);
        if landed_sample_rate != state.sample_rate || landed_block_size != state.block_size {
            if !crate::engine_config::try_apply_config(
                engine,
                state.document.metadata.bpm,
                state.sample_rate,
                state.block_size,
            ) {
                anyhow::bail!("failed to restore audio format during project rollback");
            }
        }

        let identity_track_ids = state
            .document
            .tracks
            .iter()
            .map(|track| (track.id, track.id))
            .collect::<HashMap<_, _>>();
        let identity_error = |error: anyhow::Error| error;
        for route in &state.document.feedback_routes {
            let source_id = *identity_track_ids
                .get(&route.source_id)
                .ok_or_else(|| anyhow::anyhow!("rollback feedback source is missing"))?;
            let destination_id = *identity_track_ids
                .get(&route.destination_id)
                .ok_or_else(|| anyhow::anyhow!("rollback feedback destination is missing"))?;
            if !engine.set_feedback_route(source_id, destination_id, route.gain, true) {
                anyhow::bail!("failed to restore feedback route during project rollback");
            }
        }
        for track in &state.document.tracks {
            self.restore_project_track_expression_map(
                engine,
                track.id,
                track,
                &identity_error,
            )?;
        }
        for artifact in &state.document.freeze_artifacts {
            if !engine.restore_track_freeze_from_file(
                artifact.track_id,
                &artifact.path,
                artifact.total_samples,
                state.sample_rate,
            ) {
                anyhow::bail!(
                    "failed to restore freeze artifact for track {} during rollback",
                    artifact.track_id
                );
            }
        }

        engine.clear_vca_groups();
        for group in &state.vca_groups {
            if !engine.add_vca_group(group.id, group.gain) {
                anyhow::bail!("failed to restore VCA group during project rollback");
            }
            for track_id in &group.track_ids {
                if !engine.assign_track_to_vca(*track_id, group.id) {
                    anyhow::bail!("failed to restore VCA assignment during project rollback");
                }
            }
        }
        if state.document.cycle_enabled
            && !engine.set_cycle_range(
                state.document.cycle_start_sample,
                state.document.cycle_end_sample,
                true,
            )
        {
            anyhow::bail!("failed to restore cycle range during project rollback");
        }
        engine.set_loop(state.document.cycle_enabled);
        // The rollback document was built through the save overlay, so it
        // carries the outgoing punch points; restore them verbatim next
        // to the cycle range above.
        self.restore_punch_points(
            state.document.punch_start_sample,
            state.document.punch_end_sample,
            state.document.punch_enabled,
        );
        engine.set_metronome_enabled(state.document.metronome_enabled);
        if !crate::master_edit_host::admit_master_gain(state.document.master_gain)
            || !engine.set_master_gain(state.document.master_gain)
        {
            anyhow::bail!("failed to restore master gain during project rollback");
        }

        self.tempo_clear_events(state.document.metadata.bpm as f64);
        self.tempo_clear_signatures();
        for event in &state.document.tempo_events {
            if !self.tempo_write_event(event.beat, event.bpm, event.ramp) {
                anyhow::bail!("failed to restore tempo event during project rollback");
            }
        }
        for event in &state.document.time_signature_events {
            if !self.tempo_write_signature(event.beat, event.numerator, event.denominator) {
                anyhow::bail!("failed to restore time signature during project rollback");
            }
        }
        {
            let mut tonal = self
                .tonal
                .lock()
                .map_err(|_| anyhow::anyhow!("tonal state lock poisoned"))?;
            tonal.root_note = state.tonal_root;
            tonal.scale_type = state.tonal_scale;
            tonal.version = state.tonal_version;
        }
        // The native checkpoint already restores its exact root/scale. Do not
        // overwrite it with the Core mirror: older sessions may have diverged,
        // and rollback must reproduce both layers independently.

        let aux_ids_json = serde_json::to_string(&state.document.aux_track_ids)
            .map_err(|_| anyhow::anyhow!("Aux track metadata is malformed"))?;
        if !self.restore_aux_track_ids_json(&aux_ids_json) {
            anyhow::bail!("failed to restore Aux metadata during project rollback");
        }
        let comping_json = serde_json::to_string(&state.comping)
            .map_err(|_| anyhow::anyhow!("comping rollback state is malformed"))?;
        if !self.restore_comping_snapshot_json(&comping_json) {
            anyhow::bail!("failed to restore comping state during project rollback");
        }
        *self
            .comping_history
            .lock()
            .map_err(|_| anyhow::anyhow!("comping history lock poisoned"))? =
            state.comping_history.clone();
        *self
            .comping_redo_history
            .lock()
            .map_err(|_| anyhow::anyhow!("comping redo history lock poisoned"))? =
            state.comping_redo_history.clone();
        *self
            .chord_track
            .lock()
            .map_err(|_| anyhow::anyhow!("chord track lock poisoned"))? =
            state.document.chord_track.clone();
        {
            // Rollback restores the native binary snapshot, whose track
            // ids are the document ids captured in the rollback state,
            // so follower rows restore verbatim (no remap).
            let followers: Vec<crate::project_contracts::TrackChordFollowContract> = state
                .document
                .tracks
                .iter()
                .filter(|track| track.follow_chord_track)
                .map(|track| crate::project_contracts::TrackChordFollowContract {
                    track_id: track.id,
                    follow_chord_track: true,
                })
                .collect();
            let followers_json = serde_json::to_string(&followers)
                .map_err(|_| anyhow::anyhow!("chord-follow rollback state is malformed"))?;
            if !self.restore_chord_follow_tracks_json(&followers_json) {
                anyhow::bail!("failed to restore chord-follow state during project rollback");
            }
        }
        {
            // Same verbatim restore as chord-follow above: the capture
            // document was built through the save overlay, and rollback
            // ids are the document ids (no remap).
            let visuals: Vec<crate::project_contracts::TrackVisualContract> = state
                .document
                .tracks
                .iter()
                .filter(|track| track.color.is_some() || track.hidden)
                .map(|track| crate::project_contracts::TrackVisualContract {
                    track_id: track.id,
                    color: track.color,
                    hidden: track.hidden,
                })
                .collect();
            let visuals_json = serde_json::to_string(&visuals)
                .map_err(|_| anyhow::anyhow!("track visual rollback state is malformed"))?;
            if !self.restore_track_visuals_json(&visuals_json) {
                anyhow::bail!("failed to restore track visual state during project rollback");
            }
        }
        {
            // Same verbatim restore as visuals above (no remap): the
            // capture document's monitor modes become the mirror rows;
            // the engine push happens after the assignments restore.
            let modes: Vec<crate::project_contracts::TrackInputMonitorContract> = state
                .document
                .tracks
                .iter()
                .filter(|track| {
                    track.input_monitor_mode
                        != crate::project_contracts::INPUT_MONITOR_MODE_AUTO
                })
                .map(|track| crate::project_contracts::TrackInputMonitorContract {
                    track_id: track.id,
                    input_monitor_mode: track.input_monitor_mode,
                })
                .collect();
            let modes_json = serde_json::to_string(&modes)
                .map_err(|_| anyhow::anyhow!("input monitor mode rollback state is malformed"))?;
            if !self.restore_input_monitor_modes_json(&modes_json) {
                anyhow::bail!(
                    "failed to restore input monitor mode state during project rollback"
                );
            }
        }
        {
            // Same verbatim restore as monitor modes above (no remap):
            // the capture document's deactivation flags become the
            // mirror rows; the engine push happens after the
            // assignments restore.
            let rows: Vec<crate::project_contracts::TrackDeactivatedContract> = state
                .document
                .tracks
                .iter()
                .filter(|track| track.deactivated)
                .map(|track| crate::project_contracts::TrackDeactivatedContract {
                    track_id: track.id,
                    deactivated: true,
                })
                .collect();
            let rows_json = serde_json::to_string(&rows)
                .map_err(|_| anyhow::anyhow!("track deactivation rollback state is malformed"))?;
            if !self.restore_deactivated_tracks_json(&rows_json) {
                anyhow::bail!(
                    "failed to restore track deactivation state during project rollback"
                );
            }
        }
        *self
            .chord_history
            .lock()
            .map_err(|_| anyhow::anyhow!("chord history lock poisoned"))? =
            state.chord_history.clone();
        *self
            .chord_redo_history
            .lock()
            .map_err(|_| anyhow::anyhow!("chord redo history lock poisoned"))? =
            state.chord_redo_history.clone();
        *self
            .marker_history
            .lock()
            .map_err(|_| anyhow::anyhow!("marker history lock poisoned"))? =
            state.marker_history.clone();
        *self
            .marker_redo_history
            .lock()
            .map_err(|_| anyhow::anyhow!("marker redo history lock poisoned"))? =
            state.marker_redo_history.clone();
        *self
            .key_event_history
            .lock()
            .map_err(|_| anyhow::anyhow!("key event history lock poisoned"))? =
            state.key_event_history.clone();
        *self
            .key_event_redo_history
            .lock()
            .map_err(|_| anyhow::anyhow!("key event redo history lock poisoned"))? =
            state.key_event_redo_history.clone();
        *self
            .repeat_section_history
            .lock()
            .map_err(|_| anyhow::anyhow!("repeat section history lock poisoned"))? =
            state.repeat_section_history.clone();
        *self
            .repeat_section_redo_history
            .lock()
            .map_err(|_| anyhow::anyhow!("repeat section redo history lock poisoned"))? =
            state.repeat_section_redo_history.clone();
        *self
            .drum_lane_history
            .lock()
            .map_err(|_| anyhow::anyhow!("drum lane history lock poisoned"))? =
            state.drum_lane_history.clone();
        *self
            .drum_lane_redo_history
            .lock()
            .map_err(|_| anyhow::anyhow!("drum lane redo history lock poisoned"))? =
            state.drum_lane_redo_history.clone();
        *self
            .midi_events
            .lock()
            .map_err(|_| anyhow::anyhow!("MIDI event lock poisoned"))? =
            state.document.midi_events.clone();
        *self
            .openutau_vocals
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenUtau metadata lock poisoned"))? =
            state.document.openutau_vocals.clone();
        if !self.restore_project_audio_input_assignments(
            state.document.audio_input_assignments.clone(),
        ) {
            anyhow::bail!("failed to restore audio input assignments during project rollback");
        }
        self.push_input_monitor_modes_to_engine();
        self.push_deactivated_tracks_to_engine();
        let patterns_json = serde_json::to_string(&state.document.step_sequencer_patterns)
            .map_err(|_| anyhow::anyhow!("step-sequencer rollback state is malformed"))?;
        if !self.set_step_sequencer_patterns_json(&patterns_json) {
            anyhow::bail!("failed to restore step-sequencer patterns during project rollback");
        }
        *self
            .track_stacks
            .lock()
            .map_err(|_| anyhow::anyhow!("track stack lock poisoned"))? =
            state.document.track_stacks.clone();
        *self
            .track_stack_base_volumes
            .lock()
            .map_err(|_| anyhow::anyhow!("track stack base-volume lock poisoned"))? =
            state.track_stack_base_volumes.clone();
        let markers_json = serde_json::to_string(&state.document.markers)
            .map_err(|_| anyhow::anyhow!("marker rollback state is malformed"))?;
        if !self.restore_markers_json(&markers_json) {
            anyhow::bail!("failed to restore markers during project rollback");
        }
        let repeat_sections_json = serde_json::to_string(&state.document.repeat_sections)
            .map_err(|_| anyhow::anyhow!("repeat section rollback state is malformed"))?;
        if !self.restore_repeat_sections_json(&repeat_sections_json) {
            anyhow::bail!("failed to restore repeat sections during project rollback");
        }
        let drum_lane_names_json = serde_json::to_string(&state.document.drum_lane_names)
            .map_err(|_| anyhow::anyhow!("drum lane name rollback state is malformed"))?;
        if !self.restore_drum_lane_names_json(&drum_lane_names_json) {
            anyhow::bail!("failed to restore drum lane names during project rollback");
        }
        let key_events_json = serde_json::to_string(&state.document.key_signature_events)
            .map_err(|_| anyhow::anyhow!("key signature rollback state is malformed"))?;
        if !self.restore_key_signature_events_json(&key_events_json) {
            anyhow::bail!("failed to restore key signature events during project rollback");
        }
        let arranger_json = serde_json::to_string(&state.document.arranger_sections)
            .map_err(|_| anyhow::anyhow!("arranger rollback state is malformed"))?;
        if !self.restore_arranger_sections_json(&arranger_json) {
            anyhow::bail!("failed to restore arranger sections during project rollback");
        }
        let grooves_json = serde_json::to_string(&state.document.groove_templates)
            .map_err(|_| anyhow::anyhow!("groove rollback state is malformed"))?;
        if !self.restore_grooves_json(&grooves_json) {
            anyhow::bail!("failed to restore groove templates during project rollback");
        }
        // Restore the hitpoint mirror captured directly at capture time,
        // not the save-filtered document copy: stranded rows must return
        // verbatim so undo can re-validate them.
        *self
            .hitpoints
            .lock()
            .map_err(|_| anyhow::anyhow!("hitpoint lock poisoned"))? =
            state.hitpoints.clone();
        // Clip controller mirror restores verbatim from the direct
        // capture, for the same reason as hitpoints above.
        *self
            .clip_controller_events
            .lock()
            .map_err(|_| anyhow::anyhow!("clip controller event lock poisoned"))? =
            state.clip_controller_events.clone();
        {
            let mut endpoint = self
                .ara2_protocol
                .lock()
                .map_err(|_| anyhow::anyhow!("ARA2 state lock poisoned"))?;
            match &state.document.ara2_document {
                Some(saved) => endpoint
                    .restore_document(saved.clone())
                    .map_err(|_| anyhow::anyhow!("failed to restore ARA2 document during project rollback"))?,
                None => endpoint.unbind_document(),
            }
        }
        *self
            .macro_mappings
            .lock()
            .map_err(|_| anyhow::anyhow!("Macro mapping lock poisoned"))? =
            state.document.macro_mappings.clone();
        *self
            .midi_learn_mappings
            .lock()
            .map_err(|_| anyhow::anyhow!("MIDI mapping lock poisoned"))? =
            state.document.midi_learn_mappings.clone();
        *self
            .midi_pickup_acquired
            .lock()
            .map_err(|_| anyhow::anyhow!("MIDI pickup state lock poisoned"))? =
            state.midi_pickup_acquired.clone();
        *self
            .control_room
            .lock()
            .map_err(|_| anyhow::anyhow!("control room lock poisoned"))? =
            state.control_room.clone();
        *self
            .mix_snapshots
            .lock()
            .map_err(|_| anyhow::anyhow!("mix snapshot lock poisoned"))? =
            crate::snapshots::SnapshotOrchestrator {
                snapshots: state.mix_snapshots.clone(),
            };
        // Aux bindings restore verbatim from the direct capture (no
        // remap: rollback restores the native snapshot whose track ids
        // are the captured document ids). Clear first so candidate
        // registrations made during hydration cannot leak into the
        // restored project under the recycled ids, then re-register
        // and preallocate the staged planes the graph tap copies from;
        // a refusal bails so a silently unrouted aux bus is never
        // reported as restored.
        if state.aux_engine_key != 0 {
            crate::project_contracts::clear_aux_output_bindings_for_engine(state.aux_engine_key);
            for binding in &state.aux_output_bindings {
                if !crate::project_contracts::register_aux_output_binding(*binding) {
                    anyhow::bail!("failed to restore aux output bindings during project rollback");
                }
                crate::plugin_sandbox_host::chain::preallocate_staged_aux_planes(
                    binding.source_track_id,
                    binding.plugin_index,
                );
            }
        }

        let core = engine.get_core();
        if !unsafe {
            crate::control_room_runtime::hirari_control_room_restore(
                engine.control_room_state() as *mut std::ffi::c_void,
                &state.control_room_runtime,
            )
        } {
            anyhow::bail!("failed to restore native Control Room during project rollback");
        }
        if !unsafe {
            crate::macro_mapping::hirari_macro_control_restore(
                core.macro_control_state() as *mut std::ffi::c_void,
                &state.macro_values,
            )
        } {
            anyhow::bail!("failed to restore native macro targets during project rollback");
        }
        if !unsafe {
            crate::midi_learn::hirari_midi_learn_restore(
                core.midi_learn_state() as *mut std::ffi::c_void,
                &state.midi_learn,
            )
        } {
            anyhow::bail!("failed to restore native MIDI-learn mappings during project rollback");
        }

        // Native load and MIDI reset both clear history. Restore the checkpoint
        // only after the realtime notes and every sidecar are back in place.
        {
            let mut pending = self
                .midi_note_transaction_before
                .lock()
                .map_err(|_| anyhow::anyhow!("MIDI transaction lock poisoned"))?;
            let mut notes = self
                .scheduled_midi_notes
                .lock()
                .map_err(|_| anyhow::anyhow!("MIDI note lock poisoned"))?;
            let mut rates = self
                .midi_vibrato_rates
                .lock()
                .map_err(|_| anyhow::anyhow!("MIDI vibrato-rate lock poisoned"))?;
            let mut history = self
                .midi_lyric_history
                .lock()
                .map_err(|_| anyhow::anyhow!("MIDI history lock poisoned"))?;
            let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
            if !engine.reset_midi_project_state_locked(state.native_midi.clone(), &gate) {
                anyhow::bail!("MIDI project rollback failed");
            }
            *pending = state.midi_transaction_before.clone();
            *notes = state.midi_notes.clone();
            *rates = state.midi_rates.clone();
            *history = state.midi_lyric_history.clone();
            if !unsafe {
                crate::undo_transaction::hirari_undo_manager_restore(
                    engine.undo_state() as *mut std::ffi::c_void,
                    &state.undo,
                    &gate,
                )
            } {
                anyhow::bail!("undo history rollback failed");
            }
        }

        engine.set_playhead(state.playhead);
        if state.playing
            && !crate::engine_transport::try_set_playing(engine, engine.get_core(), true)
        {
            anyhow::bail!("failed to resume transport after project rollback");
        }
        std::fs::remove_file(&state.native_snapshot)?;
        // The native snapshot reload above recreated the sandbox
        // workers detached, so the pre-load project content is back
        // but its editors are not attached. Bump the load generation
        // so the editor-open envelope differs from the pre-load one
        // and the UI published set resets, re-attaching them.
        self.bump_load_generation();
        Ok(())
    }

}
