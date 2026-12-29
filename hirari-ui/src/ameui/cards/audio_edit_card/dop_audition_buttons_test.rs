    #[test]
    fn dop_audition_and_dry_buttons_preview_without_applying() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-dop-audition-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 4_800;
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
        assert!(core.append_region_processing(track, clip_id as u32, 1, "reverse", 0.0, true));
        let undo_before = core.undo_depth();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1400,
                height: 2400,
            },
        )
        .unwrap();
        let audition = harness
            .find_button_by_action("audioedit.dop.audition")
            .expect("AUDITION button must paint");
        assert!(harness.click_button(audition).unwrap());
        harness.refresh().unwrap();
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP AUDITION PLAYING")
        );
        assert_eq!(core.undo_depth(), undo_before, "audition is not undoable");
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        assert_eq!(
            history["steps"].as_array().map_or(0, Vec::len),
            1,
            "audition must not apply the chain"
        );
        let dry = harness
            .find_button_by_action("audioedit.dop.audition_dry")
            .expect("DRY button must paint");
        assert!(harness.click_button(dry).unwrap());
        harness.refresh().unwrap();
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP DRY AUDITION PLAYING")
        );
        assert_eq!(core.undo_depth(), undo_before);
        assert!(core.clear_region_processing(track, clip_id as u32));
        harness.refresh().unwrap();
        let audition = harness
            .find_button_by_action("audioedit.dop.audition")
            .expect("AUDITION button still paints");
        assert!(harness.click_button(audition).unwrap());
        harness.refresh().unwrap();
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP AUDITION FAILED")
        );
        let _ = std::fs::remove_file(&wav);
    }
