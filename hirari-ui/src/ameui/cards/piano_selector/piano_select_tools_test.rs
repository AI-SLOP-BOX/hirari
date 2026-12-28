use super::*;

#[test]
fn select_tool_presets_pick_notes_by_pitch_length_and_cycle() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
            let context = ame_ui::app::StateContext::default();
            let mut app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let track = core.add_midi_track();
            assert_ne!(track, 0);
            for (pitch, start_beat, length_beats) in [
                (60u8, 0.0f64, 0.125f64),
                (60, 0.5, 0.5),
                (62, 1.0, 0.25),
                (64, 1.5, 0.75),
                (67, 2.0, 0.125),
            ] {
                let start = core.beats_to_samples(start_beat);
                let length = core.beats_to_samples(start_beat + length_beats) - start;
                core.set_midi_note(track, pitch, 100, start, length);
            }
            app.show_genesis.set(false);
            app.workspace_screen.set("MIDI".to_owned());
            app.screen_fade_from.set("MIDI".to_owned());
            app.screen_fade.set(1.0);
            app.piano_track.set(track);
            app.arrange_snap_division.set(16.0);
            app.refresh_arrange_state(&core);
            let notes = app.piano_notes.get();
            assert_eq!(
                notes.iter().map(|note| note.pitch).collect::<Vec<_>>(),
                vec![60, 60, 62, 64, 67],
                "seeded notes mirror in chronological order"
            );
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1400,
                },
            )
            .unwrap();

            // ALL selects every note on the track.
            let all = harness
                .find_button_by_action("piano.select_tool.all")
                .expect("ALL selection button must paint");
            assert!(harness.click_button(all).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(0));
            assert_eq!(harness.app().selected_notes.get(), vec![1, 2, 3, 4]);
            assert_eq!(harness.app().status.get(), "SELECTED 5 NOTES · ALL");

            // SAME PITCH mirrors the primary note's pitch.
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let same = harness
                .find_button_by_action("piano.select_tool.same_pitch")
                .expect("SAME PITCH selection button must paint");
            assert!(harness.click_button(same).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(0));
            assert_eq!(harness.app().selected_notes.get(), vec![1]);
            assert_eq!(
                harness.app().status.get(),
                "SELECTED 2 NOTES · SAME PITCH"
            );

            // HIGHER / LOWER compare against the primary pitch.
            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let higher = harness
                .find_button_by_action("piano.select_tool.higher")
                .expect("HIGHER selection button must paint");
            assert!(harness.click_button(higher).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(2));
            assert_eq!(harness.app().selected_notes.get(), vec![3, 4]);
            harness.app().selected_note.set(Some(3));
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let lower = harness
                .find_button_by_action("piano.select_tool.lower")
                .expect("LOWER selection button must paint");
            assert!(harness.click_button(lower).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(0));
            assert_eq!(harness.app().selected_notes.get(), vec![1, 2]);

            // SHORT picks notes shorter than one 16th step (0.25 beat).
            let short = harness
                .find_button_by_action("piano.select_tool.short")
                .expect("SHORT selection button must paint");
            assert!(harness.click_button(short).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(0));
            assert_eq!(harness.app().selected_notes.get(), vec![4]);
            assert_eq!(
                harness.app().status.get(),
                "SELECTED 2 NOTES · SHORT"
            );

            // IN CYCLE picks notes overlapping [1.25, 1.75): only 1.5..2.25.
            harness.app().cycle_start_beats.set(1.25);
            harness.app().cycle_end_beats.set(1.75);
            harness.refresh().unwrap();
            let in_cycle = harness
                .find_button_by_action("piano.select_tool.cycle")
                .expect("IN CYCLE selection button must paint");
            assert!(harness.click_button(in_cycle).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(3));
            assert!(harness.app().selected_notes.get().is_empty());
            assert_eq!(
                harness.app().status.get(),
                "SELECTED 1 NOTES · IN CYCLE"
            );

            // IN / OUT SCALE follow the project scale (C minor here):
            // 60(C), 62(D), 67(G) are in scale, 64(E) is out.
            assert!(
                harness
                    .app()
                    .core
                    .as_ref()
                    .expect("core")
                    .set_tonal_scale(0, 1)
            );
            harness.refresh().unwrap();
            let in_scale = harness
                .find_button_by_action("piano.select_tool.in_scale")
                .expect("IN SCALE selection button must paint");
            assert!(harness.click_button(in_scale).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(0));
            assert_eq!(harness.app().selected_notes.get(), vec![1, 2, 4]);
            assert_eq!(
                harness.app().status.get(),
                "SELECTED 4 NOTES · IN SCALE"
            );
            let out_scale = harness
                .find_button_by_action("piano.select_tool.out_scale")
                .expect("OUT SCALE selection button must paint");
            assert!(harness.click_button(out_scale).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().selected_note.get(), Some(3));
            assert!(harness.app().selected_notes.get().is_empty());
            assert_eq!(
                harness.app().status.get(),
                "SELECTED 1 NOTES · OUT SCALE"
            );

            // Refusals explain what is missing.
            harness.app().cycle_start_beats.set(0.0);
            harness.app().cycle_end_beats.set(0.0);
            harness.refresh().unwrap();
            let in_cycle = harness
                .find_button_by_action("piano.select_tool.cycle")
                .expect("IN CYCLE selection button must paint");
            assert!(harness.click_button(in_cycle).unwrap());
            assert_eq!(harness.app().status.get(), "NO CYCLE RANGE");
            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            harness.refresh().unwrap();
            let same = harness
                .find_button_by_action("piano.select_tool.same_pitch")
                .expect("SAME PITCH selection button must paint");
            assert!(harness.click_button(same).unwrap());
            assert_eq!(harness.app().status.get(), "SELECT A NOTE FIRST");
        })
        .unwrap()
        .join()
        .unwrap();
}
