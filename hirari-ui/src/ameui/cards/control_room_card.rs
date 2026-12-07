//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Button with explicit centered text content at a fixed width so
/// the label stays readable inside grow/squeeze rows (the default
/// artwork rendering collapses long labels to an icon glyph).
fn text_button(label: String, width: u32) -> ame_ui::view::ButtonView {
    ButtonView::new(label.clone())
        .content(View::Center(vec![View::Text(label)]).frame(Some(width), Some(20)))
}

type CueState = hirari_core_bridge::control_room::ControlRoomCueState;
type CueCore = Option<std::rc::Rc<HirariCore>>;

fn cue_add(core: &CueCore, cues: &State<Vec<CueState>>) -> bool {
    let Some(core) = core else { return false };
    let current = cues.get();
    let next_id = current.iter().map(|cue| cue.id).max().unwrap_or(0) + 1;
    if !core.upsert_control_room_cue(next_id, 1.0, true) {
        return false;
    }
    cues.set({
        let mut next = current;
        next.push(CueState {
            id: next_id,
            gain: 1.0,
            enabled: true,
            bus_track_id: None,
            output_channel: None,
            click_enabled: false,
        });
        next
    });
    true
}

fn cue_remove(
    core: &CueCore,
    cues: &State<Vec<CueState>>,
    active: &State<Option<u32>>,
    id: u32,
) -> bool {
    let Some(core) = core else { return false };
    if !core.remove_control_room_cue(id) {
        return false;
    }
    cues.set(
        cues.get()
            .into_iter()
            .filter(|cue| cue.id != id)
            .collect::<Vec<_>>(),
    );
    if active.get() == Some(id) {
        active.set(None);
    }
    true
}

fn cue_set_enabled(core: &CueCore, cues: &State<Vec<CueState>>, id: u32, next: bool) -> bool {
    let Some(core) = core else { return false };
    if !core.set_control_room_cue_enabled(id, next) {
        return false;
    }
    cues.set(
        cues.get()
            .into_iter()
            .map(|mut cue| {
                if cue.id == id {
                    cue.enabled = next;
                }
                cue
            })
            .collect::<Vec<_>>(),
    );
    true
}

fn cue_set_gain(core: &CueCore, cues: &State<Vec<CueState>>, id: u32, gain: f32) -> bool {
    let Some(core) = core else { return false };
    let clamped = gain.clamp(0.0, 4.0);
    if !clamped.is_finite() {
        return false;
    }
    let enabled = cues
        .get()
        .iter()
        .find(|cue| cue.id == id)
        .map(|cue| cue.enabled)
        .unwrap_or(true);
    if !core.upsert_control_room_cue(id, clamped, enabled) {
        return false;
    }
    cues.set(
        cues.get()
            .into_iter()
            .map(|mut cue| {
                if cue.id == id {
                    cue.gain = clamped;
                }
                cue
            })
            .collect::<Vec<_>>(),
    );
    true
}

fn cue_set_click(core: &CueCore, cues: &State<Vec<CueState>>, id: u32, next: bool) -> bool {
    let Some(core) = core else { return false };
    if !core.set_control_room_cue_click_enabled(id, next) {
        return false;
    }
    cues.set(
        cues.get()
            .into_iter()
            .map(|mut cue| {
                if cue.id == id {
                    cue.click_enabled = next;
                }
                cue
            })
            .collect::<Vec<_>>(),
    );
    true
}

fn cue_select(core: &CueCore, active: &State<Option<u32>>, id: u32) -> bool {
    let Some(core) = core else { return false };
    if !core.select_control_room_cue(Some(id)) {
        return false;
    }
    active.set(Some(id));
    true
}

