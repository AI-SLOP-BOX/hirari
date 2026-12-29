    use super::*;

    #[test]
    fn parse_track_versions_reads_rows_and_refusals() {
        let parsed = parse_track_versions(
            r#"{"ok":true,"active":2,"versions":[{"id":1,"name":"Version 1","note_count":3,"active":false},{"id":2,"name":"Chorus","note_count":5,"active":true}]}"#,
        )
        .expect("parsed");
        assert_eq!(parsed.0, Some(2));
        assert_eq!(parsed.1.len(), 2);
        assert_eq!(parsed.1[0].name, "Version 1");
        assert_eq!(parsed.1[1].note_count, 5);
        assert!(parsed.1[1].active);
        assert!(parse_track_versions("not json").is_none());
        assert!(parse_track_versions(r#"{"ok":false,"code":"invalid_track_id"}"#).is_none());
    }

    #[test]
    fn track_versions_card_captures_recalls_and_deletes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                core.set_midi_note(track, 60, 100, 0, 480);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                app.piano_notes.set(parse_midi_notes(&core.midi_notes_json(), |samples| {
                    core.samples_to_beats(samples)
                }));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                // Baseline v1 exists; edit then capture v2.
                core.set_midi_note(track, 64, 100, 480, 240);
                let capture = harness
                    .find_button_by_action("track_version.capture")
                    .expect("NEW VERSION button must paint");
                assert!(harness.click_button(capture).unwrap());
                harness.refresh().unwrap();
                assert_eq!(
                    harness.app().status.get(),
                    "TRACK VERSION 2 CAPTURED"
                );
                // Recalling v1 restores the one-note content in the UI mirror.
                let recall_v1 = harness
                    .find_button_by_action("track_version.recall.1")
                    .expect("v1 recall button must paint");
                assert!(harness.click_button(recall_v1).unwrap());
                harness.refresh().unwrap();
                assert_eq!(
                    harness.app().status.get(),
                    "TRACK VERSION 1 RECALLED · Version 1"
                );
                let on_track: Vec<(u8, f32)> = harness
                    .app()
                    .piano_notes
                    .get()
                    .into_iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| (note.pitch, note.start_beat))
                    .collect();
                assert_eq!(on_track, vec![(60, 0.0)]);
                // Deleting v2 leaves only v1 and disables the last DEL.
                let delete_v2 = harness
                    .find_button_by_action("track_version.delete.2")
                    .expect("v2 delete button must paint");
                assert!(harness.click_button(delete_v2).unwrap());
                harness.refresh().unwrap();
                assert_eq!(harness.app().status.get(), "TRACK VERSION 2 DELETED");
                assert!(harness
                    .find_button_by_action("track_version.delete.1")
                    .is_some());
                assert_eq!(
                    parse_track_versions(
                        &core.track_versions_json(track)
                    )
                    .expect("versions json")
                    .1
                    .len(),
                    1
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
