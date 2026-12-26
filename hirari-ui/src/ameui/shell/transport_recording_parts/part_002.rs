

impl HirariAmeApp {


    fn finish_transport_recording(&mut self, core: &HirariCore, interruption: Option<&str>) {
        core.try_set_playing(false);
        if core.is_playing() {
            log::warn!("transport stop after recording finish did not land");
        }
        let routes = self.recording_routes.take();
        let midi_active = core.midi_recording_active();
        if routes.is_none() && !midi_active {
            return;
        }
        // MIDI commit is synchronous (one undo step in core): land it
        // before queueing the audio batch so the notes are published
        // even while audio placement prepares on its worker. Final
        // queued packets are drained first so the last played notes
        // are not stranded in the host queue.
        let midi_outcome = if midi_active {
            core.poll_midi_recording();
            let midi_track_count = core.midi_recording_track_ids().len();
            // Input quantize is read at stop time (the toggle and the
            // strength cycler are live cells): when on, the core
            // quantizes the local take inside its single commit
            // transaction, so the take stays one undo step.
            let diagnostic = match input_quantize_params(
                self.input_quantize_midi.get(),
                self.arrange_snap_division.get(),
                self.quantize_strength.get(),
            ) {
                Some((grid_beats, strength)) => {
                    core.stop_midi_recording_quantized_diagnostic_json(true, grid_beats, strength)
                }
                None => core.stop_midi_recording_diagnostic_json(true),
            };
            let (ok, committed, message, quantized, passes) =
                parse_midi_recording_diagnostic(&diagnostic);
            Some((ok, committed, message, midi_track_count, quantized, passes))
        } else {
            None
        };
        if let Some((true, committed, _, _, _, _)) = midi_outcome {
            if committed > 0 {
                self.refresh_arrange_state(core);
            }
        }
        self.recording_active.set(false);
        let Some(routes) = routes else {
            // MIDI-only finish: report the commit like an audio take.
            match midi_outcome {
                Some((true, committed, _, track_count, quantized, passes)) => {
                    let mut text = match interruption {
                        Some(reason) => format!("{reason} · kept {committed} MIDI notes"),
                        None => format!(
                            "Recorded {committed} MIDI {} on {} {}",
                            if committed == 1 { "note" } else { "notes" },
                            track_count,
                            if track_count == 1 { "track" } else { "tracks" },
                        ),
                    };
                    if quantized && committed > 0 {
                        text.push_str(" · notes quantized");
                    }
                    if passes > 1 && committed > 0 {
                        text.push_str(&format!(" · {passes} passes"));
                    }
                    self.set_transport_feedback(text);
                }
                Some((false, _, message, _, _, _)) => {
                    self.set_transport_feedback(match interruption {
                        Some(reason) => {
                            format!("{reason} · MIDI recording could not be placed: {message}")
                        }
                        None => format!("MIDI recording could not be placed: {message}"),
                    });
                }
                None => {}
            }
            return;
        };
        let input_error = core
            .poll_recording_capture()
            .err()
            .map(|error| error.to_string());
        let midi_notes = match &midi_outcome {
            Some((true, committed, _, _, _, _)) => *committed,
            _ => 0,
        };
        let midi_quantized = matches!(midi_outcome, Some((true, _, _, _, true, _)));
        let midi_passes = match &midi_outcome {
            Some((true, _, _, _, _, passes)) => *passes,
            _ => 0,
        };
        let interruption =
            interruption
                .map(str::to_owned)
                .or(input_error)
                .or_else(|| match &midi_outcome {
                    Some((false, _, message, _, _, _)) => {
                        Some(format!("MIDI recording could not be placed: {message}"))
                    }
                    _ => None,
                });
        let project = self.project_path.borrow().clone();
        let track_count = routes.len();
        match core.queue_recording_batch(routes, project) {
            Ok(batch) => {
                self.recording_processing.set(true);
                self.pending_recording = Some((
                    batch,
                    track_count,
                    interruption,
                    midi_notes,
                    midi_quantized,
                    midi_passes,
                ));
                self.set_transport_feedback("Preparing recorded audio…".to_owned());
            }
            Err(error) => self.report_recording_placement(
                core,
                Err(error),
                track_count,
                interruption,
                midi_notes,
                midi_quantized,
                midi_passes,
            ),
        }
    }

    fn poll_recording_placement(&mut self, core: &HirariCore) {
        let Some(result) = self
            .pending_recording
            .as_ref()
            .and_then(|(batch, _, _, _, _, _)| core.poll_recording_batch(batch))
        else {
            return;
        };
        let Some((_, track_count, interruption, midi_notes, midi_quantized, midi_passes)) =
            self.pending_recording.take()
        else {
            return;
        };
        self.recording_processing.set(false);
        self.report_recording_placement(
            core,
            result,
            track_count,
            interruption,
            midi_notes,
            midi_quantized,
            midi_passes,
        );
    }

    fn report_recording_placement(
        &self,
        core: &HirariCore,
        result: anyhow::Result<usize>,
        track_count: usize,
        interruption: Option<String>,
        midi_notes: usize,
        midi_quantized: bool,
        midi_passes: usize,
    ) {
        match result {
            Ok(frames) => {
                self.refresh_arrange_state(core);
                let mut message = match interruption {
                    Some(reason) => format!("{reason} · kept {frames} frames"),
                    None => format!(
                        "Recorded {} {}",
                        track_count,
                        if track_count == 1 { "track" } else { "tracks" }
                    ),
                };
                if midi_notes > 0 {
                    message.push_str(&format!(
                        " · recorded {midi_notes} MIDI {}",
                        if midi_notes == 1 { "note" } else { "notes" }
                    ));
                    if midi_quantized {
                        message.push_str(" · notes quantized");
                    }
                    if midi_passes > 1 {
                        message.push_str(&format!(" · {midi_passes} passes"));
                    }
                }
                self.set_transport_feedback(message);
            }
            Err(error) => {
                let mut status = match interruption {
                    Some(reason) => format!("{reason} · {error}"),
                    None => format!("Recording could not be placed: {error}"),
                };
                if midi_notes > 0 {
                    status.push_str(&format!(
                        " · recorded {midi_notes} MIDI {}",
                        if midi_notes == 1 { "note" } else { "notes" }
                    ));
                    if midi_quantized {
                        status.push_str(" · notes quantized");
                    }
                    if midi_passes > 1 {
                        status.push_str(&format!(" · {midi_passes} passes"));
                    }
                }
                if let Some(path) = core.recording_capture_spool_path() {
                    status.push_str(&format!(" · Take saved at {path}"));
                }
                self.set_transport_feedback(status);
            }
        }
    }

}
