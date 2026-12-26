

    #[test]
    fn previews_arrange_toolbar_auto_mode() {
        let Ok(output) = std::env::var("HIRARI_AUTO_MODE_SHOT") else {
            return;
        };
        let app = test_app();
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(harness.find_button("AUTO READ").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn refresh_again_preserves_tracks_and_clip_selection() {
        let app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // 0.1 s of mono 48 kHz tone so the track carries a real clip.
        let wav = std::env::temp_dir().join(format!(
            "hirari-refresh-test-{}-{}.wav",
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
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for i in 0..frames {
            let sample: i16 = if i % 2 == 0 { 10_000 } else { -10_000 };
            bytes.extend(sample.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));

        app.refresh_arrange_state(&core);
        let clip_id = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| item.clips.first())
            .map(|clip| clip.id)
            .expect("audio clip must exist after refresh");
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        app.selected_clips.set(vec![(track, clip_id)]);
        app.piano_track.set(track);

        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), 1);
        assert_eq!(app.tracks.get()[0].id, track);
        assert_eq!(app.tracks.get()[0].clips.len(), 1);
        assert_eq!(app.selected_clip.get(), Some((track, clip_id)));
        assert_eq!(app.selected_clips.get(), vec![(track, clip_id)]);
        assert_eq!(app.piano_track.get(), track);
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn new_project_refresh_publishes_instead_of_keeping_last_good() {
        let app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        assert_ne!(core.add_audio_track(), 0);
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), 2);
        let published_rev = app.arrange_layout_revision.get();
        assert_ne!(published_rev, 0, "a publish must store its layout revision");

        // `new_project` bootstraps one audio track, so the refresh must
        // replace the previous project's two tracks with that one
        // instead of keeping the last good arrangement.
        core.new_project();
        app.refresh_arrange_state(&core);
        assert_eq!(
            app.tracks.get().len(),
            1,
            "the new project's arrangement must publish over the last good one"
        );
        assert_eq!(
            app.arrange_layout_revision.get(),
            core.project_layout_revision(),
            "the publish stores the new revision"
        );

        // Removing the last track advances the revision again, so the
        // legitimately empty layout publishes instead of being kept.
        let bootstrap_id = app.tracks.get()[0].id;
        assert!(core.remove_track(bootstrap_id));
        app.refresh_arrange_state(&core);
        assert!(
            app.tracks.get().is_empty(),
            "an empty layout at an advanced revision must publish legitimately"
        );
        assert_eq!(
            app.arrange_layout_revision.get(),
            core.project_layout_revision(),
            "the empty publish stores the new revision"
        );
    }

    #[test]
    fn recovery_notice_surfaces_before_the_load_early_return_without_autosave() {
        let mut app = test_app();
        let _core = app.core.clone().expect("headless core must initialize");
        let dir = fixture_dir();
        let recovery = dir.join("autosave.hirari");
        app.recovery_notice = Some(recovery.clone());
        app.recovery_seen.set(false);
        let due_before = std::time::Instant::now() - std::time::Duration::from_secs(1);
        app.autosave_due.set(due_before);
        // A pending load makes poll_engine return right after its
        // project-load poll; the notice must still surface first.
        app.project_load_request
            .set(Some((dir.join("fixture.hirari"), false)));

        app.poll_engine();

        assert!(app.recovery_seen.get(), "notice must be consumed once");
        assert!(
            app.status.get().contains(&format!(
                "AUTOSAVE RECOVERY AVAILABLE: {}",
                recovery.display()
            )),
            "status must surface the recovery notice: {}",
            app.status.get()
        );
        assert_eq!(
            app.autosave_due.get(),
            due_before,
            "the timed autosave must not run (or advance its due) during the load"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn busy_export_retries_autosave_next_tick_instead_of_advancing_due() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        assert_ne!(core.add_audio_track(), 0);
        assert!(app.project_dirty(), "the autosave must have work to do");
        let past_due = std::time::Instant::now() - std::time::Duration::from_secs(10);
        app.autosave_due.set(past_due);
        app.audio_export_active.set(true);
        assert!(app.audio_export_busy());

        app.poll_engine();

        let due = app.autosave_due.get();
        assert!(
            due <= std::time::Instant::now(),
            "a busy autosave retries next tick instead of waiting a full interval"
        );
        assert!(
            due < past_due + std::time::Duration::from_secs(300),
            "the busy poll must not advance the due by the autosave interval"
        );
        assert!(app.project_dirty(), "no write was attempted while busy");
    }

    #[test]
    fn claim_ticker_wins_only_once() {
        let app = test_app();
        assert!(app.claim_ticker(), "first claim starts the ticker");
        assert!(!app.claim_ticker(), "second claim must not spawn another");
        assert!(!app.claim_ticker());
    }
