#[cfg(test)]
mod tests {
    use super::*;

    fn find_slider_by_action(
        tree: &ame_ui::view::ViewTree,
        action: &str,
    ) -> Option<ame_ui::view::ViewId> {
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Slider { action_id, .. } = &node.kind {
                if action_id.as_deref() == Some(action) {
                    return Some(node.id);
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

    #[test]
    fn tempo_slider_and_toggles_only_move_local_state_on_engine_accept() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        // Probe precondition: the engine refuses non-finite tempo (the
        // slider range itself always yields finite in-range values, so
        // the refusal surface is exercised by the checked gate, while
        // this harness pass pins the accept path end to end).
        assert!(!core.set_tempo(f32::NAN));
        core.set_loop(false);
        core.set_metronome_enabled(false);
        app.loop_enabled.set(false);
        app.metronome_enabled.set(false);
        app.show_genesis.set(false);
        app.transport_feedback.set(None);

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let slider = find_slider_by_action(harness.tree(), "transport.tempo")
            .expect("tempo slider must paint");
        // Fraction for 150 BPM in the 20..=300 slider range.
        assert!(harness.drag_slider_to(slider, 130.0 / 280.0).unwrap());
        let expected = core.get_tempo();
        assert!(
            (expected - 150.0).abs() < 3.0,
            "engine tempo must follow the drag, got {expected}"
        );
        assert_eq!(
            harness.app().tempo.get(),
            expected,
            "local tempo mirror must match the accepted engine value"
        );
        assert_eq!(harness.app().transport_feedback.get(), None);

        let loop_button = harness.find_button("Loop").expect("loop toggle must paint");
        assert!(harness.click_button(loop_button).unwrap());
        assert!(harness.app().loop_enabled.get());
        assert!(core.is_loop_enabled());
        assert_eq!(harness.app().transport_feedback.get(), None);

        harness.refresh().unwrap();
        let metro_button = harness
            .find_button("Click")
            .expect("metronome toggle must paint");
        assert!(harness.click_button(metro_button).unwrap());
        assert!(harness.app().metronome_enabled.get());
        assert!(core.is_metronome_enabled());
        assert_eq!(harness.app().transport_feedback.get(), None);
    }

    #[test]
    fn punch_buttons_stamp_points_at_playhead_and_toggle() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        app.show_genesis.set(false);
        // Fresh core: punch off, no points — the toggle must refuse until
        // both points exist.
        assert!(!core.is_punch_enabled());
        assert_eq!(core.punch_start_sample(), None);

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 992,
            },
        )
        .unwrap();

        let punch = harness
            .find_button("Punch")
            .expect("punch toggle must paint");
        assert!(harness.click_button(punch).unwrap());
        assert!(!core.is_punch_enabled());
        assert!(harness
            .app()
            .transport_feedback
            .get()
            .unwrap_or_default()
            .contains("set punch in and out first"));
        harness.refresh().unwrap();

        // Set Out first (at beat 8), then Set In (at beat 4): each stamps
        // the playhead sample and names both points in the feedback.
        let out_sample = core.beats_to_samples(8.0);
        core.set_playhead(out_sample);
        let set_out = harness
            .find_button("Set Out")
            .expect("set punch-out button must paint");
        assert!(harness.click_button(set_out).unwrap());
        assert_eq!(core.punch_end_sample(), Some(out_sample));
        assert!(harness
            .app()
            .transport_feedback
            .get()
            .unwrap_or_default()
            .contains(&format!("Punch out {out_sample}")));
        harness.refresh().unwrap();

        let in_sample = core.beats_to_samples(4.0);
        core.set_playhead(in_sample);
        let set_in = harness
            .find_button("Set In")
            .expect("set punch-in button must paint");
        assert!(harness.click_button(set_in).unwrap());
        assert_eq!(core.punch_start_sample(), Some(in_sample));
        assert_eq!(core.punch_end_sample(), Some(out_sample));
        harness.refresh().unwrap();

        let punch = harness
            .find_button("Punch")
            .expect("punch toggle must paint");
        assert!(harness.click_button(punch).unwrap());
        assert!(core.is_punch_enabled());
        assert!(harness
            .app()
            .transport_feedback
            .get()
            .unwrap_or_default()
            .contains("Punch on"));
        harness.refresh().unwrap();

        let punch = harness
            .find_button("Punch")
            .expect("punch toggle must paint");
        assert!(harness.click_button(punch).unwrap());
        assert!(!core.is_punch_enabled());
        assert_eq!(core.punch_start_sample(), Some(in_sample));
        assert_eq!(core.punch_end_sample(), Some(out_sample));
    }

    #[test]
    fn time_display_cycles_bars_time_and_samples() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        app.show_genesis.set(false);
        app.sample_rate.set(48_000.0);
        app.playhead_beats.set(4.0);
        app.transport_time_mode.set(0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 900,
            },
        )
        .unwrap();
        let texts = harness.texts();
        assert!(texts.iter().any(|text| text == "BAR · BEAT · TICK"));
        harness.app_mut().transport_time_mode.set(1);
        harness.refresh().unwrap();
        let texts = harness.texts();
        assert!(texts.iter().any(|text| text == "MIN · SEC"));
        harness.app_mut().transport_time_mode.set(2);
        harness.refresh().unwrap();
        let texts = harness.texts();
        assert!(texts.iter().any(|text| text == "SAMPLES"));
        let samples = core.beats_to_samples(4.0).to_string();
        assert!(
            texts.iter().any(|text| text == &samples),
            "samples display must show the playhead sample count {samples}: {texts:?}"
        );
        let time_display = harness
            .find_button_by_action("transport.time_mode")
            .expect("time display button must paint");
        let _ = harness.click_button(time_display);
        assert_eq!(harness.app().transport_time_mode.get(), 3);
        harness.refresh().unwrap();
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text.starts_with("SMPTE ")),
            "SMPTE mode must paint its frame-rate caption: {texts:?}"
        );
        let smpte_expected = format_smpte_position(
            core.beats_to_samples(4.0) as f64 / 48_000.0,
            u32::from(super::super::audio_settings::sync_fps_value().0.max(1)),
        );
        assert!(
            texts.iter().any(|text| text == &smpte_expected),
            "SMPTE mode must paint the timecode {smpte_expected} at the playhead"
        );
        let time_display = harness
            .find_button_by_action("transport.time_mode")
            .expect("time display button must still paint");
        let _ = harness.click_button(time_display);
        assert_eq!(harness.app().transport_time_mode.get(), 0);
    }

    #[test]
    fn smpte_position_formats_frames_and_clamps_invalid_input() {
        assert_eq!(format_smpte_position(0.0, 30), "00:00:00:00");
        assert_eq!(format_smpte_position(2.0, 30), "00:00:02:00");
        assert_eq!(format_smpte_position(1.5, 30), "00:00:01:15");
        assert_eq!(format_smpte_position(3661.96, 25), "01:01:01:24");
        assert_eq!(format_smpte_position(f64::NAN, 30), "00:00:00:00");
        assert_eq!(format_smpte_position(-4.0, 0), "00:00:00:00");
    }
}
