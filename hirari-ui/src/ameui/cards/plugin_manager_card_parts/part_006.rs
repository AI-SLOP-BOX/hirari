

    #[test]
    fn parse_effective_roots_and_scan_failures_read_the_snapshot_listings() {
        let snapshot = "{\"ok\":true,\"effective_scan_roots\":[\
            {\"path\":\"/usr/lib/vst3\",\"source\":\"default\"},\
            {\"path\":\"/env/plugins\",\"source\":\"env\"},\
            {\"path\":\"/extra/plugins\",\"source\":\"persisted\"},\
            {\"path\":\"\",\"source\":\"env\"},\
            {\"path\":\"/no-source\"}],\
            \"scan_failures\":[\
            {\"path\":\"/locked\",\"reason\":\"Permission denied (os error 13)\"},\
            {\"path\":\"/bin/Empty.vst3\"},\
            {\"path\":\"\"}]}";
        let roots = parse_effective_scan_roots(snapshot).expect("ok snapshot parses");
        assert_eq!(
            roots,
            vec![
                EffectiveScanRootRow {
                    path: "/usr/lib/vst3".to_owned(),
                    source: "default".to_owned(),
                },
                EffectiveScanRootRow {
                    path: "/env/plugins".to_owned(),
                    source: "env".to_owned(),
                },
                EffectiveScanRootRow {
                    path: "/extra/plugins".to_owned(),
                    source: "persisted".to_owned(),
                },
                EffectiveScanRootRow {
                    path: "/no-source".to_owned(),
                    source: "default".to_owned(),
                },
            ],
            "empty paths skip; a missing source reads as default"
        );
        assert_eq!(effective_root_row_label(&roots[1]), "env · /env/plugins");

        let failures = parse_scan_failures(snapshot).expect("ok snapshot parses");
        assert_eq!(failures.len(), 2, "{failures:?}");
        assert_eq!(failures[0].path, "/locked");
        assert_eq!(failures[0].reason, "Permission denied (os error 13)");
        assert_eq!(failures[1].reason, "scan failed");
        let label = scan_failure_row_label(&failures[0]);
        assert!(label.contains("/locked"), "{label}");
        assert!(label.contains("Permission denied"), "{label}");

        assert_eq!(parse_effective_scan_roots("{\"ok\":false}"), None);
        assert_eq!(parse_scan_failures("not json"), None);
        assert_eq!(
            parse_effective_scan_roots("{\"ok\":true,\"effective_scan_roots\":[]}"),
            Some(Vec::new()),
            "an empty readable listing stays distinct from unavailable"
        );
        assert_eq!(
            parse_scan_failures("{\"ok\":true,\"scan_failures\":[]}"),
            Some(Vec::new())
        );

        assert_eq!(
            effective_roots_footer(&None, 0, 0),
            "Effective scan roots unavailable — engine not ready."
        );
        assert_eq!(
            effective_roots_footer(&Some(Vec::new()), 0, 0),
            "No effective scan roots."
        );
        let overflow_rows: Vec<EffectiveScanRootRow> = roots
            .clone()
            .into_iter()
            .chain(
                (0..EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS + 1).map(|index| EffectiveScanRootRow {
                    path: format!("/extra-{index}"),
                    source: "env".to_owned(),
                }),
            )
            .collect();
        let overflow_total = overflow_rows.len();
        let (page_start, page_end) = effective_roots_page_range(0, overflow_total);
        let overflow = effective_roots_footer(&Some(overflow_rows), page_start, page_end);
        assert!(
            overflow.contains(&format!(
                "Showing effective scan roots 1–{page_end} of {overflow_total}"
            )),
            "{overflow}"
        );

        assert_eq!(
            scan_failures_footer(&None, 0, 0),
            "Scan failures unavailable — engine not ready."
        );
        assert!(
            scan_failures_footer(&Some(Vec::new()), 0, 0).contains("No scan failures"),
            "empty failures read as a clean last scan"
        );
        let failure_rows = vec![
            ScanFailureRow {
                path: "/locked".to_owned(),
                reason: "denied".to_owned(),
            };
            SCAN_FAILURE_VISIBLE_ROWS + 1
        ];
        let failure_total = failure_rows.len();
        let (failure_page_start, failure_page_end) = scan_failures_page_range(0, failure_total);
        let failure_overflow =
            scan_failures_footer(&Some(failure_rows), failure_page_start, failure_page_end);
        assert!(
            failure_overflow.contains(&format!(
                "Showing scan failures 1–{failure_page_end} of {failure_total}"
            )),
            "{failure_overflow}"
        );
    }

    #[test]
    fn effective_roots_page_navigation_matrix() {
        let total = 2 * EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            effective_roots_page_range(0, total),
            (0, EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS)
        );
        assert_eq!(
            effective_roots_next_page_start(0, total),
            Some(EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS)
        );
        assert_eq!(effective_roots_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            effective_roots_page_range(EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS + 2, total),
            (
                EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS,
                2 * EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS
            )
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS;
        assert_eq!(effective_roots_page_range(last, total), (last, total));
        assert_eq!(effective_roots_next_page_start(last, total), None);
        assert_eq!(
            effective_roots_previous_page_start(last, total),
            Some(EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(effective_roots_page_range(usize::MAX, total), (last, total));
        assert_eq!(effective_roots_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(effective_roots_page_range(0, 0), (0, 0));
        assert_eq!(effective_roots_next_page_start(0, 0), None);
        assert_eq!(effective_roots_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(effective_roots_page_range(0, 3), (0, 3));
        assert_eq!(effective_roots_next_page_start(0, 3), None);
        assert_eq!(effective_roots_previous_page_start(0, 3), None);
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = effective_roots_footer(
            &Some(vec![
                EffectiveScanRootRow {
                    path: "/x".to_owned(),
                    source: "env".to_owned(),
                };
                total
            ]),
            last,
            total,
        );
        assert!(
            last_footer.contains(&format!(
                "Showing effective scan roots {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn scan_failures_page_navigation_matrix() {
        let total = 2 * SCAN_FAILURE_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            scan_failures_page_range(0, total),
            (0, SCAN_FAILURE_VISIBLE_ROWS)
        );
        assert_eq!(
            scan_failures_next_page_start(0, total),
            Some(SCAN_FAILURE_VISIBLE_ROWS)
        );
        assert_eq!(scan_failures_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            scan_failures_page_range(SCAN_FAILURE_VISIBLE_ROWS + 2, total),
            (SCAN_FAILURE_VISIBLE_ROWS, 2 * SCAN_FAILURE_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * SCAN_FAILURE_VISIBLE_ROWS;
        assert_eq!(scan_failures_page_range(last, total), (last, total));
        assert_eq!(scan_failures_next_page_start(last, total), None);
        assert_eq!(
            scan_failures_previous_page_start(last, total),
            Some(SCAN_FAILURE_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(scan_failures_page_range(usize::MAX, total), (last, total));
        assert_eq!(scan_failures_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(scan_failures_page_range(0, 0), (0, 0));
        assert_eq!(scan_failures_next_page_start(0, 0), None);
        assert_eq!(scan_failures_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(scan_failures_page_range(0, 3), (0, 3));
        assert_eq!(scan_failures_next_page_start(0, 3), None);
        assert_eq!(scan_failures_previous_page_start(0, 3), None);
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = scan_failures_footer(
            &Some(vec![
                ScanFailureRow {
                    path: "/locked".to_owned(),
                    reason: "denied".to_owned(),
                };
                total
            ]),
            last,
            total,
        );
        assert!(
            last_footer.contains(&format!(
                "Showing scan failures {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn changed_plugins_page_navigation_matrix() {
        let total = 2 * CHANGED_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            changed_plugins_page_range(0, total),
            (0, CHANGED_VISIBLE_ROWS)
        );
        assert_eq!(
            changed_plugins_next_page_start(0, total),
            Some(CHANGED_VISIBLE_ROWS)
        );
        assert_eq!(changed_plugins_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            changed_plugins_page_range(CHANGED_VISIBLE_ROWS + 2, total),
            (CHANGED_VISIBLE_ROWS, 2 * CHANGED_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * CHANGED_VISIBLE_ROWS;
        assert_eq!(changed_plugins_page_range(last, total), (last, total));
        assert_eq!(changed_plugins_next_page_start(last, total), None);
        assert_eq!(
            changed_plugins_previous_page_start(last, total),
            Some(CHANGED_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(changed_plugins_page_range(usize::MAX, total), (last, total));
        assert_eq!(changed_plugins_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(changed_plugins_page_range(0, 0), (0, 0));
        assert_eq!(changed_plugins_next_page_start(0, 0), None);
        assert_eq!(changed_plugins_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(changed_plugins_page_range(0, 3), (0, 3));
        assert_eq!(changed_plugins_next_page_start(0, 3), None);
        assert_eq!(changed_plugins_previous_page_start(0, 3), None);
        // Unavailable reads as empty through the footer.
        assert_eq!(
            changed_footer(&None, 0, 0),
            "Changed plugins unavailable — engine not ready."
        );
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = changed_footer(
            &Some(vec![
                ChangedPluginRow {
                    track_id: 1,
                    slot: 0,
                    path: "/bin/Gain.clap".to_owned(),
                    stored_hash: "a".repeat(64),
                    current_hash: "b".repeat(64),
                    state_applied: false,
                };
                total
            ]),
            last,
            total,
        );
        assert!(
            last_footer.contains(&format!(
                "Showing changed plugins {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn missing_plugins_page_navigation_matrix() {
        let total = 2 * MISSING_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            missing_plugins_page_range(0, total),
            (0, MISSING_VISIBLE_ROWS)
        );
        assert_eq!(
            missing_plugins_next_page_start(0, total),
            Some(MISSING_VISIBLE_ROWS)
        );
        assert_eq!(missing_plugins_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            missing_plugins_page_range(MISSING_VISIBLE_ROWS + 2, total),
            (MISSING_VISIBLE_ROWS, 2 * MISSING_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * MISSING_VISIBLE_ROWS;
        assert_eq!(missing_plugins_page_range(last, total), (last, total));
        assert_eq!(missing_plugins_next_page_start(last, total), None);
        assert_eq!(
            missing_plugins_previous_page_start(last, total),
            Some(MISSING_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(missing_plugins_page_range(usize::MAX, total), (last, total));
        assert_eq!(missing_plugins_page_range(total, total), (last, total));
        // A stale start one page past a shrink-to-one-page listing (a
        // RELINK removing the painted page's last row) falls back to
        // the only page.
        assert_eq!(
            missing_plugins_page_range(MISSING_VISIBLE_ROWS, MISSING_VISIBLE_ROWS),
            (0, MISSING_VISIBLE_ROWS)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(missing_plugins_page_range(0, 0), (0, 0));
        assert_eq!(missing_plugins_next_page_start(0, 0), None);
        assert_eq!(missing_plugins_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(missing_plugins_page_range(0, 3), (0, 3));
        assert_eq!(missing_plugins_next_page_start(0, 3), None);
        assert_eq!(missing_plugins_previous_page_start(0, 3), None);
        // Unavailable reads as empty through the footer.
        assert_eq!(
            missing_footer(&None, 0, 0),
            "Missing plugins unavailable — engine not ready."
        );
        // The slot a RELINK paints on page two is the page's first
        // global row: slot index plus painted page start, which is the
        // identity the closure captures at paint time (the painted
        // row's exact track_id/slot copies), never a slot-index
        // recomputation at press time. The identity-based action_id
        // names that same row, so page two cannot repaint page one's
        // slot-0 identity.
        let rows: Vec<MissingPluginRow> = (0..total)
            .map(|index| MissingPluginRow {
                track_id: 40 + index as u32,
                slot: index as u32,
                path: format!("/gone/Missing{index}.vst3"),
                plugin_id: format!("missing-{index}"),
                binary_hash: String::new(),
                reason: "binary not found".to_owned(),
            })
            .collect();
        let (page_start, _) = missing_plugins_page_range(MISSING_VISIBLE_ROWS, total);
        assert_eq!(rows[page_start].slot, MISSING_VISIBLE_ROWS as u32);
        assert_eq!(
            format!(
                "plugin_manager.relink.{}.{}",
                rows[page_start].track_id, rows[page_start].slot
            ),
            format!(
                "plugin_manager.relink.{}.{}",
                40 + MISSING_VISIBLE_ROWS as u32,
                MISSING_VISIBLE_ROWS
            )
        );
        assert_ne!(
            format!(
                "plugin_manager.relink.{}.{}",
                rows[page_start].track_id, rows[page_start].slot
            ),
            format!(
                "plugin_manager.relink.{}.{}",
                rows[0].track_id, rows[0].slot
            ),
            "page two must not repaint the first page's slot-0 identity"
        );
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = missing_footer(&Some(rows), last, total);
        assert!(
            last_footer.contains(&format!(
                "Showing missing plugins {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn quarantined_plugins_page_navigation_matrix() {
        let total = 2 * QUARANTINE_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            quarantined_plugins_page_range(0, total),
            (0, QUARANTINE_VISIBLE_ROWS)
        );
        assert_eq!(
            quarantined_plugins_next_page_start(0, total),
            Some(QUARANTINE_VISIBLE_ROWS)
        );
        assert_eq!(quarantined_plugins_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            quarantined_plugins_page_range(QUARANTINE_VISIBLE_ROWS + 2, total),
            (QUARANTINE_VISIBLE_ROWS, 2 * QUARANTINE_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * QUARANTINE_VISIBLE_ROWS;
        assert_eq!(quarantined_plugins_page_range(last, total), (last, total));
        assert_eq!(quarantined_plugins_next_page_start(last, total), None);
        assert_eq!(
            quarantined_plugins_previous_page_start(last, total),
            Some(QUARANTINE_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(
            quarantined_plugins_page_range(usize::MAX, total),
            (last, total)
        );
        assert_eq!(quarantined_plugins_page_range(total, total), (last, total));
        // A stale start one page past a listing shrunk to a single
        // page (the painted page's last row was CLEARed while it was
        // painted) falls back to the only page.
        assert_eq!(
            quarantined_plugins_page_range(QUARANTINE_VISIBLE_ROWS, QUARANTINE_VISIBLE_ROWS),
            (0, QUARANTINE_VISIBLE_ROWS)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(quarantined_plugins_page_range(0, 0), (0, 0));
        assert_eq!(quarantined_plugins_next_page_start(0, 0), None);
        assert_eq!(quarantined_plugins_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(quarantined_plugins_page_range(0, 3), (0, 3));
        assert_eq!(quarantined_plugins_next_page_start(0, 3), None);
        assert_eq!(quarantined_plugins_previous_page_start(0, 3), None);
        // Unavailable reads as empty through the footer.
        assert_eq!(
            quarantine_footer(&None, 0, 0),
            "Quarantined plugins unavailable — engine not ready."
        );
        // The slot a CLEAR paints on page two is the page's first
        // global row: slot index plus painted page start, which is
        // the identity the closure captures at paint time (the
        // painted row's exact path), never a slot-index recomputation
        // at press time.
        let rows: Vec<QuarantinedPluginRow> = (0..total)
            .map(|index| QuarantinedPluginRow {
                name: format!("Bad{index}"),
                format: "vst3".to_owned(),
                path: format!("/bin/Quarantined{index}.vst3"),
                binary_hash: String::new(),
                vendor: String::new(),
                version: String::new(),
                architecture: String::new(),
                bitness: 0,
            })
            .collect();
        let (page_start, _) = quarantined_plugins_page_range(QUARANTINE_VISIBLE_ROWS, total);
        assert_eq!(
            rows[page_start].path,
            format!("/bin/Quarantined{QUARANTINE_VISIBLE_ROWS}.vst3")
        );
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = quarantine_footer(&Some(rows), last, total);
        assert!(
            last_footer.contains(&format!(
                "Showing quarantined plugins {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn blocklist_page_navigation_matrix() {
        let total = 2 * BLOCKLIST_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(blocklist_page_range(0, total), (0, BLOCKLIST_VISIBLE_ROWS));
        assert_eq!(
            blocklist_next_page_start(0, total),
            Some(BLOCKLIST_VISIBLE_ROWS)
        );
        assert_eq!(blocklist_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            blocklist_page_range(BLOCKLIST_VISIBLE_ROWS + 2, total),
            (BLOCKLIST_VISIBLE_ROWS, 2 * BLOCKLIST_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * BLOCKLIST_VISIBLE_ROWS;
        assert_eq!(blocklist_page_range(last, total), (last, total));
        assert_eq!(blocklist_next_page_start(last, total), None);
        assert_eq!(
            blocklist_previous_page_start(last, total),
            Some(BLOCKLIST_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(blocklist_page_range(usize::MAX, total), (last, total));
        assert_eq!(blocklist_page_range(total, total), (last, total));
        // A stale start one page past a listing shrunk to a single
        // page (a CLEAR removing the painted page's last row) falls
        // back to the only page.
        assert_eq!(
            blocklist_page_range(BLOCKLIST_VISIBLE_ROWS, BLOCKLIST_VISIBLE_ROWS),
            (0, BLOCKLIST_VISIBLE_ROWS)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(blocklist_page_range(0, 0), (0, 0));
        assert_eq!(blocklist_next_page_start(0, 0), None);
        assert_eq!(blocklist_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(blocklist_page_range(0, 3), (0, 3));
        assert_eq!(blocklist_next_page_start(0, 3), None);
        assert_eq!(blocklist_previous_page_start(0, 3), None);
        // Unavailable reads as empty through the footer.
        assert_eq!(
            blocklist_footer(&None, 0, 0),
            "Blocklist unavailable — engine not ready."
        );
        assert_eq!(
            blocklist_footer(&Some(Vec::new()), 0, 0),
            "No blocklisted plugins, scan-cache entries, or orphan quarantine entries."
        );
        // The slot a CLEAR paints on page two is the page's first
        // global row: slot index plus painted page start, which is
        // the identity the closure captures at paint time (the
        // painted row's exact path/hash/fingerprint and branch),
        // never a slot-index recomputation at press time.
        let rows: Vec<BlocklistRow> = (0..total)
            .map(|index| BlocklistRow {
                name: format!("Bad{index}"),
                path: format!("/bin/Blocklisted{index}.vst3"),
                reason: "scan_crash".to_owned(),
                binary_hash: String::new(),
                vendor: String::new(),
                version: String::new(),
                architecture: String::new(),
                bitness: 0,
                orphan_hash: false,
                scan_cache_entry: false,
                scan_cache_reason: None,
                scan_cache_fingerprint: None,
            })
            .collect();
        let (page_start, _) = blocklist_page_range(BLOCKLIST_VISIBLE_ROWS, total);
        assert_eq!(
            rows[page_start].path,
            format!("/bin/Blocklisted{BLOCKLIST_VISIBLE_ROWS}.vst3")
        );
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = blocklist_footer(&Some(rows), last, total);
        assert!(
            last_footer.contains(&format!(
                "Showing blocklist entries {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn scan_paths_page_navigation_matrix() {
        let total = 2 * SCAN_PATH_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(scan_paths_page_range(0, total), (0, SCAN_PATH_VISIBLE_ROWS));
        assert_eq!(
            scan_paths_next_page_start(0, total),
            Some(SCAN_PATH_VISIBLE_ROWS)
        );
        assert_eq!(scan_paths_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            scan_paths_page_range(SCAN_PATH_VISIBLE_ROWS + 2, total),
            (SCAN_PATH_VISIBLE_ROWS, 2 * SCAN_PATH_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * SCAN_PATH_VISIBLE_ROWS;
        assert_eq!(scan_paths_page_range(last, total), (last, total));
        assert_eq!(scan_paths_next_page_start(last, total), None);
        assert_eq!(
            scan_paths_previous_page_start(last, total),
            Some(SCAN_PATH_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(scan_paths_page_range(usize::MAX, total), (last, total));
        assert_eq!(scan_paths_page_range(total, total), (last, total));
        // A stale start one page past a shrink-to-one-page listing
        // (folders removed while a later page was painted) falls
        // back to the only page.
        assert_eq!(
            scan_paths_page_range(SCAN_PATH_VISIBLE_ROWS, SCAN_PATH_VISIBLE_ROWS),
            (0, SCAN_PATH_VISIBLE_ROWS)
        );
        // Empty listing: empty range and no navigation either way.
        assert_eq!(scan_paths_page_range(0, 0), (0, 0));
        assert_eq!(scan_paths_next_page_start(0, 0), None);
        assert_eq!(scan_paths_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(scan_paths_page_range(0, 3), (0, 3));
        assert_eq!(scan_paths_next_page_start(0, 3), None);
        assert_eq!(scan_paths_previous_page_start(0, 3), None);
        // The slot a REMOVE paints on page two is the page's first
        // global row: slot index plus painted page start, which is
        // the identity the closure captures at paint time.
        let rows: Vec<String> = (0..total).map(|index| format!("/scan-{index}")).collect();
        let (page_start, _) = scan_paths_page_range(SCAN_PATH_VISIBLE_ROWS, total);
        assert_eq!(rows[page_start], format!("/scan-{SCAN_PATH_VISIBLE_ROWS}"));
        // The overflow footer names the painted page, not the first
        // page alone, on later pages too.
        let last_footer = scan_paths_footer(&vec!["/a".to_owned(); total], last, total);
        assert!(
            last_footer.contains(&format!(
                "Showing scan paths {}–{total} of {total}",
                last + 1
            )),
            "{last_footer}"
        );
    }

    #[test]
    fn rescan_report_surfaces_scan_failures_in_feedback() {
        // A diagnostic that lists failures names the first one.
        let report = format_rescan_report(
            "{\"ok\":true,\"plugin_count\":2,\"skipped_count\":1,\"plugins\":[],\
             \"scan_failures\":[{\"path\":\"/locked\",\"reason\":\"Permission denied\"}]}",
        );
        assert!(report.ok);
        assert_eq!(report.scan_failures.len(), 1);
        let feedback = report.feedback.expect("failures produce feedback");
        assert!(feedback.contains("Plugin rescan skipped 1"), "{feedback}");
        assert!(feedback.contains("1 scan failure"), "{feedback}");
        assert!(feedback.contains("/locked"), "{feedback}");
        assert!(feedback.contains("Permission denied"), "{feedback}");

        // Failures with no skipped candidates still surface.
        let only_failures = format_rescan_report(
            "{\"ok\":true,\"plugin_count\":2,\"skipped_count\":0,\"plugins\":[],\
             \"scan_failures\":[{\"path\":\"/locked\",\"reason\":\"Permission denied\"}]}",
        );
        let feedback = only_failures.feedback.expect("failures produce feedback");
        assert!(feedback.contains("/locked"), "{feedback}");
        assert_eq!(only_failures.skipped_count, 0);

        // The snapshot-merge path rebuilds the same feedback shape.
        let merged = rescan_feedback_text(
            1,
            &[ScanFailureRow {
                path: "/bin/Empty.vst3".to_owned(),
                reason: "unreadable or empty binary identity".to_owned(),
            }],
        )
        .expect("failures produce feedback");
        assert!(merged.contains("/bin/Empty.vst3"), "{merged}");
        assert!(
            merged.contains("unreadable or empty binary identity"),
            "{merged}"
        );
    }
