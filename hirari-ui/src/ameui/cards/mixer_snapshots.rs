//! Session mixer snapshots for the AmeUI shell.
//!
//! Cubase's MixConsole snapshots: capture the whole mixer state (faders,
//! pans, mutes, solos, sends, VCA groups) under a name and restore it later.
//! These live in the session (not the project archive): the card labels say
//! "session" so nothing pretends to be persisted.
use crate::ameui::*;

impl HirariAmeApp {
    pub(crate) fn mixer_snapshots_card_view(&self) -> View {
        let snapshots = self.mixer_snapshots.get();
        let mut rows: Vec<View> = Vec::new();
        for (index, (name, _payload)) in snapshots.iter().enumerate() {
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
                    let result = core.apply_mix_snapshot_full_json(index);
                    let ok = serde_json::from_str::<serde_json::Value>(&result)
                        .ok()
                        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
                        .unwrap_or(false);
                    if ok {
                        // Parse the VCA snapshot before touching either
                        // mirror: a bad payload keeps the current desk
                        // state and surfaces through the status line
                        // instead of blanking the groups.
                        match HirariAmeApp::try_parse_vca_groups(&core.get_vca_snapshot_json()) {
                            Ok(groups) => {
                                restore_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                                restore_vca.set(groups);
                            }
                            Err(err) => {
                                restore_status
                                    .set(format!("MIXER SNAPSHOT FAILED: vca groups: {err}"));
                                return;
                            }
                        }
                    }
                    restore_status.set(if ok {
                        format!("MIXER SNAPSHOT {index} RESTORED")
                    } else {
                        format!("MIXER SNAPSHOT FAILED: {result}")
                    });
                });
            let delete_core = self.core.clone();
            let delete_snapshots = self.mixer_snapshots.clone();
            let delete_status = self.status.clone();
            let delete_button = ButtonView::new("Delete snapshot")
                .content(icon("close").frame(Some(11), Some(11)))
                .small()
                .ghost()
                .action_id(format!("mixer.snapshot.delete.{index}"))
                .tooltip("Delete this session snapshot")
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
                    let result = core.remove_mix_snapshot_json(index);
                    let ok = serde_json::from_str::<serde_json::Value>(&result)
                        .ok()
                        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
                        .unwrap_or(false);
                    if ok {
                        let mut list = delete_snapshots.get();
                        if index < list.len() {
                            list.remove(index);
                            delete_snapshots.set(list);
                        }
                        delete_status.set(format!("MIXER SNAPSHOT {index} DELETED"));
                    } else {
                        delete_status.set(format!("MIXER SNAPSHOT FAILED: {result}"));
                    }
                });
            rows.push(View::HStack(vec![
                View::Text(name.clone()).font_size(12),
                View::Caption("engine".to_owned()),
                View::Spacer,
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
            .tooltip("Capture the current mixer state as a session snapshot")
            .on_press(move |_| {
                let Some(core) = &capture_core else {
                    capture_status.set("MIXER SNAPSHOT FAILED: ENGINE UNAVAILABLE".to_owned());
                    return;
                };
                // The engine's own snapshot store keeps parameters, plugin
                // states and routing (recall/apply/diff); the card feeds it
                // the live desk values instead of keeping a parallel copy.
                let mut states = std::collections::HashMap::<u32, f32>::new();
                let mut plugins = Vec::<hirari_core_bridge::snapshots::PluginSnapshotState>::new();
                for track in capture_tracks.get() {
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
                let count = capture_snapshots.get().len();
                let name = format!("SNAP {:02}", count + 1);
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
                    let mut list = capture_snapshots.get();
                    list.push((name, String::new()));
                    capture_snapshots.set(list);
                    capture_status.set("MIXER SNAPSHOT CAPTURED".to_owned());
                } else {
                    capture_status.set(format!("MIXER SNAPSHOT FAILED: {result}"));
                }
            });
        let mut body = vec![View::HStack(vec![
            icon("save"),
            View::Text("MIXER SNAPSHOTS (SESSION)".to_owned()).font_size(14),
            View::Spacer,
            View::from(capture_button).frame(Some(78), Some(24)),
        ])];
        if snapshots.is_empty() {
            body.push(View::Caption(
                "No session snapshots. Capture the desk before a rough balance so you can return to it."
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
}
