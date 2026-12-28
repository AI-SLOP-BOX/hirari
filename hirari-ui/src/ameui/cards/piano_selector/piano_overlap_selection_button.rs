use super::*;

#[test]
fn overlap_selection_button_trims_same_pitch_overlap_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let context = ame_ui::app::StateContext::default();
            crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
            let mut app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let track = core.add_midi_track();
            assert_ne!(track, 0);
            let one_beat = core.beats_to_samples(1.0);
            let half_beat = core.beats_to_samples(0.5);
            core.set_midi_note(track, 60, 100, 0, one_beat);
            core.set_midi_note(track, 60, 100, half_beat, half_beat);
            app.show_genesis.set(false);
            app.workspace_screen.set("MIDI".to_owned());
            app.piano_track.set(track);
            app.refresh_arrange_state(&core);
            app.selected_note.set(Some(0));
            app.selected_notes.set(vec![1]);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            let overlap = harness
                .find_button_by_action("piano.trim_selection_overlaps")
                .expect("OVLAP button must paint");
            assert!(harness.click_button(overlap).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "1 NOTE OVERLAPS REMOVED"
            );
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 2);
            assert!((rows[0].2 - 0.5).abs() < 0.01, "{rows:?}");
            assert!((rows[1].2 - 0.5).abs() < 0.01, "{rows:?}");
            let overlap = harness
                .find_button_by_action("piano.trim_selection_overlaps")
                .expect("OVLAP button must repaint");
            assert!(harness.click_button(overlap).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No note overlaps on this track")
            );
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = note_rows(harness.app(), track);
            assert!((restored[0].2 - 1.0).abs() < 0.01, "{restored:?}");
        })
        .unwrap()
        .join()
        .unwrap();
}
