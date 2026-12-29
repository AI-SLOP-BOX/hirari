//! Mixer snapshots for the AmeUI shell.
//!
//! Cubase's MixConsole snapshots: capture the whole mixer state (faders,
//! pans, mutes, solos, sends, VCA groups) under a name and restore it later.
//! The engine store is authoritative and rides the project document, so
//! snapshots saved with a project are still there after a reload: the card
//! enumerates the engine store (by index, the order apply/remove address)
//! instead of only what this session captured. The UI mirror remains as a
//! fallback for paints with no engine.
use crate::ameui::*;

/// The snapshot name carried by one `recall_mix_snapshot_json` envelope,
/// or `None` for a refusal (out-of-range index, malformed JSON) and for an
/// ok envelope without a name. Pure so the enumeration policy is testable.
fn mix_snapshot_name_from_recall(recall_json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(recall_json).ok()?;
    if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        return None;
    }
    value
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map(|name| name.to_owned())
}

/// Engine snapshot names in store (index) order, by probing the recall
/// envelope at successive indices until it refuses. The catalog/names
/// envelopes are sorted by name, but apply/remove address snapshots by
/// store index — enumerating those would pair the wrong name with an
/// index whenever the two orders differ. Recall-by-index is the only
/// enumeration that matches the indices the row buttons dispatch.
fn mix_snapshot_store_order_names(core: &HirariCore) -> Vec<String> {
    let mut names = Vec::new();
    while let Some(name) =
        mix_snapshot_name_from_recall(&core.recall_mix_snapshot_json(names.len()))
    {
        names.push(name);
    }
    names
}

/// Next capture name not already taken (case-insensitively, matching the
/// engine store's duplicate handling, which overwrites a same-name
/// snapshot in place). Counting alone reuses a live name after a reload
/// or a delete-then-capture, silently replacing that snapshot.
fn next_mix_snapshot_name(existing: &[String]) -> String {
    let mut next = existing.len() + 1;
    loop {
        let candidate = format!("SNAP {:02}", next);
        if !existing
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
        next += 1;
    }
}

/// The live desk's parameter-state map in the snapshot slot format
/// (`track_id * 4 + {0: volume, 1: pan, 2: mute, 3: solo}`) as JSON.
fn mix_snapshot_live_states_json(tracks: &[ArrangeTrack]) -> String {
    let mut states = std::collections::BTreeMap::<u32, f32>::new();
    for track in tracks {
        let base = track.id * 4;
        states.insert(base, track.volume.clamp(0.0, 2.0));
        states.insert(base + 1, track.pan.clamp(-1.0, 1.0));
        states.insert(base + 2, if track.muted { 1.0 } else { 0.0 });
        states.insert(base + 3, if track.solo { 1.0 } else { 0.0 });
    }
    serde_json::to_string(&states).unwrap_or_default()
}

/// Label for one changed snapshot slot (`track_id * 4 + parameter`).
fn mix_snapshot_slot_label(id: u32) -> String {
    let parameter = match id % 4 {
        0 => "VOL",
        1 => "PAN",
        2 => "MUTE",
        _ => "SOLO",
    };
    format!("T{} {}", id / 4, parameter)
}

/// Captures the live desk as the next free snapshot name into the engine
/// store and mirrors the new row (shared by the card button and the Mixer
/// keyboard shortcut).
pub(in crate::ameui) fn capture_mix_snapshot_state(
    core: &HirariCore,
    tracks: &State<Vec<ArrangeTrack>>,
    snapshots: &State<Vec<(String, String)>>,
    status: &State<String>,
) -> bool {
    let mut states = std::collections::HashMap::<u32, f32>::new();
    let mut plugins = Vec::<hirari_core_bridge::snapshots::PluginSnapshotState>::new();
    for track in tracks.get() {
        let base = track.id * 4;
        states.insert(base, track.volume.clamp(0.0, 2.0));
        states.insert(base + 1, track.pan.clamp(-1.0, 1.0));
        states.insert(base + 2, if track.muted { 1.0 } else { 0.0 });
        states.insert(base + 3, if track.solo { 1.0 } else { 0.0 });
        for (index, &plugin_type) in track.plugin_types.iter().enumerate() {
            plugins.push(hirari_core_bridge::snapshots::PluginSnapshotState {
                track_id: track.id,
                plugin_index: index as u32,
                parameters: (0..16u32)
                    .map(|parameter_id| {
                        core.get_plugin_parameter(track.id, index as u32, parameter_id)
                    })
                    .collect(),
                bypassed: track.plugin_bypass.get(index).copied().unwrap_or(false),
            });
            let _ = plugin_type;
        }
    }
    let states_json = serde_json::to_string(&states).unwrap_or_default();
    let plugins_json = serde_json::to_string(&plugins).unwrap_or_default();
    let routing_json = core.audio_routes_json();
    let name = next_mix_snapshot_name(&mix_snapshot_store_order_names(core));
    let result = core.take_mix_snapshot_with_plugins_and_routing_json(
        &name,
        &states_json,
        &plugins_json,
        &routing_json,
    );
    let ok = serde_json::from_str::<serde_json::Value>(&result)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    if ok {
        let mut list = snapshots.get();
        list.push((name, String::new()));
        snapshots.set(list);
        status.set("MIXER SNAPSHOT CAPTURED".to_owned());
    } else {
        status.set(format!("MIXER SNAPSHOT FAILED: {result}"));
    }
    ok
}

