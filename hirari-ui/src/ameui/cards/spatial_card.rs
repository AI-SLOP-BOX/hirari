//! Spatial audio card: per-track spatial position, speaker layout gains
//! and the binaural HRTF kernel install/clear controls.
use crate::ameui::*;

impl HirariAmeApp {
    pub(crate) fn spatial_card_view(&self) -> View {
        let track_id = self
            .selected_clip
            .get()
            .map(|(track, _)| track)
            .unwrap_or_else(|| self.piano_track.get());
        let layout = self.spatial_layout.get();
        let state_json = self
            .core
            .as_ref()
            .map(|core| core.track_spatial_json(track_id, &layout))
            .unwrap_or_default();
        let parsed: serde_json::Value =
            serde_json::from_str(&state_json).unwrap_or(serde_json::Value::Null);
        let ok = parsed["ok"].as_bool().unwrap_or(false);
        let x = parsed["x"].as_f64().unwrap_or(0.0) as f32;
        let y = parsed["y"].as_f64().unwrap_or(0.0) as f32;
        let z = parsed["z"].as_f64().unwrap_or(0.0) as f32;
        let azimuth = parsed["azimuth_deg"].as_f64().unwrap_or(0.0);
        let elevation = parsed["elevation_deg"].as_f64().unwrap_or(0.0);

        let layout_status = self.spatial_status.clone();
        let layout_state = self.spatial_layout.clone();
        let layout_button = ButtonView::new(format!("LAYOUT {}", layout.to_uppercase()))
            .action_id("spatial.layout")
            .secondary()
            .tooltip("Cycle the speaker layout (stereo / quad / 5.1 / 7.1 / 7.1.4)")
            .on_press(move |_| {
                let next =
                    hirari_core_bridge::spatial_audio::SpatialLayout::parse(&layout_state.get())
                        .map(|layout| layout.next().name())
                        .unwrap_or("7.1.4");
                layout_state.set(next.to_owned());
                layout_status.set(format!("SPATIAL LAYOUT {next}"));
            });
        let apply_core = self.core.clone();
        let apply_status = self.spatial_status.clone();
        let apply_button = ButtonView::new("APPLY HRTF")
            .action_id("spatial.apply_hrtf")
            .secondary()
            .disabled(self.core.is_none() || !ok)
            .tooltip("Synthesize the 128-tap binaural HRTF for this position and install it")
            .on_press(move |_| {
                let Some(core) = &apply_core else {
                    apply_status.set("SPATIAL UNAVAILABLE".to_owned());
                    return;
                };
                let diagnostic: serde_json::Value =
                    serde_json::from_str(&core.apply_spatial_hrtf_diagnostic_json(track_id))
                        .unwrap_or(serde_json::Value::Null);
                if diagnostic["ok"].as_bool().unwrap_or(false) {
                    apply_status.set(format!(
                        "SPATIAL HRTF APPLIED · {} TAPS",
                        diagnostic["taps"].as_u64().unwrap_or(0)
                    ));
                } else {
                    apply_status.set("SPATIAL HRTF FAILED".to_owned());
                }
            });
        let clear_core = self.core.clone();
        let clear_status = self.spatial_status.clone();
        let clear_button = ButtonView::new("CLEAR HRTF")
            .action_id("spatial.clear_hrtf")
            .secondary()
            .disabled(self.core.is_none())
            .tooltip("Remove the measured/synthesized HRTF kernel from the panner")
            .on_press(move |_| {
                let Some(core) = &clear_core else {
                    clear_status.set("SPATIAL UNAVAILABLE".to_owned());
                    return;
                };
                clear_status.set(if core.clear_spatial_hrtf(track_id) {
                    "SPATIAL HRTF CLEARED".to_owned()
                } else {
                    "SPATIAL HRTF CLEAR FAILED".to_owned()
                });
            });

        let axis_button =
            |label: &'static str, action: &'static str, delta: (f32, f32, f32)| -> View {
                let axis_core = self.core.clone();
                let axis_status = self.spatial_status.clone();
                ButtonView::new(label)
                    .action_id(action)
                    .secondary()
                    .disabled(self.core.is_none() || !ok)
                    .tooltip("Move the spatial position by 25 units on this axis")
                    .on_press(move |_| {
                        let Some(core) = &axis_core else {
                            axis_status.set("SPATIAL UNAVAILABLE".to_owned());
                            return;
                        };
                        let next_x = (x + delta.0).clamp(-100.0, 100.0);
                        let next_y = (y + delta.1).clamp(-100.0, 100.0);
                        let next_z = (z + delta.2).clamp(-100.0, 100.0);
                        if core.set_track_spatial_position(track_id, next_x, next_y, next_z) {
                            axis_status.set(format!(
                                "SPATIAL X {next_x:+.0} Y {next_y:+.0} Z {next_z:+.0}"
                            ));
                        } else {
                            axis_status.set("SPATIAL MOVE FAILED".to_owned());
                        }
                    })
                    .into()
            };
        let x_minus = axis_button("X-", "spatial.x_minus", (-25.0, 0.0, 0.0));
        let x_plus = axis_button("X+", "spatial.x_plus", (25.0, 0.0, 0.0));
        let y_minus = axis_button("Y-", "spatial.y_minus", (0.0, -25.0, 0.0));
        let y_plus = axis_button("Y+", "spatial.y_plus", (0.0, 25.0, 0.0));
        let z_minus = axis_button("Z-", "spatial.z_minus", (0.0, 0.0, -25.0));
        let z_plus = axis_button("Z+", "spatial.z_plus", (0.0, 0.0, 25.0));

        let speaker_text = if ok {
            let speakers: Vec<String> = parsed["speakers"]
                .as_array()
                .map(|speakers| {
                    speakers
                        .iter()
                        .map(|speaker| {
                            format!(
                                "{} {:.2}",
                                speaker["name"].as_str().unwrap_or("?"),
                                speaker["gain"].as_f64().unwrap_or(0.0)
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            format!("SPEAKER GAINS · {}", speakers.join(" / "))
        } else {
            "SPEAKER GAINS · NO TRACK".to_owned()
        };

        let mut rows = vec![
            View::HStack(vec![icon("audio"), View::Text("SPATIAL AUDIO".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold)]),
            View::HStack(vec![
                layout_button.into(),
                apply_button.into(),
                clear_button.into(),
            ]),
        ];
        if ok {
            rows.push(readable_caption(format!(
                "POSITION X {x:+.0} Y {y:+.0} Z {z:+.0} · AZ {azimuth:+.1}° EL {elevation:+.1}°"
            )));
            rows.push(View::HStack(vec![
                x_minus, x_plus, y_minus, y_plus, z_minus, z_plus,
            ]));
            rows.push(readable_caption(speaker_text));
        } else {
            rows.push(readable_caption(
                "Select a track in Arrangement to edit spatial position.",
            ));
        }
        rows.push(readable_caption(self.spatial_status.get()));
        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_card_moves_the_position_cycles_layouts_and_installs_hrtf() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                app.workspace_screen.set("AUDIO".to_owned());
                app.show_genesis.set(false);
                app.piano_track.set(track);
                app.viewport_height.set(12000);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 12000,
                    },
                )
                .unwrap();

                let x_plus = harness
                    .find_button_by_action("spatial.x_plus")
                    .expect("spatial X+ button must paint");
                assert!(harness.click_button(x_plus).unwrap());
                assert_eq!(
                    harness.app().spatial_status.get(),
                    "SPATIAL X +25 Y +0 Z +0"
                );
                let state: serde_json::Value =
                    serde_json::from_str(&core.track_spatial_json(track, "7.1.4"))
                        .expect("spatial JSON");
                assert_eq!(state["x"], 25.0);
                harness.refresh().unwrap();

                let z_plus = harness
                    .find_button_by_action("spatial.z_plus")
                    .expect("spatial Z+ button must paint");
                assert!(harness.click_button(z_plus).unwrap());
                assert_eq!(
                    harness.app().spatial_status.get(),
                    "SPATIAL X +25 Y +0 Z +25"
                );
                harness.refresh().unwrap();

                let layout = harness
                    .find_button_by_action("spatial.layout")
                    .expect("spatial layout cycler must paint");
                assert!(harness.click_button(layout).unwrap());
                assert_eq!(harness.app().spatial_status.get(), "SPATIAL LAYOUT stereo");
                harness.refresh().unwrap();

                let apply = harness
                    .find_button_by_action("spatial.apply_hrtf")
                    .expect("spatial apply HRTF button must paint");
                assert!(harness.click_button(apply).unwrap());
                assert_eq!(
                    harness.app().spatial_status.get(),
                    "SPATIAL HRTF APPLIED · 128 TAPS"
                );
                harness.refresh().unwrap();

                let clear = harness
                    .find_button_by_action("spatial.clear_hrtf")
                    .expect("spatial clear HRTF button must paint");
                assert!(harness.click_button(clear).unwrap());
                assert_eq!(harness.app().spatial_status.get(), "SPATIAL HRTF CLEARED");
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
