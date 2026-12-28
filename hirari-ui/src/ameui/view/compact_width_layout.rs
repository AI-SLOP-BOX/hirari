// Regression: every workspace stays inside the window at compact desktop
// widths (1000x750 and the 900x600 minimum) with no layout overflows.

#[cfg(test)]
mod compact_width_layout_tests {
    use super::*;

    fn check(width: u32, height: u32) {
        let context = ame_ui::app::StateContext::default();
        let mut failures = Vec::new();
        for screen in [
            "ARRANGE", "MIDI", "MIXER", "AUDIO", "MASTER", "PROJECT", "PLUGINS",
        ] {
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let _ = core.apply_audio_config(48_000, 512);
            let audio = core.add_audio_track();
            let midi = core.add_midi_track();
            let _ = core.set_track_name(audio, "DRUMS");
            let _ = core.set_track_name(midi, "SYNTH");
            app.refresh_arrange_state(&core);
            app.show_genesis.set(false);
            app.workspace_screen.set(screen.to_owned());
            app.screen_fade_from.set(screen.to_owned());
            app.screen_fade.set(1.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport { width, height },
            )
            .unwrap();
            let overflows = harness.layout_overflows();
            if !overflows.is_empty() {
                failures.push(format!("{screen}@{width}x{height}: {overflows:?}"));
            }
            harness.app_mut().transport_feedback.set(None);
        }
        assert!(failures.is_empty(), "compact overflow: {failures:#?}");
    }

    #[test]
    fn workspaces_fit_without_overflows_at_1000x750() {
        check(1000, 750);
    }

    #[test]
    fn workspaces_fit_without_overflows_at_900x600() {
        check(900, 600);
    }

    #[test]
    fn midi_advanced_tools_panel_fits_at_compact_and_full_widths() {
        crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
        for (width, height) in [(1000, 750), (1600, 1200)] {
            let context = ame_ui::app::StateContext::default();
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let _ = core.apply_audio_config(48_000, 512);
            let midi = core.add_midi_track();
            let _ = core.set_track_name(midi, "SYNTH");
            app.refresh_arrange_state(&core);
            app.show_genesis.set(false);
            app.workspace_screen.set("MIDI".to_owned());
            app.screen_fade_from.set("MIDI".to_owned());
            app.screen_fade.set(1.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport { width, height },
            )
            .unwrap();
            let overflows = harness.layout_overflows();
            assert!(
                overflows.is_empty(),
                "MIDI tools panel at {width}x{height}: {overflows:?}"
            );
        }
        crate::ameui::shell::draw_piano::set_piano_advanced_tools(false);
    }

    #[test]
    fn midi_tools_accordion_fits_at_compact_and_full_widths() {
        crate::ameui::shell::draw_piano::set_piano_tools_panel_accordion(true);
        for section in [0usize, 2, 4, 10] {
            crate::ameui::shell::draw_piano::set_piano_tools_section(section);
            for (width, height) in [(1000, 750), (1600, 1200)] {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let _ = core.apply_audio_config(48_000, 512);
                let midi = core.add_midi_track();
                let _ = core.set_track_name(midi, "SYNTH");
                app.refresh_arrange_state(&core);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.screen_fade_from.set("MIDI".to_owned());
                app.screen_fade.set(1.0);
                let harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport { width, height },
                )
                .unwrap();
                let overflows = harness.layout_overflows();
                assert!(
                    overflows.is_empty(),
                    "MIDI tools accordion section {section} at {width}x{height}: {overflows:?}"
                );
            }
        }
        crate::ameui::shell::draw_piano::set_piano_tools_panel_accordion(false);
        crate::ameui::shell::draw_piano::set_piano_tools_section(0);
        crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
    }
}
