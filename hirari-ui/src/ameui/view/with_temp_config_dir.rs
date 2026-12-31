
    use super::*;

    fn find<'a>(
        table: &'a [(String, Vec<ame_ui::view::ContextMenuItem>)],
        menu: &str,
        action_id: &str,
    ) -> &'a ame_ui::view::ContextMenuItem {
        table
            .iter()
            .find(|(title, _)| title == menu)
            .and_then(|(_, items)| items.iter().find(|item| item.action_id == action_id))
            .unwrap_or_else(|| panic!("{action_id} must be in the {menu} menu"))
    }

    #[test]
    fn titles_keep_order_and_drop_modulate() {
        let table = HirariAmeApp::build_menu_table(&MenuSnapshot::default());
        let titles: Vec<&str> = table.iter().map(|(title, _)| title.as_str()).collect();
        assert_eq!(
            titles,
            ["File", "Edit", "Track", "Arrange", "Mix", "View", "Help"]
        );
    }

    #[test]
    fn undo_redo_disabled_only_at_zero_depth() {
        let mut snapshot = MenuSnapshot::default();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(find(&table, "Edit", "project.undo").disabled);
        assert!(find(&table, "Edit", "project.redo").disabled);
        assert!(find(&table, "Edit", "project.undo")
            .label
            .contains("Ctrl+Z"));

        snapshot.undo_depth = 2;
        snapshot.redo_depth = 1;
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(!find(&table, "Edit", "project.undo").disabled);
        assert!(!find(&table, "Edit", "project.redo").disabled);
    }

    #[test]
    fn undo_redo_labels_carry_the_top_step_names() {
        let mut snapshot = MenuSnapshot::default();
        // Nameless/empty stacks keep the bare historical labels.
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert_eq!(find(&table, "Edit", "project.undo").label, "Undo  Ctrl+Z");
        assert_eq!(
            find(&table, "Edit", "project.redo").label,
            "Redo  Ctrl+Shift+Z"
        );

        snapshot.undo_depth = 2;
        snapshot.redo_depth = 1;
        snapshot.undo_name = "Set Tempo".to_owned();
        snapshot.redo_name = "A Very Long Operation Name That Keeps Going".to_owned();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert_eq!(
            find(&table, "Edit", "project.undo").label,
            "Undo Set Tempo  Ctrl+Z"
        );
        let redo_label = &find(&table, "Edit", "project.redo").label;
        assert!(
            redo_label.starts_with("Redo A Very Long"),
            "long redo name must be elided into the label, got {redo_label}"
        );
        assert!(redo_label.contains('…'));
        assert!(
            redo_label.ends_with("Ctrl+Shift+Z"),
            "shortcut suffix must survive elision, got {redo_label}"
        );
        assert!(!find(&table, "Edit", "project.undo").disabled);
        assert!(!find(&table, "Edit", "project.redo").disabled);
    }

    #[test]
    fn undo_action_status_names_the_step_it_undid() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        core.begin_undo_transaction("History Step Alpha");
        assert!(core.set_tempo(91.0));
        assert!(core.end_undo_transaction());
        assert_eq!(app.menu_snapshot().undo_name, "History Step Alpha");

        invoke(&mut app, "project.undo");
        assert_eq!(app.status.get(), "UNDO History Step Alpha");
        assert_eq!(app.menu_snapshot().redo_name, "History Step Alpha");

        invoke(&mut app, "project.redo");
        assert_eq!(app.status.get(), "REDO History Step Alpha");
        assert_eq!(core.get_tempo(), 91.0);
    }

    #[test]
    fn archive_project_disabled_without_a_project_path() {
        let mut snapshot = MenuSnapshot::default();
        let table = HirariAmeApp::build_menu_table(&snapshot);
        let archive = find(&table, "File", "project.archive");
        assert!(archive.disabled, "archive needs a saved project path");
        assert_eq!(archive.label, "Archive Project…");
        // Save as Template follows Save As; Archive follows it.
        let file_items = &table
            .iter()
            .find(|(title, _)| title == "File")
            .expect("File menu")
            .1;
        let save_as_at = file_items
            .iter()
            .position(|item| item.action_id == "project.save_as")
            .expect("Save As item");
        assert_eq!(
            file_items[save_as_at + 1].action_id,
            "project.save_as_template",
            "Save as Template sits directly after Save As"
        );
        assert_eq!(file_items[save_as_at + 1].label, "Save as Template…");
        assert!(!file_items[save_as_at + 1].disabled);
        assert_eq!(file_items[save_as_at + 2].action_id, "project.archive");

        snapshot.has_project_path = true;
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(
            !find(&table, "File", "project.archive").disabled,
            "a saved project path enables Archive Project"
        );
    }

    #[test]
    fn archive_arm_launches_once_with_a_project_path_and_never_without() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        // Synthetic folder outcomes so the launch spawns no real OS
        // dialog (same test-hook pattern as the library scan tests).
        ame_ui::platform::test_hooks::set_next_folder_dialog(std::env::temp_dir());

        // No project path: the arm must not launch (the menu item is
        // disabled in this state, and the launch helper re-checks).
        assert!(!app.menu_snapshot().has_project_path);
        invoke(&mut app, "project.archive");
        assert!(
            app.pending_archive.borrow().is_empty(),
            "archive must not launch without a project path"
        );

        *app.project_path.borrow_mut() = Some(
            std::env::temp_dir()
                .join("hirari-archive-arm.hirari")
                .to_string_lossy()
                .into_owned(),
        );
        assert!(app.menu_snapshot().has_project_path);
        invoke(&mut app, "project.archive");
        assert_eq!(
            app.pending_archive.borrow().len(),
            1,
            "archive arm must occupy the pending archive slot"
        );
        assert!(dialog_slot_pending(&app.pending_archive));
        // A second activation while pending must not stack.
        invoke(&mut app, "project.archive");
        assert_eq!(app.pending_archive.borrow().len(), 1);

        // While the save dialog is open the launch is refused too.
        app.pending_archive.borrow_mut().clear();
        app.save_dialog_open.set(true);
        invoke(&mut app, "project.archive");
        assert!(
            app.pending_archive.borrow().is_empty(),
            "archive must not launch behind the save dialog"
        );
        app.save_dialog_open.set(false);
    }

    #[test]
    fn suggested_template_name_uses_project_stem_then_untitled_name() {
        assert_eq!(
            suggested_template_file_name(Some("/tmp/My Song.hirari"), "UNTITLED SESSION"),
            "My Song Template.hirari"
        );
        assert_eq!(
            suggested_template_file_name(None, "Mesa Bloom"),
            "Mesa Bloom Template.hirari"
        );
        assert_eq!(
            suggested_template_file_name(Some(""), "UNTITLED SESSION"),
            "UNTITLED SESSION Template.hirari"
        );
        assert_eq!(
            suggested_template_file_name(None, ""),
            "Untitled Template.hirari"
        );
    }

    /// Serializes the tests that root the user templates directory in
    /// a temp config dir via `HIRARI_CONFIG_DIR` (process-global env:
    /// the set/restore window must not overlap another such test).
    fn with_temp_config_dir<F: FnOnce(&std::path::Path)>(body: F) {
        let _guard = crate::ui_shared::preferences::lock_config_env();
        let previous = std::env::var_os("HIRARI_CONFIG_DIR");
        let root = std::env::temp_dir().join(format!(
            "hirari-template-config-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::env::set_var("HIRARI_CONFIG_DIR", &config);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(&config)));
        match previous {
            Some(value) => std::env::set_var("HIRARI_CONFIG_DIR", value),
            None => std::env::remove_var("HIRARI_CONFIG_DIR"),
        }
        let _ = std::fs::remove_dir_all(&root);
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }

    #[test]
    fn save_as_template_arm_launches_once_under_guards() {
        with_temp_config_dir(|config| {
            let context = StateContext::default();
            let mut app = create_app(&context, None, None);
            app.show_genesis.set(false);

            // Close-confirm overlay up: the arm refuses (Save As parity).
            app.close_confirm.set(true);
            invoke(&mut app, "project.save_as_template");
            assert!(
                app.pending_template.borrow().is_empty(),
                "close-confirm must refuse the template launch"
            );
            app.close_confirm.set(false);

            // Save dialog already open: refused too.
            app.save_dialog_open.set(true);
            invoke(&mut app, "project.save_as_template");
            assert!(
                app.pending_template.borrow().is_empty(),
                "must not launch behind the save dialog"
            );
            app.save_dialog_open.set(false);

            // Unguarded: launches once, creating the user templates
            // directory, and a second activation while pending does
            // not stack a second dialog behind the first.
            ame_ui::platform::test_hooks::set_next_save_dialog(
                config
                    .join("hirari-ui")
                    .join("templates")
                    .join("Seeded Template.hirari"),
            );
            invoke(&mut app, "project.save_as_template");
            assert_eq!(app.pending_template.borrow().len(), 1);
            assert!(dialog_slot_pending(&app.pending_template));
            assert!(
                config.join("hirari-ui").join("templates").is_dir(),
                "the launch must create the user templates directory"
            );
            invoke(&mut app, "project.save_as_template");
            assert_eq!(
                app.pending_template.borrow().len(),
                1,
                "a second activation must not stack behind the pending dialog"
            );
        });
    }

    #[test]
    fn genesis_lists_user_templates_and_loads_them() {
        with_temp_config_dir(|config| {
            let templates_dir = config.join("hirari-ui").join("templates");
            std::fs::create_dir_all(&templates_dir).unwrap();
            // Seed a valid template project and a corrupt one.
            let seeded = templates_dir.join("Seeded.hirari");
            let seed_core = hirari_core_bridge::HirariCore::new_offline().expect("seed engine");
            let track = seed_core.add_audio_track();
            assert_ne!(track, 0);
            assert!(seed_core.set_track_name(track, "Seeded Track"));
            assert!(seed_core.save_project(seeded.to_str().unwrap()));
            let broken = templates_dir.join("Broken.hirari");
            std::fs::write(&broken, b"not a project").unwrap();

            let context = StateContext::default();
            let app = create_app(&context, None, None);
            assert!(app.show_genesis.get(), "the start page shows first");
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 806,
                },
            )
            .unwrap();

            // Both seeded files list as template buttons alongside the
            // built-ins, carrying their paths on the shared dispatch.
            let seeded_action = format!("genesis.template.{}", seeded.display());
            assert!(
                harness.find_button_by_action(&seeded_action).is_some(),
                "the seeded user template must list on the start page"
            );
            assert!(
                harness
                    .find_button_by_action(&format!("genesis.template.{}", broken.display()))
                    .is_some(),
                "the corrupt template lists too (failure comes at load)"
            );
            assert!(
                harness
                    .find_button_by_action("genesis.template.BLANK")
                    .is_some(),
                "built-in templates stay"
            );

            // Loading the seeded template leaves the start page,
            // carries its tracks, and binds no project path: like a
            // built-in template it is an untitled seeded copy, and a
            // later Save prompts for a fresh location instead of
            // overwriting the template file.
            invoke(harness.app_mut(), &seeded_action);
            assert!(!harness.app().show_genesis.get());
            assert!(harness.app().project_path.borrow().is_none());
            assert!(
                harness
                    .app()
                    .tracks
                    .get()
                    .iter()
                    .any(|track| track.name == "Seeded Track"),
                "the template's tracks must carry over"
            );
        });
    }

    #[test]
    fn corrupt_user_template_fails_like_a_builtin_failure() {
        with_temp_config_dir(|config| {
            let templates_dir = config.join("hirari-ui").join("templates");
            std::fs::create_dir_all(&templates_dir).unwrap();
            let broken = templates_dir.join("Broken.hirari");
            std::fs::write(&broken, b"not a project").unwrap();

            let context = StateContext::default();
            let mut app = create_app(&context, None, None);
            assert!(app.show_genesis.get());
            invoke(&mut app, &format!("genesis.template.{}", broken.display()));
            assert!(
                app.status.get().starts_with("TEMPLATE FAILED"),
                "status must report the load failure: {}",
                app.status.get()
            );
            assert!(
                app.show_genesis.get(),
                "a failed template load stays on the start page"
            );
            assert!(app.project_path.borrow().is_none());
        });
    }

    #[test]
    fn import_items_follow_open_in_file_menu() {
        let table = HirariAmeApp::build_menu_table(&MenuSnapshot::default());
        let file_items = &table
            .iter()
            .find(|(title, _)| title == "File")
            .expect("File menu")
            .1;
        let open_at = file_items
            .iter()
            .position(|item| item.action_id == "project.open")
            .expect("Open item");
        assert_eq!(file_items[open_at + 1].action_id, "project.import_midi");
        assert_eq!(file_items[open_at + 1].label, "Import MIDI…");
        assert_eq!(file_items[open_at + 2].action_id, "project.import_musicxml");
        assert_eq!(file_items[open_at + 2].label, "Import MusicXML…");
        assert_eq!(file_items[open_at + 3].action_id, "project.import_reaper");
        assert_eq!(file_items[open_at + 3].label, "Import REAPER Project…");
        assert_eq!(file_items[open_at + 4].action_id, "project.import_als");
        assert_eq!(file_items[open_at + 4].label, "Import Ableton Live Set…");
        assert!(!file_items[open_at + 1].disabled);
        assert!(!file_items[open_at + 2].disabled);
        assert!(!file_items[open_at + 3].disabled);
        assert!(!file_items[open_at + 4].disabled);
    }

    #[test]
    fn import_arms_launch_once_and_refuse_when_locked_or_save_open() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        // Synthetic pick outcomes so launches spawn no real OS dialog.
        ame_ui::platform::test_hooks::set_next_file_dialog(
            std::env::temp_dir().join("hirari-import-arm.mid"),
        );

        invoke(&mut app, "project.import_midi");
        assert_eq!(
            app.pending_midi_import.borrow().len(),
            1,
            "MIDI import arm must occupy its slot"
        );
        // A second activation while pending must not stack.
        invoke(&mut app, "project.import_midi");
        assert_eq!(app.pending_midi_import.borrow().len(), 1);

        invoke(&mut app, "project.import_musicxml");
        assert_eq!(
            app.pending_musicxml_import.borrow().len(),
            1,
            "MusicXML import arm must occupy its slot"
        );

        // Locked arrange: refused with feedback, nothing launches.
        app.pending_midi_import.borrow_mut().clear();
        app.pending_musicxml_import.borrow_mut().clear();
        app.arrange_locked.set(true);
        app.transport_feedback.set(None);
        invoke(&mut app, "project.import_midi");
        assert!(app.pending_midi_import.borrow().is_empty());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        invoke(&mut app, "project.import_musicxml");
        assert!(app.pending_musicxml_import.borrow().is_empty());
        app.arrange_locked.set(false);

        // While the save dialog is open the launch is refused too.
        app.save_dialog_open.set(true);
        invoke(&mut app, "project.import_midi");
        assert!(app.pending_midi_import.borrow().is_empty());
        invoke(&mut app, "project.import_musicxml");
        assert!(app.pending_musicxml_import.borrow().is_empty());
        app.save_dialog_open.set(false);
    }

    /// Minimal format-0 SMF: explicit 120 BPM tempo, then pitch 60 for
    /// one beat and pitch 64 for one beat (PPQ 480).
    fn tiny_smf_bytes() -> Vec<u8> {
        let mut track: Vec<u8> = Vec::new();
        // Tempo meta: delta 0, FF 51 03, 500_000 us.
        track.extend_from_slice(&[0x00, 0xff, 0x51, 0x03, 0x07, 0xa1, 0x20]);
        // Note on/off pitch 60 (delta 0, then 480 = 0x83 0x60).
        track.extend_from_slice(&[0x00, 0x90, 60, 100]);
        track.extend_from_slice(&[0x83, 0x60, 0x80, 60, 0]);
        // Note pitch 64 for one beat.
        track.extend_from_slice(&[0x00, 0x90, 64, 90]);
        track.extend_from_slice(&[0x83, 0x60, 0x80, 64, 0]);
        track.extend_from_slice(&[0x00, 0xff, 0x2f, 0x00]);
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&480u16.to_be_bytes());
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(track.len() as u32).to_be_bytes());
        out.extend_from_slice(&track);
        out
    }

    #[test]
    fn dropped_note_files_route_to_note_importers_and_audio_stays_audio() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");

        // Dropped .mid: note importer runs, tracks/notes land.
        let mid_path = std::env::temp_dir().join(format!(
            "hirari-drop-import-{}-{}.mid",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::write(&mid_path, tiny_smf_bytes()).expect("fixture must write");
        app.on_file_dropped(&mid_path.to_string_lossy(), None, None);
        assert!(
            app.status.get().contains("MIDI IMPORTED: 1 TRACK(S)"),
            "dropped .mid must report the note import: {}",
            app.status.get()
        );
        assert!(
            core.midi_notes_json().contains("\"pitch\":60"),
            "dropped .mid notes must land on the timeline"
        );

        // Dropped .wav: the historical audio path (queued region import
        // on the piano track) — the ticket is accepted asynchronously,
        // so the status reads IMPORTING rather than a note-import line.
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.on_file_dropped("/nonexistent/hirari-drop-missing.wav", None, None);
        assert!(
            app.status.get().starts_with("IMPORTING:"),
            "dropped .wav must keep the audio import path: {}",
            app.status.get()
        );

        // Dropped .mxl while locked: refused with the lock feedback
        // before the importer is touched.
        app.arrange_locked.set(true);
        app.transport_feedback.set(None);
        app.on_file_dropped("/nonexistent/hirari-drop-score.mxl", None, None);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        app.arrange_locked.set(false);

        let _ = std::fs::remove_file(&mid_path);
    }

    #[test]
    fn note_import_status_text_keeps_zero_controller_strings_and_appends_counts() {
        // Zero controllers (the MusicXML path): byte-identical to the
        // pre-controller status/feedback strings, tempo variant too.
        assert_eq!(
            note_import_status_text("MusicXML", 2, 10, 0, 0, 0, 0),
            (
                "MusicXML IMPORTED: 2 TRACK(S) · 10 NOTE(S)".to_owned(),
                "Imported 2 track(s), 10 note(s) from MusicXML.".to_owned(),
            )
        );
        assert_eq!(
            note_import_status_text("MusicXML", 2, 10, 3, 0, 0, 0),
            (
                "MusicXML IMPORTED: 2 TRACK(S) · 10 NOTE(S)".to_owned(),
                "Imported 2 track(s), 10 note(s) from MusicXML; \
                 the file's tempo map replaced the project tempo (one Undo restores it)."
                    .to_owned(),
            )
        );

        // Written controllers and both drop counts append to both lines.
        assert_eq!(
            note_import_status_text("MIDI", 1, 4, 0, 12, 2, 3),
            (
                "MIDI IMPORTED: 1 TRACK(S) · 4 NOTE(S) · 12 controller points \
                 · 2 dropped out of range · 3 dropped over lane caps"
                    .to_owned(),
                "Imported 1 track(s), 4 note(s) from MIDI; 12 controller points; \
                 2 dropped out of range; 3 dropped over lane caps."
                    .to_owned(),
            )
        );
        // Drops alone (nothing written) still append, tempo clause kept.
        assert_eq!(
            note_import_status_text("MIDI", 1, 4, 1, 0, 0, 3),
            (
                "MIDI IMPORTED: 1 TRACK(S) · 4 NOTE(S) · 3 dropped over lane caps".to_owned(),
                "Imported 1 track(s), 4 note(s) from MIDI; \
                 the file's tempo map replaced the project tempo (one Undo restores it); \
                 3 dropped over lane caps."
                    .to_owned(),
            )
        );
    }

    #[test]
    fn library_import_disabled_without_a_track_and_enabled_with_one() {
        fn import_disabled(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> Option<bool> {
            fn walk(node: &ame_ui::view::ViewNode, found: &mut Option<bool>) {
                if let ame_ui::view::ViewKind::Button {
                    action_id: Some(id),
                    disabled,
                    ..
                } = &node.kind
                {
                    if id == "library.import.7" {
                        *found = Some(*disabled);
                    }
                }
                for child in &node.children {
                    walk(child, found);
                }
            }
            let mut found = None;
            walk(&harness.tree().root, &mut found);
            found
        }

        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        app.show_genesis.set(false);
        app.workspace_screen.set("AUDIO".to_owned());
        app.show_spectrum.set(false);
        app.piano_track.set(0);
        app.library_assets.set(vec![LibraryAsset {
            id: 7,
            name: "tone".to_owned(),
            path: "/tmp/hirari-library-import-tone.wav".to_owned(),
            sample_rate: 48_000.0,
            size_bytes: 42,
        }]);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 2200,
                height: 1400,
            },
        )
        .expect("harness must build");
        assert_eq!(
            import_disabled(&harness),
            Some(true),
            "IMPORT must be disabled while no track is selected"
        );

        let track = core.add_audio_track();
        assert_ne!(track, 0);
        harness.app_mut().piano_track.set(track);
        let _ = harness.refresh();
        assert_eq!(
            import_disabled(&harness),
            Some(false),
            "IMPORT must enable once a track is selected"
        );

        harness.app_mut().piano_track.set(0);
        let _ = harness.refresh();
        assert_eq!(
            import_disabled(&harness),
            Some(true),
            "IMPORT must disable again when the selection clears"
        );
    }

    #[test]
    fn checked_and_freeze_state_come_from_the_snapshot() {
        let mut snapshot = MenuSnapshot {
            focus_mode: true,
            loop_enabled: true,
            selected_track: 7,
            selected_track_freezable: true,
            selected_track_frozen: true,
            workspace_screen: "MIXER".to_owned(),
            ..Default::default()
        };
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(find(&table, "View", "focus.toggle").checked);
        assert!(find(&table, "Arrange", "transport.loop_toggle").checked);
        let pid_panic = find(&table, "Arrange", "transport.midi_panic");
        assert_eq!(pid_panic.label, "MIDI Panic (All Notes Off)");
        assert!(!pid_panic.disabled);
        assert!(find(&table, "View", "workspace.mixer").checked);
        assert!(!find(&table, "View", "workspace.arrange").checked);
        let freeze = find(&table, "Track", "inspector.freeze.7");
        assert!(freeze.checked && !freeze.disabled);
        assert_eq!(freeze.label, "Unfreeze selected track  Ctrl+Alt+Shift+T");
        // Freeze-all rides the same table: disabled while the snapshot
        // says no live freezable track exists, enabled when one does.
        assert!(find(&table, "Track", "track.freeze_all").disabled);
        snapshot.can_freeze_all = true;
        let table = HirariAmeApp::build_menu_table(&snapshot);
        let freeze_all = find(&table, "Track", "track.freeze_all");
        assert!(!freeze_all.disabled);
        assert_eq!(freeze_all.label, "Freeze all tracks");

        snapshot.selected_track = 0;
        snapshot.loop_enabled = false;
        let table = HirariAmeApp::build_menu_table(&snapshot);
        assert!(find(&table, "Track", "inspector.freeze.0").disabled);
        assert!(!find(&table, "Arrange", "transport.loop_toggle").checked);
    }

    #[test]
    fn ctx_action_ids_round_trip() {
        assert_eq!(
            parse_ctx_menu_action("ctx.clip.split.3.9.12500"),
            Some(CtxMenuAction::ClipSplit {
                track_id: 3,
                clip_id: 9,
                beat_milli: 12500,
            })
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.clip.delete.3.-2"),
            Some(CtxMenuAction::ClipDelete {
                track_id: 3,
                clip_id: -2,
            })
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.delete.4"),
            Some(CtxMenuAction::TrackDelete(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.rename.4"),
            Some(CtxMenuAction::TrackRename(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.color.4.3366cc"),
            Some(CtxMenuAction::TrackColor {
                track_id: 4,
                color: 0x3366CC,
            })
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.hide.4"),
            Some(CtxMenuAction::TrackHide(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.strip_copy.4"),
            Some(CtxMenuAction::TrackStripCopy(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.strip_paste.4"),
            Some(CtxMenuAction::TrackStripPaste(4))
        );
        assert_eq!(
            parse_ctx_menu_action("ctx.track.strip_paste_all.4"),
            Some(CtxMenuAction::TrackStripPasteAll(4))
        );
        // Above the Core's 0x00RRGGBB ceiling, non-hex, and bad ids refuse.
        assert_eq!(parse_ctx_menu_action("ctx.track.color.4.1000000"), None);
        assert_eq!(parse_ctx_menu_action("ctx.track.color.4.zzzzzz"), None);
        assert_eq!(parse_ctx_menu_action("ctx.track.rename.x"), None);
        assert_eq!(parse_ctx_menu_action("ctx.clip.split.3"), None);
        assert_eq!(parse_ctx_menu_action("ctx.track.mute.x"), None);
        assert_eq!(parse_ctx_menu_action("ctx.track.strip_copy.x"), None);
        assert_eq!(parse_ctx_menu_action("project.open"), None);
    }

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
    }
