#[cfg(test)]
mod scale_suggestion_tests {
    use super::*;

    #[test]
    fn scale_suggestions_apply_the_top_ranked_scale_to_the_project() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for (index, pitch) in [60u8, 62, 64, 65, 67, 69, 71].into_iter().enumerate() {
                    let start = core.beats_to_samples(index as f64);
                    let end = core.beats_to_samples(index as f64 + 0.5);
                    core.set_midi_note(track, pitch, 100, start, end - start);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_chord_pads.set(true);
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                let suggestion = harness
                    .find_button_by_action("chord_pads.scale_suggestion.0")
                    .expect("first scale suggestion button must paint");
                assert!(harness.click_button(suggestion).unwrap());
                assert_eq!(
                    harness.app().chord_pad_status.get(),
                    "SCALE SUGGESTION APPLIED: C Major"
                );
                assert_eq!(core.tonal_root(), 0);
                assert_eq!(core.tonal_scale_type(), 0);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
