

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(harness: &mut ame_ui::testing::UiTestHarness<HirariAmeApp>) -> bool {
        harness
            .press_key("Named(Enter)", ame_ui::event::KeyModifiers::default())
            .unwrap_or(false)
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
        std::fs::write(path, wav).expect("palette test wav must be writable");
    }

    fn palette_app() -> HirariAmeApp {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        app
    }

    #[test]
    fn spotlight_ranking_prefers_exact_then_prefix_then_subsequence() {
        assert!(spotlight_match_score("mix", "Mix") > spotlight_match_score("mix", "Show Mixer"));
        assert!(
            spotlight_match_score("drums", "DRUMS") > spotlight_match_score("drums", "Drums Sub")
        );
        assert!(spotlight_match_score("drums", "Drums Sub") >= 600);
        assert!(spotlight_match_score("tl", "TOGGLE LOOP") > 0);
        assert!(spotlight_match_score("tl", "TOGGLE LOOP") < 500);
        assert_eq!(spotlight_match_score("", "anything"), 0);
        assert_eq!(spotlight_match_score("zzz", "TOGGLE LOOP"), 0);
    }

    #[test]
    fn spotlight_enter_match_prefers_specials_then_enabled_menu_entries() {
        let menu_entries: Vec<(String, String, bool, bool)> = vec![
            (
                "About Hirari".to_owned(),
                "help.about".to_owned(),
                false,
                false,
            ),
            (
                "Open Project".to_owned(),
                "project.open".to_owned(),
                true,
                false,
            ),
            (
                "Save Everything".to_owned(),
                "project.save".to_owned(),
                false,
                false,
            ),
        ];
        assert!(matches!(
            spotlight_enter_match("toggle loop", &menu_entries),
            Some(SpotlightEnterMatch::Special(SpotlightCommand::ToggleLoop))
        ));
        assert!(matches!(
            spotlight_enter_match("", &menu_entries),
            Some(SpotlightEnterMatch::Special(SpotlightCommand::TogglePlay))
        ));
        assert!(matches!(
            spotlight_enter_match("about hirari", &menu_entries),
            Some(SpotlightEnterMatch::MenuAction(action_id)) if action_id == "help.about"
        ));
        assert!(spotlight_enter_match("open project", &menu_entries).is_none());
        assert!(spotlight_enter_match("save everything", &menu_entries).is_none());
        assert!(spotlight_enter_match("zzz-no-such-command", &menu_entries).is_none());
    }

    #[test]
    fn palette_arrow_keys_move_the_highlighted_command_and_enter_runs_it() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        core.set_loop(false);
        app.loop_enabled.set(false);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        assert!(harness.type_text("toggle").unwrap());
        // Toggle Play is first; one Down moves to Toggle Loop.
        assert!(harness
            .press_key("Named(ArrowDown)", ame_ui::event::KeyModifiers::default())
            .unwrap());
        assert!(enter(&mut harness));
        assert!(
            core.is_loop_enabled(),
            "Enter must run the highlighted TOGGLE LOOP"
        );
        assert!(
            !harness.app().show_spotlight.get(),
            "Enter closes the palette"
        );
    }

    #[test]
    fn palette_enter_runs_menu_only_match_and_closes() {
        let mut harness = ame_ui::testing::UiTestHarness::new(
            palette_app(),
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        assert!(harness.type_text("about hirari").unwrap());
        assert!(enter(&mut harness));
        assert!(harness.app().about_open.get());
        assert!(!harness.app().show_spotlight.get());
        assert_eq!(harness.app().transport_feedback.get(), None);
    }

    #[test]
    fn palette_enter_no_match_stays_open() {
        let context = ame_ui::app::StateContext::default();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            palette_app(),
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        let _ = context;
        assert!(harness.type_text("zzz-no-such-command").unwrap());
        let _ = harness.press_key("Named(Enter)", ame_ui::event::KeyModifiers::default());
        assert!(
            harness.app().show_spotlight.get(),
            "no-match Enter keeps the palette open"
        );
    }

    #[test]
    fn palette_export_midi_launches_once_and_defers_while_save_dialog_open() {
        let context = ame_ui::app::StateContext::default();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            palette_app(),
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        ame_ui::platform::test_hooks::set_next_save_dialog(std::env::temp_dir().join(format!(
            "hirari-spotlight-midi-{}-{}.mid",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        )));
        assert!(harness.type_text("export midi").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().pending_midi.borrow().len(), 1);
        assert!(dialog_slot_pending(&harness.app().pending_midi));

        let _ = context;
        harness.refresh().unwrap();
        harness.app().save_dialog_open.set(true);
        harness.app().show_spotlight.set(true);
        harness.app().transport_feedback.set(None);
        harness.refresh().unwrap();
        assert!(harness.type_text("export midi").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().pending_midi.borrow().len(), 1);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("EXPORT MIDI: ANOTHER FILE DIALOG IS OPEN")
        );
    }

    #[test]
    fn palette_remembers_recent_and_empty_enter_repeats_it() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        core.set_loop(false);
        app.loop_enabled.set(false);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        assert!(harness.type_text("toggle loop").unwrap());
        assert!(enter(&mut harness));
        assert!(core.is_loop_enabled());
        assert!(!harness.app().show_spotlight.get());
        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        assert!(enter(&mut harness));
        assert!(
            !core.is_loop_enabled(),
            "empty Enter must repeat the recent loop toggle"
        );
        assert_eq!(harness.app().loop_enabled.get(), core.is_loop_enabled());
    }

    #[test]
    fn palette_hints_carry_shortcuts_and_search_keywords() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let entries = app.spotlight_command_entries();
        let hint = |id: &str| {
            entries
                .iter()
                .find(|entry| entry.id == id)
                .and_then(|entry| entry.hint.clone())
                .unwrap_or_default()
        };
        assert!(
            hint("menu:help.shortcuts").contains("Ctrl+/"),
            "shortcut cheatsheet command must show Ctrl+/"
        );
        assert!(
            hint("menu:help.shortcuts").contains("cheatsheet"),
            "cheatsheet keyword must ride the hint"
        );
        assert!(
            hint("menu:view.vertical_rail").contains("Ctrl+Alt+B"),
            "vertical rail command must show its shortcut"
        );
        assert!(
            hint("menu:view.vertical_rail").contains("sidebar"),
            "sidebar keyword must ride the hint"
        );
        assert!(
            hint("menu:focus.toggle").contains("Ctrl+Alt+F"),
            "Focus Mode must show its shortcut"
        );
        assert!(
            hint("menu:focus.toggle").contains("zen"),
            "zen keyword must reach Focus Mode"
        );
        assert!(
            hint("special:9").contains("bounce"),
            "bounce keyword must reach Export Mixdown"
        );
        assert!(
            hint("special:9").contains("mixdown"),
            "render special must carry mixdown keywords"
        );
        assert!(
            hint("tool:step seq").contains("drum"),
            "tool hints must describe what the tool does"
        );
        assert!(
            hint("tool:moufu hub").contains("remote"),
            "Moufu Hub hint must keep its remote keyword"
        );
        assert!(entries
            .iter()
            .any(|entry| entry.id == "menu:help.shortcuts"));
        assert!(entries
            .iter()
            .any(|entry| entry.id == "menu:view.vertical_rail"));
        assert!(hint("menu:edit.select_all").contains("Ctrl+A"));
        assert!(hint("menu:edit.duplicate").contains("Ctrl+D"));
        assert!(hint("menu:edit.delete").contains("Del"));
        assert!(hint("menu:track.mute_selected").contains("M"));
        assert!(hint("menu:workspace.master").contains("Ctrl+Alt+6"));
        assert!(hint("menu:workspace.project").contains("Ctrl+Alt+7"));
        assert!(hint("menu:arrange.zoom_selection").contains("Z"));
        assert!(hint("menu:arrange.fit").contains("Shift+Z"));
        assert!(hint("menu:track.delete_selected").contains("remove"));
        assert!(hint("menu:track.rename_selected").contains("Ctrl+Alt+R"));
        assert!(hint("menu:track.hide_selected").contains("hide"));
        assert!(hint("menu:track.hide_selected").contains("H"));
        assert!(hint("menu:track.strip_copy_selected").contains("strip"));
        assert!(hint("menu:track.strip_paste_selected").contains("paste"));
        assert!(hint("menu:track.arm_selected").contains("A"));
        assert!(hint("menu:track.phase_selected").contains("phase"));
        assert!(hint("menu:mix.show_hidden").contains("hidden"));
        assert!(hint("menu:track.duplicate_selected").contains("Ctrl+Alt+D"));
        assert!(hint("menu:edit.undo_history").contains("Ctrl+Alt+H"));
        assert!(hint("menu:mix.reset_volume_selected").contains("unity"));
        assert!(hint("menu:arrange.add_marker").contains("Shift+M"));
        assert!(hint("menu:arrange.prev_marker").contains("Ctrl+Left"));
        assert!(hint("menu:arrange.cycle_from_selection").contains("Shift+L"));
        assert!(hint("menu:arrange.split_at_playhead").contains("Ctrl+E"));
        assert!(hint("menu:arrange.mute_selected_clip").contains("Ctrl+Shift+M"));
        assert!(hint("menu:arrange.clip_gain_up").contains("Alt+Up"));
        assert!(hint("menu:arrange.reverse_selected_clip").contains("reverse"));
        assert!(hint("menu:arrange.lock_selected_clip").contains("lock"));
        assert!(hint("menu:arrange.zoom_cycle").contains("Ctrl+Alt+Z"));
        assert!(hint("special:5").contains("Shift+S"));
        let delete = entries
            .iter()
            .find(|entry| entry.id == "menu:edit.delete")
            .expect("Delete menu entry");
        assert_eq!(
            delete.label, "Delete",
            "shortcut suffix stays out of the label"
        );
        assert!(
            delete
                .hint
                .as_deref()
                .is_some_and(|hint| hint.contains("Del") && hint.contains("remove")),
            "Delete hint must combine shortcut and keyword exactly once: {:?}",
            delete.hint
        );
    }

    #[test]
    fn palette_carries_every_menu_command_as_an_entry() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        let entries = app.spotlight_command_entries();
        for id in [
            "menu:project.import_midi",
            "menu:project.import_musicxml",
            "menu:help.about",
            "menu:project.save_as",
            "special:9",
            "screen:MIXER",
            "tool:smpl",
        ] {
            assert!(
                entries.iter().any(|entry| entry.id == id),
                "palette must carry {id}"
            );
        }
    }

    #[test]
    fn omnibox_jumps_to_track_clip_marker_tool_and_screen() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Drums"));
        let path = std::env::temp_dir().join(format!(
            "hirari-nav-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        assert!(core.upsert_marker(1, "Chorus", 8.0, "#646496"));
        app.refresh_arrange_state(&core);
        app.markers.set(parse_markers(&core.markers_json()));
        let (clip_id, clip_name, clip_start) = app
            .tracks
            .with(|tracks| {
                tracks.iter().find(|t| t.id == track).and_then(|t| {
                    t.clips
                        .first()
                        .map(|clip| (clip.id, clip.name.clone(), clip.start_beat))
                })
            })
            .expect("new region must publish a clip");
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1400,
            },
        )
        .unwrap();

        assert!(harness.type_text("drums").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().piano_track.get(), track);
        assert_eq!(harness.app().workspace_screen.get(), "ARRANGE");

        harness.refresh().unwrap();
        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        assert!(harness.type_text("chorus").unwrap());
        assert!(enter(&mut harness));
        assert!((harness.app().playhead_beats.get() - 8.0).abs() < 0.001);
        assert_eq!(harness.app().workspace_screen.get(), "ARRANGE");

        harness.refresh().unwrap();
        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        assert!(harness.type_text("sampler").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().workspace_screen.get(), "MIDI");
        assert!(harness.app().show_sampler.get());

        harness.refresh().unwrap();
        harness.app().show_spotlight.set(true);
        harness.refresh().unwrap();
        assert!(harness.type_text("mix").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().workspace_screen.get(), "MIXER");

        if !clip_name.trim().is_empty() {
            harness.refresh().unwrap();
            harness.app().show_spotlight.set(true);
            harness.refresh().unwrap();
            assert!(harness.type_text(&clip_name).unwrap());
            assert!(enter(&mut harness));
            assert_eq!(harness.app().selected_clip.get(), Some((track, clip_id)));
            assert!((harness.app().playhead_beats.get() - f64::from(clip_start)).abs() < 0.001);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn omnibox_tool_switch_opens_only_the_chosen_context_panel() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.show_chords.set(true);
        app.show_step_seq.set(true);
        app.open_spotlight_tool(SpotlightTool::Sampler);
        assert!(app.show_sampler.get());
        assert!(!app.show_chords.get(), "the previous tool panel must close");
        assert!(
            !app.show_step_seq.get(),
            "the previous tool panel must close"
        );
        assert_eq!(app.workspace_screen.get(), "MIDI");
        assert_eq!(app.status.get(), "SMPL PANEL OPEN");
    }

    #[test]
    fn palette_reaches_midi_selection_transform_entries() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        for (pitch, beat) in [(60u8, 0.0f64), (62, 1.0), (64, 2.0)] {
            let start = core.beats_to_samples(beat);
            let end = core.beats_to_samples(beat + 0.25);
            core.set_midi_note(track, pitch, 100, start, end - start);
        }
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        app.selected_note.set(Some(0));
        app.selected_notes.set(vec![1, 2]);
        app.show_spectrum.set(false);
        app.show_spotlight.set(true);
        app.spotlight_query.set(String::new());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        assert!(harness.type_text("retrograde").unwrap());
        assert!(enter(&mut harness));
        assert_eq!(harness.app().status.get(), "RETROGRADE APPLIED");
    }

    #[test]
    fn previews_spotlight_palette() {
        let Ok(output) = std::env::var("HIRARI_SPOTLIGHT_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.spotlight_query.set(String::new());
        app.spotlight_recent.set(vec![
            "special:1".to_owned(),
            "menu:project.import_midi".to_owned(),
        ]);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }
}
