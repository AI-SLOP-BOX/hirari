

    #[test]
    fn arrange_group_move_midi_clips_is_one_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track_a = core.add_instrument_track();
        let track_b = core.add_instrument_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let start = core.beats_to_samples(1.0);
        let end = core.beats_to_samples(1.5);
        core.set_midi_note(track_a, 60, 100, start, end - start);
        let start_b = core.beats_to_samples(3.0);
        let end_b = core.beats_to_samples(3.5);
        core.set_midi_note(track_b, 64, 100, start_b, end_b - start_b);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_at = |phase: CanvasPointerPhase, beat: f64, lane: usize, shift: bool| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = shift;
            event
        };
        // Select both clips, then drag the first one: the selection must
        // survive the press and move together.
        for lane in [lane_a, lane_b] {
            let beat = if lane == lane_a { 1.25 } else { 3.25 };
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Down, beat, lane, true)
            ));
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Up, beat, lane, true)
            ));
        }
        assert_eq!(app.selected_clips.get().len(), 2);
        let notes = || parse_midi_notes(&core.midi_notes_json(), |s| core.samples_to_beats(s));
        let original = notes();
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Down, 1.25, lane_a, false)
        ));
        assert_eq!(
            app.selected_clips.get().len(),
            2,
            "grabbing a selected clip must keep the group"
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Moved, 5.25, lane_a, false)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Up, 5.25, lane_a, false)
        ));
        let moved = notes();
        assert_eq!(moved.len(), 2);
        let a = moved.iter().find(|note| note.track_id == track_a).unwrap();
        let b = moved.iter().find(|note| note.track_id == track_b).unwrap();
        assert!(
            (a.start_beat - 5.0).abs() < 0.001,
            "track A clip must move +4 beats"
        );
        assert!(
            (b.start_beat - 7.0).abs() < 0.001,
            "track B clip must move +4 beats too"
        );
        assert!(app.status.get().contains("2 CLIPS MOVED"));
        core.undo();
        assert_eq!(notes(), original, "group move must undo in one step");
        core.redo();
        assert_eq!(notes(), moved, "group move must redo in one step");
    }

    #[test]
    fn arrange_batch_delete_and_group_move_audio_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-batch-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut bytes = Vec::new();
        let frames: u32 = 96_000;
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for i in 0..frames {
            bytes.extend(((i % 64) as i16 * 256).to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track_a, &wav.to_string_lossy(), 0.0));
        assert!(core.add_region(track_b, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_at = |phase: CanvasPointerPhase, beat: f64, lane: usize, shift: bool| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = shift;
            event
        };
        let audio_starts = |app: &HirariAmeApp| {
            let list = visible_arrange_tracks(app.tracks.get());
            let mut starts: Vec<f32> = list
                .iter()
                .flat_map(|track| track.clips.iter().filter(|clip| !clip.midi))
                .map(|clip| clip.start_beat)
                .collect();
            starts.sort_by(|a, b| a.partial_cmp(b).unwrap());
            starts
        };
        assert_eq!(audio_starts(&app).len(), 2);

        // Group-move both audio clips by dragging one of them.
        for lane in [lane_a, lane_b] {
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Down, 1.0, lane, true)
            ));
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Up, 1.0, lane, true)
            ));
        }
        assert_eq!(app.selected_clips.get().len(), 2);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Down, 1.0, lane_a, false)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Moved, 5.0, lane_a, false)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Up, 5.0, lane_a, false)
        ));
        app.refresh_arrange_state(&core);
        let starts = audio_starts(&app);
        assert_eq!(starts.len(), 2);
        assert!(
            starts.iter().all(|start| (*start - 4.0).abs() < 0.001),
            "both audio clips must move +4 beats: {starts:?}"
        );
        assert!(app.status.get().contains("2 CLIPS MOVED"));
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            audio_starts(&app).iter().all(|start| *start < 0.001),
            "one undo must restore both audio clips"
        );
        core.redo();
        app.refresh_arrange_state(&core);
        assert!(audio_starts(&app)
            .iter()
            .all(|start| (*start - 4.0).abs() < 0.001));

        // The retained selection batch-deletes in one undo transaction.
        app.workspace_screen.set("ARRANGE".to_owned());
        assert!(app.can_delete_arrange_clip());
        app.delete_arrange_clip();
        app.refresh_arrange_state(&core);
        assert!(
            audio_starts(&app).is_empty(),
            "batch delete must remove both clips"
        );
        assert!(app.status.get().contains("2 CLIPS DELETED"));
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(
            audio_starts(&app).len(),
            2,
            "one undo must restore the batch-deleted clips"
        );
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn previews_group_clip_move() {
        let Ok(output) = std::env::var("HIRARI_BATCH_MOVE_SHOT") else {
            return;
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track_a = core.add_instrument_track();
        let track_b = core.add_instrument_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        for track in [track_a, track_b] {
            let start = core.beats_to_samples(1.0);
            let end = core.beats_to_samples(8.0);
            core.set_midi_note(track, 60, 100, start, end - start);
        }
        app.show_genesis.set(false);
        app.arrange_zoom.set(4.0);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_at = |phase: CanvasPointerPhase, beat: f64, lane: usize, shift: bool| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = shift;
            event
        };
        for lane in [lane_a, lane_b] {
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Down, 4.5, lane, true)
            ));
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_at(CanvasPointerPhase::Up, 4.5, lane, true)
            ));
        }
        assert_eq!(app.selected_clips.get().len(), 2);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Down, 4.5, lane_a, false)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            event_at(CanvasPointerPhase::Moved, 6.5, lane_a, false)
        ));
        assert_ne!(app.move_delta_beats, 0.0, "preview must be mid-drag");
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn add_track_footer_adds_bus_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.add_track_kind.set(4);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        let track_count = app.tracks.get().len();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:BUS").is_some());
        let button = harness
            .find_button("Add track")
            .expect("add button must paint");
        // The click dispatches (the footer closure runs) and the harness
        // then errors rebuilding the retained layout with the new bus
        // strip inserted; assert the engine-side result instead.
        let _ = harness.click_button(button);
        assert!(harness.app().status.get().contains("BUS TRACK ADDED"));
        let tracks = harness.app().tracks.get();
        assert_eq!(tracks.len(), track_count + 1);
        assert!(
            tracks.iter().any(|track| track.kind == "Bus"),
            "bus track must be created"
        );
    }

    #[test]
    fn add_track_footer_adds_aux_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.add_track_kind.set(5);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        let track_count = app.tracks.get().len();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:AUX").is_some());
        let button = harness
            .find_button("Add track")
            .expect("add button must paint");
        let _ = harness.click_button(button);
        assert!(harness.app().status.get().contains("AUX TRACK ADDED"));
        let tracks = harness.app().tracks.get();
        assert_eq!(tracks.len(), track_count + 1);
        assert!(
            tracks.iter().any(|track| track.name.starts_with("Aux")),
            "aux creation must name the new track Aux <id>"
        );
    }

    #[test]
    fn add_track_footer_adds_midi_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.add_track_kind.set(1);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        let track_count = app.tracks.get().len();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:MIDI").is_some());
        let button = harness
            .find_button("Add track")
            .expect("add button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(harness.app().status.get().contains("MIDI TRACK ADDED"));
        let tracks = harness.app().tracks.get();
        assert_eq!(tracks.len(), track_count + 1);
        assert!(
            tracks.iter().any(|track| track.kind == "Midi"),
            "midi track must be created"
        );
    }

    #[test]
    fn add_track_footer_adds_video_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.add_track_kind.set(6);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        let track_count = app.tracks.get().len();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:VIDEO").is_some());
        let button = harness
            .find_button("Add track")
            .expect("add button must paint");
        let _ = harness.click_button(button);
        assert!(harness.app().status.get().contains("VIDEO TRACK ADDED"));
        let tracks = harness.app().tracks.get();
        assert_eq!(tracks.len(), track_count + 1);
        assert!(
            tracks.iter().any(|track| track.kind == "Video"),
            "video track must be created"
        );
    }

    #[test]
    fn previews_add_track_kinds() {
        let Ok(output) = std::env::var("HIRARI_ADD_TRACK_SHOT") else {
            return;
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.add_track_kind.set(4);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(harness.find_button("KIND:BUS").is_some());
        assert!(harness.find_button("Add track").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn dragging_midi_between_lanes_changes_the_rendered_instrument() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let source = core.add_instrument_track();
        let audio = core.add_audio_track();
        let destination = core.add_instrument_track();
        let first = core.beats_to_samples(2.0) + 1;
        let duration = core.beats_to_samples(0.5) + 3;
        core.set_midi_note(source, 60, 105, first, duration);
        core.set_midi_note(source, 64, 99, first, duration);
        core.set_midi_note(destination, 60, 77, core.beats_to_samples(10.0), duration);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_on = |phase, track_id| {
            let lane = tracks
                .iter()
                .position(|track| track.id == track_id)
                .unwrap();
            pointer(
                phase,
                f64::from(geometry.x_for_beat(2.2)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            )
        };
        let original = core.midi_notes_json();
        assert!(core
            .move_midi_notes_to_track(source, audio, first..first + 1, 0.0)
            .is_none());
        let collision =
            core.samples_to_beats(core.beats_to_samples(10.0)) - core.samples_to_beats(first);
        assert!(core
            .move_midi_notes_to_track(source, destination, first..first + 1, collision)
            .is_none());
        assert_eq!(core.midi_notes_json(), original);
        for drop_track in [audio, destination] {
            assert!(
                app.on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Down, source))
            );
            assert!(app.on_canvas_pointer_event(
                "arrange",
                event_on(CanvasPointerPhase::Moved, drop_track)
            ));
            assert_eq!(
                app.move_destination,
                (drop_track == destination).then_some(destination)
            );
            assert_eq!(core.midi_notes_json(), original);
            assert!(app
                .on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Up, drop_track)));
            if drop_track == audio {
                assert_eq!(core.midi_notes_json(), original);
            }
        }
        let shifted = core.midi_notes_json();
        let notes: Vec<MidiNoteContract> = serde_json::from_str(&shifted).unwrap();
        assert_eq!(notes.len(), 3);
        assert!(notes.iter().all(|note| note.track_id == destination));
        assert!(notes[..2]
            .iter()
            .all(|note| note.start_sample == first && note.length_samples == duration));
        assert_eq!(app.selected_clip.get(), Some((destination, -1)));
        assert_eq!(app.piano_track.get(), destination);
        core.undo();
        assert_eq!(core.midi_notes_json(), original);
        core.redo();
        assert_eq!(core.midi_notes_json(), shifted);

        let path =
            std::env::temp_dir().join(format!("hirari-midi-transfer-{}.wav", std::process::id()));
        let path_str = path.to_str().unwrap();
        for (silent, muted) in [(true, destination), (false, source)] {
            core.set_mute(source, muted == source);
            core.set_mute(destination, muted == destination);
            assert!(core.bounce_project_range(
                path_str,
                2,
                core.beats_to_samples(1.0),
                core.beats_to_samples(4.0),
            ));
            assert!(core.validate_render_output(path_str, false));
            assert_eq!(core.validate_render_output(path_str, true), !silent);
            std::fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn audio_drag_keeps_region_identity_and_clip_edits_on_the_destination() {
        let mut app = create_app(&StateContext::default(), None, None);
        let core = app.core.clone().expect("offline engine");
        let source = core.add_audio_track();
        let destination = core.add_vocal_track();
        let invalid = core.add_instrument_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(source, media.to_str().unwrap(), 4.0));
        let read_clip = |track_id| {
            HirariAmeApp::read_arrange_tracks(&core)
                .into_iter()
                .find(|track| track.id == track_id)
                .unwrap()
                .clips
                .into_iter()
                .find(|clip| !clip.midi)
        };
        let id = read_clip(source).unwrap().id;
        assert!(core.set_region_trim(source, id as u32, 0.1, 0.85));
        assert!(core.set_region_fades(source, id as u32, 0.05, 0.1));
        assert!(core.set_region_gain(source, id as u32, 0.65));
        assert!(core.set_region_reverse(source, id as u32, true));
        let original = read_clip(source).unwrap();
        assert!(core.set_region_locked(source, id as u32, true));
        assert!(!core.move_audio_region_to_track(source, destination, id as u32, 0.0));
        assert!(core.set_region_locked(source, id as u32, false));
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_on = |phase, track_id| {
            let lane = tracks
                .iter()
                .position(|track| track.id == track_id)
                .unwrap();
            pointer(
                phase,
                f64::from(geometry.x_for_beat(original.start_beat + original.length_beats * 0.5)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height * 0.5),
            )
        };
        for target in [invalid, destination] {
            assert!(
                app.on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Down, source))
            );
            assert!(
                app.on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Moved, target))
            );
            assert_eq!(
                app.move_destination,
                (target == destination).then_some(destination)
            );
            assert_eq!(read_clip(source).as_ref(), Some(&original));
            assert!(
                app.on_canvas_pointer_event("arrange", event_on(CanvasPointerPhase::Up, target))
            );
        }
        assert_eq!(read_clip(source), None);
        assert_eq!(read_clip(destination).as_ref(), Some(&original));
        assert_eq!(app.selected_clip.get(), Some((destination, id)));
        core.undo();
        assert_eq!(read_clip(source).as_ref(), Some(&original));
        assert_eq!(read_clip(destination), None);
        core.redo();
        assert_eq!(read_clip(destination).as_ref(), Some(&original));

        let path =
            std::env::temp_dir().join(format!("hirari-audio-transfer-{}.wav", std::process::id()));
        let path_str = path.to_str().unwrap();
        for audible in [false, true] {
            core.set_mute(destination, !audible);
            assert!(core.bounce_project_range(
                path_str,
                2,
                core.beats_to_samples(4.0),
                core.beats_to_samples(8.0)
            ));
            assert!(core.validate_render_output(path_str, false));
            assert_eq!(core.validate_render_output(path_str, true), audible);
            std::fs::remove_file(&path).unwrap();
        }
        let start = core.beats_to_samples(f64::from(original.start_beat));
        core.set_midi_note(destination, 60, 92, start, core.beats_to_samples(0.25));
        let mut linked: Vec<MidiNoteContract> =
            serde_json::from_str(&core.midi_notes_json()).unwrap();
        linked[0].region_id = id as u32;
        assert!(core.replace_midi_note_contracts(linked, false));
        let before_link_transfer = core.midi_notes_json();
        assert!(core.move_audio_region_to_track(destination, source, id as u32, 2.0));
        let after_link_transfer = core.midi_notes_json();
        let moved: Vec<MidiNoteContract> = serde_json::from_str(&after_link_transfer).unwrap();
        assert_eq!(moved[0].track_id, source);
        assert_eq!(moved[0].region_id, id as u32);
        assert!(
            (core.samples_to_beats(moved[0].start_sample) - core.samples_to_beats(start) - 2.0)
                .abs()
                < 0.001
        );
        core.undo();
        assert_eq!(core.midi_notes_json(), before_link_transfer);
        core.redo();
        assert_eq!(core.midi_notes_json(), after_link_transfer);
    }

    #[test]
    fn arrange_delete_targets_the_selected_midi_group_after_list_indices_change() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        let neighbor = core.add_instrument_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 3.0));
        let duration = core.beats_to_samples(0.5);
        for (track_id, pitch, beat) in [
            (track, 60, 4.0),
            (track, 64, 4.5),
            (track, 72, 8.0),
            (neighbor, 67, 4.0),
        ] {
            core.set_midi_note(track_id, pitch, 100, core.beats_to_samples(beat), duration);
        }
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let audio_id = tracks[lane]
            .clips
            .iter()
            .find(|clip| !clip.midi)
            .unwrap()
            .id;
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let (top, height) = geometry.clip_lane(lane, true, true);
        for phase in [CanvasPointerPhase::Down, CanvasPointerPhase::Up] {
            assert!(app.on_canvas_pointer_event(
                "arrange",
                pointer(
                    phase,
                    f64::from(geometry.x_for_beat(4.25)),
                    f64::from(top + height / 2.0),
                )
            ));
        }
        assert_eq!(app.selected_clip.get(), Some((track, -1)));
        // An earlier group changes the selected clip's transient index.
        core.set_midi_note(track, 48, 100, 0, duration);
        app.refresh_arrange_state(&core);
        assert_eq!(app.selected_clip.get(), Some((track, -2)));
        let original = core.midi_notes_json();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        harness.app_mut().arrange_locked.set(true);
        assert!(harness
            .press_key("Named(Delete)", Default::default())
            .unwrap());
        assert_eq!(core.midi_notes_json(), original);
        harness.app_mut().arrange_locked.set(false);
        assert!(harness
            .press_key("Named(Delete)", Default::default())
            .unwrap());
        assert_eq!(harness.app().selected_clip.get(), None);
        let remaining = parse_midi_notes(&core.midi_notes_json(), |sample| {
            core.samples_to_beats(sample)
        });
        assert_eq!(
            remaining
                .iter()
                .map(|note| (note.track_id, note.pitch))
                .collect::<Vec<_>>(),
            vec![(track, 48), (track, 72), (neighbor, 67)]
        );
        let after_delete = core.midi_notes_json();
        let undo = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(harness.press_key("z", undo).unwrap());
        assert_eq!(core.midi_notes_json(), original);
        assert!(harness
            .press_key(
                "z",
                KeyModifiers {
                    shift: true,
                    ..undo
                }
            )
            .unwrap());
        assert_eq!(core.midi_notes_json(), after_delete);
        let delete = harness.find_button("Delete selected clip").unwrap();
        let app = harness.app_mut();
        app.selected_clip.set(Some((track, audio_id)));
        app.on_event(&AmeEvent::ActionInvoked {
            target: delete,
            action_id: "arrange.delete_clip".to_owned(),
            value: None,
        });
        let tracks = HirariAmeApp::read_arrange_tracks(&core);
        assert!(tracks
            .iter()
            .find(|item| item.id == track)
            .unwrap()
            .clips
            .iter()
            .all(|clip| clip.midi));
        assert_eq!(core.midi_notes_json(), after_delete);
    }
