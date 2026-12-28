

impl HirariAmeApp {

    pub(crate) fn plugin_manager_card_view(&self) -> View {

        // PLUGIN MANAGER card (PLUGINS page, trailing after the plugin
        // strip): missing placeholders with per-slot RELINK (stored
        // binary hash, then portable name+format identity for
        // cross-OS builds) plus a RELINK ALL header action,
        // hash-changed plugins as informational captions (their
        // reset action needs a core API decision first), and the
        // catalog's quarantined plugins with CLEAR. Diagnostics are
        // re-read at paint (the MIDI-learn/history pattern, no mirrored
        // app state); only the expensive catalog scan is TTL-cached.
        // The plugin strip's own rows are deliberately unchanged: its
        // per-selected-track rows would need a second gated diagnostics
        // read in a view that paints on every page, and this card
        // already names every missing track/slot.
        let tracks = self.tracks.get();
        let missing: Option<Vec<MissingPluginRow>> = self
            .core
            .as_ref()
            .map(|core| parse_missing_plugins(&core.missing_plugins_json()))
            .unwrap_or(None);
        let changed: Option<Vec<ChangedPluginRow>> = self
            .core
            .as_ref()
            .map(|core| parse_changed_plugins(&core.changed_plugins_json()))
            .unwrap_or(None);
        // The catalog scan is the expensive read, so it is gated to
        // the PLUGINS page (the plugin-strip favorites precedent):
        // describe() builds every card on every page, and an ungated
        // TTL cache would still rescan on pages where this card never
        // paints. Off-page the section reads as an empty (discarded)
        // list; the missing/changed diagnostics above are cheap
        // in-memory reads and stay ungated like the MIDI-learn list.
        let quarantined: Option<Vec<QuarantinedPluginRow>> =
            if self.workspace_screen.get() == "PLUGINS" {
                self.core
                    .as_ref()
                    .map(|core| cached_quarantined_plugins(core))
            } else {
                self.core.as_ref().map(|_| Vec::new())
            };
        // Registry/blocklist snapshot: cheap in-memory reads like
        // the missing/changed diagnostics, but deduped against the
        // quarantined catalog rows above, so it shares their
        // PLUGINS gating (off-page the catalog subset is empty and
        // every blocked row would otherwise look uncatalogued).
        // One registry snapshot feeds the blocklist, the effective
        // scan roots, and the last scan's failures. Fetched after
        // the quarantined catalog read above so a just-completed
        // catalog scan's failures are the ones that paint.
        let snapshot_json: Option<String> = if self.workspace_screen.get() == "PLUGINS" {
            self.core.as_ref().map(|core| core.registry_snapshot_json())
        } else {
            None
        };
        let blocklisted: Option<Vec<BlocklistRow>> = if self.workspace_screen.get() == "PLUGINS" {
            snapshot_json.as_ref().and_then(|snapshot| {
                parse_blocklist_snapshot(snapshot, quarantined.as_deref().unwrap_or(&[]))
            })
        } else {
            self.core.as_ref().map(|_| Vec::new())
        };
        // Effective roots + last-scan failures share the snapshot's
        // PLUGINS gating (off-page views are discarded here).
        let effective_roots: Option<Vec<EffectiveScanRootRow>> =
            if self.workspace_screen.get() == "PLUGINS" {
                snapshot_json
                    .as_deref()
                    .and_then(parse_effective_scan_roots)
            } else {
                self.core.as_ref().map(|_| Vec::new())
            };
        let scan_failures: Option<Vec<ScanFailureRow>> = if self.workspace_screen.get() == "PLUGINS"
        {
            snapshot_json.as_deref().and_then(parse_scan_failures)
        } else {
            self.core.as_ref().map(|_| Vec::new())
        };
        // Persisted extra scan folders, read at paint like the cheap
        // diagnostics (a small JSON read) and gated to PLUGINS with
        // the catalog above: off-page views are discarded here, and
        // the file only needs re-reading where the editor paints.
        let scan_paths: Vec<String> = if self.workspace_screen.get() == "PLUGINS" {
            crate::ui_shared::preferences::load_plugin_scan_paths()
        } else {
            Vec::new()
        };

        let missing_count = missing.as_ref().map_or(0, Vec::len);
        let changed_count = changed.as_ref().map_or(0, Vec::len);
        let quarantined_count = quarantined.as_ref().map_or(0, Vec::len);
        let blocklisted_count = blocklisted.as_ref().map_or(0, Vec::len);

        let mut rows: Vec<View> = Vec::new();
        rows.push(View::HStack(vec![
            icon("effects"),
            View::Text("PLUGIN MANAGER".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
            View::Caption(format!(
                "{missing_count} missing · {changed_count} changed · \
                 {quarantined_count} quarantined · {blocklisted_count} blocklisted"
            ))
            .font_size(12)
            .grow(1),
        ]));

        // Scan-path editor + RESCAN: extra folders persist in
        // preferences and extend the catalog roots after defaults and
        // HIRARI_PLUGIN_PATHS (core `roots_with_extras`); RESCAN forces
        // the catalog entry point now and busts/seeds the TTL cache
        // above from that same response, so the sections below repaint
        // from the fresh scan instead of the stale subset.
        rows.push(View::Caption("SCAN PATHS".to_owned()));
        let draft_state = scan_path_draft();
        let add_status = self.status.clone();
        let add_feedback = self.transport_feedback.clone();
        let submit_status = self.status.clone();
        let submit_feedback = self.transport_feedback.clone();
        let path_field = TextFieldView::new(draft_state, "plugin scan folder path")
            .change_action_id("plugin_manager.scan_path.text")
            .submit_action_id("plugin_manager.scan_path_add")
            .on_change(move |value| set_scan_path_draft(value))
            .on_submit(move || {
                add_scan_path_from_draft(&submit_status, &submit_feedback);
            });
        let add_button = ButtonView::new("ADD")
            .action_id("plugin_manager.scan_path_add")
            .tooltip("Add this folder to the persisted plugin scan paths")
            .secondary()
            .on_press(move |_| {
                add_scan_path_from_draft(&add_status, &add_feedback);
            });
        rows.push(
            View::HStack(vec![View::from(path_field).grow(1), add_button.into()])
                .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
        );
        let rescan_core = self.core.clone();
        let rescan_status = self.status.clone();
        let rescan_feedback = self.transport_feedback.clone();
        let rescan_button = ButtonView::new("RESCAN")
            .action_id("plugin_manager.rescan")
            .tooltip("Rescan plugin folders now and refresh this card")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &rescan_core else { return };
                let mut report = format_rescan_report(&core.rescan_plugins_diagnostic_json());
                // The rescan diagnostic carries counts only; the
                // registry snapshot recorded this scan's failures, so
                // merge them into the feedback when the diagnostic
                // itself listed none.
                if report.ok && report.scan_failures.is_empty() {
                    if let Some(failures) = parse_scan_failures(&core.registry_snapshot_json()) {
                        if !failures.is_empty() {
                            report.feedback = rescan_feedback_text(report.skipped_count, &failures);
                            report.scan_failures = failures;
                        }
                    }
                }
                if report.ok {
                    seed_plugin_manager_catalog(core, report.quarantined.clone());
                } else {
                    invalidate_plugin_manager_catalog(core);
                }
                rescan_status.set(report.status);
                rescan_feedback.set(report.feedback);
            });
        rows.push(
            View::HStack(vec![
                View::Caption(
                    "Extra folders extend the defaults and HIRARI_PLUGIN_PATHS.".to_owned(),
                )
                .font_size(12)
                .grow(1),
                rescan_button.into(),
            ])
            .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
        );
        let (page_start, page_end) =
            scan_paths_page_range(scan_path_page_start(), scan_paths.len());
        for slot in 0..SCAN_PATH_VISIBLE_ROWS {
            if scan_paths.is_empty() {
                break;
            }
            match scan_paths.get(page_start + slot) {
                Some(path) => {
                    let remove_status = self.status.clone();
                    let remove_feedback = self.transport_feedback.clone();
                    let remove_path = path.clone();
                    let remove_button = ButtonView::new("REMOVE")
                        .action_id(format!("plugin_manager.scan_path_remove.{slot}"))
                        .tooltip(format!("Remove scan folder {path}"))
                        .secondary()
                        .on_press(move |_| {
                            remove_scan_path(&remove_path, &remove_status, &remove_feedback);
                        });
                    rows.push(
                        View::HStack(vec![
                            View::Caption(scan_path_row_label(path)),
                            View::Spacer,
                            remove_button.into(),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
                None => {
                    rows.push(
                        View::HStack(vec![View::Caption("—".to_owned())])
                            .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(readable_caption(scan_paths_footer(
            &scan_paths,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. A page
        // turn cannot retarget a REMOVE: every paint rebuilds each
        // slot's closure from the row that slot paints in that frame
        // (`scan_paths.get(page_start + slot)` above, capturing that
        // row's exact path) while the action_id stays slot-based, so
        // pressing REMOVE removes the painted row's captured path —
        // never a path recomputed from the slot index at press time.
        let page_tooltip = if scan_paths.is_empty() {
            "No extra scan folders".to_owned()
        } else {
            format!(
                "Showing scan paths {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                scan_paths.len()
            )
        };
        let previous_target = scan_paths_previous_page_start(page_start, scan_paths.len());
        let previous_button = ButtonView::new("PREVIOUS PATHS")
            .small()
            .secondary()
            .action_id("plugin_manager.scan_paths_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_scan_path_page_start(target);
                }
            });
        let next_target = scan_paths_next_page_start(page_start, scan_paths.len());
        let next_button = ButtonView::new("NEXT PATHS")
            .small()
            .secondary()
            .action_id("plugin_manager.scan_paths_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_scan_path_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        // EFFECTIVE ROOTS: the full root list the scan walks
        // (platform defaults, HIRARI_PLUGIN_PATHS, persisted extras),
        // read-only — only the persisted subset above is editable.
        rows.push(View::Caption("EFFECTIVE ROOTS".to_owned()));
        let effective_root_rows: &[EffectiveScanRootRow] =
            effective_roots.as_deref().unwrap_or(&[]);
        let (page_start, page_end) =
            effective_roots_page_range(effective_scan_root_page_start(), effective_root_rows.len());
        for slot in 0..EFFECTIVE_SCAN_ROOT_VISIBLE_ROWS {
            let label = match effective_root_rows.get(page_start + slot) {
                Some(entry) => effective_root_row_label(entry),
                None => String::new(),
            };
            rows.push(
                View::HStack(vec![View::Caption(label)])
                    .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
            );
        }
        rows.push(readable_caption(effective_roots_footer(
            &effective_roots,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. Paging is
        // view-only: the listing is read-only, so no row action can be
        // retargeted by a page turn.
        let page_tooltip = if effective_root_rows.is_empty() {
            "No effective scan roots".to_owned()
        } else {
            format!(
                "Showing effective scan roots {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                effective_root_rows.len()
            )
        };
        let previous_target =
            effective_roots_previous_page_start(page_start, effective_root_rows.len());
        let previous_button = ButtonView::new("PREVIOUS ROOTS")
            .small()
            .secondary()
            .action_id("plugin_manager.effective_roots_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_effective_scan_root_page_start(target);
                }
            });
        let next_target = effective_roots_next_page_start(page_start, effective_root_rows.len());
        let next_button = ButtonView::new("NEXT ROOTS")
            .small()
            .secondary()
            .action_id("plugin_manager.effective_roots_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_effective_scan_root_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        // SCAN FAILURES: unreadable roots/folders and unreadable-or-
        // empty candidates from the most recent scan, with reasons.
        rows.push(View::Caption("SCAN FAILURES".to_owned()));
        let scan_failure_rows: &[ScanFailureRow] = scan_failures.as_deref().unwrap_or(&[]);
        let (page_start, page_end) =
            scan_failures_page_range(scan_failure_page_start(), scan_failure_rows.len());
        for slot in 0..SCAN_FAILURE_VISIBLE_ROWS {
            let label = match scan_failure_rows.get(page_start + slot) {
                Some(entry) => scan_failure_row_label(entry),
                None => String::new(),
            };
            rows.push(
                View::HStack(vec![View::Caption(label)])
                    .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
            );
        }
        rows.push(readable_caption(scan_failures_footer(
            &scan_failures,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. Paging is
        // view-only: the listing is read-only captions with no per-row
        // action, selection, or closure, so no row target can be
        // retargeted by a page turn.
        let page_tooltip = if scan_failure_rows.is_empty() {
            "No scan failures".to_owned()
        } else {
            format!(
                "Showing scan failures {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                scan_failure_rows.len()
            )
        };
        let previous_target =
            scan_failures_previous_page_start(page_start, scan_failure_rows.len());
        let previous_button = ButtonView::new("PREVIOUS FAILURES")
            .small()
            .secondary()
            .action_id("plugin_manager.scan_failures_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_scan_failure_page_start(target);
                }
            });
        let next_target = scan_failures_next_page_start(page_start, scan_failure_rows.len());
        let next_button = ButtonView::new("NEXT FAILURES")
            .small()
            .secondary()
            .action_id("plugin_manager.scan_failures_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_scan_failure_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        // RELINK ALL paints permanently (like RESCAN above) so the
        // node census never changes between frames; it is disabled
        // while nothing is missing instead of appearing/disappearing.
        let relink_all_core = self.core.clone();
        let relink_all_tracks = self.tracks.clone();
        let relink_all_status = self.status.clone();
        let relink_all_feedback = self.transport_feedback.clone();
        let mut relink_all_button = ButtonView::new("RELINK ALL")
            .action_id("plugin_manager.relink_all")
            .tooltip(
                "Relink every missing plug-in: stored binary hash first, \
                 then portable name+format identity for cross-OS builds",
            )
            .secondary()
            .on_press(move |_| {
                let Some(core) = &relink_all_core else { return };
                let outcome = format_relink_all_outcome(&core.relink_all_missing_plugin_json());
                if outcome.relinked > 0 {
                    relink_all_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                }
                relink_all_status.set(outcome.status);
                relink_all_feedback.set(outcome.feedback);
            });
        if missing_count == 0 {
            relink_all_button = relink_all_button.disabled(true);
        }
        rows.push(
            View::HStack(vec![
                View::Caption("MISSING PLUGINS".to_owned()),
                View::Spacer,
                relink_all_button.into(),
            ])
            .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
        );
        let missing_rows: &[MissingPluginRow] = missing.as_deref().unwrap_or(&[]);
        let (page_start, page_end) =
            missing_plugins_page_range(missing_plugin_page_start(), missing_rows.len());
        for slot in 0..MISSING_VISIBLE_ROWS {
            match missing_rows.get(page_start + slot) {
                Some(entry) => {
                    let track_name = plugin_track_label(&tracks, entry.track_id);
                    let label = missing_row_label(entry, &track_name);
                    let tooltip_identity = if entry.path.trim().is_empty() {
                        entry.plugin_id.clone()
                    } else {
                        entry.path.clone()
                    };
                    let relink_core = self.core.clone();
                    let relink_tracks = self.tracks.clone();
                    let relink_status = self.status.clone();
                    let relink_feedback = self.transport_feedback.clone();
                    let track_id = entry.track_id;
                    let plugin_slot = entry.slot;
                    let relink_button = ButtonView::new("RELINK")
                        .action_id(format!("plugin_manager.relink.{track_id}.{plugin_slot}"))
                        .tooltip(format!(
                            "Relink {tooltip_identity} ({}) by stored binary hash, \
                             then portable name+format identity{}",
                            entry.plugin_id,
                            if entry.reason.trim().is_empty() {
                                String::new()
                            } else {
                                format!(" — {}", entry.reason)
                            }
                        ))
                        .secondary()
                        .on_press(move |_| {
                            let Some(core) = &relink_core else { return };
                            let outcome = format_relink_outcome(
                                &core.relink_missing_plugin_json(track_id, plugin_slot),
                            );
                            if outcome.relinked {
                                relink_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                                relink_status.set(outcome.status);
                                relink_feedback.set(outcome.feedback);
                            } else {
                                relink_status.set(outcome.status);
                                if let Some(feedback) = outcome.feedback {
                                    relink_feedback.set(Some(feedback));
                                }
                            }
                        });
                    rows.push(
                        View::HStack(vec![
                            View::Caption(label),
                            View::Spacer,
                            relink_button.into(),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
                None => {
                    rows.push(
                        View::HStack(vec![View::Caption("—".to_owned())])
                            .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(readable_caption(missing_footer(
            &missing, page_start, page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. A page
        // turn cannot retarget a RELINK: every paint rebuilds each
        // slot's closure from the row that slot paints in that frame
        // (`missing_rows.get(page_start + slot)` above, capturing that
        // row's exact track_id/slot copies) and the action_id stays
        // identity-based (`relink.{track_id}.{slot}`), so pressing
        // RELINK on page two paints and invokes the overflow row's
        // identity — never a track/slot recomputed from the slot index
        // at press time, and never the first page's row kept from an
        // earlier frame (which would repaint the first page's
        // identity action_id in the slot). A successful relink
        // removes its captured row at paint, and
        // [`missing_plugins_page_range`] clamps the stored page when
        // that shrink leaves it past the end.
        let page_tooltip = if missing_rows.is_empty() {
            "No missing plugins".to_owned()
        } else {
            format!(
                "Showing missing plugins {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                missing_rows.len()
            )
        };
        let previous_target = missing_plugins_previous_page_start(page_start, missing_rows.len());
        let previous_button = ButtonView::new("PREVIOUS MISSING")
            .small()
            .secondary()
            .action_id("plugin_manager.missing_plugins_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_missing_plugin_page_start(target);
                }
            });
        let next_target = missing_plugins_next_page_start(page_start, missing_rows.len());
        let next_button = ButtonView::new("NEXT MISSING")
            .small()
            .secondary()
            .action_id("plugin_manager.missing_plugins_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_missing_plugin_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        rows.push(View::Caption("CHANGED PLUGINS".to_owned()));
        let changed_rows: &[ChangedPluginRow] = changed.as_deref().unwrap_or(&[]);
        let (page_start, page_end) =
            changed_plugins_page_range(changed_plugin_page_start(), changed_rows.len());
        for slot in 0..CHANGED_VISIBLE_ROWS {
            let label = match changed_rows.get(page_start + slot) {
                Some(entry) => {
                    let track_name = plugin_track_label(&tracks, entry.track_id);
                    changed_row_label(entry, &track_name)
                }
                None => String::new(),
            };
            rows.push(
                View::HStack(vec![View::Caption(label)])
                    .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
            );
        }
        rows.push(readable_caption(changed_footer(
            &changed, page_start, page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. Paging is
        // view-only: the listing is informational captions with no
        // per-row action, selection, or closure capturing a
        // track/slot or path, so no row target can be retargeted by a
        // page turn — only the rendered rows are swapped to the
        // current page.
        let page_tooltip = if changed_rows.is_empty() {
            "No changed plugins".to_owned()
        } else {
            format!(
                "Showing changed plugins {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                changed_rows.len()
            )
        };
        let previous_target = changed_plugins_previous_page_start(page_start, changed_rows.len());
        let previous_button = ButtonView::new("PREVIOUS CHANGED")
            .small()
            .secondary()
            .action_id("plugin_manager.changed_plugins_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_changed_plugin_page_start(target);
                }
            });
        let next_target = changed_plugins_next_page_start(page_start, changed_rows.len());
        let next_button = ButtonView::new("NEXT CHANGED")
            .small()
            .secondary()
            .action_id("plugin_manager.changed_plugins_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_changed_plugin_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        rows.push(View::Caption("QUARANTINED PLUGINS".to_owned()));
        let quarantined_rows: &[QuarantinedPluginRow] = quarantined.as_deref().unwrap_or(&[]);
        let (page_start, page_end) =
            quarantined_plugins_page_range(quarantined_plugin_page_start(), quarantined_rows.len());
        for slot in 0..QUARANTINE_VISIBLE_ROWS {
            match quarantined_rows.get(page_start + slot) {
                Some(entry) => {
                    let label = quarantine_row_label(entry);
                    let clear_core = self.core.clone();
                    let clear_status = self.status.clone();
                    let clear_feedback = self.transport_feedback.clone();
                    let clear_path = entry.path.clone();
                    let clear_name = if entry.name.trim().is_empty() {
                        entry.path.clone()
                    } else {
                        entry.name.clone()
                    };
                    // Single click, no confirm row: clearing only
                    // re-admits the installed binary (the versions
                    // card's destructive confirm is for file-replacing
                    // restores); a mistaken clear is undone by
                    // quarantining again, and the status line names
                    // what was cleared.
                    let clear_button = ButtonView::new("CLEAR")
                        .action_id(format!("plugin_manager.quarantine_clear.{slot}"))
                        .tooltip(format!("Clear quarantine for {}", entry.path))
                        .secondary()
                        .on_press(move |_| {
                            let Some(core) = &clear_core else { return };
                            let response =
                                core.clear_plugin_quarantine_diagnostic_json(&clear_path);
                            if diagnostic_ok(&response) {
                                note_quarantine_cleared(core, &clear_path);
                                clear_status
                                    .set(format!("PLUGIN QUARANTINE CLEARED · {clear_name}"));
                                clear_feedback.set(None);
                            } else {
                                let message = diagnostic_message(&response)
                                    .unwrap_or_else(|| "the engine clear was refused".to_owned());
                                clear_status.set("PLUGIN QUARANTINE CLEAR FAILED".to_owned());
                                clear_feedback.set(Some(format!(
                                    "Clear plugin quarantine failed: {message}"
                                )));
                            }
                        });
                    rows.push(
                        View::HStack(vec![
                            View::Caption(label),
                            View::Spacer,
                            clear_button.into(),
                        ])
                        .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
                None => {
                    rows.push(
                        View::HStack(vec![View::Caption("—".to_owned())])
                            .frame(None, Some(PLUGIN_MANAGER_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(readable_caption(quarantine_footer(
            &quarantined,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. A page
        // turn cannot retarget a CLEAR: every paint rebuilds each
        // slot's closure from the row that slot paints in that frame
        // (`quarantined_rows.get(page_start + slot)` above, capturing
        // that row's exact path) while the action_id stays slot-based,
        // so pressing CLEAR clears the painted row's captured path —
        // never a path recomputed from the slot index at press time,
        // and never the first page's row kept from an earlier frame.
        // The TTL-cached listing above follows the same rule: a clear
        // removes its captured path from the cache in place, and
        // [`quarantined_plugins_page_range`] clamps the stored page
        // when that shrink leaves it past the end.
        let page_tooltip = if quarantined_rows.is_empty() {
            "No quarantined plugins".to_owned()
        } else {
            format!(
                "Showing quarantined plugins {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                quarantined_rows.len()
            )
        };
        let previous_target =
            quarantined_plugins_previous_page_start(page_start, quarantined_rows.len());
        let previous_button = ButtonView::new("PREVIOUS QUARANTINED")
            .small()
            .secondary()
            .action_id("plugin_manager.quarantined_plugins_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_quarantined_plugin_page_start(target);
                }
            });
        let next_target = quarantined_plugins_next_page_start(page_start, quarantined_rows.len());
        let next_button = ButtonView::new("NEXT QUARANTINED")
            .small()
            .secondary()
            .action_id("plugin_manager.quarantined_plugins_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_quarantined_plugin_page_start(target);
                }
            });
    include!("plugin_manager_pagination.rs")
    }

}
