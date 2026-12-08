//! View cards for the AmeUI shell.
use crate::ameui::*;

/// One `installed_plugin_catalog_json` entry, keyed by its `path` in
/// the map below. Only plugins the catalog actually lists (currently
/// the internal limiter/compressor plus discovered third-party
/// formats) carry a readable `favorite` flag; internal chain types
/// the catalog does not list have no favorite state available over
/// any core API, so their rows render a disabled star instead of
/// inventing an id or a state.
#[derive(Debug, Clone, PartialEq)]
struct PluginFavoriteEntry {
    id: String,
    favorite: bool,
}

fn parse_plugin_favorite_catalog(
    json: &str,
) -> std::collections::HashMap<String, PluginFavoriteEntry> {
    let mut entries = std::collections::HashMap::new();
    let Ok(catalog) = serde_json::from_str::<serde_json::Value>(json) else {
        return entries;
    };
    let Some(plugins) = catalog.get("plugins").and_then(serde_json::Value::as_array) else {
        return entries;
    };
    for plugin in plugins {
        let (Some(id), Some(path)) = (
            plugin.get("id").and_then(serde_json::Value::as_str),
            plugin.get("path").and_then(serde_json::Value::as_str),
        ) else {
            continue;
        };
        if id.is_empty() || path.is_empty() {
            continue;
        }
        entries.insert(
            path.to_owned(),
            PluginFavoriteEntry {
                id: id.to_owned(),
                favorite: plugin
                    .get("favorite")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            },
        );
    }
    entries
}

/// The catalog JSON rescans plugin roots and probes the sandbox
/// worker, so it cannot be re-read on every paint. Cache the parsed
/// favorites keyed by core address (the same thread-local idiom as
/// the export queue run context in polling_render), refresh after a
/// short TTL, and update the cached entry in place only after the
/// core accepts a change.
const PLUGIN_FAVORITE_CATALOG_TTL: std::time::Duration = std::time::Duration::from_secs(5);

thread_local! {
    static PLUGIN_FAVORITE_CATALOG: std::cell::RefCell<
        Option<(usize, std::time::Instant, std::collections::HashMap<String, PluginFavoriteEntry>)>,
    > = std::cell::RefCell::new(None);
}

fn cached_plugin_favorites(
    core: &HirariCore,
) -> std::collections::HashMap<String, PluginFavoriteEntry> {
    let key = core as *const HirariCore as usize;
    PLUGIN_FAVORITE_CATALOG.with(|slot| {
        let now = std::time::Instant::now();
        let mut slot = slot.borrow_mut();
        let fresh = matches!(&*slot, Some((k, at, _))
            if *k == key && now.duration_since(*at) < PLUGIN_FAVORITE_CATALOG_TTL);
        if !fresh {
            let parsed = parse_plugin_favorite_catalog(&core.installed_plugin_catalog_json());
            *slot = Some((key, now, parsed));
        }
        slot.as_ref()
            .map(|(_, _, entries)| entries.clone())
            .unwrap_or_default()
    })
}

fn note_plugin_favorite_changed(core: &HirariCore, id: &str, favorite: bool) {
    let key = core as *const HirariCore as usize;
    PLUGIN_FAVORITE_CATALOG.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some((k, _, entries)) = slot.as_mut() {
            if *k == key {
                for entry in entries.values_mut() {
                    if entry.id == id {
                        entry.favorite = favorite;
                    }
                }
            }
        }
    });
}

