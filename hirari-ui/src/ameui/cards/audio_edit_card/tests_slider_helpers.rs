
    use super::*;

    fn find_slider_by_action(
        tree: &ame_ui::view::ViewTree,
        action: &str,
    ) -> Option<ame_ui::view::ViewId> {
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Slider { action_id, .. } = &node.kind {
                if action_id.as_deref() == Some(action) {
                    return Some(node.id);
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

    #[test]
    fn locked_clip_refusals_surface_in_transport_feedback() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // 2 s of mono audio at 48 kHz so the clip spans the split beat.
        let wav = std::env::temp_dir().join(format!(
            "hirari-locked-clip-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 96_000;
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
        for i in 0..frames {
            bytes.extend(((i % 64) as i16 * 256).to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        app.playhead_beats.set(1.0);

        // Lock the clip, then prove every engine edit refuses before any
        // UI click (probe precondition: the refusal is the engine's, not
        // a UI-side guess).
        assert!(core.set_region_locked(track, clip_id as u32, true));
        app.refresh_arrange_state(&core);
        assert!(!core.set_region_reverse(track, clip_id as u32, true));
        assert!(!core.set_region_pitch_semitones(track, clip_id as u32, 1.0));
        assert!(!core.split_region(track, clip_id as u32, 1.0));
        // NOTE: the engine does NOT refuse duplicating a locked clip (it
        // returns the new clip id), so the duplicate refusal below is
        // probed with an invalid (negative) target beat instead.
        assert_eq!(core.duplicate_region(track, clip_id as u32, -1.0), 0);
        assert!(!core.remove_region(track, clip_id as u32));
        assert!(!core.set_region_fades(track, clip_id as u32, 0.5, 0.0));

        let clips_of = |core: &HirariCore| {
            HirariAmeApp::read_arrange_tracks(core)
                .into_iter()
                .find(|item| item.id == track)
                .map(|item| item.clips)
                .unwrap_or_default()
        };
        let assert_unchanged = |core: &HirariCore| {
            let clips = clips_of(core);
            assert_eq!(clips.len(), 1, "locked clip must survive every refusal");
            assert!(!clips[0].reverse);
            assert_eq!(clips[0].pitch_semitones, 0.0);
            assert_eq!(clips[0].fade_in, 0.0);
            assert_eq!(clips[0].fade_out, 0.0);
        };
        assert_unchanged(&core);

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        for (label, expected) in [
            ("REVERSE", "Reverse clip FAILED"),
            ("PITCH+", "Pitch up FAILED"),
            ("SPLIT", "Split clip FAILED"),
            ("DELETE", "Delete clip FAILED"),
        ] {
            harness.app().transport_feedback.set(None);
            let button = harness
                .find_button(label)
                .unwrap_or_else(|| panic!("{label} button must paint"));
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some(expected),
                "{label} refusal must surface in transport feedback"
            );
            assert_unchanged(&core);
            harness.refresh().unwrap();
        }

        // Duplicate at an invalid (negative) playhead beat: the engine
        // refuses (0) and the refusal surfaces like the locked edits.
        harness.app().playhead_beats.set(-1.0);
        harness.app().transport_feedback.set(None);
        let duplicate = harness
            .find_button("DUPLICATE")
            .expect("duplicate button must paint");
        assert!(harness.click_button(duplicate).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Duplicate clip FAILED")
        );
        assert_unchanged(&core);
        harness.refresh().unwrap();

        // Fade slider drag on the locked clip: same refusal, deduped.
        harness.app().transport_feedback.set(None);
        let slider = find_slider_by_action(harness.tree(), "audioedit.fade_in")
            .expect("fade-in slider must paint");
        assert!(harness.drag_slider_to(slider, 0.5).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Fade in FAILED")
        );
        assert_unchanged(&core);

        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn normalize_and_remove_dc_buttons_process_selected_clip() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // Constant +8192 PCM16 mono (peak/mean +0.25) at 48 kHz.
        let wav = std::env::temp_dir().join(format!(
            "hirari-process-clip-test-{}-{}.wav",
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
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));

        let read_samples = |core: &HirariCore| -> Vec<f32> {
            let response = core.ara2_read_region_audio_json(track, clip_id as u32, 0, frames, 1);
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("ara2 read response");
            value["samples"]
                .as_array()
                .expect("ara2 samples must be an array")
                .iter()
                .map(|sample| sample.as_f64().unwrap_or(f64::NAN) as f32)
                .collect()
        };
        let peak_of = |samples: &[f32]| {
            samples
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
        };
        assert!(
            (peak_of(&read_samples(&core)) - 0.25).abs() < 0.01,
            "seed clip peak must start at 0.25"
        );

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        // NORMALIZE: peak scales to 1.0 in place (one clip, same id),
        // and a success surfaces no failure feedback.
        harness.app().transport_feedback.set(None);
        let normalize = harness
            .find_button("NORMALIZE")
            .expect("normalize button must paint");
        assert!(harness.click_button(normalize).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            None,
            "successful normalize must not report a failure"
        );
        assert!(
            (peak_of(&read_samples(&core)) - 1.0).abs() < 0.01,
            "normalized clip peak must be ~1.0, got {}",
            peak_of(&read_samples(&core))
        );
        let clips = HirariAmeApp::read_arrange_tracks(&core)
            .into_iter()
            .find(|item| item.id == track)
            .map(|item| item.clips)
            .unwrap_or_default();
        assert_eq!(
            clips.len(),
            1,
            "normalize must process in place, not duplicate"
        );
        harness.refresh().unwrap();

        // Undo restores the seeded audio, then REMOVE DC takes the
        // constant +0.25 clip to silence.
        core.undo();
        assert!(
            (peak_of(&read_samples(&core)) - 0.25).abs() < 0.01,
            "undo must restore the original peak"
        );
        harness.refresh().unwrap();

        // Fixed-step siblings, each one undo step from the seeded
        // constant +0.25 clip: GAIN +/-3dB scales by 10^(+/-3/20),
        // NORM TO -1dB peaks at 10^(-1/20), SILENCE zeroes the span.
        for (label, expected_peak) in [
            ("GAIN +3dB", 0.25 * 10f32.powf(3.0 / 20.0)),
            ("GAIN -3dB", 0.25 * 10f32.powf(-3.0 / 20.0)),
            ("NORM TO -1dB", 10f32.powf(-1.0 / 20.0)),
        ] {
            harness.app().transport_feedback.set(None);
            let button = harness
                .find_button(label)
                .expect("process-op button must paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                None,
                "successful {label} must not report a failure"
            );
            assert!(
                (peak_of(&read_samples(&core)) - expected_peak).abs() < 0.01,
                "{label} must peak at ~{expected_peak}, got {}",
                peak_of(&read_samples(&core))
            );
            core.undo();
            assert!(
                (peak_of(&read_samples(&core)) - 0.25).abs() < 0.01,
                "undo after {label} must restore the original peak"
            );
            harness.refresh().unwrap();
        }
        harness.app().transport_feedback.set(None);
        let silence_button = harness
            .find_button("SILENCE")
            .expect("silence button must paint");
        assert!(harness.click_button(silence_button).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            None,
            "successful SILENCE must not report a failure"
        );
        assert!(
            peak_of(&read_samples(&core)) < 0.01,
            "SILENCE must zero the clip, got peak {}",
            peak_of(&read_samples(&core))
        );
        core.undo();
        assert!(
            (peak_of(&read_samples(&core)) - 0.25).abs() < 0.01,
            "undo after SILENCE must restore the original peak"
        );
        harness.refresh().unwrap();

        harness.app().transport_feedback.set(None);
        let remove_dc = harness
            .find_button("REMOVE DC")
            .expect("remove DC button must paint");
        assert!(harness.click_button(remove_dc).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            None,
            "successful DC removal must not report a failure"
        );
        assert!(
            peak_of(&read_samples(&core)) < 0.01,
            "constant DC must be removed to ~silence, got peak {}",
            peak_of(&read_samples(&core))
        );
        harness.refresh().unwrap();

        // Locked clip: the engine refusal surfaces like the other
        // checked edits (the buttons disable only for no-clip/MIDI).
        assert!(core.set_region_locked(track, clip_id as u32, true));
        harness.app().refresh_arrange_state(&core);
        harness.refresh().unwrap();
        harness.app().transport_feedback.set(None);
        let normalize = harness
            .find_button("NORMALIZE")
            .expect("normalize button must paint");
        assert!(harness.click_button(normalize).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Normalize peak FAILED"),
            "locked-clip refusal must surface in transport feedback"
        );

        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn hitpoint_detect_and_clear_republish_the_tracks_mirror() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // 0.2 s of mono audio at 48 kHz: silence with short loud bursts,
        // so detection has real transients to find.
        let wav = std::env::temp_dir().join(format!(
            "hirari-hitpoint-mirror-test-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames: u32 = 9_600;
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
        for i in 0..frames {
            let sample = if i % 2_400 < 24 { 16_000i16 } else { 0 };
            bytes.extend(sample.to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));

        let seed_hitpoints = |core: &HirariCore| {
            let contract =
                |source_sample: u64| hirari_core_bridge::project_contracts::HitpointContract {
                    region_id: clip_id as u32,
                    source_sample,
                    strength: 2.0,
                    manual: true,
                };
            assert!(core.set_region_hitpoints(
                track,
                clip_id as u32,
                vec![contract(1_200), contract(4_800)],
            ));
        };
        let mirrored_hitpoints = |app: &HirariAmeApp| -> Vec<u64> {
            app.tracks
                .get()
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| clip.hitpoints.clone())
                .unwrap_or_default()
        };
        let core_hitpoints = |core: &HirariCore| -> Vec<u64> {
            core.region_hitpoints(track, clip_id as u32)
                .iter()
                .map(|hitpoint| hitpoint.source_sample)
                .collect()
        };

        // Baseline: the seeded set reaches the UI mirror through a
        // forced refresh (the poll gate does not watch hitpoints).
        seed_hitpoints(&core);
        app.refresh_arrange_state(&core);
        assert_eq!(
            mirrored_hitpoints(&app),
            vec![1_200, 4_800],
            "seeded hitpoints must reach the tracks mirror"
        );

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        // CLEAR empties the core set; the press itself must republish
        // the mirror (no later poll/revision bump would).
        let clear = harness
            .find_button("CLEAR HITPOINTS")
            .expect("clear hitpoints button must paint");
        assert!(harness.click_button(clear).unwrap());
        assert!(
            core.region_hitpoints(track, clip_id as u32).is_empty(),
            "clear must empty the core set"
        );
        assert_eq!(
            mirrored_hitpoints(harness.app()),
            Vec::<u64>::new(),
            "clear must republish the tracks mirror in the same press"
        );
        harness.refresh().unwrap();

        // DETECT replaces the core set with the detected transients;
        // the mirror must end up equal to the core set, not the
        // pre-press manual set.
        seed_hitpoints(&core);
        harness.app().refresh_arrange_state(&core);
        assert_eq!(mirrored_hitpoints(harness.app()), vec![1_200, 4_800]);
        harness.refresh().unwrap();
        let detect = harness
            .find_button("DETECT HITPOINTS")
            .expect("detect hitpoints button must paint");
        assert!(harness.click_button(detect).unwrap());
        assert_eq!(
            mirrored_hitpoints(harness.app()),
            core_hitpoints(&core),
            "detect must republish the tracks mirror to the detected set"
        );

        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn dop_chain_card_builds_reorders_and_applies_the_processing_chain() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        // Constant +8192 PCM16 mono (peak +0.25) at 48 kHz.
        let wav = std::env::temp_dir().join(format!(
            "hirari-dop-card-test-{}-{}.wav",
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
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        let read_samples = |core: &HirariCore| -> Vec<f32> {
            let response = core.ara2_read_region_audio_json(track, clip_id as u32, 0, frames, 1);
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("ara2 read response");
            value["samples"]
                .as_array()
                .expect("ara2 samples must be an array")
                .iter()
                .map(|sample| sample.as_f64().unwrap_or(f64::NAN) as f32)
                .collect()
        };
        let peak_of = |samples: &[f32]| {
            samples
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
        };
        let history_step_count = |core: &HirariCore| -> usize {
            let value: serde_json::Value =
                serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                    .expect("history JSON");
            value["steps"].as_array().map_or(0, Vec::len)
        };

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1400,
                height: 2400,
            },
        )
        .unwrap();

        // Add a -6 dB gain step through the card.
        let add_gain = harness
            .find_button_by_action("audioedit.dop.add_gain")
            .expect("DOP gain button must paint");
        assert!(harness.click_button(add_gain).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP GAIN ADDED")
        );
        harness.refresh().unwrap();
        assert_eq!(history_step_count(&core), 1);

        // Add reverse, then move reverse up ahead of the gain.
        let add_reverse = harness
            .find_button_by_action("audioedit.dop.add_reverse")
            .expect("DOP reverse button must paint");
        assert!(harness.click_button(add_reverse).unwrap());
        harness.refresh().unwrap();
        assert_eq!(history_step_count(&core), 2);
        let move_up = harness
            .find_button_by_action("audioedit.dop.up.2")
            .expect("DOP up button must paint");
        assert!(harness.click_button(move_up).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP STEP MOVED")
        );
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let ids: Vec<u64> = history["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .map(|step| step["id"].as_u64().expect("id"))
            .collect();
        assert_eq!(ids, vec![2, 1]);

        // Bypass the reverse, then apply the chain: only the -6 dB gain
        // runs (constant signal makes reverse invisible, so check the peak).
        let toggle = harness
            .find_button_by_action("audioedit.dop.toggle.2")
            .expect("DOP toggle button must paint");
        assert!(harness.click_button(toggle).unwrap());
        harness.refresh().unwrap();
        let apply = harness
            .find_button_by_action("audioedit.dop.apply")
            .expect("DOP apply button must paint");
        assert!(harness.click_button(apply).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP CHAIN APPLIED")
        );
        let expected = 0.25 * 10f32.powf(-6.0 / 20.0);
        assert!(
            (peak_of(&read_samples(&core)) - expected).abs() < 0.01,
            "applied chain must scale the clip, got peak {}",
            peak_of(&read_samples(&core))
        );
        // The applied gain left the chain; the bypassed reverse remains.
        harness.refresh().unwrap();
        assert_eq!(history_step_count(&core), 1);
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        assert_eq!(history["steps"][0]["enabled"], false);

        // Undo restores the audio; DOP CLEAR removes the remaining step.
        core.undo();
        assert!((peak_of(&read_samples(&core)) - 0.25).abs() < 0.01);
        harness.refresh().unwrap();
        let clear = harness
            .find_button_by_action("audioedit.dop.clear")
            .expect("DOP clear button must paint");
        assert!(harness.click_button(clear).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP CLEARED")
        );
        harness.refresh().unwrap();
        assert_eq!(history_step_count(&core), 0);

        // A pitch step appends as pitch_shift with its semitone parameter.
        let add_pitch = harness
            .find_button_by_action("audioedit.dop.add_pitch")
            .expect("DOP pitch button must paint");
        assert!(harness.click_button(add_pitch).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP PITCH_SHIFT ADDED")
        );
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0]["operation"], "pitch_shift");
        assert_eq!(steps[0]["parameter"], 12.0);
        assert_eq!(steps[0]["enabled"], true);

        // The formant-preserving pitch button appends pitch_shift_formant.
        let add_formant = harness
            .find_button_by_action("audioedit.dop.add_pitch_formant")
            .expect("DOP formant pitch button must paint");
        assert!(harness.click_button(add_formant).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP PITCH_SHIFT_FORMANT ADDED")
        );
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1]["operation"], "pitch_shift_formant");
        assert_eq!(steps[1]["parameter"], 12.0);

        // The formant-only shift button appends formant_shift.
        let add_formant = harness
            .find_button_by_action("audioedit.dop.add_formant")
            .expect("DOP formant button must paint");
        assert!(harness.click_button(add_formant).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("DOP FORMANT_SHIFT ADDED")
        );
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[2]["operation"], "formant_shift");
        assert_eq!(steps[2]["parameter"], 12.0);

        // Fade steps append with their seconds parameter.
        let add_fade_in = harness
            .find_button_by_action("audioedit.dop.add_fade_in")
            .expect("DOP fade-in button must paint");
        assert!(harness.click_button(add_fade_in).unwrap());
        harness.refresh().unwrap();
        let add_fade_out = harness
            .find_button_by_action("audioedit.dop.add_fade_out")
            .expect("DOP fade-out button must paint");
        assert!(harness.click_button(add_fade_out).unwrap());
        harness.refresh().unwrap();
        let history: serde_json::Value =
            serde_json::from_str(&core.region_processing_history_json(track, clip_id as u32))
                .expect("history JSON");
        let steps = history["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 5);
        assert_eq!(steps[3]["operation"], "fade_in");
        assert!((steps[3]["parameter"].as_f64().expect("fade seconds") - 0.01).abs() < 1.0e-5);
        assert_eq!(steps[4]["operation"], "fade_out");
        assert!((steps[4]["parameter"].as_f64().expect("fade seconds") - 0.01).abs() < 1.0e-5);

        let _ = std::fs::remove_file(&wav);
    }
