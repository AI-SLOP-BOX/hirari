

impl HirariCore {

    /// Captures every project-scoped value that candidate hydration can touch.
    /// The revision fence rejects a concurrent edit instead of restoring a
    /// checkpoint assembled from two different document states.
    pub(crate) fn capture_project_load_rollback(
        &self,
        engine: &crate::AudioEngine,
        native_snapshot: PathBuf,
    ) -> anyhow::Result<ProjectLoadRollbackState> {
        let capture = (|| -> anyhow::Result<ProjectLoadRollbackState> {
            let native_revision = engine.get_project_state_revision();
            let project_revision = self.project_state_revision();
            let document = self.build_project_document_v2("rollback", engine.get_tempo())?;
            if !engine.save_project(native_snapshot.to_string_lossy().as_ref()) {
                anyhow::bail!("failed to snapshot current native project before hydration");
            }

            let comping = self
                .comping
                .lock()
                .map_err(|_| anyhow::anyhow!("comping lock poisoned"))?
                .clone();
            let comping_history = self
                .comping_history
                .lock()
                .map_err(|_| anyhow::anyhow!("comping history lock poisoned"))?
                .clone();
            let comping_redo_history = self
                .comping_redo_history
                .lock()
                .map_err(|_| anyhow::anyhow!("comping redo history lock poisoned"))?
                .clone();
            let chord_history = self
                .chord_history
                .lock()
                .map_err(|_| anyhow::anyhow!("chord history lock poisoned"))?
                .clone();
            let chord_redo_history = self
                .chord_redo_history
                .lock()
                .map_err(|_| anyhow::anyhow!("chord redo history lock poisoned"))?
                .clone();
            let marker_history = self
                .marker_history
                .lock()
                .map_err(|_| anyhow::anyhow!("marker history lock poisoned"))?
                .clone();
            let marker_redo_history = self
                .marker_redo_history
                .lock()
                .map_err(|_| anyhow::anyhow!("marker redo history lock poisoned"))?
                .clone();
            let key_event_history = self
                .key_event_history
                .lock()
                .map_err(|_| anyhow::anyhow!("key event history lock poisoned"))?
                .clone();
            let key_event_redo_history = self
                .key_event_redo_history
                .lock()
                .map_err(|_| anyhow::anyhow!("key event redo history lock poisoned"))?
                .clone();
            let repeat_section_history = self
                .repeat_section_history
                .lock()
                .map_err(|_| anyhow::anyhow!("repeat section history lock poisoned"))?
                .clone();
            let repeat_section_redo_history = self
                .repeat_section_redo_history
                .lock()
                .map_err(|_| anyhow::anyhow!("repeat section redo history lock poisoned"))?
                .clone();
            let drum_lane_history = self
                .drum_lane_history
                .lock()
                .map_err(|_| anyhow::anyhow!("drum lane history lock poisoned"))?
                .clone();
            let drum_lane_redo_history = self
                .drum_lane_redo_history
                .lock()
                .map_err(|_| anyhow::anyhow!("drum lane redo history lock poisoned"))?
                .clone();
            let track_stack_base_volumes = self
                .track_stack_base_volumes
                .lock()
                .map_err(|_| anyhow::anyhow!("track stack base-volume lock poisoned"))?
                .clone();
            let midi_pickup_acquired = self
                .midi_pickup_acquired
                .lock()
                .map_err(|_| anyhow::anyhow!("MIDI pickup state lock poisoned"))?
                .clone();
            let (tonal_root, tonal_scale, tonal_version) = {
                let tonal = self
                    .tonal
                    .lock()
                    .map_err(|_| anyhow::anyhow!("tonal state lock poisoned"))?;
                (tonal.root_note, tonal.scale_type, tonal.version)
            };
            let control_room = self
                .control_room
                .lock()
                .map_err(|_| anyhow::anyhow!("control room lock poisoned"))?
                .clone();
            let mix_snapshots = self
                .mix_snapshots
                .lock()
                .map_err(|_| anyhow::anyhow!("mix snapshot lock poisoned"))?
                .snapshots
                .clone();
            let hitpoints = self
                .hitpoints
                .lock()
                .map_err(|_| anyhow::anyhow!("hitpoint lock poisoned"))?
                .clone();
            let clip_controller_events = self
                .clip_controller_events
                .lock()
                .map_err(|_| anyhow::anyhow!("clip controller event lock poisoned"))?
                .clone();
            let aux_engine_key = engine.engine_block_state();
            let aux_output_bindings = if aux_engine_key != 0 {
                crate::project_contracts::aux_output_bindings_for_engine(aux_engine_key)
            } else {
                Vec::new()
            };
            let vca_groups = serde_json::from_str(engine.get_vca_snapshot_json().as_str())
                .map_err(|_| anyhow::anyhow!("VCA snapshot is malformed"))?;
            let sample_rate = u32::try_from(engine.get_sample_rate().round() as u64)
                .map_err(|_| anyhow::anyhow!("current sample rate is out of range"))?;
            let block_size = crate::engine_config::block_frames(engine);
            let playhead = engine.get_playhead();
            let playing = engine.is_playing();

            let core = engine.get_core();
            let macro_values = unsafe {
                crate::macro_mapping::hirari_macro_control_snapshot(
                    core.macro_control_state() as *const std::ffi::c_void,
                )
            }
            .ok_or_else(|| anyhow::anyhow!("failed to snapshot native macro targets"))?;
            let midi_learn = unsafe {
                crate::midi_learn::hirari_midi_learn_snapshot(
                    core.midi_learn_state() as *const std::ffi::c_void,
                )
            }
            .ok_or_else(|| anyhow::anyhow!("failed to snapshot native MIDI-learn mappings"))?;
            let control_room_runtime = unsafe {
                crate::control_room_runtime::hirari_control_room_snapshot(
                    engine.control_room_state() as *mut std::ffi::c_void,
                )
            }
            .ok_or_else(|| anyhow::anyhow!("failed to snapshot native Control Room"))?;

            let (
                native_midi,
                midi_notes,
                midi_rates,
                midi_transaction_before,
                midi_lyric_history,
                undo,
            ) = {
                let pending = self
                    .midi_note_transaction_before
                    .lock()
                    .map_err(|_| anyhow::anyhow!("MIDI transaction lock poisoned"))?;
                let notes = self
                    .scheduled_midi_notes
                    .lock()
                    .map_err(|_| anyhow::anyhow!("MIDI note lock poisoned"))?;
                let rates = self
                    .midi_vibrato_rates
                    .lock()
                    .map_err(|_| anyhow::anyhow!("MIDI vibrato-rate lock poisoned"))?;
                let history = self
                    .midi_lyric_history
                    .lock()
                    .map_err(|_| anyhow::anyhow!("MIDI history lock poisoned"))?;
                let _gate = crate::midi_note_edit::MidiEditGateGuard::lock();
                let native_midi = engine
                    .midi_notes_snapshot_checked()
                    .ok_or_else(|| anyhow::anyhow!("failed to snapshot current MIDI notes"))?;
                let undo = unsafe {
                    crate::undo_transaction::hirari_undo_manager_snapshot(
                        engine.undo_state() as *const std::ffi::c_void,
                    )
                }
                .ok_or_else(|| anyhow::anyhow!("failed to snapshot undo history"))?;
                (
                    native_midi,
                    notes.clone(),
                    rates.clone(),
                    pending.clone(),
                    history.clone(),
                    undo,
                )
            };

            if engine.get_project_state_revision() != native_revision
                || self.project_state_revision() != project_revision
            {
                anyhow::bail!("project changed while rollback state was being captured");
            }
            Ok(ProjectLoadRollbackState {
                document,
                native_snapshot: native_snapshot.clone(),
                native_midi,
                midi_notes,
                midi_rates,
                midi_transaction_before,
                midi_lyric_history,
                undo,
                comping,
                comping_history,
                comping_redo_history,
                chord_history,
                chord_redo_history,
                marker_history,
                marker_redo_history,
                key_event_history,
                key_event_redo_history,
                repeat_section_history,
                repeat_section_redo_history,
                drum_lane_history,
                drum_lane_redo_history,
                track_stack_base_volumes,
                midi_pickup_acquired,
                tonal_root,
                tonal_scale,
                tonal_version,
                playhead,
                playing,
                sample_rate,
                block_size,
                vca_groups,
                macro_values,
                midi_learn,
                control_room_runtime,
                control_room,
                mix_snapshots,
                hitpoints,
                clip_controller_events,
                aux_engine_key,
                aux_output_bindings,
            })
        })();
        if capture.is_err() {
            let _ = std::fs::remove_file(&native_snapshot);
        }
        capture
    }
}
