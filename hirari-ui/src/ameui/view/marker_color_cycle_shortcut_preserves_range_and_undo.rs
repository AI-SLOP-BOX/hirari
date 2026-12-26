

    #[test]
    fn marker_color_cycle_shortcut_preserves_range_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.upsert_marker_with_end_beat(1, "Chorus", 8.0, "#646496", Some(12.0)));
        app.markers.set(parse_markers(&core.markers_json()));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.playhead_beats.set(8.0);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Arrange", "arrange.cycle_marker_color"),
            "Arrange Markers submenu must carry arrange.cycle_marker_color"
        );
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "k", alt_shift));
        assert_eq!(app.status.get(), "MARKER COLOR #e05a6d · Chorus");
        let marker = |app: &HirariAmeApp| {
            app.markers
                .get()
                .into_iter()
                .find(|marker| marker.id == 1)
                .expect("marker must exist")
        };
        assert_eq!(marker(&app).color, [0xe0, 0x5a, 0x6d]);
        assert_eq!(marker(&app).end_beat, Some(12.0));
        assert!(press(&mut app, "k", alt_shift));
        assert_eq!(app.status.get(), "MARKER COLOR #e8a23a · Chorus");
        assert_eq!(marker(&app).color, [0xe8, 0xa2, 0x3a]);
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));
        assert_eq!(marker(&app).color, [0xe0, 0x5a, 0x6d]);
        assert_eq!(marker(&app).end_beat, Some(12.0));
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));
        assert_eq!(marker(&app).color, [0x64, 0x64, 0x96]);
        app.playhead_beats.set(20.0);
        assert!(press(&mut app, "k", alt_shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No marker at playhead")
        );
        app.playhead_beats.set(5.0);
        assert!(press(&mut app, "k", alt_shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No marker at playhead")
        );
        app.playhead_beats.set(8.0);
        app.arrange_locked.set(true);
        assert!(press(&mut app, "k", alt_shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
    }

    #[test]
    fn marker_rename_shortcut_overlay_commits_and_validates() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.upsert_marker(1, "Verse A", 4.0, "#646496"));
        app.markers.set(parse_markers(&core.markers_json()));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.playhead_beats.set(4.0);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Arrange", "arrange.rename_marker"),
            "Arrange Markers submenu must carry arrange.rename_marker"
        );
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "m", ctrl_alt));
        assert_eq!(app.marker_rename_target.get(), 1);
        assert_eq!(app.marker_rename_text.get(), "Verse A");
        assert_eq!(app.status.get(), "RENAME MARKER");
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
            harness
                .find_button_by_action("marker.rename.apply")
                .is_some(),
            "marker rename overlay must paint its Apply button"
        );
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text == "Rename Marker"),
            "marker rename overlay must paint its title: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "Beat 4.00 · Verse A"),
            "marker rename overlay must show beat and current label: {texts:?}"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "marker rename overlay must fit: {:?}",
            harness.layout_overflows()
        );
        if let Ok(path) = std::env::var("HIRARI_MARKER_RENAME_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
        harness.app_mut().marker_rename_text.set("  ".to_owned());
        invoke(harness.app_mut(), "marker.rename.apply");
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Marker name cannot be empty")
        );
        assert_eq!(harness.app().marker_rename_target.get(), 1);
        harness
            .app_mut()
            .marker_rename_text
            .set("Chorus".to_owned());
        invoke(harness.app_mut(), "marker.rename.apply");
        assert_eq!(harness.app().marker_rename_target.get(), 0);
        let renamed = harness
            .app()
            .markers
            .get()
            .into_iter()
            .find(|marker| marker.id == 1)
            .map(|marker| marker.label);
        assert_eq!(renamed.as_deref(), Some("Chorus"));
        assert!(
            harness.app().status.get().contains("MARKER RENAMED"),
            "marker rename must report success: {}",
            harness.app().status.get()
        );
        core.undo();
        harness
            .app_mut()
            .markers
            .set(parse_markers(&core.markers_json()));
        let reverted = harness
            .app()
            .markers
            .get()
            .into_iter()
            .find(|marker| marker.id == 1)
            .map(|marker| marker.label);
        assert_eq!(reverted.as_deref(), Some("Verse A"));
        assert!(press(harness.app_mut(), "m", ctrl_alt));
        assert_eq!(harness.app().marker_rename_target.get(), 1);
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert_eq!(harness.app().marker_rename_target.get(), 0);
        harness.app_mut().playhead_beats.set(20.0);
        assert!(press(harness.app_mut(), "m", ctrl_alt));
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("No marker at playhead")
        );
        assert_eq!(harness.app().marker_rename_target.get(), 0);
        harness.app_mut().playhead_beats.set(4.0);
        invoke(harness.app_mut(), "arrange.rename_marker");
        assert_eq!(harness.app().marker_rename_target.get(), 1);
        invoke(harness.app_mut(), "marker.rename.cancel");
        assert_eq!(harness.app().marker_rename_target.get(), 0);
        harness.app_mut().arrange_locked.set(true);
        assert!(press(harness.app_mut(), "m", ctrl_alt));
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(harness.app().marker_rename_target.get(), 0);
    }

    #[test]
    fn marker_navigation_and_cycle_from_selection_shortcuts() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.upsert_marker(1, "Intro", 4.0, "#646496"));
        assert!(core.upsert_marker(2, "Chorus", 8.0, "#646496"));
        let snapshot = app.menu_snapshot();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        let arrange_has = |id: &str| menu_has(&table, "Arrange", id);
        for id in [
            "arrange.add_marker",
            "arrange.prev_marker",
            "arrange.next_marker",
            "arrange.cycle_from_selection",
            "arrange.split_at_playhead",
            "arrange.mute_selected_clip",
            "arrange.reverse_selected_clip",
            "arrange.lock_selected_clip",
            "arrange.clip_gain_up",
            "arrange.clip_gain_down",
            "arrange.reset_clip_gain",
            "arrange.reset_clip_fades",
            "arrange.cycle_clip_loop",
            "arrange.cycle_clip_fade_in_shape",
            "arrange.cycle_clip_fade_out_shape",
            "arrange.clip_pitch_up",
            "arrange.clip_pitch_down",
            "arrange.reset_clip_pitch",
            "arrange.reset_clip_trim",
            "arrange.fill_cycle",
            "arrange.ripple_delete",
            "arrange.cycle_auto_curve",
            "arrange.auto_add_point",
            "arrange.auto_lane_clear",
            "arrange.cycle_from_marker",
            "arrange.zoom_cycle",
            "arrange.delete_marker",
            "arrange.auto_scroll_toggle",
        ] {
            assert!(arrange_has(id), "Arrange menu must carry {id}");
        }
        app.refresh_arrange_state(&core);
        app.markers.set(parse_markers(&core.markers_json()));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.playhead_beats.set(0.0);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", ctrl));
        assert!((app.playhead_beats.get() - 4.0).abs() < 0.001);
        assert!(app.status.get().contains("Intro"));
        assert!(press(&mut app, "Named(Right)", ctrl));
        assert!((app.playhead_beats.get() - 8.0).abs() < 0.001);
        assert!(press(&mut app, "Named(Right)", ctrl));
        assert_eq!(app.status.get(), "NO NEXT MARKER");
        assert!(press(&mut app, "Named(Left)", ctrl));
        assert!((app.playhead_beats.get() - 4.0).abs() < 0.001);
        invoke(&mut app, "arrange.next_marker");
        assert!((app.playhead_beats.get() - 8.0).abs() < 0.001);
        invoke(&mut app, "arrange.prev_marker");
        assert!((app.playhead_beats.get() - 4.0).abs() < 0.001);
        app.playhead_beats.set(3.0);
        let shift_m = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "m", shift_m));
        assert_eq!(app.markers.get().len(), 3, "Shift+M adds a marker");
        assert!(
            app.markers.get().iter().any(|marker| marker.beat == 3.0),
            "the new marker lands on the playhead beat"
        );
        assert!(app.status.get().contains("MARKER ADDED"));
        invoke(&mut app, "arrange.add_marker");
        assert_eq!(app.markers.get().len(), 4, "Arrange menu adds a marker too");
        invoke(&mut app, "arrange.delete_marker");
        assert_eq!(
            app.markers.get().len(),
            3,
            "Delete Marker at Playhead removes the marker on the playhead"
        );
        assert!(app.status.get().starts_with("MARKER DELETED"));

        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-cycle-sel-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 330.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        let clip = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("seeded region publishes a clip");
        app.selected_clip.set(Some((track, clip.0)));
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "l", shift));
        assert!(app.loop_enabled.get(), "Shift+L enables the cycle");
        assert!((app.cycle_start_beats.get() - clip.1).abs() < 0.001);
        assert!((app.cycle_end_beats.get() - (clip.1 + clip.2)).abs() < 0.001);
        assert!(
            app.status.get().starts_with("CYCLE RANGE"),
            "cycle from selection must report: {}",
            app.status.get()
        );
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "z", alt_ctrl));
        assert!(
            app.arrange_zoom.get() > 1.0,
            "Ctrl+Alt+Z zooms to the cycle range"
        );
        assert!(
            app.status.get().starts_with("ZOOM TO CYCLE"),
            "zoom to cycle must report: {}",
            app.status.get()
        );
        let gain_before = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.gain)
            })
            .unwrap();
        let alt_key = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", alt_key));
        let gain_up = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.gain)
            })
            .unwrap();
        assert!(
            gain_up > gain_before,
            "Alt+Up raises the selected clip gain: {gain_before} -> {gain_up}"
        );
        assert!(
            app.status.get().starts_with("CLIP GAIN"),
            "gain nudge must report dB: {}",
            app.status.get()
        );
        assert!(press(&mut app, "Named(Down)", alt_key));
        let gain_back = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.gain)
            })
            .unwrap();
        assert!((gain_back - gain_before).abs() < 0.001);
        app.playhead_beats.set(f64::from(clip.1 + clip.2 * 0.5));
        assert!(press(&mut app, "e", ctrl));
        let split_count = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(split_count, 2, "Ctrl+E splits the selected clip");
        assert!(
            app.status.get().starts_with("CLIP SPLIT"),
            "split must report: {}",
            app.status.get()
        );
        invoke(&mut app, "arrange.split_at_playhead");
        assert!(
            app.transport_feedback
                .get()
                .as_deref()
                .is_some_and(|msg| msg.contains("Playhead must be inside")),
            "menu split outside the clip reports the playhead rule"
        );
        app.selected_clip.set(None);
        app.transport_feedback.set(None);
        assert!(press(&mut app, "l", shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn track_duplicate_mixer_reset_and_undo_history_actions() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "ALPHA"));
        assert!(core.set_volume(track, 0.5));
        assert!(core.set_pan(track, -0.5));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(track);
        let before_tracks = app.tracks.get().len();
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "d", alt_ctrl));
        assert_eq!(
            app.tracks.get().len(),
            before_tracks + 1,
            "Ctrl+Alt+D duplicates the selected track"
        );
        let copy = app.piano_track.get();
        assert_ne!(copy, track, "the duplicate becomes selected");
        let copy_name = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == copy).map(|t| t.name.clone()))
            .unwrap_or_default();
        assert!(
            copy_name.contains("ALPHA"),
            "duplicate keeps the source name with a copy suffix: {copy_name}"
        );
        assert!(core.undo_depth() > 0, "duplicate records one undo step");

        invoke(&mut app, "mix.reset_volume_selected");
        assert_eq!(
            app.tracks
                .with(|tracks| tracks.iter().find(|t| t.id == copy).map(|t| t.volume)),
            Some(1.0),
            "Mix menu reset returns the selected fader to unity"
        );
        invoke(&mut app, "mix.reset_pan_selected");
        assert_eq!(
            app.tracks
                .with(|tracks| tracks.iter().find(|t| t.id == copy).map(|t| t.pan)),
            Some(0.0),
            "Mix menu reset centers the selected pan"
        );
        assert!(press(&mut app, "h", alt_ctrl));
        assert!(
            app.show_undo_history_overlay.get(),
            "Ctrl+Alt+H opens the Undo History overlay"
        );
        assert_eq!(app.status.get(), "UNDO HISTORY");
        assert_eq!(
            app.workspace_screen.get(),
            "ARRANGE",
            "Undo History no longer leaves the current workspace"
        );
        invoke(&mut app, "history.overlay.dismiss");
        assert!(!app.show_undo_history_overlay.get());
        invoke(&mut app, "edit.undo_history");
        assert!(app.show_undo_history_overlay.get());
        app.workspace_screen.set("PROJECT".to_owned());
        invoke(&mut app, "edit.undo_history");
        assert_eq!(app.workspace_screen.get(), "PROJECT");
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        assert!(
            harness
                .find_button_by_action("history.overlay.dismiss")
                .is_some(),
            "Undo History overlay must paint a Close button"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "Undo History overlay must fit the window: {:?}",
            harness.layout_overflows()
        );
        let depth_before = core.undo_depth();
        assert!(
            depth_before > 0,
            "duplicate step must leave an undo entry to step through"
        );
        assert!(press(
            harness.app_mut(),
            "Named(Up)",
            KeyModifiers::default()
        ));
        assert_eq!(
            core.undo_depth(),
            depth_before - 1,
            "Up in the Undo History overlay steps one undo back"
        );
        assert!(
            harness.app().show_undo_history_overlay.get(),
            "stepping keeps the Undo History overlay open"
        );
        assert!(press(
            harness.app_mut(),
            "Named(Down)",
            KeyModifiers::default()
        ));
        assert_eq!(
            core.undo_depth(),
            depth_before,
            "Down in the Undo History overlay steps one redo forward"
        );
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert!(!harness.app().show_undo_history_overlay.get());
        assert_eq!(
            parse_ctx_menu_action("ctx.track.duplicate.4"),
            Some(CtxMenuAction::TrackDuplicate(4))
        );
    }

    #[test]
    fn mixer_keyboard_selection_centers_the_strip_in_a_large_session() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let mut ids = Vec::new();
        for _ in 0..24 {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            ids.push(id);
        }
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.viewport_width.set(1024);
        app.mixer_canvas_scale_x = 1.0;
        app.mixer_scroll_offset.set(0.0);
        app.piano_track.set(ids[19]);
        assert!(press(&mut app, "Named(Down)", KeyModifiers::default()));
        assert_eq!(app.piano_track.get(), ids[20]);
        assert!(
            app.mixer_scroll_offset.get() > 0.0,
            "arrow selection must center the off-screen strip: {}",
            app.mixer_scroll_offset.get()
        );
        assert!(
            app.status.get().starts_with("TRACK "),
            "selection status must still name the track: {}",
            app.status.get()
        );
    }
