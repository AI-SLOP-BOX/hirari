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

/// Parsed `ara2_editor_view_state_json` for one slot: the same
/// signal the diagnostics card paints. `available` is the worker's
/// editor-role bit, set only after a live ARA session binds, so it
/// is the only UI-reachable proof a slot is ARA-capable without
/// spawning the `--params` probe worker on the paint path (the
/// installed-plugin catalog JSON carries no `ara_factory_id`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct AraEditorState {
    ok: bool,
    available: bool,
}

fn parse_ara_editor_state(json: &str) -> AraEditorState {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    AraEditorState {
        ok: value
            .get("ok")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        available: value
            .get("available")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    }
}

fn ara_editor_state_is_capable(state: &AraEditorState) -> bool {
    state.ok && state.available
}

/// The first ARA-capable sandbox slot on `track`: the selected slot
/// when it is capable, else the first capable slot in chain order.
/// Only sandbox slots (`u32::MAX`, the loader marker) can be
/// ARA-capable; built-in inserts have no worker session to query.
fn ara_capable_plugin_slot(core: &HirariCore, track: &ArrangeTrack, selected: u32) -> Option<u32> {
    let mut candidates: Vec<u32> = Vec::new();
    if track
        .plugin_types
        .get(selected as usize)
        .is_some_and(|plugin_type| *plugin_type == u32::MAX)
    {
        candidates.push(selected);
    }
    for (index, plugin_type) in track.plugin_types.iter().enumerate() {
        let index = index as u32;
        if *plugin_type == u32::MAX && !candidates.contains(&index) {
            candidates.push(index);
        }
    }
    candidates.into_iter().find(|slot| {
        ara_editor_state_is_capable(&parse_ara_editor_state(
            &core.ara2_editor_view_state_json(track.id, *slot),
        ))
    })
}

/// Audio regions of a track as `(region_id, label)` in clip order:
/// audio clips only (MIDI clips carry negative synthetic ids and
/// are never engine regions), de-duplicated by id. Unnamed clips
/// label as `Region {id}`.
fn ara_audio_regions(track: &ArrangeTrack) -> Vec<(u32, String)> {
    let mut regions: Vec<(u32, String)> = Vec::new();
    for clip in &track.clips {
        if clip.midi || clip.id <= 0 {
            continue;
        }
        let region_id = clip.id as u32;
        if regions.iter().any(|(id, _)| *id == region_id) {
            continue;
        }
        let label = if clip.name.trim().is_empty() {
            format!("Region {region_id}")
        } else {
            clip.name.clone()
        };
        regions.push((region_id, label));
    }
    regions
}

/// The region the core's bound ARA document belongs to on
/// `track_id`, parsed from `ara2_document_snapshot_json`
/// (`document.region_id` is `track:{track}:region:{region}`).
/// `None` when no document is bound or it belongs elsewhere.
fn ara_bound_document_region(json: &str, track_id: u32) -> Option<u32> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let region_key = value.get("document")?.get("region_id")?.as_str()?;
    region_key
        .strip_prefix(&format!("track:{track_id}:region:"))?
        .parse::<u32>()
        .ok()
        .filter(|region_id| *region_id > 0)
}

// Picker state lives in a thread-local (the favorite-catalog idiom
// above) because the app struct cannot grow a field from this
// file: the last region the user cycled to, per (core, track,
// slot). A stale entry (region deleted, track changed) simply
// stops resolving and the bound/first region takes over.
thread_local! {
    static ARA_REGION_PICK: std::cell::RefCell<Option<(usize, u32, u32, u32)>> =
        std::cell::RefCell::new(None);
}

fn ara_picked_region(core_key: usize, track_id: u32, slot: u32) -> Option<u32> {
    ARA_REGION_PICK.with(|pick| match *pick.borrow() {
        Some((key, track, picked_slot, region))
            if key == core_key && track == track_id && picked_slot == slot =>
        {
            Some(region)
        }
        _ => None,
    })
}

