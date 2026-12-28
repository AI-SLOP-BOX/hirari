

impl HirariAmeApp {
    pub(crate) fn plugin_strip_view(&self) -> Option<View> {
        let tracks = self.tracks.get();
        // Plugin strip for the selected track: bypass toggles, reordering,
        // removal, and an add stepper over the built-in chain (fx list).
        let plugin_strip = tracks
            .iter()
            .find(|track| track.id == self.piano_track.get())
            .map(|track| {
                let track_id = track.id;
                let mut rows: Vec<View> = vec![View::HStack(vec![icon("effects"), View::Text("PLUGINS".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold)])];
                // Favorite state comes from the installed-plugin
                // catalog JSON, matched by the internal path the row's
                // plugin type resolves to. Only fetched on the PLUGINS
                // page (the only place this strip is shown); the
                // helper caches it so paints do not rescan plugins.
                let favorite_catalog = if self.workspace_screen.get() == "PLUGINS"
                    && !track.plugin_types.is_empty()
                {
                    self.core
                        .as_deref()
                        .map(cached_plugin_favorites)
                        .unwrap_or_default()
                } else {
                    std::collections::HashMap::new()
                };
                let plugin_count = track.plugin_types.len();
                if plugin_count == 0 {
                    rows.push(readable_caption(
                        "No effects inserted — choose a type and press ADD to insert one.",
                    ));
                }
                for (index, plugin_type) in track.plugin_types.iter().enumerate() {
                    let bypassed = track.plugin_bypass.get(index).copied().unwrap_or(false);
                    let plugin_icon_name = match *plugin_type {
                        0 => "limiter",
                        1 => "compressor",
                        2 => "gate",
                        6 => "delay",
                        7 => "reverb",
                        10 => "stereo",
                        11 => "eq",
                        _ => "plugin",
                    };
                    let bypass_core = self.core.clone();
                    let bypass_tracks = self.tracks.clone();
                    let bypass_status = self.status.clone();
                    // Lock and core refusals report in the status line,
                    // like the move buttons below, never a silent click.
                    let bypass_locked = self.arrange_locked.get();
                    let bypass_button = ButtonView::new(if bypassed { "Enable" } else { "Bypass" })
                        .content(icon(if bypassed { "play" } else { "pause" }))
                        .tooltip(if bypassed { "Enable effect" } else { "Bypass effect" })
                        .action_id(format!("plugin.bypass.{index}"))
                        .secondary()
                        .on_press(move |_| {
                            if bypass_locked {
                                bypass_status.set("PLUGIN BYPASS REJECTED".to_owned());
                                return;
                            }
                            let Some(core) = &bypass_core else {
                                bypass_status.set("PLUGIN BYPASS REJECTED".to_owned());
                                return;
                            };
                            if core.set_plugin_bypass(track_id, index as u32, !bypassed) {
                                bypass_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                            } else {
                                bypass_status.set("PLUGIN BYPASS REJECTED".to_owned());
                            }
                        });
                    let remove_core = self.core.clone();
                    let remove_tracks = self.tracks.clone();
                    let remove_status = self.status.clone();
                    let remove_button = ButtonView::new("Remove")
                        .content(icon("delete"))
                        .tooltip("Remove effect")
                        .action_id(format!("plugin.remove.{index}"))
                        .secondary()
                        .on_press(move |_| {
                            if bypass_locked {
                                remove_status.set("PLUGIN REMOVE REJECTED".to_owned());
                                return;
                            }
                            let Some(core) = &remove_core else {
                                remove_status.set("PLUGIN REMOVE REJECTED".to_owned());
                                return;
                            };
                            if core.remove_plugin(track_id, index as u32) {
                                remove_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                            } else {
                                remove_status.set("PLUGIN REMOVE REJECTED".to_owned());
                            }
                        });
                    // Reorder buttons use text glyphs: the icon set has
                    // chevron_down but no up chevron/arrow pair.
                    let move_up_core = self.core.clone();
                    let move_up_tracks = self.tracks.clone();
                    let move_up_status = self.status.clone();
                    let move_up_selected = self.selected_plugin.clone();
                    let move_up_locked = self.arrange_locked.get();
                    let move_up_button = ButtonView::new("↑")
                        .tooltip("Move effect up")
                        .action_id(format!("plugin.move_up.{index}"))
                        .secondary()
                        .disabled(index == 0)
                        .on_press(move |_| {
                            let Some(target) = index.checked_sub(1) else {
                                move_up_status.set("PLUGIN MOVE REJECTED".to_owned());
                                return;
                            };
                            if move_up_locked {
                                move_up_status.set("PLUGIN MOVE REJECTED".to_owned());
                                return;
                            }
                            let Some(core) = &move_up_core else {
                                move_up_status.set("PLUGIN MOVE REJECTED".to_owned());
                                return;
                            };
                            if core.move_plugin(track_id, index as u32, target as u32) {
                                // Selection is a chain index, so swap it
                                // with the displaced plugin's index to keep
                                // pointing at the same effect.
                                let selected = move_up_selected.get();
                                if selected == index as u32 {
                                    move_up_selected.set(target as u32);
                                } else if selected == target as u32 {
                                    move_up_selected.set(index as u32);
                                }
                                move_up_tracks
                                    .set(HirariAmeApp::read_arrange_tracks(&core));
                            } else {
                                move_up_status.set("PLUGIN MOVE REJECTED".to_owned());
                            }
                        });
                    let move_down_core = self.core.clone();
                    let move_down_tracks = self.tracks.clone();
                    let move_down_status = self.status.clone();
                    let move_down_selected = self.selected_plugin.clone();
                    let move_down_locked = self.arrange_locked.get();
                    let move_down_button = ButtonView::new("↓")
                        .tooltip("Move effect down")
                        .action_id(format!("plugin.move_down.{index}"))
                        .secondary()
                        .disabled(index + 1 >= plugin_count)
                        .on_press(move |_| {
                            let Some(target) = (index + 1 < plugin_count).then_some(index + 1)
                            else {
                                move_down_status.set("PLUGIN MOVE REJECTED".to_owned());
                                return;
                            };
                            if move_down_locked {
                                move_down_status.set("PLUGIN MOVE REJECTED".to_owned());
                                return;
                            }
                            let Some(core) = &move_down_core else {
                                move_down_status.set("PLUGIN MOVE REJECTED".to_owned());
                                return;
                            };
                            if core.move_plugin(track_id, index as u32, target as u32) {
                                let selected = move_down_selected.get();
                                if selected == index as u32 {
                                    move_down_selected.set(target as u32);
                                } else if selected == target as u32 {
                                    move_down_selected.set(index as u32);
                                }
                                move_down_tracks
                                    .set(HirariAmeApp::read_arrange_tracks(&core));
                            } else {
                                move_down_status.set("PLUGIN MOVE REJECTED".to_owned());
                            }
                        });
                    let select_state = self.selected_plugin.clone();
                    let select_active = self.selected_plugin.get() == index as u32;
                    let select_button =
                        ButtonView::new(if select_active { "Selected" } else { "Params" })
                            .content(icon("tuning"))
                            .tooltip("Edit effect parameters")
                            .action_id(format!("plugin.select.{index}"))
                            .secondary()
                            .on_press(move |_| {
                                select_state.set(index as u32);
                            });
                    let select_button = if select_active {
                        select_button.primary()
                    } else {
                        select_button.secondary()
                    };
                    // Favorite toggle: text glyph like the ↑/↓ move
                    // buttons above (no new icon asset). Rows whose
                    // internal path has no catalog entry carry no
                    // readable favorite flag in any core JSON, so the
                    // star is disabled rather than guessing an id.
                    let favorite_entry = hirari_core_bridge::internal_plugin_catalog::internal_plugin_path(
                        *plugin_type,
                        false,
                    )
                    .and_then(|path| path.to_str().ok())
                    .and_then(|path| favorite_catalog.get(path));
                    let favorite_now = favorite_entry.map(|entry| entry.favorite).unwrap_or(false);
                    let favorite_id = favorite_entry.map(|entry| entry.id.clone());
                    let favorite_core = self.core.clone();
                    let favorite_feedback = self.transport_feedback.clone();
                    let favorite_button = ButtonView::new(if favorite_now { "★" } else { "☆" })
                        .tooltip(if favorite_id.is_some() {
                            if favorite_now {
                                "Remove from favorites"
                            } else {
                                "Add to favorites"
                            }
                        } else {
                            "Favorite unavailable — no catalog entry for this plugin"
                        })
                        .action_id(format!("plugin.favorite.{index}"))
                        .secondary()
                        .disabled(favorite_id.is_none())
                        .on_press(move |_| {
                            let (Some(core), Some(id)) = (&favorite_core, &favorite_id) else {
                                return;
                            };
                            let report = favorite_feedback.clone();
                            engine_checked(
                                set_plugin_favorite_checked(core, id, !favorite_now),
                                "Set plugin favorite",
                                move |msg| report.set(Some(msg)),
                            );
                        });
                    rows.push(View::HStack(vec![
                        icon(plugin_icon_name),
                        View::Text(plugin_name(*plugin_type, index)),
                        favorite_button.into(),
                        View::Spacer,
                        move_up_button.into(),
                        move_down_button.into(),
                        select_button.into(),
                        bypass_button.into(),
                        remove_button.into(),
                    ]));
                }
                let add_type_state = self.add_plugin_type.clone();
                let add_label = format!("ADD {}", plugin_name(add_type_state.get(), 0));
                let add_button = ButtonView::new(add_label.clone())
                    .content(ame_kit::button_glyph(View::HStack(vec![
                        icons::sized_icon("add", 14),
                        View::Text(add_label.clone()).font_size(11),
                    ])))
                        .tooltip(format!("Add {}", plugin_name(add_type_state.get(), 0)))
                        .action_id("plugin.add")
                        .secondary()
                        .on_press({
                            let add_core = self.core.clone();
                            let add_tracks = self.tracks.clone();
                            let add_status = self.status.clone();
                            let add_locked = self.arrange_locked.get();
                            let add_type = add_type_state.get();
                            move |_| {
                                if add_locked {
                                    add_status.set("PLUGIN ADD REJECTED".to_owned());
                                    return;
                                }
                                let Some(core) = &add_core else {
                                    add_status.set("PLUGIN ADD REJECTED".to_owned());
                                    return;
                                };
                                if core.add_plugin(track_id, add_type) {
                                    add_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                                } else {
                                    add_status.set("PLUGIN ADD REJECTED".to_owned());
                                }
                            }
                        });
                let cycle_state = self.add_plugin_type.clone();
                let cycle_button = ButtonView::new("TYPE")
                    .content(ame_kit::button_glyph(View::HStack(vec![
                        icons::sized_icon("plugin", 14),
                        View::Text("TYPE".to_owned()).font_size(11),
                    ])))
                    .tooltip("Choose effect type")
                    .action_id("plugin.add_type_cycle")
                    .secondary()
                    .on_press(move |_| {
                        cycle_state.set(
                            (cycle_state.get() + 1)
                                % hirari_core_bridge::internal_plugin_catalog::INTERNAL_PLUGIN_TYPE_COUNT,
                        );
                    });
                rows.push(View::HStack(vec![cycle_button.into(), add_button.into()]));
                // ARA section: only for an ARA-capable sandbox slot
                // on this track (editor-view availability, the
                // diagnostics signal), else the strip paints no ARA
                // rows at all. Like the favorite catalog above, the
                // core queries run only on the PLUGINS page, the
                // only place this strip is shown.
                if self.workspace_screen.get() == "PLUGINS" {
                    if let (Some(core), Some(slot)) = (
                        self.core.as_deref(),
                        self.core
                            .as_deref()
                            .and_then(|core| ara_capable_plugin_slot(core, track, self.selected_plugin.get())),
                    ) {
                        let regions = ara_audio_regions(track);
                        let core_key = core as *const HirariCore as usize;
                        let bound_region =
                            ara_bound_document_region(&core.ara2_document_snapshot_json(), track_id);
                        let resolved = resolve_ara_region(
                            &regions,
                            ara_picked_region(core_key, track_id, slot),
                            bound_region,
                        );
                        let resolved_id = resolved.as_ref().map(|(id, _)| *id);
                        let resolved_label = resolved
                            .map(|(_, label)| label)
                            .unwrap_or_else(|| "—".to_owned());
                        let plugin_id = core
                            .sandbox_snapshots()
                            .into_iter()
                            .find(|snapshot| snapshot.track_id == track_id && snapshot.plugin_index == slot)
                            .map(|snapshot| snapshot.display_name)
                            .filter(|name| !name.trim().is_empty())
                            .unwrap_or_else(|| {
                                plugin_name(
                                    *track.plugin_types.get(slot as usize).unwrap_or(&u32::MAX),
                                    slot as usize,
                                )
                            });
                        let no_region = resolved_id.is_none();
                        let picker_core_key = core_key;
                        let picker_track = track_id;
                        let picker_regions = regions.clone();
                        let picker_button =
                            ButtonView::new(format!("ARA REGION: {resolved_label}"))
                                .content(icon("audio"))
                                .tooltip("Cycle ARA region")
                                .action_id("plugin.ara_region")
                                .secondary()
                                .disabled(no_region)
                                .on_press(move |_| {
                                    if let Some(next) =
                                        next_ara_region(&picker_regions, resolved_id)
                                    {
                                        note_ara_region_picked(
                                            picker_core_key,
                                            picker_track,
                                            slot,
                                            next,
                                        );
                                    }
                                });
                        rows.push(View::HStack(vec![
                            icon("audio"),
                            picker_button.into(),
                            View::Caption(format!("ARA · {plugin_id}")),
                        ]));
                        let bind_core = self.core.clone();
                        let bind_status = self.status.clone();
                        let bind_feedback = self.transport_feedback.clone();
                        let bind_plugin_id = plugin_id.clone();
                        let bind_label = resolved_label.clone();
                        let bind_locked = self.arrange_locked.get();
                        let bind_button = ButtonView::new("BIND")
                            .tooltip("Bind ARA document to the selected region")
                            .action_id("plugin.ara_bind")
                            .secondary()
                            .disabled(no_region)
                            .on_press(move |_| {
                                if bind_locked {
                                    bind_status.set("ARA BIND REJECTED".to_owned());
                                    return;
                                }
                                let (Some(core), Some(region_id)) = (&bind_core, resolved_id)
                                else {
                                    return;
                                };
                                let diagnostic = ara_bind_region_checked(
                                    core,
                                    &bind_plugin_id,
                                    track_id,
                                    region_id,
                                );
                                let report = bind_feedback.clone();
                                let what = format!("ARA bind{}", ara_diagnostic_suffix(&diagnostic));
                                if engine_checked(diagnostic.ok, &what, move |msg| {
                                    report.set(Some(msg))
                                }) {
                                    note_ara_region_picked(core_key, track_id, slot, region_id);
                                    bind_status.set(format!("ARA BOUND · {bind_label}"));
                                }
                            });
                        let unbind_core = self.core.clone();
                        let unbind_status = self.status.clone();
                        let unbind_feedback = self.transport_feedback.clone();
                        let unbind_label = resolved_label.clone();
                        let unbind_locked = self.arrange_locked.get();
                        let unbind_button = ButtonView::new("UNBIND")
                            .tooltip("Disable the ARA worker session for the selected region")
                            .action_id("plugin.ara_unbind")
                            .secondary()
                            .disabled(no_region)
                            .on_press(move |_| {
                                if unbind_locked {
                                    unbind_status.set("ARA UNBIND REJECTED".to_owned());
                                    return;
                                }
                                let (Some(core), Some(region_id)) = (&unbind_core, resolved_id)
                                else {
                                    return;
                                };
                                let diagnostic = ara_unbind_session_checked(
                                    core,
                                    track_id,
                                    slot,
                                    region_id,
                                );
                                let report = unbind_feedback.clone();
                                let what =
                                    format!("ARA unbind{}", ara_diagnostic_suffix(&diagnostic));
                                if engine_checked(diagnostic.ok, &what, move |msg| {
                                    report.set(Some(msg))
                                }) {
                                    unbind_status.set(format!("ARA UNBOUND · {unbind_label}"));
                                }
                            });
                        let harvest_core = self.core.clone();
                        let harvest_status = self.status.clone();
                        let harvest_feedback = self.transport_feedback.clone();
                        let harvest_label = resolved_label.clone();
                        let harvest_locked = self.arrange_locked.get();
                        let harvest_busy = self.audio_export_busy();
                        let harvest_button = ButtonView::new("HARVEST")
                            .tooltip("Apply the plug-in's analyzed notes to the selected region")
                            .action_id("plugin.ara_harvest")
                            .secondary()
                            .disabled(no_region || harvest_busy)
                            .on_press(move |_| {
                                if harvest_locked {
                                    harvest_status.set("ARA HARVEST REJECTED".to_owned());
                                    return;
                                }
                                if harvest_busy {
                                    harvest_status.set("ARA HARVEST BUSY".to_owned());
                                    return;
                                }
                                let (Some(core), Some(region_id)) = (&harvest_core, resolved_id)
                                else {
                                    return;
                                };
                                let diagnostic = ara_harvest_and_apply_checked(
                                    core,
                                    track_id,
                                    slot,
                                    region_id,
                                );
                                let report = harvest_feedback.clone();
                                let what =
                                    format!("ARA harvest{}", ara_diagnostic_suffix(&diagnostic));
                                if engine_checked(diagnostic.ok, &what, move |msg| {
                                    report.set(Some(msg))
                                }) {
                                    let segments = diagnostic.segments.unwrap_or(0);
                                    harvest_feedback.set(Some(format!(
                                        "ARA HARVEST · {segments} SEGMENTS · {harvest_label}"
                                    )));
                                }
                            });
                        rows.push(View::HStack(vec![
                            bind_button.into(),
                            unbind_button.into(),
                            harvest_button.into(),
                        ]));
                    }
                }
                // Output-bus manifest: only for the selected sandbox
                // slot on the PLUGINS page. Rows come from the cached
                // diagnostic (one worker probe per binary, not per
                // paint); RE-PROBE forces a fresh probe. When the
                // manifest carries buses beyond the main pair, ENABLE
                // OUTPUTS creates and binds the aux tracks (the core
                // diagnostic is the authority — its refusal codes land
                // in the status line, never a guessed success), and
                // the caption follows the envelope's routing readback:
                // "not yet audible" until bound, routed afterwards.
                // Bindings persist with the project: save merges the
                // live registry into the document routes and load
                // re-registers them in the new engine, so after a
                // reload the readback already reports routed (and
                // ENABLE OUTPUTS stays disabled) without a second run.
                if self.workspace_screen.get() == "PLUGINS" {
                    let selected = self.selected_plugin.get();
                    let is_sandbox_slot = track
                        .plugin_types
                        .get(selected as usize)
                        .is_some_and(|plugin_type| *plugin_type == u32::MAX);
                    if is_sandbox_slot {
                        if let Some(core) = self.core.as_deref() {
                            let (ok, buses, routing) =
                                cached_plugin_output_buses(core, track_id, selected, false);
                            if ok {
                                let heading = if buses.is_empty() {
                                    "OUTPUT BUSES · none probed".to_owned()
                                } else {
                                    format!("OUTPUT BUSES · {}", buses.len())
                                };
                                rows.push(View::HStack(vec![
                                    icon("plugin"),
                                    View::Caption(heading),
                                ]));
                                for label in &buses {
                                    rows.push(View::Caption(label.clone()));
                                }
                                let routed = routing == "aux_routed";
                                if buses.len() > 1 {
                                    rows.push(View::Caption(
                                        if routed {
                                            "Aux outputs routed — audible through the aux tracks (saved with the project)."
                                                .to_owned()
                                        } else {
                                            "Extra buses are not yet audible until ENABLE OUTPUTS binds them."
                                                .to_owned()
                                        },
                                    ));
                                }
                                let reprobe_core = self.core.clone();
                                let reprobe_status = self.status.clone();
                                let reprobe_tracks = self.tracks.clone();
                                let reprobe_button =
                                    ButtonView::new("RE-PROBE OUTPUTS")
                                        .tooltip("Re-run the plug-in probe and refresh its output-bus manifest")
                                        .action_id(format!("plugin.output_buses_reprobe.{selected}"))
                                        .secondary()
                                        .on_press(move |_| {
                                            if let Some(core) = &reprobe_core {
                                                let (_, labels, _) =
                                                    cached_plugin_output_buses(core, track_id, selected, true);
                                                reprobe_status.set(format!(
                                                    "OUTPUT BUSES RE-PROBED · {}",
                                                    labels.len()
                                                ));
                                                reprobe_tracks.set(
                                                    HirariAmeApp::read_arrange_tracks(&core),
                                                );
                                            }
                                        });
                                let mut action_row = vec![reprobe_button.into()];
                                if buses.len() > 1 {
                                    let enable_core = self.core.clone();
                                    let enable_status = self.status.clone();
                                    let enable_tracks = self.tracks.clone();
                                    let enable_button =
                                        ButtonView::new("ENABLE OUTPUTS")
                                            .tooltip(
                                                "Create aux tracks for the plug-in's extra output buses and bind them",
                                            )
                                            .action_id(format!(
                                                "plugin.output_buses_enable.{selected}"
                                            ))
                                            .secondary()
                                            .disabled(routed)
                                            .on_press(move |_| {
                                                if let Some(core) = &enable_core {
                                                    let response =
                                                        core.plugin_enable_outputs_diagnostic_json(
                                                            track_id, selected,
                                                        );
                                                    let value: serde_json::Value =
                                                        serde_json::from_str(&response)
                                                            .unwrap_or_default();
                                                    let enabled = value
                                                        .get("ok")
                                                        .and_then(serde_json::Value::as_bool)
                                                        .unwrap_or(false);
                                                    if enabled {
                                                        invalidate_cached_plugin_output_buses(
                                                            core, track_id, selected,
                                                        );
                                                        let bound = value
                                                            .get("bindings")
                                                            .and_then(serde_json::Value::as_array)
                                                            .map(Vec::len)
                                                            .unwrap_or(0);
                                                        enable_status.set(format!(
                                                            "OUTPUTS ENABLED · {bound} AUX"
                                                        ));
                                                    } else {
                                                        let code = value
                                                            .get("code")
                                                            .and_then(serde_json::Value::as_str)
                                                            .unwrap_or("unknown");
                                                        enable_status.set(format!(
                                                            "ENABLE OUTPUTS REJECTED · {code}"
                                                        ));
                                                    }
                                                    enable_tracks.set(
                                                        HirariAmeApp::read_arrange_tracks(&core),
                                                    );
                                                }
                                            });
                                    action_row.push(enable_button.into());
                                }
                                rows.push(View::HStack(action_row));
                            }
                        }
                    }
                }
                View::Card(vec![View::VStack(rows)])
            });

        plugin_strip
    }
}
