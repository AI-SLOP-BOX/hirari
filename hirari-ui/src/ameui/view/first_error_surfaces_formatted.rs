

#[cfg(test)]
mod canvas_draw_error_tests {
    use super::{canvas_draw_error_status, clear_canvas_draw_error};
    use std::collections::HashMap;

    fn last_by_canvas(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(canvas_id, message)| (canvas_id.to_string(), message.to_string()))
            .collect()
    }

    #[test]
    fn first_error_surfaces_formatted() {
        let mut last = HashMap::new();
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "boom").as_deref(),
            Some("Canvas waveform error: boom")
        );
        assert_eq!(
            last.get("waveform").map(String::as_str),
            Some("Canvas waveform error: boom")
        );
    }

    #[test]
    fn repeat_of_same_error_is_deduped() {
        let mut last = last_by_canvas(&[("waveform", "Canvas waveform error: boom")]);
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "boom"),
            None
        );
    }

    #[test]
    fn distinct_error_or_canvas_surfaces_again() {
        let mut last = last_by_canvas(&[("waveform", "Canvas waveform error: boom")]);
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "bang").as_deref(),
            Some("Canvas waveform error: bang")
        );

        let mut last = last_by_canvas(&[("waveform", "Canvas waveform error: boom")]);
        assert_eq!(
            canvas_draw_error_status(&mut last, "spectrum", "boom").as_deref(),
            Some("Canvas spectrum error: boom")
        );
        // The spectrum surfacing is recorded under its own canvas and
        // leaves the waveform entry intact (still deduped).
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "boom"),
            None
        );
    }

    #[test]
    fn cleared_last_error_surfaces_again() {
        // A successful upload clears that canvas's stored error: the
        // same failure after recovery is a new surfacing.
        let mut last = last_by_canvas(&[("waveform", "Canvas waveform error: boom")]);
        clear_canvas_draw_error(&mut last, "waveform");
        assert_eq!(
            canvas_draw_error_status(&mut last, "waveform", "boom").as_deref(),
            Some("Canvas waveform error: boom")
        );
    }

    #[test]
    fn success_on_one_canvas_does_not_clear_another_canvas_dedupe() {
        // Round-11 B1 sequence: fail(video) → fail(spectrum) →
        // success(spectrum) → fail(video). The spectrum success must
        // clear ONLY the spectrum entry, so the repeated video
        // failure stays deduped instead of re-surfacing every cycle.
        let mut last = HashMap::new();
        assert_eq!(
            canvas_draw_error_status(&mut last, "video", "boom").as_deref(),
            Some("Canvas video error: boom")
        );
        assert_eq!(
            canvas_draw_error_status(&mut last, "spectrum", "bang").as_deref(),
            Some("Canvas spectrum error: bang")
        );
        clear_canvas_draw_error(&mut last, "spectrum");
        assert_eq!(canvas_draw_error_status(&mut last, "video", "boom"), None);
        // The spectrum recurrence after its own success does surface.
        assert_eq!(
            canvas_draw_error_status(&mut last, "spectrum", "bang").as_deref(),
            Some("Canvas spectrum error: bang")
        );
        assert_eq!(
            last.get("video").map(String::as_str),
            Some("Canvas video error: boom")
        );
    }

    #[test]
    fn success_on_same_canvas_rearms_its_error() {
        // Round-11 B1 sequence: success(video) → fail(video) MUST
        // surface, and the same failure dedupes again afterwards.
        let mut last = HashMap::new();
        assert!(canvas_draw_error_status(&mut last, "video", "boom").is_some());
        clear_canvas_draw_error(&mut last, "video");
        assert_eq!(
            canvas_draw_error_status(&mut last, "video", "boom").as_deref(),
            Some("Canvas video error: boom")
        );
        assert_eq!(canvas_draw_error_status(&mut last, "video", "boom"), None);
    }
}

#[cfg(test)]
mod keyboard_shortcut_tests {
    include!("menu_has.rs");
    include!("ctrl_alt_shift_h_and_w_humanize_and_swing_the_piano_track.rs");
    include!("ctrl_alt_shift_j_humanizes_only_selected_notes.rs");
    include!("mixer_monitor_shortcut_cycles_selected_track_mode.rs");
    include!("project_time_signature_shortcuts_edit_meter.rs");
    include!("alt_arrows_refuse_locked_and_without_selection.rs");
}