fn note_ara_region_picked(core_key: usize, track_id: u32, slot: u32, region_id: u32) {
    ARA_REGION_PICK.with(|pick| {
        *pick.borrow_mut() = Some((core_key, track_id, slot, region_id));
    });
}

/// Resolves the picker region: the user's pick when it still
/// exists, else the bound document's region when it is on this
/// track, else the first audio region.
fn resolve_ara_region(
    regions: &[(u32, String)],
    picked: Option<u32>,
    bound: Option<u32>,
) -> Option<(u32, String)> {
    for wanted in [picked, bound] {
        if let Some(region) =
            wanted.and_then(|wanted| regions.iter().find(|(id, _)| *id == wanted).cloned())
        {
            return Some(region);
        }
    }
    regions.first().cloned()
}

/// The next region id when the picker cycles (wrapping; an unknown
/// or missing current region starts from the first).
fn next_ara_region(regions: &[(u32, String)], current: Option<u32>) -> Option<u32> {
    let first = regions.first()?;
    let Some(current) = current else {
        return Some(first.0);
    };
    match regions.iter().position(|(id, _)| *id == current) {
        Some(index) => Some(regions[(index + 1) % regions.len()].0),
        None => Some(first.0),
    }
}

/// One checked ARA diagnostic envelope, reduced to the fields the
/// strip reports: success, failure code/message, the harvested
/// segment count, and the echoed region id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct AraDiagnostic {
    ok: bool,
    code: Option<String>,
    message: Option<String>,
    segments: Option<u64>,
    region_id: Option<u32>,
}

fn parse_ara_diagnostic(json: &str) -> AraDiagnostic {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let text = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .filter(|text| !text.trim().is_empty())
    };
    AraDiagnostic {
        ok: value
            .get("ok")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        code: text("code"),
        message: text("message"),
        segments: value.get("segments").and_then(serde_json::Value::as_u64),
        region_id: value
            .get("region_id")
            .and_then(serde_json::Value::as_u64)
            .and_then(|region| u32::try_from(region).ok()),
    }
}

/// The ` · {code}` / ` · {message}` tail appended to a failure
/// label so the engine-checked feedback carries the diagnostic
/// code/message as-is. Empty when the envelope carries neither.
fn ara_diagnostic_suffix(diagnostic: &AraDiagnostic) -> String {
    match (&diagnostic.code, &diagnostic.message) {
        (Some(code), Some(message)) => format!(" · {code} · {message}"),
        (Some(code), None) => format!(" · {code}"),
        (None, Some(message)) => format!(" · {message}"),
        (None, None) => String::new(),
    }
}

/// Binds the ARA2 endpoint document to a live engine region
/// (`ara2_bind_region_document_json`): the endpoint takes the
/// region's channels/sample rate/frame count from the engine, so
/// `plugin_id` is only the label stored on the bound document.
fn ara_bind_region_checked(
    core: &HirariCore,
    plugin_id: &str,
    track_id: u32,
    region_id: u32,
) -> AraDiagnostic {
    parse_ara_diagnostic(&core.ara2_bind_region_document_json(plugin_id, track_id, region_id))
}

/// Disables the worker live-session request for one slot/region
/// (`ara2_unbind_session_json`, the separate unbind counterpart of
/// `ara2_bind_session_json`); it takes effect on the next worker
/// restart, per the core envelope's `binds_on`.
fn ara_unbind_session_checked(
    core: &HirariCore,
    track_id: u32,
    plugin_index: u32,
    region_id: u32,
) -> AraDiagnostic {
    parse_ara_diagnostic(&core.ara2_unbind_session_json(track_id, plugin_index, region_id))
}

/// Requests a harvest of the plug-in's analyzed notes and applies
/// them into the region's VariAudio store
/// (`ara2_harvest_and_apply_json`). The apply replaces the region
/// segment table as one undo step; region audio is not rewritten.
fn ara_harvest_and_apply_checked(
    core: &HirariCore,
    track_id: u32,
    plugin_index: u32,
    region_id: u32,
) -> AraDiagnostic {
    parse_ara_diagnostic(&core.ara2_harvest_and_apply_json(track_id, plugin_index, region_id))
}

