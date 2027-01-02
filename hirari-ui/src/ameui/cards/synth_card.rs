//! View cards for the AmeUI shell.
use crate::ameui::*;

/// The bridge's plain synth setters return `()`, so the checked path goes
/// through their diagnostic variants (which apply the change and report
/// `{"ok":true}` only when the engine accepted it).
fn diagnostic_ok(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

fn engine_label(engine: u32) -> &'static str {
    match engine {
        0 => "SINE",
        1 => "SAW MIX",
        2 => "TRI MIX",
        3 => "POLY",
        4 => "FM",
        5 => "WT",
        _ => "POLY",
    }
}

fn wave_name(wave: u32) -> &'static str {
    match wave {
        0 => "SAW",
        1 => "SQR",
        2 => "PUL",
        3 => "TRI",
        4 => "SIN",
        _ => "---",
    }
}

fn synth_parameter_label(id: u32) -> &'static str {
    match id {
        0 => "OSC A",
        1 => "OSC B",
        2 => "MIX",
        3 => "DETUNE",
        4 => "SUB",
        5 => "NOISE",
        6 => "FM RATIO",
        7 => "FM INDEX",
        8 => "ATTACK",
        9 => "DECAY",
        10 => "SUSTAIN",
        11 => "RELEASE",
        12 => "F.ATTACK",
        13 => "F.DECAY",
        14 => "F.SUSTAIN",
        15 => "CUTOFF",
        16 => "RESONANCE",
        17 => "ENV AMOUNT",
        18 => "KEY TRACK",
        19 => "LFO RATE",
        20 => "LFO DEPTH",
        21 => "LFO FILTER",
        22 => "SPREAD",
        23 => "DRIVE",
        24 => "OUTPUT",
        25 => "WT POSITION",
        26 => "WT LFO",
        _ => "PARAM",
    }
}

fn synth_parameter_display(id: u32, value: f32) -> String {
    match id {
        0 | 1 => wave_name(value.round() as u32).to_owned(),
        2 | 4 | 5 | 16 | 18 | 21 | 22 | 25 | 26 => format!("{:.0}%", value * 100.0),
        3 => format!("{:+.0} c", value),
        6 | 23 | 24 => format!("{:.2}", value),
        7 => format!("{:.2}", value),
        8 | 9 | 11 | 12 | 13 => {
            if value < 1.0 {
                format!("{:.0} ms", value * 1000.0)
            } else {
                format!("{:.2} s", value)
            }
        }
        10 | 14 => format!("{:.2}", value),
        15 => {
            if value >= 1000.0 {
                format!("{:.2} kHz", value / 1000.0)
            } else {
                format!("{:.0} Hz", value)
            }
        }
        17 => format!("{:+.1} oct", value),
        19 => format!("{:.2} Hz", value),
        20 => format!("{:.0} c", value),
        _ => format!("{:.2}", value),
    }
}

fn parse_synth_snapshot(value: &serde_json::Value) -> Option<[f32; 27]> {
    let params = value.get("params")?;
    let list = value.get("parameters")?.as_array()?;
    let mut patch = [0.0_f32; 27];
    let mut seen = false;
    for item in list {
        let id = item.get("id")?.as_u64()? as usize;
        let name = item.get("name")?.as_str()?;
        if id >= patch.len() {
            continue;
        }
        patch[id] = params.get(name)?.as_f64()? as f32;
        seen = true;
    }
    seen.then_some(patch)
}

/// Loads the current built-in synth patch snapshot from Core for the editor.
pub(in crate::ameui) fn synth_patch_from_core(core: Option<&HirariCore>) -> [f32; 27] {
    let Some(core) = core else {
        return [0.0; 27];
    };
    let Ok(value) =
        serde_json::from_str::<serde_json::Value>(&core.preview_synth_parameters_json())
    else {
        return [0.0; 27];
    };
    parse_synth_snapshot(&value).unwrap_or([0.0; 27])
}

