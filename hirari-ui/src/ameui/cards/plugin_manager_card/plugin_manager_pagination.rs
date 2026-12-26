(|| {

        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        // BLOCKLIST: Plugin Manager registry entries blocked with a
        // reason (clear by path across quarantine + scan-cache +
        // registry), fingerprint scan-cache records (clear by
        // fingerprint, or by path when the record stores none), and
        // orphan quarantine hashes with no catalog row (clear by
        // hash). Re-read at paint like the other cheap diagnostics,
        // so a successful clear removes its own row on the next
        // frame with no cache to bust.
        rows.push(View::Caption("BLOCKLIST".to_owned()));
        let blocklisted_rows: &[BlocklistRow] = blocklisted.as_deref().unwrap_or(&[]);
        let (page_start, page_end) =
            blocklist_page_range(blocklist_page_start(), blocklisted_rows.len());
        for slot in 0..BLOCKLIST_VISIBLE_ROWS {
            match blocklisted_rows.get(page_start + slot) {
                Some(entry) => {
                    let label = blocklist_row_label(entry);
                    let clear_core = self.core.clone();
                    let clear_status = self.status.clone();
                    let clear_feedback = self.transport_feedback.clone();
                    let orphan_hash = entry.orphan_hash;
                    let scan_cache_entry = entry.scan_cache_entry;
                    let clear_fingerprint = entry
                        .scan_cache_fingerprint
                        .map(|fingerprint| fingerprint.to_string());
                    let clear_path = entry.path.clone();
                    let clear_hash = entry.binary_hash.clone();
                    let clear_name = if orphan_hash {
                        short_binary_hash(&entry.binary_hash)
                    } else if entry.name.trim().is_empty() {
                        entry.path.clone()
                    } else {
                        entry.name.clone()
                    };
                    let tooltip = if orphan_hash {
                        format!(
                            "Remove orphan quarantine hash {} (no installed plug-in carries it)",
                            entry.binary_hash
                        )
                    } else if scan_cache_entry {
                        match (entry.scan_cache_reason, &clear_fingerprint) {
                            (Some(reason), Some(fingerprint)) => format!(
                                "Clear scan-cache blacklist entry for {} — \
                                 reason {reason}, fingerprint {fingerprint}",
                                entry.path
                            ),
                            (Some(reason), None) => format!(
                                "Clear blocklist entry for {} — reason {reason} \
                                 (no fingerprint stored)",
                                entry.path
                            ),
                            (None, Some(fingerprint)) => format!(
                                "Clear scan-cache blacklist entry for {} — \
                                 fingerprint {fingerprint}",
                                entry.path
                            ),
                            (None, None) => {
                                format!("Clear blocklist entry for {}", entry.path)
                            }
                        }
                    } else {
                        format!(
                            "Clear blocklist entry for {} — {}",
                            entry.path, entry.reason
                        )
                    };
                    let clear_button = ButtonView::new("CLEAR")
                        .action_id(format!("plugin_manager.blocklist_clear.{slot}"))
                        .tooltip(tooltip)
                        .secondary()
                        .on_press(move |_| {
                            let Some(core) = &clear_core else { return };
                            let response = if orphan_hash {
                                core.clear_quarantine_hash_diagnostic_json(&clear_hash)
                            } else if scan_cache_entry {
                                // By fingerprint when the record carries
                                // one (reaches binaries that are gone);
                                // the combined path clear otherwise.
                                match &clear_fingerprint {
                                    Some(fingerprint) => core
                                        .clear_blacklist_fingerprint_diagnostic_json(fingerprint),
                                    None => core.clear_blocklist_entry_diagnostic_json(&clear_path),
                                }
                            } else {
                                core.clear_blocklist_entry_diagnostic_json(&clear_path)
                            };
                            if diagnostic_ok(&response) {
                                clear_status
                                    .set(format!("PLUGIN BLOCKLIST ENTRY CLEARED · {clear_name}"));
                                clear_feedback.set(None);
                            } else {
                                let message = diagnostic_message(&response)
                                    .unwrap_or_else(|| "the engine clear was refused".to_owned());
                                clear_status.set("PLUGIN BLOCKLIST CLEAR FAILED".to_owned());
                                clear_feedback
                                    .set(Some(format!("Clear blocklist entry failed: {message}")));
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
        rows.push(View::Caption(blocklist_footer(
            &blocklisted,
            page_start,
            page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. A page
        // turn cannot retarget a CLEAR: every paint rebuilds each
        // slot's closure from the row that slot paints in that frame
        // (`blocklisted_rows.get(page_start + slot)` above, capturing
        // that row's exact path/hash/fingerprint and its
        // registry / scan-cache / orphan branch) while the action_id
        // stays slot-based, so pressing CLEAR clears the painted
        // row's captured identity through the matching core API —
        // never an identity recomputed from the slot index at press
        // time, and never the first page's row kept from an earlier
        // frame. A successful clear removes its captured row at the
        // next paint (the snapshot is re-read every frame, so there
        // is no cache to bust), and [`blocklist_page_range`] clamps
        // the stored page when that shrink leaves it past the end.
        let page_tooltip = if blocklisted_rows.is_empty() {
            "No blocklisted plugins".to_owned()
        } else {
            format!(
                "Showing blocklist entries {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                blocklisted_rows.len()
            )
        };
        let previous_target = blocklist_previous_page_start(page_start, blocklisted_rows.len());
        let previous_button = ButtonView::new("PREVIOUS BLOCKLIST")
            .small()
            .secondary()
            .action_id("plugin_manager.blocklist_previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_blocklist_page_start(target);
                }
            });
        let next_target = blocklist_next_page_start(page_start, blocklisted_rows.len());
        let next_button = ButtonView::new("NEXT BLOCKLIST")
            .small()
            .secondary()
            .action_id("plugin_manager.blocklist_next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_blocklist_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        View::Card(vec![View::VStack(rows)])
    
})()
