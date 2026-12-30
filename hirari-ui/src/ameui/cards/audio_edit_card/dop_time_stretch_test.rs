    #[test]
    fn dop_time_stretch_buttons_append_half_and_double_steps() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-dop-stretch-ui-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 1_200;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for _ in 0..frames {
            bytes.extend(8192i16.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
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
        let half = harness
            .find_button_by_action("audioedit.dop.add_stretch_half")
            .expect("DOP +STR x0.5 button must paint");
        assert!(harness.click_button(half).unwrap());
        harness.refresh().unwrap();
        let double = harness
            .find_button_by_action("audioedit.dop.add_stretch_double")
            .expect("DOP +STR x2 button must paint");
        assert!(harness.click_button(double).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0]["operation"], "time_stretch");
        assert!((steps[0]["parameter"].as_f64().unwrap() - 0.5).abs() < 1.0e-6);
        assert_eq!(steps[1]["operation"], "time_stretch");
        assert!((steps[1]["parameter"].as_f64().unwrap() - 2.0).abs() < 1.0e-6);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP TIME_STRETCH ADDED")
        );
        let _ = std::fs::remove_file(&wav);
    }
