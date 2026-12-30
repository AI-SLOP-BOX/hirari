#[cfg(test)]
mod time_warp_button_tests {
    use super::*;

    #[test]
    fn tempo_warp_bar_button_moves_nearest_barline_to_playhead() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.set_tempo_event(0.0, 120.0, false));
        core.set_playhead(144_000);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.playhead_beats.set(3.5);
        app.measure_starts.set(vec![
            MeasureStart { beat: 0.0, number: 1 },
            MeasureStart { beat: 4.0, number: 2 },
            MeasureStart { beat: 8.0, number: 3 },
        ]);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 2200,
            },
        )
        .unwrap();
        let warp = harness
            .find_button_by_action("tempo.time_warp_bar")
            .expect("WARP BAR button must paint");
        assert!(harness.click_button(warp).unwrap());
        harness.refresh().unwrap();
        let status = harness.app().status.get();
        assert!(
            status.starts_with("TIME WARP: BAR @ 4.00"),
            "status {status}"
        );
        let mapped = core.beats_to_samples(4.0);
        assert!(mapped.abs_diff(144_000) <= 8, "mapped {mapped}");
        let events = parse_tempo_events(&core.get_tempo_events());
        assert!(events.iter().any(|(beat, bpm, ramp)| beat.abs() < 1.0e-6
            && (*bpm - 80.0).abs() < 1.0e-2
            && !*ramp));

        harness.app().playhead_beats.set(4.0);
        harness.refresh().unwrap();
        let warp = harness
            .find_button_by_action("tempo.time_warp_bar")
            .expect("WARP BAR button must repaint");
        assert!(harness.click_button(warp).unwrap());
        harness.refresh().unwrap();
        assert_eq!(
            harness.app().status.get(),
            "TIME WARP: ALREADY ON BARLINE"
        );

        harness.app().playhead_beats.set(0.2);
        core.set_playhead(0);
        harness.refresh().unwrap();
        let warp = harness
            .find_button_by_action("tempo.time_warp_bar")
            .expect("WARP BAR button must repaint again");
        assert!(harness.click_button(warp).unwrap());
        harness.refresh().unwrap();
        assert_eq!(
            harness.app().status.get(),
            "TIME WARP: PLAYHEAD AT START"
        );
    }
}
