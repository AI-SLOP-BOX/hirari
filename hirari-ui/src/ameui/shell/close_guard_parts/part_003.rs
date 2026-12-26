
    use super::*;

    fn test_app() -> HirariAmeApp {
        let context = ame_ui::app::StateContext::default();
        create_app(&context, None, None)
    }

    /// Batch 490: saves are async now; pump the harvest until the
    /// request clears (bounded, so a wedged worker fails loudly).
    fn finish_save(app: &HirariAmeApp, core: &HirariCore) {
        for _ in 0..500 {
            if app.save_request.get().is_none() && !core.project_save_active() {
                return;
            }
            app.poll_project_save_harvest(core);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("async save never harvested");
    }

    #[test]
    fn a_mutated_project_guards_close_until_saved() {
        let app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        assert!(!app.project_dirty(), "a fresh project starts clean");
        // Any layout mutation diverges the generation from the baseline.
        core.add_track(0);
        assert!(app.project_dirty(), "a layout mutation must count as dirty");

        // A durable save re-syncs the baseline and the close exits directly.
        let path =
            std::env::temp_dir().join(format!("hirari-close-guard-{}.hirari", std::process::id()));
        assert!(
            core.save_project(path.to_str().unwrap()),
            "offline save must succeed"
        );
        app.mark_project_clean();
        assert!(!app.project_dirty());
        app.request_close();
        assert!(
            !app.close_confirm.get() && app.exit_requested.get(),
            "a clean project must exit without the confirm overlay"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_dirty_project_raises_the_confirm_overlay_and_cancel_keeps_the_app() {
        let app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        core.add_track(0);
        app.request_close();
        assert!(
            app.close_confirm.get() && !app.exit_requested.get(),
            "a dirty close must veto and raise the overlay"
        );
        app.confirm_close_cancel();
        assert!(!app.close_confirm.get() && !app.exit_requested.get());
    }

    #[test]
    fn discard_confirms_the_exit_without_saving() {
        let app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        core.add_track(0);
        app.request_close();
        app.confirm_close_discard();
        assert!(app.exit_requested.get() && !app.close_confirm.get());
    }

    #[test]
    fn overlay_buttons_route_through_action_invoked_events() {
        let mut app = test_app();
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize for this test");
        };
        // The overlay buttons carry only action ids; the single close-guard
        // implementations must fire through on_event — not view-layer
        // closures — so this pins the exact event contract the runtime uses.
        let invoked = |action_id: &str| ame_ui::event::AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        };

        // CANCEL keeps the app open and clears the overlay.
        core.add_track(0);
        app.request_close();
        app.on_event(&invoked("close.cancel"));
        assert!(!app.close_confirm.get() && !app.exit_requested.get());

        // DISCARD exits without saving.
        app.request_close();
        app.on_event(&invoked("close.discard"));
        assert!(app.exit_requested.get() && !app.close_confirm.get());
    }

    fn fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-project-transition-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    fn finish_project_load(app: &HirariAmeApp, core: &hirari_core_bridge::HirariCore) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while app.project_load_request.get().is_some() {
            app.poll_project_load(core);
            assert!(
                std::time::Instant::now() < deadline,
                "project load did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn invoke(app: &mut HirariAmeApp, action_id: &str) {
        app.on_event(&AmeEvent::ActionInvoked {
            target: ame_ui::view::ViewId(0),
            action_id: action_id.to_owned(),
            value: None,
        });
    }

    /// Every painted text/caption in the harness tree, so caption
    /// assertions read what the user sees rather than the
    /// view-build inputs. Delegates to upstream `texts()` (#132),
    /// which also covers SelectableText/TextWeighted/Markdown.
    fn backup_harness_texts(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> Vec<String> {
        harness.texts()
    }

    #[test]
    fn backup_diff_parse_and_caption_name_sections_count_and_failure_code() {
        let diff = parse_backup_diff(
            "{\"ok\":true,\"operation\":\"project_backup_diff\",\"from\":\"backup:1\",\
             \"to\":\"saved_file\",\"generation\":1,\"changed_sections\":[\"tracks\"],\
             \"change_count\":2,\"changes\":[{\"section\":\"tracks\",\"operation\":\"changed\",\
             \"entity_id\":\"1\"}]}",
        );
        assert_eq!(
            backup_diff_caption(&diff),
            "Diff vs saved file: tracks (2 changes)"
        );

        let empty = parse_backup_diff(
            "{\"ok\":true,\"changed_sections\":[],\"change_count\":0,\"changes\":[]}",
        );
        assert_eq!(
            backup_diff_caption(&empty),
            "Diff vs saved file: no sections differ (0 changes)"
        );

        let failed = parse_backup_diff("{\"ok\":false,\"code\":\"backup_corrupt\"}");
        assert_eq!(
            backup_diff_caption(&failed),
            "Diff vs saved file unavailable (backup_corrupt)"
        );
    }

    #[test]
    fn autosave_keeps_tempo_edits_dirty_and_close_save_updates_the_named_file() {
        let dir = fixture_dir();
        let project = dir.join("project.hirari");
        let autosave = dir.join("autosave.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        app.save_to_path(project.to_str().unwrap().to_owned());
        finish_save(&app, &core);
        assert!(!app.project_dirty());
        let original = std::fs::read(&project).unwrap();
        assert!(core.set_tempo(131.0));
        assert!(
            app.project_dirty(),
            "tempo changes must trigger a save prompt"
        );

        app.write_autosave(&core, &autosave);
        finish_save(&app, &core);
        assert!(autosave.is_file());
        assert_eq!(std::fs::read(&project).unwrap(), original);
        invoke(&mut app, "window.close");
        assert!(app.close_confirm.get());
        invoke(&mut app, "close.save");
        finish_save(&app, &core);
        assert!(app.exit_requested.get());
        assert!(!app.project_dirty());
        assert_ne!(std::fs::read(&project).unwrap(), original);
        assert!(core.load_project(project.to_str().unwrap()));
        assert_eq!(core.get_tempo(), 131.0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_dialog_cancel_keeps_edits_and_save_then_open_loads_the_requested_project() {
        let dir = fixture_dir();
        let target = dir.join("open.hirari");
        let save_as = dir.join("working copy");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert!(core.save_project(target.to_str().unwrap()));
        assert_ne!(core.add_audio_track(), 0);
        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(target));
        app.poll_project_dialogs();
        assert!(app.close_confirm.get());

        // Exercise both native file-picker results without opening an OS dialog.
        app.save_dialog_open.set(true);
        push_dialog_outcome(&app.pending_save, DialogOutcome::Cancelled);
        app.poll_project_dialogs();
        assert!(!app.save_dialog_open.get());
        assert!(app.close_confirm.get());
        assert!(app.project_dirty());

        app.save_dialog_open.set(true);
        push_dialog_outcome(&app.pending_save, DialogOutcome::Picked(save_as.clone()));
        app.poll_project_dialogs();
        finish_save(&app, &core);
        finish_project_load(&app, &core);
        assert!(!app.close_confirm.get());
        assert!(!app.project_dirty());
        assert!(!app.exit_requested.get());
        assert!(app.tracks.get().is_empty());
        assert!(core.load_project(save_as.with_extension("hirari").to_str().unwrap()));
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_as_reports_while_another_file_dialog_is_open() {
        let app = test_app();
        app.save_dialog_open.set(true);
        app.request_project_save_as();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("SAVE AS: ANOTHER FILE DIALOG IS OPEN"),
            "a Save As behind the open save dialog must report the conflict"
        );
        assert!(
            !dialog_slot_pending(&app.pending_save),
            "no second save dialog may launch behind the open one"
        );
        assert!(
            app.save_dialog_open.get(),
            "the open dialog session stays owned by the first launch"
        );
    }

    #[test]
    fn two_picked_open_outcomes_on_one_handle_request_one_transition() {
        let dir = fixture_dir();
        let target = dir.join("open.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert!(core.save_project(target.to_str().unwrap()));
        assert_ne!(core.add_audio_track(), 0);
        // Two picks queued on the same (synthetic) handle: the
        // first requests the (dirty-guarded) transition, the rest
        // of that handle's queue is discarded with it.
        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(target.clone()));
        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(target.clone()));
        app.poll_project_dialogs();
        assert!(app.close_confirm.get(), "dirty project must confirm first");
        app.confirm_close_discard();
        finish_project_load(&app, &core);
        assert!(app.tracks.get().is_empty());

        // The second pick must not replay as another open after
        // the load settled.
        app.poll_project_dialogs();
        assert!(!app.close_confirm.get());
        assert!(app.project_load_request.get().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_outcome_waits_undrained_while_the_save_dialog_is_open() {
        let dir = fixture_dir();
        let target = dir.join("open.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert!(core.save_project(target.to_str().unwrap()));
        app.mark_project_clean();
        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(target));

        // Round-10 R8: the open drain is skipped entirely while the
        // save dialog is up — the outcome waits untouched in its
        // handle (no drain, so no requeue bookkeeping) and nothing
        // is consumed under the transition guard.
        app.save_dialog_open.set(true);
        app.poll_project_dialogs();
        assert!(app.save_dialog_open.get());
        assert!(
            !app.close_confirm.get() && app.project_load_request.get().is_none(),
            "the open outcome must wait undrained while the save dialog is open"
        );
        assert!(
            dialog_slot_pending(&app.pending_open),
            "the open handle must still be queued, untouched"
        );
        assert_eq!(app.pending_open.borrow().len(), 1);

        // Once the save dialog closes, the waiting outcome drives
        // the open on the next poll — none lost.
        app.save_dialog_open.set(false);
        app.poll_project_dialogs();
        assert!(
            app.project_load_request.get().is_some(),
            "the waited open outcome must drive the load once the save dialog closes"
        );
        finish_project_load(&app, &core);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_second_open_handle_is_cleared_when_the_first_pick_consumes() {
        let dir = fixture_dir();
        let first = dir.join("first.hirari");
        let second = dir.join("second.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert!(core.save_project(first.to_str().unwrap()));
        assert!(core.save_project(second.to_str().unwrap()));
        app.mark_project_clean();

        // Two launched open dialogs: the first completes now, the
        // second is still pending when the pick consumes.
        let first_handle = FileDialogHandle::new();
        let second_handle = FileDialogHandle::new();
        let second_completion = second_handle.clone();
        store_dialog_handle(&app.pending_open, first_handle.clone());
        store_dialog_handle(&app.pending_open, second_handle);
        first_handle.push(DialogOutcome::Picked(first.clone()));

        app.poll_project_dialogs();
        assert!(
            app.project_load_request.get().is_some(),
            "the first pick must drive its load"
        );
        assert!(
            !dialog_slot_pending(&app.pending_open),
            "consuming a pick clears the ENTIRE slot, pending handles included"
        );
        finish_project_load(&app, &core);

        // The still-pending second dialog completes only now, after
        // the load (its thread pushes into the orphaned handle).
        // It must replay no second transition.
        second_completion.push(DialogOutcome::Picked(second));
        app.poll_project_dialogs();
        assert!(!app.close_confirm.get());
        assert!(
            app.project_load_request.get().is_none(),
            "the orphaned second completion must not start another load"
        );
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first.to_str().unwrap()),
            "the first project stays open"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_second_save_handle_is_cleared_when_the_first_pick_consumes() {
        let dir = fixture_dir();
        let first = dir.join("first copy");
        let second = dir.join("second copy");
        let mut app = test_app();
        app.save_dialog_open.set(true);
        let first_handle = FileDialogHandle::new();
        let second_handle = FileDialogHandle::new();
        let second_completion = second_handle.clone();
        store_dialog_handle(&app.pending_save, first_handle.clone());
        store_dialog_handle(&app.pending_save, second_handle);
        first_handle.push(DialogOutcome::Picked(first.clone()));

        app.poll_project_dialogs();
        finish_save(&app, app.core.as_ref().expect("core"));
        assert!(!app.save_dialog_open.get());
        let first_saved = first.with_extension("hirari");
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first_saved.to_str().unwrap())
        );
        assert!(
            !dialog_slot_pending(&app.pending_save),
            "consuming a save pick clears the ENTIRE slot"
        );

        second_completion.push(DialogOutcome::Picked(second.clone()));
        app.poll_project_dialogs();
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first_saved.to_str().unwrap()),
            "the orphaned second completion must not save elsewhere"
        );
        assert!(!second.with_extension("hirari").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn second_picked_save_outcome_on_one_handle_is_discarded() {
        let dir = fixture_dir();
        let first = dir.join("first copy");
        let second = dir.join("second copy");
        let mut app = test_app();
        app.save_dialog_open.set(true);
        push_dialog_outcome(&app.pending_save, DialogOutcome::Picked(first.clone()));
        push_dialog_outcome(&app.pending_save, DialogOutcome::Picked(second.clone()));
        app.poll_project_dialogs();
        finish_save(&app, app.core.as_ref().expect("core"));
        assert!(!app.save_dialog_open.get());
        let first_saved = first.with_extension("hirari");
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first_saved.to_str().unwrap())
        );

        // The second pick on the same handle was discarded with
        // the first: a later poll must not save there instead.
        app.poll_project_dialogs();
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(first_saved.to_str().unwrap())
        );
        assert!(!second.with_extension("hirari").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_button_launch_defers_to_an_open_save_dialog() {
        let mut app = test_app();
        app.show_genesis.set(false);
        app.save_dialog_open.set(true);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("project.open")
            .expect("open button must paint");
        assert!(harness.click_button(button).unwrap());
        assert!(
            harness.app().pending_open.borrow().is_empty(),
            "the open launch must early-return while the save dialog is open"
        );
    }

    #[test]
    fn open_button_reports_while_another_file_dialog_is_open() {
        // The project-bar Open button already refuses a launch behind
        // the open save dialog; it must report that refusal on the
        // transport feedback line (the Save As / export / video cards'
        // dialog-busy reports' style) instead of dead-clicking quietly,
        // and it must still launch no second dialog behind the open one.
        let mut app = test_app();
        app.show_genesis.set(false);
        app.save_dialog_open.set(true);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("project.open")
            .expect("open button must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("OPEN PROJECT: ANOTHER FILE DIALOG IS OPEN"),
            "a busy Open click must report the dialog conflict"
        );
        assert!(
            harness.app().pending_open.borrow().is_empty(),
            "the open launch must not stack a dialog behind the save dialog"
        );
        assert!(
            harness.app().save_dialog_open.get(),
            "the open dialog session stays owned by the save dialog"
        );
    }

    #[test]
    fn video_load_launch_defers_to_a_pending_video_load() {
        let mut app = test_app();
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        // A video-load dialog is already pending in the slot.
        store_dialog_handle(&app.pending_video_load, FileDialogHandle::new());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let button = harness
            .find_button_by_action("video.load")
            .expect("video load button must paint");
        // Disabled while pending; even if the harness fires the
        // press, the launch guard must append no second handle.
        let _ = harness.click_button(button);
        assert_eq!(
            harness.app().pending_video_load.borrow().len(),
            1,
            "a second video-load launch must not stack behind the pending one"
        );
    }

    #[test]
    fn failed_save_and_export_keep_the_pending_editor_open() {
        let dir = fixture_dir();
        let blocked = dir.join("blocked");
        std::fs::write(&blocked, b"an existing file").unwrap();
        let bad_destination = blocked.join("project.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        let id = core.add_audio_track();
        assert_ne!(id, 0);
        app.project_path
            .replace(Some(bad_destination.to_string_lossy().into_owned()));

        app.stem_export_active.set(true);
        invoke(&mut app, "spotlight.new project");
        assert!(!app.close_confirm.get());
        assert!(app.transport_feedback.get().unwrap().contains("export"));
        app.stem_export_active.set(false);
        invoke(&mut app, "spotlight.new project");
        assert!(app.close_confirm.get());
        invoke(&mut app, "close.save");
        finish_save(&app, &core);
        assert!(app.project_dirty());
        assert!(!app.exit_requested.get());
        assert!(app
            .transport_feedback
            .get()
            .unwrap()
            .contains("Could not save"));
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get()[0].id, id);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovered_project_prompts_for_its_own_save_path() {
        let dir = fixture_dir();
        let recovery = dir.join("recovery.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert_ne!(core.add_audio_track(), 0);
        assert!(core.save_project_autosave(recovery.to_str().unwrap()));
        core.new_project();
        app.mark_project_clean();
        app.recovery_notice = Some(recovery);
        invoke(&mut app, "project.recover");
        finish_project_load(&app, &core);
        assert!(app.project_path.borrow().is_none());
        assert!(app.project_dirty());
        assert_eq!(app.tracks.get().len(), 1);
        app.request_close();
        assert!(app.close_confirm.get());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_async_open_keeps_the_previous_project() {
        let dir = fixture_dir();
        let missing = dir.join("missing.hirari");
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.mark_project_clean();
        app.refresh_arrange_state(&core);
        assert_eq!(app.tracks.get().len(), 1);

        push_dialog_outcome(&app.pending_open, DialogOutcome::Picked(missing));
        app.poll_project_dialogs();
        finish_project_load(&app, &core);

        assert_eq!(app.status.get(), "LOAD FAILED");
        assert!(app.project_path.borrow().is_none());
        assert_eq!(
            app.tracks.get().len(),
            1,
            "previous project must stay intact"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn previews_confirmation_over_the_start_screen() {
        let Ok(output) = std::env::var("HIRARI_PROJECT_CONFIRM_SHOT") else {
            return;
        };
        let mut app = test_app();
        let core = app.core.clone().unwrap();
        assert_ne!(core.add_audio_track(), 0);
        invoke(&mut app, "genesis.template.BLANK");
        assert!(app.show_genesis.get() && app.close_confirm.get());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(harness.find_button("Discard").is_some());
        harness.render_frame_png(Path::new(&output)).unwrap();
    }

    #[test]
    fn previews_project_load_overlay_without_workspace() {
        let Ok(output) = std::env::var("HIRARI_PROJECT_LOAD_SHOT") else {
            return;
        };
        let app = test_app();
        app.project_load_request
            .set(Some((std::path::PathBuf::from("fixture.hirari"), false)));
        app.project_load_progress.set((3, 10));
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("Cancel").is_some(),
            "load overlay foreground must paint its Cancel button"
        );
        harness.render_frame_png(Path::new(&output)).unwrap();
    }

    #[test]
    fn previews_backup_restore_overlay() {
        let Ok(output) = std::env::var("HIRARI_BACKUP_RESTORE_SHOT") else {
            return;
        };
        let app = test_app();
        app.backup_restore_request
            .set(Some((std::path::PathBuf::from("fixture.hirari"), 1)));
        app.backup_restore_progress.set((2, 3));
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("Cancel").is_some(),
            "restore overlay foreground must paint its Cancel button"
        );
        harness.render_frame_png(Path::new(&output)).unwrap();
    }

    #[test]
    fn project_load_guards_canvas_queries() {
        let mut app = test_app();
        let core = app.core.as_ref().expect("headless core must initialize");
        assert_ne!(core.add_audio_track(), 0);
        app.refresh_arrange_state(core);
        assert!(!app.tracks.get().is_empty());

        // Baseline (no load): the arrange overview cursor is
        // unconditional and the arrange a11y list carries the track.
        assert!(app.canvas_cursor("arrange_overview", 0.0, 0.0).is_some());
        assert!(!app.canvas_accessibility_items("arrange").is_empty());
        // Consume the seen-state snapshots once (poll-time now) so
        // later comparisons are stable.
        app.refresh_canvas_scene_revisions();
        let settled_revision = app.canvas_scene_revision("arrange");
        assert!(settled_revision.is_some());

        app.project_load_request
            .set(Some((std::path::PathBuf::from("fixture.hirari"), false)));
        assert_eq!(app.canvas_cursor("arrange_overview", 0.0, 0.0), None);
        assert!(app.canvas_accessibility_items("arrange").is_empty());
        assert_eq!(app.canvas_scene_revision("arrange"), None);
        assert!(app.canvas_scene_dirty("arrange"));

        // The transition guard must not consume seen-state: flip the
        // layout counter while loading and run the poll-time refresh;
        // the revision must stay settled until the first post-load
        // refresh bumps it.
        app.dirty_layout
            .set(app.dirty_layout_seen.get().wrapping_add(1));
        app.refresh_canvas_scene_revisions();
        app.project_load_request.set(None);
        assert_eq!(app.canvas_scene_revision("arrange"), settled_revision);
        app.refresh_canvas_scene_revisions();
        assert_ne!(app.canvas_scene_revision("arrange"), settled_revision);
        assert!(!app.canvas_scene_dirty("arrange"));
        assert!(app.canvas_cursor("arrange_overview", 0.0, 0.0).is_some());
        assert!(!app.canvas_accessibility_items("arrange").is_empty());

        // During a freeze the workspace stays visible (and keeps
        // drawing), but pointer interaction is suspended, so the
        // cursor must not advertise interactive affordances.
        app.freeze_track_name.set(Some("Track 1".to_owned()));
        assert_eq!(app.canvas_cursor("arrange_overview", 0.0, 0.0), None);
        app.freeze_track_name.set(None);
        assert!(app.canvas_cursor("arrange_overview", 0.0, 0.0).is_some());
    }
