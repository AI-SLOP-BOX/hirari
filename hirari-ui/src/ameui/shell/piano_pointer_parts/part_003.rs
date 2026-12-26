
    use super::*;

    fn pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
        CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: Some(ame_ui::event::PointerButton::Primary),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        }
    }

    #[test]
    fn piano_hover_tracks_note_under_idle_pointer() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 60, 100, 0, core.beats_to_samples(1.0));
        app.piano_track.set(track);
        let geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_geometry = geometry;
        app.piano_canvas_height = 200.0;
        app.refresh_arrange_state(&core);
        assert!(
            !app.piano_notes.get().is_empty(),
            "seeded MIDI note must mirror into the piano roll"
        );
        let hover_event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let y = f64::from(geometry.y_for_pitch(60)) + 5.0;
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Moved, 5.0, y)));
        assert_eq!(
            app.piano_hover_note.get(),
            Some(0),
            "Moved over a note must record its index"
        );
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Leave, 0.0, 0.0)));
        assert_eq!(app.piano_hover_note.get(), None);
    }

    #[test]
    fn piano_hover_tracks_velocity_bar_in_controller_lane() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 60, 100, 0, core.beats_to_samples(2.0));
        app.piano_track.set(track);
        let geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_geometry = geometry;
        app.piano_canvas_height = 200.0;
        set_piano_controller_lane(PianoControllerLane::Velocity);
        app.refresh_arrange_state(&core);
        let bar_x = app
            .piano_notes
            .get()
            .first()
            .map(|note| f64::from(geometry.x_for_beat(note.start_beat)))
            .expect("seeded note mirrors into the piano roll");
        let hover_event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let lane_y = 195.0;
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Moved, bar_x + 2.0, lane_y)));
        assert_eq!(app.piano_hover_note.get(), Some(0));
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Moved, bar_x + 40.0, lane_y)));
        assert_eq!(app.piano_hover_note.get(), None);
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Moved, bar_x, lane_y)));
        assert_eq!(app.piano_hover_note.get(), Some(0));
        assert!(app.on_piano_pointer(hover_event(CanvasPointerPhase::Leave, 0.0, 0.0)));
        assert_eq!(app.piano_hover_note.get(), None);
    }

    #[test]
    fn piano_hover_tracks_controller_lane_event_point() {
        use crate::ameui::shell::draw_piano::{controller_lane_y, set_piano_controller_lane};
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_canvas_height = 200.0;
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::PitchBend);
        let bend = |beat: f64, value: i32| ClipControllerEventContract {
            track_id: track,
            region_id: 0,
            kind: ClipControllerKind::PitchBend,
            sample: core.beats_to_samples(beat),
            value,
        };
        assert!(core.set_clip_controller_events(
            track,
            0,
            ClipControllerKind::PitchBend,
            vec![bend(0.0, 0), bend(5.0, 8_191)],
        ));
        let event_x = f64::from(app.piano_geometry.x_for_beat(5.0));
        let event_y = f64::from(controller_lane_y(
            200.0,
            PianoControllerLane::PitchBend,
            8_191,
        ));
        let hover = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        assert!(app.on_piano_pointer(hover(CanvasPointerPhase::Moved, event_x, event_y)));
        assert_eq!(app.piano_hover_controller.get(), Some(1));
        assert_eq!(app.piano_hover_note.get(), None);
        assert!(app.on_piano_pointer(hover(CanvasPointerPhase::Moved, event_x - 40.0, event_y)));
        assert_eq!(app.piano_hover_controller.get(), None);
        assert!(app.on_piano_pointer(hover(CanvasPointerPhase::Moved, event_x, event_y)));
        assert_eq!(app.piano_hover_controller.get(), Some(1));
        assert!(app.on_piano_pointer(hover(CanvasPointerPhase::Leave, 0.0, 0.0)));
        assert_eq!(app.piano_hover_controller.get(), None);
        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn moved_pointer_bumps_piano_scene_revision_without_a_poll() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let revision_before = app.piano_scene_revision.get();
        let counter_before = app.dirty_piano.get().1;

        // A bare Moved (no edit in flight) still runs the entry
        // lockstep bump: counter and scene revision move together,
        // with no poll in between.
        let _handled = app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 10.0, 20.0));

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
    fn controller_lane_drag_commits_on_release_and_cancel_discards() {
        use hirari_core_bridge::project_contracts::ClipControllerKind;
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        // 10px per beat; the 200px canvas puts the lane at y>160 with
        // its span at y=164..=196 (bend center 180).
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_canvas_height = 200.0;
        let lane_before = piano_controller_lane();
        crate::ameui::shell::draw_piano::set_piano_controller_lane(PianoControllerLane::PitchBend);

        // Stroke: center (beat 0) -> lane top (beat 5) -> lane bottom
        // (beat 10). Nothing reaches the core lane until release.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 0.0, 180.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 50.0, 164.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 100.0, 196.0)));
        assert!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                .is_empty(),
            "the stroke is preview-only until release commits it"
        );
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 100.0, 196.0)));

        let events = core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend);
        assert!(!events.is_empty(), "release must commit the stroke points");
        assert!(
            core.clip_controller_events_json().contains("pitch_bend"),
            "the committed lane must serialize into the core lane JSON"
        );
        let at_beat = |beat: f64| {
            events
                .iter()
                .find(|event| (core.samples_to_beats(event.sample) - beat).abs() < 0.01)
        };
        assert_eq!(
            at_beat(0.0).map(|event| event.value),
            Some(0),
            "beat 0 was drawn at bend center"
        );
        assert_eq!(
            at_beat(5.0).map(|event| event.value),
            Some(8191),
            "beat 5 was drawn at the lane top"
        );
        assert_eq!(
            at_beat(10.0).map(|event| event.value),
            Some(-8192),
            "beat 10 was drawn at the lane bottom"
        );
        // Honest feedback: kind + point count, explicitly not undoable.
        let status = app.status.get();
        assert!(
            status.starts_with("PITCHBEND APPLIED (not undoable):"),
            "commit feedback must name the lane and disclaim undo: {status:?}"
        );
        assert!(
            crate::ameui::shell::draw_piano::piano_controller_drag_snapshot().is_none(),
            "the drag state must clear on release"
        );

        // A second stroke that is cancelled must not touch the lane.
        let committed = events.len();
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 0.0, 180.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 20.0, 164.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Cancelled, 20.0, 164.0)));
        assert_eq!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                .len(),
            committed,
            "a cancelled stroke must discard its preview uncommitted"
        );
        assert!(crate::ameui::shell::draw_piano::piano_controller_drag_snapshot().is_none());

        crate::ameui::shell::draw_piano::set_piano_controller_lane(lane_before);
    }

    /// App on the piano roll with three notes (beats 1/2/3, velocities
    /// 90/80/70) at 10px per beat on a 200px canvas (velocity lane
    /// span y=164..=196), mirroring the controller-lane test setup.
    fn velocity_test_app() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        for (pitch, velocity, beat) in [(60u8, 90u8, 1.0), (64, 80, 2.0), (67, 70, 3.0)] {
            let start = core.beats_to_samples(beat);
            core.set_midi_note(track, pitch, velocity, start, core.beats_to_samples(0.5));
        }
        // Leak the context so the app's states outlive this helper
        // (the `app_with_notes` precedent in the keyboard tests).
        std::mem::forget(context);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_canvas_height = 200.0;
        (app, core, track)
    }

    fn engine_velocities(core: &HirariCore) -> Vec<u8> {
        parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        })
        .iter()
        .map(|note| note.velocity)
        .collect()
    }

    fn mirror_velocities(app: &HirariAmeApp) -> Vec<u8> {
        app.piano_notes
            .get()
            .iter()
            .map(|note| note.velocity)
            .collect()
    }

    #[test]
    fn velocity_lane_drag_paints_live_and_commits_as_one_undo_step() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);

        // Press the beat-1 bar at y=188 (velocity 32): the mirror
        // previews live, the engine stays untouched, and the status
        // names the live value.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert_eq!(mirror_velocities(&app), vec![32, 80, 70]);
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);
        assert_eq!(app.status.get(), "VELOCITY 32");
        assert_eq!(app.selected_note.get(), Some(0));

        // Dragging across to the lane top (y=164, velocity 127)
        // paints every bar the segment passes, the starting bar
        // included (the classic key-editor paint); a vertical-only
        // move then rides the last bar down to velocity 64 at y=180.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 30.0, 164.0)));
        assert_eq!(mirror_velocities(&app), vec![127, 127, 127]);
        assert_eq!(app.status.get(), "VELOCITY 127");
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 30.0, 180.0)));
        assert_eq!(mirror_velocities(&app), vec![127, 127, 64]);
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);

        // Release commits the whole paint as one note-list replace:
        // a single undo restores every velocity, redo replays them.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 30.0, 180.0)));
        assert!(app.piano_velocity_drag.is_none());
        assert_eq!(engine_velocities(&core), vec![127, 127, 64]);
        core.undo();
        assert_eq!(
            engine_velocities(&core),
            vec![90, 80, 70],
            "one undo must revert the whole velocity paint"
        );
        core.redo();
        assert_eq!(engine_velocities(&core), vec![127, 127, 64]);

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_drag_to_lane_bottom_clamps_to_one() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);

        // The lane floor maps to raw 0; note velocities live in
        // 1..=127 (the VEL- button clamp), so the live preview and
        // the commit both read 1 instead of the bar vanishing at 0.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 10.0, 196.0)));
        assert_eq!(mirror_velocities(&app)[0], 1);
        assert_eq!(app.status.get(), "VELOCITY 1");
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, 196.0)));
        assert_eq!(engine_velocities(&core), vec![1, 80, 70]);

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_click_without_change_mints_no_undo_entry() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        let top_before = core.undo_top_name();

        // Press the beat-1 bar exactly at its current velocity (90)
        // and release without moving: nothing changed, so no undo
        // entry may be minted for the click.
        let y = f64::from(crate::ameui::shell::draw_piano::lane_y_for_velocity(
            200.0, 90,
        ));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, y)));
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, y)));
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);
        assert_eq!(
            core.undo_top_name(),
            top_before,
            "a no-change velocity click must not push an undo entry"
        );

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_top_is_reachable_on_press_at_small_canvas_height() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        // 60px canvas: the lane scales to 24px (divider y=36, span
        // y=40..=56). Before the unification the mapping still used the
        // 40px lane, so velocity 127 painted at y=24 — above the
        // divider, in the note grid — and no press inside the painted
        // lane could reach it.
        app.piano_canvas_height = 60.0;
        let rect = piano_lane_rect(60.0);
        assert_eq!((rect.top, rect.span_top, rect.travel), (36.0, 40.0, 16.0));

        // Press the beat-1 bar exactly at the lane cap painted for
        // velocity 127: the Down gate (`y > lane_top`) passes and the
        // live preview plus status read 127.
        let cap_y = f64::from(rect.span_top);
        assert!(cap_y > f64::from(rect.top), "the cap clears the Down gate");
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, cap_y,)));
        assert_eq!(mirror_velocities(&app), vec![127, 80, 70]);
        assert_eq!(app.status.get(), "VELOCITY 127");
        assert!(app.piano_velocity_drag.is_some());

        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, cap_y)));
        assert_eq!(engine_velocities(&core), vec![127, 80, 70]);

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_cancel_discards_preview_and_lock_blocks_the_lane() {
        let (mut app, core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);

        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 20.0, 164.0)));
        assert_eq!(mirror_velocities(&app), vec![127, 127, 70]);
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Cancelled, 20.0, 164.0)));
        assert!(app.piano_velocity_drag.is_none());
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);

        // The arrange lock holds the lane too: press selects nothing
        // and arms no drag.
        app.arrange_locked.set(true);
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert!(app.piano_velocity_drag.is_none());
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_release_without_core_reports_instead_of_silently_swallowing() {
        let (mut app, _core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        // Engine-init-failed run mode: the roll still paints and the
        // lane still previews in the mirror, so the release commit
        // must report on the feedback line a core-present refusal
        // uses instead of silently swallowing the edit (the
        // controller-lane commit reports a missing core the same way).
        app.core = None;
        app.transport_feedback.set(None);

        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert_eq!(mirror_velocities(&app), vec![32, 80, 70]);
        assert_eq!(
            app.transport_feedback.get(),
            None,
            "the press is a preview only; the report belongs to the release"
        );

        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, 188.0)));
        assert!(app.piano_velocity_drag.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("MIDI edit FAILED")
        );

        // A click exactly at the pressed bar's current velocity also
        // reports: without a core there is no engine list to prove
        // the release a no-change, unlike the core-present skip.
        app.transport_feedback.set(None);
        let y = f64::from(crate::ameui::shell::draw_piano::lane_y_for_velocity(
            200.0, 32,
        ));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, y)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 10.0, y)));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("MIDI edit FAILED")
        );

        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn previews_velocity_lane_drag() {
        let Ok(output) = std::env::var("HIRARI_VELOCITY_SHOT") else {
            return;
        };
        let (mut app, _core, _track) = velocity_test_app();
        let lane_before = piano_controller_lane();
        set_piano_controller_lane(PianoControllerLane::Velocity);
        app.workspace_screen.set("MIDI".to_owned());
        app.screen_fade_from.set("MIDI".to_owned());
        app.screen_fade.set(1.0);

        // Mid-drag at velocity 127 across the first two bars: the
        // lane label and status carry the live value while the
        // painted bars preview in the mirror.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, 188.0)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 20.0, 164.0)));
        assert_eq!(app.status.get(), "VELOCITY 127");
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        harness.app_mut().screen_fade.set(1.0);
        let _ = harness.advance_time_by(std::time::Duration::from_millis(220));
        let _ = harness.refresh();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn note_expression_lane_drag_commits_on_release_and_cancel_discards() {
        use crate::ameui::shell::draw_piano::{
            lane_y_for_note_expression, piano_note_expression_drag_snapshot,
            set_piano_controller_lane, set_piano_note_expression_parameter,
        };
        use hirari_core_bridge::mpe::NoteExpressionParameter;
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(8.0) - start;
        core.set_midi_note(track, 60, 100, start, length);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        app.selected_note.set(Some(0));
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        app.piano_canvas_height = 200.0;
        set_piano_controller_lane(PianoControllerLane::NoteExpression);
        set_piano_note_expression_parameter(NoteExpressionParameter::Timbre);

        let center = f64::from(lane_y_for_note_expression(200.0, 0.0));
        let top = f64::from(lane_y_for_note_expression(200.0, 1.0));
        let bottom = f64::from(lane_y_for_note_expression(200.0, -1.0));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 0.0, center)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 20.0, top)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 40.0, bottom)));
        assert_eq!(
            core.midi_note_expression_json(track, start, 60),
            "[]",
            "the stroke is preview-only until release commits it"
        );
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 40.0, bottom)));

        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        assert_eq!(curves[0]["parameter"], serde_json::json!("timbre"));
        let points = curves[0]["points"].as_array().expect("points");
        assert_eq!(points.len(), 3);
        assert_eq!(points[0]["offset_samples"], 0);
        assert_eq!(points[0]["value"].as_f64(), Some(0.0));
        assert_eq!(points[1]["offset_samples"], core.beats_to_samples(2.0));
        let up = points[1]["value"].as_f64().expect("value");
        assert!((up - 1.0).abs() < 1.0e-5, "drawn at the lane top: {up}");
        assert_eq!(points[2]["offset_samples"], core.beats_to_samples(4.0));
        let down = points[2]["value"].as_f64().expect("value");
        assert!(
            (down + 1.0).abs() < 1.0e-5,
            "drawn at the lane bottom: {down}"
        );
        assert_eq!(app.status.get(), "NOTE EXPRESSION 3 POINTS");
        assert!(
            !app.piano_notes.get()[0].note_expression.is_empty(),
            "the committed curve must mirror back into the UI note"
        );

        // A second stroke only repaints the columns it crosses: points
        // outside its span keep their committed values.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 10.0, top)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 30.0, center)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 30.0, center)));
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        let merged: Vec<(u64, f64)> = curves[0]["points"]
            .as_array()
            .expect("points")
            .iter()
            .map(|point| {
                (
                    point["offset_samples"].as_u64().expect("offset"),
                    point["value"].as_f64().expect("value"),
                )
            })
            .collect();
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0], (0, 0.0));
        assert_eq!(merged[1].0, core.beats_to_samples(1.0));
        assert!((merged[1].1 - 1.0).abs() < 1.0e-5);
        assert_eq!(merged[2].0, core.beats_to_samples(3.0));
        assert!(merged[2].1.abs() < 1.0e-5);
        assert_eq!(merged[3].0, core.beats_to_samples(4.0));
        assert!((merged[3].1 + 1.0).abs() < 1.0e-5);
        assert_eq!(app.status.get(), "NOTE EXPRESSION 4 POINTS");

        // Right-click near a point erases it; a right-click with no point
        // nearby reports and leaves the curve alone.
        let mut erase = pointer(CanvasPointerPhase::Down, 30.0, center);
        erase.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(erase));
        assert_eq!(app.status.get(), "NOTE EXPRESSION POINT REMOVED");
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        let remaining: Vec<u64> = curves[0]["points"]
            .as_array()
            .expect("points")
            .iter()
            .map(|point| point["offset_samples"].as_u64().expect("offset"))
            .collect();
        assert_eq!(
            remaining,
            vec![0, core.beats_to_samples(1.0), core.beats_to_samples(4.0)]
        );
        let mut erase = pointer(CanvasPointerPhase::Down, 60.0, top);
        erase.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(erase));
        assert_eq!(app.status.get(), "NOTE EXPRESSION POINT NOT FOUND");
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        assert_eq!(curves[0]["points"].as_array().expect("points").len(), 3);

        // A cancelled stroke leaves the committed curve untouched.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 0.0, center)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 10.0, top)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Cancelled, 10.0, top)));
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        assert_eq!(curves[0]["points"].as_array().expect("points").len(), 3);
        assert!(piano_note_expression_drag_snapshot().is_none());

        // Shift-drag draws a straight line between the press and the
        // pointer: intermediate moves add no points, and the painted span
        // replaces the committed points inside it (columns 0 and 10 stay).
        let mut line_down = pointer(CanvasPointerPhase::Down, 20.0, top);
        line_down.modifiers.shift = true;
        assert!(app.on_piano_pointer(line_down));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 35.0, center)));
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Moved, 50.0, bottom)));
        let preview = piano_note_expression_drag_snapshot().expect("line drag must be active");
        assert_eq!(
            preview
                .points
                .iter()
                .map(|point| (point.column_x, point.value))
                .collect::<Vec<_>>(),
            vec![(20, 1.0), (50, -1.0)],
            "the line keeps only the press point and the pointer point"
        );
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Up, 50.0, bottom)));
        let curves: serde_json::Value =
            serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                .expect("expression JSON must parse");
        let line: Vec<(u64, f64)> = curves[0]["points"]
            .as_array()
            .expect("points")
            .iter()
            .map(|point| {
                (
                    point["offset_samples"].as_u64().expect("offset"),
                    point["value"].as_f64().expect("value"),
                )
            })
            .collect();
        assert_eq!(line.len(), 4);
        assert_eq!(line[0], (0, 0.0));
        assert_eq!(line[1], (core.beats_to_samples(1.0), 1.0));
        assert_eq!(line[2].0, core.beats_to_samples(2.0));
        assert!((line[2].1 - 1.0).abs() < 1.0e-5);
        assert_eq!(line[3].0, core.beats_to_samples(5.0));
        assert!((line[3].1 + 1.0).abs() < 1.0e-5);
        assert_eq!(app.status.get(), "NOTE EXPRESSION 4 POINTS");

        set_piano_controller_lane(PianoControllerLane::Velocity);
        set_piano_note_expression_parameter(NoteExpressionParameter::Timbre);
    }
