

#[cfg(test)]
mod auto_group_gesture_tests {
    use super::*;
    use hirari_core_bridge::project_contracts::Curve;

    fn pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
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

    fn shift_pointer(phase: CanvasPointerPhase, x: f64, y: f64) -> CanvasPointerEvent {
        let mut event = pointer(phase, x, y);
        event.modifiers.shift = true;
        event
    }

    /// Snap/target math shared by the chip preview and its release
    /// commit (the chord-retime precedent): move preserves an explicit
    /// range's length, edges resize only their own end with a minimum
    /// one-step span, and an edge grab on a point marker falls back to
    /// a move of the point itself.
    #[test]
    fn marker_chip_target_snaps_moves_and_resizes() {
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 0, 4.0, 16.1, 0.25),
            (12.0, Some(28.0)),
            "move shifts the range by the snapped delta"
        );
        assert_eq!(
            marker_chip_target(8.0, None, 0, 1.0, 11.1, 0.25),
            (10.0, None),
        );
        assert_eq!(
            marker_chip_target(8.0, None, 0, 4.0, 1.0, 0.25),
            (0.0, None),
            "move clamps at beat zero"
        );
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 1, 0.0, 10.1, 0.25),
            (10.0, Some(24.0)),
            "start resize keeps the end"
        );
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 1, 0.0, 30.0, 0.25),
            (23.75, Some(24.0)),
            "start resize keeps at least one snap step of span"
        );
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 2, 0.0, 30.1, 0.25),
            (8.0, Some(30.0)),
            "end resize keeps the start"
        );
        assert_eq!(
            marker_chip_target(8.0, Some(24.0), 2, 0.0, 2.0, 0.25),
            (8.0, Some(8.25)),
            "end resize keeps at least one snap step of span"
        );
        assert_eq!(
            marker_chip_target(8.0, None, 2, 0.0, 12.0, 0.25),
            (12.0, None),
            "an edge grab on a point marker moves the point"
        );
    }

    /// An app in AUTO mode (volume lane) over one audio track carrying
    /// four volume points with distinct Shortcut curves:
    /// beat/value/curve = 0/0.75/0.5, 2/1.0/-0.25, 4/1.25/0.25, 6/0.5/0.
    fn app_with_auto_points() -> (
        HirariAmeApp,
        Rc<HirariCore>,
        u32,
        usize,
        ArrangeCanvasGeometry,
    ) {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value, curve) in [
            (0.0, 0.75, 0.5),
            (2.0, 1.0, -0.25),
            (4.0, 1.25, 0.25),
            (6.0, 0.5, 0.0),
        ] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.auto_mode.set(true);
        app.auto_lane.set(0);
        app.arrange_snap_division.set(16.0);
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, tracks.len(), 1.0, 0.0);
        app.arrange_geometry = geometry;
        (app, core, track, lane, geometry)
    }

    fn volume_points(
        core: &Rc<HirariCore>,
        track: u32,
    ) -> Vec<crate::ui_shared::arrange_model::AutomationPoint> {
        HirariAmeApp::read_arrange_tracks(core)
            .iter()
            .find(|item| item.id == track)
            .unwrap()
            .volume_automation
            .clone()
    }

    fn point_at(
        points: &[crate::ui_shared::arrange_model::AutomationPoint],
        beat: f32,
    ) -> crate::ui_shared::arrange_model::AutomationPoint {
        points
            .iter()
            .find(|point| (point.beat - beat).abs() < 0.01)
            .unwrap_or_else(|| panic!("a point at beat {beat} must exist: {points:?}"))
            .clone()
    }

    /// Canvas-local pixel for a volume-lane point (the press code's
    /// mapping: 4px inset, value 0..2 across the inner band).
    fn point_xy(
        geometry: &ArrangeCanvasGeometry,
        lane: usize,
        beat: f32,
        value: f32,
    ) -> (f64, f64) {
        let inner = (geometry.lane_height - 8.0).max(4.0);
        (
            f64::from(geometry.x_for_beat(beat)),
            f64::from(geometry.y_for_lane(lane) + 4.0 + inner * (1.0 - value / 2.0)),
        )
    }

    fn inner_height(geometry: &ArrangeCanvasGeometry) -> f64 {
        f64::from((geometry.lane_height - 8.0).max(4.0))
    }

    #[test]
    fn auto_shift_marquee_selects_group_and_group_drag_moves_all_preserving_curves() {
        let (mut app, core, track, lane, geometry) = app_with_auto_points();
        let before = volume_points(&core, track);
        assert_eq!(before.len(), 4);
        assert_eq!(point_at(&before, 0.0).curve, Curve::Shortcut(0.5));

        // Shift-drag a marquee rect over the first two points only:
        // from just past beat 2 (bottom of the lane) back to beat 0.
        let lane_top = f64::from(geometry.y_for_lane(lane));
        let down_x = f64::from(geometry.x_for_beat(3.0));
        let down_y = lane_top + f64::from(geometry.lane_height) - 1.0;
        let up_x = f64::from(geometry.x_for_beat(0.0)) - 2.0;
        let up_y = lane_top + 1.0;
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            shift_pointer(CanvasPointerPhase::Down, down_x, down_y)
        ));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            shift_pointer(CanvasPointerPhase::Moved, up_x, up_y)
        ));
        assert!(
            app.arrange_marquee.is_some(),
            "marquee must be live mid-drag"
        );
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            shift_pointer(CanvasPointerPhase::Up, up_x, up_y)
        ));
        assert_eq!(app.auto_point.get(), Some(0), "first hit is the primary");
        assert_eq!(
            app.auto_points.get(),
            vec![1],
            "marquee must select both points"
        );
        assert_eq!(app.auto_track.get(), track);

        // A plain press on the primary drags the whole group.
        let (px, py) = point_xy(&geometry, lane, 0.0, 0.75);
        assert!(app.canvas_pointer_event_impl("arrange", pointer(CanvasPointerPhase::Down, px, py)));
        let others = &app.auto_edit.as_ref().expect("group drag must arm").others;
        assert_eq!(others.len(), 1, "the other selected point must ride along");
        assert_eq!(others[0].0, 1);

        // Drag +1 beat and +0.25 value (up by inner/8 over a 2-unit span).
        let inner = inner_height(&geometry);
        let target_x = f64::from(geometry.x_for_beat(1.0));
        let target_y = py - inner * 0.125;
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            pointer(CanvasPointerPhase::Moved, target_x, target_y)
        ));
        // Live readout mid-drag, before release: value @ beat.
        assert_eq!(app.status.get(), "AUTO 1.00 @ 1.00 BEATS");
        assert_eq!(
            volume_points(&core, track).len(),
            4,
            "the drag must not commit before release"
        );

        assert!(app.canvas_pointer_event_impl(
            "arrange",
            pointer(CanvasPointerPhase::Up, target_x, target_y)
        ));
        let after = volume_points(&core, track);
        assert_eq!(after.len(), 4);
        let moved_a = point_at(&after, 1.0);
        assert!((moved_a.value - 1.0).abs() < 0.001);
        assert_eq!(
            moved_a.curve,
            Curve::Shortcut(0.5),
            "curve must survive the group move"
        );
        let moved_b = point_at(&after, 3.0);
        assert!((moved_b.value - 1.25).abs() < 0.001);
        assert_eq!(moved_b.curve, Curve::Shortcut(-0.25));
        // Untouched points keep beat, value and curve.
        let untouched = point_at(&after, 4.0);
        assert!((untouched.value - 1.25).abs() < 0.001);
        assert_eq!(untouched.curve, Curve::Shortcut(0.25));
        assert!((point_at(&after, 6.0).value - 0.5).abs() < 0.001);
        // One commit clears the selection (single-point parity).
        assert_eq!(app.auto_point.get(), None);
        assert!(app.auto_points.get().is_empty());

        // The group move is ONE undo transaction.
        core.undo();
        let restored = volume_points(&core, track);
        assert_eq!(restored.len(), 4);
        assert!((point_at(&restored, 0.0).value - 0.75).abs() < 0.001);
        assert!((point_at(&restored, 2.0).value - 1.0).abs() < 0.001);
    }

    #[test]
    fn auto_single_point_drag_and_create_behave_as_before() {
        let (mut app, core, track, lane, geometry) = app_with_auto_points();

        // Plain press on the third point: single-point drag, no group.
        let (px, py) = point_xy(&geometry, lane, 4.0, 1.25);
        assert!(app.canvas_pointer_event_impl("arrange", pointer(CanvasPointerPhase::Down, px, py)));
        let edit = app.auto_edit.as_ref().expect("drag must arm");
        assert_eq!(edit.point_index, Some(2));
        assert!(edit.others.is_empty());
        assert_eq!(app.auto_point.get(), Some(2));
        assert!(app.auto_points.get().is_empty());

        // Drag +1 beat and -0.25 value (down by inner/8).
        let inner = inner_height(&geometry);
        let target_x = f64::from(geometry.x_for_beat(5.0));
        let target_y = py + inner * 0.125;
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            pointer(CanvasPointerPhase::Moved, target_x, target_y)
        ));
        assert_eq!(app.status.get(), "AUTO 1.00 @ 5.00 BEATS");
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            pointer(CanvasPointerPhase::Up, target_x, target_y)
        ));
        let after = volume_points(&core, track);
        assert_eq!(after.len(), 4);
        let moved = point_at(&after, 5.0);
        assert!((moved.value - 1.0).abs() < 0.001);
        assert_eq!(moved.curve, Curve::Shortcut(0.25));
        for (beat, value) in [(0.0, 0.75), (2.0, 1.0), (6.0, 0.5)] {
            assert!(
                (point_at(&after, beat).value - value).abs() < 0.001,
                "only the grabbed point may move (beat {beat})"
            );
        }

        // Plain press on empty lane space still creates a point there.
        let (cx, cy) = point_xy(&geometry, lane, 8.0, 1.0);
        assert!(app.canvas_pointer_event_impl("arrange", pointer(CanvasPointerPhase::Down, cx, cy)));
        assert_eq!(
            app.auto_edit.as_ref().expect("create must arm").point_index,
            None
        );
        assert!(app.canvas_pointer_event_impl("arrange", pointer(CanvasPointerPhase::Up, cx, cy)));
        let created = volume_points(&core, track);
        assert_eq!(created.len(), 5);
        assert!((point_at(&created, 8.0).value - 1.0).abs() < 0.001);
    }

    #[test]
    fn auto_del_pt_deletes_the_group_in_one_undo() {
        let (app, core, track, _lane, _geometry) = app_with_auto_points();
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert!(HirariAmeApp::delete_selected_auto_points(
            &core,
            &app.tracks,
            &app.auto_point,
            &app.auto_points,
            &app.auto_track,
            &app.auto_lane,
            &app.transport_feedback,
        ));
        let after = volume_points(&core, track);
        assert_eq!(after.len(), 2, "both selected points must be deleted");
        assert!((point_at(&after, 4.0).value - 1.25).abs() < 0.001);
        assert_eq!(point_at(&after, 4.0).curve, Curve::Shortcut(0.25));
        assert_eq!(app.auto_point.get(), None);
        assert!(app.auto_points.get().is_empty());

        // Both deletions undo in a single step.
        core.undo();
        let restored = volume_points(&core, track);
        assert_eq!(restored.len(), 4);
        assert!((point_at(&restored, 0.0).value - 0.75).abs() < 0.001);
        assert!((point_at(&restored, 2.0).value - 1.0).abs() < 0.001);
    }

    #[test]
    fn auto_clear_lane_button_clears_active_lane_in_one_undo() {
        let (app, core, track, _lane, _geometry) = app_with_auto_points();
        app.workspace_screen.set("ARRANGE".to_owned());
        app.show_genesis.set(false);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.refresh_arrange_state(&core);
        // Re-arm a selection after the refresh (the view-test precedent);
        // clearing needs none, but the stale indexes must not survive it.
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        assert_eq!(volume_points(&core, track).len(), 4);

        // Real handler: click the toolbar CLEAR button in AUTO mode.
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        let clear = harness
            .find_button("CLEAR")
            .expect("clear-lane button must paint in AUTO mode");
        assert!(harness.click_button(clear).unwrap());
        assert!(
            volume_points(&core, track).is_empty(),
            "CLEAR must empty the active volume lane"
        );
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Automation lane cleared")
        );
        assert_eq!(harness.app().auto_point.get(), None);
        assert!(harness.app().auto_points.get().is_empty());

        // The whole lane restores in a single undo step.
        core.undo();
        let restored = volume_points(&core, track);
        assert_eq!(restored.len(), 4, "one undo must restore the cleared lane");
        assert!((point_at(&restored, 0.0).value - 0.75).abs() < 0.001);
        assert_eq!(point_at(&restored, 0.0).curve, Curve::Shortcut(0.5));
    }

    #[test]
    fn auto_clear_lane_refuses_locked_and_empty_without_undo_entry() {
        let (app, core, track, _lane, _geometry) = app_with_auto_points();
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));

        // Locked: honest refusal — feedback, lane intact, selection kept.
        app.arrange_locked.set(true);
        assert!(!HirariAmeApp::clear_active_auto_lane(
            &core,
            &app.tracks,
            &app.auto_point,
            &app.auto_points,
            &app.auto_track,
            &app.auto_lane,
            &app.arrange_locked,
            &app.transport_feedback,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(volume_points(&core, track).len(), 4);
        assert_eq!(
            app.auto_point.get(),
            Some(0),
            "a lock refusal must retain the selection"
        );

        // Unlocked: the clear lands (no selection needed for it).
        app.arrange_locked.set(false);
        app.auto_point.set(None);
        assert!(HirariAmeApp::clear_active_auto_lane(
            &core,
            &app.tracks,
            &app.auto_point,
            &app.auto_points,
            &app.auto_track,
            &app.auto_lane,
            &app.arrange_locked,
            &app.transport_feedback,
        ));
        assert!(volume_points(&core, track).is_empty());

        // Already empty: refuses before any transaction, so the next
        // undo still belongs to the real clear above.
        assert!(!HirariAmeApp::clear_active_auto_lane(
            &core,
            &app.tracks,
            &app.auto_point,
            &app.auto_points,
            &app.auto_track,
            &app.auto_lane,
            &app.arrange_locked,
            &app.transport_feedback,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Automation lane is already empty")
        );
        core.undo();
        assert_eq!(
            volume_points(&core, track).len(),
            4,
            "one undo must restore the cleared lane (the empty refusal minted none)"
        );
    }
}
