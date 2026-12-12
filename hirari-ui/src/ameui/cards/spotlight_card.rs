//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn spotlight_card_view(&self) -> View {
        let spotlight_card = {
            let query_state = self.spotlight_query.clone();
            let query_field = TextFieldView::new(
                self.spotlight_query.get(),
                "Filter commands (play, save, render...)",
            )
            .change_action_id("spotlight.query")
            .submit_action_id("spotlight.query")
            // #129: the palette field takes focus when the
            // spotlight opens (upstream focuses an autofocus field
            // once per mount), so typing filters immediately
            // instead of needing a click first.
            .autofocus(true)
            .on_change(move |value| query_state.set(value))
            .on_submit(|| {});
            let spotlight_core = self.core.clone();
            let spotlight_midi_pending = self.pending_midi.clone();
            let spotlight_midi_save_open = self.save_dialog_open.clone();
            let transport_commands = self.transport_commands.clone();
            let loop_toggle = self.loop_enabled.clone();
            let metro_toggle = self.metronome_enabled.clone();
            let toggle_feedback = self.transport_feedback.clone();
            let filter = self.spotlight_query.get().to_lowercase();
            let commands: [(&str, SpotlightCommand); 13] = [
                ("TOGGLE PLAY", SpotlightCommand::TogglePlay),
                ("TOGGLE LOOP", SpotlightCommand::ToggleLoop),
                ("TOGGLE METRONOME", SpotlightCommand::ToggleMetronome),
                ("SAVE PROJECT", SpotlightCommand::Save),
                ("NEW PROJECT", SpotlightCommand::New),
                ("CYCLE SNAP", SpotlightCommand::SnapCycle),
                ("ZOOM IN", SpotlightCommand::ZoomIn),
                ("ZOOM OUT", SpotlightCommand::ZoomOut),
                ("FIT ARRANGEMENT", SpotlightCommand::Fit),
                ("RENDER MASTER", SpotlightCommand::RenderMaster),
                ("EXPORT MIDI", SpotlightCommand::ExportMidi),
                ("TOGGLE AUTO-LOCK", SpotlightCommand::LockToggle),
                ("UNDO", SpotlightCommand::Undo),
            ];
            let matches: Vec<(String, SpotlightCommand)> = if filter.is_empty() {
                commands
                    .into_iter()
                    .map(|(label, command)| (label.to_owned(), command))
                    .collect()
            } else {
                commands
                    .into_iter()
                    .filter(|(label, _)| label.to_lowercase().contains(&filter))
                    .map(|(label, command)| (label.to_owned(), command))
                    .collect()
            };
            let mut buttons: Vec<View> = Vec::new();
            for (label, command) in matches {
                let core = spotlight_core.clone();
                let transport_commands = transport_commands.clone();
                let loop_on = loop_toggle.clone();
                let metro = metro_toggle.clone();
                let loop_feedback = toggle_feedback.clone();
                let metro_feedback = toggle_feedback.clone();
                let snap_state = self.arrange_snap_division.clone();
                let zoom_state = self.arrange_zoom.clone();
                let lock_state = self.arrange_locked.clone();
                let lock_layout = self.dirty_layout.clone();
                let midi_pending = spotlight_midi_pending.clone();
                let midi_save_dialog_open = spotlight_midi_save_open.clone();
                let button = ButtonView::new(label.to_owned())
                    .action_id(format!("spotlight.{}", label.to_lowercase()))
                    .secondary()
                    // #131: exactly one dispatch path per entry.
                    // Save/New/RenderMaster dispatch centrally (their
                    // on_press arms above are intentionally empty), so
                    // they are ActionOnly; every other special runs
                    // locally and its spotlight.* id is not handled
                    // centrally, so it is LocalOnly.
                    .press_handling(
                        if matches!(
                            command,
                            SpotlightCommand::Save
                                | SpotlightCommand::New
                                | SpotlightCommand::RenderMaster
                        ) {
                            ame_ui::view::ButtonPressHandling::ActionOnly
                        } else {
                            ame_ui::view::ButtonPressHandling::LocalOnly
                        },
                    )
                    .on_press(move |_| {
                        let Some(core) = &core else { return };
                        match command {
                            SpotlightCommand::TogglePlay => {
                                transport_commands
                                    .borrow_mut()
                                    .push(TransportCommand::TogglePlay);
                            }
                            SpotlightCommand::ToggleLoop => {
                                // Transport-bar pattern: `set_loop` is
                                // void (and refuses during a recording
                                // preview), so re-read the engine truth
                                // after the set and only move the local
                                // mirror on a match.
                                let target = !loop_on.get();
                                let accepted = {
                                    core.set_loop(target);
                                    core.is_loop_enabled() == target
                                };
                                let report = loop_feedback.clone();
                                if engine_checked(accepted, "Toggle loop", move |msg| {
                                    report.set(Some(msg));
                                }) {
                                    loop_on.set(target);
                                }
                            }
                            SpotlightCommand::ToggleMetronome => {
                                // Same re-read-verify as transport:
                                // `set_metronome_enabled` is void, so
                                // only move the mirror when the engine
                                // readback matches the target.
                                let target = !metro.get();
                                let accepted = {
                                    core.set_metronome_enabled(target);
                                    core.is_metronome_enabled() == target
                                };
                                let report = metro_feedback.clone();
                                if engine_checked(accepted, "Toggle metronome", move |msg| {
                                    report.set(Some(msg));
                                }) {
                                    metro.set(target);
                                }
                            }
                            // Intentionally empty here: these dispatch
                            // centrally via the "spotlight.save project"
                            // / "spotlight.new project" action aliases in
                            // `view.rs`, which the framework fires
                            // alongside this press.
                            SpotlightCommand::Save | SpotlightCommand::New => {}
                            SpotlightCommand::SnapCycle => {
                                const DIVISIONS: [u32; 5] = [1, 2, 4, 8, 16];
                                let current = snap_state.get() as u32;
                                let next = DIVISIONS
                                    .iter()
                                    .find(|division| **division > current)
                                    .copied()
                                    .unwrap_or(DIVISIONS[0]);
                                snap_state.set(next as f32);
                            }
                            SpotlightCommand::ZoomIn => {
                                zoom_state.set((zoom_state.get() * 1.25).min(ARRANGE_ZOOM_MAX));
                            }
                            SpotlightCommand::ZoomOut => {
                                zoom_state.set((zoom_state.get() / 1.25).max(ARRANGE_ZOOM_MIN));
                            }
                            SpotlightCommand::Fit => {
                                zoom_state.set(1.0);
                            }
                            // Intentionally empty here: this dispatches
                            // centrally via the "spotlight.render master"
                            // action alias in `view.rs`, which the
                            // framework fires alongside this press.
                            SpotlightCommand::RenderMaster => {}
                            SpotlightCommand::ExportMidi => {
                                // Same wired flow as the export card's
                                // MIDI button: defer while a save dialog
                                // is already open or a MIDI dialog is
                                // pending, otherwise launch into the
                                // shared pending slot the poll drains.
                                if midi_save_dialog_open.get() || dialog_slot_pending(&midi_pending)
                                {
                                    return;
                                }
                                let dialog = ame_ui::platform::NativeFileDialog::new()
                                    .set_file_name("project.mid")
                                    .add_filter("MIDI file", &["mid", "midi"]);
                                store_dialog_handle(&midi_pending, dialog.save_file_handle());
                            }
                            SpotlightCommand::LockToggle => {
                                lock_state.set(!lock_state.get());
                                lock_layout.set(lock_layout.get().wrapping_add(1));
                            }
                            SpotlightCommand::Undo => {
                                let _ = core.undo();
                            }
                        }
                    });
                buttons.push(button.into());
            }
            // Round-13 F9: every menu-table command is palette-reachable
            // too. Entries carry the menu action id with NO on_press, so
            // the framework fires the same central dispatch arm the menu
            // bar uses (nothing local to double-run). Ids already covered
            // by the specials above (direct handlers or the spotlight.*
            // aliases) are skipped to avoid duplicate entries.
            const COVERED_MENU_IDS: [&str; 5] = [
                "project.save",
                "project.new",
                "export.render",
                "transport.loop_toggle",
                "project.undo",
            ];
            let snapshot = self.menu_snapshot();
            let mut menu_entries: Vec<(String, String, bool, bool)> = Vec::new();
            for (_section, items) in Self::build_menu_table(&snapshot) {
                collect_menu_action_items(&items, &mut menu_entries);
            }
            for (label, action_id, disabled, checked) in menu_entries {
                if COVERED_MENU_IDS.contains(&action_id.as_str()) {
                    continue;
                }
                if !filter.is_empty() && !label.to_lowercase().contains(&filter) {
                    continue;
                }
                let button = ButtonView::new(label)
                    .action_id(action_id)
                    .disabled(disabled);
                let button = if checked {
                    button.primary()
                } else {
                    button.secondary()
                };
                buttons.push(button.into());
            }
            View::Card(vec![
                View::HStack(vec![
                    icon("command"),
                    icon("focus"),
                    View::Text("CMD+K · QUICK".to_owned()),
                ]),
                query_field.into(),
                View::HStack(buttons),
            ])
        };

        spotlight_card
    }
}