/// Restores one engine snapshot by store index into the desk mirrors
/// (shared by the card button and the Mixer keyboard shortcut).
pub(in crate::ameui) fn restore_mix_snapshot_state(
    core: &HirariCore,
    tracks: &State<Vec<ArrangeTrack>>,
    vca: &State<Vec<(u32, f32, Vec<u32>)>>,
    status: &State<String>,
    index: usize,
) -> bool {
    let result = core.apply_mix_snapshot_full_json(index);
    let ok = serde_json::from_str::<serde_json::Value>(&result)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    if ok {
        // Parse the VCA snapshot before touching either mirror: a bad
        // payload keeps the current desk state and surfaces through the
        // status line instead of blanking the groups.
        match HirariAmeApp::try_parse_vca_groups(&core.get_vca_snapshot_json()) {
            Ok(groups) => {
                tracks.set(HirariAmeApp::read_arrange_tracks(core));
                vca.set(groups);
            }
            Err(err) => {
                status.set(format!("MIXER SNAPSHOT FAILED: vca groups: {err}"));
                return false;
            }
        }
    }
    status.set(if ok {
        format!("MIXER SNAPSHOT {index} RESTORED")
    } else {
        format!("MIXER SNAPSHOT FAILED: {result}")
    });
    ok
}

/// Removes one engine snapshot by store index and keeps the local mirror
/// in step once the engine refuses nothing.
pub(in crate::ameui) fn delete_mix_snapshot_state(
    core: &HirariCore,
    snapshots: &State<Vec<(String, String)>>,
    status: &State<String>,
    index: usize,
) -> bool {
    let result = core.remove_mix_snapshot_json(index);
    let ok = serde_json::from_str::<serde_json::Value>(&result)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    if ok {
        let mut list = snapshots.get();
        if index < list.len() {
            list.remove(index);
            snapshots.set(list);
        }
        status.set(format!("MIXER SNAPSHOT {index} DELETED"));
    } else {
        status.set(format!("MIXER SNAPSHOT FAILED: {result}"));
    }
    ok
}

impl HirariAmeApp {
    /// Ctrl/Cmd+Alt+Shift+S in MIXER: captures the live desk as the next
    /// free snapshot through the same helper as the card button.
    pub(in crate::ameui) fn capture_mix_snapshot_keyboard(&self) -> bool {
        let Some(core) = &self.core else {
            self.status
                .set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
            return false;
        };
        capture_mix_snapshot_state(core, &self.tracks, &self.mixer_snapshots, &self.status)
    }

    /// Ctrl/Cmd+Alt+Shift+,/. in MIXER: recalls the previous or next
    /// mixer snapshot (wrapping around the store), reporting NO MIXER
    /// SNAPSHOTS when the store is empty.
    pub(in crate::ameui) fn recall_mix_snapshot_keyboard(&self, direction: i32) -> bool {
        let Some(core) = &self.core else {
            self.status
                .set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
            return false;
        };
        let count = mix_snapshot_store_order_names(core).len();
        if count == 0 {
            self.status.set("NO MIXER SNAPSHOTS".to_owned());
            return false;
        }
        let len = count as i32;
        let next = match (self.mixer_snapshot_recall_index.get(), direction.signum()) {
            (None, 1) => 0,
            (None, _) => len - 1,
            (Some(index), 1) => (index as i32 + 1).rem_euclid(len),
            (Some(index), _) => (index as i32 - 1).rem_euclid(len),
        };
        if restore_mix_snapshot_state(
            core,
            &self.tracks,
            &self.vca_groups,
            &self.status,
            next as usize,
        ) {
            self.mixer_snapshot_recall_index.set(Some(next as u32));
            true
        } else {
            false
        }
    }

