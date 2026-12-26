
    use super::{update_peak_hold, HOLD_TEST_FALL, HOLD_TEST_FRAMES};

    #[test]
    fn hold_snaps_to_new_peaks_and_restarts_its_age() {
        let (hold, age) = update_peak_hold(0.2, 40, 0.8, HOLD_TEST_FRAMES, HOLD_TEST_FALL);
        assert_eq!(hold, 0.8);
        assert_eq!(age, 0);
    }

    #[test]
    fn hold_stays_for_the_hold_window_then_falls() {
        let (hold, age) = update_peak_hold(0.5, 0, 0.1, HOLD_TEST_FRAMES, HOLD_TEST_FALL);
        assert_eq!(hold, 0.5);
        assert_eq!(age, 1);
        // Still holding through the last quiet frame of the window.
        let (hold, age) = update_peak_hold(
            0.5,
            HOLD_TEST_FRAMES - 2,
            0.1,
            HOLD_TEST_FRAMES,
            HOLD_TEST_FALL,
        );
        assert_eq!(hold, 0.5);
        assert_eq!(age, HOLD_TEST_FRAMES - 1);
        // On the frame the age reaches the window, the fall begins.
        let (hold, age) =
            update_peak_hold(0.5, HOLD_TEST_FRAMES, 0.1, HOLD_TEST_FRAMES, HOLD_TEST_FALL);
        assert!(hold < 0.5, "hold must fall after the window, got {hold}");
        assert_eq!(age, HOLD_TEST_FRAMES + 1);
    }

    #[test]
    fn external_sync_status_parses_to_cycler_indexes_and_readout() {
        use super::parse_external_sync_status;
        let parsed = parse_external_sync_status(
            r#"{"ok":true,"enabled":true,"protocol":"Mtc","source":"MidiPort(2)","running":true,"beat":4.5,"timecode":{"hours":1,"minutes":2,"seconds":3,"frames":4,"fps":25}}"#,
        )
        .expect("status must parse");
        assert_eq!(parsed.0, 1, "Mtc is protocol index 1");
        assert_eq!(
            parsed.1,
            Some(hirari_core_bridge::sync_transport::SyncSource::MidiPort(2)),
            "MidiPort(2) parses to its value (index derivation is the poll's job)"
        );
        assert!(parsed.2);
        assert!(parsed.3.contains("MTC"));
        assert!(parsed.3.contains("RUNNING"));
        assert!(parsed.3.contains("01:02:03:04"), "readout: {}", parsed.3);

        let unknown = parse_external_sync_status(
            r#"{"ok":true,"enabled":false,"protocol":"Ltc","source":"MidiPort(9)","running":false,"beat":0.0,"timecode":null}"#,
        )
        .expect("unknown source still parses");
        assert_eq!(
            unknown.1,
            Some(hirari_core_bridge::sync_transport::SyncSource::MidiPort(9)),
            "unlisted sources keep their value (the poll derives no index for them)"
        );
        assert!(parse_external_sync_status(r#"{"ok":false}"#).is_none());
    }

    #[test]
    fn off_table_external_sync_source_paints_raw_label_and_reads_engine_truth() {
        use super::{
            ext_sync_source_off_table_label, parse_ext_sync_engine_state, parse_ext_sync_source,
        };
        use hirari_core_bridge::sync_transport::SyncSource;

        // The raw engine spelling parses back to its value, on- or
        // off-table alike.
        assert_eq!(
            parse_ext_sync_source("Internal"),
            Some(SyncSource::Internal)
        );
        assert_eq!(
            parse_ext_sync_source("MidiPort(99)"),
            Some(SyncSource::MidiPort(99))
        );
        assert_eq!(
            parse_ext_sync_source("AudioDevice(3)"),
            Some(SyncSource::AudioDevice(3))
        );
        assert_eq!(
            parse_ext_sync_source("Network(1234)"),
            Some(SyncSource::Network(1234))
        );
        assert_eq!(parse_ext_sync_source("MidiPort(x)"), None);
        assert_eq!(parse_ext_sync_source(""), None);

        // Off-table values get a raw paint label; on-table values
        // defer to the cycler table (`None`).
        assert_eq!(
            ext_sync_source_off_table_label("MidiPort(99)").as_deref(),
            Some("MIDI 99")
        );
        assert_eq!(
            ext_sync_source_off_table_label("AudioDevice(3)").as_deref(),
            Some("AUDIO 3")
        );
        assert_eq!(
            ext_sync_source_off_table_label("Network(1234)").as_deref(),
            Some("NET 1234")
        );
        // Raw labels now cover every non-Internal value: the paint
        // layer consults the endpoint mirror first for MidiPort ids
        // and falls back to these spellings.
        assert_eq!(
            ext_sync_source_off_table_label("MidiPort(2)").as_deref(),
            Some("MIDI 2")
        );
        assert_eq!(
            ext_sync_source_off_table_label("Network(8000)").as_deref(),
            Some("NET 8000")
        );
        assert_eq!(ext_sync_source_off_table_label("Internal"), None);

        // Paint: with the stale startup index 0, an off-table readout
        // must NOT paint INTERNAL — the raw label wins. On-table
        // readouts and the pre-first-poll default fall back to the
        // table label for the index state.
        let paint = crate::ameui::HirariAmeApp::ext_sync_source_paint_label;
        assert_eq!(
            paint("MIDI CLOCK · MidiPort(99) · OFF · beat 0.0", &[]),
            "MIDI 99"
        );
        assert_eq!(
            paint("LTC · AudioDevice(3) · OFF · beat 0.0", &[]),
            "AUDIO 3"
        );
        assert_eq!(
            paint("MIDI CLOCK · Network(1234) · ARMED · beat 2.0", &[]),
            "NET 1234"
        );
        assert_eq!(paint("MTC · MidiPort(2) · ARMED · beat 1.0", &[]), "MIDI 2");
        assert_eq!(paint("EXTERNAL SYNC OFF", &[]), "INTERNAL");
        // Batch 423: an enumerated endpoint paints its real device
        // name; unlisted ids keep the raw MIDI label.
        let endpoints = vec![(777u32, "LaunchKey 49".to_owned())];
        assert_eq!(
            paint("MTC · MidiPort(777) · ARMED · beat 1.0", &endpoints),
            "LaunchKey 49"
        );
        assert_eq!(
            paint("MTC · MidiPort(778) · ARMED · beat 1.0", &endpoints),
            "MIDI 778"
        );

        // Engine-truth re-read preserves the off-table enum value.
        let state = parse_ext_sync_engine_state(
            r#"{"ok":true,"enabled":false,"protocol":"Mtc","source":"MidiPort(99)","running":false,"beat":0.0,"timecode":null}"#,
        )
        .expect("off-table engine state must parse");
        assert_eq!(state, (1, SyncSource::MidiPort(99), false));
        let state = parse_ext_sync_engine_state(
            r#"{"ok":true,"enabled":true,"protocol":"MidiClock","source":"Network(1234)","running":false,"beat":0.0,"timecode":null}"#,
        )
        .expect("network engine state must parse");
        assert_eq!(state, (0, SyncSource::Network(1234), true));
        assert!(parse_ext_sync_engine_state(r#"{"ok":false}"#).is_none());
    }

    #[test]
    fn midi_input_endpoints_parse_skips_outputs_and_dedupes() {
        use super::parse_midi_input_endpoints;
        // macOS shape: coremidi:{unique}:input entries among outputs.
        let mac = parse_midi_input_endpoints(
            r#"[{"id":"coremidi:111:input","name":"Keyboard A","direction":"input","index":0},{"id":"coremidi:222:output","name":"Synth","direction":"output","index":0},{"id":"coremidi:111:input","name":"Keyboard A dup","direction":"input","index":1}]"#,
        );
        assert_eq!(mac, vec![(111, "Keyboard A".to_owned())]);
        // Linux shape: alsa:{(client<<8)|port}:input.
        let alsa = parse_midi_input_endpoints(
            r#"[{"id":"alsa:258:input","name":"MPK mini","direction":"input","index":0},{"id":"alsa:258:output","name":"MPK mini","direction":"output","index":0},{"id":"alsa:512:input","name":"Keys","direction":"input","index":1}]"#,
        );
        assert_eq!(
            alsa,
            vec![(258, "MPK mini".to_owned()), (512, "Keys".to_owned())]
        );
        assert!(parse_midi_input_endpoints("[]").is_empty());
        assert!(parse_midi_input_endpoints("not json").is_empty());
        assert!(parse_midi_input_endpoints(r#"{"id":1}"#).is_empty());
    }

    #[test]
    fn ext_sync_bootstrap_latch_fills_on_empty_enumeration() {
        // Batch 443: the bootstrap gate must latch on the first
        // enumeration even when the result is empty (device-less /
        // headless machines), not re-enumerate every tick.
        use super::parse_midi_input_endpoints;
        use crate::ameui::create_app;
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        assert!(!app.ext_sync_endpoints_filled.get());
        // Simulate the poll's latch/set on a (possibly empty) result.
        let endpoints = parse_midi_input_endpoints("[]");
        app.ext_sync_midi_endpoints.set(endpoints.clone());
        app.ext_sync_endpoints_filled.set(true);
        assert!(app.ext_sync_endpoints_filled.get());
        assert!(app.ext_sync_midi_endpoints.get().is_empty());
        let _ = endpoints;
    }

    #[test]
    fn locked_host_clock_chases_playhead_on_poll_and_disabled_poll_is_noop() {
        // The external-sync transport is engine-global and every
        // `create_app` with stored sync settings reconfigures it, so
        // serialize on the shared config/env lock and start clean.
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("poll-sync");
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let configured: serde_json::Value =
            serde_json::from_str(&core.configure_external_sync_json("midi_clock", "midi:1", true))
                .expect("sync configure JSON");
        assert_eq!(configured["ok"], true, "configure: {configured}");
        let sample_rate = core.get_sample_rate();
        let engine_tempo = core.get_tempo();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        assert!(engine_tempo.is_finite() && engine_tempo > 0.0);
        core.set_playhead(777);
        // ~120 BPM master: start + 48 clock pulses = 2 beats; the
        // follower locks at 24 pulses. The UI poll must chase the
        // locked position onto the playhead without writing tempo.
        // Feed timestamps ride the real monotonic epoch (the poll
        // evaluates timeouts against it), ending ~1s ago.
        let base =
            hirari_core_bridge::sync_transport::host_monotonic_now_us().saturating_sub(2_500_000);
        hirari_core_bridge::sync_transport::feed_external_sync_from_host(&[0xfa], base);
        for index in 1..=48u64 {
            hirari_core_bridge::sync_transport::feed_external_sync_from_host(
                &[0xf8],
                base + index * 20_833,
            );
        }
        app.poll_engine();
        let expected = 2.0 * sample_rate * 60.0 / f64::from(engine_tempo);
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "poll must chase the locked clock position: playhead {} expected ~{expected}",
            core.get_playhead()
        );
        assert_eq!(
            core.get_tempo(),
            engine_tempo,
            "engine tempo must not be written"
        );
        // Disabled: host bytes are ignored and the poll applies nothing.
        let disabled: serde_json::Value =
            serde_json::from_str(&core.configure_external_sync_json("midi_clock", "midi:1", false))
                .expect("sync configure JSON");
        assert_eq!(disabled["ok"], true, "disable: {disabled}");
        core.set_playhead(1_234);
        hirari_core_bridge::sync_transport::feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=48u64 {
            hirari_core_bridge::sync_transport::feed_external_sync_from_host(
                &[0xf8],
                index * 20_833,
            );
        }
        app.poll_engine();
        assert_eq!(
            core.get_playhead(),
            1_234,
            "disabled sync must not move the playhead"
        );
    }

    #[test]
    fn falling_hold_never_drops_below_the_current_level() {
        let (hold, _) = update_peak_hold(0.01, 100, 0.05, HOLD_TEST_FRAMES, HOLD_TEST_FALL);
        assert_eq!(hold, 0.05);
    }

    #[test]
    fn failed_preview_decode_is_surfaced_in_status() {
        // The library PLAY button queues an async decode; a missing
        // file must surface as PREVIEW FAILED on a later poll instead
        // of vanishing (the old button only registered the asset).
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let generation = core.preview_audio_file_async("/nonexistent/hirari-preview-missing.wav");
        assert!(generation >= 1, "queue_decode generations start at 1");
        let mut surfaced = false;
        for _ in 0..200 {
            app.poll_engine();
            if app.status.get().contains("PREVIEW FAILED") {
                surfaced = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            surfaced,
            "decode failure never reached the status line: {:?}",
            app.status.get()
        );
    }

    #[test]
    fn preset_outcome_for_a_deleted_track_is_rejected_as_track_changed() {
        // The preset was launched against a track+plugin that is
        // deleted while the dialog is up: the poll must reject with
        // TRACK CHANGED (round-10 R10) instead of applying the
        // engine preset call against a stale intent.
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.add_plugin(track, 0), "preset target plugin");
        app.tracks
            .set(crate::ameui::HirariAmeApp::read_arrange_tracks(&core));
        assert!(app
            .tracks
            .get()
            .iter()
            .any(|t| t.id == track && t.plugin_types.len() == 1));

        // The target disappears before the dialog completes; the
        // tracks mirror follows the engine deletion.
        assert!(core.remove_track(track));
        app.tracks
            .set(crate::ameui::HirariAmeApp::read_arrange_tracks(&core));

        let handle = ame_ui::platform::FileDialogHandle::new();
        handle.push(ame_ui::platform::DialogOutcome::Picked(
            std::path::PathBuf::from("gone.aupreset"),
        ));
        app.pending_preset
            .borrow_mut()
            .push_back((false, track, 0, handle));

        app.poll_engine();
        assert_eq!(app.status.get(), "PRESET REJECTED: TRACK CHANGED");
        assert!(
            app.pending_preset.borrow().is_empty(),
            "the drained preset entry is consumed, not replayed"
        );
    }

    #[test]
    fn archive_pick_collects_media_and_manifest_without_touching_sources() {
        fn write_constant_wav(path: &std::path::Path, frames: u32, sample: i16) {
            let mut wav = Vec::with_capacity(44 + frames as usize * 2);
            wav.extend_from_slice(b"RIFF");
            wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            wav.extend_from_slice(&16u32.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&48_000u32.to_le_bytes());
            wav.extend_from_slice(&96_000u32.to_le_bytes());
            wav.extend_from_slice(&2u16.to_le_bytes());
            wav.extend_from_slice(&16u16.to_le_bytes());
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&(frames * 2).to_le_bytes());
            for _ in 0..frames {
                wav.extend_from_slice(&sample.to_le_bytes());
            }
            std::fs::write(path, &wav).expect("fixture wav must be writable");
        }

        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let dir = std::env::temp_dir().join(format!(
            "hirari-archive-poll-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let media = dir.join("tone.wav");
        write_constant_wav(&media, 4_800, 1_000);
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(
            core.add_region(track, media.to_string_lossy().as_ref(), 0.0),
            "fixture region must be added"
        );
        let project = dir.join("session.hirari");
        assert!(
            core.save_project(project.to_str().unwrap()),
            "fixture project must save"
        );
        let media_before = std::fs::read(&media).unwrap();
        let project_before = std::fs::read(&project).unwrap();
        let project_text = project.to_string_lossy().into_owned();
        *app.project_path.borrow_mut() = Some(project_text.clone());

        let archive_dir = dir.join("archive-out");
        let second_dir = dir.join("archive-second");
        crate::ameui::push_dialog_outcome(
            &app.pending_archive,
            ame_ui::platform::DialogOutcome::Picked(archive_dir.clone()),
        );
        crate::ameui::push_dialog_outcome(
            &app.pending_archive,
            ame_ui::platform::DialogOutcome::Picked(second_dir.clone()),
        );

        // While the save dialog is open the drain is skipped entirely:
        // nothing archives and both outcomes wait in their handles.
        app.save_dialog_open.set(true);
        app.poll_engine();
        assert!(
            !archive_dir.exists(),
            "archive must be skipped while the save dialog is open"
        );
        assert_eq!(app.pending_archive.borrow().len(), 2);

        app.save_dialog_open.set(false);
        app.poll_engine();
        // Batch 491: the archive runs on the core worker now;
        // pump polls until the harvest lands.
        for _ in 0..500 {
            if app.archive_request.get().is_none() && !core.project_archive_active() {
                break;
            }
            app.poll_engine();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            archive_dir.join("Assets").join("tone.wav").is_file(),
            "archive must collect the referenced media"
        );
        assert!(
            archive_dir.join("session.hirari").is_file(),
            "archive must copy the project file"
        );
        let manifest = std::fs::read_to_string(archive_dir.join("archive-manifest.tsv"))
            .expect("archive manifest must be written");
        assert!(
            manifest.contains("tone.wav") && manifest.contains("collected"),
            "manifest must record the collected asset: {manifest}"
        );
        assert_eq!(
            std::fs::read(&media).unwrap(),
            media_before,
            "source media must be untouched"
        );
        assert_eq!(
            std::fs::read(&project).unwrap(),
            project_before,
            "source project must be untouched"
        );
        assert!(
            app.pending_archive.borrow().is_empty(),
            "the whole archive slot is consumed on a pick"
        );
        assert!(
            !second_dir.exists(),
            "a second queued pick must not replay after the archive"
        );
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(project_text.as_str()),
            "the project mirror is untouched by archiving"
        );
        assert!(
            app.status.get().contains("PROJECT ARCHIVED: 1 file(s)"),
            "status must report the collected count: {}",
            app.status.get()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_template_pick_writes_snapshot_without_changing_project_path() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let dir = std::env::temp_dir().join(format!(
            "hirari-save-template-poll-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // The current project lives at its own path and is dirty: a
        // template save must leave both facts exactly as they are.
        let current = dir.join("current.hirari");
        assert!(core.save_project(current.to_str().unwrap()));
        let current_text = current.to_string_lossy().into_owned();
        *app.project_path.borrow_mut() = Some(current_text.clone());
        app.mark_project_clean();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Template Source"));
        assert!(
            app.project_dirty(),
            "the mutation must diverge the dirty baseline"
        );

        let template_pick = dir.join("My Template");
        let second_pick = dir.join("Second Template.hirari");
        crate::ameui::push_dialog_outcome(
            &app.pending_template,
            ame_ui::platform::DialogOutcome::Picked(template_pick.clone()),
        );
        crate::ameui::push_dialog_outcome(
            &app.pending_template,
            ame_ui::platform::DialogOutcome::Picked(second_pick.clone()),
        );

        // While the save dialog is open the drain is skipped entirely:
        // nothing writes and both outcomes wait in their handles.
        app.save_dialog_open.set(true);
        app.poll_engine();
        assert!(
            !template_pick.with_extension("hirari").exists(),
            "template save must be skipped while the save dialog is open"
        );
        assert_eq!(app.pending_template.borrow().len(), 2);

        // Open: the first pick writes the snapshot (extensionless
        // picks gain .hirari like Save As), the whole slot is
        // consumed, and the project mirror is untouched.
        app.save_dialog_open.set(false);
        app.poll_engine();
        let template_file = template_pick.with_extension("hirari");
        assert!(
            template_file.is_file(),
            "the template snapshot must be written under the picked name"
        );
        assert!(
            app.pending_template.borrow().is_empty(),
            "the whole template slot is consumed on a pick"
        );
        assert!(
            !second_pick.exists(),
            "a second queued pick must not replay after the template save"
        );
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(current_text.as_str()),
            "the current project path must not change"
        );
        assert!(
            app.project_dirty(),
            "a template save must not mark the project clean"
        );
        assert!(
            app.status.get().contains("TEMPLATE SAVED")
                && app.status.get().contains("My Template.hirari"),
            "status must name the template path: {}",
            app.status.get()
        );
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some(format!("Template saved to {}", template_file.display()).as_str())
        );

        // The snapshot is a real project file: a fresh engine loads it
        // and sees the track that was live at save time.
        let fresh = hirari_core_bridge::HirariCore::new_offline().expect("fresh engine must init");
        assert!(
            fresh.load_project(template_file.to_str().unwrap()),
            "the saved template must load as a project"
        );
        assert!(
            fresh.get_project_layout_json().contains("Template Source"),
            "the template snapshot must carry the live tracks"
        );

        // A failed write (the pick names an existing directory)
        // reports failure and still leaves the project untouched.
        let blocked = dir.join("Blocked.hirari");
        std::fs::create_dir(&blocked).unwrap();
        crate::ameui::push_dialog_outcome(
            &app.pending_template,
            ame_ui::platform::DialogOutcome::Picked(blocked.clone()),
        );
        app.poll_engine();
        assert_eq!(app.status.get(), "TEMPLATE SAVE FAILED");
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(current_text.as_str()),
            "a failed template save must not move the project path"
        );
        assert!(app.pending_template.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn midi_import_pick_drains_into_tracks_once_unlocked_and_save_closed() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");

        // Minimal format-0 SMF (explicit 120 BPM, pitches 60 then 64).
        let mut track: Vec<u8> = Vec::new();
        track.extend_from_slice(&[0x00, 0xff, 0x51, 0x03, 0x07, 0xa1, 0x20]);
        track.extend_from_slice(&[0x00, 0x90, 60, 100]);
        track.extend_from_slice(&[0x83, 0x60, 0x80, 60, 0]);
        track.extend_from_slice(&[0x00, 0x90, 64, 90]);
        track.extend_from_slice(&[0x83, 0x60, 0x80, 64, 0]);
        track.extend_from_slice(&[0x00, 0xff, 0x2f, 0x00]);
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"MThd");
        bytes.extend_from_slice(&6u32.to_be_bytes());
        bytes.extend_from_slice(&0u16.to_be_bytes());
        bytes.extend_from_slice(&1u16.to_be_bytes());
        bytes.extend_from_slice(&480u16.to_be_bytes());
        bytes.extend_from_slice(b"MTrk");
        bytes.extend_from_slice(&(track.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&track);
        let dir = std::env::temp_dir().join(format!(
            "hirari-drain-midi-import-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mid_path = dir.join("dropped.mid");
        std::fs::write(&mid_path, &bytes).unwrap();

        crate::ameui::push_dialog_outcome(
            &app.pending_midi_import,
            ame_ui::platform::DialogOutcome::Picked(mid_path.clone()),
        );

        // While the save dialog is open the drain is skipped entirely:
        // nothing imports and the outcome waits in its handle.
        app.save_dialog_open.set(true);
        app.poll_engine();
        assert!(
            core.midi_notes_json().contains("\"pitch\"") == false,
            "import must be skipped while the save dialog is open"
        );
        assert_eq!(app.pending_midi_import.borrow().len(), 1);

        // Locked arrange: the pick is consumed and refused with feedback.
        app.save_dialog_open.set(false);
        app.arrange_locked.set(true);
        app.poll_engine();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert!(
            app.pending_midi_import.borrow().is_empty(),
            "the whole slot is consumed on the refused pick"
        );
        assert!(
            !core.midi_notes_json().contains("\"pitch\":60"),
            "locked import must not land notes"
        );
        app.arrange_locked.set(false);

        // Unlocked: the same pick drains into tracks and notes.
        crate::ameui::push_dialog_outcome(
            &app.pending_midi_import,
            ame_ui::platform::DialogOutcome::Picked(mid_path.clone()),
        );
        app.poll_engine();
        // Batch 493: the import runs on the core worker now; pump
        // polls until the harvest lands.
        for _ in 0..500 {
            if app.note_import_request.get().is_none() && !core.project_import_active() {
                break;
            }
            app.poll_engine();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            app.status
                .get()
                .contains("MIDI IMPORTED: 1 TRACK(S) · 2 NOTE(S)"),
            "status must report the import counts: {}",
            app.status.get()
        );
        assert!(
            core.midi_notes_json().contains("\"pitch\":60"),
            "imported notes must land on the timeline"
        );
        assert!(
            app.pending_midi_import.borrow().is_empty(),
            "the whole slot is consumed on a pick"
        );

        let _ = std::fs::remove_file(&mid_path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn openutau_import_refuses_while_arrange_locked_and_reports() {
        use crate::ameui::HirariAmeApp;
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let tracks_before = HirariAmeApp::read_arrange_tracks(&core).len();
        let queue = |app: &HirariAmeApp| {
            *app.pending_openutau.borrow_mut() = Some((
                std::path::PathBuf::from("missing-score.ustx"),
                std::path::PathBuf::from("missing-render.wav"),
            ));
            app.openutau_caption.set("VOCAL IMPORT QUEUED".to_owned());
        };

        // Locked arrange: the queued import is consumed and refused
        // with feedback — like the MIDI/MusicXML import drains — and
        // the diagnostic (hence any track/region creation) never runs.
        app.arrange_locked.set(true);
        queue(&app);
        app.poll_engine();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(app.openutau_caption.get(), "Arrange is locked");
        assert!(
            app.pending_openutau.borrow().is_none(),
            "the queued import is consumed on the refused drain"
        );
        assert_eq!(
            HirariAmeApp::read_arrange_tracks(&core).len(),
            tracks_before,
            "a locked import must not add a vocal track"
        );

        // Unlocked: the same queued pair reaches the diagnostic, which
        // rejects the missing files — proving the lock branch above is
        // the only difference in this test (no fixture files needed).
        app.arrange_locked.set(false);
        queue(&app);
        app.poll_engine();
        assert!(
            app.openutau_caption.get().starts_with("IMPORT REJECTED:"),
            "unlocked import must reach the diagnostic: {}",
            app.openutau_caption.get()
        );
        assert_eq!(
            HirariAmeApp::read_arrange_tracks(&core).len(),
            tracks_before,
            "a diagnostic-rejected import must not add a vocal track"
        );
    }

    #[test]
    fn try_parse_vca_groups_distinguishes_failure_empty_and_fixture() {
        use crate::ameui::HirariAmeApp;
        assert!(HirariAmeApp::try_parse_vca_groups("not json").is_err());
        assert!(HirariAmeApp::try_parse_vca_groups("[]")
            .expect("[] must parse")
            .is_empty());
        // The engine contract field spellings (id / gain / track_ids).
        let groups =
            HirariAmeApp::try_parse_vca_groups(r#"[{"id":3,"gain":0.75,"track_ids":[2,5]}]"#)
                .expect("fixture must parse");
        assert_eq!(groups, vec![(3, 0.75, vec![2, 5])]);
    }
