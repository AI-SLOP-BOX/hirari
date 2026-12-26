

    #[test]
    fn ctrl_g_goto_position_modal_parses_bars_and_moves_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "View", "view.goto_position"),
            "View menu must carry view.goto_position"
        );
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "g", ctrl));
        assert!(app.goto_position_open.get());
        assert_eq!(app.status.get(), "GO TO POSITION");
        app.modal_fade.set(1.0);
        app.screen_fade_from.set("ARRANGE".to_owned());
        app.screen_fade.set(1.0);
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        harness.app_mut().modal_fade.set(1.0);
        let _ = harness.advance_time_by(std::time::Duration::from_millis(220));
        let _ = harness.refresh();
        assert!(
            harness.find_button_by_action("goto.apply").is_some(),
            "Go to Position overlay must paint its Go button"
        );
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text == "Go to Position"),
            "Go to Position overlay must paint its title: {texts:?}"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "Go to Position overlay must fit: {:?}",
            harness.layout_overflows()
        );
        if let Ok(path) = std::env::var("HIRARI_GOTO_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
        harness.app_mut().goto_position_text.set("5.2.0".to_owned());
        invoke(harness.app_mut(), "goto.apply");
        assert!(!harness.app().goto_position_open.get());
        assert!((harness.app().playhead_beats.get() - 17.0).abs() < 0.001);
        assert_eq!(
            core.get_playhead(),
            core.beats_to_samples(17.0),
            "Go to Position must move the engine playhead"
        );
        assert_eq!(harness.app().status.get(), "GO TO 5.2.000");

        assert!(press(harness.app_mut(), "g", ctrl));
        harness.app_mut().goto_position_text.set("   ".to_owned());
        invoke(harness.app_mut(), "goto.apply");
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Enter a bar.beat.tick position")
        );
        assert!(harness.app().goto_position_open.get());
        harness.app_mut().goto_position_text.set("1.5.0".to_owned());
        invoke(harness.app_mut(), "goto.apply");
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Beat is outside this bar")
        );
        harness
            .app_mut()
            .goto_position_text
            .set("1.1.960".to_owned());
        invoke(harness.app_mut(), "goto.apply");
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Tick must be 0–959")
        );
        harness.app_mut().goto_position_text.set("abc".to_owned());
        invoke(harness.app_mut(), "goto.apply");
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Invalid bar number")
        );
        harness.app_mut().goto_position_text.set("9999".to_owned());
        invoke(harness.app_mut(), "goto.apply");
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Bar must be between 1 and 2000")
        );
        harness
            .app_mut()
            .goto_position_text
            .set("3.4.480".to_owned());
        invoke(harness.app_mut(), "goto.apply");
        assert!((harness.app().playhead_beats.get() - 11.5).abs() < 0.001);
        assert_eq!(harness.app().status.get(), "GO TO 3.4.480");
        assert!(press(harness.app_mut(), "g", ctrl));
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert!(!harness.app().goto_position_open.get());
        invoke(harness.app_mut(), "view.goto_position");
        assert!(harness.app().goto_position_open.get());
        invoke(harness.app_mut(), "goto.cancel");
        assert!(!harness.app().goto_position_open.get());

        assert!(core.set_time_signature_event(0.0, 6, 8));
        assert!(press(harness.app_mut(), "g", ctrl));
        harness.app_mut().goto_position_text.set("2.3.0".to_owned());
        invoke(harness.app_mut(), "goto.apply");
        assert!(
            (harness.app().playhead_beats.get() - 4.0).abs() < 0.001,
            "bar 2 beat 3 in 6/8 is quarter-note beat 4.0: {}",
            harness.app().playhead_beats.get()
        );
        assert_eq!(harness.app().status.get(), "GO TO 2.3.000");
    }

    #[test]
    fn arrange_trim_selected_clips_to_cycle_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-trim-cycle-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip_state = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| {
                        (
                            clip.id,
                            clip.start_beat,
                            clip.length_beats,
                            clip.trim_start,
                            clip.trim_end,
                        )
                    })
            })
        };
        let (clip_id, start, len, trim_start, trim_end) =
            clip_state(&app).expect("seeded clip must exist");
        app.selected_clip.set(Some((track, clip_id)));
        app.refresh_arrange_state(&core);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Arrange", "arrange.trim_to_cycle"),
            "Arrange menu must carry arrange.trim_to_cycle"
        );
        app.cycle_start_beats.set(start + len * 0.25);
        app.cycle_end_beats.set(start + len * 0.75);
        invoke(&mut app, "arrange.trim_to_cycle");
        assert_eq!(app.status.get(), "CLIP TRIMMED TO CYCLE");
        let (_, trimmed_start, trimmed_len, new_trim_start, new_trim_end) =
            clip_state(&app).expect("clip must still exist");
        assert!((trimmed_start - (start + len * 0.25)).abs() < 0.05);
        assert!((trimmed_len - len * 0.5).abs() < 0.05);
        assert!((new_trim_start - 0.25).abs() < 0.03);
        assert!((new_trim_end - 0.75).abs() < 0.03);
        core.undo();
        app.refresh_arrange_state(&core);
        let (_, restored_start, restored_len, restored_trim_start, restored_trim_end) =
            clip_state(&app).expect("clip must exist after undo");
        assert!((restored_start - start).abs() < 0.002);
        assert!((restored_len - len).abs() < 0.002);
        assert!((restored_trim_start - trim_start).abs() < 0.002);
        assert!((restored_trim_end - trim_end).abs() < 0.002);
        app.cycle_start_beats.set(start);
        app.cycle_end_beats.set(start + len);
        invoke(&mut app, "arrange.trim_to_cycle");
        assert_eq!(app.status.get(), "CLIPS ALREADY WITHIN CYCLE");
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(0.0);
        invoke(&mut app, "arrange.trim_to_cycle");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No cycle range")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn punch_locators_from_cycle_selection_and_cycle_from_punch_menu() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-punch-range-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 2.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.punch_from_cycle",
            "arrange.punch_from_selection",
            "arrange.cycle_from_punch",
        ] {
            assert!(
                menu_has(&table, "Arrange", id),
                "Arrange menu must carry {id}"
            );
        }

        // No cycle range yet: the action refuses with feedback.
        invoke(&mut app, "arrange.punch_from_cycle");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Set a cycle range first")
        );

        // Cycle -> punch keeps an armed punch state and copies the samples.
        let cycle_start = core.beats_to_samples(2.0);
        let cycle_end = core.beats_to_samples(6.0);
        assert!(core.set_cycle_range(cycle_start, cycle_end, true));
        assert!(core.set_punch_points(
            Some(core.beats_to_samples(1.0)),
            Some(core.beats_to_samples(1.5)),
            true,
        ));
        invoke(&mut app, "arrange.punch_from_cycle");
        assert_eq!(core.punch_start_sample(), Some(cycle_start));
        assert_eq!(core.punch_end_sample(), Some(cycle_end));
        assert!(core.is_punch_enabled());
        assert!(
            app.transport_feedback
                .get()
                .unwrap_or_default()
                .starts_with("Punch in "),
            "punch feedback must name the locators: {:?}",
            app.transport_feedback.get()
        );
        assert!(core.set_punch_points(None, None, false));

        // Punch -> cycle enables the loop and refreshes the local brace.
        let punch_start = core.beats_to_samples(3.0);
        let punch_end = core.beats_to_samples(5.0);
        assert!(core.set_punch_points(Some(punch_start), Some(punch_end), false));
        invoke(&mut app, "arrange.cycle_from_punch");
        assert!(core.is_loop_enabled());
        assert!(app.loop_enabled.get());
        assert_eq!(core.cycle_start_sample(), punch_start);
        assert_eq!(core.cycle_end_sample(), punch_end);
        assert!((app.cycle_start_beats.get() - 3.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 5.0).abs() < 0.01);
        assert!(app.status.get().starts_with("CYCLE RANGE"));
        assert!(core.set_punch_points(None, None, false));
        invoke(&mut app, "arrange.cycle_from_punch");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Set punch in and out first")
        );

        // Selection -> punch spans the selected clip.
        let (clip_id, clip_start, clip_len) = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("seeded clip must exist");
        app.selected_clip.set(Some((track, clip_id)));
        app.refresh_arrange_state(&core);
        invoke(&mut app, "arrange.punch_from_selection");
        assert_eq!(
            core.punch_start_sample(),
            Some(core.beats_to_samples(f64::from(clip_start)))
        );
        assert_eq!(
            core.punch_end_sample(),
            Some(core.beats_to_samples(f64::from(clip_start + clip_len)))
        );
        app.selected_clip.set(None);
        app.refresh_arrange_state(&core);
        invoke(&mut app, "arrange.punch_from_selection");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn section_move_left_and_copy_to_playhead_menu_actions_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-section-edit-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip_span = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (clip.start_beat, clip.length_beats))
            })
        };
        let (start, len) = clip_span(&app).expect("seeded clip must exist");
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.section_move_left",
            "arrange.section_copy_to_playhead",
        ] {
            assert!(
                menu_has(&table, "Arrange", id),
                "Arrange menu must carry {id}"
            );
        }
        let streams = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.clips.len())
                    .unwrap_or(0)
            })
        };
        // Cycle over the clip only; copying onto the playhead inside the
        // cycle range is refused while leaving the project untouched.
        app.cycle_start_beats.set(start);
        app.cycle_end_beats.set(start + len);
        app.playhead_beats.set(f64::from(start + 1.0));
        invoke(&mut app, "arrange.section_copy_to_playhead");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Move the playhead outside the cycle range")
        );
        assert_eq!(streams(&app), 1);
        // Copy to a playhead after the cycle range duplicates the region.
        let target = f64::from(start + len) + 4.0;
        app.playhead_beats.set(target);
        invoke(&mut app, "arrange.section_copy_to_playhead");
        assert_eq!(app.status.get(), "SECTION COPIED TO PLAYHEAD");
        assert_eq!(streams(&app), 2);
        let copied_start = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .and_then(|candidate| candidate.clips.last())
                .map(|clip| clip.start_beat)
        });
        assert!(
            copied_start.is_some_and(|copied| (copied - target as f32).abs() < 0.05),
            "copy must land on the playhead: {copied_start:?}"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(streams(&app), 1);
        // Move the cycle section one length left; the brace follows.
        app.cycle_start_beats.set(start);
        app.cycle_end_beats.set(start + len);
        invoke(&mut app, "arrange.section_move_left");
        assert_eq!(app.status.get(), "SECTION MOVED LEFT");
        assert!(
            clip_span(&app).is_some_and(|(moved, moved_len)| (moved - (start - len)).abs() < 0.05
                && (moved_len - len).abs() < 0.05),
            "clip must move left by one cycle length: {:?}",
            clip_span(&app)
        );
        assert!((app.cycle_start_beats.get() - (start - len)).abs() < 0.05);
        assert!((app.cycle_end_beats.get() - start).abs() < 0.05);
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            clip_span(&app).is_some_and(|(restored, restored_len)| {
                (restored - start).abs() < 0.05 && (restored_len - len).abs() < 0.05
            }),
            "undo must restore the original section position"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn clip_rename_shortcut_context_and_overlay_commit_validate_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-rename-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let (clip_id, original) = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (clip.id, clip.name.clone()))
            })
            .expect("seeded audio clip must exist");
        app.selected_clip.set(Some((track, clip_id)));
        app.refresh_arrange_state(&core);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Arrange", "arrange.rename_clip"),
            "Arrange menu must carry arrange.rename_clip"
        );
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "n", alt_shift));
        assert_eq!(app.clip_rename_track.get(), track);
        assert_eq!(app.clip_rename_clip.get(), clip_id);
        assert_eq!(app.clip_rename_text.get(), original);
        assert_eq!(app.status.get(), "RENAME CLIP");
        app.modal_fade.set(1.0);
        app.screen_fade_from.set("ARRANGE".to_owned());
        app.screen_fade.set(1.0);
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        harness.app_mut().modal_fade.set(1.0);
        let _ = harness.advance_time_by(std::time::Duration::from_millis(220));
        let _ = harness.refresh();
        assert!(
            harness.find_button_by_action("clip.rename.apply").is_some(),
            "clip rename overlay must paint its Apply button"
        );
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text == "Rename Clip"),
            "clip rename overlay must paint its title: {texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|text| text == &format!("Current name: {original}")),
            "clip rename overlay must show the current name: {texts:?}"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "clip rename overlay must fit: {:?}",
            harness.layout_overflows()
        );
        if let Ok(path) = std::env::var("HIRARI_CLIP_RENAME_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
        harness.app_mut().clip_rename_text.set("  ".to_owned());
        invoke(harness.app_mut(), "clip.rename.apply");
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Clip name cannot be empty")
        );
        assert_eq!(harness.app().clip_rename_clip.get(), clip_id);
        harness
            .app_mut()
            .clip_rename_text
            .set("  Lead Vox  ".to_owned());
        invoke(harness.app_mut(), "clip.rename.apply");
        assert_eq!(harness.app().clip_rename_clip.get(), 0);
        let renamed = harness.app().tracks.with(|tracks| {
            tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .and_then(|candidate| candidate.clips.first())
                .map(|clip| clip.name.clone())
        });
        assert_eq!(renamed.as_deref(), Some("Lead Vox"));
        assert_eq!(harness.app().status.get(), "CLIP RENAMED · Lead Vox");
        assert!(
            core.get_project_layout_json().contains("Lead Vox"),
            "renamed region name must reach the project layout JSON"
        );
        core.undo();
        harness.app_mut().refresh_arrange_state(&core);
        let restored = harness.app().tracks.with(|tracks| {
            tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .and_then(|candidate| candidate.clips.first())
                .map(|clip| clip.name.clone())
        });
        assert_eq!(restored.as_deref(), Some(original.as_str()));
        harness.app_mut().selected_clip.set(Some((track, clip_id)));
        invoke(harness.app_mut(), "arrange.rename_clip");
        assert_eq!(harness.app().clip_rename_clip.get(), clip_id);
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert_eq!(harness.app().clip_rename_clip.get(), 0);
        invoke(
            harness.app_mut(),
            &format!("ctx.clip.rename.{track}.{clip_id}"),
        );
        assert_eq!(harness.app().clip_rename_clip.get(), clip_id);
        invoke(harness.app_mut(), "clip.rename.cancel");
        assert_eq!(harness.app().clip_rename_clip.get(), 0);
        harness.app_mut().arrange_locked.set(true);
        harness.app_mut().selected_clip.set(Some((track, clip_id)));
        assert!(press(harness.app_mut(), "n", alt_shift));
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(harness.app().clip_rename_clip.get(), 0);
        harness.app_mut().arrange_locked.set(false);
        harness.app_mut().selected_clip.set(None);
        assert!(press(harness.app_mut(), "n", alt_shift));
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn split_ranged_marker_at_playhead_is_one_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.upsert_marker_with_end_beat(1, "Chorus", 8.0, "#e05a6d", Some(16.0)));
        app.markers.set(parse_markers(&core.markers_json()));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Arrange", "arrange.split_marker_range"),
            "Arrange Markers submenu must carry arrange.split_marker_range"
        );
        let before_count = app.markers.get().len();
        let expected_new_id = app
            .markers
            .get()
            .iter()
            .map(|marker| marker.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        app.playhead_beats.set(12.0);
        invoke(&mut app, "arrange.split_marker_range");
        assert_eq!(
            app.status.get(),
            format!("MARKER RANGE SPLIT · Chorus @ 12.00 · NEW MARKER {expected_new_id}")
        );
        let markers = app.markers.get();
        assert_eq!(markers.len(), before_count + 1);
        let first = markers.iter().find(|m| m.id == 1).expect("first half");
        let second = markers
            .iter()
            .find(|m| m.id == expected_new_id)
            .expect("second half");
        assert!((first.beat - 8.0).abs() < 0.01);
        assert_eq!(first.end_beat, Some(12.0));
        assert!((second.beat - 12.0).abs() < 0.01);
        assert_eq!(second.end_beat, Some(16.0));
        assert_eq!(second.label, "Chorus");
        assert_eq!(second.color, [0xe0, 0x5a, 0x6d]);
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));
        let restored = app.markers.get();
        assert_eq!(restored.len(), before_count);
        let original = restored
            .iter()
            .find(|m| m.id == 1)
            .expect("original marker");
        assert_eq!(original.end_beat, Some(16.0));
    }

    #[test]
    fn clear_all_markers_menu_removes_all_and_undo_restores() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.upsert_marker(1, "Verse", 4.0, "#646496"));
        assert!(core.upsert_marker_with_end_beat(2, "Chorus", 8.0, "#e05a6d", Some(12.0)));
        app.markers.set(parse_markers(&core.markers_json()));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Arrange", "arrange.clear_markers"),
            "Arrange Markers submenu must carry arrange.clear_markers"
        );
        invoke(&mut app, "arrange.clear_markers");
        assert_eq!(app.status.get(), "MARKERS CLEARED · 2");
        assert!(app.markers.get().is_empty());
        assert!(parse_markers(&core.markers_json()).is_empty());
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));
        assert_eq!(app.markers.get().len(), 2);
        invoke(&mut app, "arrange.clear_markers");
        assert_eq!(app.status.get(), "MARKERS CLEARED · 2");
        invoke(&mut app, "arrange.clear_markers");
        assert_eq!(app.status.get(), "NO MARKERS TO CLEAR");
        app.arrange_locked.set(true);
        invoke(&mut app, "arrange.clear_markers");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
    }

    #[test]
    fn automation_delete_point_at_playhead_shortcut_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.5, 0.0), (2.0, 1.0, 0.0), (4.0, 0.7, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Arrange", "arrange.auto_delete_at_playhead"),
            "Arrange menu must carry arrange.auto_delete_at_playhead"
        );
        let lane_len = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.volume_automation.len())
                    .unwrap_or(0)
            })
        };
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        app.playhead_beats.set(2.0);
        assert!(press(&mut app, "Named(Backspace)", combo));
        assert_eq!(app.status.get(), "AUTOMATION POINT DELETED @ 2.00");
        assert_eq!(lane_len(&app), 2);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(lane_len(&app), 3);
        app.playhead_beats.set(3.0);
        assert!(press(&mut app, "Named(Backspace)", combo));
        assert_eq!(app.status.get(), "NO AUTOMATION POINT AT PLAYHEAD");
        app.playhead_beats.set(4.0);
        invoke(&mut app, "arrange.auto_delete_at_playhead");
        assert_eq!(app.status.get(), "AUTOMATION POINT DELETED @ 4.00");
        assert_eq!(lane_len(&app), 2);
    }
