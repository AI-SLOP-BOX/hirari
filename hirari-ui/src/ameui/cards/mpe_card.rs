//! View card for the project MPE voice router on the MIDI page.
use crate::ameui::*;

/// One caption per sounding MPE member voice: channel, note, pressure,
/// timbre, bend and the channel's pitch-bend range.
fn mpe_voice_lines(json: &str) -> Vec<String> {
    let voices: serde_json::Value = serde_json::from_str(json).unwrap_or(serde_json::Value::Null);
    voices
        .as_array()
        .map(|voices| {
            voices
                .iter()
                .map(|voice| {
                    format!(
                        "CH {} / NOTE {} / P {:.2} / T {:.2} / B {:+.2} (+/-{:.0} ST)",
                        voice["channel"].as_u64().unwrap_or(0),
                        voice["note"].as_u64().unwrap_or(0),
                        voice["pressure"].as_f64().unwrap_or(0.0),
                        voice["timbre"].as_f64().unwrap_or(0.0),
                        voice["pitch_bend"].as_f64().unwrap_or(0.0),
                        voice["pitch_bend_range_semitones"].as_f64().unwrap_or(0.0),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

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
        let master_range = core.map_or(0.0, |core| core.mpe_master_pitch_bend_range());
        let range_core = self.core.clone();
        let range_status = self.mpe_status.clone();
        let range_button = ButtonView::new(format!("MASTER +/-{master_range:.0} ST"))
            .action_id("mpe.master_range")
            .secondary()
            .tooltip("Cycle the zone master-channel pitch-bend sensitivity (2 / 6 / 12 / 24 / 48 / 2 semitones)")
            .on_press(move |_| {
                let Some(core) = &range_core else {
                    range_status.set("MPE UNAVAILABLE".to_owned());
                    return;
                };
                let next = match core.mpe_master_pitch_bend_range() {
                    value if value < 6.0 => 6.0,
                    value if value < 12.0 => 12.0,
                    value if value < 24.0 => 24.0,
                    value if value < 48.0 => 48.0,
                    _ => 2.0,
                };
                if core.set_mpe_master_pitch_bend_range(next) {
                    range_status.set(format!("MPE MASTER BEND RANGE +/-{next:.0} ST"));
                } else {
                    range_status.set("MPE MASTER RANGE FAILED".to_owned());
                }
            });
        let note_range_core = self.core.clone();
        let note_range_status = self.mpe_status.clone();
        let note_range = core.map_or(0.0, |core| core.mpe_pitch_bend_range(2));
        let note_range_button = ButtonView::new(format!("NOTE +/-{note_range:.0} ST"))
            .action_id("mpe.note_range")
            .secondary()
            .tooltip(
                "Cycle member channel 2's pitch-bend sensitivity (48 / 24 / 12 / 48 semitones)",
            )
            .on_press(move |_| {
                let Some(core) = &note_range_core else {
                    note_range_status.set("MPE UNAVAILABLE".to_owned());
                    return;
                };
                let current = core.mpe_pitch_bend_range(2);
                let next = if current > 24.0 {
                    24.0
                } else if current > 12.0 {
                    12.0
                } else {
                    48.0
                };
                if core.set_mpe_pitch_bend_range(2, next) {
                    note_range_status.set(format!("MPE NOTE CH 2 RANGE +/-{next:.0} ST"));
                } else {
                    note_range_status.set("MPE NOTE RANGE FAILED".to_owned());
                }
            });
        let master_timbre_core = self.core.clone();
        let master_timbre_status = self.mpe_status.clone();
        let master_timbre = core.map_or(0.0, |core| core.mpe_master_timbre());
        let master_timbre_button = ButtonView::new(format!(
            "MASTER TIMBRE {:.0}%",
            master_timbre * 100.0
        ))
        .action_id("mpe.master_timbre")
        .secondary()
        .tooltip(
            "Cycle the zone-wide master-channel timbre offset (0 / 25 / 50 / 75 / 100 percent)",
        )
        .on_press(move |_| {
            let Some(core) = &master_timbre_core else {
                master_timbre_status.set("MPE UNAVAILABLE".to_owned());
                return;
            };
            let current = core.mpe_master_timbre();
            let next = if current < 0.25 {
                0.25
            } else if current < 0.5 {
                0.5
            } else if current < 0.75 {
                0.75
            } else if current < 1.0 {
                1.0
            } else {
                0.0
            };
            if core.set_mpe_master_timbre(next) {
                master_timbre_status.set(format!("MPE MASTER TIMBRE {:.0}%", next * 100.0));
            } else {
                master_timbre_status.set("MPE MASTER TIMBRE FAILED".to_owned());
            }
        });
        let mut views: Vec<View> = vec![
            icon("midi"),
            View::Text("MPE".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
            View::HStack(vec![
                toggle_button.into(),
                range_button.into(),
                note_range_button.into(),
                master_timbre_button.into(),
            ]),
            View::Caption(format!("{voices} SOUNDING MPE VOICE(S)")),
            View::Caption(format!(
                "MASTER BEND RANGE: +/-{master_range:.1} ST / NOTE CH 2: +/-{:.1} ST / MASTER TIMBRE {:.0}%",
                core.map_or(0.0, |core| core.mpe_pitch_bend_range(2)),
                master_timbre * 100.0
            )),
            View::Caption(self.mpe_status.get()),
            View::Caption(
                "MPE: master channel 1 bend, member channels 2-16 carry per-note pitch, pressure and timbre. Live MIDI on MIDI and Instrument tracks feeds the project voice router."
                    .to_owned(),
            ),
        ];
        let voice_lines = core
            .map(|core| mpe_voice_lines(&core.mpe_voices_json()))
            .unwrap_or_default();
        if voice_lines.is_empty() {
            views.push(View::Caption("NO SOUNDING MPE VOICES".to_owned()));
        } else {
            for line in voice_lines {
                views.push(View::Caption(line));
            }
        }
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

    #[test]
    fn mpe_master_range_button_cycles_the_zone_sensitivity() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert_eq!(core.mpe_master_pitch_bend_range(), 2.0);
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
                let range = harness
                    .find_button_by_action("mpe.master_range")
                    .expect("master range button must paint");
                let _ = harness.click_button(range);
                assert_eq!(core.mpe_master_pitch_bend_range(), 6.0);
                assert_eq!(
                    harness.app().mpe_status.get(),
                    "MPE MASTER BEND RANGE +/-6 ST"
                );
                let _ = harness.click_button(range);
                assert_eq!(core.mpe_master_pitch_bend_range(), 12.0);
                assert_eq!(
                    harness.app().mpe_status.get(),
                    "MPE MASTER BEND RANGE +/-12 ST"
                );
                let _ = harness.click_button(range);
                assert_eq!(core.mpe_master_pitch_bend_range(), 24.0);
                let _ = harness.click_button(range);
                assert_eq!(core.mpe_master_pitch_bend_range(), 48.0);
                let _ = harness.click_button(range);
                assert_eq!(core.mpe_master_pitch_bend_range(), 2.0);
                // The member channel's own 48-semitone default is untouched.
                assert_eq!(core.mpe_pitch_bend_range(2), 48.0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn mpe_master_range_button_reports_without_a_core() {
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
                let range = harness
                    .find_button_by_action("mpe.master_range")
                    .expect("master range button must paint without a core");
                let _ = harness.click_button(range);
                assert_eq!(harness.app().mpe_status.get(), "MPE UNAVAILABLE");
                harness.app().mpe_status.set(String::new());
                let note_range = harness
                    .find_button_by_action("mpe.note_range")
                    .expect("note range button must paint without a core");
                let _ = harness.click_button(note_range);
                assert_eq!(harness.app().mpe_status.get(), "MPE UNAVAILABLE");
                harness.app().mpe_status.set(String::new());
                let master_timbre = harness
                    .find_button_by_action("mpe.master_timbre")
                    .expect("master timbre button must paint without a core");
                let _ = harness.click_button(master_timbre);
                assert_eq!(harness.app().mpe_status.get(), "MPE UNAVAILABLE");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn mpe_voice_lines_format_the_sounding_voices() {
        assert_eq!(
            mpe_voice_lines(
                r#"[{"channel":2,"note":60,"pressure":0.5,"timbre":0.25,"pitch_bend":-0.5,"pitch_bend_range_semitones":48.0}]"#
            ),
            vec!["CH 2 / NOTE 60 / P 0.50 / T 0.25 / B -0.50 (+/-48 ST)"]
        );
        assert!(mpe_voice_lines("[]").is_empty());
        assert!(mpe_voice_lines("not json").is_empty());
        assert_eq!(
            mpe_voice_lines(
                r#"[{"channel":16,"note":127,"pressure":1.0,"timbre":1.0,"pitch_bend":1.0,"pitch_bend_range_semitones":96.0}]"#
            ),
            vec!["CH 16 / NOTE 127 / P 1.00 / T 1.00 / B +1.00 (+/-96 ST)"]
        );
    }

    #[test]
    fn mpe_note_range_button_cycles_member_channel_2() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert_eq!(core.mpe_pitch_bend_range(2), 48.0);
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
                let note_range = harness
                    .find_button_by_action("mpe.note_range")
                    .expect("note range button must paint");
                let _ = harness.click_button(note_range);
                assert_eq!(core.mpe_pitch_bend_range(2), 24.0);
                assert_eq!(
                    harness.app().mpe_status.get(),
                    "MPE NOTE CH 2 RANGE +/-24 ST"
                );
                let _ = harness.click_button(note_range);
                assert_eq!(core.mpe_pitch_bend_range(2), 12.0);
                assert_eq!(
                    harness.app().mpe_status.get(),
                    "MPE NOTE CH 2 RANGE +/-12 ST"
                );
                let _ = harness.click_button(note_range);
                assert_eq!(core.mpe_pitch_bend_range(2), 48.0);
                assert_eq!(
                    harness.app().mpe_status.get(),
                    "MPE NOTE CH 2 RANGE +/-48 ST"
                );
                // Other member channels keep their own 48-semitone range.
                assert_eq!(core.mpe_pitch_bend_range(3), 48.0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn mpe_master_timbre_button_cycles_the_zone_offset() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert_eq!(core.mpe_master_timbre(), 0.0);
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
                let master_timbre = harness
                    .find_button_by_action("mpe.master_timbre")
                    .expect("master timbre button must paint");
                assert_eq!(harness.app().mpe_status.get(), "MPE READY");
                let _ = harness.click_button(master_timbre);
                assert_eq!(core.mpe_master_timbre(), 0.25);
                assert_eq!(harness.app().mpe_status.get(), "MPE MASTER TIMBRE 25%");
                let _ = harness.click_button(master_timbre);
                assert_eq!(core.mpe_master_timbre(), 0.5);
                assert_eq!(harness.app().mpe_status.get(), "MPE MASTER TIMBRE 50%");
                let _ = harness.click_button(master_timbre);
                assert_eq!(core.mpe_master_timbre(), 0.75);
                assert_eq!(harness.app().mpe_status.get(), "MPE MASTER TIMBRE 75%");
                let _ = harness.click_button(master_timbre);
                assert_eq!(core.mpe_master_timbre(), 1.0);
                assert_eq!(harness.app().mpe_status.get(), "MPE MASTER TIMBRE 100%");
                let _ = harness.click_button(master_timbre);
                assert_eq!(core.mpe_master_timbre(), 0.0);
                assert_eq!(harness.app().mpe_status.get(), "MPE MASTER TIMBRE 0%");
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
