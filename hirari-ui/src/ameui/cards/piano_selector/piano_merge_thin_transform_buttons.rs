use super::*;

#[test]
fn merge_thin_semitone_and_velocity_scale_transforms_work_from_buttons_and_menu() {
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
                "edit.midi_transform.merge_notes",
                "edit.midi_transform.thin_short_notes",
                "edit.midi_transform.semitone_down",
                "edit.midi_transform.semitone_up",
                "edit.midi_transform.velocity_scale_up",
                "edit.midi_transform.velocity_scale_down",
            ] {
                assert!(
                    edit_submenu.iter().any(|item| item.action_id == action_id),
                    "MIDI Selection submenu must carry {action_id}"
                );
            }

            // GLUE: merge the whole 3-note selection into one spanning note.
            let glue = harness
                .find_button_by_action("piano.merge_selection")
                .expect("GLUE button must paint in the transform row");
            assert!(harness.click_button(glue).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "NOTES MERGED INTO ONE");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 1, "three selected notes merge into one");
            assert_eq!(rows[0].0, 60, "earliest note's pitch is kept");
            assert!((rows[0].1 - 0.0).abs() < 0.01);
            assert!((rows[0].2 - 2.25).abs() < 0.01, "span covers last note end");
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);

            // The same transform runs from Edit > MIDI Selection.
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(vec![1, 2]);
            ame_ui::app::App::on_native_menu_action(
                harness.app_mut(),
                "edit.midi_transform.merge_notes",
            );
            assert_eq!(harness.app().status.get(), "NOTES MERGED INTO ONE");
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);

            // THIN: remove the selected note shorter than the 16th grid step.
            let start = core.beats_to_samples(3.0);
            core.set_midi_note(
                track,
                67,
                100,
                start,
                core.beats_to_samples(3.1) - start,
            );
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 4);
            harness.app().arrange_snap_division.set(16.0);
            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(vec![2, 3]);
            harness.refresh().unwrap();
            let thin = harness
                .find_button_by_action("piano.thin_selection")
                .expect("THIN button must paint in the transform row");
            assert!(harness.click_button(thin).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "SHORT NOTES DELETED: 1");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 3);
            assert!(
                rows.iter().any(|row| row.0 == 60 && (row.2 - 0.25).abs() < 0.01),
                "note equal to the grid step survives"
            );
            assert!(!rows.iter().any(|row| row.0 == 67));
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 4);

            // SEMI+ / SEMI- shift the selection by one semitone each way.
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let semi_up = harness
                .find_button_by_action("piano.transpose_selection_up")
                .expect("SEMI+ button must paint");
            assert!(harness.click_button(semi_up).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "TRANSPOSED +1");
            assert_eq!(note_rows(harness.app(), track)[0].0, 61);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let semi_down = harness
                .find_button_by_action("piano.transpose_selection_down")
                .expect("SEMI- button must paint");
            assert!(harness.click_button(semi_down).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "TRANSPOSED -1");
            assert_eq!(note_rows(harness.app(), track)[0].0, 59);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();

            // VEL x1.1 / VEL x0.9 scale the selected note's velocity.
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let vel_up = harness
                .find_button_by_action("piano.scale_selection_velocity_up")
                .expect("VEL x1.1 button must paint");
            assert!(harness.click_button(vel_up).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "1 NOTES VELOCITY SCALED ×1.10"
            );
            assert_eq!(
                harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .find(|note| note.track_id == track && note.pitch == 60)
                    .unwrap()
                    .velocity,
                110
            );
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let vel_down = harness
                .find_button_by_action("piano.scale_selection_velocity_down")
                .expect("VEL x0.9 button must paint");
            assert!(harness.click_button(vel_down).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "1 NOTES VELOCITY SCALED ×0.90"
            );
            assert_eq!(
                harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .find(|note| note.track_id == track && note.pitch == 60)
                    .unwrap()
                    .velocity,
                90
            );
            core.undo();
        })
        .unwrap()
        .join()
        .unwrap();
}
