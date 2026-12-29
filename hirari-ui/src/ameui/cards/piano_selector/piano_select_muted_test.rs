use super::*;

#[test]
fn select_tool_muted_picks_only_muted_notes_on_the_track() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            assert_eq!(core.set_selected_notes_muted(track, &[1], true), 1);
            app.refresh_arrange_state(&core);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let muted = harness
                .find_button_by_action("piano.select_tool.muted")
                .expect("MUTED selection button must paint");
            assert!(harness.click_button(muted).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "SELECTED 1 NOTES · MUTED"
            );
            assert_eq!(harness.app().selected_note.get(), Some(1));
            assert!(harness.app().selected_notes.get().is_empty());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn select_tool_long_picks_notes_longer_than_one_snap_step() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (mut app, _core, _track) = seeded_transform_app();
            app.arrange_snap_division.set(16.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let long = harness
                .find_button_by_action("piano.select_tool.long")
                .expect("LONG selection button must paint");
            assert!(harness.click_button(long).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "SELECTED 1 NOTES · LONG"
            );
            let selected = harness.app().selected_note.get().expect("primary selected");
            let notes = harness.app().piano_notes.get();
            assert_eq!(notes[selected].pitch, 62);
        })
        .unwrap()
        .join()
        .unwrap();
}

