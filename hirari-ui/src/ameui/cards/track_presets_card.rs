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

fn track_presets_footer(presets: &Option<Vec<TrackPresetRow>>) -> String {
    match presets {
        None => "Track presets unavailable — engine not ready.".to_owned(),
        Some(rows) if rows.is_empty() => {
            "No track presets yet — save the selected track above to reuse its chain.".to_owned()
        }
        Some(rows) if rows.len() > TRACK_PRESET_VISIBLE_ROWS => format!(
            "Showing the first {TRACK_PRESET_VISIBLE_ROWS} of {} track preset(s) — \
             APPLY replaces the selected track's chain and strip settings \
             as one undo step.",
            rows.len()
        ),
        Some(rows) => format!(
            "{} track preset(s) — APPLY replaces the selected track's chain \
             and strip settings as one undo step.",
            rows.len()
        ),
    }
}

/// Preset slots the card always paints, whether or not that many
/// presets exist yet. Fixed like the plugin-manager card: the saved
/// list changes between frames (a save adds a row), and a
/// mid-rebuild insertion is exactly what the retained layout cannot
/// absorb — with fixed slots a change only alters slot contents,
/// never the node census.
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
        other => format!("{label} refused: {other}"),
    }
}

/// PASTE commit for the strip-settings clipboard: applies the copied
/// preset to every target through `paste_track_strip_preset_json`,
/// which opens ONE undo transaction for the whole paste and refuses
/// kind mismatches per track before mutating. Applied tracks refresh
/// the arrangement mirror; skipped tracks are named in the feedback
/// line (a partial paste is still one undo step). The edit lock gates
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
    let value: serde_json::Value = match serde_json::from_str(&response) {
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
    if applied.is_empty() {
        status.set("STRIP PASTE FAILED".to_owned());
        if skipped.is_empty() {
            let message = diagnostic_message(&response)
                .unwrap_or_else(|| "the engine refused the paste".to_owned());
            feedback.set(Some(format!("Paste strip settings failed: {message}")));
        } else {
            let sentences: Vec<String> = skipped.iter().map(strip_paste_skipped_sentence).collect();
            feedback.set(Some(sentences.join("; ")));
        }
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
            "STRIP SETTINGS PASTED · {} → {}",
            snapshot.source_track_name,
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
        for slot in 0..TRACK_PRESET_VISIBLE_ROWS {
            match preset_rows.get(slot) {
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
                            ButtonView::new("").ghost().disabled(true).into(),
                        ])
                        .frame(None, Some(TRACK_PRESET_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(View::Caption(track_presets_footer(&presets)));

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
            track_presets_footer(&None),
            "Track presets unavailable — engine not ready."
        );
        assert!(track_presets_footer(&Some(Vec::new())).starts_with("No track presets yet"));
        let overflow =
            track_presets_footer(&Some(vec![sample_row(); TRACK_PRESET_VISIBLE_ROWS + 1]));
        assert!(
            overflow.contains(&format!("of {}", TRACK_PRESET_VISIBLE_ROWS + 1)),
            "{overflow}"
        );
        let some = track_presets_footer(&Some(vec![sample_row()]));
        assert!(some.contains("1 track preset(s)"), "{some}");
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
}
