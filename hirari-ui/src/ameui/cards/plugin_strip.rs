//! View cards for the AmeUI shell.
use crate::ameui::*;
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
                    rows.push(View::HStack(vec![
                        icon(plugin_icon_name),
                        View::Text(plugin_name(*plugin_type, index)),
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
}
