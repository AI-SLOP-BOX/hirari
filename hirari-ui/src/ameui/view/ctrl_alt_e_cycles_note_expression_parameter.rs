

    #[test]
    fn ctrl_alt_e_cycles_note_expression_parameter() {
        use crate::ameui::shell::draw_piano::{
            piano_note_expression_parameter, set_piano_note_expression_parameter,
        };
        use hirari_core_bridge::mpe::NoteExpressionParameter;
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        set_piano_note_expression_parameter(NoteExpressionParameter::Pitch);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "e", ctrl_alt));
        assert_eq!(
            piano_note_expression_parameter(),
            NoteExpressionParameter::Pressure
        );
        assert_eq!(app.status.get(), "NOTE EXPRESSION PRESSURE");
        assert!(press(&mut app, "e", ctrl_alt));
        assert_eq!(
            piano_note_expression_parameter(),
            NoteExpressionParameter::Timbre
        );
        assert!(press(&mut app, "e", ctrl_alt));
        assert_eq!(
            piano_note_expression_parameter(),
            NoteExpressionParameter::Controller(74)
        );
        assert_eq!(app.status.get(), "NOTE EXPRESSION CC74");
        assert!(press(&mut app, "e", ctrl_alt));
        assert_eq!(
            piano_note_expression_parameter(),
            NoteExpressionParameter::Pitch
        );
        assert_eq!(app.status.get(), "NOTE EXPRESSION PITCH");
    }

    #[test]
    fn multi_clip_copy_and_paste_preserves_relative_offsets() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-multipaste-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        let text = path.to_str().expect("path");
        assert!(core.add_region_at_beat(track, text, 0.0));
        assert!(core.add_region_at_beat(track, text, 6.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let rows = |app: &HirariAmeApp| -> Vec<(f32, i32)> {
            let mut out: Vec<(f32, i32)> = app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .filter(|t| t.id == track)
                    .flat_map(|t| t.clips.iter().map(|c| (c.start_beat, c.id)))
                    .collect()
            });
            out.sort_by(|a, b| a.0.total_cmp(&b.0));
            out
        };
        let before = rows(&app);
        assert_eq!(before.len(), 2);
        app.selected_clip.set(Some((track, before[1].1)));
        app.selected_clips.set(vec![(track, before[0].1)]);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "c", ctrl));
        assert_eq!(app.status.get(), "2 CLIPS COPIED");
        app.playhead_beats.set(20.0);
        assert!(press(&mut app, "v", ctrl));
        assert_eq!(app.status.get(), "2 CLIPS PASTED");
        let after = rows(&app);
        assert_eq!(after.len(), 4, "both copied clips paste at the playhead");
        assert!(
            (after[2].0 - 20.0).abs() < 0.05 && (after[3].0 - 26.0).abs() < 0.05,
            "pasted clips keep their relative six-beat offset: {:?}",
            after
        );
        assert_eq!(app.selected_clips.get().len(), 1);
        assert_eq!(app.selected_clip.get(), Some((track, after[2].1)));
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(rows(&app).len(), 2, "one undo removes both pasted clips");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn mixer_hover_tracks_channels_and_master() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.mixer_canvas_scale_x = 1.0;
        let tracks = app.tracks.get();
        let columns = crate::ameui::shell::draw_mixer::mixer_columns(&tracks);
        let column = columns
            .iter()
            .position(|(_, candidate)| candidate.id == track)
            .expect("seeded track is a mixer column");
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let strip_x = 2.0 + (column as f64 * 63.0) + 30.0;
        assert!(app.canvas_pointer_event_impl(
            "mixer_dock",
            event(CanvasPointerPhase::Moved, strip_x, 120.0)
        ));
        assert_eq!(app.mixer_hover_track.get(), track);
        let master_x = 2.0 + columns.len() as f64 * 63.0 + 70.0;
        assert!(app.canvas_pointer_event_impl(
            "mixer_dock",
            event(CanvasPointerPhase::Moved, master_x, 120.0)
        ));
        assert_eq!(
            app.mixer_hover_track.get(),
            crate::ameui::shell::draw_mixer::MIXER_HOVER_MASTER
        );
        assert!(app.canvas_pointer_event_impl(
            "mixer_dock",
            event(CanvasPointerPhase::Moved, master_x + 200.0, 120.0)
        ));
        assert_eq!(app.mixer_hover_track.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "mixer_dock",
            event(CanvasPointerPhase::Moved, strip_x, 120.0)
        ));
        assert_eq!(app.mixer_hover_track.get(), track);
        assert!(
            app.canvas_pointer_event_impl("mixer_dock", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.mixer_hover_track.get(), 0);
    }

    #[test]
    fn auto_scroll_follows_playhead_when_enabled() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.timeline_end_beats.set(64.0);
        app.arrange_geometry = arrange_canvas_geometry(1000.0, 600.0, 64.0, 2, 4.0, 0.0);
        app.arrange_bounds = (0.0, 20.0, 1000.0, 600.0);
        app.arrange_auto_scroll.set(true);
        app.arrange_scroll_beats.set(0.0);
        app.auto_scroll_playhead(5.0);
        assert_eq!(
            app.arrange_scroll_beats.get(),
            0.0,
            "a playhead already visible must not scroll"
        );
        app.auto_scroll_playhead(50.0);
        let scrolled = app.arrange_scroll_beats.get();
        assert!(
            scrolled > 0.0,
            "playhead past the right band scrolls the view: {scrolled}"
        );
        app.arrange_scroll_beats.set(0.0);
        app.arrange_auto_scroll.set(false);
        app.auto_scroll_playhead(50.0);
        assert_eq!(
            app.arrange_scroll_beats.get(),
            0.0,
            "disabled auto-scroll leaves the viewport alone"
        );
        invoke(&mut app, "arrange.auto_scroll_toggle");
        assert!(app.arrange_auto_scroll.get());
        assert_eq!(app.status.get(), "AUTO-SCROLL ON");
        invoke(&mut app, "arrange.auto_scroll_toggle");
        assert!(!app.arrange_auto_scroll.get());
        assert_eq!(app.status.get(), "AUTO-SCROLL OFF");
    }

    #[test]
    fn snap_cycle_shortcut_wraps_divisions() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_snap_division.set(48.0);
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 1.0);
        assert_eq!(app.status.get(), "SNAP 1/1");
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 2.0);
        assert_eq!(app.status.get(), "SNAP 1/2");
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 4.0);
        app.workspace_screen.set("MIDI".to_owned());
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 6.0);
        assert_eq!(app.status.get(), "SNAP 1/4T");
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 8.0);
        assert_eq!(app.status.get(), "SNAP 1/8");
        assert!(press(&mut app, "s", shift));
        assert_eq!(app.arrange_snap_division.get(), 12.0);
        assert_eq!(app.status.get(), "SNAP 1/8T");
    }

    #[test]
    fn about_modal_esc_closes_and_blocks_shortcuts() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.about_open.set(true);
        let tool = app.arrange_tool.get();
        assert!(press(&mut app, "2", KeyModifiers::default()));
        assert_eq!(
            app.arrange_tool.get(),
            tool,
            "About modal must swallow global shortcuts"
        );
        assert!(press(&mut app, "Named(Escape)", KeyModifiers::default()));
        assert!(!app.about_open.get(), "Escape closes the About modal");
    }

    #[test]
    fn browser_and_library_empty_search_states_explain() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.library_query.set("zzzz".to_owned());
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let texts = harness.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "No categories match \"zzzz\""),
            "the browser must explain an empty search: {texts:?}"
        );
        invoke(harness.app_mut(), "browser.search.clear");
        assert!(harness.app().library_query.get().is_empty());

        harness.app_mut().library_query.set("zzzz".to_owned());
        harness.app_mut().workspace_screen.set("AUDIO".to_owned());
        harness.refresh().unwrap();
        let texts = harness.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "No sounds match \"zzzz\" — CLEAR to reset"),
            "the library must explain an empty search: {texts:?}"
        );
        assert!(
            harness.find_button_by_action("library.clear").is_some(),
            "the library empty state keeps CLEAR reachable"
        );
        invoke(harness.app_mut(), "library.clear");
        harness.refresh().unwrap();
        assert!(harness.app().library_query.get().is_empty());
        let texts = harness.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "No sounds yet — press SCAN to add a folder to the library."),
            "an empty library must point at SCAN: {texts:?}"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "the empty library state must fit: {:?}",
            harness.layout_overflows()
        );
    }

    #[test]
    fn focus_shortcut_and_search_clear_are_wired() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let before = app.focus_mode.get();
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "f", alt_ctrl));
        assert_eq!(app.focus_mode.get(), !before);
        assert!(press(&mut app, "f", alt_ctrl));
        assert_eq!(
            app.focus_mode.get(),
            before,
            "Ctrl+Alt+F toggles Focus Mode"
        );

        app.workspace_screen.set("ARRANGE".to_owned());
        app.library_query.set("Drums".to_owned());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        assert!(
            harness
                .find_button_by_action("browser.search.clear")
                .is_some(),
            "a non-empty browser query paints the clear button"
        );
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert!(
            harness.app().library_query.get().is_empty(),
            "Escape clears the browser search"
        );
        harness.app_mut().library_query.set("Synths".to_owned());
        harness.refresh().unwrap();
        assert!(harness
            .find_button_by_action("browser.search.clear")
            .is_some());
        invoke(harness.app_mut(), "browser.search.clear");
        assert!(
            harness.app().library_query.get().is_empty(),
            "the clear button clears the browser search"
        );
    }
