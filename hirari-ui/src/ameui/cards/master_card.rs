//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Extracts `loudness_range_lu` from a `master_loudness_range_json`
/// diagnostic payload. Returns `None` for an unavailable engine, a
/// missing/null range (the live meter core publishes none today), or a
/// non-finite/out-of-physical-range value — never an invented number.
pub(crate) fn loudness_range_from_json(json: &str) -> Option<f32> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok") != Some(&serde_json::Value::Bool(true)) {
        return None;
    }
    let range = value.get("loudness_range_lu")?.as_f64()? as f32;
    if range.is_finite() && (0.0..=70.0).contains(&range) {
        Some(range)
    } else {
        None
    }
}

/// Caption for the loudness-range readout, or `None` when no range is
/// available (the card then shows no LRA caption at all, exactly as
/// before this readout existed).
pub(crate) fn loudness_range_label(range: Option<f32>) -> Option<String> {
    let range = range?;
    if !range.is_finite() || !(0.0..=70.0).contains(&range) {
        return None;
    }
    Some(format!("LRA {range:.1} LU"))
}

/// The core delivery-preset table, re-exported here so the card's
/// buttons, target caption and apply handler all read the same
/// constants compliance is judged against (never copies in the UI).
pub(crate) type LoudnessPreset = hirari_core_bridge::loudness::LoudnessPreset;

/// Extracts `integrated_lufs` from the same `master_loudness_range_json`
/// diagnostic the LRA readout uses. `None` for an unavailable engine
/// or a non-finite/out-of-physical-range value. The gated silence
/// floor (−70) parses here; callers gate it out (see
/// [`loudness_target_label`] and the preset handler).
pub(crate) fn integrated_lufs_from_json(json: &str) -> Option<f32> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok") != Some(&serde_json::Value::Bool(true)) {
        return None;
    }
    let integrated = value.get("integrated_lufs")?.as_f64()? as f32;
    if integrated.is_finite() && (-70.0..=24.0).contains(&integrated) {
        Some(integrated)
    } else {
        None
    }
}

/// Extracts `short_term_lufs` from the same diagnostic payload. The
/// live poll drops the short-term value (`LoudnessData.short_term` is
/// never published into UI state), so the card reads it at paint time
/// from this JSON exactly like the loudness range.
pub(crate) fn short_term_lufs_from_json(json: &str) -> Option<f32> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok") != Some(&serde_json::Value::Bool(true)) {
        return None;
    }
    let short_term = value.get("short_term_lufs")?.as_f64()? as f32;
    if short_term.is_finite() && (-70.0..=24.0).contains(&short_term) {
        Some(short_term)
    } else {
        None
    }
}

/// True-peak ceiling in dB for a click-time measurement: the louder
/// linear channel converted to dB, or `None` at silence so the preset
/// gain math applies no ceiling cap to an unmeasured peak.
fn measured_true_peak_db(peak_l: f32, peak_r: f32) -> Option<f32> {
    let peak = peak_l.abs().max(peak_r.abs());
    if !peak.is_finite() || peak <= 1.0e-8 {
        None
    } else {
        Some(20.0 * peak.log10())
    }
}

// The loudness preset chosen through the preset row. The card has no
// app-owned state slot for it (the track-presets name draft's
// precedent), so it lives in a thread-local side table and survives
// view rebuilds; a successful apply is the only writer.
thread_local! {
    static LOUDNESS_PRESET_SELECTED: std::cell::RefCell<Option<&'static str>> =
        std::cell::RefCell::new(None);
}

fn selected_loudness_preset() -> Option<LoudnessPreset> {
    let id = LOUDNESS_PRESET_SELECTED.with(|selected| *selected.borrow())?;
    LoudnessPreset::ALL
        .iter()
        .copied()
        .find(|preset| preset.id() == id)
}

fn set_selected_loudness_preset(preset: LoudnessPreset) {
    LOUDNESS_PRESET_SELECTED.with(|selected| *selected.borrow_mut() = Some(preset.id()));
}

#[cfg(test)]
fn clear_loudness_preset_selection() {
    LOUDNESS_PRESET_SELECTED.with(|selected| *selected.borrow_mut() = None);
}

