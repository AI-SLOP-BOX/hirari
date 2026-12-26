

    #[test]
    fn pencil_edits_new_and_legacy_midi_lanes_and_survives_reopening() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let audio = core.add_audio_track();
        assert!(core.set_track_name(audio, "Bass"));
        let mixed = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(mixed, media.to_str().unwrap(), 0.0));
        core.set_midi_note(mixed, 60, 100, 0, core.beats_to_samples(0.5));
        app.refresh_arrange_state(&core);
        app.untitled_project_name.set("Mesa Bloom");
        app.mark_project_clean();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        // Cycle the footer kind AUDIO -> MIDI -> INST, then add the track.
        for label in ["KIND:AUDIO", "KIND:MIDI", "Add track"] {
            let button = harness.find_button(label).unwrap();
            assert!(harness.click_button(button).unwrap(), "{label}");
        }
        let button = harness.find_button("Draw MIDI notes").unwrap();
        assert!(harness.click_button(button).unwrap());
        assert!(harness.find_button("Mesa Bloom*").is_some());
        let app = harness.app_mut();
        let instrument = app.piano_track.get();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Glass Keys"));
        app.refresh_arrange_state(&core);
        assert!(app.project_dirty());
        assert_eq!(app.arrange_tool.get(), 1);
        app.arrange_snap_division.set(16.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let lock = app.arrange_locked.clone();
        let mut draw = |track_id, midi_row, beat| {
            let lane = tracks
                .iter()
                .position(|track| track.id == track_id)
                .unwrap();
            let (top, height) = geometry.clip_lane(lane, tracks[lane].has_mixed_clips(), midi_row);
            let x = f64::from(geometry.x_for_beat(beat));
            let y = f64::from(top + height / 2.0);
            assert!(
                app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, y),)
            );
        };
        let read_notes = |core: &HirariCore| {
            parse_midi_notes(&core.midi_notes_json(), |sample| {
                core.samples_to_beats(sample)
            })
        };
        let original = read_notes(&core);
        assert_eq!(original.len(), 1);
        draw(audio, false, 2.14);
        draw(mixed, false, 2.14);
        assert_eq!(read_notes(&core), original);
        lock.set(true);
        draw(instrument, true, 2.14);
        assert_eq!(read_notes(&core), original);
        lock.set(false);
        draw(mixed, true, 2.14);
        draw(instrument, true, 2.14);
        let edited = read_notes(&core);
        assert_eq!(edited.len(), 3);
        for track_id in [mixed, instrument] {
            assert!(edited.iter().any(|note| {
                note.track_id == track_id
                    && note.pitch == 66
                    && (note.start_beat - 2.0).abs() < 0.001
                    && (note.length_beats - 0.25).abs() < 0.001
            }));
        }
        core.undo();
        assert_eq!(read_notes(&core).len(), 2);
        core.redo();
        assert_eq!(read_notes(&core), edited);

        let path =
            std::env::temp_dir().join(format!("hirari-pencil-{}.hirari", std::process::id()));
        let path_text = path.to_str().unwrap();
        app.project_path.replace(Some(path_text.to_owned()));
        app.request_project_save();
        // Batch 490: saves run on the core worker now; pump the
        // harvest until the request clears before asserting.
        for _ in 0..500 {
            if app.save_request.get().is_none() && !core.project_save_active() {
                break;
            }
            app.poll_project_save_harvest(&core);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(!app.project_dirty());
        let reopened = HirariCore::new_offline().expect("second offline engine");
        let loaded = reopened.load_project(path_text);
        std::fs::remove_file(path).unwrap();
        assert!(loaded);
        assert_eq!(read_notes(&reopened), edited);
        let reopened_tracks = HirariAmeApp::read_arrange_tracks(&reopened);
        assert!(reopened_tracks.iter().any(|track| {
            track.id == instrument && track.kind == "Instrument" && track.name == "Glass Keys"
        }));
    }

    #[test]
    fn arrange_midi_drag_and_duplicate_preserve_beats_across_tempo_changes() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert!(core.set_tempo_event(0.0, 120.0, false));
        assert!(core.set_tempo_event(8.0, 60.0, false));
        for (pitch, beat) in [(60, 1.0), (64, 1.5), (60, 20.0)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.5);
            core.set_midi_note(track, pitch, 93, start, end - start);
        }
        app.refresh_arrange_state(&core);
        app.arrange_snap_division.set(16.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let event_at = |phase, beat| {
            pointer(
                phase,
                f64::from(geometry.x_for_beat(beat)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            )
        };
        let notes = || {
            parse_midi_notes(&core.midi_notes_json(), |sample| {
                core.samples_to_beats(sample)
            })
        };
        let original = notes();
        for phase in [CanvasPointerPhase::Cancelled, CanvasPointerPhase::Up] {
            assert!(
                app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Down, 1.25))
            );
            assert!(
                app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Moved, 9.25))
            );
            assert_eq!(app.move_delta_beats, 8.0);
            assert_eq!(notes(), original, "drag preview must not write notes");
            assert!(app.on_canvas_pointer_event("arrange", event_at(phase, 9.25)));
        }
        let moved = notes();
        assert_eq!(moved.len(), 3);
        assert!((moved[0].start_beat - 9.0).abs() < 0.001);
        assert!((moved[1].start_beat - 9.5).abs() < 0.001);
        assert_eq!(moved[2], original[2]);
        assert!((moved[0].length_beats - 0.5).abs() < 0.001);
        assert!((moved[1].length_beats - 0.5).abs() < 0.001);
        assert_eq!(moved[0].velocity, original[0].velocity);
        assert!(app.selected_clip.get().is_some());
        let source = core.beats_to_samples(9.0)..core.beats_to_samples(10.0);
        assert_eq!(core.reposition_midi_notes(track, source, 11.0, true), None);
        assert_eq!(notes(), moved, "an onset collision rejects the whole copy");
        app.arrange_tool.set(3);
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Down, 9.25)));
        let copied = notes();
        assert_eq!(copied.len(), 5);
        assert_eq!(&copied[..2], &moved[..2]);
        assert_eq!(copied[2].pitch, 60);
        assert!((copied[2].start_beat - 10.0).abs() < 0.001);
        assert_eq!(copied[3].pitch, 64);
        assert!((copied[3].start_beat - 10.5).abs() < 0.001);
        assert_eq!(copied[4], original[2]);
        core.undo();
        assert_eq!(notes(), moved);
        core.undo();
        assert_eq!(notes(), original);
        core.redo();
        core.redo();
        assert_eq!(notes(), copied);
    }

    #[test]
    fn ctrl_drag_copies_midi_clip_and_keeps_original() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(60, 1.0), (64, 1.5)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.5);
            core.set_midi_note(track, pitch, 93, start, end - start);
        }
        app.refresh_arrange_state(&core);
        app.arrange_snap_division.set(16.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let mut event_at = |phase, beat| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.control = true;
            event
        };
        let notes = || {
            parse_midi_notes(&core.midi_notes_json(), |sample| {
                core.samples_to_beats(sample)
            })
        };
        let original = notes();
        assert_eq!(original.len(), 2);

        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Down, 1.25)));
        assert!(app.move_copy, "Ctrl held at Down must arm copy-drag");
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Moved, 9.25)));
        assert_eq!(notes(), original, "drag preview must not write notes");
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Up, 9.25)));
        assert!(!app.move_copy, "copy state must clear on release");

        let copied = notes();
        assert_eq!(copied.len(), 4, "copy-drag must duplicate the clip notes");
        assert_eq!(&copied[..2], &original[..]);
        assert_eq!(copied[2].pitch, 60);
        assert!((copied[2].start_beat - 9.0).abs() < 0.001);
        assert_eq!(copied[3].pitch, 64);
        assert!((copied[3].start_beat - 9.5).abs() < 0.001);
        assert!(app.status.get().contains("DUPLICATED"));

        core.undo();
        assert_eq!(notes(), original, "copy-drag must undo in one step");
    }

    #[test]
    fn piano_copy_commit_clones_note_and_keeps_original() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(1.0);
        let end = core.beats_to_samples(1.5);
        core.set_midi_note(track, 60, 100, start, end - start);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 1);

        app.piano_edit = Some(PianoEdit {
            kind: PianoEditKind::Move,
            note_index: Some(0),
            down_x: 0.0,
            down_y: 0.0,
            orig_pitch: 60,
            orig_start: 1.0,
            orig_length: 0.5,
            delta_beats: 2.0,
            delta_pitches: 2,
            copy: true,
            others: Vec::new(),
            voice: 0,
        });
        app.commit_piano_edit();

        let after = parse_midi_notes(&core.midi_notes_json(), |sample| {
            core.samples_to_beats(sample)
        });
        assert_eq!(after.len(), 2, "copy commit must clone the note");
        assert_eq!(after[0].pitch, 60);
        assert!((after[0].start_beat - 1.0).abs() < 0.001);
        assert_eq!(after[1].pitch, 62);
        assert!((after[1].start_beat - 3.0).abs() < 0.001);
    }

    #[test]
    fn previews_ctrl_drag_copy_ghost() {
        let Ok(output) = std::env::var("HIRARI_COPY_DRAG_SHOT") else {
            return;
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(60, 1.0), (64, 1.5)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.5);
            core.set_midi_note(track, pitch, 93, start, end - start);
        }
        app.show_genesis.set(false);
        app.refresh_arrange_state(&core);
        app.arrange_snap_division.set(16.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let mut event_at = |phase, beat| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.control = true;
            event
        };
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Down, 1.25)));
        assert!(app.move_copy);
        assert!(app.on_canvas_pointer_event("arrange", event_at(CanvasPointerPhase::Moved, 9.25)));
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
    fn cursor_reflects_locked_and_tool_gestures() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let audio = core.add_audio_track();
        assert_ne!(audio, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-cursor-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut bytes = Vec::new();
        let frames: u32 = 48_000;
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
        assert!(core.add_region(audio, &wav.to_string_lossy(), 0.0));
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == audio).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let clip_id = tracks[lane].clips[0].id;
        // Near the clip bottom: below the gain line and fade handles,
        // so only the trim edge is hit-testable there.
        let (lane_top, lane_height) = geometry.clip_lane(lane, false, false);
        let clip_height = (lane_height - 4.0).clamp(2.0, 42.0);
        let y = f64::from(lane_top + (lane_height - clip_height) / 2.0 + clip_height - 1.0);
        let edge_x = f64::from(geometry.x_for_beat(0.0));

        // Baseline: select tool over an unlocked trim edge resizes.
        assert_eq!(
            app.canvas_cursor("arrange", edge_x, y),
            Some(ame_ui::CursorIcon::EwResize)
        );
        // Locked clip: Down only selects, so no resize promise.
        assert!(core.set_region_locked(audio, clip_id as u32, true));
        app.refresh_arrange_state(&core);
        assert_eq!(
            app.canvas_cursor("arrange", edge_x, y),
            Some(ame_ui::CursorIcon::Pointer)
        );
        assert!(core.set_region_locked(audio, clip_id as u32, false));
        app.refresh_arrange_state(&core);
        // Split tool splits on Down — still no trim promise.
        app.arrange_tool.set(2);
        assert_eq!(
            app.canvas_cursor("arrange", edge_x, y),
            Some(ame_ui::CursorIcon::Pointer)
        );
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn cursor_reflects_piano_zones() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(1.0);
        let end = core.beats_to_samples(1.5);
        core.set_midi_note(track, 60, 100, start, end - start);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let notes = app.piano_notes.get();
        assert!(!notes.is_empty());
        let geometry = piano_roll_geometry(800.0, 360.0, 32.0, &notes);
        app.piano_geometry = geometry;
        app.piano_canvas_height = 400.0;

        let note_y = f64::from(geometry.y_for_pitch(60));
        // Just inside the note's right edge: note_at is end-exclusive,
        // and the resize zone is the last 6px inside the note.
        let right_edge = f64::from(geometry.x_for_beat(1.5)) - 3.0;
        assert_eq!(
            app.canvas_cursor("piano", right_edge, note_y),
            Some(ame_ui::CursorIcon::EwResize),
            "right-edge resize zone must advertise resize"
        );
        assert_eq!(
            app.canvas_cursor(
                "piano",
                f64::from(geometry.x_for_beat(8.0)),
                f64::from(geometry.y_for_pitch(72))
            ),
            Some(ame_ui::CursorIcon::Crosshair),
            "empty grid draws on Down, so it must advertise crosshair"
        );
        assert_eq!(
            app.canvas_cursor("piano", 100.0, 395.0),
            Some(ame_ui::CursorIcon::NsResize),
            "velocity lane must advertise vertical drag"
        );

        app.arrange_locked.set(true);
        assert_eq!(
            app.canvas_cursor("piano", right_edge, note_y),
            Some(ame_ui::CursorIcon::Pointer),
            "locked notes only select on Down"
        );
        assert_eq!(app.canvas_cursor("piano", 100.0, 395.0), None);
    }

    #[test]
    fn piano_shift_marquee_and_click_toggle_then_group_move() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(60u8, 1.0f64), (64u8, 1.5f64)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.5);
            core.set_midi_note(track, pitch, 100, start, end - start);
        }
        app.piano_track.set(track);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let notes = app.piano_notes.get();
        assert_eq!(notes.len(), 2);
        let g60 = notes.iter().position(|note| note.pitch == 60).unwrap();
        let g64 = notes.iter().position(|note| note.pitch == 64).unwrap();
        let geometry = piano_roll_geometry(800.0, 360.0, 32.0, &notes);
        app.piano_geometry = geometry;
        app.piano_canvas_height = 400.0;
        let row = f64::from(geometry.px_per_pitch);
        let at = |beat: f64, pitch: u8| {
            (
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_pitch(pitch)) + row / 2.0,
            )
        };
        let shift_pointer = |phase: CanvasPointerPhase, x: f64, y: f64| {
            let mut event = pointer(phase, x, y);
            event.modifiers.shift = true;
            event
        };

        // Shift-drag marquee over the empty grid selects both notes.
        let (x1, y1) = at(8.0, 72);
        let (x2, y2) = at(0.5, 60);
        assert!(
            app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Down, x1, y1))
        );
        assert!(
            app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Moved, x2, y2))
        );
        assert!(app.piano_marquee.is_some(), "marquee must be live mid-drag");
        assert!(app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Up, x2, y2)));
        let selected = app.selected_notes.get();
        assert_eq!(selected.len(), 2, "marquee must select both notes");
        assert!(selected.contains(&g60) && selected.contains(&g64));

        // Shift-click toggles one note back out.
        let (cx, cy) = at(1.25, 60);
        assert!(
            app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Down, cx, cy))
        );
        assert!(app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Up, cx, cy)));
        let selected = app.selected_notes.get();
        assert_eq!(selected, vec![g64], "shift-click must toggle the note out");
        assert_eq!(app.selected_note.get(), Some(g64));

        // Shift-click it back in, then a plain drag on a selected note
        // moves the whole group by the same delta.
        assert!(
            app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Down, cx, cy))
        );
        assert!(app.on_canvas_pointer_event("piano", shift_pointer(CanvasPointerPhase::Up, cx, cy)));
        assert_eq!(app.selected_notes.get().len(), 2);
        let (dx, dy) = (
            f64::from(geometry.x_for_beat(3.25)),
            f64::from(geometry.y_for_pitch(62)) + row / 2.0,
        );
        assert!(app.on_canvas_pointer_event("piano", pointer(CanvasPointerPhase::Down, cx, cy)));
        let others = app
            .piano_edit
            .as_ref()
            .expect("group drag must arm an edit")
            .others
            .len();
        assert_eq!(others, 1, "the other selected note must ride along");
        assert!(app.on_canvas_pointer_event("piano", pointer(CanvasPointerPhase::Moved, dx, dy)));
        assert!(app.on_canvas_pointer_event("piano", pointer(CanvasPointerPhase::Up, dx, dy)));
        let moved = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        });
        assert_eq!(moved.len(), 2);
        let by_pitch = |pitch: u8| {
            moved
                .iter()
                .find(|note| note.pitch == pitch)
                .unwrap_or_else(|| panic!("pitch {pitch} must exist after group move"))
        };
        assert!((by_pitch(62).start_beat - 3.0).abs() < 0.001);
        assert!((by_pitch(66).start_beat - 3.5).abs() < 0.001);
        assert!(
            app.selected_notes.get().is_empty() && app.selected_note.get().is_none(),
            "the commit must clear the multi-selection"
        );
    }

    #[test]
    fn arrange_shift_click_and_marquee_select_multiple_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track_a = core.add_instrument_track();
        let track_b = core.add_instrument_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        for track in [track_a, track_b] {
            let start = core.beats_to_samples(1.0);
            let end = core.beats_to_samples(1.5);
            core.set_midi_note(track, 60, 100, start, end - start);
        }
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let clip_a = tracks[lane_a].clips[0].id;
        let clip_b = tracks[lane_b].clips[0].id;
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let shift_at = |phase: CanvasPointerPhase, beat: f64, lane: usize| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = true;
            event
        };

        // Shift-click accumulates both clips (primary follows the click).
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 1.25, lane_a)));
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 1.25, lane_a))
        );
        assert_eq!(app.selected_clips.get(), vec![(track_a, clip_a)]);
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 1.25, lane_b)));
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 1.25, lane_b))
        );
        let selected = app.selected_clips.get();
        assert_eq!(selected.len(), 2, "shift-click must accumulate clips");
        assert!(selected.contains(&(track_a, clip_a)));
        assert!(selected.contains(&(track_b, clip_b)));
        assert_eq!(app.selected_clip.get(), Some((track_b, clip_b)));

        // Shift-drag marquee across both lanes keeps (and re-finds) both.
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 20.0, lane_a)));
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Moved, 0.5, lane_b)));
        assert!(
            app.arrange_marquee.is_some(),
            "marquee must be live mid-drag"
        );
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 0.5, lane_b))
        );
        assert_eq!(app.selected_clips.get().len(), 2);
        assert!(app.status.get().contains("CLIPS SELECTED"));

        // A plain press on a selected clip keeps the group (so it can be
        // group-dragged); a plain press with no drag is a no-op commit.
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(
                CanvasPointerPhase::Down,
                f64::from(geometry.x_for_beat(1.25)),
                f64::from(geometry.y_for_lane(lane_a) + geometry.lane_height / 2.0),
            )
        ));
        assert_eq!(
            app.selected_clips.get().len(),
            2,
            "pressing a selected clip must keep the multi-selection"
        );
        assert_eq!(app.selected_clip.get(), Some((track_a, clip_a)));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(
                CanvasPointerPhase::Up,
                f64::from(geometry.x_for_beat(1.25)),
                f64::from(geometry.y_for_lane(lane_a) + geometry.lane_height / 2.0),
            )
        ));
        assert_eq!(app.selected_clips.get().len(), 2);
        // Toggle A back out; a plain press on the now-single selection
        // resets the extras.
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 1.25, lane_a)));
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 1.25, lane_a))
        );
        assert_eq!(app.selected_clips.get(), vec![(track_b, clip_b)]);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(
                CanvasPointerPhase::Down,
                f64::from(geometry.x_for_beat(1.25)),
                f64::from(geometry.y_for_lane(lane_b) + geometry.lane_height / 2.0),
            )
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(
                CanvasPointerPhase::Up,
                f64::from(geometry.x_for_beat(1.25)),
                f64::from(geometry.y_for_lane(lane_b) + geometry.lane_height / 2.0),
            )
        ));
        assert!(app.selected_clips.get().is_empty());
        assert_eq!(app.selected_clip.get(), Some((track_b, clip_b)));
    }

    #[test]
    fn previews_multi_select_marquee() {
        let Ok(output) = std::env::var("HIRARI_MULTISELECT_SHOT") else {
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
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane_a = tracks.iter().position(|item| item.id == track_a).unwrap();
        let lane_b = tracks.iter().position(|item| item.id == track_b).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        let shift_at = |phase: CanvasPointerPhase, beat: f64, lane: usize| {
            let mut event = pointer(
                phase,
                f64::from(geometry.x_for_beat(beat as f32)),
                f64::from(geometry.y_for_lane(lane) + geometry.lane_height / 2.0),
            );
            event.modifiers.shift = true;
            event
        };
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 4.5, lane_a))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 4.5, lane_a))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 4.5, lane_b))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Up, 4.5, lane_b))
        );
        assert_eq!(app.selected_clips.get().len(), 2);
        // Leave a marquee live so the shot shows the drag rectangle too.
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Down, 16.0, lane_a)));
        assert!(app
            .on_canvas_pointer_event("arrange", shift_at(CanvasPointerPhase::Moved, 0.5, lane_b)));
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
