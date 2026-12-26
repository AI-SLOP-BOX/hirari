

    #[test]
    fn mixer_monitor_shortcut_cycles_selected_track_mode() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.piano_track.set(track);
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "m", combo));
        assert_eq!(app.status.get(), "INPUT MONITOR IN");
        assert_eq!(core.track_input_monitor_mode(track), Some(1));
        assert!(press(&mut app, "m", combo));
        assert_eq!(app.status.get(), "INPUT MONITOR OFF");
        assert_eq!(core.track_input_monitor_mode(track), Some(2));
        assert!(press(&mut app, "m", combo));
        assert_eq!(app.status.get(), "INPUT MONITOR AUTO");
        assert_eq!(core.track_input_monitor_mode(track), Some(0));
        app.piano_track.set(0);
        assert!(press(&mut app, "m", combo));
        assert_eq!(app.status.get(), "No track selected");
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(track);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Track", "track.input_monitor_cycle"),
            "Track menu must carry track.input_monitor_cycle"
        );
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "m", alt_shift));
        assert_eq!(app.status.get(), "INPUT MONITOR IN");
        assert_eq!(core.track_input_monitor_mode(track), Some(1));
        assert!(press(&mut app, "m", alt_shift));
        assert_eq!(app.status.get(), "INPUT MONITOR OFF");
        assert!(press(&mut app, "m", alt_shift));
        assert_eq!(app.status.get(), "INPUT MONITOR AUTO");
    }

    #[test]
    fn escape_clears_automation_point_selection_in_auto_mode() {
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
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert!(press(&mut app, "Named(Escape)", KeyModifiers::default()));
        assert_eq!(app.status.get(), "AUTOMATION SELECTION CLEARED");
        assert_eq!(app.auto_point.get(), None);
        assert!(app.auto_points.get().is_empty());
    }

    #[test]
    fn ctrl_alt_shift_tempo_shortcuts_edit_tempo_events() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.set_tempo_event(0.0, 120.0, false));
        app.workspace_screen.set("PROJECT".to_owned());
        let combo = ctrl_alt_shift_combo();
        app.playhead_beats.set(4.0);
        app.tempo.set(120.0);
        app.tempo_event_ramp.set(false);
        let bpm = f64::from(app.tempo.get());
        assert!(press(&mut app, "e", combo));
        assert_eq!(
            app.status.get(),
            format!("TEMPO EVENT ADDED @ 4.00 BEATS {bpm:.1} BPM STEP")
        );
        let events = |app: &HirariAmeApp| app.tempo_events_flat();
        let all = events(&app);
        let index = all
            .iter()
            .position(|(beat, _, _)| (*beat - 4.0).abs() < 0.01)
            .expect("added tempo event must exist in the engine");
        app.tempo_event_selected.set(index.saturating_sub(1) as u32);
        app.playhead_beats.set(0.0);
        assert!(press(&mut app, "Named(Right)", combo));
        assert_eq!(app.tempo_event_selected.get() as usize, index);
        assert!((app.playhead_beats.get() - 4.0).abs() < 0.01);
        assert!(app.status.get().starts_with("TEMPO EVENT "));
        assert!(press(&mut app, "r", combo));
        let ramp_after = events(&app)
            .get(index)
            .map(|(_, _, ramp)| *ramp)
            .unwrap_or(false);
        assert!(ramp_after, "tempo ramp shortcut must flip STEP to RAMP");
        app.tempo_event_selected.set(index as u32);
        assert!(press(&mut app, "Named(Backspace)", combo));
        assert_eq!(app.status.get(), "TEMPO EVENT DELETED @ 4.00 BEATS");
        let remaining = events(&app);
        assert!(remaining.len() < all.len());
        app.tempo_event_selected.set(0);
        app.transport_feedback.set(None);
        assert!(press(&mut app, "Named(Backspace)", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Cannot delete base tempo event")
        );
    }

    #[test]
    fn ctrl_o_queues_open_project_dialog() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        ame_ui::platform::test_hooks::clear();
        ame_ui::platform::test_hooks::set_next_file_dialog(
            std::env::temp_dir().join("hirari-open-shortcut.hirari"),
        );
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "o", ctrl));
        assert!(
            !app.pending_open.borrow().is_empty(),
            "Ctrl+O must queue the open project dialog handle"
        );
        ame_ui::platform::test_hooks::clear();
    }

    #[test]
    fn ctrl_alt_shift_e_cycles_note_expression_parameter_backwards() {
        use crate::ameui::shell::draw_piano::{
            piano_note_expression_parameter, set_piano_note_expression_parameter,
        };
        use hirari_core_bridge::mpe::NoteExpressionParameter;
        let (mut app, _core, _track) = app_with_notes(&[60]);
        set_piano_note_expression_parameter(NoteExpressionParameter::Pitch);
        assert!(press(&mut app, "e", ctrl_alt_shift_combo()));
        assert_eq!(
            piano_note_expression_parameter(),
            NoteExpressionParameter::Controller(74)
        );
        assert_eq!(app.status.get(), "NOTE EXPRESSION CC74");
        set_piano_note_expression_parameter(NoteExpressionParameter::Pitch);
    }

    #[test]
    fn ctrl_alt_shift_q_quantizes_automation_points_to_grid() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.3, 0.5, 0.0), (2.7, 0.8, 0.0), (5.2, 1.2, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.arrange_snap_division.set(4.0);
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1, 2]);
        let beats = |app: &HirariAmeApp| {
            let mut values: Vec<f32> = app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| {
                        candidate
                            .volume_automation
                            .iter()
                            .map(|point| point.beat)
                            .collect()
                    })
                    .unwrap_or_default()
            });
            values.sort_by(|a, b| a.total_cmp(b));
            values
        };
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.auto_quantize_points")),
            "Arrange menu must carry arrange.auto_quantize_points"
        );
        assert!(press(&mut app, "q", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "3 AUTOMATION POINTS QUANTIZED");
        let snapped = beats(&app);
        assert!((snapped[0] - 0.0).abs() < 0.01);
        assert!((snapped[1] - 3.0).abs() < 0.01);
        assert!((snapped[2] - 5.0).abs() < 0.01);
        core.undo();
        app.refresh_arrange_state(&core);
        let restored = beats(&app);
        assert!((restored[0] - 0.3).abs() < 0.02);
        assert!((restored[1] - 2.7).abs() < 0.02);
        assert!((restored[2] - 5.2).abs() < 0.02);
    }

    #[test]
    fn project_tempo_and_tonal_key_shortcuts() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        app.workspace_screen.set("PROJECT".to_owned());
        let combo = ctrl_alt_shift_combo();
        let base_tempo = core.get_tempo();
        assert!(app.tempo_events_flat().is_empty());
        assert!(press(&mut app, "=", combo));
        assert!((core.get_tempo() - (base_tempo + 1.0)).abs() < 0.01);
        assert!(app.status.get().starts_with("TEMPO "));
        assert!(press(&mut app, "-", combo));
        assert!((core.get_tempo() - base_tempo).abs() < 0.01);
        let root = core.tonal_root();
        let scale = core.tonal_scale_type();
        assert!(press(&mut app, "k", combo));
        assert_eq!(core.tonal_root(), (root + 1).rem_euclid(12));
        assert!(app.status.get().starts_with("KEY "));
        assert!(press(&mut app, "l", combo));
        assert_eq!(core.tonal_scale_type(), (scale + 1) % 11);
        assert!(app.status.get().starts_with("KEY "));
    }

    #[test]
    fn ctrl_n_starts_new_project_from_keyboard() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.mark_project_clean();
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "File"
                && items
                    .iter()
                    .any(|item| item.action_id == "project.new" && item.label.contains("Ctrl+N"))),
            "File menu New must show the Ctrl+N shortcut"
        );
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "n", ctrl));
        assert_eq!(app.status.get(), "NEW PROJECT");
        assert!(app.show_genesis.get());
        assert!(app.project_path.borrow().is_none());
    }

    #[test]
    fn ctrl_alt_shift_0_resets_selected_automation_values() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.75, 0.0), (2.0, 1.0, 0.0), (4.0, 0.5, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        let mut pan = Vec::new();
        for (beat, value, curve) in [(0.0, -0.4, 0.0), (2.0, 0.3, 0.0)] {
            pan.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 1, pan));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![2]);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.auto_reset_values")),
            "Arrange menu must carry arrange.auto_reset_values"
        );
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "0", combo));
        assert_eq!(app.status.get(), "2 POINTS RESET TO DEFAULT");
        let values = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| {
                        candidate
                            .volume_automation
                            .iter()
                            .map(|point| point.value)
                            .collect::<Vec<f32>>()
                    })
                    .unwrap_or_default()
            })
        };
        let reset = values(&app);
        assert!((reset[0] - 1.0).abs() < 1.0e-4);
        assert!((reset[1] - 1.0).abs() < 1.0e-4);
        assert!((reset[2] - 1.0).abs() < 1.0e-4);
        core.undo();
        app.refresh_arrange_state(&core);
        let restored = values(&app);
        assert!((restored[0] - 0.75).abs() < 1.0e-4);
        assert!((restored[2] - 0.5).abs() < 1.0e-4);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        let depth = core.undo_depth();
        assert!(press(&mut app, "0", combo));
        assert_eq!(app.status.get(), "AUTOMATION VALUES ALREADY DEFAULT");
        assert_eq!(core.undo_depth(), depth);
        app.auto_point.set(Some(0));
        assert!(press(&mut app, "0", combo));
        assert_eq!(app.status.get(), "AUTOMATION VALUE RESET TO DEFAULT");
        app.auto_lane.set(1);
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert!(press(&mut app, "0", combo));
        assert_eq!(app.status.get(), "2 POINTS RESET TO DEFAULT");
        let pan_values = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .map(|candidate| {
                    candidate
                        .pan_automation
                        .iter()
                        .map(|point| point.value)
                        .collect::<Vec<f32>>()
                })
                .unwrap_or_default()
        });
        assert!(pan_values.iter().all(|value| value.abs() < 1.0e-4));
    }

    #[test]
    fn mixer_ctrl_c_v_and_shift_v_copy_paste_strip_settings() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.set_track_name(source, "Mixer Source"));
        assert!(core.add_plugin(source, 1), "compressor must add");
        assert!(core.set_plugin_parameter(source, 0, 0, 0.25));
        core.set_track_fader(source, 0.42);
        core.set_track_pan(source, -0.3);
        core.set_mute(source, true);
        let target_a = core.add_audio_track();
        assert_ne!(target_a, 0);
        assert!(core.set_track_name(target_a, "Mixer Target A"));
        assert!(core.add_plugin(target_a, 2), "gate must add");
        let target_b = core.add_audio_track();
        assert_ne!(target_b, 0);
        assert!(core.set_track_name(target_b, "Mixer Target B"));
        app.workspace_screen.set("MIXER".to_owned());
        app.refresh_arrange_state(&core);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Track"
                && items
                    .iter()
                    .any(|item| item.action_id == "track.strip_copy_selected"
                        && item.label.contains("Mixer Ctrl+C"))
                && items
                    .iter()
                    .any(|item| item.action_id == "track.strip_paste_selected"
                        && item.label.contains("Mixer Ctrl+V"))
                && items
                    .iter()
                    .any(|item| item.action_id == "track.strip_paste_all_selected"
                        && item.label.contains("Mixer Ctrl+Shift+V"))),
            "Track menu strip items must show their Mixer shortcuts"
        );
        let document_track = |track_id: u32| {
            let document = core
                .project_document_snapshot_v2("Mixer Strip Shortcut Test", core.get_tempo())
                .expect("document snapshot must succeed");
            document
                .tracks
                .into_iter()
                .find(|track| track.id == track_id)
                .expect("track must be in the document snapshot")
        };
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        app.piano_track.set(0);
        assert!(press(&mut app, "c", ctrl));
        assert_eq!(app.status.get(), "No track selected");
        app.piano_track.set(source);
        assert!(press(&mut app, "c", ctrl));
        assert_eq!(
            app.status.get(),
            "STRIP SETTINGS COPIED · Mixer Source (Audio, 1 plugin(s))"
        );
        assert_eq!(
            app.strip_settings_clipboard
                .get()
                .map(|snapshot| snapshot.source_track_id),
            Some(source)
        );
        app.piano_track.set(target_a);
        assert!(press(&mut app, "v", ctrl));
        assert_eq!(
            app.status.get(),
            "STRIP SETTINGS PASTED · Mixer Source → Mixer Target A"
        );
        let after = document_track(target_a);
        assert_eq!(
            after.plugin_types,
            vec![1],
            "Ctrl+V pastes the source chain"
        );
        assert!(
            (after.volume - 0.42).abs() < 1.0e-4,
            "Ctrl+V pastes the fader"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(document_track(target_a).plugin_types, vec![2]);
        assert!((document_track(target_a).volume - 0.42).abs() > 1.0e-3);
        assert!(press(&mut app, "V", ctrl_shift));
        assert_eq!(
            app.status.get(),
            "STRIP SETTINGS PASTED · Mixer Source → Mixer Target A, Mixer Target B"
        );
        for target in [target_a, target_b] {
            let after = document_track(target);
            assert_eq!(after.plugin_types, vec![1]);
            assert!((after.volume - 0.42).abs() < 1.0e-4);
            assert!((after.pan + 0.3).abs() < 1.0e-4);
            assert!(after.muted);
        }
    }

    #[test]
    fn mixer_snapshot_shortcuts_capture_recall_and_delete() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.workspace_screen.set("MIXER".to_owned());
        app.piano_track.set(track);
        let combo = ctrl_alt_shift_combo();
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "mix.snapshot_capture",
            "mix.snapshot_prev",
            "mix.snapshot_next",
            "mix.snapshot_delete",
        ] {
            assert!(
                table
                    .iter()
                    .any(|(name, items)| name == "Mix"
                        && items.iter().any(|item| item.action_id == id)),
                "Mix menu must carry {id}"
            );
        }
        assert!(press(&mut app, "Named(Delete)", combo));
        assert_eq!(app.status.get(), "NO MIXER SNAPSHOT SELECTED");
        let fader = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.volume)
                    .unwrap_or(0.0)
            })
        };
        core.set_track_fader(track, 0.3);
        app.refresh_arrange_state(&core);
        assert!(press(&mut app, "s", combo));
        assert_eq!(app.status.get(), "MIXER SNAPSHOT CAPTURED");
        core.set_track_fader(track, 0.8);
        app.refresh_arrange_state(&core);
        assert!(press(&mut app, "s", combo));
        assert_eq!(app.status.get(), "MIXER SNAPSHOT CAPTURED");
        core.set_track_fader(track, 0.55);
        app.refresh_arrange_state(&core);
        assert!(press(&mut app, ".", combo));
        assert_eq!(app.status.get(), "MIXER SNAPSHOT 0 RESTORED");
        assert!((fader(&app) - 0.3).abs() < 0.01);
        assert!(press(&mut app, ".", combo));
        assert_eq!(app.status.get(), "MIXER SNAPSHOT 1 RESTORED");
        assert!((fader(&app) - 0.8).abs() < 0.01);
        assert!(press(&mut app, ",", combo));
        assert_eq!(app.status.get(), "MIXER SNAPSHOT 0 RESTORED");
        assert!((fader(&app) - 0.3).abs() < 0.01);
        assert!(press(&mut app, "Named(Backspace)", combo));
        assert_eq!(app.status.get(), "MIXER SNAPSHOT 0 DELETED");
        let catalog = core.mix_snapshot_catalog_json();
        assert!(catalog.contains("SNAP 02"));
        assert!(!catalog.contains("SNAP 01"));
        assert!(press(&mut app, ".", combo));
        assert_eq!(app.status.get(), "MIXER SNAPSHOT 0 RESTORED");
        assert!((fader(&app) - 0.8).abs() < 0.01);
    }

    #[test]
    fn midi_scale_transpose_follows_project_scale_and_undo() {
        let (mut app, core, _track) = app_with_notes(&[61, 63]);
        app.selected_note.set(Some(note_index(&app, 61)));
        app.selected_notes.set(vec![note_index(&app, 63)]);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in ["edit.transpose_scale_down", "edit.transpose_scale_up"] {
            let item = table
                .iter()
                .find_map(|(name, items)| {
                    (name == "Edit")
                        .then(|| items.iter().find(|item| item.action_id == id))
                        .flatten()
                })
                .unwrap_or_else(|| panic!("Edit menu must carry {id}"));
            assert!(!item.disabled, "{id} must be enabled with a note selection");
        }
        let pitches = |app: &HirariAmeApp| {
            let mut values: Vec<u8> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| note.pitch)
                .collect();
            values.sort_unstable();
            values
        };
        let selected_pitches = |app: &HirariAmeApp| {
            let notes = app.piano_notes.get();
            let mut indexes = app.selected_notes.get();
            if let Some(primary) = app.selected_note.get() {
                if !indexes.contains(&primary) {
                    indexes.push(primary);
                }
            }
            let mut values: Vec<u8> = indexes
                .into_iter()
                .filter_map(|index| notes.get(index).map(|note| note.pitch))
                .collect();
            values.sort_unstable();
            values
        };
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, ".", combo));
        assert_eq!(app.status.get(), "2 NOTES SCALE TRANSPOSED UP");
        assert_eq!(pitches(&app), vec![62, 64]);
        assert_eq!(selected_pitches(&app), vec![62, 64]);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(pitches(&app), vec![61, 63]);
        app.selected_note.set(Some(note_index(&app, 61)));
        app.selected_notes.set(vec![note_index(&app, 63)]);
        assert!(press(&mut app, ",", combo));
        assert_eq!(app.status.get(), "2 NOTES SCALE TRANSPOSED DOWN");
        assert_eq!(pitches(&app), vec![60, 62]);
    }

    #[test]
    fn midi_velocity_compress_and_expand_shortcuts() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let duration = core.beats_to_samples(0.5);
        let _ = core.set_midi_note(track, 60, 120, core.beats_to_samples(0.0), duration);
        let _ = core.set_midi_note(track, 64, 60, core.beats_to_samples(1.0), duration);
        let _ = core.set_midi_note(track, 67, 100, core.beats_to_samples(2.0), duration);
        std::mem::forget(context);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes
            .set(vec![note_index(&app, 64), note_index(&app, 67)]);
        let velocities = |app: &HirariAmeApp| {
            let mut pairs: Vec<(u8, u8)> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| (note.pitch, note.velocity))
                .collect();
            pairs.sort_unstable();
            pairs
        };
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "Named(PageDown)", combo));
        assert_eq!(app.status.get(), "2 NOTES VELOCITY COMPRESSED");
        assert_eq!(velocities(&app), vec![(60, 115), (64, 70), (67, 100)]);
        core.undo();
        app.refresh_arrange_state(&core);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes
            .set(vec![note_index(&app, 64), note_index(&app, 67)]);
        assert!(press(&mut app, "Named(PageUp)", combo));
        assert_eq!(app.status.get(), "2 NOTES VELOCITY EXPANDED");
        assert_eq!(velocities(&app), vec![(60, 125), (64, 50), (67, 100)]);
        app.selected_note.set(Some(note_index(&app, 67)));
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "Named(PageUp)", combo));
        assert_eq!(app.status.get(), "VELOCITIES UNCHANGED");
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Edit", "edit.velocity_reset"),
            "Edit menu must carry edit.velocity_reset"
        );
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes
            .set(vec![note_index(&app, 64), note_index(&app, 67)]);
        assert!(press(&mut app, "Z", combo));
        assert_eq!(app.status.get(), "2 NOTES VELOCITIES SET TO 100");
        assert_eq!(velocities(&app), vec![(60, 100), (64, 100), (67, 100)]);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(velocities(&app), vec![(60, 125), (64, 50), (67, 100)]);
        app.selected_note.set(Some(note_index(&app, 64)));
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "Z", combo));
        assert_eq!(app.status.get(), "NOTE VELOCITY 100");
        app.selected_note.set(Some(note_index(&app, 67)));
        assert!(press(&mut app, "Z", combo));
        assert_eq!(app.status.get(), "VELOCITIES ALREADY 100");
    }

    #[test]
    fn cycle_from_selection_and_marker_range_support_notes_and_automation() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(vec![note_index(&app, 64)]);
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            menu_has(&table, "Arrange", "arrange.add_marker_range_selection"),
            "Arrange menu must carry arrange.add_marker_range_selection"
        );
        assert!(press(&mut app, "L", shift));
        assert_eq!(app.status.get(), "CYCLE RANGE 0.00–1.50");
        assert!((app.cycle_start_beats.get() - 0.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 1.5).abs() < 0.01);
        let markers_before = app.markers.get().len();
        ame_ui::app::App::on_native_menu_action(&mut app, "arrange.add_marker_range_selection");
        let markers = app.markers.get();
        assert_eq!(markers.len(), markers_before + 1);
        let added = markers
            .iter()
            .filter(|marker| marker.end_beat.is_some())
            .min_by(|left, right| {
                (left.end_beat.unwrap_or(0.0) - 1.5)
                    .abs()
                    .total_cmp(&(right.end_beat.unwrap_or(0.0) - 1.5).abs())
            })
            .expect("ranged marker must be added");
        assert!((added.beat - 0.0).abs() < 0.01);
        assert!((added.end_beat.unwrap_or(0.0) - 1.5).abs() < 0.01);
        assert!(app.status.get().starts_with("MARKER RANGE ADDED"));
        let count_after_menu = app.markers.get().len();
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "r", alt_shift));
        assert_eq!(app.markers.get().len(), count_after_menu + 1);
        assert!(app.status.get().starts_with("MARKER RANGE ADDED"));

        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.5, 1.0, 0.0), (2.5, 0.6, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert!(press(&mut app, "L", shift));
        assert_eq!(app.status.get(), "CYCLE RANGE 0.50–2.50");
        assert!((app.cycle_start_beats.get() - 0.5).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 2.5).abs() < 0.01);
    }
