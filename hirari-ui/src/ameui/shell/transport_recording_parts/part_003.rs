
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
        harness.app().set_session_preroll_bars(0);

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
    fn midi_armed_transport_recording_starts_and_commits_without_audio() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(0);
        let start = core.beats_to_samples(2.0);
        core.set_playhead(start);

        // Zero audio channels: a MIDI-armed start must not fall into
        // the audio routes or its "Arm an audio track" refusal.
        app.start_transport_recording(&core, 0)
            .expect("MIDI-armed transport recording must start");
        assert!(core.midi_recording_active());
        assert!(app.recording_active.get());
        assert!(app.recording_routes.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Recording MIDI on 1 track")
        );

        // Feed one quarter-second note through the core seam (the
        // same packet shape the CoreMIDI drain produces), then finish
        // through the transport stop path.
        let packets = serde_json::json!([
            {"source_unique_id": 7, "host_time": 1_000_000_000_u64, "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": 1_250_000_000_u64, "data_hex": "803c00"},
        ])
        .to_string();
        assert_eq!(core.append_midi_recording_input_json(&packets), 2);
        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert!(!app.recording_active.get());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Recorded 1 MIDI note on 1 track")
        );

        let notes: Vec<hirari_core_bridge::project_contracts::MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].track_id, midi);
        assert_eq!(notes[0].pitch, 60);
        assert_eq!(notes[0].velocity, 90);
        assert_eq!(notes[0].start_sample, start);

        // With nothing armed the audio refusal still fires verbatim.
        assert!(core.set_track_armed(midi, false));
        let error = app.start_transport_recording(&core, 0).unwrap_err();
        assert_eq!(error, "Arm an audio track in the arrangement or mixer");
    }

    #[test]
    fn midi_cycle_transport_recording_folds_passes_and_reports_them() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(0);

        let cycle_start = core.beats_to_samples(4.0);
        let cycle_end = core.beats_to_samples(8.0);
        let beat = (cycle_end - cycle_start) / 4;
        let span = cycle_end - cycle_start;
        assert!(core.set_cycle_range(cycle_start, cycle_end, true));
        core.set_loop(true);
        core.set_playhead(cycle_start);

        app.start_transport_recording(&core, 0)
            .expect("MIDI cycle transport recording must start");
        assert!(core.midi_recording_active());

        // Two passes through the shared CoreMIDI packet shape: pass 0
        // note 60, pass 1 note 62 at the same folded position.
        let rate = core.get_sample_rate();
        let host_at = |offset: u64| {
            1_000_000_000_u64 + (offset as f64 * 1_000_000_000.0 / rate).round() as u64
        };
        let packets = serde_json::json!([
            {"source_unique_id": 7, "host_time": 1_000_000_000_u64, "data_hex": "b00100"},
            {"source_unique_id": 7, "host_time": host_at(beat), "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": host_at(2 * beat), "data_hex": "803c00"},
            {"source_unique_id": 7, "host_time": host_at(span + beat), "data_hex": "903e46"},
            {"source_unique_id": 7, "host_time": host_at(span + 2 * beat), "data_hex": "803e00"},
        ])
        .to_string();
        assert_eq!(core.append_midi_recording_input_json(&packets), 4);
        // Cycling continues past the first pass: no auto-stop fires.
        app.poll_transport_recording(&core);
        assert!(core.midi_recording_active());

        app.finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Recorded 2 MIDI notes on 1 track · 2 passes")
        );

        let mut notes: Vec<hirari_core_bridge::project_contracts::MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
        notes.sort_by_key(|note| note.pitch);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].pitch, 60);
        assert_eq!(notes[1].pitch, 62);
        for note in &notes {
            assert_eq!(
                note.start_sample,
                cycle_start + beat,
                "pass folds modulo cycle"
            );
            assert_eq!(note.length_samples, beat);
        }

        core.undo();
        assert_eq!(core.midi_notes_json(), "[]", "one undo removes every pass");
    }

    #[test]
    fn input_quantize_params_follow_snap_and_strength_cycler() {
        assert_eq!(input_quantize_params(false, 16.0, 0), None);
        assert_eq!(input_quantize_params(true, 16.0, 0), Some((0.25, 1.0)));
        assert_eq!(input_quantize_params(true, 8.0, 2), Some((0.5, 0.5)));
        // An out-of-range cycler index clamps to the weakest strength.
        assert_eq!(input_quantize_params(true, 16.0, 99), Some((0.25, 0.25)));
    }

    #[test]
    fn input_quantize_toggle_paints_and_recording_lands_quantized() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let midi = core.add_midi_track();
        assert_ne!(midi, 0);
        assert!(core.set_track_armed(midi, true));
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        app.precount_bars.set(0);
        app.set_session_preroll_bars(0);

        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 992,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        // The toggle paints OFF by default (today's behavior) and a
        // click flips the cell the commit path reads.
        assert!(!harness.app().input_quantize_midi.get());
        let toggle = harness
            .find_button("IN Q OFF")
            .expect("input quantize toggle must paint");
        assert!(harness.click_button(toggle).unwrap());
        assert!(harness.app().input_quantize_midi.get());
        harness.refresh().unwrap();
        assert!(harness.find_button("IN Q ON").is_some());

        // Record one off-grid note (60ms into a 16th cell) through the
        // transport MIDI-only path, with input quantize on at the
        // default 100% strength.
        let start = core.beats_to_samples(2.0);
        core.set_playhead(start);
        harness
            .app_mut()
            .start_transport_recording(&core, 0)
            .expect("MIDI-armed transport recording must start");
        assert!(core.midi_recording_active());
        let packets = serde_json::json!([
            {"source_unique_id": 7, "host_time": 1_000_000_000_u64, "data_hex": "b00100"},
            {"source_unique_id": 7, "host_time": 1_060_000_000_u64, "data_hex": "903c5a"},
            {"source_unique_id": 7, "host_time": 1_160_000_000_u64, "data_hex": "803c00"},
        ])
        .to_string();
        core.append_midi_recording_input_json(&packets);
        let depth_before = core.undo_depth();
        harness.app_mut().finish_transport_recording(&core, None);
        assert!(!core.midi_recording_active());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Recorded 1 MIDI note on 1 track · notes quantized")
        );
        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "quantized take lands in the same single undo step"
        );

        let sample_rate = core.get_sample_rate();
        let played_start = start + (60_000_000.0 * sample_rate / 1_000_000_000.0).round() as u64;
        let grid = core.beats_to_samples(0.25);
        let target = ((played_start as f64 / grid as f64).round() * grid as f64) as u64;
        assert_ne!(played_start % grid, 0, "fixture note must start off-grid");
        let notes: Vec<hirari_core_bridge::project_contracts::MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON must parse");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].track_id, midi);
        assert_eq!(notes[0].pitch, 60);
        assert_eq!(notes[0].start_sample, target);

        core.undo();
        assert_eq!(core.midi_notes_json(), "[]", "one undo removes the take");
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
    fn record_leader_span_math_is_meter_true_for_preroll_bars() {
        // Synthetic conversions: one beat == 1000 samples.
        let to_beats = |sample: u64| sample as f64 / 1000.0;
        let to_samples = |beats: f64| (beats * 1000.0) as u64;
        // 4/4: two pre-roll bars ending at beat 12 span 8 beats.
        let four_four = [0.0f32, 4.0, 8.0, 12.0, 16.0];
        let leader = record_leader(&four_four, 12_000, 2, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 8_000);
        assert_eq!(leader.precount_frames, 0);
        assert_eq!(leader.playback_start, 4_000);
        assert!(!leader.preroll_truncated);
        // 3/4: bars are 3 beats, so two bars span 6 beats.
        let three_four = [0.0f32, 3.0, 6.0, 9.0, 12.0, 15.0];
        let leader = record_leader(&three_four, 12_000, 2, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 6_000);
        assert_eq!(leader.playback_start, 6_000);
        assert!(!leader.preroll_truncated);
        // 6/8: bars are 3 quarter-note beats; four bars reach beat 0
        // exactly and are not truncated.
        let six_eight = [0.0f32, 3.0, 6.0, 9.0, 12.0];
        let leader = record_leader(&six_eight, 12_000, 4, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 12_000);
        assert_eq!(leader.playback_start, 0);
        assert!(!leader.preroll_truncated);
    }

    #[test]
    fn record_leader_orders_count_in_before_preroll_and_clamps_at_zero() {
        let to_beats = |sample: u64| sample as f64 / 1000.0;
        let to_samples = |beats: f64| (beats * 1000.0) as u64;
        // Meter change pins the order: at beat 18 the final 4/4 bar
        // spans 4 beats (14..18) and the 3/4 bar before it spans 3
        // (11..14). Pre-roll-first would swap the two frame counts;
        // count-in-before-pre-roll makes the count-in the 3-beat span
        // ending at the pre-roll start (beat 14).
        let changed = [0.0f32, 4.0, 8.0, 11.0, 14.0, 18.0];
        let leader = record_leader(&changed, 18_000, 1, 1, true, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 4_000);
        assert_eq!(leader.precount_frames, 3_000);
        assert_eq!(leader.playback_start, 11_000);
        assert!(!leader.preroll_truncated && !leader.precount_truncated);
        // Without an available click the count-in segment vanishes
        // but the pre-roll context stays.
        let leader = record_leader(&changed, 18_000, 1, 2, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 4_000);
        assert_eq!(leader.precount_frames, 0);
        assert_eq!(leader.playback_start, 14_000);
        // Zero pre-roll reproduces the historical count-in span ending
        // at the anchor (two 4/4 bars before beat 12).
        let four_four = [0.0f32, 4.0, 8.0, 12.0, 16.0];
        let leader = record_leader(&four_four, 12_000, 0, 2, true, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 0);
        assert_eq!(leader.precount_frames, 8_000);
        assert_eq!(leader.playback_start, 4_000);
        // Truncation at the timeline start: two 3/4 bars requested at
        // the second barline fit only one, and the fallback span
        // (no meter map, 4/4 bars) clamps sample-wise too.
        let three_four = [0.0f32, 3.0, 6.0, 9.0];
        let leader = record_leader(&three_four, 3_000, 2, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 3_000);
        assert_eq!(leader.playback_start, 0);
        assert!(leader.preroll_truncated);
        let leader = record_leader(&[], 4_000, 2, 0, false, to_beats, to_samples);
        assert_eq!(leader.preroll_frames, 4_000);
        assert_eq!(leader.playback_start, 0);
        assert!(leader.preroll_truncated);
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

    /// Headless app + core with one armed audio track and no count-in, for
    /// driving `start_transport_recording`/`finish_transport_recording`
    /// directly (button wiring is covered in `cards/transport.rs`).
    fn punch_recording_app() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_armed(track, true));
        app.precount_bars.set(0);
        app.set_session_preroll_bars(0);
        (app, core, track)
    }

    /// Finishes the active recording and waits for placement, returning the
    /// placed clip's start beat and the published media frame count.
    fn finish_and_place(app: &mut HirariAmeApp, core: &HirariCore, track_id: u32) -> (f32, usize) {
        app.finish_transport_recording(core, None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.recording_processing.get() && std::time::Instant::now() < deadline {
            app.poll_transport_recording(core);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            !app.recording_processing.get(),
            "recording placement timed out"
        );
        app.refresh_arrange_state(core);
        let tracks = app.tracks.get();
        let track = tracks.iter().find(|track| track.id == track_id).unwrap();
        assert_eq!(track.clips.len(), 1, "expected one placed take");
        let start_beat = track.clips[0].start_beat;
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).unwrap();
        let track_json = layout
            .as_array()
            .unwrap()
            .iter()
            .find(|track| track["id"] == track_id)
            .unwrap();
        let media = std::fs::read(track_json["regions"][0]["path"].as_str().unwrap()).unwrap();
        // Recording spools use a fixed RF64 header with Float32 data at 80.
        // The single default-routed track publishes a stereo file, so one
        // frame is two Float32 samples (8 bytes).
        let frames = media[80..].chunks_exact(8).count();
        (start_beat, frames)
    }

    #[test]
    fn punch_enabled_recording_uses_punch_points_not_cycle() {
        let (mut app, core, track) = punch_recording_app();
        // A looping cycle elsewhere: the legacy derivation would punch at
        // beat 12. The independent punch points at beats 4..8 must win.
        assert!(core.set_cycle_range(
            core.beats_to_samples(12.0),
            core.beats_to_samples(16.0),
            true
        ));
        core.set_loop(true);
        let punch_in = core.beats_to_samples(4.0);
        let punch_out = core.beats_to_samples(8.0);
        assert!(core.set_punch_points(Some(punch_in), Some(punch_out), true));
        core.set_playhead(core.beats_to_samples(3.0));

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains(&format!("punch {punch_in}..{punch_out}")),
            "feedback must name the punch window: {feedback}"
        );
        // One beat of pre-roll, the whole 4-beat window, then excess past
        // punch-out that must never land in the take.
        let playhead = core.beats_to_samples(3.0);
        let total_frames = (punch_out - playhead) as usize + 4096;
        core.append_recording_preview(&vec![0.5f32; total_frames * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 4.0, "take must open at punch-in, not the cycle");
        assert_eq!(frames, (punch_out - punch_in) as usize);
    }

    #[test]
    fn punch_disabled_recording_falls_back_to_cycle_punch() {
        let (mut app, core, track) = punch_recording_app();
        assert!(core.set_cycle_range(core.beats_to_samples(4.0), core.beats_to_samples(8.0), true));
        core.set_loop(true);
        // Punch points exist but punch is disabled: they are ignored and
        // the legacy cycle punch derivation behaves exactly as before.
        assert!(core.set_punch_points(
            Some(core.beats_to_samples(12.0)),
            Some(core.beats_to_samples(16.0)),
            false
        ));
        core.set_playhead(core.beats_to_samples(2.0));

        app.start_transport_recording(&core, 2).unwrap();
        assert!(core.recording_preview_active());
        let playhead = core.beats_to_samples(2.0);
        let cycle_start = core.beats_to_samples(4.0);
        let total_frames = (cycle_start - playhead) as usize + 4096;
        core.append_recording_preview(&vec![0.5f32; total_frames * 2])
            .unwrap();

        let (start_beat, frames) = finish_and_place(&mut app, &core, track);
        assert_eq!(start_beat, 4.0, "disabled punch must keep the cycle punch");
        assert_eq!(frames, 4096);
    }

    #[test]
    fn punch_enabled_past_punch_out_refuses_to_record() {
        let (mut app, core, _track) = punch_recording_app();
        assert!(core.set_punch_points(
            Some(core.beats_to_samples(4.0)),
            Some(core.beats_to_samples(8.0)),
            true
        ));
        core.set_playhead(core.beats_to_samples(8.0));
        let error = app.start_transport_recording(&core, 2).unwrap_err();
        assert!(
            error.contains("punch-out"),
            "refusal must name punch-out: {error}"
        );
        assert!(!core.recording_preview_active());
    }
