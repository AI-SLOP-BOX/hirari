use super::*;

#[test]
fn quantize_lengths_button_rounds_to_grid_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (mut app, core, track) = seeded_transform_app();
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
            let qlen = harness
                .find_button_by_action("piano.quantize_selection_lengths")
                .expect("Q-LEN button must paint");
            assert!(harness.click_button(qlen).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "1 NOTE LENGTHS QUANTIZED"
            );
            let note = harness
                .app()
                .piano_notes
                .get()
                .into_iter()
                .find(|note| note.track_id == track && note.pitch == 62)
                .expect("quantized note");
            assert!((note.length_beats - 1.0).abs() < 1.0e-3);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = harness
                .app()
                .piano_notes
                .get()
                .into_iter()
                .find(|note| note.track_id == track && note.pitch == 62)
                .expect("restored note");
            assert!((restored.length_beats - 0.5).abs() < 1.0e-3);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn select_tool_invert_swaps_the_current_track_selection() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (mut app, _core, _track) = seeded_transform_app();
            app.selected_note.set(Some(0));
            app.selected_notes.set(Vec::new());
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let invert = harness
                .find_button_by_action("piano.select_tool.invert")
                .expect("INVERT selection button must paint");
            assert!(harness.click_button(invert).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "SELECTED 2 NOTES · INVERT"
            );
            assert_eq!(harness.app().selected_note.get(), Some(1));
            assert_eq!(harness.app().selected_notes.get(), vec![2]);
            harness.refresh().unwrap();
            let invert = harness
                .find_button_by_action("piano.select_tool.invert")
                .expect("INVERT selection button must still paint");
            assert!(harness.click_button(invert).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "SELECTED 1 NOTES · INVERT"
            );
            assert_eq!(harness.app().selected_note.get(), Some(0));
            assert!(harness.app().selected_notes.get().is_empty());
        })
        .unwrap()
        .join()
        .unwrap();
}
