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
