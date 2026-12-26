

    #[test]
    fn ctrl_alt_shift_j_humanizes_only_selected_notes() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 67]);
        let snapshot = |app: &HirariAmeApp| {
            let mut values: Vec<(u8, f32, u8)> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| (note.pitch, note.start_beat, note.velocity))
                .collect();
            values.sort_by_key(|(pitch, _, _)| *pitch);
            values
        };
        let before = snapshot(&app);
        let first = note_index(&app, 60);
        let second = note_index(&app, 64);
        app.selected_note.set(Some(first));
        app.selected_notes.set(vec![second]);
        assert!(press(&mut app, "j", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "2 NOTES HUMANIZED");
        let after = snapshot(&app);
        assert_ne!(
            after, before,
            "humanize must shift selected note timing or velocity"
        );
        let untouched_before = before.iter().find(|(pitch, _, _)| *pitch == 67).copied();
        let untouched_after = after.iter().find(|(pitch, _, _)| *pitch == 67).copied();
        assert_eq!(
            untouched_before, untouched_after,
            "the unselected note must stay untouched"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(
            snapshot(&app),
            before,
            "one undo restores the humanized selected notes"
        );
    }

    #[test]
    fn ctrl_alt_shift_y_copies_note_expression_to_selected() {
        use hirari_core_bridge::mpe::{NoteExpressionParameter, NoteExpressionPoint};
        let (mut app, core, track) = app_with_notes(&[60, 64]);
        let start60 = core.beats_to_samples(0.0);
        let start64 = core.beats_to_samples(1.0);
        let len = core.beats_to_samples(0.125);
        assert!(core.set_midi_note_expression(
            track,
            start60,
            60,
            NoteExpressionParameter::Pitch,
            vec![
                NoteExpressionPoint {
                    offset_samples: 0,
                    value: 0.25,
                },
                NoteExpressionPoint {
                    offset_samples: len,
                    value: 0.75,
                },
            ],
        ));
        app.refresh_arrange_state(&core);
        let first = note_index(&app, 60);
        let second = note_index(&app, 64);
        app.selected_note.set(Some(first));
        app.selected_notes.set(vec![second]);
        assert!(press(&mut app, "y", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "NOTE EXPRESSION COPIED TO 1 NOTES");
        assert_ne!(
            core.midi_note_expression_json(track, start64, 64),
            "[]",
            "target note must receive the source expression curves"
        );
        core.undo();
        assert_eq!(
            core.midi_note_expression_json(track, start64, 64),
            "[]",
            "one undo removes the copied curves from the target"
        );
        assert_ne!(
            core.midi_note_expression_json(track, start60, 60),
            "[]",
            "source note keeps its curves"
        );
    }

    #[test]
    fn ctrl_alt_shift_o_removes_same_pitch_note_overlaps() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(
            track,
            60,
            100,
            core.beats_to_samples(0.0),
            core.beats_to_samples(1.0),
        );
        core.set_midi_note(
            track,
            60,
            100,
            core.beats_to_samples(0.5),
            core.beats_to_samples(0.5),
        );
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 2);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1]);
        assert!(press(&mut app, "o", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "1 NOTE OVERLAPS REMOVED");
        let lengths: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.length_beats)
            .collect();
        assert!(
            lengths.iter().all(|length| (*length - 0.5).abs() < 0.01),
            "earlier overlapping note must be trimmed to the next start: {lengths:?}"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        let longest = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.length_beats)
            .fold(0.0_f32, f32::max);
        assert!(
            (longest - 1.0).abs() < 0.01,
            "one undo restores the original overlap: {longest}"
        );
    }

    #[test]
    fn ctrl_alt_shift_v_ramps_selected_note_velocity() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 67]);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes
            .set(vec![note_index(&app, 64), note_index(&app, 67)]);
        assert!(press(&mut app, "v", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "3 NOTES VELOCITY RAMPED 40→120");
        let velocity_of = |app: &HirariAmeApp, pitch: u8| {
            app.piano_notes
                .get()
                .iter()
                .find(|note| note.pitch == pitch)
                .map(|note| note.velocity)
                .expect("seeded note must exist")
        };
        assert_eq!(velocity_of(&app, 60), 40);
        assert_eq!(velocity_of(&app, 64), 80);
        assert_eq!(velocity_of(&app, 67), 120);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(
            velocity_of(&app, 60),
            100,
            "one undo restores the pre-ramp velocities"
        );
    }

    #[test]
    fn ctrl_alt_shift_f_sets_selected_note_fixed_length() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(vec![note_index(&app, 64)]);
        assert!(press(&mut app, "f", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "2 NOTES LENGTH SET TO 0.25 BEATS");
        assert!(
            app.piano_notes
                .get()
                .iter()
                .all(|note| (note.length_beats - 0.25).abs() < 0.001),
            "every selected note must take the 1/16 snap length"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            app.piano_notes
                .get()
                .iter()
                .all(|note| (note.length_beats - 0.5).abs() < 0.001),
            "one undo restores the original lengths"
        );
    }

    #[test]
    fn ctrl_alt_shift_p_phase_inverts_selected_track() {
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
        assert!(press(&mut app, "p", combo));
        assert_eq!(app.status.get(), "TRACK PHASE INVERTED ON");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .is_some_and(|candidate| candidate.phase_inverted)),
            "phase invert must reach the arrange mirror"
        );
        assert!(press(&mut app, "p", combo));
        assert_eq!(app.status.get(), "TRACK PHASE INVERTED OFF");
    }

    #[test]
    fn shift_home_end_jump_to_cycle_locators() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.cycle_start_beats.set(2.0);
        app.cycle_end_beats.set(8.0);
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(End)", shift));
        assert!((app.playhead_beats.get() - 8.0).abs() < 0.001);
        assert_eq!(app.status.get(), "CYCLE END 8.00");
        assert!(press(&mut app, "Named(Home)", shift));
        assert!((app.playhead_beats.get() - 2.0).abs() < 0.001);
        assert_eq!(app.status.get(), "CYCLE START 2.00");
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(0.0);
        assert!(press(&mut app, "Named(End)", shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No cycle range")
        );
    }

    #[test]
    fn ctrl_alt_shift_brackets_double_and_halve_selected_note_lengths() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        let combo = ctrl_alt_shift_combo();
        let length_of = |app: &HirariAmeApp, pitch: u8| {
            app.piano_notes
                .get()
                .iter()
                .find(|note| note.pitch == pitch)
                .map(|note| note.length_beats)
                .expect("seeded note must exist")
        };
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "]", combo));
        assert_eq!(app.status.get(), "NOTE LENGTH 1.00 BEATS");
        assert!((length_of(&app, 60) - 1.0).abs() < 0.001);
        assert!(press(&mut app, "[", combo));
        assert_eq!(app.status.get(), "NOTE LENGTH 0.50 BEATS");
        assert!((length_of(&app, 60) - 0.5).abs() < 0.001);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(vec![note_index(&app, 64)]);
        assert!(press(&mut app, "}", combo));
        assert_eq!(app.status.get(), "2 NOTES LENGTHS DOUBLED");
        assert!((length_of(&app, 60) - 1.0).abs() < 0.001);
        assert!((length_of(&app, 64) - 1.0).abs() < 0.001);
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (length_of(&app, 60) - 0.5).abs() < 0.001,
            "one undo restores the pre-double lengths"
        );
    }

    #[test]
    fn ctrl_alt_shift_s_snaps_selected_notes_to_project_scale() {
        let (mut app, core, _track) = app_with_notes(&[61, 64, 66]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1, 2]);
        assert!(press(&mut app, "s", ctrl_alt_shift_combo()));
        assert_eq!(app.status.get(), "SCALE SNAP: 2 NOTES");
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
        assert_eq!(pitches(&app), vec![60, 64, 65]);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(pitches(&app), vec![61, 64, 66]);
    }

    #[test]
    fn ctrl_alt_shift_b_toggles_ghost_notes_display() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        let initial = crate::ameui::shell::draw_piano::ghost_notes_enabled();
        assert!(press(&mut app, "b", ctrl_alt_shift_combo()));
        let toggled = crate::ameui::shell::draw_piano::ghost_notes_enabled();
        assert_ne!(toggled, initial, "ghost notes display must toggle");
        assert_eq!(
            app.status.get(),
            if toggled {
                "GHOST NOTES ON"
            } else {
                "GHOST NOTES OFF"
            }
        );
        assert!(press(&mut app, "b", ctrl_alt_shift_combo()));
        assert_eq!(
            crate::ameui::shell::draw_piano::ghost_notes_enabled(),
            initial,
            "second press restores the original ghost-notes state"
        );
    }

    #[test]
    fn ctrl_alt_shift_d_toggles_drum_mode() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.drum_mode.set(false);
        assert!(press(&mut app, "d", ctrl_alt_shift_combo()));
        assert!(app.drum_mode.get());
        assert_eq!(app.status.get(), "DRUM MODE ON");
        assert!(press(&mut app, "d", ctrl_alt_shift_combo()));
        assert!(!app.drum_mode.get());
        assert_eq!(app.status.get(), "DRUM MODE OFF");
    }

    #[test]
    fn ctrl_alt_shift_i_toggles_input_quantize_midi() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.input_quantize_midi.set(false);
        assert!(press(&mut app, "i", ctrl_alt_shift_combo()));
        assert!(app.input_quantize_midi.get());
        assert_eq!(app.status.get(), "INPUT QUANTIZE ON");
        assert!(press(&mut app, "i", ctrl_alt_shift_combo()));
        assert!(!app.input_quantize_midi.get());
        assert_eq!(app.status.get(), "INPUT QUANTIZE OFF");
    }

    #[test]
    fn ctrl_alt_l_toggles_arrange_lock_and_edit_menu() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_locked.set(false);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Edit"
                && items
                    .iter()
                    .any(|item| item.action_id == "edit.lock_toggle")),
            "Edit menu must carry edit.lock_toggle"
        );
        assert!(press(&mut app, "l", ctrl_alt));
        assert!(app.arrange_locked.get());
        assert_eq!(app.status.get(), "ARRANGE LOCKED");
        assert!(press(&mut app, "l", ctrl_alt));
        assert!(!app.arrange_locked.get());
        assert_eq!(app.status.get(), "ARRANGE UNLOCKED");
        ame_ui::app::App::on_native_menu_action(&mut app, "edit.lock_toggle");
        assert!(app.arrange_locked.get());
        assert_eq!(app.status.get(), "ARRANGE LOCKED");
    }

    #[test]
    fn ctrl_alt_shift_u_cycles_and_backspace_deletes_groove() {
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
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "t", combo));
        let groove_id = app.groove_selected.get();
        assert_ne!(groove_id, 0);
        let groove_name = app.groove_templates.get()[0].name.clone();
        assert!(press(&mut app, "u", combo));
        assert_eq!(app.groove_selected.get(), 0);
        assert_eq!(app.status.get(), "GROOVE NONE");
        assert!(press(&mut app, "u", combo));
        assert_eq!(app.groove_selected.get(), groove_id);
        assert_eq!(app.status.get(), format!("GROOVE {groove_name}"));
        assert!(press(&mut app, "Named(Backspace)", combo));
        assert_eq!(app.status.get(), format!("GROOVE DELETED: {groove_name}"));
        assert!(app.groove_templates.get().is_empty());
        assert_eq!(app.groove_selected.get(), 0);
        assert!(press(&mut app, "Named(Backspace)", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No groove selected")
        );
    }

    #[test]
    fn ctrl_alt_shift_m_and_n_move_and_duplicate_notes_to_playhead() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        let starts = |app: &HirariAmeApp| {
            let mut values: Vec<f32> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| note.start_beat)
                .collect();
            values.sort_by(|a, b| a.total_cmp(b));
            values
        };
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1]);
        app.playhead_beats.set(8.0);
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "m", combo));
        assert_eq!(app.status.get(), "2 NOTES MOVED TO PLAYHEAD @ 8.00 BEATS");
        let moved = starts(&app);
        assert!((moved[0] - 8.0).abs() < 0.01);
        assert!((moved[1] - 9.0).abs() < 0.01);
        assert_eq!(app.piano_notes.get().len(), 2);
        core.undo();
        app.refresh_arrange_state(&core);
        let restored = starts(&app);
        assert!((restored[0] - 0.0).abs() < 0.01);
        assert!((restored[1] - 1.0).abs() < 0.01);

        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1]);
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "n", combo));
        assert_eq!(app.status.get(), "2 NOTES DUPLICATED TO PLAYHEAD");
        assert_eq!(app.piano_notes.get().len(), 4);
        let duplicated = starts(&app);
        assert!(duplicated.iter().any(|beat| (*beat - 8.0).abs() < 0.01));
        assert!(duplicated.iter().any(|beat| (*beat - 9.0).abs() < 0.01));
        assert!(
            app.selected_note.get().is_some(),
            "pasted copies must be selected after duplicate to playhead"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), 2);
    }

    #[test]
    fn ctrl_alt_shift_digits_toggle_workspace_panels() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let combo = ctrl_alt_shift_combo();
        app.workspace_screen.set("MIXER".to_owned());
        app.show_sends.set(false);
        assert!(press(&mut app, "1", combo));
        assert!(app.show_sends.get());
        assert_eq!(app.status.get(), "SENDS PANEL ON");
        assert!(press(&mut app, "1", combo));
        assert!(!app.show_sends.get());
        assert_eq!(app.status.get(), "SENDS PANEL OFF");
        app.show_native_mixer_controls.set(false);
        assert!(press(&mut app, "5", combo));
        assert!(app.show_native_mixer_controls.get());
        assert_eq!(app.status.get(), "CHANNEL CONTROLS PANEL ON");
        app.workspace_screen.set("MIDI".to_owned());
        app.show_notation.set(false);
        assert!(press(&mut app, "4", combo));
        assert!(app.show_notation.get());
        assert_eq!(app.status.get(), "NOTATION PANEL ON");
        app.show_sampler.set(false);
        assert!(press(&mut app, "0", combo));
        assert!(app.show_sampler.get());
        assert_eq!(app.status.get(), "SMPL PANEL ON");
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spectrum.set(false);
        assert!(press(&mut app, "1", combo));
        assert!(app.show_spectrum.get());
        assert_eq!(app.status.get(), "SPECTRUM PANEL ON");
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_diagnostics.set(false);
        app.show_moufu.set(false);
        app.show_insights.set(false);
        assert!(press(&mut app, "1", combo));
        assert!(app.show_diagnostics.get());
        assert_eq!(app.status.get(), "SYSTEMS PANEL ON");
        assert!(press(&mut app, "2", combo));
        assert!(app.show_moufu.get());
        assert_eq!(app.status.get(), "MOUFU HUB PANEL ON");
        assert!(press(&mut app, "3", combo));
        assert!(app.show_insights.get());
        assert_eq!(app.status.get(), "INSIGHTS PANEL ON");
        app.workspace_screen.set("ARRANGE".to_owned());
        assert!(!press(&mut app, "1", combo));
    }

    #[test]
    fn ctrl_alt_shift_t_toggles_selected_track_freeze_path() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.workspace_screen.set("ARRANGE".to_owned());
        let combo = ctrl_alt_shift_combo();
        app.piano_track.set(0);
        assert!(press(&mut app, "t", combo));
        assert_eq!(app.status.get(), "No track selected");
        app.piano_track.set(track);
        app.recording_active.set(true);
        app.transport_feedback.set(None);
        assert!(press(&mut app, "t", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Stop playback, recording or export before changing track freeze")
        );
        assert!(app.freeze_track_name.get().is_none());
        app.recording_active.set(false);
    }

    #[test]
    fn ctrl_shift_v_pastes_notes_and_automation_at_original_position() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1]);
        assert!(press(&mut app, "c", ctrl));
        assert_eq!(app.status.get(), "2 NOTES COPIED");
        assert!(press(&mut app, "x", ctrl));
        assert_eq!(app.piano_notes.get().len(), 0);
        assert!(press(&mut app, "v", ctrl_shift));
        assert_eq!(app.status.get(), "2 NOTES PASTED AT ORIGINAL POSITION");
        let starts = |app: &HirariAmeApp| {
            let mut values: Vec<f32> = app
                .piano_notes
                .get()
                .iter()
                .map(|note| note.start_beat)
                .collect();
            values.sort_by(|a, b| a.total_cmp(b));
            values
        };
        assert_eq!(starts(&app).len(), 2);
        assert!((starts(&app)[0] - 0.0).abs() < 0.01);
        assert!((starts(&app)[1] - 1.0).abs() < 0.01);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1]);
        assert!(press(&mut app, "x", ctrl));
        assert_eq!(app.piano_notes.get().len(), 0);
        ame_ui::app::App::on_native_menu_action(&mut app, "edit.paste_original");
        assert_eq!(app.piano_notes.get().len(), 2);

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
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert!(press(&mut app, "x", ctrl));
        assert_eq!(app.status.get(), "2 AUTOMATION POINTS CUT");
        let lane_len = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == auto_track)
                    .map(|candidate| candidate.volume_automation.len())
                    .unwrap_or(0)
            })
        };
        assert_eq!(lane_len(&app), 1);
        assert!(press(&mut app, "v", ctrl_shift));
        assert_eq!(
            app.status.get(),
            "2 AUTOMATION POINTS PASTED AT ORIGINAL POSITION"
        );
        assert_eq!(lane_len(&app), 3);
        let beats: Vec<f32> = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|candidate| candidate.id == auto_track)
                .map(|candidate| {
                    candidate
                        .volume_automation
                        .iter()
                        .map(|point| point.beat)
                        .collect()
                })
                .unwrap_or_default()
        });
        assert!(beats.iter().any(|beat| (*beat - 0.0).abs() < 0.01));
        assert!(beats.iter().any(|beat| (*beat - 2.0).abs() < 0.01));
    }

    #[test]
    fn ctrl_alt_shift_m_and_n_move_and_duplicate_automation_to_playhead() {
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
        app.playhead_beats.set(10.0);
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
        let combo = ctrl_alt_shift_combo();
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        assert!(press(&mut app, "m", combo));
        assert_eq!(
            app.status.get(),
            "AUTOMATION POINT MOVED TO PLAYHEAD @ 10.00 BEATS"
        );
        let moved = beats(&app);
        assert_eq!(moved.len(), 3);
        assert!(moved.iter().any(|beat| (*beat - 10.0).abs() < 0.01));
        assert!(!moved.iter().any(|beat| (*beat - 2.0).abs() < 0.01));
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(beats(&app).iter().any(|beat| (*beat - 2.0).abs() < 0.01));

        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert!(press(&mut app, "n", combo));
        assert_eq!(
            app.status.get(),
            "2 AUTOMATION POINTS DUPLICATED TO PLAYHEAD"
        );
        let duplicated = beats(&app);
        assert_eq!(duplicated.len(), 5);
        assert!(duplicated.iter().any(|beat| (*beat - 10.0).abs() < 0.01));
        assert!(duplicated.iter().any(|beat| (*beat - 12.0).abs() < 0.01));
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(beats(&app).len(), 3);
    }

    #[test]
    fn panel_shortcut_hints_cover_workspace_panels() {
        assert_eq!(panel_shortcut_hint("sends.toggle"), Some("1"));
        assert_eq!(panel_shortcut_hint("control_room.toggle"), Some("2"));
        assert_eq!(panel_shortcut_hint("vca.toggle"), Some("3"));
        assert_eq!(panel_shortcut_hint("mixer_snapshots.toggle"), Some("4"));
        assert_eq!(panel_shortcut_hint("mixer.controls.toggle"), Some("5"));
        assert_eq!(panel_shortcut_hint("note_expr.panel"), Some("6"));
        assert_eq!(panel_shortcut_hint("midi_mod.toggle"), Some("7"));
        assert_eq!(panel_shortcut_hint("chord_pads.toggle"), Some("8"));
        assert_eq!(panel_shortcut_hint("arpeggiator.panel"), Some("9"));
        assert_eq!(panel_shortcut_hint("sampler.panel"), Some("0"));
        assert_eq!(panel_shortcut_hint("spectrum.toggle"), Some("1"));
        assert_eq!(panel_shortcut_hint("diagnostics.toggle"), Some("1"));
        assert_eq!(panel_shortcut_hint("moufu.toggle"), Some("2"));
        assert_eq!(panel_shortcut_hint("insights.toggle"), Some("3"));
        assert_eq!(panel_shortcut_hint("unknown.action"), None);
    }
