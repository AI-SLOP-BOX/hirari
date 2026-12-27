use super::*;

#[test]
fn duplicate_selection_button_copies_notes_one_grid_step_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            harness.app().arrange_snap_division.set(4.0);
            let duplicate = harness
                .find_button_by_action("piano.duplicate_selection")
                .expect("duplicate selection button must paint");
            assert!(harness.click_button(duplicate).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "3 NOTES DUPLICATED");
            assert_eq!(harness.app().selected_note.get(), None);
            assert!(harness.app().selected_notes.get().is_empty());
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 6);
            let starts: Vec<(u8, f32)> = rows.iter().map(|row| (row.0, row.1)).collect();
            assert_eq!(
                starts,
                vec![
                    (60, 0.0),
                    (60, 1.0),
                    (62, 1.0),
                    (62, 2.0),
                    (64, 2.0),
                    (64, 3.0),
                ]
            );
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);
            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            let duplicate = harness
                .find_button_by_action("piano.duplicate_selection")
                .expect("duplicate selection button must still paint");
            assert!(harness.click_button(duplicate).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No note selected")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
