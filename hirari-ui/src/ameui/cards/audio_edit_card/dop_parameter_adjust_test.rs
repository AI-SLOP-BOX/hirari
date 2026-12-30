    #[test]
    fn dop_parameter_buttons_adjust_step_values() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-dop-param-ui-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 1_024;
        let mut samples = Vec::with_capacity(frames as usize * 2);
        for _ in 0..frames {
            samples.push(0.4f32);
            samples.push(-0.2f32);
        }
        assert!(hirari_core_bridge::export::write_wav_pcm16(&wav, &samples, 48_000, 2).is_ok());
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| item.clips.first())
            .map(|clip| clip.id)
            .expect("audio clip must exist");
        app.selected_clip.set(Some((track, clip_id)));
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1400,
                height: 2800,
            },
        )
        .unwrap();
        let add = harness
            .find_button_by_action("audioedit.dop.add_stretch_double")
            .expect("DOP +STR x2 button must paint");
        assert!(harness.click_button(add).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let step_id = history["steps"][0]["id"].as_u64().expect("step id");
        let up_action = format!("audioedit.dop.param_up.{step_id}");
        let up = harness
            .find_button_by_action(&up_action)
            .expect("P+ button must paint");
        assert!(harness.click_button(up).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        assert!((history["steps"][0]["parameter"].as_f64().unwrap() - 2.05).abs() < 1.0e-4);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP PARAM UPDATED")
        );
        let down_action = format!("audioedit.dop.param_down.{step_id}");
        let down = harness
            .find_button_by_action(&down_action)
            .expect("P- button must paint");
        assert!(harness.click_button(down).unwrap());
        assert!(harness.click_button(down).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        assert!((history["steps"][0]["parameter"].as_f64().unwrap() - 1.95).abs() < 1.0e-4);
        let _ = std::fs::remove_file(&wav);
    }
