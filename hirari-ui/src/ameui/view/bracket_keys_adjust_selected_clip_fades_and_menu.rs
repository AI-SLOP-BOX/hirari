

    #[test]
    fn bracket_keys_adjust_selected_clip_fades_and_menu() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-fade-keys-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (track, clip.id))
            })
            .expect("seeded region must publish a clip");
        app.selected_clip.set(Some(clip));
        app.refresh_arrange_state(&core);
        let fades = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (clip.fade_in, clip.fade_out))
                    .unwrap_or((0.0, 0.0))
            })
        };
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.clip_fade_in_up",
            "arrange.clip_fade_in_down",
            "arrange.clip_fade_out_up",
            "arrange.clip_fade_out_down",
        ] {
            assert!(
                table.iter().any(|(name, items)| name == "Arrange"
                    && items.iter().any(|item| item.action_id == id)),
                "Arrange menu must carry {id}"
            );
        }
        assert!(press(&mut app, "]", KeyModifiers::default()));
        assert_eq!(app.status.get(), "CLIP FADE IN 5%");
        assert!((fades(&app).0 - 0.05).abs() < 1.0e-3);
        assert!(press(&mut app, "]", KeyModifiers::default()));
        assert_eq!(app.status.get(), "CLIP FADE IN 10%");
        assert!((fades(&app).0 - 0.10).abs() < 1.0e-3);
        assert!(press(&mut app, "[", KeyModifiers::default()));
        assert_eq!(app.status.get(), "CLIP FADE IN 5%");
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "]", shift));
        assert_eq!(app.status.get(), "CLIP FADE OUT 5%");
        assert!((fades(&app).1 - 0.05).abs() < 1.0e-3);
        invoke(&mut app, "arrange.clip_fade_out_down");
        assert_eq!(app.status.get(), "CLIP FADE OUT 0%");
        assert!(fades(&app).1.abs() < 1.0e-3);
        invoke(&mut app, "arrange.clip_fade_in_up");
        assert_eq!(app.status.get(), "CLIP FADE IN 10%");
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (fades(&app).0 - 0.05).abs() < 1.0e-3,
            "one undo restores the previous fade: {:?}",
            fades(&app)
        );
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "f", combo));
        assert_eq!(app.status.get(), "FADE IN SHAPE S-CURVE");
        assert!(press(&mut app, "g", combo));
        assert_eq!(app.status.get(), "FADE OUT SHAPE S-CURVE");
        let shapes = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (clip.fade_in_shape, clip.fade_out_shape))
            })
            .expect("clip must still exist");
        assert_eq!(shapes, (1, 1));
        assert!(press(&mut app, "u", combo));
        assert_eq!(app.status.get(), "CLIP LOOP 2×");
        let loop_count = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| clip.loop_count)
            })
            .expect("clip must still exist");
        assert_eq!(loop_count, 2);
        core.undo();
        app.refresh_arrange_state(&core);
        let loop_restored = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| clip.loop_count)
            })
            .unwrap_or(0);
        assert_eq!(loop_restored, 1, "one undo restores the loop count");
        assert!(press(&mut app, ".", combo));
        assert_eq!(app.status.get(), "CLIP PITCH +1.0 st");
        let pitch_up = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| clip.pitch_semitones)
            })
            .unwrap_or(0.0);
        assert!((pitch_up - 1.0).abs() < 0.05);
        assert!(press(&mut app, ",", combo));
        assert_eq!(app.status.get(), "CLIP PITCH +0.0 st");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ctrl_alt_shift_h_moves_selected_clips_to_playhead_as_a_group() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-move-playhead-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 4_800);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 6.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clips = |app: &HirariAmeApp| {
            let mut values: Vec<(u32, i32, f32)> = app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| {
                        candidate
                            .clips
                            .iter()
                            .map(|clip| (track, clip.id, clip.start_beat))
                            .collect()
                    })
                    .unwrap_or_default()
            });
            values.sort_by(|a, b| a.2.total_cmp(&b.2));
            values
        };
        let before = clips(&app);
        assert_eq!(before.len(), 2);
        app.selected_clip.set(Some((before[0].0, before[0].1)));
        app.selected_clips.set(vec![(before[1].0, before[1].1)]);
        app.playhead_beats.set(20.0);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.move_to_playhead")),
            "Arrange menu must carry arrange.move_to_playhead"
        );
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "h", combo));
        assert_eq!(app.status.get(), "2 CLIPS MOVED TO PLAYHEAD @ 20.00 BEATS");
        let after = clips(&app);
        assert!((after[0].2 - 20.0).abs() < 0.05);
        assert!(
            (after[1].2 - 26.0).abs() < 0.05,
            "relative offset is preserved: {after:?}"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        let restored = clips(&app);
        assert!((restored[0].2 - before[0].2).abs() < 0.05);
        assert!((restored[1].2 - before[1].2).abs() < 0.05);
        app.selected_clip.set(Some((restored[0].0, restored[0].1)));
        app.selected_clips.set(vec![(restored[1].0, restored[1].1)]);
        app.playhead_beats.set(20.0);
        assert!(press(&mut app, "v", combo));
        assert_eq!(app.status.get(), "2 CLIPS DUPLICATED TO PLAYHEAD");
        let duplicated = clips(&app);
        assert_eq!(duplicated.len(), 4);
        assert!(duplicated.iter().any(|clip| (clip.2 - 20.0).abs() < 0.05));
        assert!(duplicated.iter().any(|clip| (clip.2 - 26.0).abs() < 0.05));
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(clips(&app).len(), 2);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.duplicate_to_playhead")),
            "Arrange menu must carry arrange.duplicate_to_playhead"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ctrl_shift_v_pastes_clips_at_original_position() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-paste-original-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 4_800);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 6.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clips = |app: &HirariAmeApp| {
            let mut values: Vec<(u32, i32, f32)> = app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| {
                        candidate
                            .clips
                            .iter()
                            .map(|clip| (track, clip.id, clip.start_beat))
                            .collect()
                    })
                    .unwrap_or_default()
            });
            values.sort_by(|a, b| a.2.total_cmp(&b.2));
            values
        };
        let before = clips(&app);
        assert_eq!(before.len(), 2);
        app.selected_clip.set(Some((before[0].0, before[0].1)));
        app.selected_clips.set(vec![(before[1].0, before[1].1)]);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Edit"
                && items
                    .iter()
                    .any(|item| item.action_id == "edit.paste_original")),
            "Edit menu must carry edit.paste_original"
        );
        assert!(press(&mut app, "c", ctrl));
        assert_eq!(app.status.get(), "2 CLIPS COPIED");
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        app.playhead_beats.set(20.0);
        assert!(press(&mut app, "h", combo));
        assert_eq!(app.status.get(), "2 CLIPS MOVED TO PLAYHEAD @ 20.00 BEATS");
        let moved = clips(&app);
        assert_eq!(moved.len(), 2);
        assert!(moved.iter().all(|clip| clip.2 >= 19.95));
        assert!(press(&mut app, "v", ctrl_shift));
        assert_eq!(app.status.get(), "2 CLIPS PASTED AT ORIGINAL POSITION");
        let restored = clips(&app);
        assert_eq!(restored.len(), 4);
        assert!(restored.iter().any(|clip| (clip.2 - 0.0).abs() < 0.05));
        assert!(restored.iter().any(|clip| (clip.2 - 6.0).abs() < 0.05));
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(clips(&app).len(), 2);
        ame_ui::app::App::on_native_menu_action(&mut app, "edit.paste_original");
        assert_eq!(clips(&app).len(), 4);
        assert_eq!(app.status.get(), "2 CLIPS PASTED AT ORIGINAL POSITION");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ctrl_alt_shift_q_quantizes_selected_clip_starts_to_grid() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-quantize-clips-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 4_800);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.3));
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 8.7));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_snap_division.set(4.0);
        let clips = |app: &HirariAmeApp| {
            let mut values: Vec<(u32, i32, f32)> = app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| {
                        candidate
                            .clips
                            .iter()
                            .map(|clip| (track, clip.id, clip.start_beat))
                            .collect()
                    })
                    .unwrap_or_default()
            });
            values.sort_by(|a, b| a.2.total_cmp(&b.2));
            values
        };
        let before = clips(&app);
        assert_eq!(before.len(), 2);
        app.selected_clip.set(Some((before[0].0, before[0].1)));
        app.selected_clips.set(vec![(before[1].0, before[1].1)]);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.quantize_clips")),
            "Arrange menu must carry arrange.quantize_clips"
        );
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "q", combo));
        assert_eq!(app.status.get(), "2 CLIPS QUANTIZED TO GRID");
        let snapped = clips(&app);
        assert!((snapped[0].2 - 0.0).abs() < 0.02);
        assert!((snapped[1].2 - 9.0).abs() < 0.02);
        core.undo();
        app.refresh_arrange_state(&core);
        let restored = clips(&app);
        assert!((restored[0].2 - 0.3).abs() < 0.02);
        assert!((restored[1].2 - 8.7).abs() < 0.02);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn alt_shift_arrows_slip_selected_clip_source_window() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-slip-keys-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        let clip_id = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| clip.id)
            })
            .expect("seeded clip");
        assert!(core.set_region_trim(track, clip_id as u32, 0.0, 0.5));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_snap_division.set(16.0);
        let clip_trim = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (clip.trim_start, clip.trim_end))
            })
        };
        let before = clip_trim(&app).expect("clip must exist");
        app.selected_clip.set(Some((track, clip_id)));
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in ["arrange.clip_slip_left", "arrange.clip_slip_right"] {
            assert!(
                table.iter().any(|(name, items)| name == "Arrange"
                    && items.iter().any(|item| item.action_id == id)),
                "Arrange menu must carry {id}"
            );
        }
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", alt_shift));
        assert_eq!(app.status.get(), "CLIP SLIPPED +0.25 BEATS");
        let slipped = clip_trim(&app).expect("clip must exist");
        assert!(
            slipped.0 > before.0 + 0.01 || slipped.1 > before.1 + 0.01,
            "source window must move: before={before:?} after={slipped:?}"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        let restored = clip_trim(&app).expect("clip must exist");
        assert!((restored.0 - before.0).abs() < 0.001);
        assert!((restored.1 - before.1).abs() < 0.001);
        invoke(&mut app, "arrange.clip_slip_right");
        assert_eq!(app.status.get(), "CLIP SLIPPED +0.25 BEATS");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn alt_shift_brackets_trim_selected_clip_edges_to_playhead_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-trim-playhead-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip_state = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| {
                        (
                            clip.id,
                            clip.start_beat,
                            clip.length_beats,
                            clip.trim_start,
                            clip.trim_end,
                        )
                    })
            })
        };
        let (clip_id, start, len, trim_start, trim_end) =
            clip_state(&app).expect("seeded region must publish a clip");
        assert!(trim_start.abs() < 1.0e-4);
        assert!((trim_end - 1.0).abs() < 1.0e-4);
        app.selected_clip.set(Some((track, clip_id)));
        app.refresh_arrange_state(&core);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.trim_clip_start_at_playhead",
            "arrange.trim_clip_end_at_playhead",
        ] {
            assert!(
                menu_has(&table, "Arrange", id),
                "Arrange menu must carry {id}"
            );
        }
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        app.playhead_beats
            .set(f64::from(start) + f64::from(len) * 0.25);
        assert!(press(&mut app, "[", alt_shift));
        assert_eq!(app.status.get(), "CLIP START TRIMMED TO PLAYHEAD");
        let (_, trimmed_start, trimmed_len, new_trim_start, new_trim_end) =
            clip_state(&app).expect("clip must still exist");
        assert!(
            (trimmed_start - (start + len * 0.25)).abs() < 0.05,
            "start should move to the playhead: {trimmed_start}"
        );
        assert!(
            (trimmed_len - len * 0.75).abs() < 0.05,
            "length should shrink to the remaining clip: {trimmed_len}"
        );
        assert!((new_trim_start - 0.25).abs() < 0.03);
        assert!((new_trim_end - 1.0).abs() < 0.03);
        core.undo();
        app.refresh_arrange_state(&core);
        let (_, restored_start, restored_len, restored_trim_start, restored_trim_end) =
            clip_state(&app).expect("clip must exist after undo");
        assert!((restored_start - start).abs() < 0.002);
        assert!((restored_len - len).abs() < 0.002);
        assert!((restored_trim_start - trim_start).abs() < 0.002);
        assert!((restored_trim_end - trim_end).abs() < 0.002);

        app.playhead_beats
            .set(f64::from(start) + f64::from(len) * 0.75);
        assert!(press(&mut app, "]", alt_shift));
        assert_eq!(app.status.get(), "CLIP END TRIMMED TO PLAYHEAD");
        let (_, end_start, end_len, end_trim_start, end_trim_end) =
            clip_state(&app).expect("clip must still exist");
        assert!((end_start - start).abs() < 0.002);
        assert!((end_len - len * 0.75).abs() < 0.05);
        assert!(end_trim_start.abs() < 0.03);
        assert!((end_trim_end - 0.75).abs() < 0.03);
        core.undo();
        app.refresh_arrange_state(&core);

        app.playhead_beats
            .set(f64::from(start) + f64::from(len) * 0.5);
        invoke(&mut app, "arrange.trim_clip_end_at_playhead");
        assert_eq!(app.status.get(), "CLIP END TRIMMED TO PLAYHEAD");
        let (_, _, _, _, menu_trim_end) = clip_state(&app).expect("clip must still exist");
        assert!((menu_trim_end - 0.5).abs() < 0.04);
        core.undo();
        app.refresh_arrange_state(&core);

        app.playhead_beats
            .set(f64::from(start) + f64::from(len) + 5.0);
        assert!(press(&mut app, "]", alt_shift));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Playhead is outside selected clips")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn marker_nudge_range_end_and_clear_shortcuts_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        assert!(core.upsert_marker(1, "Verse", 4.0, "#646496"));
        assert!(core.upsert_marker_with_end_beat(2, "Chorus", 8.0, "#646496", Some(12.0)));
        app.markers.set(parse_markers(&core.markers_json()));
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_snap_division.set(4.0);
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.marker_nudge_left",
            "arrange.marker_nudge_right",
            "arrange.set_marker_range_start",
            "arrange.set_marker_range_end",
            "arrange.split_marker_range",
            "arrange.clear_marker_range",
        ] {
            assert!(
                menu_has(&table, "Arrange", id),
                "Arrange Markers submenu must carry {id}"
            );
        }
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        app.playhead_beats.set(4.0);
        assert!(press(&mut app, "]", combo));
        assert_eq!(app.status.get(), "MARKER Verse @ 5.00");
        assert!((app.playhead_beats.get() - 5.0).abs() < 0.02);
        let marker = |app: &HirariAmeApp, id: u32| {
            app.markers
                .get()
                .into_iter()
                .find(|marker| marker.id == id)
                .expect("marker must exist")
        };
        assert!((marker(&app, 1).beat - 5.0).abs() < 0.02);
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));
        assert!((marker(&app, 1).beat - 4.0).abs() < 0.02);
        app.playhead_beats.set(4.0);
        assert!(press(&mut app, "[", combo));
        assert_eq!(app.status.get(), "MARKER Verse @ 3.00");
        assert!((marker(&app, 1).beat - 3.0).abs() < 0.02);
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));

        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "]", combo));
        assert_eq!(app.status.get(), "MARKER Chorus 9.00..13.00");
        let moved = marker(&app, 2);
        assert!((moved.beat - 9.0).abs() < 0.02);
        assert!((moved.end_beat.unwrap_or(0.0) - 13.0).abs() < 0.02);
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));
        let restored = marker(&app, 2);
        assert!((restored.beat - 8.0).abs() < 0.02);
        assert!((restored.end_beat.unwrap_or(0.0) - 12.0).abs() < 0.02);

        app.playhead_beats.set(10.0);
        invoke(&mut app, "arrange.set_marker_range_start");
        assert_eq!(app.status.get(), "MARKER Chorus 10.00..12.00");
        let shifted = marker(&app, 2);
        assert!((shifted.beat - 10.0).abs() < 0.02);
        assert!((shifted.end_beat.unwrap_or(0.0) - 12.0).abs() < 0.02);
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));
        let restored_start = marker(&app, 2);
        assert!((restored_start.beat - 8.0).abs() < 0.02);
        assert!((restored_start.end_beat.unwrap_or(0.0) - 12.0).abs() < 0.02);
        app.playhead_beats.set(10.0);
        invoke(&mut app, "arrange.set_marker_range_end");
        assert_eq!(app.status.get(), "MARKER Chorus 8.00..10.00");
        assert!((marker(&app, 2).end_beat.unwrap_or(0.0) - 10.0).abs() < 0.02);
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));
        assert!((marker(&app, 2).end_beat.unwrap_or(0.0) - 12.0).abs() < 0.02);
        app.playhead_beats.set(12.5);
        invoke(&mut app, "arrange.set_marker_range_end");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No ranged marker spans the playhead")
        );
        app.playhead_beats.set(8.0);
        invoke(&mut app, "arrange.clear_marker_range");
        assert_eq!(app.status.get(), "MARKER RANGE CLEARED · Chorus");
        assert_eq!(marker(&app, 2).end_beat, None);
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));
        assert!((marker(&app, 2).end_beat.unwrap_or(0.0) - 12.0).abs() < 0.02);
        invoke(&mut app, "arrange.clear_marker_range");
        assert_eq!(app.status.get(), "MARKER RANGE CLEARED · Chorus");
        core.undo();
        app.markers.set(parse_markers(&core.markers_json()));

        assert!(core.move_marker(1, 0.0, None));
        app.markers.set(parse_markers(&core.markers_json()));
        app.playhead_beats.set(0.0);
        assert!(press(&mut app, "[", combo));
        assert_eq!(app.status.get(), "MARKER AT START");
        assert!(marker(&app, 1).beat.abs() < 1.0e-4);
        app.playhead_beats.set(20.0);
        assert!(press(&mut app, "]", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No marker at playhead")
        );
        app.arrange_locked.set(true);
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "]", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
    }
