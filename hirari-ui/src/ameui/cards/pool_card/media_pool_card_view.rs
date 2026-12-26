

impl HirariAmeApp {
    pub(crate) fn media_pool_card_view(&self) -> View {
        // MEDIA POOL card (PROJECT page): used/missing visibility for
        // the project's audio files plus the orphan scan. The snapshot
        // is re-read from the core diagnostic at paint (behind the TTL
        // cache above), exactly like the history card's undo-history
        // read — the clip mirror carries no source path, and no poll
        // cell in `mod.rs` is needed. Clicking a pool row selects the
        // file's first clip (the find-source gesture); clicking an
        // orphan only reveals its path on the feedback line — there is
        // deliberately no delete action.
        let project_dir = self
            .project_path
            .borrow()
            .as_deref()
            .map(|path| {
                std::path::Path::new(path)
                    .parent()
                    .map(|parent| parent.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let has_project = self
            .project_path
            .borrow()
            .as_deref()
            .is_some_and(|path| !path.trim().is_empty());
        let snapshot = self
            .core
            .as_ref()
            .and_then(|core| cached_media_pool(core, &project_dir));
        let (rows, orphans) = match &snapshot {
            Some(snapshot) => aggregate_media_pool(
                &snapshot.clips,
                &snapshot.project_files,
                &snapshot.project_dir,
            ),
            None => (Vec::new(), Vec::new()),
        };
        let total_uses: usize = rows.iter().map(|row| row.uses).sum();
        let missing_count = rows.iter().filter(|row| row.missing).count();

        let mut views: Vec<View> = Vec::new();
        views.push(View::HStack(vec![
            icon("audio"),
            View::Text(format!(
                "MEDIA POOL · {} FILE(S) · {} CLIP(S)",
                rows.len(),
                total_uses
            )),
            View::Caption(if missing_count > 0 {
                format!("{missing_count} MISSING")
            } else {
                String::new()
            }),
        ]));
        let selected_clip = self.selected_clip.clone();
        let piano_track = self.piano_track.clone();
        let status = self.status.clone();
        let (file_page_start, file_page_end) =
            pool_page_range(pool_file_page_start(), rows.len(), POOL_VISIBLE_ROWS);
        for slot in 0..POOL_VISIBLE_ROWS {
            match rows.get(file_page_start + slot) {
                Some(row) => {
                    let is_selected =
                        self.selected_clip.get() == Some((row.first_track_id, row.first_clip_id));
                    let label = format!(
                        "{} · ×{} · {}",
                        pool_display_name(&row.path),
                        row.uses,
                        row.track_names.join(", ")
                    );
                    let select_clip = selected_clip.clone();
                    let select_track = piano_track.clone();
                    let select_status = status.clone();
                    let track_id = row.first_track_id;
                    let clip_id = row.first_clip_id;
                    let full_path = row.path.clone();
                    let button = ButtonView::new(label.clone())
                        .action_id(format!("pool.select.{track_id}.{clip_id}"))
                        .tooltip(format!("Select first clip using {}", full_path))
                        .on_press(move |_| {
                            select_track.set(track_id);
                            select_clip.set(Some((track_id, clip_id)));
                            select_status
                                .set(format!("MEDIA POOL · {}", pool_display_name(&full_path)));
                        });
                    let button: View = if is_selected {
                        button.primary().into()
                    } else {
                        button.secondary().into()
                    };
                    views.push(
                        View::HStack(vec![
                            button,
                            View::Caption(if row.missing {
                                "MISSING".to_owned()
                            } else {
                                String::new()
                            }),
                        ])
                        .frame(None, Some(POOL_ROW_HEIGHT)),
                    );
                }
                None => {
                    views.push(
                        View::HStack(vec![
                            View::from(ButtonView::new("").ghost().disabled(true))
                                .with_accessibility_name("Empty pool slot"),
                            View::Caption(String::new()),
                        ])
                        .frame(None, Some(POOL_ROW_HEIGHT)),
                    );
                }
            }
        }
        // Page navigation over the fixed file slots. The row always
        // paints (each button disabled at its end of the listing), so
        // paging changes only slot contents, never the node census.
        let file_page_tooltip = if rows.is_empty() {
            "No files in the media pool".to_owned()
        } else {
            format!(
                "Showing files {}–{} of {} (sorted by path)",
                file_page_start + 1,
                file_page_end,
                rows.len()
            )
        };
        let previous_file_target =
            pool_previous_page_start(file_page_start, rows.len(), POOL_VISIBLE_ROWS);
        let previous_file_button = ButtonView::new("PREVIOUS FILES")
            .small()
            .secondary()
            .action_id("pool.files_previous")
            .tooltip(file_page_tooltip.clone())
            .disabled(previous_file_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_file_target {
                    set_pool_file_page_start(target);
                }
            });
        let next_file_target = pool_next_page_start(file_page_start, rows.len(), POOL_VISIBLE_ROWS);
        let next_file_button = ButtonView::new("NEXT FILES")
            .small()
            .secondary()
            .action_id("pool.files_next")
            .tooltip(file_page_tooltip)
            .disabled(next_file_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_file_target {
                    set_pool_file_page_start(target);
                }
            });
        views.push(View::HStack(vec![
            previous_file_button.into(),
            next_file_button.into(),
        ]));

        views.push(View::Text(format!("ORPHANS · {}", orphans.len())));
        let feedback = self.transport_feedback.clone();
        let (orphan_page_start, orphan_page_end) =
            pool_page_range(pool_orphan_page_start(), orphans.len(), ORPHAN_VISIBLE_ROWS);
        for slot in 0..ORPHAN_VISIBLE_ROWS {
            match orphans.get(orphan_page_start + slot) {
                Some(path) => {
                    let reveal_feedback = feedback.clone();
                    let reveal_path = path.clone();
                    let button = ButtonView::new(pool_display_name(path))
                        .action_id(format!("pool.orphan.{slot}"))
                        .tooltip(format!("Show path of unused file {path}"))
                        .secondary()
                        .on_press(move |_| {
                            reveal_feedback.set(Some(format!(
                                "Orphan file (not used by any clip): {reveal_path}"
                            )));
                        });
                    views.push(
                        View::HStack(vec![button.into(), View::Caption("ORPHAN".to_owned())])
                            .frame(None, Some(POOL_ROW_HEIGHT)),
                    );
                }
                None => {
                    views.push(
                        View::HStack(vec![
                            View::from(ButtonView::new("").ghost().disabled(true))
                                .with_accessibility_name("Empty orphan slot"),
                            View::Caption(String::new()),
                        ])
                        .frame(None, Some(POOL_ROW_HEIGHT)),
                    );
                }
            }
        }
        // Page navigation over the fixed orphan slots, painted like
        // the file navigation above.
        let orphan_page_tooltip = if orphans.is_empty() {
            "No orphan files".to_owned()
        } else {
            format!(
                "Showing orphans {}–{} of {} (in listed order)",
                orphan_page_start + 1,
                orphan_page_end,
                orphans.len()
            )
        };
        let previous_orphan_target =
            pool_previous_page_start(orphan_page_start, orphans.len(), ORPHAN_VISIBLE_ROWS);
        let previous_orphan_button = ButtonView::new("PREVIOUS ORPHANS")
            .small()
            .secondary()
            .action_id("pool.orphans_previous")
            .tooltip(orphan_page_tooltip.clone())
            .disabled(previous_orphan_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_orphan_target {
                    set_pool_orphan_page_start(target);
                }
            });
        let next_orphan_target =
            pool_next_page_start(orphan_page_start, orphans.len(), ORPHAN_VISIBLE_ROWS);
        let next_orphan_button = ButtonView::new("NEXT ORPHANS")
            .small()
            .secondary()
            .action_id("pool.orphans_next")
            .tooltip(orphan_page_tooltip)
            .disabled(next_orphan_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_orphan_target {
                    set_pool_orphan_page_start(target);
                }
            });
        views.push(View::HStack(vec![
            previous_orphan_button.into(),
            next_orphan_button.into(),
        ]));

