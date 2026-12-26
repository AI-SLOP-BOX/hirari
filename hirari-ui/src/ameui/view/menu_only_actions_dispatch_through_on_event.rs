

    #[test]
    fn menu_only_actions_dispatch_through_on_event() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);

        invoke(&mut app, "workspace.mixer");
        assert_eq!(app.workspace_screen.get(), "MIXER");
        invoke(&mut app, "workspace.arrange");
        assert_eq!(app.workspace_screen.get(), "ARRANGE");

        invoke(&mut app, "help.about");
        assert!(
            app.about_open.get(),
            "help.about must open the About overlay"
        );
        invoke(&mut app, "about.dismiss");
        assert!(
            !app.about_open.get(),
            "about.dismiss must clear the About overlay"
        );

        // Per-kind add from the Track menu, then the header-menu mute
        // toggle on the original track, both via ActionInvoked only.
        invoke(&mut app, "track.add.midi");
        let added = app.piano_track.get();
        assert_ne!(added, 0);
        assert_ne!(added, track);
        assert_eq!(app.status.get(), "MIDI TRACK ADDED");

        invoke(&mut app, &format!("ctx.track.mute.{track}"));
        let muted = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.muted);
        assert_eq!(muted, Some(true));
    }

    #[test]
    fn add_track_action_reports_while_arrange_is_locked() {
        // delete_track_by_id and the import/arrange actions report
        // "Arrange is locked" on the feedback line; the Track-menu
        // track.add.* arm returned silently while locked (the menu
        // items paint disabled, but the arm re-checks for direct
        // action dispatch). The refusal must report and leave the
        // track list untouched, and unlocking restores the add.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let before = app.tracks.get().len();
        app.arrange_locked.set(true);
        invoke(&mut app, "track.add.midi");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked"),
            "a locked track add must report the refusal"
        );
        assert_eq!(
            app.tracks.get().len(),
            before,
            "no track may be added while the arrange is locked"
        );
        app.arrange_locked.set(false);
        app.transport_feedback.set(None);
        invoke(&mut app, "track.add.midi");
        assert_ne!(app.piano_track.get(), 0);
        assert_eq!(app.tracks.get().len(), before + 1);
        assert!(app.transport_feedback.get().is_none());
    }

    #[test]
    fn ctx_track_rename_color_hide_arms_update_mirror() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);

        // Rename arm: selects the track and opens the rename overlay
        // with the current name prefilled.
        let original_name = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|item| item.id == track)
                    .map(|t| t.name.clone())
            })
            .expect("track exists");
        invoke(&mut app, &format!("ctx.track.rename.{track}"));
        assert_eq!(app.piano_track.get(), track);
        assert_eq!(app.selected_clip.get(), None);
        assert_eq!(app.track_rename_target.get(), track);
        assert_eq!(app.track_rename_text.get(), original_name);
        assert_eq!(app.status.get(), "RENAME TRACK");
        invoke(&mut app, "track.rename.cancel");
        assert_eq!(app.track_rename_target.get(), 0);

        // Color arm: checked diagnostic writes the mirror row and the
        // arrange mirror picks the custom color up.
        invoke(&mut app, &format!("ctx.track.color.{track}.3366cc"));
        let visuals: Vec<hirari_core_bridge::project_contracts::TrackVisualContract> =
            serde_json::from_str(&core.track_visuals_json()).unwrap();
        let row = visuals.iter().find(|row| row.track_id == track).unwrap();
        assert_eq!(row.color, Some(0x3366CC));
        assert!(!row.hidden);
        let mirrored = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .cloned()
            .unwrap();
        assert_eq!(mirrored.visual_color, Some([0x33, 0x66, 0xCC]));
        assert_eq!(mirrored.color, [0x33, 0x66, 0xCC]);
        assert_eq!(mirrored.effective_color(), [0x33, 0x66, 0xCC]);
        assert!(!mirrored.hidden);
        assert_eq!(app.status.get(), "TRACK COLOR #3366CC");

        // Hide arm: lane filtering drops it, the full mirror (mixer
        // and track lists) keeps it, and the color row survives.
        invoke(&mut app, &format!("ctx.track.hide.{track}"));
        assert!(core.track_hidden(track));
        assert_eq!(app.status.get(), "TRACK HIDDEN");
        let mirrored = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .cloned()
            .unwrap();
        assert!(mirrored.hidden);
        assert_eq!(mirrored.visual_color, Some([0x33, 0x66, 0xCC]));
        assert!(
            !visible_arrange_tracks(app.tracks.get())
                .iter()
                .any(|item| item.id == track),
            "hidden track must leave the arrange lanes"
        );

        // Toggling again shows it in the lanes (and the mixer mirror
        // never lost it).
        invoke(&mut app, &format!("ctx.track.hide.{track}"));
        assert!(!core.track_hidden(track));
        assert_eq!(app.status.get(), "TRACK SHOWN");
        assert!(
            visible_arrange_tracks(app.tracks.get())
                .iter()
                .any(|item| item.id == track),
            "shown track must return to the arrange lanes"
        );
    }

    #[test]
    fn ctx_strip_copy_paste_all_applies_as_one_undo_and_names_mismatch() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");

        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.set_track_name(source, "Source Vox"));
        assert!(core.add_plugin(source, 1), "compressor must add");
        assert!(core.set_plugin_parameter(source, 0, 0, 0.25));
        core.set_track_fader(source, 0.42);
        core.set_track_pan(source, -0.3);
        core.set_mute(source, true);

        let target_a = core.add_audio_track();
        assert_ne!(target_a, 0);
        assert!(core.set_track_name(target_a, "Target A"));
        assert!(
            core.add_plugin(target_a, 2),
            "gate must add as the old chain"
        );
        let target_b = core.add_audio_track();
        assert_ne!(target_b, 0);
        assert!(core.set_track_name(target_b, "Target B"));
        let instrument = core.add_instrument_track();
        assert_ne!(instrument, 0);
        assert!(core.set_track_name(instrument, "Keys Inst"));

        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);

        let document_track = |track_id: u32| {
            let document = core
                .project_document_snapshot_v2("Strip Clipboard Test", core.get_tempo())
                .expect("document snapshot must succeed");
            document
                .tracks
                .into_iter()
                .find(|track| track.id == track_id)
                .expect("track must be in the document snapshot")
        };

        // No-source feedback: paste before any copy, and copy with no
        // track selected, both refuse by name without touching tracks.
        invoke(&mut app, &format!("ctx.track.strip_paste.{target_a}"));
        assert_eq!(app.status.get(), "STRIP PASTE FAILED");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("clipboard empty"),
            "empty-clipboard paste must say so: {feedback}"
        );
        invoke(&mut app, "ctx.track.strip_copy.0");
        assert_eq!(app.status.get(), "STRIP COPY FAILED");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("no track selected"),
            "zero-track copy must say so: {feedback}"
        );
        assert_eq!(
            document_track(target_a).plugin_types,
            vec![2],
            "the refused attempts must leave chains untouched"
        );

        // Copy the source strip, then paste to all other tracks: both
        // audio targets take chain + strip, the instrument is refused
        // by name, and the whole paste is one undo step.
        let depth_before = core.undo_depth();
        invoke(&mut app, &format!("ctx.track.strip_copy.{source}"));
        assert_eq!(
            app.status.get(),
            "STRIP SETTINGS COPIED · Source Vox (Audio, 1 plugin(s))"
        );
        assert_eq!(app.transport_feedback.get(), None);
        assert_eq!(
            app.strip_settings_clipboard
                .get()
                .map(|snapshot| snapshot.source_track_id),
            Some(source)
        );

        invoke(&mut app, &format!("ctx.track.strip_paste_all.{source}"));
        assert_eq!(app.status.get(), "STRIP SETTINGS PASTED · 2 of 3 track(s)");
        let feedback = app.transport_feedback.get().unwrap_or_default();
        assert!(
            feedback.contains("Keys Inst"),
            "refusal must name the track: {feedback}"
        );
        assert!(
            feedback.contains("kind mismatch"),
            "refusal must name the reason: {feedback}"
        );
        assert!(feedback.contains("Audio"), "{feedback}");
        assert!(feedback.contains("Instrument"), "{feedback}");

        for target in [target_a, target_b] {
            let after = document_track(target);
            assert_eq!(
                after.plugin_types,
                vec![1],
                "chain must come from the source"
            );
            assert!(
                (after.volume - 0.42).abs() < 1e-4,
                "fader must paste: {}",
                after.volume
            );
            assert!(
                (after.pan + 0.3).abs() < 1e-4,
                "pan must paste: {}",
                after.pan
            );
            assert!(after.muted, "mute is part of the copied strip");
        }
        assert!(
            document_track(instrument).plugin_types.is_empty(),
            "the refused instrument must stay untouched"
        );

        assert_eq!(
            core.undo_depth(),
            depth_before + 1,
            "the whole paste must be exactly one undo step"
        );
        core.undo();
        assert_eq!(
            document_track(target_a).plugin_types,
            vec![2],
            "one undo must restore target A's chain"
        );
        assert!(
            document_track(target_b).plugin_types.is_empty(),
            "one undo must restore target B's chain"
        );
    }

    fn harness_texts(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> Vec<String> {
        // Upstream `texts()` (#132) supersedes the local tree walk:
        // it also covers SelectableText/TextWeighted/Markdown leaves
        // the old collector missed.
        harness.texts()
    }

    #[test]
    fn scale_factor_hook_and_event_stash_primary_scale_only() {
        // Batch 432 (#128): both delivery forms stash the primary
        // window's scale for the editor-scale publisher; secondary
        // windows and garbage values never land.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        assert!(!app.on_scale_factor_changed(None, 2.0));
        assert_eq!(app.editor_content_scale, 2.0);
        assert!(!app.on_scale_factor_changed(Some("other"), 3.0));
        assert_eq!(app.editor_content_scale, 2.0);
        assert!(!app.on_scale_factor_changed(None, f64::NAN));
        assert!(!app.on_scale_factor_changed(None, 0.0));
        assert_eq!(app.editor_content_scale, 2.0);
        app.on_event(&ame_ui::event::AmeEvent::ScaleFactorChanged {
            window_key: None,
            scale_factor: 1.5,
        });
        assert_eq!(app.editor_content_scale, 1.5);
        app.on_event(&ame_ui::event::AmeEvent::ScaleFactorChanged {
            window_key: Some("other".to_owned()),
            scale_factor: 4.0,
        });
        assert_eq!(app.editor_content_scale, 1.5);
    }

    #[test]
    fn notation_key_button_writes_timeline_event_at_playhead_bar() {
        // Batch 478: KEY+ at bar 0 writes a beat-0 event one fifth
        // up from the derived C major (G major) through the core.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.show_notation.set(true);
        app.workspace_screen.set("MIDI".to_owned());
        let core = app.core.clone().expect("headless core must exist");
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1200,
            },
        )
        .unwrap();
        harness.refresh().unwrap();
        let key_up = harness
            .find_button_by_action("notation.key_up")
            .expect("key-up button must paint in the notation header");
        assert!(harness.click_button(key_up).unwrap());
        assert_eq!(harness.app().status.get(), "KEY SIGNATURE G major AT BAR 0");
        let events: serde_json::Value =
            serde_json::from_str(&core.key_signature_events_json()).unwrap();
        assert_eq!(events.as_array().unwrap().len(), 1);
        assert_eq!(events[0]["beat"], 0.0);
        assert_eq!(events[0]["fifths"], 1);
        assert_eq!(events[0]["minor"], false);
    }

    #[test]
    fn notation_repeat_buttons_author_clear_and_undo_sections() {
        // Batch 573: ADD REPEAT authors the cycle range as a
        // persisted section (overlap refused), CLR REPEAT
        // clears all, and both edits undo through core history.
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.show_notation.set(true);
        app.workspace_screen.set("MIDI".to_owned());
        app.cycle_start_beats.set(4.0);
        app.cycle_end_beats.set(12.0);
        let core = app.core.clone().expect("headless core must exist");
        let section_count = |core: &HirariCore| -> usize {
            serde_json::from_str::<Vec<serde_json::Value>>(&core.repeat_sections_json())
                .map(|sections| sections.len())
                .unwrap_or(usize::MAX)
        };
        assert_eq!(section_count(&core), 0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1200,
            },
        )
        .unwrap();
        harness.refresh().unwrap();
        let add_button = harness
            .find_button_by_action("notation.add_repeat_section")
            .expect("add-repeat button must paint in the notation header");
        assert!(harness.click_button(add_button).unwrap());
        assert_eq!(harness.app().status.get(), "REPEAT SECTION ADDED 4-12");
        assert_eq!(section_count(&core), 1);
        let stored: Vec<serde_json::Value> =
            serde_json::from_str(&core.repeat_sections_json()).unwrap();
        assert_eq!(stored[0]["start_beat"], 4.0);
        assert_eq!(stored[0]["end_beat"], 12.0);

        // Same range again: overlap refused, table unchanged.
        harness.refresh().unwrap();
        let add_again = harness
            .find_button_by_action("notation.add_repeat_section")
            .expect("add-repeat button must repaint");
        assert!(harness.click_button(add_again).unwrap());
        assert_eq!(
            section_count(&core),
            1,
            "overlap refusal leaves the table intact"
        );

        harness.refresh().unwrap();
        let clear_button = harness
            .find_button_by_action("notation.clear_repeat_sections")
            .expect("clear-repeat button must paint in the notation header");
        assert!(harness.click_button(clear_button).unwrap());
        assert_eq!(harness.app().status.get(), "REPEAT SECTIONS CLEARED (1)");
        assert_eq!(section_count(&core), 0);

        // One undo restores the clear; the next undoes the add.
        core.undo();
        assert_eq!(section_count(&core), 1, "undo restores the cleared section");
        core.undo();
        assert_eq!(
            section_count(&core),
            0,
            "second undo removes the added section"
        );
    }

    #[test]
    fn browser_column_footer_categories_packs_and_nav() {
        // The full ARRANGE tree needs more stack than the default test
        // thread on Linux (same reason as the centering scenario).
        let handle = std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(browser_column_run)
            .unwrap();
        if let Err(panic) = handle.join() {
            std::panic::resume_unwind(panic);
        }
    }

    #[test]
    fn dialog_launchers_report_while_another_file_dialog_is_open() {
        // The remaining dialog launchers (AUDIO library SCAN button and
        // browser footer `+`, plus the File-menu archive / save-template
        // / MIDI import / MusicXML import arms) already refuse behind
        // the open save dialog or their own pending slot; they must
        // report that refusal like the Save As / project Open / export
        // / video cards' dialog-busy reports instead of dead-clicking
        // quietly (or stacking a picker behind the save dialog), and a
        // launch with no dialog open must still be admitted.
        let dir = std::env::temp_dir();
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.save_dialog_open.set(true);
        app.workspace_screen.set("AUDIO".to_owned());
        let viewport = ame_ui::app::Viewport {
            width: 2200,
            height: 1400,
        };
        let mut harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        ame_ui::platform::test_hooks::set_next_folder_dialog(&dir);
        let scan = harness
            .find_button_by_action("library.scan")
            .expect("AUDIO library SCAN button must paint");
        assert!(harness.click_button(scan).unwrap());
        assert_eq!(
            harness.app().status.get(),
            "LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN",
            "the SCAN button must report the dialog conflict"
        );
        assert!(
            harness.app().pending_library.borrow().is_empty(),
            "the SCAN button must not stack a folder picker behind the save dialog"
        );

        harness.app_mut().status.set(String::new());
        invoke(harness.app_mut(), "library.scan");
        assert_eq!(
            harness.app().status.get(),
            "LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN",
            "the library.scan action must report the dialog conflict"
        );
        assert!(harness.app().pending_library.borrow().is_empty());

        harness.app_mut().status.set(String::new());
        harness.app_mut().workspace_screen.set("ARRANGE".to_owned());
        let _ = harness.refresh();
        let footer = harness
            .find_button_by_action("library.scan")
            .expect("browser footer + must paint on ARRANGE");
        assert!(harness.click_button(footer).unwrap());
        assert_eq!(
            harness.app().status.get(),
            "LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN",
            "the browser footer + must report the dialog conflict"
        );
        assert!(
            harness.app().pending_library.borrow().is_empty(),
            "the browser footer + must not stack a folder picker"
        );

        let app = harness.app_mut();
        app.transport_feedback.set(None);
        app.open_archive_project_dialog();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("ARCHIVE PROJECT: ANOTHER FILE DIALOG IS OPEN"),
        );
        assert!(app.pending_archive.borrow().is_empty());
        app.transport_feedback.set(None);
        app.open_save_template_dialog();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("SAVE AS TEMPLATE: ANOTHER FILE DIALOG IS OPEN"),
        );
        assert!(app.pending_template.borrow().is_empty());
        app.transport_feedback.set(None);
        app.open_midi_import_dialog();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("IMPORT MIDI: ANOTHER FILE DIALOG IS OPEN"),
        );
        assert!(app.pending_midi_import.borrow().is_empty());
        app.transport_feedback.set(None);
        app.open_musicxml_import_dialog();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("IMPORT MUSICXML: ANOTHER FILE DIALOG IS OPEN"),
        );
        assert!(app.pending_musicxml_import.borrow().is_empty());
        assert!(
            app.save_dialog_open.get(),
            "the open dialog session stays owned by the save dialog"
        );

        // With no dialog open the same launcher still admits a launch.
        app.save_dialog_open.set(false);
        ame_ui::platform::test_hooks::set_next_file_dialog(dir.join("hirari-import.mid"));
        app.open_midi_import_dialog();
        assert_eq!(
            app.pending_midi_import.borrow().len(),
            1,
            "a MIDI import dialog must still launch while no other dialog is open"
        );
    }

    fn browser_column_run() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let viewport = ame_ui::app::Viewport {
            width: 2200,
            height: 1400,
        };
        let mut harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();

        // Favorites/Recent are removed (the preview catalog carries no
        // favorite flag or timestamp); Library/Projects remain.
        assert!(
            harness.find_button("Favorites").is_none(),
            "Favorites nav must be removed, not faked"
        );
        assert!(
            harness.find_button("Recent").is_none(),
            "Recent nav must be removed, not faked"
        );
        assert!(
            harness.find_button("Library").is_some(),
            "Library nav must remain"
        );
        assert!(
            harness.find_button("Projects").is_some(),
            "Projects nav must remain"
        );
        // The handler-less footer overflow glyph is gone.
        assert!(
            harness.find_button("•••").is_none(),
            "footer overflow glyph must be removed"
        );
        // Packs are de-styled labels: text paints, no button exists.
        assert!(
            harness.find_button("Luminé Core").is_none(),
            "pack rows must not be buttons"
        );
        let texts = harness_texts(&harness);
        assert!(
            texts.iter().any(|text| text == "Luminé Core"),
            "pack name must still paint as a label: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "Velvet Keys"),
            "pack name must still paint as a label"
        );

        // Sounds tier: a real button setting the same library_query
        // state the AUDIO library filter reads. Activation is pinned
        // through the button's action id (the close_guard overlay
        // precedent): the harness cannot retain layout for this
        // scroll-nested row, so a physical centre-click errors with
        // "missing retained layout node" even though the button
        // paints — the action event is the contract the runtime
        // dispatches, and the row's `on_press` sets the same state.
        assert!(
            harness.find_button("Drums").is_some(),
            "Sounds category row must paint as a button"
        );
        assert!(
            harness
                .find_button_by_action("browser.query.Drums")
                .is_some(),
            "Sounds category button must carry its query action"
        );
        invoke(harness.app_mut(), "browser.query.Drums");
        assert_eq!(harness.app().library_query.get(), "Drums");

        // Devices tier: likewise a query-setting button (the catalog
        // has no device-kind field, so this is the search-box term).
        harness.app_mut().library_query.set(String::new());
        let _ = harness.refresh();
        assert!(
            harness.find_button("Instruments").is_some(),
            "Devices row must paint as a button"
        );
        assert!(
            harness
                .find_button_by_action("browser.query.Instruments")
                .is_some(),
            "Devices button must carry its query action"
        );
        invoke(harness.app_mut(), "browser.query.Instruments");
        assert_eq!(harness.app().library_query.get(), "Instruments");

        // Footer `+`: same folder-pick slot as SCAN, once only while
        // that dialog is pending.
        harness.app_mut().library_query.set(String::new());
        let _ = harness.refresh();
        ame_ui::platform::test_hooks::set_next_folder_dialog(std::env::temp_dir());
        assert!(
            harness.find_button_by_action("library.scan").is_some(),
            "browser footer + must paint on ARRANGE"
        );
        invoke(harness.app_mut(), "library.scan");
        assert_eq!(
            harness.app().pending_library.borrow().len(),
            1,
            "footer + must occupy the pending library dialog slot"
        );
        assert!(dialog_slot_pending(&harness.app().pending_library));
        invoke(harness.app_mut(), "library.scan");
        assert_eq!(
            harness.app().pending_library.borrow().len(),
            1,
            "a second footer + activation must not stack behind the pending dialog"
        );

        // Batch 434 (#131): the real click path is LocalOnly — one
        // click launches exactly one folder dialog through the
        // guarded on_press, and a repeat click while pending does
        // not stack another.
        clear_dialog_slot(&harness.app().pending_library);
        let footer = harness
            .find_button_by_action("library.scan")
            .expect("browser footer + must paint on ARRANGE");
        assert!(harness.click_button(footer).unwrap());
        assert_eq!(
            harness.app().pending_library.borrow().len(),
            1,
            "one click must launch exactly one folder dialog"
        );
        let _ = harness.refresh();
        let footer = harness
            .find_button_by_action("library.scan")
            .expect("browser footer + must repaint on ARRANGE");
        let _ = harness.click_button(footer);
        assert_eq!(
            harness.app().pending_library.borrow().len(),
            1,
            "a second click while pending must not stack another dialog"
        );
    }

    #[test]
    fn native_menus_empty_on_linux_so_no_duplicate_fallback_bar() {
        // Batch 436 (#151/#201): on Linux AmeUI wraps the root view
        // in a menu bar built from native_menus(); Hirari's in-app
        // bar already serves Linux, so the native table must be
        // empty there (and remain the real table elsewhere).
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        #[cfg(target_os = "linux")]
        assert!(
            app.native_menus().is_empty(),
            "Linux must not feed the in-window fallback bar (in-app bar only)"
        );
        #[cfg(not(target_os = "linux"))]
        assert!(
            !app.native_menus().is_empty(),
            "non-Linux platforms keep the real native menu table"
        );
    }

    #[test]
    fn about_modal_shows_version_and_project_and_dismisses() {
        let handle = std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(about_modal_run)
            .unwrap();
        if let Err(panic) = handle.join() {
            std::panic::resume_unwind(panic);
        }
    }
