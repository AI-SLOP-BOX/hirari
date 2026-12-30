#[cfg(test)]
mod score_publication_fields_tests {
    use super::*;

    #[test]
    fn notation_score_publication_fields_save_title_subtitle_and_composer() {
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
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1600,
                    },
                )
                .unwrap();
                assert!(
                    harness
                        .find_text_field("score PDF title")
                        .is_some(),
                    "title field must paint"
                );
                assert!(harness
                    .find_text_field("score PDF subtitle")
                    .is_some());
                assert!(harness
                    .find_text_field("score PDF composer")
                    .is_some());
                assert!(harness
                    .type_text_in_field("score PDF title", "Dawn Suite")
                    .unwrap());
                harness.press_enter().unwrap();
                harness.refresh().unwrap();
                let json: serde_json::Value =
                    serde_json::from_str(&core.score_publication_json()).expect("publication JSON");
                assert_eq!(json["title"], "Dawn Suite");
                assert_eq!(harness.app().status.get(), "SCORE PDF INFO SAVED");
                assert!(harness
                    .type_text_in_field("score PDF subtitle", "Op. 12")
                    .unwrap());
                harness.press_enter().unwrap();
                harness.refresh().unwrap();
                assert!(harness
                    .type_text_in_field("score PDF composer", "A. Composer")
                    .unwrap());
                harness.press_enter().unwrap();
                harness.refresh().unwrap();
                let json: serde_json::Value =
                    serde_json::from_str(&core.score_publication_json()).expect("publication JSON");
                assert_eq!(json["title"], "Dawn Suite");
                assert_eq!(json["subtitle"], "Op. 12");
                assert_eq!(json["composer"], "A. Composer");
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
