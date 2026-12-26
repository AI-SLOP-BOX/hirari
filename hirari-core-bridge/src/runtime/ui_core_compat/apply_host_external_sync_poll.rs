

impl HirariCore {


    /// Polls the process-global host external-sync follower and chases
    /// its position onto the engine playhead, mirroring the manual
    /// MMC/MTC boundaries above. Delegates to the follower's own
    /// `transport_position` gate/conversion via
    /// `host_transport_position` (enabled + running + locked, engine
    /// tempo read-only — never written). Round-19 D-S1 gating:
    /// first expires a stale lock via `host_poll_external_sync_timeout`
    /// (master vanished without Stop) and stops chase playback;
    /// never chases an Internal source; auto-starts playback only on
    /// the not-chaseable→chaseable edge, so a transport the user
    /// stopped locally is never fought by later polls.
    ///
    /// Edge-state rules (round-23 S3, decided by
    /// `host_sync_poll_decision`): the edge is consumed only once
    /// the engine and a transport position are both available, so
    /// a momentarily absent engine/position loses nothing; a
    /// driverless fresh edge applies its position once and then
    /// suppresses while stopped, so manual scrubbing is not fought
    /// poll after poll; preview polls apply nothing but still track
    /// the snapshot chaseable value, and a timeout landing during
    /// preview neither stops the engine nor clears the edge, so a
    /// local stop pressed during preview is not auto-restarted
    /// after preview ends. Returns true when a position was applied.
    pub fn apply_host_external_sync_poll(&self) -> bool {
        use std::sync::atomic::Ordering;
        let preview = self.recording_preview_active();
        // Expire stale locks first; feed timestamps and this reading
        // share the hosts' monotonic since-boot epoch.
        let timed_out =
            crate::sync_transport::host_poll_external_sync_timeout(host_sync_monotonic_us());
        let snapshot = crate::sync_transport::host_external_sync_snapshot();
        let chaseable = snapshot.enabled
            && snapshot.running
            && snapshot.locked
            && snapshot.source != crate::sync_transport::SyncSource::Internal;
        // Resolve engine + position before the decision may consume
        // the edge: a poll where either is unavailable must leave
        // the edge untouched for the next poll.
        let mut resolved: Option<(&crate::AudioEngine, u64)> = None;
        let mut playing = false;
        if chaseable && !timed_out && !preview {
            if let Some(engine) = self.engine_opt() {
                if let Some(position) = crate::sync_transport::host_transport_position(
                    engine.get_sample_rate(),
                    f64::from(engine.get_tempo()),
                ) {
                    playing = engine.is_playing();
                    resolved = Some((engine, position.samples));
                }
            }
        }
        let was_chaseable = HOST_SYNC_WAS_CHASEABLE.load(Ordering::SeqCst);
        let (action, new_was) = host_sync_poll_decision(
            HostSyncPollInputs {
                timed_out,
                preview,
                chaseable,
                engine_and_position_available: resolved.is_some(),
                playing,
            },
            was_chaseable,
        );
        if let Some(was) = new_was {
            HOST_SYNC_WAS_CHASEABLE.store(was, Ordering::SeqCst);
        }
        match action {
            HostSyncPollAction::StopOnTimeout => {
                if let Some(engine) = self.engine_opt() {
                    if engine.is_playing() {
                        let _ = crate::engine_transport::try_set_playing(
                            engine,
                            engine.get_core(),
                            false,
                        );
                    }
                }
                false
            }
            HostSyncPollAction::ApplyPosition => match resolved {
                Some((engine, samples)) => {
                    engine.set_playhead(samples);
                    true
                }
                None => false,
            },
            // Fresh lock edge: chase-start like the MMC Play boundary,
            // best effort, gated inside on the audio driver running.
            // The position applies once regardless of start success;
            // the decision already stored the edge, so a failed
            // (driverless) start suppresses later stopped polls
            // instead of re-applying over manual scrubbing. Once
            // playing, the steady-state branch above keeps chasing.
            HostSyncPollAction::ChaseStartOnce => match resolved {
                Some((engine, samples)) => {
                    let _ = crate::engine_transport::try_set_playing(
                        engine,
                        engine.get_core(),
                        true,
                    );
                    engine.set_playhead(samples);
                    true
                }
                None => false,
            },
            HostSyncPollAction::SuppressBeyondEdge | HostSyncPollAction::NoOp => false,
        }
    }
    pub fn export_midi_file(&self, path: &str) -> Result<usize, String> {
        let notes = self
            .scheduled_midi_notes
            .lock()
            .map_err(|_| "MIDI note state unavailable".to_owned())?
            .clone();
        let controllers = self
            .clip_controller_events
            .lock()
            .map_err(|_| "MIDI controller state unavailable".to_owned())?
            .clone();
        let Some(engine) = self.engine_opt() else {
            return Err("audio engine unavailable".into());
        };
        let packed_tempo = self.tempo_read_events();
        if !packed_tempo.len().is_multiple_of(3) {
            return Err("native tempo map is malformed".into());
        }
        let mut tempo_map = packed_tempo
            .as_chunks::<3>()
            .0
            .iter()
            .map(|event| crate::project_contracts::TempoEventContract {
                beat: event[0],
                bpm: event[1],
                ramp: event[2] != 0.0,
            })
            .collect::<Vec<_>>();
        if tempo_map.is_empty() {
            tempo_map.push(crate::project_contracts::TempoEventContract {
                beat: 0.0,
                bpm: f64::from(engine.get_tempo()),
                ramp: false,
            });
        }
        let packed_time_signatures = self.tempo_read_signatures();
        if !packed_time_signatures.len().is_multiple_of(3) {
            return Err("native time signature map is malformed".into());
        }
        let mut time_signature_map = Vec::new();
        for event in packed_time_signatures.as_chunks::<3>().0 {
            if !event[0].is_finite()
                || !event[1].is_finite()
                || !event[2].is_finite()
                || event[1].fract() != 0.0
                || event[2].fract() != 0.0
                || event[1] < 0.0
                || event[2] < 0.0
            {
                return Err("native time signature map is invalid".into());
            }
            let time_signature = crate::project_contracts::TimeSignatureEventContract {
                beat: event[0],
                numerator: u8::try_from(event[1] as u64)
                    .map_err(|_| "native time signature numerator is out of range")?,
                denominator: u8::try_from(event[2] as u64)
                    .map_err(|_| "native time signature denominator is out of range")?,
            };
            time_signature
                .validate()
                .map_err(|error| error.to_string())?;
            time_signature_map.push(time_signature);
        }
        let mut positioned = Vec::with_capacity(notes.len());
        for note in notes {
            let end_sample = note
                .start_sample
                .checked_add(note.length_samples)
                .ok_or_else(|| "MIDI note end overflows".to_owned())?;
            positioned.push(crate::midi_file::MidiExportNote {
                start_beat: engine.samples_to_beats(note.start_sample),
                end_beat: engine.samples_to_beats(end_sample),
                note,
            });
        }
        // Clip-controller lanes are channel-less storage (the SMF
        // importer merges channels per kind), so events export on
        // channel 0 and re-import onto the same lanes.
        let positioned_controllers = controllers
            .iter()
            .map(|event| crate::midi_file::MidiExportController {
                start_beat: engine.samples_to_beats(event.sample),
                channel: 0,
                event: event.clone(),
            })
            .collect::<Vec<_>>();
        crate::midi_file::write_standard_midi_with_maps_and_controllers(
            std::path::Path::new(path),
            &positioned,
            &positioned_controllers,
            &tempo_map,
            &time_signature_map,
        )
    }
    pub fn set_midi_note_vibrato_rate_without_undo(
        &self,
        track: u32,
        pitch: u8,
        start: u64,
        rate: u16,
    ) -> bool {
        self.set_midi_note_vibrato_rate_for_region_without_undo(track, 0, pitch, start, rate)
    }

    pub fn set_midi_note_vibrato_rate_for_region_without_undo(
        &self,
        track: u32,
        region_id: u32,
        pitch: u8,
        start: u64,
        rate: u16,
    ) -> bool {
        if track == 0 || !(500..=20_000).contains(&rate) {
            return false;
        }
        let Ok(mut _pending) = self.midi_note_transaction_before.lock() else {
            return false;
        };
        let Ok(mut notes) = self.scheduled_midi_notes.lock() else {
            return false;
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return false;
        };
        let Ok(_history) = self.midi_lyric_history.lock() else {
            return false;
        };
        let _gate = crate::midi_note_edit::MidiEditGateGuard::lock();
        let Some(note) = notes.iter_mut().find(|note| {
            note.track_id == track
                && note.region_id == region_id
                && note.pitch == pitch
                && note.start_sample == start
        }) else {
            return false;
        };
        note.vibrato_rate_millihz = rate;
        rates.insert((track, region_id, pitch, start), rate);
        true
    }

}
