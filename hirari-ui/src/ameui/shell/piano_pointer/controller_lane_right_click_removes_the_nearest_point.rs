

    #[test]
    fn controller_lane_right_click_removes_the_nearest_point() {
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
            vec![bend(0.0, 0), bend(5.0, 8_191), bend(10.0, -8_192)],
        ));
        let top_y = f64::from(controller_lane_y(
            200.0,
            PianoControllerLane::PitchBend,
            8_191,
        ));
        let mut erase = pointer(CanvasPointerPhase::Down, 50.0, top_y);
        erase.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(erase));
        assert_eq!(app.status.get(), "CONTROLLER LANE POINT REMOVED");
        let remaining: Vec<(u64, i32)> = core
            .clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
            .into_iter()
            .map(|event| (event.sample, event.value))
            .collect();
        assert_eq!(
            remaining,
            vec![
                (core.beats_to_samples(0.0), 0),
                (core.beats_to_samples(10.0), -8_192)
            ]
        );
        let mut miss = pointer(CanvasPointerPhase::Down, 25.0, top_y);
        miss.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(miss));
        assert_eq!(app.status.get(), "CONTROLLER LANE POINT NOT FOUND");
        assert_eq!(
            core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                .len(),
            2
        );
        // A normal press still starts a stroke drag.
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Down, 60.0, top_y)));
        assert!(crate::ameui::shell::draw_piano::piano_controller_drag_snapshot().is_some());
        assert!(app.on_piano_pointer(pointer(CanvasPointerPhase::Cancelled, 60.0, top_y)));
        set_piano_controller_lane(lane_before);
    }

    #[test]
    fn velocity_lane_right_click_resets_the_nearest_note_to_default() {
        let (mut app, core, track) = velocity_test_app();
        let x = f64::from(velocity_bar_x(
            &app.piano_geometry,
            &app.piano_notes.get()[0],
        ));
        let mut reset = pointer(CanvasPointerPhase::Down, x, 180.0);
        reset.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(reset));
        assert_eq!(engine_velocities(&core), vec![100, 80, 70]);
        assert_eq!(mirror_velocities(&app), vec![100, 80, 70]);
        assert_eq!(app.status.get(), "VELOCITY RESET TO 100");
        assert!(app.piano_velocity_drag.is_none(), "no drag is armed");

        // One undo step restores the previous velocity.
        core.undo();
        assert_eq!(engine_velocities(&core), vec![90, 80, 70]);
        app.refresh_arrange_state(&core);
        assert_eq!(mirror_velocities(&app), vec![90, 80, 70]);

        // Resetting the already-default velocity reports without an edit.
        core.set_midi_note(
            track,
            60,
            100,
            core.beats_to_samples(1.0),
            core.beats_to_samples(0.5),
        );
        app.refresh_arrange_state(&core);
        let mut already = pointer(CanvasPointerPhase::Down, x, 180.0);
        already.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(app.on_piano_pointer(already));
        assert_eq!(app.status.get(), "VELOCITY 100");
    }
