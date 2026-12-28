use super::*;

#[test]
fn mute_button_toggles_selected_notes_silences_playback_and_undoes() {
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
                .any(|item| item.action_id == "edit.midi_transform.toggle_mute"));

            let seeded_notes = harness.app().piano_notes.get().len();
            assert_eq!(core.midi_notes_snapshot().len(), seeded_notes * 10);
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let mute = harness
                .find_button_by_action("piano.toggle_selection_mute")
                .expect("MUTE button must paint");
            assert!(harness.click_button(mute).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "MUTED 1 NOTES");
            let muted_note = harness
                .app()
                .piano_notes
                .get()
                .into_iter()
                .find(|note| note.track_id == track && note.muted)
                .expect("muted note reaches the piano roll mirror");
            assert_eq!(muted_note.pitch, 60);
            assert_eq!(
                core.midi_notes_snapshot().len(),
                (seeded_notes - 1) * 10,
                "muted note leaves the scheduled playback snapshot"
            );

            harness.refresh().unwrap();
            let mute = harness
                .find_button_by_action("piano.toggle_selection_mute")
                .expect("MUTE button must still paint");
            assert!(harness.click_button(mute).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "UNMUTED 1 NOTES");
            assert!(harness
                .app()
                .piano_notes
                .get()
                .iter()
                .all(|note| note.track_id != track || !note.muted));
            assert_eq!(core.midi_notes_snapshot().len(), seeded_notes * 10);

            // Undo walks back the unmute, then the mute, restoring playback.
            core.undo();
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert!(harness
                .app()
                .piano_notes
                .get()
                .iter()
                .all(|note| note.track_id != track || !note.muted));
            assert_eq!(core.midi_notes_snapshot().len(), seeded_notes * 10);
        })
        .unwrap()
        .join()
        .unwrap();
}


#[test]
fn unmute_all_and_delete_muted_buttons_work_without_a_selection() {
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
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let mute = harness
                .find_button_by_action("piano.toggle_selection_mute")
                .expect("MUTE button must paint");
            assert!(harness.click_button(mute).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "MUTED 1 NOTES");

            // Track-wide actions need no selection.
            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let unmute = harness
                .find_button_by_action("piano.unmute_all_notes")
                .expect("UNMUTE button must paint");
            assert!(harness.click_button(unmute).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "UNMUTED 1 NOTES");
            assert!(harness
                .app()
                .piano_notes
                .get()
                .iter()
                .all(|note| note.track_id != track || !note.muted));

            // Mute again, then delete muted notes with an empty selection.
            harness.app().selected_note.set(Some(0));
            harness.refresh().unwrap();
            let mute = harness
                .find_button_by_action("piano.toggle_selection_mute")
                .expect("MUTE button must still paint");
            assert!(harness.click_button(mute).unwrap());
            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let delete_muted = harness
                .find_button_by_action("piano.delete_muted_notes")
                .expect("DEL MUTE button must paint");
            assert!(harness.click_button(delete_muted).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "MUTED NOTES DELETED: 1");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().all(|row| row.0 != 60), "muted note removed");
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);
        })
        .unwrap()
        .join()
        .unwrap();
}
