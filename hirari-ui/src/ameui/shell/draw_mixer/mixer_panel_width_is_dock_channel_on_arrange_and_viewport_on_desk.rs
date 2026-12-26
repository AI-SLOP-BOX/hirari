

    #[test]
    fn mixer_panel_width_is_dock_channel_on_arrange_and_viewport_on_desk() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        // 1600px window: browser 224 + inspector 228 + gaps leave a
        // 1132px center; mixer dock 1368, EQ dock 348, channel 1000.
        app.viewport_width.set(1600);
        app.workspace_screen.set("ARRANGE".to_owned());
        assert_eq!(app.mixer_panel_width(), 1000.0);
        // Desk page: panel is the full viewport width.
        app.workspace_screen.set("MIXER".to_owned());
        assert_eq!(app.mixer_panel_width(), 1600.0);
        app.viewport_width.set(900);
        assert_eq!(app.mixer_panel_width(), 900.0);
        // 900px dock: browser 132 + inspector 174, center 578, mixer
        // dock 760, EQ dock 193, channel 547.
        app.workspace_screen.set("ARRANGE".to_owned());
        assert_eq!(app.mixer_panel_width(), 547.0);
    }

    /// Overflow mixer on the ARRANGE screen (30 tracks, 1600x900):
    /// the dock channel panel is 1000px and the desk sits on the 58%
    /// dock fit floor, painted once so the canvas scale is live.
    fn overflow_dock(selected: usize) -> (ame_ui::testing::UiTestHarness<HirariAmeApp>, Vec<u32>) {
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
        app.workspace_screen.set("ARRANGE".to_owned());
        app.mixer_show_hidden.set(false);
        app.mixer_strip_width_percent.set(100);
        set_mixer_show_hidden_mirror(false);
        app.refresh_arrange_state(&core);
        app.piano_track.set(ids[selected]);
        app.mixer_scroll_offset.set(0.0);
        let viewport = ame_ui::app::Viewport {
            width: 1600,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let _ = harness.capture_snapshot().unwrap();
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - 0.58).abs() < 0.02,
            "overflow dock must sit on the 58% floor, scale {scale}"
        );
        (harness, ids)
    }

    /// Framework motion offset of the mixer dock HSV, identified by
    /// its max offset (canvas content width minus the 1000px panel).
    fn framework_dock_offset(harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>) -> f64 {
        let id = mixer_canvas_node_id(harness);
        let [_x, _y, width, _height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
        let expected_max = width - 1000.0;
        let offsets = harness.renderer().horizontal_scroll_offsets();
        let maxes: Vec<f32> = offsets
            .iter()
            .map(|(_, _, max_offset)| *max_offset)
            .collect();
        let scrollable: Vec<f32> = offsets
            .iter()
            .filter(|(_, _, max_offset)| (*max_offset as f64 - expected_max).abs() < 2.0)
            .map(|(_, offset, _)| *offset)
            .collect();
        assert_eq!(
            scrollable.len(),
            1,
            "one mixer dock HSV with max ~{expected_max}, got maxes {maxes:?}"
        );
        f64::from(scrollable[0])
    }

    #[test]
    fn center_selected_on_dock_uses_panel_width_not_window_width() {
        // Round-34 P3-6 (first half): on the arrange dock the HSV
        // viewport is the 1000px channel panel, not the 1600px
        // window. Strip 28 spans logical 1764..1827 — beyond the
        // panel edge (1000/0.58 ~= 1724) but inside the window-width
        // window (1600/0.58 ~= 2759, wider than the whole 2034
        // content), so the old window-width math reported it
        // already visible. CENTER must now actually scroll, and a
        // press on the centered strip must edit strip 28.
        let (mut harness, ids) = overflow_dock(2);
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert_eq!(harness.app().mixer_panel_width(), 1000.0);
        let panel_logical = 1000.0 / scale;
        let content_logical = 30.0 * MIXER_COLUMN_STRIDE + 144.0;
        let strip28_right = 29.0 * MIXER_COLUMN_STRIDE;
        assert!(
            strip28_right > panel_logical && strip28_right < 1600.0 / scale,
            "strip 28 must sit beyond the panel but inside the window window \
             (right {strip28_right}, panel {panel_logical}, window {})",
            1600.0 / scale
        );

        // Already-visible strip 2 still takes the nudge branch so
        // the value-change-keyed scroll command re-applies.
        harness
            .app_mut()
            .on_mixer_header_action(MixerHeaderAction::CenterSelected);
        let nudged = harness.app().mixer_scroll_offset.get();
        assert!(
            (nudged - 1.0 / scale).abs() < 0.01,
            "already-visible strip must nudge ~1px, got {nudged} (scale {scale})"
        );

        // Strip 28 (beyond the panel): CENTER must scroll for real.
        harness.app_mut().piano_track.set(ids[28]);
        harness.app_mut().mixer_scroll_offset.set(0.0);
        let expected = mixer_centered_offset(0.0, Some(28), panel_logical, content_logical);
        assert!(
            expected > 100.0,
            "centering strip 28 must scroll, got {expected}"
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
        let framework_offset = framework_dock_offset(&harness);
        assert!(
            (framework_offset - expected * scale).abs() < 3.0,
            "framework offset {framework_offset} must match requested {}px",
            expected * scale
        );

        // Press the centered strip's fader near the rail top in
        // content coordinates: y 60 is below the dock pan-rail band
        // (49±8, checked first) but inside the fader hit band
        // (travel top 62, hit from top-12), so the gain clamps to max.
        let fader_x = 2.0 + (28.0 * MIXER_COLUMN_STRIDE + 28.0) * scale;
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                fader_x,
                60.0,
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
            volume(28).unwrap() > 1.7,
            "centered strip 28 must be edited, got {:?}",
            volume(28)
        );
        assert_eq!(volume(0), Some(1.0), "first strip must not be edited");
        assert_eq!(
            volume(2),
            Some(1.0),
            "already-visible strip 2 must not be edited"
        );
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                fader_x,
                60.0,
                Default::default(),
            )
            .unwrap());
    }

    fn strip_eq_pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
        CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: Some(ame_ui::event::PointerButton::Primary),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            modifiers: Default::default(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        }
    }

    #[test]
    fn strip_eq_press_without_core_reports_instead_of_dead_clicking() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = StateContext::default();
                let mut app = create_app(&context, None, None);
                // Engine-init-failed run mode: the mixer surface still
                // receives presses, so a missing core must report on
                // the same feedback line a core refusal uses instead
                // of dead-clicking silently. The mirrored strip below
                // carries the parametric EQ slot, unbypassed.
                app.core = None;
                app.mixer_canvas_height = 400.0;
                app.mixer_canvas_scale_x = 1.0;
                let mut strip = track(1, "One", "Audio", false);
                strip.plugin_types =
                    vec![hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE];
                strip.plugin_bypass = vec![false];
                app.tracks.set(vec![strip]);
                // Thumbnail for channel 0 at scale 1 (see
                // on_strip_eq_pointer): x 4..=58, y 302..=324.
                let (inside_x, inside_y) = (20.0, 310.0);

                // Non-press phases are not edits: they stay quiet.
                for (phase, label) in [
                    (CanvasPointerPhase::Enter, "enter"),
                    (CanvasPointerPhase::Leave, "leave"),
                    (CanvasPointerPhase::Moved, "moved"),
                    (CanvasPointerPhase::Up, "up"),
                    (CanvasPointerPhase::Cancelled, "cancelled"),
                ] {
                    app.transport_feedback.set(None);
                    assert!(
                        !app.on_strip_eq_pointer(strip_eq_pointer(phase, inside_x, inside_y)),
                        "a {label} phase without a core must not be handled"
                    );
                    assert_eq!(
                        app.transport_feedback.get(),
                        None,
                        "a {label} phase must stay quiet"
                    );
                    assert!(app.strip_eq_drag.is_none());
                }

                // A press outside the thumbnail is not an EQ edit.
                app.transport_feedback.set(None);
                assert!(!app.on_strip_eq_pointer(strip_eq_pointer(
                    CanvasPointerPhase::Down,
                    inside_x,
                    100.0
                )));
                assert_eq!(app.transport_feedback.get(), None);

                // A press on the thumbnail reports like a refusal and
                // starts no drag.
                assert!(!app.on_strip_eq_pointer(strip_eq_pointer(
                    CanvasPointerPhase::Down,
                    inside_x,
                    inside_y
                )));
                assert_eq!(
                    app.transport_feedback.get().as_deref(),
                    Some("Plugin parameter FAILED")
                );
                assert!(
                    app.strip_eq_drag.is_none(),
                    "a press without a core must not start a drag"
                );

                // A bypassed EQ strip is not an edit target either:
                // the press stays quiet, matching the core-present
                // bypassed return.
                let mut bypassed = app.tracks.get();
                bypassed[0].plugin_bypass[0] = true;
                app.tracks.set(bypassed);
                app.transport_feedback.set(None);
                assert!(!app.on_strip_eq_pointer(strip_eq_pointer(
                    CanvasPointerPhase::Down,
                    inside_x,
                    inside_y
                )));
                assert_eq!(app.transport_feedback.get(), None);
            })
            .unwrap()
            .join()
            .unwrap();
    }
