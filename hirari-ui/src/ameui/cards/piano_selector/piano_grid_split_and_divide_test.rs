use super::*;

#[test]
fn split_grid_and_divide_buttons_edit_selection_with_undo() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (mut app, core, track) = seeded_transform_app();
            let start = core.beats_to_samples(0.125);
            let end = core.beats_to_samples(1.125);
            core.set_midi_note(track, 72, 90, start, end - start);
            app.refresh_arrange_state(&core);
            app.arrange_snap_division.set(4.0);
            app.selected_note.set(Some(1));
            app.selected_notes.set(Vec::new());
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let split_grid = harness
                .find_button_by_action("piano.split_selection_at_grid")
                .expect("SPLIT:G button must paint");
            assert!(harness.click_button(split_grid).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "1 NOTES ADDED BY GRID SPLIT"
            );
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.iter().filter(|row| row.0 == 72).count(), 2);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(
                note_rows(harness.app(), track)
                    .iter()
                    .filter(|row| row.0 == 72)
                    .count(),
                1
            );

            harness.app().selected_note.set(Some(2));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let divide = harness
                .find_button_by_action("piano.divide_selection_by_4")
                .expect("DIV4 button must paint");
            assert!(harness.click_button(divide).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "3 NOTES ADDED BY DIVIDE");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.iter().filter(|row| row.0 == 62).count(), 4);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(
                note_rows(harness.app(), track)
                    .iter()
                    .filter(|row| row.0 == 62)
                    .count(),
                1
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
