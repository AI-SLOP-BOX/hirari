

    #[test]
    fn master_card_paints_preset_row_and_rejects_unmeasured_click() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));
                app.workspace_screen.set("MASTER".to_owned());
                app.show_genesis.set(false);
                app.show_spectrum.set(false);
                app.show_control_room.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 900,
                    },
                )
                .unwrap();
                for preset in LoudnessPreset::ALL {
                    let action = format!("loudness_preset.{}", preset.id());
                    assert!(
                        harness.find_button_by_action(&action).is_some(),
                        "{action} must paint on the MASTER screen at 1600x900"
                    );
                }
                // Headless silence measures no loudness, so the real
                // click path refuses and leaves the gain at unity.
                let button = harness
                    .find_button_by_action("loudness_preset.streaming")
                    .expect("Streaming preset button must paint");
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "LOUDNESS PRESET FAILED");
                assert!(
                    harness
                        .app()
                        .transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("no measured loudness")),
                    "{:?}",
                    harness.app().transport_feedback.get()
                );
                assert_eq!(core.master_gain(), 1.0);
                assert_eq!(selected_loudness_preset(), None);
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }
