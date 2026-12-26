
    use super::*;

    fn press(app: &mut HirariAmeApp, key: &str, modifiers: KeyModifiers) -> bool {
        <HirariAmeApp as ame_ui::app::App>::on_shortcut(app, key, modifiers)
    }

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
    }

    fn menu_has(
        table: &[(String, Vec<ame_ui::view::ContextMenuItem>)],
        menu: &str,
        id: &str,
    ) -> bool {
        fn contains(items: &[ame_ui::view::ContextMenuItem], id: &str) -> bool {
            items
                .iter()
                .any(|item| item.action_id == id || contains(&item.submenu, id))
        }
        table
            .iter()
            .any(|(name, items)| name == menu && contains(items, id))
    }

    fn write_sine_wav(path: &std::path::Path, frequency: f64, frames: u32) {
        let sample_rate = 48_000.0_f64;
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
        for frame in 0..frames {
            let time = f64::from(frame) / sample_rate;
            let sample = (2.0 * std::f64::consts::PI * frequency * time).sin() * 0.6;
            wav.extend_from_slice(&((sample * 32_767.0) as i16).to_le_bytes());
        }
        std::fs::write(path, wav).expect("arrange test wav must be writable");
    }

    fn clip_start(app: &HirariAmeApp, track_id: u32, clip_id: i32) -> Option<f32> {
        app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
                .map(|clip| clip.start_beat)
        })
    }

    #[test]
    fn vertical_rail_toggles_from_keyboard_and_reaches_all_workspaces() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "b", alt_ctrl));
        assert!(app.vertical_rail.get());
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let mut placed = Vec::new();
        for id in [
            "workspace.arrange",
            "workspace.mixer",
            "workspace.midi",
            "workspace.audio",
            "workspace.plugins",
            "workspace.master",
            "workspace.project",
        ] {
            let button = harness
                .find_button_by_action(id)
                .unwrap_or_else(|| panic!("rail must carry {id}"));
            let bounds = harness.layout_metrics(button).unwrap().bounds;
            placed.push((id, f64::from(bounds[0]), f64::from(bounds[1])));
        }
        assert!(
            placed.iter().all(|(_, x, _)| (x - placed[0].1).abs() < 0.5),
            "rail buttons must share one column: {placed:?}"
        );
        assert!(
            placed.windows(2).all(|pair| pair[1].2 > pair[0].2),
            "rail buttons must stack downward: {placed:?}"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "the rail desk must fit the window: {:?}",
            harness.layout_overflows()
        );
        if let Ok(path) = std::env::var("HIRARI_RAIL_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
        for (id, screen) in [
            ("workspace.mixer", "MIXER"),
            ("workspace.midi", "MIDI"),
            ("workspace.audio", "AUDIO"),
            ("workspace.plugins", "PLUGINS"),
            ("workspace.master", "MASTER"),
            ("workspace.project", "PROJECT"),
            ("workspace.arrange", "ARRANGE"),
        ] {
            invoke(harness.app_mut(), id);
            harness.refresh().unwrap();
            assert_eq!(harness.app().workspace_screen.get(), screen, "{id}");
            let overflows = harness.layout_overflows();
            assert!(
                overflows.is_empty(),
                "the rail {screen} page must fit the window: {overflows:?}"
            );
            let a11y = harness.audit_accessibility();
            assert_eq!(
                a11y.unlabeled_interactive_count, 0,
                "the rail {screen} page must keep its controls labeled: {:?}",
                a11y.unlabeled_roles
            );
        }

        assert!(press(harness.app_mut(), "b", alt_ctrl));
        harness.refresh().unwrap();
        assert!(!harness.app().vertical_rail.get());
        let arrange = harness.find_button_by_action("workspace.arrange").unwrap();
        let mixer = harness.find_button_by_action("workspace.mixer").unwrap();
        let arrange_x = harness.layout_metrics(arrange).unwrap().bounds[0];
        let mixer_x = harness.layout_metrics(mixer).unwrap().bounds[0];
        assert!(
            mixer_x > arrange_x,
            "leaving the rail restores side-by-side tabs: {arrange_x} {mixer_x}"
        );
    }

    #[test]
    fn shortcut_help_opens_with_ctrl_slash_lists_bindings_and_closes() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "/", ctrl));
        assert!(app.show_shortcut_help.get());
        app.modal_fade.set(1.0);
        app.screen_fade_from.set("ARRANGE".to_owned());
        app.screen_fade.set(1.0);
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        harness.app_mut().modal_fade.set(1.0);
        let _ = harness.advance_time_by(std::time::Duration::from_millis(220));
        let _ = harness.refresh();
        assert!(
            harness.find_button_by_action("shortcuts.dismiss").is_some(),
            "the cheatsheet must paint a Dismiss button"
        );
        let texts = harness.texts();
        for expected in [
            "Keyboard Shortcuts",
            "Play / Stop",
            "Cycle start / end",
            "Toggle edit lock",
            "Toggle workspace panels",
            "Toggle vertical workspaces",
            "Command palette / shortcuts",
            "Duplicate selection",
            "Select previous / next track",
            "Track volume / pan ±0.05",
            "Arm / disarm selected track",
            "Duplicate selected track",
            "Undo history",
            "Previous / next marker",
            "Set cycle from selection",
            "Split clip / MIDI note at playhead",
            "Mute / unmute selected clip",
            "Hide track / show all hidden",
            "Nudge clip / gain ±0.05",
            "Trim clip edges to playhead",
            "Fade to / from playhead",
            "Rename marker / clip",
            "Go to position (bar.beat.tick)",
            "Note velocity ±1 / Shift ±10",
            "Nudge selected notes",
            "Follow / legato selected notes",
            "Cycle snap division",
            "Zoom clip / fit / cycle",
            "Marker add / cycle / delete",
            "Scale automation ×1.10/×0.90",
            "Quantize track / snap ends",
            "Auto-scroll / toggle grid",
            "Hum / swing / groove / render",
            "Clear automation lane",
            "Strip width / hidden tracks",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "the cheatsheet must list {expected}: {texts:?}"
            );
        }
        let overflows = harness.layout_overflows();
        assert!(
            overflows.is_empty(),
            "the cheatsheet must fit the window: {overflows:?}"
        );
        if let Ok(path) = std::env::var("HIRARI_SHORTCUTS_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
        invoke(harness.app_mut(), "shortcuts.dismiss");
        assert!(!harness.app().show_shortcut_help.get());
        assert!(press(harness.app_mut(), "/", ctrl));
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert!(
            !harness.app().show_shortcut_help.get(),
            "Escape closes the cheatsheet"
        );
    }

    #[test]
    fn arrange_keyboard_selects_tracks_and_nudges_clips() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        assert!(core.set_track_name(first, "ALPHA"));
        assert!(core.set_track_name(second, "BETA"));
        let path = std::env::temp_dir().join(format!(
            "hirari-arrange-key-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 4_800);
        assert!(core.add_region(first, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(first);

        assert!(press(&mut app, "Named(Down)", KeyModifiers::default()));
        assert_eq!(app.piano_track.get(), second, "Down selects the next track");
        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(
            app.piano_track.get(),
            first,
            "Up selects the previous track"
        );
        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(app.piano_track.get(), first, "Up clamps at the first track");
        app.workspace_screen.set("MIXER".to_owned());
        assert!(press(&mut app, "Named(Down)", KeyModifiers::default()));
        assert_eq!(
            app.piano_track.get(),
            second,
            "Down selects the next track on the Mixer page too"
        );
        assert!(press(&mut app, "Named(Up)", KeyModifiers::default()));
        assert_eq!(app.piano_track.get(), first);
        app.workspace_screen.set("ARRANGE".to_owned());

        let clip_id = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == first)
                    .and_then(|track| track.clips.first())
                    .map(|clip| clip.id)
            })
            .expect("seeded region publishes a clip");
        app.selected_clip.set(Some((first, clip_id)));
        let before = clip_start(&app, first, clip_id).expect("clip exists");
        let alt = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Named(Right)", alt));
        let after = clip_start(&app, first, clip_id).expect("clip exists");
        assert!(
            after > before,
            "Alt+Right nudges the clip right: {before} -> {after}"
        );
        assert!(core.undo_depth() > 0, "the nudge is one undo step");
        let ctrl = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(press(&mut app, "z", ctrl));
        assert!(
            app.status.get().starts_with("UNDO"),
            "Ctrl+Z reports the undo on the status line: {}",
            app.status.get()
        );
        let undone = clip_start(&app, first, clip_id).expect("clip exists after undo");
        assert!(
            (undone - before).abs() < 0.001,
            "undo restores the clip start: {undone} vs {before}"
        );
        assert!(press(&mut app, "Named(Left)", alt));
        let left = clip_start(&app, first, clip_id).expect("clip exists");
        assert!(
            left < before,
            "Alt+Left nudges the clip left: {before} -> {left}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn edit_and_track_menu_actions_match_the_keyboard_paths() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let snapshot = app.menu_snapshot();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        let has = |section: &str, id: &str| menu_has(&table, section, id);
        for id in [
            "edit.select_all",
            "edit.duplicate",
            "edit.delete",
            "edit.cut",
            "edit.copy",
            "edit.paste",
            "edit.undo_history",
        ] {
            assert!(has("Edit", id), "Edit menu must carry {id}");
        }
        assert!(has("Track", "track.rename_selected"));
        assert!(has("Track", "track.duplicate_selected"));
        assert!(has("Track", "track.show_all_hidden"));
        assert!(has("Track", "track.mute_selected"));
        assert!(has("Track", "track.solo_selected"));
        assert!(has("Track", "track.arm_selected"));
        assert!(has("Track", "track.phase_selected"));
        assert!(has("Track", "track.hide_selected"));
        for id in [
            "mix.center_selected",
            "mix.reset_volume_selected",
            "mix.reset_pan_selected",
            "mix.show_hidden",
            "mix.strip_width_minus",
            "mix.strip_width_plus",
        ] {
            assert!(has("Mix", id), "Mix menu must carry {id}");
        }
        assert!(has("Track", "track.strip_copy_selected"));
        assert!(has("Track", "track.strip_paste_selected"));
        assert!(has("Track", "track.strip_paste_all_selected"));
        assert!(has("Track", "track.delete_selected"));
        let color_submenu = table
            .iter()
            .find(|(name, _)| name == "Track")
            .and_then(|(_, items)| items.iter().find(|item| item.label == "Track Color"))
            .map(|item| item.submenu.len())
            .unwrap_or(0);
        assert!(
            color_submenu == crate::ui_shared::arrange_model::TRACK_COLOR_PALETTE.len(),
            "Track Color submenu must carry every palette color: {color_submenu}"
        );
        assert!(has("View", "workspace.master"));
        assert!(has("View", "workspace.project"));
        for id in [
            "arrange.zoom_in",
            "arrange.zoom_out",
            "arrange.fit",
            "arrange.zoom_selection",
            "arrange.prev_marker",
            "arrange.next_marker",
            "arrange.cycle_from_selection",
        ] {
            assert!(has("Arrange", id), "Arrange menu must carry {id}");
        }

        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-edit-menu-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 220.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(track);

        invoke(&mut app, "edit.select_all");
        assert_eq!(
            app.selected_clips.get().len(),
            1,
            "Select All grabs the clip"
        );
        assert_eq!(app.status.get(), "1 CLIPS SELECTED");
        let clip_id = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.id)
            })
            .expect("seeded region publishes a clip");
        app.selected_clip.set(Some((track, clip_id)));
        invoke(&mut app, "edit.copy");
        assert_eq!(app.status.get(), "CLIP COPIED");
        assert!(app.arrange_clip_clipboard.get().is_some());
        invoke(&mut app, "edit.duplicate");
        let after_duplicate = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(after_duplicate, 2, "Duplicate adds a second clip");
        assert!(
            app.selected_clip.get().is_some(),
            "duplicate selects its copy"
        );
        invoke(&mut app, "edit.delete");
        let after_delete = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(
            after_delete, 0,
            "Delete removes the whole effective selection (Select All plus the duplicate)"
        );
        assert!(
            app.effective_selected_clips().is_empty(),
            "Delete clears the selection"
        );

        invoke(&mut app, "track.mute_selected");
        let muted = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.muted));
        assert_eq!(muted, Some(true), "Track menu mutes the selected track");
        invoke(&mut app, "track.mute_selected");
        let muted = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.muted));
        assert_eq!(muted, Some(false));
        invoke(&mut app, "track.solo_selected");
        let solo = app
            .tracks
            .with(|tracks| tracks.iter().find(|t| t.id == track).map(|t| t.solo));
        assert_eq!(solo, Some(true), "Track menu solos the selected track");
        invoke(&mut app, "track.solo_selected");
        invoke(&mut app, "track.arm_selected");
        let armed = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.record_armed)
        });
        assert_eq!(armed, Some(true), "Track menu arms the selected track");
        invoke(&mut app, "track.phase_selected");
        let phase = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.phase_inverted)
        });
        assert_eq!(phase, Some(true), "Track menu inverts the selected phase");
        assert!(press(&mut app, "a", KeyModifiers::default()));
        let armed = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map(|t| t.record_armed)
        });
        assert_eq!(armed, Some(false), "A key toggles record arm");
        invoke(&mut app, "track.strip_copy_selected");
        assert!(
            app.strip_settings_clipboard.get().is_some(),
            "Track menu copies the selected track strip settings"
        );
        invoke(&mut app, "track.hide_selected");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.hidden)),
            "Track menu hides the selected track"
        );
        invoke(&mut app, "track.show_all_hidden");
        assert!(
            app.tracks.with(|tracks| tracks.iter().all(|t| !t.hidden)),
            "Show All Hidden Tracks restores every hidden track"
        );
        assert!(press(&mut app, "h", KeyModifiers::default()));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| t.hidden)),
            "H hides the selected track"
        );
        assert!(press(&mut app, "h", KeyModifiers::default()));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .is_some_and(|t| !t.hidden)),
            "H shows the selected track again"
        );
        assert!(press(
            &mut app,
            "H",
            KeyModifiers {
                shift: true,
                ..Default::default()
            }
        ));
        let first_color = {
            assert!(press(
                &mut app,
                "c",
                KeyModifiers {
                    shift: true,
                    ..Default::default()
                }
            ));
            app.tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.visual_color)
            })
        };
        assert!(first_color.is_some(), "Shift+C applies a track color");
        assert!(press(
            &mut app,
            "c",
            KeyModifiers {
                shift: true,
                ..Default::default()
            }
        ));
        let second_color = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.visual_color)
        });
        assert!(
            second_color.is_some() && second_color != first_color,
            "Shift+C cycles to the next palette color: {first_color:?} -> {second_color:?}"
        );
        invoke(&mut app, "track.delete_selected");
        assert!(
            app.tracks
                .with(|tracks| tracks.iter().all(|t| t.id != track)),
            "Track menu deletes the selected track"
        );
        assert_eq!(app.piano_track.get(), 0, "deleting clears the selection");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arrange_zoom_frames_the_selected_clip_and_fit_restores_the_desk() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-zoom-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 96_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 8.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.timeline_end_beats.set(32.0);
        let clip = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat, clip.length_beats))
            })
            .expect("seeded region publishes a clip");
        app.selected_clip.set(Some((track, clip.0)));
        assert!(press(&mut app, "z", KeyModifiers::default()));
        let zoom = app.arrange_zoom.get();
        let scroll = app.arrange_scroll_beats.get();
        assert!(zoom > 1.0, "Z zooms past the fit view: {zoom}");
        let visible = 32.0 / f64::from(zoom);
        let start = f64::from(clip.1);
        let end = start + f64::from(clip.2);
        assert!(
            f64::from(scroll) <= start + 0.001 && f64::from(scroll) + visible >= end - 0.001,
            "the zoomed viewport must show the clip: scroll {scroll} visible {visible} clip {start}..{end}"
        );
        let shift = KeyModifiers {
            shift: true,
            ..Default::default()
        };
        assert!(press(&mut app, "Z", shift));
        assert_eq!(app.arrange_zoom.get(), 1.0, "Shift+Z fits the timeline");
        assert_eq!(app.arrange_scroll_beats.get(), 0.0);
        app.selected_clip.set(None);
        app.transport_feedback.set(None);
        assert!(press(&mut app, "z", KeyModifiers::default()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn track_rename_overlay_commits_and_cancels() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "ALPHA"));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.piano_track.set(track);
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "r", alt_ctrl));
        assert_eq!(app.track_rename_target.get(), track);
        app.modal_fade.set(1.0);
        app.screen_fade_from.set("ARRANGE".to_owned());
        app.screen_fade.set(1.0);
        assert_eq!(app.track_rename_text.get(), "ALPHA");
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        harness.app_mut().modal_fade.set(1.0);
        let _ = harness.advance_time_by(std::time::Duration::from_millis(220));
        let _ = harness.refresh();
        assert!(
            harness
                .find_button_by_action("track.rename.apply")
                .is_some(),
            "rename overlay must paint its Apply button"
        );
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text == "Rename Track"),
            "rename overlay must paint its title: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "Current name: ALPHA"),
            "rename overlay must show the current name: {texts:?}"
        );
        assert!(
            harness.layout_overflows().is_empty(),
            "rename overlay must fit: {:?}",
            harness.layout_overflows()
        );
        if let Ok(path) = std::env::var("HIRARI_RENAME_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
        harness.app_mut().track_rename_text.set("  ".to_owned());
        invoke(harness.app_mut(), "track.rename.apply");
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Track name cannot be empty")
        );
        assert_eq!(harness.app().track_rename_target.get(), track);
        harness.app_mut().track_rename_text.set("PADS".to_owned());
        invoke(harness.app_mut(), "track.rename.apply");
        assert_eq!(harness.app().track_rename_target.get(), 0);
        let renamed = harness.app().tracks.with(|tracks| {
            tracks
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.name.clone())
        });
        assert_eq!(renamed.as_deref(), Some("PADS"));
        assert!(
            harness.app().status.get().contains("TRACK RENAMED"),
            "rename must report success: {}",
            harness.app().status.get()
        );

        // Menu-selected rename opens the overlay, Esc cancels it.
        harness.app_mut().piano_track.set(track);
        invoke(harness.app_mut(), "track.rename_selected");
        assert_eq!(harness.app().track_rename_target.get(), track);
        assert_eq!(harness.app().track_rename_text.get(), "PADS");
        assert!(press(
            harness.app_mut(),
            "Named(Escape)",
            KeyModifiers::default()
        ));
        assert_eq!(harness.app().track_rename_target.get(), 0);
    }
