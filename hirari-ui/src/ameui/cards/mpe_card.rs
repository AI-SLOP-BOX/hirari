//! View card for the project MPE voice router on the MIDI page.
use crate::ameui::*;

impl HirariAmeApp {
    pub(crate) fn mpe_card_view(&self) -> View {
        // MPE card (MIDI page): the engine's project-scoped MPE voice router
        // follows live MIDI on MIDI and Instrument tracks (master channel 1
        // bend, member channels 2-16 per-note pitch, pressure and timbre).
        // The button toggles routing in the core and reports on the card
        // status; the voice count is read live from the core on every paint.
        let core = self.core.as_ref();
        let enabled = core.is_some_and(|core| core.mpe_enabled());
        let toggle_core = self.core.clone();
        let toggle_status = self.mpe_status.clone();
        let toggle_button = ButtonView::new(if enabled { "MPE ON" } else { "MPE OFF" })
            .action_id("mpe.toggle")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &toggle_core else {
                    toggle_status.set("MPE UNAVAILABLE".to_owned());
                    return;
                };
                let next = !core.mpe_enabled();
                if core.set_mpe_enabled(next) {
                    toggle_status.set(if next { "MPE ON" } else { "MPE OFF" }.to_owned());
                } else {
                    toggle_status.set("MPE TOGGLE FAILED".to_owned());
                }
            });
        let voices = core.map_or(0, |core| core.mpe_voice_count());
        let views: Vec<View> = vec![
            icon("midi"),
            View::Text("MPE".to_owned()),
            View::HStack(vec![toggle_button.into()]),
            View::Caption(format!("{voices} SOUNDING MPE VOICE(S)")),
            View::Caption(self.mpe_status.get()),
            View::Caption(
                "MPE: master channel 1 bend, member channels 2-16 carry per-note pitch, pressure and timbre. Live MIDI on MIDI and Instrument tracks feeds the project voice router."
                    .to_owned(),
            ),
        ];
        View::Card(views)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpe_toggle_button_switches_the_core_router_and_reports() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(!core.mpe_enabled());
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_mpe.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1600,
                    },
                )
                .unwrap();
                let toggle = harness
                    .find_button_by_action("mpe.toggle")
                    .expect("MPE toggle must paint");
                let _ = harness.click_button(toggle);
                assert!(core.mpe_enabled(), "the click must enable MPE in the core");
                assert_eq!(harness.app().mpe_status.get(), "MPE ON");
                let _ = harness.refresh();
                let toggle = harness
                    .find_button_by_action("mpe.toggle")
                    .expect("MPE toggle must repaint");
                let _ = harness.click_button(toggle);
                assert!(!core.mpe_enabled(), "the second click must disable MPE");
                assert_eq!(harness.app().mpe_status.get(), "MPE OFF");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn mpe_toggle_reports_without_a_core() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                app.core = None;
                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_mpe.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1600,
                    },
                )
                .unwrap();
                harness.app().mpe_status.set(String::new());
                let toggle = harness
                    .find_button_by_action("mpe.toggle")
                    .expect("MPE toggle must paint without a core");
                let _ = harness.click_button(toggle);
                assert_eq!(
                    harness.app().mpe_status.get(),
                    "MPE UNAVAILABLE",
                    "toggling without a core must report on the card status"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
