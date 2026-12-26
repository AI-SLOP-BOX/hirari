

    #[test]
    fn ctrl_alt_p_selects_the_clip_at_the_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-at-ph-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let (clip_id, start, length) = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("seeded region publishes a clip");
        app.playhead_beats.set(f64::from(start + length * 0.5));
        app.selected_clip.set(None);
        app.piano_track.set(0);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "p", ctrl_alt));
        assert_eq!(app.selected_clip.get(), Some((track, clip_id)));
        assert_eq!(app.piano_track.get(), track);
        assert!(app.status.get().starts_with("CLIP SELECTED"));
        app.playhead_beats.set(10_000.0);
        assert!(press(&mut app, "p", ctrl_alt));
        assert_eq!(app.status.get(), "NO CLIP AT PLAYHEAD");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ctrl_alt_arrows_select_adjacent_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-nav-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        assert!(core.add_region(track_a, path.to_str().expect("path"), 0.0));
        assert!(core.add_region(track_b, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.selected_clip.set(None);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        let clips = app
            .tracks
            .get()
            .iter()
            .flat_map(|track| track.clips.iter().map(move |clip| (track.id, clip.id)))
            .collect::<Vec<_>>();
        assert_eq!(clips.len(), 2, "two seeded regions publish two clips");
        assert!(press(&mut app, "Named(Right)", ctrl_alt));
        let first = app.selected_clip.get().expect("first clip selected");
        assert_eq!(first, clips[0]);
        assert!(
            app.status.get().starts_with("CLIP SELECTED"),
            "selection reports the clip: {}",
            app.status.get()
        );
        assert_eq!(app.piano_track.get(), first.0);
        assert!(press(&mut app, "Named(Right)", ctrl_alt));
        let second = app.selected_clip.get().expect("second clip selected");
        assert_eq!(second, clips[1]);
        assert!(press(&mut app, "Named(Left)", ctrl_alt));
        assert_eq!(app.selected_clip.get(), Some(first));
        let ctrl_alt_shift = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", ctrl_alt_shift));
        assert_eq!(app.selected_clip.get(), Some(second));
        assert_eq!(app.selected_clips.get(), vec![first]);
        assert!(
            app.status.get().ends_with("2 SELECTED"),
            "extended clip selection reports the count: {}",
            app.status.get()
        );
        assert!(press(
            &mut app,
            "m",
            KeyModifiers {
                control: true,
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "2 CLIPS MUTED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.muted) })),
            "Ctrl+Shift+M mutes every selected clip"
        );
        assert!(press(
            &mut app,
            "Named(Up)",
            KeyModifiers {
                alt: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "2 CLIPS GAIN ADJUSTED");
        assert!(
            app.tracks.with(|tracks| tracks.iter().all(|track| {
                track
                    .clips
                    .iter()
                    .all(|clip| (clip.gain - 1.05).abs() < 1.0e-4)
            })),
            "Alt+Up adjusts gain on every selected clip"
        );
        invoke(&mut app, "arrange.cycle_clip_loop");
        assert_eq!(app.status.get(), "2 CLIPS LOOP CYCLED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.loop_count == 2) })),
            "Cycle Clip Loop applies to every selected clip"
        );
        invoke(&mut app, "arrange.cycle_clip_fade_in_shape");
        assert_eq!(app.status.get(), "2 CLIPS FADE IN SHAPE CYCLED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.fade_in_shape == 1) })),
            "Cycle Clip Fade In Shape applies to every selected clip"
        );
        invoke(&mut app, "arrange.reset_clip_gain");
        assert_eq!(app.status.get(), "2 CLIPS GAIN RESET");
        assert!(
            app.tracks.with(|tracks| tracks.iter().all(|track| {
                track
                    .clips
                    .iter()
                    .all(|clip| (clip.gain - 1.0).abs() < 1.0e-5)
            })),
            "Reset Clip Gain applies to every selected clip"
        );
        assert!(press(
            &mut app,
            "r",
            KeyModifiers {
                control: true,
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "2 CLIPS REVERSED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.reverse) })),
            "Ctrl+Shift+R reverses every selected clip"
        );
        assert!(press(
            &mut app,
            "l",
            KeyModifiers {
                control: true,
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "2 CLIPS LOCKED");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .all(|track| { track.clips.iter().all(|clip| clip.locked) })),
            "Ctrl+Shift+L locks every selected clip"
        );
        assert!(press(&mut app, "Named(Escape)", KeyModifiers::default()));
        assert_eq!(app.selected_clip.get(), None);
        assert!(app.selected_clips.get().is_empty());
        assert_eq!(app.status.get(), "SELECTION CLEARED");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn wheel_scrolls_and_zooms_piano_and_notation_windows() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_geometry = PianoRollGeometry {
            px_per_beat: 10.0,
            px_per_pitch: 10.0,
            top_pitch: 72,
            bottom_pitch: 60,
        };
        let wheel = |delta_x: f64, delta_y: f64, control: bool| CanvasScrollEvent {
            x: 0.0,
            y: 0.0,
            delta_x,
            delta_y,
            modifiers: KeyModifiers {
                control,
                ..Default::default()
            },
        };
        assert!(app.on_canvas_scroll("piano", wheel(0.0, -50.0, false)));
        assert_eq!(app.status.get(), "PIANO WINDOW FROM 5 BEATS");
        assert!(app.on_canvas_scroll("piano", wheel(0.0, -100.0, true)));
        assert_eq!(app.status.get(), "PIANO ZOOM 32 BEATS");
        assert!(app.on_canvas_scroll("notation", wheel(0.0, -50.0, false)));
        assert!(
            app.status.get().starts_with("SCORE WINDOW FROM "),
            "notation wheel scroll reports the new start: {}",
            app.status.get()
        );
        assert!(app.on_canvas_scroll("notation", wheel(0.0, -100.0, true)));
        assert_eq!(app.status.get(), "SCORE ZOOM 32 BEATS");
    }

    #[test]
    fn fill_cycle_repeats_clip_and_batch_split_handles_multiple_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-fill-cycle-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        assert!(core.add_region(track_a, path.to_str().expect("path"), 0.0));
        assert!(core.add_region(track_b, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip_a = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_a)
                    .and_then(|track| track.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("track A region publishes a clip");
        let clip_b = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_b)
                    .and_then(|track| track.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("track B region publishes a clip");
        assert!(
            clip_a.2 > 0.5,
            "seeded wav must publish a measurable clip length: {:?}",
            clip_a
        );
        app.cycle_start_beats.set(clip_a.1);
        app.cycle_end_beats.set(clip_a.1 + clip_a.2 * 3.0);
        app.selected_clip.set(Some((track_a, clip_a.0)));
        app.selected_clips.set(Vec::new());
        invoke(&mut app, "arrange.fill_cycle");
        assert_eq!(app.status.get(), "FILLED CYCLE WITH 2 COPIES");
        let count_a = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == track_a)
                    .map_or(0, |track| track.clips.len())
            })
        };
        assert_eq!(count_a(&app), 3, "fill cycle adds two copies of the clip");
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(count_a(&app), 1, "one undo removes every fill copy");

        app.playhead_beats.set(f64::from(clip_b.1 + clip_b.2 * 0.5));
        app.selected_clip.set(Some((track_a, clip_a.0)));
        app.selected_clips.set(vec![(track_b, clip_b.0)]);
        let ctrl_e = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "e", ctrl_e));
        assert!(
            app.status.get().starts_with("2 CLIPS SPLIT AT "),
            "Ctrl+E splits both selected clips: {}",
            app.status.get()
        );
        let total_clips = app
            .tracks
            .with(|tracks| tracks.iter().map(|track| track.clips.len()).sum::<usize>());
        assert_eq!(total_clips, 4, "both audio clips split into two halves");
        core.undo();
        app.refresh_arrange_state(&core);
        let total_after_undo = app
            .tracks
            .with(|tracks| tracks.iter().map(|track| track.clips.len()).sum::<usize>());
        assert_eq!(total_after_undo, 2, "one undo restores both unsplit clips");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn shift_delete_ripples_clips_and_closes_the_gap() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-ripple-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        let path_text = path.to_str().expect("path");
        assert!(core.add_region_at_beat(track, path_text, 0.0));
        assert!(core.add_region_at_beat(track, path_text, 6.0));
        assert!(core.add_region_at_beat(track, path_text, 12.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clips = app.tracks.with(|tracks| {
            let mut clips = tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.clips.clone())
                .unwrap_or_default();
            clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
            clips
        });
        assert_eq!(clips.len(), 3, "three seeded regions publish three clips");
        let middle = clips[1].clone();
        let tail_before = clips[2].start_beat;
        let length = middle.length_beats;
        assert!(length > 0.5);
        app.selected_clip.set(Some((track, middle.id)));
        app.selected_clips.set(Vec::new());
        assert!(press(
            &mut app,
            "Named(Delete)",
            KeyModifiers {
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.status.get(), "CLIP RIPPLE DELETED");
        let after = app.tracks.with(|tracks| {
            let mut clips = tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.clips.clone())
                .unwrap_or_default();
            clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
            clips
        });
        assert_eq!(after.len(), 2, "ripple delete removes the selected clip");
        assert!(
            (after[1].start_beat - (tail_before - length)).abs() < 0.05,
            "the later clip pulls left by the removed length: {} -> {}",
            tail_before,
            after[1].start_beat
        );
        assert_eq!(app.selected_clip.get(), None);
        core.undo();
        app.refresh_arrange_state(&core);
        let restored = app.tracks.with(|tracks| {
            let mut clips = tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.clips.clone())
                .unwrap_or_default();
            clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
            clips
        });
        assert_eq!(restored.len(), 3, "one undo restores the rippled clip");
        assert!(
            (restored[2].start_beat - tail_before).abs() < 0.05,
            "undo restores the following clip position: {} vs {}",
            restored[2].start_beat,
            tail_before
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn batch_clip_nudge_duplicate_zoom_and_cycle_use_selection_bounds() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-batch-clips-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 48_000);
        let path_text = path.to_str().expect("path");
        assert!(core.add_region_at_beat(track, path_text, 0.0));
        assert!(core.add_region_at_beat(track, path_text, 6.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_snap_division.set(4.0);
        let clip_pairs = |app: &HirariAmeApp| -> Vec<(u32, i32, f32, f32)> {
            let mut rows: Vec<(u32, i32, f32, f32)> = app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .filter(|t| t.id == track)
                    .flat_map(|t| {
                        t.clips
                            .iter()
                            .map(|c| (t.id, c.id, c.start_beat, c.length_beats))
                    })
                    .collect()
            });
            rows.sort_by(|a, b| a.2.total_cmp(&b.2));
            rows
        };
        let start_rows = clip_pairs(&app);
        assert_eq!(start_rows.len(), 2);
        app.selected_clip
            .set(Some((start_rows[1].0, start_rows[1].1)));
        app.selected_clips
            .set(vec![(start_rows[0].0, start_rows[0].1)]);
        let alt_right = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", alt_right));
        assert_eq!(app.status.get(), "2 CLIPS MOVED +1.00 BEATS");
        let nudged = clip_pairs(&app);
        assert!(
            (nudged[0].2 - (start_rows[0].2 + 1.0)).abs() < 0.05
                && (nudged[1].2 - (start_rows[1].2 + 1.0)).abs() < 0.05,
            "both selected clips nudge right by the snap step: {:?} -> {:?}",
            start_rows,
            nudged
        );
        core.undo();
        app.refresh_arrange_state(&core);
        app.selected_clip
            .set(Some((start_rows[1].0, start_rows[1].1)));
        app.selected_clips
            .set(vec![(start_rows[0].0, start_rows[0].1)]);
        let ctrl_d = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "d", ctrl_d));
        assert_eq!(app.status.get(), "2 CLIPS DUPLICATED");
        assert_eq!(
            clip_pairs(&app).len(),
            4,
            "batch duplicate copies both clips"
        );
        assert!(app.selected_clip.get().is_some());
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(clip_pairs(&app).len(), 2, "one undo removes both copies");
        app.selected_clip
            .set(Some((start_rows[1].0, start_rows[1].1)));
        app.selected_clips
            .set(vec![(start_rows[0].0, start_rows[0].1)]);
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "l", shift));
        let expected_end = start_rows[1].2 + start_rows[1].3;
        assert!(
            (app.cycle_start_beats.get() - 0.0).abs() < 0.05
                && (app.cycle_end_beats.get() - expected_end).abs() < 0.05,
            "cycle spans the whole multi-selection: {}..{} expected 0..{}",
            app.cycle_start_beats.get(),
            app.cycle_end_beats.get(),
            expected_end
        );
        assert!(press(&mut app, "z", KeyModifiers::default()));
        assert!(
            app.status.get().starts_with("ZOOM TO 2 CLIPS"),
            "zoom reports the multi-selection bounds: {}",
            app.status.get()
        );
        assert!(app.arrange_zoom.get() > 1.0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn e_cycles_automation_point_curves_on_the_active_lane() {
        use hirari_core_bridge::project_contracts::Curve;
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.75, 0.5), (2.0, 1.0, -0.25), (4.0, 1.25, 0.25)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        assert!(press(&mut app, "e", KeyModifiers::default()));
        assert_eq!(app.status.get(), "AUTOMATION CURVE Shortcut (0.00)");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.volume_automation[1].curve == Curve::Shortcut(0.0))),
            "E advances the selected automation point to zero curvature"
        );
        assert!(press(&mut app, "e", KeyModifiers::default()));
        assert_eq!(app.status.get(), "AUTOMATION CURVE Shortcut (0.50)");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.volume_automation[1].curve == Curve::Shortcut(0.5))),
            "second press reaches the positive curvature"
        );
        app.auto_points.set(vec![2]);
        assert!(press(&mut app, "e", KeyModifiers::default()));
        assert_eq!(app.status.get(), "2 POINTS CURVE Shortcut (-0.50)");
        assert!(
            app.tracks.with(
                |tracks| tracks
                    .iter()
                    .find(|t| t.id == track)
                    .is_some_and(|t| t.volume_automation[1].curve == Curve::Shortcut(-0.5)
                        && t.volume_automation[2].curve == Curve::Shortcut(-0.5))
            ),
            "both selected points cycle together and round-trip through the core"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            app.tracks.with(
                |tracks| tracks
                    .iter()
                    .find(|t| t.id == track)
                    .is_some_and(|t| t.volume_automation[1].curve == Curve::Shortcut(0.5)
                        && t.volume_automation[2].curve == Curve::Shortcut(0.25))
            ),
            "one undo restores the previous point curves"
        );
    }

    #[test]
    fn ctrl_alt_n_adds_an_automation_point_at_the_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.5, 0.0), (2.0, 1.5, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.playhead_beats.set(1.0);
        let ctrl_alt = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "n", ctrl_alt));
        assert_eq!(app.status.get(), "AUTOMATION POINT 1.00 @ 1.00 BEATS");
        assert!(
            app.tracks.with(
                |tracks| tracks.iter().find(|t| t.id == track).is_some_and(|t| t
                    .volume_automation
                    .len()
                    == 3
                    && (t.volume_automation[1].beat - 1.0).abs() < 0.01
                    && (t.volume_automation[1].value - 1.0).abs() < 0.01)
            ),
            "N inserts the interpolated point at the playhead"
        );
        assert_eq!(app.auto_point.get(), Some(1));
        assert!(press(&mut app, "n", ctrl_alt));
        assert_eq!(app.status.get(), "AUTOMATION POINT ALREADY HERE");
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.volume_automation.len() == 2)),
            "one undo removes the inserted automation point"
        );
    }

    #[test]
    fn alt_left_right_nudges_selected_automation_beats() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.75, 0.0), (2.0, 1.0, 0.0), (4.0, 0.5, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_snap_division.set(4.0);
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        let alt_right = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", alt_right));
        assert_eq!(app.status.get(), "AUTOMATION BEAT 3.00");
        assert!(
            app.tracks.with(
                |tracks| tracks.iter().find(|t| t.id == track).is_some_and(|t| (t
                    .volume_automation[1]
                    .beat
                    - 3.0)
                    .abs()
                    < 0.01)
            ),
            "Alt+Right nudges the selected automation point by the snap step"
        );
        assert_eq!(app.auto_point.get(), Some(1));
        assert!(press(&mut app, "Named(Right)", alt_right));
        assert_eq!(app.status.get(), "AUTOMATION BEAT OCCUPIED");
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            app.tracks.with(
                |tracks| tracks.iter().find(|t| t.id == track).is_some_and(|t| (t
                    .volume_automation[1]
                    .beat
                    - 2.0)
                    .abs()
                    < 0.01)
            ),
            "undo restores the previous point beat"
        );
    }

    #[test]
    fn alt_up_down_adjusts_selected_automation_values() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [(0.0, 0.75, 0.5), (2.0, 1.0, 0.0)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(1));
        app.auto_points.set(Vec::new());
        let alt_up = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", alt_up));
        assert_eq!(app.status.get(), "AUTOMATION VALUE 1.05");
        assert!(
            app.tracks.with(
                |tracks| tracks.iter().find(|t| t.id == track).is_some_and(|t| (t
                    .volume_automation[1]
                    .value
                    - 1.05)
                    .abs()
                    < 1.0e-4)
            ),
            "Alt+Up raises the selected automation point value"
        );
        assert!(press(&mut app, "Named(Down)", alt_up));
        assert_eq!(app.status.get(), "AUTOMATION VALUE 1.00");
        app.auto_points.set(vec![0]);
        assert!(press(&mut app, "Named(Up)", alt_up));
        assert_eq!(app.status.get(), "2 POINTS VALUE ADJUSTED");
    }
