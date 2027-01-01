    #[test]
    fn dop_filter_buttons_append_and_adjust_cutoff() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-dop-filter-ui-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 4_800;
        let samples: Vec<f32> = (0..frames)
            .map(|frame| (frame as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin() * 0.25)
            .collect();
        assert!(hirari_core_bridge::export::write_wav_pcm16(&wav, &samples, 48_000, 1).is_ok());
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
        let hpf = harness
            .find_button_by_action("audioedit.dop.add_highpass")
            .expect("DOP +HPF button must paint");
        assert!(harness.click_button(hpf).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        assert_eq!(history["steps"][0]["operation"], "high_pass");
        assert!((history["steps"][0]["parameter"].as_f64().unwrap() - 1000.0).abs() < 1.0e-4);
        let step_id = history["steps"][0]["id"].as_u64().expect("step id");
        let up = harness
            .find_button_by_action(&format!("audioedit.dop.param_up.{step_id}"))
            .expect("P+ button must paint for filter step");
        assert!(harness.click_button(up).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        assert!((history["steps"][0]["parameter"].as_f64().unwrap() - 1100.0).abs() < 1.0e-4);
        let lpf = harness
            .find_button_by_action("audioedit.dop.add_lowpass")
            .expect("DOP +LPF button must paint");
        assert!(harness.click_button(lpf).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        assert!(history["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .any(|step| step["operation"] == "low_pass"));
        let bpf = harness
            .find_button_by_action("audioedit.dop.add_bandpass")
            .expect("DOP +BPF button must paint");
        assert!(harness.click_button(bpf).unwrap());
        harness.refresh().unwrap();
        let notch = harness
            .find_button_by_action("audioedit.dop.add_notch")
            .expect("DOP +NOTCH button must paint");
        assert!(harness.click_button(notch).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        let bpf_step = steps
            .iter()
            .find(|step| step["operation"] == "band_pass")
            .expect("band-pass step");
        assert!((bpf_step["parameter"].as_f64().unwrap() - 1000.0).abs() < 1.0e-4);
        assert!(steps.iter().any(|step| step["operation"] == "notch"));
        let _ = std::fs::remove_file(&wav);
    }
