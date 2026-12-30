#[cfg(test)]
mod engine_performance_row_tests {
    use super::*;

    #[test]
    fn diagnostics_performance_row_resets_engine_metrics() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let mut left = vec![0.0f32; 512];
        let mut right = vec![0.0f32; 512];
        assert!(core.process_audio_block(&mut left, &mut right));
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_diagnostics.set(true);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 3000,
            },
        )
        .unwrap();
        let reset = harness
            .find_button_by_action("diagnostics.reset_metrics")
            .expect("RESET METRICS button must paint");
        assert!(harness.click_button(reset).unwrap());
        harness.refresh().unwrap();
        assert_eq!(harness.app().status.get(), "ENGINE METRICS RESET");
        let metrics: serde_json::Value =
            serde_json::from_str(&core.engine_performance_json()).expect("performance JSON");
        assert_eq!(metrics["callback_count"], 0);
        assert_eq!(metrics["dsp_load_peak"], 0.0);
    }
}
