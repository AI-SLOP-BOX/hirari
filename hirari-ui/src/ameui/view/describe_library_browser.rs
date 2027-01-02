(|| {

        let search_state = self.library_query.clone();
        let library_search = TextFieldView::new(library_filter.clone(), "Search sounds")
            .leading_icon("search")
            .change_action_id("library.search")
            .submit_action_id("library.search")
            .on_change(move |value| {
                search_state.set(value);
            });
        let mut library_rows: Vec<(ame_ui::view::StableKey, View)> = Vec::new();
        let mut visible_library_assets = 0usize;
        for asset in library_assets.iter().filter(|asset| {
            library_filter.is_empty() || asset.name.to_lowercase().contains(&library_filter)
        }) {
            visible_library_assets += 1;
            let play_core = self.core.clone();
            let play_path = asset.path.clone();
            let play_status = self.status.clone();
            let play_name = asset.name.clone();
            let play_button = ButtonView::new("PLAY")
                .action_id(format!("library.preview.{}", asset.id))
                .secondary()
                .tooltip("Preview this sound")
                .on_press(move |_| {
                    if let Some(core) = &play_core {
                        // Async decode: the file is decoded off the UI
                        // thread and poll_engine triggers the one-shot
                        // preview when the decode completes.
                        let generation = core.preview_audio_file_async(&play_path);
                        play_status.set(format!("PREVIEWING {play_name} · GEN {generation}"));
                    }
                });
            let import_core = self.core.clone();
            let import_path = asset.path.clone();
            let import_track = self.piano_track.clone();
            let import_playhead = self.playhead_beats.clone();
            let import_status = self.status.clone();
            let import_ticket_slot = self.library_ticket.clone();
            let import_button = ButtonView::new("IMPORT")
                .action_id(format!("library.import.{}", asset.id))
                .secondary()
                .tooltip("Import into the selected track at the playhead")
                .disabled(!import_target_selected)
                .on_press(move |_| {
                    if let Some(core) = &import_core {
                        let track_id = import_track.get();
                        if track_id == 0 {
                            return;
                        }
                        let ticket = core.queue_region_import_at_beat(
                            track_id,
                            &import_path,
                            import_playhead.get(),
                        );
                        if ticket == 0 {
                            import_status.set("IMPORT FAILED".to_owned());
                        } else {
                            *import_ticket_slot
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner()) =
                                Some((ticket, import_path.clone(), track_id));
                            import_status.set("IMPORTING: Audio".to_owned());
                        }
                    }
                });
            library_rows.push((
                ame_ui::view::StableKey::from(asset.id),
                View::HStack(vec![
                    icon("library"),
                    View::Text(asset.name.clone()),
                    View::Caption(format!(
                        "{} Hz · {} bytes",
                        asset.sample_rate as u32, asset.size_bytes
                    )),
                    play_button.into(),
                    import_button.into(),
                ]),
            ));
        }
        let library_clear: Option<View> = if library_filter.trim().is_empty() {
            None
        } else {
            let clear_state = self.library_query.clone();
            let clear_status = self.status.clone();
            Some(
                ButtonView::new("CLEAR")
                    .action_id("library.clear")
                    .secondary()
                    .on_press(move |_| {
                        clear_state.set(String::new());
                        clear_status.set("LIBRARY SEARCH CLEARED".to_owned());
                    })
                    .into(),
            )
        };
        let mut library_header = vec![
            icon("library"),
            View::Text("AUDIO LIBRARY".to_owned())
                .font_size(13)
                .weight(ame_ui::view::TextWeight::Bold),
            scan_button.into(),
            library_search.into(),
        ];
        if let Some(clear) = library_clear {
            library_header.push(clear);
        }
        let mut library_children = vec![View::HStack(library_header)];
        if visible_library_assets == 0 {
            library_children.push(readable_caption(if library_filter.trim().is_empty() {
                "No sounds yet — press SCAN to add a folder to the library.".to_owned()
            } else {
                format!(
                    "No sounds match \"{}\" — CLEAR to reset",
                    self.library_query.get().trim()
                )
            }));
        }
        // Variable-height virtual list: large sound folders stay
        // scrollable without laying out every row up front. With no
        // assets the empty-state caption above is the whole card.
        if visible_library_assets > 0 {
            library_children.push(
                View::virtual_list_variable_height(140, 32, 4, library_rows)
                    .scrollbar(ame_ui::view::ScrollbarVisibility::Never),
            );
        }
        let library_card = View::Card(library_children);
        if active_screen == "AUDIO" {
            // Right under the waveform and audio tools instead of at
            // the very bottom of the page: browsing sounds is the
            // primary AUDIO workspace job when no clip is selected.
            let index = 3.min(page_views.len());
            page_views.insert(index, library_card);
        }
        if active_screen == "ARRANGE" {
            let route_button = |label: &'static str, screen: &'static str, glyph: &'static str| {
                let page = self.workspace_screen.clone();
                let button = ButtonView::new(label)
                    .content(View::HStack(vec![
                        icons::sized_icon(glyph, 16),
                        View::Text(label.to_owned()),
                    ]))
                    .small()
                    .on_press(move |_| page.set(screen.to_owned()))
                    .ghost();
                let button: View = if label == "Library" {
                    View::CardStyled {
                        children: vec![button.ghost().into()],
                        padding: Some(1),
                        spacing: Some(0),
                        hover_color: Some("#3B354E".to_owned()),
                        hover_border_color: Some("#514768".to_owned()),
                        hover_duration_ms: Some(180),
                        hover_easing: Some(ame_ui::view::Easing::EaseOutCubic),
                        hover_elevation: Some(2.0),
                        hover_strength: Some(0.12),
                        hover_scale: None,
                        background_color: Some("#302B40".to_owned()),
                        border_color: Some("#48405D".to_owned()),
                        radius: Some(7.0),
                        border: Some(true),
                        border_width: None,
                        corner_smoothing: Some(0.4),
                        shadows: None,
                    }
                    .into()
                } else {
                    button.into()
                };
                button.frame(None, Some(30))
            };
            let browser_search_state = self.library_query.clone();
            let browser_search = TextFieldView::new(self.library_query.get(), "Search…")
                .leading_icon("search")
                .change_action_id("browser.search")
                .submit_action_id("browser.search")
                .on_change(move |value| browser_search_state.set(value));
            let search_input: View = browser_search.into();
            let mut search_layers = vec![search_input];
            if !self.library_query.get().is_empty() {
                let clear_query = self.library_query.clone();
                let clear_status = self.status.clone();
                let clear: View = ButtonView::new("Clear search")
                    .content(
                        View::Center(vec![View::Text("×".to_owned()).font_size(16)])
                            .frame(Some(24), Some(24)),
                    )
                    .action_id("browser.search.clear")
                    .small()
                    .ghost()
                    .tooltip("Clear search")
                    .on_press(move |_| {
                        clear_query.set(String::new());
                        clear_status.set("LIBRARY SEARCH CLEARED".to_owned());
                    })
                    .into();
                search_layers.push(View::Positioned {
                    top: Some(6),
                    right: Some(5),
                    bottom: None,
                    left: None,
                    child: Box::new(clear),
                });
            }
            let browser_search_row = View::ZStack(search_layers).frame(None, Some(36));
            // Favorites/Recent are removed, not faked: the catalog the
            // AUDIO library reads (`preview_audio_catalog_json` ->
            // `parse_preview_catalog`) carries only
            // id/name/path/size/sample_rate/frames/loaded/content_hash
            // per asset — no favorite flag and no added/mtime timestamp
            // (the `tags`/`set_favorite` search in core's separate
            // `LibraryOrchestrator` never reaches this JSON, and its
            // scan leaves `tags` empty). Both rows previously routed
            // to the same unfiltered AUDIO page as Library, so keeping
            // the distinction would lie. Library and Projects stay:
            // they route to two genuinely different pages.
            let browser_nav = [("Library", "library"), ("Projects", "project")]
                .into_iter()
                .filter(|(label, _)| {
                    library_filter.is_empty()
                        || label.to_ascii_lowercase().contains(&library_filter)
                })
                .map(|(label, glyph)| {
                    route_button(
                        label,
                        if label == "Projects" {
                            "PROJECT"
                        } else {
                            "AUDIO"
                        },
                        glyph,
                    )
                })
                .collect::<Vec<_>>();
            // Widths are resolved before the rows below so each label can be
            // elided to the space the (clamped) browser column actually has.
            // Focus mode is a real distraction-free desk: no browser, no
            // inspector and no bottom dock, so the timeline gets the whole
            // window instead of just hiding the command palette.
            let focus = self.focus_mode.get();
            let (browser_width, center_width, inspector_width) = if focus {
                (0, content_width, 0)
            } else {
                self.arrange_desk_widths()
            };
            // Category/device rows are search shortcuts, not a separate
            // catalog tier: per asset the preview catalog carries only
            // id/name/path/size/sample_rate/frames/loaded/content_hash
            // — no category, device-kind, pack, favorite or timestamp
            // field — and the library filter is name-contains-query
            // over `LibraryAsset::name` (see the AUDIO library rows).
            // A row click therefore sets `library_query` to the full
            // row term, exactly what typing that term in the browser
            // search field does (search box included), rather than
            // pretending a typed category/device filter exists.
            let browser_row_query = self.library_query.clone();
            let browser_row = |label: &str, glyph: &str, indent: bool| {
                let indent_width = if indent { 11 } else { 0 };
                // Room left for the 12pt label inside the frosted panel:
                // 6px panel padding on both sides, the 16px icon, and the
                // HStack's default 10px gaps around it. The label is
                // widget-ellipsized to this pixel budget inside its
                // fixed 21px frame (batch 458: the batch-437 trial was
                // reverted on AmeUI #202 — ellipsis paint truncated far
                // below the layout width — which upstream fixed in
                // #203, picked up by the batch-457 pin bump).
                let overhead = 12 + indent_width + 16 + 20;
                let label_width = browser_width.saturating_sub(overhead).max(1);
                let query_state = browser_row_query.clone();
                let term = label.to_owned();
                let button: View = ButtonView::new(term.clone())
                    .content(View::HStack(vec![
                        View::Spacer.frame(Some(indent_width), None),
                        icons::sized_icon(glyph, 16),
                        View::Text(term.clone())
                            .font_size(12)
                            .max_lines(1)
                            .text_overflow(ame_ui::view::TextOverflow::Ellipsis)
                            .frame(Some(label_width), None),
                    ]))
                    .action_id(format!("browser.query.{term}"))
                    .small()
                    .ghost()
                    .on_press(move |_| query_state.set(term.clone()))
                    .into();
                button.frame(None, Some(28))
            };
            let browser_group = |label: &str, glyph: &str| {
                View::HStack(vec![
                    icons::sized_icon(glyph, 15),
                    View::Text(label.to_owned()).font_size(10),
                    View::Spacer,
                    icons::sized_icon("chevron_down", 10),
                ])
                .frame(None, Some(23))
            };
            let mut browser_any_match = !browser_nav.is_empty();
            let mut browser_items = vec![
                browser_search_row,
                View::Stack {
                    axis: ame_ui::view::StackAxis::Vertical,
                    spacing: 1,
                    children: browser_nav,
                },
                // The reference library leaves a deliberate breathing band
                // before its sound categories instead of packing every row
                // into the search and navigation stack.
                View::Spacer.frame(None, Some(16)),
                ame_ui::view::Divider(),
                browser_group("Sounds", "audio"),
            ];
            for label in [
                "Drums",
                "Bass",
                "Keys",
                "Synths",
                "Guitars",
                "Vocals",
                "Orchestral",
                "FX",
                "Sound Design",
            ] {
                if library_filter.is_empty() || label.to_ascii_lowercase().contains(&library_filter)
                {
                    browser_any_match = true;
                    browser_items.push(browser_row(label, "folder", true));
                }
            }
            browser_items.push(ame_ui::view::Divider());
            browser_items.push(browser_group("Devices", "synth"));
            for (label, glyph) in [
                ("Instruments", "synth"),
                ("Audio FX", "effects"),
                ("MIDI FX", "midi"),
                ("Modulators", "settings"),
                ("Utilities", "settings"),
            ] {
                if library_filter.is_empty() || label.to_ascii_lowercase().contains(&library_filter)
                {
                    browser_any_match = true;
                    browser_items.push(browser_row(label, glyph, false));
                }
            }
            if !browser_any_match && !library_filter.trim().is_empty() {
                browser_items.push(View::Caption(format!(
                    "No categories match \"{}\"",
                    self.library_query.get().trim()
                )));
            }
            browser_items.push(ame_ui::view::Divider());
            browser_items.push(browser_group("Packs", "library"));
            // Pack rows stay de-styled non-interactive labels (plain
            // HStack, no button chrome): assets carry no pack field
            // and these proper names are bundled-art titles, not text
            // any scanned asset name carries, so a pack-name query
            // would always read as an empty pack. Unlike the generic
            // category/device terms above they are not search terms.
            browser_items.push(View::Spacer.frame(None, Some(8)));
            for (name, art) in [
                (
                    "Luminé Core",
                    include_str!("../../../resources/packs/lumine_core.svg"),
                ),
                (
                    "Velvet Keys",
                    include_str!("../../../resources/packs/velvet_keys.svg"),
                ),
                (
                    "Midnight Beats",
                    include_str!("../../../resources/packs/midnight_beats.svg"),
                ),
                (
                    "Organic Textures",
                    include_str!("../../../resources/packs/organic_textures.svg"),
                ),
            ] {
                if !library_filter.is_empty()
                    && !name.to_ascii_lowercase().contains(&library_filter)
                {
                    continue;
                }
                browser_items.push(
                    View::HStack(vec![
                        View::Svg {
                            source: art.to_owned(),
                            width: 44,
                            height: 30,
                            fit: ame_ui::view::ImageFit::Contain,
                            primary: None,
                            secondary: None,
                        },
                        View::Text(name.to_owned()).font_size(12),
                    ])
                    .frame(None, Some(44)),
                );
            }
            // Footer `+` mirrors the AUDIO library SCAN button exactly:
            // same folder-pick dialog, same `pending_library` slot,
            // same pending-slot guard (`disabled` plus the in-closure
            // early return) so a second launch cannot stack behind a
            // pending dialog. The old `•••` glyph is removed rather
            // than wired to a context menu: a Rescan item would need a
            // stored library root (the UI keeps none — a scan replaces
            // the catalog, so there is nothing honest to rescan), and
            // a Scan-only menu would merely duplicate `+` here.
            let footer_pending = self.pending_library.clone();
            let footer_busy = dialog_slot_pending(&footer_pending);
            let footer_save_dialog_open = self.save_dialog_open.clone();
            let footer_status = self.status.clone();
            let add_folder_button = ButtonView::new("+")
                .action_id("library.scan")
                .tooltip("Scan folder")
                .small()
                .ghost()
                // #131: LocalOnly, same as the SCAN button above —
                // the guarded on_press is the single click path.
                .press_handling(ame_ui::view::ButtonPressHandling::LocalOnly)
                .disabled(footer_busy)
                .on_press(move |_| {
                    if footer_save_dialog_open.get() || dialog_slot_pending(&footer_pending) {
                        footer_status.set("LIBRARY SCAN: ANOTHER FILE DIALOG IS OPEN".to_owned());
                        return;
                    }
                    let dialog = ame_ui::platform::NativeFileDialog::new();
                    store_dialog_handle(&footer_pending, dialog.pick_folder_handle());
                });
            let browser_footer = View::HStack(vec![add_folder_button.into()]).frame(None, Some(28));
            let browser_content = View::Stack {
                axis: ame_ui::view::StackAxis::Vertical,
                spacing: 3,
                children: browser_items,
            };
            let browser_scroll = View::ScrollView {
                height: arrange_page_height.saturating_sub(44),
                follow_bottom: false,
                scroll_to: None,
                children: vec![browser_content],
            }
            .scrollbar(ame_ui::view::ScrollbarVisibility::Never);
            let browser_layout = View::Stack {
                axis: ame_ui::view::StackAxis::Vertical,
                spacing: 4,
                children: vec![browser_scroll, browser_footer],
            };
            let browser = if focus {
                View::Spacer
            } else {
                frosted_frame(vec![browser_layout], "#1B1828E6", "#49435F", 16.0, 6, 4, 22)
                    .frame(Some(browser_width), Some(arrange_page_height))
                    .into()
            };
            let inspector_panel = if focus {
                View::Spacer
            } else {
                let panel = inspector
                    .take()
                    .unwrap_or_else(|| self.arrange_track_inspector_view(upper_height));
                frosted_frame(vec![panel], "#151522E8", "#45405D", 16.0, 7, 4, 18)
                    .frame(Some(inspector_width), Some(upper_height))
                    .into()
            };
            let center_height = if focus {
                arrange_page_height
            } else {
                upper_height
            };
            let center = frosted_frame(
                vec![View::Stack {
                    axis: ame_ui::view::StackAxis::Vertical,
                    spacing: 0,
                    children: vec![self.arrange_toolbar_view(center_width), arrange_workspace],
                }],
                "#171522EE",
                "#49435F",
                12.0,
                4,
                0,
                12,
            )
            .frame(Some(center_width), Some(center_height));
            let upper_desk = if focus {
                View::Stack {
                    axis: ame_ui::view::StackAxis::Vertical,
                    spacing: 0,
                    children: vec![center],
                }
                .frame(None, Some(center_height))
            } else {
                View::Stack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 8,
                    children: vec![center, inspector_panel],
                }
                .frame(None, Some(upper_height))
            };
            let mixer_width = if focus {
                center_width
            } else {
                center_width + inspector_width + 8
            };
            let (eq_width, mixer_channel_width) = Self::mixer_dock_split(mixer_width);
            let mixer_body = View::Stack {
                axis: ame_ui::view::StackAxis::Horizontal,
                spacing: 8,
                children: vec![
                    self.eq_dock_view(eq_width, mixer_card_height)
                        .frame(Some(eq_width), Some(mixer_card_height)),
                    self.mixer_dock_view(mixer_channel_width, mixer_card_height),
                ],
            };
            let mixer_dock =
                frosted_frame(vec![mixer_body], "#211D30EE", "#49415F", 12.0, 6, 0, 12)
                    .frame(Some(mixer_width), Some(mixer_dock_height));
            let right_desk = View::Stack {
                axis: ame_ui::view::StackAxis::Vertical,
                spacing: if focus { 0 } else { 8 },
                children: if focus {
                    vec![upper_desk]
                } else {
                    vec![upper_desk, mixer_dock]
                },
            }
            .frame(Some(mixer_width), Some(arrange_page_height));
            page_views = if focus {
                vec![right_desk]
            } else {
                vec![View::Stack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 8,
                    children: vec![browser, right_desk],
                }]
            };
        }
        // The page scroller starts below the actual top chrome, so
        // its height is the viewport minus that chrome (not a flat
        // 100/110): the page bottom lands on the window bottom
        // instead of ~23px past it at 600px.
        let page_height = if active_screen == "ARRANGE" {
            arrange_page_height
        } else {
            viewport_height.saturating_sub(top_chrome_height).max(240)
        };
        let page = View::ScrollView {
            height: page_height,
            follow_bottom: false,
            scroll_to: None,
            children: vec![View::VStack(page_views)],
        }
        .scrollbar(ame_ui::view::ScrollbarVisibility::Never);
        // Keep the fixed shell shared; each workspace page owns its scroll state.
        let page_key = if active_screen == "MIXER" && self.show_native_mixer_controls.get() {
            "hirari.workspace.MIXER.controls".to_owned()
        } else {
            format!("hirari.workspace.{active_screen}")
        };
        let backdrop = View::canvas("studio_backdrop").frame(None, Some(page_height));
        let page = View::ZStack(vec![
            backdrop,
            View::Opacity {
                opacity: self.screen_fade.get(),
                animation: Some(ame_ui::view::AnimationSpec::new(
                    160,
                    ame_ui::view::Easing::EaseOutCubic,
                )),
                child: Box::new(page),
            },
        ]);
        let page_panel = View::keyed_zstack(vec![(ame_ui::view::StableKey::from(page_key), page)]);
        if vertical_rail {
            shell_views.push(
                View::Stack {
                    axis: ame_ui::view::StackAxis::Horizontal,
                    spacing: 8,
                    children: vec![
                        self.workspace_rail_view(page_height),
                        page_panel.frame(Some(content_width), Some(page_height)),
                    ],
                }
                .frame(Some(viewport_width), Some(page_height)),
            );
        } else {
            shell_views.push(page_panel);
        }
        let shell = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: shell_views,
        };
        let shell = self.with_migration_overlay(shell);
        let shell = self.with_spotlight_overlay(shell);
        let shell = self.with_project_confirmation(shell);
        let shell = self.with_about_overlay(shell);
        let shell = self.with_shortcut_help_overlay(shell);
        let shell = self.with_undo_history_overlay(shell);
        let shell = self.with_track_rename_overlay(shell);
        let shell = self.with_marker_rename_overlay(shell);
        let shell = self.with_clip_rename_overlay(shell);
        self.with_goto_position_overlay(shell)
    
})()
