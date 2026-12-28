use super::*;

#[test]
fn repeat_button_fills_the_cycle_range_refuses_without_cycle_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1500,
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
            assert!(edit_submenu
                .iter()
                .any(|item| item.action_id == "edit.midi_transform.repeat_to_cycle"));

            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(vec![1]);
            harness.refresh().unwrap();
            let repeat = harness
                .find_button_by_action("piano.repeat_selection_to_cycle")
                .expect("REPEAT button must paint");
            assert!(harness.click_button(repeat).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No cycle range")
            );

            // Selection span 0..1.5 beats repeated into cycle 0..3.25
            // adds a full copy at +1.5 (pitch 60 @1.5, 62 @2.5) and the
            // partial next repeat's note 60 @3.0 that still starts inside.
            let start = core.beats_to_samples(0.0);
            let end = core.beats_to_samples(3.25);
            assert!(core.set_cycle_range(start, end, true));
            harness.refresh().unwrap();
            let repeat = harness
                .find_button_by_action("piano.repeat_selection_to_cycle")
                .expect("REPEAT button must still paint");
            assert!(harness.click_button(repeat).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "REPEATED 3 NOTES TO CYCLE");
            assert_eq!(harness.app().selected_note.get(), None);
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 6);
            let copies: Vec<(u8, f32, f32)> = rows
                .iter()
                .filter(|row| row.1 >= 1.5 && row.0 != 64)
                .cloned()
                .collect();
            assert_eq!(copies.len(), 3);
            assert!(copies.iter().any(|row| {
                row.0 == 60 && (row.1 - 1.5).abs() < 1.0e-3 && (row.2 - 0.25).abs() < 1.0e-3
            }));
            assert!(copies.iter().any(|row| {
                row.0 == 62 && (row.1 - 2.5).abs() < 1.0e-3 && (row.2 - 0.5).abs() < 1.0e-3
            }));
            assert!(copies.iter().any(|row| {
                row.0 == 60 && (row.1 - 3.0).abs() < 1.0e-3 && (row.2 - 0.25).abs() < 1.0e-3
            }));
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);
        })
        .unwrap()
        .join()
        .unwrap();
}
