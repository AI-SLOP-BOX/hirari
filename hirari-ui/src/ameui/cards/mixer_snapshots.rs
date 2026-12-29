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
            rows.push(View::HStack(vec![
                View::Text(name.clone()).font_size(12),
                View::Caption("engine".to_owned()),
                View::Spacer,
                View::from(diff_button).frame(Some(46), Some(24)),
                View::from(restore_button).frame(Some(74), Some(24)),
                View::from(delete_button).frame(Some(22), Some(24)),
            ]));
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
        let mut body = vec![View::HStack(vec![
            icon("save"),
            View::Text("MIXER SNAPSHOTS".to_owned()).font_size(14).weight(ame_ui::view::TextWeight::Bold),
            View::Spacer,
            View::from(capture_button).frame(Some(78), Some(24)),
        ])];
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_then_restore_applies_the_remaining_snapshot() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.show_genesis.set(false);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_snapshots.set(true);
                // The spectrum panel defaults on and would push the
                // snapshots card below the test viewport fold.
                app.show_spectrum.set(false);
                let track = core.add_audio_track();
                assert_ne!(track, 0);

                let fader_of = |app: &HirariAmeApp| {
                    app.tracks
                        .get()
                        .iter()
                        .find(|item| item.id == track)
                        .map(|item| item.volume)
                        .expect("track must be mirrored")
                };
                let capture_at = |harness: &mut ame_ui::testing::UiTestHarness<HirariAmeApp>,
                                  volume: f32| {
                    core.set_track_fader(track, volume);
                    harness.app().refresh_arrange_state(&core);
                    assert!(
                        (fader_of(harness.app()) - volume).abs() < 0.01,
                        "mirror must carry fader {volume}"
                    );
                    let _ = harness.refresh();
                    let capture = harness
                        .find_button_by_action("mixer.snapshot.capture")
                        .expect("capture button must paint");
                    // The click may error rebuilding the retained layout
                    // with the new row inserted (same pattern as the
                    // markers card tests); assert the result instead.
                    let _ = harness.click_button(capture);
                    let _ = harness.refresh();
                };

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();

                // Capture A (fader 0.3), then B (fader 0.75).
                capture_at(&mut harness, 0.3);
                capture_at(&mut harness, 0.75);
                let names: Vec<String> = harness
                    .app()
                    .mixer_snapshots
                    .get()
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect();
                assert_eq!(
                    names.len(),
                    2,
                    "two captures must mirror two rows: {names:?}"
                );

                // Delete A (row 0) through its button.
                let delete = harness
                    .find_button_by_action("mixer.snapshot.delete.0")
                    .expect("delete button must paint on row A");
                let _ = harness.click_button(delete);
                let _ = harness.refresh();
                let remaining: Vec<String> = harness
                    .app()
                    .mixer_snapshots
                    .get()
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect();
                assert_eq!(remaining, vec![names[1].clone()], "only B's row may remain");
                let catalog = core.mix_snapshot_catalog_json();
                assert!(
                    catalog.contains(&names[1]) && !catalog.contains(&names[0]),
                    "the engine store must drop A as well: {catalog}"
                );

                // Move the desk away, then restore the remaining row.
                // It must apply B (0.75); applying A's 0.3 would mean
                // the local delete desynced the list from the engine.
                core.set_track_fader(track, 0.1);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let restore = harness
                    .find_button_by_action("mixer.snapshot.restore.0")
                    .expect("restore button must paint on the remaining row");
                let _ = harness.click_button(restore);
                let _ = harness.refresh();
                let applied = fader_of(harness.app());
                assert!(
                    (applied - 0.75).abs() < 0.01,
                    "restore after delete must apply B's fader 0.75, got {applied}"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn snapshot_recall_name_parses_only_ok_named_envelopes() {
        assert_eq!(
            mix_snapshot_name_from_recall(r#"{"ok":true,"index":0,"name":"SNAP 01"}"#).as_deref(),
            Some("SNAP 01")
        );
        // Refusals and malformed envelopes end the store-order probe.
        assert_eq!(
            mix_snapshot_name_from_recall(r#"{"ok":false,"code":"snapshot_not_found"}"#),
            None
        );
        assert_eq!(mix_snapshot_name_from_recall(r#"{"ok":true}"#), None);
        assert_eq!(mix_snapshot_name_from_recall("not json"), None);
        assert_eq!(mix_snapshot_name_from_recall(""), None);
    }

    #[test]
    fn next_snapshot_name_never_reuses_a_live_name() {
        assert_eq!(next_mix_snapshot_name(&[]), "SNAP 01");
        assert_eq!(
            next_mix_snapshot_name(&["SNAP 01".to_owned(), "SNAP 02".to_owned()]),
            "SNAP 03"
        );
        // Delete-then-capture: the count alone would reuse SNAP 02 and
        // overwrite the surviving snapshot in place.
        assert_eq!(next_mix_snapshot_name(&["SNAP 02".to_owned()]), "SNAP 03");
        // The engine dedups case-insensitively, so the check must too.
        assert_eq!(next_mix_snapshot_name(&["snap 01".to_owned()]), "SNAP 02");
    }

    #[test]
    fn engine_only_snapshot_paints_and_restores_after_mirror_loss() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.show_genesis.set(false);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_snapshots.set(true);
                // The spectrum panel defaults on and would push the
                // snapshots card below the test viewport fold.
                app.show_spectrum.set(false);
                let track = core.add_audio_track();
                assert_ne!(track, 0);

                let fader_of = |app: &HirariAmeApp| {
                    app.tracks
                        .get()
                        .iter()
                        .find(|item| item.id == track)
                        .map(|item| item.volume)
                        .expect("track must be mirrored")
                };

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();

                // Capture SNAP 01 at fader 0.3 through the card button.
                core.set_track_fader(track, 0.3);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let capture = harness
                    .find_button_by_action("mixer.snapshot.capture")
                    .expect("capture button must paint");
                // The click may error rebuilding the retained layout
                // with the new row inserted (same pattern as the
                // delete/restore test above); assert the result instead.
                let _ = harness.click_button(capture);
                let _ = harness.refresh();
                assert_eq!(
                    mix_snapshot_store_order_names(&core),
                    vec!["SNAP 01".to_owned()]
                );

                // Simulate a UI restart/reload: the session mirror is
                // gone, but the engine store still holds the snapshot.
                harness.app().mixer_snapshots.set(Vec::new());
                core.set_track_fader(track, 0.9);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let restore = harness
                    .find_button_by_action("mixer.snapshot.restore.0")
                    .expect("engine-only snapshot must paint a restore row");
                let _ = harness.click_button(restore);
                let _ = harness.refresh();
                let applied = fader_of(harness.app());
                assert!(
                    (applied - 0.3).abs() < 0.01,
                    "restore must apply the engine-only snapshot's fader 0.3, got {applied}"
                );

                // Capturing again must not reuse SNAP 01 (which would
                // overwrite it in place): the engine name derives from
                // the store, not the empty mirror.
                let capture = harness
                    .find_button_by_action("mixer.snapshot.capture")
                    .expect("capture button must still paint");
                let _ = harness.click_button(capture);
                let _ = harness.refresh();
                assert_eq!(
                    mix_snapshot_store_order_names(&core),
                    vec!["SNAP 01".to_owned(), "SNAP 02".to_owned()]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
    #[test]
    fn snapshot_diff_button_compares_the_snapshot_against_the_live_desk() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.show_genesis.set(false);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_snapshots.set(true);
                app.show_spectrum.set(false);
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                core.set_track_fader(track, 0.3);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let capture = harness
                    .find_button_by_action("mixer.snapshot.capture")
                    .expect("capture button must paint");
                let _ = harness.click_button(capture);
                let _ = harness.refresh();
                let diff = harness
                    .find_button_by_action("mixer.snapshot.diff.0")
                    .expect("diff button must paint");
                let _ = harness.click_button(diff);
                let _ = harness.refresh();
                assert_eq!(
                    harness.app().status.get(),
                    format!("MIXER SNAPSHOT 0 MATCHES LIVE DESK"),
                    "unchanged desk must compare clean"
                );
                core.set_track_fader(track, 0.9);
                harness.app().refresh_arrange_state(&core);
                let _ = harness.refresh();
                let diff = harness
                    .find_button_by_action("mixer.snapshot.diff.0")
                    .expect("diff button must still paint");
                let _ = harness.click_button(diff);
                let _ = harness.refresh();
                assert_eq!(
                    harness.app().status.get(),
                    format!("MIXER SNAPSHOT 0 DIFF: 1 CHANGED · T{track} VOL")
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
