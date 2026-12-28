use super::*;

#[test]
fn split_and_crop_buttons_work_with_undo_refusals_and_menu_entries() {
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
            for action_id in [
                "edit.midi_transform.split_at_playhead",
                "edit.midi_transform.crop_to_cycle",
            ] {
                assert!(
                    edit_submenu.iter().any(|item| item.action_id == action_id),
                    "MIDI Selection submenu must carry {action_id}"
                );
            }

            // Split: note 62 spans beats 1.0..1.5; the playhead at 1.25
            // halves it into 1.0..1.25 and 1.25..1.5.
            harness.app().selected_note.set(Some(1));
            harness.app().selected_notes.set(Vec::new());
            harness.app().playhead_beats.set(1.25);
            harness.refresh().unwrap();
            let split = harness
                .find_button_by_action("piano.split_selection_at_playhead")
                .expect("SPLIT@ button must paint");
            assert!(harness.click_button(split).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "SPLIT 1 NOTES AT PLAYHEAD");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 4);
            let halves: Vec<(u8, f32, f32)> = rows
                .iter()
                .filter(|row| row.0 == 62)
                .cloned()
                .collect();
            assert_eq!(halves.len(), 2, "note is split into two halves");
            assert!((halves[0].1 - 1.0).abs() < 1.0e-3);
            assert!((halves[0].2 - 0.25).abs() < 1.0e-3);
            assert!((halves[1].1 - 1.25).abs() < 1.0e-3);
            assert!((halves[1].2 - 0.25).abs() < 1.0e-3);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);

            // Refusal when the playhead does not cross the selection.
            harness.app().playhead_beats.set(9.0);
            harness.refresh().unwrap();
            let split = harness
                .find_button_by_action("piano.split_selection_at_playhead")
                .expect("SPLIT@ button must still paint");
            assert!(harness.click_button(split).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No selected note crosses the playhead")
            );

            // Crop without a cycle range refuses.
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(vec![2]);
            harness.refresh().unwrap();
            let crop = harness
                .find_button_by_action("piano.crop_selection_to_cycle")
                .expect("CROP button must paint");
            assert!(harness.click_button(crop).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No cycle range")
            );

            // Cycle 0.5..2.1 beats: note 60 (0..0.25) is removed, note
            // 64 (2.0..2.25) is trimmed to 2.0..2.1, note 62 survives.
            let start = core.beats_to_samples(0.5);
            let end = core.beats_to_samples(2.1);
            assert!(core.set_cycle_range(start, end, true));
            harness.refresh().unwrap();
            let crop = harness
                .find_button_by_action("piano.crop_selection_to_cycle")
                .expect("CROP button must still paint");
            assert!(harness.click_button(crop).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "2 NOTES CROPPED TO CYCLE");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 2);
            let trimmed = rows.iter().find(|row| row.0 == 64).expect("trimmed note");
            assert_eq!(trimmed.1, 2.0);
            assert!((trimmed.2 - 0.1).abs() < 1.0e-3);
            assert!(rows.iter().all(|row| row.0 != 60), "note outside cycle removed");
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);
        })
        .unwrap()
        .join()
        .unwrap();
}
