//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Extracts `loudness_range_lu` from a `master_loudness_range_json`
/// diagnostic payload. Returns `None` for an unavailable engine, a
/// missing/null range (the live meter publishes null until enough
/// gated history accumulates, or on programme silence), or a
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

/// True-peak reading for a preset click, keeping the cases the
/// ceiling math must distinguish instead of collapsing them:
///
/// * `Silence` — the cumulative peak is present but at/below the
///   silence threshold (the engine publishes −100 dBTP before any
///   programme): no programme peaked, so the preset math applies no
///   ceiling cap (the core gate already refuses silence on
///   integrated loudness);
/// * `Db` — the cumulative true peak in dBTP (analysis `stats[3]`,
///   the maximum sample peak since the last meter reset; it never
///   decays, unlike the polled per-block peak);
/// * `Invalid` — the cumulative field is present but non-finite,
///   out of physical range, or non-numeric. This must refuse the
///   apply: folding it into `Silence`/`None` would silently drop
///   the ceiling and gain into an unmeasured peak (the core refuses
///   `Some(non-finite)` for the same reason);
/// * `Missing` — no cumulative field at all: an old payload without
///   `cumulative_true_peak_dbtp`, a null field, or a non-ok payload.
///   Declared fallback choice: refuse with feedback. Without the
///   cumulative peak there is no ceiling guarantee, and the decayed
///   polled peak must not substitute for it — after a pause it has
///   decayed (×0.999/block) far below the programme peak, so a
///   ceiling computed from it overshoots.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MeasuredTruePeak {
    Silence,
    Db(f32),
    Invalid,
    Missing,
}

/// Extracts the cumulative true peak (`cumulative_true_peak_dbtp`,
/// analysis `stats[3]`) from a `master_loudness_range_json`
/// payload. The value is already in dBTP and already covers both
/// channels (the analysis engine keeps the maximum over left and
/// right since the last meter reset — the same cumulative epoch
/// as the integrated loudness it is applied alongside, so the core
/// epoch correction's single gain ratio applies to it exactly as
/// it does to integrated). The −100..=60 range is a garbage guard:
/// −100 is the engine's no-programme floor and +60 dBTP (linear
/// 1000) is far beyond any master-bus programme.
pub(crate) fn cumulative_true_peak_from_json(json: &str) -> MeasuredTruePeak {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return MeasuredTruePeak::Missing;
    };
    if value.get("ok") != Some(&serde_json::Value::Bool(true)) {
        return MeasuredTruePeak::Missing;
    }
    let Some(raw) = value.get("cumulative_true_peak_dbtp") else {
        return MeasuredTruePeak::Missing;
    };
    if raw.is_null() {
        return MeasuredTruePeak::Missing;
    }
    let Some(peak_db) = raw.as_f64() else {
        return MeasuredTruePeak::Invalid;
    };
    let peak_db = peak_db as f32;
    if !peak_db.is_finite() || !(-100.0..=60.0).contains(&peak_db) {
        return MeasuredTruePeak::Invalid;
    }
    if peak_db <= -90.0 {
        MeasuredTruePeak::Silence
    } else {
        MeasuredTruePeak::Db(peak_db)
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

// No apply fingerprint side-table: the earlier design remembered
// the readings of the last successful apply and used it to choose
// between epoch correction and face value. That permanently
// disabled stamp correction after the first apply whenever the
// readings changed (the mismatch branch took `current_gain` as the
// epoch), reintroducing double-counting on later gain moves. The
// generation-keyed epoch stamp in `master_edit_host` removes the
// need entirely: the stamp never re-bases on a gain change within
// a meter generation, so a repeat click with unchanged readings
// corrects to the same absolute gain (delta ~0, tolerance no-op)
// and later gain moves still correct from the stamp. Readings
// accumulated across several gains within one generation remain
// mixed-gain approximated by that single stamp (declared in
// `master_edit_host`); readings freshly accumulated at a new gain
// are no longer silently taken at face value either — they are
// corrected from the generation stamp like every other reading
// of the generation.

#[cfg(test)]
fn clear_loudness_preset_selection() {
    LOUDNESS_PRESET_SELECTED.with(|selected| *selected.borrow_mut() = None);
}

/// Fixed-slot button label for one preset: name, target and ceiling
/// straight from the core table (`Streaming -14 · -1.0`).
fn loudness_preset_button_label(preset: LoudnessPreset) -> String {
    let (target, ceiling) = preset.limits();
    format!("{} {:.0} · {:.1}", preset.label(), target, ceiling)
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
                "Target {} {:.1} LUFS · {:.1} dBTP · Δ {} LU · ST {}",
                preset.label(),
                target,
                ceiling,
                delta_label,
                short_term_label
            )
        }
    }
}

