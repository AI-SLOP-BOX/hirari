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
        // Loudness range re-read at paint time through the diagnostic
        // getter, like the strip sends/EQs: the poll thread does not run
        // in headless capture, and no polled State carries a range. An
        // unavailable engine (or no published range) leaves the caption
        // row unchanged.
        let lra_label = self.core.as_ref().and_then(|core| {
            loudness_range_label(Some(loudness_range_from_json(
                &core.master_loudness_range_json(),
            )?))
        });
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
        let master_card = if self.narrow_layout.get() {
            View::Card(vec![View::HStack(vec![
                icon("meter"),
                View::Text("MASTER".to_owned()),
                View::canvas("master_meter").frame(Some(300), Some(40)),
                View::Caption(format!("G {:.2}", self.master_gain.get())),
                gain.into(),
                View::Caption(format!("{} dBTP", true_peak_label(peak_l.max(peak_r)))),
            ])])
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
            View::Card(vec![View::HStack(row)])
        };

        master_card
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
}
