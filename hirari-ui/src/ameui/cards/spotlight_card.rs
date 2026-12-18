//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Every palette special, in paint order. Shared by the button
/// builder and Enter-to-run-first-match (batch 435).
const SPOTLIGHT_COMMANDS: [(&str, SpotlightCommand); 13] = [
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

/// Menu action ids the palette specials already cover (directly or via
/// their `spotlight.*` aliases), so the palette paints and enters each
/// of them once, as its special. Shared by the button builder and
/// palette Enter below.
const SPOTLIGHT_COVERED_MENU_IDS: [&str; 5] = [
    "project.save",
    "project.new",
    "export.render",
    "transport.loop_toggle",
    "project.undo",
];

/// What palette Enter runs for a query: a palette special, or a menu
/// action painted below the specials.
enum SpotlightEnterMatch {
    Special(SpotlightCommand),
    MenuAction(String),
}

/// First palette entry Enter runs for `query`, in paint order: the
/// specials first (an empty query matches the first special, as
/// before), then the menu entries in table order, skipping covered
/// ids (entered as their special) and disabled entries (their buttons
/// paint but cannot be clicked). `None` means no painted entry
/// matches. Pure so Enter's first-match order can be pinned without a
/// harness.
fn spotlight_enter_match(
    query: &str,
    menu_entries: &[(String, String, bool, bool)],
) -> Option<SpotlightEnterMatch> {
    let filter = query.to_lowercase();
    for (label, command) in SPOTLIGHT_COMMANDS {
        if filter.is_empty() || label.to_lowercase().contains(&filter) {
            return Some(SpotlightEnterMatch::Special(command));
        }
    }
    for (label, action_id, disabled, _checked) in menu_entries {
        if *disabled || SPOTLIGHT_COVERED_MENU_IDS.contains(&action_id.as_str()) {
            continue;
        }
        if filter.is_empty() || label.to_lowercase().contains(&filter) {
            return Some(SpotlightEnterMatch::MenuAction(action_id.clone()));
        }
    }
    None
}

/// Owned handles spotlight command execution needs. Button
/// closures and the palette-Enter dispatch share
/// `run_local_spotlight_command` (batch 435) instead of each
/// cloning a dozen states into its own closure.
#[derive(Clone)]
struct SpotlightDeps {
    core: Option<std::rc::Rc<hirari_core_bridge::HirariCore>>,
    transport_commands: std::rc::Rc<std::cell::RefCell<Vec<TransportCommand>>>,
    loop_enabled: ame_ui::app::State<bool>,
    metronome_enabled: ame_ui::app::State<bool>,
    transport_feedback: ame_ui::app::State<Option<String>>,
    arrange_snap_division: ame_ui::app::State<f32>,
    arrange_zoom: ame_ui::app::State<f32>,
    arrange_locked: ame_ui::app::State<bool>,
    dirty_layout: std::rc::Rc<std::cell::Cell<u64>>,
    pending_midi: DialogSlot,
    save_dialog_open: ame_ui::app::State<bool>,
}

/// Executes a locally dispatched spotlight command. Save, New and
/// RenderMaster never reach here from their buttons (they are
/// ActionOnly and dispatch centrally); their arms stay empty for
/// exhaustiveness, as before.
fn run_local_spotlight_command(deps: &SpotlightDeps, command: SpotlightCommand) {
    let Some(core) = &deps.core else { return };
    match command {
        SpotlightCommand::TogglePlay => {
            deps.transport_commands
                .borrow_mut()
                .push(TransportCommand::TogglePlay);
        }
        SpotlightCommand::ToggleLoop => {
            // Transport-bar pattern: `set_loop` is
            // void (and refuses during a recording
            // preview), so re-read the engine truth
            // after the set and only move the local
            // mirror on a match.
            let target = !deps.loop_enabled.get();
            let accepted = {
                core.set_loop(target);
                core.is_loop_enabled() == target
            };
            let report = deps.transport_feedback.clone();
            if engine_checked(accepted, "Toggle loop", move |msg| {
                report.set(Some(msg));
            }) {
                deps.loop_enabled.set(target);
            }
        }
        SpotlightCommand::ToggleMetronome => {
            // Same re-read-verify as transport:
            // `set_metronome_enabled` is void, so
            // only move the mirror when the engine
            // readback matches the target.
            let target = !deps.metronome_enabled.get();
            let accepted = {
                core.set_metronome_enabled(target);
                core.is_metronome_enabled() == target
            };
            let report = deps.transport_feedback.clone();
            if engine_checked(accepted, "Toggle metronome", move |msg| {
                report.set(Some(msg));
            }) {
                deps.metronome_enabled.set(target);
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
            let current = deps.arrange_snap_division.get() as u32;
            let next = DIVISIONS
                .iter()
                .find(|division| **division > current)
                .copied()
                .unwrap_or(DIVISIONS[0]);
            deps.arrange_snap_division.set(next as f32);
        }
        SpotlightCommand::ZoomIn => {
            deps.arrange_zoom
                .set((deps.arrange_zoom.get() * 1.25).min(ARRANGE_ZOOM_MAX));
        }
        SpotlightCommand::ZoomOut => {
            deps.arrange_zoom
                .set((deps.arrange_zoom.get() / 1.25).max(ARRANGE_ZOOM_MIN));
        }
        SpotlightCommand::Fit => {
            deps.arrange_zoom.set(1.0);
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
            // A busy deferral reports on the feedback
            // line (the loop/metronome failure channel
            // above) instead of dead-clicking quietly.
            if deps.save_dialog_open.get() || dialog_slot_pending(&deps.pending_midi) {
                deps.transport_feedback
                    .set(Some("EXPORT MIDI: ANOTHER FILE DIALOG IS OPEN".to_owned()));
                return;
            }
            let dialog = ame_ui::platform::NativeFileDialog::new()
                .set_file_name("project.mid")
                .add_filter("MIDI file", &["mid", "midi"]);
            store_dialog_handle(&deps.pending_midi, dialog.save_file_handle());
        }
        SpotlightCommand::LockToggle => {
            deps.arrange_locked.set(!deps.arrange_locked.get());
            deps.dirty_layout
                .set(deps.dirty_layout.get().wrapping_add(1));
        }
        SpotlightCommand::Undo => {
            let _ = core.undo();
        }
    }
}

impl HirariAmeApp {
    fn spotlight_deps(&self) -> SpotlightDeps {
        SpotlightDeps {
            core: self.core.clone(),
            transport_commands: self.transport_commands.clone(),
            loop_enabled: self.loop_enabled.clone(),
            metronome_enabled: self.metronome_enabled.clone(),
            transport_feedback: self.transport_feedback.clone(),
            arrange_snap_division: self.arrange_snap_division.clone(),
            arrange_zoom: self.arrange_zoom.clone(),
            arrange_locked: self.arrange_locked.clone(),
            dirty_layout: self.dirty_layout.clone(),
            pending_midi: self.pending_midi.clone(),
            save_dialog_open: self.save_dialog_open.clone(),
        }
    }

    /// Palette Enter: runs the first painted entry matching the
    /// submitted query and closes the palette, in the same order the
    /// buttons paint (specials, then menu entries). Save/New/
    /// RenderMaster take the same central dispatch their buttons
    /// use; other specials run locally; a menu entry forwards its
    /// action id into the central dispatch its button relies on. No
    /// match keeps the palette open and reports through the transport
    /// feedback.
    pub(in crate::ameui) fn run_first_spotlight_match(&mut self, query: &str) {
        // Menu entries in the same collection order the palette
        // paints them below the specials, so Enter's first match is
        // the first matching painted button.
        let snapshot = self.menu_snapshot();
        let mut menu_entries: Vec<(String, String, bool, bool)> = Vec::new();
        for (_section, items) in Self::build_menu_table(&snapshot) {
            collect_menu_action_items(&items, &mut menu_entries);
        }
        let Some(command) = spotlight_enter_match(query, &menu_entries) else {
            self.transport_feedback
                .set(Some("SPOTLIGHT: NO MATCHING COMMAND".to_owned()));
            return;
        };
        self.show_spotlight.set(false);
        match command {
            SpotlightEnterMatch::Special(SpotlightCommand::Save) => self.request_project_save(),
            SpotlightEnterMatch::Special(SpotlightCommand::New) => {
                self.request_project_transition(ProjectTransition::New)
            }
            SpotlightEnterMatch::Special(SpotlightCommand::RenderMaster) => {
                self.choose_audio_export(AudioExportKind::Mix)
            }
            SpotlightEnterMatch::Special(other) => {
                let deps = self.spotlight_deps();
                run_local_spotlight_command(&deps, other);
            }
            SpotlightEnterMatch::MenuAction(action_id) => {
                // Menu buttons carry no on_press, so central dispatch
                // is their only path; forward exactly once, the same
                // synthetic ActionInvoked the native-menu path uses.
                <HirariAmeApp as ame_ui::app::App>::on_event(
                    self,
                    &ame_ui::event::AmeEvent::ActionInvoked {
                        target: ame_ui::view::ViewId(0),
                        action_id,
                        value: None,
                    },
                );
            }
        }
    }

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
            .on_change(move |value| query_state.set(value));
            // Enter submits via submit_action_id above; the central
            // "spotlight.query" arm runs the first match (batch 435).
            let deps = self.spotlight_deps();
            let filter = self.spotlight_query.get().to_lowercase();
            let commands = SPOTLIGHT_COMMANDS;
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
                let deps = deps.clone();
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
                    .on_press(move |_| run_local_spotlight_command(&deps, command));
                buttons.push(button.into());
            }
            // Round-13 F9: every menu-table command is palette-reachable
            // too. Entries carry the menu action id with NO on_press, so
            // the framework fires the same central dispatch arm the menu
            // bar uses (nothing local to double-run). Ids already covered
            // by the specials above (direct handlers or the spotlight.*
            // aliases) are skipped to avoid duplicate entries.
            let snapshot = self.menu_snapshot();
            let mut menu_entries: Vec<(String, String, bool, bool)> = Vec::new();
            for (_section, items) in Self::build_menu_table(&snapshot) {
                collect_menu_action_items(&items, &mut menu_entries);
            }
            for (label, action_id, disabled, checked) in menu_entries {
                if SPOTLIGHT_COVERED_MENU_IDS.contains(&action_id.as_str()) {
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
        // must not double-launch behind the pending one, and the
        // deferral reports on the feedback line instead of
        // dead-clicking quietly.
        harness.app().save_dialog_open.set(true);
        harness.app().transport_feedback.set(None);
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
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("EXPORT MIDI: ANOTHER FILE DIALOG IS OPEN"),
            "a busy EXPORT MIDI activation must report instead of silently deferring"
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

    #[test]
    fn spotlight_enter_runs_first_match_and_closes() {
        // Batch 435: Enter in the palette runs the first matching
        // command (same execution as its button) and closes.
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
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        harness.type_text("toggle loop").unwrap();
        harness.press_enter().unwrap();
        assert!(core.is_loop_enabled(), "Enter must run TOGGLE LOOP");
        assert_eq!(
            harness.app().loop_enabled.get(),
            core.is_loop_enabled(),
            "mirror must follow the engine readback"
        );
        assert!(
            !harness.app().show_spotlight.get(),
            "a matched Enter closes the palette"
        );
    }

    #[test]
    fn spotlight_enter_no_match_stays_open_and_reports() {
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
        harness.type_text("zzz-no-such-command").unwrap();
        harness.press_enter().unwrap();
        assert!(
            harness.app().show_spotlight.get(),
            "no-match Enter keeps the palette open for editing"
        );
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("SPOTLIGHT: NO MATCHING COMMAND")
        );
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
        // Specials win in paint order, and an empty query still
        // enters the first special (the pre-existing Enter behavior).
        assert!(matches!(
            spotlight_enter_match("toggle loop", &menu_entries),
            Some(SpotlightEnterMatch::Special(SpotlightCommand::ToggleLoop))
        ));
        assert!(matches!(
            spotlight_enter_match("", &menu_entries),
            Some(SpotlightEnterMatch::Special(SpotlightCommand::TogglePlay))
        ));
        // A menu-only query reaches the first enabled, uncovered menu
        // entry in table order.
        assert!(matches!(
            spotlight_enter_match("about hirari", &menu_entries),
            Some(SpotlightEnterMatch::MenuAction(action_id)) if action_id == "help.about"
        ));
        // A disabled entry paints but cannot be clicked, so Enter
        // skips it; a query matching only it has no match.
        assert!(spotlight_enter_match("open project", &menu_entries).is_none());
        // A covered id is entered as its special, never as the menu
        // entry, so a query matching only its menu label has no match.
        assert!(spotlight_enter_match("save everything", &menu_entries).is_none());
        assert!(spotlight_enter_match("zzz-no-such-command", &menu_entries).is_none());
    }

    #[test]
    fn spotlight_enter_runs_menu_only_match_and_closes() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_spotlight.set(true);
        app.show_spectrum.set(false);
        app.about_open.set(false);
        app.transport_feedback.set(None);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .unwrap();
        // "About Hirari" exists only as a menu-table entry (Help),
        // painted below the specials: Enter must forward it through
        // the same central dispatch its button uses, not report no
        // match.
        harness.type_text("about hirari").unwrap();
        harness.press_enter().unwrap();
        assert!(
            harness.app().about_open.get(),
            "Enter must run the menu-only About match"
        );
        assert!(
            !harness.app().show_spotlight.get(),
            "a matched Enter closes the palette"
        );
        assert_eq!(harness.app().transport_feedback.get(), None);
    }
}
