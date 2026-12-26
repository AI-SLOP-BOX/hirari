
    use super::*;

    fn track(id: u32, name: &str, kind: &str, hidden: bool) -> ArrangeTrack {
        ArrangeTrack {
            id,
            name: name.to_owned(),
            kind: kind.to_owned(),
            color: [120, 130, 140],
            clips: Vec::new(),
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: Vec::new(),
            plugin_bypass: Vec::new(),
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden,
            stack_collapsed: false,
        }
    }

    #[test]
    fn visibility_predicate_excludes_hidden_by_default_and_includes_on_override() {
        assert!(mixer_track_visible(false, false));
        assert!(!mixer_track_visible(true, false));
        assert!(mixer_track_visible(false, true));
        assert!(mixer_track_visible(true, true));
    }

    #[test]
    fn filtered_columns_drop_hidden_channels_and_returns_unless_shown() {
        let tracks = vec![
            track(1, "One", "Audio", false),
            track(2, "Two", "Audio", true),
            track(3, "Room Verb", "Aux", true),
            track(4, "Four", "Audio", false),
            track(5, "Delay 1/4", "Aux", false),
        ];
        let ids = |columns: &[(usize, &ArrangeTrack)]| {
            columns
                .iter()
                .map(|(_, track)| track.id)
                .collect::<Vec<_>>()
        };
        // Default: hidden channel and hidden return both excluded;
        // channels still precede returns in mirror order.
        assert_eq!(ids(&mixer_columns_filtered(&tracks, false)), [1, 4, 5]);
        // Override: every strip back, channels before returns.
        assert_eq!(ids(&mixer_columns_filtered(&tracks, true)), [1, 2, 4, 3, 5]);
    }

    #[test]
    fn mixer_columns_reads_the_published_show_hidden_mirror() {
        let tracks = vec![
            track(1, "One", "Audio", false),
            track(2, "Two", "Audio", true),
        ];
        let previous = mixer_show_hidden_mirror();
        set_mixer_show_hidden_mirror(false);
        assert_eq!(mixer_columns(&tracks).len(), 1);
        set_mixer_show_hidden_mirror(true);
        assert_eq!(mixer_columns(&tracks).len(), 2);
        set_mixer_show_hidden_mirror(previous);
    }

    #[test]
    fn centering_offset_centers_clamps_and_noops_when_visible() {
        // Content 10 columns + master = 774 logical; viewport 315.
        let (content, viewport) = (774.0, 315.0);
        // Already visible at offset 0: strip 2 spans 126..189 inside
        // 0..315 — unchanged.
        assert_eq!(mixer_centered_offset(0.0, Some(2), viewport, content), 0.0);
        // Strip 0 at a scrolled offset: not visible, centers then
        // clamps to 0 (31.5 - 157.5 < 0).
        assert_eq!(
            mixer_centered_offset(200.0, Some(0), viewport, content),
            0.0
        );
        // Middle strip centers exactly: strip 5 center 346.5 - 157.5.
        assert_eq!(
            mixer_centered_offset(0.0, Some(5), viewport, content),
            189.0
        );
        // Last strip centers at 598.5 - 157.5 = 441 (below the max
        // offset 774 - 315 = 459, so no clamping needed).
        assert_eq!(
            mixer_centered_offset(0.0, Some(9), viewport, content),
            441.0
        );
        // With a wide viewport the last strip is already fully
        // visible at offset 0 (567..630 inside 0..700): no-op.
        assert_eq!(mixer_centered_offset(0.0, Some(9), 700.0, content), 0.0);
        // Without master padding after the columns, centering the
        // last strip overshoots the max offset (630 - 315 = 315) and
        // clamps to it.
        assert_eq!(mixer_centered_offset(0.0, Some(9), viewport, 630.0), 315.0);
        // No selection keeps the (clamped) current offset.
        assert_eq!(mixer_centered_offset(120.0, None, viewport, content), 120.0);
        assert_eq!(
            mixer_centered_offset(9999.0, None, viewport, content),
            459.0
        );
        // Content that fits the viewport never scrolls.
        assert_eq!(mixer_centered_offset(50.0, Some(1), 900.0, 774.0), 0.0);
        // Degenerate geometry.
        assert_eq!(mixer_centered_offset(10.0, Some(0), 0.0, 774.0), 0.0);
        assert_eq!(mixer_max_scroll_offset(774.0, 315.0), 459.0);
        assert_eq!(mixer_max_scroll_offset(100.0, 315.0), 0.0);
    }

    #[test]
    fn header_hit_test_matches_the_painted_rects() {
        assert_eq!(
            mixer_header_action(55.0, 10.0),
            Some(MixerHeaderAction::ToggleShowHidden)
        );
        assert_eq!(
            mixer_header_action(180.0, 10.0),
            Some(MixerHeaderAction::CenterSelected)
        );
        // Count caption and strip area are not header actions.
        assert_eq!(mixer_header_action(290.0, 10.0), None);
        assert_eq!(mixer_header_action(55.0, 30.0), None);
        assert_eq!(mixer_header_action(55.0, 100.0), None);
        // Strip-width stepper chips; the percent label between them
        // is display-only.
        assert_eq!(
            mixer_header_action(349.0, 10.0),
            Some(MixerHeaderAction::StripWidthMinus)
        );
        assert_eq!(
            mixer_header_action(449.0, 10.0),
            Some(MixerHeaderAction::StripWidthPlus)
        );
        assert_eq!(mixer_header_action(399.0, 10.0), None);
    }

    #[test]
    fn show_hidden_toggle_persists_before_mirroring() {
        let context = StateContext::default();
        let cell: State<bool> = context.state(false);
        let status: State<String> = context.state("keep".to_owned());

        // Refused store: mirror stays, failure is reported.
        let attempted = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = attempted.clone();
        let cell_seen = cell.clone();
        assert!(!toggle_mixer_show_hidden_persist_first(
            &cell,
            &status,
            move |next| {
                assert!(!cell_seen.get(), "mirror must not move before the store");
                seen.set(Some(next));
                false
            }
        ));
        assert_eq!(attempted.get(), Some(true));
        assert!(!cell.get());
        assert_eq!(status.get(), "Store mixer visibility FAILED");

        // Accepted store: mirror moves only after success.
        let cell_seen = cell.clone();
        assert!(toggle_mixer_show_hidden_persist_first(
            &cell,
            &status,
            move |next| {
                assert!(next);
                assert!(!cell_seen.get(), "mirror must not move before the store");
                true
            }
        ));
        assert!(cell.get());
    }

    #[test]
    fn strip_width_step_persists_before_mirroring_and_clamps() {
        let context = StateContext::default();
        let cell: State<u32> = context.state(100);
        let status: State<String> = context.state("keep".to_owned());

        // Refused store: mirror stays at 100, failure is reported.
        let attempted = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = attempted.clone();
        let cell_seen = cell.clone();
        assert!(!adjust_mixer_strip_width_persist_first(
            &cell,
            &status,
            MIXER_STRIP_WIDTH_STEP_PERCENT,
            move |next| {
                assert_eq!(
                    cell_seen.get(),
                    100,
                    "mirror must not move before the store"
                );
                seen.set(Some(next));
                false
            }
        ));
        assert_eq!(attempted.get(), Some(110));
        assert_eq!(cell.get(), 100);
        assert_eq!(status.get(), "Store mixer strip width FAILED");

        // Accepted store: mirror moves to the stepped value.
        assert!(adjust_mixer_strip_width_persist_first(
            &cell,
            &status,
            MIXER_STRIP_WIDTH_STEP_PERCENT,
            |next| {
                assert_eq!(next, 110);
                true
            }
        ));
        assert_eq!(cell.get(), 110);

        // Steps clamp into 60..=180 instead of overshooting.
        cell.set(175);
        assert!(adjust_mixer_strip_width_persist_first(
            &cell,
            &status,
            MIXER_STRIP_WIDTH_STEP_PERCENT,
            |next| {
                assert_eq!(next, 180);
                true
            }
        ));
        assert_eq!(cell.get(), 180);
        cell.set(65);
        assert!(adjust_mixer_strip_width_persist_first(
            &cell,
            &status,
            -MIXER_STRIP_WIDTH_STEP_PERCENT,
            |next| {
                assert_eq!(next, 60);
                true
            }
        ));
        assert_eq!(cell.get(), 60);
    }

    #[test]
    fn desk_excludes_hidden_tracks_until_show_hidden_toggled_on() {
        use ame_ui::view::{ViewKind, ViewNode};

        fn canvas_id(node: &ViewNode) -> Option<ame_ui::view::ViewId> {
            if matches!(&node.kind, ViewKind::Canvas { canvas_id } if canvas_id == "mixer_dock") {
                return Some(node.id);
            }
            node.children.iter().find_map(canvas_id)
        }

        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        for index in 0..18 {
            let track_id = core.add_audio_track();
            assert_ne!(track_id, 0);
            if index < 3 {
                assert!(core.set_track_hidden(track_id, true));
            }
        }
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        // Explicit starting state regardless of any persisted prefs.
        app.mixer_show_hidden.set(false);
        app.mixer_strip_width_percent.set(100);
        set_mixer_show_hidden_mirror(false);
        app.refresh_arrange_state(&core);
        let mirrored_hidden = app
            .tracks
            .with(|tracks| tracks.iter().filter(|track| track.hidden).count());
        assert_eq!(mirrored_hidden, 3, "hidden flags must reach the UI mirror");

        let viewport = ame_ui::app::Viewport {
            width: 900,
            height: 600,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let id = canvas_id(&harness.tree().root).expect("the full mixer is visible");
        let [_x, _y, width, _height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
        let _ = harness.capture_snapshot().unwrap();

        // 18 tracks, 3 hidden: the desk fits the 15 visible columns.
        let expected_filtered = ((width - 4.0) / (15.0 * 63.0 + 144.0)).clamp(0.001, 2.2);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - expected_filtered).abs() < 0.02,
            "scale {scale} must fit the 15 visible columns (~{expected_filtered})"
        );
        assert_eq!(
            harness
                .app()
                .tracks
                .with(|tracks| mixer_columns(tracks).len()),
            15
        );

        // SHOW HIDDEN press re-includes them. Driven through the real
        // header handler (the tap-tempo/F7 precedent): the canvas
        // coordinate click resolves against retained layout that the
        // reflow itself invalidates (AmeUI #118), which made this test
        // flake in full-suite runs (15 vs 18 columns).
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::ToggleShowHidden);
        assert!(harness.app().mixer_show_hidden.get());
        let _ = harness.capture_snapshot().unwrap();
        let expected_all = ((width - 4.0) / (18.0 * 63.0 + 144.0)).clamp(0.001, 2.2);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - expected_all).abs() < 0.02,
            "scale {scale} must fit all 18 columns (~{expected_all}) after SHOW HIDDEN"
        );
        // Column count via the filtered enumeration keyed on the cell
        // itself, not the thread-local mirror: the harness render may
        // paint on a different thread than the test's, so the mirror
        // read here is not deterministic (the scale assert above
        // already proves the paint enumerated all 18 columns).
        assert_eq!(
            harness.app().tracks.with(|tracks| mixer_columns_filtered(
                tracks,
                harness.app().mixer_show_hidden.get()
            )
            .len()),
            18
        );

        // Restore the persisted default + mirror for later tests.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::ToggleShowHidden);
        assert!(!harness.app().mixer_show_hidden.get());
        set_mixer_show_hidden_mirror(false);
    }

    /// Overflow desk at the 78% floor (30 tracks, 1024px window) with
    /// `selected` chosen, painted once so the canvas scale is live.
    fn overflow_desk(selected: usize) -> (ame_ui::testing::UiTestHarness<HirariAmeApp>, Vec<u32>) {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for _ in 0..30 {
            let track_id = core.add_audio_track();
            assert_ne!(track_id, 0);
            ids.push(track_id);
        }
        app.show_genesis.set(false);
        app.show_native_mixer_controls.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.mixer_show_hidden.set(false);
        app.mixer_strip_width_percent.set(100);
        set_mixer_show_hidden_mirror(false);
        app.refresh_arrange_state(&core);
        app.piano_track.set(ids[selected]);
        app.mixer_scroll_offset.set(0.0);
        let viewport = ame_ui::app::Viewport {
            width: 1024,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let _ = harness.capture_snapshot().unwrap();
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - 0.78).abs() < 0.02,
            "overflow desk must sit on the 78% floor, scale {scale}"
        );
        (harness, ids)
    }

    fn mixer_canvas_node_id(
        harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
    ) -> ame_ui::view::ViewId {
        use ame_ui::view::{ViewKind, ViewNode};
        fn canvas_id(node: &ViewNode) -> Option<ame_ui::view::ViewId> {
            if matches!(&node.kind, ViewKind::Canvas { canvas_id } if canvas_id == "mixer_dock") {
                return Some(node.id);
            }
            node.children.iter().find_map(canvas_id)
        }
        canvas_id(&harness.tree().root).expect("the full mixer is visible")
    }

    /// The framework motion offset of the one scrollable horizontal
    /// region on the MIXER page (the mixer desk HSV).
    fn framework_mixer_offset(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> f64 {
        let scrollable: Vec<f32> = harness
            .renderer()
            .horizontal_scroll_offsets()
            .into_iter()
            .filter(|(_, _, max_offset)| *max_offset > 100.0)
            .map(|(_, offset, _)| offset)
            .collect();
        assert_eq!(scrollable.len(), 1, "one scrollable HSV on the desk");
        f64::from(scrollable[0])
    }

    #[test]
    fn center_selected_then_press_edits_the_centered_strip() {
        // R2 empirical pointer-space verdict: CENTER SELECTED now
        // pans via the framework HSV `scroll_to` (#121), whose paint
        // shift carries the canvas bounds with the content, so a
        // press delivered in canvas-local (content) coordinates
        // must land on the centered strip — not on the column a
        // viewport-space interpretation would hit (index 20 minus
        // the ~636-logical-unit offset ≈ column 9-10), and not be
        // swallowed by the retired first-press guard.
        let (mut harness, ids) = overflow_desk(20);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        let viewport_logical = f64::from(harness.app().viewport_width.get()) / scale;
        let content_logical = 30.0 * MIXER_COLUMN_STRIDE + 144.0;
        let expected = mixer_centered_offset(0.0, Some(20), viewport_logical, content_logical);
        assert!(
            expected > 100.0,
            "centering strip 20 must scroll, got {expected}"
        );

        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        assert_eq!(harness.app().mixer_scroll_offset.get(), expected);
        assert!(
            harness
                .app()
                .status
                .get()
                .starts_with("CENTERED SELECTED STRIP"),
            "status: {}",
            harness.app().status.get()
        );
        let _ = harness.capture_snapshot().unwrap();
        let framework_offset = framework_mixer_offset(&harness);
        assert!(
            (framework_offset - expected * scale).abs() < 3.0,
            "framework offset {framework_offset} must match requested {}px",
            expected * scale
        );

        // Press the centered strip's fader (local x 28, near-top y)
        // in content coordinates, exactly as the framework delivers
        // it after the paint shift.
        let fader_x = 2.0 + (20.0 * MIXER_COLUMN_STRIDE + 28.0) * scale;
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                fader_x,
                80.0,
                Default::default(),
            )
            .unwrap());
        let volume = |index: usize| {
            harness
                .app()
                .tracks
                .with(|tracks| tracks.iter().find(|t| t.id == ids[index]).map(|t| t.volume))
        };
        assert!(
            volume(20).unwrap() > 1.7,
            "centered strip 20 must be edited, got {:?}",
            volume(20)
        );
        assert_eq!(volume(0), Some(1.0), "first strip must not be edited");
        assert_eq!(
            volume(10),
            Some(1.0),
            "viewport-space column must not be edited"
        );
        assert_eq!(
            harness.app().mixer_scroll_offset.get(),
            expected,
            "the press must not reset the scroll offset (guard retired)"
        );
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                fader_x,
                80.0,
                Default::default(),
            )
            .unwrap());
    }

    #[test]
    fn strip_width_plus_changes_layout_hits_and_center_lands_at_custom_width() {
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("mixer-width");
        // Real-handler width press (canvas dispatch -> header ->
        // persist-first store) on the 30-track overflow desk: at
        // the default 100% the desk sits on the 78% fit floor; one
        // WIDTH + press (110%) must widen the effective scale to
        // ~86%, move the fader hit rects with it, and CENTER
        // SELECTED must still land strip 20 under the framework
        // offset converted at the *custom* scale. Captured values
        // are asserted after restoring the persisted width to 100%.
        let (mut harness, ids) = overflow_desk(20);
        let _ = harness.capture_snapshot().unwrap();
        let scale_before = f64::from(harness.app().mixer_canvas_scale_x);

        let plus_x = (MIXER_STRIP_WIDTH_PLUS_RECT.0 + MIXER_STRIP_WIDTH_PLUS_RECT.2) / 2.0;
        let plus_y = (MIXER_STRIP_WIDTH_PLUS_RECT.1 + MIXER_STRIP_WIDTH_PLUS_RECT.3) / 2.0;
        let plus_handled = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                plus_x,
                plus_y,
                Default::default(),
            )
            .unwrap();
        let width_after_plus = harness.app().mixer_strip_width_percent.get();
        let status_after_plus = harness.app().status.get();
        let _ = harness.capture_snapshot().unwrap();
        let scale_after = f64::from(harness.app().mixer_canvas_scale_x);

        // Discriminating hit: strip 2's fader at the custom scale.
        // Mapped back at the old 78% scale this x is local 44 of
        // strip 2 — outside the 17..=39 fader hit band — so only
        // the custom-width mapping can edit strip 2 here.
        let fader2_x = 2.0 + (2.0 * MIXER_COLUMN_STRIDE + 28.0) * scale_after;
        let fader2_handled = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                fader2_x,
                80.0,
                Default::default(),
            )
            .unwrap();
        let volume = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>, index: usize| {
            harness
                .app()
                .tracks
                .with(|tracks| tracks.iter().find(|t| t.id == ids[index]).map(|t| t.volume))
        };
        let vol2 = volume(&harness, 2);
        let vol1 = volume(&harness, 1);
        let fader2_up = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                fader2_x,
                80.0,
                Default::default(),
            )
            .unwrap();

        // CENTER SELECTED at the custom width.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        let scroll_offset = harness.app().mixer_scroll_offset.get();
        let status_centered = harness.app().status.get();
        let viewport_logical = f64::from(harness.app().viewport_width.get()) / scale_after;
        let content_logical = 30.0 * MIXER_COLUMN_STRIDE + 144.0;
        let expected = mixer_centered_offset(0.0, Some(20), viewport_logical, content_logical);
        let _ = harness.capture_snapshot().unwrap();
        let framework_offset = framework_mixer_offset(&harness);
        let fader20_x = 2.0 + (20.0 * MIXER_COLUMN_STRIDE + 28.0) * scale_after;
        let centered_handled = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                fader20_x,
                80.0,
                Default::default(),
            )
            .unwrap();
        let vol20 = volume(&harness, 20);
        let vol10 = volume(&harness, 10);
        let centered_up = harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                fader20_x,
                80.0,
                Default::default(),
            )
            .unwrap();

        // Restore the persisted default before asserting.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::StripWidthMinus);
        let width_restored = harness.app().mixer_strip_width_percent.get();
        let _ = harness.capture_snapshot().unwrap();
        let scale_restored = f64::from(harness.app().mixer_canvas_scale_x);

        assert!(plus_handled, "WIDTH + press must be handled by the header");
        assert_eq!(width_after_plus, 110);
        assert_eq!(status_after_plus, "MIXER STRIP WIDTH 110%");
        assert!(
            (scale_before - 0.78).abs() < 0.02,
            "default width must keep the 78% fit floor, scale {scale_before}"
        );
        assert!(
            (scale_after - 0.86).abs() < 0.02,
            "110% width must scale the floor to ~86%, scale {scale_after}"
        );
        assert!(fader2_handled && fader2_up);
        assert!(
            vol2.unwrap() > 1.7,
            "strip 2 fader at custom width: {vol2:?}"
        );
        assert_eq!(vol1, Some(1.0), "strip 1 must not be edited");
        assert!(
            (scroll_offset - expected).abs() < 0.01,
            "centered offset {scroll_offset} must match {expected}"
        );
        assert!(
            status_centered.starts_with("CENTERED SELECTED STRIP"),
            "status: {status_centered}"
        );
        assert!(
            (framework_offset - expected * scale_after).abs() < 3.0,
            "framework offset {framework_offset} must match {}px at custom scale",
            expected * scale_after
        );
        assert!(centered_handled && centered_up);
        assert!(
            vol20.unwrap() > 1.7,
            "centered strip 20 must be edited: {vol20:?}"
        );
        assert_eq!(
            vol10,
            Some(1.0),
            "viewport-space strip 10 must not be edited"
        );
        assert_eq!(width_restored, 100);
        assert!(
            (scale_restored - 0.78).abs() < 0.02,
            "restored width must return to the 78% floor, scale {scale_restored}"
        );
    }

    /// Env-gated PNG: MIXER page at a custom 140% strip width, for
    /// visual confirmation of the WIDTH stepper and wider strips.
    #[test]
    fn strip_width_mixer_shot() {
        let Ok(output) = std::env::var("HIRARI_MIXER_WIDTH_SHOT") else {
            return;
        };
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let mut first = 0;
        for _ in 0..6 {
            let track_id = core.add_audio_track();
            assert_ne!(track_id, 0);
            if first == 0 {
                first = track_id;
            }
        }
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.mixer_strip_width_percent.set(140);
        app.piano_track.set(first);
        app.refresh_arrange_state(&core);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 900,
            },
        )
        .unwrap();
        let _ = harness.capture_snapshot().unwrap();
        assert_eq!(harness.app().mixer_strip_width_percent.get(), 140);
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn repeated_center_after_manual_pan_reapplies_the_centered_offset() {
        // #121 has no offset getter: a manual pan moves the
        // framework offset but not `mixer_scroll_offset`, so the
        // next CENTER press computes the same target as before.
        // The ~1px nudge must still issue a fresh command and pull
        // the framework back to the centered position.
        let (mut harness, ids) = overflow_desk(20);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        let centered = harness.app().mixer_scroll_offset.get();
        assert!(centered > 100.0, "centering strip 20 must scroll");
        let _ = harness.capture_snapshot().unwrap();
        let framework_centered = framework_mixer_offset(&harness);
        assert!(
            (framework_centered - centered * scale).abs() < 3.0,
            "framework offset {framework_centered} must match {}px",
            centered * scale
        );

        // Manual pan back toward the first strip.
        let id = mixer_canvas_node_id(&harness);
        let [x, y, _width, height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
        assert!(harness
            .scroll_at(x + 12.0, y + height / 2.0, 2000.0, 0.0, false)
            .unwrap());
        let _ = harness.capture_snapshot().unwrap();
        let framework_panned = framework_mixer_offset(&harness);
        assert!(
            framework_panned < framework_centered - 100.0,
            "manual pan must move the framework offset (centered {framework_centered}, panned {framework_panned})"
        );
        assert_eq!(
            harness.app().mixer_scroll_offset.get(),
            centered,
            "no getter: the stored offset still holds the centered target"
        );

        // Re-center: same logical target, nudged ~1px so the
        // value-change-keyed command re-fires.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        let nudged = harness.app().mixer_scroll_offset.get();
        assert!(
            (nudged - centered - 1.0 / scale).abs() < 0.01,
            "repeat center must nudge ~1px (centered {centered}, nudged {nudged}, scale {scale})"
        );
        assert!(
            harness
                .app()
                .status
                .get()
                .starts_with("CENTERED SELECTED STRIP"),
            "status: {}",
            harness.app().status.get()
        );
        let _ = harness.capture_snapshot().unwrap();
        let framework_restored = framework_mixer_offset(&harness);
        assert!(
            (framework_restored - nudged * scale).abs() < 3.0,
            "framework offset {framework_restored} must return to {}px after re-center",
            nudged * scale
        );
        let _ = ids;
    }