/// Fixed-slot button label for one preset: name, target and ceiling
/// straight from the core table (`Streaming -14▸-1.0`).
fn loudness_preset_button_label(preset: LoudnessPreset) -> String {
    let (target, ceiling) = preset.limits();
    format!("{} {:.0}▸{:.1}", preset.label(), target, ceiling)
}

/// Target-vs-measured caption for the row under the preset buttons.
/// `integrated`/`short_term` are the already-gated measured values
/// (`None` at programme silence); with no preset chosen yet the row
/// still publishes the measured short-term level, never a target the
/// user has not picked.
pub(crate) fn loudness_target_label(
    selected: Option<LoudnessPreset>,
    integrated: Option<f32>,
    short_term: Option<f32>,
) -> String {
    let short_term_label = short_term
        .map(|value| format!("{value:.1} LUFS"))
        .unwrap_or_else(|| "— LUFS".to_owned());
    match selected {
        None => format!("Target — pick a loudness preset · ST {short_term_label}"),
        Some(preset) => {
            let (target, ceiling) = preset.limits();
            let delta_label = integrated
                .map(|value| format!("{:+.1}", value - target))
                .unwrap_or_else(|| "—".to_owned());
            format!(
                "Target {} {:.1} LUFS ▸ {:.1} dBTP · Δ {} LU · ST {}",
                preset.label(),
                target,
                ceiling,
                delta_label,
                short_term_label
            )
        }
    }
}

/// Preset commit, factored out of the button closures (the
/// track-presets SAVE precedent): scales the master gain to the
/// preset target through the same `HirariCore::set_master_gain` the
/// gain slider uses, so the change lands as the single transactional
/// "Master Gain" undo entry that path already records. Refuses —
/// without touching the gain or the selected preset — when no
/// programme loudness has been measured yet.
fn apply_loudness_preset(
    core: &HirariCore,
    preset: LoudnessPreset,
    integrated_lufs: Option<f32>,
    true_peak_db: Option<f32>,
    gain_state: &State<f32>,
    status: &State<String>,
    feedback: &State<Option<String>>,
) -> bool {
    let (target, ceiling) = preset.limits();
    let refuse = |message: String| {
        status.set("LOUDNESS PRESET FAILED".to_owned());
        feedback.set(Some(format!(
            "Apply loudness preset {} failed: {}",
            preset.label(),
            message
        )));
        false
    };
    let Some(integrated) = integrated_lufs else {
        return refuse("no measured loudness yet — play audio first".to_owned());
    };
    let Some(new_gain) = preset.target_master_gain(core.master_gain(), integrated, true_peak_db)
    else {
        return refuse("no measured loudness yet — play audio first".to_owned());
    };
    if !core.set_master_gain(new_gain) {
        return refuse("the engine refused the new master gain".to_owned());
    }
    gain_state.set(new_gain);
    set_selected_loudness_preset(preset);
    status.set(format!(
        "LOUDNESS PRESET APPLIED · {} {:.1} LUFS ▸ {:.1} dBTP",
        preset.label(),
        target,
        ceiling
    ));
    feedback.set(None);
    true
}

