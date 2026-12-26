

    #[test]
    fn project_time_signature_shortcuts_edit_meter() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        app.workspace_screen.set("PROJECT".to_owned());
        app.playhead_beats.set(4.0);
        let combo = ctrl_alt_shift_combo();
        let has_event = |core: &HirariCore, beat: f64| {
            crate::ui_shared::arrange_model::valid_time_signatures(
                &core.get_time_signature_events(),
            )
            .into_iter()
            .find(|(event_beat, _, _)| (*event_beat - beat).abs() < 0.01)
            .map(|(_, numerator, denominator)| (numerator, denominator))
        };
        assert!(press(&mut app, "]", combo));
        assert_eq!(app.status.get(), "TS 5/4 @ BAR 4.0");
        assert_eq!(has_event(&core, 4.0), Some((5, 4)));
        assert!(press(&mut app, "?", combo));
        assert_eq!(app.status.get(), "TS 5/8 @ BAR 4.0");
        assert_eq!(has_event(&core, 4.0), Some((5, 8)));
        assert!(press(&mut app, "[", combo));
        assert_eq!(app.status.get(), "TS 4/8 @ BAR 4.0");
        assert_eq!(has_event(&core, 4.0), Some((4, 8)));
        assert!(press(&mut app, "x", combo));
        assert_eq!(app.status.get(), "TS EVENT REMOVED @ 4.0");
        assert_eq!(has_event(&core, 4.0), None);
        assert!(press(&mut app, "x", combo));
        assert_eq!(app.status.get(), "NO TS EVENT AT BAR 4.0");
        app.playhead_beats.set(4.0);
        assert!(press(&mut app, "]", combo));
        assert_eq!(app.status.get(), "TS 5/4 @ BAR 4.0");
        app.playhead_beats.set(9.0);
        assert!(press(&mut app, "]", combo));
        assert_eq!(app.status.get(), "TS 6/4 @ BAR 9.0");
        assert!(press(&mut app, "?", combo));
        assert_eq!(app.status.get(), "TS 6/8 @ BAR 9.0");
        app.playhead_beats.set(4.0);
        assert!(press(&mut app, "Named(PageDown)", combo));
        assert_eq!(app.status.get(), "TS 6/8 @ BAR 9.0");
        assert!((app.playhead_beats.get() - 9.0).abs() < 0.01);
        assert!(press(&mut app, "Named(PageUp)", combo));
        assert_eq!(app.status.get(), "TS 5/4 @ BAR 4.0");
        assert!((app.playhead_beats.get() - 4.0).abs() < 0.01);
        assert!(press(&mut app, "Named(PageUp)", combo));
        assert_eq!(app.status.get(), "TS 4/4 @ BAR 0.0");
        assert!(app.playhead_beats.get().abs() < 0.01);
        assert!(press(&mut app, "Named(PageUp)", combo));
        assert_eq!(app.status.get(), "NO PREVIOUS TIME SIGNATURE");
    }

    #[test]
    fn solo_exclusive_shortcut_clears_other_solos() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        let lead = core.add_audio_track();
        let other = core.add_audio_track();
        assert_ne!(lead, 0);
        assert_ne!(other, 0);
        assert!(core.set_track_name(lead, "Lead"));
        assert!(core.set_track_name(other, "Pad"));
        core.set_solo(other, true);
        app.refresh_arrange_state(&core);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(lead);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(table.iter().any(|(name, items)| name == "Track"
            && items
                .iter()
                .any(|item| item.action_id == "track.solo_exclusive_selected")));
        let solo_of = |app: &HirariAmeApp, id: u32| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == id)
                    .map(|track| track.solo)
                    .unwrap_or(false)
            })
        };
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "S", alt_shift));
        assert_eq!(app.status.get(), "SOLO EXCLUSIVE ON · Lead");
        assert!(solo_of(&app, lead));
        assert!(!solo_of(&app, other));
        assert!(press(&mut app, "S", alt_shift));
        assert_eq!(app.status.get(), "SOLO EXCLUSIVE OFF · Lead");
        assert!(!solo_of(&app, lead));
        assert!(!solo_of(&app, other));
    }

    #[test]
    fn chord_follow_shortcuts_toggle_and_apply_on_selected_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.apply_audio_config(48_000, 1_024));
        assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
        let _ = core.set_midi_note(track, 61, 100, 0, 480);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "track.chord_follow_toggle_selected",
            "track.chord_follow_apply_selected",
        ] {
            assert!(table
                .iter()
                .any(|(name, items)| name == "Track"
                    && items.iter().any(|item| item.action_id == id)));
        }
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "A", alt_shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Enable FOLLOW CHORDS first")
        );
        assert!(press(&mut app, "F", alt_shift));
        assert!(core.track_chord_follow(track));
        assert_eq!(app.status.get(), "CHORD FOLLOW ON");
        assert!(press(&mut app, "A", alt_shift));
        assert_eq!(app.status.get(), "CHORD FOLLOW APPLIED");
        assert_eq!(
            app.piano_notes
                .get()
                .iter()
                .find(|note| note.track_id == track)
                .map(|note| note.pitch),
            Some(60)
        );
        assert!(press(&mut app, "F", alt_shift));
        assert!(!core.track_chord_follow(track));
        assert_eq!(app.status.get(), "CHORD FOLLOW OFF");
    }

    #[test]
    fn midi_select_notes_by_scale_and_apply_chord_follow_to_selection() {
        let (mut app, core, _track) = app_with_notes(&[60, 61, 64, 66]);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "edit.select_notes_in_scale",
            "edit.select_notes_out_of_scale",
            "edit.quantize_selected_notes",
            "edit.quantize_selected_note_ends",
            "edit.apply_chord_follow_selection",
        ] {
            assert!(
                table
                    .iter()
                    .any(|(name, items)| name == "Edit"
                        && items.iter().any(|item| item.action_id == id)),
                "Edit menu must carry {id}"
            );
        }
        ame_ui::app::App::on_native_menu_action(&mut app, "edit.select_notes_out_of_scale");
        assert_eq!(app.status.get(), "2 NOTES OUT OF SCALE SELECTED");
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
        assert_eq!(selected_pitches(&app), vec![61, 66]);
        ame_ui::app::App::on_native_menu_action(&mut app, "edit.select_notes_in_scale");
        assert_eq!(app.status.get(), "2 NOTES IN SCALE SELECTED");
        assert_eq!(selected_pitches(&app), vec![60, 64]);
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "Named(End)", combo));
        assert_eq!(app.status.get(), "2 NOTES OUT OF SCALE SELECTED");
        assert_eq!(selected_pitches(&app), vec![61, 66]);
        assert!(press(&mut app, "Named(Home)", combo));
        assert_eq!(app.status.get(), "2 NOTES IN SCALE SELECTED");
        assert_eq!(selected_pitches(&app), vec![60, 64]);

        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 1_024));
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        assert!(core.add_chord_event(0, 60, vec![0, 4, 7], "C"));
        let _ = core.set_midi_note(track, 61, 100, 0, 480);
        let beat1 = core.beats_to_samples(1.0);
        let _ = core.set_midi_note(track, 65, 100, beat1, 480);
        let _ = core.set_midi_note(track, 67, 100, beat1, 480);
        assert!(core.set_track_chord_follow(track, true));
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        app.selected_note.set(Some(note_index(&app, 65)));
        app.selected_notes.set(vec![note_index(&app, 67)]);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        let apply_item = table
            .iter()
            .find_map(|(name, items)| {
                (name == "Edit")
                    .then(|| {
                        items
                            .iter()
                            .find(|item| item.action_id == "edit.apply_chord_follow_selection")
                    })
                    .flatten()
            })
            .expect("apply chord follow selection item must exist");
        assert!(!apply_item.disabled);
        ame_ui::app::App::on_native_menu_action(&mut app, "edit.apply_chord_follow_selection");
        assert_eq!(app.status.get(), "CHORD FOLLOW APPLIED TO SELECTION");
        assert_eq!(engine_pitches(&core), vec![61, 64, 67]);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(engine_pitches(&core), vec![61, 65, 67]);
    }

    #[test]
    fn automation_selection_shortcuts_cover_cycle_and_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for beat in [0.5_f32, 2.5, 5.0, 8.0] {
            native.extend_from_slice(&[core.beats_to_samples(f64::from(beat)) as f64, 1.0, 0.0]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.cycle_start_beats.set(2.0);
        app.cycle_end_beats.set(6.0);
        let combo = ctrl_alt_shift_combo();
        assert!(press(&mut app, "c", combo));
        assert_eq!(app.status.get(), "2 AUTOMATION POINTS IN CYCLE");
        assert_eq!(app.auto_point.get(), Some(1));
        assert_eq!(app.auto_points.get(), vec![2]);
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        app.playhead_beats.set(4.0);
        assert!(press(&mut app, "a", ctrl_shift));
        assert_eq!(app.status.get(), "2 AUTOMATION POINTS FROM PLAYHEAD");
        assert_eq!(app.auto_point.get(), Some(2));
        assert_eq!(app.auto_points.get(), vec![3]);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "a", ctrl_alt));
        assert_eq!(app.status.get(), "4 AUTOMATION POINTS SELECTED");
        assert_eq!(app.auto_point.get(), Some(0));
        assert_eq!(app.auto_points.get(), vec![1, 2, 3]);
    }

    #[test]
    fn chord_lane_keyboard_authors_chords_at_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        let core = app.core.clone().expect("headless core must exist");
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "edit.chord_root_down",
            "edit.chord_root_up",
            "edit.chord_quality_cycle",
            "edit.chord_add_at_playhead",
            "edit.chord_delete_at_playhead",
            "edit.chord_clear_track",
            "edit.auto_crossfade_clips",
            "edit.clip_warp_up",
            "edit.clip_warp_down",
            "edit.reset_clip_warp",
        ] {
            assert!(
                table
                    .iter()
                    .any(|(name, items)| name == "Edit"
                        && items.iter().any(|item| item.action_id == id)),
                "Edit menu must carry {id}"
            );
        }
        assert_eq!(app.chord_root.get(), 60);
        assert!(press(&mut app, "Named(Period)", alt_shift));
        assert_eq!(app.chord_root.get(), 61);
        assert!(app.status.get().starts_with("CHORD ROOT C#"));
        assert!(press(&mut app, "Named(Comma)", alt_shift));
        assert_eq!(app.chord_root.get(), 60);
        assert!(press(&mut app, "q", alt_shift));
        assert_eq!(app.chord_quality.get(), 1);
        assert_eq!(app.status.get(), "CHORD QUALITY MIN");
        assert!(press(&mut app, "c", alt_shift));
        assert_eq!(app.status.get(), "CHORD Cm @ 0.0");
        let chords: Vec<serde_json::Value> =
            serde_json::from_str(&core.chord_track_json()).unwrap_or_default();
        assert_eq!(chords.len(), 1);
        assert_eq!(chords[0]["name"], "Cm");
        assert_eq!(chords[0]["tick"], 0);
        app.playhead_beats.set(4.0);
        assert!(press(&mut app, "c", alt_shift));
        assert_eq!(app.status.get(), "CHORD Cm @ 4.0");
        let chords: Vec<serde_json::Value> =
            serde_json::from_str(&core.chord_track_json()).unwrap_or_default();
        assert_eq!(chords.len(), 2);
        assert!(press(&mut app, "Named(Delete)", alt_shift));
        assert_eq!(app.status.get(), "CHORD REMOVED @ 4.0");
        let chords: Vec<serde_json::Value> =
            serde_json::from_str(&core.chord_track_json()).unwrap_or_default();
        assert_eq!(chords.len(), 1);
        assert_eq!(chords[0]["tick"], 0);
        assert!(press(&mut app, "Named(Delete)", alt_shift));
        assert_eq!(app.status.get(), "NO CHORD AT PLAYHEAD");
        assert!(press(&mut app, "Named(Backspace)", alt_shift));
        assert_eq!(app.status.get(), "CHORD TRACK CLEARED · 1 EVENT(S)");
        let chords: Vec<serde_json::Value> =
            serde_json::from_str(&core.chord_track_json()).unwrap_or_default();
        assert!(chords.is_empty());
        assert!(press(&mut app, "Named(Backspace)", alt_shift));
        assert_eq!(app.status.get(), "CHORD TRACK ALREADY EMPTY");
    }

    #[test]
    fn r_queues_record_toggle_and_ctrl_alt_shift_a_cycles_auto_lane() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.transport_commands.borrow_mut().clear();
        assert!(press(&mut app, "r", KeyModifiers::default()));
        assert!(
            matches!(
                app.transport_commands.borrow_mut().pop(),
                Some(TransportCommand::ToggleRecord)
            ),
            "R queues a record start/stop command"
        );
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_lane.set(0);
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "a", ctrl_alt_shift));
        assert_eq!(app.auto_lane.get(), 1);
        assert_eq!(app.status.get(), "AUTOMATION LANE PAN");
        assert!(press(&mut app, "a", ctrl_alt_shift));
        assert_eq!(app.auto_lane.get(), 0);
        assert_eq!(app.status.get(), "AUTOMATION LANE VOL");
    }

    #[test]
    fn punch_keys_set_locators_and_toggle_punch() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        let in_sample = core.beats_to_samples(2.0);
        let out_sample = core.beats_to_samples(4.0);
        core.set_playhead(in_sample);
        assert!(press(&mut app, "i", KeyModifiers::default()));
        assert_eq!(core.punch_start_sample(), Some(in_sample));
        assert!(
            app.transport_feedback
                .get()
                .is_some_and(|msg| msg.starts_with("Punch in ")),
            "punch-in reports through feedback: {:?}",
            app.transport_feedback.get()
        );
        core.set_playhead(out_sample);
        assert!(press(&mut app, "o", KeyModifiers::default()));
        assert_eq!(core.punch_end_sample(), Some(out_sample));
        assert!(
            app.transport_feedback
                .get()
                .is_some_and(|msg| msg.starts_with("Punch out ")),
            "punch-out reports through feedback: {:?}",
            app.transport_feedback.get()
        );
        assert!(press(&mut app, "p", KeyModifiers::default()));
        assert!(core.is_punch_enabled());
        assert!(
            app.transport_feedback
                .get()
                .is_some_and(|msg| msg.starts_with("Punch on ")),
            "punch toggle reports on: {:?}",
            app.transport_feedback.get()
        );
        assert!(press(&mut app, "p", KeyModifiers::default()));
        assert!(!core.is_punch_enabled());
        assert!(
            app.transport_feedback
                .get()
                .is_some_and(|msg| msg.starts_with("Punch off ")),
            "punch toggle reports off: {:?}",
            app.transport_feedback.get()
        );
    }

    #[test]
    fn t_taps_tempo_from_the_keyboard() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        app.tempo_taps.borrow_mut().clear();
        assert!(press(&mut app, "t", KeyModifiers::default()));
        assert_eq!(app.status.get(), "TAP TEMPO: TAP AGAIN");
        app.tempo_taps.borrow_mut().clear();
        app.tempo_taps
            .borrow_mut()
            .push_back(std::time::Instant::now() - std::time::Duration::from_millis(500));
        assert!(press(&mut app, "t", KeyModifiers::default()));
        let status = app.status.get();
        assert!(
            status.starts_with("TAP TEMPO: ") && status.ends_with(" BPM"),
            "second tap must report the tapped tempo: {status}"
        );
        assert!(
            (core.get_tempo() - 120.0).abs() < 6.0,
            "tapped tempo ~120: {}",
            core.get_tempo()
        );
    }

    #[test]
    fn piano_zoom_and_scroll_keys_step_the_window() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        assert!(press(&mut app, "=", KeyModifiers::default()));
        assert_eq!(app.status.get(), "PIANO ZOOM 32 BEATS");
        assert_eq!(
            crate::ameui::shell::draw_piano::piano_view_snapshot().window_beats,
            32.0
        );
        assert!(press(&mut app, "=", KeyModifiers::default()));
        assert_eq!(app.status.get(), "PIANO ZOOM 32 BEATS");
        assert!(press(&mut app, "-", KeyModifiers::default()));
        assert_eq!(app.status.get(), "PIANO ZOOM 64 BEATS");
        assert!(press(&mut app, "-", KeyModifiers::default()));
        assert_eq!(app.status.get(), "PIANO ZOOM 128 BEATS");
        assert!(press(&mut app, "]", KeyModifiers::default()));
        assert!(
            app.status.get().starts_with("PIANO WINDOW FROM "),
            "bracket scroll reports the new window start: {}",
            app.status.get()
        );
        let right = crate::ameui::shell::draw_piano::piano_resolved_window_start();
        assert!(right > 0.0, "] scrolls the window forward: {right}");
        assert!(press(&mut app, "[", KeyModifiers::default()));
        assert_eq!(
            crate::ameui::shell::draw_piano::piano_resolved_window_start(),
            0.0,
            "[ scrolls back to the start"
        );
    }

    #[test]
    fn f_toggles_midi_piano_follow() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        let before = crate::ameui::shell::draw_piano::piano_view_snapshot().follow;
        assert!(press(&mut app, "f", KeyModifiers::default()));
        assert_eq!(
            crate::ameui::shell::draw_piano::piano_view_snapshot().follow,
            !before
        );
        assert!(press(&mut app, "f", KeyModifiers::default()));
        assert_eq!(
            crate::ameui::shell::draw_piano::piano_view_snapshot().follow,
            before
        );
    }

    #[test]
    fn shift_q_snaps_the_selected_note_to_the_grid() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        let mut notes = app.piano_notes.get();
        notes[0].start_beat = 0.13;
        app.piano_notes.set(notes);
        app.selected_note.set(Some(0));
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "q", shift));
        assert_eq!(
            app.status.get(),
            "NOTE QUANTIZED",
            "Shift+Q must snap the selected note"
        );
        let snapped = app.piano_notes.get()[0].start_beat;
        assert!(
            (snapped - 0.25).abs() < 0.001,
            "0.13 snaps to the nearest 16th-grid beat (0.25): {snapped}"
        );
    }

    #[test]
    fn ctrl_up_down_adjusts_multi_selected_note_velocity() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![0, 1]);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Down)", ctrl));
        let notes = app.piano_notes.get();
        assert_eq!(notes[0].velocity, 99);
        assert_eq!(notes[1].velocity, 99);
        assert_eq!(app.status.get(), "2 NOTES VELOCITY -1");
        assert!(press(&mut app, "Named(Up)", ctrl));
        let notes = app.piano_notes.get();
        assert_eq!(notes[0].velocity, 100);
        assert_eq!(notes[1].velocity, 100);
    }

    #[test]
    fn ctrl_up_down_adjust_selected_note_velocity() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));
        let before = app.piano_notes.get()[index].velocity;
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", ctrl));
        assert_eq!(
            i32::from(app.piano_notes.get()[index].velocity),
            i32::from(before) + 1.0_f32.ceil() as i32
        );
        assert!(app.status.get().starts_with("NOTE VELOCITY"));
        assert!(press(&mut app, "Named(Down)", ctrl));
        assert_eq!(app.piano_notes.get()[index].velocity, before);
    }

    #[test]
    fn q_quantizes_the_piano_track_and_reports() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        assert!(press(&mut app, "q", KeyModifiers::default()));
        assert!(
            app.status.get().starts_with("QUANTIZED"),
            "Q must report the quantize strength: {}",
            app.status.get()
        );
    }

    #[test]
    fn keyboard_transpose_bumps_piano_counter_and_revision_in_lockstep() {
        // Round 10 R7: a keyboard transpose goes through
        // `keyboard_replace_notes`, which must bump the dirty piano
        // counter and the piano scene revision together (the same
        // lockstep as the piano pointer site).
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));
        let counter_before = app.dirty_piano.get().1;
        let revision_before = app.piano_scene_revision.get();

        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));

        assert_eq!(
            app.dirty_piano.get().1,
            counter_before.wrapping_add(1),
            "the dirty counter must bump"
        );
        assert_eq!(
            app.piano_scene_revision.get(),
            revision_before.wrapping_add(1),
            "the piano scene revision must bump in lockstep"
        );
    }

    #[test]
    fn alt_arrows_lengthen_and_shorten_selected_note_by_one_snap_step() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        // 16th-note snap: one step is exactly 0.25 beats, and the
        // seeded notes are 0.5 beats long.
        app.arrange_snap_division.set(16.0);
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));
        assert_length(&core, 60, 0.5);

        assert!(press(&mut app, "Named(Right)", alt()));
        assert_length(&core, 60, 0.75);
        assert_length(&core, 64, 0.5);
        assert_eq!(app.status.get(), "1 NOTE LENGTHENED BY 0.25 BEATS");
        // The selection survives the republish on the same note.
        assert_eq!(
            app.piano_notes.get()[app.selected_note.get().expect("selection kept")].pitch,
            60
        );

        assert!(press(&mut app, "Named(Right)", alt()));
        assert_length(&core, 60, 1.0);

        // Per-press undo granularity, like transpose: one undo
        // reverts exactly one press, redo replays it.
        core.undo();
        assert_length(&core, 60, 0.75);
        core.redo();
        assert_length(&core, 60, 1.0);

        assert!(press(&mut app, "Named(Left)", alt()));
        assert_length(&core, 60, 0.75);
        assert_eq!(app.status.get(), "1 NOTE SHORTENED BY 0.25 BEATS");
        core.undo();
        assert_length(&core, 60, 1.0);
    }

    #[test]
    fn alt_left_clamps_at_contract_floor_then_refuses_without_undo_entry() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(note_index(&app, 60)));

        assert!(press(&mut app, "Named(Left)", alt()));
        assert_length(&core, 60, 0.25);
        assert_eq!(app.status.get(), "1 NOTE SHORTENED BY 0.25 BEATS");

        // 0.25 - 0.25 would be zero: clamped at the contract floor.
        assert!(press(&mut app, "Named(Left)", alt()));
        assert_length(&core, 60, 0.015625);
        assert_eq!(app.status.get(), "NOTE LENGTH AT MINIMUM 0.015625 BEATS");

        // Already at the floor: the press is consumed and refused on
        // the feedback line, and mints no undo entry — the next undo
        // still reverts the clamping press.
        let top_before = core.undo_top_name();
        assert!(press(&mut app, "Named(Left)", alt()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Note length at minimum")
        );
        assert_length(&core, 60, 0.015625);
        assert_eq!(core.undo_top_name(), top_before);
        core.undo();
        assert_length(&core, 60, 0.25);
        core.redo();
        assert_length(&core, 60, 0.015625);
    }

    #[test]
    fn alt_right_lengthens_effective_selection_in_one_undo_entry() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(vec![note_index(&app, 72)]);

        assert!(press(&mut app, "Named(Right)", alt()));
        assert_length(&core, 60, 0.75);
        assert_length(&core, 64, 0.5);
        assert_length(&core, 72, 0.75);
        assert_eq!(app.status.get(), "2 NOTES LENGTHENED BY 0.25 BEATS");
        // Both selected notes stay selected after the republish.
        let notes = app.piano_notes.get();
        let effective_pitches: Vec<u8> = app
            .selected_note
            .get()
            .into_iter()
            .chain(app.selected_notes.get())
            .map(|index| notes[index].pitch)
            .collect();
        assert!(effective_pitches.contains(&60));
        assert!(effective_pitches.contains(&72));

        // One press, one undo entry for the whole selection.
        core.undo();
        assert_length(&core, 60, 0.5);
        assert_length(&core, 72, 0.5);
        core.redo();
        assert_length(&core, 60, 0.75);
        assert_length(&core, 72, 0.75);
    }

    #[test]
    fn alt_arrows_skip_selected_notes_on_other_tracks() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        app.arrange_snap_division.set(16.0);
        let other = core.add_midi_track();
        assert_ne!(other, 0);
        core.set_midi_note(
            other,
            72,
            100,
            core.beats_to_samples(0.0),
            core.beats_to_samples(0.5),
        );
        app.refresh_arrange_state(&core);
        app.selected_note.set(Some(note_index(&app, 60)));
        app.selected_notes.set(vec![note_index(&app, 72)]);

        assert!(press(&mut app, "Named(Right)", alt()));
        assert_length(&core, 60, 0.75);
        assert_length(&core, 72, 0.5);
        assert_eq!(
            app.status.get(),
            "1 NOTE LENGTHENED BY 0.25 BEATS; 1 SELECTED ON OTHER TRACKS SKIPPED"
        );
        // The skipped note keeps its selection for its own track.
        let notes = app.piano_notes.get();
        let effective_pitches: Vec<u8> = app
            .selected_note
            .get()
            .into_iter()
            .chain(app.selected_notes.get())
            .map(|index| notes[index].pitch)
            .collect();
        assert!(effective_pitches.contains(&72));
    }
