#[cfg(test)]
mod notation_break_buttons_tests {
    use super::*;

    #[test]
    fn notation_system_break_buttons_add_and_remove_at_bar() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                app.piano_track.set(track);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_notation.set(true);
                app.refresh_arrange_state(&core);
                app.measure_starts.set(vec![
                    MeasureStart { beat: 0.0, number: 1 },
                    MeasureStart { beat: 4.0, number: 2 },
                    MeasureStart { beat: 8.0, number: 3 },
                ]);
                app.playhead_beats.set(5.5);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1600,
                    },
                )
                .unwrap();
                let add = harness
                    .find_button_by_action("notation.add_system_break")
                    .expect("BRK+ button must paint");
                assert!(harness.click_button(add).unwrap());
                harness.refresh().unwrap();
                assert_eq!(harness.app().status.get(), "SYSTEM BREAK @ 4.00");
                let json: serde_json::Value =
                    serde_json::from_str(&core.score_system_breaks_json()).expect("breaks JSON");
                assert_eq!(json["breaks"][0], 4.0);
                let remove = harness
                    .find_button_by_action("notation.remove_system_break")
                    .expect("BRK- button must paint");
                assert!(harness.click_button(remove).unwrap());
                harness.refresh().unwrap();
                assert_eq!(harness.app().status.get(), "SYSTEM BREAK REMOVED @ 4.00");
                assert!(harness.click_button(remove).unwrap());
                harness.refresh().unwrap();
                assert_eq!(
                    harness.app().status.get(),
                    "NO SYSTEM BREAK AT THIS BAR"
                );
                let page_add = harness
                    .find_button_by_action("notation.add_page_break")
                    .expect("PG+ button must paint");
                assert!(harness.click_button(page_add).unwrap());
                harness.refresh().unwrap();
                assert_eq!(harness.app().status.get(), "PAGE BREAK @ 4.00");
                let json: serde_json::Value =
                    serde_json::from_str(&core.score_page_breaks_json()).expect("page breaks JSON");
                assert_eq!(json["breaks"][0], 4.0);
                let page_remove = harness
                    .find_button_by_action("notation.remove_page_break")
                    .expect("PG- button must paint");
                assert!(harness.click_button(page_remove).unwrap());
                harness.refresh().unwrap();
                assert_eq!(harness.app().status.get(), "PAGE BREAK REMOVED @ 4.00");
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
