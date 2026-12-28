use super::*;

#[test]
fn strum_buttons_spread_chord_notes_up_and_down_with_undo() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (mut app, core, track) = seeded_transform_app();
            let start = core.beats_to_samples(0.0);
            let length = core.beats_to_samples(0.25);
            core.set_midi_note(track, 64, 90, start, length);
            core.set_midi_note(track, 67, 80, start, length);
            app.refresh_arrange_state(&core);
            app.selected_note.set(Some(0));
            app.selected_notes.set(vec![1, 2]);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let up = harness
                .find_button_by_action("piano.strum_selection_up")
                .expect("STRUM+ button must paint");
            assert!(harness.click_button(up).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "2 NOTES STRUMMED UP");
            let mut chord: Vec<(u8, f32)> = note_rows(harness.app(), track)
                .into_iter()
                .filter(|row| row.0 == 60 || (row.0 == 64 || row.0 == 67) && row.1 < 0.2)
                .map(|row| (row.0, row.1))
                .collect();
            chord.sort_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(chord.len(), 3);
            assert!(chord[0].1.abs() < 1.0e-3);
            assert!((chord[1].1 - 0.0625).abs() < 1.0e-3);
            assert!((chord[2].1 - 0.125).abs() < 1.0e-3);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let all_zero = |app: &HirariAmeApp| {
                note_rows(app, track)
                    .into_iter()
                    .filter(|row| row.0 == 60 || row.0 == 64 && row.1 < 0.2 || row.0 == 67)
                    .all(|row| row.1.abs() < 1.0e-3)
            };
            assert!(all_zero(harness.app()), "undo restores the chord onset");

            let down = harness
                .find_button_by_action("piano.strum_selection_down")
                .expect("STRUM- button must paint");
            assert!(harness.click_button(down).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "2 NOTES STRUMMED DOWN");
            let mut chord: Vec<(u8, f32)> = note_rows(harness.app(), track)
                .into_iter()
                .filter(|row| (row.0 == 60 && row.1 < 0.2) || row.0 == 64 && row.1 < 0.2 || row.0 == 67)
                .map(|row| (row.0, row.1))
                .collect();
            chord.sort_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(chord.len(), 3);
            assert!((chord[0].1 - 0.125).abs() < 1.0e-3, "low note strums last: {chord:?}");
            assert!((chord[1].1 - 0.0625).abs() < 1.0e-3);
            assert!(chord[2].1.abs() < 1.0e-3);
        })
        .unwrap()
        .join()
        .unwrap();
}
