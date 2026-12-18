//! View cards for the AmeUI shell.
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
const TRACK_PRESET_ROW_HEIGHT: u32 = 28;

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

impl HirariAmeApp {
    pub(crate) fn track_presets_card_view(&self) -> View {
        // TRACK PRESETS card (PLUGINS page, trailing after the plugin
        // manager card): save the selected track's whole chain + strip
        // settings as a named preset file, and apply any saved preset
        // back onto the selected track. The preset list is a cheap
        // directory read in the core, re-read at paint like the
        // manager's missing/changed diagnostics; it is still gated to
        // the PLUGINS page because describe() builds every card on
        // every page and off-page views are discarded here anyway.
        let tracks = self.tracks.get();
        let selected_id = self.piano_track.get();
        let selected = tracks.iter().find(|track| track.id == selected_id);
        let selected_name = selected
            .map(|track| track.name.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!("Track {selected_id}"));

        let presets: Option<Vec<TrackPresetRow>> = if self.workspace_screen.get() == "PLUGINS" {
            self.core
                .as_ref()
                .map(|core| parse_list_track_presets(&core.list_track_presets_json()))
                .unwrap_or(None)
        } else {
            self.core.as_ref().map(|_| Vec::new())
        };
        let preset_count = presets.as_ref().map_or(0, Vec::len);

        let mut rows: Vec<View> = Vec::new();
        rows.push(View::HStack(vec![
            icon("save"),
            View::Text("TRACK PRESETS".to_owned()),
            View::Caption(format!("{preset_count} saved")),
        ]));
        rows.push(
            View::HStack(vec![
                View::Caption(format!("Selected: {selected_name}")),
                View::Spacer,
            ])
            .frame(None, Some(TRACK_PRESET_ROW_HEIGHT)),
        );

        // Name draft + SAVE: an empty draft saves under the selected
        // track's name (the core applies the same default).
        let draft_state = track_preset_name_draft();
        let submit_core = self.core.clone();
        let submit_status = self.status.clone();
        let submit_feedback = self.transport_feedback.clone();
        let submit_track_id = selected_id;
        let submit_track_name = selected_name.clone();
        let name_field = TextFieldView::new(draft_state, "track preset name")
            .change_action_id("track_presets.name.text")
            .submit_action_id("track_presets.save")
            .on_change(move |value| set_track_preset_name_draft(value))
            .on_submit(move || {
                if let Some(core) = &submit_core {
                    save_track_preset_from_draft(
                        core,
                        submit_track_id,
                        &submit_track_name,
                        &submit_status,
                        &submit_feedback,
                    );
                }
            });
        let save_core = self.core.clone();
        let save_status = self.status.clone();
        let save_feedback = self.transport_feedback.clone();
        let save_track_id = selected_id;
        let save_track_name = selected_name.clone();
        let save_button = ButtonView::new("SAVE CURRENT AS PRESET")
            .action_id("track_presets.save")
            .tooltip("Save the selected track's chain and strip settings as a preset")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &save_core {
                    save_track_preset_from_draft(
                        core,
                        save_track_id,
                        &save_track_name,
                        &save_status,
                        &save_feedback,
                    );
                }
            });
        rows.push(
            View::HStack(vec![View::from(name_field).grow(1), save_button.into()])
                .frame(None, Some(TRACK_PRESET_ROW_HEIGHT)),
        );

        rows.push(View::Caption("SAVED PRESETS".to_owned()));
        let preset_rows: &[TrackPresetRow] = presets.as_deref().unwrap_or(&[]);
        let (page_start, page_end) =
            track_presets_page_range(track_preset_page_start(), preset_rows.len());
        for slot in 0..TRACK_PRESET_VISIBLE_ROWS {
            match preset_rows.get(page_start + slot) {
                Some(entry) => {
                    let label = track_preset_row_label(entry);
                    let apply_core = self.core.clone();
                    let apply_tracks = self.tracks.clone();
                    let apply_status = self.status.clone();
                    let apply_feedback = self.transport_feedback.clone();
                    let apply_track_id = selected_id;
                    let apply_track_name = selected_name.clone();
                    let apply_path = entry.path.clone();
                    let apply_name = entry.name.clone();
                    let apply_button = ButtonView::new("APPLY")
                        .action_id(format!("track_presets.apply.{slot}"))
                        .tooltip(format!("Apply preset {} to {selected_name}", entry.name))
                        .secondary()
                        .on_press(move |_| {
                            let Some(core) = &apply_core else { return };
                            if apply_track_id == 0 {
                                apply_status.set("TRACK PRESET APPLY FAILED".to_owned());
                                apply_feedback.set(Some(
                                    "Apply track preset failed: no track selected".to_owned(),
                                ));
                                return;
                            }
                            // No client-side kind pre-filter: the core
                            // refuses a kind mismatch by code and the
                            // feedback line names it.
                            let response =
                                core.apply_track_preset_json(apply_track_id, &apply_path);
                            if diagnostic_ok(&response) {
                                apply_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                                apply_status.set(format!(
                                    "TRACK PRESET APPLIED · {apply_name} → {apply_track_name}"
                                ));
                                apply_feedback.set(None);
                            } else {
                                let message = diagnostic_message(&response)
                                    .unwrap_or_else(|| "the engine refused the apply".to_owned());
                                apply_status.set("TRACK PRESET APPLY FAILED".to_owned());
                                apply_feedback.set(Some(format!(
                                    "Apply track preset {apply_name} failed: {message}"
                                )));
                            }
                        });
                    rows.push(
                        View::HStack(vec![
                            View::Caption(label),
                            View::Spacer,
                            apply_button.into(),
                        ])
                        .frame(None, Some(TRACK_PRESET_ROW_HEIGHT)),
                    );
                }
                None => {
                    // Same node kinds and height as a preset slot.
                    rows.push(
                        View::HStack(vec![
                            View::Caption(String::new()),
                            View::Spacer,
                            View::from(ButtonView::new("").ghost().disabled(true))
                                .with_accessibility_name("Empty track preset slot"),
                        ])
                        .frame(None, Some(TRACK_PRESET_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(View::Caption(track_presets_footer(
            &presets, page_start, page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. Paging is
        // view-only: it never touches the selection, so APPLY still
        // targets the selected track as before.
        let page_tooltip = if preset_rows.is_empty() {
            "No track presets".to_owned()
        } else {
            format!(
                "Showing track presets {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                preset_rows.len()
            )
        };
        let previous_target = track_presets_previous_page_start(page_start, preset_rows.len());
        let previous_button = ButtonView::new("PREVIOUS PRESETS")
            .small()
            .secondary()
            .action_id("track_presets.previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_track_preset_page_start(target);
                }
            });
        let next_target = track_presets_next_page_start(page_start, preset_rows.len());
        let next_button = ButtonView::new("NEXT PRESETS")
            .small()
            .secondary()
            .action_id("track_presets.next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_track_preset_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_row() -> TrackPresetRow {
        TrackPresetRow {
            name: "VocalChain".to_owned(),
            kind: "Audio".to_owned(),
            path: "/presets/VocalChain.trackpreset".to_owned(),
            plugin_count: 2,
            source_track_name: "Source Vox".to_owned(),
        }
    }

    #[test]
    fn parse_list_reads_preset_rows_and_rejects_unavailable() {
        let parsed = parse_list_track_presets(
            "{\"ok\":true,\"presets\":[{\"name\":\"VocalChain\",\"kind\":\"Audio\",\
             \"path\":\"/presets/VocalChain.trackpreset\",\"plugin_count\":2,\
             \"source_track_name\":\"Source Vox\"}]}",
        )
        .expect("ok document parses");
        assert_eq!(parsed, vec![sample_row()]);

        assert_eq!(
            parse_list_track_presets("{\"ok\":false,\"code\":\"engine_unavailable\"}"),
            None
        );
        assert_eq!(parse_list_track_presets("not json"), None);
        assert_eq!(
            parse_list_track_presets("{\"ok\":true,\"presets\":[]}"),
            Some(Vec::new()),
            "an empty readable list stays distinct from unavailable"
        );
    }

    #[test]
    fn row_labels_and_footers_name_kind_count_source_and_empty_state() {
        let label = track_preset_row_label(&sample_row());
        assert!(label.contains("VocalChain"), "{label}");
        assert!(label.contains("Audio"), "{label}");
        assert!(label.contains("2 plugin(s)"), "{label}");
        assert!(label.contains("Source Vox"), "{label}");

        assert_eq!(
            track_presets_footer(&None, 0, 0),
            "Track presets unavailable — engine not ready."
        );
        assert!(track_presets_footer(&Some(Vec::new()), 0, 0).starts_with("No track presets yet"));
        let overflow_rows = vec![sample_row(); TRACK_PRESET_VISIBLE_ROWS + 1];
        let (page_start, page_end) = track_presets_page_range(0, overflow_rows.len());
        let overflow = track_presets_footer(&Some(overflow_rows), page_start, page_end);
        assert!(
            overflow.contains(&format!(
                "Showing track presets 1–{} of {}",
                page_end,
                TRACK_PRESET_VISIBLE_ROWS + 1
            )),
            "{overflow}"
        );
        let some = track_presets_footer(&Some(vec![sample_row()]), 0, 1);
        assert!(some.contains("1 track preset(s)"), "{some}");
    }

    #[test]
    fn track_preset_page_navigation_matrix() {
        let total = 2 * TRACK_PRESET_VISIBLE_ROWS + 3;
        // First page by default: NEXT reaches page two, PREVIOUS stays
        // disabled.
        assert_eq!(
            track_presets_page_range(0, total),
            (0, TRACK_PRESET_VISIBLE_ROWS)
        );
        assert_eq!(
            track_presets_next_page_start(0, total),
            Some(TRACK_PRESET_VISIBLE_ROWS)
        );
        assert_eq!(track_presets_previous_page_start(0, total), None);
        // An unaligned stored start aligns down to its page.
        assert_eq!(
            track_presets_page_range(TRACK_PRESET_VISIBLE_ROWS + 2, total),
            (TRACK_PRESET_VISIBLE_ROWS, 2 * TRACK_PRESET_VISIBLE_ROWS)
        );
        // The last page clamps its end to the total and PREVIOUS
        // re-enables back to the previous page start.
        let last = 2 * TRACK_PRESET_VISIBLE_ROWS;
        assert_eq!(track_presets_page_range(last, total), (last, total));
        assert_eq!(track_presets_next_page_start(last, total), None);
        assert_eq!(
            track_presets_previous_page_start(last, total),
            Some(TRACK_PRESET_VISIBLE_ROWS)
        );
        // A stale start past the end falls back to the last page
        // instead of paging into the void.
        assert_eq!(track_presets_page_range(usize::MAX, total), (last, total));
        assert_eq!(track_presets_page_range(total, total), (last, total));
        // Empty listing: empty range and no navigation either way.
        assert_eq!(track_presets_page_range(0, 0), (0, 0));
        assert_eq!(track_presets_next_page_start(0, 0), None);
        assert_eq!(track_presets_previous_page_start(0, 0), None);
        // A single page holds everything: navigation stays disabled.
        assert_eq!(track_presets_page_range(0, 3), (0, 3));
        assert_eq!(track_presets_next_page_start(0, 3), None);
        assert_eq!(track_presets_previous_page_start(0, 3), None);
    }

    /// Serializes the tests in this module that mutate the
    /// process-global `HIRARI_TRACK_PRESETS_DIR` env var.
    static TRACK_PRESET_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn track_preset_env_lock() -> std::sync::MutexGuard<'static, ()> {
        TRACK_PRESET_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn restore_env_var(name: &str, previous: Option<std::ffi::OsString>) {
        match previous {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }

    fn unique_preset_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-track-presets-card-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("preset card fixture dir");
        dir
    }

    fn document_plugin_types(core: &HirariCore, track_id: u32) -> Vec<u32> {
        let document = core
            .project_document_snapshot_v2("Track Presets Card Test", core.get_tempo())
            .expect("document snapshot must succeed");
        document
            .tracks
            .iter()
            .find(|track| track.id == track_id)
            .map(|track| track.plugin_types.clone())
            .unwrap_or_default()
    }

    /// Tall enough that the trailing presets card's rows lay out inside
    /// the viewport (the plugin-manager card's 4000px precedent, plus
    /// this card's own rows below it).
    fn preset_viewport() -> ame_ui::app::Viewport {
        ame_ui::app::Viewport {
            width: 1600,
            height: 12000,
        }
    }

    #[test]
    fn card_save_paints_empty_state_then_saves_the_selected_track() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = track_preset_env_lock();
                let dir = unique_preset_temp_dir("save");
                let previous_dir = std::env::var_os("HIRARI_TRACK_PRESETS_DIR");
                std::env::set_var("HIRARI_TRACK_PRESETS_DIR", &dir);
                clear_track_preset_name_draft();

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                core.set_track_fader(source, 0.42);

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(source);
                // The page scroll view sizes its clip from this state,
                // which the harness viewport alone does not update
                // (the flex-card test precedent); match the harness.
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness =
                    ame_ui::testing::UiTestHarness::new(app, preset_viewport()).unwrap();

                // Empty state: the name field and SAVE paint, no APPLY row.
                assert!(
                    harness.find_text_field("track preset name").is_some(),
                    "the preset-name field must paint"
                );
                assert!(
                    harness
                        .find_button_by_action("track_presets.save")
                        .is_some(),
                    "SAVE CURRENT AS PRESET must paint"
                );
                assert!(
                    harness
                        .find_button_by_action("track_presets.apply.0")
                        .is_none(),
                    "no preset row can paint before anything is saved"
                );

                assert!(harness
                    .type_text_in_field("track preset name", "MyChain")
                    .unwrap());
                let save = harness
                    .find_button_by_action("track_presets.save")
                    .expect("SAVE button must paint beside the name field");
                let _ = harness.click_button(save);
                assert_eq!(harness.app().status.get(), "TRACK PRESET SAVED · MyChain");
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert!(
                    dir.join("MyChain.trackpreset").is_file(),
                    "the save must write the preset file into the presets dir"
                );

                let _ = harness.refresh();
                assert!(
                    harness
                        .find_button_by_action("track_presets.apply.0")
                        .is_some(),
                    "APPLY must paint on the saved preset row after the save"
                );

                restore_env_var("HIRARI_TRACK_PRESETS_DIR", previous_dir);
                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn card_apply_changes_the_selected_track_and_reports_kind_mismatch() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = track_preset_env_lock();
                let dir = unique_preset_temp_dir("apply");
                let previous_dir = std::env::var_os("HIRARI_TRACK_PRESETS_DIR");
                std::env::set_var("HIRARI_TRACK_PRESETS_DIR", &dir);
                clear_track_preset_name_draft();

                // Seed the preset file through the core (the card's own
                // SAVE path is covered by the save test above). The
                // selection is fixed before harness creation in each
                // phase — changing it mid-harness rebuilds the strip
                // above this card and drops its button bounds.
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                core.set_track_fader(source, 0.42);
                let target = core.add_audio_track();
                assert_ne!(target, 0);
                assert!(core.set_track_name(target, "Target"));
                let saved =
                    core.save_track_preset_json_in_dir(source, "MyChain", &dir.to_string_lossy());
                assert!(diagnostic_ok(&saved), "seed save must succeed: {saved}");

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(target);
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness =
                    ame_ui::testing::UiTestHarness::new(app, preset_viewport()).unwrap();
                let _ = harness.refresh();
                // This card trails the plugin manager below the fold of
                // the page scroll view; scroll it into the painted
                // slice or its buttons have no bounds (the flex-card
                // test precedent).
                let _ = harness.scroll_at(800.0, 600.0, 0.0, -3000.0, false);
                let _ = harness.refresh();
                let apply = harness
                    .find_button_by_action("track_presets.apply.0")
                    .expect("APPLY must paint on the seeded preset row");
                let bounds = harness.button_bounds(apply);
                assert!(
                    matches!(harness.click_button(apply), Ok(true)),
                    "APPLY click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "TRACK PRESET APPLIED · MyChain → Target"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    document_plugin_types(&core, target),
                    vec![1],
                    "the target chain must come from the saved preset"
                );
                let document = core
                    .project_document_snapshot_v2("Track Presets Card Test", core.get_tempo())
                    .expect("document snapshot must succeed");
                let applied_track = document
                    .tracks
                    .iter()
                    .find(|track| track.id == target)
                    .expect("target must be in the document snapshot");
                assert!(
                    (applied_track.volume - 0.42).abs() < 1e-4,
                    "the captured fader must apply too: {}",
                    applied_track.volume
                );
                drop(harness);

                // Kind mismatch: an instrument track can never accept
                // the audio preset, and the refusal names the core code.
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let instrument = core.add_instrument_track();
                assert_ne!(instrument, 0);
                assert!(core.set_track_name(instrument, "Keys Inst"));
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(instrument);
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness =
                    ame_ui::testing::UiTestHarness::new(app, preset_viewport()).unwrap();
                let _ = harness.refresh();
                let _ = harness.scroll_at(800.0, 600.0, 0.0, -3000.0, false);
                let _ = harness.refresh();
                let apply = harness
                    .find_button_by_action("track_presets.apply.0")
                    .expect("APPLY must paint for the mismatch attempt");
                let bounds = harness.button_bounds(apply);
                assert!(
                    matches!(harness.click_button(apply), Ok(true)),
                    "APPLY click must land (bounds={bounds:?})"
                );
                assert_eq!(harness.app().status.get(), "TRACK PRESET APPLY FAILED");
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback
                        .as_deref()
                        .is_some_and(|message| message.contains("track_preset_kind_mismatch")),
                    "the refusal must surface the core code: {feedback:?}"
                );
                assert!(
                    document_plugin_types(&core, instrument).is_empty(),
                    "the refused apply must leave the instrument chain untouched"
                );

                restore_env_var("HIRARI_TRACK_PRESETS_DIR", previous_dir);
                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paging reaches the preset past the first page: NEXT paints it
    /// in slot 0 and APPLY there targets that preset, and PREVIOUS
    /// returns the slot window to the first page.
    #[test]
    fn card_paging_reaches_presets_beyond_the_first_page() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _env_guard = track_preset_env_lock();
                let dir = unique_preset_temp_dir("paging");
                let previous_dir = std::env::var_os("HIRARI_TRACK_PRESETS_DIR");
                std::env::set_var("HIRARI_TRACK_PRESETS_DIR", &dir);
                clear_track_preset_name_draft();
                set_track_preset_page_start(0);

                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                // Seed one preset past the first page; the listing is
                // name-sorted, so EchoChain sits alone on page two.
                for name in [
                    "AlphaChain",
                    "BravoChain",
                    "CharlieChain",
                    "DeltaChain",
                    "EchoChain",
                ] {
                    let saved =
                        core.save_track_preset_json_in_dir(source, name, &dir.to_string_lossy());
                    assert!(
                        diagnostic_ok(&saved),
                        "seed save of {name} must succeed: {saved}"
                    );
                }
                let target = core.add_audio_track();
                assert_ne!(target, 0);
                assert!(core.set_track_name(target, "Target"));

                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(target);
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness =
                    ame_ui::testing::UiTestHarness::new(app, preset_viewport()).unwrap();
                let _ = harness.refresh();
                // This card trails the plugin manager below the fold;
                // scroll it into the painted slice (the apply test
                // precedent above).
                let _ = harness.scroll_at(800.0, 600.0, 0.0, -3000.0, false);
                let _ = harness.refresh();
                assert_eq!(
                    track_preset_page_start(),
                    0,
                    "paging starts on the first page"
                );

                let next = harness
                    .find_button_by_action("track_presets.next")
                    .expect("NEXT PRESETS must paint");
                let bounds = harness.button_bounds(next);
                assert!(
                    matches!(harness.click_button(next), Ok(true)),
                    "NEXT click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    track_preset_page_start(),
                    TRACK_PRESET_VISIBLE_ROWS,
                    "NEXT must move the slot window to the second page"
                );
                let _ = harness.refresh();
                let apply = harness
                    .find_button_by_action("track_presets.apply.0")
                    .expect("APPLY must paint on page-two slot 0");
                let bounds = harness.button_bounds(apply);
                assert!(
                    matches!(harness.click_button(apply), Ok(true)),
                    "page-two APPLY click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "TRACK PRESET APPLIED · EchoChain → Target"
                );

                let _ = harness.refresh();
                let previous = harness
                    .find_button_by_action("track_presets.previous")
                    .expect("PREVIOUS PRESETS must paint on page two");
                let bounds = harness.button_bounds(previous);
                assert!(
                    matches!(harness.click_button(previous), Ok(true)),
                    "PREVIOUS click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    track_preset_page_start(),
                    0,
                    "PREVIOUS must move the slot window back to the first page"
                );
                let _ = harness.refresh();
                let apply = harness
                    .find_button_by_action("track_presets.apply.0")
                    .expect("APPLY must paint on first-page slot 0 again");
                let bounds = harness.button_bounds(apply);
                assert!(
                    matches!(harness.click_button(apply), Ok(true)),
                    "first-page APPLY click must land (bounds={bounds:?})"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "TRACK PRESET APPLIED · AlphaChain → Target"
                );

                restore_env_var("HIRARI_TRACK_PRESETS_DIR", previous_dir);
                let _ = std::fs::remove_dir_all(&dir);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Paste-to-self through the real clipboard paths: the helper the
    /// track-header context menu calls, and the mixer PASTE STRIP
    /// button on the source strip itself, both refuse by name (the
    /// core's source-track refusal surfaced in feedback), record no
    /// undo entry, and leave post-copy tweaks in place — a chain
    /// rebuild would have reverted them to the captured values.
    #[test]
    fn strip_paste_to_source_track_refuses_by_name_via_helper_and_mixer_button() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source Vox"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                assert!(core.set_plugin_parameter(source, 0, 0, 0.25));
                core.set_track_fader(source, 0.42);

                // Context-menu path: copy, tweak after the copy, then
                // paste back onto the same track through the helper.
                assert!(copy_strip_settings(
                    &core,
                    source,
                    &app.strip_settings_clipboard,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(core.set_plugin_parameter(source, 0, 0, 0.9));
                core.set_track_fader(source, 0.11);
                let depth_before = core.undo_depth();
                assert!(!paste_strip_settings(
                    &core,
                    &app.strip_settings_clipboard,
                    &[source],
                    false,
                    &app.tracks,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(app.status.get(), "STRIP PASTE FAILED");
                let feedback = app.transport_feedback.get();
                assert!(
                    feedback.as_deref().is_some_and(|message| message
                        .contains("Source Vox refused: already the source track — nothing pasted")),
                    "the self-paste refusal must name the source track: {feedback:?}"
                );
                assert_eq!(
                    core.undo_depth(),
                    depth_before,
                    "a refused self-paste must record no undo entry"
                );
                let document = core
                    .project_document_snapshot_v2("Strip Paste Self Test", core.get_tempo())
                    .expect("document snapshot must succeed");
                let source_track = document
                    .tracks
                    .iter()
                    .find(|track| track.id == source)
                    .expect("source must be in the document snapshot");
                let parameter = source_track
                    .plugin_parameter_values
                    .first()
                    .and_then(|values| values.first())
                    .copied();
                assert!(
                    parameter.is_some_and(|value| (value - 0.9).abs() < 1e-4),
                    "the post-copy parameter tweak must survive: {parameter:?}"
                );
                assert!(
                    (source_track.volume - 0.11).abs() < 1e-4,
                    "the post-copy fader tweak must survive: {}",
                    source_track.volume
                );

                // Mixer path: real COPY STRIP / PASTE STRIP clicks on
                // the source strip itself.
                app.workspace_screen.set("MIXER".to_owned());
                app.show_native_mixer_controls.set(true);
                app.show_genesis.set(false);
                app.viewport_height.set(12000);
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 12000,
                    },
                )
                .unwrap();
                let _ = harness.refresh();
                let copy = harness
                    .find_button_by_action(&format!("mixer.strip_copy.{source}"))
                    .expect("COPY STRIP must paint on the source strip");
                let bounds = harness.button_bounds(copy);
                assert!(
                    matches!(harness.click_button(copy), Ok(true)),
                    "COPY STRIP click must land (bounds={bounds:?})"
                );
                assert!(
                    harness
                        .app()
                        .status
                        .get()
                        .starts_with("STRIP SETTINGS COPIED"),
                    "copy must report: {}",
                    harness.app().status.get()
                );
                core.set_track_fader(source, 0.23);
                let depth_before = core.undo_depth();
                let _ = harness.refresh();
                let paste = harness
                    .find_button_by_action(&format!("mixer.strip_paste.{source}"))
                    .expect("PASTE STRIP must paint on the source strip");
                let bounds = harness.button_bounds(paste);
                assert!(
                    matches!(harness.click_button(paste), Ok(true)),
                    "PASTE STRIP click must land (bounds={bounds:?})"
                );
                assert_eq!(harness.app().status.get(), "STRIP PASTE FAILED");
                let feedback = harness.app().transport_feedback.get();
                assert!(
                    feedback.as_deref().is_some_and(|message| message
                        .contains("Source Vox refused: already the source track — nothing pasted")),
                    "the mixer self-paste must refuse by name: {feedback:?}"
                );
                assert_eq!(
                    core.undo_depth(),
                    depth_before,
                    "the mixer self-paste must record no undo entry"
                );
                let document = core
                    .project_document_snapshot_v2("Strip Paste Self Test", core.get_tempo())
                    .expect("document snapshot must succeed");
                let source_track = document
                    .tracks
                    .iter()
                    .find(|track| track.id == source)
                    .expect("source must be in the document snapshot");
                assert!(
                    (source_track.volume - 0.23).abs() < 1e-4,
                    "the post-copy fader tweak must survive the mixer self-paste: {}",
                    source_track.volume
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Failure feedback leads with the core detail (message, else
    /// code) beside the skipped sentences, and a `rolled_back ==
    /// false` refusal whose detail does not already say so gains the
    /// partial-application warning explicitly.
    #[test]
    fn strip_paste_failure_feedback_surfaces_core_detail_beside_skips() {
        let skipped = vec![serde_json::json!({
            "track_id": 9,
            "track_name": "Keys Inst",
            "code": "track_preset_kind_mismatch",
            "preset_kind": "Audio",
            "track_kind": "Instrument",
        })];
        let refused_sentence =
            "Keys Inst refused: kind mismatch (Audio settings do not fit a Instrument track)";

        let unavailable = serde_json::json!({
            "ok": false,
            "code": "track_strip_paste_transaction_unavailable",
            "skipped": skipped,
            "message": "an undo transaction is already active; nothing was applied",
        });
        let feedback = strip_paste_failure_feedback(&unavailable, &skipped);
        assert!(
            feedback.contains("an undo transaction is already active; nothing was applied"),
            "the core message must surface beside the skip: {feedback}"
        );
        assert!(feedback.contains(refused_sentence), "{feedback}");

        let code_only = serde_json::json!({
            "ok": false,
            "code": "track_strip_paste_no_applicable_tracks",
            "skipped": skipped,
        });
        let feedback = strip_paste_failure_feedback(&code_only, &skipped);
        assert!(
            feedback.contains("track_strip_paste_no_applicable_tracks"),
            "the core code must surface when there is no message: {feedback}"
        );
        assert!(feedback.contains(refused_sentence), "{feedback}");

        let abort_failed = serde_json::json!({
            "ok": false,
            "code": "track_strip_paste_failed",
            "rolled_back": false,
            "skipped": skipped,
        });
        let feedback = strip_paste_failure_feedback(&abort_failed, &skipped);
        assert!(
            feedback.contains("track_strip_paste_failed"),
            "the core code must surface: {feedback}"
        );
        assert!(
            feedback.contains("partially applied without undo grouping"),
            "rolled_back=false must state the partial-application risk: {feedback}"
        );
        assert!(feedback.contains(refused_sentence), "{feedback}");
    }

    /// A paste refused because another edit owns the undo transaction
    /// (`track_strip_paste_transaction_unavailable`, refused before
    /// mutation) must not read as a plain kind-mismatch skip: the
    /// feedback carries the core transaction message in addition to
    /// the skipped instrument target.
    #[test]
    fn strip_paste_transaction_unavailable_surfaces_core_message_beside_skip() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source Vox"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                let target = core.add_audio_track();
                assert_ne!(target, 0);
                assert!(core.set_track_name(target, "Target Vox"));
                let instrument = core.add_instrument_track();
                assert_ne!(instrument, 0);
                assert!(core.set_track_name(instrument, "Keys Inst"));

                assert!(copy_strip_settings(
                    &core,
                    source,
                    &app.strip_settings_clipboard,
                    &app.status,
                    &app.transport_feedback,
                ));

                // Another edit owns the undo transaction: the core
                // refuses the paste before mutating any target.
                core.begin_undo_transaction("Outer Edit");
                let pasted = paste_strip_settings(
                    &core,
                    &app.strip_settings_clipboard,
                    &[target, instrument],
                    false,
                    &app.tracks,
                    &app.status,
                    &app.transport_feedback,
                );
                assert!(
                    core.abort_undo_transaction(),
                    "outer transaction must abort"
                );

                assert!(!pasted);
                assert_eq!(app.status.get(), "STRIP PASTE FAILED");
                let feedback = app.transport_feedback.get();
                assert!(
                    feedback.as_deref().is_some_and(|message| message
                        .contains("an undo transaction is already active; nothing was applied")),
                    "the core transaction message must not be masked by the skip: {feedback:?}"
                );
                assert!(
                    feedback.as_deref().is_some_and(|message| {
                        message.contains("Keys Inst refused: kind mismatch")
                    }),
                    "the skipped target must still be named: {feedback:?}"
                );
                assert!(
                    document_plugin_types(&core, target).is_empty(),
                    "the refused paste must leave the audio target untouched"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// A mid-paste abort failure (`rolled_back == false`): the core
    /// reports an empty applied list even though mutations may be
    /// partially applied in the engine. The feedback must carry the
    /// core's partial-application message beside the skip, and the
    /// arrangement mirror must be re-read so those partial mutations
    /// are not stale-hidden.
    #[test]
    fn strip_paste_abort_failed_surfaces_partial_wording_and_refreshes_mirror() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source Vox"));
                let target = core.add_audio_track();
                assert_ne!(target, 0);
                assert!(core.set_track_name(target, "Target Vox"));
                let instrument = core.add_instrument_track();
                assert_ne!(instrument, 0);
                assert!(core.set_track_name(instrument, "Keys Inst"));

                // Stale mirror taken before the simulated partial
                // mutation lands in the core.
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                assert!(core.set_track_name(target, "Partially Pasted"));
                assert!(core.add_plugin(target, 1), "compressor must add");

                let response = format!(
                    "{{\"ok\":false,\"code\":\"track_strip_paste_failed\",\
                     \"failed_track_id\":{target},\"applied\":[],\
                     \"skipped\":[{{\"track_id\":{instrument},\"track_name\":\"Keys Inst\",\
                     \"code\":\"track_preset_kind_mismatch\",\"preset_kind\":\"Audio\",\
                     \"track_kind\":\"Instrument\"}}],\"rolled_back\":false,\
                     \"message\":\"a paste step was refused and the paste undo transaction \
                     could not be aborted; mutations may be partially applied without \
                     undo grouping\"}}"
                );
                let pasted = apply_strip_paste_response(
                    &core,
                    "Source Vox",
                    &response,
                    &app.tracks,
                    &app.status,
                    &app.transport_feedback,
                );

                assert!(!pasted);
                assert_eq!(app.status.get(), "STRIP PASTE FAILED");
                let feedback = app.transport_feedback.get();
                assert!(
                    feedback.as_deref().is_some_and(|message| message
                        .contains("mutations may be partially applied without undo grouping")),
                    "the partial-application wording must surface: {feedback:?}"
                );
                assert!(
                    feedback.as_deref().is_some_and(|message| {
                        message.contains("Keys Inst refused: kind mismatch")
                    }),
                    "the skipped target must still be named: {feedback:?}"
                );

                // Mirror refreshed from the core despite the failure:
                // the partially applied rename is now painted.
                let mirrored = app.tracks.get();
                let mirrored_target = mirrored
                    .iter()
                    .find(|track| track.id == target)
                    .expect("target must be in the refreshed mirror");
                assert_eq!(
                    mirrored_target.name, "Partially Pasted",
                    "rolled_back=false must refresh the arrangement mirror"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
