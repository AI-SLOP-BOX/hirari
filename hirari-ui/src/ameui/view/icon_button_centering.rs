// Regression: icon-only buttons center their artwork inside their
// fixed frame. AmeUI lays Button children out from FLEX_START, so a
// bare sized_icon inside a wider frame sat flush-left (the arrange
// Select tool arrow looked shifted inside its 28px button).

#[cfg(test)]
mod icon_button_centering_tests {
    use super::*;

    fn subtree_has_text(node: &ame_ui::view::ViewNode) -> bool {
        matches!(
            node.kind,
            ame_ui::view::ViewKind::Text(_)
                | ame_ui::view::ViewKind::TextSized { .. }
                | ame_ui::view::ViewKind::Caption(_)
                | ame_ui::view::ViewKind::Title(_)
        ) || node.children.iter().any(subtree_has_text)
    }

    fn svg_nodes(node: &ame_ui::view::ViewNode, out: &mut Vec<ame_ui::view::ViewId>) {
        if matches!(node.kind, ame_ui::view::ViewKind::Svg { .. }) {
            out.push(node.id);
        }
        for child in &node.children {
            svg_nodes(child, out);
        }
    }

    fn visit(
        harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
        node: &ame_ui::view::ViewNode,
        screen: &str,
        misaligned: &mut Vec<String>,
    ) {
        if let ame_ui::view::ViewKind::Button { label, .. } = &node.kind {
            if !subtree_has_text(node) {
                let mut svgs = Vec::new();
                svg_nodes(node, &mut svgs);
                if svgs.len() == 1 {
                    let button = harness.layout_metrics(node.id).map(|m| m.bounds);
                    let glyph = harness.layout_metrics(svgs[0]).map(|m| m.bounds);
                    if let (Some(button), Some(glyph)) = (button, glyph) {
                        if button[2] - glyph[2] > 2.0 {
                            let expected = button[0] + (button[2] - glyph[2]) * 0.5;
                            let delta = (glyph[0] - expected).abs();
                            if delta > 1.5 {
                                misaligned.push(format!(
                                    "{screen} button '{label}': glyph x={:.1} expected {:.1} (delta {:.1})",
                                    glyph[0], expected, delta
                                ));
                            }
                        }
                    }
                }
            }
        }
        for child in &node.children {
            visit(harness, child, screen, misaligned);
        }
    }

    #[test]
    fn icon_only_buttons_center_their_glyph_in_the_frame() {
        let context = ame_ui::app::StateContext::default();
        let mut misaligned = Vec::new();
        for screen in ["ARRANGE", "MIDI", "MIXER", "PLUGINS", "PROJECT"] {
            let app = create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            let _ = core.apply_audio_config(48_000, 512);
            let audio = core.add_audio_track();
            let midi = core.add_midi_track();
            let _ = core.set_track_name(audio, "DRUMS");
            let _ = core.set_track_name(midi, "SYNTH");
            app.refresh_arrange_state(&core);
            app.show_genesis.set(false);
            app.workspace_screen.set(screen.to_owned());
            app.screen_fade_from.set(screen.to_owned());
            app.screen_fade.set(1.0);
            let harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1440,
                    height: 900,
                },
            )
            .unwrap();
            visit(&harness, &harness.tree().root, screen, &mut misaligned);
        }
        assert!(
            misaligned.is_empty(),
            "icon-only buttons must center their glyph: {misaligned:#?}"
        );
    }
}
