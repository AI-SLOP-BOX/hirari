

    /// Paging reaches the blocklist entry past the first page and the
    /// CLEAR on that page targets the row painted beside it: NEXT
    /// moves the slot window, PREVIOUS returns it, NEXT again moves
    /// to the target orphan's page, and clicking that slot's CLEAR
    /// clears exactly that entry — a closure that recomputed its
    /// target from the slot index at press time, or kept the first
    /// page's captured row, would have cleared the first page's
    /// slot-0 entry instead. Seeding uses orphan quarantine rows
    /// through the safe diagnostic only: fake catalog plugins are
    /// quarantined like the quarantine-paging fixture above, their
    /// hashes are captured from the catalog, then the fake files are
    /// deleted so no catalog row carries those hashes (a still-
    /// catalogued quarantined fake is deduped against the
    /// QUARANTINED section and never paints here). The fingerprint
    /// scan-cache store is deliberately not seeded: its only seeding
    /// export is the unsafe record-failure FFI. The target is the
    /// first seeded orphan at or past the first page in the listing
    /// itself, so registry/scan-cache rows ahead of the orphan
    /// segment cannot shift the test onto a row it did not seed.
    #[test]
    fn blocklist_paging_reaches_overflow_and_clear_targets_painted_row() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("blocklist-paging");
                let mut fake_paths: Vec<std::path::PathBuf> = Vec::new();
                let mut fake_texts: Vec<String> = Vec::new();
                for index in 0..BLOCKLIST_VISIBLE_ROWS + 1 {
                    let fake = directory.join(format!("PagingBlocklisted{index}.vst3"));
                    std::fs::write(
                        &fake,
                        format!(
                            "hirari fake blocklisted plugin paging {index} {}\n",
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
                    fake_paths.push(fake);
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
                set_blocklist_page_start(0);

                for fake_text in &fake_texts {
                    let quarantined = core.quarantine_plugin_diagnostic_json(fake_text);
                    assert!(
                        diagnostic_ok(&quarantined),
                        "seeding the quarantine must be accepted: {quarantined}"
                    );
                }
                // Capture the seeded hashes from the catalog while the
                // fakes still exist, then delete the fakes so those
                // hashes have no catalog row and list as orphans.
                let seeded_hashes: Vec<String> =
                    parse_quarantined_plugins(&core.installed_plugin_catalog_json())
                        .iter()
                        .filter(|entry| fake_texts.contains(&entry.path))
                        .map(|entry| entry.binary_hash.clone())
                        .collect();
                assert_eq!(
                    seeded_hashes.len(),
                    BLOCKLIST_VISIBLE_ROWS + 1,
                    "every seeded fake must quarantine with a catalog hash: \
                     {seeded_hashes:?}"
                );
                assert!(
                    seeded_hashes.iter().all(|hash| !hash.is_empty()),
                    "seeded fakes must carry binary hashes: {seeded_hashes:?}"
                );
                for fake in &fake_paths {
                    std::fs::remove_file(fake).expect("fake plugin must delete");
                }

                // The paint-time listing, rebuilt exactly as the card
                // builds it (catalogued subset first, then the
                // snapshot deduped against it).
                let listing = |core: &HirariCore| -> Vec<BlocklistRow> {
                    let catalogued =
                        parse_quarantined_plugins(&core.installed_plugin_catalog_json());
                    parse_blocklist_snapshot(&core.registry_snapshot_json(), &catalogued)
                        .expect("blocklist snapshot parses")
                };
                let rows = listing(&core);
                assert!(
                    rows.len() > BLOCKLIST_VISIBLE_ROWS,
                    "seeded orphans must overflow one page: {rows:?}"
                );
                let seeded_positions: Vec<usize> = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| {
                        entry.orphan_hash && seeded_hashes.contains(&entry.binary_hash)
                    })
                    .map(|(index, _)| index)
                    .collect();
                assert_eq!(
                    seeded_positions.len(),
                    BLOCKLIST_VISIBLE_ROWS + 1,
                    "every seeded hash must list as an orphan row: {rows:?}"
                );
                let target_index = seeded_positions
                    .iter()
                    .copied()
                    .find(|index| *index >= BLOCKLIST_VISIBLE_ROWS)
                    .expect("a seeded orphan must reach past the first page");
                let target = rows[target_index].clone();
                let target_page_start =
                    target_index / BLOCKLIST_VISIBLE_ROWS * BLOCKLIST_VISIBLE_ROWS;
                let target_slot = target_index % BLOCKLIST_VISIBLE_ROWS;
                let expected_name = short_binary_hash(&target.binary_hash);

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
                assert_eq!(blocklist_page_start(), 0, "paging starts on the first page");

                let next = harness
                    .find_button_by_action("plugin_manager.blocklist_next")
                    .expect("NEXT BLOCKLIST must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    blocklist_page_start(),
                    BLOCKLIST_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.blocklist_previous")
                    .expect("PREVIOUS BLOCKLIST must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    blocklist_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                // Move to the page that paints the seeded orphan.
                while blocklist_page_start() < target_page_start {
                    let _ = harness.refresh();
                    let next = harness
                        .find_button_by_action("plugin_manager.blocklist_next")
                        .expect("NEXT BLOCKLIST must paint on the way to the target page");
                    let bounds = harness.button_bounds(next);
                    assert!(
                        matches!(harness.click_button(next), Ok(true)),
                        "NEXT click must land (bounds={bounds:?})"
                    );
                }
                assert_eq!(blocklist_page_start(), target_page_start);

                // The target slot now paints the seeded orphan. Its
                // CLEAR keeps the slot-based action_id, but the
                // closure captured that painted row's hash (and its
                // orphan branch) at paint time.
                let _ = harness.refresh();
                let clear_action = format!("plugin_manager.blocklist_clear.{target_slot}");
                let clear = harness
                    .find_button_by_action(&clear_action)
                    .expect("CLEAR must paint in the target slot on the target page");
                let bounds = harness.button_bounds(clear);
                assert!(
                    matches!(harness.click_button(clear), Ok(true)),
                    "CLEAR click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN BLOCKLIST ENTRY CLEARED · {expected_name}"),
                    "CLEAR must name the entry painted beside it"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                let after = listing(&core);
                assert!(
                    !after.iter().any(|entry| {
                        entry.orphan_hash && entry.binary_hash == target.binary_hash
                    }),
                    "only the painted orphan entry is cleared: {after:?}"
                );
                assert!(
                    after.iter().any(|entry| {
                        entry.orphan_hash
                            && entry.binary_hash != target.binary_hash
                            && seeded_hashes.contains(&entry.binary_hash)
                    }),
                    "the other seeded orphans stay listed: {after:?}"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.blocklist_next")
                        .is_some(),
                    "NEXT BLOCKLIST must still paint after the clear (stable census)"
                );
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.blocklist_previous")
                        .is_some(),
                    "PREVIOUS BLOCKLIST must still paint after the clear (stable census)"
                );

                // Remove the remaining seeded hashes from the
                // process-wide quarantine store (the target's second
                // clear is a no-op success) while the quarantine-file
                // env override still points at this fixture.
                for hash in &seeded_hashes {
                    let cleared = core.clear_quarantine_hash_diagnostic_json(hash);
                    assert!(
                        diagnostic_ok(&cleared),
                        "seeded orphan cleanup must succeed: {cleared}"
                    );
                }

                set_blocklist_page_start(0);
                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                restore_env_var("HIRARI_PLUGIN_QUARANTINE_FILE", previous_quarantine);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the missing placeholder past the first page and
    /// the RELINK on that page targets the row painted beside it: NEXT
    /// moves the slot window, PREVIOUS returns it, NEXT again paints
    /// the overflow placeholder in slot 0, and clicking that slot's
    /// RELINK relinks exactly that placeholder — a closure that
    /// recomputed its target from the slot index at press time, or
    /// kept the first page's captured row, would have relinked (and
    /// refused, for lack of a catalog match) the first page's slot 0
    /// instead. Seeding mirrors the core relink-by-hash fixture: the
    /// real fixture binary is copied to an isolated moved folder, its
    /// catalog hash is read back, the first page's slots store a
    /// nowhere hash, and the overflow slot stores the moved copy's
    /// hash under a bogus path, so only the overflow slot can relink.
    /// Gates on the sandbox fixture + worker like the core relink
    /// test and skips when either is absent.
    #[test]
    fn missing_paging_reaches_overflow_and_relink_targets_painted_row() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                if !ensure_plugin_worker_env() {
                    eprintln!(
                        "plugin manager missing-paging test skipped: no \
                         hirari-plugin-host-worker (build it via \
                         scripts/build_plugin_worker.sh or set \
                         HIRARI_PLUGIN_HOST_BIN)"
                    );
                    return;
                }
                let Some(fixture_path) = std::env::var_os("HIRARI_CLAP_FIXTURE")
                    .or_else(|| std::env::var_os("HIRARI_VST3_FIXTURE"))
                    .map(std::path::PathBuf::from)
                    .filter(|path| path.is_file())
                else {
                    eprintln!(
                        "plugin manager missing-paging test skipped: no \
                         HIRARI_CLAP_FIXTURE/HIRARI_VST3_FIXTURE"
                    );
                    return;
                };
                let _env_guard = plugin_manager_env_lock();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = unique_temp_dir("missing-paging");
                let path = directory.join("candidate.hirari");
                let path_text = path.to_string_lossy().into_owned();
                let extension = fixture_path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or("clap")
                    .to_owned();
                let is_minimal_gain_clap = extension.eq_ignore_ascii_case("clap");

                let audio = core.add_audio_track();
                assert_ne!(audio, 0);
                assert!(core.set_track_name(audio, "Plugin Manager Missing Track"));

                // The core relink-by-hash fixture: a copy of the real
                // binary under an isolated moved folder, found by the
                // catalog under HIRARI_PLUGIN_PATHS.
                let moved_dir = directory.join("moved-plugins");
                std::fs::create_dir_all(&moved_dir).expect("moved plugin dir must create");
                let moved_path = moved_dir.join(format!("RenamedGain.{extension}"));
                std::fs::copy(&fixture_path, &moved_path)
                    .expect("fixture plugin must copy to the moved path");
                let moved_string = moved_path.to_string_lossy().into_owned();
                let expected_new_path = std::fs::canonicalize(&moved_path)
                    .expect("moved fixture must canonicalize")
                    .to_string_lossy()
                    .into_owned();
                let previous_paths = std::env::var_os("HIRARI_PLUGIN_PATHS");
                std::env::set_var("HIRARI_PLUGIN_PATHS", moved_dir.to_string_lossy().as_ref());
                if !core.add_sandboxed_plugin(audio, &moved_string) {
                    eprintln!(
                        "plugin manager missing-paging test skipped: \
                         fixture not admittable in this environment"
                    );
                    restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                    let _ = std::fs::remove_dir_all(&directory);
                    return;
                }
                if is_minimal_gain_clap {
                    let _ = core.set_plugin_parameter(audio, 0, 401, 0.75);
                }
                let captured_state = core.sandbox_plugin_state(audio, 0);

                // The moved copy's catalog hash is the overflow slot's
                // stored identity; the first page's slots store a
                // nowhere hash with no catalog match.
                let catalog: serde_json::Value =
                    serde_json::from_str(&core.installed_plugin_catalog_json())
                        .expect("catalog must parse");
                let moved_hash = catalog
                    .get("plugins")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|plugins| {
                        plugins.iter().find(|plugin| {
                            plugin
                                .get("path")
                                .and_then(serde_json::Value::as_str)
                                .is_some_and(|path| {
                                    path == expected_new_path || path == moved_string
                                })
                        })
                    })
                    .and_then(|plugin| {
                        plugin
                            .get("binary_hash")
                            .and_then(serde_json::Value::as_str)
                    })
                    .filter(|hash| !hash.is_empty())
                    .unwrap_or_else(|| {
                        panic!("moved fixture must list in the catalog with a hash: {catalog}")
                    })
                    .to_owned();

                let mut specs: Vec<MissingSlotSpec> = (0..MISSING_VISIBLE_ROWS)
                    .map(|index| MissingSlotSpec {
                        path: format!("/nonexistent-hirari/NowherePlugin{index}.{extension}"),
                        plugin_id: "nowhere-plugin".to_owned(),
                        binary_hash: "cd".repeat(32),
                        state_blob: vec![1, 2, 3],
                        gui_state: Vec::new(),
                        parameter_values: vec![0.5],
                        bypassed: true,
                    })
                    .collect();
                specs.push(MissingSlotSpec {
                    path: format!("/nonexistent-hirari/OldPluginLocation.{extension}"),
                    plugin_id: "old-plugin".to_owned(),
                    binary_hash: moved_hash.clone(),
                    state_blob: captured_state.clone(),
                    gui_state: Vec::new(),
                    parameter_values: if is_minimal_gain_clap {
                        vec![0.75]
                    } else {
                        Vec::new()
                    },
                    bypassed: false,
                });
                let document = document_with_sandbox_slots(&core, audio, specs);
                document
                    .save_atomic(&path_text)
                    .expect("the missing-slot document must save");
                core.load_project_v2(&path_text)
                    .expect("a project with vanished plugins must still load");

                // Derive the targets from the listing itself, not from
                // fixture order assumptions: slot 0 of page two paints
                // the entry at global index MISSING_VISIBLE_ROWS, and
                // the first page's slot-0 entry is the row a stale
                // slot-based target would hit.
                let missing =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(
                    missing.len(),
                    MISSING_VISIBLE_ROWS + 1,
                    "seeded placeholders must overflow one page: {missing:?}"
                );
                let target = missing[MISSING_VISIBLE_ROWS].clone();
                assert_eq!(
                    target.slot, MISSING_VISIBLE_ROWS as u32,
                    "the overflow row must be the seeded overflow slot: {target:?}"
                );
                assert_eq!(target.binary_hash, moved_hash);
                let first_page_path = missing[0].path.clone();
                let first_page_action = format!(
                    "plugin_manager.relink.{}.{}",
                    missing[0].track_id, missing[0].slot
                );
                let target_action =
                    format!("plugin_manager.relink.{}.{}", target.track_id, target.slot);
                set_missing_plugin_page_start(0);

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
                    missing_plugin_page_start(),
                    0,
                    "paging starts on the first page"
                );

                let next = harness
                    .find_button_by_action("plugin_manager.missing_plugins_next")
                    .expect("NEXT MISSING must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    missing_plugin_page_start(),
                    MISSING_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("plugin_manager.missing_plugins_previous")
                    .expect("PREVIOUS MISSING must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    missing_plugin_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );

                let _ = harness.refresh();
                let next = harness
                    .find_button_by_action("plugin_manager.missing_plugins_next")
                    .expect("NEXT MISSING must still paint on the first page (stable census)");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land again (bounds={bounds:?})"
                );
                assert_eq!(missing_plugin_page_start(), MISSING_VISIBLE_ROWS);

                // Slot 0 now paints the overflow placeholder. Its
                // RELINK keeps the identity-based action_id, but the
                // closure captured that painted row's track_id/slot at
                // paint time; the first page's identity must not
                // repaint in the slot.
                let _ = harness.refresh();
                let relink = harness
                    .find_button_by_action(&target_action)
                    .expect("RELINK must paint for the overflow row on page two");
                assert!(
                    harness.find_button_by_action(&first_page_action).is_none(),
                    "the first page's RELINK identity must not paint on page two"
                );
                let bounds = harness.button_bounds(relink);
                assert!(
                    matches!(harness.click_button(relink), Ok(true)),
                    "RELINK click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    format!("PLUGIN RELINKED · {expected_new_path}"),
                    "RELINK must name the catalog binary swapped into the painted overflow slot"
                );
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback.is_none()
                        || feedback
                            .as_deref()
                            .is_some_and(|text| text.contains("state was rejected")),
                    "a clean or state-rejected relink feedback is honest: {feedback:?}"
                );
                let after =
                    parse_missing_plugins(&core.missing_plugins_json()).expect("missing parses");
                assert_eq!(
                    after.len(),
                    MISSING_VISIBLE_ROWS,
                    "only the painted overflow placeholder is relinked: {after:?}"
                );
                assert!(
                    !after
                        .iter()
                        .any(|entry| entry.track_id == target.track_id
                            && entry.slot == target.slot),
                    "the overflow placeholder must leave the missing list: {after:?}"
                );
                assert!(
                    after.iter().any(|entry| entry.path == first_page_path),
                    "the first page's slot-0 placeholder stays missing \
                     (a slot-index or stale first-page target would \
                     have refused against it): {after:?}"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.missing_plugins_next")
                        .is_some(),
                    "NEXT MISSING must still paint after the relink (stable census)"
                );
                assert!(
                    harness
                        .find_button_by_action("plugin_manager.missing_plugins_previous")
                        .is_some(),
                    "PREVIOUS MISSING must still paint after the relink (stable census)"
                );

                set_missing_plugin_page_start(0);
                restore_env_var("HIRARI_PLUGIN_PATHS", previous_paths);
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn empty_manager_paints_no_relink_or_clear_actions() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert_eq!(
                    parse_missing_plugins(&core.missing_plugins_json()),
                    Some(Vec::new())
                );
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
                    harness
                        .find_button_by_action("plugin_manager.relink.0.0")
                        .is_none(),
                    "no missing rows may paint RELINK actions"
                );
                // Quarantine state is machine-global catalog data, so
                // only assert the missing side here: a quarantined
                // entry installed on the test machine would paint a
                // legitimate CLEAR row.
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn rescan_report_names_counts_and_seeds_the_quarantined_subset() {
        let report = format_rescan_report(
            "{\"ok\":true,\"plugin_count\":3,\"skipped_count\":1,\"plugins\":[\
             {\"name\":\"Bad\",\"format\":\"vst3\",\"path\":\"/bin/Bad.vst3\",\
             \"quarantined\":true}]}",
        );
        assert!(report.ok);
        assert_eq!(report.status, "PLUGINS RESCANNED · 3 found");
        assert_eq!(
            report.feedback.as_deref(),
            Some("Plugin rescan skipped 1 unreadable or invalid entry")
        );
        assert_eq!(report.quarantined.len(), 1);
        assert_eq!(report.quarantined[0].path, "/bin/Bad.vst3");

        let clean = format_rescan_report(
            "{\"ok\":true,\"plugin_count\":0,\"skipped_count\":0,\"plugins\":[]}",
        );
        assert!(clean.ok);
        assert_eq!(clean.status, "PLUGINS RESCANNED · 0 found");
        assert_eq!(clean.feedback, None);

        let refused = format_rescan_report("{\"ok\":false,\"code\":\"rescan_failed\"}");
        assert!(!refused.ok);
        assert_eq!(refused.status, "PLUGIN RESCAN FAILED");
        assert_eq!(
            refused.feedback.as_deref(),
            Some("Plugin rescan failed: rescan_failed")
        );
        assert_eq!(
            format_rescan_report("not json").status,
            "PLUGIN RESCAN FAILED"
        );

        assert!(scan_paths_footer(&[], 0, 0).starts_with("No extra scan folders"));
        assert!(scan_paths_footer(&["/a".to_owned()], 0, 1).contains("1 extra scan folder"));
        let overflow_paths = vec!["/a".to_owned(); SCAN_PATH_VISIBLE_ROWS + 1];
        let (overflow_start, overflow_end) = scan_paths_page_range(0, overflow_paths.len());
        let overflow = scan_paths_footer(&overflow_paths, overflow_start, overflow_end);
        assert!(
            overflow.contains(&format!(
                "Showing scan paths {}–{} of {}",
                overflow_start + 1,
                overflow_end,
                overflow_paths.len()
            )),
            "{overflow}"
        );
    }
