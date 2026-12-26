
    use super::*;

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

    /// A tracked touch pointer event (round-28 P3-5): `pointer()`
    /// above is the legacy mouse shape (`pointer_id: None`).
    fn touch_pointer(phase: CanvasPointerPhase, x: f64, y: f64, id: u64) -> CanvasPointerEvent {
        let mut event = pointer(phase, x, y);
        event.kind = ame_ui::app::CanvasPointerKind::Touch;
        event.pointer_id = Some(id);
        event
    }

    /// App + offline engine + arrange geometry for the ruler
    /// gesture tests (the setup `ruler_click_seeks_and_ruler_drag_pans`
    /// inlines).
    fn ruler_app() -> (HirariAmeApp, Rc<HirariCore>, ArrangeCanvasGeometry) {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        app.timeline_end_beats.set(128.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, tracks.len().max(1), 1.0, 0.0);
        app.arrange_geometry = geometry;
        core.set_playhead(0);
        (app, core, geometry)
    }

    #[test]
    fn overview_drag_pans_the_canvas_without_seeking_the_transport() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        app.timeline_end_beats.set(128.0);
        app.arrange_zoom.set(2.0);
        app.arrange_overview_width = 168.0;
        core.set_playhead(core.beats_to_samples(6.0));

        assert!(app.on_canvas_pointer_event(
            "arrange_overview",
            pointer(CanvasPointerPhase::Down, 44.0, 14.0)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), 0.0);
        assert!(app.on_canvas_pointer_event(
            "arrange_overview",
            pointer(CanvasPointerPhase::Moved, 84.0, 14.0)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), 32.0);
        assert!(app.on_canvas_pointer_event(
            "arrange_overview",
            pointer(CanvasPointerPhase::Up, 168.0, 14.0)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), 64.0);
        assert!(!app.on_canvas_pointer_event(
            "arrange_overview",
            pointer(CanvasPointerPhase::Moved, 4.0, 14.0)
        ));
        assert_eq!(core.get_playhead(), core.beats_to_samples(6.0));
    }

    #[test]
    fn ruler_click_seeks_and_ruler_drag_pans() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        app.timeline_end_beats.set(128.0);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, tracks.len().max(1), 1.0, 0.0);
        app.arrange_geometry = geometry;
        core.set_playhead(0);

        // A click in the ruler band (above the arranger lane, between
        // section chips) seeks to the pressed beat on release, like a
        // lane click: a sub-threshold move still seeks to the press
        // point, and the view does not pan.
        let down_x = f64::from(geometry.x_for_beat(16.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Moved, down_x + 2.0, 5.0)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), 0.0);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Up, down_x + 2.0, 5.0)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 16.0).abs() < 0.001,
            "ruler click should seek to beat 16, got {seek_beat}"
        );
        assert_eq!(app.arrange_scroll_beats.get(), 0.0);
        assert!(!app.panning, "pan state must clear on release");

        // A drag in the ruler band pans and never seeks.
        app.arrange_scroll_beats.set(0.0);
        core.set_playhead(core.beats_to_samples(8.0));
        let drag_start = f64::from(geometry.x_for_beat(48.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Down, drag_start, 5.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Moved, drag_start - 68.0, 5.0)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Up, drag_start - 68.0, 5.0)
        ));
        assert_eq!(core.get_playhead(), core.beats_to_samples(8.0));
        let expected_scroll = 68.0 / f64::from(geometry.px_per_beat);
        assert!(
            (f64::from(app.arrange_scroll_beats.get()) - expected_scroll).abs() < 0.001,
            "scroll {} != {expected_scroll}",
            app.arrange_scroll_beats.get()
        );

        // A cancelled press seeks nothing.
        app.arrange_scroll_beats.set(0.0);
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Cancelled, down_x, 5.0)
        ));
        assert_eq!(core.get_playhead(), core.beats_to_samples(8.0));
    }

    #[test]
    fn ruler_chip_click_still_arms_its_cycle_section() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        app.timeline_end_beats.set(128.0);
        app.markers.set(vec![
            ArrangeMarker {
                id: 1,
                label: "A".to_owned(),
                beat: 0.0,
                color: [255, 0, 0],
                end_beat: None,
            },
            ArrangeMarker {
                id: 2,
                label: "B".to_owned(),
                beat: 32.0,
                color: [0, 255, 0],
                end_beat: None,
            },
        ]);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        core.set_playhead(0);
        let x = f64::from(geometry.x_for_beat(16.0));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, 5.0)));
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x, 5.0)));
        // The chip armed the section's cycle instead of seeking.
        assert_eq!(core.get_playhead(), 0);
        assert_eq!(app.cycle_start_beats.get(), 0.0);
        assert_eq!(app.cycle_end_beats.get(), 32.0);
        assert!(app.loop_enabled.get());
    }

    /// Ruler app plus a seeded ranged marker A (8..24) and point marker
    /// B (32), mirrored into the app exactly as the poll publishes it.
    fn chip_app() -> (HirariAmeApp, Rc<HirariCore>, ArrangeCanvasGeometry) {
        let (mut app, core, geometry) = ruler_app();
        // Marker history pops at native depth 0 (chord-domain
        // precedent): drain any native entries app creation
        // recorded (prefs/device apply is environment-dependent)
        // so the drag's undo deterministically takes the pop path.
        // No marker history exists yet, so these undos cannot pop
        // marker entries.
        for _ in 0..8 {
            core.undo();
        }
        assert!(core.upsert_marker_with_end_beat(10, "A", 8.0, "#ff0000", Some(24.0)));
        assert!(core.upsert_marker(11, "B", 32.0, "#00ff00"));
        app.markers.set(parse_markers(&core.markers_json()));
        (app, core, geometry)
    }

    fn seeded_core_marker(core: &HirariCore, id: u32) -> (f64, Option<f64>) {
        let marker = parse_markers(&core.markers_json())
            .into_iter()
            .find(|marker| marker.id == id)
            .expect("seeded marker must exist in the core");
        (marker.beat, marker.end_beat)
    }

    #[test]
    fn marker_chip_drag_retimes_in_one_undo_step() {
        let (mut app, core, geometry) = chip_app();
        let before = core.markers_json();
        let down_x = f64::from(geometry.x_for_beat(12.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        // The press arms a pending drag only: no core write, and the
        // cycle arm now happens on a tap release, not on Down.
        assert_eq!(app.marker_chip_drag().map(|drag| drag.id), Some(10));
        assert!(!app.loop_enabled.get());
        // A second touch cannot steal the live chip gesture.
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, down_x, 5.0, 2)
        ));
        // Grab offset is 4 beats (press 12, marker start 8); the cursor
        // at ~16.1 snaps the target start to 12.0 at the default 1/16
        // division, preserving the 16-beat range length.
        let drag_x = f64::from(geometry.x_for_beat(16.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        let preview = app.marker_chip_drag().expect("drag must stay live");
        assert!(preview.crossed, "crossed drag must latch");
        assert_eq!(
            (preview.current_beat, preview.current_end_beat),
            (12.0, Some(28.0))
        );
        assert_eq!(
            core.markers_json(),
            before,
            "the live preview must not write the core"
        );
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, drag_x, 5.0))
        );
        assert!(app.marker_chip_drag().is_none());
        assert_eq!(seeded_core_marker(&core, 10), (12.0, Some(28.0)));
        assert_eq!(seeded_core_marker(&core, 11), (32.0, None));
        assert!(
            !app.loop_enabled.get(),
            "a crossed drag retimes instead of arming the cycle"
        );
        assert_eq!(app.status.get(), "MARKER A 12.00..28.00");
        core.undo();
        assert_eq!(
            core.markers_json(),
            before,
            "one undo must restore the pre-drag marker table"
        );
        core.redo();
        assert_eq!(seeded_core_marker(&core, 10), (12.0, Some(28.0)));
    }

    #[test]
    fn marker_chip_edge_drags_resize_the_range_in_one_undo_step() {
        // Right edge: press within a few px of the explicit end (24).
        let (mut app, core, geometry) = chip_app();
        let down_x = f64::from(geometry.x_for_beat(23.9));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert_eq!(app.marker_chip_drag().map(|drag| drag.edge), Some(2));
        let drag_x = f64::from(geometry.x_for_beat(30.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, drag_x, 5.0))
        );
        assert_eq!(seeded_core_marker(&core, 10), (8.0, Some(30.0)));
        core.undo();
        assert_eq!(seeded_core_marker(&core, 10), (8.0, Some(24.0)));

        // Left edge: press within a few px of the start (8).
        let (mut app, core, geometry) = chip_app();
        app.markers.set(parse_markers(&core.markers_json()));
        let down_x = f64::from(geometry.x_for_beat(8.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert_eq!(app.marker_chip_drag().map(|drag| drag.edge), Some(1));
        let drag_x = f64::from(geometry.x_for_beat(12.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, drag_x, 5.0))
        );
        assert_eq!(seeded_core_marker(&core, 10), (12.0, Some(24.0)));
        core.undo();
        assert_eq!(seeded_core_marker(&core, 10), (8.0, Some(24.0)));
    }

    #[test]
    fn marker_chip_drag_respects_snap_division() {
        let (mut app, core, geometry) = chip_app();
        app.arrange_snap_division.set(4.0);
        let down_x = f64::from(geometry.x_for_beat(12.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        // Cursor ~19.4 with a 4-beat grab offset snaps to beat 15 at a
        // whole-beat division, shifting the range end to 31.
        let drag_x = f64::from(geometry.x_for_beat(19.4));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, drag_x, 5.0))
        );
        assert_eq!(seeded_core_marker(&core, 10), (15.0, Some(31.0)));
        core.undo();
        assert_eq!(seeded_core_marker(&core, 10), (8.0, Some(24.0)));
    }

    #[test]
    fn marker_chip_tap_still_arms_cycle_and_cancel_discards_the_drag() {
        // Sub-threshold release: the landed tap arms the cycle to the
        // next marker (32) and leaves the marker table untouched.
        let (mut app, core, geometry) = chip_app();
        let before = core.markers_json();
        let down_x = f64::from(geometry.x_for_beat(12.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Moved, down_x + 2.0, 5.0)
        ));
        assert!(
            app.marker_chip_drag().is_some_and(|drag| !drag.crossed),
            "a 2px move must stay a tap candidate"
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Up, down_x + 2.0, 5.0)
        ));
        assert_eq!(core.markers_json(), before, "a tap must not retime");
        assert_eq!(app.cycle_start_beats.get(), 8.0);
        assert_eq!(app.cycle_end_beats.get(), 32.0);
        assert!(app.loop_enabled.get());

        // A cancelled crossed drag restores everything: no core write,
        // no cycle arm, no live drag.
        let (mut app, core, geometry) = chip_app();
        let before = core.markers_json();
        let down_x = f64::from(geometry.x_for_beat(12.0));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        let drag_x = f64::from(geometry.x_for_beat(16.1));
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, drag_x, 5.0))
        );
        assert!(
            app.marker_chip_drag().is_some_and(|drag| drag.crossed),
            "the preview drag must be live before cancel"
        );
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Cancelled, drag_x, 5.0)
        ));
        assert!(app.marker_chip_drag().is_none());
        assert_eq!(
            core.markers_json(),
            before,
            "cancel must not write the core"
        );
        assert!(!app.loop_enabled.get(), "cancel must not arm the cycle");
    }

    #[test]
    fn second_pointer_cannot_hijack_a_live_ruler_pan_and_owner_up_completes_it() {
        let (mut app, core, geometry) = ruler_app();
        core.set_playhead(core.beats_to_samples(8.0));
        let drag_start = f64::from(geometry.x_for_beat(48.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, drag_start, 5.0, 1)
        ));
        assert!(app.panning);
        assert_eq!(app.arrange_active_pointer_id, Some(Some(1)));
        // The owner crosses the click threshold: the pan latches.
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Moved, drag_start - 68.0, 5.0, 1)
        ));
        assert!(app.panning_crossed);
        let scroll_at_pan = app.arrange_scroll_beats.get();
        let down_x_at_pan = app.down_x;
        let pan_last_x_at_pan = app.pan_last_x;

        // A second touch lands mid-pan: its Down/Moved/Up must not
        // overwrite the press anchors, reset the latched crossing,
        // move the view, seek, or release the owner's gesture.
        let intruder_x = f64::from(geometry.x_for_beat(16.0));
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, intruder_x, 5.0, 2)
        ));
        assert_eq!(app.down_x, down_x_at_pan);
        assert_eq!(app.pan_last_x, pan_last_x_at_pan);
        assert!(
            app.panning_crossed,
            "intruder Down must not reset the crossing latch"
        );
        assert!(app.panning);
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Moved, intruder_x - 200.0, 5.0, 2)
        ));
        assert_eq!(app.arrange_scroll_beats.get(), scroll_at_pan);
        assert_eq!(app.pan_last_x, pan_last_x_at_pan);
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, intruder_x, 5.0, 2)
        ));
        assert!(app.panning, "intruder Up must not release the owner's pan");
        assert_eq!(app.arrange_active_pointer_id, Some(Some(1)));
        assert_eq!(core.get_playhead(), core.beats_to_samples(8.0));

        // The owner keeps panning and releases normally: 68px + 10px
        // of travel, and no seek after a crossed pan.
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Moved, drag_start - 78.0, 5.0, 1)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, drag_start - 78.0, 5.0, 1)
        ));
        assert!(!app.panning);
        assert_eq!(app.arrange_active_pointer_id, None);
        assert_eq!(core.get_playhead(), core.beats_to_samples(8.0));
        let expected_scroll = 78.0 / f64::from(geometry.px_per_beat);
        assert!(
            (f64::from(app.arrange_scroll_beats.get()) - expected_scroll).abs() < 0.001,
            "scroll {} != {expected_scroll}",
            app.arrange_scroll_beats.get()
        );
    }

    #[test]
    fn second_pointer_up_or_cancel_cannot_seek_or_release_a_ruler_click() {
        let (mut app, core, geometry) = ruler_app();
        let down_x = f64::from(geometry.x_for_beat(16.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, down_x, 5.0, 1)
        ));
        assert!(app.panning && !app.panning_crossed);
        // The second touch presses and releases at its own point: in
        // the unguarded handler that overwrote `down_x` and its Up
        // seeked there while clearing the first pointer's pan.
        let intruder_x = f64::from(geometry.x_for_beat(48.0));
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, intruder_x, 5.0, 2)
        ));
        assert_eq!(
            app.down_x, down_x,
            "intruder Down must not overwrite the press point"
        );
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, intruder_x, 5.0, 2)
        ));
        assert!(
            app.panning,
            "intruder Up must not release the owner's click"
        );
        assert_eq!(core.get_playhead(), 0, "intruder Up must not seek");
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Cancelled, intruder_x, 5.0, 2)
        ));
        assert!(
            app.panning,
            "intruder Cancelled must not release the owner's click"
        );
        assert_eq!(app.arrange_active_pointer_id, Some(Some(1)));

        // The owner's own sub-threshold release seeks to the owner's
        // pressed beat, exactly as the single-pointer path does.
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Moved, down_x + 2.0, 5.0, 1)
        ));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, down_x + 2.0, 5.0, 1)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 16.0).abs() < 0.001,
            "owner release should seek to beat 16, got {seek_beat}"
        );
        assert!(!app.panning);
        assert_eq!(app.arrange_active_pointer_id, None);
    }

    #[test]
    fn chip_down_during_ruler_pan_does_not_arm_cycle_or_steal_the_gesture() {
        let (mut app, core, geometry) = ruler_app();
        app.markers.set(vec![
            ArrangeMarker {
                id: 1,
                label: "A".to_owned(),
                beat: 32.0,
                color: [255, 0, 0],
                end_beat: None,
            },
            ArrangeMarker {
                id: 2,
                label: "B".to_owned(),
                beat: 64.0,
                color: [0, 255, 0],
                end_beat: None,
            },
        ]);
        let cycle_before = (
            app.cycle_start_beats.get(),
            app.cycle_end_beats.get(),
            app.loop_enabled.get(),
        );
        // Owner presses before the first chip (beat 16 < 32): no chip
        // hit, so the ruler press arms the click-seek/pan gesture.
        let owner_x = f64::from(geometry.x_for_beat(16.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, owner_x, 5.0, 1)
        ));
        assert!(app.panning);
        // Second touch presses the A chip (beat 48 lies in 32..64):
        // unguarded, that Down returned through the chip arm leaving
        // the stale pan anchors live. Guarded, it is ignored whole.
        let chip_x = f64::from(geometry.x_for_beat(48.0));
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, chip_x, 5.0, 2)
        ));
        assert_eq!(
            (
                app.cycle_start_beats.get(),
                app.cycle_end_beats.get(),
                app.loop_enabled.get()
            ),
            cycle_before,
            "chip Down during a live pan must not arm its cycle section"
        );
        assert_eq!(app.down_x, owner_x);
        assert!(app.panning);
        assert_eq!(core.get_playhead(), 0);
        // Intruder release changes nothing; the owner's click release
        // then seeks to the owner's press point, cycle still unarmed.
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, chip_x, 5.0, 2)
        ));
        assert!(app.panning);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, owner_x, 5.0, 1)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 16.0).abs() < 0.001,
            "owner release should seek to beat 16, got {seek_beat}"
        );
        assert!(!app.panning);
        assert_eq!(
            (
                app.cycle_start_beats.get(),
                app.cycle_end_beats.get(),
                app.loop_enabled.get()
            ),
            cycle_before
        );
    }

    #[test]
    fn owner_cancel_releases_the_gesture_so_the_next_pointer_can_seek() {
        let (mut app, core, geometry) = ruler_app();
        let first_x = f64::from(geometry.x_for_beat(16.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, first_x, 5.0, 1)
        ));
        assert!(app.panning);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Cancelled, first_x, 5.0, 1)
        ));
        assert!(!app.panning, "owner Cancelled must release the gesture");
        assert_eq!(app.arrange_active_pointer_id, None);
        assert_eq!(core.get_playhead(), 0, "a cancelled press seeks nothing");

        // Ownership is free: a fresh pointer arms and seeks normally.
        let second_x = f64::from(geometry.x_for_beat(48.0));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, second_x, 5.0, 2)
        ));
        assert_eq!(app.arrange_active_pointer_id, Some(Some(2)));
        assert!(app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, second_x, 5.0, 2)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 48.0).abs() < 0.001,
            "reclaiming pointer should seek to beat 48, got {seek_beat}"
        );
        assert!(!app.panning);
        assert_eq!(app.arrange_active_pointer_id, None);
    }

    #[test]
    fn tracked_touch_cannot_steal_a_mouse_ruler_click() {
        let (mut app, core, geometry) = ruler_app();
        let down_x = f64::from(geometry.x_for_beat(16.0));
        // Legacy mouse arm: `pointer_id: None` owns as `Some(None)`.
        assert!(
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, down_x, 5.0))
        );
        assert_eq!(app.arrange_active_pointer_id, Some(None));
        let intruder_x = f64::from(geometry.x_for_beat(48.0));
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Down, intruder_x, 5.0, 7)
        ));
        assert_eq!(app.down_x, down_x);
        assert!(!app.on_canvas_pointer_event(
            "arrange",
            touch_pointer(CanvasPointerPhase::Up, intruder_x, 5.0, 7)
        ));
        assert!(app.panning, "touch Up must not release the mouse gesture");
        assert_eq!(core.get_playhead(), 0);
        assert!(app.on_canvas_pointer_event(
            "arrange",
            pointer(CanvasPointerPhase::Up, down_x + 1.0, 5.0)
        ));
        let seek_beat = core.samples_to_beats(core.get_playhead());
        assert!(
            (seek_beat - 16.0).abs() < 0.001,
            "mouse release should seek to beat 16, got {seek_beat}"
        );
        assert!(!app.panning);
        assert_eq!(app.arrange_active_pointer_id, None);
    }

    #[test]
    fn overlapping_audio_and_midi_can_each_be_selected_on_one_track() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        let track_id = core.add_audio_track();
        assert!(core.set_track_name(track_id, "Audio + MIDI"));
        let audio = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track_id, audio.to_str().unwrap(), 0.0));
        let note_length = core.beats_to_samples(0.5);
        for (beat, pitch) in [(0.0, 60), (0.5, 64), (1.0, 67), (140.0, 72)] {
            core.set_midi_note(
                track_id,
                pitch,
                100,
                core.beats_to_samples(beat),
                note_length,
            );
        }
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks
            .iter()
            .position(|track| track.id == track_id)
            .unwrap();
        let track = &tracks[lane];
        let audio_clip = track.clips.iter().find(|clip| !clip.midi).unwrap();
        let midi_clip = track.clips.iter().find(|clip| clip.midi).unwrap();
        let audio_id = audio_clip.id;
        let midi_id = midi_clip.id;
        let overlap_start = audio_clip.start_beat.max(midi_clip.start_beat);
        let overlap_end = (audio_clip.start_beat + audio_clip.length_beats)
            .min(midi_clip.start_beat + midi_clip.length_beats);
        assert!(
            overlap_end > overlap_start,
            "clips should overlap: {audio_clip:?}, {midi_clip:?}"
        );
        let overlap_beat = (overlap_start + overlap_end) / 2.0;
        assert!(app.timeline_end_beats.get() >= 140.5);

        let geometry = arrange_canvas_geometry(
            1100.0,
            400.0,
            app.timeline_end_beats.get(),
            tracks.len(),
            1.0,
            0.0,
        );
        app.arrange_geometry = geometry;
        for (midi, id) in [(false, audio_id), (true, midi_id)] {
            let (top, height) = geometry.clip_lane(lane, true, midi);
            let x = f64::from(geometry.x_for_beat(overlap_beat));
            let y = f64::from(top + height / 2.0);
            assert_eq!(
                clip_at(&tracks, &geometry, x as f32, y as f32),
                Some((track_id, id))
            );
            assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x, y)));
            assert_eq!(app.selected_clip.get(), Some((track_id, id)));
            app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x, y));
        }

        if let Some(path) = std::env::var_os("HIRARI_MIXED_SHOT") {
            app.show_genesis.set(false);
            app.arrange_zoom.set(4.0);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !app
                .clip_peaks
                .with(|peaks| peaks.contains_key(&(track_id, audio_id)))
            {
                app.poll_waveforms(&core);
                assert!(
                    std::time::Instant::now() < deadline,
                    "missing preview waveform"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            let viewport = Viewport {
                width: 1400,
                height: 760,
            };
            let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }
    }
