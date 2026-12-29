
    use super::*;

    fn menu_has(
        table: &[(String, Vec<ame_ui::view::ContextMenuItem>)],
        menu: &str,
        id: &str,
    ) -> bool {
        fn contains(items: &[ame_ui::view::ContextMenuItem], id: &str) -> bool {
            items
                .iter()
                .any(|item| item.action_id == id || contains(&item.submenu, id))
        }
        table
            .iter()
            .any(|(name, items)| name == menu && contains(items, id))
    }
    use std::rc::Rc;

    fn press(app: &mut HirariAmeApp, key: &str, modifiers: KeyModifiers) -> bool {
        <HirariAmeApp as ame_ui::app::App>::on_shortcut(app, key, modifiers)
    }

    fn ctrl() -> KeyModifiers {
        KeyModifiers {
            control: true,
            ..Default::default()
        }
    }

    /// App on the MIDI screen with one track holding `pitches` at
    /// beats 0, 1, 2, ...; returns the app, its engine and the track.
    fn app_with_notes(pitches: &[u8]) -> (HirariAmeApp, Rc<HirariCore>, u32) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let duration = core.beats_to_samples(0.5);
        for (index, pitch) in pitches.iter().enumerate() {
            core.set_midi_note(
                track,
                *pitch,
                100,
                core.beats_to_samples(index as f64),
                duration,
            );
        }
        // Leak the context so the app's states outlive this helper;
        // the states are reference-counted cells, so this is the same
        // lifetime the harness tests get from their local context.
        std::mem::forget(context);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        assert_eq!(app.piano_notes.get().len(), pitches.len());
        (app, core, track)
    }

    fn note_index(app: &HirariAmeApp, pitch: u8) -> usize {
        app.piano_notes
            .get()
            .iter()
            .position(|note| note.pitch == pitch)
            .expect("seeded note must be mirrored")
    }

    fn engine_pitches(core: &HirariCore) -> Vec<u8> {
        let mut pitches: Vec<u8> = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .map(|note| note.pitch)
        .collect();
        pitches.sort_unstable();
        pitches
    }

    fn alt() -> KeyModifiers {
        KeyModifiers {
            alt: true,
            ..Default::default()
        }
    }

    fn engine_length_by_pitch(core: &HirariCore, pitch: u8) -> f32 {
        parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .find(|note| note.pitch == pitch)
        .expect("seeded note must exist in the engine")
        .length_beats
    }

    fn assert_length(core: &HirariCore, pitch: u8, expected: f32) {
        let actual = engine_length_by_pitch(core, pitch);
        assert!(
            (actual - expected).abs() < 0.001,
            "pitch {pitch} length must be {expected} beats, got {actual}"
        );
    }

    #[test]
    fn tool_keys_set_arrange_tool_and_auto_mode() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());

        assert!(press(&mut app, "6", KeyModifiers::default()));
        assert_eq!(app.arrange_tool.get(), 5);
        assert!(app.auto_mode.get());

        assert!(press(&mut app, "1", KeyModifiers::default()));
        assert_eq!(app.arrange_tool.get(), 0);
        assert!(!app.auto_mode.get());

        assert!(press(&mut app, "9", KeyModifiers::default()));
        assert_eq!(app.arrange_tool.get(), 8);
        assert!(!app.auto_mode.get());

        // Ctrl+digit is not a tool key: the control guard refuses it.
        assert!(!press(&mut app, "2", ctrl()));
        assert_eq!(app.arrange_tool.get(), 8);
    }

    #[test]
    fn piano_delete_removes_selected_notes_and_respects_lock() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);
        let primary = note_index(&app, 64);
        let extra = note_index(&app, 72);
        app.selected_note.set(Some(primary));
        app.selected_notes.set(vec![extra]);

        // Locked: refused on the feedback line, notes untouched.
        app.arrange_locked.set(true);
        assert!(press(&mut app, "Named(Delete)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![60, 64, 72]);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );

        app.arrange_locked.set(false);
        assert!(press(&mut app, "Named(Backspace)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![60]);
        assert_eq!(app.selected_note.get(), None);
        assert!(app.selected_notes.get().is_empty());
    }

    #[test]
    fn ctrl_a_selects_all_notes_then_all_clips() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);

        assert!(press(&mut app, "a", ctrl()));
        assert_eq!(app.selected_notes.get(), vec![0, 1, 2]);

        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let total_clips: usize = app.tracks.get().iter().map(|track| track.clips.len()).sum();
        assert!(total_clips > 0);
        assert!(press(&mut app, "a", ctrl()));
        assert_eq!(app.selected_clips.get().len(), total_clips);
    }

    #[test]
    fn up_down_transpose_selected_note_by_semitone_and_octave() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));

        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![61, 64]);

        let shift_up = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", shift_up));
        assert_eq!(engine_pitches(&core), vec![64, 73]);

        assert!(press(&mut app, "Named(Down)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![64, 72]);
    }

    #[test]
    fn ctrl_shift_arrows_nudge_selected_notes_by_a_snap_step() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![0, 1]);
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        let starts_before: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.start_beat)
            .collect();
        assert!(press(&mut app, "Named(Right)", ctrl_shift));
        let starts_after: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.start_beat)
            .collect();
        assert_eq!(app.status.get(), "2 NOTES NUDGED +0.25 BEATS");
        assert!(
            (starts_after[0] - (starts_before[0] + 0.25)).abs() < 0.001
                && (starts_after[1] - (starts_before[1] + 0.25)).abs() < 0.001,
            "both selected notes move one 16th right: {starts_before:?} -> {starts_after:?}"
        );
        assert!(press(&mut app, "Named(Left)", ctrl_shift));
        let starts_back: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.start_beat)
            .collect();
        assert!(
            (starts_back[0] - starts_before[0]).abs() < 0.001
                && (starts_back[1] - starts_before[1]).abs() < 0.001,
            "left nudge returns to the original starts"
        );
    }

    #[test]
    fn ctrl_e_splits_selected_notes_at_playhead() {
        let (mut app, core, track) = app_with_notes(&[60]);
        app.selected_note.set(Some(0));
        app.playhead_beats.set(0.25);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "e", ctrl));
        let notes = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .into_iter()
        .filter(|note| note.track_id == track)
        .count();
        assert_eq!(notes, 2, "Ctrl+E splits the selected note into two halves");
        assert!(app.status.get().starts_with("NOTE SPLIT AT 0.25 BEATS"));
        assert_eq!(app.piano_notes.get().len(), 2);
    }

    #[test]
    fn j_extends_selected_notes_to_the_next_same_pitch_note() {
        let (mut app, _core, _track) = app_with_notes(&[60, 60]);
        app.selected_note.set(Some(0));
        let before = app.piano_notes.get()[0].length_beats;
        assert!(press(&mut app, "j", KeyModifiers::default()));
        assert_eq!(app.status.get(), "LEGATO APPLIED");
        let after = app.piano_notes.get()[0].length_beats;
        assert!(
            after > before + 0.4,
            "legato extends the first note to the next same-pitch onset: {before} -> {after}"
        );
    }

    #[test]
    fn ctrl_alt_arrows_select_adjacent_notes() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 67]);
        app.selected_note.set(None);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", ctrl_alt));
        let first = app.selected_note.get().expect("first note selected");
        assert_eq!(app.piano_notes.get()[first].pitch, 60);
        assert!(
            app.status.get().starts_with("NOTE SELECTED"),
            "note selection reports the note: {}",
            app.status.get()
        );
        assert!(press(&mut app, "Named(Right)", ctrl_alt));
        let second = app.selected_note.get().expect("second note selected");
        assert_eq!(app.piano_notes.get()[second].pitch, 64);
        assert!(app.selected_notes.get().is_empty());
        assert!(press(&mut app, "Named(Left)", ctrl_alt));
        assert_eq!(app.selected_note.get(), Some(first));
    }

    #[test]
    fn ctrl_alt_l_cycles_the_midi_controller_lane() {
        use crate::ameui::shell::draw_piano::{
            piano_controller_lane, set_piano_controller_lane, PianoControllerLane,
        };
        let (mut app, _core, _track) = app_with_notes(&[60]);
        set_piano_controller_lane(PianoControllerLane::Velocity);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::PitchBend);
        assert_eq!(app.status.get(), "CONTROLLER LANE PITCHBEND");
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::Mod);
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::Expression);
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::Sustain);
        assert_eq!(app.status.get(), "CONTROLLER LANE SUSTAIN");
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::Volume);
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::Pan);
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::NoteExpression);
        assert!(press(&mut app, "l", ctrl_alt));
        assert_eq!(piano_controller_lane(), PianoControllerLane::Velocity);
        assert_eq!(app.status.get(), "CONTROLLER LANE VELOCITY");
    }

    #[test]
    fn ctrl_shift_up_down_adjusts_velocity_in_tens() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.selected_note.set(Some(0));
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", ctrl_shift));
        assert_eq!(app.piano_notes.get()[0].velocity, 110);
        assert_eq!(app.status.get(), "NOTE VELOCITY 110");
        assert!(press(&mut app, "Named(Down)", ctrl_shift));
        assert_eq!(app.piano_notes.get()[0].velocity, 100);
        assert_eq!(app.status.get(), "NOTE VELOCITY 100");
    }

    #[test]
    fn shift_q_quantizes_every_selected_note_start() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        app.arrange_snap_division.set(16.0);
        let mut notes = app.piano_notes.get();
        notes[0].start_beat = 0.13;
        notes[1].start_beat = 1.13;
        app.piano_notes.set(notes);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1]);
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "q", shift));
        assert_eq!(app.status.get(), "2 NOTES QUANTIZED");
        let starts: Vec<f32> = app
            .piano_notes
            .get()
            .iter()
            .map(|note| note.start_beat)
            .collect();
        assert!(
            (starts[0] - 0.25).abs() < 0.001 && (starts[1] - 1.25).abs() < 0.001,
            "both selected note starts snap to the 16th grid: {starts:?}"
        );
        assert!(app.selected_note.get().is_some());
        assert_eq!(app.selected_notes.get().len(), 1);
    }

    #[test]
    fn ctrl_shift_q_quantizes_note_ends() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.arrange_snap_division.set(16.0);
        let mut notes = app.piano_notes.get();
        notes[0].length_beats = 0.6;
        app.piano_notes.set(notes);
        app.selected_note.set(Some(0));
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "q", ctrl_shift));
        assert_eq!(app.status.get(), "NOTE END QUANTIZED");
        let length = app.piano_notes.get()[0].length_beats;
        assert!(
            (length - 0.5).abs() < 0.001,
            "0.6-beat end snaps to the 16th grid at 0.5: {length}"
        );
    }

    #[test]
    fn ctrl_alt_a_selects_only_the_current_track_content() {
        let (mut app, core, track_a) = app_with_notes(&[60, 64]);
        let track_b = core.add_midi_track();
        assert_ne!(track_b, 0);
        core.set_midi_note(
            track_b,
            67,
            100,
            core.beats_to_samples(0.0),
            core.beats_to_samples(1.0),
        );
        app.refresh_arrange_state(&core);
        app.piano_track.set(track_a);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "a", ctrl_alt));
        assert_eq!(app.status.get(), "2 NOTES SELECTED");
        assert!(
            app.selected_notes
                .get()
                .iter()
                .all(|index| app.piano_notes.get()[*index].track_id == track_a),
            "Ctrl+Alt+A selects only notes on the current track"
        );
        app.workspace_screen.set("ARRANGE".to_owned());
        app.selected_clip.set(None);
        app.selected_clips.set(Vec::new());
        assert!(press(&mut app, "a", ctrl_alt));
        assert!(
            app.selected_clips
                .get()
                .iter()
                .all(|(track_id, _)| *track_id == track_a),
            "Ctrl+Alt+A selects only clips on the selected track: {:?}",
            app.selected_clips.get()
        );
        assert!(app
            .selected_clip
            .get()
            .is_none_or(|(track_id, _)| track_id == track_a));
    }

    #[test]
    fn ctrl_alt_shift_arrows_extend_note_selection() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 67]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(Vec::new());
        let extend = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", extend));
        let second = app.selected_note.get().expect("primary moved");
        assert_eq!(app.piano_notes.get()[second].pitch, 64);
        assert_eq!(app.selected_notes.get(), vec![0]);
        assert!(app.status.get().ends_with("2 SELECTED"));
        assert!(press(&mut app, "Named(Right)", extend));
        let third = app.selected_note.get().expect("primary moved again");
        assert_eq!(app.piano_notes.get()[third].pitch, 67);
        assert_eq!(app.selected_notes.get(), vec![0, 1]);
        assert!(app.status.get().ends_with("3 SELECTED"));
    }

    #[test]
    fn alt_shift_arrows_reset_mixer_volume_and_pan() {
        let (mut app, core, track) = app_with_notes(&[60]);
        assert!(core.set_volume(track, 0.5));
        assert!(core.set_pan(track, 0.5));
        app.refresh_arrange_state(&core);
        app.workspace_screen.set("MIXER".to_owned());
        app.piano_track.set(track);
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", alt_shift));
        assert_eq!(app.status.get(), "TRACK VOLUME 1.00");
        assert!(
            app.tracks.with(
                |tracks| tracks
                    .iter()
                    .find(|t| t.id == track)
                    .is_some_and(|t| (t.volume - 1.0).abs() < 1.0e-4)
            ),
            "Alt+Shift+Up resets the selected track volume to unity"
        );
        assert!(press(&mut app, "Named(Left)", alt_shift));
        assert_eq!(app.status.get(), "TRACK PAN +0.00");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.pan.abs() < 1.0e-4)),
            "Alt+Shift+Left centers the selected track pan"
        );
    }

    #[test]
    fn escape_clears_midi_selection() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![0, 1]);
        assert!(press(&mut app, "Named(Escape)", KeyModifiers::default()));
        assert_eq!(app.selected_note.get(), None);
        assert!(app.selected_notes.get().is_empty());
        assert_eq!(app.status.get(), "SELECTION CLEARED");
    }

    #[test]
    fn ctrl_alt_shift_l_clears_the_controller_lane() {
        use crate::ameui::shell::draw_piano::{
            piano_controller_lane, set_piano_controller_lane, PianoControllerLane,
        };
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        let (mut app, core, track) = app_with_notes(&[60]);
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Mod);
        let event = ClipControllerEventContract {
            track_id: track,
            region_id: 0,
            kind: ClipControllerKind::Cc { number: 1 },
            sample: core.beats_to_samples(0.0),
            value: 64,
        };
        assert!(core.set_clip_controller_events(
            track,
            0,
            ClipControllerKind::Cc { number: 1 },
            vec![event],
        ));
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "l", ctrl_alt_shift));
        assert_eq!(app.status.get(), "MOD CC1 CLEARED (not undoable): 0 POINTS");
        assert!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::Cc { number: 1 })
                .is_empty(),
            "Ctrl+Alt+Shift+L clears the selected controller lane"
        );
        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn ctrl_alt_shift_p_selects_same_pitch_notes() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 60]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(Vec::new());
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "p", ctrl_alt_shift));
        assert_eq!(app.status.get(), "2 NOTES OF PITCH 60 SELECTED");
        assert_eq!(app.selected_notes.get(), vec![0, 2]);
    }

    #[test]
    fn ctrl_alt_shift_c_selects_notes_in_the_cycle() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 67]);
        app.cycle_start_beats.set(0.5);
        app.cycle_end_beats.set(2.5);
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "c", ctrl_alt_shift));
        assert_eq!(app.status.get(), "2 NOTES IN CYCLE");
        assert_eq!(app.selected_notes.get(), vec![1, 2]);
        assert_eq!(app.selected_note.get(), Some(1));
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(0.0);
        assert!(press(&mut app, "c", ctrl_alt_shift));
        assert_eq!(app.status.get(), "NO CYCLE RANGE");
    }

    #[test]
    fn ctrl_shift_a_selects_notes_from_the_playhead() {
        let (mut app, _core, _track) = app_with_notes(&[60, 64, 67]);
        app.playhead_beats.set(1.5);
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "a", ctrl_shift));
        assert_eq!(app.status.get(), "1 NOTES SELECTED FROM PLAYHEAD");
        assert_eq!(app.selected_notes.get(), vec![2]);
        app.playhead_beats.set(0.0);
        assert!(press(&mut app, "a", ctrl_shift));
        assert_eq!(app.status.get(), "3 NOTES SELECTED FROM PLAYHEAD");
    }

    #[test]
    fn ctrl_alt_shift_q_cycles_quantize_strength() {
        let (mut app, _core, _track) = app_with_notes(&[60]);
        app.quantize_strength.set(0);
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "q", ctrl_alt_shift));
        assert_eq!(app.status.get(), "QUANTIZE STRENGTH 75%");
        assert_eq!(app.quantize_strength.get(), 1);
        assert!(press(&mut app, "q", ctrl_alt_shift));
        assert_eq!(app.status.get(), "QUANTIZE STRENGTH 50%");
        assert!(press(&mut app, "q", ctrl_alt_shift));
        assert_eq!(app.status.get(), "QUANTIZE STRENGTH 25%");
        assert!(press(&mut app, "q", ctrl_alt_shift));
        assert_eq!(app.status.get(), "QUANTIZE STRENGTH 100%");
        assert_eq!(app.quantize_strength.get(), 0);
    }

    #[test]
    fn ctrl_alt_shift_arrows_reorder_the_selected_track_with_undo() {
        let (mut app, core, track_a) = app_with_notes(&[60]);
        let track_b = core.add_audio_track();
        let track_c = core.add_audio_track();
        assert_ne!(track_b, 0);
        assert_ne!(track_c, 0);
        app.refresh_arrange_state(&core);
        let order = |app: &HirariAmeApp| -> Vec<u32> {
            app.tracks.get().iter().map(|track| track.id).collect()
        };
        let index = |app: &HirariAmeApp, id: u32| {
            app.tracks
                .get()
                .iter()
                .position(|track| track.id == id)
                .expect("track present")
        };
        let start = order(&app);
        app.piano_track.set(track_b);
        app.workspace_screen.set("ARRANGE".to_owned());
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        let moved = index(&app, track_b) - 1;
        assert!(press(&mut app, "Named(Up)", ctrl_alt_shift));
        assert_eq!(app.status.get(), "TRACK MOVED UP");
        assert_eq!(
            index(&app, track_b),
            moved,
            "selected track moved up one slot"
        );
        assert_eq!(
            app.piano_track.get(),
            track_b,
            "selection follows the track id"
        );
        assert_ne!(order(&app), start);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(order(&app), start, "undo restores the previous track order");
        core.redo();
        app.refresh_arrange_state(&core);
        assert_eq!(index(&app, track_b), moved, "redo reapplies the reorder");
        let before_down = index(&app, track_b);
        assert!(press(&mut app, "Named(Down)", ctrl_alt_shift));
        assert_eq!(app.status.get(), "TRACK MOVED DOWN");
        assert_eq!(index(&app, track_b), before_down + 1);
        app.on_event(&ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("ctx.track.move_up.{track_b}"),
            value: None,
        });
        assert_eq!(app.status.get(), "TRACK MOVED UP");
        assert_eq!(index(&app, track_b), before_down);
        app.on_event(&ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("ctx.track.move_down.{track_b}"),
            value: None,
        });
        assert_eq!(app.status.get(), "TRACK MOVED DOWN");
        assert_eq!(index(&app, track_b), before_down + 1);
        let _ = track_a;
    }

    #[test]
    fn up_down_transposes_every_selected_note() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 67]);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![2]);
        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(engine_pitches(&core), vec![61, 64, 68]);
        assert_eq!(app.status.get(), "2 NOTES TRANSPOSED +1");
        assert_eq!(app.selected_notes.get().len(), 1);
        assert!(app.selected_note.get().is_some());
        assert!(press(
            &mut app,
            "Named(Up)",
            KeyModifiers {
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(engine_pitches(&core), vec![64, 73, 80]);
        assert_eq!(app.status.get(), "2 NOTES TRANSPOSED +12");
    }

    #[test]
    fn shift_i_o_set_the_cycle_locators_at_the_playhead() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        app.workspace_screen.set("ARRANGE".to_owned());
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        app.playhead_beats.set(2.0);
        assert!(press(&mut app, "i", shift));
        assert!((app.cycle_start_beats.get() - 2.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 6.0).abs() < 0.01);
        assert_eq!(core.cycle_start_sample(), core.beats_to_samples(2.0));
        assert_eq!(app.status.get(), "CYCLE RANGE 2.00–6.00");
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "o", shift));
        assert!((app.cycle_start_beats.get() - 2.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 8.0).abs() < 0.01);
        assert_eq!(app.status.get(), "CYCLE RANGE 2.00–8.00");
        assert!(app.loop_enabled.get());
        app.playhead_beats.set(0.5);
        assert!(press(&mut app, "o", shift));
        assert!((app.cycle_start_beats.get() - 0.0).abs() < 0.01);
        assert!((app.cycle_end_beats.get() - 0.5).abs() < 0.01);
        assert_eq!(app.status.get(), "CYCLE RANGE 0.00–0.50");
    }

    fn ctrl_alt_shift_combo() -> KeyModifiers {
        KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        }
    }
