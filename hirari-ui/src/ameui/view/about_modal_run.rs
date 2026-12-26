

    fn about_modal_run() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let viewport = ame_ui::app::Viewport {
            width: 2200,
            height: 1400,
        };
        let mut harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let version_text = format!("Version {}", env!("CARGO_PKG_VERSION"));

        let texts = harness_texts(&harness);
        assert!(
            !texts.iter().any(|text| text == &version_text),
            "About version must not paint before help.about"
        );

        invoke(harness.app_mut(), "help.about");
        assert!(harness.app().about_open.get());
        let _ = harness.refresh();
        let texts = harness_texts(&harness);
        assert!(
            texts.iter().any(|text| text == &version_text),
            "About overlay must show the version: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "Untitled session"),
            "About overlay must name an untitled project"
        );
        assert!(
            texts.iter().any(|text| text == "Hirari"),
            "About overlay must show the app name"
        );

        assert!(
            harness.find_button_by_action("about.dismiss").is_some(),
            "About Dismiss button must paint"
        );
        // Dismissal is dispatched by action id exactly like
        // `close.cancel` (see the close_guard overlay test); the
        // harness centre-click does not retain layout for the
        // overlay foreground button in this tree.
        invoke(harness.app_mut(), "about.dismiss");
        assert!(
            !harness.app().about_open.get(),
            "Dismiss must clear the About overlay"
        );
        let _ = harness.refresh();
        let texts = harness_texts(&harness);
        assert!(
            !texts.iter().any(|text| text == &version_text),
            "About overlay must clear after Dismiss"
        );

        // With a project path open, About shows that path instead.
        *harness.app().project_path.borrow_mut() = Some("/tmp/about-modal-check.hirari".to_owned());
        invoke(harness.app_mut(), "help.about");
        assert!(harness.app().about_open.get());
        let _ = harness.refresh();
        let texts = harness_texts(&harness);
        assert!(
            texts
                .iter()
                .any(|text| text == "/tmp/about-modal-check.hirari"),
            "About overlay must show the current project path: {texts:?}"
        );
        invoke(harness.app_mut(), "about.dismiss");
        assert!(!harness.app().about_open.get());
    }
