

    #[test]
    fn queue_wav_loudness_settle_decision_table() {
        use hirari_core_bridge::export::WavExportError;
        // Round-35 P2-3: only the true silence refusal deletes the
        // published file and fails the job.
        let silent = queue_wav_loudness_settle("queue-a", Err(WavExportError::SilentBuffer));
        assert_eq!(
            silent,
            QueueWavLoudnessSettle::Refused {
                message: "loudness normalize refused for queue-a: silent programme — no loudness to normalize"
                    .to_owned(),
            }
        );
        assert!(silent.removes_published_file() && silent.fails_job());

        // Decode-capacity refusal (the core decoder's sample-cap
        // message rides `Io`): keep the file, complete the job, and
        // caption the honest skipped suffix.
        let decode_cap = queue_wav_loudness_settle(
            "queue-a",
            Err(WavExportError::Io(
                "decoded audio exceeds the 512 MiB PCM limit".to_owned(),
            )),
        );
        assert_eq!(
            decode_cap,
            QueueWavLoudnessSettle::Skipped {
                suffix: "loudness normalize skipped: decoded audio exceeds the 512 MiB PCM limit"
                    .to_owned(),
            }
        );
        assert!(!decode_cap.removes_published_file() && !decode_cap.fails_job());
        let QueueWavLoudnessSettle::Skipped { suffix } = &decode_cap else {
            panic!("decode-cap must skip, not refuse: {decode_cap:?}");
        };
        assert_eq!(
            queue_job_completed_caption(1, 2, "queue-a", Some(suffix)),
            "Exported queue job 1/2: queue-a · loudness normalize skipped: decoded audio exceeds the 512 MiB PCM limit"
        );
        assert_eq!(
            queue_finished_caption(2, std::path::Path::new("/tmp/q"), Some(suffix)),
            "Export queue finished: 2 file(s) in /tmp/q · loudness normalize skipped: decoded audio exceeds the 512 MiB PCM limit"
        );

        // Plain IO and the remaining error classes keep the file too
        // (single-WAV parity): every non-silent variant skips.
        for (error, detail) in [
            (
                WavExportError::Io("disk went away".to_owned()),
                "disk went away",
            ),
            (WavExportError::FileTooLarge, "FileTooLarge"),
            (WavExportError::UnsupportedFormat, "UnsupportedFormat"),
            (WavExportError::InvalidSampleRate, "InvalidSampleRate"),
            (WavExportError::InvalidChannelCount, "InvalidChannelCount"),
            (WavExportError::EmptyBuffer, "EmptyBuffer"),
            (WavExportError::NonFiniteSample, "NonFiniteSample"),
            (WavExportError::IncompleteFrame, "IncompleteFrame"),
        ] {
            let decision = queue_wav_loudness_settle("queue-a", Err(error));
            assert_eq!(
                decision,
                QueueWavLoudnessSettle::Skipped {
                    suffix: format!("loudness normalize skipped: {detail}"),
                }
            );
            assert!(!decision.removes_published_file() && !decision.fails_job());
        }

        // Success keeps the normalized path untouched.
        let outcome = hirari_core_bridge::export::LoudnessNormalizeOutcome {
            applied_db: 3.5,
            achieved_lufs: Some(-23.0),
            ceiling_capped: false,
            peak_normalized_fallback: false,
            ceiling_dbtp: -1.0,
        };
        let normalized = queue_wav_loudness_settle("queue-a", Ok(outcome));
        assert_eq!(normalized, QueueWavLoudnessSettle::Normalized(outcome));
        assert!(!normalized.removes_published_file() && !normalized.fails_job());
    }

    #[test]
    fn spawned_settle_normalizes_and_captions_like_the_sync_path() {
        // Batch 439: the worker-thread settle lands the same gain +
        // caption as the synchronous measured settle, and the
        // silent refusal crosses as (true, _) and removes the file.
        use hirari_core_bridge::export::{integrated_lufs_for_export, write_wav_pcm16};

        let dir = destination();
        let path = dir.join("spawn-settle.wav");
        let mut source = Vec::with_capacity(48_000 * 2);
        for frame in 0..48_000 {
            let sample =
                0.1 * (2.0 * std::f64::consts::PI * 1000.0 * frame as f64 / 48_000.0).sin() as f32;
            source.push(sample);
            source.push(sample);
        }
        write_wav_pcm16(&path, &source, 48_000, 2).unwrap();
        let before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let target = before - 3.0;
        let receiver = spawn_single_wav_loudness_settle(path.clone(), target, -1.0);
        let result = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("settle worker must answer");
        let caption = single_wav_settle_caption(&result, &path, target);
        assert!(result.is_ok(), "settle must succeed: {caption}");
        assert!(
            caption.contains("normalized to") && caption.contains("LUFS"),
            "caption: {caption}"
        );
        assert!(path.exists(), "normalized file stays published");

        let silent_path = dir.join("spawn-settle-silent.wav");
        write_wav_pcm16(&silent_path, &vec![0.0; 4_800], 48_000, 1).unwrap();
        let receiver = spawn_single_wav_loudness_settle(silent_path.clone(), -14.0, -1.0);
        let result = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("silent settle worker must answer");
        assert!(
            matches!(&result, Err((true, _))),
            "silent programme must cross as a silent refusal: {result:?}"
        );
        let caption = single_wav_settle_caption(&result, &silent_path, -14.0);
        assert!(
            caption.contains("loudness normalize refused"),
            "caption: {caption}"
        );
        assert!(!silent_path.exists(), "silent refusal removes the file");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn spawned_queue_settle_normalizes_and_refuses_silence() {
        // Batch 440: the queue estimate-form settle thread lands
        // the same gain as the synchronous form, and silence
        // crosses as a silent refusal the poll-side decision maps
        // to Refused (file removal stays poll-side).
        use hirari_core_bridge::export::{integrated_lufs_for_export, write_wav_pcm16};

        let dir = destination();
        let path = dir.join("spawn-queue-settle.wav");
        let mut source = Vec::with_capacity(48_000 * 2);
        for frame in 0..48_000 {
            let sample =
                0.1 * (2.0 * std::f64::consts::PI * 1000.0 * frame as f64 / 48_000.0).sin() as f32;
            source.push(sample);
            source.push(sample);
        }
        write_wav_pcm16(&path, &source, 48_000, 2).unwrap();
        let before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let target = before - 3.0;
        let receiver = spawn_queue_wav_loudness_settle(path.clone(), target, -1.0);
        let result = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("queue settle worker must answer");
        let outcome = result.expect("queue settle must succeed");
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let after = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        assert!(
            (after - target).abs() < 0.5,
            "published file must land near target {target}: {after}"
        );
        assert!(!outcome.ceiling_capped);

        let silent_path = dir.join("spawn-queue-settle-silent.wav");
        write_wav_pcm16(&silent_path, &vec![0.0; 4_800], 48_000, 1).unwrap();
        let receiver = spawn_queue_wav_loudness_settle(silent_path.clone(), -14.0, -1.0);
        let result = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("silent queue settle worker must answer");
        assert!(
            matches!(&result, Err((true, _))),
            "silent programme must cross as a silent refusal: {result:?}"
        );
        assert!(
            silent_path.exists(),
            "removal is poll-side, not worker-side"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn loudness_caption_achieved_matches_remeasure_on_gate_straddle() {
        // Caption-level gate-straddle check (construction mirrors the
        // bridge test): the ≈−2.1 dB ceiling-bound turn-down pushes
        // quiet-tail blocks under the −70 LUFS gate, so the gated
        // result lands ~3 LU above the integrated+applied estimate.
        // The single-WAV caption must print the remeasured achieved
        // loudness (the measured settle wrapper's source), matching
        // an independent remeasure of the published file.
        use hirari_core_bridge::export::{integrated_lufs_for_export, write_wav_pcm16};

        let loud_amp = 0.080_f32;
        let medium_amp = loud_amp * 10f32.powf(-15.0 / 20.0);
        let quiet_amp = loud_amp * 10f32.powf(-48.0 / 20.0);
        let mut source = Vec::with_capacity(576_000 * 2);
        for (amplitude, frames) in [
            (loud_amp, 96_000usize),
            (medium_amp, 96_000),
            (quiet_amp, 384_000),
        ] {
            for frame in 0..frames {
                let sample = amplitude
                    * (2.0 * std::f64::consts::PI * 1000.0 * frame as f64 / 48_000.0).sin() as f32;
                source.push(sample);
                source.push(sample);
            }
        }
        for index in 0..8usize {
            let sample = if (index / 2) % 2 == 0 { 0.99 } else { -0.99 };
            source[(48_000 + index) * 2] = sample;
            source[(48_000 + index) * 2 + 1] = sample;
        }
        let integrated_before = integrated_lufs_for_export(&source, 2, 48_000).unwrap();
        let target = integrated_before - 1.0;
        let dir = destination();
        let path = dir.join("gate-straddle.wav");
        write_wav_pcm16(&path, &source, 48_000, 2).unwrap();

        let outcome = normalize_published_wav_loudness_measured(&path, target, -1.0).unwrap();
        assert!(outcome.ceiling_capped, "outcome: {outcome:?}");
        let caption = loudness_normalized_caption(&outcome, target);
        let tail = caption
            .split("ceiling-capped at ")
            .nth(1)
            .unwrap_or_else(|| panic!("capped caption must name achieved: {caption}"));
        let reported: f32 = tail
            .split(" LUFS")
            .next()
            .unwrap()
            .parse()
            .unwrap_or_else(|_| panic!("caption achieved must parse: {caption}"));
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let remeasured = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        assert!(
            (reported - remeasured).abs() < 0.15,
            "caption reports {reported} LUFS but published file remeasures \
             {remeasured} LUFS: {caption}"
        );
        let estimate = integrated_before + outcome.applied_db;
        assert!(
            (reported - estimate).abs() > 1.0,
            "gate straddle must drift the estimate: caption {reported} vs \
             estimate {estimate} (integrated_before {integrated_before}, \
             applied {})",
            outcome.applied_db
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn single_wav_export_normalizes_to_the_stored_preset() {
        use hirari_core_bridge::export::{integrated_lufs_for_export, true_peak_for_export};
        use hirari_core_bridge::loudness::LoudnessPreset;

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        note_project(&app, &core, 4.0);
        let gain_before = core.master_gain();
        let core_ptr = &*core as *const HirariCore as usize;
        crate::ameui::cards::set_queue_loudness_preset(core_ptr, Some(LoudnessPreset::Streaming));
        app.export_format.set(0);
        app.export_tail_index.set(0);
        let dir = destination();
        let path = dir.join("normalized mix.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(&path);
        invoke(&mut app, "export.render");
        wait_for_dialog(&app, &core);
        wait_for_render(&mut app);

        let caption = app.render_caption.get();
        assert!(path.exists(), "normalized bounce must be published");
        assert_eq!(
            core.master_gain(),
            gain_before,
            "normalize must never move the project master gain"
        );
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let true_peak_db =
            true_peak_for_export(&samples, channels, rate).expect("published bounce must measure");
        assert!(
            true_peak_db <= -0.99,
            "published true peak {true_peak_db} over the Streaming ceiling"
        );
        let integrated = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        // Exact landing is proven at core level on synthetic
        // programme; here the rendered instrument's crest factor can
        // legitimately cap the gain below target.
        assert!(
            integrated <= -12.0 && integrated >= -30.0,
            "normalized bounce integrated {integrated} LUFS"
        );
        // The caption must claim only the achieved outcome
        // (round-30 P2-1): "normalized to -14 LUFS" only when this
        // bounce actually measures on target; a ceiling-capped
        // caption must name the measured loudness; the unmeasured
        // fallback names the peak ceiling and no LUFS at all. (This
        // test previously asserted the reached-target caption
        // unconditionally, which the capped case falsifies.)
        let reached = caption.contains("normalized to -14 LUFS");
        let capped = caption.contains("normalized toward -14 LUFS — ceiling-capped at ");
        let fallback = caption.contains("peak-normalized to -1 dBTP (loudness unmeasured)");
        assert!(
            reached || capped || fallback,
            "caption claims no honest loudness outcome: {caption}"
        );
        if reached {
            assert!(
                (integrated - (-14.0)).abs() <= 1.0,
                "caption claims -14 LUFS reached but bounce measures {integrated} LUFS: {caption}"
            );
        } else if capped {
            let tail = caption
                .split("ceiling-capped at ")
                .nth(1)
                .expect("capped caption must name the achieved loudness");
            let reported: f32 = tail
                .split(" LUFS")
                .next()
                .expect("capped caption must name the achieved loudness")
                .parse()
                .expect("capped caption achieved loudness must parse");
            assert!(
                (reported - integrated).abs() <= 1.0,
                "caption reports {reported} LUFS but bounce measures {integrated} LUFS: {caption}"
            );
        } else {
            assert!(
                !caption.contains("LUFS"),
                "fallback caption must not claim LUFS: {caption}"
            );
        }
        crate::ameui::cards::set_queue_loudness_preset(core_ptr, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn single_wav_export_loudness_normalize_refuses_silence() {
        use hirari_core_bridge::loudness::LoudnessPreset;

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        let core_ptr = &*core as *const HirariCore as usize;
        crate::ameui::cards::set_queue_loudness_preset(core_ptr, Some(LoudnessPreset::Streaming));
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(2.0);
        app.export_format.set(0);
        app.export_tail_index.set(0);
        let dir = destination();
        let path = dir.join("silent cycle.wav");

        ame_ui::platform::test_hooks::set_next_save_dialog(&path);
        invoke(&mut app, "export.bounce_selection");
        wait_for_dialog(&app, &core);
        wait_for_render(&mut app);

        let caption = app.render_caption.get();
        assert!(
            caption.contains("loudness normalize refused") && caption.contains("silent"),
            "caption: {caption}"
        );
        assert!(
            !path.exists(),
            "a refused normalize must not publish the unnormalized bounce as the export"
        );
        crate::ameui::cards::set_queue_loudness_preset(core_ptr, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn export_queue_wav_job_takes_loudness_gain_at_settle() {
        use hirari_core_bridge::export::{integrated_lufs_for_export, true_peak_for_export};

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        note_project(&app, &core, 8.0);
        let gain_before = core.master_gain();
        let job = serde_json::json!({
            "name": "queue-norm",
            "codec": "WAV",
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": true,
            "lufs_target": -23.0,
        });
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job.to_string())).unwrap();
        assert_eq!(response["ok"], true, "enqueue: {response}");
        let dir = destination();
        push_dialog_outcome(
            &app.pending_export_queue,
            DialogOutcome::Picked(dir.clone()),
        );
        app.poll_engine();
        assert!(app.audio_export_active.get(), "job must be started");

        let deadline = Instant::now() + Duration::from_secs(30);
        while !app.render_caption.get().contains("Export queue finished") {
            app.poll_render();
            assert!(
                Instant::now() < deadline,
                "queue never finished; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(queue_snapshot_jobs(&core).is_empty(), "job must be drained");
        let path = dir.join("queue-norm.wav");
        assert!(path.exists(), "normalized WAV job file must be published");
        assert_eq!(
            core.master_gain(),
            gain_before,
            "queue normalize must never move the project master gain"
        );
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let true_peak_db =
            true_peak_for_export(&samples, channels, rate).expect("job file must measure");
        assert!(
            true_peak_db <= -0.99,
            "job true peak {true_peak_db} over the EBU ceiling"
        );
        let integrated = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        assert!(
            integrated <= -19.5 && integrated >= -32.0,
            "normalized job integrated {integrated} LUFS (target -23)"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Drives one enqueued job through a RUN QUEUE pick to its
    /// finished caption, returning the app/core/dir for assertions.
    fn run_queue_job_to_finish(app: &mut HirariAmeApp, core: &HirariCore, dir: &PathBuf) {
        push_dialog_outcome(
            &app.pending_export_queue,
            DialogOutcome::Picked(dir.clone()),
        );
        app.poll_engine();
        assert!(app.audio_export_active.get(), "job must be started");
        let deadline = Instant::now() + Duration::from_secs(30);
        while !app.render_caption.get().contains("Export queue finished") {
            app.poll_render();
            assert!(
                Instant::now() < deadline,
                "queue never finished; caption: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(queue_snapshot_jobs(core).is_empty(), "job must be drained");
    }

    #[test]
    fn export_queue_wav_job_completion_caption_reports_loudness_outcome() {
        use hirari_core_bridge::export::integrated_lufs_for_export;

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        note_project(&app, &core, 8.0);
        let job = serde_json::json!({
            "name": "queue-caption",
            "codec": "WAV",
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": true,
            "lufs_target": -23.0,
        });
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job.to_string())).unwrap();
        assert_eq!(response["ok"], true, "enqueue: {response}");
        let dir = destination();
        run_queue_job_to_finish(&mut app, &core, &dir);

        let caption = app.render_caption.get();
        let path = dir.join("queue-caption.wav");
        assert!(path.exists(), "normalized WAV job file must be published");
        let (samples, channels, rate) = decode_pcm16_wav(&path);
        let integrated = integrated_lufs_for_export(&samples, channels, rate).unwrap();
        // The finished caption must carry the achieved outcome
        // (reached / ceiling-capped / unmeasured fallback), honestly
        // matching what the published job file measures.
        let reached = caption.contains("normalized to -23 LUFS");
        let capped = caption.contains("normalized toward -23 LUFS — ceiling-capped at ");
        let fallback = caption.contains("peak-normalized to -1 dBTP (loudness unmeasured)");
        assert!(
            caption.starts_with("Export queue finished: 1 file(s) in")
                && (reached || capped || fallback),
            "finished caption claims no honest loudness outcome: {caption}"
        );
        if reached {
            assert!(
                (integrated - (-23.0)).abs() <= 1.0,
                "caption claims -23 LUFS reached but job measures {integrated} LUFS: {caption}"
            );
        } else if capped {
            let tail = caption
                .split("ceiling-capped at ")
                .nth(1)
                .expect("capped caption must name the achieved loudness");
            let reported: f32 = tail
                .split(" LUFS")
                .next()
                .expect("capped caption must name the achieved loudness")
                .parse()
                .expect("capped caption achieved loudness must parse");
            assert!(
                (reported - integrated).abs() <= 1.0,
                "caption reports {reported} LUFS but job measures {integrated} LUFS: {caption}"
            );
        }
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some(caption.as_str()),
            "finished feedback must carry the same outcome caption"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn export_queue_encoder_job_completion_caption_reports_loudness_outcome() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        note_project(&app, &core, 8.0);
        // AIFF encodes natively (no ffmpeg gate), exercising the
        // encoder settle path: bounce to PCM16 scratch, core encodes
        // with the loudness gain, poll captions the recomputed
        // measure-only outcome.
        let job = serde_json::json!({
            "name": "queue-encoder",
            "codec": "AIFF",
            "bit_depth": 16,
            "sample_rate": 48000,
            "normalize": true,
            "lufs_target": -23.0,
        });
        let response: serde_json::Value =
            serde_json::from_str(&core.enqueue_export_job_json(&job.to_string())).unwrap();
        assert_eq!(response["ok"], true, "enqueue: {response}");
        let dir = destination();
        run_queue_job_to_finish(&mut app, &core, &dir);

        let caption = app.render_caption.get();
        let reached = caption.contains("normalized to -23 LUFS");
        let capped = caption.contains("normalized toward -23 LUFS — ceiling-capped at ");
        let fallback = caption.contains("peak-normalized to -1 dBTP (loudness unmeasured)");
        assert!(
            caption.starts_with("Export queue finished: 1 file(s) in")
                && (reached || capped || fallback),
            "encoder finished caption claims no honest loudness outcome: {caption}"
        );
        let path = dir.join("queue-encoder.aiff");
        let aiff = std::fs::read(&path).expect("encoded AIFF job must be published");
        assert_eq!(&aiff[..4], b"FORM", "job file must be an AIFF encode");
        assert_eq!(&aiff[8..12], b"AIFF", "job file must be an AIFF encode");
        assert!(
            !dir.join(".hirari-queue-1-2.wav").exists(),
            "no queue scratch may remain beside the encoded job"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn choose_audio_export_reports_while_another_file_dialog_is_open() {
        // The Mix/Cycle/Stems buttons dispatch here from view.rs and
        // stay enabled while the save dialog is open (they disable
        // only on `audio_export_busy`, which excludes it): the
        // refusal must land on the render caption like the recording
        // and cycle-range refusals in the same function, and no
        // export dialog may launch behind the open one.
        for (kind, label) in [
            (AudioExportKind::Mix, "mix"),
            (AudioExportKind::Cycle, "cycle"),
            (AudioExportKind::Stems, "stems"),
        ] {
            let context = ame_ui::app::StateContext::default();
            let app = create_app(&context, None, None);
            app.save_dialog_open.set(true);
            app.render_caption.set(String::new());
            app.choose_audio_export(kind);
            assert_eq!(
                app.render_caption.get(),
                "Another file dialog is open",
                "{label} must report the dialog conflict"
            );
            assert!(
                app.audio_export_request.borrow().is_none(),
                "{label} must not arm an export behind the open dialog"
            );
            assert!(
                app.audio_export_dialog_result.borrow().is_empty(),
                "{label} must not launch a dialog behind the open one"
            );
        }
    }
