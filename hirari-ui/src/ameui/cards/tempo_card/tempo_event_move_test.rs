#[cfg(test)]
mod tempo_event_move_tests {
    use super::*;

    #[test]
    fn tempo_event_move_nudges_selected_event_by_snap_step_and_refuses() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tempo_event(0.0, 120.0, false));
        assert!(core.set_tempo_event(8.0, 120.0, false));
        assert!(core.set_tempo_event(40.0, 120.0, false));
        assert!(core.set_tempo_event(44.0, 90.0, true));
        assert!(core.set_tempo_event(48.0, 100.0, false));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let events = parse_tempo_events(&core.get_tempo_events());
        let target = events
            .iter()
            .position(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-6)
            .expect("44-beat event seeded");
        app.tempo_event_selected.set(target as u32);
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("BEAT+").is_some(), "BEAT+ must paint");
        assert!(harness.find_button("BEAT-").is_some(), "BEAT- must paint");
        assert!(apply_tempo_event_move(
            &core,
            &harness.app().tempo_event_selected,
            1.0,
            &harness.app().status,
        ));
        let moved = parse_tempo_events(&core.get_tempo_events());
        assert!(moved
            .iter()
            .any(|(beat, bpm, ramp)| (*beat - 45.0).abs() < 1.0e-3
                && (*bpm - 90.0).abs() < 1.0e-6
                && *ramp), "moved events: {moved:?}");
        assert!(!moved
            .iter()
            .any(|(beat, _, _)| (*beat - 44.0).abs() < 1.0e-3));
        assert_eq!(
            harness.app().status.get(),
            "TEMPO EVENT → 45.00 BEATS · 90.0 BPM"
        );
        // Occupied target refuses without changing the map. The engine's
        // world-beat coordinates under a varying tempo can drift from
        // the requested beat, so aim at an existing event's read-back beat.
        let selected = harness.app().tempo_event_selected.get() as usize;
        assert!((moved[selected].0 - 45.0).abs() < 1.0e-3);
        let other_beat = moved
            .iter()
            .enumerate()
            .find(|(index, (beat, _, _))| *index != selected && *beat > 1.0)
            .map(|(_, (beat, _, _))| *beat)
            .expect("another non-base tempo event exists");
        assert!(!apply_tempo_event_move(
            &core,
            &harness.app().tempo_event_selected,
            other_beat - moved[selected].0,
            &harness.app().status,
        ));
        assert_eq!(harness.app().status.get(), "TEMPO EVENT TARGET OCCUPIED");
        // Base event is refused.
        let base_index = parse_tempo_events(&core.get_tempo_events())
            .iter()
            .position(|(beat, _, _)| beat.abs() < 1.0e-6)
            .expect("base event exists");
        harness.app().tempo_event_selected.set(base_index as u32);
        assert!(!apply_tempo_event_move(
            &core,
            &harness.app().tempo_event_selected,
            1.0,
            &harness.app().status,
        ));
        assert_eq!(harness.app().status.get(), "TEMPO EVENT MOVE REFUSED");
    }
}