/// One `plugin_output_buses_diagnostic_json` envelope reduced to
/// display rows: `(ok, labels, routing)`. A label joins the non-empty
/// parts of the manifest entry (`Out {index+1}`, name, layout,
/// channel count, bus type) so a sparse probe entry still reads
/// honestly. `ok:false` (no sandbox slot) yields no rows. `routing`
/// is the envelope's binding readback (`aux_routed` once ENABLE
/// OUTPUTS bound this slot); an absent field reads as the honest
/// `not_yet_routed` default.
fn parse_plugin_output_bus_rows(json: &str) -> (bool, Vec<String>, String) {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let ok = value
        .get("ok")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let routing = value
        .get("routing")
        .and_then(serde_json::Value::as_str)
        .filter(|routing| !routing.trim().is_empty())
        .unwrap_or("not_yet_routed")
        .to_owned();
    let mut labels = Vec::new();
    if let Some(buses) = value
        .get("output_buses")
        .and_then(serde_json::Value::as_array)
    {
        for bus in buses {
            let index = bus
                .get("index")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(labels.len() as u64);
            let mut parts = vec![format!("Out {}", index + 1)];
            for key in ["name", "layout", "bus_type"] {
                if let Some(text) = bus.get(key).and_then(serde_json::Value::as_str) {
                    let text = text.trim();
                    if !text.is_empty() {
                        parts.push(text.to_owned());
                    }
                }
            }
            let channels = bus
                .get("channels")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            if channels > 0 {
                parts.push(format!("{channels}ch"));
            }
            labels.push(parts.join(" · "));
        }
    }
    (ok, labels, routing)
}

/// Manifest rows cached per (core, track, slot): the core
/// diagnostic probes once per binary (worker spawn), so the strip
/// must not re-ask per paint. Mirrors the favorite-catalog TTL
/// idiom; the RE-PROBE button passes `force` to bypass the cache.
const PLUGIN_OUTPUT_BUS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(30);

