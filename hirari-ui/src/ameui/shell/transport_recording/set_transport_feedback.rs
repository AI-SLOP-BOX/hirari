

impl HirariAmeApp {

    pub(in crate::ameui) fn set_transport_feedback(&self, message: String) {
        self.transport_feedback.set(Some(message));
    }

    /// Session count-in length in bars, adopting the persisted
    /// preference over the untouched launch default (1) at the
    /// record-start sites that consume it: the session State resets
    /// each launch, so the stored preference (written by the
    /// audio-settings selector) wins over that default. A selector
    /// change persists immediately and moves the state off the
    /// default, so within a session this is a no-op after the first
    /// start and an explicit choice is never overridden.
    fn adopted_precount_bars(&self) -> u32 {
        let mut precount_bars = self.precount_bars.get().min(4);
        if precount_bars == 1 {
            if let Some(stored) = crate::settings::load_audio() {
                let stored_bars = stored.precount_bars.min(4);
                if stored_bars != precount_bars {
                    self.precount_bars.set(stored_bars);
                    precount_bars = stored_bars;
                }
            }
        }
        precount_bars
    }

    /// Records a poll-mirror parse failure and surfaces it once per
    /// distinct error: the caller keeps its last good state and the
    /// same error is not re-logged or re-shown every tick. A different
    /// error for the same source replaces the stored one and surfaces
    /// again; success clears the source via `clear_poll_mirror_error`.
    pub(in crate::ameui) fn note_poll_mirror_error(&self, source: &'static str, err: String) {
        {
            let mut errors = self.poll_mirror_errors.borrow_mut();
            if errors.get(source).is_some_and(|stored| stored == &err) {
                return;
            }
            errors.insert(source, err.clone());
        }
        log::warn!("poll mirror {source} failed: {err}; keeping last good state");
        self.set_transport_feedback(format!(
            "{source} unavailable — keeping last good state ({err})"
        ));
    }

    pub(in crate::ameui) fn clear_poll_mirror_error(&self, source: &'static str) {
        self.poll_mirror_errors.borrow_mut().remove(source);
    }

    pub(in crate::ameui) fn poll_transport_recording(&mut self, core: &HirariCore) {
        self.poll_recording_placement(core);
        let commands = std::mem::take(&mut *self.transport_commands.borrow_mut());
        for command in commands {
            match command {
                TransportCommand::Stop => self.finish_transport_recording(core, None),
                TransportCommand::TogglePlay if core.is_playing() => {
                    self.finish_transport_recording(core, None);
                }
                TransportCommand::TogglePlay => {
                    if !core.try_set_playing(true) {
                        self.set_transport_feedback(
                            "Playback needs an active audio device".to_owned(),
                        );
                    }
                }
                TransportCommand::ToggleRecord
                    if self.recording_routes.is_some() || core.midi_recording_active() =>
                {
                    self.finish_transport_recording(core, None);
                }
                TransportCommand::ToggleRecord if self.recording_processing.get() => {
                    self.set_transport_feedback("Preparing recorded audio…".to_owned());
                }
                TransportCommand::ToggleRecord if self.audio_export_busy() => {
                    self.set_transport_feedback(
                        "Finish or cancel the audio export before recording".to_owned(),
                    );
                }
                TransportCommand::ToggleRecord => {
                    let channels = core.get_audio_input_channel_count();
                    // A MIDI-only take needs no audio input; the start
                    // path below refuses when neither audio nor MIDI
                    // tracks are armed.
                    if (!core.is_audio_device_ready() || channels == 0)
                        && !has_armed_midi_track(core)
                    {
                        self.set_transport_feedback(
                            "Recording needs an active audio input".to_owned(),
                        );
                        continue;
                    }
                    if let Err(error) = self.start_transport_recording(core, channels) {
                        self.set_transport_feedback(format!("Recording could not start: {error}"));
                    } else if self.recording_routes.is_some()
                        && !core.is_playing()
                        && !core.try_set_playing(true)
                    {
                        self.finish_transport_recording(core, Some("Playback could not start"));
                    } else if self.recording_routes.is_none() && !core.is_playing() {
                        // MIDI-only capture progresses on host time even
                        // when the audio transport cannot roll; start
                        // playback best-effort for punch/cycle context.
                        let _ = core.try_set_playing(true);
                    }
                }
            }
        }
        if self.recording_routes.is_some() {
            let failure = core
                .poll_recording_capture()
                .err()
                .map(|error| error.to_string());
            if let Some(reason) = failure {
                self.finish_transport_recording(core, Some(&reason));
            } else if !core.is_playing()
                || !core.is_audio_device_ready()
                || core.get_audio_input_channel_count() == 0
            {
                self.finish_transport_recording(core, Some("Audio transport interrupted"));
            } else if core.recording_capture_auto_stop_requested() {
                self.finish_transport_recording(core, None);
            }
        }
        if core.midi_recording_active() {
            // Owns the destructive CoreMIDI drain while recording:
            // this poll runs before the MIDI LEARN poll in
            // `poll_engine`, so the learn panel sees no packets in
            // recording ticks and cannot double-consume them.
            core.poll_midi_recording();
            if core.midi_recording_auto_stop_requested() {
                self.finish_transport_recording(core, None);
            }
        }
        self.poll_live_midi_audition(core);
        self.playing.set(core.is_playing());
    }

