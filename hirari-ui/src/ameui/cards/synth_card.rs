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
        _ => "POLY",
    }
}

fn synth_preset_names(core: Option<&HirariCore>) -> Vec<String> {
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
                    item.get("name")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default()
}

impl HirariAmeApp {
    pub(crate) fn synth_card_view(&self) -> View {
        // SYNTH card (synth panel parity): engine picker, built-in
        // poly/FM preset picker, and the eight engine macros via
        // set_macro_value. Local echo mirrors what was sent.
        let synth_engine_state = self.synth_engine.clone();
        let synth_preset_state = self.synth_preset.clone();
        let label = engine_label(self.synth_engine.get());
        let synth_engine_core = self.core.clone();
        let synth_engine_preset_state = self.synth_preset.clone();
        let synth_engine_feedback = self.transport_feedback.clone();
        let synth_engine_button = ButtonView::new(format!("ENGINE: {label}"))
            .content(View::HStack(vec![
                icon("synth"),
                View::Text(format!("ENGINE · {label}")),
            ]))
            .tooltip("Choose instrument engine")
            .action_id("synth.engine_cycle")
            .secondary()
            .on_press(move |_| {
                let next = (synth_engine_state.get() + 1) % 5;
                // Missing engine (init-failed run): report like a
                // core refusal instead of a silent dead click; the
                // local engine selection does not advance either way.
                if let Some(core) = &synth_engine_core {
                    let report = synth_engine_feedback.clone();
                    let response = if next >= 3 {
                        let preset = if next == 4 { 8 } else { 0 };
                        core.set_preview_synth_preset_json(preset)
                    } else {
                        core.set_preview_synth_engine_diagnostic_json(next)
                    };
                    if engine_checked(diagnostic_ok(&response), "Set synth engine", move |msg| {
                        report.set(Some(msg))
                    }) {
                        synth_engine_state.set(next);
                        if next >= 3 {
                            synth_engine_preset_state.set(if next == 4 { 8 } else { 0 });
                        }
                    }
                } else {
                    synth_engine_feedback.set(Some("Set synth engine FAILED".to_owned()));
                }
            });
        let preset_names = synth_preset_names(self.core.as_deref());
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
        let preset_button = ButtonView::new(format!("PRESET: {preset_name}"))
            .content(View::HStack(vec![
                icon("synth_filter"),
                View::Text(format!("PRESET · {}", preset_name.to_uppercase())),
            ]))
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
                        if let Some(engine) = value.get("engine").and_then(serde_json::Value::as_u64) {
                            preset_engine_state.set(engine as u32);
                        }
                        if let Some(name) = value.get("name").and_then(serde_json::Value::as_str) {
                            preset_feedback.set(Some(format!("SYNTH PRESET: {name}")));
                        }
                    }
                } else {
                    preset_feedback.set(Some("Set synth preset FAILED".to_owned()));
                }
            });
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
        let synth_card = View::Card(vec![View::VStack(vec![
            View::wrap(6, 6, vec![synth_engine_button.into(), preset_button.into()]),
            View::grid(4, 10, macro_controls),
        ])]);

        synth_card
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
                // Engine-init-failed run mode: the synth controls
                // still paint, so a missing core must report like a
                // core refusal instead of dead-clicking silently.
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
                // Macros default to 0.5, so dragging to 0.75 is a
                // real move that must reach the handler.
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

}