fn cue_cycle_bus(
    core: &CueCore,
    cues: &State<Vec<CueState>>,
    active: &State<Option<u32>>,
    bus_ids: &[u32],
    id: u32,
) -> bool {
    let Some(core) = core else { return false };
    let Some(current) = cues
        .get()
        .iter()
        .find(|cue| cue.id == id)
        .map(|cue| cue.bus_track_id)
    else {
        return false;
    };
    let mut options: Vec<Option<u32>> = vec![None];
    options.extend(bus_ids.iter().copied().filter(|bus| *bus != 0).map(Some));
    let position = options
        .iter()
        .position(|option| *option == current)
        .unwrap_or(0);
    let next = options[(position + 1) % options.len()];
    if !core.set_control_room_cue_bus_track(id, next) {
        return false;
    }
    cues.set(
        cues.get()
            .into_iter()
            .map(|mut cue| {
                if cue.id == id {
                    cue.bus_track_id = next;
                }
                cue
            })
            .collect::<Vec<_>>(),
    );
    if next.is_none() && active.get() == Some(id) {
        active.set(None);
    }
    true
}

/// Cycles the cue's hardware output channel through `None` (main
/// monitor pair) and the even stereo pairs 0, 2, …, 30 — the only
/// assignments `set_control_room_cue_output_channel` accepts.
fn cue_cycle_output_channel(core: &CueCore, cues: &State<Vec<CueState>>, id: u32) -> bool {
    let Some(core) = core else { return false };
    let Some(current) = cues
        .get()
        .iter()
        .find(|cue| cue.id == id)
        .map(|cue| cue.output_channel)
    else {
        return false;
    };
    let mut options: Vec<Option<u32>> = vec![None];
    options.extend((0..=30u32).step_by(2).map(Some));
    let position = options
        .iter()
        .position(|option| *option == current)
        .unwrap_or(0);
    let next = options[(position + 1) % options.len()];
    if !core.set_control_room_cue_output_channel(id, next) {
        return false;
    }
    cues.set(
        cues.get()
            .into_iter()
            .map(|mut cue| {
                if cue.id == id {
                    cue.output_channel = next;
                }
                cue
            })
            .collect::<Vec<_>>(),
    );
    true
}