    /// Live-audition fan-out (round-15 P1-1): when neither a recording
    /// nor the MIDI LEARN panel owns the shared CoreMIDI stream, this
    /// poll is the single drainer — it drains `poll_midi_input_json`
    /// and enqueues the channel messages to the audition target
    /// (first armed MIDI/Instrument track, else the piano-selected
    /// MIDI track), through the core wrapper's monitor gate. Runs
    /// after the recording poll above, so recording keeps first
    /// claim on the stream in recording ticks.
    ///
    /// A target change (or audition stopping) releases the previous
    /// track with all-notes-off before the new target is fed.
    /// `start_midi_input` is idempotent while the host port is open;
    /// the learn poll's `midi_input_started` flag is deliberately not
    /// touched here, so the engine poll's learn-closed branch does
    /// not stop the input out from under audition each tick (the
    /// learn panel still starts/stops its own ownership when it
    /// opens and closes).
    pub(in crate::ameui) fn poll_live_midi_audition(&mut self, core: &HirariCore) {
        let recording = self.recording_routes.is_some() || core.midi_recording_active();
        let learn_open = self.show_midi.get();
        let tracks = self.tracks.get();
        let armed_track = tracks
            .iter()
            .find(|track| track.record_armed && is_midi_audition_kind(&track.kind))
            .map(|track| track.id);
        let piano_track = self.piano_track.get();
        let selected_track = tracks
            .iter()
            .find(|track| track.id == piano_track && is_midi_audition_kind(&track.kind))
            .map(|track| track.id);
        let target = live_audition_decision(recording, learn_open, armed_track, selected_track);

        let core_key = core as *const HirariCore as usize;
        let previous = LAST_LIVE_AUDITION_TRACK.with(|last| {
            let mut slot = last.borrow_mut();
            let previous = slot
                .filter(|(key, _)| *key == core_key)
                .map(|(_, track_id)| track_id);
            *slot = target.map(|track_id| (core_key, track_id));
            previous
        });
        if let Some(release) = live_audition_release_on_switch(previous, target) {
            core.enqueue_live_midi_all_notes_off(release);
        }

        let Some(target) = target else {
            return;
        };
        if core.start_midi_input() {
            let packets = core.poll_midi_input_json();
            core.feed_live_midi_audition_json(&packets, target);
        }
    }