thread_local! {
    static PLUGIN_OUTPUT_BUS_CACHE: std::cell::RefCell<
        std::collections::HashMap<(usize, u32, u32), (std::time::Instant, Vec<String>, String)>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

fn cached_plugin_output_buses(
    core: &HirariCore,
    track_id: u32,
    slot: u32,
    force: bool,
) -> (bool, Vec<String>, String) {
    let key = (core as *const HirariCore as usize, track_id, slot);
    if !force {
        let hit = PLUGIN_OUTPUT_BUS_CACHE.with(|cache| {
            cache.borrow().get(&key).and_then(|(at, labels, routing)| {
                (std::time::Instant::now().duration_since(*at) < PLUGIN_OUTPUT_BUS_CACHE_TTL)
                    .then(|| (labels.clone(), routing.clone()))
            })
        });
        if let Some((labels, routing)) = hit {
            return (true, labels, routing);
        }
    }
    let json = if force {
        core.plugin_output_buses_reprobe_diagnostic_json(track_id, slot)
    } else {
        core.plugin_output_buses_diagnostic_json(track_id, slot)
    };
    let (ok, labels, routing) = parse_plugin_output_bus_rows(&json);
    if ok {
        PLUGIN_OUTPUT_BUS_CACHE.with(|cache| {
            cache.borrow_mut().insert(
                key,
                (std::time::Instant::now(), labels.clone(), routing.clone()),
            );
        });
    }
    (ok, labels, routing)
}

/// Drops one slot's cached manifest rows so the next read re-asks the
/// core diagnostic (ENABLE OUTPUTS uses this: the manifest itself is
/// unchanged, but the routing readback in the envelope moved).
fn invalidate_cached_plugin_output_buses(core: &HirariCore, track_id: u32, slot: u32) {
    let key = (core as *const HirariCore as usize, track_id, slot);
    PLUGIN_OUTPUT_BUS_CACHE.with(|cache| {
        cache.borrow_mut().remove(&key);
    });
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
                if plugin_count == 0 {
                    rows.push(readable_caption(
                        "No effects inserted — use + below to add one.",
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
                let add_button =
                    ButtonView::new(format!("ADD {}", plugin_name(add_type_state.get(), 0)))
                        .content(icon("add"))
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

    #[test]
    fn bypass_remove_and_add_report_lock_and_core_refusals() {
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
                app.arrange_locked.set(true);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                assert_eq!(plugin_types(&app.tracks.get(), track), vec![2, 3]);
                let bypass_flags = |core: &HirariCore| {
                    HirariAmeApp::read_arrange_tracks(core)
                        .iter()
                        .find(|item| item.id == track)
                        .map(|item| item.plugin_bypass.clone())
                        .unwrap_or_default()
                };
                let bypass_before = bypass_flags(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();

                // While locked, each chain button is refused in the
                // status line (the move buttons' idiom) and the chain
                // is untouched — never a silent dead click.
                for (action, expected) in [
                    ("plugin.bypass.0", "PLUGIN BYPASS REJECTED"),
                    ("plugin.remove.0", "PLUGIN REMOVE REJECTED"),
                    ("plugin.add", "PLUGIN ADD REJECTED"),
                ] {
                    harness.app().status.set("IDLE".to_owned());
                    let button = harness
                        .find_button_by_action(action)
                        .expect("chain button must paint on the plugin row");
                    assert!(harness.click_button(button).unwrap());
                    assert_eq!(harness.app().status.get(), expected);
                    assert_eq!(
                        plugin_types(&HirariAmeApp::read_arrange_tracks(&core), track),
                        vec![2, 3],
                        "a locked {action} click must not touch the chain"
                    );
                }
                assert_eq!(
                    bypass_flags(&core),
                    bypass_before,
                    "a locked bypass click must not touch the bypass flags"
                );

                // Unlocked, the bypass still applies and reports nothing.
                harness.app().arrange_locked.set(false);
                let _ = harness.refresh();
                harness.app().status.set("IDLE".to_owned());
                let bypass = harness
                    .find_button_by_action("plugin.bypass.0")
                    .expect("bypass button must paint on the plugin row");
                assert!(harness.click_button(bypass).unwrap());
                assert_eq!(harness.app().status.get(), "IDLE");
                assert_eq!(
                    bypass_flags(&core).first().copied().unwrap_or(false),
                    true,
                    "an unlocked bypass click must flip the flag in the core"
                );

                // Core refusal: drop the track under the painted row;
                // the same click must now report instead of vanishing.
                assert!(core.remove_track(track));
                harness.app().status.set("IDLE".to_owned());
                let bypass = harness
                    .find_button_by_action("plugin.bypass.0")
                    .expect("painted row must still resolve before any refresh");
                let _ = harness.click_button(bypass);
                assert_eq!(harness.app().status.get(), "PLUGIN BYPASS REJECTED");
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

    #[test]
    fn output_bus_rows_parse_manifest_and_skip_unavailable_slots() {
        let (ok, rows, routing) = parse_plugin_output_bus_rows(
            r#"{"ok":true,"routing":"not_yet_routed","output_buses":[
                {"index":0,"name":"Main","channels":2,"layout":"stereo","speaker_arrangement":3,"bus_type":"main","flags":1},
                {"index":1,"name":"","channels":2,"layout":"stereo","speaker_arrangement":3,"bus_type":"aux","flags":0},
                {"index":2,"channels":6,"layout":"custom"}
            ]}"#,
        );
        assert!(ok);
        assert_eq!(
            rows,
            vec![
                "Out 1 · Main · stereo · main · 2ch".to_owned(),
                "Out 2 · stereo · aux · 2ch".to_owned(),
                "Out 3 · custom · 6ch".to_owned(),
            ]
        );
        assert_eq!(routing, "not_yet_routed");
        let (ok, rows, routing) = parse_plugin_output_bus_rows(
            r#"{"ok":true,"routing":"aux_routed","aux_bindings":[{"bus_index":1,"destination_id":9,"gain":1.0}],"output_buses":[]}"#,
        );
        assert!(ok);
        assert_eq!(
            routing, "aux_routed",
            "the ENABLE readback must survive parsing for the strip caption"
        );
        let (ok, rows, routing) = parse_plugin_output_bus_rows(
            r#"{"ok":false,"code":"sandbox_slot_unavailable","output_buses":[]}"#,
        );
        assert!(!ok);
        assert!(rows.is_empty());
        assert_eq!(
            routing, "not_yet_routed",
            "an absent routing field reads as the honest default"
        );
        let (ok, rows, _) = parse_plugin_output_bus_rows(r#"{"ok":true,"output_buses":[]}"#);
        assert!(ok, "probed-but-unknown manifest is still a probe answer");
        assert!(rows.is_empty());
    }

    #[test]
    fn builtin_plugin_row_paints_no_output_bus_section() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                assert!(core.add_plugin(track, 0), "builtin limiter slot");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.selected_plugin.set(0);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();
                assert!(
                    harness
                        .find_button_by_action("plugin.output_buses_reprobe.0")
                        .is_none(),
                    "built-in inserts have no probe manifest to show or re-probe"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    // --- ARA section -------------------------------------------------
    //
    // No ARA-capable sandbox fixture exists in the hirari-ui tests
    // (the only `ara2` uses here read region audio), and planting
    // one would need a real ARA plug-in binary, so the painted
    // picker/BIND path is covered by the pure gating, parsing,
    // resolution, and cycling helpers below plus the thread-local
    // pick store the picker button writes. The checked wrappers
    // the buttons call are exercised against a real headless core,
    // and the harness test pins that a non-ARA track paints no
    // ARA section at all.

    fn write_constant_wav(path: &std::path::Path, frames: u32, sample: i16) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn ara_fixture_directory(label: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "hirari-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        directory
    }

    fn seed_audio_regions(core: &HirariCore, directory: &std::path::Path) -> (u32, Vec<u32>) {
        assert!(
            core.apply_audio_config(48_000, 512),
            "offline engine must accept the fixture sample rate"
        );
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        for (index, at_beat) in [(1u32, 0.0f64), (2u32, 4.0f64)] {
            let wav = directory.join(format!("ara-strip-take-{index}.wav"));
            write_constant_wav(&wav, 4_800, 8192);
            assert!(
                core.add_region(track, wav.to_str().expect("wav path"), at_beat),
                "fixture region {index} must import"
            );
        }
        let regions = HirariAmeApp::read_arrange_tracks(core)
            .iter()
            .find(|candidate| candidate.id == track)
            .map(ara_audio_regions)
            .unwrap_or_default();
        assert_eq!(regions.len(), 2, "mirror must carry both audio regions");
        (track, regions.into_iter().map(|(id, _)| id).collect())
    }

    #[test]
    fn ara_editor_state_gate_requires_available_sandbox_slot() {
        let capable = parse_ara_editor_state(
            r#"{"ok":true,"available":true,"created":true,"selection_notified":true,"attached":false}"#,
        );
        assert!(ara_editor_state_is_capable(&capable));
        // A sandbox slot without a bound ARA session reports ok
        // with available false: present, but not ARA-capable.
        let unbound = parse_ara_editor_state(r#"{"ok":true,"available":false}"#);
        assert!(!ara_editor_state_is_capable(&unbound));
        // A built-in insert has no sandbox slot at all.
        let missing =
            parse_ara_editor_state(r#"{"ok":false,"code":"ara2_sandbox_slot_unavailable"}"#);
        assert!(!ara_editor_state_is_capable(&missing));
        assert!(!ara_editor_state_is_capable(&parse_ara_editor_state(
            "not json"
        )));
        assert!(!ara_editor_state_is_capable(&parse_ara_editor_state("")));
    }

    #[test]
    fn ara_bound_document_region_parses_track_scoped_region() {
        let bound =
            r#"{"ok":true,"document":{"plugin_id":"Melodyne","region_id":"track:3:region:7"}}"#;
        assert_eq!(ara_bound_document_region(bound, 3), Some(7));
        assert_eq!(ara_bound_document_region(bound, 4), None);
        assert_eq!(
            ara_bound_document_region(r#"{"ok":true,"document":null}"#, 3),
            None
        );
        assert_eq!(
            ara_bound_document_region(
                r#"{"ok":true,"document":{"region_id":"track:3:region:0"}}"#,
                3
            ),
            None
        );
        assert_eq!(ara_bound_document_region("not json", 3), None);
    }

    fn ara_clip(id: i32, name: &str, midi: bool) -> crate::ui_shared::arrange_model::ArrangeClip {
        crate::ui_shared::arrange_model::ArrangeClip {
            id,
            name: name.to_owned(),
            start_beat: 0.0,
            length_beats: 4.0,
            midi,
            midi_onsets: None,
            sync_group: 0,
            trim_start: 0.0,
            trim_end: 1.0,
            reverse: false,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            gain: 1.0,
            pitch_semitones: 0.0,
            loop_count: 1,
            muted: false,
            locked: false,
            warp_markers: Vec::new(),
            source_length: 4_800,
            hitpoints: Vec::new(),
            source_offset: 0,
            source_sample_rate: 0.0,
            comp_takes: Vec::new(),
        }
    }

    fn ara_track(clips: Vec<crate::ui_shared::arrange_model::ArrangeClip>) -> ArrangeTrack {
        ArrangeTrack {
            id: 5,
            name: "Vox".to_owned(),
            kind: "Audio".to_owned(),
            color: [120, 130, 140],
            clips,
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: vec![u32::MAX],
            plugin_bypass: vec![false],
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden: false,
            stack_collapsed: false,
        }
    }

    #[test]
    fn ara_audio_regions_skip_midi_and_label_unnamed_clips() {
        let track = ara_track(vec![
            ara_clip(7, "Lead Vocal", false),
            ara_clip(-1, "", true),
            ara_clip(9, "", false),
            ara_clip(7, "Lead Vocal (dup)", false),
            ara_clip(0, "Zero", false),
        ]);
        assert_eq!(
            ara_audio_regions(&track),
            vec![(7, "Lead Vocal".to_owned()), (9, "Region 9".to_owned())]
        );
        assert!(ara_audio_regions(&ara_track(vec![ara_clip(-2, "", true)])).is_empty());
    }

    #[test]
    fn ara_region_resolution_prefers_pick_then_bound_then_first_and_cycles() {
        let regions = vec![
            (7, "A".to_owned()),
            (9, "B".to_owned()),
            (11, "C".to_owned()),
        ];
        assert_eq!(resolve_ara_region(&regions, None, Some(9)).unwrap().0, 9);
        assert_eq!(
            resolve_ara_region(&regions, Some(11), Some(9)).unwrap().0,
            11
        );
        // A stale pick (region deleted) falls back to the bound
        // region, then to the first region.
        assert_eq!(
            resolve_ara_region(&regions, Some(99), Some(9)).unwrap().0,
            9
        );
        assert_eq!(resolve_ara_region(&regions, Some(99), None).unwrap().0, 7);
        assert_eq!(resolve_ara_region(&regions, None, None).unwrap().0, 7);
        assert_eq!(resolve_ara_region(&[], Some(7), Some(7)), None);
        assert_eq!(next_ara_region(&regions, Some(7)), Some(9));
        assert_eq!(next_ara_region(&regions, Some(9)), Some(11));
        assert_eq!(next_ara_region(&regions, Some(11)), Some(7), "picker wraps");
        assert_eq!(next_ara_region(&regions, Some(99)), Some(7));
        assert_eq!(next_ara_region(&regions, None), Some(7));
        assert_eq!(next_ara_region(&[], Some(7)), None);
        // The thread-local store the picker button writes survives
        // a repaint resolution and is scoped per (core, track, slot).
        note_ara_region_picked(4242, 5, 0, 11);
        assert_eq!(ara_picked_region(4242, 5, 0), Some(11));
        assert_eq!(ara_picked_region(4242, 5, 1), None);
        assert_eq!(ara_picked_region(7, 5, 0), None);
        assert_eq!(
            resolve_ara_region(&regions, ara_picked_region(4242, 5, 0), Some(9))
                .unwrap()
                .0,
            11
        );
    }

    #[test]
    fn ara_diagnostic_parse_carries_counts_codes_and_messages() {
        let bound = parse_ara_diagnostic(
            r#"{"ok":true,"operation":"ara2_bind_region_document","track_id":3,"region_id":7,"sample_count":4800}"#,
        );
        assert!(bound.ok);
        assert_eq!(bound.region_id, Some(7));
        assert_eq!(ara_diagnostic_suffix(&bound), "");
        let harvested = parse_ara_diagnostic(
            r#"{"ok":true,"operation":"ara2_harvest_and_apply","region_id":7,"segments":12}"#,
        );
        assert!(harvested.ok);
        assert_eq!(harvested.segments, Some(12));
        let refused = parse_ara_diagnostic(
            r#"{"ok":false,"code":"ara2_source_unavailable","message":"no frames"}"#,
        );
        assert!(!refused.ok);
        assert_eq!(
            ara_diagnostic_suffix(&refused),
            " · ara2_source_unavailable · no frames"
        );
        let garbage = parse_ara_diagnostic("not json");
        assert!(!garbage.ok);
        assert_eq!(ara_diagnostic_suffix(&garbage), "");
    }

    #[test]
    fn ara_checked_calls_reach_core_diagnostics() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = ara_fixture_directory("ara-strip-checked");
                let (track, region_ids) = seed_audio_regions(&core, &directory);
                let (first, second) = (region_ids[0], region_ids[1]);
                // BIND reaches the real endpoint bind for either
                // region, and the bound document is then the
                // picker's default source.
                let bound = ara_bind_region_checked(&core, "Test ARA", track, first);
                assert!(bound.ok, "bind must succeed: {bound:?}");
                assert_eq!(bound.region_id, Some(first));
                assert_eq!(
                    ara_bound_document_region(&core.ara2_document_snapshot_json(), track),
                    Some(first)
                );
                let rebound = ara_bind_region_checked(&core, "Test ARA", track, second);
                assert!(rebound.ok, "rebind to the second region must succeed");
                assert_eq!(
                    ara_bound_document_region(&core.ara2_document_snapshot_json(), track),
                    Some(second)
                );
                let unknown = ara_bind_region_checked(&core, "Test ARA", track, 999);
                assert!(!unknown.ok);
                assert_eq!(unknown.code.as_deref(), Some("ara2_source_unavailable"));
                // With the document bound but no sandbox slot, the
                // harvest and session-unbind calls report the
                // missing slot instead of inventing success.
                let harvest = ara_harvest_and_apply_checked(&core, track, 0, second);
                assert!(!harvest.ok);
                assert_eq!(
                    harvest.code.as_deref(),
                    Some("ara2_sandbox_slot_unavailable")
                );
                let unbind = ara_unbind_session_checked(&core, track, 0, second);
                assert!(!unbind.ok);
                assert_eq!(
                    unbind.code.as_deref(),
                    Some("ara2_sandbox_slot_unavailable")
                );
                // And the gating signal agrees: no sandbox slot on
                // this track is editor-capable.
                let editor_state =
                    parse_ara_editor_state(&core.ara2_editor_view_state_json(track, 0));
                assert!(!ara_editor_state_is_capable(&editor_state));
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn ara_section_absent_for_non_ara_track() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let directory = ara_fixture_directory("ara-strip-absent");
                let (track, _) = seed_audio_regions(&core, &directory);
                assert!(core.add_plugin(track, 0), "built-in limiter slot");
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.selected_plugin.set(0);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1000,
                    },
                )
                .unwrap();
                assert!(
                    harness.find_button_by_action("plugin.add").is_some(),
                    "the plugin strip itself must paint"
                );
                for action in [
                    "plugin.ara_region",
                    "plugin.ara_bind",
                    "plugin.ara_unbind",
                    "plugin.ara_harvest",
                ] {
                    assert!(
                        harness.find_button_by_action(action).is_none(),
                        "non-ARA track must paint no {action} control"
                    );
                }
                let _ = std::fs::remove_dir_all(&directory);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
