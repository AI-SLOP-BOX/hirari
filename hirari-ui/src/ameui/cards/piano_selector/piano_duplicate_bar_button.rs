use super::*;

#[test]
fn duplicate_next_bar_button_copies_selection_one_bar_later_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let duplicate = harness
                .find_button_by_action("piano.duplicate_selection_next_bar")
                .expect("DUP BAR button must paint");
            assert!(harness.click_button(duplicate).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "1 NOTES DUPLICATED TO NEXT BAR"
            );
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 4);
            assert!(
                rows.iter().any(|row| row.0 == 60 && (row.1 - 4.0).abs() < 1.0e-3),
                "copy lands one 4/4 bar later: {rows:?}"
            );
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);
        })
        .unwrap()
        .join()
        .unwrap();
}
