//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Snaps `playhead` down to the start of its bar under the signature
/// event map (defaulting to 4/4 before the first event), so meter
/// edits land on barlines rather than mid-bar.
fn bar_snapped_beat(events: &[(f64, u8, u8)], playhead: f64) -> f64 {
    let playhead = playhead.max(0.0);
    let mut segment_start = 0.0f64;
    let mut bar_len = 4.0f64;
    for &(beat, numerator, denominator) in events {
        if beat > playhead + 1e-6 {
            break;
        }
        segment_start = beat;
        bar_len = f64::from(numerator) * 4.0 / f64::from(denominator.max(1));
    }
    if !(bar_len > 0.0) || !bar_len.is_finite() {
        return segment_start;
    }
    segment_start + ((playhead - segment_start) / bar_len).floor() * bar_len
}

impl HirariAmeApp {
    pub(crate) fn tempo_card_view(&self) -> View {
        // TEMPO card (global tempo editor parity): base tempo ±,
        // tap tempo, time-signature cycle (4/4 3/4 6/8 7/8), tempo-map
        // event cycler with add/remove and ramp/step mode.
        let tempo_current = self.tempo.clone();
        let tempo_core = self.core.clone();
        let tempo_down = ButtonView::new("BPM-")
            .action_id("tempo.decrement")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &tempo_core {
                    let current = tempo_current.get();
                    let _ = core.set_tempo((current - 1.0).clamp(20.0, 300.0));
                }
            });
        let tempo_current = self.tempo.clone();
        let tempo_core = self.core.clone();
        let tempo_up = ButtonView::new("BPM+")
            .action_id("tempo.increment")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &tempo_core {
                    let current = tempo_current.get();
                    let _ = core.set_tempo((current + 1.0).clamp(20.0, 300.0));
                }
            });
        let tap_core = self.core.clone();
        let tap_taps = self.tempo_taps.clone();
        let tap_status = self.status.clone();
        let tempo_tap = ButtonView::new("TAP TEMPO")
            .action_id("tempo.tap")
            .secondary()
            .on_press(move |_| {
                let now = std::time::Instant::now();
                let mut taps = tap_taps.borrow_mut();
                if taps.back().is_some_and(|previous| {
                    let elapsed = now.duration_since(*previous).as_secs_f64();
                    !(0.2..=3.0).contains(&elapsed)
                }) {
                    taps.clear();
                }
                taps.push_back(now);
                while taps.len() > 5 {
                    taps.pop_front();
                }
                if taps.len() >= 2 {
                    let intervals: Vec<f64> = taps
                        .make_contiguous()
                        .windows(2)
                        .map(|pair| pair[1].duration_since(pair[0]).as_secs_f64())
                        .collect();
                    let average = intervals.iter().sum::<f64>() / intervals.len() as f64;
                    let bpm = (60.0 / average).clamp(20.0, 300.0) as f32;
                    if let Some(core) = &tap_core {
                        let _ = core.set_tempo(bpm);
                        tap_status.set(format!("TAP TEMPO: {bpm:.2} BPM"));
                    }
                } else {
                    tap_status.set("TAP TEMPO: TAP AGAIN".to_owned());
                }
            });
        // Time-signature controls: the displayed meter is derived
        // from the engine's event map at the playhead (never a local
        // guess), NUM/DEN steppers write at the bar-snapped playhead,
        // and DEL removes the event at that bar.
        let signature_events = self
            .core
            .as_ref()
            .map(|core| valid_time_signatures(&core.get_time_signature_events()))
            .unwrap_or_default();
        let signature_playhead_beat = self.playhead_beats.get();
        let (sig_num, sig_den) =
            time_signature_at(&signature_events, signature_playhead_beat as f32);
        let make_signature_button =
            |label: &'static str, action: &'static str, is_den: bool| -> ame_ui::view::ButtonView {
                let core = self.core.clone();
                let events = signature_events.clone();
                let playhead = self.playhead_beats.clone();
                let status = self.status.clone();
                ButtonView::new(label)
                    .action_id(action)
                    .secondary()
                    .on_press(move |_| {
                        let Some(core) = &core else { return };
                        let at = playhead.get();
                        let (num, den) = time_signature_at(&events, at as f32);
                        let (next_num, next_den) = if is_den {
                            const DENOMS: [u8; 6] = [1, 2, 4, 8, 16, 32];
                            let pos = DENOMS.iter().position(|d| *d == den).unwrap_or(3);
                            (num, DENOMS[(pos + 1) % DENOMS.len()])
                        } else if label == "NUM-" {
                            (num.saturating_sub(1).max(1), den)
                        } else {
                            (num.saturating_add(1).min(32), den)
                        };
                        if next_num == num && next_den == den {
                            return;
                        }
                        let beat = bar_snapped_beat(&events, at);
                        if core.set_time_signature_event(beat, next_num, next_den) {
                            status.set(format!("TS {next_num}/{next_den} @ BAR {beat:.1}"));
                        }
                    })
            };
        let sig_num_down = make_signature_button("NUM-", "tempo.signature_num_down", false);
        let sig_num_up = make_signature_button("NUM+", "tempo.signature_num_up", false);
        let sig_den_button = make_signature_button("DEN", "tempo.signature_den_cycle", true);
        let sig_del_core = self.core.clone();
        let sig_del_events = signature_events.clone();
        let sig_del_playhead = self.playhead_beats.clone();
        let sig_del_status = self.status.clone();
        let sig_del_button = ButtonView::new("DEL TS")
            .action_id("tempo.signature_delete")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &sig_del_core else { return };
                let beat = bar_snapped_beat(&sig_del_events, sig_del_playhead.get());
                if core.remove_time_signature_event(beat) {
                    sig_del_status.set(format!("TS EVENT REMOVED @ {beat:.1}"));
                } else {
                    sig_del_status.set(format!("NO TS EVENT AT BAR {beat:.1}"));
                }
            });
        let tempo_events: Vec<(f64, f64, bool)> = self
            .core
            .as_ref()
            .map(|core| {
                core.get_tempo_events()
                    .chunks_exact(3)
                    .map(|chunk| (chunk[0], chunk[1], chunk[2] != 0.0))
                    .collect()
            })
            .unwrap_or_default();
        let event_total = tempo_events.len();
        let event_selected = self.tempo_event_selected.get() as usize;
        let event_summary = tempo_events
            .get(event_selected)
            .map(|(beat, bpm, ramp)| {
                format!(
                    "EVT {}/{} @ {:.2}B {:.1}{}",
                    event_selected + 1,
                    event_total,
                    beat,
                    bpm,
                    if *ramp { " RAMP" } else { " STEP" }
                )
            })
            .unwrap_or_else(|| "NO EVENTS".to_owned());
        let event_selected_state = self.tempo_event_selected.clone();
        let event_prev = ButtonView::new("EV-")
            .action_id("tempo.event_prev")
            .secondary()
            .on_press(move |_| {
                let selected = event_selected_state.get();
                if selected > 0 {
                    event_selected_state.set(selected - 1);
                }
            });
        let event_vector = tempo_events.clone();
        let event_selected_state = self.tempo_event_selected.clone();
        let event_next = ButtonView::new("EV+")
            .action_id("tempo.event_next")
            .secondary()
            .on_press(move |_| {
                let selected = event_selected_state.get();
                if (selected as usize) + 1 < event_vector.len() {
                    event_selected_state.set(selected + 1);
                }
            });
        let event_ramp_state = self.tempo_event_ramp.clone();
        let event_ramp = ButtonView::new(if self.tempo_event_ramp.get() {
            "RAMP ON"
        } else {
            "STEP ON"
        })
        .action_id("tempo.ramp_toggle")
        .secondary()
        .on_press(move |_| {
            event_ramp_state.set(!event_ramp_state.get());
        });
        let event_core = self.core.clone();
        let event_add_playhead = self.playhead_beats.clone();
        let event_add_tempo = self.tempo.clone();
        let event_add_ramp = self.tempo_event_ramp.clone();
        let event_add_selected = self.tempo_event_selected.clone();
        let event_add_count = event_total as u32;
        let event_add = ButtonView::new("ADD EVT")
            .action_id("tempo.event_add")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &event_core else { return };
                let beat = event_add_playhead.get().max(0.0);
                let bpm = f64::from(event_add_tempo.get());
                let ramp = event_add_ramp.get();
                if core.set_tempo_event(beat, bpm, ramp) {
                    event_add_selected.set(event_add_count);
                }
            });
        let event_del_core = self.core.clone();
        let event_del_target = tempo_events.get(event_selected).map(|(beat, _, _)| *beat);
        let event_del_button = ButtonView::new("DEL EVT")
            .action_id("tempo.event_delete")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &event_del_core else { return };
                if let Some(beat) = event_del_target {
                    let _ = core.remove_tempo_event(beat);
                }
            });
        let tempo_card = View::Card(vec![View::VStack(vec![
            View::HStack(vec![
                icon("meter"),
                View::Text("TEMPO".to_owned()),
                View::Spacer,
                View::Caption(format!("{:.1} BPM", self.tempo.get())),
            ]),
            // The tempo map itself: nodes, ramp/step segments and the
            // playhead, directly editable like the transport's other
            // curves.
            View::canvas("tempo_graph").frame(None, Some(132)),
            View::grid(
                3,
                8,
                vec![tempo_down.into(), tempo_up.into(), tempo_tap.into()],
            ),
            View::HStack(vec![
                View::Caption(format!("TS {sig_num}/{sig_den}")),
                sig_num_down.into(),
                sig_num_up.into(),
                sig_den_button.into(),
                sig_del_button.into(),
            ]),
            View::grid(
                3,
                8,
                vec![event_prev.into(), event_next.into(), View::Spacer],
            ),
            View::Caption(event_summary),
            View::grid(
                3,
                8,
                vec![event_ramp.into(), event_add.into(), event_del_button.into()],
            ),
        ])]);

        tempo_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_snapped_beat_follows_signature_segments() {
        let events = [(0.0, 4, 4), (8.0, 3, 4), (16.0, 6, 8)];
        assert_eq!(bar_snapped_beat(&events, 0.0), 0.0);
        assert_eq!(bar_snapped_beat(&events, 5.0), 4.0);
        assert_eq!(bar_snapped_beat(&events, 10.5), 8.0);
        assert_eq!(bar_snapped_beat(&events, 12.0), 11.0);
        assert_eq!(bar_snapped_beat(&events, 20.0), 19.0);
        // Before the first event the implicit 4/4 segment applies.
        assert_eq!(bar_snapped_beat(&[(8.0, 3, 4)], 5.0), 4.0);
        assert_eq!(bar_snapped_beat(&[], 5.0), 4.0);
    }

    #[test]
    fn previews_tempo_card_with_project_signature() {
        let Ok(output) = std::env::var("HIRARI_TEMPO_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_time_signature_event(0.0, 3, 4));
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("NUM+").is_some(),
            "signature steppers must paint"
        );
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn previews_ruler_with_project_signature() {
        let Ok(output) = std::env::var("HIRARI_RULER_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_time_signature_event(0.0, 3, 4));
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
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }
}