#[cfg(test)]
mod menu_table_tests {
    include!("with_temp_config_dir.rs");
    include!("menu_only_actions_dispatch_through_on_event.rs");
    include!("about_modal_run.rs");
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn previews_genesis_start_page() {
        let Ok(output) = std::env::var("HIRARI_GENESIS_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(true);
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

#[cfg(test)]
mod migration_ui_tests {
    use super::*;

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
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
    fn reaper_import_dialog_reports_and_overlay_opens_arrangement() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        ame_ui::platform::test_hooks::set_next_file_dialog(
            std::env::temp_dir().join("hirari-migration-arm.rpp"),
        );
        invoke(&mut app, "project.import_reaper");
        assert_eq!(
            app.pending_daw_import.borrow().len(),
            1,
            "the migration pick must occupy the pending slot"
        );
        app.save_dialog_open.set(true);
        invoke(&mut app, "project.import_reaper");
        assert_eq!(
            app.pending_daw_import.borrow().len(),
            1,
            "a second pick while a dialog is open must not stack"
        );
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("IMPORT REAPER: ANOTHER FILE DIALOG IS OPEN")
        );
        app.pending_daw_import.borrow_mut().clear();
        app.save_dialog_open.set(false);

        app.migration_report.set(
            serde_json::json!({
                "ok": true,
                "source": "REAPER .RPP",
                "file": "session.RPP",
                "tracks": 2,
                "regions": 1,
                "markers": 1,
                "skipped_items": 1,
                "missing_files": ["missing.wav"],
                "tempo_imported": true,
            })
            .to_string(),
        );
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1440,
                height: 900,
            },
        )
        .unwrap();
        let dismiss = harness
            .find_button_by_action("migration.dismiss")
            .expect("migration report Dismiss must paint");
        assert!(harness.click_button(dismiss).unwrap());
        assert!(harness.app().migration_report.get().is_empty());

        harness.app().migration_report.set(
            serde_json::json!({
                "ok": true,
                "source": "REAPER .RPP",
                "file": "session.RPP",
                "tracks": 2,
                "regions": 1,
                "markers": 1,
                "missing_files": [],
                "tempo_imported": false,
            })
            .to_string(),
        );
        harness.refresh().unwrap();
        let open = harness
            .find_button_by_action("migration.open_arrange")
            .expect("migration report Open Arrangement must paint");
        assert!(harness.click_button(open).unwrap());
        assert_eq!(harness.app().workspace_screen.get(), "ARRANGE");
        assert!(harness.app().migration_report.get().is_empty());
    }

    #[test]
    fn ableton_import_dialog_arms_slot_and_guards_double_open() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        ame_ui::platform::test_hooks::set_next_file_dialog(
            std::env::temp_dir().join("hirari-ableton-arm.als"),
        );
        invoke(&mut app, "project.import_als");
        assert_eq!(
            app.pending_ableton_import.borrow().len(),
            1,
            "the Ableton pick must occupy its pending slot"
        );
        app.save_dialog_open.set(true);
        invoke(&mut app, "project.import_als");
        assert_eq!(
            app.pending_ableton_import.borrow().len(),
            1,
            "a second pick while a dialog is open must not stack"
        );
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("IMPORT ABLETON: ANOTHER FILE DIALOG IS OPEN")
        );
    }

    #[test]
    fn midi_panic_action_reports_all_notes_off() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        invoke(&mut app, "transport.midi_panic");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("MIDI PANIC · ALL NOTES OFF")
        );
    }
}

#[cfg(test)]
mod screen_preview_tests {
    use super::*;