    /// MIDI-only record start (no audio routes): opens the core MIDI
    /// recording session on the armed MIDI/Instrument tracks. The
    /// shared record leader applies exactly as on the audio path —
    /// count-in clicks first (auto-enabling the metronome when the
    /// click is off), then pre-roll context, then capture — with the
    /// transport rolling from the leader start, the session origin
    /// there, and the punch-in at the capture anchor dropping every
    /// note before it. Independent punch and the loop cycle both
    /// apply (punch per pass, passes folding onto the cycle span).
    fn start_midi_only_transport_recording(
        &mut self,
        core: &HirariCore,
        midi_tracks: &[u32],
    ) -> Result<(), String> {
        let playhead = core.get_playhead();
        let preroll_bars = self.session_preroll_bars().min(4);
        // Independent punch pair, gated exactly like
        // `midi_transport_punch`; the raw start is the pre-roll anchor
        // (that helper clamps it to the playhead for immediate capture).
        let punch_pair = if core.is_punch_enabled() {
            match (core.punch_start_sample(), core.punch_end_sample()) {
                (Some(start), Some(end)) if start < end && playhead < end => Some((start, end)),
                _ => None,
            }
        } else {
            None
        };
        let anchor = punch_pair.map(|(start, _)| start).unwrap_or(playhead);
        // Count-in for a MIDI-only start rides the same adoption and
        // click-availability rules as the audio capture path (see
        // `start_transport_recording`): the persisted length wins
        // over the launch default, and a requested count-in with the
        // click off turns the metronome on instead of silently
        // recording without one.
        let precount_bars = self.adopted_precount_bars();
        let (metronome_auto_enabled, click_available) =
            ensure_count_in_click(core, &self.metronome_enabled, precount_bars);
        let anchor_beat = core.samples_to_beats(anchor);
        let playhead_beat = core.samples_to_beats(playhead);
        let measure_starts = arrangement_measure_starts(
            &core.get_time_signature_events(),
            (anchor_beat.max(playhead_beat) + f64::from(precount_bars + preroll_bars) * 8.0 + 8.0)
                .max(0.0) as f32,
        );
        let start_beats: Vec<f32> = measure_starts.iter().map(|start| start.beat).collect();
        let leader = record_leader(
            &start_beats,
            anchor,
            preroll_bars,
            precount_bars,
            click_available,
            |sample| core.samples_to_beats(sample),
            |beats| core.beats_to_samples(beats),
        );
        // Any leader segment (count-in clicks, then pre-roll context)
        // rolls the transport from the leader start with the session
        // origin there and capture opening at the anchor; with no
        // leader the historical playhead/punch derivation is
        // byte-identical.
        let has_leader = preroll_bars > 0 || leader.precount_frames > 0;
        let (punch_in, punch_out) = if has_leader {
            match punch_pair {
                Some((start, end)) => (Some(start), Some(end)),
                None => (Some(anchor), None),
            }
        } else {
            midi_transport_punch(core, playhead)
        };
        let cycle = midi_transport_cycle(core, playhead);
        let session_start = if has_leader {
            leader.playback_start
        } else {
            playhead
        };
        if session_start != playhead {
            core.set_playhead(session_start);
            if core.get_playhead() != session_start {
                return Err("Transport could not move to the pre-roll position".to_owned());
            }
        }
        let diagnostic = core.start_midi_recording_tracks_with_cycle_diagnostic_json(
            midi_tracks,
            session_start,
            punch_in,
            punch_out,
            cycle,
        );
        let (ok, _, message, _, _) = parse_midi_recording_diagnostic(&diagnostic);
        if !ok {
            if session_start != playhead {
                core.set_playhead(playhead);
            }
            return Err(format!("MIDI recording could not start: {message}"));
        }
        let track_count = midi_tracks.len();
        let mut feedback = format!(
            "Recording MIDI on {} {}",
            track_count,
            if track_count == 1 { "track" } else { "tracks" },
        );
        if metronome_auto_enabled {
            feedback.push_str(" · count-in click on (metronome was off)");
        } else if precount_bars > 0 && !click_available {
            feedback.push_str(" · no count-in (metronome unavailable)");
        }
        if leader.precount_frames > 0 {
            if leader.precount_truncated {
                feedback.push_str(" · count-in shortened (playhead near start)");
            } else {
                feedback.push_str(&format!(
                    " · count-in {precount_bars} bar{}",
                    if precount_bars == 1 { "" } else { "s" }
                ));
            }
        }
        if preroll_bars > 0 {
            if leader.preroll_truncated {
                feedback.push_str(" · pre-roll shortened (start near timeline start)");
            } else {
                feedback.push_str(&format!(
                    " · pre-roll {preroll_bars} bar{}",
                    if preroll_bars == 1 { "" } else { "s" }
                ));
            }
        }
        self.set_transport_feedback(feedback);
        self.recording_active.set(true);
        Ok(())
    }

