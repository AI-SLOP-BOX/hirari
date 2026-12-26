

#[cfg(test)]
mod headless_harness_tests {
    use super::*;

    #[test]
    fn workspace_tab_contents_are_centered_at_wide_and_compact_widths() {
        // Five viewports times five screens each lay out the full application
        // tree; the recursive bounds walk needs more stack than the 8 MiB
        // default test thread provides on Linux.
        let handle = std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(centering_scenario_run)
            .unwrap();
        if let Err(panic) = handle.join() {
            std::panic::resume_unwind(panic);
        }
    }

    fn centering_scenario_run() {
        use ame_ui::testing::UiTestHarness;
        use ame_ui::view::ViewNode;

        fn content_bounds(
            harness: &UiTestHarness<HirariAmeApp>,
            node: &ViewNode,
            origin: (f32, f32),
            leaves: &mut Vec<[f32; 4]>,
        ) {
            let [x, y, width, height] = harness.layout_bounds(node.id).unwrap();
            let origin = (origin.0 + x, origin.1 + y);
            if node.children.is_empty() {
                leaves.push([origin.0, origin.1, origin.0 + width, origin.1 + height]);
            }
            for child in &node.children {
                content_bounds(harness, child, origin, leaves);
            }
        }

        let context = ame_ui::app::StateContext::default();
        for (width, expected_parts) in [(1586, 2), (1315, 2), (1314, 1), (1100, 1), (1024, 1)] {
            let app = create_app(&context, None, None);
            app.show_genesis.set(false);
            let viewport = ame_ui::app::Viewport { width, height: 800 };
            let mut harness = UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            for screen in ["arrange", "mixer", "midi", "audio", "plugins"] {
                let id = harness.find_button(&format!("workspace.{screen}")).unwrap();
                let [_, _, button_width, button_height] = harness.layout_bounds(id).unwrap();
                let mut leaves = Vec::new();
                for child in &harness.tree().node(id).unwrap().children {
                    content_bounds(&harness, child, (0.0, 0.0), &mut leaves);
                }
                assert_eq!(leaves.len(), expected_parts, "{width}px {screen}");
                let left = leaves
                    .iter()
                    .map(|rect| rect[0])
                    .fold(f32::INFINITY, f32::min);
                let right = leaves
                    .iter()
                    .map(|rect| rect[2])
                    .fold(f32::NEG_INFINITY, f32::max);
                assert!(
                    left > 0.0 && right < button_width,
                    "{width}px {screen}: {leaves:?}",
                );
                assert!(
                    (left + right - button_width).abs() <= 2.0,
                    "{width}px {screen}: {leaves:?}, width {button_width}",
                );
                for [_, top, _, bottom] in leaves {
                    assert!(
                        (top + bottom - button_height).abs() <= 2.0,
                        "{width}px {screen}: {top}..{bottom}, height {button_height}",
                    );
                }
            }
        }
    }

    #[test]
    fn eq_dock_shows_chart_when_tracks_exist() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let Some(core) = app.core.as_ref() else {
            panic!("headless core must initialize");
        };
        core.add_track(0);
        app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
        assert!(!app.tracks.get().is_empty());
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1000,
            },
        )
        .expect("harness must build");
        fn walk_eq(node: &ame_ui::view::ViewNode, found: &mut bool) {
            if let ame_ui::view::ViewKind::Caption(text) = &node.kind {
                if text.contains("Create a track to add EQ") {
                    *found = true;
                }
            }
            for child in &node.children {
                walk_eq(child, found);
            }
        }
        let mut found = false;
        walk_eq(&harness.tree().root, &mut found);
        assert!(
            !found,
            "EQ dock must not show the empty state once tracks exist"
        );
    }

    #[test]
    fn app_builds_and_lays_out_at_default_viewport() {
        let (app, _context) = {
            let context = ame_ui::app::StateContext::default();
            let app = create_app(&context, None, None);
            (app, context)
        };
        let viewport = ame_ui::app::Viewport {
            width: 1280,
            height: 800,
        };
        let mut harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        let tree = harness.tree();
        assert!(
            tree.root.children.len() > 0,
            "app must render a non-empty tree"
        );
        let snapshot = harness
            .capture_snapshot()
            .expect("headless capture must work");
        assert_eq!(snapshot.width(), 1280);
        assert_eq!(snapshot.height(), 800);
    }
}
