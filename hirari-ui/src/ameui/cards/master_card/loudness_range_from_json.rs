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
    include!("loudness_range_label_formats_only_real_ranges.rs");
    include!("master_card_paints_preset_row_and_rejects_unmeasured_click.rs");
}