fn sync_patch_from_core(core: &HirariCore, state: &State<[f32; 27]>) {
    state.set(synth_patch_from_core(Some(core)));
}

fn preset_entries(core: Option<&HirariCore>) -> Vec<(u32, String, u32)> {
    let Some(core) = core else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&core.preview_synth_presets_json())
    else {
        return Vec::new();
    };
    value
        .get("presets")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    Some((
                        item.get("id")?.as_u64()? as u32,
                        item.get("name")?.as_str()?.to_owned(),
                        item.get("engine")?.as_u64()? as u32,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parameter_metadata(core: Option<&HirariCore>) -> Vec<(u32, f32, f32)> {
    let Some(core) = core else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&core.preview_synth_presets_json())
    else {
        return Vec::new();
    };
    value
        .get("parameters")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    Some((
                        item.get("id")?.as_u64()? as u32,
                        item.get("min")?.as_f64()? as f32,
                        item.get("max")?.as_f64()? as f32,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

impl HirariAmeApp {
    pub(crate) fn synth_card_view(&self) -> View {
        // SYNTH EDITOR card: engine/preset/reset header, live visualizer,
        // preset bank, oscillator wave selectors, parameter grid and the
        // eight engine macro sliders.
        let synth_engine_state = self.synth_engine.clone();
        let synth_preset_state = self.synth_preset.clone();
        let patch_state = self.synth_patch.clone();
        let label = engine_label(self.synth_engine.get());
        let synth_engine_core = self.core.clone();
        let synth_engine_preset_state = self.synth_preset.clone();
        let synth_engine_patch_state = self.synth_patch.clone();
        let synth_engine_feedback = self.transport_feedback.clone();
        let synth_engine_button = ButtonView::new(format!("ENGINE: {label}"))
            .content(View::Text(format!("ENGINE · {label}")))
            .tooltip("Choose instrument engine")
            .action_id("synth.engine_cycle")
            .secondary()
            .on_press(move |_| {
                let next = (synth_engine_state.get() + 1) % 6;
                // Missing engine (init-failed run): report like a
                // core refusal instead of a silent dead click; the
                // local engine selection does not advance either way.
                if let Some(core) = &synth_engine_core {
                    let report = synth_engine_feedback.clone();
                    let response = if next >= 3 {
                        let preset = if next == 5 { 14 } else if next == 4 { 8 } else { 0 };
                        core.set_preview_synth_preset_json(preset)
                    } else {
                        core.set_preview_synth_engine_diagnostic_json(next)
                    };
                    if engine_checked(diagnostic_ok(&response), "Set synth engine", move |msg| {
                        report.set(Some(msg))
                    }) {
                        synth_engine_state.set(next);
                        if next >= 3 {
                            synth_engine_preset_state.set(if next == 5 { 14 } else if next == 4 { 8 } else { 0 });
                        }
                        sync_patch_from_core(core, &synth_engine_patch_state);
                        synth_engine_feedback
                            .set(Some(format!("SYNTH ENGINE: {}", engine_label(next))));
                    }
                } else {
                    synth_engine_feedback.set(Some("Set synth engine FAILED".to_owned()));
                }
            });

        let entries = preset_entries(self.core.as_deref());
        let preset_names: Vec<String> = entries.iter().map(|(_, name, _)| name.clone()).collect();
        let preset_count = if preset_names.is_empty() {
            14u32
        } else {
            preset_names.len() as u32
        };
        let current_preset = self.synth_preset.get().min(preset_count - 1);
        let preset_name = preset_names
            .get(current_preset as usize)
            .cloned()
            .unwrap_or_else(|| format!("PRESET {}", current_preset + 1));
        let preset_core = self.core.clone();
        let preset_feedback = self.transport_feedback.clone();
        let preset_engine_state = self.synth_engine.clone();
        let preset_patch_state = self.synth_patch.clone();
        let preset_button = ButtonView::new(format!("PRESET: {preset_name}"))
            .content(View::Text(format!("PRESET · {}", preset_name.to_uppercase())))
            .tooltip("Cycle the built-in Poly/FM synth presets")
            .action_id("synth.preset_cycle")
            .secondary()
            .on_press(move |_| {
                let next = (synth_preset_state.get() + 1) % preset_count;
                let Some(core) = &preset_core else {
                    preset_feedback.set(Some("Set synth preset FAILED".to_owned()));
                    return;
                };
                let response = core.set_preview_synth_preset_json(next);
                if diagnostic_ok(&response) {
                    synth_preset_state.set(next);
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&response) {
                        if let Some(engine) = value.get("engine").and_then(serde_json::Value::as_u64)
                        {
                            preset_engine_state.set(engine as u32);
                        }
                        if let Some(name) = value.get("name").and_then(serde_json::Value::as_str) {
                            preset_feedback.set(Some(format!("SYNTH PRESET: {name}")));
                        }
                    }
                    sync_patch_from_core(core, &preset_patch_state);
                } else {
                    preset_feedback.set(Some("Set synth preset FAILED".to_owned()));
                }
            });

        let reset_core = self.core.clone();
        let reset_feedback = self.transport_feedback.clone();
        let reset_patch_state = self.synth_patch.clone();
        let reset_button = ButtonView::new("RESET PATCH")
            .content(View::Text("RESET PATCH".to_owned()).font_size(11))
            .action_id("synth.params_reset")
            .secondary()
            .tooltip("Clear parameter edits and restore the selected preset")
            .on_press(move |_| {
                let Some(core) = &reset_core else {
                    reset_feedback.set(Some("Reset synth parameters FAILED".to_owned()));
                    return;
                };
                let response = core.reset_preview_synth_parameters_json();
                if diagnostic_ok(&response) {
                    sync_patch_from_core(core, &reset_patch_state);
                    reset_feedback.set(Some("SYNTH PARAMETERS RESET".to_owned()));
                } else {
                    reset_feedback.set(Some("Reset synth parameters FAILED".to_owned()));
                }
            });

        let mut preset_buttons: Vec<View> = Vec::with_capacity(entries.len());
        for (id, name, engine) in &entries {
            let preset_core = self.core.clone();
            let preset_state = self.synth_preset.clone();
            let preset_engine_state = self.synth_engine.clone();
            let preset_feedback = self.transport_feedback.clone();
            let preset_patch_state = self.synth_patch.clone();
            let id = *id;
            let engine = *engine;
            let name_owned = name.clone();
            let mut button = ButtonView::new(name.clone())
                .action_id(format!("synth.preset.{id}"))
                .tooltip(format!("Load preset {name}"));
            button = if id == current_preset {
                button.primary()
            } else {
                button.secondary()
            };
            button = button.on_press(move |_| {
                let Some(core) = &preset_core else {
                    preset_feedback.set(Some("Set synth preset FAILED".to_owned()));
                    return;
                };
                let response = core.set_preview_synth_preset_json(id);
                if diagnostic_ok(&response) {
                    preset_state.set(id);
                    preset_engine_state.set(engine);
                    sync_patch_from_core(core, &preset_patch_state);
                    preset_feedback.set(Some(format!("SYNTH PRESET: {name_owned}")));
                } else {
                    preset_feedback.set(Some("Set synth preset FAILED".to_owned()));
                }
            });
            preset_buttons.push(button.into());
        }

        let patch = self.synth_patch.get();
        let is_fm = self.synth_engine.get() == 4;
        let is_wave = self.synth_engine.get() == 5;
        let mut wave_rows: Vec<View> = Vec::with_capacity(2);
        for osc in 0..2u32 {
            let current_wave = patch.get(osc as usize).copied().unwrap_or(0.0).round() as u32;
            let mut buttons: Vec<View> = Vec::with_capacity(5);
            for wave in 0..5u32 {
                let wave_core = self.core.clone();
                let wave_patch = self.synth_patch.clone();
                let wave_feedback = self.transport_feedback.clone();
                let mut button = ButtonView::new(wave_name(wave))
                    .action_id(format!("synth.wave.{osc}.{wave}"))
                    .tooltip(format!(
                        "Set OSC {} waveform to {}",
                        if osc == 0 { "A" } else { "B" },
                        wave_name(wave)
                    ));
                button = if wave == current_wave {
                    button.primary()
                } else {
                    button.secondary()
                };
                button = button.on_press(move |_| {
                    let Some(core) = &wave_core else {
                        wave_feedback.set(Some("Set synth parameter FAILED".to_owned()));
                        return;
                    };
                    let response = core.set_preview_synth_parameter_json(osc, wave as f32);
                    if diagnostic_ok(&response) {
                        let mut next = wave_patch.get();
                        if (osc as usize) < next.len() {
                            next[osc as usize] = wave as f32;
                        }
                        wave_patch.set(next);
                        wave_feedback.set(Some(format!(
                            "OSC {} · {}",
                            if osc == 0 { "A" } else { "B" },
                            wave_name(wave)
                        )));
                    } else {
                        wave_feedback.set(Some("Set synth parameter FAILED".to_owned()));
                    }
                });
                buttons.push(button.into());
            }
            wave_rows.push(View::VStack(vec![
                View::Caption(format!(
                    "OSC {} · {}",
                    if osc == 0 { "A" } else { "B" },
                    wave_name(current_wave)
                ))
                .font_size(11),
                View::wrap(6, 6, buttons),
            ]));
        }

        let mut param_controls: Vec<View> = Vec::new();
        for (id, min, max) in parameter_metadata(self.core.as_deref()) {
            if id <= 1 {
                continue;
            }
            if (id == 6 || id == 7) && !is_fm {
                continue;
            }
            if (id == 25 || id == 26) && !is_wave {
                continue;
            }
            let current = patch
                .get(id as usize)
                .copied()
                .unwrap_or(min)
                .clamp(min, max);
            let param_core = self.core.clone();
            let param_patch = self.synth_patch.clone();
            let param_feedback = self.transport_feedback.clone();
            let slider = SliderView::new(current, min, max)
                .action_id(format!("synth.param.{id}"))
                .on_change(move |value| {
                    let value = if value.is_finite() {
                        value.clamp(min, max)
                    } else {
                        return;
                    };
                    let Some(core) = &param_core else {
                        param_feedback.set(Some("Set synth parameter FAILED".to_owned()));
                        return;
                    };
                    let response = core.set_preview_synth_parameter_json(id, value);
                    if diagnostic_ok(&response) {
                        let mut next = param_patch.get();
                        if (id as usize) < next.len() {
                            next[id as usize] = value;
                        }
                        param_patch.set(next);
                    } else {
                        param_feedback.set(Some("Set synth parameter FAILED".to_owned()));
                    }
                });
            param_controls.push(View::VStack(vec![
                View::Caption(format!(
                    "{} {}",
                    synth_parameter_label(id),
                    synth_parameter_display(id, current)
                ))
                .font_size(10),
                View::from(slider).with_accessibility_name(format!(
                    "Synth parameter {}",
                    synth_parameter_label(id)
                )),
            ]));
        }

        let mut macro_controls: Vec<View> = Vec::with_capacity(8);
        for index in 0..8u32 {
            let macros_state = self.synth_macros.clone();
            let macro_core = self.core.clone();
            let macro_feedback = self.transport_feedback.clone();
            let current = self.synth_macros.get()[index as usize];
            let slider = SliderView::new(current, 0.0, 1.0)
                .action_id(format!("synth.macro.{index}"))
                .on_change(move |value| {
                    let clamped = value.clamp(0.0, 1.0);
                    // Missing engine: report like a core refusal
                    // instead of silently swallowing the drag; the
                    // local macro echo does not move either way.
                    if let Some(core) = &macro_core {
                        let report = macro_feedback.clone();
                        if engine_checked(
                            diagnostic_ok(&core.set_macro_value_diagnostic_json(index, clamped)),
                            "Set synth macro",
                            move |msg| {
                                if report.get().as_deref() != Some(msg.as_str()) {
                                    report.set(Some(msg));
                                }
                            },
                        ) {
                            let mut macros = macros_state.get();
                            macros[index as usize] = clamped;
                            macros_state.set(macros);
                        }
                    } else {
                        macro_feedback.set(Some("Set synth macro FAILED".to_owned()));
                    }
                });
            macro_controls.push(View::VStack(vec![
                View::HStack(vec![
                    icon("synth_filter"),
                    View::Caption(format!("M{}", index + 1)),
                ]),
                View::from(slider).with_accessibility_name(format!("Synth macro {}", index + 1)),
            ]));
        }

        let viewport = self.viewport_width.get();
        let canvas_width = viewport.saturating_sub(190).clamp(360, 700);
        let mut rows = vec![
            View::HStack(vec![
                icon("synth"),
                View::Text("SYNTH EDITOR".to_owned())
                    .font_size(13)
                    .weight(ame_ui::view::TextWeight::Bold),
                View::Caption(format!("{} · {}", label, preset_name.to_uppercase())),
            ]),
            View::wrap(
                6,
                6,
                vec![
                    synth_engine_button.into(),
                    preset_button.into(),
                    reset_button.into(),
                ],
            ),
            View::HStack(vec![View::canvas("synth_visual")
                .frame(Some(canvas_width), Some(236))]),
        ];
        if !preset_buttons.is_empty() {
            rows.push(View::VStack(vec![
                View::Caption("PRESET BANK".to_owned()).font_size(11),
                View::wrap(6, 6, preset_buttons),
            ]));
        }
        rows.push(View::wrap(10, 10, wave_rows));
        if !param_controls.is_empty() {
            rows.push(View::VStack(vec![
                View::Caption("PARAMETERS".to_owned()).font_size(11),
                View::grid(4, 8, param_controls),
            ]));
        }
        rows.push(View::VStack(vec![
            View::Caption("MACROS".to_owned()).font_size(11),
            View::grid(4, 10, macro_controls),
        ]));
        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_slider_by_action(
        tree: &ame_ui::view::ViewTree,
        action: &str,
    ) -> Option<ame_ui::view::ViewId> {
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Slider { action_id, .. } = &node.kind {
                if action_id.as_deref() == Some(action) {
                    return Some(node.id);
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

    #[test]
    fn synth_controls_report_missing_engine_and_keep_local_state() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                app.core = None;
                app.workspace_screen.set("PLUGINS".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1600,
                    },
                )
                .unwrap();
                harness.app().transport_feedback.set(None);
                let engine_before = harness.app().synth_engine.get();
                let macros_before = harness.app().synth_macros.get();

                let engine_button = harness
                    .find_button_by_action("synth.engine_cycle")
                    .expect("synth engine button must paint on the PLUGINS page");
                assert!(harness.click_button(engine_button).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Set synth engine FAILED")
                );
                assert_eq!(
                    harness.app().synth_engine.get(),
                    engine_before,
                    "a missing engine must not advance the local engine selection"
                );

                harness.app().transport_feedback.set(None);
                let _ = harness.refresh();
                let slider = find_slider_by_action(harness.tree(), "synth.macro.0")
                    .expect("synth macro slider must paint on the PLUGINS page");
                assert!(harness.drag_slider_to(slider, 0.75).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Set synth macro FAILED")
                );
                assert_eq!(
                    harness.app().synth_macros.get(),
                    macros_before,
                    "a missing engine must not move the local macro echo"
                );
                harness.app().transport_feedback.set(None);
                let _ = harness.refresh();
                let preset_button = harness
                    .find_button_by_action("synth.preset_cycle")
                    .expect("synth preset button must paint on the PLUGINS page");
                assert!(harness.click_button(preset_button).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Set synth preset FAILED")
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn synth_preset_button_cycles_and_updates_engine_echo() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PLUGINS".to_owned());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1600,
            },
        )
        .unwrap();
        harness.app().transport_feedback.set(None);
        let preset_button = harness
            .find_button_by_action("synth.preset_cycle")
            .expect("synth preset button must paint");
        assert!(harness.click_button(preset_button).unwrap());
        harness.refresh().unwrap();
        assert_eq!(harness.app().synth_preset.get(), 1);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("SYNTH PRESET: Warm Pad")
        );
        assert_eq!(
            harness.app().synth_engine.get(),
            3,
            "selecting an analog preset must switch the engine echo to POLY"
        );
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text.contains("WARM PAD")),
            "preset button must paint the selected preset: {texts:?}"
        );
    }

    #[test]
    fn synth_editor_preset_bank_wave_buttons_and_parameters_edit_patch() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PLUGINS".to_owned());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 2400,
            },
        )
        .unwrap();
        harness.app().transport_feedback.set(None);
        let preset_button = harness
            .find_button_by_action("synth.preset.4")
            .expect("preset bank button for Acid Bass must paint");
        assert!(harness.click_button(preset_button).unwrap());
        harness.refresh().unwrap();
        assert_eq!(harness.app().synth_preset.get(), 4);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("SYNTH PRESET: Acid Bass")
        );
        let patch = harness.app().synth_patch.get();
        assert!(
            (patch[15] - 280.0).abs() < 1.0e-3,
            "Acid Bass cutoff must load into the patch: {}",
            patch[15]
        );
        let wave_button = harness
            .find_button_by_action("synth.wave.0.1")
            .expect("OSC A SQR wave button must paint");
        assert!(harness.click_button(wave_button).unwrap());
        harness.refresh().unwrap();
        assert_eq!(harness.app().synth_patch.get()[0], 1.0);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("OSC A · SQR")
        );
        let slider = find_slider_by_action(harness.tree(), "synth.param.15")
            .expect("cutoff parameter slider must paint");
        assert!(harness.drag_slider_to(slider, 0.5).unwrap());
        harness.refresh().unwrap();
        assert_ne!(harness.app().synth_patch.get()[15], patch[15]);
        let reset_button = harness
            .find_button_by_action("synth.params_reset")
            .expect("reset patch button must paint");
        assert!(harness.click_button(reset_button).unwrap());
        harness.refresh().unwrap();
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("SYNTH PARAMETERS RESET")
        );
        assert!((harness.app().synth_patch.get()[15] - 280.0).abs() < 1.0e-3);
        assert_eq!(harness.app().synth_patch.get()[0], 0.0);
    }
    #[test]
    fn synth_editor_wave_preset_loads_morph_controls_and_engine() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PLUGINS".to_owned());
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 2600,
            },
        )
        .unwrap();
        harness.app().transport_feedback.set(None);
        let preset_button = harness
            .find_button_by_action("synth.preset.14")
            .expect("wave preset button for WT Glass must paint");
        assert!(harness.click_button(preset_button).unwrap());
        harness.refresh().unwrap();
        assert_eq!(harness.app().synth_preset.get(), 14);
        assert_eq!(harness.app().synth_engine.get(), 5);
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("SYNTH PRESET: WT Glass")
        );
        let patch = harness.app().synth_patch.get();
        assert!((patch[25] - 0.25).abs() < 1.0e-3);
        assert!((patch[26] - 0.15).abs() < 1.0e-3);
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text.contains("WT POSITION")),
            "wave morph controls must paint for a wave preset: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text.contains("WT GLASS")),
            "wave preset caption must paint: {texts:?}"
        );
    }
}
