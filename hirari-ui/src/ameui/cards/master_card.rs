//! View cards for the AmeUI shell.
use crate::ameui::*;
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
        let true_peak_label = |linear: f32| {
            if !linear.is_finite() || linear <= 1.0e-8 {
                "−∞".to_owned()
            } else {
                format!("{:.1}", 20.0 * linear.log10())
            }
        };
        let peak_meter = |label: &'static str, level: f32| {
            View::HStack(vec![
                View::Caption(label.to_owned()),
                View::ProgressBar((level * 100.0).round() as u8).grow(1),
            ])
        };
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
                peak_meter("L", peak_l).grow(1),
                peak_meter("R", peak_r).grow(1),
                View::Caption(format!("G {:.2}", self.master_gain.get())),
                gain.into(),
                View::Caption(format!("{} dBTP", true_peak_label(peak_l.max(peak_r)))),
            ])])
        } else {
            View::Card(vec![View::HStack(vec![
                icon("meter"),
                View::Text("MASTER".to_owned()),
                peak_meter("L", peak_l).grow(1),
                peak_meter("R", peak_r).grow(1),
                View::Caption(format!("GAIN {:.2}", self.master_gain.get())),
                gain.into(),
                View::Caption(format!("I {integrated_label}")),
                View::Caption(format!(
                    "TP {}/{} dBTP",
                    true_peak_label(peak_l),
                    true_peak_label(peak_r)
                )),
            ])])
        };

        master_card
    }
}