impl HirariAmeApp {
    pub(crate) fn control_room_card_view(&self) -> View {
        // CONTROL ROOM card (control room): dim + talkback on the monitor bus,
        // engine-driven so the values round-trip through the poll each refresh.
        // CONTROL ROOM card (control room / monitor settings): DIM with
        // dB depth, TALKBACK with gain, plus speaker registration, selection
        // and gain — engine-backed so selection round-trips to the monitor.
        let control_room_card = {
            let dim_core = self.core.clone();
            let dim_state = self.control_room_dim.clone();
            let dim_checkbox = CheckboxView::new("DIM", self.control_room_dim.get())
                .action_id("control_room.dim")
                .on_toggle(move |next| {
                    if let Some(core) = &dim_core {
                        core.set_control_room_dim(next);
                    }
                    dim_state.set(next);
                });
            let dim_db_state = self.control_room_dim_db.clone();
            let dim_db_core = self.core.clone();
            let dim_db_feedback = self.transport_feedback.clone();
            let dim_db_slider = SliderView::new(self.control_room_dim_db.get(), -60.0, 0.0)
                .action_id("control_room.dim_db")
                .on_change(move |value| {
                    let clamped = value.clamp(-60.0, 0.0);
                    if let Some(core) = &dim_db_core {
                        let report = dim_db_feedback.clone();
                        if engine_checked(
                            core.set_control_room_dim_db(clamped),
                            "Set dim depth",
                            move |msg| {
                                if report.get().as_deref() != Some(msg.as_str()) {
                                    report.set(Some(msg));
                                }
                            },
                        ) {
                            dim_db_state.set(clamped);
                        }
                    }
                });
            let talkback_state = self.talkback_enabled.clone();
            let talkback_gain_state = self.talkback_gain.clone();
            let talkback_core = self.core.clone();
            let talkback_checkbox = CheckboxView::new("TALKBACK", self.talkback_enabled.get())
                .action_id("control_room.talkback")
                .on_toggle(move |next| {
                    if let Some(core) = &talkback_core {
                        core.set_control_room_talkback(next, talkback_gain_state.get());
                    }
                    talkback_state.set(next);
                });
            let gain_state = self.talkback_gain.clone();
            let gain_core = self.core.clone();
            let gain_talkback_state = self.talkback_enabled.clone();
            let gain_slider = SliderView::new(self.talkback_gain.get(), 0.0, 4.0)
                .action_id("control_room.talkback_gain")
                .on_change(move |value| {
                    let clamped = value.clamp(0.0, 4.0);
                    gain_state.set(clamped);
                    if let Some(core) = &gain_core {
                        core.set_control_room_talkback(gain_talkback_state.get(), clamped);
                    }
                });
            let tb_channel = self
                .core
                .as_ref()
                .map(|core| core.control_room_talkback_input_channel())
                .unwrap_or(0);
            let tb_core = self.core.clone();
            let tb_feedback = self.transport_feedback.clone();
            let tb_button = text_button(format!("CH {tb_channel}"), 90)
                .action_id("control_room.talkback_channel_cycle")
                .secondary()
                .on_press(move |_| {
                    if let Some(core) = &tb_core {
                        let report = tb_feedback.clone();
                        engine_checked(
                            core.set_control_room_talkback_input_channel((tb_channel + 1) % 32),
                            "Talkback channel",
                            move |msg| report.set(Some(msg)),
                        );
                    }
                });
            let tone_core = self.core.clone();
            let tone_state = self.test_tone_enabled.clone();
            let tone_on = self.test_tone_enabled.get();
            let test_tone_button = text_button("TEST TONE".to_owned(), 110)
                .action_id("control_room.test_tone")
                .on_press(move |_| {
                    let Some(core) = &tone_core else { return };
                    core.set_test_tone(!tone_on);
                    tone_state.set(core.is_test_tone_enabled());
                });
            let test_tone_button = if tone_on {
                test_tone_button.primary()
            } else {
                test_tone_button.secondary()
            };
            let speakers = self.control_room_speakers.get();
            let selected_index = self
                .control_room_speaker_index
                .get()
                .min(speakers.len().saturating_sub(1) as u32);
            let add_core = self.core.clone();
            let add_rows = self.control_room_speakers.clone();
            let add_index = self.control_room_speaker_index.clone();
            let add_button = ButtonView::new("ADD SPK")
                .content(
                    View::Center(vec![View::Text("ADD SPK".to_owned())]).frame(Some(110), Some(20)),
                )
                .action_id("control_room.add_speaker")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &add_core else { return };
                    let current = add_rows.get();
                    let next_index = current.len() as u32 + 1;
                    let name = format!("SPK {next_index}");
                    if core.add_control_room_speaker(&name, 1.0) {
                        add_rows.set({
                            let mut next = current;
                            next.push(name);
                            next
                        });
                        add_index.set(next_index.saturating_sub(1));
                    }
                });
            let speaker_gain_core = self.core.clone();
            let speaker_gain_index = self.control_room_speaker_index.clone();
            let speaker_gain_rows = self.control_room_speakers.clone();
            let speaker_gain_values = self.control_room_speaker_gains.clone();
            let speaker_gain_value = self
                .control_room_speaker_gains
                .get()
                .get(selected_index as usize)
                .copied()
                .unwrap_or(1.0);
            let speaker_gain = SliderView::new(speaker_gain_value, 0.0, 4.0)
                .action_id("control_room.speaker_gain")
                .on_change(move |value| {
                    let index = speaker_gain_index
                        .get()
                        .min(speaker_gain_rows.get().len().saturating_sub(1) as u32);
                    let clamped = value.clamp(0.0, 4.0);
                    if let Some(core) = &speaker_gain_core {
                        if core.set_control_room_speaker_gain(index, clamped) {
                            speaker_gain_values.set({
                                let mut gains = speaker_gain_values.get();
                                if (index as usize) < gains.len() {
                                    gains[index as usize] = clamped;
                                }
                                gains
                            });
                        }
                    }
                });
            let remove_core = self.core.clone();
            let remove_rows = self.control_room_speakers.clone();
            let remove_index = self.control_room_speaker_index.clone();
            let remove_feedback = self.transport_feedback.clone();
            let remove_button = ButtonView::new("DEL SPK")
                .action_id("control_room.remove_speaker")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &remove_core else { return };
                    let mut current = remove_rows.get();
                    let index = remove_index.get() as usize;
                    if index >= current.len() {
                        return;
                    }
                    let report = remove_feedback.clone();
                    if !engine_checked(
                        core.remove_control_room_speaker(index as u32),
                        "Remove speaker",
                        move |msg| report.set(Some(msg)),
                    ) {
                        return;
                    }
                    current.remove(index);
                    if current.is_empty() {
                        remove_index.set(0);
                    } else if (index as u32) >= current.len() as u32 {
                        remove_index.set(current.len() as u32 - 1);
                    }
                    remove_rows.set(current);
                });
            let mut speaker_views = vec![View::HStack(vec![
                icon("headphones"),
                View::Text("CTRL ROOM".to_owned()),
            ])];
            speaker_views.push(View::HStack(vec![
                dim_checkbox.into(),
                View::Caption("dB".to_owned()),
                dim_db_slider.into(),
                View::Caption(format!("{:+.0}", self.control_room_dim_db.get())),
                talkback_checkbox.into(),
                gain_slider.into(),
                View::Caption(format!("GAIN {:.2}", self.talkback_gain.get())),
            ]));
            speaker_views.push(View::HStack(vec![
                View::Caption("TB IN".to_owned()),
                tb_button.into(),
                test_tone_button.into(),
            ]));
            speaker_views.push(View::HStack(vec![
                View::Caption("MONITORS".to_owned()),
                add_button.into(),
                speaker_gain.into(),
                remove_button.into(),
            ]));
            if speakers.is_empty() {
                speaker_views.push(View::Caption(
                    "No monitor speakers registered — ADD SPK creates one.".to_owned(),
                ));
            } else {
                for (index, name) in speakers.iter().enumerate() {
                    let select_core = self.core.clone();
                    let select_feedback = self.transport_feedback.clone();
                    let select_index = self.control_room_speaker_index.clone();
                    let make_selected = index == selected_index as usize;
                    let speaker_label =
                        format!("{}{}", if make_selected { "● " } else { "" }, name);
                    let select_button = ButtonView::new(speaker_label.clone())
                        .content(
                            View::Center(vec![View::Text(speaker_label)])
                                .frame(Some(180), Some(20)),
                        )
                        .action_id(format!("control_room.select.{index}"))
                        .secondary()
                        .on_press(move |_| {
                            if let Some(core) = &select_core {
                                let report = select_feedback.clone();
                                let both_ok = core.select_control_room_speaker(index as u32)
                                    && core.set_control_room_speaker_enabled(index as u32, true);
                                if engine_checked(both_ok, "Select speaker", move |msg| {
                                    report.set(Some(msg))
                                }) {
                                    select_index.set(index as u32);
                                }
                            }
                        });
                    speaker_views.push(View::HStack(vec![select_button.into()]));
                }
            }
            // Cue mixes: per-cue select / enable / gain / click / bus /
            // delete, engine-backed like the speakers above. The list
            // itself is mirrored from the engine by the poll.
            let cues = self.control_room_cues.get();
            let active_cue = self.control_room_active_cue.get();
            let bus_ids: Vec<u32> = self
                .tracks
                .get()
                .iter()
                .filter(|track| matches!(track.kind.trim(), "Bus" | "Aux"))
                .map(|track| track.id)
                .collect();
            let add_cue_core = self.core.clone();
            let add_cue_rows = self.control_room_cues.clone();
            let add_cue_button = text_button("ADD CUE".to_owned(), 110)
                .action_id("control_room.add_cue")
                .secondary()
                .on_press(move |_| {
                    cue_add(&add_cue_core, &add_cue_rows);
                });
            speaker_views.push(View::HStack(vec![
                View::Caption("CUES".to_owned()),
                add_cue_button.into(),
            ]));
            if cues.is_empty() {
                speaker_views.push(View::Caption(
                    "No cue mixes registered — ADD CUE creates one.".to_owned(),
                ));
            } else {
                for cue in &cues {
                    let cue_id = cue.id;
                    let select_core = self.core.clone();
                    let select_active = self.control_room_active_cue.clone();
                    let is_active = active_cue == Some(cue_id);
                    let select_button = text_button(
                        format!("{}CUE {}", if is_active { "● " } else { "" }, cue_id),
                        120,
                    )
                    .action_id(format!("control_room.cue_select.{cue_id}"))
                    .secondary()
                    .on_press(move |_| {
                        cue_select(&select_core, &select_active, cue_id);
                    });
                    let enabled_core = self.core.clone();
                    let enabled_rows = self.control_room_cues.clone();
                    let enabled_checkbox = CheckboxView::new("ON", cue.enabled)
                        .action_id(format!("control_room.cue_enabled.{cue_id}"))
                        .on_toggle(move |next| {
                            cue_set_enabled(&enabled_core, &enabled_rows, cue_id, next);
                        });
                    let gain_core = self.core.clone();
                    let gain_rows = self.control_room_cues.clone();
                    let gain_slider = SliderView::new(cue.gain, 0.0, 4.0)
                        .action_id(format!("control_room.cue_gain.{cue_id}"))
                        .on_change(move |value| {
                            cue_set_gain(&gain_core, &gain_rows, cue_id, value);
                        });
                    let click_core = self.core.clone();
                    let click_rows = self.control_room_cues.clone();
                    let click_checkbox = CheckboxView::new("CLICK", cue.click_enabled)
                        .action_id(format!("control_room.cue_click.{cue_id}"))
                        .on_toggle(move |next| {
                            cue_set_click(&click_core, &click_rows, cue_id, next);
                        });
                    let bus_core = self.core.clone();
                    let bus_rows = self.control_room_cues.clone();
                    let bus_active = self.control_room_active_cue.clone();
                    let bus_ids_for_row = bus_ids.clone();
                    let bus_button = text_button(
                        format!(
                            "BUS {}",
                            cue.bus_track_id
                                .map(|bus| bus.to_string())
                                .unwrap_or_else(|| "--".to_owned())
                        ),
                        100,
                    )
                    .action_id(format!("control_room.cue_bus.{cue_id}"))
                    .secondary()
                    .on_press(move |_| {
                        cue_cycle_bus(&bus_core, &bus_rows, &bus_active, &bus_ids_for_row, cue_id);
                    });
                    let output_core = self.core.clone();
                    let output_rows = self.control_room_cues.clone();
                    let output_button = text_button(
                        format!(
                            "OUT {}",
                            cue.output_channel
                                .map(|channel| channel.to_string())
                                .unwrap_or_else(|| "--".to_owned())
                        ),
                        100,
                    )
                    .action_id(format!("control_room.cue_output.{cue_id}"))
                    .secondary()
                    .on_press(move |_| {
                        cue_cycle_output_channel(&output_core, &output_rows, cue_id);
                    });
                    let remove_core = self.core.clone();
                    let remove_rows = self.control_room_cues.clone();
                    let remove_active = self.control_room_active_cue.clone();
                    let remove_button = text_button("DEL".to_owned(), 64)
                        .action_id(format!("control_room.cue_remove.{cue_id}"))
                        .secondary()
                        .on_press(move |_| {
                            cue_remove(&remove_core, &remove_rows, &remove_active, cue_id);
                        });
                    speaker_views.push(View::HStack(vec![
                        select_button.into(),
                        enabled_checkbox.into(),
                        gain_slider.into(),
                        View::Caption(format!("{:.2}", cue.gain)),
                        click_checkbox.into(),
                        bus_button.into(),
                        output_button.into(),
                        remove_button.into(),
                    ]));
                }
            }
            View::Card(vec![View::VStack(speaker_views)])
        };

        control_room_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cue_helpers_add_gain_remove_against_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_cues)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_cues() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let cues = app.control_room_cues.clone();
        let active = app.control_room_active_cue.clone();

        assert!(cue_add(&app.core, &cues), "ADD CUE must reach the engine");
        assert_eq!(cues.get().len(), 1);
        let id = cues.get()[0].id;
        assert_ne!(id, 0);
        assert!(
            core.control_room_json().contains(&format!("\"id\":{id}")),
            "engine state must carry the new cue"
        );

        assert!(cue_set_gain(&app.core, &cues, id, 2.5));
        assert_eq!(cues.get()[0].gain, 2.5);
        assert!(cue_set_enabled(&app.core, &cues, id, false));
        assert!(!cues.get()[0].enabled);
        assert!(cue_set_click(&app.core, &cues, id, true));
        assert!(cues.get()[0].click_enabled);

        // Output channel cycles None -> 0 -> 2 -> ... -> 30 -> None.
        assert_eq!(cues.get()[0].output_channel, None);
        assert!(cue_cycle_output_channel(&app.core, &cues, id));
        assert_eq!(cues.get()[0].output_channel, Some(0));
        assert!(cue_cycle_output_channel(&app.core, &cues, id));
        assert_eq!(cues.get()[0].output_channel, Some(2));
        for _ in 0..15 {
            assert!(cue_cycle_output_channel(&app.core, &cues, id));
        }
        assert_eq!(cues.get()[0].output_channel, None);

        assert!(cue_remove(&app.core, &cues, &active, id));
        assert!(cues.get().is_empty());
        assert!(
            !core.control_room_json().contains(&format!("\"id\":{id}")),
            "engine state must drop the removed cue"
        );
    }

    #[test]
    fn talkback_channel_and_test_tone_wire_to_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert_eq!(core.control_room_talkback_input_channel(), 0);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_control_room.set(true);
                app.show_spectrum.set(false);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 806,
                    },
                )
                .unwrap();
                let tb = harness
                    .find_button("CH 0")
                    .expect("talkback channel cycler must paint");
                assert!(harness.click_button(tb).unwrap());
                assert_eq!(core.control_room_talkback_input_channel(), 1);

                let tone = harness
                    .find_button("TEST TONE")
                    .expect("test tone button must paint");
                assert!(harness.click_button(tone).unwrap());
                assert!(core.is_test_tone_enabled());
                assert!(harness.app().test_tone_enabled.get());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn previews_control_room_speakers_with_engine_gain() {
        let Ok(output) = std::env::var("HIRARI_CONTROL_ROOM_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.add_control_room_speaker("Alt Monitors", 3.0));
        assert!(core.select_control_room_speaker(1));
        assert!(core.upsert_control_room_cue(7, 1.5, true));
        app.workspace_screen.set("MASTER".to_owned());
        app.show_control_room.set(true);
        app.show_spectrum.set(false);
        app.show_genesis.set(false);
        // Drive the poll so the mirrored speaker state is populated.
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("● Alt Monitors").is_some(),
            "selected speaker row must paint its name with the selection marker"
        );
        assert!(
            harness.find_button("CUE 7").is_some(),
            "cue row must paint its select label"
        );
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn speaker_poll_sync_reflects_engine_speakers_and_gains() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_speakers)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_speakers() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");

        // Engine-side speaker the UI list does not know about yet.
        assert!(core.add_control_room_speaker("Alt Monitors", 2.0));
        assert!(core.select_control_room_speaker(1));

        // The periodic poll mirrors speakers, gains, and selection.
        for _ in 0..12 {
            app.poll_engine();
        }
        assert!(
            app.control_room_speakers
                .get()
                .iter()
                .any(|name| name == "Alt Monitors"),
            "poll must mirror engine speaker names"
        );
        assert_eq!(app.control_room_speaker_index.get(), 1);
        assert_eq!(app.control_room_speaker_gains.get().get(1), Some(&2.0));

        // A later engine-side gain change reaches the mirrored state
        // (and therefore the slider's initial value) on the next sync.
        assert!(core.set_control_room_speaker_gain(1, 3.0));
        for _ in 0..12 {
            app.poll_engine();
        }
        assert_eq!(app.control_room_speaker_gains.get().get(1), Some(&3.0));
    }
}