/// Flatten a menu table (recursing into submenus) into leaf entries of
/// (label, action_id, disabled, checked), skipping separators. Pure so
/// the palette's menu coverage can be pinned without a harness.
fn collect_menu_action_items(
    items: &[ame_ui::view::ContextMenuItem],
    out: &mut Vec<(String, String, bool, bool)>,
) {
    for item in items {
        if item.separator {
            continue;
        }
        if !item.submenu.is_empty() {
            collect_menu_action_items(&item.submenu, out);
            continue;
        }
        out.push((
            item.label.clone(),
            item.action_id.clone(),
            item.disabled,
            item.checked,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_midi_launches_once_and_defers_while_save_dialog_open() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        // The spectrum panel defaults on and would push the spotlight
        // card below the test viewport fold.
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("spotlight.export midi")
            .expect("EXPORT MIDI button must paint while spotlight is shown");
        // Synthetic save-dialog outcome so the launch spawns no real
        // OS dialog (same test-hook pattern as the render tests).
        ame_ui::platform::test_hooks::set_next_save_dialog(std::env::temp_dir().join(format!(
                "hirari-spotlight-midi-{}-{}.mid",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            )));
        let _ = harness.click_button(button);
        assert_eq!(
            harness.app().pending_midi.borrow().len(),
            1,
            "EXPORT MIDI must occupy the pending MIDI slot"
        );
        assert!(dialog_slot_pending(&harness.app().pending_midi));

        // A second activation while the save dialog is already open
        // must not double-launch behind the pending one.
        harness.app().save_dialog_open.set(true);
        let _ = harness.refresh();
        let button = harness
            .find_button_by_action("spotlight.export midi")
            .expect("EXPORT MIDI button must still paint");
        let _ = harness.click_button(button);
        assert_eq!(
            harness.app().pending_midi.borrow().len(),
            1,
            "a second launch must not stack behind the pending dialog"
        );
    }

    #[test]
    fn loop_and_metronome_toggles_mirror_the_engine_readback() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        core.set_loop(false);
        core.set_metronome_enabled(false);
        app.loop_enabled.set(false);
        app.metronome_enabled.set(false);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        app.transport_feedback.set(None);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();

        // Loop on, then off: the mirror equals the engine readback
        // after each activation.
        let button = harness
            .find_button_by_action("spotlight.toggle loop")
            .expect("TOGGLE LOOP button must paint while spotlight is shown");
        let _ = harness.click_button(button);
        assert!(core.is_loop_enabled());
        assert_eq!(harness.app().loop_enabled.get(), core.is_loop_enabled());
        assert_eq!(
            harness.app().transport_feedback.get(),
            None,
            "an accepted loop toggle reports no failure"
        );

        harness.refresh().unwrap();
        let button = harness
            .find_button_by_action("spotlight.toggle loop")
            .expect("TOGGLE LOOP button must repaint");
        let _ = harness.click_button(button);
        assert!(!core.is_loop_enabled());
        assert_eq!(harness.app().loop_enabled.get(), core.is_loop_enabled());

        // Metronome on: mirror and readback agree.
        harness.refresh().unwrap();
        let button = harness
            .find_button_by_action("spotlight.toggle metronome")
            .expect("TOGGLE METRONOME button must paint while spotlight is shown");
        let _ = harness.click_button(button);
        assert!(core.is_metronome_enabled());
        assert_eq!(
            harness.app().metronome_enabled.get(),
            core.is_metronome_enabled()
        );
        assert_eq!(harness.app().transport_feedback.get(), None);

        // Forced refusal, when the recording preview can be started
        // headless: `set_loop` refuses during a preview, so the
        // mirror must stay at the engine truth (loop currently off)
        // instead of following the requested toggle.
        if core.start_recording_preview(48_000.0, 1, 4_800, 0).is_ok()
            && core.recording_preview_active()
        {
            harness.app().transport_feedback.set(None);
            harness.refresh().unwrap();
            let button = harness
                .find_button_by_action("spotlight.toggle loop")
                .expect("TOGGLE LOOP button must repaint");
            let _ = harness.click_button(button);
            assert!(
                !core.is_loop_enabled(),
                "set_loop must refuse during a recording preview"
            );
            assert_eq!(
                harness.app().loop_enabled.get(),
                core.is_loop_enabled(),
                "a refused toggle must not move the loop mirror"
            );
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("Toggle loop FAILED")
            );
            let _ = core.stop_recording_preview();
        }
    }

    #[test]
    fn palette_covers_menu_table_commands() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        // Menu-table commands paint as palette entries carrying the menu
        // action ids (central dispatch does the work). Asserted on
        // menu-only ids (no transport/project-bar button carries them):
        // the F2 import items and Help → About.
        for action in [
            "project.import_midi",
            "project.import_musicxml",
            "help.about",
        ] {
            assert!(
                harness.find_button_by_action(action).is_some(),
                "palette must carry menu action {action}"
            );
        }
        // The pre-existing specials still paint alongside.
        assert!(harness
            .find_button_by_action("spotlight.export midi")
            .is_some());
        let _ = harness.refresh();
    }

    #[test]
    fn spotlight_query_autofocuses_on_open() {
        // Batch 433 (#129): opening the palette focuses the query
        // field, so keystrokes filter without a preliminary click.
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        let field = harness
            .find_text_field("Filter commands (play, save, render...)")
            .expect("spotlight query field must paint while shown");
        assert_eq!(
            harness.focused_widget_id(),
            Some(field),
            "spotlight query must hold focus on open"
        );
    }
}
