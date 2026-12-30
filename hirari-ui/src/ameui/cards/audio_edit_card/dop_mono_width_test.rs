    #[test]
    fn dop_mono_and_stereo_width_buttons_append_steps() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-dop-mono-width-ui-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 1_024;
        let mut samples = Vec::with_capacity(frames as usize * 2);
        for _ in 0..frames {
            samples.push(0.5f32);
            samples.push(-0.25f32);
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
                height: 2600,
            },
        )
        .unwrap();
        for action in [
            "audioedit.dop.add_mono",
            "audioedit.dop.add_width_half",
            "audioedit.dop.add_width_wide",
        ] {
            let button = harness
                .find_button_by_action(action)
                .unwrap_or_else(|| panic!("{action} button must paint"));
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
        }
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0]["operation"], "mono");
        assert_eq!(steps[1]["operation"], "stereo_width");
        assert!((steps[1]["parameter"].as_f64().unwrap() - 0.5).abs() < 1.0e-6);
        assert_eq!(steps[2]["operation"], "stereo_width");
        assert!((steps[2]["parameter"].as_f64().unwrap() - 1.5).abs() < 1.0e-6);
        let _ = std::fs::remove_file(&wav);
    }
