fn remap_project_target_instance_id(
    target_instance_id: &str,
    native_track_ids: &std::collections::HashMap<u32, u32>,
) -> anyhow::Result<String> {
    if target_instance_id.starts_with("macro:") {
        return Ok(target_instance_id.to_owned());
    }
    let Some((persisted_track_id, slot_index)) =
        parse_plugin_instance_id(target_instance_id)
    else {
        anyhow::bail!("project mapping targets an invalid plugin instance");
    };
    let Some(native_track_id) = native_track_ids.get(&persisted_track_id).copied() else {
        anyhow::bail!("project mapping targets an unknown track");
    };
    Ok(format!("track:{native_track_id}:slot:{slot_index}"))
}

impl HirariCore {
    fn finalize_loaded_project<F>(
        &self,
        document: &ProjectDocument,
        engine: &crate::AudioEngine,
        native_track_ids: &std::collections::HashMap<u32, u32>,
        native_region_ids: &std::collections::HashMap<u32, u32>,
        rollback_path: &std::path::Path,
        persisted_control_room: Option<crate::control_room::ControlRoomState>,
        rollback_error: F,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &LoadProgress,
    ) -> anyhow::Result<()>
    where
        F: Fn(anyhow::Error) -> anyhow::Error,
    {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(rollback_error(anyhow::anyhow!("project load cancelled")));
        }
        progress.bump();
        if (engine.get_sample_rate() - document.sample_rate).abs() > 0.5 {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded engine sample rate differs from project"
            )));
        }
        // Restore the range even when looping is off. The old path only set it
        // for an enabled cycle, so a disabled selection was replaced by the
        // engine's previous range and then written back on the next save.
        if document.cycle_start_sample < document.cycle_end_sample {
            if !engine.set_cycle_range(
                document.cycle_start_sample,
                document.cycle_end_sample,
                document.cycle_enabled,
            ) {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains an invalid cycle range"
                )));
            }
        } else {
            engine.set_loop(false);
        }
        // Punch points restore unconditionally (including unset/disabled,
        // which clears a previous project's points), mirroring the cycle
        // range restore above; samples need no native-id remap.
        self.restore_punch_points(
            document.punch_start_sample,
            document.punch_end_sample,
            document.punch_enabled,
        );
        engine.set_metronome_enabled(document.metronome_enabled);
        if !crate::master_edit_host::admit_master_gain(document.master_gain)
            || !engine.set_master_gain(document.master_gain)
        {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains an invalid master gain"
            )));
        }

        // Every persisted reference is translated once, before either the
        // realtime snapshot or its authoring mirror is published.
        let loaded_notes = document
            .midi_notes
            .iter()
            .map(|note| {
                let track_id = *native_track_ids.get(&note.track_id).ok_or_else(|| {
                    rollback_error(anyhow::anyhow!("MIDI note references an unknown track"))
                })?;
                let region_id = if note.region_id == 0 {
                    0
                } else {
                    *native_region_ids.get(&note.region_id).ok_or_else(|| {
                        rollback_error(anyhow::anyhow!("MIDI note references an unknown region"))
                    })?
                };
                let mut mapped = note.clone();
                mapped.track_id = track_id;
                mapped.region_id = region_id;
                Ok(mapped)
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let packed_midi_notes = loaded_notes
            .iter()
            .flat_map(|note| {
                [
                    u64::from(note.track_id),
                    u64::from(note.pitch),
                    u64::from(note.velocity),
                    u64::from(note.midi_channel),
                    note.start_sample,
                    note.length_samples,
                    u64::from(note.probability),
                    u64::from(note.region_id),
                    u64::from(note.articulation),
                    u64::from(note.volta),
                ]
            })
            .collect();

        engine.clear_vca_groups();
        for group in &document.vca_groups {
            if !engine.add_vca_group(group.id, group.gain) {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains an invalid VCA group"
                )));
            }
            for track_id in &group.track_ids {
                let Some(native_track_id) = native_track_ids.get(track_id).copied() else {
                    return Err(rollback_error(anyhow::anyhow!(
                        "loaded VCA group references an unknown track"
                    )));
                };
                if !engine.assign_track_to_vca(native_track_id, group.id) {
                    return Err(rollback_error(anyhow::anyhow!(
                        "loaded project contains an invalid VCA track assignment"
                    )));
                }
            }
        }

        let mut restored_comping = crate::comping::CompingOrchestrator::new();
        for take in &document.comp_takes {
            let mut regions = Vec::with_capacity(take.regions.len());
            for region in &take.regions {
                let Some(track_id) = native_track_ids.get(&region.track_id).copied() else {
                    return Err(rollback_error(anyhow::anyhow!(
                        "loaded comp take references an unknown track"
                    )));
                };
                // Lane binding (batch 420): region 0 is the
                // track-scoped MIDI lane sentinel — no native region
                // to remap or owner-check; the track must still exist.
                if take.lane && region.region_id == 0 {
                    regions.push(crate::comping::TakeRegion {
                        track_id,
                        region_id: 0,
                    });
                    continue;
                }
                let Some(region_id) = native_region_ids.get(&region.region_id).copied() else {
                    return Err(rollback_error(anyhow::anyhow!(
                        "loaded comp take references an unknown region"
                    )));
                };
                let owner_matches = document
                    .regions
                    .iter()
                    .find(|candidate| candidate.id == region.region_id)
                    .is_some_and(|candidate| candidate.track_id == region.track_id);
                if !owner_matches {
                    return Err(rollback_error(anyhow::anyhow!(
                        "loaded comp take region belongs to a different track"
                    )));
                }
                regions.push(crate::comping::TakeRegion {
                    track_id,
                    region_id,
                });
            }
            restored_comping.add_take(crate::comping::Take {
                id: take.id,
                name: take.name.clone(),
                start_sample: take.start_sample,
                end_sample: take.end_sample,
                regions,
                lane: take.lane,
            });
        }
        restored_comping.set_segments(
            document
                .comp_segments
                .iter()
                .map(|segment| crate::comping::CompSegment {
                    take_id: segment.take_id,
                    start: segment.start_sample,
                    len: segment.length_samples,
                    crossfade_samples: segment.crossfade_samples,
                })
                .collect(),
        );
        if !restored_comping.audit_comping() {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid comping state"
            )));
        }
        let comping_json = serde_json::to_string(&restored_comping)
            .map_err(|error| rollback_error(anyhow::anyhow!(error)))?;
        if !self.restore_comping_snapshot_json(&comping_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "failed to restore project comping state"
            )));
        }

        *self
            .chord_track
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("chord track lock poisoned")))? =
            document.chord_track.clone();
        {
            let mut followers: Vec<crate::project_contracts::TrackChordFollowContract> =
                Vec::new();
            for track in &document.tracks {
                if track.follow_chord_track {
                    let native_id = *native_track_ids.get(&track.id).ok_or_else(|| {
                        rollback_error(anyhow::anyhow!(
                            "chord-follow track references an unknown track"
                        ))
                    })?;
                    followers.push(crate::project_contracts::TrackChordFollowContract {
                        track_id: native_id,
                        follow_chord_track: true,
                    });
                }
            }
            let followers_json = serde_json::to_string(&followers).map_err(|error| {
                rollback_error(anyhow::anyhow!(
                    "chord-follow snapshot serialization failed: {error}"
                ))
            })?;
            if !self.restore_chord_follow_tracks_json(&followers_json) {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains invalid chord-follow state"
                )));
            }
        }
        {
            let mut visuals: Vec<crate::project_contracts::TrackVisualContract> = Vec::new();
            for track in &document.tracks {
                if track.color.is_some() || track.hidden {
                    let native_id = *native_track_ids.get(&track.id).ok_or_else(|| {
                        rollback_error(anyhow::anyhow!(
                            "track visual track references an unknown track"
                        ))
                    })?;
                    visuals.push(crate::project_contracts::TrackVisualContract {
                        track_id: native_id,
                        color: track.color,
                        hidden: track.hidden,
                    });
                }
            }
            let visuals_json = serde_json::to_string(&visuals).map_err(|error| {
                rollback_error(anyhow::anyhow!(
                    "track visual snapshot serialization failed: {error}"
                ))
            })?;
            if !self.restore_track_visuals_json(&visuals_json) {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains invalid track visual state"
                )));
            }
        }
        {
            // Monitor modes restore into the mirror here; the engine
            // push happens after the audio-input assignments below so
            // each track's focus pair can follow its assignment.
            let mut modes: Vec<crate::project_contracts::TrackInputMonitorContract> =
                Vec::new();
            for track in &document.tracks {
                if track.input_monitor_mode
                    != crate::project_contracts::INPUT_MONITOR_MODE_AUTO
                {
                    let native_id = *native_track_ids.get(&track.id).ok_or_else(|| {
                        rollback_error(anyhow::anyhow!(
                            "input monitor mode references an unknown track"
                        ))
                    })?;
                    modes.push(crate::project_contracts::TrackInputMonitorContract {
                        track_id: native_id,
                        input_monitor_mode: track.input_monitor_mode,
                    });
                }
            }
            let modes_json = serde_json::to_string(&modes).map_err(|error| {
                rollback_error(anyhow::anyhow!(
                    "input monitor mode snapshot serialization failed: {error}"
                ))
            })?;
            if !self.restore_input_monitor_modes_json(&modes_json) {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains invalid input monitor mode state"
                )));
            }
        }
        {
            // Deactivation flags restore into the mirror here (native-id
            // remapped, like monitor modes above); the engine push
            // happens next to the monitor-mode push below. Fresh
            // runtimes start active, so only deactivated tracks get a
            // row and a push.
            let mut rows: Vec<crate::project_contracts::TrackDeactivatedContract> =
                Vec::new();
            for track in &document.tracks {
                if track.deactivated {
                    let native_id = *native_track_ids.get(&track.id).ok_or_else(|| {
                        rollback_error(anyhow::anyhow!(
                            "track deactivation references an unknown track"
                        ))
                    })?;
                    rows.push(crate::project_contracts::TrackDeactivatedContract {
                        track_id: native_id,
                        deactivated: true,
                    });
                }
            }
            let rows_json = serde_json::to_string(&rows).map_err(|error| {
                rollback_error(anyhow::anyhow!(
                    "track deactivation snapshot serialization failed: {error}"
                ))
            })?;
            if !self.restore_deactivated_tracks_json(&rows_json) {
                return Err(rollback_error(anyhow::anyhow!(
                    "loaded project contains invalid track deactivation state"
                )));
            }
        }
        *self
            .midi_events
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("MIDI event lock poisoned")))? =
            document.midi_events.clone();
        *self
            .openutau_vocals
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("OpenUtau metadata lock poisoned")))? =
            document.openutau_vocals.clone();

        let loaded_patterns = document
            .step_sequencer_patterns
            .iter()
            .map(|pattern| {
                let track_id = *native_track_ids.get(&pattern.track_id).ok_or_else(|| {
                    rollback_error(anyhow::anyhow!(
                        "step-sequencer pattern references an unknown track"
                    ))
                })?;
                let region_id = if pattern.region_id == 0 {
                    0
                } else {
                    *native_region_ids.get(&pattern.region_id).ok_or_else(|| {
                        rollback_error(anyhow::anyhow!(
                            "step-sequencer pattern references an unknown region"
                        ))
                    })?
                };
                Ok(crate::project::StepSequencerPatternContract {
                    track_id,
                    region_id,
                    ..*pattern
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let patterns_json = serde_json::to_string(&loaded_patterns).map_err(|error| {
            rollback_error(anyhow::anyhow!(
                "step-sequencer snapshot serialization failed: {error}"
            ))
        })?;
        if !self.set_step_sequencer_patterns_json(&patterns_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid step-sequencer state"
            )));
        }

        let loaded_audio_inputs = document
            .audio_input_assignments
            .iter()
            .map(|assignment| {
                let track_id = *native_track_ids.get(&assignment.track_id).ok_or_else(|| {
                    rollback_error(anyhow::anyhow!(
                        "audio input assignment references an unknown track"
                    ))
                })?;
                Ok(crate::project::TrackAudioInputAssignment {
                    track_id,
                    ..assignment.clone()
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        if !self.restore_project_audio_input_assignments(loaded_audio_inputs) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid audio input assignments"
            )));
        }
        self.push_input_monitor_modes_to_engine();
        self.push_deactivated_tracks_to_engine();

        let mut loaded_stacks = document.track_stacks.clone();
        for stack in &mut loaded_stacks {
            for member_id in &mut stack.member_track_ids {
                *member_id = *native_track_ids.get(member_id).ok_or_else(|| {
                    rollback_error(anyhow::anyhow!(
                        "loaded track stack references an unknown track"
                    ))
                })?;
            }
            stack.member_track_ids.sort_unstable();
            stack.member_track_ids.dedup();
        }
        let loaded_stack_bases = document
            .track_stack_base_volumes
            .iter()
            .map(|base| {
                let track_id = *native_track_ids.get(&base.track_id).ok_or_else(|| {
                    rollback_error(anyhow::anyhow!(
                        "Track Stack baseline references an unknown track"
                    ))
                })?;
                Ok(crate::project_contracts::TrackStackBaseVolumeContract {
                    track_id,
                    base_volume: base.base_volume,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        if !self.restore_project_track_stacks(loaded_stacks, loaded_stack_bases) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid track stack state"
            )));
        }

        let markers_json = serde_json::to_string(&document.markers).map_err(|error| {
            rollback_error(anyhow::anyhow!(
                "marker snapshot serialization failed: {error}"
            ))
        })?;
        if !self.restore_markers_json(&markers_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid arrangement markers"
            )));
        }
        let repeat_sections_json = serde_json::to_string(&document.repeat_sections).map_err(|error| {
            rollback_error(anyhow::anyhow!(
                "repeat section snapshot serialization failed: {error}"
            ))
        })?;
        if !self.restore_repeat_sections_json(&repeat_sections_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid repeat sections"
            )));
        }
        let drum_lane_names_json =
            serde_json::to_string(&document.drum_lane_names).map_err(|error| {
                rollback_error(anyhow::anyhow!(
                    "drum lane name snapshot serialization failed: {error}"
                ))
            })?;
        if !self.restore_drum_lane_names_json(&drum_lane_names_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid drum lane names"
            )));
        }
        let key_events_json =
            serde_json::to_string(&document.key_signature_events).map_err(|error| {
                rollback_error(anyhow::anyhow!(
                    "key signature event serialization failed: {error}"
                ))
            })?;
        if !self.restore_key_signature_events_json(&key_events_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid key signature events"
            )));
        }

        let arranger_json = serde_json::to_string(&document.arranger_sections).map_err(|error| {
            rollback_error(anyhow::anyhow!(
                "arranger section snapshot serialization failed: {error}"
            ))
        })?;
        if !self.restore_arranger_sections_json(&arranger_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid arranger sections"
            )));
        }

        let grooves_json = serde_json::to_string(&document.groove_templates).map_err(|error| {
            rollback_error(anyhow::anyhow!(
                "groove template snapshot serialization failed: {error}"
            ))
        })?;
        if !self.restore_grooves_json(&grooves_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid groove templates"
            )));
        }

        let loaded_hitpoints = document
            .hitpoints
            .iter()
            .map(|hitpoint| {
                let region_id = *native_region_ids
                    .get(&hitpoint.region_id)
                    .ok_or_else(|| {
                        rollback_error(anyhow::anyhow!(
                            "hitpoint references an unknown region"
                        ))
                    })?;
                Ok(crate::project_contracts::HitpointContract {
                    region_id,
                    ..hitpoint.clone()
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let hitpoints_json = serde_json::to_string(&loaded_hitpoints).map_err(|error| {
            rollback_error(anyhow::anyhow!(
                "hitpoint snapshot serialization failed: {error}"
            ))
        })?;
        if !self.restore_hitpoints_json(&hitpoints_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid hitpoints"
            )));
        }

        // Clip controller events follow the hitpoint precedent exactly:
        // every persisted track/region id is remapped to the fresh
        // native graph and an unknown id is a load error (with
        // rollback), never a silent skip. Region 0 stays track-scoped.
        let loaded_clip_controller_events = document
            .clip_controller_events
            .iter()
            .map(|event| {
                let track_id = *native_track_ids.get(&event.track_id).ok_or_else(|| {
                    rollback_error(anyhow::anyhow!(
                        "clip controller event references an unknown track"
                    ))
                })?;
                let region_id = if event.region_id == 0 {
                    0
                } else {
                    *native_region_ids.get(&event.region_id).ok_or_else(|| {
                        rollback_error(anyhow::anyhow!(
                            "clip controller event references an unknown region"
                        ))
                    })?
                };
                Ok(crate::project_contracts::ClipControllerEventContract {
                    track_id,
                    region_id,
                    ..*event
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let clip_controller_events_json =
            serde_json::to_string(&loaded_clip_controller_events).map_err(|error| {
                rollback_error(anyhow::anyhow!(
                    "clip controller event snapshot serialization failed: {error}"
                ))
            })?;
        if !self.restore_clip_controller_events_json(&clip_controller_events_json) {
            return Err(rollback_error(anyhow::anyhow!(
                "loaded project contains invalid clip controller events"
            )));
        }

        {
            let mut endpoint = self
                .ara2_protocol
                .lock()
                .map_err(|_| rollback_error(anyhow::anyhow!("ARA2 state lock poisoned")))?;
            match &document.ara2_document {
                Some(saved) => endpoint
                    .restore_document(saved.clone())
                    .map_err(|error| rollback_error(anyhow::anyhow!(error)))?,
                None => endpoint.unbind_document(),
            }
        }

        let loaded_macro_mappings = document
            .macro_mappings
            .iter()
            .map(|mapping| {
                let mut mapped = mapping.clone();
                mapped.target_instance_id = remap_project_target_instance_id(
                    &mapping.target_instance_id,
                    native_track_ids,
                )
                .map_err(&rollback_error)?;
                Ok(mapped)
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        *self
            .macro_mappings
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("Macro mapping lock poisoned")))? =
            loaded_macro_mappings;

        let loaded_midi_learn_mappings = document
            .midi_learn_mappings
            .iter()
            .map(|mapping| {
                let mut mapped = mapping.clone();
                mapped.target_instance_id = remap_project_target_instance_id(
                    &mapping.target_instance_id,
                    native_track_ids,
                )
                .map_err(&rollback_error)?;
                Ok(mapped)
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        *self
            .midi_learn_mappings
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("MIDI mapping lock poisoned")))? =
            loaded_midi_learn_mappings;
        let mut macro_values = [0.0; crate::macro_mapping::MAX_MACROS];
        for (index, value) in document.macro_values.iter().copied().enumerate() {
            macro_values[index] = value;
        }
        if !unsafe {
            crate::macro_mapping::hirari_macro_control_restore(
                engine.get_core().macro_control_state() as *mut std::ffi::c_void,
                &macro_values,
            )
        } {
            return Err(rollback_error(anyhow::anyhow!(
                "failed to restore project Macro control values"
            )));
        }
        // Hardware pickup must be reacquired after hydration; otherwise a
        // controller could jump a restored parameter on its first message.
        self.midi_pickup_acquired
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("MIDI pickup state lock poisoned")))?
            .clear();

        // Publish the loaded realtime snapshot, replace every authoring mirror,
        // and clear history in one gate-held operation. The native mapping
        // stores stay empty: Core owns the complete persisted mapping contract
        // and applying the same CC in both layers would move parameters twice.
        let midi_reset = (|| -> anyhow::Result<()> {
            let loaded_rates = loaded_notes
                .iter()
                .map(|note| {
                    (
                        (note.track_id, note.region_id, note.pitch, note.start_sample),
                        note.vibrato_rate_millihz,
                    )
                })
                .collect();
            let Ok(mut pending) = self.midi_note_transaction_before.lock() else {
                return Err(anyhow::anyhow!("MIDI transaction lock poisoned"));
            };
            let Ok(mut notes) = self.scheduled_midi_notes.lock() else {
                return Err(anyhow::anyhow!("MIDI note lock poisoned"));
            };
            let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
                return Err(anyhow::anyhow!("MIDI vibrato-rate lock poisoned"));
            };
            let Ok(mut history) = self.midi_lyric_history.lock() else {
                return Err(anyhow::anyhow!("MIDI history lock poisoned"));
            };
            let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
            if !engine.reset_midi_project_state_locked(packed_midi_notes, &gate) {
                return Err(anyhow::anyhow!("failed to reset loaded MIDI project state"));
            }
            pending.take();
            *notes = loaded_notes;
            *rates = loaded_rates;
            history.clear();
            Ok(())
        })();
        if let Err(error) = midi_reset {
            return Err(rollback_error(error));
        }

        *self
            .chord_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("chord history lock poisoned")))? =
            Vec::new();
        *self
            .chord_redo_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("chord redo history lock poisoned")))? =
            Vec::new();
        *self
            .marker_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("marker history lock poisoned")))? =
            Vec::new();
        *self
            .marker_redo_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("marker redo history lock poisoned")))? =
            Vec::new();
        *self
            .comping_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("comping history lock poisoned")))? =
            Vec::new();
        *self
            .comping_redo_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("comping redo history lock poisoned")))? =
            Vec::new();
        *self
            .key_event_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("key event history lock poisoned")))? =
            Vec::new();
        *self
            .key_event_redo_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("key event redo history lock poisoned")))? =
            Vec::new();
        *self
            .repeat_section_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("repeat section history lock poisoned")))? =
            Vec::new();
        *self
            .repeat_section_redo_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("repeat section redo history lock poisoned")))? =
            Vec::new();
        *self
            .drum_lane_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("drum lane history lock poisoned")))? =
            Vec::new();
        *self
            .drum_lane_redo_history
            .lock()
            .map_err(|_| rollback_error(anyhow::anyhow!("drum lane redo history lock poisoned")))? =
            Vec::new();

        // Validation accepts bus labels case-insensitively; the Control Room
        // Cue bus check must match so a validly-cased document cannot fail.
        let native_bus_track_ids = document
            .tracks
            .iter()
            .filter(|track| {
                track.track_type.eq_ignore_ascii_case("Bus")
                    || track.track_type.eq_ignore_ascii_case("Aux")
            })
            .filter_map(|track| native_track_ids.get(&track.id).copied())
            .collect();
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
    }
}