/// Relative gain tolerance for the repeat-click no-op: a computed
/// gain within this fraction of the current gain is float noise
/// around an already-reached target/ceiling (~0.001 dB), not a
/// refinement worth an undo entry or a meter disturbance.
const LOUDNESS_PRESET_NOOP_RELATIVE_TOLERANCE: f32 = 1.0e-4;

/// Accurate refusal text for a preset computation that corrected
/// to nothing. Declared guard choice (mirrors the two stages in
/// `target_master_gain_from_epoch`): epoch silence — the −70
/// sentinel — says "no measured loudness"; a real quiet reading
/// corrected below the meter floor at the current gain says so
/// (it must not read as "no measured loudness"); a muted current
/// gain and non-finite values say what they are. A non-finite true
/// peak never reaches here (refused earlier, on the raw reading).
fn loudness_correction_refusal_message(
    current_gain: f32,
    epoch_gain: f32,
    integrated: f32,
) -> String {
    if !integrated.is_finite() {
        return "non-finite loudness reading — refusing to apply".to_owned();
    }
    if integrated <= -69.9 {
        return "no measured loudness yet — play audio first".to_owned();
    }
    if current_gain.is_finite() && current_gain <= 0.0 {
        return "master gain is muted — raise it before applying a preset".to_owned();
    }
    if usable_correction_ratio(current_gain, epoch_gain) {
        let corrected = integrated + 20.0 * (current_gain / epoch_gain).log10();
        if !corrected.is_finite() || corrected <= -69.9 {
            return "measured loudness at the current master gain is below the meter floor — play audio at the current gain first"
                .to_owned();
        }
    }
    "the measured loudness cannot be corrected from its measurement epoch to the current master gain"
        .to_owned()
}

fn usable_correction_ratio(current_gain: f32, epoch_gain: f32) -> bool {
    current_gain.is_finite()
        && current_gain > 0.0
        && current_gain <= 2.0
        && epoch_gain.is_finite()
        && epoch_gain > 0.0
        && epoch_gain <= 2.0
}

/// Preset commit, factored out of the button closures (the
/// track-presets SAVE precedent): scales the master gain to the
/// preset target through the same `HirariCore::set_master_gain` the
/// gain slider uses, so the change lands as the single transactional
/// "Master Gain" undo entry that path already records. Refuses —
/// without touching the gain or the selected preset — when no
/// programme loudness has been measured yet, when the cumulative
/// true-peak reading is non-finite or missing from the payload, or
/// when the readings' measurement-epoch gain is unknown. The peak
/// passed in is the cumulative (never-decaying, same meter epoch
/// as integrated) reading; the polled decayed peak is display-only
/// and never used here.
///
/// Epoch handling: the cumulative meter readings were measured at
/// some gain that is generally not the current one (any gain move
/// or a previous preset apply since they accumulated). The readings
/// are therefore always corrected from the generation- and
/// engine-keyed stamp the master-edit host resolves for this core
/// (`master_gain_measurement_epoch`): the stamp re-bases only when
/// the meter generation advanced (a reset intervened), never on a
/// gain change within a generation, and a stamp belonging to
/// another core refuses. There is no apply fingerprint: a repeat
/// click with unchanged readings corrects to the same absolute
/// gain, landing inside the tolerance no-op — success status, no
/// gain write, no undo entry — instead of re-applying the delta.
fn apply_loudness_preset(
    core: &HirariCore,
    preset: LoudnessPreset,
    integrated_lufs: Option<f32>,
    true_peak: MeasuredTruePeak,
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
    if !integrated.is_finite() {
        return refuse("non-finite loudness reading — refusing to apply".to_owned());
    }
    if integrated <= -69.9 {
        // Epoch silence (the meter's gated floor sentinel): there
        // is no programme level for an epoch ratio to correct.
        return refuse("no measured loudness yet — play audio first".to_owned());
    }
    if true_peak == MeasuredTruePeak::Invalid {
        return refuse(
            "non-finite true-peak reading — refusing to apply without a measured ceiling"
                .to_owned(),
        );
    }
    if true_peak == MeasuredTruePeak::Missing {
        // Declared fallback (round-21 P2#2): no cumulative peak in
        // the payload means no ceiling guarantee. The decayed
        // polled peak is display-only and is never substituted —
        // after a pause it reads far below the programme peak and
        // a ceiling computed from it overshoots.
        return refuse(
            "no cumulative true-peak reading — refusing to apply without a measured ceiling"
                .to_owned(),
        );
    }
    let true_peak_db = match true_peak {
        MeasuredTruePeak::Silence => None,
        MeasuredTruePeak::Db(db) => Some(db),
        MeasuredTruePeak::Invalid | MeasuredTruePeak::Missing => {
            unreachable!("refused above")
        }
    };
    let current_gain = core.master_gain();
    let Some(epoch) = hirari_core_bridge::master_edit_host::master_gain_measurement_epoch(core)
    else {
        return refuse(
            "loudness was not measured at a known master gain — play audio at the current master gain first"
                .to_owned(),
        );
    };
    let epoch_gain = epoch.gain;
    let Some(new_gain) = preset.target_master_gain_from_epoch(
        current_gain,
        Some(epoch_gain),
        integrated,
        true_peak_db,
    ) else {
        return refuse(loudness_correction_refusal_message(
            current_gain,
            epoch_gain,
            integrated,
        ));
    };
    let applied = |status: &State<String>, feedback: &State<Option<String>>| {
        set_selected_loudness_preset(preset);
        status.set(format!(
            "LOUDNESS PRESET APPLIED · {} {:.1} LUFS · {:.1} dBTP",
            preset.label(),
            target,
            ceiling
        ));
        feedback.set(None);
        true
    };
    if (new_gain - current_gain).abs() <= current_gain * LOUDNESS_PRESET_NOOP_RELATIVE_TOLERANCE {
        // Already at the preset target (or ceiling) for these
        // readings: succeed without writing the gain, so no undo
        // entry is recorded and the meter is not disturbed.
        return applied(status, feedback);
    }
    if !core.set_master_gain(new_gain) {
        return refuse("the engine refused the new master gain".to_owned());
    }
    gain_state.set(new_gain);
    applied(status, feedback)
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
        // First-paint-per-meter-generation epoch stamp: readings
        // accumulating since the last meter reset (creation, or the
        // prepare every device/project re-prepare runs) are stamped
        // at the gain first observed here — the startup gain on the
        // common never-touched-the-slider path, and the re-based
        // gain after a reset. Within a generation paint never
        // re-bases the stamp; see `master_edit_host` for the rules
        // and the post-reset-drag approximation.
        if let Some(core) = &self.core {
            hirari_core_bridge::master_edit_host::note_master_gain_measurement_epoch(core);
        }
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
        // diagnostic loudness JSON once (integrated and the
        // cumulative true peak from the same payload/epoch), then
        // commits through the same master-gain path as the slider.
        // The polled decayed true-peak states are not read here:
        // they remain display-only (TP label/meter above) and must
        // not bound the preset ceiling after a pause decays them.
        let mut preset_buttons: Vec<View> = Vec::new();
        for preset in LoudnessPreset::ALL {
            let (target, ceiling) = preset.limits();
            let apply_core = self.core.clone();
            let apply_gain = self.master_gain.clone();
            let apply_status = self.status.clone();
            let apply_feedback = self.transport_feedback.clone();
            let apply_integrated = self.integrated_lufs.clone();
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
                    // One payload snapshot for both readings: the
                    // cumulative peak and integrated loudness always
                    // come from the same meter epoch.
                    let loudness_json = core.master_loudness_range_json();
                    let integrated = integrated_lufs_from_json(&loudness_json)
                        .filter(|value| *value > -69.9)
                        .or_else(|| {
                            let polled = apply_integrated.get();
                            (polled.is_finite() && polled > -69.9).then_some(polled)
                        });
                    let true_peak = cumulative_true_peak_from_json(&loudness_json);
                    apply_loudness_preset(
                        core,
                        preset,
                        integrated,
                        true_peak,
                        &apply_gain,
                        &apply_status,
                        &apply_feedback,
                    );
                });
            preset_buttons.push(preset_button.into());
        }
        let preset_row = View::HStack(preset_buttons).frame(None, Some(36));
        let target_row = View::HStack(vec![View::Caption(loudness_target_label(
            selected_loudness_preset(),
            measured_integrated,
            measured_short_term,
        ))
        .font_size(11)
        .grow(1)])
        .frame(None, Some(20));

        let master_body = if self.narrow_layout.get() {
            View::HStack(vec![
                icon("meter"),
                View::Text("MASTER".to_owned()),
                View::canvas("master_meter").frame(Some(300), Some(40)),
                View::Caption(format!("G {:.2}", self.master_gain.get())),
                View::from(gain).with_accessibility_name("Master gain"),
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
                View::from(gain).with_accessibility_name("Master gain"),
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
        // Present-but-null (insufficient live-meter history or silence).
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
            label.contains("Target Streaming -14.0 LUFS · -1.0 dBTP"),
            "{label}"
        );
        // Delta follows the core report convention (integrated - target).
        assert!(label.contains("Δ -6.0 LU"), "{label}");
        assert!(label.contains("ST -19.5 LUFS"), "{label}");

        // No programme measured yet: dashes, never the -70 floor or
        // an invented delta.
        let label = loudness_target_label(Some(LoudnessPreset::EbuR128), None, None);
        assert!(
            label.contains("Target EBU R128 -23.0 LUFS · -1.0 dBTP"),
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
            "Streaming -14 · -1.0"
        );
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::EbuR128),
            "EBU R128 -23 · -1.0"
        );
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::AtscA85),
            "ATSC A/85 -24 · -2.0"
        );
        assert_eq!(
            loudness_preset_button_label(LoudnessPreset::JapaneseBroadcast),
            "Japanese Broadcast -24 · -1.0"
        );
    }

    #[test]
    fn cumulative_true_peak_from_json_distinguishes_present_absent_and_invalid() {
        // Present cumulative peak passes through as dBTP verbatim.
        match cumulative_true_peak_from_json(r#"{"ok":true,"cumulative_true_peak_dbtp":-2.0}"#) {
            MeasuredTruePeak::Db(peak_db) => {
                assert!((peak_db - (-2.0)).abs() < 1e-6, "got {peak_db}");
            }
            other => panic!("audible cumulative peak must parse to Db, got {other:?}"),
        }
        // The engine's no-programme floor is present-but-silent,
        // not missing: the integrated gate refuses programme
        // silence before any ceiling math applies.
        assert_eq!(
            cumulative_true_peak_from_json(r#"{"ok":true,"cumulative_true_peak_dbtp":-100.0}"#),
            MeasuredTruePeak::Silence
        );
        assert_eq!(
            cumulative_true_peak_from_json(r#"{"ok":true,"cumulative_true_peak_dbtp":-95.0}"#),
            MeasuredTruePeak::Silence
        );
        // Old JSON without the field, a null field, a non-ok
        // payload, and malformed JSON are all Missing: the preset
        // apply refuses rather than substituting the decayed
        // polled peak (declared fallback).
        for payload in [
            r#"{"ok":true,"integrated_lufs":-20.0}"#,
            r#"{"ok":true,"cumulative_true_peak_dbtp":null}"#,
            r#"{"ok":false,"code":"engine_unavailable","cumulative_true_peak_dbtp":-2.0}"#,
            "not json",
        ] {
            assert_eq!(
                cumulative_true_peak_from_json(payload),
                MeasuredTruePeak::Missing,
                "payload {payload}"
            );
        }
        // Present but out of physical range or non-numeric is
        // Invalid, never silently dropped to Silence/None.
        for payload in [
            r#"{"ok":true,"cumulative_true_peak_dbtp":999.0}"#,
            r#"{"ok":true,"cumulative_true_peak_dbtp":-101.0}"#,
            r#"{"ok":true,"cumulative_true_peak_dbtp":"loud"}"#,
        ] {
            assert_eq!(
                cumulative_true_peak_from_json(payload),
                MeasuredTruePeak::Invalid,
                "payload {payload}"
            );
        }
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
                    MeasuredTruePeak::Db(-2.0),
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
                    MeasuredTruePeak::Db(-5.0),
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
                    MeasuredTruePeak::Silence,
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
    fn loudness_preset_corrects_for_gain_change_since_measurement() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");

                // Measured at gain 1.0, then the master gain moves to
                // 1.5 with no new programme accumulated (the readings
                // below are the epoch readings). The pre-fix handler
                // scaled the *current* 1.5 by the stale -20 LUFS
                // delta and double-counted; the epoch-corrected
                // handler lands on the absolute gain the epoch
                // readings imply.
                assert!(core.set_master_gain(1.0));
                assert_eq!(
                    hirari_core_bridge::master_edit_host::master_gain_measurement_epoch(&core)
                        .map(|epoch| epoch.gain),
                    Some(1.0)
                );
                assert!(core.set_master_gain(1.5));
                assert_eq!(
                    hirari_core_bridge::master_edit_host::master_gain_measurement_epoch(&core)
                        .map(|epoch| epoch.gain),
                    Some(1.0),
                    "gain move must not re-base the measurement epoch"
                );
                let depth_before = core.undo_depth();
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                // Ceiling-bound from the epoch gain:
                // 1.0 * 10^(1/20) = 1.1220184 (the -1 dBTP ceiling
                // minus the epoch peak -2 dBTP), not the double-
                // counted 1.5 * 10^(1/20) = 1.683.
                assert!(
                    (core.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "epoch-corrected gain must land on 1.1220184, got {}",
                    core.master_gain()
                );
                assert_eq!(core.undo_depth(), depth_before + 1);
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_repeat_clicks_converge_without_extra_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                let applied_gain = core.master_gain();
                assert!(
                    (applied_gain - 1.122_018_4).abs() < 1e-4,
                    "got {applied_gain}"
                );
                let depth_after_first = core.undo_depth();

                // Double-click with the same (still cumulative)
                // readings: corrected from the generation stamp the
                // delta/ceiling headroom is ~0, so the repeat click
                // succeeds as a no-op — same gain, no new undo.
                // (No fingerprint any more: the stamp never re-bases
                // on the gain change the first click itself made.)
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), applied_gain);
                assert_eq!(core.undo_depth(), depth_after_first);
                assert_eq!(app.transport_feedback.get(), None);

                // Later gain move, then a click re-reading the same
                // cumulative epoch readings: still corrected from
                // the stamp, landing back on the absolute
                // ceiling-correct gain. The removed fingerprint
                // branch took the current gain as epoch on any
                // readings change and double-counted here
                // (1.5 * 10^(1/20) ~= 1.683).
                assert!(core.set_master_gain(1.5));
                let depth_after_drag = core.undo_depth();
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core.master_gain() - applied_gain).abs() < 1e-4,
                    "stamp-corrected repeat click must land on {applied_gain}, got {}",
                    core.master_gain()
                );
                assert_eq!(core.undo_depth(), depth_after_drag + 1);
                let reapplied_gain = core.master_gain();

                // And once more unchanged: tolerance no-op again.
                // Semantics-change note: the pre-redesign test's
                // "fresh readings taken at face value" sub-cases are
                // gone with the fingerprint — same-generation
                // readings are always stamp-corrected now; fresh
                // accumulation at a new gain is the declared
                // mixed-gain residual, not a face-value path.
                let depth_after_reapply = core.undo_depth();
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), reapplied_gain);
                assert_eq!(core.undo_depth(), depth_after_reapply);
                assert_eq!(selected_loudness_preset(), Some(LoudnessPreset::Streaming));
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_refuses_non_finite_true_peak() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));
                let depth_before = core.undo_depth();

                // A non-finite peak must refuse with feedback, never
                // degrade to "no ceiling cap" and apply uncapped.
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Invalid,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), 1.0);
                assert_eq!(core.undo_depth(), depth_before);
                assert_eq!(selected_loudness_preset(), None);
                assert_eq!(app.status.get(), "LOUDNESS PRESET FAILED");
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("non-finite true-peak")),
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
    fn loudness_preset_ceiling_uses_cumulative_peak_not_decayed_polled_peak() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));

                // Pause-decay scenario (round-21 P2#2): the programme
                // peaked at -2 dBTP cumulatively, but the polled
                // decayed peak (×0.999/block) has since fallen to a
                // linear 0.01 (-40 dBTP). Hand-computed Streaming
                // (-14 LUFS target, -1 dBTP ceiling) from -20 LUFS at
                // epoch/current gain 1.0:
                //   cumulative -2 dBTP → ceiling cap +1 dB →
                //     gain 10^(1/20) = 1.1220184;
                //   decayed -40 dBTP → cap +39 dB, so the +6 dB
                //     loudness delta would apply uncapped → 1.9952623,
                //     overshooting the ceiling by 5 dB.
                let decayed_db = 20.0 * 0.01f32.log10();
                assert!(decayed_db < -39.0, "decayed fixture: {decayed_db}");
                let payload =
                    r#"{"ok":true,"integrated_lufs":-20.0,"cumulative_true_peak_dbtp":-2.0}"#;
                let integrated = integrated_lufs_from_json(payload);
                let cumulative = cumulative_true_peak_from_json(payload);
                assert_eq!(integrated, Some(-20.0));
                match cumulative {
                    MeasuredTruePeak::Db(peak_db) => {
                        assert!((peak_db - (-2.0)).abs() < 1e-6, "got {peak_db}");
                    }
                    other => panic!("expected cumulative Db(-2), got {other:?}"),
                }
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    integrated,
                    cumulative,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "ceiling must come from the cumulative -2 dBTP peak, got {}",
                    core.master_gain()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_refuses_when_cumulative_peak_missing_from_payload() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.set_master_gain(1.0));
                let depth_before = core.undo_depth();

                // Old JSON without the cumulative field (declared
                // fallback): integrated is still readable, but with
                // no cumulative peak there is no ceiling guarantee,
                // so the apply refuses without touching the gain —
                // the decayed polled peak is never substituted.
                let payload = r#"{"ok":true,"integrated_lufs":-20.0,"short_term_lufs":-19.5}"#;
                let integrated = integrated_lufs_from_json(payload);
                let cumulative = cumulative_true_peak_from_json(payload);
                assert_eq!(integrated, Some(-20.0));
                assert_eq!(cumulative, MeasuredTruePeak::Missing);
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    integrated,
                    cumulative,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), 1.0);
                assert_eq!(core.undo_depth(), depth_before);
                assert_eq!(selected_loudness_preset(), None);
                assert_eq!(app.status.get(), "LOUDNESS PRESET FAILED");
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("no cumulative true-peak")),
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
    fn loudness_preset_refuses_when_measurement_gain_unknown() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                // No host-mediated gain change and no master-card
                // paint yet on this thread: the epoch is unknown, so
                // readings cannot be honestly corrected or trusted
                // at the current gain.
                assert_eq!(
                    hirari_core_bridge::master_edit_host::master_gain_measurement_epoch(&core),
                    None
                );
                let gain_before = core.master_gain();
                let depth_before = core.undo_depth();
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), gain_before);
                assert_eq!(core.undo_depth(), depth_before);
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("not measured at a known master gain")),
                    "{:?}",
                    app.transport_feedback.get()
                );

                // Recovery: a host-mediated gain move stamps the
                // pre-change gain as the epoch and the same readings
                // then apply (ceiling-bound from that epoch).
                assert!(core.set_master_gain(1.0));
                assert!(apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "got {}",
                    core.master_gain()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_refuses_another_cores_epoch_stamp() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core_a = app.core.clone().expect("headless core must exist");
                // Stamp core A's epoch only.
                assert!(core_a.set_master_gain(1.0));
                assert!(
                    hirari_core_bridge::master_edit_host::master_gain_measurement_epoch(&core_a)
                        .is_some()
                );

                // A second, independent core (kept alive alongside A)
                // must refuse: A's stamp is not B's epoch.
                let core_b =
                    HirariCore::new_offline().expect("second offline core must initialize");
                let gain_b_before = core_b.master_gain();
                let depth_b_before = core_b.undo_depth();
                assert!(!apply_loudness_preset(
                    &core_b,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core_b.master_gain(), gain_b_before);
                assert_eq!(core_b.undo_depth(), depth_b_before);
                assert_eq!(selected_loudness_preset(), None);
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("not measured at a known master gain")),
                    "{:?}",
                    app.transport_feedback.get()
                );

                // Recovery for B: a host-mediated gain move stamps
                // B's own pre-change gain and the same readings apply.
                assert!(core_b.set_master_gain(1.0));
                assert!(apply_loudness_preset(
                    &core_b,
                    LoudnessPreset::Streaming,
                    Some(-20.0),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert!(
                    (core_b.master_gain() - 1.122_018_4).abs() < 1e-4,
                    "got {}",
                    core_b.master_gain()
                );
                clear_loudness_preset_selection();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn loudness_preset_refuses_corrected_below_floor_with_accurate_feedback() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                clear_loudness_preset_selection();
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                // Stamp the epoch at the (default) pre-change gain
                // 1.0, then drag the master gain far down: a real
                // -50 LUFS epoch reading corrects to ~= -76 LUFS at
                // gain 0.05 (ratio ~= -26 dB) — below the meter
                // floor. That must refuse as below-floor, not as
                // "no measured loudness".
                assert!(core.set_master_gain(1.0));
                assert!(core.set_master_gain(0.05));
                let depth_before = core.undo_depth();
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(-50.0),
                    MeasuredTruePeak::Silence,
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), 0.05);
                assert_eq!(core.undo_depth(), depth_before);
                assert_eq!(selected_loudness_preset(), None);
                let feedback = app.transport_feedback.get().expect("refusal feedback");
                assert!(
                    feedback.contains("below the meter floor"),
                    "feedback must name the corrected floor: {feedback}"
                );
                assert!(
                    !feedback.contains("no measured loudness"),
                    "feedback must not claim nothing was measured: {feedback}"
                );

                // A non-finite integrated reading likewise refuses
                // with its own accurate text, gain untouched.
                assert!(!apply_loudness_preset(
                    &core,
                    LoudnessPreset::Streaming,
                    Some(f32::NAN),
                    MeasuredTruePeak::Db(-2.0),
                    &app.master_gain,
                    &app.status,
                    &app.transport_feedback,
                ));
                assert_eq!(core.master_gain(), 0.05);
                assert!(
                    app.transport_feedback
                        .get()
                        .is_some_and(|m| m.contains("non-finite loudness")),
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
