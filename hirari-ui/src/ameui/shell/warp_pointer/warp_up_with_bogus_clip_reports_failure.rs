

#[cfg(test)]
mod warp_up_tests {
    use super::*;

    #[test]
    fn warp_up_with_bogus_clip_reports_failure() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.warp_working = Some(WarpDrag {
            track_id: 999_999,
            clip_id: 999_999,
            span_samples: 48_000,
            source_window: 48_000,
            drag_index: 0,
            markers: vec![(100, 100)],
            hitpoint_mode: false,
            hitpoint_contracts: Vec::new(),
            hitpoint_source_offset: 0,
            hitpoint_spf: 1.0,
        });
        app.warp_up();
        assert_eq!(app.status.get(), "WARP MARKERS FAILED");
        assert!(app.warp_working.is_none());
    }

    #[test]
    fn hitpoint_up_with_bogus_clip_reports_failure() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.warp_working = Some(WarpDrag {
            track_id: 999_999,
            clip_id: 999_999,
            span_samples: 48_000,
            source_window: 48_000,
            drag_index: 0,
            markers: vec![(100, 100)],
            hitpoint_mode: true,
            hitpoint_contracts: vec![HitpointContract {
                region_id: 999_999,
                source_sample: 100,
                strength: 1.0,
                manual: true,
            }],
            hitpoint_source_offset: 0,
            hitpoint_spf: 1.0,
        });
        app.hitpoint_up();
        assert_eq!(app.status.get(), "HITPOINTS FAILED");
        assert!(app.warp_working.is_none());
    }

    #[test]
    fn hitpoint_cancel_discards_working_set_without_commit() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.warp_working = Some(WarpDrag {
            track_id: 1,
            clip_id: 1,
            span_samples: 48_000,
            source_window: 48_000,
            drag_index: 0,
            markers: vec![(100, 100)],
            hitpoint_mode: true,
            hitpoint_contracts: Vec::new(),
            hitpoint_source_offset: 0,
            hitpoint_spf: 1.0,
        });
        app.hitpoint_cancel();
        assert!(app.warp_working.is_none());
        assert_ne!(app.status.get(), "HITPOINTS FAILED");
    }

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

    /// App with one audio clip under the warp tool, plus canvas
    /// points at the clip's quarter and half positions.
    fn hitpoint_app() -> (
        HirariAmeApp,
        std::rc::Rc<HirariCore>,
        u32,
        i32,
        f64,
        f64,
        f64,
    ) {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let audio = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, audio.to_str().unwrap(), 0.0));
        app.refresh_arrange_state(&core);
        app.arrange_tool.set(8);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let lane = tracks.iter().position(|item| item.id == track).unwrap();
        let clip = tracks[lane].clips.iter().find(|clip| !clip.midi).unwrap();
        let clip_id = clip.id;
        assert!(clip_id > 0, "fixture clip must be a real region");
        let (quarter, half) = (
            clip.start_beat + clip.length_beats * 0.25,
            clip.start_beat + clip.length_beats * 0.5,
        );
        let geometry = arrange_canvas_geometry(
            1100.0,
            400.0,
            app.timeline_end_beats.get(),
            tracks.len(),
            1.0,
            0.0,
        );
        app.arrange_geometry = geometry;
        let (lane_top, lane_height) =
            geometry.clip_lane(lane, tracks[lane].has_mixed_clips(), false);
        let y = f64::from(lane_top + lane_height / 2.0);
        let x_quarter = f64::from(geometry.x_for_beat(quarter));
        let x_half = f64::from(geometry.x_for_beat(half));
        (app, core, track, clip_id, x_quarter, y, x_half)
    }

    /// `hitpoint_app` plus one warp marker at sample 100, so presses
    /// take the warp-marker branch of `warp_down` instead of the
    /// hitpoint fallback.
    fn warp_marker_app() -> (
        HirariAmeApp,
        std::rc::Rc<HirariCore>,
        u32,
        i32,
        f64,
        f64,
        f64,
    ) {
        let (mut app, core, track, clip_id, x_quarter, y, x_half) = hitpoint_app();
        assert!(core.set_region_warp_markers(track, clip_id as u32, &[100], &[100], &[0]));
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let clip = tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .find(|clip| clip.id == clip_id)
            .expect("clip survives refresh");
        assert_eq!(clip.warp_markers, vec![(100, 100)]);
        (app, core, track, clip_id, x_quarter, y, x_half)
    }

    #[test]
    fn warp_tool_hitpoint_gesture_commits_once_on_release() {
        let (mut app, core, track, clip_id, x1, y, x2) = hitpoint_app();
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app
            .warp_working
            .as_ref()
            .is_some_and(|drag| drag.hitpoint_mode));
        assert!(
            core.region_hitpoints(track, clip_id as u32).is_empty(),
            "press alone must not write the core mirror"
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Moved, x2, y)));
        assert!(
            core.region_hitpoints(track, clip_id as u32).is_empty(),
            "drag preview stays local until release"
        );
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Up, x2, y)));
        let hits = core.region_hitpoints(track, clip_id as u32);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].manual, "a user-placed hitpoint is manual");
        assert_eq!(app.status.get(), format!("HITPOINTS 1 ON CLIP {clip_id}"));
        // The refreshed mirror now carries the tick for the paint.
        let tracks = visible_arrange_tracks(app.tracks.get());
        let clip = tracks
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| item.clips.iter().find(|clip| clip.id == clip_id))
            .expect("clip survives refresh");
        assert_eq!(clip.hitpoints, vec![hits[0].source_sample]);

        // Opt-in visual proof: render the arrange with the seeded
        // tick at 1600px (HIRARI_HITPOINT_SHOT=<png path>).
        if let Some(path) = std::env::var_os("HIRARI_HITPOINT_SHOT") {
            let viewport = ame_ui::app::Viewport {
                width: 1600,
                height: 900,
            };
            let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            harness
                .render_frame_png(std::path::Path::new(&path))
                .unwrap();
        }
    }

    #[test]
    fn warp_tool_hitpoint_press_on_locked_clip_refuses_with_feedback() {
        let (mut app, core, track, clip_id, x1, y, _) = hitpoint_app();
        assert!(core.set_region_locked(track, clip_id as u32, true));
        app.refresh_arrange_state(&core);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app.warp_working.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("HITPOINTS: CLIP LOCKED")
        );
        assert!(core.region_hitpoints(track, clip_id as u32).is_empty());
    }

    #[test]
    fn warp_tool_warp_marker_press_when_arrange_locked_refuses_with_feedback() {
        let (mut app, core, _track, clip_id, x1, y, _) = warp_marker_app();
        app.arrange_locked.set(true);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app.warp_working.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("WARP MARKERS: CLIP LOCKED")
        );
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let clip = tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .find(|clip| clip.id == clip_id)
            .expect("clip survives refresh");
        assert_eq!(
            clip.warp_markers,
            vec![(100, 100)],
            "a locked press must not rewrite warp markers"
        );
    }

    #[test]
    fn warp_tool_warp_marker_press_on_locked_clip_refuses_with_feedback() {
        let (mut app, core, track, clip_id, x1, y, _) = warp_marker_app();
        assert!(core.set_region_locked(track, clip_id as u32, true));
        app.refresh_arrange_state(&core);
        assert!(app.on_canvas_pointer_event("arrange", pointer(CanvasPointerPhase::Down, x1, y)));
        assert!(app.warp_working.is_none());
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("WARP MARKERS: CLIP LOCKED")
        );
        app.refresh_arrange_state(&core);
        let tracks = visible_arrange_tracks(app.tracks.get());
        let clip = tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .find(|clip| clip.id == clip_id)
            .expect("clip survives refresh");
        assert_eq!(
            clip.warp_markers,
            vec![(100, 100)],
            "a locked press must not rewrite warp markers"
        );
    }

    #[test]
    fn secondary_press_never_starts_a_hitpoint_drag() {
        let (mut app, core, track, clip_id, x1, y, _) = hitpoint_app();
        let mut event = pointer(CanvasPointerPhase::Down, x1, y);
        event.button = Some(ame_ui::event::PointerButton::Secondary);
        assert!(!app.on_canvas_pointer_event("arrange", event));
        assert!(app.warp_working.is_none());
        assert!(core.region_hitpoints(track, clip_id as u32).is_empty());
    }
}
