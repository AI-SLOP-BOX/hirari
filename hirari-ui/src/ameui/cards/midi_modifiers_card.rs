//! Per-track MIDI modifiers card (MIDI page): transpose, velocity
//! shift and velocity scale applied to note playback and live audition.
use crate::ameui::*;

impl HirariAmeApp {
    pub(crate) fn midi_modifiers_card_view(&self) -> View {
        let track_id = self
            .selected_clip
            .get()
            .map(|(track, _)| track)
            .unwrap_or_else(|| self.piano_track.get());
        let state_json = self
            .core
            .as_ref()
            .map(|core| core.track_midi_modifiers_json(track_id))
            .unwrap_or_default();
        let parsed: serde_json::Value =
            serde_json::from_str(&state_json).unwrap_or(serde_json::Value::Null);
        let ok = parsed["ok"].as_bool().unwrap_or(false);
        let transpose = parsed["transpose"].as_f64().unwrap_or(0.0) as f32;
        let velocity_shift = parsed["velocity_shift"].as_f64().unwrap_or(0.0) as f32;
        let velocity_scale = parsed["velocity_scale"].as_f64().unwrap_or(1.0) as f32;
        let velocity_compression = parsed["velocity_compression"].as_f64().unwrap_or(0.0) as f32;
        let velocity_limit = parsed["velocity_limit"].as_f64().unwrap_or(127.0) as f32;

        let modifier_button = |label: &'static str,
                               action: &'static str,
                               delta_transpose: f32,
                               delta_shift: f32,
                               delta_scale: f32,
                               delta_compression: f32,
                               delta_limit: f32|
         -> View {
            let core = self.core.clone();
            let status = self.midi_modifier_status.clone();
            ButtonView::new(label)
                .action_id(action)
                .secondary()
                .disabled(self.core.is_none() || !ok)
                .on_press(move |_| {
                    let Some(core) = &core else {
                        status.set("MIDI MODIFIERS UNAVAILABLE".to_owned());
                        return;
                    };
                    let next_transpose = (transpose + delta_transpose).clamp(-48.0, 48.0);
                    let next_shift = (velocity_shift + delta_shift).clamp(-100.0, 100.0);
                    let next_scale = (velocity_scale + delta_scale).clamp(0.25, 4.0);
                    let next_compression =
                        ((velocity_compression + delta_compression) * 10.0).round() / 10.0;
                    let next_compression = next_compression.clamp(0.0, 1.0);
                    let next_limit = (velocity_limit + delta_limit).round().clamp(1.0, 127.0);
                    if core.set_track_midi_modifiers_full(
                        track_id,
                        next_transpose,
                        next_shift,
                        next_scale,
                        next_compression,
                        next_limit,
                    ) {
                        status.set(format!(
                            "MIDI MODIFIERS TRANSPOSE {next_transpose:+.0} VEL {next_shift:+.0} SCALE {next_scale:.2} COMP {:.0}% LIMIT {next_limit:.0}",
                            next_compression * 100.0
                        ));
                    } else {
                        status.set("MIDI MODIFIERS FAILED".to_owned());
                    }
                })
                .into()
        };
        let transpose_down =
            modifier_button("TRANS -1", "midi_mod.transpose_down", -1.0, 0.0, 0.0, 0.0, 0.0);
        let transpose_up =
            modifier_button("TRANS +1", "midi_mod.transpose_up", 1.0, 0.0, 0.0, 0.0, 0.0);
        let velocity_down =
            modifier_button("VEL -10", "midi_mod.velocity_down", 0.0, -10.0, 0.0, 0.0, 0.0);
        let velocity_up =
            modifier_button("VEL +10", "midi_mod.velocity_up", 0.0, 10.0, 0.0, 0.0, 0.0);
        let scale_down =
            modifier_button("SCALE -0.10", "midi_mod.scale_down", 0.0, 0.0, -0.10, 0.0, 0.0);
        let scale_up =
            modifier_button("SCALE +0.10", "midi_mod.scale_up", 0.0, 0.0, 0.10, 0.0, 0.0);
        let comp_down = modifier_button(
            "COMP -10%",
            "midi_mod.compression_down",
            0.0,
            0.0,
            0.0,
            -0.10,
            0.0,
        );
        let comp_up = modifier_button(
            "COMP +10%",
            "midi_mod.compression_up",
            0.0,
            0.0,
            0.0,
            0.10,
            0.0,
        );
        let limit_down = modifier_button(
            "LIMIT -5",
            "midi_mod.limit_down",
            0.0,
            0.0,
            0.0,
            0.0,
            -5.0,
        );
        let limit_up = modifier_button(
            "LIMIT +5",
            "midi_mod.limit_up",
            0.0,
            0.0,
            0.0,
            0.0,
            5.0,
        );

        let reset_core = self.core.clone();
        let reset_status = self.midi_modifier_status.clone();
        let reset_button = ButtonView::new("RESET MODIFIERS")
            .action_id("midi_mod.reset")
            .secondary()
            .content(View::Text("RESET MODIFIERS".to_owned()).font_size(10))
            .disabled(self.core.is_none())
            .tooltip("Clear transpose, velocity shift, scale, compression and limit")
            .on_press(move |_| {
                let Some(core) = &reset_core else {
                    reset_status.set("MIDI MODIFIERS UNAVAILABLE".to_owned());
                    return;
                };
                reset_status.set(if core.reset_track_midi_modifiers(track_id) {
                    "MIDI MODIFIERS RESET".to_owned()
                } else {
                    "MIDI MODIFIERS RESET FAILED".to_owned()
                });
            });

        let apply_core = self.core.clone();
        let apply_notes = self.piano_notes.clone();
        let apply_status = self.midi_modifier_status.clone();
        let apply_button = ButtonView::new("APPLY TO NOTES")
            .action_id("midi_mod.apply")
            .secondary()
            .content(View::Text("APPLY TO NOTES".to_owned()).font_size(10))
            .disabled(self.core.is_none() || !ok)
            .tooltip(
                "Freeze transpose, velocity shift, scale, compression and limit into this track's notes in one undo step, then reset the modifiers",
            )
            .on_press(move |_| {
                let Some(core) = &apply_core else {
                    apply_status.set("MIDI MODIFIERS UNAVAILABLE".to_owned());
                    return;
                };
                if core.apply_track_midi_modifiers(track_id) {
                    crate::ameui::republish_notes_from_engine(core, &apply_notes);
                    apply_status.set("MIDI MODIFIERS APPLIED · RESET".to_owned());
                } else {
                    apply_status
                        .set("MIDI MODIFIERS NOT APPLIED (NEUTRAL OR NO NOTES)".to_owned());
                }
            });

        let mut rows = vec![View::HStack(vec![
            icon("midi"),
            View::Text("MIDI MODIFIERS".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
        ])];
        if ok {
            rows.push(readable_caption(format!(
                "TRANSPOSE {transpose:+.0} st · VELOCITY {velocity_shift:+.0} · SCALE {velocity_scale:.2}×"
            )));
            rows.push(readable_caption(format!(
                "COMPRESS {:.0}% TOWARD 64 · LIMIT {:.0}",
                velocity_compression * 100.0,
                velocity_limit
            )));
            rows.push(View::HStack(vec![
                transpose_down,
                transpose_up,
                velocity_down,
                velocity_up,
            ]));
            rows.push(View::HStack(vec![scale_down, scale_up, comp_down, comp_up]));
            rows.push(View::HStack(vec![limit_down, limit_up]));
            rows.push(View::HStack(vec![reset_button.into(), apply_button.into()]));
        } else {
            rows.push(View::Caption(
                "SELECT A MIDI OR INSTRUMENT TRACK TO EDIT MIDI MODIFIERS".to_owned(),
            ));
        }
        rows.push(View::Caption(self.midi_modifier_status.get()));
        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_modifiers_card_adjusts_and_resets_the_track_modifiers() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi_modifiers.set(true);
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

                let transpose_up = harness
                    .find_button_by_action("midi_mod.transpose_up")
                    .expect("transpose up button must paint");
                assert!(harness.click_button(transpose_up).unwrap());
                assert_eq!(
                    harness.app().midi_modifier_status.get(),
                    "MIDI MODIFIERS TRANSPOSE +1 VEL +0 SCALE 1.00 COMP 0% LIMIT 127"
                );
                let state: serde_json::Value =
                    serde_json::from_str(&core.track_midi_modifiers_json(track))
                        .expect("modifier JSON");
                assert_eq!(state["transpose"], 1.0);
                harness.refresh().unwrap();

                let velocity_down = harness
                    .find_button_by_action("midi_mod.velocity_down")
                    .expect("velocity down button must paint");
                assert!(harness.click_button(velocity_down).unwrap());
                assert_eq!(
                    harness.app().midi_modifier_status.get(),
                    "MIDI MODIFIERS TRANSPOSE +1 VEL -10 SCALE 1.00 COMP 0% LIMIT 127"
                );
                harness.refresh().unwrap();

                let scale_up = harness
                    .find_button_by_action("midi_mod.scale_up")
                    .expect("scale up button must paint");
                assert!(harness.click_button(scale_up).unwrap());
                assert_eq!(
                    harness.app().midi_modifier_status.get(),
                    "MIDI MODIFIERS TRANSPOSE +1 VEL -10 SCALE 1.10 COMP 0% LIMIT 127"
                );
                let state: serde_json::Value =
                    serde_json::from_str(&core.track_midi_modifiers_json(track))
                        .expect("modifier JSON");
                assert_eq!(state["velocity_shift"], -10.0);
                assert!((state["velocity_scale"].as_f64().unwrap() - 1.1).abs() < 1.0e-4);
                harness.refresh().unwrap();

                let reset = harness
                    .find_button_by_action("midi_mod.reset")
                    .expect("modifier reset button must paint");
                assert!(harness.click_button(reset).unwrap());
                assert_eq!(
                    harness.app().midi_modifier_status.get(),
                    "MIDI MODIFIERS RESET"
                );
                let state: serde_json::Value =
                    serde_json::from_str(&core.track_midi_modifiers_json(track))
                        .expect("modifier JSON");
                assert_eq!(state["transpose"], 0.0);
                assert_eq!(state["velocity_shift"], 0.0);
                assert_eq!(state["velocity_scale"], 1.0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn midi_modifiers_card_applies_modifiers_into_notes_undoes_and_refuses_neutral() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                let length = core.beats_to_samples(0.25) - start;
                core.set_midi_note(track, 60, 100, start, length);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi_modifiers.set(true);
                app.piano_track.set(track);
                app.viewport_height.set(12000);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 12000,
                    },
                )
                .unwrap();

                let apply = harness
                    .find_button_by_action("midi_mod.apply")
                    .expect("apply button must paint");
                assert!(harness.click_button(apply).unwrap());
                assert_eq!(
                    harness.app().midi_modifier_status.get(),
                    "MIDI MODIFIERS NOT APPLIED (NEUTRAL OR NO NOTES)"
                );
                harness.refresh().unwrap();

                let transpose_up = harness
                    .find_button_by_action("midi_mod.transpose_up")
                    .expect("transpose up button must paint");
                assert!(harness.click_button(transpose_up).unwrap());
                harness.refresh().unwrap();
                let velocity_down = harness
                    .find_button_by_action("midi_mod.velocity_down")
                    .expect("velocity down button must paint");
                assert!(harness.click_button(velocity_down).unwrap());
                harness.refresh().unwrap();

                let apply = harness
                    .find_button_by_action("midi_mod.apply")
                    .expect("apply button must still paint");
                assert!(harness.click_button(apply).unwrap());
                assert_eq!(
                    harness.app().midi_modifier_status.get(),
                    "MIDI MODIFIERS APPLIED · RESET"
                );
                let notes = harness.app().piano_notes.get();
                let note = notes
                    .iter()
                    .find(|note| note.track_id == track)
                    .expect("applied note must stay visible");
                assert_eq!(note.pitch, 61);
                assert_eq!(note.velocity, 90);
                let state: serde_json::Value =
                    serde_json::from_str(&core.track_midi_modifiers_json(track))
                        .expect("modifier JSON");
                assert_eq!(state["transpose"], 0.0);
                assert_eq!(state["velocity_shift"], 0.0);
                assert_eq!(state["velocity_scale"], 1.0);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                harness.refresh().unwrap();
                let notes = harness.app().piano_notes.get();
                let note = notes
                    .iter()
                    .find(|note| note.track_id == track)
                    .expect("undone note must stay visible");
                assert_eq!(note.pitch, 60);
                assert_eq!(note.velocity, 100);
            })
            .unwrap()
            .join()
            .unwrap();
    }
    #[test]
    fn midi_modifiers_card_steps_compression_and_limit() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_midi_modifiers.set(true);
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
                let comp_up = harness
                    .find_button_by_action("midi_mod.compression_up")
                    .expect("compression up button must paint");
                assert!(harness.click_button(comp_up).unwrap());
                let state: serde_json::Value =
                    serde_json::from_str(&core.track_midi_modifiers_json(track))
                        .expect("modifier JSON");
                assert!((state["velocity_compression"].as_f64().unwrap() - 0.1).abs() < 1.0e-4);
                harness.refresh().unwrap();
                let limit_down = harness
                    .find_button_by_action("midi_mod.limit_down")
                    .expect("limit down button must paint");
                assert!(harness.click_button(limit_down).unwrap());
                assert_eq!(
                    harness.app().midi_modifier_status.get(),
                    "MIDI MODIFIERS TRANSPOSE +0 VEL +0 SCALE 1.00 COMP 10% LIMIT 122"
                );
                let state: serde_json::Value =
                    serde_json::from_str(&core.track_midi_modifiers_json(track))
                        .expect("modifier JSON");
                assert_eq!(state["velocity_limit"], 122.0);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
