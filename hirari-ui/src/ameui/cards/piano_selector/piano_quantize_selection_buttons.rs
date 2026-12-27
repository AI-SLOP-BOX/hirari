use super::*;

#[test]
fn quantize_selection_buttons_snap_starts_and_ends_with_undo() {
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
            harness.app().arrange_snap_division.set(2.0);
            let rows = |app: &HirariAmeApp| -> Vec<(u8, f32, f32)> { note_rows(app, track) };

            let q_all = harness
                .find_button_by_action("piano.quantize_selection_starts")
                .expect("Q-ALL button must paint");
            assert!(harness.click_button(q_all).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "1 NOTE STARTS QUANTIZED");
            let after_starts: Vec<(u8, f32)> = rows(harness.app())
                .into_iter()
                .map(|row| (row.0, row.1))
                .collect();
            assert_eq!(after_starts, vec![(60, 0.0), (62, 2.0), (64, 2.0)]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();

            harness.app().arrange_snap_division.set(4.0);
            let q_end = harness
                .find_button_by_action("piano.quantize_selection_ends")
                .expect("Q-END button must paint");
            assert!(harness.click_button(q_end).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "3 NOTE ENDS QUANTIZED");
            let after_ends = rows(harness.app());
            let floor = crate::ameui::shell::draw_piano::PIANO_SPLIT_MIN_BEATS;
            assert!((after_ends[0].2 - floor).abs() < 0.01, "{after_ends:?}");
            assert!((after_ends[1].2 - 1.0).abs() < 0.01, "{after_ends:?}");
            assert!((after_ends[2].2 - floor).abs() < 0.01, "{after_ends:?}");
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = rows(harness.app());
            assert_eq!(restored.len(), 3);
            for (row, original) in restored.iter().zip([
                (60u8, 0.0f32, 0.25f32),
                (62, 1.0, 0.5),
                (64, 2.0, 0.25),
            ]) {
                assert_eq!(row.0, original.0);
                assert!((row.1 - original.1).abs() < 0.01);
                assert!((row.2 - original.2).abs() < 0.01);
            }

            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            let q_all = harness
                .find_button_by_action("piano.quantize_selection_starts")
                .expect("Q-ALL button must still paint");
            assert!(harness.click_button(q_all).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No note selected")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
