

    #[test]
    fn ctrl_alt_shift_h_and_w_humanize_and_swing_the_piano_track() {
        let snapshot = |app: &HirariAmeApp| {
            let mut notes: Vec<(u8, f32, u8)> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| (note.pitch, note.start_beat, note.velocity))
                .collect();
            notes.sort_by_key(|(pitch, _, _)| *pitch);
            notes
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        for (index, pitch) in [60u8, 62, 64, 65].into_iter().enumerate() {
            core.set_midi_note(
                track,
                pitch,
                100,
                core.beats_to_samples((4 + index) as f64),
                core.beats_to_samples(0.5),
            );
        }
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let before = snapshot(&app);
        let undo_before = core.undo_depth();
        assert!(press(&mut app, "h", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "HUMANIZED · 5% / 20 VEL");
        assert!(
            core.undo_depth() > undo_before,
            "humanize must be one engine undo step"
        );
        assert_ne!(
            snapshot(&app),
            before,
            "humanize shifts the seeded notes timing and velocity"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(snapshot(&app), before, "one undo restores the notes");

        let (mut app, core, _track) = app_with_notes(&[60, 62, 64, 65]);
        app.arrange_snap_division.set(4.0);
        assert!(press(&mut app, "w", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "SWUNG · 50% @ 1/4");
        let beat_of = |app: &HirariAmeApp, pitch: u8| {
            app.piano_notes
                .get()
                .iter()
                .find(|note| note.pitch == pitch)
                .map(|note| note.start_beat)
                .expect("seeded note must exist")
        };
        assert!(
            (beat_of(&app, 62) - 1.25).abs() < 0.01,
            "off-beat note 62 swings to beat 1.25 at 50%"
        );
        assert!(
            (beat_of(&app, 64) - 2.0).abs() < 0.01,
            "on-beat note 64 stays on beat 2.0"
        );
        assert!(
            (beat_of(&app, 65) - 3.25).abs() < 0.01,
            "off-beat note 65 swings to beat 3.25 at 50%"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (beat_of(&app, 62) - 1.0).abs() < 0.01,
            "one undo restores the swung note start"
        );
    }

    #[test]
    fn ctrl_alt_shift_x_clears_selected_note_expression_in_one_undo() {
        use hirari_core_bridge::mpe::{NoteExpressionParameter, NoteExpressionPoint};
        let (mut app, core, track) = app_with_notes(&[60, 64]);
        let start60 = core.beats_to_samples(0.0);
        let start64 = core.beats_to_samples(1.0);
        let len = core.beats_to_samples(0.125);
        for (start, pitch) in [(start60, 60), (start64, 64)] {
            assert!(core.set_midi_note_expression(
                track,
                start,
                pitch,
                NoteExpressionParameter::Pitch,
                vec![
                    NoteExpressionPoint {
                        offset_samples: 0,
                        value: 0.0,
                    },
                    NoteExpressionPoint {
                        offset_samples: len,
                        value: 1.0,
                    },
                ],
            ));
        }
        app.refresh_arrange_state(&core);
        let first = note_index(&app, 60);
        let second = note_index(&app, 64);
        app.selected_note.set(Some(first));
        app.selected_notes.set(vec![second]);
        assert!(press(&mut app, "x", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "2 NOTES NOTE EXPRESSION CLEARED");
        assert_eq!(core.midi_note_expression_json(track, start60, 60), "[]");
        assert_eq!(core.midi_note_expression_json(track, start64, 64), "[]");
        core.undo();
        assert_ne!(
            core.midi_note_expression_json(track, start60, 60),
            "[]",
            "one undo restores the first cleared curve"
        );
        assert_ne!(
            core.midi_note_expression_json(track, start64, 64),
            "[]",
            "one undo restores the second cleared curve too"
        );
        app.selected_note.set(None);
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "x", ctrl_alt_shift_combo()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No note selected")
        );
    }

    #[test]
    fn ctrl_alt_shift_r_renders_note_expression_to_controller_lanes() {
        use hirari_core_bridge::mpe::{NoteExpressionParameter, NoteExpressionPoint};
        use hirari_core_bridge::project_contracts::ClipControllerKind;
        let (mut app, core, track) = app_with_notes(&[60]);
        let start = core.beats_to_samples(0.0);
        let len = core.beats_to_samples(0.125);
        assert!(core.set_midi_note_expression(
            track,
            start,
            60,
            NoteExpressionParameter::Pitch,
            vec![
                NoteExpressionPoint {
                    offset_samples: 0,
                    value: 0.0,
                },
                NoteExpressionPoint {
                    offset_samples: len,
                    value: 1.0,
                },
            ],
        ));
        app.refresh_arrange_state(&core);
        assert!(press(&mut app, "r", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "NOTE EXPR RENDERED · 2 PTS / 1 LANES");
        assert!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                .len()
                >= 2,
            "rendered pitch curve must land in the pitch-bend lane"
        );
    }

    #[test]
    fn automation_clipboard_select_all_copy_paste_cut_and_clear_shortcuts() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.5, 0.0), (2.0, 1.0, 0.0), (4.0, 1.5, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        let lane_len = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.volume_automation.len())
                    .unwrap_or(0)
            })
        };
        let lane_beats = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .map(|t| {
                        t.volume_automation
                            .iter()
                            .map(|point| point.beat)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
        };

        assert!(press(&mut app, "a", ctrl));
        assert_eq!(app.status.get(), "3 AUTOMATION POINTS SELECTED");
        assert_eq!(app.auto_point.get(), Some(0));
        assert_eq!(app.auto_points.get(), vec![1, 2]);

        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert!(press(&mut app, "c", ctrl));
        assert_eq!(app.status.get(), "2 AUTOMATION POINTS COPIED");
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl));
        assert_eq!(app.status.get(), "2 AUTOMATION POINTS PASTED @ 8.00");
        let beats = lane_beats(&app);
        assert_eq!(
            beats.len(),
            5,
            "two pasted points land beside the three originals"
        );
        assert!(beats.iter().any(|beat| (*beat - 8.0).abs() < 0.01));
        assert!(
            beats.iter().any(|beat| (*beat - 10.0).abs() < 0.01),
            "relative offset is preserved when pasting at the playhead"
        );
        assert!(app.auto_point.get().is_some());
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(lane_len(&app), 3, "one undo removes the pasted points");

        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        assert!(press(&mut app, "x", ctrl));
        assert_eq!(app.status.get(), "1 AUTOMATION POINTS CUT");
        assert_eq!(lane_len(&app), 2, "cut removes the selected point");
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(lane_len(&app), 3, "one undo restores the cut point");

        assert!(press(&mut app, "l", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "AUTOMATION LANE CLEARED");
        assert_eq!(lane_len(&app), 0, "Ctrl+Alt+Shift+L clears the lane");
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(lane_len(&app), 3, "one undo restores the cleared lane");
        ame_ui::app::App::on_native_menu_action(&mut app, "arrange.auto_lane_clear");
        assert_eq!(app.status.get(), "AUTOMATION LANE CLEARED");
        assert_eq!(
            lane_len(&app),
            0,
            "Arrange menu clear shares the lane clear"
        );
    }

    #[test]
    fn ctrl_alt_shift_m_sets_cycle_from_ranged_marker_at_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.upsert_marker_with_end_beat(1, "Verse", 2.0, "#646496", Some(6.0)));
        assert!(core.upsert_marker(2, "Solo", 10.0, "#646496"));
        assert!(core.upsert_marker(3, "Bridge", 14.0, "#646496"));
        app.markers.set(parse_markers(&core.markers_json()));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.playhead_beats.set(2.0);
        assert!(press(&mut app, "m", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "CYCLE FROM MARKER · Verse");
        assert!(app.loop_enabled.get());
        assert!((app.cycle_start_beats.get() - 2.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 6.0).abs() < 0.01);
        app.playhead_beats.set(10.0);
        assert!(press(&mut app, "m", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "CYCLE FROM MARKER · Solo");
        assert!((app.cycle_start_beats.get() - 10.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 14.0).abs() < 0.01);
        app.playhead_beats.set(14.0);
        assert!(press(&mut app, "m", ctrl_alt_shift_combo()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Marker has no range")
        );
        app.playhead_beats.set(20.0);
        assert!(press(&mut app, "m", ctrl_alt_shift_combo()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No marker at playhead")
        );
        app.playhead_beats.set(2.0);
        app.loop_enabled.set(false);
        ame_ui::app::App::on_native_menu_action(&mut app, "arrange.cycle_from_marker");
        assert!(app.loop_enabled.get());
        assert_eq!(app.status.get(), "CYCLE FROM MARKER · Verse");
    }

    #[test]
    fn mixer_strip_width_and_show_hidden_shortcuts() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("view-mixer-shortcuts");
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.mixer_strip_width_percent.set(100);
        app.mixer_show_hidden.set(false);
        assert!(press(&mut app, "]", KeyModifiers::default()));
        assert_eq!(app.mixer_strip_width_percent.get(), 110);
        assert_eq!(app.status.get(), "MIXER STRIP WIDTH 110%");
        assert!(press(&mut app, "[", KeyModifiers::default()));
        assert_eq!(app.mixer_strip_width_percent.get(), 100);
        assert!(press(&mut app, "h", ctrl_alt_shift_combo()));
        assert!(app.mixer_show_hidden.get());
        assert_eq!(app.status.get(), "MIXER SHOW HIDDEN ON");
        assert!(press(&mut app, "h", ctrl_alt_shift_combo()));
        assert!(!app.mixer_show_hidden.get());
        assert_eq!(app.status.get(), "MIXER SHOW HIDDEN OFF");
    }

    #[test]
    fn g_toggles_grid_and_f_toggles_auto_scroll_in_arrange() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_grid_visible.set(true);
        assert!(press(&mut app, "g", KeyModifiers::default()));
        assert!(!app.arrange_grid_visible.get());
        assert_eq!(app.status.get(), "GRID OFF");
        assert!(press(&mut app, "g", KeyModifiers::default()));
        assert!(app.arrange_grid_visible.get());
        assert_eq!(app.status.get(), "GRID ON");
        app.arrange_auto_scroll.set(true);
        assert!(press(&mut app, "f", KeyModifiers::default()));
        assert!(!app.arrange_auto_scroll.get());
        assert_eq!(app.status.get(), "AUTO-SCROLL OFF");
        assert!(press(&mut app, "f", KeyModifiers::default()));
        assert!(app.arrange_auto_scroll.get());
        assert_eq!(app.status.get(), "AUTO-SCROLL ON");
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "View"
                && items
                    .iter()
                    .any(|item| item.action_id == "view.toggle_grid")),
            "View menu must carry view.toggle_grid"
        );
        ame_ui::app::App::on_native_menu_action(&mut app, "view.toggle_grid");
        assert!(!app.arrange_grid_visible.get());
        assert_eq!(app.status.get(), "GRID OFF");
    }

    #[test]
    fn alt_shift_up_down_scales_selected_automation_values() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.5, 0.0), (2.0, 1.0, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        let value_of = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.volume_automation[1].value)
                    .unwrap_or(0.0)
            })
        };
        assert!(press(&mut app, "Named(Up)", alt_shift));
        assert_eq!(app.status.get(), "AUTOMATION SCALE 1.10x");
        assert!(
            (value_of(&app) - 1.10).abs() < 1.0e-3,
            "Alt+Shift+Up scales the selected value up: {}",
            value_of(&app)
        );
        assert!(press(&mut app, "Named(Down)", alt_shift));
        assert_eq!(app.status.get(), "AUTOMATION SCALE 0.90x");
        assert!(
            (value_of(&app) - 0.99).abs() < 1.0e-3,
            "Alt+Shift+Down scales the selected value down: {}",
            value_of(&app)
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (value_of(&app) - 1.10).abs() < 1.0e-3,
            "one undo restores the previous automation value: {}",
            value_of(&app)
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (value_of(&app) - 1.0).abs() < 1.0e-3,
            "a second undo restores the original automation value"
        );
        app.auto_point.set(None);
        app.auto_points.set(Vec::new());
        assert!(press(&mut app, "Named(Up)", alt_shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No automation point selected")
        );
    }

    #[test]
    fn ctrl_alt_shift_up_down_scales_selected_note_velocity() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        let first = note_index(&app, 60);
        let second = note_index(&app, 64);
        app.selected_note.set(Some(first));
        app.selected_notes.set(vec![second]);
        let combo = ctrl_alt_shift_combo();
        let velocities = |app: &HirariAmeApp| {
            let mut values: Vec<(u8, u8)> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| (note.pitch, note.velocity))
                .collect();
            values.sort_unstable();
            values
        };
        assert!(press(&mut app, "Named(Up)", combo));
        assert_eq!(app.status.get(), "2 NOTES VELOCITY SCALED ×1.10");
        assert_eq!(velocities(&app), vec![(60, 110), (64, 110)]);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(velocities(&app), vec![(60, 100), (64, 100)]);
        assert!(press(&mut app, "Named(Down)", combo));
        assert_eq!(app.status.get(), "2 NOTES VELOCITY SCALED ×0.90");
        assert_eq!(velocities(&app), vec![(60, 90), (64, 90)]);
        app.selected_notes.set(Vec::new());
        app.selected_note.set(Some(note_index(&app, 60)));
        assert!(press(&mut app, "Named(Up)", combo));
        assert_eq!(app.status.get(), "NOTE VELOCITY 99");
    }

    #[test]
    fn ctrl_alt_shift_r_and_delete_edit_marker_ranges() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        app.markers.set(parse_markers(&core.markers_json()));
        let initial_count = app.markers.get().len();
        let next_id = app
            .markers
            .get()
            .iter()
            .map(|marker| marker.id)
            .max()
            .unwrap_or(0)
            + 1;
        let name = format!("Marker {next_id}");
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let combo = ctrl_alt_shift_combo();
        app.cycle_start_beats.set(2.0);
        app.cycle_end_beats.set(8.0);
        assert!(press(&mut app, "r", combo));
        assert_eq!(
            app.status.get(),
            format!("MARKER RANGE ADDED · {name} @ 2.00–8.00")
        );
        assert_eq!(app.markers.get().len(), initial_count + 1);
        let added = app
            .markers
            .get()
            .into_iter()
            .find(|marker| marker.id == next_id)
            .expect("new ranged marker must exist");
        assert_eq!(added.end_beat, Some(8.0));
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Arrange", "arrange.add_marker_range"),
            "Arrange menu must carry arrange.add_marker_range"
        );
        app.playhead_beats.set(2.0);
        assert!(press(&mut app, "Named(Delete)", combo));
        assert_eq!(app.status.get(), format!("MARKER DELETED · {name}"));
        assert_eq!(app.markers.get().len(), initial_count);
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(0.0);
        assert!(press(&mut app, "r", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Set a cycle range first")
        );
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(6.0);
        ame_ui::app::App::on_native_menu_action(&mut app, "arrange.add_marker_range");
        assert_eq!(app.markers.get().len(), initial_count + 1);
        assert_eq!(
            app.status.get(),
            format!("MARKER RANGE ADDED · {name} @ 4.00–6.00")
        );
    }

    #[test]
    fn ctrl_alt_shift_g_and_t_apply_and_extract_groove() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(60u8, 0.375f64), (64, 1.375), (67, 2.375)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.25);
            core.set_midi_note(track, pitch, 100, start, end - start);
        }
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let starts = |app: &HirariAmeApp| {
            let mut values: Vec<f32> = app
                .piano_notes
                .get()
                .iter()
                .filter(|note| note.track_id == track)
                .map(|note| note.start_beat)
                .collect();
            values.sort_by(|a, b| a.total_cmp(b));
            values
        };
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "t", combo));
        assert!(
            app.status.get().starts_with("GROOVE EXTRACTED:"),
            "extract status: {}",
            app.status.get()
        );
        assert_eq!(app.groove_templates.get().len(), 1);
        assert_ne!(app.groove_selected.get(), 0);
        let before = starts(&app);
        assert!(press(&mut app, "g", combo));
        assert!(
            app.status.get().starts_with("GROOVE APPLIED:"),
            "apply status: {}",
            app.status.get()
        );
        let after = starts(&app);
        assert!(
            after
                .iter()
                .zip(&before)
                .any(|(moved, original)| (moved - original).abs() > 0.01),
            "applying the extracted groove must move notes: before={before:?} after={after:?}"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(starts(&app), before);
        app.groove_selected.set(0);
        assert!(press(&mut app, "g", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No groove selected")
        );
    }

    #[test]
    fn ctrl_alt_shift_o_cycles_automation_record_mode() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let combo = ctrl_alt_shift_combo();
        app.auto_record_mode.set(0);
        for (expected_index, expected_label) in [
            (1u32, "AUTO WRITE"),
            (2, "AUTO TOUCH"),
            (3, "AUTO LATCH"),
            (4, "AUTO AUTO-PUNCH"),
            (0, "AUTO READ"),
        ] {
            assert!(press(&mut app, "o", combo));
            assert_eq!(app.auto_record_mode.get(), expected_index);
            assert_eq!(app.status.get(), expected_label);
        }
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.auto_mode_cycle")),
            "Arrange menu must carry arrange.auto_mode_cycle"
        );
        ame_ui::app::App::on_native_menu_action(&mut app, "arrange.auto_mode_cycle");
        assert_eq!(app.auto_record_mode.get(), 1);
        assert_eq!(app.status.get(), "AUTO WRITE");
    }

    #[test]
    fn ctrl_shift_i_inverts_note_selection_and_automation_points() {
        let (mut app, core, _track) = app_with_notes(&[60, 62, 64]);
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        let effective_notes = |app: &HirariAmeApp| {
            let mut values = app.keyboard_effective_selected_notes();
            values.sort_unstable();
            values
        };
        let middle = note_index(&app, 62);
        app.selected_note.set(Some(middle));
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "2 NOTES SELECTION INVERTED");
        let selected_pitches: Vec<u8> = effective_notes(&app)
            .into_iter()
            .map(|index| app.piano_notes.get()[index].pitch)
            .collect();
        assert_eq!(selected_pitches, vec![60, 64]);
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "1 NOTES SELECTION INVERTED");
        let selected_pitches: Vec<u8> = effective_notes(&app)
            .into_iter()
            .map(|index| app.piano_notes.get()[index].pitch)
            .collect();
        assert_eq!(selected_pitches, vec![62]);

        let auto_track = core.add_audio_track();
        assert_ne!(auto_track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.5, 0.0), (2.0, 1.0, 0.0), (4.0, 1.5, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(auto_track, 0, native));
        app.refresh_arrange_state(&core);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(auto_track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "2 AUTOMATION POINTS SELECTION INVERTED");
        assert_eq!(app.auto_point.get(), Some(0));
        assert_eq!(app.auto_points.get(), vec![2]);
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "1 AUTOMATION POINTS SELECTION INVERTED");
        assert_eq!(app.auto_point.get(), Some(1));
        assert!(app.auto_points.get().is_empty());
    }

    #[test]
    fn mixer_center_selected_shortcut_reports_selection() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.piano_track.set(track);
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "c", combo));
        let status = app.status.get();
        assert!(
            status.starts_with("CENTERED SELECTED STRIP")
                || status.starts_with("SELECTED STRIP ALREADY VISIBLE"),
            "center selected status: {status}"
        );
        app.piano_track.set(0);
        assert!(press(&mut app, "c", combo));
        assert_eq!(app.status.get(), "NO TRACK SELECTED");
    }

    #[test]
    fn ctrl_alt_shift_k_converts_controllers_to_note_expression() {
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        let (mut app, core, track) = app_with_notes(&[60]);
        let sample = core.beats_to_samples(0.25);
        assert!(core.set_clip_controller_events(
            track,
            0,
            ClipControllerKind::PitchBend,
            vec![ClipControllerEventContract {
                track_id: track,
                region_id: 0,
                kind: ClipControllerKind::PitchBend,
                sample,
                value: 4096,
            }],
        ));
        app.refresh_arrange_state(&core);
        assert!(press(&mut app, "k", ctrl_alt_shift_combo()));
        assert!(
            app.status.get().starts_with("NOTE EXPRESSION:"),
            "convert status: {}",
            app.status.get()
        );
        let start = core.beats_to_samples(0.0);
        assert_ne!(
            core.midi_note_expression_json(track, start, 60),
            "[]",
            "pitch bend controller must convert into a note expression curve"
        );
    }
