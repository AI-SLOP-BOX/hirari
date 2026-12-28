//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    /// PROJECT > INSIGHTS: song-structure sections derived by Core from
    /// the arranged region spans, mix health from the intelligence
    /// dashboard, and the engine's advice lines. Every value is read from
    /// the engine; zero/unmeasured readings show an explicit hint instead
    /// of a fabricated number.
    pub(crate) fn insights_card_view(&self) -> View {
        let mut rows: Vec<View> = vec![View::HStack(vec![
            icon("spectrum"),
            View::Text("ARRANGEMENT INSIGHTS".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
        ])];
        let Some(core) = self.core.as_ref() else {
            rows.push(readable_caption(
                "Connect the audio engine to analyze arrangement structure and mix health.",
            ));
            return View::Card(vec![View::VStack(rows)]);
        };
        let structure: serde_json::Value =
            serde_json::from_str(&core.get_song_structure_json()).unwrap_or_default();
        let sections = structure
            .get("sections")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        rows.push(View::Caption("SONG STRUCTURE".to_owned()).font_size(11));
        if sections.is_empty() {
            rows.push(readable_caption(
                "No structure sections yet — add audio regions to derive arrangement sections.",
            ));
        } else {
            rows.push(readable_caption(format!(
                "{} section(s) detected from the arranged region span",
                sections.len()
            )));
            for section in sections.iter().take(8) {
                let name = section
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("Section");
                let start = section
                    .get("start_sample")
                    .and_then(serde_json::Value::as_u64)
                    .map(|sample| core.samples_to_beats(sample))
                    .unwrap_or(0.0);
                let end = section
                    .get("end_sample")
                    .and_then(serde_json::Value::as_u64)
                    .map(|sample| core.samples_to_beats(sample))
                    .unwrap_or(0.0);
                let energy = section
                    .get("energy")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let flow = section
                    .get("flow")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                rows.push(readable_caption(format!(
                    "{name:.8} {start:.2}–{end:.2} beats · energy {energy:.2} · flow {flow:.2}"
                )));
            }
            if sections.len() > 8 {
                rows.push(View::Caption(format!(
                    "+{} more section(s)",
                    sections.len() - 8
                )));
            }
        }
        let dashboard: serde_json::Value =
            serde_json::from_str(&core.get_intelligence_dashboard_json()).unwrap_or_default();
        let available = dashboard
            .get("available")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let value = |key: &str| {
            dashboard
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
        };
        let health = value("health");
        let lufs_short = value("lufs_short");
        let lufs_integrated = value("lufs_integrated");
        let true_peak_l = value("true_peak_l");
        let true_peak_r = value("true_peak_r");
        let correlation = value("correlation");
        let measured = lufs_short != 0.0
            || lufs_integrated != 0.0
            || true_peak_l != 0.0
            || true_peak_r != 0.0
            || correlation != 0.0;
        rows.push(View::Caption("MIX INSIGHTS".to_owned()).font_size(11));
        if available && measured {
            rows.push(readable_caption(format!(
                "Health {health:.2} · Integrated {lufs_integrated:.2} LUFS · Short {lufs_short:.2} LUFS"
            )));
            rows.push(readable_caption(format!(
                "True peak L {true_peak_l:.2} / R {true_peak_r:.2} dBTP · Correlation {correlation:.2}"
            )));
        } else {
            rows.push(readable_caption(
                "No mix measurement yet — play or bounce the arrangement to populate loudness and phase analysis.",
            ));
        }
        let advice = core.get_ai_advice();
        if !advice.is_empty() {
            rows.push(View::Caption("SUGGESTIONS".to_owned()).font_size(11));
            for line in advice.into_iter().take(4) {
                if !line.trim().is_empty() {
                    rows.push(readable_caption(line));
                }
            }
        }
        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insights_card_renders_measured_structure_and_mix_sections() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.show_insights.set(true);
        app.workspace_screen.set("PROJECT".to_owned());
        app.screen_fade_from.set("PROJECT".to_owned());
        app.screen_fade.set(1.0);
        let viewport = ame_ui::app::Viewport {
            width: 1440,
            height: 1800,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let _ = harness.refresh();
        let texts = harness.texts();
        assert!(texts.iter().any(|text| text == "ARRANGEMENT INSIGHTS"));
        assert!(texts.iter().any(|text| text == "SONG STRUCTURE"));
        assert!(texts.iter().any(|text| text == "MIX INSIGHTS"));
        assert!(texts.iter().any(|text| text == "SUGGESTIONS"));
        assert!(
            harness.layout_overflows().is_empty(),
            "insights card must fit: {:?}",
            harness.layout_overflows()
        );
        if let Ok(path) = std::env::var("HIRARI_INSIGHTS_SHOT") {
            let _ = harness.render_frame_png(std::path::Path::new(&path));
        }
    }
}
