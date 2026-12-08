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

/// Pitch-class names for the KEY root cycler (index = `tonal_root()`).
const KEY_ROOT_NAMES: [&str; 12] = [
    "C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B",
];

/// Scale names for the KEY scale cycler (index = `tonal_scale_type()`,
/// 0..=10: the range `set_tonal_scale` accepts).
const KEY_SCALE_NAMES: [&str; 11] = [
    "Major",
    "Minor",
    "Harmonic Min",
    "Melodic Min",
    "Dorian",
    "Phrygian",
    "Lydian",
    "Mixolydian",
    "Aeolian",
    "Locrian",
    "Pentatonic Maj",
];

/// Applies a project key change to both scale mirrors, exactly like
/// project loading does: the Core tonal copy (what piano ghosting, the
/// transport KEY readout and save persistence read) and the native
/// engine scale. If the engine rejects, the Core copy is rolled back.
fn apply_tonal_scale(
    core: &HirariCore,
    root: i32,
    scale_type: u32,
    status: &ame_ui::app::State<String>,
) -> bool {
    let previous_root = core.tonal_root();
    let previous_scale = core.tonal_scale_type();
    if !core.set_tonal_scale(root, scale_type) {
        return false;
    }
    let response = core.set_project_scale_diagnostic_json(root, scale_type as i32);
    let accepted: serde_json::Value = serde_json::from_str(&response).unwrap_or_default();
    if accepted["ok"].as_bool().unwrap_or(false) {
        status.set(format!(
            "KEY {} {}",
            KEY_ROOT_NAMES[root.rem_euclid(12) as usize],
            KEY_SCALE_NAMES[scale_type as usize]
        ));
        true
    } else {
        core.set_tonal_scale(previous_root, previous_scale);
        false
    }
}

/// Parses a `detect_region_tempo_json` response into `(bpm,
/// confidence)`. On refusal the core's error `code` is returned (or a
/// generic code for malformed/missing fields), so the caller can
/// surface it in the status line instead of failing silently.
fn parse_tempo_detection(response: &str) -> Result<(f64, f64), String> {
    let value: serde_json::Value = serde_json::from_str(response)
        .map_err(|_| "invalid_tempo_detection_response".to_owned())?;
    if value["ok"].as_bool() != Some(true) {
        return Err(value["code"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| "tempo_detect_failed".to_owned()));
    }
    let bpm = value["bpm"]
        .as_f64()
        .filter(|bpm| bpm.is_finite() && *bpm > 0.0)
        .ok_or_else(|| "invalid_tempo_detection_response".to_owned())?;
    let confidence = value["confidence"]
        .as_f64()
        .filter(|confidence| confidence.is_finite())
        .ok_or_else(|| "invalid_tempo_detection_response".to_owned())?;
    Ok((bpm, confidence.clamp(0.0, 1.0)))
}