    /// Ctrl/Cmd+Alt+Shift+Backspace/Delete in MIXER: deletes the last
    /// snapshot recalled with the keyboard shortcuts.
    pub(in crate::ameui) fn delete_mix_snapshot_keyboard(&self) -> bool {
        let Some(core) = &self.core else {
            self.status
                .set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
            return false;
        };
        let count = mix_snapshot_store_order_names(core).len();
        let Some(index) = self.mixer_snapshot_recall_index.get() else {
            self.status.set("NO MIXER SNAPSHOT SELECTED".to_owned());
            return false;
        };
        if index as usize >= count {
            self.mixer_snapshot_recall_index.set(None);
            self.status.set("NO MIXER SNAPSHOT SELECTED".to_owned());
            return false;
        }
        let removed =
            delete_mix_snapshot_state(core, &self.mixer_snapshots, &self.status, index as usize);
        if removed {
            if count <= 1 {
                self.mixer_snapshot_recall_index.set(None);
            } else if index as usize >= count - 1 {
                self.mixer_snapshot_recall_index
                    .set(Some((index as usize - 1) as u32));
            }
        }
        removed
    }

    pub(crate) fn mixer_snapshots_card_view(&self) -> View {
        let snapshots = self.mixer_snapshots.get();
        // Engine rows win when an engine is attached: the store survives
        // save/reload, so snapshots captured in an earlier session (or
        // before this mirror existed) must still list and restore. The
        // mirror only paints when there is no engine to enumerate.
        let snapshot_names: Vec<String> = match self.core.as_ref() {
            Some(core) => mix_snapshot_store_order_names(core),
            None => snapshots
                .iter()
                .map(|(name, _payload)| name.clone())
                .collect(),
        };
        let mut rows: Vec<View> = Vec::new();
        for (index, name) in snapshot_names.iter().enumerate() {
            let restore_core = self.core.clone();
            let restore_tracks = self.tracks.clone();
            let restore_vca = self.vca_groups.clone();
            let restore_status = self.status.clone();
            let restore_button = ButtonView::new("RESTORE")
                .small()
                .secondary()
                .action_id(format!("mixer.snapshot.restore.{index}"))
                .tooltip("Restore every fader, pan, mute, solo, send and VCA group")
                .on_press(move |_| {
                    let Some(core) = &restore_core else {
                        restore_status.set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
                        return;
                    };
                    let _ = restore_mix_snapshot_state(
                        core,
                        &restore_tracks,
                        &restore_vca,
                        &restore_status,
                        index,
                    );
                });
            let diff_core = self.core.clone();
            let diff_tracks = self.tracks.clone();
            let diff_status = self.status.clone();
            let diff_button = ButtonView::new("DIFF")
                .small()
                .secondary()
                .action_id(format!("mixer.snapshot.diff.{index}"))
                .tooltip("Compare this snapshot with the live mixer desk")
                .on_press(move |_| {
                    let Some(core) = &diff_core else {
                        diff_status.set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
                        return;
                    };
                    let live = mix_snapshot_live_states_json(&diff_tracks.get());
                    let response = core.diff_mix_snapshot_with_live_json(index, &live);
                    let parsed: serde_json::Value =
                        serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                    if parsed["ok"].as_bool().unwrap_or(false) {
                        let changed = parsed["changed"].as_u64().unwrap_or(0);
                        if changed == 0 {
                            diff_status.set(format!("MIXER SNAPSHOT {index} MATCHES LIVE DESK"));
                        } else {
                            let labels: Vec<String> = parsed["diff"]
                                .as_array()
                                .map(|entries| {
                                    entries
                                        .iter()
                                        .take(3)
                                        .filter_map(|entry| {
                                            entry["id"].as_u64().map(|id| {
                                                mix_snapshot_slot_label(id as u32)
                                            })
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            diff_status.set(format!(
                                "MIXER SNAPSHOT {index} DIFF: {changed} CHANGED · {}",
                                labels.join(", ")
                            ));
                        }
                    } else {
                        let code = parsed["code"]
                            .as_str()
                            .unwrap_or("failed")
                            .to_ascii_uppercase();
                        diff_status.set(format!("MIXER SNAPSHOT DIFF FAILED: {code}"));
                    }
                });
            let prev_button = if index > 0 {
                let prev_core = self.core.clone();
                let prev_status = self.status.clone();
                let prev_index = index - 1;
                let button = ButtonView::new("DIFF PREV")
                    .small()
                    .secondary()
                    .action_id(format!("mixer.snapshot.diff_prev.{index}"))
                    .tooltip("Compare this snapshot with the previous snapshot")
                    .on_press(move |_| {
                        let Some(core) = &prev_core else {
                            prev_status
                                .set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
                            return;
                        };
                        let response = core.diff_mix_snapshots_json(prev_index, index);
                        let parsed: serde_json::Value =
                            serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                        if parsed["ok"].as_bool().unwrap_or(false) {
                            let changed = parsed["diff"]
                                .as_array()
                                .map(|entries| entries.len())
                                .unwrap_or(0);
                            if changed == 0 {
                                prev_status.set(format!(
                                    "MIXER SNAPSHOT {prev_index}→{index} IDENTICAL"
                                ));
                            } else {
                                let labels: Vec<String> = parsed["diff"]
                                    .as_array()
                                    .map(|entries| {
                                        entries
                                            .iter()
                                            .take(3)
                                            .filter_map(|entry| {
                                                entry
                                                    .as_array()
                                                    .and_then(|pair| pair.first())
                                                    .and_then(|id| id.as_u64())
                                                    .map(|id| {
                                                        mix_snapshot_slot_label(id as u32)
                                                    })
                                            })
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                prev_status.set(format!(
                                    "MIXER SNAPSHOT {prev_index}→{index} DIFF: {changed} CHANGED · {}",
                                    labels.join(", ")
                                ));
                            }
                        } else {
                            let code = parsed["code"]
                                .as_str()
                                .unwrap_or("failed")
                                .to_ascii_uppercase();
                            prev_status.set(format!("MIXER SNAPSHOT DIFF FAILED: {code}"));
                        }
                    });
                Some(button)
            } else {
                None
            };
            let delete_core = self.core.clone();
            let delete_snapshots = self.mixer_snapshots.clone();
            let delete_status = self.status.clone();
            let delete_button = ButtonView::new("Delete snapshot")
                .content(icon("close").frame(Some(11), Some(11)))
                .small()
                .ghost()
                .action_id(format!("mixer.snapshot.delete.{index}"))
                .tooltip("Delete this snapshot")
                .on_press(move |_| {
                    let Some(core) = &delete_core else {
                        delete_status.set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
                        return;
                    };
                    // The engine store is authoritative: RESTORE
                    // addresses it by index, so the local row may only
                    // drop once the engine row is gone too — otherwise
                    // the next restore would silently apply the wrong
                    // snapshot. Same ok-envelope parse as CAPTURE.
                    let _ =
                        delete_mix_snapshot_state(core, &delete_snapshots, &delete_status, index);
                });
            let mut row = vec![
                View::Text(name.clone()).font_size(12),
                View::Caption("engine".to_owned()),
                View::Spacer,
            ];
            if let Some(prev_button) = prev_button {
                row.push(View::from(prev_button).frame(Some(66), Some(24)));
            }
            row.extend([
                View::from(diff_button).frame(Some(46), Some(24)),
                View::from(restore_button).frame(Some(74), Some(24)),
                View::from(delete_button).frame(Some(22), Some(24)),
            ]);
            rows.push(View::HStack(row));
        }
        let capture_core = self.core.clone();
        let capture_tracks = self.tracks.clone();
        let capture_snapshots = self.mixer_snapshots.clone();
        let capture_status = self.status.clone();
        let capture_button = ButtonView::new("CAPTURE")
            .small()
            .secondary()
            .action_id("mixer.snapshot.capture")
            .tooltip("Capture the current mixer state as a snapshot")
            .on_press(move |_| {
                let Some(core) = &capture_core else {
                    capture_status.set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
                    return;
                };
                // The engine's own snapshot store keeps parameters, plugin
                // states and routing (recall/apply/diff); the card feeds it
                // the live desk values instead of keeping a parallel copy.
                let _ = capture_mix_snapshot_state(
                    core,
                    &capture_tracks,
                    &capture_snapshots,
                    &capture_status,
                );
            });
        let clear_core = self.core.clone();
        let clear_snapshots = self.mixer_snapshots.clone();
        let clear_status = self.status.clone();
        let clear_button = ButtonView::new("CLEAR ALL")
            .small()
            .secondary()
            .action_id("mixer.snapshot.clear_all")
            .tooltip("Remove every mixer snapshot from the project")
            .on_press(move |_| {
                let Some(core) = &clear_core else {
                    clear_status.set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
                    return;
                };
                core.clear_mix_snapshots();
                clear_snapshots.set(Vec::new());
                clear_status.set("MIXER SNAPSHOTS CLEARED".to_owned());
            });
        let mut header = vec![
            icon("save"),
            View::Text("MIXER SNAPSHOTS".to_owned())
                .font_size(14)
                .weight(ame_ui::view::TextWeight::Bold),
            View::Spacer,
        ];
        if !snapshot_names.is_empty() {
            header.push(View::from(clear_button).frame(Some(72), Some(24)));
        }
        header.push(View::from(capture_button).frame(Some(78), Some(24)));
        let mut body = vec![View::HStack(header)];
        if snapshot_names.is_empty() {
            body.push(View::Caption(
                "No mixer snapshots. Capture the desk before a rough balance so you can return to it."
                    .to_owned(),
            ));
        } else {
            body.extend(rows);
        }
        View::Card(body)
    }
}

include!("mixer_snapshots_tests.rs");
