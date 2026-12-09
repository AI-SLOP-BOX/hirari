use crate::ameui::*;

/// Meter-true count-in span: how many beats of clicks run before a
/// record start, and whether the timeline start cut it short.
///
/// The span covers `bars` measure segments ending at the playhead,
/// measured between real measure starts (the ruler's meter map), so a
/// bar of 3/4 counts 3 beats and a bar of 6/8 counts 3 quarter-note
/// beats — never the old flat `bars * 4`. When the playhead sits
/// mid-bar the final segment is partial (the count-in starts at that
/// bar's downbeat); when the playhead sits exactly on a barline the
/// final segment is the whole bar ending there. `truncated` is set
/// when fewer than `bars` segments exist before the playhead, i.e.
/// the walk clamped at the first measure instead of silently
/// shortening the count-in.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PrecountSpan {
    beats: f64,
    truncated: bool,
}

fn precount_span(measure_start_beats: &[f32], playhead_beat: f64, bars: u32) -> PrecountSpan {
    if bars == 0 || !playhead_beat.is_finite() || playhead_beat <= 0.0 {
        return PrecountSpan {
            beats: 0.0,
            truncated: false,
        };
    }
    if measure_start_beats.is_empty() {
        // No meter map at all: the pre-meter-map fallback (4/4 bars).
        return PrecountSpan {
            beats: f64::from(bars) * 4.0,
            truncated: false,
        };
    }
    // The segment ending at the playhead: the last measure start
    // strictly before it (or the first start, when the playhead is in
    // the opening bar). A playhead exactly on a barline therefore
    // counts the bar that ends there as its final segment.
    const EPSILON: f64 = 1e-6;
    let end_index = measure_start_beats
        .iter()
        .rposition(|start| f64::from(*start) < playhead_beat - EPSILON)
        .unwrap_or(0);
    let available_segments = (end_index + 1) as u32;
    let start_index = end_index + 1 - available_segments.min(bars) as usize;
    let start_beat = f64::from(measure_start_beats[start_index.min(measure_start_beats.len() - 1)]);
    PrecountSpan {
        beats: (playhead_beat - start_beat).max(0.0),
        truncated: available_segments < bars,
    }
}

/// Whether a record start with a count-in must switch the click on.
/// The count-in selector is offered unconditionally, but clicks only
/// sound with the metronome enabled (engine-owned, persisted in the
/// project document), so bars > 0 with the click off auto-enables it
/// instead of silently recording without a count-in.
fn should_auto_enable_metronome(precount_bars: u32, metronome_enabled: bool) -> bool {
    precount_bars > 0 && !metronome_enabled
}

