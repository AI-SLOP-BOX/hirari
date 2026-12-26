

    #[test]
    fn chord_follow_buttons_fit_inside_the_inspector_column() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        for action in [
            format!("inspector.chord_follow.{track}"),
            format!("inspector.chord_follow_apply.{track}"),
        ] {
            let button = harness
                .find_button_by_action(&action)
                .unwrap_or_else(|| panic!("{action} must paint"));
            let metrics = harness
                .layout_metrics(button)
                .unwrap_or_else(|| panic!("{action} must have layout metrics"));
            let [x, _y, width, _height] = metrics.bounds;
            assert!(
                x >= 0.0 && x + width <= 1441.0,
                "{action} must fit inside the 1440px window: {:?}",
                metrics.bounds
            );
        }
    }
