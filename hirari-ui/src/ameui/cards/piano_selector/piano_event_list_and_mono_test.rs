use super::*;

#[test]
fn mono_button_trims_overlapping_notes_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let start = core.beats_to_samples(0.125);
            let end = core.beats_to_samples(1.125);
            core.set_midi_note(track, 72, 90, start, end - start);
            app.refresh_arrange_state(&core);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let overlapping = harness
                .app()
                .piano_notes
                .get()
                .iter()
                .position(|note| note.track_id == track && note.pitch == 72)
                .expect("seeded overlapping note");
            harness.app().selected_note.set(Some(overlapping));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let mono = harness
                .find_button_by_action("piano.make_selection_monophonic")
                .expect("MONO button must paint");
            assert!(harness.click_button(mono).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "1 NOTES MADE MONOPHONIC");
            let trimmed = harness
                .app()
                .piano_notes
                .get()
                .into_iter()
                .find(|note| note.track_id == track && note.pitch == 72)
                .expect("trimmed note survives");
            assert!((trimmed.start_beat - 0.125).abs() < 1.0e-3);
            assert!((trimmed.length_beats - 0.875).abs() < 1.0e-3);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = harness
                .app()
                .piano_notes
                .get()
                .into_iter()
                .find(|note| note.track_id == track && note.pitch == 72)
                .expect("restored note");
            assert!((restored.length_beats - 1.0).abs() < 1.0e-3);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn event_list_rows_select_their_notes_in_the_piano_roll() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, _core, _track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 2600,
                },
            )
            .unwrap();
            let first = harness
                .find_button_by_action("piano.list.select.0")
                .expect("first event list row must paint");
            assert!(harness.click_button(first).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(0));
            assert!(harness.app().selected_notes.get().is_empty());
            assert_eq!(
                harness.app().status.get(),
                "LIST: NOTE C4 @ 0.00 SELECTED"
            );
            let second = harness
                .find_button_by_action("piano.list.select.1")
                .expect("second event list row must paint");
            assert!(harness.click_button(second).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(1));
            assert_eq!(
                harness.app().status.get(),
                "LIST: NOTE D4 @ 1.00 SELECTED"
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn event_list_mute_and_delete_buttons_edit_the_note_and_undo() {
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
            let mute = harness
                .find_button_by_action("piano.list.mute.0")
                .expect("event list mute button must paint");
            assert!(harness.click_button(mute).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "LIST: MUTED NOTE");
            assert!(harness
                .app()
                .piano_notes
                .get()
                .iter()
                .find(|note| note.track_id == track && note.pitch == 60)
                .expect("seeded note")
                .muted);
            let unmute = harness
                .find_button_by_action("piano.list.mute.0")
                .expect("event list mute button must stay");
            assert!(harness.click_button(unmute).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "LIST: UNMUTED NOTE");
            assert!(harness
                .app()
                .piano_notes
                .get()
                .iter()
                .filter(|note| note.track_id == track)
                .all(|note| !note.muted));

            harness.app().selected_note.set(Some(1));
            harness.refresh().unwrap();
            let delete = harness
                .find_button_by_action("piano.list.delete.1")
                .expect("event list delete button must paint");
            assert!(harness.click_button(delete).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "LIST: NOTE DELETED");
            assert_eq!(harness.app().selected_note.get(), None);
            assert_eq!(note_rows(harness.app(), track).len(), 2);
            assert!(note_rows(harness.app(), track)
                .iter()
                .all(|row| row.0 != 62));
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(note_rows(harness.app(), track).len(), 3);
        })
        .unwrap()
        .join()
        .unwrap();
}

