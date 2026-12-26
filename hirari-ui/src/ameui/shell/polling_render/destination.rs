
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn destination() -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("hirari-export-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        folder
    }

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
    }

    fn wait_for_dialog(app: &HirariAmeApp, core: &HirariCore) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.audio_export_request.borrow().is_some() && Instant::now() < deadline {
            app.poll_audio_export_dialog(core);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            app.audio_export_request.borrow().is_none(),
            "picker callback timed out"
        );
    }

    fn wait_for_render(app: &mut HirariAmeApp) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.audio_export_busy() && Instant::now() < deadline {
            app.poll_render();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            !app.audio_export_busy(),
            "export did not reach a terminal state"
        );
    }

    #[test]
    fn pause_and_resume_buttons_drive_the_bounce() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        // A long cycle range keeps the offline bounce in flight long
        // enough to pause it deterministically.
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(64.0);
        app.export_format.set(0);
        app.export_tail_index.set(0);
        let dir = destination();
        let path = dir.join("long cycle.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(dir.join("long cycle"));
        invoke(&mut app, "export.bounce_selection");
        wait_for_dialog(&app, &core);
        assert!(app.audio_export_active.get());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !core.pause_render() {
            assert!(Instant::now() < deadline, "export never became pausable");
            std::thread::sleep(Duration::from_millis(2));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.poll_render();
            if app.render_caption.get() == "Export paused" {
                break;
            }
            assert!(Instant::now() < deadline, "export did not pause");
            std::thread::sleep(Duration::from_millis(2));
        }

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let pause = harness
            .find_button("Pause export")
            .expect("pause button must paint");
        assert!(
            !harness.click_button(pause).unwrap(),
            "pause must be disabled while already paused"
        );
        if let Ok(output) = std::env::var("HIRARI_PAUSE_SHOT") {
            harness
                .render_frame_png(std::path::Path::new(&output))
                .unwrap();
        }
        let resume = harness
            .find_button("Resume export")
            .expect("resume button must paint");
        assert!(harness.click_button(resume).unwrap(), "resume must engage");

        let deadline = Instant::now() + Duration::from_secs(30);
        while harness.app().audio_export_busy() {
            harness.app_mut().poll_render();
            assert!(
                Instant::now() < deadline,
                "export did not finish after resume"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(harness.app().render_caption.get(), "Audio exported");
        let wav = std::fs::read(&path).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn auto_separate_bounce_writes_stems_when_enabled_and_stays_idle_when_off() {
        // Batch 557: the opt-in auto-split helper writes the
        // four plane files beside a finished WAV bounce only
        // when enabled, and captions the outcome.
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let dir = destination();
        let path = dir.join("bounce.wav");
        let frames = 8192usize;
        let mut samples = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let t = i as f64;
            let center = 0.5 * (2.0 * std::f64::consts::PI * 32.0 * t / 2048.0).sin();
            let side = 0.5 * (2.0 * std::f64::consts::PI * 96.0 * t / 2048.0).sin();
            samples[2 * i] = (center + side) as f32;
            samples[2 * i + 1] = (center - side) as f32;
        }
        hirari_core_bridge::export::write_wav_pcm16(&path, &samples, 48_000, 2).unwrap();
        app.render_caption.set("Audio exported".to_owned());

        app.maybe_auto_separate_bounce(&core, &path);
        assert!(
            !dir.join("bounce_vocals.wav").exists(),
            "disabled auto-split must not write stems"
        );
        assert_eq!(app.render_caption.get(), "Audio exported");

        // Batch 558: while a loudness settle is still pending
        // (caption "Normalizing loudness…") the synchronous
        // entry point stays idle — the async harvest splits
        // after the outcome lands instead.
        app.export_auto_separate.set(true);
        app.render_caption.set("Normalizing loudness…".to_owned());
        app.maybe_auto_separate_bounce(&core, &path);
        assert!(
            !dir.join("bounce_vocals.wav").exists(),
            "pending loudness settle must not split yet"
        );
        app.render_caption.set("Audio exported".to_owned());
        app.maybe_auto_separate_bounce(&core, &path);
        for name in ["vocals", "drums", "bass", "other"] {
            assert!(
                dir.join(format!("bounce_{name}.wav")).exists(),
                "{name} stem file must exist beside the bounce"
            );
        }
        assert!(
            app.render_caption
                .get()
                .contains("stems separated beside it"),
            "caption must report the split: {}",
            app.render_caption.get()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cycle_export_keeps_the_selected_path_format_and_frame_range() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.cycle_start_beats.set(1.0);
        app.cycle_end_beats.set(1.5);
        app.export_format.set(3);
        app.export_tail_index.set(5);
        let dir = destination();
        let path = dir.join("chosen cycle.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(dir.join("chosen cycle"));
        invoke(&mut app, "export.bounce_selection");
        // The picker must retain the initial settings even if state changes
        // before its result is delivered back to the UI.
        app.export_format.set(0);
        app.cycle_end_beats.set(6.0);
        wait_for_dialog(&app, &core);
        assert!(app.audio_export_active.get());
        wait_for_render(&mut app);
        assert_eq!(app.render_caption.get(), "Audio exported");
        assert_eq!(app.audio_export_destination.get(), Some(path.clone()));
        let wav = std::fs::read(&path).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        let fmt_chunk = wav.windows(4).position(|window| window == b"fmt ").unwrap();
        assert_eq!(
            u16::from_le_bytes(wav[fmt_chunk + 22..fmt_chunk + 24].try_into().unwrap()),
            24
        );
        let chunk = wav.windows(4).position(|window| window == b"data").unwrap();
        let data_len = u32::from_le_bytes(wav[chunk + 4..chunk + 8].try_into().unwrap());
        let frames = core.beats_to_samples(1.5) - core.beats_to_samples(1.0);
        assert_eq!(u64::from(data_len), frames * 2 * 3);

        ame_ui::platform::test_hooks::set_next_save_dialog(&path);
        invoke(&mut app, "spotlight.render master");
        wait_for_dialog(&app, &core);
        assert!(app.render_caption.get().contains("already exists"));
        assert_eq!(std::fs::read(&path).unwrap(), wav);
        app.poll_render();
        assert!(app.render_caption.get().contains("already exists"));

        let mix = dir.join("separate mix.wav");
        app.export_format.set(2);
        app.export_tail_index.set(1);
        ame_ui::platform::test_hooks::set_next_save_dialog(&mix);
        invoke(&mut app, "export.render");
        wait_for_dialog(&app, &core);
        wait_for_render(&mut app);
        assert_eq!(app.render_caption.get(), "Audio exported");
        assert_eq!(app.audio_export_destination.get(), Some(mix.clone()));
        assert!(core.validate_render_output(mix.to_str().unwrap(), false));
        if let Ok(shot) = std::env::var("HIRARI_AUDIO_EXPORT_SHOT") {
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 806,
                },
            )
            .unwrap();
            harness.set_full_bleed(true).unwrap();
            harness
                .render_frame_png(std::path::Path::new(&shot))
                .unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn enqueue_queue_job(core: &HirariCore, name: &str) {
        let job = serde_json::json!({
            "name": name,
            "codec": "WAV",
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": false,
            "lufs_target": -23.0,
        });
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job.to_string())).unwrap();
        assert_eq!(response["ok"], true, "enqueue {name}: {response}");
    }

    fn queue_snapshot_jobs(core: &HirariCore) -> Vec<String> {
        let snapshot: serde_json::Value =
            serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
        snapshot["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|job| job["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// App whose project renders for a while (a long note), with the
    /// given queue jobs enqueued, ready for a RUN QUEUE pick of `dir`.
    fn queue_run_app(
        jobs: &[&str],
        beats: f64,
    ) -> (HirariAmeApp, std::rc::Rc<HirariCore>, PathBuf) {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(beats);
        core.set_midi_note(track, 60, 100, start, length);
        for job in jobs {
            enqueue_queue_job(&core, job);
        }
        let dir = destination();
        (app, core, dir)
    }

    #[test]
    fn export_queue_poll_starts_one_async_job_at_a_time() {
        let (mut app, core, dir) = queue_run_app(&["queue-a", "queue-b"], 16.0);
        push_dialog_outcome(
            &app.pending_export_queue,
            DialogOutcome::Picked(dir.clone()),
        );

        // The poll that consumes the pick only starts job 1 on the
        // render worker: it returns long before the multi-second
        // bounce could finish, nothing is removed or published yet.
        let started = Instant::now();
        app.poll_engine();
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(100),
            "starting a queue job blocked the poll for {elapsed:?}"
        );
        assert!(app.audio_export_active.get(), "job 1 must be started");
        assert!(
            app.render_caption.get().contains("job 1/2"),
            "caption: {}",
            app.render_caption.get()
        );
        assert_eq!(queue_snapshot_jobs(&core), ["queue-a", "queue-b"]);
        // The worker may already hold streaming temp files in the
        // folder, but no published job file exists yet — the sync
        // executor would have written both within this poll.
        assert!(
            !dir.join("queue-a.wav").exists() && !dir.join("queue-b.wav").exists(),
            "no job may be rendered synchronously by the starting poll"
        );

        // Later polls advance the queue one settle at a time. Like
        // the other bounce tests, advancement runs through
        // `poll_render` (the settle + drive path); a full
        // `poll_engine` is exercised again once the bounce is idle.
        let mut saw_job_two = false;
        let deadline = Instant::now() + Duration::from_secs(30);
        while !app.render_caption.get().contains("Export queue finished") {
            app.poll_render();
            saw_job_two |= app.render_caption.get().contains("job 2/2");
            assert!(
                Instant::now() < deadline,
                "queue never finished; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..3 {
            app.poll_engine();
        }
        assert!(saw_job_two, "caption never showed job 2 of 2");
        assert!(
            app.transport_feedback
                .get()
                .unwrap_or_default()
                .contains("Export queue finished: 2"),
            "feedback: {:?}",
            app.transport_feedback.get()
        );
        assert!(queue_snapshot_jobs(&core).is_empty());
        for name in ["queue-a.wav", "queue-b.wav"] {
            let wav = std::fs::read(dir.join(name)).unwrap();
            assert_eq!(&wav[..4], b"RIFF", "{name} must be a WAV render");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_queue_cancel_drops_in_flight_job_and_keeps_remaining() {
        let (mut app, core, dir) = queue_run_app(&["queue-a", "queue-b"], 16.0);
        push_dialog_outcome(
            &app.pending_export_queue,
            DialogOutcome::Picked(dir.clone()),
        );
        app.poll_engine();
        assert!(app.audio_export_active.get(), "job 1 must be started");
        assert!(app.render_caption.get().contains("job 1/2"));

        // Cancel through the export.cancel action while job 1 renders;
        // settle advancement uses `poll_render` like the other bounce
        // tests, then idle full polls prove the run does not restart.
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.render_caption.get() != "Export cancelled" {
            if !app.audio_export_cancelling.get() {
                invoke(&mut app, "export.cancel");
            }
            app.poll_render();
            assert!(
                Instant::now() < deadline,
                "cancel never settled; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!app.audio_export_busy());

        // The cancelled job is dropped; the remaining job stays queued
        // and is never started by later polls.
        assert_eq!(queue_snapshot_jobs(&core), ["queue-b"]);
        for _ in 0..5 {
            app.poll_engine();
        }
        assert_eq!(queue_snapshot_jobs(&core), ["queue-b"]);
        assert!(
            !dir.join("queue-b.wav").exists(),
            "cancelled run must not render the next job"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cancelling_between_stems_rolls_back_the_already_published_stem() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        assert_ne!(core.add_audio_track(), 0);
        assert_ne!(core.add_audio_track(), 0);
        let dir = destination();
        app.export_tail_index.set(0);
        ame_ui::platform::test_hooks::set_next_folder_dialog(&dir);
        invoke(&mut app, "export.stems");
        wait_for_dialog(&app, &core);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !core
            .get_bounce_status()
            .is_some_and(|(state, _)| state == 3)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(core.get_bounce_status().unwrap().0, 3);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        invoke(&mut app, "export.cancel");
        wait_for_render(&mut app);
        assert_eq!(app.render_caption.get(), "Export cancelled");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stem_encode_destination_swaps_extension_and_suffixes_collisions() {
        let wav = PathBuf::from("/tmp/hirari-stems/Kick.wav");
        // Free destination: straight extension swap (AAC publishes .m4a).
        assert_eq!(
            stem_encode_destination_with(&wav, "flac", |_| false),
            PathBuf::from("/tmp/hirari-stems/Kick.flac")
        );
        assert_eq!(
            stem_encode_destination_with(&wav, single_export_codec(7).unwrap().1, |_| false),
            PathBuf::from("/tmp/hirari-stems/Kick.m4a")
        );
        // Taken paths suffix _2, _3, … like the queue's naming.
        let taken = vec![
            PathBuf::from("/tmp/hirari-stems/Kick.flac"),
            PathBuf::from("/tmp/hirari-stems/Kick_2.flac"),
        ];
        assert_eq!(
            stem_encode_destination_with(&wav, "flac", |path| taken.contains(&path.to_path_buf())),
            PathBuf::from("/tmp/hirari-stems/Kick_3.flac")
        );
        // The filesystem wrapper suffixes a real pre-existing file.
        let dir = destination();
        std::fs::write(dir.join("Snare.flac"), b"already here").unwrap();
        assert_eq!(
            stem_encode_destination(&dir.join("Snare.wav"), "flac"),
            dir.join("Snare_2.flac")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ffmpeg_gate_failure_detail_reuses_the_core_gate_document() {
        assert_eq!(ffmpeg_gate_failure_detail(r#"{"ok":true}"#), None);
        assert_eq!(
            ffmpeg_gate_failure_detail(
                r#"{"ok":false,"code":"ffmpeg_unavailable","error":"ffmpeg is required to encode FLAC"}"#
            ),
            Some("ffmpeg is required to encode FLAC".to_owned())
        );
        assert_eq!(
            ffmpeg_gate_failure_detail(r#"{"ok":false,"code":"ffmpeg_unavailable"}"#),
            Some("ffmpeg_unavailable".to_owned())
        );
        // A malformed document never passes the gate silently.
        let detail = ffmpeg_gate_failure_detail("not json").expect("malformed gate must fail");
        assert!(detail.contains("ffmpeg"), "detail: {detail}");
    }

    #[test]
    fn stem_encode_captions_name_the_stem() {
        assert_eq!(
            stem_encode_progress_caption(1, 2, &PathBuf::from("Kick.wav")),
            "Encoding stem 1/2 · Kick"
        );
        assert_eq!(
            stem_encode_failure_caption(&PathBuf::from("Kick.wav"), "ffmpeg broke"),
            "Stem encode failed for Kick: ffmpeg broke"
        );
    }

    #[test]
    fn stem_encode_run_seeds_pending_and_clears_by_core() {
        let ptr = usize::MAX - 7;
        arm_stem_encode_run(ptr, "FLAC", "flac", 0);
        assert!(!stem_encode_pending_for(ptr));
        assert!(seed_stem_encode_run(
            ptr,
            vec![PathBuf::from("a.wav"), PathBuf::from("b.wav")]
        ));
        assert!(stem_encode_pending_for(ptr));
        // A different core neither seeds nor clears this run.
        assert!(!stem_encode_pending_for(ptr + 1));
        assert!(!seed_stem_encode_run(ptr + 1, vec![PathBuf::from("c.wav")]));
        clear_stem_encode_run(ptr + 1);
        assert!(stem_encode_pending_for(ptr));
        clear_stem_encode_run(ptr);
        assert!(!stem_encode_pending_for(ptr));
        assert!(!seed_stem_encode_run(ptr, vec![PathBuf::from("a.wav")]));
    }

    #[test]
    fn flac_stems_encode_at_settle_and_consume_wavs() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        assert_ne!(core.add_audio_track(), 0);
        assert_ne!(core.add_audio_track(), 0);
        app.export_format.set(4);
        app.export_tail_index.set(0);
        let dir = destination();

        // Without ffmpeg the gate must fail before any batch starts,
        // naming ffmpeg and writing nothing (core gate parity).
        let gate: serde_json::Value =
            serde_json::from_str(&core.export_ffmpeg_gate_json("FLAC")).unwrap();
        if gate["ok"].as_bool() != Some(true) {
            ame_ui::platform::test_hooks::set_next_folder_dialog(&dir);
            invoke(&mut app, "export.stems");
            wait_for_dialog(&app, &core);
            assert!(
                app.render_caption.get().contains("ffmpeg"),
                "caption: {}",
                app.render_caption.get()
            );
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
            std::fs::remove_dir_all(dir).unwrap();
            return;
        }

        ame_ui::platform::test_hooks::set_next_folder_dialog(&dir);
        invoke(&mut app, "export.stems");
        wait_for_dialog(&app, &core);
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.audio_export_busy() {
            app.poll_render();
            assert!(
                Instant::now() < deadline,
                "stem encode never finished; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(2));
        }

        let mut flacs = Vec::new();
        let mut wavs = 0usize;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            match path.extension().and_then(|ext| ext.to_str()) {
                Some("flac") => flacs.push(path),
                Some("wav") => wavs += 1,
                other => panic!("unexpected stem output {path:?}: {other:?}"),
            }
        }
        assert!(flacs.len() >= 2, "added tracks must stem out: {flacs:?}");
        assert_eq!(wavs, 0, "encode must consume every stem WAV: {flacs:?}");
        for flac in &flacs {
            assert_eq!(
                &std::fs::read(flac).unwrap()[..4],
                b"fLaC",
                "{} must be a FLAC file",
                flac.display()
            );
        }
        let expected = format!("Exported {} stems", flacs.len());
        assert_eq!(app.render_caption.get(), expected);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some(expected.as_str())
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Hand-decoded PCM16 WAV (fmt + data chunks) for loudness
    /// remeasurement of a published bounce.
    fn decode_pcm16_wav(path: &std::path::Path) -> (Vec<f32>, u16, u32) {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[..4], b"RIFF", "{path:?} must be a WAV render");
        let fmt = bytes.windows(4).position(|w| w == b"fmt ").unwrap();
        let channels = u16::from_le_bytes(bytes[fmt + 10..fmt + 12].try_into().unwrap());
        let rate = u32::from_le_bytes(bytes[fmt + 12..fmt + 16].try_into().unwrap());
        let data = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
        let samples = bytes[data..]
            .chunks_exact(2)
            .map(|chunk| f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32768.0)
            .collect::<Vec<_>>();
        (samples, channels, rate)
    }

    fn note_project(app: &HirariAmeApp, core: &HirariCore, beats: f64) -> u32 {
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(beats);
        core.set_midi_note(track, 60, 100, start, length);
        track
    }

    #[test]
    fn loudness_caption_reached_target_is_unchanged() {
        // Reached target: byte-identical to the caption before the
        // outcome existed.
        let outcome = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 5.0,
            achieved_lufs: Some(-14.0),
            ceiling_capped: false,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        assert_eq!(
            loudness_normalized_caption(&outcome, -14.0),
            "Audio exported · normalized to -14 LUFS (+5.0 dB)"
        );
    }

    #[test]
    fn loudness_caption_ceiling_capped_is_honest() {
        // Ceiling-bound programme: the caption must name the achieved
        // loudness and must not claim the target was reached.
        let outcome = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 2.0,
            achieved_lufs: Some(-18.0),
            ceiling_capped: true,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        let caption = loudness_normalized_caption(&outcome, -14.0);
        assert_eq!(
            caption,
            "Audio exported · normalized toward -14 LUFS — ceiling-capped at -18.0 LUFS (+2.0 dB)"
        );
        assert!(
            !caption.contains("normalized to -14 LUFS"),
            "caption: {caption}"
        );
    }

    #[test]
    fn loudness_caption_unmeasured_fallback_is_honest() {
        // Unmeasurable programme peak-normalized by the fallback:
        // the caption names the peak ceiling and carries no LUFS
        // claim at all.
        let outcome = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 25.0,
            achieved_lufs: None,
            ceiling_capped: false,
            peak_normalized_fallback: true,
            ceiling_dbtp: -1.0,
        };
        let caption = loudness_normalized_caption(&outcome, -14.0);
        assert_eq!(
            caption,
            "Audio exported · peak-normalized to -1 dBTP (loudness unmeasured)"
        );
        assert!(!caption.contains("LUFS"), "caption: {caption}");
    }

    #[test]
    fn queue_loudness_captions_reached_capped_and_fallback() {
        // Reached target: the job caption appends the same suffix
        // the single-WAV caption carries.
        let reached = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 3.5,
            achieved_lufs: Some(-23.0),
            ceiling_capped: false,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        let suffix = loudness_outcome_suffix(&reached, -23.0);
        assert_eq!(suffix, "normalized to -23 LUFS (+3.5 dB)");
        assert_eq!(
            queue_job_completed_caption(1, 2, "queue-a", Some(&suffix)),
            "Exported queue job 1/2: queue-a · normalized to -23 LUFS (+3.5 dB)"
        );
        assert_eq!(
            queue_finished_caption(2, std::path::Path::new("/tmp/q"), Some(&suffix)),
            "Export queue finished: 2 file(s) in /tmp/q · normalized to -23 LUFS (+3.5 dB)"
        );

        // Ceiling-capped: names the achieved loudness, never claims
        // the target was reached.
        let capped = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 1.0,
            achieved_lufs: Some(-25.5),
            ceiling_capped: true,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        let suffix = loudness_outcome_suffix(&capped, -23.0);
        assert_eq!(
            queue_job_completed_caption(2, 2, "queue-b", Some(&suffix)),
            "Exported queue job 2/2: queue-b · normalized toward -23 LUFS — ceiling-capped at -25.5 LUFS (+1.0 dB)"
        );

        // Unmeasured fallback: peak wording, no LUFS claim anywhere.
        let fallback = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 9.0,
            achieved_lufs: None,
            ceiling_capped: false,
            peak_normalized_fallback: true,
            ceiling_dbtp: -2.0,
        };
        let suffix = loudness_outcome_suffix(&fallback, -23.0);
        assert_eq!(suffix, "peak-normalized to -2 dBTP (loudness unmeasured)");
        let caption = queue_job_completed_caption(1, 1, "queue-c", Some(&suffix));
        assert!(!caption.contains("LUFS"), "caption: {caption}");
    }

    #[test]
    fn queue_captions_without_loudness_suffix_are_unchanged() {
        // Normalize off (no suffix): byte-identical to the captions
        // before queue loudness surfacing existed.
        assert_eq!(
            queue_job_completed_caption(1, 3, "plain", None),
            "Exported queue job 1/3: plain"
        );
        assert_eq!(
            queue_finished_caption(3, std::path::Path::new("/tmp/q"), None),
            "Export queue finished: 3 file(s) in /tmp/q"
        );
    }
