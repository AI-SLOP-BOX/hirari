

    #[test]
    fn backup_restore_ui_flow_restores_generation_and_cancels_cleanly() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let dir = fixture_dir();
        let path = dir.join("restore-flow.hirari");
        let path_text = path.to_string_lossy().into_owned();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "gen-one"));
        assert!(core.save_project(&path_text));
        assert!(core.set_track_name(track, "gen-two"));
        assert!(core.save_project(&path_text));
        app.project_path.replace(Some(path_text));
        app.mark_project_clean();

        app.refresh_backup_candidates(&core);
        assert!(
            app.backup_generations.get().iter().any(|(g, _, _)| *g == 1),
            "generation 1 must be listed after two saves"
        );

        app.start_backup_restore(1);
        assert_eq!(
            app.backup_restore_request.get(),
            Some((path.clone(), 1)),
            "restore must be queued"
        );
        // A second start while active is a no-op.
        app.start_backup_restore(1);
        assert_eq!(app.backup_restore_request.get(), Some((path.clone(), 1)));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while app.backup_restore_request.get().is_some() {
            app.poll_backup_restore(&core);
            assert!(
                std::time::Instant::now() < deadline,
                "backup restore did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let layout = core.get_project_layout_json();
        assert!(
            layout.contains("gen-one") && !layout.contains("gen-two"),
            "generation one must be restored: {layout}"
        );
        assert!(app.status.get().contains("RESTORED BACKUP"));
        assert!(
            app.project_dirty(),
            "a restored older generation reads dirty until saved"
        );

        // Cancel path: with a clean baseline the restore queues again;
        // cancelling through the overlay action drains to either
        // outcome, both of which keep generation one in place.
        app.mark_project_clean();
        app.start_backup_restore(1);
        assert!(app.backup_restore_request.get().is_some());
        invoke(&mut app, "backup_restore.cancel");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while app.backup_restore_request.get().is_some() {
            app.poll_backup_restore(&core);
            assert!(
                std::time::Instant::now() < deadline,
                "cancelled backup restore did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(app.backup_restore_request.get().is_none());
        assert!(
            core.get_project_layout_json().contains("gen-one"),
            "generation one must survive either cancel outcome"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backup_restore_row_arms_until_confirmed_and_cancel_keeps_project() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let dir = fixture_dir();
        let path = dir.join("restore-confirm.hirari");
        let path_text = path.to_string_lossy().into_owned();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "gen-one"));
        assert!(core.save_project(&path_text));
        assert!(core.set_track_name(track, "gen-two"));
        assert!(core.save_project(&path_text));
        assert!(core.set_track_name(track, "gen-three"));
        assert!(core.save_project(&path_text));
        app.project_path.replace(Some(path_text.clone()));
        app.mark_project_clean();
        app.refresh_backup_candidates(&core);
        let generations = app.backup_generations.get();
        assert!(
            generations.iter().any(|(g, _, _)| *g == 1)
                && generations.iter().any(|(g, _, _)| *g == 2),
            "generations 1 and 2 must be listed after three saves: {generations:?}"
        );
        assert_eq!(backup_pending_restore(&path_text), None);
        let saved_bytes = std::fs::read(&path).unwrap();

        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                // The PROJECT page stacks several cards above the
                // backups card; tall enough that its rows paint.
                height: 4000,
            },
        )
        .unwrap();

        // Row clicks only arm: the restore must not be queued and
        // neither the in-memory marker nor the project file moves.
        // Arming a second row moves the pending generation. Click
        // results are tolerated (versions-card precedent): the press
        // dispatches, then the harness rebuild can report the
        // retained-layout fragility (AmeUI #118); the assertions below
        // verify the dispatched state.
        for generation in [2, 1] {
            let _ = harness.refresh();
            let arm_button = harness
                .find_button_by_action(&format!("project.backup_arm.{generation}"))
                .unwrap_or_else(|| panic!("generation {generation} arm row must paint"));
            let _ = harness.click_button(arm_button);
            assert_eq!(backup_pending_restore(&path_text), Some(generation));
            assert!(
                harness.app().backup_restore_request.get().is_none(),
                "arming generation {generation} must not queue a restore"
            );
            assert!(
                core.get_project_layout_json().contains("gen-three"),
                "arming must leave the current project untouched"
            );
            assert_eq!(std::fs::read(&path).unwrap(), saved_bytes);
        }

        // Arming paints the diff caption for the armed generation:
        // generation 1 holds the gen-two save, the saved file holds
        // gen-three, and only the track name moved between them.
        let _ = harness.refresh();
        let armed_texts = backup_harness_texts(&harness);
        let diff_caption = armed_texts
            .iter()
            .find(|text| text.starts_with("Diff vs saved file"))
            .unwrap_or_else(|| panic!("armed row must paint a diff caption: {armed_texts:?}"));
        assert!(
            diff_caption.contains("tracks") && diff_caption.contains("changes"),
            "the diff caption must name the changed section and count: {diff_caption}"
        );

        // Cancel disarms and changes nothing.
        let _ = harness.refresh();
        assert!(
            harness.find_button("Confirm restore").is_some(),
            "arming must paint the confirm row"
        );
        let cancel_button = harness
            .find_button_by_action("project.backup_restore_cancel")
            .expect("confirm-row cancel button must paint while armed");
        let _ = harness.click_button(cancel_button);
        assert_eq!(backup_pending_restore(&path_text), None);
        let _ = harness.refresh();
        assert!(
            !backup_harness_texts(&harness)
                .iter()
                .any(|text| text.starts_with("Diff vs saved file")),
            "cancelling must disarm the diff caption with the confirm row"
        );
        assert!(harness.app().backup_restore_request.get().is_none());
        assert!(core.get_project_layout_json().contains("gen-three"));
        assert_eq!(std::fs::read(&path).unwrap(), saved_bytes);

        // Re-arm generation 1 and confirm: the existing restore path
        // runs, the marker swaps, and the safety copy of the current
        // file sits beside the project.
        let _ = harness.refresh();
        let arm_button = harness
            .find_button_by_action("project.backup_arm.1")
            .expect("generation 1 arm row must repaint");
        let _ = harness.click_button(arm_button);
        let _ = harness.refresh();
        let confirm_button = harness
            .find_button_by_action("project.restore_backup.1")
            .expect("confirm button must carry the restore action while armed");
        let _ = harness.click_button(confirm_button);
        assert_eq!(
            backup_pending_restore(&path_text),
            None,
            "confirming must consume the pending state"
        );
        assert_eq!(
            harness.app().backup_restore_request.get(),
            Some((path.clone(), 1)),
            "confirming must queue the existing restore"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while harness.app().backup_restore_request.get().is_some() {
            harness.app_mut().poll_backup_restore(&core);
            assert!(
                std::time::Instant::now() < deadline,
                "confirmed backup restore did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let layout = core.get_project_layout_json();
        // `.bak.1` is always the newest recoverable generation
        // (persistence.rs rotation), so after three saves generation 1
        // holds the gen-two save, not gen-one (that is generation 2).
        assert!(
            layout.contains("gen-two")
                && !layout.contains("gen-one")
                && !layout.contains("gen-three"),
            "confirming must restore generation 1 (the gen-two save): {layout}"
        );
        assert!(harness.app().status.get().contains("RESTORED BACKUP"));
        let before_restore = std::path::PathBuf::from(format!("{path_text}.before-restore"));
        assert_eq!(
            std::fs::read(&before_restore).unwrap(),
            saved_bytes,
            "the safety copy must hold the pre-restore project file"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            saved_bytes,
            "the restore loads the generation in memory; the file on disk changes only on save"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn previews_duplicate_track_footer() {
        let Ok(output) = std::env::var("HIRARI_DUPLICATE_SHOT") else {
            return;
        };
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Source"));
        app.show_genesis.set(false);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(harness.find_button("Duplicate track").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn duplicate_track_button_clones_selected_track() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Source"));
        app.show_genesis.set(false);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        let button = harness
            .find_button("Duplicate track")
            .expect("duplicate track button must paint in the track header footer");
        assert!(harness.click_button(button).unwrap());

        let app = harness.app();
        assert_eq!(
            app.tracks.get().len(),
            before + 1,
            "duplicate must add a track"
        );
        assert_ne!(
            app.piano_track.get(),
            track,
            "selection must move to the duplicate"
        );
        assert_eq!(
            app.tracks
                .get()
                .iter()
                .filter(|candidate| candidate.name.starts_with("Source"))
                .count(),
            2,
            "the clone must carry the source track's name (with its copy suffix)"
        );
        assert!(app.status.get().contains("DUPLICATED"));
    }

    #[test]
    fn automation_record_mode_button_cycles_engine_mode() {
        let mut app = test_app();
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert_eq!(harness.app().auto_record_mode.get(), 0);
        for expected in [1u32, 2, 3, 4, 0] {
            let button = harness
                .find_button_by_action("arrange.auto_record_mode")
                .expect("automation record mode button must paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(harness.app().auto_record_mode.get(), expected);
        }
        assert!(harness.app().status.get().contains("READ"));
    }

    #[test]
    fn library_scan_failure_is_reported_instead_of_stuck_scanning() {
        let mut app = test_app();
        let dir = fixture_dir();
        // A regular file as the scan root: the worker indexing fails
        // (not a directory), and the completed-scan error must surface
        // instead of leaving the status stuck on SCANNING.
        let file = dir.join("not-a-directory.bin");
        std::fs::write(&file, b"x").unwrap();
        push_dialog_outcome(&app.pending_library, DialogOutcome::Picked(file.clone()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            app.poll_engine();
            if app.status.get().contains("FAILED") {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "library scan failure never surfaced (status: {})",
                app.status.get()
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(app.status.get(), "LIBRARY SCAN FAILED");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("Library scan failed"),
            "transport feedback must name the failure: {feedback}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn low_latency_toggle_wires_to_engine_mode() {
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        // A previous run may have persisted the mode on; normalize first.
        core.set_low_latency_mode(false);
        assert!(!core.low_latency_mode());
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button("LOW LATENCY")
            .expect("low latency toggle must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            core.low_latency_mode(),
            "toggle must enable low-latency mode"
        );
        assert!(harness.app().low_latency_mode.get());
        // Toggle back off so the persisted preference returns to the
        // default for other tests sharing the settings file.
        let button = harness
            .find_button("LOW LATENCY")
            .expect("low latency toggle must repaint");
        assert!(harness.click_button(button).unwrap());
        assert!(!core.low_latency_mode());
    }

    #[test]
    fn previews_audio_settings_low_latency() {
        let Ok(output) = std::env::var("HIRARI_AUDIO_SHOT") else {
            return;
        };
        let mut app = test_app();
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("LOW LATENCY").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn external_sync_setup_wires_to_engine() {
        let _sync_lock = crate::ui_shared::preferences::lock_config_env();
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        // Normalize to the documented default (MIDI Clock / internal / off).
        let normalized: serde_json::Value = serde_json::from_str(
            &core.configure_external_sync_json("midi_clock", "internal", false),
        )
        .expect("sync configure JSON");
        assert_eq!(normalized["ok"], true);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert_eq!(app.ext_sync_protocol.get(), 0);
        assert_eq!(app.ext_sync_source.get(), 0);
        assert!(!app.ext_sync_enabled.get());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1800,
            },
        )
        .unwrap();

        // Protocol cycle to MTC while disabled is accepted.
        let button = harness
            .find_button("SYNC: MIDI CLOCK")
            .expect("protocol cycler paints");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(harness.app().ext_sync_protocol.get(), 1);

        // Enabling with an internal source under MTC is rejected by the
        // engine: state must not advance and the rejection surfaces.
        let button = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle paints");
        assert!(harness.click_button(button).unwrap());
        assert!(
            !harness.app().ext_sync_enabled.get(),
            "rejected enable must not stick"
        );
        let feedback = harness.app().transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("External sync rejected"),
            "rejection must surface as feedback: {feedback}"
        );

        // Switch the source to MIDI port 1, then enabling succeeds.
        let button = harness
            .find_button("SRC: INTERNAL")
            .expect("source cycler paints");
        assert!(harness.click_button(button).unwrap());
        // Batch 423/425: the press advances Internal -> the first
        // enumerated MIDI endpoint (host unique id). With no
        // endpoints enumerated the entry list is Internal-only, the
        // press wraps to Internal itself, and enabling under MTC is
        // rejected — assert that honest outcome instead.
        let first_endpoint = crate::ameui::shell::polling_engine::parse_midi_input_endpoints(
            &core.list_midi_devices_json(),
        )
        .first()
        .map(|(unique_id, _)| *unique_id);
        assert_eq!(
            harness.app().ext_sync_source.get(),
            if first_endpoint.is_some() { 1 } else { 0 }
        );
        let button = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle repaints");
        assert!(harness.click_button(button).unwrap());
        let status: serde_json::Value =
            serde_json::from_str(&core.external_sync_status_json()).expect("sync status JSON");
        assert_eq!(status["protocol"], "Mtc");
        match first_endpoint {
            Some(unique_id) => {
                assert!(harness.app().ext_sync_enabled.get());
                assert_eq!(status["enabled"], true);
                assert_eq!(status["source"], format!("MidiPort({unique_id})"));
            }
            None => {
                assert!(
                    !harness.app().ext_sync_enabled.get(),
                    "Internal + MTC enable must stay rejected with no endpoints"
                );
                assert_eq!(status["enabled"], false);
                assert_eq!(status["source"], "Internal");
            }
        }

        // Toggle back off so the engine returns to its default.
        let button = harness
            .find_button("EXTERNAL SYNC")
            .expect("sync toggle repaints");
        assert!(harness.click_button(button).unwrap());
        assert!(!harness.app().ext_sync_enabled.get());
    }

    #[test]
    fn previews_audio_external_sync() {
        let _sync_lock = crate::ui_shared::preferences::lock_config_env();
        let Ok(output) = std::env::var("HIRARI_EXT_SYNC_SHOT") else {
            return;
        };
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let configured: serde_json::Value =
            serde_json::from_str(&core.configure_external_sync_json("mtc", "midi:1", true))
                .expect("sync configure JSON");
        assert_eq!(configured["ok"], true);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..25 {
            app.poll_engine();
        }
        assert!(
            app.ext_sync_enabled.get(),
            "poll must mirror the enabled sync"
        );
        assert_eq!(app.ext_sync_protocol.get(), 1);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("SYNC: MTC").is_some());
        assert!(harness.find_button("SRC: MIDI 1").is_some());
        assert!(harness.find_button("EXTERNAL SYNC").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn arpeggio_button_places_selected_notes_at_playhead() {
        crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(0.5);
        for (pitch, velocity) in [(60u8, 100u8), (64, 90), (67, 80)] {
            core.set_midi_note(track, pitch, velocity, start, length);
        }
        app.piano_track.set(track);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let notes = app.piano_notes.get();
        assert_eq!(notes.len(), 3);
        let indexes: Vec<usize> = [60u8, 64, 67]
            .iter()
            .map(|pitch| notes.iter().position(|note| note.pitch == *pitch).unwrap())
            .collect();
        app.selected_notes.set(indexes.clone());
        app.selected_note.set(Some(indexes[0]));
        core.set_playhead(core.beats_to_samples(4.0));
        app.playhead_beats.set(4.0);
        app.workspace_screen.set("MIDI".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2800,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("PAT:UP").is_some());
        assert!(harness.find_button("STP8").is_some());
        assert!(harness.find_button("OCT1").is_some());
        let button = harness.find_button("ARP").expect("arp button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(harness.app().status.get().contains("ARP PLACED: 8"));

        let parse = || {
            parse_midi_notes(&core.midi_notes_json(), |samples| {
                core.samples_to_beats(samples)
            })
        };
        let placed: Vec<PianoNote> = parse()
            .into_iter()
            .filter(|note| note.track_id == track && note.start_beat >= 4.0)
            .collect();
        assert_eq!(placed.len(), 8, "default ARP must place 8 steps");
        assert_eq!(
            placed.iter().map(|note| note.pitch).collect::<Vec<_>>(),
            vec![60, 64, 67, 60, 64, 67, 60, 64],
            "UP pattern must cycle the held chord tones"
        );
        for (index, note) in placed.iter().enumerate() {
            let expected = 4.0 + index as f32 * 0.25;
            assert!(
                (note.start_beat - expected).abs() < 0.001,
                "step {index} must land at beat {expected}, got {}",
                note.start_beat
            );
        }
        core.undo();
        let restored = parse()
            .into_iter()
            .filter(|note| note.track_id == track)
            .count();
        assert_eq!(restored, 3, "placement must undo in one step");
    }

    #[test]
    fn previews_piano_arpeggio() {
        let Ok(output) = std::env::var("HIRARI_ARP_SHOT") else {
            return;
        };
        let mut app = test_app();
        let core = app.core.clone().expect("headless core must initialize");
        let track = core.add_instrument_track();
        assert_ne!(track, 0);
        let start = core.beats_to_samples(0.0);
        let length = core.beats_to_samples(0.5);
        for pitch in [60u8, 64, 67] {
            core.set_midi_note(track, pitch, 100, start, length);
        }
        app.piano_track.set(track);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let notes = app.piano_notes.get();
        app.selected_notes
            .set(notes.iter().enumerate().map(|(index, _)| index).collect());
        app.selected_note.set(Some(0));
        core.set_playhead(core.beats_to_samples(4.0));
        app.playhead_beats.set(4.0);
        app.workspace_screen.set("MIDI".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        app.timeline_end_beats.set(8.0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2800,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness.find_button("ARP").expect("arp button must paint");
        assert!(harness.click_button(button).unwrap());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }
