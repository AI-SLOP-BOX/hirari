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
impl HirariAmeApp {
    pub(crate) fn synth_card_view(&self) -> View {
        // SYNTH card (synth panel parity): engine picker and the
        // eight engine macros via set_macro_value. Local echo mirrors what
        // was sent; no engine getter exists for these values yet.
        let synth_engine_state = self.synth_engine.clone();
        let engine_label = match self.synth_engine.get() {
            0 => "SYNTH",
            2 => "SAMPLER",
            _ => "WAVETABLE",
        };
        let synth_engine_core = self.core.clone();
        let synth_engine_feedback = self.transport_feedback.clone();
        let synth_engine_button = ButtonView::new(format!("ENGINE: {engine_label}"))
            .content(View::HStack(vec![
                icon("synth"),
                View::Text(format!("ENGINE · {engine_label}")),
            ]))
            .tooltip("Choose instrument engine")
            .action_id("synth.engine_cycle")
            .secondary()
            .on_press(move |_| {
                let next = (synth_engine_state.get() + 1) % 3;
                // Missing engine (init-failed run): report like a
                // core refusal instead of a silent dead click; the
                // local engine selection does not advance either way.
                if let Some(core) = &synth_engine_core {
                    let report = synth_engine_feedback.clone();
                    if engine_checked(
                        diagnostic_ok(&core.set_preview_synth_engine_diagnostic_json(next)),
                        "Set synth engine",
                        move |msg| report.set(Some(msg)),
                    ) {
                        synth_engine_state.set(next);
                    }
                } else {
                    synth_engine_feedback.set(Some("Set synth engine FAILED".to_owned()));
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
                View::from(slider)
                    .with_accessibility_name(format!("Synth macro {}", index + 1)),
            ]));
        }
        let synth_card = View::Card(vec![View::VStack(vec![
            View::HStack(vec![synth_engine_button.into()]),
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
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