        // COLLECT MEDIA: copies every referenced existing file into
        // the project folder's Media/ directory and saves the project
        // with Media/ relative paths (core `collect_media_diagnostic_json`
        // owns the copy/verify/rewrite transaction; missing files stay
        // referenced and are named on the feedback line). The saved
        // file is reloaded only when the session is clean and nothing
        // is missing, so unsaved edits are never silently discarded
        // and a project with missing media keeps its live session.
        let collect_core = self.core.clone();
        let collect_project_path = self.project_path.borrow().clone();
        let collect_feedback = self.transport_feedback.clone();
        let collect_status = self.status.clone();
        let collect_baseline = self.dirty_baseline.clone();
        let collect_tracks = self.tracks.clone();
        let collect_selected_clip = self.selected_clip.clone();
        let can_collect = has_project && snapshot.is_some() && self.core.is_some();
        let collect_button = ButtonView::new("COLLECT MEDIA")
            .action_id("pool.collect_media")
            .tooltip(
                "Copy referenced media into the project Media folder and save \
                 the project with Media/ relative paths",
            )
            .secondary()
            .disabled(!can_collect)
            .on_press(move |_| {
                let (Some(core), Some(project_path)) =
                    (&collect_core, collect_project_path.as_deref())
                else {
                    collect_feedback.set(Some(
                        "COLLECT MEDIA unavailable — open a project first.".to_owned(),
                    ));
                    return;
                };
                if project_path.trim().is_empty() {
                    collect_feedback.set(Some(
                        "COLLECT MEDIA unavailable — open a project first.".to_owned(),
                    ));
                    return;
                }
                let response = core.collect_media_diagnostic_json(project_path);
                let Some(outcome) = parse_collect_media(&response) else {
                    collect_status.set("COLLECT MEDIA FAILED".to_owned());
                    collect_feedback.set(Some(format!(
                        "Collect media failed: {}",
                        collect_media_error(&response)
                    )));
                    return;
                };
                let mut feedback = collect_media_feedback(&outcome);
                let dirty = collect_baseline.get() != Some(core.project_state_revision());
                if dirty {
                    feedback.push_str(
                        " Unsaved changes kept — reopen the project to apply Media/ paths.",
                    );
                } else if outcome.missing_count > 0 {
                    feedback.push_str(
                        " Reopen after relinking the missing file(s) to apply Media/ paths.",
                    );
                } else if outcome.saved && core.load_project(project_path) {
                    collect_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                    collect_selected_clip.set(None);
                    feedback.push_str(" Project reloaded with Media/ paths.");
                } else if outcome.saved {
                    feedback.push_str(" Saved — reopen the project to apply Media/ paths.");
                }
                collect_status.set(collect_media_status_line(&outcome));
                collect_feedback.set(Some(feedback));
            });
        views.push(
            View::HStack(vec![collect_button.into(), View::Caption(String::new())])
                .frame(None, Some(POOL_ROW_HEIGHT)),
        );
        let footer = pool_footer_text(
            snapshot.is_some(),
            has_project,
            rows.len(),
            file_page_start,
            file_page_end,
            orphans.len(),
            orphan_page_start,
            orphan_page_end,
        );
        views.push(View::Caption(footer));
        View::Card(vec![View::VStack(views)])
    }
}
