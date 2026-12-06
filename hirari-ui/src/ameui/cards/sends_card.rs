//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn sends_card_view(&self) -> View {
        // SENDS card (audio routing / aux sends parity): source
        // cycler, destination bus cycler, gain slider with live apply,
        // pre/post toggle and send enable.
        let sends_card = {
            let tracks_for_sends = self.tracks.get();
            let source_count = tracks_for_sends.len() as u32;
            let bus_count = tracks_for_sends
                .iter()
                .filter(|track| track.kind == "Bus" || track.kind == "Aux")
                .count() as u32;
            let source_index = if source_count == 0 {
                0
            } else {
                (self.send_source.get() as usize) % source_count as usize
            };
            let dest_index = if bus_count == 0 {
                0
            } else {
                (self.send_dest.get() as usize) % bus_count as usize
            };
            let source_label = tracks_for_sends
                .get(source_index)
                .map(|track| track.name.clone())
                .unwrap_or_else(|| "NO SOURCE".to_owned());
            let source_id = tracks_for_sends
                .get(source_index)
                .map(|track| track.id)
                .unwrap_or(0);
            let dest_track = tracks_for_sends
                .iter()
                .filter(|track| track.kind == "Bus" || track.kind == "Aux")
                .nth(dest_index);
            let dest_label = dest_track
                .map(|track| track.name.clone())
                .unwrap_or_else(|| "NO BUS".to_owned());
            let dest_id = dest_track.map(|track| track.id).unwrap_or(0);
            let s_idx = self.send_source.clone();
            let send_source_button = ButtonView::new(format!("SRC: {source_label}"))
                .action_id("sends.source_cycle")
                .secondary()
                .on_press(move |_| {
                    if source_count > 0 {
                        s_idx.set((s_idx.get() + 1) % source_count);
                    }
                });
            let d_idx = self.send_dest.clone();
            let send_dest_button = ButtonView::new(format!("-> {dest_label}"))
                .action_id("sends.dest_cycle")
                .secondary()
                .on_press(move |_| {
                    if bus_count > 0 {
                        d_idx.set((d_idx.get() + 1) % bus_count);
                    }
                });
            let gain_state = self.send_gain.clone();
            let gain_apply_core = self.core.clone();
            let gain_source = source_id;
            let gain_dest = dest_id;
            let gain_enabled = self.send_enabled.clone();
            let gain_pre = self.send_pre.clone();
            let gain_slider = SliderView::new(self.send_gain.get(), 0.0, 1.0)
                .action_id("sends.gain")
                .on_change(move |value| {
                    let value = value.clamp(0.0, 1.0);
                    gain_state.set(value);
                    // Live-apply on change, like the aux-sends panel.
                    if let Some(core) = &gain_apply_core {
                        let _ = core.set_send_route(
                            gain_source,
                            gain_dest,
                            value,
                            gain_pre.get(),
                            gain_enabled.get(),
                        );
                    }
                });
            let pre_state = self.send_pre.clone();
            let pre_apply_core = self.core.clone();
            let pre_source = source_id;
            let pre_dest = dest_id;
            let pre_gain = self.send_gain.clone();
            let pre_enabled = self.send_enabled.clone();
            let send_pre_button = ButtonView::new(if self.send_pre.get() { "PRE" } else { "POST" })
                .action_id("sends.pre_toggle")
                .secondary()
                .on_press(move |_| {
                    let next = !pre_state.get();
                    pre_state.set(next);
                    if let Some(core) = &pre_apply_core {
                        let _ = core.set_send_route(
                            pre_source,
                            pre_dest,
                            pre_gain.get(),
                            next,
                            pre_enabled.get(),
                        );
                    }
                });
            let enable_core = self.core.clone();
            let enable_source = source_id;
            let enable_dest = dest_id;
            let enable_gain = self.send_gain.clone();
            let enable_pre = self.send_pre.clone();
            let enable_state = self.send_enabled.clone();
            let enable_button = ButtonView::new(if self.send_enabled.get() {
                "SEND ON"
            } else {
                "SEND OFF"
            })
            .action_id("sends.enable_toggle")
            .primary()
            .on_press(move |_| {
                let next = !enable_state.get();
                enable_state.set(next);
                if let Some(core) = &enable_core {
                    let _ = core.set_send_route(
                        enable_source,
                        enable_dest,
                        enable_gain.get(),
                        enable_pre.get(),
                        next,
                    );
                }
            });
            // Sidechain key link: source -> destination plugin slot,
            // tap point, and an explicit link toggle. The engine
            // records the link with undo; disabling removes it.
            let sc_source_index = if source_count == 0 {
                0
            } else {
                (self.sidechain_source.get() as usize) % source_count as usize
            };
            let sc_dest_index = if source_count == 0 {
                0
            } else {
                (self.sidechain_dest.get() as usize) % source_count as usize
            };
            let sc_source_track = tracks_for_sends.get(sc_source_index);
            let sc_dest_track = tracks_for_sends.get(sc_dest_index);
            let sc_source_id = sc_source_track.map(|track| track.id).unwrap_or(0);
            let sc_dest_id = sc_dest_track.map(|track| track.id).unwrap_or(0);
            let sc_plugin_count = sc_dest_track
                .map(|track| track.plugin_types.len() as u32)
                .unwrap_or(0);
            let sc_plugin_index = if sc_plugin_count == 0 {
                0
            } else {
                self.sidechain_plugin.get() % sc_plugin_count
            };
            let sc_tap = self.sidechain_tap.get().min(2);
            let sc_linked = sc_source_id != 0
                && sc_dest_id != 0
                && self.core.as_ref().is_some_and(|core| {
                    core.has_sidechain_link(sc_source_id, sc_dest_id, sc_plugin_index)
                });
            let sc_source_state = self.sidechain_source.clone();
            let sc_source_button = ButtonView::new(format!(
                "KEY: {}",
                sc_source_track
                    .map(|track| track.name.clone())
                    .unwrap_or_else(|| "NO SOURCE".to_owned())
            ))
            .action_id("sends.sidechain_source_cycle")
            .secondary()
            .disabled(source_count == 0)
            .on_press(move |_| {
                if source_count > 0 {
                    sc_source_state.set((sc_source_state.get() + 1) % source_count);
                }
            });
            let sc_dest_state = self.sidechain_dest.clone();
            let sc_dest_button = ButtonView::new(format!(
                "-> {}",
                sc_dest_track
                    .map(|track| track.name.clone())
                    .unwrap_or_else(|| "NO DEST".to_owned())
            ))
            .action_id("sends.sidechain_dest_cycle")
            .secondary()
            .disabled(source_count == 0)
            .on_press(move |_| {
                if source_count > 0 {
                    sc_dest_state.set((sc_dest_state.get() + 1) % source_count);
                }
            });
            let sc_plugin_state = self.sidechain_plugin.clone();
            let sc_plugin_button = ButtonView::new(if sc_plugin_count == 0 {
                "PLUG —".to_owned()
            } else {
                format!("PLUG {sc_plugin_index}")
            })
            .action_id("sends.sidechain_plugin_cycle")
            .secondary()
            .disabled(sc_plugin_count == 0)
            .on_press(move |_| {
                if sc_plugin_count > 0 {
                    sc_plugin_state.set((sc_plugin_state.get() + 1) % sc_plugin_count);
                }
            });
            let sc_tap_state = self.sidechain_tap.clone();
            let sc_tap_button =
                ButtonView::new(["PRE-FX", "POST-FX", "POST-FADER"][sc_tap as usize])
                    .action_id("sends.sidechain_tap_cycle")
                    .secondary()
                    .on_press(move |_| {
                        sc_tap_state.set((sc_tap_state.get() + 1) % 3);
                    });
            let sc_link_core = self.core.clone();
            let sc_link_status = self.status.clone();
            let sc_link_button = ButtonView::new(if sc_linked { "LINKED" } else { "LINK" })
                .action_id("sends.sidechain_link_toggle")
                .on_press(move |_| {
                    let Some(core) = &sc_link_core else { return };
                    if core.set_sidechain_link(
                        sc_source_id,
                        sc_dest_id,
                        sc_plugin_index,
                        sc_tap,
                        !sc_linked,
                    ) {
                        sc_link_status.set(if sc_linked {
                            "SIDECHAIN DISCONNECTED".to_owned()
                        } else {
                            "SIDECHAIN LINKED".to_owned()
                        });
                    } else {
                        sc_link_status.set("SIDECHAIN LINK REJECTED".to_owned());
                    }
                });
            let sc_link_button = if sc_linked {
                sc_link_button.primary()
            } else {
                sc_link_button.secondary()
            };
            View::Card(vec![View::VStack(vec![
                View::HStack(vec![
                    icon("send"),
                    View::Text("SENDS".to_owned()),
                    icon("speaker"),
                    send_source_button.into(),
                    icon("route"),
                    send_dest_button.into(),
                    View::Caption("GAIN".to_owned()),
                    gain_slider.into(),
                    send_pre_button.into(),
                    enable_button.into(),
                ]),
                View::HStack(vec![
                    icon("route"),
                    View::Caption("SIDECHAIN".to_owned()),
                    sc_source_button.into(),
                    sc_dest_button.into(),
                    sc_plugin_button.into(),
                    sc_tap_button.into(),
                    sc_link_button.into(),
                ]),
            ])])
        };

        sends_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sidechain_app() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32, u32) {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let source = core.add_audio_track();
        let dest = core.add_audio_track();
        assert_ne!(source, 0);
        assert_ne!(dest, 0);
        assert_ne!(source, dest);
        assert!(core.add_plugin(dest, 0), "destination needs a plugin slot");
        app.workspace_screen.set("MIXER".to_owned());
        app.show_sends.set(true);
        app.show_native_mixer_controls.set(true);
        app.show_genesis.set(false);
        app.sidechain_dest.set(1);
        for _ in 0..12 {
            app.poll_engine();
        }
        (app, core, source, dest)
    }

    #[test]
    fn sidechain_link_toggle_creates_and_removes_link() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let (app, core, source, dest) = sidechain_app();
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(
                    !core.has_sidechain_link(source, dest, 0),
                    "no link must exist before toggling"
                );
                let link = harness
                    .find_button("LINK")
                    .expect("sidechain LINK button must paint");
                assert!(harness.click_button(link).unwrap());
                assert!(
                    core.has_sidechain_link(source, dest, 0),
                    "LINK must create the engine sidechain link"
                );
                assert!(harness.app().status.get().contains("LINKED"));

                let linked = harness
                    .find_button("LINKED")
                    .or_else(|| harness.find_button("LINK"))
                    .expect("linked state button must paint");
                assert!(harness.click_button(linked).unwrap());
                assert!(
                    !core.has_sidechain_link(source, dest, 0),
                    "toggling again must remove the link"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn previews_sidechain_row() {
        let Ok(output) = std::env::var("HIRARI_SIDECHAIN_SHOT") else {
            return;
        };
        let (app, _core, _source, _dest) = sidechain_app();
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(harness.find_button("LINK").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }
}
