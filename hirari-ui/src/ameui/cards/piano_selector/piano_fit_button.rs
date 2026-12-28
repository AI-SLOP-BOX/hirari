    use super::*;

    #[test]
    fn fit_button_frames_the_selected_track_notes() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        core.set_midi_note(track, 60, 100, start, core.beats_to_samples(1.5));
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        crate::ameui::shell::draw_piano::piano_view_step_zoom(false);
        crate::ameui::shell::draw_piano::piano_view_step_zoom(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1200,
            },
        )
        .unwrap();
        let fit = harness
            .find_button_by_action("piano.zoom_fit")
            .expect("FIT button must paint in the piano window header");
        assert!(harness.click_button(fit).unwrap());
        let view = crate::ameui::shell::draw_piano::piano_view_snapshot();
        assert_eq!(view.window_beats, 4.0);
        assert!(!view.follow);
        assert_eq!(view.manual_start, Some(0.0));
        let status = harness.app().status.get();
        assert!(
            status.starts_with("PIANO FIT 0.0-1.5"),
            "fit must report the framed range, got {status:?}"
        );
        // Leave the shared thread-local back at its default 16-beat window.
        crate::ameui::shell::draw_piano::piano_view_cycle_zoom();
        crate::ameui::shell::draw_piano::piano_view_cycle_zoom();
    }