    fn start_transport_recording(
        &mut self,
        core: &HirariCore,
        channels: u16,
    ) -> Result<(), String> {
        let tracks = parse_arrange_tracks(&core.get_project_layout_json(), |sample| {
            core.samples_to_beats(sample)
        });
        let midi_tracks: Vec<u32> = tracks
            .iter()
            .filter(|track| {
                track.record_armed && matches!(track.kind.as_str(), "Midi" | "MIDI" | "Instrument")
            })
            .map(|track| track.id)
            .collect();
        let uid = core.audio_input_device_uid();
        let assignments = core.audio_input_assignments();
        let mut routes = Vec::new();
        for track in tracks
            .into_iter()
            .filter(|track| track.record_armed && matches!(track.kind.as_str(), "Audio" | "Vocal"))
        {
            let route = match assignments.iter().find(|input| input.track_id == track.id) {
                Some(input) if input.is_available(&uid, channels) => input.channels.clone(),
                Some(input) => {
                    return Err(format!(
                        "Input for {} is unavailable. Connect {} or choose another input",
                        track.name,
                        input
                            .device_name
                            .as_deref()
                            .unwrap_or("the assigned device"),
                    ));
                }
                None => (0..channels.min(2)).collect(),
            };
            routes.push((track.id, route));
        }
        if routes.is_empty() {
            if midi_tracks.is_empty() {
                return Err("Arm an audio track in the arrangement or mixer".to_owned());
            }
            return self.start_midi_only_transport_recording(core, &midi_tracks);
        }
        if routes.len() > 32 {
            return Err("Arm up to 32 audio tracks".to_owned());
        }

        // Capture writes the full take to disk; this budget only caps the
        // in-memory preview retained per take.
        const PREVIEW_FRAMES: usize = 16_384;
        let cycle_start = core.cycle_start_sample();
        let cycle_end = core.cycle_end_sample();
        let playhead = core.get_playhead();
        // Independent punch locators: when punch is enabled with a complete
        // ordered pair, the punch window comes from the punch points and
        // never from the cycle range. A playhead at/past punch-out cannot
        // punch (the session rejects the window as expired), so refuse
        // instead of silently recording outside the window. When punch is
        // disabled, the cycle punch derivation below is the legacy behavior,
        // unchanged.
        let punch_range = match (core.punch_start_sample(), core.punch_end_sample()) {
            (Some(start), Some(end)) if start < end => Some((start, end)),
            _ => None,
        };
        let independent_punch = if core.is_punch_enabled() {
            match punch_range {
                Some((punch_in, punch_out)) if playhead < punch_out => Some((punch_in, punch_out)),
                Some((_, punch_out)) => {
                    return Err(format!(
                        "Playhead is at or past punch-out ({punch_out}); move before punch-out or disable punch"
                    ));
                }
                None => None,
            }
        } else {
            None
        };
        let cycle_punching = independent_punch.is_none()
            && core.is_loop_enabled()
            && cycle_start < cycle_end
            && playhead < cycle_start;
        let punching = independent_punch.is_some() || cycle_punching;
        // Adopted count-in length and click availability, shared
        // with the MIDI-only start (see `adopted_precount_bars` and
        // `ensure_count_in_click`).
        let precount_bars = self.adopted_precount_bars();
        let (metronome_auto_enabled, click_available) =
            ensure_count_in_click(core, &self.metronome_enabled, precount_bars);
        // Session pre-roll length (adopted from the persisted
        // preference by the audio-settings card; see
        // `session_preroll_bars`). Zero is the historical behavior:
        // every start below then resolves to the same transport
        // position and session calls as before pre-roll existed.
        let preroll_bars = self.session_preroll_bars().min(4);
        // Capture anchor: punch-in when punching (independent points,
        // else the legacy cycle punch), else the record position. The
        // combined leader (count-in clicks, then pre-roll context)
        // lands before this anchor; `record_leader` documents the
        // order and the truncation clamps.
        let anchor = if let Some((punch_in, _)) = independent_punch {
            punch_in
        } else if cycle_punching {
            cycle_start
        } else {
            playhead
        };
        // Meter-true spans from the engine's live meter map (the same
        // events the ruler mirror is built from), regenerated through
        // the anchor so a stale/short mirror cannot shorten them.
        let playhead_beat = core.samples_to_beats(playhead);
        let anchor_beat = core.samples_to_beats(anchor);
        let measure_starts = arrangement_measure_starts(
            &core.get_time_signature_events(),
            (playhead_beat.max(anchor_beat) + f64::from(precount_bars + preroll_bars) * 8.0 + 8.0)
                .max(0.0) as f32,
        );
        let start_beats: Vec<f32> = measure_starts.iter().map(|start| start.beat).collect();
        let leader = record_leader(
            &start_beats,
            anchor,
            preroll_bars,
            precount_bars,
            click_available,
            |sample| core.samples_to_beats(sample),
            |beats| core.beats_to_samples(beats),
        );
        let precount_frames = leader.precount_frames;
        let preroll_frames = leader.preroll_frames;
        // Near the timeline start a leader span is shortened to what
        // fits before beat zero (kept, but surfaced in the feedback
        // below instead of silently). The count-in note keeps its
        // historical gating: with no pre-roll it names only
        // non-punching starts (punching starts already roll from the
        // playhead); with pre-roll armed it names any truncation.
        let precount_truncated = leader.precount_truncated && (preroll_bars > 0 || !punching);
        // Punching starts roll from the playhead today; only an armed
        // pre-roll repositions them (to punch-in minus the leader).
        let playback_start = if preroll_bars > 0 {
            leader.playback_start
        } else {
            playhead
        };
        let track_count = routes.len();
        if let Some((punch_in, punch_out)) = independent_punch {
            // Independent punch: input before punch-in is consumed and
            // nothing outside the punch window lands in the take. The
            // cycle range and loop state play no part here. With
            // pre-roll armed the transport first repositions to the
            // leader start (count-in, then pre-roll context) and the
            // session discards everything until punch-in; without it
            // the session current sample is the playhead, as before.
            if playback_start != playhead {
                core.set_playhead(playback_start);
                if core.get_playhead() != playback_start {
                    return Err("Transport could not move to the pre-roll position".to_owned());
                }
            }
            if let Err(error) = core.start_recording_capture_with_punch(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                playback_start,
                punch_in,
                punch_out,
            ) {
                if playback_start != playhead {
                    core.set_playhead(playhead);
                }
                return Err(error.to_string());
            }
        } else if cycle_punching {
            // Cycle punch (legacy path, punch disabled): input before
            // the cycle start is consumed and nothing outside the
            // range lands in the take. Pre-roll repositions the
            // transport to the leader start exactly as the
            // independent-punch branch above.
            if playback_start != playhead {
                core.set_playhead(playback_start);
                if core.get_playhead() != playback_start {
                    return Err("Transport could not move to the pre-roll position".to_owned());
                }
            }
            if let Err(error) = core.start_recording_capture_with_punch(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                playback_start,
                cycle_start,
                cycle_end,
            ) {
                if playback_start != playhead {
                    core.set_playhead(playhead);
                }
                return Err(error.to_string());
            }
        } else if precount_frames + preroll_frames > 0 {
            // Count-in and/or pre-roll leader: rewind the transport so
            // the click bars and context run before the record
            // position, then open the take exactly at the requested
            // position and keep recording until the user stops. The
            // session discards the whole leader span either way; this
            // uses the count-in host path directly (it used to abuse
            // the punch API with a `u64::MAX` punch-out sentinel).
            let leader_frames = precount_frames + preroll_frames;
            core.set_playhead(playhead - leader_frames);
            if core.get_playhead() != playhead - leader_frames {
                return Err(if preroll_frames > 0 {
                    "Transport could not move to the pre-roll position".to_owned()
                } else {
                    "Transport could not move to the count-in position".to_owned()
                });
            }
            if let Err(error) = core.start_recording_capture_with_count_in(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                playhead,
                leader_frames,
            ) {
                // Roll the transport back so a failed leader start does
                // not strand the user at the rewound position.
                core.set_playhead(playhead);
                return Err(error.to_string());
            }
        } else {
            core.start_recording_capture(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                core.get_playhead(),
            )
            .map_err(|error| error.to_string())?;

            if core.is_loop_enabled() {
                if cycle_start < cycle_end && core.get_playhead() < cycle_end {
                    if !core.set_recording_capture_cycle_range(Some((cycle_start, cycle_end))) {
                        // `finish_transport_recording` only queues the batch
                        // when routes are registered (it takes
                        // `recording_routes`), so register them before
                        // finishing. Returning Err stops the caller from
                        // restarting playback for a recording that is being
                        // finalized instead; the queued batch still reports
                        // the interruption reason when it lands.
                        self.recording_routes = Some(routes);
                        self.recording_active.set(true);
                        self.finish_transport_recording(
                            core,
                            Some("Cycle recording range could not be applied"),
                        );
                        return Err("Cycle recording range could not be applied".to_owned());
                    }
                }
            }
        }

        // Mixed armed takes run both hosts: the audio capture above
        // and a MIDI session on the armed MIDI/Instrument tracks,
        // with the same punch window the audio take just opened.
        // Leader notes (count-in, then pre-roll) are dropped by the
        // punch-in at the capture anchor while the session origin sits
        // at the rewound transport position, matching the audio
        // leader spool.
        let mut midi_track_count = 0usize;
        if !midi_tracks.is_empty() {
            // Independent punch travels as the punch window; the loop
            // cycle travels separately so the core applies punch per
            // pass and keeps cycling past punch-out. The audio side's
            // legacy cycle punch above is unchanged (audio semantics).
            let (punch_in, punch_out) = if let Some((window_in, window_out)) = independent_punch {
                // With pre-roll armed the session origin sits at the
                // leader start and the punch opens at punch-in (the
                // audio take's anchor); without it the punch clamps to
                // the playhead exactly as before.
                if preroll_bars > 0 {
                    (Some(window_in), Some(window_out))
                } else {
                    (Some(playhead.max(window_in)), Some(window_out))
                }
            } else if cycle_punching && preroll_bars > 0 {
                // Legacy cycle punch on the MIDI side: the cycle still
                // travels separately (passes fold, punch-out never
                // auto-stops while cycling), and the punch window at
                // the cycle span drops the pre-roll segment before the
                // first pass. Punch is judged in folded coordinates,
                // so it re-applies per pass.
                (Some(cycle_start), Some(cycle_end))
            } else if (precount_frames + preroll_frames > 0) && !punching {
                (Some(playhead), None)
            } else {
                (None, None)
            };
            let cycle = midi_transport_cycle(core, playhead);
            let session_start = if punching {
                playback_start
            } else if precount_frames + preroll_frames > 0 {
                playhead - (precount_frames + preroll_frames)
            } else {
                playhead
            };
            let diagnostic = core.start_midi_recording_tracks_with_cycle_diagnostic_json(
                &midi_tracks,
                session_start,
                punch_in,
                punch_out,
                cycle,
            );
            let (ok, _, message, _, _) = parse_midi_recording_diagnostic(&diagnostic);
            if !ok {
                // Roll the audio take into its finish path (routes are
                // registered first, as in the cycle-range failure
                // above) so no capture is left running behind the UI.
                self.recording_routes = Some(routes);
                self.recording_active.set(true);
                self.finish_transport_recording(core, Some("MIDI recording could not start"));
                return Err(format!("MIDI recording could not start: {message}"));
            }
            midi_track_count = midi_tracks.len();
        }

        let mut feedback = format!(
            "Recording {} {}",
            track_count,
            if track_count == 1 { "track" } else { "tracks" },
        );
        if metronome_auto_enabled {
            feedback.push_str(" · count-in click on (metronome was off)");
        } else if precount_bars > 0 && !click_available {
            feedback.push_str(" · no count-in (metronome unavailable)");
        }
        if precount_truncated {
            feedback.push_str(" · count-in shortened (playhead near start)");
        }
        if preroll_bars > 0 {
            if leader.preroll_truncated {
                feedback.push_str(" · pre-roll shortened (start near timeline start)");
            } else {
                feedback.push_str(&format!(
                    " · pre-roll {preroll_bars} bar{}",
                    if preroll_bars == 1 { "" } else { "s" }
                ));
            }
        }
        if let Some((punch_in, punch_out)) = independent_punch {
            feedback.push_str(&format!(" · punch {punch_in}..{punch_out}"));
        }
        if midi_track_count > 0 {
            feedback.push_str(&format!(
                " · MIDI on {} {}",
                midi_track_count,
                if midi_track_count == 1 {
                    "track"
                } else {
                    "tracks"
                },
            ));
        }
        self.set_transport_feedback(feedback);
        self.recording_routes = Some(routes);
        self.recording_active.set(true);
        Ok(())
    }
}