impl HirariAmeApp {
    pub(crate) fn master_card_view(&self) -> View {
        let peak = self.master_peak.get();
        let peak_l = self.true_peak_l.get().abs().clamp(0.0, 1.0);
        let peak_r = self.true_peak_r.get().abs().clamp(0.0, 1.0);
        let integrated_lufs = self.integrated_lufs.get();
        let integrated_label = if peak <= 1.0e-8 || integrated_lufs <= -119.0 {
            "— LUFS".to_owned()
        } else {
            format!("{integrated_lufs:.1} LUFS")
        };
        // Loudness range (and short-term) re-read at paint time through
        // the diagnostic getter, like the strip sends/EQs: the poll
        // thread does not run in headless capture, and no polled State
        // carries a range or a short-term level. An unavailable engine
        // (or no published range) leaves the caption row unchanged.
        let loudness_json = self
            .core
            .as_ref()
            .map(|core| core.master_loudness_range_json());
        let lra_label = loudness_json
            .as_deref()
            .and_then(|json| loudness_range_label(loudness_range_from_json(json)));
        // Measured values for the target caption, gated the same way
        // the integrated readout is: programme silence publishes no
        // delta/short-term number rather than the -70 gate floor.
        let measured_integrated =
            if peak > 1.0e-8 && integrated_lufs.is_finite() && integrated_lufs > -69.9 {
                Some(integrated_lufs)
            } else {
                None
            };
        let measured_short_term = loudness_json
            .as_deref()
            .and_then(short_term_lufs_from_json)
            .filter(|value| *value > -69.9 && peak > 1.0e-8);
        let true_peak_label = |linear: f32| {
            if !linear.is_finite() || linear <= 1.0e-8 {
                "−∞".to_owned()
            } else {
                format!("{:.1}", 20.0 * linear.log10())
            }
        };
        // The master meter is canvas-drawn: ProgressBar rendered solid bars
        // with no scale references, so loud passages read as a flat purple
        // rectangle instead of a level.
        let _ = &peak_l;
        let _ = &peak_r;
        let gain_core = self.core.clone();
        let gain_state = self.master_gain.clone();
        let gain = SliderView::new(self.master_gain.get(), 0.0, 2.0)
            .action_id("mixer.master_gain")
            .on_change(move |value| {
                if let Some(core) = &gain_core {
                    if core.set_master_gain(value.clamp(0.0, 2.0)) {
                        gain_state.set(value.clamp(0.0, 2.0));
                    }
                }
            });
        // Loudness preset row: one fixed button per core-table preset,
        // always painted (all four slots, same labels) plus the fixed
        // target caption under it, so selecting a preset or gaining a
        // measured programme changes slot contents only — never the
        // node census or the card height. A click re-reads the
        // diagnostic loudness JSON and the live true-peak states, then
        // commits through the same master-gain path as the slider.
        let mut preset_buttons: Vec<View> = Vec::new();
        for preset in LoudnessPreset::ALL {
            let (target, ceiling) = preset.limits();
            let apply_core = self.core.clone();
            let apply_gain = self.master_gain.clone();
            let apply_status = self.status.clone();
            let apply_feedback = self.transport_feedback.clone();
            let apply_integrated = self.integrated_lufs.clone();
            let apply_peak_l = self.true_peak_l.clone();
            let apply_peak_r = self.true_peak_r.clone();
            let preset_button = ButtonView::new(loudness_preset_button_label(preset))
                .action_id(format!("loudness_preset.{}", preset.id()))
                .tooltip(format!(
                    "Apply master gain for {}: {:.1} LUFS target, {:.1} dBTP ceiling",
                    preset.label(),
                    target,
                    ceiling
                ))
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &apply_core else { return };
                    let integrated = integrated_lufs_from_json(&core.master_loudness_range_json())
                        .filter(|value| *value > -69.9)
                        .or_else(|| {
                            let polled = apply_integrated.get();
                            (polled.is_finite() && polled > -69.9).then_some(polled)
                        });
                    let true_peak_db =
                        measured_true_peak_db(apply_peak_l.get(), apply_peak_r.get());
                    apply_loudness_preset(
                        core,
                        preset,
                        integrated,
                        true_peak_db,
                        &apply_gain,
                        &apply_status,
                        &apply_feedback,
                    );
                });
            preset_buttons.push(preset_button.into());
        }
        let preset_row = View::HStack(preset_buttons).frame(None, Some(28));
        let target_row = View::HStack(vec![View::Caption(loudness_target_label(
            selected_loudness_preset(),
            measured_integrated,
            measured_short_term,
        ))])
        .frame(None, Some(20));

        let master_body = if self.narrow_layout.get() {
            View::HStack(vec![
                icon("meter"),
                View::Text("MASTER".to_owned()),
                View::canvas("master_meter").frame(Some(300), Some(40)),
                View::Caption(format!("G {:.2}", self.master_gain.get())),
                gain.into(),
                View::Caption(format!("{} dBTP", true_peak_label(peak_l.max(peak_r)))),
            ])
        } else {
            let mut readouts = vec![View::Caption(format!("I {integrated_label}"))];
            if let Some(label) = lra_label {
                readouts.push(View::Caption(label));
            }
            readouts.push(View::Caption(format!(
                "TP {}/{} dBTP",
                true_peak_label(peak_l),
                true_peak_label(peak_r)
            )));
            let mut row = vec![
                icon("meter"),
                View::Text("MASTER".to_owned()),
                View::canvas("master_meter").frame(Some(300), Some(40)),
                View::Caption(format!("GAIN {:.2}", self.master_gain.get())),
                gain.into(),
            ];
            row.extend(readouts);
            View::HStack(row)
        };

        View::Card(vec![View::VStack(vec![
            master_body,
            preset_row,
            target_row,
        ])])
    }
}

