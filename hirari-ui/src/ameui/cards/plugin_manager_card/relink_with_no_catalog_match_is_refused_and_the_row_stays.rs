

    #[test]
    fn relink_with_no_catalog_match_is_refused_and_the_row_stays() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                if !ensure_plugin_worker_env() {
                    eprintln!(
                        "plugin manager relink test skipped: no \
                         hirari-plugin-host-worker (build it via \
                         scripts/build_plugin_worker.sh or set \
                         HIRARI_PLUGIN_HOST_BIN)"
                    );
                    return;
                }
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("missing");
                let path = directory.join("candidate.hirari");
                let path_text = path.to_string_lossy().into_owned();

                let audio = core.add_audio_track();
                assert_ne!(audio, 0);
                assert!(core.set_track_name(audio, "Plugin Manager Missing Track"));
                let gone_path = "/nonexistent-hirari/NowherePlugin.clap";
                let document = document_with_sandbox_slots(
                    &core,
                    audio,
                    vec![MissingSlotSpec {
                        path: gone_path.to_owned(),
                        plugin_id: "nowhere-plugin".to_owned(),
                        binary_hash: "cd".repeat(32),
                        state_blob: vec![1, 2, 3],
                        gui_state: Vec::new(),
                        parameter_values: vec![0.5],
                        bypassed: true,
                    }],
                );
                document
                    .save_atomic(&path_text)
                    .expect("the missing-slot document must save");
                core.load_project_v2(&path_text)
                    .expect("a project with a vanished plugin must still load");

                let missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(missing.len(), 1, "one placeholder must list: {missing:?}");
                assert_eq!(missing[0].path, gone_path);
                let track_id = missing[0].track_id;
                let plugin_slot = missing[0].slot;
                assert!(
                    core.sandbox_plugin_paths()
                        .iter()
                        .any(|path| path.starts_with("builtin://hirari-missing-plugin-")),
                    "slot must hold the bypassed placeholder: {:?}",
                    core.sandbox_plugin_paths()
                );

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        // Tall enough that the trailing manager card's
                        // rows paint inside the viewport.
                        height: 4000,
                    },
                )
                .unwrap();
                let relink_action = format!("plugin_manager.relink.{track_id}.{plugin_slot}");
                let relink = harness
                    .find_button_by_action(&relink_action)
                    .expect("RELINK button must paint on the missing row");
                let _ = harness.click_button(relink);

                assert_eq!(harness.app().status.get(), "PLUGIN RELINK FAILED");
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Plugin relink failed: relink_no_match · 0 match(es)"),
                    "the refusal must surface the diagnostic code and match count"
                );
                let still_missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(
                    still_missing.len(),
                    1,
                    "a refused relink must leave the placeholder (and its row) in place"
                );
                assert_eq!(still_missing[0].path, gone_path);

                let _ = harness.refresh();
                assert!(
                    harness.find_button_by_action(&relink_action).is_some(),
                    "the RELINK row must still paint after the refusal"
                );

                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// RELINK ALL over a placeholder with no catalog match: the
    /// header action paints, runs the all-missing relink, relays the
    /// per-plugin refusal (code named), and leaves the row in place.
    #[test]
    fn relink_all_with_no_catalog_match_is_refused_and_the_row_stays() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                if !ensure_plugin_worker_env() {
                    eprintln!(
                        "plugin manager relink-all test skipped: no \
                         hirari-plugin-host-worker (build it via \
                         scripts/build_plugin_worker.sh or set \
                         HIRARI_PLUGIN_HOST_BIN)"
                    );
                    return;
                }
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("missing-all");
                let path = directory.join("candidate.hirari");
                let path_text = path.to_string_lossy().into_owned();

                let audio = core.add_audio_track();
                assert_ne!(audio, 0);
                assert!(core.set_track_name(audio, "Plugin Manager Missing Track"));
                let gone_path = "/nonexistent-hirari/NowherePlugin.clap";
                let document = document_with_sandbox_slots(
                    &core,
                    audio,
                    vec![MissingSlotSpec {
                        path: gone_path.to_owned(),
                        plugin_id: "nowhere-plugin".to_owned(),
                        binary_hash: "cd".repeat(32),
                        state_blob: vec![1, 2, 3],
                        gui_state: Vec::new(),
                        parameter_values: vec![0.5],
                        bypassed: true,
                    }],
                );
                document
                    .save_atomic(&path_text)
                    .expect("the missing-slot document must save");
                core.load_project_v2(&path_text)
                    .expect("a project with a vanished plugin must still load");

                let missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(missing.len(), 1, "one placeholder must list: {missing:?}");

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                let relink_all = harness
                    .find_button_by_action("plugin_manager.relink_all")
                    .expect("RELINK ALL button must paint in the missing section header");
                let _ = harness.click_button(relink_all);

                assert_eq!(harness.app().status.get(), "PLUGIN RELINK FAILED");
                let feedback = harness
                    .app()
                    .transport_feedback
                    .get()
                    .expect("the refusal must surface in feedback");
                assert!(
                    feedback.contains("relink_no_match") && feedback.contains("0 match(es)"),
                    "the per-plugin refusal must be relayed: {feedback}"
                );
                let still_missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(
                    still_missing.len(),
                    1,
                    "a refused relink-all must leave the placeholder in place"
                );
                assert_eq!(still_missing[0].path, gone_path);

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.relink_all")
                        .is_some(),
                    "RELINK ALL must still paint after the refusal (stable census)"
                );

                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Serializes the tests in this module that mutate the
    /// process-global `HIRARI_PLUGIN_PATHS` / `HIRARI_CONFIG_DIR`
    /// env vars: without it, a parallel quarantine test can replace
    /// the rescan fixture's scan root mid-scan and the found/skipped
    /// counts assert on another test's fixture.
    fn plugin_manager_env_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::ui_shared::preferences::lock_config_env()
    }

    #[test]
    fn quarantine_clear_removes_the_seeded_catalog_entry() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("quarantine");
                // A fake installed plugin: the catalog scan only needs
                // a `.vst3` path with readable bytes under
                // HIRARI_PLUGIN_PATHS (the core relink fixture idiom).
                let fake = directory.join("QuarantinedFake.vst3");
                std::fs::write(
                    &fake,
                    format!(
                        "hirari fake quarantined plugin {}\n",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos()
                    ),
                )
                .expect("fake plugin must write");
                // The catalog stores canonical paths, so key every
                // comparison on the canonical form of the fake file.
                let fake_text = std::fs::canonicalize(&fake)
                    .expect("fake plugin must canonicalize")
                    .to_string_lossy()
                    .into_owned();
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_quarantine = std::env::var_os("HIRARI_PLUGIN_QUARANTINE_FILE");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var(
                    "HIRARI_PLUGIN_QUARANTINE_FILE",
                    directory
                        .join("quarantined-plugins.txt")
                        .to_string_lossy()
                        .as_ref(),
                );

                let quarantined = core.quarantine_plugin_diagnostic_json(&fake_text);
                assert!(
                    diagnostic_ok(&quarantined),
                    "seeding the quarantine must be accepted: {quarantined}"
                );
                let seeded = parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                let seeded_slot = seeded
                    .iter()
                    .position(|entry| entry.path == fake_text)
                    .unwrap_or_else(|| {
                        panic!("fake plugin must list as quarantined, got {seeded:?}")
                    });
                assert!(seeded_slot < QUARANTINE_VISIBLE_ROWS);

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                let clear_action = format!("plugin_manager.quarantine_clear.{seeded_slot}");
                let clear = harness
                    .find_button_by_action(&clear_action)
                    .expect("CLEAR button must paint on the quarantined row");
                let _ = harness.click_button(clear);

                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    harness.app().status.get(),
                    "PLUGIN QUARANTINE CLEARED · QuarantinedFake"
                );
                let after = parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                assert!(
                    !after.iter().any(|entry| entry.path == fake_text),
                    "the cleared plugin must leave the quarantine list: {after:?}"
                );

                let _ = harness.refresh();
                assert!(
                    harness.find_button_by_action(&clear_action).is_none()
                        || !parse_quarantined_plugins(&core.installed_plugin_catalog_json())
                            .iter()
                            .any(|entry| entry.path == fake_text),
                    "the cleared row must not repaint as quarantined"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_PLUGIN_QUARANTINE_FILE", previous_quarantine);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the quarantined plugin past the first page and
    /// the CLEAR on that page targets the row painted beside it: NEXT
    /// moves the slot window, PREVIOUS returns it, NEXT again paints
    /// the overflow entry in slot 0 (action_id stays slot-based), and
    /// clicking that slot's CLEAR clears exactly that entry — a
    /// closure that recomputed its target from the slot index at
    /// press time, or kept the first page's captured row, would have
    /// cleared the first page's slot-0 entry instead. The paging row
    /// paints on every page (stable node census), as does the
    /// fixed-slot listing after the clear shrinks it to one page.
    #[test]
    fn quarantine_paging_reaches_overflow_and_clear_targets_painted_row() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("quarantine-paging");
                // Fake installed plugins like the single-clear test
                // above: the catalog scan only needs `.vst3` paths
                // with readable bytes under HIRARI_PLUGIN_PATHS.
                let mut fake_texts: Vec<String> = Vec::new();
                for index in 0..QUARANTINE_VISIBLE_ROWS + 1 {
                    let fake = directory.join(format!("PagingQuarantined{index}.vst3"));
                    std::fs::write(
                        &fake,
                        format!(
                            "hirari fake quarantined plugin paging {index} {}\n",
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_nanos()
                        ),
                    )
                    .expect("fake plugin must write");
                    // The catalog stores canonical paths, so key every
                    // comparison on the canonical form of the fake file.
                    fake_texts.push(
                        std::fs::canonicalize(&fake)
                            .expect("fake plugin must canonicalize")
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_quarantine = std::env::var_os("HIRARI_PLUGIN_QUARANTINE_FILE");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var(
                    "HIRARI_PLUGIN_QUARANTINE_FILE",
                    directory
                        .join("quarantined-plugins.txt")
                        .to_string_lossy()
                        .as_ref(),
                );
                set_quarantined_plugin_page_start(0);

                for fake_text in &fake_texts {
                    let quarantined = core.quarantine_plugin_diagnostic_json(fake_text);
                    assert!(
                        diagnostic_ok(&quarantined),
                        "seeding the quarantine must be accepted: {quarantined}"
                    );
                }
                // Derive the targets from the listing itself (catalog
                // order), not from fixture file names: slot 0 of page
                // two paints the entry at global index
                // QUARANTINE_VISIBLE_ROWS, and the first page's slot-0
                // entry is the row a stale slot-based target would hit.
                let seeded = parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                assert!(
                    seeded.len() > QUARANTINE_VISIBLE_ROWS,
                    "seeded fakes must overflow one page: {seeded:?}"
                );
                let target = seeded[QUARANTINE_VISIBLE_ROWS].clone();
                let first_page_path = seeded[0].path.clone();
                let expected_name = if target.name.trim().is_empty() {
                    target.path.clone()
                } else {
                    target.name.clone()
                };

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.transport_feedback.set(None);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                assert_eq!(
                    quarantined_plugin_page_start(),
                    0,
                    "paging starts on the first page"
                );

                let next = harness
                    .find_button_by_action("plugin_manager.quarantined_plugins_next")
                    .expect("NEXT QUARANTINED must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    quarantined_plugin_page_start(),
                    QUARANTINE_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.quarantined_plugins_previous")
                    .expect("PREVIOUS QUARANTINED must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    quarantined_plugin_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                let next = harness
                    .find_button_by_action("plugin_manager.quarantined_plugins_next")
                    .expect("NEXT QUARANTINED must still paint on the first page (stable census)");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land again (bounds={bounds:?})"
                );
                assert_eq!(quarantined_plugin_page_start(), QUARANTINE_VISIBLE_ROWS);

                // Slot 0 now paints the overflow entry. Its CLEAR
                // keeps the slot-based action_id, but the closure
                // captured that painted row's path at paint time.
                let _ = harness.refresh();
                let clear = harness
                    .find_button_by_action("plugin_manager.quarantine_clear.0")
                    .expect("CLEAR must paint in slot 0 on the second page");
                let bounds = harness.button_bounds(clear);
                assert!(
                    matches!(harness.click_button(clear), Ok(true)),
                    "CLEAR click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN QUARANTINE CLEARED · {expected_name}"),
                    "CLEAR must name the entry painted beside it on page two"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                let after = parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                assert!(
                    !after.iter().any(|entry| entry.path == target.path),
                    "only the painted overflow entry is cleared: {after:?}"
                );
                assert!(
                    after.iter().any(|entry| entry.path == first_page_path),
                    "the first page's slot-0 entry stays quarantined \
                     (a slot-index or stale first-page target would \
                     have cleared it): {after:?}"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.quarantined_plugins_next")
                        .is_some(),
                    "NEXT QUARANTINED must still paint after the clear (stable census)"
                );
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.quarantined_plugins_previous")
                        .is_some(),
                    "PREVIOUS QUARANTINED must still paint after the clear (stable census)"
                );

                set_quarantined_plugin_page_start(0);
                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_PLUGIN_QUARANTINE_FILE", previous_quarantine);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }
