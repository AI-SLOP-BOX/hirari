

    #[test]
    fn render_in_place_dry_ignores_fader_gain_and_tail_reaches_the_render() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Render Source"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 0.0));
        // Fader at 0.25: a wet (post-fader) render is quarter amplitude,
        // while a dry (pre-fader) render ignores the fader gain.
        assert!(core.set_volume(track, 0.25));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).unwrap_or_default();
            let volume = layout
                .as_array()
                .and_then(|tracks| {
                    tracks.iter().find(|candidate| {
                        candidate.get("id").and_then(serde_json::Value::as_u64)
                            == Some(u64::from(track))
                    })
                })
                .and_then(|candidate| candidate.get("volume"))
                .and_then(serde_json::Value::as_f64);
            if volume.is_some_and(|value| (value - 0.25).abs() < 0.0001) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "fader gain never reached the engine"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let directory =
            std::env::temp_dir().join(format!("hirari-rip-options-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.project_path.replace(Some(
            directory
                .join("session.hirari")
                .to_str()
                .unwrap()
                .to_owned(),
        ));

        clear_rip_options();
        let key = app.render_in_place_core_key();
        // Seed directly: persisted tails from earlier runs must not
        // shift this test's WET-1s baseline.
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        assert_eq!(app.render_in_place_options(), RIP_DEFAULT_OPTIONS);
        let start = |app: &mut HirariAmeApp| {
            app.on_event(&AmeEvent::ActionInvoked {
                target: ame_ui::view::ViewId(0),
                action_id: format!("inspector.render.{track}"),
                value: None,
            });
            assert!(
                app.render_in_place.borrow().is_some(),
                "could not queue render: {}",
                app.render_caption.get()
            );
        };
        let new_wav = |known: &[PathBuf]| {
            let fresh: Vec<PathBuf> = rip_wav_files(&directory)
                .into_iter()
                .filter(|path| !known.contains(path))
                .collect();
            assert_eq!(fresh.len(), 1, "expected one new rendered wav: {fresh:?}");
            fresh.into_iter().next().unwrap()
        };

        // Default render: WET with the 1 s tail closest to the old 0.5 s.
        let known = rip_wav_files(&directory);
        start(&mut app);
        let started = app.transport_feedback.get().unwrap_or_default();
        assert!(
            started.contains("WET") && started.contains("tail 1 s"),
            "{started}"
        );
        finish(&mut app);
        let (wet_peak, wet_frames, rate) = wav_peak_frames_rate(&new_wav(&known));
        assert!(wet_peak > 0.0, "wet render must contain the source audio");
        // Undo the wet RIP so both renders share identical project
        // content (its clip would otherwise extend the second render).
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), before);

        // DRY + 5 s tail through the same helpers the cycler presses call.
        assert!(cycle_rip_dry_wet_for(key).pre_fader);
        cycle_rip_tail_for(key);
        assert_eq!(rip_variant_text(cycle_rip_tail_for(key)), "DRY, tail 5 s");
        let known = rip_wav_files(&directory);
        start(&mut app);
        let started = app.transport_feedback.get().unwrap_or_default();
        assert!(
            started.contains("DRY") && started.contains("tail 5 s"),
            "{started}"
        );
        finish(&mut app);
        let (dry_peak, dry_frames, dry_rate) = wav_peak_frames_rate(&new_wav(&known));
        assert_eq!(dry_rate, rate);

        // Polarity, behaviourally: dry excludes the 0.25 fader gain.
        // The wet path additionally applies its constant-power pan stage
        // (~0.707 per channel), so the ratio lands at 4 / 0.707 ≈ 5.66
        // rather than exactly 4.
        let ratio = dry_peak / wet_peak;
        assert!(
            (5.0..=6.3).contains(&ratio),
            "dry/wet peak ratio {ratio} (wet {wet_peak}, dry {dry_peak})"
        );
        // The 5 s tail adds four seconds over the default 1 s tail.
        let extra = i64::try_from(dry_frames).unwrap() - i64::try_from(wet_frames).unwrap();
        let expected = 4 * i64::from(rate);
        assert!(
            (extra - expected).abs() <= 8192,
            "tail frame diff {extra}, expected ~{expected} (wet {wet_frames}, dry {dry_frames} frames @ {rate} Hz)"
        );
        // Only the dry RIP remains committed (the wet one was undone).
        assert_eq!(app.tracks.get().len(), before + 1);
        clear_rip_options();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_cycle_range_renders_exactly_the_cycle_window() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Cycle Source"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 0.0));
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let directory =
            std::env::temp_dir().join(format!("hirari-rip-cycle-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.project_path.replace(Some(
            directory
                .join("session.hirari")
                .to_str()
                .unwrap()
                .to_owned(),
        ));

        clear_rip_options();
        let key = app.render_in_place_core_key();
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        // One-beat cycle from the origin. The FULL render would cover the
        // whole region plus the 1 s tail; CYCLE must cover exactly this
        // window (no tail appended).
        let cycle_start = core.beats_to_samples(0.0);
        let cycle_end = core.beats_to_samples(1.0);
        assert!(cycle_start < cycle_end);
        assert!(core.set_cycle_range(cycle_start, cycle_end, true));
        assert_eq!(cycle_rip_range_for(key).range_mode, RipRangeMode::Cycle);

        let known = rip_wav_files(&directory);
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("inspector.render.{track}"),
            value: None,
        });
        assert!(
            app.render_in_place.borrow().is_some(),
            "could not queue render: {}",
            app.render_caption.get()
        );
        let started = app.transport_feedback.get().unwrap_or_default();
        assert!(started.contains("cycle range"), "{started}");
        finish(&mut app);

        let fresh: Vec<PathBuf> = rip_wav_files(&directory)
            .into_iter()
            .filter(|path| !known.contains(path))
            .collect();
        assert_eq!(fresh.len(), 1, "expected one new rendered wav: {fresh:?}");
        let (peak, frames, _rate) = wav_peak_frames_rate(&fresh[0]);
        assert!(peak > 0.0, "cycle render must contain the source audio");
        assert_eq!(
            frames,
            cycle_end - cycle_start,
            "cycle RIP must cover exactly the cycle window"
        );
        assert_eq!(app.tracks.get().len(), before + 1);
        clear_rip_options();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_of_mid_project_region_lands_at_its_start_with_source_length() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Late Source"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        // The only clip sits mid-project, at beat 4. A from-0
        // whole-project render placed at 0 (the old behaviour) also
        // passed here only because every fixture started at 0.
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 4.0));
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let (source_start_beat, source_length_beats) = app
            .tracks
            .get()
            .iter()
            .find(|candidate| candidate.id == track)
            .and_then(|candidate| candidate.clips.first())
            .map(|clip| (clip.start_beat, clip.length_beats))
            .expect("source clip");
        assert_eq!(source_start_beat, 4.0);
        // The core extent is in exact samples: it starts where the
        // region was placed and spans the region's timeline length.
        let window = core
            .render_in_place_source_window(track)
            .expect("placed region has an extent");
        assert_eq!(window.start, core.beats_to_samples(4.0));
        assert!(window.end > window.start);

        let directory =
            std::env::temp_dir().join(format!("hirari-rip-mid-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.project_path.replace(Some(
            directory
                .join("session.hirari")
                .to_str()
                .unwrap()
                .to_owned(),
        ));
        clear_rip_options();
        let key = app.render_in_place_core_key();
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));

        let known = rip_wav_files(&directory);
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("inspector.render.{track}"),
            value: None,
        });
        assert!(
            app.render_in_place.borrow().is_some(),
            "could not queue render: {}",
            app.render_caption.get()
        );
        assert_eq!(
            app.render_in_place
                .borrow()
                .as_ref()
                .unwrap()
                .placement_sample,
            window.start,
            "the job must carry the source extent start as its placement"
        );
        finish(&mut app);

        assert_eq!(app.tracks.get().len(), before + 1);
        let output = app
            .tracks
            .get()
            .into_iter()
            .find(|candidate| candidate.name == "Late Source RIP")
            .expect("rendered track");
        assert_eq!(output.clips.len(), 1);
        let clip = &output.clips[0];
        assert!(
            (clip.start_beat - 4.0).abs() < 0.001,
            "RIP clip must land at the source start (beat 4), got {}",
            clip.start_beat
        );
        // The rendered file covers the source extent plus the default
        // 1 s tail — not the whole project from 0 (which would add the
        // four silent beats before the region).
        let fresh: Vec<PathBuf> = rip_wav_files(&directory)
            .into_iter()
            .filter(|path| !known.contains(path))
            .collect();
        assert_eq!(fresh.len(), 1, "expected one new rendered wav: {fresh:?}");
        let (peak, frames, rate) = wav_peak_frames_rate(&fresh[0]);
        assert!(peak > 0.0, "mid-project RIP must contain the source audio");
        let extent = window.end - window.start;
        let expected = extent + u64::from(rate);
        assert!(
            (i64::try_from(frames).unwrap() - i64::try_from(expected).unwrap()).abs() <= 1024,
            "RIP frames {frames}, expected extent+tail {expected} (extent {extent} @ {rate} Hz)"
        );
        assert!(
            frames < window.start + expected,
            "frames {frames} must not cover the whole project from 0"
        );
        // The committed clip matches that window in beat space: source
        // length plus one second of tail beats.
        let tail_beats = core.samples_to_beats(u64::from(rate));
        let expected_length = f64::from(source_length_beats) + tail_beats;
        assert!(
            (f64::from(clip.length_beats) - expected_length).abs() < 0.05,
            "clip length {} beats, expected ~{expected_length}",
            clip.length_beats
        );

        // Single-step undo removes only the RIP track; the source and
        // its clip at beat 4 survive untouched (non-destructive).
        core.undo();
        let tracks = HirariAmeApp::read_arrange_tracks(&core);
        assert_eq!(tracks.len(), before);
        let source_after = tracks
            .iter()
            .find(|candidate| candidate.id == track)
            .expect("source track survives undo");
        assert_eq!(source_after.clips.len(), 1);
        assert_eq!(source_after.clips[0].start_beat, 4.0);
        clear_rip_options();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_cycle_range_lands_at_the_cycle_start() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Cycle Late"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 4.0));
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let directory =
            std::env::temp_dir().join(format!("hirari-rip-cycle-late-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.project_path.replace(Some(
            directory
                .join("session.hirari")
                .to_str()
                .unwrap()
                .to_owned(),
        ));

        clear_rip_options();
        let key = app.render_in_place_core_key();
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        // A one-beat cycle away from the origin, inside the source clip.
        // The old placement dropped this audio at beat 0.
        let cycle_start = core.beats_to_samples(5.0);
        let cycle_end = core.beats_to_samples(6.0);
        assert!(cycle_start < cycle_end);
        assert!(core.set_cycle_range(cycle_start, cycle_end, true));
        assert_eq!(cycle_rip_range_for(key).range_mode, RipRangeMode::Cycle);

        let known = rip_wav_files(&directory);
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: format!("inspector.render.{track}"),
            value: None,
        });
        assert!(
            app.render_in_place.borrow().is_some(),
            "could not queue render: {}",
            app.render_caption.get()
        );
        assert_eq!(
            app.render_in_place
                .borrow()
                .as_ref()
                .unwrap()
                .placement_sample,
            cycle_start,
            "cycle RIP must land at the cycle start, not the origin"
        );
        finish(&mut app);

        let fresh: Vec<PathBuf> = rip_wav_files(&directory)
            .into_iter()
            .filter(|path| !known.contains(path))
            .collect();
        assert_eq!(fresh.len(), 1, "expected one new rendered wav: {fresh:?}");
        let (peak, frames, _rate) = wav_peak_frames_rate(&fresh[0]);
        assert!(peak > 0.0, "cycle render must contain the source audio");
        assert_eq!(
            frames,
            cycle_end - cycle_start,
            "cycle RIP must cover exactly the cycle window"
        );
        assert_eq!(app.tracks.get().len(), before + 1);
        let output = app
            .tracks
            .get()
            .into_iter()
            .find(|candidate| candidate.name == "Cycle Late RIP")
            .expect("rendered track");
        assert_eq!(output.clips.len(), 1);
        let clip = &output.clips[0];
        assert!(
            (clip.start_beat - 5.0).abs() < 0.001,
            "cycle RIP clip must land at the cycle start (beat 5), got {}",
            clip.start_beat
        );
        assert!(
            (clip.length_beats - 1.0).abs() < 0.01,
            "cycle RIP clip must span the one-beat cycle, got {}",
            clip.length_beats
        );

        // Undo removes the result track cleanly in one step.
        core.undo();
        assert_eq!(HirariAmeApp::read_arrange_tracks(&core).len(), before);
        clear_rip_options();
        std::fs::remove_dir_all(directory).unwrap();
    }