#[cfg(test)]
mod loudness_range_label_tests {
    use super::*;

    #[test]
    fn loudness_range_label_formats_only_real_ranges() {
        assert_eq!(
            loudness_range_label(Some(8.26)).as_deref(),
            Some("LRA 8.3 LU")
        );
        assert_eq!(
            loudness_range_label(Some(0.0)).as_deref(),
            Some("LRA 0.0 LU")
        );
        assert_eq!(loudness_range_label(None), None);
        assert_eq!(loudness_range_label(Some(f32::NAN)), None);
        assert_eq!(loudness_range_label(Some(f32::INFINITY)), None);
        assert_eq!(loudness_range_label(Some(-1.0)), None);
        assert_eq!(loudness_range_label(Some(70.1)), None);
    }

    #[test]
    fn loudness_range_from_json_rejects_unavailable_and_null_ranges() {
        assert_eq!(
            loudness_range_from_json(
                r#"{"ok":true,"integrated_lufs":-14.0,"loudness_range_lu":12.34}"#
            ),
            Some(12.34)
        );
        // Present-but-null (live meter publishes no range today).
        assert_eq!(
            loudness_range_from_json(
                r#"{"ok":true,"integrated_lufs":-70.0,"loudness_range_lu":null}"#
            ),
            None
        );
        // Unavailable engine and malformed payloads.
        assert_eq!(
            loudness_range_from_json(r#"{"ok":false,"code":"engine_unavailable"}"#),
            None
        );
        assert_eq!(loudness_range_from_json("not json"), None);
        assert_eq!(loudness_range_from_json(r#"{"ok":true}"#), None);
        assert_eq!(
            loudness_range_from_json(r#"{"ok":true,"loudness_range_lu":-3.0}"#),
            None
        );
    }

    #[test]
    fn loudness_json_reads_integrated_and_short_term_only_when_ok() {
        let payload = r#"{"ok":true,"integrated_lufs":-20.0,"short_term_lufs":-19.5,"loudness_range_lu":8.0}"#;
        assert_eq!(integrated_lufs_from_json(payload), Some(-20.0));
        assert_eq!(short_term_lufs_from_json(payload), Some(-19.5));
        // The gated silence floor parses (callers gate it out).
        assert_eq!(
            integrated_lufs_from_json(r#"{"ok":true,"integrated_lufs":-70.0}"#),
            Some(-70.0)
        );
        for helper in [
            integrated_lufs_from_json as fn(&str) -> Option<f32>,
            short_term_lufs_from_json,
        ] {
            assert_eq!(helper(r#"{"ok":false,"code":"engine_unavailable"}"#), None);
            assert_eq!(helper("not json"), None);
            assert_eq!(helper(r#"{"ok":true}"#), None);
        }
        assert_eq!(
            short_term_lufs_from_json(r#"{"ok":true,"short_term_lufs":null}"#),
            None
        );
        assert_eq!(
            integrated_lufs_from_json(r#"{"ok":true,"integrated_lufs":30.0}"#),
            None
        );
    }

    #[test]
    fn target_label_shows_target_against_measured_only() {
        let label =
            loudness_target_label(Some(LoudnessPreset::Streaming), Some(-20.0), Some(-19.5));
        assert!(
            label.contains("Target Streaming -14.0 LUFS ▸ -1.0 dBTP"),
            "{label}"
        );
        // Delta follows the core report convention (integrated - target).
        assert!(label.contains("Δ -6.0 LU"), "{label}");
        assert!(label.contains("ST -19.5 LUFS"), "{label}");

        // No programme measured yet: dashes, never the -70 floor or
        // an invented delta.
        let label = loudness_target_label(Some(LoudnessPreset::EbuR128), None, None);
        assert!(
            label.contains("Target EBU R128 -23.0 LUFS ▸ -1.0 dBTP"),
            "{label}"
        );
        assert!(label.contains("Δ — LU"), "{label}");
        assert!(label.contains("ST — LUFS"), "{label}");

        // No preset picked: the measured short-term still publishes.
        let label = loudness_target_label(None, None, Some(-19.5));
        assert!(label.contains("pick a loudness preset"), "{label}");
        assert!(label.contains("ST -19.5 LUFS"), "{label}");
        assert!(!label.contains("dBTP"), "{label}");
    }

    #[test]
    fn preset_button_labels_come_from_the_core_table() {
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::Streaming),
            "Streaming -14▸-1.0"
        );
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::EbuR128),
            "EBU R128 -23▸-1.0"
        );
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::AtscA85),
            "ATSC A/85 -24▸-2.0"
        );
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::JapaneseBroadcast),
            "Japanese Broadcast -24▸-1.0"
        );
        assert_eq!(measured_true_peak_db(0.0, 0.0), None);
        let peak_db = measured_true_peak_db(0.5, 0.25).expect("audible peak converts");
        assert!((peak_db - (-6.020_6)).abs() < 1e-3, "got {peak_db}");
    }

    #[test]
    fn loudness_preset_apply_moves_master_gain_through_the_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));

                // Ceiling-bound: Streaming from -20 LUFS peaking at
                // -2 dBTP applies only +1 dB (to the -1 dBTP ceiling).
                let applied = apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    Some(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                );
                assert!(applied, "preset apply must succeed");
                assert!(
                    (core.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "engine gain must move: {}",
                    core.master_gain()
                );
                assert!((app.master_gain.get() - core.master_gain()).abs() < 1e-9);
                assert_eq!(selected_loudness_preset(), Some(LoudnessPreset::Streaming));
                assert!(
                    app.status.get().contains("Streaming"),
                    "{}",
                    app.status.get()
                );
                assert_eq!(app.transport_feedback.get(), None);

                // Turn-down path through the same handler.
                assert!(core.set_master_gain(1.0));
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::EbuR128,
                    Some(-14.0),
                    Some(-5.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core.master_gain() - 0.354_813_4).abs() < 1e-4,
                    "engine gain must move down: {}",
                    core.master_gain()
                );
                assert_eq!(selected_loudness_preset(), Some(LoudnessPreset::EbuR128));

                // No measured loudness: refuses, gain and the previous
                // selection stay untouched, refusal names the reason.
                let before = core.master_gain();
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    None,
                    None,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), before);
                assert_eq!(selected_loudness_preset(), Some(LoudnessPreset::EbuR128));
                assert_eq!(app.status.get(), "LOUDNESS PRESET FAILED");
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("no measured loudness")),
                    "{:?}",
                    app.transport_feedback.get()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn master_card_paints_preset_row_and_rejects_unmeasured_click() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));
                app.workspace_screen.set("MASTER".to_owned());
                app.show_genesis.set(false);
                app.show_spectrum.set(false);
                app.show_control_room.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 900,
                    },
                )
                .unwrap();
                for preset in LoudnessPreset::ALL {
                    let action = format!("loudness_preset.{}", preset.id());
                    assert!(
                        harness.find_button_by_action(&action).is_some(),
                        "{action} must paint on the MASTER screen at 1600x900"
                    );
                }
                // Headless silence measures no loudness, so the real
                // click path refuses and leaves the gain at unity.
                let button = harness
                    .find_button_by_action("loudness_preset.streaming")
                    .expect("Streaming preset button must paint");
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "LOUDNESS PRESET FAILED");
                assert!(
                    harness
                        .app()
                        .transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("no measured loudness")),
                    "{:?}",
                    harness.app().transport_feedback.get()
                );
                assert_eq!(core.master_gain(), 1.0);
                assert_eq!(selected_loudness_preset(), None);
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
