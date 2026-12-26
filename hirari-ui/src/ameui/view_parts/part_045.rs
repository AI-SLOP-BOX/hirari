

    #[test]
    fn mixer_shortcuts_adjust_selected_track_volume_and_pan() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_volume(track, 1.0));
        assert!(core.set_pan(track, 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.piano_track.set(track);
        let alt = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Up)", alt));
        let volume = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.volume))
            .unwrap();
        assert!(
            volume > 1.0,
            "Alt+Up raises the selected track volume: {volume}"
        );
        assert!(
            app.status.get().starts_with("TRACK VOLUME"),
            "volume nudge must report: {}",
            app.status.get()
        );
        assert!(press(&mut app, "Named(Down)", alt));
        let volume = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.volume))
            .unwrap();
        assert!(
            (volume - 1.0).abs() < 0.001,
            "Alt+Down lowers it back: {volume}"
        );
        assert!(press(&mut app, "Named(Right)", alt));
        let pan = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.pan))
            .unwrap();
        assert!(pan > 0.0, "Alt+Right pans right: {pan}");
        assert!(
            app.status.get().starts_with("TRACK PAN"),
            "pan nudge must report: {}",
            app.status.get()
        );
        assert!(press(&mut app, "Named(Left)", alt));
        let pan = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.pan))
            .unwrap();
        assert!((pan - 0.0).abs() < 0.001, "Alt+Left pans back: {pan}");
        assert!(core.set_volume(track, 2.0));
        app.refresh_arrange_state(&core);
        assert!(press(&mut app, "Named(Up)", alt));
        assert_eq!(app.status.get(), "VOLUME AT MAXIMUM");
        app.piano_track.set(0);
        assert!(press(&mut app, "Named(Up)", alt));
        assert_eq!(app.status.get(), "No track selected");
    }

    #[test]
    fn audio_clip_process_menu_actions_normalize_gain_silence_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-audio-process-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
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
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.audio_normalize",
            "arrange.audio_normalize_minus1db",
            "arrange.audio_remove_dc",
            "arrange.audio_gain_plus_3db",
            "arrange.audio_gain_minus_3db",
            "arrange.audio_silence",
            "arrange.audio_split_silence",
        ] {
            assert!(
                table.iter().any(|(name, items)| name == "Arrange"
                    && items.iter().any(|item| item.action_id == id)),
                "Arrange menu must carry {id}"
            );
        }
        let depth = core.undo_depth();
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "n", combo));
        assert_eq!(app.status.get(), "CLIP NORMALIZED");
        assert!(
            core.undo_depth() > depth,
            "normalize must record one undo step"
        );
        assert!(press(&mut app, "=", combo));
        assert_eq!(app.status.get(), "CLIP GAIN +3 dB");
        assert!(press(&mut app, "-", combo));
        assert_eq!(app.status.get(), "CLIP GAIN -3 dB");
        assert!(press(&mut app, "b", combo));
        assert_eq!(app.status.get(), "CLIP DC REMOVED");
        assert!(press(&mut app, "0", combo));
        assert_eq!(app.status.get(), "CLIP NORMALIZED TO -1 dBFS");
        assert!(press(&mut app, "s", combo));
        assert!(
            app.transport_feedback.get().as_deref() == Some("No silence found in clip")
                || app.status.get().starts_with("CLIP SPLIT AT SILENCE"),
            "split-silence shortcut must report split or no-silence: status={} feedback={:?}",
            app.status.get(),
            app.transport_feedback.get()
        );
        invoke(&mut app, "arrange.audio_gain_plus_3db");
        assert_eq!(app.status.get(), "CLIP GAIN +3 dB");
        invoke(&mut app, "arrange.audio_remove_dc");
        assert_eq!(app.status.get(), "CLIP DC REMOVED");
        assert!(press(&mut app, "x", combo));
        assert_eq!(app.status.get(), "CLIP SILENCED");
        invoke(&mut app, "arrange.audio_silence");
        assert_eq!(app.status.get(), "CLIP SILENCED");
        app.selected_clip.set(None);
        invoke(&mut app, "arrange.audio_silence");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arranger_section_menu_actions_edit_cycle_range_and_menu_ids() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-section-menu-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 330.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 8.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        for id in [
            "arrange.section_move",
            "arrange.section_move_left",
            "arrange.section_repeat",
            "arrange.section_copy",
            "arrange.section_copy_to_playhead",
            "arrange.section_delete",
            "arrange.section_bake",
            "arrange.section_replace",
        ] {
            assert!(
                menu_has(&table, "Arrange", id),
                "Arrange menu must carry {id}"
            );
        }
        let clip_count = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.clips.len())
                    .unwrap_or(0)
            })
        };
        assert_eq!(clip_count(&app), 2);
        app.cycle_start_beats.set(0.0);
        app.cycle_end_beats.set(0.0);
        invoke(&mut app, "arrange.section_delete");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Set a cycle range before editing a section")
        );
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(12.0);
        invoke(&mut app, "arrange.section_delete");
        assert_eq!(app.status.get(), "SECTION DELETED");
        assert_eq!(
            clip_count(&app),
            1,
            "section delete removes the region starting inside the cycle"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(clip_count(&app), 2, "one undo restores the deleted section");
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(12.0);
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "d", combo));
        assert_eq!(app.status.get(), "SECTION DUPLICATED");
        assert_eq!(
            clip_count(&app),
            3,
            "duplicate cycle range copies the enclosed region after the range"
        );
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(
            clip_count(&app),
            2,
            "one undo removes the duplicated section"
        );
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(12.0);
        invoke(&mut app, "arrange.section_copy");
        assert_eq!(app.status.get(), "SECTION DUPLICATED");
        assert_eq!(clip_count(&app), 3);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn edit_invert_selection_inverts_clips_and_menu_exposes_invert() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-invert-clips-{}-{}.wav",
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
        let clips: Vec<(u32, i32)> = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .map(|candidate| {
                    candidate
                        .clips
                        .iter()
                        .map(|clip| (track, clip.id))
                        .collect()
                })
                .unwrap_or_default()
        });
        assert_eq!(clips.len(), 2);
        app.selected_clip.set(Some(clips[0]));
        app.selected_clips.set(Vec::new());
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Edit"
                && items
                    .iter()
                    .any(|item| item.action_id == "edit.invert_selection")),
            "Edit menu must carry edit.invert_selection"
        );
        let ctrl_shift = KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "1 CLIPS SELECTION INVERTED");
        assert_eq!(app.effective_selected_clips(), vec![clips[1]]);
        invoke(&mut app, "edit.invert_selection");
        assert_eq!(app.status.get(), "1 CLIPS SELECTION INVERTED");
        assert_eq!(app.effective_selected_clips(), vec![clips[0]]);
        app.selected_clip.set(None);
        app.selected_clips.set(Vec::new());
        assert!(press(&mut app, "i", ctrl_shift));
        assert_eq!(app.status.get(), "2 CLIPS SELECTION INVERTED");
        let mut selected = app.effective_selected_clips();
        selected.sort_unstable();
        let mut expected = clips.clone();
        expected.sort_unstable();
        assert_eq!(selected, expected);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ctrl_alt_shift_e_splits_clips_with_crossfade_in_one_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-crossfade-split-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track_a, path.to_str().expect("path"), 0.0));
        assert!(core.add_region_at_beat(track_b, path.to_str().expect("path"), 0.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip_for = |app: &HirariAmeApp, track: u32| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (track, clip.id, clip.start_beat, clip.length_beats))
            })
        };
        let clip_a = clip_for(&app, track_a).expect("track A must publish a clip");
        let clip_b = clip_for(&app, track_b).expect("track B must publish a clip");
        app.selected_clip.set(Some((clip_a.0, clip_a.1)));
        app.selected_clips.set(vec![(clip_b.0, clip_b.1)]);
        app.playhead_beats.set(f64::from(clip_a.2 + clip_a.3 * 0.5));
        let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
        assert!(
            table.iter().any(|(name, items)| name == "Arrange"
                && items
                    .iter()
                    .any(|item| item.action_id == "arrange.split_crossfade")),
            "Arrange menu must carry arrange.split_crossfade"
        );
        let clip_count = |app: &HirariAmeApp, track: u32| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .map(|candidate| candidate.clips.len())
                    .unwrap_or(0)
            })
        };
        assert_eq!(clip_count(&app, track_a), 1);
        assert_eq!(clip_count(&app, track_b), 1);
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "e", combo));
        assert!(
            app.status.get().starts_with("2 CLIPS SPLIT AT")
                && app.status.get().ends_with("WITH CROSSFADE"),
            "batch crossfade split status: {}",
            app.status.get()
        );
        assert_eq!(clip_count(&app, track_a), 2);
        assert_eq!(clip_count(&app, track_b), 2);
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(clip_count(&app, track_a), 1, "one undo restores track A");
        assert_eq!(clip_count(&app, track_b), 1, "one undo restores track B");
        app.selected_clip.set(None);
        app.selected_clips.set(Vec::new());
        assert!(press(&mut app, "e", combo));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn page_keys_adjust_selected_clip_warp_ratio_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-warp-{}-{}.wav",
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
        let clip_id = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| clip.id)
            })
            .expect("seeded region must publish a clip");
        app.selected_clip.set(Some((track, clip_id)));
        app.refresh_arrange_state(&core);
        let warp = |app: &HirariAmeApp| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| clip.warp_ratio)
                    .unwrap_or(0.0)
            })
        };
        assert!((warp(&app) - 1.0).abs() < 1.0e-6);
        let combo = KeyModifiers {
            control: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(PageUp)", combo));
        assert_eq!(app.status.get(), "CLIP WARP 1.05x");
        assert!((warp(&app) - 1.05).abs() < 1.0e-4);
        assert!(press(&mut app, "Named(PageDown)", combo));
        assert_eq!(app.status.get(), "CLIP WARP 1.00x");
        assert!((warp(&app) - 1.0).abs() < 1.0e-4);
        assert!(press(&mut app, "Named(PageDown)", combo));
        assert_eq!(app.status.get(), "CLIP WARP 0.95x");
        assert!(press(&mut app, "Named(Home)", combo));
        assert_eq!(app.status.get(), "CLIP WARP RESET");
        assert!((warp(&app) - 1.0).abs() < 1.0e-4);
        core.undo();
        app.refresh_arrange_state(&core);
        assert!((warp(&app) - 0.95).abs() < 1.0e-4);
        core.undo();
        app.refresh_arrange_state(&core);
        assert!((warp(&app) - 1.0).abs() < 1.0e-4);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn alt_shift_x_auto_crossfades_overlapping_selected_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-xfade-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 48_000);
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 0.0));
        assert!(core.add_region_at_beat(track, path.to_str().expect("path"), 1.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clips = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|candidate| candidate.id == track)
                .map(|candidate| {
                    let mut clips = candidate.clips.clone();
                    clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
                    clips
                        .into_iter()
                        .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        });
        assert!(clips.len() >= 2, "two seeded regions must publish clips");
        let (first_id, first_start, first_len) = clips[0];
        let (second_id, second_start, second_len) = clips[1];
        let overlap = (first_start + first_len) - second_start;
        assert!(overlap > 0.05);
        app.selected_clip.set(Some((track, first_id)));
        app.selected_clips.set(vec![(track, second_id)]);
        app.refresh_arrange_state(&core);
        let fades = |app: &HirariAmeApp, id: i32| {
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.iter().find(|clip| clip.id == id))
                    .map(|clip| (clip.fade_in, clip.fade_out))
                    .unwrap_or((0.0, 0.0))
            })
        };
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "X", alt_shift));
        assert_eq!(app.status.get(), "CLIP CROSSFADE SET · 1 OVERLAP");
        let expected_out = (overlap / first_len).clamp(0.0, 1.0);
        let expected_in = (overlap / second_len).clamp(0.0, 1.0);
        assert!((fades(&app, first_id).1 - expected_out).abs() < 0.01);
        assert!((fades(&app, second_id).0 - expected_in).abs() < 0.01);
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(fades(&app, first_id).1.abs() < 1.0e-4);
        assert!(fades(&app, second_id).0.abs() < 1.0e-4);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn fade_to_and_from_playhead_menu_actions_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-clip-fade-playhead-{}-{}.wav",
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
        let (clip_id, clip_start, clip_len) = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|candidate| candidate.id == track)
                    .and_then(|candidate| candidate.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("seeded region must publish a clip");
        app.selected_clip.set(Some((track, clip_id)));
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
            "arrange.fade_in_to_playhead",
            "arrange.fade_out_from_playhead",
        ] {
            assert!(
                table.iter().any(|(name, items)| name == "Arrange"
                    && items.iter().any(|item| item.action_id == id)),
                "Arrange menu must carry {id}"
            );
        }
        app.playhead_beats
            .set(f64::from(clip_start) + f64::from(clip_len) * 0.25);
        invoke(&mut app, "arrange.fade_in_to_playhead");
        assert_eq!(app.status.get(), "CLIP FADE IN 25% TO PLAYHEAD");
        assert!((fades(&app).0 - 0.25).abs() < 0.01);
        assert!(fades(&app).1.abs() < 1.0e-4);
        invoke(&mut app, "arrange.fade_out_from_playhead");
        assert_eq!(app.status.get(), "CLIP FADE OUT 75% FROM PLAYHEAD");
        assert!((fades(&app).1 - 0.75).abs() < 0.01);
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            fades(&app).1.abs() < 1.0e-4,
            "one undo restores the previous fade out"
        );
        assert!((fades(&app).0 - 0.25).abs() < 0.01);
        let alt_shift = KeyModifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        app.playhead_beats
            .set(f64::from(clip_start) + f64::from(clip_len) * 0.5);
        assert!(press(&mut app, "Named(PageUp)", alt_shift));
        assert_eq!(app.status.get(), "CLIP FADE IN 50% TO PLAYHEAD");
        assert!((fades(&app).0 - 0.5).abs() < 0.01);
        assert!(press(&mut app, "Named(PageDown)", alt_shift));
        assert_eq!(app.status.get(), "CLIP FADE OUT 50% FROM PLAYHEAD");
        assert!((fades(&app).1 - 0.5).abs() < 0.01);
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            fades(&app).1.abs() < 1.0e-4,
            "one undo restores the shortcut fade out"
        );
        assert!((fades(&app).0 - 0.5).abs() < 0.01);
        core.undo();
        app.refresh_arrange_state(&core);
        assert!(
            (fades(&app).0 - 0.25).abs() < 0.01,
            "a second undo restores the fade in"
        );
        app.playhead_beats
            .set(f64::from(clip_start) + f64::from(clip_len) + 5.0);
        invoke(&mut app, "arrange.fade_in_to_playhead");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Playhead is outside selected clips")
        );
        let _ = std::fs::remove_file(&path);
    }
