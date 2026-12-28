use super::*;

#[test]
fn legato_mono_button_fills_the_selected_note_to_the_next_start_and_undoes() {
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
            let legato = harness
                .find_button_by_action("piano.legato_selection_mono")
                .expect("LEG-M button must paint");
            assert!(harness.click_button(legato).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "1 NOTES LEGATO (MONO)");
            let filled = harness
                .app()
                .piano_notes
                .get()
                .into_iter()
                .find(|note| note.track_id == track && note.pitch == 60)
                .expect("filled note");
            assert!((filled.length_beats - 1.0).abs() < 1.0e-3);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = harness
                .app()
                .piano_notes
                .get()
                .into_iter()
                .find(|note| note.track_id == track && note.pitch == 60)
                .expect("restored note");
            assert!((restored.length_beats - 0.25).abs() < 1.0e-3);
        })
        .unwrap()
        .join()
        .unwrap();
}