/// Checked favorite commit, mirroring synth_card's diagnostic idiom:
/// the cached star (and therefore the next paint) moves only when
/// the core diagnostic reports `ok:true`.
fn set_plugin_favorite_checked(core: &HirariCore, id: &str, favorite: bool) -> bool {
    let response = core.set_plugin_favorite_diagnostic_json(id, favorite);
    let ok = serde_json::from_str::<serde_json::Value>(&response)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    if ok {
        note_plugin_favorite_changed(core, id, favorite);
    }
    ok
}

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
                let mut rows: Vec<View> = vec![View::HStack(vec![icon("effects"), View::Text("PLUGINS".to_owned())])];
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
                    let bypass_locked = self.arrange_locked.get();
                    let bypass_button = ButtonView::new(if bypassed { "Enable" } else { "Bypass" })
                        .content(icon(if bypassed { "play" } else { "pause" }))
                        .tooltip(if bypassed { "Enable effect" } else { "Bypass effect" })
                        .action_id(format!("plugin.bypass.{index}"))
                        .secondary()
                        .on_press(move |_| {
                            if bypass_locked {
                                return;
                            }
                            if let Some(core) = &bypass_core {
                                if core.set_plugin_bypass(track_id, index as u32, !bypassed) {
                                    bypass_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                                }
                            }
                        });
                    let remove_core = self.core.clone();
                    let remove_tracks = self.tracks.clone();
                    let remove_button = ButtonView::new("Remove")
                        .content(icon("delete"))
                        .tooltip("Remove effect")
                        .action_id(format!("plugin.remove.{index}"))
                        .secondary()
                        .on_press(move |_| {
                            if bypass_locked {
                                return;
                            }
                            if let Some(core) = &remove_core {
                                if core.remove_plugin(track_id, index as u32) {
                                    remove_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                                }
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
                let add_button =
                    ButtonView::new(format!("ADD {}", plugin_name(add_type_state.get(), 0)))
                        .content(icon("add"))
                        .tooltip(format!("Add {}", plugin_name(add_type_state.get(), 0)))
                        .action_id("plugin.add")
                        .secondary()
                        .on_press({
                            let add_core = self.core.clone();
                            let add_tracks = self.tracks.clone();
                            let add_locked = self.arrange_locked.get();
                            let add_type = add_type_state.get();
                            move |_| {
                                if add_locked {
                                    return;
                                }
                                if let Some(core) = &add_core {
                                    if core.add_plugin(track_id, add_type) {
                                        add_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                                    }
                                }
                            }
                        });
                let cycle_state = self.add_plugin_type.clone();
                let cycle_button = ButtonView::new("TYPE")
                    .content(icon("plugin"))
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
                View::Card(vec![View::VStack(rows)])
            });

        plugin_strip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin_types(tracks: &[ArrangeTrack], track_id: u32) -> Vec<u32> {
        tracks
            .iter()
            .find(|track| track.id == track_id)
            .map(|track| track.plugin_types.clone())
            .unwrap_or_default()
    }

    #[test]
    fn plugin_move_buttons_reorder_chain_and_selection_follows() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_plugin(track, 2), "first plugin slot");
                assert!(core.add_plugin(track, 3), "second plugin slot");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.selected_plugin.set(0);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                assert_eq!(plugin_types(&app.tracks.get(), track), vec![2, 3]);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();
                // End buttons paint disabled rather than vanishing.
                assert!(harness.find_button("plugin.move_up.0").is_some());
                assert!(harness.find_button("plugin.move_down.1").is_some());
                let down = harness
                    .find_button("plugin.move_down.0")
                    .expect("move-down button for the first plugin must paint");
                assert!(harness.click_button(down).unwrap());
                assert_eq!(
                    plugin_types(&HirariAmeApp::read_arrange_tracks(&core), track),
                    vec![3, 2],
                    "core chain order must swap"
                );
                assert_eq!(
                    plugin_types(&harness.app().tracks.get(), track),
                    vec![3, 2],
                    "handler must refresh the mirrored tracks"
                );
                assert_eq!(
                    harness.app().selected_plugin.get(),
                    1,
                    "selection must follow the moved plugin"
                );

                let up = harness
                    .find_button("plugin.move_up.1")
                    .expect("move-up button for the moved plugin must paint");
                assert!(harness.click_button(up).unwrap());
                assert_eq!(
                    plugin_types(&HirariAmeApp::read_arrange_tracks(&core), track),
                    vec![2, 3],
                    "moving back up must restore the chain order"
                );
                assert_eq!(
                    harness.app().selected_plugin.get(),
                    0,
                    "selection must follow the plugin back up"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    fn catalog_favorite(core: &HirariCore, path: &str) -> Option<bool> {
        parse_plugin_favorite_catalog(&core.installed_plugin_catalog_json())
            .get(path)
            .map(|entry| entry.favorite)
    }

    #[test]
    fn favorite_star_toggles_limiter_in_core_catalog_and_restores() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_plugin(track, 0), "limiter slot");
                // Snapshot whatever the shared favorites file holds so
                // the test restores it instead of assuming `false`.
                let initial = catalog_favorite(&core, "Hirari/Limiter")
                    .expect("limiter must have a catalog entry with a favorite flag");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();
                let star = harness
                    .find_button_by_action("plugin.favorite.0")
                    .expect("favorite star must paint on the limiter row");
                let _ = harness.click_button(star);
                let after_first = catalog_favorite(&core, "Hirari/Limiter");
                let _ = harness.refresh();
                let star = harness
                    .find_button_by_action("plugin.favorite.0")
                    .expect("favorite star must still paint after the toggle");
                let _ = harness.click_button(star);
                let after_second = catalog_favorite(&core, "Hirari/Limiter");
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    after_first,
                    Some(!initial),
                    "first star click must flip the core catalog favorite"
                );
                assert_eq!(
                    after_second,
                    Some(initial),
                    "second star click must restore the initial favorite"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn refused_favorite_set_leaves_catalog_and_cache_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let initial = catalog_favorite(&core, "Hirari/Limiter")
                    .expect("limiter must have a catalog entry with a favorite flag");
                // Populate the paint cache, then force the refusal
                // the button itself cannot force (it only carries
                // catalog ids): an empty id is rejected by the core.
                let cached_before = cached_plugin_favorites(&core)
                    .get("Hirari/Limiter")
                    .map(|entry| entry.favorite);
                assert_eq!(cached_before, Some(initial));
                assert!(
                    !set_plugin_favorite_checked(&core, "", true),
                    "empty plugin id must be refused"
                );
                assert_eq!(catalog_favorite(&core, "Hirari/Limiter"), Some(initial));
                assert_eq!(
                    cached_plugin_favorites(&core)
                        .get("Hirari/Limiter")
                        .map(|entry| entry.favorite),
                    Some(initial),
                    "a refused set must not move the cached star"
                );
                // The gate internal path has no catalog entry at all,
                // which is why its row's star is disabled: there is
                // no favorite flag to read for it in any core JSON.
                assert!(
                    !parse_plugin_favorite_catalog(&core.installed_plugin_catalog_json())
                        .contains_key("Hirari/Gate"),
                    "gate must stay absent from the catalog JSON"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