impl HirariAmeApp {
    pub(in crate::ameui) fn set_transport_feedback(&self, message: String) {
        self.transport_feedback.set(Some(message));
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
                TransportCommand::ToggleRecord if self.recording_routes.is_some() => {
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
                    if !core.is_audio_device_ready() || channels == 0 {
                        self.set_transport_feedback(
                            "Recording needs an active audio input".to_owned(),
                        );
                        continue;
                    }
                    if let Err(error) = self.start_transport_recording(core, channels) {
                        self.set_transport_feedback(format!("Recording could not start: {error}"));
                    } else if !core.is_playing() && !core.try_set_playing(true) {
                        self.finish_transport_recording(core, Some("Playback could not start"));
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
        self.playing.set(core.is_playing());
    }

    fn start_transport_recording(
        &mut self,
        core: &HirariCore,
        channels: u16,
    ) -> Result<(), String> {
        let tracks = parse_arrange_tracks(&core.get_project_layout_json(), |sample| {
            core.samples_to_beats(sample)
        });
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
            return Err("Arm an audio track in the arrangement or mixer".to_owned());
        }
        if routes.len() > 32 {
            return Err("Arm up to 32 audio tracks".to_owned());
        }

        // Capture writes the full take to disk; this budget only caps the
        // in-memory preview retained per take.
        const PREVIEW_FRAMES: usize = 16_384;
        let cycle_start = core.cycle_start_sample();
        let cycle_end = core.cycle_end_sample();
        let punching =
            core.is_loop_enabled() && cycle_start < cycle_end && core.get_playhead() < cycle_start;
        let playhead = core.get_playhead();
        // Adopt the persisted count-in length over the untouched
        // launch default (1): the session State resets each launch,
        // so the stored preference (written by the audio-settings
        // selector) wins over that default here, at the one site that
        // consumes it. A selector change persists immediately and
        // moves the state off the default, so within a session this
        // is a no-op and an explicit choice is never overridden.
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
        // Count-in with the click off used to silently become zero
        // frames. The metronome toggle is engine-owned (and persisted
        // with the project), so enable it for the count-in and verify
        // by re-reading — `set_metronome_enabled` is void, the same
        // checked pattern the transport metronome button uses. The
        // click stays on afterwards; the start feedback names it.
        let mut metronome_auto_enabled = false;
        if should_auto_enable_metronome(precount_bars, core.is_metronome_enabled()) {
            core.set_metronome_enabled(true);
            metronome_auto_enabled = core.is_metronome_enabled();
            if metronome_auto_enabled {
                self.metronome_enabled.set(true);
            } else {
                log::warn!("count-in requested but the metronome could not be enabled");
            }
        }
        let click_available = precount_bars == 0 || core.is_metronome_enabled();
        // Meter-true span from the engine's live meter map (the same
        // events the ruler mirror is built from), regenerated through
        // the playhead so a stale/short mirror cannot shorten it.
        let playhead_beat = core.samples_to_beats(playhead);
        let measure_starts = arrangement_measure_starts(
            &core.get_time_signature_events(),
            (playhead_beat + f64::from(precount_bars) * 8.0 + 8.0).max(0.0) as f32,
        );
        let start_beats: Vec<f32> = measure_starts.iter().map(|start| start.beat).collect();
        let span = precount_span(&start_beats, playhead_beat, precount_bars);
        let requested_frames = if click_available && precount_bars > 0 {
            core.beats_to_samples(span.beats)
        } else {
            0
        };
        // Near the timeline start the count-in is shortened to what
        // fits before beat zero (kept, but surfaced in the feedback
        // below instead of silently).
        let precount_truncated = precount_bars > 0
            && click_available
            && !punching
            && (span.truncated || requested_frames > playhead);
        let precount_frames = requested_frames.min(playhead);
        let track_count = routes.len();
        if punching {
            // Cycle punch: the pre-roll until the cycle start is consumed as
            // count-in and nothing outside the range lands in the take.
            core.start_recording_capture_with_punch(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                core.get_playhead(),
                cycle_start,
                cycle_end,
            )
            .map_err(|error| error.to_string())?;
        } else if precount_frames > 0 {
            // Metronome count-in: rewind the transport so the click bars run
            // before the record position, then open the take exactly at the
            // requested position and keep recording until the user stops.
            core.set_playhead(playhead - precount_frames);
            if core.get_playhead() != playhead - precount_frames {
                return Err("Transport could not move to the count-in position".to_owned());
            }
            if let Err(error) = core.start_recording_capture_with_punch(
                core.get_sample_rate() as f32,
                channels,
                PREVIEW_FRAMES,
                playhead - precount_frames,
                playhead,
                u64::MAX,
            ) {
                // Roll the transport back so a failed count-in does not
                // strand the user at the rewound position.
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
        self.set_transport_feedback(feedback);
        self.recording_routes = Some(routes);
        self.recording_active.set(true);
        Ok(())
    }

    fn finish_transport_recording(&mut self, core: &HirariCore, interruption: Option<&str>) {
        core.try_set_playing(false);
        if core.is_playing() {
            log::warn!("transport stop after recording finish did not land");
        }
        let Some(routes) = self.recording_routes.take() else {
            return;
        };
        let input_error = core
            .poll_recording_capture()
            .err()
            .map(|error| error.to_string());
        let interruption = interruption.map(str::to_owned).or(input_error);
        self.recording_active.set(false);
        let project = self.project_path.borrow().clone();
        let track_count = routes.len();
        match core.queue_recording_batch(routes, project) {
            Ok(batch) => {
                self.recording_processing.set(true);
                self.pending_recording = Some((batch, track_count, interruption));
                self.set_transport_feedback("Preparing recorded audio…".to_owned());
            }
            Err(error) => {
                self.report_recording_placement(core, Err(error), track_count, interruption)
            }
        }
    }

    fn poll_recording_placement(&mut self, core: &HirariCore) {
        let Some(result) = self
            .pending_recording
            .as_ref()
            .and_then(|(batch, _, _)| core.poll_recording_batch(batch))
        else {
            return;
        };
        let Some((_, track_count, interruption)) = self.pending_recording.take() else {
            return;
        };
        self.recording_processing.set(false);
        self.report_recording_placement(core, result, track_count, interruption);
    }

    fn report_recording_placement(
        &self,
        core: &HirariCore,
        result: anyhow::Result<usize>,
        track_count: usize,
        interruption: Option<String>,
    ) {
        match result {
            Ok(frames) => {
                self.refresh_arrange_state(core);
                self.set_transport_feedback(match interruption {
                    Some(reason) => format!("{reason} · kept {frames} frames"),
                    None => format!(
                        "Recorded {} {}",
                        track_count,
                        if track_count == 1 { "track" } else { "tracks" }
                    ),
                });
            }
            Err(error) => {
                let mut status = match interruption {
                    Some(reason) => format!("{reason} · {error}"),
                    None => format!("Recording could not be placed: {error}"),
                };
                if let Some(path) = core.recording_capture_spool_path() {
                    status.push_str(&format!(" · Take saved at {path}"));
                }
                self.set_transport_feedback(status);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_select(
        tree: &ame_ui::view::ViewTree,
        track: u32,
    ) -> Option<(ame_ui::view::ViewId, String, bool)> {
        let action = format!("inspector.recording_input.{track}");
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Select {
                action_id,
                selected,
                disabled,
                ..
            } = &node.kind
            {
                if action_id.as_deref() == Some(action.as_str()) {
                    return Some((node.id, selected.clone(), *disabled));
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

    #[test]
    fn transport_recording_buttons_commit_a_multitrack_take() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        let unarmed = core.add_audio_track();
        assert!(core.set_track_armed(first, true));
        assert!(core.set_track_armed(second, true));
        app.show_genesis.set(false);
        app.piano_track.set(first);
        app.refresh_arrange_state(&core);
        app.mark_project_clean();

        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 992,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        harness.app().audio_export_active.set(true);
        let record = harness.find_button("Record").expect("record button");
        assert!(harness.click_button(record).unwrap());
        harness.app_mut().poll_transport_recording(&core);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Finish or cancel the audio export before recording"),
        );
        assert!(!core.recording_preview_active());
        harness.app().audio_export_active.set(false);
        harness.app().transport_feedback.set(None);
        harness.refresh().unwrap();

        if !core.is_audio_device_ready() {
            let button = harness.find_button("Record").expect("record button");
            assert!(harness.click_button(button).unwrap());
            harness.app_mut().poll_transport_recording(&core);
            assert!(harness
                .app()
                .transport_feedback
                .get()
                .unwrap()
                .contains("active audio input"));
            assert!(!harness.app().recording_active.get());
            harness.refresh().unwrap();
            let dismiss = harness
                .find_button("Dismiss")
                .expect("visible recording feedback");
            assert!(harness.click_button(dismiss).unwrap());
            assert!(harness.app().transport_feedback.get().is_none());
        }

        let (input, selected, disabled) = input_select(harness.tree(), first).unwrap();
        assert_eq!(selected, "default");
        assert!(!disabled);
        assert!(harness.choose_select_option(input, "0").unwrap());
        assert!(harness.app().project_dirty());

        assert!(core.set_track_audio_input_assignment(
            second,
            Some("missing-device"),
            Some("Interface B"),
            &[1]
        ));
        harness.app().refresh_arrange_state(&core);
        harness.app().piano_track.set(second);
        harness.refresh().unwrap();
        let (input, selected, _) = input_select(harness.tree(), second).unwrap();
        assert_eq!(selected, "saved");
        let error = harness
            .app_mut()
            .start_transport_recording(&core, 2)
            .unwrap_err();
        assert!(error.contains("Interface B"));
        assert!(!core.recording_preview_active());
        assert!(harness.choose_select_option(input, "1").unwrap());

        // This test pins take placement at the record position, so
        // hold the count-in at zero here (its meter span, truncation
        // and click auto-enable are covered by the unit tests above);
        // an enabled count-in would rewind the transport first.
        harness.app().precount_bars.set(0);

        core.set_playhead(core.beats_to_samples(4.0));
        harness
            .app_mut()
            .start_transport_recording(&core, 2)
            .unwrap();
        core.append_recording_preview(&[0.4, -0.25].repeat(2048))
            .unwrap();
        core.set_playhead(core.beats_to_samples(12.0));
        assert_eq!(core.get_playhead(), core.beats_to_samples(4.0));
        harness.refresh().unwrap();
        assert!(harness.find_button("Finish recording").is_some());
        assert_eq!(
            input_select(harness.tree(), second)
                .map(|(_, selected, disabled)| (selected, disabled)),
            Some(("1".to_owned(), true))
        );
        assert!(!harness.app_mut().on_close_requested());
        assert!(!harness.app().exit_requested.get());
        harness
            .app()
            .set_transport_feedback("Recording 2 tracks".to_owned());
        harness.refresh().unwrap();
        if let Some(path) = std::env::var_os("HIRARI_TRANSPORT_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }

        let stop = harness.find_button("Stop").expect("stop button");
        assert!(harness.click_button(stop).unwrap());
        harness.app_mut().poll_transport_recording(&core);
        assert!(harness.app().recording_processing.get());
        assert!(!harness.app().recording_active.get());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Preparing recorded audio…"),
        );
        harness.refresh().unwrap();
        assert!(harness.find_button("Record").is_some());
        if let Some(path) = std::env::var_os("HIRARI_RECORDING_PROCESS_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }
        assert!(!harness.app_mut().on_close_requested());
        core.begin_undo_transaction("Unrelated edit gesture");
        harness.app_mut().poll_transport_recording(&core);
        assert!(harness.app().recording_processing.get());
        let _ = core.end_undo_transaction();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while harness.app().recording_processing.get() && std::time::Instant::now() < deadline {
            harness.app_mut().poll_transport_recording(&core);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(!harness.app().recording_processing.get());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Recorded 2 tracks")
        );
        assert!(!harness.app().recording_active.get());
        let tracks = harness.app().tracks.get();
        for id in [first, second] {
            let track = tracks.iter().find(|track| track.id == id).unwrap();
            assert_eq!(track.clips.len(), 1);
            assert_eq!(track.clips[0].start_beat, 4.0);
        }
        let other = tracks.iter().find(|track| track.id == unarmed).unwrap();
        assert!(other.clips.is_empty());

        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).unwrap();
        for (id, expected) in [(first, 0.4f32), (second, -0.25f32)] {
            let track = layout
                .as_array()
                .unwrap()
                .iter()
                .find(|track| track["id"] == id)
                .unwrap();
            let media = std::fs::read(track["regions"][0]["path"].as_str().unwrap()).unwrap();
            // Recording spools use a fixed RIFF/RF64 header with Float32 data.
            assert_eq!(&media[72..76], b"data");
            assert_eq!(u16::from_le_bytes([media[58], media[59]]), 1);
            let frames = media[80..].chunks_exact(4).collect::<Vec<_>>();
            assert_eq!(frames.len(), 2048);
            assert!(frames
                .iter()
                .all(|sample| **sample == expected.to_le_bytes()));
        }

        let directory =
            std::env::temp_dir().join(format!("hirari-input-assignment-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let project = directory.join("Recording.hirari");
        let path = project.to_str().unwrap();
        assert!(core.save_project(path));

        core.undo();
        harness.app().refresh_arrange_state(&core);
        let tracks = harness.app().tracks.get();
        assert!(tracks
            .iter()
            .filter(|track| [first, second].contains(&track.id))
            .all(|track| track.clips.is_empty()));

        core.new_project();
        assert!(core.audio_input_assignments().is_empty());
        assert!(core.load_project(path));
        let mut restored: Vec<_> = core
            .audio_input_assignments()
            .into_iter()
            .map(|input| input.channels)
            .collect();
        restored.sort();
        assert_eq!(restored, vec![vec![0], vec![1]]);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn precount_span_is_meter_true_for_three_four_and_six_eight() {
        // 4/4 unchanged: one bar at beat 12 spans 4 beats, two span 8.
        let four_four = [0.0f32, 4.0, 8.0, 12.0, 16.0];
        assert_eq!(
            precount_span(&four_four, 12.0, 1),
            PrecountSpan {
                beats: 4.0,
                truncated: false
            }
        );
        assert_eq!(precount_span(&four_four, 12.0, 2).beats, 8.0);
        // 3/4: a bar is 3 beats, so the old bars*4 overcounted by a third.
        let three_four = [0.0f32, 3.0, 6.0, 9.0, 12.0, 15.0];
        assert_eq!(precount_span(&three_four, 12.0, 1).beats, 3.0);
        assert_eq!(
            precount_span(&three_four, 12.0, 2),
            PrecountSpan {
                beats: 6.0,
                truncated: false
            }
        );
        // 6/8: six eighth-note beats are 3 quarter-note beats per bar.
        let six_eight = [0.0f32, 3.0, 6.0, 9.0, 12.0];
        assert_eq!(precount_span(&six_eight, 12.0, 1).beats, 3.0);
        assert_eq!(precount_span(&six_eight, 12.0, 4).beats, 12.0);
        // A meter change inside the span: 4/4 bars then 3/4 at beat 8;
        // two bars ending at beat 14 span the two real 3-beat bars,
        // and two bars ending at the change span 4 + 3.
        let changed = [0.0f32, 4.0, 8.0, 11.0, 14.0];
        assert_eq!(precount_span(&changed, 14.0, 2).beats, 6.0);
        assert_eq!(precount_span(&changed, 11.0, 2).beats, 7.0);
        // Mid-bar playhead: the count-in starts at that bar's downbeat.
        assert_eq!(precount_span(&four_four, 10.0, 1).beats, 2.0);
        assert_eq!(precount_span(&four_four, 10.0, 2).beats, 6.0);
        // No count-in requested, at the origin, or without a meter map.
        assert_eq!(precount_span(&four_four, 12.0, 0).beats, 0.0);
        assert_eq!(precount_span(&four_four, 0.0, 2).beats, 0.0);
        assert_eq!(precount_span(&[], 12.0, 2).beats, 8.0);
    }

    #[test]
    fn precount_span_reports_truncation_at_the_timeline_start() {
        let three_four = [0.0f32, 3.0, 6.0, 9.0];
        // Two bars requested at the second barline: only one bar fits.
        assert_eq!(
            precount_span(&three_four, 3.0, 2),
            PrecountSpan {
                beats: 3.0,
                truncated: true
            }
        );
        // Exactly enough bars before the playhead is not truncated.
        assert!(!precount_span(&three_four, 3.0, 1).truncated);
        assert!(!precount_span(&three_four, 6.0, 2).truncated);
    }

    #[test]
    fn count_in_auto_enables_the_click_only_when_bars_requested_and_off() {
        assert!(should_auto_enable_metronome(1, false));
        assert!(should_auto_enable_metronome(4, false));
        assert!(
            !should_auto_enable_metronome(0, false),
            "no count-in, no click"
        );
        assert!(!should_auto_enable_metronome(2, true), "click already on");
        assert!(!should_auto_enable_metronome(0, true));
    }

    #[test]
    fn poll_mirror_error_surfaces_once_per_distinct_error_until_cleared() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.note_poll_mirror_error("comping takes", "boom".to_owned());
        let first = app.transport_feedback.get();
        assert!(first
            .as_deref()
            .is_some_and(|msg| msg.contains("comping takes") && msg.contains("boom")));
        // The same error repeats silently: dismiss the notice and poll
        // again without a new surface.
        app.transport_feedback.set(None);
        app.note_poll_mirror_error("comping takes", "boom".to_owned());
        assert!(app.transport_feedback.get().is_none());
        // A different error for the same source surfaces again.
        app.note_poll_mirror_error("comping takes", "bang".to_owned());
        assert!(app
            .transport_feedback
            .get()
            .is_some_and(|msg| msg.contains("bang")));
        // Clearing on success re-arms the original error.
        app.clear_poll_mirror_error("comping takes");
        app.transport_feedback.set(None);
        app.note_poll_mirror_error("comping takes", "bang".to_owned());
        assert!(app
            .transport_feedback
            .get()
            .is_some_and(|msg| msg.contains("bang")));
    }
}
