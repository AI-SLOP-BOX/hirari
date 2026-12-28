use super::*;

#[test]
fn diatonic_transpose_buttons_follow_the_project_scale_and_undo() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            assert!(core.set_tonal_scale(0, 0), "C major");
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1400,
                },
            )
            .unwrap();
            let table = HirariAmeApp::build_menu_table(&harness.app().menu_snapshot());
            let edit_submenu = table
                .iter()
                .find(|(name, _)| name == "Edit")
                .and_then(|(_, items)| {
                    items
                        .iter()
                        .find(|item| item.label == "MIDI Selection")
                        .map(|item| &item.submenu)
                })
                .expect("Edit menu must carry the MIDI Selection submenu");
            for action_id in [
                "edit.midi_transform.diatonic_down",
                "edit.midi_transform.diatonic_up",
            ] {
                assert!(
                    edit_submenu.iter().any(|item| item.action_id == action_id),
                    "MIDI Selection submenu must carry {action_id}"
                );
            }
            // Seed pitches 60 and 62 are in C major; move both up a
            // scale step: C4->D4 and D4->E4.
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(vec![1]);
            harness.refresh().unwrap();
            let up = harness
                .find_button_by_action("piano.transpose_diatonic_up")
                .expect("DIAT+ button must paint");
            assert!(harness.click_button(up).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "TRANSPOSED DIATONIC +1");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.iter().map(|row| row.0).collect::<Vec<_>>(), vec![62, 64, 64]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();

            // Move the E4 (third note) down a scale step: E4->D4.
            harness.app().selected_note.set(Some(2));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let down = harness
                .find_button_by_action("piano.transpose_diatonic_down")
                .expect("DIAT- button must paint");
            assert!(harness.click_button(down).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "TRANSPOSED DIATONIC -1");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows[2].0, 62);
            core.undo();
            harness.app().refresh_arrange_state(&core);
        })
        .unwrap()
        .join()
        .unwrap();
}
