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
                if let Some(core) = &synth_engine_core {
                    let report = synth_engine_feedback.clone();
                    if engine_checked(
                        diagnostic_ok(&core.set_preview_synth_engine_diagnostic_json(next)),
                        "Set synth engine",
                        move |msg| report.set(Some(msg)),
                    ) {
                        synth_engine_state.set(next);
                    }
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
