use crate::ameui::*;

/// One saved whole-track preset as `list_track_presets_json` reports it:
/// the preset name, the captured track kind, the preset file path, the
/// captured chain length, and the name of the track it was saved from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TrackPresetRow {
    name: String,
    kind: String,
    path: String,
    plugin_count: usize,
    source_track_name: String,
}

/// Parses `HirariCore::list_track_presets_json`. `None` is the
/// unavailable/malformed response, kept distinct from an empty (but
/// readable) list.
fn parse_list_track_presets(json: &str) -> Option<Vec<TrackPresetRow>> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let entries = value.get("presets")?.as_array()?;
    Some(
        entries
            .iter()
            .filter_map(|entry| {
                Some(TrackPresetRow {
                    name: entry.get("name")?.as_str()?.to_owned(),
                    kind: entry
                        .get("kind")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    path: entry.get("path")?.as_str()?.to_owned(),
                    plugin_count: usize::try_from(entry.get("plugin_count")?.as_u64()?).ok()?,
                    source_track_name: entry
                        .get("source_track_name")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                })
            })
            .collect(),
    )
}

/// Whether a bridge diagnostic response (`{"ok":true,...}`) accepted
/// the call. Mirrors the plugin-manager card's helper.
fn diagnostic_ok(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

/// The human message of a refused diagnostic (`message`, else `code`),
/// for the feedback line after a failed save/apply. A kind mismatch
/// surfaces here as its code (`track_preset_kind_mismatch`).
fn diagnostic_message(response: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(response).ok()?;
    value
        .get("message")
        .and_then(serde_json::Value::as_str)
        .filter(|message| !message.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
}

fn elide_preset_label(label: &str, max_chars: usize) -> String {
    if label.chars().count() <= max_chars {
        return label.to_owned();
    }
    if max_chars == 0 {
        return String::new();
    }
    if max_chars == 1 {
        return "…".to_owned();
    }
    let kept: String = label.chars().take(max_chars - 1).collect();
    format!("{}…", kept.trim_end())
}

/// Row label for one saved preset: name, captured kind, chain length,
/// and the source track it was saved from.
fn track_preset_row_label(row: &TrackPresetRow) -> String {
    let source = if row.source_track_name.trim().is_empty() {
        "unknown track".to_owned()
    } else {
        row.source_track_name.clone()
    };
    elide_preset_label(
        &format!(
            "{} · {} · {} plugin(s) · from {}",
            row.name, row.kind, row.plugin_count, source
        ),
        88,
    )
}

fn track_presets_footer(
    presets: &Option<Vec<TrackPresetRow>>,
    page_start: usize,
    page_end: usize,
) -> String {
    match presets {
        None => "Track presets unavailable — engine not ready.".to_owned(),
        Some(rows) if rows.is_empty() => {
            "No track presets yet — save the selected track above to reuse its chain.".to_owned()
        }
        Some(rows) if rows.len() > TRACK_PRESET_VISIBLE_ROWS => format!(
            "Showing track presets {}–{page_end} of {} — \
             APPLY replaces the selected track's chain and strip settings \
             as one undo step.",
            page_start + 1,
            rows.len()
        ),
        Some(rows) => format!(
            "{} track preset(s) — APPLY replaces the selected track's chain \
             and strip settings as one undo step.",
            rows.len()
        ),
    }
}

/// The page the fixed slots paint: `[start, end)` global indexes into
/// the saved-preset listing, at most one page long. An unaligned or
/// stale `page_start` aligns down and clamps to the last page, so a
/// stored page can never point past the end of the listing.
fn track_presets_page_range(page_start: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let last_start = (total - 1) / TRACK_PRESET_VISIBLE_ROWS * TRACK_PRESET_VISIBLE_ROWS;
    let start =
        (page_start / TRACK_PRESET_VISIBLE_ROWS * TRACK_PRESET_VISIBLE_ROWS).min(last_start);
    (start, (start + TRACK_PRESET_VISIBLE_ROWS).min(total))
}

/// Page start for the NEXT button: the page after the current one in
/// the listed (name-sorted) order, or `None` when already on the last
/// page (the button stays disabled).
fn track_presets_next_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = track_presets_page_range(page_start, total);
    let next = start + TRACK_PRESET_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the PREVIOUS button: the page before the current
/// one, or `None` when already on the first page (disabled then).
fn track_presets_previous_page_start(page_start: usize, total: usize) -> Option<usize> {
    let (start, _) = track_presets_page_range(page_start, total);
    (start > 0).then(|| start - TRACK_PRESET_VISIBLE_ROWS)
}

/// Preset slots the card always paints, whether or not that many
/// presets exist yet. Fixed like the plugin-manager card: the saved
/// list changes between frames (a save adds a row), and a
/// mid-rebuild insertion is exactly what the retained layout cannot
/// absorb — with fixed slots a change only alters slot contents,
/// never the node census. The slots paint one page of the listed
/// presets at a time (see [`track_presets_page_range`]); presets past
/// the current page stay reachable through the NEXT / PREVIOUS
/// buttons instead of being cut off below the first page.
const TRACK_PRESET_VISIBLE_ROWS: usize = 4;

/// Fixed slot-row height, identical for entry and pad slots (see the
/// slot-count note on [`TRACK_PRESET_VISIBLE_ROWS`]).
const TRACK_PRESET_ROW_HEIGHT: u32 = 36;

// In-progress preset-name editor text. The card has no app-owned state
// slot, so the draft lives in a thread-local side table (the
// plugin-manager scan-path precedent) and survives view rebuilds; a
// successful SAVE clears it. An empty draft saves under the selected
// track's name.
thread_local! {
    static TRACK_PRESET_NAME_DRAFT: std::cell::RefCell<String> =
        std::cell::RefCell::new(String::new());
}

fn track_preset_name_draft() -> String {
    TRACK_PRESET_NAME_DRAFT.with(|draft| draft.borrow().clone())
}

fn set_track_preset_name_draft(text: String) {
    TRACK_PRESET_NAME_DRAFT.with(|draft| *draft.borrow_mut() = text);
}

fn clear_track_preset_name_draft() {
    TRACK_PRESET_NAME_DRAFT.with(|draft| draft.borrow_mut().clear());
}

// First index of the preset page the fixed slots paint. Like the name
// draft above, the card has no app-owned state slot for this, so the
// page lives in a thread-local side table and survives view rebuilds;
// NEXT / PREVIOUS move it by one page. [`track_presets_page_range`]
// clamps a stale start (a preset deleted elsewhere) to the last page.
thread_local! {
    static TRACK_PRESET_PAGE_START: std::cell::RefCell<usize> =
        std::cell::RefCell::new(0);
}

fn track_preset_page_start() -> usize {
    TRACK_PRESET_PAGE_START.with(|page_start| *page_start.borrow())
}

fn set_track_preset_page_start(page_start: usize) {
    TRACK_PRESET_PAGE_START.with(|slot| *slot.borrow_mut() = page_start);
}

/// SAVE commit: resolves the effective name (draft, else the selected
/// track's name), calls the core diagnostic, and only clears the draft
/// and reports success when the core accepts. The painted list re-reads
/// the presets directory, so a refused save never moves it.
fn save_track_preset_from_draft(
    core: &HirariCore,
    track_id: u32,
    track_name: &str,
    status: &State<String>,
    feedback: &State<Option<String>>,
) -> bool {
    if track_id == 0 {
        status.set("TRACK PRESET SAVE FAILED".to_owned());
        feedback.set(Some(
            "Save track preset failed: no track selected".to_owned(),
        ));
        return false;
    }
    let draft = track_preset_name_draft();
    let effective = if draft.trim().is_empty() {
        track_name.trim().to_owned()
    } else {
        draft.trim().to_owned()
    };
    if effective.is_empty() {
        status.set("TRACK PRESET SAVE FAILED".to_owned());
        feedback.set(Some(
            "Save track preset failed: preset name is empty".to_owned(),
        ));
        return false;
    }
    let response = core.save_track_preset_json(track_id, &effective);
    if diagnostic_ok(&response) {
        clear_track_preset_name_draft();
        status.set(format!("TRACK PRESET SAVED · {effective}"));
        feedback.set(None);
        true
    } else {
        let message = diagnostic_message(&response)
            .unwrap_or_else(|| "the engine save was refused".to_owned());
        status.set("TRACK PRESET SAVE FAILED".to_owned());
        feedback.set(Some(format!("Save track preset failed: {message}")));
        false
    }
}

/// COPY commit for the strip-settings clipboard: captures the track's
/// chain + strip settings through the core preset machinery
/// (`capture_track_strip_preset_json`, the in-memory twin of the preset
/// SAVE above) and stores the preset JSON for a later paste. Read-only,
/// so the edit lock does not gate it (the note/clipboard-copy precedent).
pub(crate) fn copy_strip_settings(
    core: &HirariCore,
    track_id: u32,
    clipboard: &State<Option<StripSettingsClipboard>>,
    status: &State<String>,
    feedback: &State<Option<String>>,
) -> bool {
    if track_id == 0 {
        status.set("STRIP COPY FAILED".to_owned());
        feedback.set(Some(
            "Copy strip settings failed: no track selected".to_owned(),
        ));
        return false;
    }
    let response = core.capture_track_strip_preset_json(track_id);
    if !diagnostic_ok(&response) {
        let message = diagnostic_message(&response)
            .unwrap_or_else(|| "the engine refused the copy".to_owned());
        status.set("STRIP COPY FAILED".to_owned());
        feedback.set(Some(format!("Copy strip settings failed: {message}")));
        return false;
    }
    let value: serde_json::Value = match serde_json::from_str(&response) {
        Ok(value) => value,
        Err(_) => {
            status.set("STRIP COPY FAILED".to_owned());
            feedback.set(Some(
                "Copy strip settings failed: the capture response was unreadable".to_owned(),
            ));
            return false;
        }
    };
    let Some(preset_json) = value
        .get("preset_json")
        .and_then(serde_json::Value::as_str)
        .filter(|json| !json.trim().is_empty())
    else {
        status.set("STRIP COPY FAILED".to_owned());
        feedback.set(Some(
            "Copy strip settings failed: the capture returned no preset".to_owned(),
        ));
        return false;
    };
    let source_track_name = value
        .get("source_track_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let kind = value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let plugin_count = value
        .get("plugin_count")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize;
    clipboard.set(Some(StripSettingsClipboard {
        source_track_id: track_id,
        source_track_name: source_track_name.clone(),
        kind: kind.clone(),
        plugin_count,
        preset_json: preset_json.to_owned(),
    }));
    status.set(format!(
        "STRIP SETTINGS COPIED · {source_track_name} ({kind}, {plugin_count} plugin(s))"
    ));
    feedback.set(None);
    true
}

/// One refused paste target as the core reports it, rendered as one
/// feedback sentence naming the track and the refusal reason.
fn strip_paste_skipped_sentence(entry: &serde_json::Value) -> String {
    let track_id = entry
        .get("track_id")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let track_name = entry
        .get("track_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let label = if track_name.trim().is_empty() {
        format!("Track {track_id}")
    } else {
        track_name.to_owned()
    };
    let code = entry
        .get("code")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("refused");
    match code {
        "track_preset_kind_mismatch" => {
            let preset_kind = entry
                .get("preset_kind")
                .and_then(serde_json::Value::as_str)
                .filter(|kind| !kind.trim().is_empty())
                .unwrap_or("?");
            let track_kind = entry
                .get("track_kind")
                .and_then(serde_json::Value::as_str)
                .filter(|kind| !kind.trim().is_empty())
                .unwrap_or("?");
            format!(
                "{label} refused: kind mismatch ({preset_kind} settings do not fit a {track_kind} track)"
            )
        }
        "track_not_found" => format!("{label} refused: track not found"),
        "invalid_track_id" => format!("{label} refused: invalid track id"),
        // The core refuses a paste onto the clipboard's own source
        // track before mutating (a self-paste would rebuild the whole
        // chain); the feedback says so plainly instead of echoing the
        // code.
        "track_strip_paste_to_source_track" => {
            format!("{label} refused: already the source track — nothing pasted")
        }
        other => format!("{label} refused: {other}"),
    }
}

/// The core failure detail of a paste response: its `message` when
/// present, else its `code`. `None` when the response carries neither.
fn strip_paste_core_detail(value: &serde_json::Value) -> Option<String> {
    value
        .get("message")
        .and_then(serde_json::Value::as_str)
        .filter(|message| !message.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .filter(|code| !code.trim().is_empty())
                .map(str::to_owned)
        })
}

/// Feedback line for a refused paste (`ok == false`). The core detail
/// (message, else code) always leads, in addition to any per-track
/// skipped sentences, so a failure that also skipped targets —
/// `track_strip_paste_transaction_unavailable` refused before any
/// mutation, or a mid-paste abort failure with `rolled_back == false`
/// whose mutations may be partially applied without undo grouping —
/// never reads as a plain kind-mismatch skip. When the core detail
/// does not already say so, a `rolled_back == false` refusal appends
/// the partial-application warning explicitly.
fn strip_paste_failure_feedback(
    value: &serde_json::Value,
    skipped: &[serde_json::Value],
) -> String {
    let detail =
        strip_paste_core_detail(value).unwrap_or_else(|| "the engine refused the paste".to_owned());
    let mut feedback = format!("Paste strip settings failed: {detail}");
    if !skipped.is_empty() {
        let sentences: Vec<String> = skipped.iter().map(strip_paste_skipped_sentence).collect();
        feedback.push_str("; ");
        feedback.push_str(&sentences.join("; "));
    }
    if value
        .get("rolled_back")
        .and_then(serde_json::Value::as_bool)
        == Some(false)
        && !detail.contains("partially applied")
    {
        feedback.push_str("; mutations may be partially applied without undo grouping");
    }
    feedback
}

/// Whether a refused paste may have mutated tracks in the core, so the
/// arrangement mirror must be re-read even though the paste failed:
/// an abort that could not roll back (`rolled_back == false`, the
/// core's applied list is empty on that path despite possible partial
/// mutations), or any reported applied tracks on a failure.
fn strip_paste_failure_needs_mirror_refresh(
    value: &serde_json::Value,
    applied: &[serde_json::Value],
) -> bool {
    value
        .get("rolled_back")
        .and_then(serde_json::Value::as_bool)
        == Some(false)
        || !applied.is_empty()
}

/// Formats one `paste_track_strip_preset_json` response into the
/// status/feedback lines and mirror refresh. Split from
/// [`paste_strip_settings`] so the failure honesty paths (core
/// message/code surfaced alongside skipped sentences, mirror refresh
/// after a partially applied abort failure) are testable with
/// synthetic core responses. Success and honest partial-success
/// captions are unchanged.
#[allow(clippy::too_many_arguments)]
fn apply_strip_paste_response(
    core: &HirariCore,
    source_track_name: &str,
    response: &str,
    tracks: &State<Vec<ArrangeTrack>>,
    status: &State<String>,
    feedback: &State<Option<String>>,
) -> bool {
    let value: serde_json::Value = match serde_json::from_str(response) {
        Ok(value) => value,
        Err(_) => {
            status.set("STRIP PASTE FAILED".to_owned());
            feedback.set(Some(
                "Paste strip settings failed: the engine response was unreadable".to_owned(),
            ));
            return false;
        }
    };
    let applied = value
        .get("applied")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let skipped = value
        .get("skipped")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    // A refusal is `ok == false` (the core's failure responses always
    // carry it, with an empty applied list — even when an abort that
    // could not roll back may have left partial mutations behind), or,
    // for legacy responses without the flag, an empty applied list.
    let failed =
        value.get("ok").and_then(serde_json::Value::as_bool) == Some(false) || applied.is_empty();
    if failed {
        if strip_paste_failure_needs_mirror_refresh(&value, &applied) {
            tracks.set(HirariAmeApp::read_arrange_tracks(core));
        }
        status.set("STRIP PASTE FAILED".to_owned());
        feedback.set(Some(strip_paste_failure_feedback(&value, &skipped)));
        return false;
    }
    tracks.set(HirariAmeApp::read_arrange_tracks(core));
    if skipped.is_empty() {
        let names: Vec<String> = applied
            .iter()
            .map(|entry| {
                let track_id = entry
                    .get("track_id")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                let track_name = entry
                    .get("track_name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if track_name.trim().is_empty() {
                    format!("Track {track_id}")
                } else {
                    track_name.to_owned()
                }
            })
            .collect();
        status.set(format!(
            "STRIP SETTINGS PASTED · {source_track_name} → {}",
            names.join(", ")
        ));
        feedback.set(None);
    } else {
        status.set(format!(
            "STRIP SETTINGS PASTED · {} of {} track(s)",
            applied.len(),
            applied.len() + skipped.len()
        ));
        let sentences: Vec<String> = skipped.iter().map(strip_paste_skipped_sentence).collect();
        feedback.set(Some(sentences.join("; ")));
    }
    true
}

/// PASTE commit for the strip-settings clipboard: applies the copied
/// preset to every target through `paste_track_strip_preset_json`,
/// which opens ONE undo transaction for the whole paste and refuses
/// kind mismatches per track before mutating — including a target
/// that is the clipboard's own source track, which the core refuses
/// by name (`track_strip_paste_to_source_track`) leaving its chain
/// untouched, so this helper needs no source pre-filter of its own.
/// Applied tracks refresh
/// the arrangement mirror; skipped tracks are named in the feedback
/// line (a partial paste is still one undo step). A refused paste
/// surfaces the core message/code alongside the skipped sentences,
/// and a failure that may have partially applied (`rolled_back ==
/// false`) refreshes the mirror too, so the partial mutations are
/// neither hidden nor stale. The edit lock gates
/// the paste, like the clip clipboard paste.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paste_strip_settings(
    core: &HirariCore,
    clipboard: &State<Option<StripSettingsClipboard>>,
    target_track_ids: &[u32],
    locked: bool,
    tracks: &State<Vec<ArrangeTrack>>,
    status: &State<String>,
    feedback: &State<Option<String>>,
) -> bool {
    if locked {
        feedback.set(Some("Arrange is locked".to_owned()));
        return false;
    }
    let Some(snapshot) = clipboard.get() else {
        status.set("STRIP PASTE FAILED".to_owned());
        feedback.set(Some(
            "Paste strip settings failed: clipboard empty — copy a track's strip settings first"
                .to_owned(),
        ));
        return false;
    };
    if target_track_ids.is_empty() {
        status.set("STRIP PASTE FAILED".to_owned());
        feedback.set(Some(
            "Paste strip settings failed: no target tracks".to_owned(),
        ));
        return false;
    }
    let response = core.paste_track_strip_preset_json(&snapshot.preset_json, target_track_ids);
    apply_strip_paste_response(
        core,
        &snapshot.source_track_name,
        &response,
        tracks,
        status,
        feedback,
    )
}
