

#[cfg(test)]
mod clear_lane_button_tests {
    use super::*;

    /// One audio track with two volume points, in AUTO mode on lane 0
    /// with the first point selected — the locked-click fixture for
    /// the CLEAR button (the unlocked click-through lives in
    /// `canvas_impl`'s automation gesture tests).
    fn locked_clear_fixture() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value) in [(0.0, 0.75), (2.0, 1.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, 0.0]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.show_genesis.set(false);
        app.auto_mode.set(true);
        app.auto_lane.set(0);
        app.refresh_arrange_state(&core);
        app.auto_track.set(track);
        app.auto_point.set(Some(0));
        (app, core, track)
    }

    fn volume_len(core: &HirariCore, track: u32) -> usize {
        HirariAmeApp::read_arrange_tracks(core)
            .iter()
            .find(|item| item.id == track)
            .expect("seeded track must mirror")
            .volume_automation
            .len()
    }

    #[test]
    fn clear_lane_button_click_while_locked_refuses_honestly() {
        let (app, core, track) = locked_clear_fixture();
        assert_eq!(volume_len(&core, track), 2);
        app.arrange_locked.set(true);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        // The button stays enabled while locked (disabled only on an
        // empty lane), so the click must reach the handler and be
        // refused there with feedback — never a silent dead click or
        // a false success.
        let clear = harness
            .find_button_by_action("arrange.auto_clear_lane")
            .expect("clear-lane button must paint in AUTO mode");
        assert!(harness.click_button(clear).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(
            volume_len(&core, track),
            2,
            "a locked clear must not touch the lane"
        );
        assert_eq!(
            harness.app().auto_point.get(),
            Some(0),
            "a lock refusal must retain the selection"
        );
    }

    #[test]
    fn auto_record_mode_button_reports_missing_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                // Engine-init-failed run mode: the button still
                // paints, so a missing core must report like a core
                // refusal instead of dead-clicking silently.
                app.core = None;
                app.workspace_screen.set("ARRANGE".to_owned());
                app.show_genesis.set(false);
                app.auto_mode.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1586,
                        height: 984,
                    },
                )
                .unwrap();
                harness.app().status.set("IDLE".to_owned());
                let button = harness
                    .find_button_by_action("arrange.auto_record_mode")
                    .expect("auto record mode button must paint in AUTO mode");
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "AUTO MODE REJECTED");
                assert_eq!(
                    harness.app().auto_record_mode.get(),
                    0,
                    "a missing engine must not advance the local mode"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[cfg(test)]
    mod auto_transform_tests {
        use super::*;

        fn volume_values(core: &HirariCore, track: u32) -> Vec<f32> {
            HirariAmeApp::read_arrange_tracks(core)
                .iter()
                .find(|item| item.id == track)
                .expect("track must mirror")
                .volume_automation
                .iter()
                .map(|point| point.value)
                .collect()
        }

        #[test]
        fn auto_transform_buttons_trim_scale_and_undo_the_selection() {
            let context = ame_ui::app::StateContext::default();
            let mut app = create_app(&context, None, None);
            let core = app.core.clone().expect("offline engine");
            let track = core.add_audio_track();
            assert_ne!(track, 0);
            let mut native = Vec::new();
            for (beat, value) in [(0.0f64, 0.75f32), (2.0, 1.0), (4.0, 0.5)] {
                native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value as f64, 0.0]);
            }
            assert!(core.set_automation_data(track, 0, native));
            app.workspace_screen.set("ARRANGE".to_owned());
            app.show_genesis.set(false);
            app.auto_mode.set(true);
            app.auto_lane.set(0);
            app.refresh_arrange_state(&core);
            app.auto_track.set(track);
            app.auto_point.set(Some(1));
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1900,
                    height: 984,
                },
            )
            .unwrap();

            let trim_up = harness
                .find_button_by_action("arrange.auto_trim_up")
                .expect("value up button must paint");
            assert!(harness.click_button(trim_up).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("AUTOMATION TRIM +0.05")
            );
            let values = volume_values(&core, track);
            assert!((values[1] - 1.05).abs() < 1.0e-5, "values {values:?}");
            assert!((values[0] - 0.75).abs() < 1.0e-5);
            assert!((values[2] - 0.5).abs() < 1.0e-5);
            harness.refresh().unwrap();

            // Undo restores all values, then multi-selection scaling down.
            core.undo();
            harness.app().refresh_arrange_state(&core);
            let values = volume_values(&core, track);
            assert!((values[1] - 1.0).abs() < 1.0e-5, "values {values:?}");
            harness.app().auto_point.set(Some(1));
            harness.app().auto_points.set(vec![0, 2]);
            harness.refresh().unwrap();
            let scale_down = harness
                .find_button_by_action("arrange.auto_scale_down")
                .expect("scale down button must paint");
            assert!(harness.click_button(scale_down).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("AUTOMATION SCALE 0.90x")
            );
            let values = volume_values(&core, track);
            assert!((values[0] - 0.675).abs() < 1.0e-5, "values {values:?}");
            assert!((values[1] - 0.9).abs() < 1.0e-5);
            assert!((values[2] - 0.45).abs() < 1.0e-5);
            harness.refresh().unwrap();

            // Volume lane clamps at its 0..=2 range.
            harness.app().auto_point.set(Some(1));
            harness.app().auto_points.set(Vec::new());
            harness.refresh().unwrap();
            let trim_up = harness
                .find_button_by_action("arrange.auto_trim_up")
                .expect("value up button must paint");
            for _ in 0..25 {
                assert!(harness.click_button(trim_up).unwrap());
            }
            let values = volume_values(&core, track);
            assert!((values[1] - 2.0).abs() < 1.0e-5, "values {values:?}");
        }
    }
}