    fn preview_wav(path: &std::path::Path, frequency: f64, frames: u32) {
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
            let sample = (2.0 * std::f64::consts::PI * frequency * time).sin() * 0.5;
            wav.extend_from_slice(&((sample * 32_767.0) as i16).to_le_bytes());
        }
        std::fs::write(path, wav).expect("preview wav must write");
    }

    #[test]
    fn previews_workspace_screens() {
        let Ok(dir) = std::env::var("HIRARI_SCREEN_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("preview dir must create");
        let base =
            std::env::temp_dir().join(format!("hirari-screen-preview-{}", std::process::id()));
        std::fs::create_dir_all(&base).expect("preview temp dir must create");
        for (screen, name) in [
            ("ARRANGE", "arrange"),
            ("MIDI", "midi"),
            ("MIXER", "mixer"),
            ("AUDIO", "audio"),
            ("MASTER", "master"),
            ("PROJECT", "project"),
            ("PLUGINS", "plugins"),
        ] {
            let context = ame_ui::app::StateContext::default();
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            assert!(core.apply_audio_config(48_000, 512));
            let drums = core.add_audio_track();
            let synth = core.add_midi_track();
            let _ = core.set_track_name(drums, "DRUMS");
            let _ = core.set_track_name(synth, "SYNTH");
            let wav = base.join(format!("{name}-kick.wav"));
            preview_wav(&wav, 220.0, 24_000);
            let _ = core.add_region_at_beat(drums, wav.to_str().expect("path"), 4.0);
            let _ = core.upsert_marker(1, "Chorus", 8.0, "#646496");
            app.refresh_arrange_state(&core);
            app.markers.set(parse_markers(&core.markers_json()));
            app.show_genesis.set(false);
            app.workspace_screen.set(screen.to_owned());
            // Previews capture a settled screen, not a mid-fade frame.
            app.screen_fade_from.set(screen.to_owned());
            app.screen_fade.set(1.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            harness
                .render_frame_png(&dir.join(format!("{name}.png")))
                .unwrap();
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn audits_workspace_screens() {
        if std::env::var("HIRARI_SCREEN_AUDIT").is_err() {
            return;
        }
        let context = ame_ui::app::StateContext::default();
        for screen in [
            "ARRANGE", "MIDI", "MIXER", "AUDIO", "MASTER", "PROJECT", "PLUGINS",
        ] {
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let _ = core.apply_audio_config(48_000, 512);
            let drums = core.add_audio_track();
            let synth = core.add_midi_track();
            let _ = core.set_track_name(drums, "DRUMS");
            let _ = core.set_track_name(synth, "SYNTH");
            app.refresh_arrange_state(&core);
            app.show_genesis.set(false);
            app.workspace_screen.set(screen.to_owned());
            app.screen_fade_from.set(screen.to_owned());
            app.screen_fade.set(1.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            let overflows = harness.layout_overflows();
            let clips = harness.paint_clips().unwrap_or_default();
            let a11y = harness.audit_accessibility();
            eprintln!(
                "SCREEN {screen}: overflows={} clips={} a11y_unlabeled={}/{}",
                overflows.len(),
                clips.len(),
                a11y.unlabeled_interactive_count,
                a11y.interactive_nodes
            );
            let find_desc = |id: ame_ui::view::ViewId| -> String {
                let mut stack = vec![&harness.tree().root];
                while let Some(node) = stack.pop() {
                    if node.id == id {
                        return format!("{:?}", node.kind).chars().take(140).collect();
                    }
                    stack.extend(&node.children);
                }
                String::new()
            };
            for (i, o) in overflows.iter().take(12).enumerate() {
                let pb = harness.layout_metrics(o.parent).map(|m| m.bounds);
                let nb = harness.layout_metrics(o.node).map(|m| m.bounds);
                eprintln!(
                    "  overflow[{i}] parent={:?} node={:?} x={:.1} y={:.1} pb={:?} nb={:?} p={} n={}",
                    o.parent, o.node, o.overflow_x, o.overflow_y, pb, nb, find_desc(o.parent), find_desc(o.node)
                );
            }
            for (i, c) in clips.iter().take(12).enumerate() {
                eprintln!("  clip[{i}] {:?}", c);
            }
            for role in a11y.unlabeled_roles.iter().take(20) {
                eprintln!("  unlabeled role={role}");
            }
        }
    }

    #[cfg(test)]
    mod layout_fit_tests {
        use super::*;

        #[test]
        fn wide_top_chrome_keeps_the_master_button_on_window() {
            let context = StateContext::default();
            let app = create_app(&context, None, None);
            app.show_genesis.set(false);
            app.workspace_screen.set("MASTER".to_owned());
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            let button = harness
                .find_button("MASTER")
                .expect("master knob must paint");
            let metrics = harness
                .layout_metrics(button)
                .expect("master knob must have layout metrics");
            let [x, _y, width, _height] = metrics.bounds;
            assert!(
                x >= 0.0 && x + width <= 1441.0,
                "master knob must stay inside the 1440px window: {:?}",
                metrics.bounds
            );
        }
    }
}

#[cfg(test)]
mod overflow_regression_tests {
    use super::*;

    #[test]
    fn all_workspace_screens_fit_with_no_overflows_or_unlabeled_controls() {
        let context = ame_ui::app::StateContext::default();
        for screen in [
            "ARRANGE", "MIDI", "MIXER", "AUDIO", "MASTER", "PROJECT", "PLUGINS",
        ] {
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let _ = core.apply_audio_config(48_000, 512);
            let drums = core.add_audio_track();
            let synth = core.add_midi_track();
            let _ = core.set_track_name(drums, "DRUMS");
            let _ = core.set_track_name(synth, "SYNTH");
            app.refresh_arrange_state(&core);
            app.show_genesis.set(false);
            app.workspace_screen.set(screen.to_owned());
            app.screen_fade_from.set(screen.to_owned());
            app.screen_fade.set(1.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            let overflows = harness.layout_overflows();
            assert!(
                overflows.is_empty(),
                "{screen} must have no layout overflows: {overflows:?}"
            );
            let a11y = harness.audit_accessibility();
            assert_eq!(
                a11y.unlabeled_interactive_count, 0,
                "{screen} interactive controls must be labeled: {:?}",
                a11y.unlabeled_roles
            );
        }
    }

    #[cfg(test)]
    mod focus_mode_layout_tests {
        use super::*;

        #[test]
        fn focus_mode_hides_the_side_panels_and_bottom_dock() {
            let context = StateContext::default();
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let _ = core.apply_audio_config(48_000, 512);
            let track = core.add_audio_track();
            let _ = core.set_track_name(track, "DRUMS");
            app.refresh_arrange_state(&core);
            app.show_genesis.set(false);
            app.workspace_screen.set("ARRANGE".to_owned());
            app.focus_mode.set(true);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            assert!(
                harness.find_button("Library").is_none(),
                "focus mode must hide the browser column"
            );
            assert!(
                harness.find_button("Hide track").is_none(),
                "focus mode must hide the track inspector"
            );
            assert!(
                harness
                    .find_button_by_action("arrange.lock_toggle")
                    .is_some(),
                "the timeline toolbar must still paint"
            );
            assert!(
                harness.layout_overflows().is_empty(),
                "the focused desk must fit the window: {:?}",
                harness.layout_overflows()
            );

            harness.app_mut().focus_mode.set(false);
            harness.refresh().unwrap();
            assert!(
                harness.find_button("Library").is_some(),
                "leaving focus mode restores the browser"
            );
        }
    }
}

#[cfg(test)]
mod workspace_shortcut_tests {
    use super::*;

    #[test]
    fn workspace_shortcuts_reach_every_main_workspace() {
        for (key, screen) in [
            ("1", "ARRANGE"),
            ("2", "MIXER"),
            ("3", "MIDI"),
            ("4", "AUDIO"),
            ("5", "PLUGINS"),
            ("6", "MASTER"),
            ("7", "PROJECT"),
        ] {
            assert_eq!(workspace_shortcut_target(key), Some(screen));
        }
        assert_eq!(workspace_shortcut_target("8"), None);
        assert_eq!(workspace_shortcut_target("k"), None);
    }

    #[test]
    fn workspace_shortcut_switches_screen_and_keeps_plain_digits_for_tools() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.arrange_tool.set(0);
        let alt_ctrl = KeyModifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        assert!(press(&mut app, "3", alt_ctrl));
        assert_eq!(app.workspace_screen.get(), "MIDI");
        assert_eq!(
            app.arrange_tool.get(),
            0,
            "shortcut must not change the tool"
        );
        assert!(press(&mut app, "1", alt_ctrl));
        assert_eq!(app.workspace_screen.get(), "ARRANGE");
        assert!(press(&mut app, "2", KeyModifiers::default()));
        assert_eq!(app.arrange_tool.get(), 1, "plain digit stays the tool key");
    }

    fn press(app: &mut HirariAmeApp, key: &str, modifiers: KeyModifiers) -> bool {
        <HirariAmeApp as ame_ui::app::App>::on_shortcut(app, key, modifiers)
    }
}

impl HirariAmeApp {
    fn drain_spotlight_pending(&mut self) {
        let pending = self.spotlight_pending.get();
        if pending.is_empty() {
            return;
        }
        self.spotlight_pending.set(Vec::new());
        for key in pending {
            self.run_spotlight_selection_key(&key);
        }
    }
}

#[cfg(test)]
mod shell_ux_tests {
    include!("invoke.rs");
    include!("mixer_shortcuts_adjust_selected_track_volume_and_pan.rs");
    include!("bracket_keys_adjust_selected_clip_fades_and_menu.rs");
    include!("ctrl_g_goto_position_modal_parses_bars_and_moves_playhead.rs");
    include!("marker_color_cycle_shortcut_preserves_range_and_undo.rs");
    include!("context_menu_duplicates_the_clicked_clip.rs");
    include!("ctrl_alt_p_selects_the_clip_at_the_playhead.rs");
    include!("ctrl_alt_e_cycles_note_expression_parameter.rs");
}

#[cfg(test)]
mod screen_transition_tests {
    use super::*;

    #[test]
    fn workspace_switch_starts_a_fade_that_finishes_over_subsequent_frames() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let _ = app.describe();
        assert_eq!(app.screen_fade.get(), 1.0);
        app.workspace_screen.set("MIDI".to_owned());
        let _ = app.describe();
        let first = app.screen_fade.get();
        assert!(
            first > 0.0 && first < 1.0,
            "the new page starts partially faded in, not blank: {first}"
        );
        for _ in 0..11 {
            let _ = app.describe();
        }
        assert!(
            app.screen_fade.get() >= 0.999,
            "twelve described frames complete the fade: {}",
            app.screen_fade.get()
        );
        let _ = app.describe();
        assert_eq!(app.screen_fade.get(), 1.0);
    }
}