impl HirariAmeApp {
    pub(crate) fn tempo_card_view(&self) -> View {
        // TEMPO card (global tempo editor parity): base tempo ±,
        // tap tempo, time-signature cycle (4/4 3/4 6/8 7/8), tempo-map
        // event cycler with add/remove and ramp/step mode.
        let tempo_current = self.tempo.clone();
        let tempo_core = self.core.clone();
        let tempo_down_status = self.status.clone();
        let tempo_down = ButtonView::new("BPM-")
            .action_id("tempo.decrement")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &tempo_core {
                    let current = tempo_current.get();
                    let report = tempo_down_status.clone();
                    engine_checked(
                        core.set_tempo((current - 1.0).clamp(20.0, 300.0)),
                        "Set tempo",
                        move |msg| report.set(msg),
                    );
                }
            });
        let tempo_current = self.tempo.clone();
        let tempo_core = self.core.clone();
        let tempo_up_status = self.status.clone();
        let tempo_up = ButtonView::new("BPM+")
            .action_id("tempo.increment")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &tempo_core {
                    let current = tempo_current.get();
                    let report = tempo_up_status.clone();
                    engine_checked(
                        core.set_tempo((current + 1.0).clamp(20.0, 300.0)),
                        "Set tempo",
                        move |msg| report.set(msg),
                    );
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
                        let report = tap_status.clone();
                        if engine_checked(core.set_tempo(bpm), "Tap tempo", move |_| {
                            report.set(format!("TAP TEMPO FAILED: {bpm:.2} BPM"));
                        }) {
                            tap_status.set(format!("TAP TEMPO: {bpm:.2} BPM"));
                        }
                    }
                } else {
                    tap_status.set("TAP TEMPO: TAP AGAIN".to_owned());
                }
            });
        // Tempo detection: analyze the selected audio clip (positive
        // region ids only; negative ids are MIDI ranges/placeholders)
        // and apply the result through the same `set_tempo` path as
        // TAP TEMPO above. Detection runs with `apply: false`, so the
        // decoded-audio analysis happens once and the returned bpm is
        // applied locally — a second `apply: true` call would re-decode
        // and re-analyze the region for the same answer.
        let detect_core = self.core.clone();
        let detect_selected_clip = self.selected_clip.clone();
        let detect_status = self.status.clone();
        let detect_tempo = self.tempo.clone();
        let tempo_detect = ButtonView::new("DETECT")
            .action_id("tempo.detect")
            .tooltip("Detect tempo from the selected clip and apply it")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &detect_core else {
                    detect_status.set("TEMPO DETECT FAILED: engine_unavailable".to_owned());
                    return;
                };
                let Some((track_id, clip_id)) = detect_selected_clip
                    .get()
                    .filter(|&(track_id, clip_id)| track_id > 0 && clip_id > 0)
                else {
                    detect_status.set("NO CLIP SELECTED FOR TEMPO DETECT".to_owned());
                    return;
                };
                let response = core.detect_region_tempo_json(track_id, clip_id as u32, false);
                match parse_tempo_detection(&response) {
                    Ok((bpm, confidence)) => {
                        if core.set_tempo(bpm as f32) {
                            detect_tempo.set(bpm as f32);
                            detect_status.set(format!(
                                "TEMPO DETECTED {bpm:.1} BPM ({:.0}%)",
                                confidence * 100.0
                            ));
                        } else {
                            detect_status.set("TEMPO DETECT FAILED: tempo_apply_failed".to_owned());
                        }
                    }
                    Err(code) => {
                        detect_status.set(format!("TEMPO DETECT FAILED: {code}"));
                    }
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
        let event_del_status = self.status.clone();
        let event_del_target = tempo_events.get(event_selected).map(|(beat, _, _)| *beat);
        let event_del_button = ButtonView::new("DEL EVT")
            .action_id("tempo.event_delete")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &event_del_core else { return };
                if let Some(beat) = event_del_target {
                    let report = event_del_status.clone();
                    engine_checked(
                        core.remove_tempo_event(beat),
                        "Tempo event delete",
                        move |msg| report.set(msg),
                    );
                }
            });
        // Project key: root/scale cyclers over the same tonal state the
        // transport KEY readout and piano-roll scale ghosting consume.
        let key_root = self
            .core
            .as_ref()
            .map_or(0, |core| core.tonal_root().rem_euclid(12));
        let key_scale = self
            .core
            .as_ref()
            .map_or(0, |core| core.tonal_scale_type().min(10));
        let key_root_core = self.core.clone();
        let key_root_status = self.status.clone();
        let key_root_button =
            ButtonView::new(format!("ROOT: {}", KEY_ROOT_NAMES[key_root as usize]))
                .action_id("tempo.key_root_cycle")
                .tooltip("Cycle the project key root")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &key_root_core else {
                        return;
                    };
                    let next_root = (core.tonal_root().rem_euclid(12) + 1) % 12;
                    let scale = core.tonal_scale_type().min(10);
                    apply_tonal_scale(core, next_root, scale, &key_root_status);
                });
        let key_scale_core = self.core.clone();
        let key_scale_status = self.status.clone();
        let key_scale_button =
            ButtonView::new(format!("SCALE: {}", KEY_SCALE_NAMES[key_scale as usize]))
                .action_id("tempo.key_scale_cycle")
                .tooltip("Cycle the project scale")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &key_scale_core else {
                        return;
                    };
                    let root = core.tonal_root().rem_euclid(12);
                    let next_scale = (core.tonal_scale_type().min(10) + 1) % 11;
                    apply_tonal_scale(core, root, next_scale, &key_scale_status);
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
                2,
                8,
                vec![
                    tempo_down.into(),
                    tempo_up.into(),
                    tempo_tap.into(),
                    tempo_detect.into(),
                ],
            ),
            View::HStack(vec![
                View::Caption(format!("TS {sig_num}/{sig_den}")),
                sig_num_down.into(),
                sig_num_up.into(),
                sig_den_button.into(),
                sig_del_button.into(),
            ]),
            View::HStack(vec![
                View::Caption(format!(
                    "KEY {} {}",
                    KEY_ROOT_NAMES[key_root as usize], KEY_SCALE_NAMES[key_scale as usize]
                )),
                key_root_button.into(),
                key_scale_button.into(),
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
    fn parse_tempo_detection_reads_success_and_refusals() {
        // Real success shape from detect_region_tempo_json(apply: false).
        let detected = parse_tempo_detection(
            "{\"ok\":true,\"operation\":\"detect_region_tempo\",\"track_id\":1,\
             \"region_id\":2,\"bpm\":126.0,\"confidence\":0.84,\"applied\":false}",
        );
        assert_eq!(detected, Ok((126.0, 0.84)));
        // Refusal surfaces the core error code.
        assert_eq!(
            parse_tempo_detection("{\"ok\":false,\"code\":\"tempo_not_detected\"}"),
            Err("tempo_not_detected".to_owned())
        );
        // Missing fields / malformed JSON are errors, never a panic.
        assert!(parse_tempo_detection("{\"ok\":true,\"bpm\":126.0}").is_err());
        assert!(parse_tempo_detection("{\"ok\":true,\"confidence\":0.84}").is_err());
        assert!(parse_tempo_detection("not json").is_err());
        assert!(parse_tempo_detection("{\"ok\":false}").is_err());
    }

    #[test]
    fn tempo_detect_without_clip_says_so_in_status() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let _core = app.core.clone().expect("headless core must exist");
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        app.selected_clip.set(None);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        let button = harness
            .find_button("DETECT")
            .expect("tempo detect button must paint");
        // Rendering/polling may reselect a clip; clear again so the
        // no-clip branch is the one exercised.
        harness.app().selected_clip.set(None);
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            harness.app().status.get(),
            "NO CLIP SELECTED FOR TEMPO DETECT"
        );
    }

    #[test]
    fn key_cyclers_update_project_scale() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        // Normalize to C major first (the starter project loads as A minor).
        assert!(core.set_tonal_scale(0, 0));
        let applied: serde_json::Value =
            serde_json::from_str(&core.set_project_scale_diagnostic_json(0, 0)).unwrap();
        assert_eq!(applied["ok"], true);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        let button = harness
            .find_button("ROOT: C")
            .expect("key root cycler must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(core.tonal_root(), 1, "root cycler must advance C to C#");
        assert!(harness.find_button("ROOT: C♯").is_some());
        // C# major contains C# (61) but not D natural (62, relative 1).
        assert!(core.is_note_in_tonal_scale(61));
        assert!(!core.is_note_in_tonal_scale(62));

        let button = harness
            .find_button("SCALE: Major")
            .expect("key scale cycler must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            core.tonal_scale_type(),
            1,
            "scale cycler must advance to Minor"
        );
        assert!(harness.find_button("SCALE: Minor").is_some());
        assert!(harness.app().status.get().contains("KEY C♯ Minor"));
        // Engine mirror accepts the same values (persistence reads the
        // Core copy, loading applies both).
        let applied: serde_json::Value =
            serde_json::from_str(&core.set_project_scale_diagnostic_json(1, 1)).unwrap();
        assert_eq!(applied["ok"], true);
    }

    #[test]
    fn tap_tempo_two_taps_reports_tapped_bpm() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let _core = app.core.clone().expect("headless core must exist");
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let tap = harness
            .find_button("TAP TEMPO")
            .expect("tap tempo button must paint");
        assert!(harness.click_button(tap).unwrap());
        assert_eq!(harness.app().status.get(), "TAP TEMPO: TAP AGAIN");
        // Tap-tempo rejects intervals outside 0.2..=3.0s, so space the
        // second tap like a human beat (~0.3s => ~200 BPM).
        std::thread::sleep(std::time::Duration::from_millis(300));
        let tap = harness
            .find_button("TAP TEMPO")
            .expect("tap tempo button must repaint");
        assert!(harness.click_button(tap).unwrap());
        let status = harness.app().status.get();
        assert!(
            status.starts_with("TAP TEMPO: ") && status.ends_with(" BPM"),
            "two taps must report the tapped tempo: {status}"
        );
        assert!(!status.contains("FAILED"), "tap must succeed: {status}");
    }

    #[test]
    fn previews_tempo_card_key_cyclers() {
        let Ok(output) = std::env::var("HIRARI_KEY_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.set_tonal_scale(9, 1));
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
        assert!(harness.find_button("ROOT: A").is_some());
        assert!(harness.find_button("SCALE: Minor").is_some());
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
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
