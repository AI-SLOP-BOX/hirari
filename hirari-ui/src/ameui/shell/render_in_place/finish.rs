
    use super::*;

    fn finish(app: &mut HirariAmeApp) {
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        while app.audio_export_busy() {
            if let Some(core) = app.core.clone() {
                app.poll_freeze(&core);
            }
            app.poll_render();
            assert!(
                std::time::Instant::now() < deadline,
                "render did not finish: {}",
                app.render_caption.get()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn inspector_freeze_survives_save_and_reload_and_can_be_released() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track = core.add_midi_track();
        core.set_midi_note(track, 69, 100, 0, 4096);
        app.show_genesis.set(false);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let directory =
            std::env::temp_dir().join(format!("hirari-ui-freeze-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let project = directory.join("Session.hirari");
        let path = project.to_str().unwrap();
        app.project_path.replace(Some(path.to_owned()));
        let viewport = ame_ui::app::Viewport {
            width: 1586,
            height: 984,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        // This harness cannot reuse full-bleed layout when an action replaces
        // the root with the freeze progress overlay.
        harness.set_full_bleed(false).unwrap();
        // Rebuild retained layout after the bleed toggle: without it
        // the freeze button's bounds stay at the (0,0) origin and the
        // harness click misses.
        harness.resize(viewport).unwrap();
        harness.refresh().expect("harness must rebuild");
        let freeze = harness.find_button("Freeze track").expect("freeze control");
        // Coordinate click misses when the retained layout reports
        // this ScrollView-child button at the panel edge; the
        // accessibility action activates the same button by node.
        let clicked = harness.click_button(freeze).unwrap()
            || harness
                .invoke_accessibility_action(freeze, ame_ui::testing::AccessibilityAction::Click)
                .unwrap();
        assert!(clicked);
        // The progress overlay with Cancel shows while the freeze
        // worker runs; a one-note track can finish inside the click
        // dispatch itself, in which case there is nothing to cancel.
        assert!(harness.find_button("Cancel").is_some() || core.is_track_frozen(track));
        finish(harness.app_mut());
        assert!(core.is_track_frozen(track));
        harness.resize(viewport).unwrap();
        assert!(harness.find_button("Unfreeze track").is_some());
        let undo = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(harness.press_key("z", undo).unwrap());
        assert!(!core.is_track_frozen(track));
        assert!(harness
            .press_key(
                "z",
                KeyModifiers {
                    shift: true,
                    ..undo
                }
            )
            .unwrap());
        assert!(core.is_track_frozen(track));
        core.save_project_v2(path, "Session", 120.0).unwrap();
        core.load_project_v2(path).unwrap();
        let app = harness.app_mut();
        app.refresh_arrange_state(&core);
        let reloaded = app
            .tracks
            .get()
            .iter()
            .find(|track| track.is_midi_track())
            .unwrap()
            .id;
        assert!(core.is_track_frozen(reloaded));
        app.piano_track.set(reloaded);
        harness.resize(viewport).unwrap();
        harness.refresh().expect("harness must rebuild");
        let unfreeze = harness
            .find_button("Unfreeze track")
            .expect("unfreeze control");
        let clicked = harness.click_button(unfreeze).unwrap()
            || harness
                .invoke_accessibility_action(unfreeze, ame_ui::testing::AccessibilityAction::Click)
                .unwrap();
        assert!(clicked);
        assert!(!core.is_track_frozen(reloaded));
        assert!(harness.find_button("Freeze track").is_some());
        assert!(harness.press_key("z", undo).unwrap());
        assert!(core.is_track_frozen(reloaded));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn freeze_all_menu_action_freezes_every_live_track_and_skips_frozen_ones() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let first = core.add_midi_track();
        let second = core.add_midi_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        core.set_midi_note(first, 69, 100, 0, 4096);
        core.set_midi_note(second, 72, 100, 0, 4096);
        app.refresh_arrange_state(&core);
        let directory =
            std::env::temp_dir().join(format!("hirari-ui-freeze-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let project = directory.join("Session.hirari");
        app.project_path
            .replace(Some(project.to_str().unwrap().to_owned()));

        let dispatch_freeze_all = |app: &mut HirariAmeApp| {
            app.on_event(&AmeEvent::ActionInvoked {
                target: ame_ui::view::ViewId(0),
                action_id: "track.freeze_all".to_owned(),
                value: None,
            });
            let deadline = std::time::Instant::now() + Duration::from_secs(12);
            while app.freeze_track_name.get().is_some() {
                let core = app.core.clone().expect("offline engine");
                app.poll_freeze(&core);
                assert!(
                    std::time::Instant::now() < deadline,
                    "freeze-all worker did not finish: {}",
                    app.transport_feedback.get().unwrap_or_default()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };

        dispatch_freeze_all(&mut app);
        assert!(core.is_track_frozen(first));
        assert!(core.is_track_frozen(second));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Froze 2 tracks")
        );

        // One undo steps back only the last track the batch froze,
        // exactly like freezing the tracks individually.
        core.undo();
        assert!(core.is_track_frozen(first));
        assert!(!core.is_track_frozen(second));

        // A second freeze-all now targets only the live track.
        dispatch_freeze_all(&mut app);
        assert!(core.is_track_frozen(first));
        assert!(core.is_track_frozen(second));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Froze 1 track")
        );

        // With everything frozen, freeze-all is an explicit no-op.
        dispatch_freeze_all(&mut app);
        assert!(core.is_track_frozen(first));
        assert!(core.is_track_frozen(second));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No unfrozen tracks to freeze")
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn render_in_place_is_cancellable_and_commits_one_reloadable_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert!(core.set_track_name(track, "Render Source"));
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, source.to_str().unwrap(), 0.0));
        app.refresh_arrange_state(&core);
        let before = app.tracks.get().len();
        let directory = std::env::temp_dir().join(format!(
            "hirari-render-in-place-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let project = directory.join("session.hirari");
        let project_path = project.to_str().unwrap();
        app.project_path.replace(Some(project_path.to_owned()));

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
            assert_eq!(app.tracks.get().len(), before);
        };
        start(&mut app);
        app.cancel_audio_export();
        finish(&mut app);
        assert_eq!(app.tracks.get().len(), before);
        assert_eq!(
            std::fs::read_dir(directory.join("Rendered Audio"))
                .unwrap()
                .count(),
            0
        );

        start(&mut app);
        finish(&mut app);
        assert_eq!(app.tracks.get().len(), before + 1);
        let selected = app.selected_clip.get().expect("rendered clip selected");
        let output = app
            .tracks
            .get()
            .into_iter()
            .find(|track| track.id == selected.0)
            .unwrap();
        assert_eq!(output.name, "Render Source RIP");
        assert_eq!(output.clips.len(), 1);
        assert_eq!(output.clips[0].start_beat, 0.0);
        let render_dir = directory.join("Rendered Audio");
        let output_dir = std::fs::read_dir(&render_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let asset = std::fs::read_dir(output_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(core.validate_render_output(asset.to_str().unwrap(), true));
        core.undo();
        assert_eq!(HirariAmeApp::read_arrange_tracks(&core).len(), before);
        assert!(asset.is_file(), "redo still needs the rendered audio");
        core.redo();
        assert_eq!(HirariAmeApp::read_arrange_tracks(&core).len(), before + 1);
        assert!(core.save_project(project_path));
        let reopened = HirariCore::new_offline().unwrap();
        assert!(reopened.load_project(project_path));
        let tracks = HirariAmeApp::read_arrange_tracks(&reopened);
        assert!(tracks
            .iter()
            .any(|track| track.name == "Render Source RIP" && track.clips.len() == 1));
        std::fs::remove_dir_all(directory).unwrap();
    }

    fn rip_wav_files(directory: &std::path::Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        if let Ok(roots) = std::fs::read_dir(directory.join("Rendered Audio")) {
            for root in roots.flatten() {
                if let Ok(entries) = std::fs::read_dir(root.path()) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.extension().is_some_and(|ext| ext == "wav") {
                            files.push(path);
                        }
                    }
                }
            }
        }
        files.sort();
        files
    }

    /// `(peak absolute sample, frame count, sample rate)` of a rendered
    /// WAV, parsed the way the export tests parse their chunk headers.
    fn wav_peak_frames_rate(path: &std::path::Path) -> (f32, u64, u32) {
        let wav = std::fs::read(path).expect("rendered wav must exist");
        let chunk = |name: &[u8; 4]| {
            wav.windows(4)
                .position(|window| window == name)
                .unwrap_or_else(|| panic!("{name:?} chunk missing"))
        };
        let fmt = chunk(b"fmt ");
        let format = u16::from_le_bytes(wav[fmt + 8..fmt + 10].try_into().unwrap());
        let channels = u16::from_le_bytes(wav[fmt + 10..fmt + 12].try_into().unwrap()) as u64;
        let rate = u32::from_le_bytes(wav[fmt + 12..fmt + 16].try_into().unwrap());
        let bits = u16::from_le_bytes(wav[fmt + 22..fmt + 24].try_into().unwrap());
        let data = chunk(b"data");
        let len = u32::from_le_bytes(wav[data + 4..data + 8].try_into().unwrap()) as usize;
        let bytes = &wav[data + 8..data + 8 + len];
        let mut peak = 0.0f32;
        if format == 3 && bits == 32 {
            for sample in bytes.chunks_exact(4) {
                peak = peak.max(f32::from_le_bytes(sample.try_into().unwrap()).abs());
            }
        } else if format == 1 && bits == 16 {
            for sample in bytes.chunks_exact(2) {
                let value = i16::from_le_bytes(sample.try_into().unwrap());
                peak = peak.max(value.unsigned_abs() as f32 / 32768.0);
            }
        } else {
            panic!("unexpected rendered wav format {format} with {bits} bits");
        }
        let bytes_per_frame = channels * u64::from(bits / 8);
        (peak, len as u64 / bytes_per_frame, rate)
    }

    #[test]
    fn render_in_place_options_default_to_wet_and_retain_cycler_selection() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        clear_rip_options();
        let key = app.render_in_place_core_key();

        // Seed the thread-local directly so the test is independent
        // of whatever tail previous runs persisted on this machine.
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        // Default (no interaction): WET plus the tail choice closest to
        // the historical hard-coded 0.5 s (1 s; see the tie-break on
        // RIP_DEFAULT_TAIL_INDEX), mapped exactly like the export card.
        let options = app.render_in_place_options();
        assert_eq!(options, RIP_DEFAULT_OPTIONS);
        assert!(!options.pre_fader);
        assert_eq!(rip_tail_label(options.tail_index), "1 s");
        // Labels replicate the export card's select verbatim, in order;
        // seconds are the shared mapping the start handler threads in.
        assert_eq!(
            RIP_TAIL_LABELS,
            ["None", "1 s", "2 s", "5 s", "10 s", "30 s"]
        );
        for (index, seconds) in [0.0, 1.0, 2.0, 5.0, 10.0, 30.0].into_iter().enumerate() {
            assert_eq!(
                render_tail_seconds(index as i32),
                seconds,
                "tail index {index}"
            );
        }

        // The dry/wet cycler toggles; the tail cycler advances and wraps.
        let dry = cycle_rip_dry_wet_for(key);
        assert!(dry.pre_fader);
        assert_eq!(rip_variant_text(dry), "DRY, tail 1 s");
        assert_eq!(app.render_in_place_options(), dry);
        assert!(!cycle_rip_dry_wet_for(key).pre_fader);
        let tailed = cycle_rip_tail_for(key);
        assert_eq!(rip_variant_text(tailed), "WET, tail 2 s");
        let labels: Vec<&str> = (0..6)
            .map(|_| rip_tail_label(cycle_rip_tail_for(key).tail_index))
            .collect();
        assert_eq!(labels, ["5 s", "10 s", "30 s", "None", "1 s", "2 s"]);

        // A second paint (options-view rebuild) reads the same selection
        // back from the thread-local: the getter is unchanged across
        // rebuilds, and each rebuild yields the two-cycler row shape.
        // (Label-level paint assertions need the harness describe tree,
        // which gains this row when clip_inspector.rs wires it in.)
        let selected = app.render_in_place_options();
        for _ in 0..2 {
            match app.render_in_place_options_view() {
                View::Wrap { children, .. } => {
                    assert_eq!(children.len(), 3);
                    assert!(children
                        .iter()
                        .all(|child| matches!(child, View::Button(_))));
                }
                _ => panic!("options view must be the cycler row"),
            }
        }
        assert_eq!(app.render_in_place_options(), selected);

        // A different core key falls back to the persisted preference
        // rather than inheriting this app's selection.
        assert_eq!(
            rip_options_for(key.wrapping_add(1)),
            RenderInPlaceOptions {
                pre_fader: false,
                tail_index: crate::ui_shared::preferences::load_rip_tail_index(),
                range_mode: RipRangeMode::Full,
            }
        );
        clear_rip_options();
        assert_eq!(
            app.render_in_place_options(),
            RenderInPlaceOptions {
                pre_fader: false,
                tail_index: crate::ui_shared::preferences::load_rip_tail_index(),
                range_mode: RipRangeMode::Full,
            }
        );
    }

    #[test]
    fn rip_range_resolution_full_ignores_cycle_and_cycle_requires_a_window() {
        // FULL is the historical whole-track render: the cycle is never
        // consulted, empty or not.
        assert_eq!(resolve_rip_range(RipRangeMode::Full, 0, 0), Ok(None));
        assert_eq!(resolve_rip_range(RipRangeMode::Full, 100, 200), Ok(None));
        // CYCLE passes the window through, and refuses an empty/inverted
        // cycle instead of silently rendering the whole track.
        assert_eq!(
            resolve_rip_range(RipRangeMode::Cycle, 100, 200),
            Ok(Some(100..200))
        );
        assert!(resolve_rip_range(RipRangeMode::Cycle, 200, 200).is_err());
        assert!(resolve_rip_range(RipRangeMode::Cycle, 300, 200).is_err());
        assert_eq!(cycle_sample_range(0, 1), Some(0..1));
        assert_eq!(cycle_sample_range(1, 1), None);
        assert_eq!(rip_range_label(RipRangeMode::Full), "FULL");
        assert_eq!(rip_range_label(RipRangeMode::Cycle), "CYCLE");
    }

    #[test]
    fn rip_render_plan_places_full_at_source_extent_and_cycle_at_cycle_start() {
        // FULL with an extent: render extent+tail, land at the extent
        // start — a mid-project source is neither shifted to 0 nor
        // doubled by leading silence from a from-0 render.
        assert_eq!(
            rip_render_plan(RipRangeMode::Full, None, Some(48_000..96_000), 48_000),
            RipRenderPlan {
                render_range: Some(48_000..144_000),
                placement_sample: 48_000,
            }
        );
        // FULL with a whole-project source (extent starts at 0) renders
        // and lands exactly as the historical from-0 render did, tail
        // included in the window.
        assert_eq!(
            rip_render_plan(RipRangeMode::Full, None, Some(0..96_000), 0),
            RipRenderPlan {
                render_range: Some(0..96_000),
                placement_sample: 0,
            }
        );
        // FULL without an extent (send-fed bus, empty track) keeps the
        // whole-arrangement render from the origin.
        assert_eq!(
            rip_render_plan(RipRangeMode::Full, None, None, 48_000),
            RipRenderPlan {
                render_range: None,
                placement_sample: 0,
            }
        );
        assert_eq!(
            rip_render_plan(RipRangeMode::Full, None, Some(10..10), 48_000),
            RipRenderPlan {
                render_range: None,
                placement_sample: 0,
            }
        );
        // CYCLE renders exactly its window (tail ignored) and lands at
        // the cycle start, whatever the source extent is.
        assert_eq!(
            rip_render_plan(
                RipRangeMode::Cycle,
                Some(96_000..144_000),
                Some(0..48_000),
                48_000,
            ),
            RipRenderPlan {
                render_range: Some(96_000..144_000),
                placement_sample: 96_000,
            }
        );
        // Defensive: a missing cycle fell back upstream already; the
        // plan itself never invents a placement for it.
        assert_eq!(
            rip_render_plan(RipRangeMode::Cycle, None, Some(48_000..96_000), 0),
            RipRenderPlan {
                render_range: None,
                placement_sample: 0,
            }
        );
    }

    #[test]
    fn rip_tail_samples_mirrors_the_bounce_plan_tail_math() {
        assert_eq!(rip_tail_samples(1.0, 48_000.0), 48_000);
        assert_eq!(rip_tail_samples(0.0, 48_000.0), 0);
        assert_eq!(rip_tail_samples(5.0, 44_100.0), 220_500);
        assert_eq!(rip_tail_samples(2.5, 48_000.0), 120_000);
        // Core bounds apply: negatives clamp to none, over-60s to 60s.
        assert_eq!(rip_tail_samples(-2.0, 48_000.0), 0);
        assert_eq!(rip_tail_samples(61.0, 48_000.0), 60 * 48_000);
        assert_eq!(rip_tail_samples(f32::NAN, 48_000.0), 0);
        assert_eq!(rip_tail_samples(1.0, 0.0), 0);
        assert_eq!(rip_tail_samples(1.0, f64::INFINITY), 0);
    }

    #[test]
    fn rip_range_cycler_toggles_between_full_and_cycle() {
        let key = 977_003usize;
        RIP_OPTIONS.with(|slot| *slot.borrow_mut() = Some((key, RIP_DEFAULT_OPTIONS)));
        assert_eq!(rip_options_for(key).range_mode, RipRangeMode::Full);
        let cycle = cycle_rip_range_for(key);
        assert_eq!(cycle.range_mode, RipRangeMode::Cycle);
        // Cycle text names the range, not a tail the render will not append.
        assert_eq!(rip_variant_text(cycle), "WET, cycle range");
        assert_eq!(rip_options_for(key), cycle);
        let full = cycle_rip_range_for(key);
        assert_eq!(full.range_mode, RipRangeMode::Full);
        assert_eq!(rip_variant_text(full), "WET, tail 1 s");
        // A different core key does not inherit this selection.
        assert_eq!(
            rip_options_for(key.wrapping_add(1)).range_mode,
            RipRangeMode::Full
        );
        clear_rip_options();
    }

    #[test]
    fn freeze_tail_defaults_to_two_seconds_and_cycles() {
        let key = 977_001usize;
        // Seed the thread-local directly so the test does not depend
        // on whatever the machine's persisted preference holds.
        FREEZE_TAIL_INDEX.with(|slot| *slot.borrow_mut() = Some((key, FREEZE_DEFAULT_TAIL_INDEX)));
        // Default is the historical FREEZE_TAIL_SECONDS (2s).
        assert_eq!(freeze_tail_index_for(key), FREEZE_DEFAULT_TAIL_INDEX);
        assert_eq!(freeze_tail_seconds_for(key), 2);
        assert_eq!(cycle_freeze_tail_for(key), 3);
        assert_eq!(freeze_tail_seconds_for(key), 5);
        assert_eq!(cycle_freeze_tail_for(key), 4);
        assert_eq!(cycle_freeze_tail_for(key), 5);
        assert_eq!(cycle_freeze_tail_for(key), 0);
        assert_eq!(freeze_tail_seconds_for(key), 0);
        // Leave no residue for later tests on this thread.
        FREEZE_TAIL_INDEX.with(|slot| *slot.borrow_mut() = None);
    }

    fn freeze_target_track(id: u32, kind: &str) -> ArrangeTrack {
        ArrangeTrack {
            id,
            name: format!("Track {id}"),
            kind: kind.to_owned(),
            color: [120, 130, 140],
            clips: Vec::new(),
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: Vec::new(),
            plugin_bypass: Vec::new(),
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden: false,
            stack_collapsed: false,
        }
    }

    #[test]
    fn freeze_all_targets_skip_frozen_nonfreezable_and_zero_id_tracks() {
        let tracks = vec![
            freeze_target_track(1, "Midi"),
            freeze_target_track(2, "Bus"),
            freeze_target_track(3, "Audio"),
            freeze_target_track(0, "Midi"),
            freeze_target_track(4, " Instrument "),
            freeze_target_track(5, "Vocal"),
        ];
        // Track 3 is already frozen: the batch must not re-render it.
        assert_eq!(freeze_all_targets(&tracks, &|id| id == 3), vec![1, 4, 5]);
        assert_eq!(
            freeze_all_targets(&tracks, &|_| true),
            Vec::<u32>::new(),
            "everything frozen means no targets"
        );
    }

    #[test]
    fn freeze_wet_defaults_to_dry_and_cycles() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("freeze-wet");
        let key = 977_002usize;
        // The fallback reads the persisted preference; normalize it so a
        // prior run or another test leaving WET on cannot poison this one.
        let _ = crate::ui_shared::preferences::store_freeze_wet(false);
        clear_freeze_wet();
        // Default is DRY: the historical pre-strip capture semantics.
        assert!(!freeze_wet_for(key));
        FREEZE_WET.with(|slot| *slot.borrow_mut() = Some((key, false)));
        assert!(!freeze_wet_for(key));
        assert!(cycle_freeze_wet_for(key));
        assert!(freeze_wet_for(key));
        assert!(!cycle_freeze_wet_for(key));
        assert!(!freeze_wet_for(key));
        // A different core key does not inherit this selection.
        assert!(!freeze_wet_for(key.wrapping_add(1)));
        // Leave no residue for later tests on this thread.
        let _ = crate::ui_shared::preferences::store_freeze_wet(false);
        clear_freeze_wet();
    }

    #[test]
    fn freeze_completed_caption_acknowledges_a_late_cancel() {
        // No cancel: the historical bare caption, byte-identical.
        assert_eq!(freeze_completed_caption("Track 1", false), "Froze Track 1");
        // Cancel latched but the freeze still completed (publish
        // in flight, or worker already finished before the poll):
        // the caption acknowledges the cancel arrived too late
        // instead of whiplashing "Cancelling…" into a bare "Froze …".
        assert_eq!(
            freeze_completed_caption("Track 1", true),
            "Froze Track 1 (cancel arrived too late to stop it)"
        );
    }

    #[test]
    fn freeze_cancel_with_no_job_still_reports_failed() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        // No freeze was started: the slot is empty, so the core
        // honestly refuses and the UI takes its FAILED path.
        assert!(!core.cancel_track_freeze());
        app.freeze_track_name.set(Some("No Job".to_owned()));
        app.cancel_freeze();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Freeze cancel FAILED")
        );
        assert!(!app.freeze_cancelling.get());
    }

    #[test]
    fn freeze_cancel_after_finish_before_poll_is_noop_success_not_failed() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        core.set_midi_note(track, 69, 100, 0, 4096);
        let directory =
            std::env::temp_dir().join(format!("hirari-ui-freeze-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let project = directory.join("Session.hirari");
        let project_path = project.to_str().unwrap().to_owned();

        core.start_track_freeze(track, Some(project_path), 2, false)
            .unwrap();
        // Mirror the UI start arm (toggle's freeze branch).
        app.freeze_progress.set(0);
        app.freeze_cancelling.set(false);
        app.freeze_track_name.set(Some("Cancel Race".to_owned()));

        // Wait for publication WITHOUT polling the freeze result:
        // polling is what takes the worker slot, and leaving the
        // finished job in the slot is the state under test.
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        while !core.is_track_frozen(track) {
            assert!(
                std::time::Instant::now() < deadline,
                "freeze did not publish"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        // Publication precedes thread exit by a small tail (history
        // record + return); give the worker time to actually finish
        // while its job stays unpolled in the slot.
        std::thread::sleep(Duration::from_millis(250));
        assert!(
            core.track_freeze_progress().is_some(),
            "finished job must still occupy the slot until polled"
        );

        // Cancel on the finished-but-unpolled worker: success-noop,
        // never the FAILED caption, and the next poll surfaces the
        // real (completed) result with the late cancel acknowledged.
        app.cancel_freeze();
        assert!(app.freeze_cancelling.get());
        assert_ne!(
            app.transport_feedback.get().as_deref(),
            Some("Freeze cancel FAILED")
        );
        app.poll_freeze(&core);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Froze Cancel Race (cancel arrived too late to stop it)")
        );
        assert!(app.freeze_track_name.get().is_none());
        assert!(
            !app.freeze_cancelling.get(),
            "completion consumes the latched cancel"
        );
        assert!(core.is_track_frozen(track));
        // Poll took the slot, so a further cancel is honestly refused.
        assert!(!core.cancel_track_freeze());
        std::fs::remove_dir_all(directory).unwrap();
    }
