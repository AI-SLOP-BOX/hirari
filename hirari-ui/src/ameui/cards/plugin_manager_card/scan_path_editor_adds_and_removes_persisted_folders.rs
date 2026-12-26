

    #[test]
    fn scan_path_editor_adds_and_removes_persisted_folders() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let config_dir = unique_temp_dir("scanpath-config");
                let target_dir = unique_temp_dir("scanpath-target");
                let target = target_dir.to_string_lossy().into_owned();
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);
                set_scan_path_draft(String::new());

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let _ = app.core.clone().expect("headless core must exist");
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

                assert!(
                    harness.find_text_field("plugin scan folder path").is_some(),
                    "the scan-path editor field must paint"
                );
                assert!(harness
                    .type_text_in_field("plugin scan folder path", &target)
                    .unwrap());
                let add = harness
                    .find_button_by_action("plugin_manager.scan_path_add")
                    .expect("ADD button must paint beside the scan-path field");
                let _ = harness.click_button(add);

                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN SCAN PATH ADDED · {target}")
                );
                assert_eq!(
                    crate::ui_shared::preferences::load_plugin_scan_paths(),
                    vec![target.clone()],
                    "the added folder must persist in preferences"
                );

                let _ = harness.refresh();
                let remove = harness
                    .find_button_by_action("plugin_manager.scan_path_remove.0")
                    .expect("REMOVE must paint on the persisted folder row");
                let _ = harness.click_button(remove);
                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN SCAN PATH REMOVED · {target}")
                );
                assert!(
                    crate::ui_shared::preferences::load_plugin_scan_paths().is_empty(),
                    "REMOVE must persist the empty list"
                );

                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&config_dir);
                let _ = std::fs::remove_dir_all(&target_dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the scan folder past the first page and the
    /// REMOVE on that page targets the row painted beside it: NEXT
    /// moves the slot window, PREVIOUS returns it, NEXT again paints
    /// the overflow folder in slot 0 (action_id stays slot-based),
    /// and clicking that slot's REMOVE removes exactly that folder —
    /// a closure that recomputed its target from the slot index at
    /// press time, or kept the first page's captured row, would have
    /// removed the first folder instead. The paging row paints on
    /// every page (stable node census).
    #[test]
    fn scan_paths_paging_reaches_overflow_and_remove_targets_painted_row() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let directory = unique_temp_dir("scanpath-paging");
                let seeded: Vec<String> = (0..SCAN_PATH_VISIBLE_ROWS + 1)
                    .map(|index| {
                        let folder = directory.join(format!("folder-{index}"));
                        std::fs::create_dir_all(&folder).expect("scan folder fixture must create");
                        folder.to_string_lossy().into_owned()
                    })
                    .collect();
                let config_dir = unique_temp_dir("scanpath-paging-config");
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);
                set_scan_path_page_start(0);
                crate::ui_shared::preferences::store_plugin_scan_paths(&seeded)
                    .expect("seeded scan paths must store");
                assert_eq!(
                    crate::ui_shared::preferences::load_plugin_scan_paths(),
                    seeded,
                    "the seeded folders must persist in listed order"
                );

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let _ = app.core.clone().expect("headless core must exist");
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
                assert_eq!(scan_path_page_start(), 0, "paging starts on the first page");

                let next = harness
                    .find_button_by_action("plugin_manager.scan_paths_next")
                    .expect("NEXT PATHS must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    scan_path_page_start(),
                    SCAN_PATH_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.scan_paths_previous")
                    .expect("PREVIOUS PATHS must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    scan_path_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                let next = harness
                    .find_button_by_action("plugin_manager.scan_paths_next")
                    .expect("NEXT PATHS must still paint on the first page (stable census)");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land again (bounds={bounds:?})"
                );
                assert_eq!(scan_path_page_start(), SCAN_PATH_VISIBLE_ROWS);

                // Slot 0 now paints the overflow folder. Its REMOVE
                // keeps the slot-based action_id, but the closure
                // captured that painted row's path at paint time.
                let _ = harness.refresh();
                let remove = harness
                    .find_button_by_action("plugin_manager.scan_path_remove.0")
                    .expect("REMOVE must paint in slot 0 on the second page");
                let bounds = harness.button_bounds(remove);
                assert!(
                    matches!(harness.click_button(remove), Ok(true)),
                    "REMOVE click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    format!(
                        "PLUGIN SCAN PATH REMOVED · {}",
                        seeded[SCAN_PATH_VISIBLE_ROWS]
                    ),
                    "REMOVE must name the folder painted beside it on page two"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    crate::ui_shared::preferences::load_plugin_scan_paths(),
                    seeded[..SCAN_PATH_VISIBLE_ROWS].to_vec(),
                    "only the painted overflow folder is removed; the first page stays intact"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.scan_paths_next")
                        .is_some(),
                    "NEXT PATHS must still paint after the removal (stable census)"
                );
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.scan_paths_previous")
                        .is_some(),
                    "PREVIOUS PATHS must still paint after the removal (stable census)"
                );

                set_scan_path_page_start(0);
                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&config_dir);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn rescan_button_invokes_the_catalog_scan_and_reports_counts() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let directory = unique_temp_dir("rescan");
                std::fs::write(
                    directory.join("RescanFake.vst3"),
                    b"hirari fake plugin bytes for the rescan test\n",
                )
                .expect("fake plugin must write");
                std::fs::write(directory.join("RescanEmpty.vst3"), b"")
                    .expect("empty fixture must write");
                let config_dir = unique_temp_dir("rescan-config");
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let _ = app.core.clone().expect("headless core must exist");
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

                let rescan = harness
                    .find_button_by_action("plugin_manager.rescan")
                    .expect("RESCAN button must paint in the manager card");
                let _ = harness.click_button(rescan);

                let status = harness.app().status.get();
                assert!(
                    status.starts_with("PLUGINS RESCANNED · ") && status.ends_with(" found"),
                    "RESCAN must name the found count: {status}"
                );
                assert!(
                    !status.ends_with("· 0 found"),
                    "the fixture plugin must be found: {status}"
                );
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|message| message.contains("skipped")),
                    "the empty fixture bundle must surface as skipped: {feedback:?}"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&directory);
                let _ = std::fs::remove_dir_all(&config_dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn rescan_feedback_names_the_empty_fixture_as_a_scan_failure() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let directory = unique_temp_dir("rescan-failure");
                std::fs::write(directory.join("FailureEmpty.vst3"), b"")
                    .expect("empty fixture must write");
                let config_dir = unique_temp_dir("rescan-failure-config");
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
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

                // The effective-roots + failure listings paint from
                // the registry snapshot after the paint-time catalog
                // scan recorded the empty fixture as a failure.
                let snapshot = core.registry_snapshot_json();
                let failures = parse_scan_failures(&snapshot).expect("snapshot parses");
                assert!(
                    failures
                        .iter()
                        .any(|failure| failure.path.ends_with("FailureEmpty.vst3")),
                    "the empty fixture must list as a scan failure: {failures:?}"
                );
                let roots = parse_effective_scan_roots(&snapshot).expect("snapshot parses");
                assert!(
                    roots.iter().any(
                        |root| root.source == "env" && root.path == directory.to_string_lossy()
                    ),
                    "the env root must list with its source: {roots:?}"
                );

                let rescan = harness
                    .find_button_by_action("plugin_manager.rescan")
                    .expect("RESCAN button must paint in the manager card");
                let _ = harness.click_button(rescan);

                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|message| message.contains("scan failure")
                            && message.contains("FailureEmpty.vst3")),
                    "RESCAN feedback must name the failure: {feedback:?}"
                );

                // The new fixed sections paint and survive a refresh
                // (stable node census).
                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.rescan")
                        .is_some(),
                    "the card must still paint after the failure refresh"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&directory);
                let _ = std::fs::remove_dir_all(&config_dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the scan failure past the first page: NEXT
    /// moves the slot window, PREVIOUS returns it, and the paging
    /// row paints on both pages (stable node census). The listing
    /// is view-only captions with no per-row action, so a page turn
    /// has no row target to retarget.
    #[test]
    fn scan_failures_paging_reaches_failures_beyond_the_first_page() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let directory = unique_temp_dir("scan-failure-paging");
                for index in 0..SCAN_FAILURE_VISIBLE_ROWS + 1 {
                    std::fs::write(directory.join(format!("PagingEmpty{index}.vst3")), b"")
                        .expect("empty fixture must write");
                }
                let config_dir = unique_temp_dir("scan-failure-paging-config");
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let previous_config = std::env::var_os("HIRARI_CONFIG_DIR");
                std::env::set_var("HIRARI_PLUGIN_PATHS", directory.to_string_lossy().as_ref());
                std::env::set_var("HIRARI_CONFIG_DIR", &config_dir);
                set_scan_failure_page_start(0);

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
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

                // The paint-time catalog scan records every empty
                // candidate as a failure (the rescan-failure
                // precedent above), so the listing overflows one
                // page and NEXT is enabled.
                let failures =
                    parse_scan_failures(&core.registry_snapshot_json()).expect("snapshot parses");
                assert!(
                    failures.len() > SCAN_FAILURE_VISIBLE_ROWS,
                    "empty fixtures must overflow one page: {failures:?}"
                );
                assert_eq!(
                    scan_failure_page_start(),
                    0,
                    "paging starts on the first page"
                );

                let next = harness
                    .find_button_by_action("plugin_manager.scan_failures_next")
                    .expect("NEXT FAILURES must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    scan_failure_page_start(),
                    SCAN_FAILURE_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.scan_failures_previous")
                    .expect("PREVIOUS FAILURES must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    scan_failure_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.scan_failures_next")
                        .is_some(),
                    "NEXT FAILURES must still paint on the first page (stable census)"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_CONFIG_DIR", previous_config);
                let _ = std::fs::remove_dir_all(&directory);
                let _ = std::fs::remove_dir_all(&config_dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the changed plugin past the first page: NEXT
    /// moves the slot window, PREVIOUS returns it, and the paging
    /// row paints on both pages (stable node census). The listing
    /// is view-only informational captions with no per-row action,
    /// selection, or closure capturing a track/slot or path, so a
    /// page turn has no row target to retarget — only the rendered
    /// rows swap to the current page. Seeding needs a real
    /// admittable binary (a changed entry is a stored hash that no
    /// longer matches the binary at the stored path), so the test
    /// gates on the sandbox fixture + worker like the core
    /// changed-hash test and skips when either is absent.
    #[test]
    fn changed_plugins_paging_reaches_entries_beyond_the_first_page() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                if !ensure_plugin_worker_env() {
                    eprintln!(
                        "plugin manager changed-paging test skipped: no \
                         hirari-plugin-host-worker (build it via \
                         scripts/build_plugin_worker.sh or set \
                         HIRARI_PLUGIN_HOST_BIN)"
                    );
                    return;
                }
                let Some(fixture_path) = std::env::var_os("HIRARI_CLAP_FIXTURE")
                    .or_else(|| std::env::var_os("HIRARI_VST3_FIXTURE"))
                    .map(|path| std::path::PathBuf::from(path))
                    .filter(|path| path.is_file())
                else {
                    eprintln!(
                        "plugin manager changed-paging test skipped: no \
                         HIRARI_CLAP_FIXTURE/HIRARI_VST3_FIXTURE"
                    );
                    return;
                };
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("changed-paging");
                let path = directory.join("candidate.hirari");
                let path_text = path.to_string_lossy().into_owned();
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                let fixture_parent = fixture_path
                    .parent()
                    .map(|parent| parent.to_string_lossy().into_owned())
                    .unwrap_or_default();
                std::env::set_var("HIRARI_PLUGIN_PATHS", &fixture_parent);
                set_changed_plugin_page_start(0);

                let audio = core.add_audio_track();
                assert_ne!(audio, 0);
                assert!(core.set_track_name(audio, "Plugin Manager Changed Track"));
                let fixture_string = fixture_path.to_string_lossy().into_owned();
                if !core.add_sandboxed_plugin(audio, &fixture_string) {
                    eprintln!(
                        "plugin manager changed-paging test skipped: \
                         fixture not admittable in this environment"
                    );
                    restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                    let _ = std::fs::remove_dir_all(&directory);
                    return;
                }
                let is_minimal_gain_clap = fixture_path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("clap"));
                if is_minimal_gain_clap {
                    let _ = core.set_plugin_parameter(audio, 0, 401, 0.75);
                }
                let captured_state = core.sandbox_plugin_state(audio, 0);
                let tampered_hash = "00".repeat(32);
                // Identical sandbox paths collapse into one loaded slot,
                // so seed each slot from its own copy of the fixture
                // binary (same content, hence the same current hash).
                fn copy_fixture(source: &std::path::Path, dest: &std::path::Path) {
                    if source.is_dir() {
                        std::fs::create_dir_all(dest).unwrap();
                        for entry in std::fs::read_dir(source).unwrap() {
                            let entry = entry.unwrap();
                            copy_fixture(&entry.path(), &dest.join(entry.file_name()));
                        }
                    } else {
                        std::fs::copy(source, dest).unwrap();
                    }
                }
                let slot_paths: Vec<String> = (0..CHANGED_VISIBLE_ROWS + 1)
                    .map(|index| {
                        let stem = fixture_path
                            .file_stem()
                            .map(|stem| stem.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "fixture".to_owned());
                        let extension = fixture_path
                            .extension()
                            .map(|ext| ext.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let copy_name = if extension.is_empty() {
                            format!("{stem}-{index}")
                        } else {
                            format!("{stem}-{index}.{extension}")
                        };
                        let copy_path = directory.join(copy_name);
                        copy_fixture(&fixture_path, &copy_path);
                        copy_path.to_string_lossy().into_owned()
                    })
                    .collect();
                // The copies must be inside a scanned root for the
                // loader to rate them changed instead of missing.
                let scan_roots = std::env::join_paths([
                    directory.as_path(),
                    std::path::Path::new(&fixture_parent),
                ])
                .unwrap_or_default();
                std::env::set_var("HIRARI_PLUGIN_PATHS", scan_roots);
                let specs: Vec<MissingSlotSpec> = (0..CHANGED_VISIBLE_ROWS + 1)
                    .map(|index| MissingSlotSpec {
                        path: slot_paths[index].clone(),
                        plugin_id: "gain".to_owned(),
                        binary_hash: tampered_hash.clone(),
                        state_blob: captured_state.clone(),
                        gui_state: Vec::new(),
                        parameter_values: if is_minimal_gain_clap {
                            vec![0.75]
                        } else {
                            Vec::new()
                        },
                        bypassed: false,
                    })
                    .collect();
                let document = document_with_sandbox_slots(&core, audio, specs);
                document
                    .save_atomic(&path_text)
                    .expect("the changed-slot document must save");
                core.load_project_v2(&path_text)
                    .expect("a changed binary must not block the load");

                // Every tampered slot lists as changed, so the
                // listing overflows one page and NEXT is enabled.
                let changed = parse_changed_plugins(&core.changed_plugins_json())
                    .expect("changed diagnostic parses");
                assert!(
                    changed.len() > CHANGED_VISIBLE_ROWS,
                    "tampered slots must overflow one page: {changed:?}"
                );
                assert!(
                    changed
                        .iter()
                        .all(|entry| entry.stored_hash == tampered_hash),
                    "every seeded slot must list with the stored hash: {changed:?}"
                );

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
                assert_eq!(
                    changed_plugin_page_start(),
                    0,
                    "paging starts on the first page"
                );

                let next = harness
                    .find_button_by_action("plugin_manager.changed_plugins_next")
                    .expect("NEXT CHANGED must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    changed_plugin_page_start(),
                    CHANGED_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.changed_plugins_previous")
                    .expect("PREVIOUS CHANGED must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    changed_plugin_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.changed_plugins_next")
                        .is_some(),
                    "NEXT CHANGED must still paint on the first page (stable census)"
                );

                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }
